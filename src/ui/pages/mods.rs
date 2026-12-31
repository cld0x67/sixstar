//! A warning may reach the window after another question. Only the chooser that started
//! here can open it, and an answer consumes that request before the worker replies.

use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString};

use super::{AppWindow, Event, Screen, printable, replace, text};
use crate::markup::{Asking, ModCardView, ModOrigin, ModsView, Question, SettingGroupView};
use crate::ui::screen::{ModAction, ModCard, Page};
use crate::ui::words;

pub(super) fn display(window: &AppWindow, screen: &Screen, folder_changed: bool) {
    let question = window.global::<Question<'_>>();
    let mods = &screen.mods;
    let current = question.get_mod_request();
    if screen.page == Page::Mods
        && !folder_changed
        && mods.request.is_some_and(|request| request != current)
    {
        return;
    }
    let before = {
        let view = window.global::<ModsView<'_>>();
        let before = (
            view.get_status(),
            view.get_problem(),
            view.get_has_list(),
            view.get_no_hit(),
            view.get_empty(),
            view.get_other_line(),
        );
        // Nobody knows what an unread folder holds: its reason stands there instead.
        view.set_empty_blocked(mods.unread && mods.status.is_some());
        view.set_status(text(mods.status.as_deref()));
        view.set_status_is_fault(screen.faults.mods);
        view.set_problem(text(mods.problem.as_deref()));
        view.set_typing(mods.typing.is_some());
        view.set_typing_note(text(mods.typing.as_ref().map(|typing| typing.why.as_str())));
        view.set_typing_folder(mods.typing.as_ref().is_some_and(|typing| typing.folder));
        view.set_install_question(mods.consent.is_some() && mods.warning.is_none());
        let other = mods.other_mods.map(words::other_mods);
        view.set_other_line(text(other.as_deref()));
        let is_working = mods.cards.iter().any(|card| card.work.is_some());
        view.set_enabled(mods.status.is_none() && !is_working);
        view.set_can_add((mods.status.is_none() || mods.choosing) && !is_working);
        let cards: Vec<ModCardView> = mods.cards.iter().map(card_view).collect();
        replace(&view.get_all_cards(), cards, |model| {
            view.set_all_cards(model);
        });
        before
    };
    let filtered = refilter(window);
    {
        let view = window.global::<ModsView<'_>>();
        let layout_changed = filtered
            || before.0 != view.get_status()
            || before.1 != view.get_problem()
            || before.2 != view.get_has_list()
            || before.3 != view.get_no_hit()
            || before.4 != view.get_empty()
            || before.5 != view.get_other_line();
        if layout_changed {
            let serial = view.get_layout_serial().wrapping_add(1);
            view.set_layout_serial(serial);
            // The rows of a new model stand where they will be before the next timer reads them.
            slint::private_unstable_api::re_exports::WindowInner::from_pub(window.window())
                .ensure_tree_instantiated();
        }
    }
    if screen.page != Page::Mods || folder_changed {
        question.invoke_discard_selection();
        if matches!(question.get_asking(), Asking::ImportMod | Asking::RemoveMod) {
            question.set_asking(Asking::Nothing);
        }
        return;
    }
    let asking = question.get_asking();
    let consent = mods.consent.is_some() && mods.warning.is_none();
    if let Some(warning) = &mods.warning
        && current != 0
        && warning.request == current
        && asking == Asking::Nothing
    {
        let view = window.global::<ModsView<'_>>();
        view.set_warning_title(slint::format!("Add {}?", printable(&warning.name)));
        let copied = match warning.count {
            1 => "1 file is copied and turned on.".to_owned(),
            count => format!("{count} files are copied and turned on."),
        };
        view.set_warning(slint::format!(
            "SixStar doesn't check local mods. This code runs with the game's access and could \
             damage your files. {copied}"
        ));
        question.invoke_ask(Asking::ImportMod);
    } else if consent && asking == Asking::Nothing {
        question.invoke_ask(Asking::ImportMod);
    } else if asking == Asking::ImportMod && mods.warning.is_none() && !consent {
        question.invoke_discard_selection();
        question.set_asking(Asking::Nothing);
    }
}

fn card_view(card: &ModCard) -> ModCardView {
    let origin = match card.source.as_str() {
        words::MOD_CURATED => ModOrigin::Curated,
        words::MOD_DELISTED => ModOrigin::Delisted,
        // Whatever else it is called, nobody checked it.
        _ => ModOrigin::Local,
    };
    let group = if origin == ModOrigin::Curated && card.group.is_empty() {
        words::MOD_OTHER.to_owned()
    } else {
        card.group.clone()
    };
    ModCardView {
        key: card.key.as_str().into(),
        id: card.id.as_str().into(),
        name: printable(&card.name).into(),
        line: printable(&card.line).into(),
        origin,
        source: printable(&card.source).into(),
        credits: printable(&card.credits).into(),
        maker: printable(&card.maker).into(),
        group: printable(&group).into(),
        tested: card.tested,
        head: false,
        installed: card.enabled.is_some(),
        on: card.enabled == Some(true),
        update: card.update,
        blocked: card.blocked,
        work: text(card.work.as_deref()),
        progress: card.progress.map_or(-1.0, |value| f32::from(value) / 100.0),
        cancel: card.cancel,
        problem: text(card.problem.as_deref()),
    }
}

/// Whether two views show the same card and layout, whatever its progress line says.
fn card_same(one: &ModCardView, other: &ModCardView) -> bool {
    one.key == other.key
        && one.id == other.id
        && one.name == other.name
        && one.line == other.line
        && one.origin == other.origin
        && one.source == other.source
        && one.credits == other.credits
        && one.maker == other.maker
        && one.group == other.group
        && one.tested == other.tested
        && one.head == other.head
        && one.installed == other.installed
        && one.on == other.on
        && one.update == other.update
        && one.blocked == other.blocked
        && one.problem == other.problem
}

fn cards_differ(model: &ModelRc<ModCardView>, rows: &[ModCardView]) -> bool {
    model.row_count() != rows.len()
        || rows.iter().enumerate().any(|(index, row)| {
            model
                .row_data(index)
                .is_none_or(|old| !card_same(&old, row))
        })
}

fn differs<T: PartialEq>(model: &ModelRc<T>, rows: &[T]) -> bool {
    model.row_count() != rows.len()
        || rows
            .iter()
            .enumerate()
            .any(|(index, row)| model.row_data(index).as_ref() != Some(row))
}

/// The installed cards and the offers matching the search, in the list's group order. True when
/// the layout changed.
fn refilter(window: &AppWindow) -> bool {
    let view = window.global::<ModsView<'_>>();
    let search = view.get_search().to_string();
    let wanted: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let all_model = view.get_all_cards();
    let all: Vec<ModCardView> = (0..all_model.row_count())
        .filter_map(|index| all_model.row_data(index))
        .collect();
    let mut has_list = false;
    let mut group_order: Vec<String> = Vec::new();
    let mut installed = Vec::new();
    let mut offers_all = Vec::new();
    for card in &all {
        let group = if card.origin == ModOrigin::Curated {
            has_list = true;
            let group = if card.group.is_empty() {
                words::MOD_OTHER.to_owned()
            } else {
                card.group.to_string()
            };
            if !group_order.contains(&group) {
                group_order.push(group.clone());
            }
            group
        } else {
            String::new()
        };
        let mut card = card.clone();
        if !group.is_empty() {
            card.group = group.as_str().into();
        }
        if card.installed {
            installed.push(card);
        } else {
            offers_all.push(card);
        }
    }
    let matches = |card: &ModCardView| -> bool {
        if wanted.is_empty() {
            return true;
        }
        let fields = [
            card.name.to_lowercase(),
            card.line.to_lowercase(),
            card.group.to_lowercase(),
            card.maker.to_lowercase(),
        ];
        wanted
            .iter()
            .all(|word| fields.iter().any(|field| field.contains(word.as_str())))
    };
    let mut offers = Vec::new();
    let mut groups = Vec::new();
    for (index, name) in group_order.iter().enumerate() {
        let mut first = true;
        for card in &offers_all {
            if card.group != name.as_str() || !matches(card) {
                continue;
            }
            let mut card = card.clone();
            card.head = first;
            first = false;
            offers.push(card);
        }
        if !first {
            groups.push(SettingGroupView {
                name: name.as_str().into(),
                row: i32::try_from(index).unwrap_or(i32::MAX),
            });
        }
    }
    let no_hit = !wanted.is_empty() && offers.is_empty();
    let empty = installed.is_empty() && !has_list && !view.get_empty_blocked();
    let group_names: Vec<String> = groups.iter().map(|group| group.name.to_string()).collect();
    let changed = cards_differ(&view.get_offers(), &offers)
        || cards_differ(&view.get_installed(), &installed)
        || differs(&view.get_groups(), &groups)
        || view.get_has_list() != has_list
        || view.get_no_hit() != no_hit
        || view.get_empty() != empty;
    replace(&view.get_offers(), offers, |model| view.set_offers(model));
    replace(&view.get_installed(), installed, |model| {
        view.set_installed(model);
    });
    replace(&view.get_groups(), groups, |model| view.set_groups(model));
    // A chip pressed for a group, or a group in view, that the offers no longer hold names no
    // group: the page lights the first group instead.
    let gone = |name: &SharedString| {
        !name.is_empty() && !group_names.iter().any(|group| group == name.as_str())
    };
    if gone(&view.get_pressed_group()) {
        view.set_pressed_group(SharedString::new());
    }
    if gone(&view.get_top_group()) {
        view.set_top_group(SharedString::new());
    }
    view.set_has_list(has_list);
    view.set_no_hit(no_hit);
    view.set_empty(empty);
    changed
}

pub(super) fn connect(window: &AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<ModsView<'_>>();
    let action = |make: fn(String) -> ModAction| {
        let report = Rc::clone(report);
        move |key: SharedString| report(Event::Mod(make(key.to_string())))
    };
    let answer = |make: fn(i32) -> ModAction| {
        let report = Rc::clone(report);
        move |request| report(Event::Mod(make(request)))
    };
    view.on_install(action(ModAction::Install));
    view.on_update(action(ModAction::Update));
    view.on_remove(action(ModAction::Remove));
    view.on_cancel(action(ModAction::Cancel));
    view.on_confirm(answer(ModAction::Confirm));
    view.on_searched({
        let window = window.as_weak();
        move |text: SharedString| {
            if let Some(window) = window.upgrade() {
                {
                    let view = window.global::<ModsView<'_>>();
                    if view.get_search() != text {
                        view.set_search(text);
                    }
                }
                if refilter(&window) {
                    let view = window.global::<ModsView<'_>>();
                    let serial = view.get_layout_serial().wrapping_add(1);
                    view.set_layout_serial(serial);
                }
            }
        }
    });
    window
        .global::<Question<'_>>()
        .on_discard_mod(answer(ModAction::Discard));
    view.on_switch_mod({
        let report = Rc::clone(report);
        move |key, on| report(Event::Mod(ModAction::Enable(key.to_string(), on)))
    });
    view.on_choose({
        let report = Rc::clone(report);
        move |request, folder| {
            report(Event::Mod(if folder {
                ModAction::ChooseFolder(request)
            } else {
                ModAction::ChooseFile(request)
            }));
        }
    });
    view.on_typed({
        let report = Rc::clone(report);
        move |text| {
            report(Event::Mod(ModAction::Typed(PathBuf::from(text.as_str()))));
        }
    });
    view.on_stop_typing({
        let report = Rc::clone(report);
        move || report(Event::Mod(ModAction::StopTyping))
    });
    view.on_open_other_mods({
        let report = Rc::clone(report);
        move || report(Event::Mod(ModAction::OpenOtherFolder))
    });
    view.on_answer_install({
        let report = Rc::clone(report);
        move |yes| report(Event::Mod(ModAction::ConfirmInstall(yes)))
    });
}
