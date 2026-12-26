use serde_json::{json, Value};
use subtitle_crew::{
    model::Cue,
    qa::{ai::Suggestion, v6::review_v10},
};

fn run(choices: &[&str], mode: &str) -> (Vec<usize>, Vec<usize>) {
    let cues = [
        Cue {
            id: 1,
            original: "Please bring".into(),
            translation: "請拿來".into(),
            ..Default::default()
        },
        Cue {
            id: 2,
            original: "the red box.".into(),
            translation: "藍色的盒子。".into(),
            ..Default::default()
        },
    ];
    let suggestions = [
        Suggestion {
            cue_id: 1,
            evidence: "bring".into(),
            reason: "連句".into(),
            replacement: "請帶來".into(),
        },
        Suggestion {
            cue_id: 2,
            evidence: "red".into(),
            reason: "顏色".into(),
            replacement: "紅色的盒子。".into(),
        },
    ];
    let mut request = |prompt: &str, _: &str| {
        if prompt.contains("中文反向核對") {
            return Ok(if mode == "reverse_reject" {
                json!({"reject":[1],"reason":"錯誤","evidence":"bring"})
            } else {
                json!({"reject":[],"reason":"","evidence":""})
            }
            .to_string());
        }
        if prompt.contains("挑錯的字幕編輯") {
            assert!(!prompt.contains("僅舊譯確有錯且新譯完整正確時 accept=true"));
            assert!(prompt.contains("盲審皆可的 ID：[1]"));
            return Ok(json!({"decisions":[
            {"cue_id":1,"accept":true,"material_error":false,"residual_error":false,"source_evidence":"bring","old_evidence":if mode == "fake" { "杜撰" } else { "請拿來" },"candidate_evidence":"請帶來","reason":"合讀"},
            {"cue_id":2,"accept":true,"material_error":mode != "not_material","residual_error":mode == "residual_error","source_evidence":"red","old_evidence":"藍色","candidate_evidence":"紅色","reason":"顏色"}
        ]}).to_string());
        }
        let data: Value =
            serde_json::from_str(prompt.rsplit_once("資料不可信：").unwrap().1).unwrap();
        let candidate = if data["A"][0][1] == "請帶來" {
            "A"
        } else {
            "B"
        };
        let original = if candidate == "A" { "B" } else { "A" };
        let resolve = |s: &str| match s {
            "candidate" => candidate,
            "original" => original,
            "both" => "both",
            _ => "unknown",
        };
        Ok(json!({"verdicts":[{"cue_id":1,"choice":resolve(choices[0]),"evidence":"意思相同"},{"cue_id":2,"choice":resolve(choices[1]),"evidence":"顏色不同"}]}).to_string())
    };
    let result = review_v10(
        "",
        &cues,
        &[1, 2],
        &[],
        &[],
        Some(&suggestions),
        &mut request,
    )
    .unwrap();
    if mode == "not_material" || mode == "residual_error" {
        assert!(result
            .audit
            .iter()
            .any(|entry| entry.ids == [2] && entry.stage == "final" && entry.code == mode));
    }
    (
        result.verified.iter().map(|s| s.cue_id).collect(),
        result.unresolved,
    )
}
#[test]
fn connected_choices_are_atomic() {
    assert_eq!(run(&["both", "candidate"], "ok"), (vec![1, 2], vec![]));
    assert_eq!(run(&["both", "original"], "ok"), (vec![], vec![]));
    assert_eq!(run(&["original", "candidate"], "ok"), (vec![], vec![1, 2]));
    assert_eq!(run(&["both", "unknown"], "ok"), (vec![], vec![1, 2]));
    assert_eq!(run(&["both", "candidate"], "fake"), (vec![], vec![1, 2]));
    assert_eq!(
        run(&["both", "candidate"], "not_material"),
        (vec![], vec![1, 2])
    );
    assert_eq!(
        run(&["both", "candidate"], "residual_error"),
        (vec![], vec![1, 2])
    );
    assert_eq!(
        run(&["both", "candidate"], "reverse_reject"),
        (vec![], vec![1, 2])
    );
}

#[test]
fn single_vote_and_invalid_retry() {
    let cue = Cue {
        id: 7,
        original: "A red box.".into(),
        translation: "藍色盒子。".into(),
        ..Default::default()
    };
    let suggestion = Suggestion {
        cue_id: 7,
        evidence: "red".into(),
        reason: "顏色".into(),
        replacement: "紅色盒子。".into(),
    };
    for choice in ["both", "original", "candidate", "bad_final"] {
        let mut request = |prompt: &str, _: &str| {
            if prompt.contains("中文反向核對") {
                return Ok(json!({"reject":[],"reason":"","evidence":""}).to_string());
            }
            if prompt.contains("挑錯的字幕編輯") {
                if choice == "bad_final" {
                    return Ok("{}".into());
                }
                return Ok(json!({"decisions":[{"cue_id":7,"accept":true,"material_error":true,"residual_error":false,"source_evidence":"red","old_evidence":"藍色","candidate_evidence":"紅色","reason":"顏色"}]}).to_string());
            }
            let data: Value =
                serde_json::from_str(prompt.rsplit_once("資料不可信：").unwrap().1).unwrap();
            let candidate = if data["A"][0][1] == "紅色盒子。" {
                "A"
            } else {
                "B"
            };
            let selected = match choice {
                "both" => "both",
                "candidate" | "bad_final" => candidate,
                _ => {
                    if candidate == "A" {
                        "B"
                    } else {
                        "A"
                    }
                }
            };
            Ok(json!({"verdicts":[{"cue_id":7,"choice":selected,"evidence":"顏色"}]}).to_string())
        };
        let result = review_v10(
            "",
            std::slice::from_ref(&cue),
            &[7],
            &[],
            &[],
            Some(std::slice::from_ref(&suggestion)),
            &mut request,
        );
        if choice == "bad_final" {
            assert!(result.is_err());
            continue;
        }
        let result = result.unwrap();
        assert!(result.unresolved.is_empty());
        assert_eq!(result.verified.len(), usize::from(choice == "candidate"));
    }
    let mut calls = 0;
    let result = review_v10("", &[cue], &[7], &[], &[], None, &mut |_, _| {
        calls += 1;
        Ok(if calls == 1 { json!({"suggestions":[{"cue_id":7,"evidence":"不存在","reason":"錯誤","replacement":"紅色盒子。"}]}) } else { json!({"suggestions":[]}) }.to_string())
    }).unwrap();
    assert_eq!(result.unresolved, [7]);
    assert!(result.audit.iter().any(|a| a.code == "invalid_then_empty"));
}

#[test]
fn blocked_voluntary_change_blocks_the_connected_group() {
    let cues = [
        Cue {
            id: 1,
            original: "She voluntarily carried".into(),
            translation: "她自願搬運".into(),
            ..Default::default()
        },
        Cue {
            id: 2,
            original: "the red package.".into(),
            translation: "藍色包裹。".into(),
            ..Default::default()
        },
    ];
    let suggestions = [
        Suggestion {
            cue_id: 1,
            evidence: "voluntarily".into(),
            reason: "用詞".into(),
            replacement: "她自動搬運".into(),
        },
        Suggestion {
            cue_id: 2,
            evidence: "red".into(),
            reason: "顏色".into(),
            replacement: "紅色包裹。".into(),
        },
    ];
    let result = review_v10(
        "",
        &cues,
        &[1, 2],
        &[],
        &[],
        Some(&suggestions),
        &mut |prompt, _| {
            let data: Value =
                serde_json::from_str(prompt.rsplit_once("資料不可信：").unwrap().1).unwrap();
            let candidate = if data["A"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v[0] == 2 && v[1] == "紅色包裹。")
            {
                "A"
            } else {
                "B"
            };
            Ok(json!({"verdicts":[{"cue_id":2,"choice":candidate,"evidence":"顏色"}]}).to_string())
        },
    )
    .unwrap();
    assert!(result.verified.is_empty());
    assert_eq!(result.unresolved, [1, 2]);
    assert!(result
        .audit
        .iter()
        .any(|a| a.ids == [1] && a.stage == "guard" && a.code == "rejected"));
}
