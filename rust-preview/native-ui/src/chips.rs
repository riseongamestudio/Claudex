//! The choices a list can be narrowed by, for its menu.
use crate::{ChipItem, ChipLine};
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;

fn list<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(rows)))
}
/// The choices of each kind under its name, on as many lines as they need.
pub fn grouped(chips: Vec<ChipItem>) -> ModelRc<ChipLine> {
    const LINE: usize = 34;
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
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;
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
