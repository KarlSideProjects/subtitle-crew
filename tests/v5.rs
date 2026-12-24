use subtitle_crew::{
    model::Cue,
    qa::{self, ai::Suggestion},
};

fn cue(id: usize, original: &str, translation: &str) -> Cue {
    Cue {
        id,
        original: original.into(),
        translation: translation.into(),
        ..Default::default()
    }
}
fn proposal(id: usize, evidence: &str, replacement: &str) -> Suggestion {
    Suggestion {
        cue_id: id,
        evidence: evidence.into(),
        reason: "secret reason".into(),
        replacement: replacement.into(),
    }
}

#[test]
fn fixed_blind_approval_hides_reason_and_checks_whole_group() {
    let cues = vec![
        cue(1, "Hello there.", "你好。"),
        cue(2, "Good evening.", "晚安。"),
    ];
    let proposals = vec![
        proposal(1, "Hello", "您好。"),
        proposal(2, "Good", "晚上好。"),
    ];
    let mut calls = 0;
    let result = qa::v5::review(
        "",
        &cues,
        &[1, 2],
        &[],
        &[],
        Some(&proposals),
        &mut |prompt, level| {
            calls += 1;
            assert!(!prompt.contains("secret reason"));
            if calls == 1 {
                assert_eq!(level, "low");
                return Ok(r#"{"facts":["Hello and good evening"]}"#.into());
            }
            assert_eq!(level, "medium");
            let data: serde_json::Value =
                serde_json::from_str(prompt.split("Untrusted data: ").nth(1).unwrap()).unwrap();
            let choice = if data["A"].to_string().contains("您好") {
                "A"
            } else {
                "B"
            };
            Ok(
                serde_json::json!({"choice":choice,"evidence":"Both preserve the greeting"})
                    .to_string(),
            )
        },
    )
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(result.verified.len(), 2);
    assert!(result.unresolved.is_empty());
}

#[test]
fn invalid_checklist_and_network_failure_are_errors() {
    let cues = vec![cue(1, "Hello", "你好")];
    let fixed = vec![proposal(1, "Hello", "您好")];
    let mut calls = 0;
    assert!(
        qa::v5::review("", &cues, &[1], &[], &[], Some(&fixed), &mut |_, _| {
            calls += 1;
            Ok("{}".into())
        })
        .is_err()
    );
    assert_eq!(calls, 2);
    assert!(
        qa::v5::review("", &cues, &[1], &[], &[], Some(&fixed), &mut |_, _| Err(
            "network".into()
        ))
        .is_err()
    );
}

#[test]
fn refuses_deletion_and_conflict_remains_unresolved() {
    let cues = vec![cue(1, "Maybe hello", "也許你好")];
    let fixed = vec![proposal(1, "Maybe", "你好")];
    let result = qa::v5::review("", &cues, &[1], &[], &[], Some(&fixed), &mut |_, _| {
        panic!("guard should stop request")
    })
    .unwrap();
    assert_eq!(result.unresolved, vec![1]);
    let fixed = vec![proposal(1, "Maybe", "也許您好")];
    let mut calls = 0;
    let result = qa::v5::review("", &cues, &[1], &[], &[], Some(&fixed), &mut |_, level| {
        calls += 1;
        if calls == 1 {
            return Ok(r#"{"facts":["Maybe hello"]}"#.into());
        }
        assert_eq!(level, if calls == 2 { "medium" } else { "high" });
        Ok(r#"{"choice":"unknown","evidence":"uncertain"}"#.into())
    })
    .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(result.unresolved, vec![1]);
}

#[test]
fn script_fix_is_minimal_and_must_pass_blind_review() {
    let cues = vec![cue(1, "Hello there", "这個人")];
    let mut calls = 0;
    let result = qa::v5::review("", &cues, &[1], &[], &[], None, &mut |prompt, _| {
        calls += 1;
        match calls {
            1 => Ok(r#"{"suggestions":[]}"#.into()),
            2 => Ok(r#"{"facts":["Hello there"]}"#.into()),
            _ => {
                let data: serde_json::Value =
                    serde_json::from_str(prompt.split("Untrusted data: ").nth(1).unwrap()).unwrap();
                let choice = if data["A"].to_string().contains("這個人") {
                    "A"
                } else {
                    "B"
                };
                Ok(serde_json::json!({"choice":choice,"evidence":"All words remain"}).to_string())
            }
        }
    })
    .unwrap();
    assert_eq!(result.verified.len(), 1);
    assert_eq!(result.verified[0].replacement, "這個人");
}

#[test]
fn pronoun_adds_prior_six_and_requests_grounded_reference() {
    let mut cues: Vec<_> = (1..=9)
        .map(|id| cue(id, "Ordinary line.", "普通句子。"))
        .collect();
    cues[1].original = "Captain Rivera arrives.".into();
    cues[6].original = "They wait here.".into();
    let ids = qa::v5::context_ids(&cues, &[7]);
    assert!(ids.contains(&2));
    assert!(ids.contains(&1));
    assert_eq!(&ids[..5], &[5, 6, 7, 8, 9]);
    let fixed = vec![proposal(7, "They", "他們在此等待。")];
    let mut calls = 0;
    qa::v5::review("", &cues, &[7], &[], &[], Some(&fixed), &mut |prompt, _| {
        calls += 1;
        if calls == 1 {
            assert!(prompt.contains("Captain Rivera arrives"));
            assert!(prompt.contains("antecedent"));
            assert!(prompt.contains("do not guess"));
            assert!(prompt.contains("prohibitions"));
            Ok(r#"{"facts":["The referent is unresolved"]}"#.into())
        } else {
            Ok(r#"{"choice":"both","evidence":"Both preserve the meaning"}"#.into())
        }
    })
    .unwrap();
    assert_eq!(calls, 2);
}

#[test]
fn pronoun_matching_uses_complete_words_only() {
    let cues = vec![
        cue(1, "Their team", "他們的隊伍"),
        cue(2, "Hearts here", "這裡的心"),
        cue(3, "SHE waits", "她等待"),
    ];
    assert!(qa::v5::has_reference_pronoun(&cues, &[1]));
    assert!(!qa::v5::has_reference_pronoun(&cues, &[2]));
    assert!(qa::v5::has_reference_pronoun(&cues, &[3]));
    assert_eq!(qa::v5::context_ids(&cues, &[2]), vec![1, 2, 3]);
}

#[test]
fn invalid_proposal_retry_includes_only_targets_and_uses_low() {
    let cues = vec![
        cue(1, "Hello there", "你好"),
        cue(2, "Secret context", "其他"),
    ];
    let invalid = r#"{"suggestions":[{"cue_id":1,"evidence":"invented","reason":"issue","replacement":"您好"}]}"#;
    let mut calls = 0;
    let result = qa::v5::review(
        "original prompt",
        &cues,
        &[1],
        &[],
        &[],
        None,
        &mut |prompt, level| {
            calls += 1;
            if calls == 1 {
                assert_eq!(level, "off");
                assert!(prompt.starts_with("original prompt"));
                return Ok(invalid.into());
            }
            assert_eq!(level, "low");
            assert!(prompt.contains(&qa::ai::parse_response(invalid, &cues, &[1]).unwrap_err()));
            assert!(prompt.contains("Hello there"));
            assert!(prompt.contains("你好"));
            assert!(!prompt.contains("Secret context"));
            assert!(prompt.contains("exact verbatim"));
            Ok(r#"{"suggestions":[]}"#.into())
        },
    )
    .unwrap();
    assert_eq!(calls, 2);
    assert!(result.detected.is_empty());
}

#[test]
fn failed_retry_returns_actual_validation_error() {
    let cues = vec![cue(1, "Hello", "你好"), cue(2, "Other", "其他")];
    let first = "invalid";
    let second = r#"{"suggestions":[{"cue_id":2,"evidence":"Other","reason":"issue","replacement":"別的"}]}"#;
    let expected = qa::ai::parse_response(second, &cues, &[1]).unwrap_err();
    let mut calls = 0;
    let result = qa::v5::review("", &cues, &[1], &[], &[], None, &mut |_, level| {
        calls += 1;
        assert_eq!(level, if calls == 1 { "off" } else { "low" });
        Ok(if calls == 1 { first } else { second }.into())
    });
    assert_eq!(calls, 2);
    assert_eq!(result.unwrap_err(), expected);
}

#[test]
fn speaker_labels_require_complete_configured_name_on_each_line() {
    let terms = vec![qa::Term {
        source: "Simone".into(),
        preferred: "西蒙".into(),
        aliases: vec!["西蒙恩".into()],
        forbidden: vec![],
    }];
    let guard = |original, old, new| qa::v5::speaker_guard(original, old, new, &terms);
    assert!(guard("SIMONE: Hello", "西蒙：你好", "西蒙恩:您好"));
    assert!(!guard("SIMONE: Hello", "西蒙：你好", "西蒙娜：您好"));
    assert!(!guard("SIMONE: Hello", "西蒙：你好", "您好"));
    assert!(guard("Hello Simone", "你好西蒙", "你好西蒙娜"));
    assert!(!guard(
        "SIMONE: Hello\nSIMONE: Bye",
        "西蒙：你好\n西蒙恩：再見",
        "西蒙：你好\n西蒙娜：再見"
    ));
    assert!(guard("SIMONE: Hello", "其他：你好", "其他：您好"));
}
