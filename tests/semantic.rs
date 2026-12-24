use subtitle_crew::{
    model::Cue,
    qa::{self, ai},
};

fn cue(id: usize, original: &str, translation: &str) -> Cue {
    Cue {
        id,
        original: original.into(),
        translation: translation.into(),
        end_ms: 2000,
        ..Default::default()
    }
}

#[test]
fn independent_verification_tracks_rejected_and_incomplete_decisions() {
    let cues = vec![
        cue(1, "The car is not blue.", "車子是藍色的。"),
        cue(2, "The horn sounds.", "喇叭響了。"),
    ];
    let response = r#"{"suggestions":[{"cue_id":1,"evidence":"not blue","reason":"否定遺漏","replacement":"車子不是藍色的。"}]}"#;
    for (answer, verified, unresolved) in
        [(r#"{"approved":[1]}"#, 1, 0), (r#"{"approved":[]}"#, 0, 1)]
    {
        let mut calls = 0;
        let outcome = ai::review_detailed("review", &cues, &[1], &[], &[], &mut |prompt| {
            calls += 1;
            if calls == 1 {
                Ok(response.into())
            } else {
                assert!(prompt.contains("not blue"));
                assert!(prompt.contains("horn"));
                assert!(prompt.contains("車子不是藍色的"));
                Ok(answer.into())
            }
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(outcome.detected.len(), 1);
        assert_eq!(outcome.verified.len(), verified);
        assert_eq!(outcome.unresolved.len(), unresolved);
    }
    let mut calls = 0;
    let failed = ai::review_with("review", &cues, &[1], &[], &[], &mut |_| {
        calls += 1;
        Ok(if calls == 1 { response } else { "{}" }.into())
    });
    assert!(failed.is_err());
}

#[test]
fn malformed_and_out_of_scope_verification_are_errors() {
    let cues = vec![cue(1, "Wait!", "跑！")];
    let response = r#"{"suggestions":[{"cue_id":1,"evidence":"Wait","reason":"意思錯誤","replacement":"等一下！"}]}"#;
    for answer in ["{}", r#"{"approved":[2]}"#, r#"{"approved":[1,1]}"#] {
        let mut calls = 0;
        assert!(
            ai::review_detailed("review", &cues, &[1], &[], &[], &mut |_| {
                calls += 1;
                Ok(if calls == 1 { response } else { answer }.into())
            })
            .is_err()
        );
        assert_eq!(calls, 2);
    }
}

#[test]
fn malformed_detection_requires_a_valid_fallback_decision() {
    let cues = vec![cue(1, "Wait!", "等等！")];
    let mut calls = 0;
    let outcome = ai::review_detailed("review", &cues, &[1], &[], &[], &mut |_| {
        calls += 1;
        Ok(if calls <= 2 { "invalid" } else { "PASS" }.into())
    })
    .unwrap();
    assert!(outcome.unresolved.is_empty());
    assert!(outcome.verified.is_empty());
    assert_eq!(calls, 3);
    assert!(
        ai::review_detailed("review", &cues, &[1], &[], &[], &mut |_| Err(
            "cancelled".into()
        ))
        .is_err()
    );
}

#[test]
fn adjacent_anchor_shift_is_reported_without_changing_cues() {
    let terms = vec![qa::Term {
        source: "Orion".into(),
        preferred: "獵戶座".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    let cues = vec![
        cue(1, "Orion arrived!", "快走！"),
        cue(2, "Run!", "獵戶座到了！"),
    ];
    let report = qa::check_with_terms(&cues, &Default::default(), &terms);
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|f| f.code == "alignment")
            .count(),
        2
    );
    assert_eq!(cues[0].translation, "快走！");
    let omitted = vec![
        cue(1, "Orion arrived!", "他到了！"),
        cue(2, "Run!", "快走！"),
    ];
    assert!(!qa::check_with_terms(&omitted, &Default::default(), &terms)
        .findings
        .iter()
        .any(|f| f.code == "alignment"));
    assert!(!qa::check_terms(&omitted, &terms).is_empty());
}

#[test]
fn numeric_anchors_detect_early_and_late_shifts_but_not_omissions() {
    let late = vec![
        cue(1, "There are 17 crates.", "貨物到了。"),
        cue(2, "The cargo arrived.", "有 17 箱。"),
    ];
    let early = vec![
        cue(1, "The cargo arrived.", "有 17 箱。"),
        cue(2, "There are 17 crates.", "貨物到了。"),
    ];
    let omitted = vec![
        cue(1, "There are 17 crates.", "貨物到了。"),
        cue(2, "The cargo arrived.", "快卸貨。"),
    ];
    for cues in [&late, &early] {
        assert_eq!(
            qa::check(cues)
                .findings
                .iter()
                .filter(|finding| finding.code == "alignment")
                .count(),
            2
        );
    }
    assert!(!qa::check(&omitted)
        .findings
        .iter()
        .any(|finding| finding.code == "alignment"));
    assert!(qa::check(&omitted)
        .findings
        .iter()
        .any(|finding| finding.code == "numbers"));
}

#[test]
fn individual_numeric_anchor_shift_is_not_hidden_by_other_numbers() {
    let cues = vec![
        cue(1, "Move 17 crates and 23 boxes.", "搬 17 箱。"),
        cue(2, "Wait!", "等 23 箱！"),
    ];
    let report = qa::check(&cues);
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| finding.code == "alignment_number")
            .count(),
        2
    );
    let missing = vec![
        cue(1, "Move 17 crates and 23 boxes.", "搬 17 箱。"),
        cue(2, "Wait!", "等一下！"),
    ];
    assert!(qa::number_alignment(&missing).is_empty());
}

#[test]
fn term_source_matching_respects_code_boundaries() {
    let terms = vec![qa::Term {
        source: "M2".into(),
        preferred: "代號二".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    let cues = vec![cue(1, "M25 is ready.", "準備好了。")];
    assert!(qa::check_terms(&cues, &terms).is_empty());
    let prompt = ai::prompt(&cues, &[vec![1]], 0, &terms, "").unwrap();
    let data: serde_json::Value =
        serde_json::from_str(prompt.split_once("Data: ").unwrap().1).unwrap();
    assert!(data["terms"].as_array().unwrap().is_empty());
}

#[test]
fn cached_quality_keeps_cross_unit_numeric_shifts() {
    let cues = vec![
        cue(1, "Move 17 crates and 23 boxes.", "搬 17 箱。"),
        cue(2, "Wait!", "等 23 箱！"),
    ];
    let report = qa::cache::Cache::default().refresh(&cues, &[], &Default::default());
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| finding.code == "alignment_number")
            .count(),
        2
    );
}

#[test]
fn single_number_shift_into_neighbor_with_its_own_number() {
    let cues = vec![
        cue(1, "At 5.", "到了。"),
        cue(2, "Gate 7.", "5 點在 7 號門。"),
    ];
    let report = qa::cache::Cache::default().refresh(&cues, &[], &Default::default());
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| finding.code == "alignment_number")
            .count(),
        2
    );
}
