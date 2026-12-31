//! 不包含使用者輸入的提示詞摘錄。
use crate::{
    engine::{self, FlowRoute},
    model::{AdvancedSettings, Mode},
    qa,
};

fn data(core: &str) -> String {
    format!("{core}【資料】")
}

pub fn templates(
    station: usize,
    settings: &AdvancedSettings,
    mode: Mode,
) -> Vec<(&'static str, String)> {
    let route = engine::flow_route(settings);
    let mut effective = settings.clone();
    if effective.v11.quality > 0 {
        effective.review_v6 = true;
        effective.review_v8 = true;
        effective.review_v9 = true;
        effective.review_v10 = true;
    }
    let settings = &effective;
    let mut out = Vec::new();
    match station {
        1 => out.push(("整理專有名詞", data(crate::glossary::GUIDE_GLOSSARY))),
        2 if settings.hybrid_draft => {}
        2 => {
            let mut text = String::new();
            if settings.review_v10 {
                text.push_str(qa::v10::STYLE);
                text.push(' ');
                text.push_str(qa::v10::CHECKS);
                text.push(' ');
            }
            text.push_str(qa::v10::FAITHFUL_DIALOGUE);
            let quick = engine::effective_translation_mode(settings, mode) == Mode::Quick;
            let neighbours = if quick { "[]" } else { "【相鄰字幕】" };
            let summaries = if quick { "" } else { "【摘要】" };
            if let Some(language) = settings.source_language.as_deref() {
                let note = if language == "und" {
                    "Detect the subtitle source language automatically."
                } else {
                    "The subtitle source language code is 【來源語言】."
                };
                text.insert_str(0, note);
                text.insert(note.len(), ' ');
            }
            text.push_str(&format!(" Translate into {}.{}{}{}{} Mode: 【模式】. Additional instructions: 【指示資料】. 【單句提示】 Context: 【片介】 {summaries}. Neighbouring subtitles: {neighbours}. Terms: 【詞表】. Characters: 【角色】. Subtitles: 【字幕】", engine::translation_target(settings), if settings.review_v8 { engine::GUIDE_GLOSSARY } else { "" }, engine::GUIDE_TRANSLATE, engine::memory_instruction(settings), engine::GUIDE_TRANSLATE_RULES));
            out.push(("翻譯字幕", text));
            out.push(("遇到連續長音時", engine::GUIDE_VOICE.to_owned()));
            if route == FlowRoute::Smart {
                out.push(("補譯仍不過時列出譯法", data(engine::GUIDE_OPTIONS)));
            }
            if engine::compares_draft(settings, mode) {
                out.push(("校訂初稿", data(qa::v10::GUIDE_DRAFT)));
                out.push((
                    "獨立比對初稿與校訂",
                    format!(
                        "{}【資料】{}【資料】",
                        qa::v10::GUIDE_BLIND,
                        qa::v10::GUIDE_BLIND_RULES
                    ),
                ));
            }
            if route == FlowRoute::Story {
                out.push(("整理故事線索", data(crate::v11::GUIDE_STORY)));
            }
        }
        3 => {
            if route == FlowRoute::Smart {
                for (title, core) in [
                    ("智慧風險分流", crate::smart::GUIDE_RISK),
                    ("批次修正", crate::smart::GUIDE_BATCH),
                    ("失敗單句重試", crate::smart::GUIDE_RETRY),
                    ("最後單句風險快篩", crate::smart::GUIDE_FINAL_RISK),
                    ("最後單句修正", crate::smart::GUIDE_FINAL_EDIT),
                    ("單句修正", crate::smart::GUIDE_SINGLE),
                    ("正反比對", crate::smart::GUIDE_COMPARE),
                ] {
                    out.push((
                        title,
                        format!("{}\n只回 JSON，不要審核摘要、說明或 Markdown。", data(core)),
                    ));
                }
            } else if !matches!(engine::review_strategy(mode), qa::ai::Strategy::Off)
                && !(route == FlowRoute::Story && settings.review_v11)
            {
                out.push(("逐句審校", data(qa::ai::GUIDE_REVIEW)));
                if settings.review_v10 {
                    out.push(("語意風險重譯", data(qa::v6::constrained::GUIDE_RETRANSLATE)));
                    out.push(("候選正反比對", data(qa::v6::GUIDE_V10_BLIND)));
                    out.push(("整組後續回查", data(qa::v6::GUIDE_V10_FINAL)));
                }
            }
            if route == FlowRoute::Story {
                let independent = settings.v11.deep && settings.v11.independent;
                let ranked = independent && settings.v11.ranked;
                if ranked {
                    for (title, core) in [
                        ("故事場景分析", crate::v11::GUIDE_BALLOT_SCENE),
                        ("獨立候選翻譯", crate::v11::GUIDE_BALLOT_EDIT),
                        ("候選投票", crate::v11::GUIDE_BALLOT_VOTE),
                    ] {
                        out.push((title, data(core)));
                    }
                    if settings.v11.semantic {
                        for (title, core) in [
                            ("語意診斷", crate::v11::GUIDE_SEMANTIC_CHECK),
                            ("語意修正", crate::v11::GUIDE_SEMANTIC_EDIT),
                            ("語意盲評", crate::v11::GUIDE_SEMANTIC_VOTE),
                        ] {
                            out.push((title, data(core)));
                        }
                    }
                }
                if !settings.v11.deep && !ranked {
                    out.push(("故事校訂", data(crate::v11::GUIDE_STORY_EDIT)));
                }
                if settings.v11.deep && !ranked && (!independent || settings.v11.quality == 2) {
                    out.push(("深入故事校訂", data(crate::v11::GUIDE_DEEP)));
                }
                if independent && !ranked {
                    out.push((
                        "獨立重譯",
                        format!(
                            "{}【重譯重點】{}【詞表】",
                            crate::v11::GUIDE_INDEPENDENT,
                            crate::v11::GUIDE_INDEPENDENT_RULES
                        ),
                    ));
                    out.push(("故事校訂反證", format!("{}【目標編號】,\"improved\":false,\"source\":\"原文短引文\",\"reason\":\"短原因\"}}]}}。字幕與譯文：【資料】", crate::v11::GUIDE_COUNTER)));
                }
            }
        }
        5 => out.push((
            "獨立逐條評讀",
            data(crate::final_review::critic::GUIDE_CRITIC),
        )),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn story_routes_follow_effective_flags() {
        let mut s = AdvancedSettings::default();
        s.v11.quality = 1;
        s.v11.ranked = true;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "故事校訂"));
        assert!(templates(2, &s, Mode::Standard)[0]
            .1
            .contains(engine::GUIDE_GLOSSARY));
        s.v11.deep = true;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "深入故事校訂"));
        s.v11.independent = true;
        s.v11.ranked = false;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "獨立重譯"));
        assert!(!templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "深入故事校訂"));
        s.v11.quality = 2;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "深入故事校訂"));
        s.v11.ranked = true;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "候選投票"));
        s.v11.semantic = true;
        assert!(templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "語意診斷"));
        assert!(!templates(3, &s, Mode::Standard)
            .iter()
            .any(|(n, _)| *n == "故事校訂"));
    }
    #[test]
    fn hybrid_draft_does_not_claim_builtin_prompts() {
        let s = AdvancedSettings {
            hybrid_draft: true,
            ..Default::default()
        };
        assert!(templates(2, &s, Mode::Full).is_empty());
    }
    #[test]
    fn routes_and_private_data() {
        let mut s = AdvancedSettings {
            summary: "PRIVATE_SUMMARY".into(),
            instructions: "PRIVATE_INSTRUCTIONS".into(),
            source_language: Some("PRIVATE_LANGUAGE".into()),
            ..Default::default()
        };
        let translation = &templates(2, &s, Mode::Full)[0].1;
        assert!(templates(2, &s, Mode::Full)
            .iter()
            .any(|(_, prompt)| prompt == engine::GUIDE_VOICE));
        assert!(translation.contains(engine::translation_target(&s)));
        assert!(translation.contains(engine::GUIDE_TRANSLATE_RULES));
        assert!(translation.contains(engine::memory_instruction(&s)));
        assert!(translation.contains("【來源語言】"));
        assert!(!templates(2, &s, Mode::Quick)[0].1.contains("【摘要】"));
        assert!(translation.contains("Terms: 【詞表】"));
        assert!(templates(2, &s, Mode::Quick)[0]
            .1
            .contains("Neighbouring subtitles: []"));
        s.v11.quality = 1;
        assert!(templates(2, &s, Mode::Quick)[0]
            .1
            .contains("Neighbouring subtitles: 【相鄰字幕】"));
        s.v11.quality = 0;
        assert!(templates(0, &s, Mode::Full).is_empty());
        assert!(templates(3, &s, Mode::Standard).is_empty());
        assert!(!templates(3, &s, Mode::Full).is_empty());
        s.select_review(10);
        assert!(templates(2, &s, Mode::Full)
            .iter()
            .any(|(n, _)| *n == "校訂初稿"));
        assert!(!templates(2, &s, Mode::Quick)
            .iter()
            .any(|(n, _)| *n == "校訂初稿"));
        s.select_review(11);
        assert!(templates(3, &s, Mode::Full)
            .iter()
            .any(|(n, _)| *n == "智慧風險分流"));
        assert!(templates(3, &s, Mode::Full)
            .iter()
            .any(|(n, text)| *n == "智慧風險分流" && text.contains(crate::smart::GUIDE_RISK)));
        assert!(templates(5, &s, Mode::Full)
            .iter()
            .any(|(n, text)| *n == "獨立逐條評讀"
                && text.contains(crate::final_review::critic::GUIDE_CRITIC)));
        for station in 0..7 {
            for (_, text) in templates(station, &s, Mode::Full) {
                assert!(!text.contains("PRIVATE_"));
            }
        }
    }
}
