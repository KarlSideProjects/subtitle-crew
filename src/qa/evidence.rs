//! Conservative evidence checks; findings request human review and never rewrite text.
use super::{Finding, Severity};
use crate::model::Cue;
use regex::Regex;
use std::sync::OnceLock;

pub fn findings(cues: &[Cue]) -> Vec<Finding> {
    static RULES: OnceLock<Vec<(Regex, &'static str, &'static [&'static str])>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            (
                r"(?i)\b(?:bring|brought|take|took)\b[^.!?]*\bback\b",
                "evidence_direction",
                &["帶出", "拿出"] as &[_],
            ),
            (
                r"(?i)\b(?:fear|fears|feared|afraid of)\b[^.!?]*\b(?:defeat|losing|loss)\b",
                "evidence_certainty",
                &["知道會輸", "一定會輸", "肯定會輸"],
            ),
            (
                r"(?i)\b(?:beggar|beggars)\b",
                "evidence_word",
                &["遊民", "流浪漢"],
            ),
            (
                r"(?i)\b(?:bat|hit|play)\s+carefully\b",
                "evidence_action",
                &["球棒拿穩", "握穩球棒"],
            ),
            (
                r"(?i)\b(?:already|before)\b[^.!?]*\b(?:joke|joked)\b",
                "evidence_aspect",
                &["玩笑開夠", "玩笑我已經開夠", "笑話講夠"],
            ),
            (r"(?i)\b(?:jail|prison)\b", "evidence_glyph", &["齣獄"]),
        ]
        .into_iter()
        .map(|(pattern, code, target)| (Regex::new(pattern).unwrap(), code, target))
        .collect()
    });
    static GREETING: OnceLock<Regex> = OnceLock::new();
    static APOLOGY: OnceLock<Regex> = OnceLock::new();
    static DIRECTION: OnceLock<Regex> = OnceLock::new();
    static REVERSE_DIRECTION: OnceLock<Regex> = OnceLock::new();
    static PHYSICAL: OnceLock<Regex> = OnceLock::new();
    static NEGATIVE_QUESTION: OnceLock<Regex> = OnceLock::new();
    let greeting = GREETING.get_or_init(|| {
        Regex::new(r"(?i)\b(?:hello|hi|hey|namaste|good morning|good evening)\b").unwrap()
    });
    let apology =
        APOLOGY.get_or_init(|| Regex::new(r"(?i)\b(?:sorry|apologize|apologise)\b").unwrap());
    let direction = DIRECTION.get_or_init(|| Regex::new(r"(?i)\bi\s+(?:gave|give|sent|send|paid|pay|helped|help)\s+(?:you\b|[^.!?]{1,60}\bto you\b)").unwrap());
    let reverse_direction = REVERSE_DIRECTION.get_or_init(|| Regex::new(r"(?i)\byou\s+(?:gave|give|sent|send|paid|pay|helped|help)\s+(?:me\b|[^.!?]{1,60}\bto me\b)").unwrap());
    let physical = PHYSICAL.get_or_init(|| {
        Regex::new(r"(?i)\b(?:show|showing|hand|handing|display|displaying)\b").unwrap()
    });
    let negative_question = NEGATIVE_QUESTION.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:not|never|didn't|wasn't|isn't|haven't|don't|doesn't|won't|can't)\b[^?]*\?",
        )
        .unwrap()
    });
    let mut out = Vec::new();
    for (index, cue) in cues.iter().enumerate() {
        if cue.original.trim().is_empty() || cue.translation.trim().is_empty() {
            continue;
        }
        let mut add = |code: &str, detail: &str| {
            out.push(Finding {
                cue_id: cue.id,
                severity: Severity::Warning,
                code: code.into(),
                detail: detail.into(),
            })
        };
        let sources: Vec<_> = cue.original.lines().collect();
        let targets: Vec<_> = cue.translation.lines().collect();
        if sources.len() == targets.len() {
            for (source, target) in sources.iter().zip(&targets) {
                if greeting.is_match(source)
                    && apology.is_match(source)
                    && ["抱歉", "對不起", "不好意思"]
                        .iter()
                        .any(|w| target.contains(w))
                    && ![
                        "你好",
                        "您好",
                        "嗨",
                        "早安",
                        "早上好",
                        "晚安",
                        "晚上好",
                        "問好",
                    ]
                    .iter()
                    .any(|w| target.contains(w))
                {
                    add(
                        "evidence_greeting",
                        "同一說話者的問候可能漏譯，請核對問候與道歉",
                    );
                }
                if direction.is_match(source)
                    && ["你給我", "你付我", "你幫我", "你寄給我"]
                        .iter()
                        .any(|w| target.contains(w))
                {
                    add("evidence_roles", "原文與譯文的動作主體和對象可能相反");
                }
                if reverse_direction.is_match(source)
                    && ["我給你", "我付你", "我幫你", "我寄給你"]
                        .iter()
                        .any(|w| target.contains(w))
                {
                    add("evidence_roles", "原文與譯文的動作主體和對象可能相反");
                }
                if physical.is_match(source)
                    && ["把掩護亮", "把掩護拿", "展示掩護", "拿出掩護"]
                        .iter()
                        .any(|w| target.contains(w))
                {
                    add(
                        "evidence_object",
                        "動作指向的物件可能被譯成抽象概念，需查畫面確認",
                    );
                }
            }
        }
        let negative_reply = sources.last().is_some_and(|line| {
            line.trim()
                .trim_start_matches(['-', '–', '—', '－', '\'', ' '])
                .trim()
                .trim_end_matches(['!', '.', '！', '。', '\'', '"'])
                .eq_ignore_ascii_case("no")
        });
        if negative_reply
            && (negative_question.is_match(&cue.original)
                || index
                    .checked_sub(1)
                    .and_then(|i| cues.get(i))
                    .is_some_and(|previous| negative_question.is_match(&previous.original)))
            && targets.last().is_some_and(|line| {
                let line = line
                    .trim()
                    .trim_start_matches(['-', '–', '—', '－', '\'', ' '])
                    .trim_end_matches(['!', '.', '！', '。', '\'', '"'])
                    .trim();
                ["沒有", "沒錯", "對"].contains(&line)
            })
            && cues
                .get(index + 1)
                .is_some_and(|next| !next.original.trim().is_empty())
        {
            add(
                "evidence_answer",
                "否定問句後的簡短回答可能指向不同意思，請連同下一句及語氣確認",
            );
        }
        for (source, code, targets) in rules {
            if source.is_match(&cue.original)
                && targets
                    .iter()
                    .any(|target| cue.translation.contains(target))
            {
                out.push(Finding {
                    cue_id: cue.id,
                    severity: Severity::Warning,
                    code: (*code).into(),
                    detail: "原文與譯文可能有詞義、方向或確定程度差異，請連同上下文及聲畫確認"
                        .into(),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(original: &str, translation: &str) -> Cue {
        Cue {
            id: 1,
            original: original.into(),
            translation: translation.into(),
            ..Default::default()
        }
    }
    #[test]
    fn contextual_and_speaker_checks_are_advisory_and_have_counterexamples() {
        for (source, bad, good, code) in [
            (
                "-Who?\n-Hello, sorry!",
                "-誰？\n-抱歉！",
                "-誰？\n-你好，抱歉！",
                "evidence_greeting",
            ),
            (
                "I gave you a book.",
                "你給我一本書。",
                "我給你一本書。",
                "evidence_roles",
            ),
            (
                "You gave me a pen.",
                "我給你一支筆。",
                "你給我一支筆。",
                "evidence_roles",
            ),
            (
                "Show the cover.",
                "把掩護亮出來。",
                "把東西拿出來給他看。",
                "evidence_object",
            ),
        ] {
            assert!(
                findings(&[cue(source, bad)]).iter().any(|f| f.code == code),
                "{source}"
            );
            assert!(
                !findings(&[cue(source, good)])
                    .iter()
                    .any(|f| f.code == code),
                "{source}"
            );
        }
        let question = cue("-Didn't they ask?\n-No!", "-他們沒問嗎？\n-沒有！");
        let mut next = cue("We had another plan.", "我們有其他計畫。");
        next.id = 2;
        assert!(findings(&[question.clone(), next.clone()])
            .iter()
            .any(|f| f.code == "evidence_answer"));
        assert!(!findings(&[question])
            .iter()
            .any(|f| f.code == "evidence_answer"));
        let mut prior = cue("Didn't they ask?", "他們沒問嗎？");
        prior.id = 3;
        let mut answer = cue("No.", "沒有。");
        answer.id = 4;
        assert!(findings(&[prior, answer, next.clone()])
            .iter()
            .any(|f| f.cue_id == 4 && f.code == "evidence_answer"));
        assert!(
            !findings(&[cue("-Did they ask?\n-No!", "-他們問了嗎？\n-沒有！"), next])
                .iter()
                .any(|f| f.code == "evidence_answer")
        );
    }
    #[test]
    fn detects_explicit_conflicts_without_flagging_matching_examples() {
        for (source, bad, good) in [
            ("I brought it back.", "我把它帶出來了。", "我把它帶回來了。"),
            ("They fear defeat.", "他們知道會輸。", "他們害怕輸掉。"),
            ("He is a beggar.", "他是遊民。", "他是乞丐。"),
            ("Play carefully.", "球棒拿穩。", "小心打。"),
            ("He is out of jail.", "他齣獄了。", "他出獄了。"),
        ] {
            assert!(!findings(&[cue(source, bad)]).is_empty(), "{source}");
            assert!(findings(&[cue(source, good)]).is_empty(), "{source}");
        }
        assert!(findings(&[cue("I brought it out.", "我把它帶出來了。")]).is_empty());
    }
}
