//! The one menu every list opens, filled by the list it belongs to.
use crate::{App, Fleet, Menu};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;

fn list<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}
/// A history has one order, by time, read from either end.
fn history(menu: &Menu, order: &str, only: &str, state: (bool, bool, bool)) {
    let (reversed, narrowed, compact) = state;
    menu.set_groups(ModelRc::default());
    menu.set_orders(list(vec![SharedString::from(order)]));
    menu.set_order(0);
    menu.set_reversed(reversed);
    menu.set_extras(list(vec![SharedString::from(only)]));
    menu.set_extra_on(list(vec![narrowed]));
    menu.set_looks(list(vec![0, 2]));
    menu.set_look(if compact { 2 } else { 0 });
}

/// "list:kind" was opened from a choice made, "list>kind" from the list's menu.
fn one_kind(owner: &str) -> Option<(&str, &str, bool)> {
    let at = owner.find([':', '>'])?;
    Some((&owner[..at], &owner[at + 1..], owner[at..].starts_with('>')))
}
/// The choices of one kind, and nothing else of the menu.
fn kind(ui: &App, menu: &Menu, from: &str, group: &str, within: bool) {
    let chips = if from == "accounts" {
        crate::account_list::choices()
    } else {
        crate::session_list::choices(ui)
    };
    menu.set_groups(ModelRc::default());
    menu.set_orders(ModelRc::default());
    menu.set_extras(ModelRc::default());
    menu.set_looks(ModelRc::default());
    menu.set_choices(list(crate::chips::of(chips, group, within)));
    if within {
        menu.set_choices_of(group.into());
        menu.set_back(from.into());
    }
}

fn fill(ui: &App, owner: &str) {
    let menu = ui.global::<Menu>();
    menu.set_choices(ModelRc::default());
    menu.set_choices_of(SharedString::new());
    menu.set_back(SharedString::new());
    if let Some((list, group, within)) = one_kind(owner) {
        return kind(ui, &menu, list, group, within);
    }
    match owner {
        "sessions" => crate::session_list::menu(ui, &menu),
        "accounts" => crate::account_list::menu(&menu),
        "requests" => {
            let reverse = ui.get_request_reverse();
            history(
                &menu,
                if reverse {
                    "Cũ nhất trước"
                } else {
                    "Mới nhất trước"
                },
                "Chỉ yêu cầu lỗi",
                (reverse, ui.get_request_only(), ui.get_request_compact()),
            );
        }
        "inspector" => {
            let tab = ui.get_inspector_tab();
            let reverse = ui.get_inspector_reverse();
            history(
                &menu,
                match (tab, reverse) {
                    (1, false) => "Sắp tới trước",
                    (1, true) => "Xa nhất trước",
                    (_, false) => "Mới nhất trước",
                    (_, true) => "Cũ nhất trước",
                },
                [
                    "Chỉ worker đang chạy",
                    "Chỉ lịch đang bật",
                    "Chỉ yêu cầu lỗi",
                    "Chỉ tác vụ đang chạy",
                ][tab.clamp(0, 3) as usize],
                (reverse, ui.get_inspector_only(), ui.get_inspector_compact()),
            );
        }
        _ => {}
    }
}

fn look(ui: &App, owner: &str, compact: bool) {
    if owner == "requests" {
        ui.set_request_compact(compact);
    } else {
        ui.set_inspector_compact(compact);
    }
    fill(ui, owner);
}

pub fn bind(app: &App) {
    let menu = app.global::<Menu>();
    let weak = app.as_weak();
    menu.on_open(move |owner| {
        let Some(ui) = weak.upgrade() else { return };
        fill(&ui, &owner);
        ui.global::<Menu>().set_owner(owner);
    });
    let weak = app.as_weak();
    menu.on_choose(move |owner, key| {
        let Some(ui) = weak.upgrade() else { return };
        let one = one_kind(&owner);
        if one.map_or(owner.as_str(), |(list, ..)| list) == "accounts" {
            ui.global::<Fleet>().invoke_pick(key);
        } else {
            ui.invoke_pick_chip(key);
        }
        match one {
            None => fill(&ui, &owner),
            Some((list, _, true)) => ui.global::<Menu>().invoke_open(list.into()),
            Some(_) => ui.global::<Menu>().set_owner(SharedString::new()),
        }
    });
    let weak = app.as_weak();
    menu.on_pick(move |owner, part, value| {
        let Some(ui) = weak.upgrade() else { return };
        match owner.as_str() {
            "sessions" => crate::session_list::menu_pick(&ui, &part, value),
            "accounts" => crate::account_list::menu_pick(&ui, &part, value),
            "requests" => {
                match part.as_str() {
                    "look" => return look(&ui, &owner, value == 2),
                    "order" => ui.set_request_reverse(!ui.get_request_reverse()),
                    _ => ui.set_request_only(!ui.get_request_only()),
                }
                ui.invoke_open_requests(ui.get_request_account());
            }
            "inspector" => {
                match part.as_str() {
                    "look" => return look(&ui, &owner, value == 2),
                    "order" => ui.set_inspector_reverse(!ui.get_inspector_reverse()),
                    _ => ui.set_inspector_only(!ui.get_inspector_only()),
                }
                ui.invoke_inspect_session(ui.get_inspector_tab());
            }
            _ => {}
        }
        // It stays open: what was pressed shows at once in the list behind it.
        fill(&ui, &owner);
    });
}
