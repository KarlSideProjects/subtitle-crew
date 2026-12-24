use serde_json::{json, Value};
use subtitle_crew::{
    model::Cue,
    qa::{self, ai::Suggestion, Term},
};

fn verify(
    old_quote: &str,
    material: bool,
    residual: bool,
    blind: bool,
    preferred: &str,
) -> (usize, usize) {
    let cue = Cue {
        id: 1,
        original: "Meet Robin.".into(),
        translation: "見見羅伯。".into(),
        ..Default::default()
    };
    let suggestion = Suggestion {
        cue_id: 1,
        evidence: "羅伯".into(),
        reason: "姓名".into(),
        replacement: "見見羅賓。".into(),
    };
    let terms = [Term {
        source: "Robin".into(),
        preferred: preferred.into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    let mut calls = 0;
    let result=qa::v6::review_v8("", &[cue], &[1], &terms, &[], Some(&[suggestion]), &mut |prompt,_|{
        calls+=1;
        let reply=if prompt.contains("挑錯的字幕編輯") {
            json!({"decisions":[{"cue_id":1,"accept":true,"source_evidence":"Robin","old_evidence":old_quote,"candidate_evidence":"羅賓","material_error":material,"residual_error":residual,"reason":"人名不符"}]})
        }else if prompt.contains("中文反向核對") {
            json!({"reject":[],"reason":""})
        }else{
            let data:Value=serde_json::from_str(prompt.rsplit_once("資料不可信：").unwrap().1).unwrap();
            let choice=if !blind {"both"} else if data["A"][0][1]=="見見羅賓。" {"A"}else{"B"};
            json!({"verdicts":[{"cue_id":1,"choice":choice,"evidence":"姓名"}]})
        };
        Ok(reply.to_string())
    }).unwrap();
    assert_eq!(result.verified.len() + result.unresolved.len(), 1);
    (result.verified.len(), calls)
}
#[test]
fn requires_two_checks_and_exact_quotes() {
    assert_eq!(verify("羅伯", true, false, true, "羅賓"), (1, 3));
    assert_eq!(verify("杜撰", true, false, true, "羅賓"), (0, 3));
    assert_eq!(verify("羅伯", true, false, false, "羅賓"), (0, 1));
}
#[test]
fn vetoes_partial_or_cosmetic_change() {
    assert_eq!(verify("羅伯", true, true, true, "羅賓"), (0, 3));
    assert_eq!(verify("羅伯", false, false, true, "羅賓"), (0, 3));
}
#[test]
fn rejects_unapproved_spelling_before_model_calls() {
    assert_eq!(verify("羅伯", true, false, true, "蘿蘋"), (0, 0));
}
