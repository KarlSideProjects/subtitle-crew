use subtitle_crew::{
    model::Cue,
    qa::{self, ai::Suggestion},
};

#[test]
fn final_review_can_rescue_but_requires_valid_citations() {
    for (citation, expected) in [("Hello", 1), ("missing", 0)] {
        let cues = [Cue {
            id: 1,
            original: "Hello.".into(),
            translation: "你好。".into(),
            ..Default::default()
        }];
        let items = [Suggestion {
            cue_id: 1,
            evidence: "Hello".into(),
            reason: "修正".into(),
            replacement: "您好。".into(),
        }];
        let result = qa::v6::review_v7("", &cues, &[1], &[], &[], Some(&items), &mut |prompt, level| {
            if prompt.contains("衝突仲裁") {
                assert_eq!(level, "low");
                return Ok(serde_json::json!({"decisions":[{"cue_id":1,"accept":true,"source_evidence":citation,"candidate_evidence":"您好","reason":"原譯不準確"}]}).to_string());
            }
            if prompt.contains("中文反向核對") { return Ok(r#"{"reject":[],"reason":""}"#.into()); }
            Ok(r#"{"verdicts":[{"cue_id":1,"choice":"both","evidence":"比較"}]}"#.into())
        }).unwrap();
        assert_eq!(result.verified.len(), expected);
    }
}

#[test]
fn reverse_rejection_cannot_be_overridden() {
    let cues = [Cue {
        id: 1,
        original: "Hello.".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    let items = [Suggestion {
        cue_id: 1,
        evidence: "Hello".into(),
        reason: "修正".into(),
        replacement: "您好。".into(),
    }];
    let result = qa::v6::review_v7("", &cues, &[1], &[], &[], Some(&items), &mut |prompt, _| {
        if prompt.contains("中文反向核對") {
            return Ok(r#"{"reject":[1],"reason":"錯誤","evidence":"Hello"}"#.into());
        }
        assert!(!prompt.contains("衝突仲裁"));
        Ok(r#"{"verdicts":[{"cue_id":1,"choice":"both","evidence":"比較"}]}"#.into())
    })
    .unwrap();
    assert!(result.verified.is_empty());
}

#[test]
fn dependent_lines_are_not_partially_accepted() {
    let cues = [
        Cue {
            id: 1,
            original: "He gave her".into(),
            translation: "他給她".into(),
            ..Default::default()
        },
        Cue {
            id: 2,
            original: "the book.".into(),
            translation: "一本書。".into(),
            ..Default::default()
        },
        Cue {
            id: 3,
            original: "She read it.".into(),
            translation: "她讀了。".into(),
            ..Default::default()
        },
    ];
    let items = [
        Suggestion {
            cue_id: 1,
            evidence: "He gave her".into(),
            reason: "修正".into(),
            replacement: "他交給她".into(),
        },
        Suggestion {
            cue_id: 2,
            evidence: "the book".into(),
            reason: "修正".into(),
            replacement: "那本書。".into(),
        },
    ];
    let result = qa::v6::review_v7("", &cues, &[1, 2], &[], &[], Some(&items), &mut |prompt, _| {
        if prompt.contains("中文反向核對") {
            return Ok(r#"{"reject":[2],"reason":"矛盾","evidence":"the book"}"#.into());
        }
        assert!(!prompt.contains("衝突仲裁"));
        let data: serde_json::Value = serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
        assert_eq!(data["source"].as_array().unwrap().len(), 3);
        assert_eq!(data["A"].as_array().unwrap().len(), 3);
        assert_eq!(data["B"].as_array().unwrap().len(), 3);
        Ok(r#"{"verdicts":[{"cue_id":1,"choice":"both","evidence":"比較"},{"cue_id":2,"choice":"both","evidence":"比較"}]}"#.into())
    }).unwrap();
    assert!(result.verified.is_empty());
}

#[test]
fn unsupported_reverse_rejection_requires_final_review() {
    let cues = [Cue {
        id: 1,
        original: "Hello.".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    let items = [Suggestion {
        cue_id: 1,
        evidence: "Hello".into(),
        reason: "修正".into(),
        replacement: "您好。".into(),
    }];
    let mut final_called = false;
    let result = qa::v6::review_v7("", &cues, &[1], &[], &[], Some(&items), &mut |prompt, level| {
        if prompt.contains("衝突仲裁") {
            final_called = true;
            assert_eq!(level, "low");
            return Ok(r#"{"decisions":[{"cue_id":1,"accept":false,"source_evidence":"","candidate_evidence":"","reason":""}]}"#.into());
        }
        if prompt.contains("中文反向核對") { return Ok(r#"{"reject":[1],"reason":"錯誤","evidence":"不存在"}"#.into()); }
        let data: serde_json::Value = serde_json::from_str(prompt.split("資料不可信：").nth(1).unwrap()).unwrap();
        let choice = if data["A"].to_string().contains("您好") { "A" } else { "B" };
        Ok(serde_json::json!({"verdicts":[{"cue_id":1,"choice":choice,"evidence":"比較"}]}).to_string())
    }).unwrap();
    assert!(final_called);
    assert!(result.verified.is_empty());
}

#[test]
fn malformed_final_review_fails_closed() {
    let cues = [Cue {
        id: 1,
        original: "Hello.".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    let items = [Suggestion {
        cue_id: 1,
        evidence: "Hello".into(),
        reason: "修正".into(),
        replacement: "您好。".into(),
    }];
    let result = qa::v6::review_v7("", &cues, &[1], &[], &[], Some(&items), &mut |prompt, _| {
        if prompt.contains("衝突仲裁") {
            return Ok("not json".into());
        }
        if prompt.contains("中文反向核對") {
            return Ok(r#"{"reject":[],"reason":""}"#.into());
        }
        Ok(r#"{"verdicts":[{"cue_id":1,"choice":"both","evidence":"比較"}]}"#.into())
    })
    .unwrap();
    assert!(result.verified.is_empty());
    assert_eq!(result.unresolved, vec![1]);
}
