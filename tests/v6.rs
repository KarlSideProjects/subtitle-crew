use subtitle_crew::{
    model::Cue,
    qa::{self, ai::Suggestion},
};

#[test]
fn fixed_blind_review_hides_original_and_reason() {
    let cues = vec![Cue {
        id: 1,
        original: "Hello.".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    let items = vec![Suggestion {
        cue_id: 1,
        evidence: "Hello".into(),
        reason: "secret".into(),
        replacement: "您好。".into(),
    }];
    let result = qa::v6::review(
        "",
        &cues,
        &[1],
        &[],
        &[],
        Some(&items),
        &mut |prompt, level| {
            assert_eq!(level, "off");
            assert!(!prompt.contains("secret"));
            if prompt.contains("中文反向核對") {
                assert!(!prompt.contains("你好。"));
                return Ok(r#"{"reject":[],"reason":""}"#.into());
            }
            let data: serde_json::Value =
                serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
            assert_eq!(data["context"].as_array().unwrap().len(), 0);
            let choice = if data["A"].to_string().contains("您好") {
                "A"
            } else {
                "B"
            };
            Ok(
                serde_json::json!({"verdicts":[{"cue_id":1,"choice":choice,"evidence":"問候"}]})
                    .to_string(),
            )
        },
    )
    .unwrap();
    assert_eq!(result.verified.len(), 1);
    assert!(result.unresolved.is_empty());
    assert_eq!(result.detected[0].reason, "secret");
    assert!(result.verified[0].reason.contains("問候"));
}

#[test]
fn network_errors_propagate() {
    let cues = vec![Cue {
        id: 1,
        original: "Hello.".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    let items = vec![Suggestion {
        cue_id: 1,
        evidence: "Hello".into(),
        reason: "錯誤".into(),
        replacement: "您好。".into(),
    }];
    assert!(
        qa::v6::review("", &cues, &[1], &[], &[], Some(&items), &mut |_, _| Err(
            "offline".into()
        ))
        .is_err()
    );
}

fn sample(id: usize, original: &str, old: &str, new: &str) -> (Cue, Suggestion) {
    (
        Cue {
            id,
            original: original.into(),
            translation: old.into(),
            ..Default::default()
        },
        Suggestion {
            cue_id: id,
            evidence: original.into(),
            reason: "問題".into(),
            replacement: new.into(),
        },
    )
}

#[test]
fn partial_acceptance_and_linked_chain() {
    for (sources, expected) in [
        (vec!["First.", "Second.", "Third."], 2),
        (vec!["First", "then second", "then third."], 0),
    ] {
        let pairs: Vec<_> = sources
            .iter()
            .enumerate()
            .map(|(i, source)| sample(i + 1, source, "你好。", "您好。"))
            .collect();
        let cues: Vec<_> = pairs.iter().map(|p| p.0.clone()).collect();
        let items: Vec<_> = pairs.iter().map(|p| p.1.clone()).collect();
        let result = qa::v6::review("", &cues, &[1, 2, 3], &[], &[], Some(&items), &mut |prompt, _| {
            if prompt.contains("中文反向核對") { return Ok(r#"{"reject":[],"reason":""}"#.into()); }
            let data: serde_json::Value = serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
            let choice = if data["A"].to_string().contains("您好") { "A" } else { "B" };
            Ok(serde_json::json!({"verdicts":[{"cue_id":1,"choice":choice,"evidence":"比對"},{"cue_id":2,"choice":"both","evidence":"比對"},{"cue_id":3,"choice":choice,"evidence":"比對"}]}).to_string())
        }).unwrap();
        assert_eq!(result.verified.len(), expected);
    }
}

#[test]
fn missing_id_retries_then_fails() {
    let (cue, item) = sample(1, "Hello.", "你好。", "您好。");
    let mut levels = Vec::new();
    let result = qa::v6::review(
        "",
        &[cue],
        &[1],
        &[],
        &[],
        Some(&[item]),
        &mut |_, level| {
            levels.push(level.to_owned());
            Ok(r#"{"verdicts":[]}"#.into())
        },
    );
    assert!(result.is_err());
    assert_eq!(levels, ["off", "low"]);
}

#[test]
fn reverse_rejects_and_invalid_response_retries() {
    let (cue, item) = sample(1, "Hello.", "你好。", "您好。");
    let mut reverse_calls = 0;
    let result = qa::v6::review(
        "",
        &[cue],
        &[1],
        &[],
        &[],
        Some(&[item]),
        &mut |prompt, level| {
            if prompt.contains("中文反向核對") {
                reverse_calls += 1;
                if reverse_calls == 1 {
                    assert_eq!(level, "off");
                    return Ok(r#"{"reject":[9],"reason":"錯"}"#.into());
                }
                assert_eq!(level, "low");
                return Ok(r#"{"reject":[1],"reason":"意思不同"}"#.into());
            }
            let data: serde_json::Value =
                serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
            let choice = if data["A"].to_string().contains("您好") {
                "A"
            } else {
                "B"
            };
            Ok(
                serde_json::json!({"verdicts":[{"cue_id":1,"choice":choice,"evidence":"比對"}]})
                    .to_string(),
            )
        },
    )
    .unwrap();
    assert!(result.verified.is_empty());
    assert_eq!(result.unresolved, vec![1]);
    assert_eq!(reverse_calls, 2);
}

#[test]
fn real_target_ids_appear_in_examples_and_retry() {
    let (cue, item) = sample(42, "Hello.", "你好。", "您好。");
    let mut calls = 0;
    let result = qa::v6::review(
        "",
        &[cue],
        &[42],
        &[],
        &[],
        Some(&[item]),
        &mut |prompt, level| {
            calls += 1;
            assert!(prompt.contains("42"));
            if calls == 1 {
                assert!(prompt.contains("\"cue_id\":42"));
                return Ok("{}".into());
            }
            if calls == 2 {
                assert_eq!(level, "low");
                assert!(prompt.contains("[42]"));
                return Ok(r#"{"verdicts":[{"cue_id":42,"choice":"A","evidence":"比對"}]}"#.into());
            }
            assert!(prompt.contains("\"reject\":[42]"));
            Ok(r#"{"reject":[],"reason":""}"#.into())
        },
    );
    assert!(result.is_ok());
}

#[test]
fn complete_question_and_unbalanced_quotes_are_guarded() {
    for (source, old, new) in [
        ("Where are you?", "你在哪裡？", "你在這裡。"),
        ("He said \"hello\".", "他說「你好」。", "他說「您好。"),
    ] {
        let (cue, item) = sample(1, source, old, new);
        let result = qa::v6::review("", &[cue], &[1], &[], &[], Some(&[item]), &mut |_, _| {
            panic!("守門未攔截")
        })
        .unwrap();
        assert!(result.verified.is_empty());
    }
}

#[test]
fn reverse_conflict_requires_cited_arbitration() {
    for (evidence, accepted) in [("Hello", true), ("not present", false)] {
        let (cue, item) = sample(42, "Hello.", "你好。", "您好。");
        let mut calls = 0;
        let result = qa::v6::review("", &[cue], &[42], &[], &[], Some(&[item]), &mut |prompt, level| {
            calls += 1;
            if prompt.contains("衝突仲裁") {
                assert_eq!(level, "low");
                return Ok(serde_json::json!({"decisions":[{"cue_id":42,"accept":true,"source_evidence":evidence,"candidate_evidence":"您好"}]}).to_string());
            }
            if prompt.contains("中文反向核對") { return Ok(r#"{"reject":[42],"reason":"有錯","evidence":"不存在"}"#.into()); }
            let data: serde_json::Value = serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
            let choice = if data["A"].to_string().contains("您好") { "A" } else { "B" };
            Ok(serde_json::json!({"verdicts":[{"cue_id":42,"choice":choice,"evidence":"比對"}]}).to_string())
        }).unwrap();
        assert_eq!(!result.verified.is_empty(), accepted);
        assert_eq!(calls, 3);
    }
}

#[test]
fn dependent_partial_verdict_is_arbitrated_as_a_group() {
    let pairs = [
        sample(11, "First", "你好。", "您好。"),
        sample(12, "then second.", "晚安。", "晚上好。"),
    ];
    let cues: Vec<_> = pairs.iter().map(|pair| pair.0.clone()).collect();
    let items: Vec<_> = pairs.iter().map(|pair| pair.1.clone()).collect();
    let mut arbitrated = false;
    let result = qa::v6::review("", &cues, &[11,12], &[], &[], Some(&items), &mut |prompt, _| {
        if prompt.contains("衝突仲裁") {
            arbitrated = true;
            return Ok(serde_json::json!({"decisions":[{"cue_id":11,"accept":true,"source_evidence":"First","candidate_evidence":"您好"},{"cue_id":12,"accept":true,"source_evidence":"second","candidate_evidence":"晚上好"}]}).to_string());
        }
        if prompt.contains("中文反向核對") { return Ok(r#"{"reject":[],"reason":"","evidence":""}"#.into()); }
        let data: serde_json::Value = serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
        let choice = if data["A"].to_string().contains("您好") { "A" } else { "B" };
        Ok(serde_json::json!({"verdicts":[{"cue_id":11,"choice":choice,"evidence":"比對"},{"cue_id":12,"choice":"both","evidence":"比對"}]}).to_string())
    }).unwrap();
    assert!(arbitrated);
    assert_eq!(result.verified.len(), 2);
}

#[test]
fn fixed_pure_script_difference_is_detected_but_not_a_semantic_fix() {
    let (cue, item) = sample(7, "Get ready.", "准备好了。", "準備好了。");
    let result = qa::v6::review("", &[cue], &[7], &[], &[], Some(&[item]), &mut |_, _| {
        panic!("字形等價不應呼叫模型")
    })
    .unwrap();
    assert_eq!(result.detected.len(), 1);
    assert!(result.verified.is_empty());
    assert!(result.unresolved.is_empty());
}

#[test]
fn mixed_script_candidate_matches_traditional_term_and_is_reviewed() {
    let (cue, item) = sample(9, "Alice went home.", "爱丽丝走了。", "爱丽丝回家了。");
    let term = qa::Term {
        source: "Alice".into(),
        preferred: "愛麗絲".into(),
        aliases: vec![],
        forbidden: vec![],
    };
    let result = qa::v6::review(
        "",
        &[cue],
        &[9],
        &[term],
        &[],
        Some(&[item]),
        &mut |prompt, _| {
            if prompt.contains("中文反向核對") {
                return Ok(r#"{"reject":[],"reason":""}"#.into());
            }
            let data: serde_json::Value =
                serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
            let choice = if data["A"].to_string().contains("回家") {
                "A"
            } else {
                "B"
            };
            Ok(
                serde_json::json!({"verdicts":[{"cue_id":9,"choice":choice,"evidence":"比對"}]})
                    .to_string(),
            )
        },
    )
    .unwrap();
    assert_eq!(result.verified.len(), 1);
    assert_eq!(result.verified[0].replacement, "爱丽丝回家了。");
}
