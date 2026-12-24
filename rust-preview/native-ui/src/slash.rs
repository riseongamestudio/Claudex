//! Commands offered while the draft is a lone "/word".
use crate::{App, Slash, SlashCommand};
use slint::{ComponentHandle, ModelRc, VecModel};

const COMMANDS: [(&str, &str); 10] = [
    ("/compact", "Nén ngữ cảnh"),
    ("/goal", "Mục tiêu của phiên"),
    ("/model", "Chọn mô hình"),
    ("/effort", "Chọn mức suy luận"),
    ("/context", "Cửa sổ ngữ cảnh"),
    ("/agents", "Worker của phiên"),
    ("/search", "Tìm trong phiên"),
    ("/settings", "Cài đặt"),
    ("/stop", "Dừng phản hồi"),
    ("/resume", "Tiếp tục lượt bị ngắt"),
];

/// What only a Codex session has.
const CODEX: [&str; 3] = ["/goal", "/agents", "/resume"];

/// Nothing once the text goes on: "/tmp/log" and "/compact now" are messages.
fn matching(draft: &str, claude: bool) -> Vec<(&'static str, &'static str)> {
    let typed = draft.trim_end().to_lowercase();
    if !typed.starts_with('/') || typed.contains(char::is_whitespace) {
        return Vec::new();
    }
    COMMANDS
        .into_iter()
        .filter(|(name, _)| name.starts_with(&typed) && !(claude && CODEX.contains(name)))
        .collect()
}

pub fn bind(ui: &App) {
    ui.global::<Slash>().on_matches(|draft, claude| {
        let rows = matching(&draft, claude)
            .into_iter()
            .map(|(name, hint)| SlashCommand {
                name: name.into(),
                hint: hint.into(),
            });
        ModelRc::new(VecModel::from(rows.collect::<Vec<_>>()))
    });
}

#[cfg(test)]
mod tests {
    use super::matching;

    #[test]
    fn only_a_lone_command_word_is_completed() {
        assert_eq!(matching("/", false).len(), 10);
        assert_eq!(matching("/", true).len(), 7);
        assert!(matching("/goal", true).is_empty());
        let names = |text| {
            matching(text, false)
                .iter()
                .map(|row| row.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("/co"), ["/compact", "/context"]);
        assert_eq!(names("/STOP "), ["/stop"]);
        for text in [
            "",
            "co",
            "/tmp/log",
            "/compact now",
            "/compact\nxong",
            " /stop",
        ] {
            assert!(names(text).is_empty(), "{text}");
        }
    }
}
