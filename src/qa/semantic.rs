//! Conservative, advisory checks for common translation risks.
use super::{Finding, Severity};
use crate::model::Cue;
use regex::Regex;
use std::sync::OnceLock;

// Each rule has an explicit conflict and a positive translation for safe candidate checks.
fn line_anchors(original: &str, translation: &str) -> Vec<(&'static str, bool, bool)> {
    static SOURCES: OnceLock<Vec<Regex>> = OnceLock::new();
    let patterns = SOURCES.get_or_init(|| {
        [
            r"^(?:[a-z]+[, ]+)?let's go(?:[, ]+[a-z]+)?[.!?]*$",
            r"^wait for me[.!?]*$",
            r"^leave me alone[.!?]*$",
            r"^i (?:don't|do not) want to go[.!?]*$",
        ]
        .iter()
        .map(|pattern| Regex::new(pattern).unwrap())
        .collect()
    });
    let source = original
        .to_lowercase()
        .replace(['’', '‘'], "'")
        .replace(['“', '”', '"'], "")
        .replace(",'", ",")
        .replace(".'", ".")
        .replace("!'", "!")
        .replace("?'", "?")
        .replace('…', "...")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let target: String = translation
        .chars()
        .filter(|c| !c.is_whitespace() && !"，。！？、,.!?「」『』".contains(*c))
        .collect();
    let contains = |words: &[&str]| words.iter().any(|word| target.contains(word));
    let rules: [(&str, &[&str], &[&str]); 4] = [
        (
            "semantic_departure",
            &["讓一下", "借過", "讓開"],
            &["走吧", "我們走", "出發吧", "出發了"],
        ),
        (
            "semantic_wait",
            &["停下", "停住", "停止"],
            &["等我", "等等我", "等一等我", "等一下我"],
        ),
        (
            "semantic_leave",
            &["讓我離開", "讓我走", "放我走"],
            &["別煩我", "不要煩我", "離我遠點", "讓我一個人", "讓我獨處"],
        ),
        (
            "semantic_desire",
            &["我不能去", "我無法去", "我沒辦法去"],
            &["我不想去", "我不願去", "我不願意去", "我不想走"],
        ),
    ];
    let mut found: Vec<_> = rules
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            patterns[*index].is_match(source.trim_start_matches(['\'', '-', '–', '—', ' ']))
        })
        .map(|(index, (code, bad, good))| {
            let negated = match index {
                0 => contains(&[
                    "別走",
                    "不要走",
                    "不走",
                    "不想走",
                    "別出發",
                    "不要出發",
                    "不出發",
                ]),
                1 => contains(&["別等我", "不要等我", "不用等我", "不必等我"]),
                2 => contains(&[
                    "不要讓我一個人",
                    "別讓我一個人",
                    "不要讓我獨處",
                    "別讓我獨處",
                ]),
                _ => contains(&["不是我不想", "並非我不想", "不是我不願"]),
            };
            (*code, contains(bad), contains(good) && !negated)
        })
        .collect();
    let clean = source.trim_start_matches(['\'', '-', '–', '—', ' ']);
    let words: Vec<_> = clean
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    let times = [
        ("today", "今天"),
        ("yesterday", "昨天"),
        ("tomorrow", "明天"),
    ];
    let source_times: Vec<_> = times.iter().filter(|(en, _)| words.contains(en)).collect();
    if source_times.len() == 1 && !words.iter().any(|w| ["not", "never", "except"].contains(w)) {
        let correct = source_times[0].1;
        let bad = !target.contains(correct)
            && times.iter().any(|(_, zh)| {
                *zh != correct && target.contains(zh) && !target.contains(&format!("不是{zh}"))
            });
        let good = target.contains(correct) && !bad;
        found.push(("semantic_time", bad, good));
    }
    let simple = clean.trim_end_matches(['.', '!', '?']);
    for (en, correct, reversed, negative) in [
        ("help", "我幫你", "你幫我", "我不幫你"),
        ("love", "我愛你", "你愛我", "我不愛你"),
        ("trust", "我相信你", "你相信我", "我不相信你"),
        ("know", "我認識你", "你認識我", "我不認識你"),
    ] {
        if simple == format!("i {en} you") {
            found.push((
                "semantic_roles",
                target.contains(reversed),
                target.contains(correct) && !target.contains(negative),
            ));
        }
        if simple == format!("i don't {en} you") || simple == format!("i do not {en} you") {
            found.push((
                "semantic_negation",
                target.contains(correct) && !target.contains(negative),
                target.contains(negative),
            ));
        }
    }
    if simple.starts_with("if ") && !simple.contains("no matter") {
        let mut good = false;
        for (en, zh) in [("call", "打給"), ("help", "幫"), ("trust", "相信")] {
            if simple.starts_with(&format!("if you {en} me")) {
                good = contains(&["如果", "假如", "若", "要是"])
                    && target.contains(&format!("你{zh}我"));
            }
        }
        found.push((
            "semantic_condition",
            contains(&["不管", "無論"]) && target.contains("都"),
            good,
        ));
    }
    found
}

fn anchors(original: &str, translation: &str) -> Vec<(&'static str, bool, bool)> {
    let sources: Vec<_> = original.lines().collect();
    let targets: Vec<_> = translation.lines().collect();
    if sources.len() == targets.len() {
        sources
            .iter()
            .zip(&targets)
            .flat_map(|(s, t)| line_anchors(s, t))
            .collect()
    } else if targets.len() == 1 {
        line_anchors(original, translation)
    } else {
        Vec::new()
    }
}

/// Only accepts a replacement with explicit evidence for the detected conflict.
pub fn candidate_ok(cues: &[Cue], id: usize, replacement: &str) -> bool {
    let mut matches = cues.iter().filter(|cue| cue.id == id);
    let Some(cue) = matches.next() else {
        return false;
    };
    if matches.next().is_some()
        || cue.locked
        || cue.original.trim().is_empty()
        || cue.translation.trim().is_empty()
        || replacement.trim().is_empty()
    {
        return false;
    }
    let original = findings(cues);
    let prior: Vec<_> = original
        .iter()
        .filter(|finding| finding.cue_id == id)
        .collect();
    if prior.is_empty() {
        return false;
    }
    let old_lines: Vec<_> = cue.translation.lines().collect();
    let new_lines: Vec<_> = replacement.lines().collect();
    let source_lines: Vec<_> = cue.original.lines().collect();
    if old_lines.len() > 1 {
        if old_lines.len() != new_lines.len() || source_lines.len() != old_lines.len() {
            return false;
        }
        for ((source, old), new) in source_lines.iter().zip(&old_lines).zip(&new_lines) {
            let old_anchors = line_anchors(source, old);
            if old != new && !old_anchors.iter().any(|(_, bad, _)| *bad) {
                return false;
            }
            let new_anchors = line_anchors(source, new);
            if old_anchors
                .iter()
                .filter(|(_, bad, _)| *bad)
                .any(|(code, _, _)| {
                    !new_anchors
                        .iter()
                        .any(|(new_code, _, good)| new_code == code && *good)
                })
            {
                return false;
            }
        }
    }
    let evidence = anchors(&cue.original, replacement);
    if !prior.iter().all(|finding| {
        evidence
            .iter()
            .any(|(code, _, good)| *code == finding.code && *good)
            || (old_lines.len() == 1
                && match finding.code.as_str() {
                    "semantic_address" => {
                        ["先生", "醫生", "醫師"]
                            .iter()
                            .any(|word| replacement.contains(word))
                            && !replacement.contains("長官")
                    }
                    "semantic_intent" => {
                        let source = cue.original.to_lowercase();
                        [
                            ("continue", "繼續"),
                            ("recover", "康復"),
                            ("leave", "離開"),
                            ("finish", "完成"),
                            ("try", "嘗試"),
                        ]
                        .iter()
                        .any(|(en, zh)| {
                            ["wish", "want", "would like"]
                                .iter()
                                .any(|want| source.contains(&format!("{want} to {en}")))
                                && ["想", "願意", "希望"]
                                    .iter()
                                    .any(|want| replacement.contains(&format!("{want}{zh}")))
                        }) && ["如果", "若", "假如", "要是"]
                            .iter()
                            .any(|phrase| replacement.contains(phrase))
                            && ["吃", "喝", "服"]
                                .iter()
                                .any(|phrase| replacement.contains(phrase))
                    }
                    _ => false,
                })
    }) {
        return false;
    }
    let mut updated = cues.to_vec();
    updated
        .iter_mut()
        .find(|cue| cue.id == id)
        .unwrap()
        .translation = replacement.into();
    findings(&updated).iter().all(|finding| {
        finding.cue_id != id
            && original
                .iter()
                .any(|old| old.cue_id == finding.cue_id && old.code == finding.code)
    })
}

pub fn findings(cues: &[Cue]) -> Vec<Finding> {
    static CLASSIFIER_SOURCE: OnceLock<Regex> = OnceLock::new();
    static CLASSIFIER_TARGET: OnceLock<Regex> = OnceLock::new();
    static SIR: OnceLock<Regex> = OnceLock::new();
    static MEDICAL: OnceLock<Regex> = OnceLock::new();
    static MILITARY: OnceLock<Regex> = OnceLock::new();
    static COMMAND: OnceLock<Regex> = OnceLock::new();
    static WISH: OnceLock<Regex> = OnceLock::new();
    static EATING: OnceLock<Regex> = OnceLock::new();
    static SOURCE_FOOD: OnceLock<Regex> = OnceLock::new();
    static SOURCE_NUMBER: OnceLock<Regex> = OnceLock::new();
    static TARGET_FOOD: OnceLock<Regex> = OnceLock::new();
    static QUANTITY: OnceLock<Regex> = OnceLock::new();
    let classifier_source = CLASSIFIER_SOURCE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:team|teams|crew|crews|group|groups|squad|squads)\b").unwrap()
    });
    let classifier_target = CLASSIFIER_TARGET.get_or_init(|| {
        Regex::new(r"(?:一|1)\s*(?:個|个)\s*人馬(?:$|[\s，。！？、；：,.!?;:])").unwrap()
    });
    let sir = SIR.get_or_init(|| Regex::new(r"(?i)\bsir\b").unwrap());
    let medical = MEDICAL.get_or_init(|| Regex::new(r"(?i)\b(doctor|doctors|physician|nurse|patient|hospital|clinic|surgeon|medical)\b|醫生|醫師|醫院|病人|護士").unwrap());
    let military = MILITARY.get_or_init(|| Regex::new(r"(?i)\b(army|military|soldier|soldiers|police|officer|captain|commander|sergeant|general|lieutenant|colonel|major)\b|軍隊|軍官|士兵|警察|長官|上司").unwrap());
    let command = COMMAND.get_or_init(|| Regex::new(r"(?i)\b(stop|don't|do not|never|no more|drop|forget|leave|quit|avoid|refrain|not|mention|discuss|talk|speak|bring|say|tell|word|subject|matter|again|anymore)\b|\benough\s+(?:about|of)\s+(?:that|this|it)\b").unwrap());
    let wish = WISH
        .get_or_init(|| Regex::new(r"(?i)\bif\s+you\s+(?:wish|want|would\s+like)\s+to\b").unwrap());
    let eating = EATING.get_or_init(|| Regex::new(r"(?i)^\s*(?:eat|drink|take)\b").unwrap());
    let source_food = SOURCE_FOOD.get_or_init(|| Regex::new(r"(?i)\b(?:eat|eating|drink|drinking|take|taking|swallow|swallowing|consume|consuming)\b").unwrap());
    let source_number = SOURCE_NUMBER.get_or_init(|| {
        Regex::new(r"(?i)\b(?:[0-9]+|one|two|three|four|five|six|seven|eight|nine|ten|half)\b")
            .unwrap()
    });
    let target_food = TARGET_FOOD.get_or_init(|| Regex::new(r"[吃喝服]\s*[0-9一二三四五六七八九十百兩]+\s*(?:個|份|碗|盤|杯|口|塊|顆|片|隻|條|粒|錠)").unwrap());
    let quantity = QUANTITY.get_or_init(|| {
        Regex::new(r"[0-9一二三四五六七八九十百兩]+\s*(?:個|份|碗|盤|杯|口|塊|顆|片|隻|條)")
            .unwrap()
    });
    let mut result = Vec::new();
    for (index, cue) in cues.iter().enumerate() {
        if cue.locked || cue.original.trim().is_empty() || cue.translation.trim().is_empty() {
            continue;
        }
        let mut add = |code: &str, detail: &str| {
            result.push(Finding {
                cue_id: cue.id,
                severity: Severity::Warning,
                code: code.into(),
                detail: detail.into(),
            })
        };
        if classifier_source.is_match(&cue.original) && classifier_target.is_match(&cue.translation)
        {
            add(
                "semantic_classifier",
                "「一個人馬」的量詞可能不自然，請對照原文確認",
            );
        }
        if sir.is_match(&cue.original) && cue.translation.contains("長官") && {
            let neighbors = &cues[index.saturating_sub(4)..(index + 5).min(cues.len())];
            neighbors.iter().any(|c| medical.is_match(&c.original))
                && !neighbors.iter().any(|c| military.is_match(&c.original))
        } {
            add(
                "semantic_address",
                "醫療情境中的稱呼可能誤譯為長官，請確認上下文",
            );
        }
        if [
            "別再提",
            "不要再提",
            "不准再提",
            "別再說",
            "不要再說",
            "不准再說",
        ]
        .iter()
        .any(|phrase| cue.translation.contains(phrase))
            && !command.is_match(&cue.original)
        {
            add(
                "semantic_addition",
                "譯文可能額外加入禁止提及的命令，請對照原文",
            );
        }
        for (code, bad, _) in anchors(&cue.original, &cue.translation) {
            if bad {
                let detail = match code {
                    "semantic_departure" => "原文邀請一起離開，譯文可能誤成要求讓路",
                    "semantic_wait" => "原文要求等自己，譯文可能誤成停止",
                    "semantic_leave" => "原文要求別人別打擾自己，譯文可能誤成自己離開",
                    "semantic_desire" => "原文表示不願意，譯文可能誤成無法做到",
                    "semantic_time" => "譯文的今天、昨天或明天可能與原文不同",
                    "semantic_roles" => "譯文的動作主體與對象可能對調",
                    "semantic_negation" => "譯文可能漏掉原文的否定",
                    "semantic_condition" => "原文有條件，譯文可能誤成不論條件都成立",
                    _ => "譯文可能與原文的意圖不符，請對照原文",
                };
                add(code, detail);
            }
        }
        if wish
            .find(&cue.original)
            .is_some_and(|m| !eating.is_match(&cue.original[m.end()..]))
            && ((["想吃", "想喝"]
                .iter()
                .any(|phrase| cue.translation.contains(phrase))
                && quantity.is_match(&cue.translation))
                || (source_food.is_match(&cue.original)
                    && source_number.is_match(&cue.original)
                    && target_food.is_match(&cue.translation)
                    && ![
                        "想", "願", "要", "希望", "若", "如果", "打算", "盼", "假如", "欲",
                    ]
                    .iter()
                    .any(|phrase| cue.translation.contains(phrase))))
        {
            add(
                "semantic_intent",
                "條件句的意願與數量可能被錯置，請對照原文",
            );
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(id: usize, original: &str, translation: &str) -> Cue {
        Cue {
            id,
            original: original.into(),
            translation: translation.into(),
            ..Cue::default()
        }
    }
    #[test]
    fn classifier_warning_is_narrow_and_repeatable() {
        let source = "We formed a team.";
        let bad = [cue(1, source, "組了一個人馬。")];
        let first = findings(&bad);
        assert_eq!(
            first
                .iter()
                .filter(|f| f.code == "semantic_classifier")
                .count(),
            1
        );
        assert_eq!(
            serde_json::to_vec(&first).unwrap(),
            serde_json::to_vec(&findings(&bad)).unwrap()
        );
        for target in [
            "組了一隊人馬。",
            "一個人馬上出發。",
            "一個人馬座。",
            "組了一個團隊。",
        ] {
            assert!(
                !findings(&[cue(1, source, target)])
                    .iter()
                    .any(|f| f.code == "semantic_classifier"),
                "{target}"
            );
        }
        assert!(
            !findings(&[cue(1, "A person arrived.", "一個人馬上到了。")])
                .iter()
                .any(|f| f.code == "semantic_classifier")
        );
    }
    #[test]
    fn intent_conflicts_and_positive_candidates() {
        for (source, bad, good) in [
            ("‘Let’s\n go,’ Sam!", "讓一下。", "山姆，我們走吧。"),
            ("Wait for me!", "停下！", "等等我！"),
            ("Leave me alone.", "讓我離開。", "別煩我。"),
            ("I don't want to go.", "我不能去。", "我不想去。"),
        ] {
            let rows = [cue(1, source, bad)];
            assert!(!findings(&rows).is_empty(), "{source}");
            assert!(candidate_ok(&rows, 1, good), "{source}");
            assert!(!candidate_ok(&rows, 1, "好。"), "{source}");
            assert!(!candidate_ok(&rows, 1, bad), "{source}");
            assert!(findings(&[cue(1, source, good)]).is_empty(), "{source}");
        }
        assert!(!candidate_ok(
            &[cue(1, "Let's go!", "讓一下")],
            1,
            "不要走吧"
        ));
        assert!(!candidate_ok(
            &[cue(1, "Wait for me!", "停下")],
            1,
            "不要等我"
        ));
        for good in ["走吧", "我們走", "出發吧"] {
            assert!(candidate_ok(&[cue(1, "Let's go!", "讓一下")], 1, good));
        }
        for (source, target) in [
            ("Don't say let's go.", "讓一下"),
            ("Wait for him.", "停下"),
            ("I want to go.", "我不能去"),
        ] {
            assert!(findings(&[cue(1, source, target)]).is_empty(), "{source}");
        }
        let mut locked = cue(1, "Let's go!", "讓一下");
        locked.locked = true;
        assert!(!candidate_ok(&[locked], 1, "走吧"));
        assert!(!candidate_ok(&[cue(1, "Let's go!", "讓一下")], 1, " "));
        assert!(!candidate_ok(&[cue(1, "Let's go!", "走吧")], 1, "走吧"));
    }
    #[test]
    fn multiline_and_general_anchors() {
        let rows = [cue(1, "-Hello.\n-Let’s go, Doctor…", "你好。\n讓一下。")];
        assert!(findings(&rows)
            .iter()
            .any(|f| f.code == "semantic_departure"));
        assert!(candidate_ok(&rows, 1, "你好。\n醫生，走吧。"));
        assert!(!candidate_ok(&rows, 1, "走吧。"));
        assert!(!candidate_ok(&rows, 1, "走吧。\n讓一下。"));
        assert!(!candidate_ok(&rows, 1, "再見。\n走吧。"));
        for (source, bad, good, code) in [
            (
                "I arrived yesterday.",
                "我今天到了。",
                "我昨天到了。",
                "semantic_time",
            ),
            ("I help you.", "你幫我。", "我幫你。", "semantic_roles"),
            (
                "I don't trust you.",
                "我相信你。",
                "我不相信你。",
                "semantic_negation",
            ),
            (
                "If you call me, I will come.",
                "不管你打給我，我都會來。",
                "如果你打給我，我會來。",
                "semantic_condition",
            ),
        ] {
            let rows = [cue(1, source, bad)];
            assert!(findings(&rows).iter().any(|f| f.code == code), "{source}");
            assert!(candidate_ok(&rows, 1, good), "{source}");
            assert!(!candidate_ok(&rows, 1, "好。"), "{source}");
            assert!(findings(&[cue(1, source, good)])
                .iter()
                .all(|f| f.code != code));
        }
        let medical = [
            cue(1, "The doctor is here.", "醫生來了。"),
            cue(2, "Yes, sir.", "是，長官。"),
        ];
        assert!(candidate_ok(&medical, 2, "是，先生。"));
        assert!(!candidate_ok(&medical, 2, "是。"));
        assert!(!candidate_ok(&medical, 2, "您說得對。"));
        assert!(candidate_ok(&medical, 2, "是，醫師。"));
        assert!(candidate_ok(&[cue(1, "‘Let’s go.’", "讓一下")], 1, "走吧"));
        let condition = [cue(
            1,
            "If you wish to continue, take two tablets.",
            "吃兩顆藥。",
        )];
        assert!(candidate_ok(&condition, 1, "如果想繼續，就吃兩顆藥。"));
        assert!(!candidate_ok(&condition, 1, "好。"));
        let recover = [cue(
            1,
            "If you want to recover, take two tablets.",
            "吃兩顆藥。",
        )];
        assert!(candidate_ok(&recover, 1, "如果想康復，就吃兩顆藥。"));
    }
    #[test]
    fn medical_address_needs_context_and_excludes_military() {
        let mut cues = vec![
            cue(1, "The doctor is here.", "醫生來了。"),
            cue(2, "Yes, sir.", "是，長官。"),
        ];
        assert_eq!(findings(&cues)[0].code, "semantic_address");
        assert!(findings(&[
            cue(1, "Doctor is here.", "醫生來了。"),
            cue(2, "Yes, sir.", "長官。"),
            cue(3, "Yes, sir.", "長官。")
        ])
        .iter()
        .any(|f| f.cue_id == 3));
        assert!(findings(&[
            cue(1, "Doctor is here.", "醫生來了。"),
            cue(2, "Hello.", "你好。"),
            cue(3, "Hello.", "你好。"),
            cue(4, "Hello.", "你好。"),
            cue(5, "Yes, sir.", "長官。")
        ])
        .iter()
        .any(|f| f.cue_id == 5));
        cues.push(cue(3, "The captain is here.", "隊長來了。"));
        assert!(findings(&cues).is_empty());
        assert!(findings(&[cue(1, "Yes, sir.", "是，長官。")]).is_empty());
        assert!(findings(&[
            cue(1, "The doctor is here.", "醫生來了。"),
            cue(2, "Yes, sir.", "是，先生。")
        ])
        .is_empty());
    }
    #[test]
    fn addition_requires_absence_of_source_support() {
        assert_eq!(
            findings(&[cue(1, "I understand.", "我明白，別再提了。")])[0].code,
            "semantic_addition"
        );
        assert_eq!(
            findings(&[cue(
                1,
                "Enough of what you lost.",
                "你已失去太多，別再提了。"
            )])[0]
                .code,
            "semantic_addition"
        );
        for source in [
            "Don't mention it again.",
            "Drop the subject.",
            "Enough about that.",
            "Not another word.",
        ] {
            assert!(
                findings(&[cue(1, source, "別再提了。")]).is_empty(),
                "{source}"
            );
        }
    }
    #[test]
    fn missing_conditional_intent_requires_food_and_quantity() {
        let source = "If you wish to recover, take two tablets.";
        assert_eq!(
            findings(&[cue(1, source, "吃兩顆藥。")])[0].code,
            "semantic_intent"
        );
        for target in [
            "如果你想康復，就吃兩顆藥。",
            "願意康復就吃兩顆藥。",
            "吃藥。",
        ] {
            assert!(findings(&[cue(1, source, target)]).is_empty(), "{target}");
        }
        for source in [
            "If you wish to eat two tablets.",
            "If you wish to recover, take medicine.",
            "If you wish to recover, see two doctors.",
        ] {
            assert!(
                findings(&[cue(1, source, "吃兩顆藥。")]).is_empty(),
                "{source}"
            );
        }
    }
    #[test]
    fn conditional_intent_and_skipped_rows() {
        assert_eq!(
            findings(&[cue(
                1,
                "If you wish to continue, take some food.",
                "如果你想吃三份，就繼續。"
            )])[0]
                .code,
            "semantic_intent"
        );
        assert!(findings(&[cue(
            1,
            "If you wish to continue, take some food.",
            "如果你想繼續，就拿些食物。"
        )])
        .is_empty());
        assert!(findings(&[cue(1, "I wish to eat.", "我想吃兩碗。")]).is_empty());
        for verb in ["eat", "drink", "take"] {
            assert!(findings(&[cue(
                1,
                &format!("If you want to {verb} two portions."),
                "如果你想吃兩份。"
            )])
            .is_empty());
        }
        let mut locked = cue(1, "I understand.", "別再提了。");
        locked.locked = true;
        assert!(findings(&[
            locked,
            cue(2, "", "別再提了。"),
            cue(3, "I understand.", " ")
        ])
        .is_empty());
    }
}
