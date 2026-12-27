use subtitle_crew::{
    engine,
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
        ..Default::default()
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
fn translation_pass_reloads_without_resolving_other_findings() {
    let base = [cue(1, 0, 600)];
    let mut p = Project {
        cues: base.to_vec(),
        ..Default::default()
    };
    p.glossary.complete = true;
    let rows = [IndependentRow {
        id: 1,
        time: "00:00:00,000 --> 00:00:00,600".into(),
        grade: "需修".into(),
        original: base[0].original.clone(),
        translation: base[0].translation.clone(),
        note: "需查影片確認語氣".into(),
        status: "無候選".into(),
        candidate: String::new(),
        hint: String::new(),
    }];
    let assess =
        |p: &Project| final_review::assess_independent(&base, p, Some((24, 1)), &rows).unwrap();
    let report = assess(&p);
    let mut old = serde_json::to_value(&p).unwrap();
    old["final_review_progress"] = serde_json::json!({
        "digest": report.digest,
        "decisions": [{"id": 1, "code": "duration_under_830ms", "reason": "保留原時間"}]
    });
    let mut restored: Project = serde_json::from_value(old).unwrap();
    let rendered = final_review::render(&restored).unwrap();
    assert!(!restored.translation_passed(&rendered[0]));
    assert!(restored
        .toggle_translation_pass(&rendered[0], &report.digest)
        .unwrap());
    let saved = serde_json::to_vec(&restored).unwrap();
    let mut restored: Project = serde_json::from_slice(&saved).unwrap();
    assert!(restored.translation_passed(&rendered[0]));
    let replay = assess(&restored);
    assert_eq!(replay.digest, report.digest);
    assert_eq!(replay.findings, report.findings);
    for code in ["duration_under_830ms", "independent_issue"] {
        assert!(replay.findings.iter().any(|f| f.id == 1 && f.code == code));
    }
    let progress = restored.final_review_progress.as_ref().unwrap();
    assert_eq!(progress.decisions[0].reason, "保留原時間");
    assert!(final_review::approve(&replay, &report.digest, &progress.decisions).is_err());
    assert!(!restored
        .toggle_translation_pass(&rendered[0], &report.digest)
        .unwrap());
    assert!(!restored.translation_passed(&rendered[0]));
    assert_eq!(restored.final_review_progress.unwrap().decisions.len(), 1);
}

#[test]
fn translation_pass_tracks_each_working_version_and_clears_stale_exceptions() {
    let base = [cue(1, 0, 1000), cue(2, 1200, 2000)];
    let mut p = Project {
        cues: base.to_vec(),
        ..Default::default()
    };
    let assess = |p: &Project| final_review::assess(&base, p, Some((24, 1))).unwrap();
    let first_report = assess(&p);
    let original = final_review::render(&p).unwrap();
    for c in &original {
        assert!(p.toggle_translation_pass(c, &first_report.digest).unwrap());
    }
    p.final_review_progress
        .as_mut()
        .unwrap()
        .decisions
        .push(Decision {
            id: 2,
            code: "duration_under_830ms".into(),
            reason: "保留原時間".into(),
        });

    assert!(engine::apply_translation(&mut p, 1, 0, "您好".into()));
    let edited = final_review::render(&p).unwrap();
    assert!(!p.translation_passed(&edited[0]));
    assert!(p.translation_passed(&edited[1]));
    assert!(engine::apply_translation(&mut p, 1, 1, "你好".into()));
    let reverted = final_review::render(&p).unwrap();
    assert!(!p.translation_passed(&reverted[0]));
    assert!(p.translation_passed(&reverted[1]));

    let new_report = assess(&p);
    assert_ne!(new_report.digest, first_report.digest);
    assert!(p
        .toggle_translation_pass(&original[0], &new_report.digest)
        .is_err());
    assert!(p
        .toggle_translation_pass(&reverted[0], &new_report.digest)
        .unwrap());
    let progress = p.final_review_progress.as_ref().unwrap();
    assert_eq!(progress.digest, new_report.digest);
    assert!(progress.decisions.is_empty());
    assert!(p.translation_passed(&reverted[1]));
}

#[test]
fn pass_matches_full_export_after_term_conversion_on_a_later_cue() {
    use subtitle_crew::glossary::{term, Candidate};
    let mut p = Project {
        cues: vec![cue(1, 0, 1000), cue(2, 1200, 2300)],
        ..Default::default()
    };
    p.settings.advanced.review_v9 = true;
    p.cues[1].original = "Mina".into();
    p.cues[1].translation = "米娜".into();
    p.glossary.found.push(Candidate {
        source: "Mina".into(),
        preferred: "米娜".into(),
        kind: "person".into(),
        ambiguous: false,
    });
    p.settings
        .advanced
        .terms
        .push(term("Mina".into(), "美娜".into()));
    let export = final_review::render(&p).unwrap();
    assert_eq!(export[1].translation, "美娜");
    assert!(p
        .toggle_translation_pass(&export[1], &"a".repeat(64))
        .unwrap());
    assert!(p.translation_passed(&export[1]));
    p.settings.advanced.terms.clear();
    assert!(p
        .toggle_translation_pass(&export[1], &"a".repeat(64))
        .is_err());
}

#[test]
fn translation_pass_requires_current_nonblank_export_text() {
    let base = [cue(1, 0, 1000)];
    let mut p = Project {
        cues: base.to_vec(),
        ..Default::default()
    };
    p.settings.advanced.review_v6 = true;
    p.cues[0].translation = "电脑".into();
    let report = final_review::assess(&base, &p, Some((24, 1))).unwrap();
    let rendered = final_review::render(&p).unwrap();
    assert_eq!(rendered[0].translation, "電腦");
    let draft = p.cues[0].clone();
    let mut forged = rendered[0].clone();
    forged.translation = draft.translation.clone();
    assert!(p.toggle_translation_pass(&forged, &report.digest).is_err());
    forged = rendered[0].clone();
    forged.start_ms += 1;
    assert!(p.toggle_translation_pass(&forged, &report.digest).is_err());
    forged = rendered[0].clone();
    forged.id = 0;
    assert!(p.toggle_translation_pass(&forged, &report.digest).is_err());
    assert!(p.toggle_translation_pass(&rendered[0], "").is_err());
    assert!(p.final_review_progress.is_none());
    assert!(p
        .toggle_translation_pass(&rendered[0], &report.digest)
        .unwrap());
    assert!(p.translation_passed(&rendered[0]));
    assert_eq!(p.cues[0], draft);

    p.settings.advanced.review_v6 = false;
    let changed = final_review::render(&p).unwrap();
    let changed_report = final_review::assess(&base, &p, Some((24, 1))).unwrap();
    assert!(!p.translation_passed(&changed[0]));
    assert!(p
        .toggle_translation_pass(&rendered[0], &changed_report.digest)
        .is_err());

    p.cues[0].translation = " \n ".into();
    let blank = final_review::render(&p).unwrap();
    assert!(p
        .toggle_translation_pass(&blank[0], &report.digest)
        .is_err());
    assert!(!p.translation_passed(&blank[0]));
}

#[test]
fn batch_pass_deduplicates_and_undoes_only_new_passes() {
    let mut project = Project {
        cues: (1..=1024)
            .map(|id| {
                let start = id as u64 * 1200;
                cue(id, start, start + 1000)
            })
            .collect(),
        ..Default::default()
    };
    let report = final_review::assess(&project.cues, &project, None).unwrap();
    let rendered = final_review::render(&project).unwrap();
    project
        .toggle_translation_pass(&rendered[0], &report.digest)
        .unwrap();
    let progress = project.final_review_progress.as_mut().unwrap();
    progress.decisions.push(Decision {
        id: 0,
        code: "fps_unverified".into(),
        reason: "來源僅提供字幕".into(),
    });
    let before = serde_json::to_vec(&project).unwrap();
    let ids: Vec<usize> = (1..1024).rev().chain([2, 1]).collect();

    let added = project
        .pass_translations(&rendered, &report.digest, &ids)
        .unwrap();
    assert_eq!(added, (2..1024).rev().collect::<Vec<_>>());
    let saved = serde_json::to_vec(&project).unwrap();
    assert!(project
        .pass_translations(&rendered, &report.digest, &ids)
        .unwrap()
        .is_empty());
    assert_eq!(serde_json::to_vec(&project).unwrap(), saved);
    let mut restored: Project = serde_json::from_slice(&saved).unwrap();
    assert!(rendered[..1023]
        .iter()
        .all(|cue| restored.translation_passed(cue)));
    assert!(!restored.translation_passed(&rendered[1023]));
    let replay = final_review::assess(&restored.cues, &restored, None).unwrap();
    assert_eq!(replay.digest, report.digest);
    assert_eq!(replay.findings, report.findings);

    assert!(restored
        .undo_translation_passes(&rendered, &"a".repeat(64), &added)
        .is_err());
    assert!(restored
        .undo_translation_passes(&rendered, &report.digest, &[added[0], 1024])
        .is_err());
    assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);
    restored
        .undo_translation_passes(&rendered, &report.digest, &added)
        .unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), before);
}

#[test]
fn batch_pass_rejects_invalid_selection_and_export_atomically() {
    let mut project = Project {
        cues: vec![cue(1, 0, 1000), cue(2, 1200, 2300), cue(3, 2400, 3500)],
        ..Default::default()
    };
    project.settings.advanced.review_v6 = true;
    project.cues[0].translation = "电脑".into();
    project.cues[2].translation = "<i> </i>".into();
    let digest = final_review::fingerprint(b"review preview");
    let rendered = final_review::render(&project).unwrap();
    assert_eq!(rendered[0].translation, "電腦");

    for invalid in [0, 3, 4] {
        assert!(project
            .pass_translations(&rendered, &digest, &[1, invalid])
            .is_err());
    }
    let mut forged = rendered.clone();
    forged[0]
        .translation
        .clone_from(&project.cues[0].translation);
    assert!(project.pass_translations(&forged, &digest, &[1]).is_err());
    assert!(project.pass_translations(&rendered, "", &[1]).is_err());
    assert!(project.final_review_progress.is_none());
    assert!(project
        .pass_translations(&rendered, &digest, &[])
        .unwrap()
        .is_empty());
    assert!(project.final_review_progress.is_none());
    assert_eq!(
        project.pass_translations(&rendered, &digest, &[1]).unwrap(),
        vec![1]
    );
}

#[test]
fn batch_pass_and_undo_reject_stale_cue_versions() {
    let base = [cue(1, 0, 1000), cue(2, 1200, 2000), cue(3, 2200, 3200)];
    let mut project = Project {
        cues: base.to_vec(),
        ..Default::default()
    };
    let assess = |p: &Project| final_review::assess(&base, p, None).unwrap();
    let report = assess(&project);
    let rendered = final_review::render(&project).unwrap();
    let added = project
        .pass_translations(&rendered, &report.digest, &[1, 2])
        .unwrap();
    project
        .final_review_progress
        .as_mut()
        .unwrap()
        .decisions
        .push(Decision {
            id: 2,
            code: "duration_under_830ms".into(),
            reason: "保留原時間".into(),
        });
    assert!(engine::apply_translation(&mut project, 2, 0, "您好".into()));
    assert!(engine::apply_translation(&mut project, 2, 1, "你好".into()));
    let current = final_review::render(&project).unwrap();
    let current_report = assess(&project);
    assert_ne!(current_report.digest, report.digest);
    assert_eq!(current[1].translation, rendered[1].translation);
    let before = serde_json::to_vec(&project).unwrap();

    assert!(project
        .pass_translations(&rendered, &current_report.digest, &[3])
        .is_err());
    assert!(project
        .undo_translation_passes(&rendered, &report.digest, &added)
        .is_err());
    assert!(project
        .undo_translation_passes(&current, &report.digest, &added)
        .is_err());
    assert_eq!(serde_json::to_vec(&project).unwrap(), before);
    assert_eq!(
        project
            .pass_translations(&current, &current_report.digest, &[1, 2])
            .unwrap(),
        vec![2]
    );
    let progress = project.final_review_progress.as_ref().unwrap();
    assert_eq!(progress.digest, current_report.digest);
    assert!(progress.decisions.is_empty());
    assert!(project.translation_passed(&current[0]));
    assert!(project.translation_passed(&current[1]));
    assert!(!project.translation_passed(&current[2]));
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
    tagged.original = "<i>Hello</i>".into();
    tagged.translation = "<i>保留。</i>".into();
    let mut empty = cue(4, 3600, 4600);
    empty.translation = "。".into();
    let mut project = Project {
        cues: vec![first, locked, tagged, empty],
        ..Default::default()
    };
    let report = final_review::assess(&project.cues, &project, None).unwrap();
    let rendered = final_review::render(&project).unwrap();
    for c in &rendered[..2] {
        assert!(project.toggle_translation_pass(c, &report.digest).unwrap());
    }
    let copy = final_review::format_preview(&project).unwrap();
    assert_eq!(copy.cues[0].translation, "-你好\n-再見…");
    assert_eq!(copy.cues[0].version, 1);
    assert_eq!(copy.history.len(), 1);
    assert_eq!(copy.cues[1].translation, "不動。");
    assert_eq!(copy.cues[2].translation, "<i>保留。</i>");
    assert_eq!(copy.cues[3].translation, "。");
    assert_eq!(project.cues[0].translation, "- 你好，\n- 再見...");
    let rendered = final_review::render(&copy).unwrap();
    assert!(!copy.translation_passed(&rendered[0]));
    assert!(copy.translation_passed(&rendered[1]));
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
