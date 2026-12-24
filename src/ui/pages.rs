//! Puts the place in front, the builds, Settings and Logs into the markup, and turns what the
//! markup reports there and in the rail into [`Event`]s.

mod mods;

use std::any::Any;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, VecModel};

use crate::engine::update::LauncherOffer;
use crate::markup::{
    AppWindow, BuildCardView, BuildsView, ChangedRowView, FolderBoxView, FolderView,
    GraphicsControlKind, GraphicsRowKind, GraphicsRowView, LauncherOfferView, PageView, PartView,
    PresetFormKind, RunView, SectionView, SettingsView, SourcesView, SpotView, VariableView,
};
use crate::ui::launcher::lists::{self, RefusalField};
use crate::ui::screen::{
    BuildCard, BuildRef, BuildSource, BuildWork, Builds, ChangesQuestion, Event, FolderBox,
    GraphicsControl, GraphicsForm, GraphicsKind, LauncherAction, LogLines, LogText, Logs, More,
    NewLauncher, Page, Platform, Progress, ProtonSwitch, Screen, Section, SettingFile, Spot,
    Variable,
};
use crate::ui::view::{log_line, printable, printable_lines, replace};
use crate::ui::words;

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
    show_builds(
        &window.global::<BuildsView<'_>>(),
        &screen.builds,
        screen.platform,
    );
    let previous_folder = view.get_data_folder();
    show_more(&view, &screen.more, screen.platform == Platform::Linux);
    mods::display(window, screen, view.get_data_folder() != previous_folder);
    show_unsaved(&view, screen);
    show_changes(&view, &screen.changes);
    show_logs(&view, &screen.logs, SystemTime::now());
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

/// The rows of the rail and of the list of Settings: those of the places that are here, on this
/// system.
fn show_places(view: &SettingsView<'_>, screen: &Screen) {
    // Mods load beside the build Linux prepares for each start; no other system prepares one.
    view.set_mods_here(Page::Mods.is_here() && screen.platform == Platform::Linux);
    // macOS starts no game yet, so there are no saves to look after.
    view.set_saves_here(Page::Saves.is_here() && screen.platform != Platform::MacOs);
    let sandboxed = screen.platform == Platform::Linux;
    let has_controls = |section| match section {
        // Linux's alone: the Proton page. Advanced holds the lists switch everywhere, and the
        // sandbox's own switch on Linux alone.
        Section::Proton => sandboxed,
        // Their engines are made for Linux and Windows alone.
        Section::Storage | Section::AddToSteam => screen.platform != Platform::MacOs,
        _ => true,
    };
    let parts = |sections: &[Section]| -> Vec<PartView> {
        sections
            .iter()
            .filter(|&&section| Page::Settings(section).is_here() && has_controls(section))
            .map(|&section| PartView {
                name: words::section(section).into(),
                section: section_view(section),
            })
            .collect()
    };
    let (window, game): (Vec<Section>, Vec<Section>) = Section::ALL
        .into_iter()
        .partition(|section| section.is_of_the_window());
    replace(&view.get_game_parts(), parts(&game), |model| {
        view.set_game_parts(model);
    });
    replace(&view.get_window_parts(), parts(&window), |model| {
        view.set_window_parts(model);
    });
}

/// The builds on Play's cards, in the build sheet and on the Builds page. One install or removal
/// at a time: while one is under way, no other can be asked for.
fn show_builds(view: &BuildsView<'_>, builds: &Builds, platform: Platform) {
    let card_work = builds.cards.iter().any(|card| {
        matches!(
            card.work,
            Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
        )
    });
    let busy = builds.busy || card_work;
    let changeable = builds.unavailable.is_none() && !busy;
    replace(
        &view.get_cards(),
        builds
            .cards
            .iter()
            .enumerate()
            .map(|(index, card)| {
                let consent = builds.consents.get(index).map_or("", String::as_str);
                let selectable = match platform {
                    Platform::Linux => true,
                    Platform::Windows => {
                        changeable && builds.chosen != 0 && card.id == BuildRef::Official
                    }
                    Platform::MacOs => false,
                };
                build_card(card, consent, changeable, selectable)
            })
            .collect(),
        |model| view.set_cards(model),
    );
    let chosen = builds.chosen.min(builds.cards.len().saturating_sub(1));
    view.set_chosen(i32::try_from(chosen).unwrap_or(0));
    view.set_sheet(builds.sheet);
    view.set_unavailable(text(builds.unavailable.as_deref()));
    view.set_checking(builds.checking);
    view.set_checkable(builds.cards.iter().any(|card| {
        card.source == BuildSource::Maker || (card.source == BuildSource::Link && !card.ask_first)
    }));
    view.set_busy(busy);
    view.set_can_cancel_hidden(matches!(
        builds.hidden_work,
        Some(BuildWork::Starting | BuildWork::Installing(_))
    ));
}

fn build_card(
    card: &BuildCard,
    consent: &str,
    changeable: bool,
    selectable: bool,
) -> BuildCardView {
    let (name, line) = match card.source {
        BuildSource::Official => (words::OFFICIAL_BUILD, words::OFFICIAL_LINE),
        BuildSource::Link | BuildSource::Maker | BuildSource::Unlisted => {
            (card.name.as_str(), card.line.as_str())
        }
    };
    // larp's official release says nothing until its version is known.
    let state = match (card.source, &card.version) {
        (BuildSource::Official, None) => String::new(),
        _ => words::build_state(card.version.as_deref(), card.installed),
    };
    let detail = match &card.offer {
        Some(offer) if card.installed => words::build_state_with_offer(&state, offer),
        Some(offer) => words::build_state(Some(&offer.version), false),
        None => state.clone(),
    };
    let installing = matches!(
        card.work,
        Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
    );
    // A damaged installation offers a fresh install to repair it, never a build whose maker
    // changed the file under its version.
    let repair = card.installed && card.offer.as_ref().is_some_and(|offer| offer.repair);
    let install = match (card.source, &card.offer, card.installed) {
        (BuildSource::Maker | BuildSource::Link, _, _) if installing => None,
        (BuildSource::Maker | BuildSource::Link, Some(offer), _) if repair => {
            Some((false, Some(offer.size)))
        }
        (BuildSource::Maker | BuildSource::Link, Some(offer), installed) => {
            Some((installed, Some(offer.size)))
        }
        (BuildSource::Maker, None, false) => Some((false, None)),
        (BuildSource::Maker, None, true)
        | (BuildSource::Link, None, _)
        | (BuildSource::Official | BuildSource::Unlisted, ..) => None,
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
        state: printable(&state).into(),
        detail: printable(&detail).into(),
        can_choose: card.can_start() && !installing && selectable,
        install: install.map_or_else(SharedString::new, |(update, size)| {
            words::build_install(update, size).into()
        }),
        install_name: install.map_or_else(SharedString::new, |(update, _)| {
            printable(&words::build_install_name(update, name)).into()
        }),
        ask_first: card.ask_first,
        removable: matches!(
            card.source,
            BuildSource::Link | BuildSource::Maker | BuildSource::Unlisted
        ) && card.installed
            && !installing,
        changeable: changeable && card.work.is_none_or(|work| work == BuildWork::LookingUp),
        work: card
            .work
            .map_or_else(SharedString::new, |work| words::build_work(work).into()),
        progress,
        can_cancel: matches!(
            card.work,
            Some(BuildWork::Starting | BuildWork::Installing(_))
        ),
        problem: text(card.problem.as_deref()),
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
        // Every section has one: the one of the section in front.
        Some(Spot::Recommended(section)) if screen.page == Page::Settings(section) => {
            (SpotView::Recommended, 0)
        }
        // A Graphics row's sentence is put beside it with its row, and the Sources page puts its
        // own beside its controls.
        None
        | Some(
            Spot::Graphics(_)
            | Spot::Recommended(_)
            | Spot::LarpSource
            | Spot::SourcePart(_)
            | Spot::SourceHosts,
        ) => (SpotView::None, 0),
    };
    view.set_unsaved(words::NOT_SAVED.into());
    view.set_unsaved_at(spot);
    view.set_unsaved_row(row);
}

/// The newer launcher on the Updates page.
fn show_new_launcher(view: &SettingsView<'_>, launcher: Option<&NewLauncher>) {
    let (action, name, cancels, relaunches) = match launcher.map(|launcher| &launcher.action) {
        None | Some(LauncherAction::None) => (SharedString::new(), "", false, false),
        Some(LauncherAction::Get(offer)) => {
            view.set_new_launcher_offer(offer_view(offer));
            (
                words::download(offer.size).into(),
                words::DOWNLOAD_NAME,
                false,
                false,
            )
        }
        Some(LauncherAction::Cancel) => ("CANCEL".into(), words::CANCEL_DOWNLOAD_NAME, true, false),
        Some(LauncherAction::Relaunch) => {
            (words::RELAUNCH.into(), words::RELAUNCH_NAME, false, true)
        }
    };
    view.set_new_launcher(text(launcher.map(|launcher| launcher.sentence.as_str())));
    view.set_new_launcher_line(text(launcher.and_then(|launcher| launcher.line.as_deref())));
    view.set_new_launcher_failed(launcher.is_some_and(|launcher| launcher.failed));
    view.set_new_launcher_action(action);
    view.set_new_launcher_name(name.into());
    view.set_new_launcher_cancels(cancels);
    view.set_new_launcher_relaunches(relaunches);
    view.set_new_launcher_enabled(launcher.is_none_or(|launcher| launcher.enabled));
}

fn offer_view(offer: &LauncherOffer) -> LauncherOfferView {
    LauncherOfferView {
        serial: offer.serial.to_string().into(),
        version: offer.version.as_str().into(),
        size: offer.size.to_string().into(),
        sha256: offer.sha256.to_string().into(),
    }
}

/// The offer a pressed Download button was drawn for, as [`offer_view`] handed it over.
fn pressed_offer(view: &LauncherOfferView) -> Option<LauncherOffer> {
    Some(LauncherOffer {
        serial: view.serial.parse().ok()?,
        version: view.version.to_string(),
        size: view.size.parse().ok()?,
        sha256: view.sha256.parse().ok()?,
    })
}

/// `sandboxed` on Linux, the one system whose sandbox shows the game extra folders.
fn show_more(view: &SettingsView<'_>, more: &More, sandboxed: bool) {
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
                text: printable(&format!("{}={}", variable.name, variable.value)).into(),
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
    replace(
        &view.get_extra(),
        folders
            .extra
            .iter()
            .filter(|_| sandboxed)
            .map(|folder| FolderView {
                path: printable(&folder.path.to_string_lossy()).into(),
                writable: folder.writable,
                problem: text(folder.problem.as_deref()),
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

    let updates = &more.updates;
    view.set_launcher_version(printable(&updates.launcher).into());
    view.set_larp_version(text(updates.larp.as_deref()));
    view.set_larp_source(text(updates.larp_source.as_deref()));
    view.set_proton_version(text(updates.proton.as_deref()));
    // One sentence a line.
    let news: Vec<String> = updates
        .news
        .iter()
        .flat_map(|news| news.lines())
        .map(printable)
        .collect();
    view.set_update_news(news.join("\n").into());
    show_new_launcher(view, updates.new_launcher.as_ref());
    view.set_daily(updates.daily);
    view.set_updates_changed(updates.changed);
    view.set_sources_changed(more.sources.changed);
    view.set_larp_unchecked(more.sources.unchecked);

    // The Graphics page: a changed row says beside it why its last change could not be saved.
    let unsaved_row = match more.unsaved {
        Some(Spot::Graphics(row)) => Some(row),
        _ => None,
    };
    let rows: Vec<GraphicsRowView> = more
        .graphics
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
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
                    GraphicsKind::Note => GraphicsRowKind::Note,
                    GraphicsKind::Option => GraphicsRowKind::Option,
                    GraphicsKind::Custom => GraphicsRowKind::Custom,
                    GraphicsKind::CustomAdd => GraphicsRowKind::CustomAdd,
                },
                label: printable(&row.label).into(),
                line: printable(&row.line).into(),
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
    view.set_lists_off(advanced.lists_off);
    view.set_advanced_changed(advanced.changed);

    // The window itself shows the interface sizes on offer and the one drawn: its display has a
    // say in both.
    let window = &more.window;
    view.set_interface_size_changed(window.size_changed);
    view.set_start_maximized(window.start_maximized);
    view.set_start_maximized_changed(window.maximized_changed);
}

fn show_logs(view: &SettingsView<'_>, logs: &Logs, now: SystemTime) {
    replace(
        &view.get_runs(),
        logs.runs
            .iter()
            .map(|run| RunView {
                when: words::ago(run.started, now).into(),
                ending: run.ending.map_or("", words::ending).into(),
            })
            .collect(),
        |model| view.set_runs(model),
    );
    let chosen = logs.chosen.min(logs.runs.len().saturating_sub(1));
    view.set_run(i32::try_from(chosen).unwrap_or(0));
    view.set_log_problem(match logs.text {
        LogText::Unreadable => words::FAULT.into(),
        LogText::None | LogText::Reading | LogText::Read(_) => SharedString::new(),
    });
    let lines = match &logs.text {
        LogText::Read(lines) => Some(lines),
        LogText::None | LogText::Reading | LogText::Unreadable => None,
    };
    let shown = view.get_log();
    let same = shown
        .as_any()
        .downcast_ref::<LogModel>()
        .map(|model| &model.lines)
        == lines;
    if !same {
        view.set_log(lines.map_or_else(ModelRc::default, |lines| {
            ModelRc::new(LogModel {
                lines: lines.clone(),
                notify: ModelNotify::default(),
            })
        }));
        view.set_log_generation(view.get_log_generation().wrapping_add(1));
    }
}

/// A log's lines as the markup asks for them: one at a time, and only those in view.
struct LogModel {
    lines: LogLines,
    notify: ModelNotify,
}

impl Model for LogModel {
    type Data = SharedString;

    fn row_count(&self) -> usize {
        self.lines.len()
    }

    fn row_data(&self, row: usize) -> Option<SharedString> {
        self.lines.line(row).map(|line| log_line(line).into())
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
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
        Section::Folders => SectionView::Folders,
        Section::Updates => SectionView::Updates,
        Section::Sources => SectionView::Sources,
        Section::Advanced => SectionView::Advanced,
        Section::Storage => SectionView::Storage,
        Section::KeyBindings => SectionView::KeyBindings,
        Section::ReleaseNotes => SectionView::ReleaseNotes,
        Section::AddToSteam => SectionView::AddToSteam,
        Section::InterfaceSize => SectionView::InterfaceSize,
        Section::StartMaximized => SectionView::StartMaximized,
    }
}

fn section(view: SectionView) -> Section {
    match view {
        SectionView::Graphics => Section::Graphics,
        SectionView::Proton => Section::Proton,
        SectionView::Folders => Section::Folders,
        SectionView::Updates => Section::Updates,
        SectionView::Sources => Section::Sources,
        SectionView::Advanced => Section::Advanced,
        SectionView::Storage => Section::Storage,
        SectionView::KeyBindings => Section::KeyBindings,
        SectionView::ReleaseNotes => Section::ReleaseNotes,
        SectionView::AddToSteam => Section::AddToSteam,
        SectionView::InterfaceSize => Section::InterfaceSize,
        SectionView::StartMaximized => Section::StartMaximized,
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
    view.on_check_updates(with(|| Event::CheckUpdates));
    view.on_get_launcher({
        let report = Rc::clone(report);
        move |offer| {
            if let Some(offer) = pressed_offer(&offer) {
                report(Event::GetLauncher(offer));
            }
        }
    });
    view.on_cancel_launcher(with(|| Event::CancelLauncher));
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
    view.on_pick_build(index(Event::PickProton));
    view.on_remove_variable(index(Event::RemoveVariable));
    view.on_remove_extra_folder(index(Event::RemoveExtraFolder));
    view.on_pick_log(index(Event::PickLog));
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
    view.on_use_larp_source({
        let report = Rc::clone(report);
        let window = window.as_weak();
        move |link| {
            if let Some(window) = window.upgrade() {
                let sources = window.global::<SourcesView<'_>>();
                sources.set_link_text(SharedString::new());
                sources.set_link_refused(SharedString::new());
            }
            report(Event::UseLarpSource(link.to_string()));
        }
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
