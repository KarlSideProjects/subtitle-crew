use subtitle_crew::{
    final_review::{self, Decision, IndependentRow},
    model::{Cue, FinalReviewProgress, Project},
};
fn cue(id: usize, start: u64, end: u64) -> Cue {
    Cue {
        id,
        start_ms: start,
        end_ms: end,
        original: "Hello".into(),
        translation: "你好".into(),
        ..Default::default()
    }
}
#[test]
fn checks_structure_frames_and_fingerprint() {
    let a = vec![cue(1, 0, 1000), cue(2, 1083, 2083)];
    let found = final_review::inspect(&a, &a, Some((24, 1))).unwrap();
    assert!(!found.iter().any(|f| f.code == "gap_under_2_frames"));
    let mut b = a.clone();
    b[1].start_ms = 1041;
    assert!(final_review::inspect(&b, &b, Some((24, 1)))
        .unwrap()
        .iter()
        .any(|f| f.code == "gap_under_2_frames"));
    assert!(final_review::inspect(&a, &b, Some((24, 1))).is_err());
    assert_eq!(
        final_review::fingerprint(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
#[test]
fn length_and_speed_warnings_preserve_translation() {
    let mut c = cue(1, 0, 1000);
    c.translation = "這是一段超過單行限制而且每秒字數太多的字幕".into();
    let p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    let before = serde_json::to_vec(&p).unwrap();
    let report = final_review::assess(std::slice::from_ref(&c), &p, Some((24, 1))).unwrap();
    for code in ["cpl_over_16", "cps_over_9"] {
        assert!(report.findings.iter().any(|f| f.id == 1 && f.code == code));
    }
    assert!(report.srt.contains(&c.translation));
    assert_eq!(serde_json::to_vec(&p).unwrap(), before);
}
#[test]
fn independent_review_binds_output_and_progress_survives_reload() {
    let c = cue(1, 0, 1000);
    let mut p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    p.glossary.complete = true;
    let row = IndependentRow {
        id: 1,
        time: "00:00:00,000 --> 00:00:01,000".into(),
        grade: "可用".into(),
        original: c.original.clone(),
        translation: c.translation.clone(),
        note: String::new(),
        status: "無候選".into(),
        candidate: String::new(),
        hint: String::new(),
    };
    let report = final_review::assess_independent(
        std::slice::from_ref(&c),
        &p,
        Some((24, 1)),
        std::slice::from_ref(&row),
    )
    .unwrap();
    assert!(final_review::approve(&report, &report.digest, &[]).is_ok());
    p.final_review_progress = Some(FinalReviewProgress {
        digest: report.digest.clone(),
        decisions: Vec::<Decision>::new(),
    });
    p.video_review_digest = Some(report.digest.clone());
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    let replay = final_review::assess_independent(
        std::slice::from_ref(&c),
        &restored,
        Some((24, 1)),
        std::slice::from_ref(&row),
    )
    .unwrap();
    assert_eq!(report.digest, replay.digest);
    assert!(final_review::approve(&replay, &report.digest, &[]).is_ok());
    let mut bad = row;
    bad.translation = "錯".into();
    assert!(final_review::assess_independent(&[c], &p, Some((24, 1)), &[bad]).is_err());
}
#[test]
fn rejects_unreviewed_unknown_decisions_and_changed_render() {
    let c = cue(1, 0, 1000);
    let mut p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    p.glossary.complete = true;
    let report = final_review::assess(std::slice::from_ref(&c), &p, Some((24, 1))).unwrap();
    assert!(report
        .findings
        .iter()
        .any(|f| f.code == "review_unverified"));
    let fake = Decision {
        id: 1,
        code: "review_unverified".into(),
        reason: "略過".into(),
    };
    assert!(final_review::approve(&report, &report.digest, &[fake]).is_err());
    assert!(final_review::approve(&report, "old", &[]).is_err());
    p.cues[0].locked = true;
    p.cues[0].translation = "中文".into();
    let mut base = c;
    base.locked = true;
    assert!(final_review::inspect(&[base], &p.cues, Some((24, 1))).is_err());
}
#[test]
fn punctuation_dialogue_and_visible_text_are_checked() {
    let mut c = cue(1, 0, 800);
    c.original = "- Hello\n- Goodbye".into();
    c.translation = "- 你好。".into();
    let results = final_review::inspect(&[c.clone()], &[c.clone()], Some((24, 1))).unwrap();
    for code in [
        "duration_under_830ms",
        "period",
        "dialogue_spacing",
        "dialogue_lines",
    ] {
        assert!(results.iter().any(|f| f.code == code), "{code}");
    }
    c.translation = "  ".into();
    assert!(final_review::inspect(&[c.clone()], &[c], Some((24, 1))).is_err());
}
#[test]
fn rejects_nonsequential_ids_and_reverse_start_times() {
    let mut cues = vec![cue(1, 1000, 2000), cue(3, 2100, 3000)];
    assert!(final_review::inspect(&cues, &cues, Some((24, 1))).is_err());
    cues[1].id = 2;
    cues[1].start_ms = 900;
    assert!(final_review::inspect(&cues, &cues, Some((24, 1))).is_err());
}
#[test]
fn formatting_is_safe_idempotent_and_keeps_history() {
    let mut first = cue(1, 0, 1000);
    first.translation = "- 你好，\n- 再見...".into();
    let mut locked = cue(2, 1200, 2200);
    locked.translation = "不動。".into();
    locked.locked = true;
    let mut tagged = cue(3, 2400, 3400);
    tagged.translation = "<i>保留。</i>".into();
    let mut empty = cue(4, 3600, 4600);
    empty.translation = "。".into();
    let project = Project {
        cues: vec![first, locked, tagged, empty],
        ..Default::default()
    };
    let copy = final_review::format_preview(&project).unwrap();
    assert_eq!(copy.cues[0].translation, "-你好\n-再見…");
    assert_eq!(copy.cues[0].version, 1);
    assert_eq!(copy.history.len(), 1);
    assert_eq!(copy.cues[1].translation, "不動。");
    assert_eq!(copy.cues[2].translation, "<i>保留。</i>");
    assert_eq!(copy.cues[3].translation, "。");
    assert_eq!(project.cues[0].translation, "- 你好，\n- 再見...");
    let twice = final_review::format_preview(&copy).unwrap();
    assert_eq!(twice.cues[0].translation, copy.cues[0].translation);
    assert_eq!(twice.history.len(), 1);
}
#[test]
fn semantic_role_reversal_cannot_be_waived() {
    let report = final_review::Report {
        digest: "v".into(),
        srt: String::new(),
        findings: vec![final_review::Finding {
            id: 1,
            code: "semantic_roles".into(),
            detail: "主客顛倒".into(),
            inherited: false,
        }],
    };
    let decision = Decision {
        id: 1,
        code: "semantic_roles".into(),
        reason: "接受".into(),
    };
    assert!(final_review::approve(&report, "v", &[decision]).is_err());
}
#[test]
fn stale_session_suggestion_still_blocks_after_custom_endpoint_reload() {
    use subtitle_crew::qa::{ai::Suggestion, session::UnitResult};
    let c = cue(1, 0, 1000);
    let mut p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    p.glossary.complete = true;
    p.settings.endpoint = "http://localhost:1234".into();
    p.review_session.units.push(UnitResult {
        ids: vec![1],
        prompt: "old-signature".into(),
        model: "model".into(),
        audit: vec![],
        pending: vec![],
        succeeded: true,
        suggestions: vec![Suggestion {
            cue_id: 1,
            evidence: "Hello".into(),
            reason: "疑點".into(),
            replacement: "您好".into(),
        }],
    });
    let row = IndependentRow {
        id: 1,
        time: "00:00:00,000 --> 00:00:01,000".into(),
        grade: "可用".into(),
        original: c.original.clone(),
        translation: c.translation.clone(),
        note: String::new(),
        status: "無候選".into(),
        candidate: String::new(),
        hint: String::new(),
    };
    let check = |p: &Project| {
        let report = final_review::assess_independent(
            std::slice::from_ref(&c),
            p,
            Some((24, 1)),
            std::slice::from_ref(&row),
        )
        .unwrap();
        assert!(report.findings.iter().any(|f| f.code == "review_pending"));
        assert!(final_review::approve(&report, &report.digest, &[]).is_err());
    };
    check(&p);
    let reloaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(reloaded.settings.endpoint.is_empty());
    check(&reloaded);
    let mut pending = p.clone();
    pending.review_session.units[0].suggestions.clear();
    pending.review_session.units[0].pending = vec![1];
    pending.settings.endpoint = "http://localhost:9999".into();
    check(&pending);
    let reloaded: Project = serde_json::from_slice(&serde_json::to_vec(&pending).unwrap()).unwrap();
    check(&reloaded);
}

#[test]
fn classifier_warning_remains_for_human_review_without_changing_cue() {
    let mut c = cue(1, 0, 2000);
    c.original = "We formed a team.".into();
    c.translation = "組了一個人馬。".into();
    c.locked = true;
    let p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    let before = serde_json::to_vec(&p).unwrap();
    let report = final_review::assess(std::slice::from_ref(&c), &p, Some((24, 1))).unwrap();
    assert!(report
        .findings
        .iter()
        .any(|f| f.id == 1 && f.code == "semantic_classifier"));
    assert!(final_review::approve(&report, &report.digest, &[]).is_err());
    assert!(report.srt.contains(&c.translation));
    assert_eq!(serde_json::to_vec(&p).unwrap(), before);
    let replay = final_review::assess(std::slice::from_ref(&c), &p, Some((24, 1))).unwrap();
    assert_eq!(report.digest, replay.digest);
}

#[test]
fn manual_pending_requires_specific_human_decision_after_reload() {
    use subtitle_crew::qa::{self, session::UnitResult};
    let c = cue(1, 0, 1000);
    let mut p = Project {
        cues: vec![c.clone()],
        ..Default::default()
    };
    p.glossary.complete = true;
    p.settings.advanced.select_review(10);
    let groups = qa::review_units(&p.cues);
    let terms = qa::terms::retained_terms(&p.cues, &p.settings.advanced.terms);
    let chars = serde_json::to_string(&p.settings.advanced.characters).unwrap();
    let prompt = qa::ai::prompt(&p.cues, &groups, 0, &terms, &chars).unwrap();
    let prompt =
        subtitle_crew::engine::review_signature_prompt(&prompt, &p.cues, &groups[0], &terms, true)
            + &subtitle_crew::engine::review_v10_signature(&p.cues, &groups[0]);
    let model = "model";
    let decorated = format!(
        "{}\n模型：{}\n服務：{}{}",
        prompt,
        model,
        p.settings.endpoint,
        p.settings.advanced.tuning.signature()
    );
    p.review_session.record(UnitResult {
        ids: vec![1],
        prompt: qa::session::signature(&decorated),
        model: model.into(),
        succeeded: true,
        suggestions: vec![],
        audit: vec![],
        pending: vec![1],
    });
    let p: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    let report = final_review::assess(&[c], &p, Some((24, 1))).unwrap();
    assert!(report
        .findings
        .iter()
        .any(|f| f.id == 1 && f.code == "review_manual"));
    assert!(!p.review_session.units[0].needs_retry());
    let mut one = report.clone();
    one.findings.retain(|f| f.code == "review_manual");
    assert!(final_review::approve(&one, &one.digest, &[]).is_err());
    assert!(final_review::approve(
        &one,
        &one.digest,
        &[Decision {
            id: 1,
            code: "review_manual".into(),
            reason: "人工確認".into()
        }]
    )
    .is_ok());
    one.findings[0].id = 0;
    assert!(final_review::approve(
        &one,
        &one.digest,
        &[Decision {
            id: 0,
            code: "review_manual".into(),
            reason: "人工確認".into()
        }]
    )
    .is_err());
}
