//! The choices a list can be narrowed by, for its menu.
use crate::{ChipItem, ChipLine};
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

fn list<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}
/// A kind that can have any number of choices: its menu does not grow with them.
const LISTED: &str = "Workspace";

/// What is offered of one kind alone. Beside a choice already made, only the
/// others; in the list it has within a menu (`all`), every one, and none.
pub fn of(chips: Vec<ChipItem>, group: &str, all: bool) -> Vec<ChipItem> {
    let mut chips: Vec<_> = chips.into_iter().filter(|c| c.group == group).collect();
    let made = chips.iter().find(|c| c.chosen).cloned();
    if !all {
        chips.retain(|c| !c.chosen);
    }
    if let Some(made) = made.filter(|_| all || chips.is_empty()) {
        // Pressed again, a choice is taken back.
        let none = ChipItem {
            label: "Tất cả".into(),
            chosen: false,
            count: 0,
            ..made
        };
        chips.insert(0, none);
    }
    chips
}

/// The choices of each kind under its name, on as many lines as they need.
pub fn grouped(chips: Vec<ChipItem>) -> ModelRc<ChipLine> {
    const LINE: usize = 34;
    let chosen = |chips: &[ChipItem]| chips.iter().find(|c| c.chosen).map(|c| c.label.clone());
    let (listed, chips): (Vec<_>, Vec<_>) = chips.into_iter().partition(|c| c.group == LISTED);
    let mut lines: Vec<(SharedString, Vec<ChipItem>)> = vec![];
    let mut group = SharedString::new();
    let mut used = 0;
    for chip in chips {
        // In letters; the space around the words is worth about four.
        let count = if chip.count > 0 { 3 } else { 0 };
        let wide = chip.label.chars().count() + 4 + count;
        if chip.group != group {
            group = chip.group.clone();
            lines.push((group.clone(), vec![]));
            used = 0;
        } else if used + wide > LINE {
            lines.push((SharedString::new(), vec![]));
            used = 0;
        }
        used += wide;
        lines.last_mut().unwrap().1.push(chip);
    }
    list(
        lines
            .into_iter()
            .map(|(title, items)| ChipLine {
                title,
                items: list(items),
                ..Default::default()
            })
            .chain((!listed.is_empty()).then(|| ChipLine {
                title: LISTED.into(),
                value: chosen(&listed).unwrap_or_else(|| "Tất cả".into()),
                listed: true,
                ..Default::default()
            }))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
    #[test]
    fn a_kind_without_end_is_one_line_with_a_list_of_its_own() {
        let chip = |label: &str, chosen| ChipItem {
            group: LISTED.into(),
            key: format!("ws:{label}").into(),
            label: label.into(),
            chosen,
            ..Default::default()
        };
        let chips = |chosen| {
            (0..40)
                .map(|i| chip(&format!("Nhóm {i}"), chosen && i == 3))
                .collect::<Vec<_>>()
        };
        let line = |chosen| {
            let lines = grouped(chips(chosen));
            assert_eq!(lines.row_count(), 1);
            lines.row_data(0).unwrap()
        };
        assert_eq!(
            (line(true).listed, line(true).value.as_str()),
            (true, "Nhóm 3")
        );
        assert_eq!(line(false).value, "Tất cả");
        // From the menu: all of them, and none. From the choice itself: the others.
        let all = of(chips(true), LISTED, true);
        assert_eq!((all.len(), all[0].key.as_str()), (41, "ws:Nhóm 3"));
        assert_eq!(of(chips(false), LISTED, true).len(), 40);
        let others = of(chips(true), LISTED, false);
        assert!(others.len() == 39 && others.iter().all(|c| !c.chosen));
        // A kind of one choice is still answered with something.
        assert_eq!(of(vec![chip("x", true)], LISTED, false)[0].label, "Tất cả");
    }
    #[test]
    fn each_kind_of_choice_has_its_own_lines_and_one_name() {
        let chip = |group: &str, label: &str| ChipItem {
            group: group.into(),
            label: label.into(),
            ..Default::default()
        };
        let lines = grouped(vec![
            chip("Trạng thái", "Cần bạn"),
            chip("Trạng thái", "Đang chạy"),
            chip("Trạng thái", "30 phút qua"),
            chip("Trợ lý", "Codex"),
            chip("Trợ lý", "Claude"),
        ]);
        let told: Vec<_> = lines
            .iter()
            .map(|line| (line.title.to_string(), line.items.row_count()))
            .collect();
        assert_eq!(
            told,
            [
                ("Trạng thái".into(), 2),
                (String::new(), 1),
                ("Trợ lý".into(), 2)
            ]
        );
    }
}
