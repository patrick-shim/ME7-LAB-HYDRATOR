//! The question asked when the window is closed while a run works. Windows
//! and the Mac show it in a dialog of their own, outside the window, so its
//! texts are here and not in the window's translations. The English ones are
//! raw strings: not texts the window lists.

use crate::state::Operation;

// Windows names its buttons itself.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) struct Question {
    pub(crate) text: String,
    /// The buttons' names: Windows shows its own Yes and No, in its language.
    pub(crate) yes: &'static str,
    pub(crate) no: &'static str,
}

impl Question {
    /// `lang`: the window's language (None: English).
    /// `system_buttons`: the dialog shows Windows's own Yes and No.
    pub(crate) fn new(lang: Option<&str>, op: &Operation, system_buttons: bool) -> Self {
        // Only a Hydrate stops part-way; a cleanup finishes what it started.
        let stoppable = op.kind.stoppable();
        let lab = &op.lab_id;
        let (running, yes, no, does, keeps, after) = match (lang, stoppable) {
            (Some("ko"), true) => (
                format!("랩 {lab}의 작업이 아직 실행 중입니다."),
                if system_buttons { "예" } else { "중지하고 닫기" },
                if system_buttons { "아니요" } else { "열어 두기" },
                "진행 중인 변경까지만 마치고 안전하게 중지한 다음 창을 닫습니다.",
                "창을 열어 두고 작업을 계속합니다.",
                "중지한 작업은 나중에 [구축 계속]으로 이어서 할 수 있습니다.",
            ),
            (Some("ko"), false) => (
                format!("랩 {lab}의 작업이 아직 실행 중이며, 도중에 중지할 수 없습니다."),
                if system_buttons { "예" } else { "끝나면 닫기" },
                if system_buttons { "아니요" } else { "열어 두기" },
                "작업이 끝나는 대로 창이 저절로 닫힙니다.",
                "창을 열어 둡니다.",
                "",
            ),
            (Some("ja"), true) => (
                format!("ラボ {lab} の処理がまだ実行中です。"),
                if system_buttons { "はい" } else { "停止して閉じる" },
                if system_buttons { "いいえ" } else { "開いたままにする" },
                "進行中の変更が終わったところで安全に停止し、ウィンドウを閉じます。",
                "ウィンドウを開いたままにして、処理を続けます。",
                "停止した処理は、後で [構築を続ける] から再開できます。",
            ),
            (Some("ja"), false) => (
                format!("ラボ {lab} の処理がまだ実行中です。途中で停止することはできません。"),
                if system_buttons { "はい" } else { "終わったら閉じる" },
                if system_buttons { "いいえ" } else { "開いたままにする" },
                "処理が終わりしだい、ウィンドウが自動的に閉じます。",
                "ウィンドウを開いたままにします。",
                "",
            ),
            (_, true) => (
                format!(r"{} is still running.", op.label),
                if system_buttons { "Yes" } else { "Stop and close" },
                if system_buttons { "No" } else { "Keep open" },
                r"stop it safely (after the change under way) and close.",
                r"keep the window open; the run carries on.",
                r"Continue hydrating picks up a stopped run later.",
            ),
            (_, false) => (
                format!(r"{} is still running and cannot be stopped part-way.", op.label),
                if system_buttons { "Yes" } else { "Close when it finishes" },
                if system_buttons { "No" } else { "Keep open" },
                r"close the window by itself as soon as it finishes.",
                r"keep the window open.",
                "",
            ),
        };
        let text = format!("{running}\n\n{yes}: {does}\n{no}: {keeps}\n\n{after}").trim_end().to_owned();
        Self { text, yes, no }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lablock::Work;

    #[test]
    fn the_question_names_the_buttons_the_dialog_shows() {
        for lang in [None, Some("en"), Some("ko"), Some("ja")] {
            for kind in [Work::Hydrate, Work::Dehydrate] {
                for system_buttons in [true, false] {
                    let op = Operation { lab_id: "20261224-1313".into(), kind, label: "Hydrating lab 20261224-1313".into(), started_at: chrono::Utc::now(), place: "here" };
                    let asked = Question::new(lang, &op, system_buttons);
                    assert!(asked.text.contains(&format!("\n{}: ", asked.yes)) && asked.text.contains(&format!("\n{}: ", asked.no)), "{}", asked.text);
                    assert!(asked.text.contains("20261224-1313") && asked.yes != asked.no, "{}", asked.text);
                }
            }
        }
        let op = Operation { lab_id: "a".into(), kind: Work::Dehydrate, label: "Dehydrating lab a".into(), started_at: chrono::Utc::now(), place: "here" };
        assert!(Question::new(Some("ko"), &op, true).text.contains("중지할 수 없습니다"));
    }
}
