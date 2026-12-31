//! Puts the place in front, the builds, Settings and Logs into the markup, and turns what the
//! markup reports there and in the rail into [`Event`]s.

mod mods;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::markup::{
    AppWindow, Asking, BuildCardView, BuildsView, ChangedRowView, FileRowView, FolderBoxView,
    FolderView, GraphicsControlKind, GraphicsRowKind, GraphicsRowView, PageView, PartView,
    PresetFormKind, Question, SectionView, SettingGroupView, SettingsView, SourceView, SpotView,
    VariableView,
};
use crate::ui::launcher::lists::{self, RefusalField};
use crate::ui::screen::{
    BuildCard, BuildRef, BuildSource, BuildWork, ChangesQuestion, Event, FolderBox,
    GraphicsControl, GraphicsForm, GraphicsKind, Page, Platform, Progress, ProtonSwitch, Screen,
    Section, SettingFile, Source, Spot, Stage, StorageKind, Variable,
};
use crate::ui::view::{printable, printable_lines, replace};
use crate::ui::words::{self, BuildAct};

/// Shows the place of `screen` that is in front, and what the places other than Play hold.
pub(super) fn display(window: &AppWindow, screen: &Screen) {
    let view = window.global::<SettingsView<'_>>();
    match screen.page {
        Page::Main => view.set_page(PageView::Main),
        Page::Builds => view.set_page(PageView::Builds),
        Page::Mods => view.set_page(PageView::Mods),
        Page::Saves => view.set_page(PageView::Saves),
        Page::Settings(section) => {
            view.set_page(PageView::Settings);
            view.set_section(section_view(section));
        }
        Page::Logs => view.set_page(PageView::Logs),
    }
    show_places(&view, screen);
    super::saves::display(window, &screen.saves);
    super::storage::display(window, screen);
    super::steam::display(window, screen);
    super::sources::display(window, screen);
    super::updates::display(window, screen);
    show_builds(&window.global::<BuildsView<'_>>(), screen);
    show_own_question(window, screen);
    show_broken_question(window, screen);
    let previous_folder = view.get_data_folder();
    show_more(&view, screen);
    mods::display(window, screen, view.get_data_folder() != previous_folder);
    show_unsaved(&view, screen);
    show_changes(&view, &screen.changes);
    super::history::display(window, screen, SystemTime::now());
}

/// The question about settings changed in the game.
fn show_changes(view: &SettingsView<'_>, changes: &ChangesQuestion) {
    view.set_changes_showing(changes.showing);
    view.set_changes_busy(changes.busy);
    view.set_changes_problem(text(changes.problem.as_deref()));
    replace(
        &view.get_changes_rows(),
        changes
            .rows
            .iter()
            .map(|row| ChangedRowView {
                label: printable(&row.label).into(),
                sixstar: printable(&row.sixstar).into(),
                game: printable(&row.game).into(),
            })
            .collect(),
        |model| view.set_changes_rows(model),
    );
}

/// The rows of the rail and the tabs of Settings: those that mean something on this system.
fn show_places(view: &SettingsView<'_>, screen: &Screen) {
    let linux = screen.platform == Platform::Linux;
    let macos = screen.platform == Platform::MacOs;
    // Mods load beside the build Linux prepares for each start and through SixStar's junction on
    // Windows; macOS starts no game yet, so it has no Mods page.
    view.set_mods_here(!macos);
    // macOS starts no game yet, so there are no saves to look after.
    view.set_saves_here(!macos);
    view.set_macos(macos);
    // Storage's rows are the parts the system has; without any there is no part of the tab to
    // show, only the data folder.
    view.set_storage_here(!StorageKind::for_platform(screen.platform).is_empty());
    view.set_steam_here(!macos);
    // Proton is Linux's alone.
    let tabs = Section::ALL
        .into_iter()
        .filter(|&section| linux || section != Section::Proton)
        .filter_map(|section| {
            Some(PartView {
                name: words::tab(section)?.into(),
                section: section_view(section),
            })
        })
        .collect();
    replace(&view.get_tabs(), tabs, |model| view.set_tabs(model));
}

/// The builds on Play's cards, in the build sheet and on the Builds page. One install or removal
/// at a time: while one is under way, no other can be asked for.
fn show_builds(view: &BuildsView<'_>, screen: &Screen) {
    let builds = &screen.builds;
    // macOS starts no build yet: its cards can be neither chosen, installed, updated nor checked.
    let builds_here = screen.platform != Platform::MacOs;
    let card_work = builds.cards.iter().any(|card| {
        matches!(
            card.work,
            Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
        )
    });
    let busy = builds.busy || card_work;
    let changeable = builds_here && builds.unavailable.is_none() && !busy;
    let inside_sandbox = screen.platform == Platform::Linux && !screen.more.advanced.sandbox_off;
    let mut pick_rows: Vec<FileRowView> = Vec::new();
    let shown_cards: Vec<BuildCardView> = builds
        .cards
        .iter()
        .enumerate()
        .map(|(index, card)| {
            let consent = builds.consents.get(index).map_or("", String::as_str);
            let own = builds.own.get(&index);
            let mut title = String::new();
            let start = i32::try_from(pick_rows.len()).unwrap_or(i32::MAX);
            if let Some(choice) = own.and_then(|owner| owner.file_choice.as_ref()) {
                title = printable(&choice.title);
                pick_rows.extend(choice.rows.iter().map(|row| {
                    FileRowView {
                        name: printable(&row.name).into(),
                        size: words::build_install(BuildAct::Install, Some(row.size))
                            .strip_prefix("INSTALL ")
                            .unwrap_or_default()
                            .into(),
                    }
                }));
            } else if let Some(paths) = own.and_then(|owner| owner.program_choice.as_ref()) {
                pick_rows.extend(paths.iter().map(|path| FileRowView {
                    name: printable(path).into(),
                    size: SharedString::new(),
                }));
            }
            let count = i32::try_from(pick_rows.len()).unwrap_or(i32::MAX) - start;
            let (ask_title, ask_text) = if card.source == BuildSource::Own && card.ask_first {
                let repository = format!("https://{}/{}", card.line, card.name);
                (
                    printable(&words::add_build_title(&card.name)),
                    printable(&words::add_build_warning(&repository, inside_sandbox)),
                )
            } else {
                (String::new(), String::new())
            };
            let mut shown = build_card(card, consent, changeable, builds_here);
            shown.own_order = if card.source == BuildSource::Own {
                builds
                    .own
                    .keys()
                    .position(|&key| key == index)
                    .and_then(|order| i32::try_from(order).ok())
                    .unwrap_or(0)
            } else {
                -1
            };
            shown.pick_title = title.into();
            shown.pick_start = start;
            shown.pick_count = count;
            shown.other_file = own.is_some_and(|owner| owner.other_file);
            if let Some(owner) = own {
                shown.remove_title = printable(&owner.remove_title).into();
                shown.remove_text = printable(&owner.remove_text).into();
            }
            shown.ask_title = ask_title.into();
            shown.ask_text = ask_text.into();
            shown
        })
        .collect();
    let chosen = builds.chosen.min(builds.cards.len());
    let sheet_own = shown_cards
        .iter()
        .enumerate()
        .any(|(index, shown)| shown.own_order >= 0 && (shown.can_choose || index == chosen));
    replace(&view.get_cards(), shown_cards, |model| {
        view.set_cards(model);
    });
    replace(&view.get_pick_rows(), pick_rows, |model| {
        view.set_pick_rows(model);
    });
    view.set_own_here(builds_here);
    view.set_own_count(i32::try_from(builds.own.len()).unwrap_or(i32::MAX));
    view.set_add_open(builds.add.open);
    let from_screen = printable(&builds.add.link);
    if !builds.add.open {
        view.set_add_link(SharedString::new());
        view.set_add_link_seen(SharedString::new());
        view.set_add_refused(SharedString::new());
    } else if from_screen != view.get_add_link_seen().as_str() {
        view.set_add_link(from_screen.as_str().into());
        view.set_add_link_seen(from_screen.into());
        view.set_add_refused(printable(&builds.add.refused).into());
    } else if builds.add.refused.is_empty() {
        view.set_add_refused(SharedString::new());
    }
    let (add_title, add_text) = builds.add.question.as_ref().map_or(("", ""), |question| {
        (question.title.as_str(), question.text.as_str())
    });
    view.set_add_question_title(printable(add_title).into());
    view.set_add_question_text(printable(add_text).into());
    view.set_reveal(i32::try_from(builds.reveal).unwrap_or(i32::MAX));
    let reveal_card = builds
        .reveal_card
        .and_then(|index| i32::try_from(index).ok());
    view.set_reveal_card(reveal_card.unwrap_or(-1));
    view.set_tick(view.get_tick().wrapping_add(1));
    view.set_chosen(i32::try_from(chosen).unwrap_or(i32::MAX));
    view.set_sheet_own(sheet_own);
    view.set_chosen_name(printable(builds.chosen_missing.as_deref().unwrap_or("")).into());
    view.set_sheet(builds.sheet && builds_here);
    view.set_unavailable(text(builds.unavailable.as_deref()));
    view.set_unavailable_is_fault(screen.faults.builds);
    view.set_checking(builds.checking);
    view.set_checkable(
        builds_here
            && builds.cards.iter().any(|card| {
                card.source == BuildSource::Own || (card.source == BuildSource::Maker && !card.gray)
            }),
    );
    view.set_busy(busy);
    view.set_can_cancel_hidden(matches!(
        builds.hidden_work,
        Some(BuildWork::Starting | BuildWork::Installing(_))
    ));
    view.set_request_asking(screen.request.asking);
    let request_failed = screen
        .request
        .failed
        .map_or_else(SharedString::new, |site| words::request_failed(site).into());
    view.set_request_failed(request_failed);
}

fn build_card(
    card: &BuildCard,
    consent: &str,
    changeable: bool,
    builds_here: bool,
) -> BuildCardView {
    let (name, line) = match card.source {
        BuildSource::Official => (words::OFFICIAL_BUILD, ""),
        BuildSource::Own | BuildSource::Maker | BuildSource::Soon | BuildSource::Unlisted => {
            (card.name.as_str(), card.line.as_str())
        }
    };
    // larp's official release says nothing until its version is known; a "Soon" entry has none.
    let state = match (card.source, &card.version) {
        (BuildSource::Official | BuildSource::Soon, None) => String::new(),
        _ => words::build_state(card.version.as_deref(), card.installed),
    };
    let newer = card
        .offer
        .as_ref()
        .map(|offer| offer.version.as_str())
        .filter(|&version| card.version.as_deref() != Some(version));
    let (note, note_calm) = card
        .offer
        .as_ref()
        .filter(|_| card.installed)
        .map_or(("", true), words::build_offer_note);
    let installing = matches!(
        card.work,
        Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
    );
    // A damaged installation offers a fresh install to repair it, never a build whose maker
    // changed the file under its version. A gray card's only act is TRY ANYWAY.
    let repair = card.installed && card.offer.as_ref().is_some_and(|offer| offer.repair);
    let install = if card.gray || !builds_here {
        None
    } else {
        match (card.source, &card.offer, card.installed) {
            (BuildSource::Maker | BuildSource::Own, _, _) if installing => None,
            (BuildSource::Maker | BuildSource::Own, Some(offer), _) if repair => {
                Some((BuildAct::Repair, Some(offer.size)))
            }
            (BuildSource::Maker | BuildSource::Own, Some(offer), true) => {
                Some((BuildAct::Update, Some(offer.size)))
            }
            (BuildSource::Maker | BuildSource::Own, Some(offer), false) => {
                Some((BuildAct::Install, Some(offer.size)))
            }
            (BuildSource::Maker, None, false) => Some((BuildAct::Install, None)),
            (BuildSource::Maker, None, true)
            | (BuildSource::Own, None, _)
            | (BuildSource::Official | BuildSource::Soon | BuildSource::Unlisted, ..) => None,
        }
    };
    let progress = match card.work {
        Some(BuildWork::Installing(Progress::Active { done, total })) if total > 0 => {
            f32::from(words::share_percent(done, total)) / 100.0
        }
        _ => -1.0,
    };
    BuildCardView {
        id: match &card.id {
            BuildRef::Official => SharedString::new(),
            BuildRef::Id(id) => id.as_str().into(),
        },
        official: card.id == BuildRef::Official,
        consent: consent.into(),
        name: printable(name).into(),
        line: printable(line).into(),
        version: text(card.version.as_deref()),
        checked: card.source == BuildSource::Official,
        state: printable(&state).into(),
        newer: text(newer),
        note: note.into(),
        note_calm,
        damaged: repair,
        can_choose: card.can_start() && !installing && builds_here,
        install: install.map_or_else(SharedString::new, |(act, size)| {
            words::build_install(act, size).into()
        }),
        install_name: install.map_or_else(SharedString::new, |(act, _)| {
            printable(&words::build_install_name(act, name)).into()
        }),
        ask_first: card.ask_first,
        removable: builds_here
            && !installing
            && match card.source {
                BuildSource::Own => true,
                BuildSource::Maker | BuildSource::Unlisted => card.installed,
                BuildSource::Official | BuildSource::Soon => false,
            },
        changeable: changeable && card.work.is_none_or(|work| work == BuildWork::LookingUp),
        looking: card.work == Some(BuildWork::LookingUp),
        work: card.work.map_or_else(SharedString::new, |work| {
            words::build_work_of(work, card.offer.as_ref().map(|offer| offer.size)).into()
        }),
        progress,
        can_cancel: matches!(
            card.work,
            Some(BuildWork::Starting | BuildWork::Installing(_))
        ),
        problem: text(card.problem.as_deref()),
        gray: card.gray,
        soon: card.source == BuildSource::Soon,
        reason: printable(&card.reason).into(),
        sentence: printable(&card.sentence).into(),
        own_order: -1,
        pick_title: SharedString::new(),
        pick_start: 0,
        pick_count: 0,
        other_file: false,
        remove_title: SharedString::new(),
        remove_text: SharedString::new(),
        ask_title: SharedString::new(),
        ask_text: SharedString::new(),
    }
}

fn show_own_question(window: &AppWindow, screen: &Screen) {
    let question = window.global::<Question<'_>>();
    let open = screen.page == Page::Builds
        && screen.builds.add.open
        && screen.builds.add.question.is_some();
    if open && question.get_asking() == Asking::Nothing {
        question.invoke_ask(Asking::AddBuild);
    } else if !open && question.get_asking() == Asking::AddBuild {
        question.set_asking(Asking::Nothing);
    }
}

/// Asks whether to play the chosen build although the list calls its version broken, once for each
/// press of Play. The answer goes the way of `TRY ANYWAY`'s.
fn show_broken_question(window: &AppWindow, screen: &Screen) {
    let view = window.global::<BuildsView<'_>>();
    let builds = &screen.builds;
    let asked = i32::try_from(builds.broken_asked).unwrap_or(i32::MAX);
    if view.get_broken_seen() == asked {
        return;
    }
    view.set_broken_seen(asked);
    let question = window.global::<Question<'_>>();
    let consent = builds.consents.get(builds.chosen);
    if let Some((card, consent)) = builds.cards.get(builds.chosen).zip(consent)
        && let BuildRef::Id(id) = &card.id
        && question.get_asking() == Asking::Nothing
    {
        question.set_build_official(false);
        question.set_build_id(id.into());
        question.set_build_name(printable(&card.name).into());
        question.set_build_consent(consent.into());
        question.set_build_reason(printable(&card.reason).into());
        question.invoke_ask(Asking::PlayBroken);
    }
}

/// Puts the sentence of a change that could not be saved beside its control.
fn show_unsaved(view: &SettingsView<'_>, screen: &Screen) {
    let (spot, row) = match screen.more.unsaved {
        Some(Spot::ProtonVersion) => (SpotView::ProtonVersion, 0),
        Some(Spot::Switch(ProtonSwitch::RawInput)) => (SpotView::RawInput, 0),
        Some(Spot::Switch(ProtonSwitch::NoFrame)) => (SpotView::NoFrame, 0),
        Some(Spot::Switch(ProtonSwitch::Hdr)) => (SpotView::Hdr, 0),
        Some(Spot::Switch(ProtonSwitch::Ntsync)) => (SpotView::Ntsync, 0),
        Some(Spot::Variables) => (SpotView::Variables, 0),
        Some(Spot::ExtraFolders) => (SpotView::ExtraFolders, 0),
        Some(Spot::Writable(index)) => (SpotView::Writable, i32::try_from(index).unwrap_or(-1)),
        Some(Spot::DailyCheck) => (SpotView::Daily, 0),
        Some(Spot::Sandbox) => (SpotView::Sandbox, 0),
        Some(Spot::ListsOff) => (SpotView::ListsOff, 0),
        Some(Spot::Preset) => (SpotView::Preset, 0),
        Some(Spot::InterfaceSize) => (SpotView::InterfaceSize, 0),
        Some(Spot::StartMaximized) => (SpotView::StartMaximized, 0),
        // Each section has one, under its own title.
        Some(Spot::Recommended(section)) => {
            view.set_unsaved_section(section_view(section));
            (SpotView::Recommended, 0)
        }
        // A Graphics row's sentence is put beside it with its row, and the Sources page puts its
        // own beside its controls.
        None | Some(Spot::Graphics(_) | Spot::SourcePart(_) | Spot::SourceHosts) => {
            (SpotView::None, 0)
        }
    };
    view.set_unsaved(words::NOT_SAVED.into());
    view.set_unsaved_at(spot);
    view.set_unsaved_row(row);
}

fn show_more(view: &SettingsView<'_>, screen: &Screen) {
    let more = &screen.more;
    // The one system whose sandbox shows the game extra folders.
    let sandboxed = screen.platform == Platform::Linux;
    let runs = matches!(screen.stage, Stage::Running(_));
    let proton = &more.proton;
    replace(
        &view.get_builds(),
        proton
            .builds
            .iter()
            .map(|build| printable(&words::proton_build_label(&build.name, build.untested)).into())
            .collect(),
        |model| view.set_builds(model),
    );
    let chosen = proton.chosen.min(proton.builds.len().saturating_sub(1));
    view.set_build(i32::try_from(chosen).unwrap_or(0));
    view.set_build_refused(
        proton
            .builds
            .get(chosen)
            .and_then(|build| build.refused.as_deref())
            .map_or_else(SharedString::new, |refused| printable(refused).into()),
    );
    let on = |switch| proton.on.contains(&switch);
    view.set_raw_input(on(ProtonSwitch::RawInput));
    view.set_no_frame(on(ProtonSwitch::NoFrame));
    view.set_hdr(on(ProtonSwitch::Hdr));
    view.set_ntsync(on(ProtonSwitch::Ntsync));
    replace(
        &view.get_variables(),
        proton
            .variables
            .iter()
            .map(|variable| VariableView {
                name: printable(&variable.name).into(),
                value: printable(&variable.value).into(),
                line: printable(&variable.line).into(),
                dimmed: variable.dimmed,
            })
            .collect(),
        |model| view.set_variables(model),
    );
    view.set_proton_changed(proton.changed);
    view.set_tools_unavailable(text(proton.unavailable.as_deref()));
    view.set_reset_done(text(proton.reset_done.as_deref()));
    view.set_reset_failure(text(proton.reset_failure.as_deref()));
    view.set_winecfg_failure(text(proton.winecfg_failure.as_deref()));

    let folders = &more.folders;
    view.set_data_folder(
        folders
            .data_folder
            .as_deref()
            .map_or_else(SharedString::new, |path| {
                printable(&path.to_string_lossy()).into()
            }),
    );
    view.set_data_folder_problem(text(folders.data_folder_problem.as_deref()));
    // Without the sandbox the game writes everywhere, whatever a folder's switch says.
    let sandbox_off = more.advanced.sandbox_off;
    let given = screen.given.as_ref();
    replace(
        &view.get_extra(),
        folders
            .extra
            .iter()
            .filter(|_| sandboxed)
            .map(|folder| {
                let writable = folder.writable || sandbox_off;
                FolderView {
                    path: printable(&folder.path.to_string_lossy()).into(),
                    writable,
                    tip: words::folder_tip(&folder.path, folder.writable, sandbox_off, given)
                        .into(),
                    fixed: sandbox_off,
                    next_start: given
                        .is_some_and(|given| given.writes(&folder.path) != Some(writable)),
                    problem: text(folder.problem.as_deref()),
                }
            })
            .collect(),
        |model| view.set_extra(model),
    );
    view.set_folders_changed(folders.changed);
    view.set_typing(match folders.typing {
        None => FolderBoxView::None,
        Some((FolderBox::Data, _)) => FolderBoxView::Data,
        Some((FolderBox::Extra, _)) => FolderBoxView::Extra,
    });
    view.set_typing_note(text(folders.typing.as_ref().map(|(_, why)| why.as_str())));

    view.set_launcher_version(printable(&more.updates.launcher).into());
    view.set_daily(more.updates.daily);
    view.set_updates_changed(more.updates.changed);
    view.set_sources_changed(more.sources.changed);

    // The Graphics page: a changed row says beside it why its last change could not be saved.
    let unsaved_row = match more.unsaved {
        Some(Spot::Graphics(row)) => Some(row),
        _ => None,
    };
    // Every row belongs to the group of the last heading over it.
    let mut group = "";
    let rows: Vec<GraphicsRowView> =
        more.graphics
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                if row.kind == GraphicsKind::Heading {
                    group = &row.group;
                }
                let mut problem = row.problem.clone().unwrap_or_default();
                if unsaved_row == Some(index) {
                    problem = if problem.is_empty() {
                        words::NOT_SAVED.to_owned()
                    } else {
                        format!("{problem}\n{}", words::NOT_SAVED)
                    };
                }
                let last = row.kind == GraphicsKind::CustomAdd
                    || more.graphics.rows.get(index + 1).is_none_or(|next| {
                        !matches!(
                            next.kind,
                            GraphicsKind::Option | GraphicsKind::Custom | GraphicsKind::CustomAdd
                        )
                    });
                GraphicsRowView {
                    kind: match row.kind {
                        GraphicsKind::Heading => GraphicsRowKind::Heading,
                        GraphicsKind::Option => GraphicsRowKind::Option,
                        GraphicsKind::Custom => GraphicsRowKind::Custom,
                        GraphicsKind::CustomAdd => GraphicsRowKind::CustomAdd,
                    },
                    label: printable(&row.label).into(),
                    group: printable(group).into(),
                    tip: printable(&row.tip).into(),
                    source_tip: printable(&row.source_tip).into(),
                    description: printable(&row.description).into(),
                    source: match row.source {
                        Some(Source::Larp) => SourceView::Larp,
                        Some(Source::Measured) => SourceView::Measured,
                        Some(Source::Person) => SourceView::Person,
                        Some(Source::Own) => SourceView::Own,
                        None
                        | Some(
                            Source::Sixstar | Source::Default | Source::Proton | Source::LarpMenu,
                        ) => SourceView::None,
                    },
                    next_start: row.next_start && runs,
                    problem: printable_lines(&problem).into(),
                    name: printable(&row.name).into(),
                    control: match row.control {
                        GraphicsControl::None => GraphicsControlKind::None,
                        GraphicsControl::Switch => GraphicsControlKind::Switch,
                        GraphicsControl::Picker => GraphicsControlKind::Picker,
                        GraphicsControl::Slider => GraphicsControlKind::Slider,
                        GraphicsControl::Button => GraphicsControlKind::Button,
                    },
                    value: printable(&row.value).into(),
                    choices: ModelRc::new(VecModel::from(
                        row.choices
                            .iter()
                            .map(|choice| printable(choice).into())
                            .collect::<Vec<SharedString>>(),
                    )),
                    chosen: i32::try_from(row.chosen).unwrap_or(0),
                    pick_table: ModelRc::new(VecModel::from(
                        row.pick_table
                            .iter()
                            .map(|stop| printable(stop).into())
                            .collect::<Vec<SharedString>>(),
                    )),
                    handle: if row.handle_position < 0 {
                        -1.0
                    } else {
                        row.handle_position as f32 / 1000.0
                    },
                    on: row.on,
                    on_value: printable(&row.on_value).into(),
                    off_value: printable(&row.off_value).into(),
                    changed: row.changed,
                    undo: row.undo,
                    proton: row.proton,
                    dimmed: row.dimmed,
                    left_out: printable(&row.left_out.clone().unwrap_or_default()).into(),
                    remove: row.remove,
                    last,
                    next_focus: row.next_focus,
                    prev_focus: row.prev_focus,
                }
            })
            .collect();
    replace(&view.get_graphics_rows(), rows, |model| {
        view.set_graphics_rows(model);
    });
    // Each group once, at the first of its headings.
    let mut groups: Vec<SettingGroupView> = Vec::new();
    for (index, row) in more.graphics.rows.iter().enumerate() {
        if row.kind == GraphicsKind::Heading
            && groups.last().is_none_or(|group| group.name != row.group)
        {
            groups.push(SettingGroupView {
                name: printable(&row.group).into(),
                row: i32::try_from(index).unwrap_or(0),
            });
        }
    }
    replace(&view.get_graphics_groups(), groups, |model| {
        view.set_graphics_groups(model);
    });
    // One text for each column, a value to a line: its widest line is the column's width.
    let column = |values: &[String]| -> SharedString {
        let lines: Vec<String> = values.iter().map(|value| printable(value)).collect();
        lines.join("\n").into()
    };
    replace(
        &view.get_graphics_values(),
        vec![
            column(&more.graphics.picker_values),
            column(&more.graphics.slider_values),
        ],
        |model| view.set_graphics_values(model),
    );
    view.set_graphics_changed(more.graphics.changed);
    let graphics = &more.graphics;
    view.set_graphics_own(graphics.own.is_some());
    view.set_graphics_has_changes(graphics.has_changes);
    view.set_graphics_locked(graphics.locked);
    view.set_own_preset_name(text(graphics.own.as_deref()));
    let (form, form_name, form_problem) = match &graphics.form {
        None => (PresetFormKind::None, String::new(), String::new()),
        Some(GraphicsForm::Save { refused }) => (
            PresetFormKind::Save,
            String::new(),
            refused.clone().unwrap_or_default(),
        ),
        Some(GraphicsForm::Rename { from, refused }) => (
            PresetFormKind::Rename,
            from.clone(),
            refused.clone().unwrap_or_default(),
        ),
        Some(GraphicsForm::ExportPath { why }) => {
            (PresetFormKind::ExportPath, String::new(), why.clone())
        }
        Some(GraphicsForm::ImportPath { why }) => {
            (PresetFormKind::ImportPath, String::new(), why.clone())
        }
    };
    view.set_graphics_form(form);
    view.set_graphics_form_name(printable(&form_name).into());
    view.set_graphics_form_problem(printable(&form_problem).into());
    view.set_graphics_notice(text(
        graphics.notice.as_ref().map(|notice| notice.text.as_str()),
    ));
    view.set_graphics_notice_failed(graphics.notice.as_ref().is_some_and(|notice| notice.failed));
    view.set_graphics_reveal_row(
        graphics
            .reveal
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1),
    );
    view.set_graphics_reveal_serial(i32::try_from(graphics.reveal_serial).unwrap_or(i32::MAX));
    view.set_graphics_add_row(
        graphics
            .custom_add_row
            .and_then(|row| i32::try_from(row).ok())
            .unwrap_or(-1),
    );

    let advanced = &more.advanced;
    view.set_sandbox_off(advanced.sandbox_off);
    view.set_sandbox_tip(words::sandbox_tip(screen.fence()).into());
    view.set_lists_off(advanced.lists_off);
    view.set_safety_changed(advanced.changed);

    // The window itself shows the interface sizes on offer and the one drawn: its display has a
    // say in both.
    let window = &more.window;
    view.set_start_maximized(window.start_maximized);
    view.set_launcher_changed(window.changed);
}

pub(super) fn text(text: Option<&str>) -> SharedString {
    text.map_or_else(SharedString::new, |text| printable(text).into())
}

/// The build an action from the window names: larp's official release, or the build by its id.
fn build_ref(official: bool, id: &str) -> BuildRef {
    if official {
        BuildRef::Official
    } else {
        BuildRef::Id(id.to_owned())
    }
}

fn section_view(section: Section) -> SectionView {
    match section {
        Section::Graphics => SectionView::Graphics,
        Section::Proton => SectionView::Proton,
        Section::Safety => SectionView::Safety,
        Section::Storage => SectionView::Storage,
        Section::Folders => SectionView::Folders,
        Section::Updates => SectionView::Updates,
        Section::Sources => SectionView::Sources,
        Section::Launcher => SectionView::Launcher,
    }
}

fn section(view: SectionView) -> Section {
    match view {
        SectionView::Graphics => Section::Graphics,
        SectionView::Proton => Section::Proton,
        SectionView::Safety => Section::Safety,
        SectionView::Storage => Section::Storage,
        SectionView::Folders => Section::Folders,
        SectionView::Updates => Section::Updates,
        SectionView::Sources => Section::Sources,
        SectionView::Launcher => Section::Launcher,
    }
}

fn folder_box(view: FolderBoxView) -> Option<FolderBox> {
    match view {
        FolderBoxView::None => None,
        FolderBoxView::Data => Some(FolderBox::Data),
        FolderBoxView::Extra => Some(FolderBox::Extra),
    }
}

/// Calls `report` for everything a person does on these pages.
pub(super) fn on_event(window: &AppWindow, report: &Rc<dyn Fn(Event)>) {
    super::saves::on_event(window, report);
    super::storage::on_event(window, report);
    super::steam::on_event(window, report);
    super::sources::on_event(window, report);
    super::updates::on_event(window, report);
    super::history::on_event(window, report);
    let view = window.global::<SettingsView<'_>>();
    let with = |make: fn() -> Event| {
        let report = Rc::clone(report);
        move || report(make())
    };
    let index = |make: fn(usize) -> Event| {
        let report = Rc::clone(report);
        move |index: i32| {
            if let Ok(index) = usize::try_from(index) {
                report(make(index));
            }
        }
    };

    mods::connect(window, report);
    let builds = window.global::<BuildsView<'_>>();
    builds.on_choose({
        let report = Rc::clone(report);
        move |official, id| report(Event::ChooseBuild(build_ref(official, &id)))
    });
    builds.on_install({
        let report = Rc::clone(report);
        move |official, id, consent, warned| {
            report(Event::InstallBuild(
                build_ref(official, &id),
                consent.to_string(),
                warned,
            ));
        }
    });
    builds.on_try_anyway({
        let report = Rc::clone(report);
        move |official, id, consent| {
            report(Event::TryBuild(
                build_ref(official, &id),
                consent.to_string(),
            ));
        }
    });
    builds.on_remove({
        let report = Rc::clone(report);
        move |official, id, consent| {
            report(Event::RemoveBuild(
                build_ref(official, &id),
                consent.to_string(),
            ));
        }
    });
    builds.on_check(with(|| Event::CheckBuilds));
    builds.on_cancel(with(|| Event::CancelBuild));
    builds.on_open_sheet(with(|| Event::OpenBuildSheet));
    builds.on_close_sheet(with(|| Event::CloseBuildSheet));
    builds.on_manage(with(|| Event::OpenBuilds));
    builds.on_request(with(|| Event::RequestBuild));
    builds.on_open_add_build(with(|| Event::OpenAddBuild));
    builds.on_close_add_build(with(|| Event::CloseAddBuild));
    builds.on_add_own_build({
        let report = Rc::clone(report);
        move |text| report(Event::AddOwnBuild(text.to_string()))
    });
    builds.on_answer_add_build({
        let report = Rc::clone(report);
        move |yes| report(Event::AnswerAddBuild(yes))
    });
    builds.on_pick_own_file({
        let report = Rc::clone(report);
        move |id, name| report(Event::PickOwnFile(build_ref(false, &id), name.to_string()))
    });
    builds.on_other_own_file({
        let report = Rc::clone(report);
        move |id| report(Event::OtherOwnFile(build_ref(false, &id)))
    });
    builds.on_pick_own_program({
        let report = Rc::clone(report);
        move |id, path| {
            report(Event::PickOwnProgram(
                build_ref(false, &id),
                path.to_string(),
            ))
        }
    });
    builds.on_confirm_own_build({
        let report = Rc::clone(report);
        move |id, consent| {
            report(Event::ConfirmOwnBuild(
                build_ref(false, &id),
                consent.to_string(),
            ));
        }
    });

    // A chooser reply can already be queued ahead of the worker's next screen.
    let leave = |event: Event| {
        let window = window.as_weak();
        let report = Rc::clone(report);
        move || {
            if let Some(window) = window.upgrade() {
                window
                    .global::<crate::markup::Question<'_>>()
                    .invoke_discard_selection();
            }
            report(event.clone());
        }
    };
    view.on_back(leave(Event::Back));
    view.on_open_builds(leave(Event::OpenBuilds));
    view.on_open_mods(with(|| Event::OpenMods));
    view.on_open_saves(leave(Event::OpenSaves));
    view.on_open_settings(leave(Event::OpenSettings));
    view.on_open_logs(with(|| Event::OpenLogs));
    view.on_open_winecfg(with(|| Event::OpenWinecfg));
    view.on_reset_windows_folder(with(|| Event::ResetWindowsFolder));
    view.on_choose_data_folder(with(|| Event::ChooseDataFolder));
    view.on_add_extra_folder(with(|| Event::AddExtraFolder));
    view.on_typed_folder({
        let report = Rc::clone(report);
        move |folder, path| {
            if let Some(folder) = folder_box(folder) {
                report(Event::TypedFolder(folder, PathBuf::from(path.as_str())));
            }
        }
    });
    view.on_stop_typing_folder({
        let report = Rc::clone(report);
        move |folder| {
            if let Some(folder) = folder_box(folder) {
                report(Event::StopTypingFolder(folder));
            }
        }
    });
    view.on_pick_build(index(Event::PickProton));
    view.on_remove_variable(index(Event::RemoveVariable));
    view.on_remove_extra_folder(index(Event::RemoveExtraFolder));
    view.on_pick_interface_size(index(Event::InterfaceSize));
    view.on_start_maximized_switched({
        let report = Rc::clone(report);
        move |on| report(Event::StartMaximized(on))
    });
    view.on_show_section({
        let report = Rc::clone(report);
        move |shown| report(Event::ShowSection(section(shown)))
    });
    view.on_recommended({
        let report = Rc::clone(report);
        move |shown| report(Event::Recommended(section(shown)))
    });
    view.on_proton_switch({
        let report = Rc::clone(report);
        move |which, on| {
            let switch = usize::try_from(which)
                .ok()
                .and_then(|which| ProtonSwitch::ALL.get(which).copied());
            if let Some(switch) = switch {
                report(Event::ProtonSwitch(switch, on));
            }
        }
    });
    view.on_extra_writable({
        let report = Rc::clone(report);
        move |index, on| {
            if let Ok(index) = usize::try_from(index) {
                report(Event::ExtraWritable(index, on));
            }
        }
    });
    view.on_daily_check({
        let report = Rc::clone(report);
        move |on| report(Event::DailyCheck(on))
    });
    view.on_sandbox_off_asked({
        let report = Rc::clone(report);
        move |off| report(Event::SandboxOff(off))
    });
    view.on_set_graphics({
        let report = Rc::clone(report);
        move |name, value| report(Event::SetGraphics(name.to_string(), value.to_string()))
    });
    view.on_undo_graphics({
        let report = Rc::clone(report);
        move |name| report(Event::UndoGraphics(name.to_string()))
    });
    view.on_save_as_preset(with(|| Event::OpenSavePreset));
    view.on_open_rename_preset(with(|| Event::OpenRenamePreset));
    view.on_update_preset(with(|| Event::UpdatePreset));
    view.on_preset_edited(with(|| Event::PresetNameEdited));
    view.on_submit_preset({
        let report = Rc::clone(report);
        move |name| report(Event::SubmitPreset(name.to_string()))
    });
    view.on_close_preset_form(with(|| Event::ClosePresetForm));
    view.on_delete_preset({
        let report = Rc::clone(report);
        move |name| report(Event::DeletePreset(name.to_string()))
    });
    view.on_export_settings(with(|| Event::Export));
    view.on_import_settings(with(|| Event::Import));
    view.on_export_path({
        let report = Rc::clone(report);
        move |text| report(Event::ExportPath(text.to_string()))
    });
    view.on_import_path({
        let report = Rc::clone(report);
        move |text| report(Event::ImportPath(text.to_string()))
    });
    view.on_keep_changes(with(|| Event::KeepChanges));
    view.on_restore_changes(with(|| Event::RestoreChanges));
    view.on_dismiss_changes(with(|| Event::DismissChanges));
    view.on_add_variable({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move |name, value| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let view = window.global::<SettingsView<'_>>();
            let lists_off = view.get_lists_off();
            let (name, value) = if lists_off {
                (name.as_str(), value.as_str())
            } else {
                (name.trim(), value.trim())
            };
            if name.is_empty() {
                return;
            }
            match lists::variable_stored_name(name, value, lists_off) {
                Ok(_) => {
                    view.set_name_refused(SharedString::new());
                    view.set_value_refused(SharedString::new());
                    view.set_adding_variable(false);
                    report(Event::AddVariable(Variable {
                        name: name.to_owned(),
                        value: value.to_owned(),
                    }));
                }
                Err((field, refusal)) => {
                    let (name_refused, value_refused) = match field {
                        RefusalField::Name => (refusal, String::new()),
                        RefusalField::Value => (String::new(), refusal),
                    };
                    view.set_name_refused(name_refused.into());
                    view.set_value_refused(value_refused.into());
                }
            }
        }
    });
    view.on_lists_off_asked({
        let report = Rc::clone(report);
        move |off| report(Event::ListsOff(off))
    });
    view.on_add_setting({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move |file, name, value| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let view = window.global::<SettingsView<'_>>();
            let Some(file) = usize::try_from(file).ok().and_then(SettingFile::from_index) else {
                return;
            };
            let lists_off = view.get_lists_off();
            match lists::setting_entry(name.as_str(), value.as_str(), file.destination(), lists_off)
            {
                Ok(_) => {
                    view.set_setting_refused(SharedString::new());
                    view.set_adding_setting(false);
                    report(Event::AddCustomSetting(
                        file,
                        name.to_string(),
                        value.to_string(),
                    ));
                }
                Err(refusal) => {
                    view.set_setting_refused(refusal.into());
                }
            }
        }
    });
    view.on_set_setting_value({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move |name, value| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let view = window.global::<SettingsView<'_>>();
            let lists_off = view.get_lists_off();
            match lists::custom_value_entry(name.as_str(), value.as_str(), lists_off) {
                Ok(()) => {
                    view.set_setting_row_refused_name(SharedString::new());
                    view.set_setting_row_refused_text(SharedString::new());
                    report(Event::SetGraphics(name.to_string(), value.to_string()));
                }
                Err(refusal) => {
                    view.set_setting_row_refused_name(name);
                    view.set_setting_row_refused_text(refusal.into());
                }
            }
        }
    });
    view.on_remove_setting({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move |name| {
            if let Some(window) = window.upgrade() {
                let view = window.global::<SettingsView<'_>>();
                view.set_setting_row_refused_name(SharedString::new());
                view.set_setting_row_refused_text(SharedString::new());
            }
            report(Event::RemoveCustomSetting(name.to_string()));
        }
    });
}
