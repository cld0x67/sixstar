//! Shows the Updates tab, a row for each thing that has a version, and turns what a person does on
//! it into [`Event`]s.

use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use super::pages::text;
use super::screen::{
    BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Event, LauncherAction, NewLauncher,
    Offer, Offered, Platform, Screen, UpdateSettings,
};
use super::view::{printable, printable_lines, replace};
use super::words::{self, BuildAct};
use crate::engine::update::LauncherOffer;
use crate::markup::{
    LauncherOfferView, UpdateActView, UpdateKindView, UpdateRowView, UpdateStateView, UpdatesView,
};

/// Shows the Updates tab of `screen`.
pub(super) fn display(window: &super::AppWindow, screen: &Screen) {
    let view = window.global::<UpdatesView<'_>>();
    let updates = &screen.more.updates;
    replace(&view.get_rows(), rows(screen), |model| view.set_rows(model));
    view.set_news(printable_lines(updates.news.as_deref().unwrap_or("")).into());
    view.set_alarming(updates.news.is_some() && !updates.current);
    view.set_checking(updates.checking || screen.builds.checking);
    view.set_checked(text(updates.checked.as_deref()));
}

/// SixStar, larp, Proton, then every other installed build in the order of the Builds page.
fn rows(screen: &Screen) -> Vec<UpdateRowView> {
    let updates = &screen.more.updates;
    let offer = |what: Offered| updates.offers.iter().find(|offer| offer.what == what);
    let taken = |row: &mut UpdateRowView, what: Offered| {
        if updates.taken.contains(&what) && row.act == UpdateActView::None {
            row.state = UpdateStateView::Waiting;
            row.line = words::COMES_WITH_PLAY.into();
        }
    };
    let mut rows = vec![launcher_row(updates)];
    if updates.larp.is_some() {
        let mut row = larp_row(updates, offer(Offered::Larp));
        taken(&mut row, Offered::Larp);
        rows.push(row);
    }
    if let Some(version) = &updates.proton {
        // The first build is the one SixStar tested, which is the one an offer renews.
        let tested = screen
            .more
            .proton
            .builds
            .first()
            .is_none_or(|build| build.name == *version);
        let mut row = proton_row(version, tested, updates.current, offer(Offered::Proton));
        if tested {
            taken(&mut row, Offered::Proton);
        }
        rows.push(row);
    }
    let builds = &screen.builds;
    let busy = builds.busy || builds.unavailable.is_some();
    let inside_sandbox = screen.platform == Platform::Linux && !screen.more.advanced.sandbox_off;
    rows.extend(
        builds
            .cards
            .iter()
            .enumerate()
            .filter(|(_, card)| {
                matches!(card.source, BuildSource::Maker | BuildSource::Own)
                    && card.installed
                    && !card.gray
            })
            .map(|(index, card)| {
                let consent = builds.consents.get(index).map_or("", String::as_str);
                let current = updates.current_builds.contains(&card.id);
                build_row(card, consent, current, !busy, inside_sandbox)
            }),
    );
    rows
}

/// How a version without a button stands.
fn state(current: bool) -> UpdateStateView {
    if current {
        UpdateStateView::Current
    } else {
        UpdateStateView::Unknown
    }
}

fn launcher_row(updates: &UpdateSettings) -> UpdateRowView {
    let mut row = UpdateRowView {
        kind: UpdateKindView::Launcher,
        name: "SixStar".into(),
        from: shown_version(&updates.launcher),
        state: state(updates.current),
        enabled: true,
        ..UpdateRowView::default()
    };
    let Some(NewLauncher {
        version,
        news,
        line,
        failed,
        action,
        enabled,
    }) = &updates.new_launcher
    else {
        return row;
    };
    row.to = version
        .as_deref()
        .map_or_else(SharedString::new, shown_version);
    row.state = UpdateStateView::None;
    row.enabled = *enabled;
    let mut lines = vec![news.as_str()];
    if *failed {
        row.problem = text(line.as_deref());
    } else {
        lines.extend(line.as_deref());
    }
    lines.retain(|line| !line.is_empty());
    row.line = printable_lines(&lines.join("\n")).into();
    match action {
        LauncherAction::None => {}
        LauncherAction::Get(offer) => {
            row.act = UpdateActView::Get;
            row.action = words::build_install(BuildAct::Update, Some(offer.size)).into();
            row.action_name = printable(&words::update_name("SixStar", &offer.version)).into();
            row.offer = offer_view(offer);
        }
        LauncherAction::Cancel => {
            row.act = UpdateActView::Cancel;
            row.action_name = words::cancel_name("SixStar").into();
        }
        LauncherAction::Relaunch => {
            row.act = UpdateActView::Relaunch;
            row.action = words::RELAUNCH.into();
            row.action_name = words::RELAUNCH_NAME.into();
        }
    }
    row
}

fn larp_row(updates: &UpdateSettings, offer: Option<&Offer>) -> UpdateRowView {
    let mut row = UpdateRowView {
        kind: UpdateKindView::Larp,
        name: "larp".into(),
        from: updates
            .larp
            .as_deref()
            .map_or_else(|| words::NOT_INSTALLED.into(), shown_version),
        state: state(updates.larp_current),
        ..UpdateRowView::default()
    };
    if let Some(offer) = offer {
        // A first download has no version to come from, and a changed file comes under its own.
        if updates.larp.is_none() {
            row.from = shown_version(&offer.version);
        } else if updates.larp.as_deref() != Some(offer.version.as_str()) {
            row.to = shown_version(&offer.version);
        }
        offered(&mut row, offer, act(updates.larp.is_some()));
    }
    row
}

fn proton_row(version: &str, tested: bool, current: bool, offer: Option<&Offer>) -> UpdateRowView {
    let mut row = UpdateRowView {
        kind: UpdateKindView::Proton,
        name: "Proton".into(),
        from: shown_version(version),
        state: if tested {
            state(current)
        } else {
            UpdateStateView::Own
        },
        ..UpdateRowView::default()
    };
    if let Some(offer) = offer {
        // A Proton of the person's own is not replaced by this one.
        offered(&mut row, offer, act(tested));
        if tested {
            row.to = shown_version(&offer.version);
        } else if !offer.waits {
            row.line = printable(&words::other_proton(&offer.version)).into();
        }
    }
    row
}

/// What a press on an offer does; `replaces`: something is installed that it takes the place of.
fn act(replaces: bool) -> BuildAct {
    if replaces {
        BuildAct::Update
    } else {
        BuildAct::Install
    }
}

/// Puts what `offer` brings into its row, where a press does `act`.
fn offered(row: &mut UpdateRowView, offer: &Offer, act: BuildAct) {
    let name = row.name.as_str();
    row.enabled = true;
    row.version = offer.version.as_str().into();
    if let Some(problem) = &offer.problem {
        // Behind what is wrong with the installed version, which it does not change.
        let both = format!("{} {}", row.problem, printable(problem));
        row.problem = both.trim_start().into();
    }
    if offer.waits {
        row.state = UpdateStateView::Waiting;
        row.line = words::COMES_WITH_PLAY.into();
    } else {
        row.state = UpdateStateView::None;
        row.line = printable(&offer.notes).into();
        if offer.cancels {
            row.act = UpdateActView::Cancel;
            row.action_name = words::cancel_name(name).into();
        } else {
            row.act = UpdateActView::Get;
            row.action = words::build_install(act, Some(offer.size)).into();
            // A screen reader hears the word the button shows.
            row.action_name = printable(&match act {
                BuildAct::Repair => words::build_install_name(act, name),
                BuildAct::Update => words::update_name(name, &offer.version),
                BuildAct::Install => {
                    words::build_install_name(act, &format!("{name} {}", offer.version))
                }
            })
            .into();
        }
    }
}

fn build_row(
    card: &BuildCard,
    consent: &str,
    current: bool,
    free: bool,
    inside_sandbox: bool,
) -> UpdateRowView {
    let own = card.source == BuildSource::Own;
    let name = if own {
        format!("{} ({})", card.name, card.line)
    } else {
        card.name.clone()
    };
    let (ask_title, ask_text) = if own && card.ask_first {
        let repository = format!("https://{}/{}", card.line, card.name);
        (
            printable(&words::add_build_title(&card.name)),
            printable(&words::add_build_warning(&repository, inside_sandbox)),
        )
    } else {
        (String::new(), String::new())
    };
    let mut row = UpdateRowView {
        kind: UpdateKindView::Build,
        name: printable(&name).into(),
        from: card
            .version
            .as_deref()
            .map_or_else(SharedString::new, shown_version),
        problem: text(card.problem.as_deref()),
        state: state(current),
        consent: consent.into(),
        ask_first: card.ask_first,
        own,
        ask_title: ask_title.into(),
        ask_text: ask_text.into(),
        enabled: free,
        ..UpdateRowView::default()
    };
    if let BuildRef::Id(id) = &card.id {
        row.id = id.as_str().into();
    }
    match card.work {
        Some(work @ (BuildWork::Starting | BuildWork::Installing(_))) => {
            row.line =
                words::build_work_of(work, card.offer.as_ref().map(|offer| offer.size)).into();
            row.act = UpdateActView::Cancel;
            row.action_name = printable(&words::cancel_name(&name)).into();
            row.enabled = true;
        }
        Some(BuildWork::Removing) => {
            row.state = UpdateStateView::None;
            row.line = words::build_work(BuildWork::Removing).into();
        }
        // The title's spinner says that its maker is asked.
        Some(BuildWork::LookingUp) | None => {}
    }
    if row.act == UpdateActView::None
        && card.work.is_none_or(|work| work == BuildWork::LookingUp)
        && let Some(offer) = &card.offer
    {
        let BuildOffer {
            version,
            size,
            repair,
            changed,
        } = offer;
        row.act = UpdateActView::Get;
        let act = if *repair {
            BuildAct::Repair
        } else {
            BuildAct::Update
        };
        row.action = words::build_install(act, Some(*size)).into();
        row.action_name = printable(&words::build_install_name(act, &name)).into();
        if *repair {
            row.problem = words::FILES_DAMAGED.into();
        } else {
            row.line = words::build_offer_note(offer).0.into();
            if !changed {
                row.to = shown_version(version);
            }
        }
    }
    row
}

/// A version as the rows show it: larp and the builds' makers write "v1.3.0" for 1.3.0.
fn shown_version(version: &str) -> SharedString {
    let bare = version
        .strip_prefix('v')
        .filter(|bare| bare.starts_with(|first: char| first.is_ascii_digit()));
    printable(bare.unwrap_or(version)).into()
}

fn offer_view(offer: &LauncherOffer) -> LauncherOfferView {
    LauncherOfferView {
        serial: offer.serial.to_string().into(),
        version: offer.version.as_str().into(),
        size: offer.size.to_string().into(),
        sha256: offer.sha256.to_string().into(),
    }
}

/// The offer a pressed button was drawn for, as [`offer_view`] handed it over.
fn pressed_offer(view: &LauncherOfferView) -> Option<LauncherOffer> {
    Some(LauncherOffer {
        serial: view.serial.parse().ok()?,
        version: view.version.to_string(),
        size: view.size.parse().ok()?,
        sha256: view.sha256.parse().ok()?,
    })
}

/// Calls `report` for everything a person does on the Updates tab. The builds' own buttons report
/// as those of the Builds page do.
pub(super) fn on_event(window: &super::AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<UpdatesView<'_>>();
    view.on_check({
        let report = Rc::clone(report);
        move || report(Event::CheckUpdates)
    });
    view.on_take({
        let report = Rc::clone(report);
        move |larp, version| {
            let what = if larp { Offered::Larp } else { Offered::Proton };
            report(Event::TakeOffer(what, version.to_string()));
        }
    });
    view.on_get_launcher({
        let report = Rc::clone(report);
        move |offer| {
            if let Some(offer) = pressed_offer(&offer) {
                report(Event::GetLauncher(offer));
            }
        }
    });
    view.on_cancel_launcher({
        let report = Rc::clone(report);
        move || report(Event::CancelLauncher)
    });
    view.on_relaunch({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move || {
            // What was typed is handed over before the launcher decides whether the window can go.
            if let Some(window) = window.upgrade() {
                window.leave_for_close();
            }
            report(Event::Relaunch);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::screen::ProtonBuild;

    fn screen() -> Screen {
        let mut screen = Screen::default();
        screen.more.proton.builds = ["GE-Proton11-19", "my-own"]
            .map(|name| ProtonBuild {
                name: name.to_owned(),
                refused: None,
                untested: false,
            })
            .into();
        let updates = &mut screen.more.updates;
        updates.larp = Some("v1.3.0".to_owned());
        updates.proton = Some("GE-Proton11-19".to_owned());
        updates.current = true;
        updates.larp_current = true;
        screen
    }

    fn row(screen: &Screen, kind: UpdateKindView) -> UpdateRowView {
        let mut rows = rows(screen);
        rows.retain(|row| row.kind == kind);
        rows.pop().expect("its row")
    }

    /// Only an answer calls a version the newest, and never for a Proton nobody asks about.
    #[test]
    fn a_version_is_up_to_date_only_where_somebody_said_so() {
        let answered = screen();
        for kind in [
            UpdateKindView::Launcher,
            UpdateKindView::Larp,
            UpdateKindView::Proton,
        ] {
            assert_eq!(row(&answered, kind).state, UpdateStateView::Current);
        }
        let mut own = screen();
        own.more.updates.proton = Some("my-own".to_owned());
        assert_eq!(
            row(&own, UpdateKindView::Proton).state,
            UpdateStateView::Own
        );
        let mut unanswered = screen();
        unanswered.more.updates.current = false;
        unanswered.more.updates.larp_current = false;
        for kind in [
            UpdateKindView::Launcher,
            UpdateKindView::Larp,
            UpdateKindView::Proton,
        ] {
            assert_eq!(row(&unanswered, kind).state, UpdateStateView::Unknown);
        }
        // Taken, and not here yet.
        let mut taken = screen();
        taken.more.updates.taken = vec![Offered::Larp];
        assert_eq!(
            row(&taken, UpdateKindView::Larp).state,
            UpdateStateView::Waiting
        );
    }

    /// The row writes 1.4.0, and its button still takes the version as the list names it: the
    /// launcher knows no other.
    #[test]
    fn an_offer_is_taken_under_its_own_name() {
        let mut screen = screen();
        screen.more.updates.offers = vec![Offer {
            what: Offered::Larp,
            version: "v1.4.0".to_owned(),
            notes: String::new(),
            size: 1,
            waits: false,
            cancels: false,
            problem: None,
        }];
        let row = row(&screen, UpdateKindView::Larp);
        assert_eq!((row.from.as_str(), row.to.as_str()), ("1.3.0", "1.4.0"));
        assert_eq!(row.version, "v1.4.0");
        assert_eq!(row.act, UpdateActView::Get);
    }

    /// A gray build has no row in Updates, installed or not; a tried and installed one has its
    /// row as any installed build does.
    #[test]
    fn a_gray_build_has_no_updates_row_and_a_tried_one_has() {
        let maker = |id: &str, name: &str, gray: bool| BuildCard {
            id: BuildRef::Id(id.to_owned()),
            name: name.to_owned(),
            line: String::new(),
            source: BuildSource::Maker,
            version: Some("v1".to_owned()),
            installed: true,
            offer: None,
            ask_first: false,
            work: None,
            problem: None,
            gray,
            reason: String::new(),
            sentence: String::new(),
        };
        let mut screen = screen();
        *screen.builds = crate::ui::screen::Builds {
            cards: vec![
                BuildCard::official(Some("v1.3.1".to_owned()), true),
                maker("fast", "Fast", true),
                maker("wide", "Wide", false),
            ],
            consents: vec![String::new(); 3],
            ..crate::ui::screen::Builds::default()
        };
        let builds: Vec<String> = rows(&screen)
            .into_iter()
            .filter(|row| row.kind == UpdateKindView::Build)
            .map(|row| row.name.to_string())
            .collect();
        assert_eq!(builds, ["Wide"]);
    }
}
