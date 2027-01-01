use super::*;
use std::collections::BTreeSet;
use std::sync::mpsc;

enum ReviewEvent {
    Unit(Vec<usize>, String, Result<qa::ai::ReviewOutcome, String>),
    Usage(subtitle_crew::model::RunUsage),
    Total(usize),
    Skip,
}

fn review_strategy(mode: Mode, selected_only: bool) -> qa::ai::Strategy {
    if selected_only {
        qa::ai::Strategy::Manual
    } else {
        match mode {
            Mode::Full => qa::ai::Strategy::Full,
            Mode::Risk => qa::ai::Strategy::Risk,
            _ => qa::ai::Strategy::Smart,
        }
    }
}

fn has_translation(project: &Project) -> bool {
    project
        .cues
        .iter()
        .any(|cue| !cue.translation.trim().is_empty())
}

fn finish_review_session(
    project: &mut Project,
    flow: &mut crate::gui_flow::Flow,
    selected_only: bool,
    succeeded: bool,
    retried_ids: &BTreeSet<usize>,
) {
    if selected_only {
        return;
    }
    if !succeeded {
        project.review_session.needs_resume = true;
        flow.review_restart_needed = true;
        return;
    }
    let existing: BTreeSet<_> = project
        .cues
        .iter()
        .filter(|cue| !cue.locked)
        .map(|cue| cue.id)
        .collect();
    project.review_session.units.retain(|unit| {
        unit.succeeded
            || !unit
                .ids
                .iter()
                .all(|id| !existing.contains(id) || retried_ids.contains(id))
    });
    flow.review_restart_needed = false;
    project.review_session.needs_resume = false;
}

impl Studio {
    pub(crate) fn start_full_review(&mut self, selected_only: bool, cx: &mut Context<Self>) {
        self.start_full_review_with_export(selected_only, false, false, cx);
    }

    pub(super) fn start_full_review_with_export(
        &mut self,
        selected_only: bool,
        export_after_review: bool,
        measure_time: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.project.repair_ids.is_empty() && (selected_only || !self.repair_ready()) {
            self.status = "補齊字幕後再繼續審校".into();
            cx.notify();
            return;
        }
        if self.project.settings.advanced.review_v11 && !selected_only {
            let pass = JobPass::Review {
                continue_translation: measure_time,
            };
            self.start_job_excluding(false, pass, vec![], None, export_after_review, cx);
            return;
        }
        if self.cancel.is_some() || self.starting {
            self.status = "已有工作進行中".into();
            cx.notify();
            return;
        }
        if self.flow.dialog.is_some() {
            return;
        }
        if !has_translation(&self.project) {
            self.status = "請先翻譯字幕，再進行檢查".into();
            cx.notify();
            return;
        }
        if self.project.settings.endpoint.is_empty() || self.project.settings.model.is_empty() {
            self.status = "請先設定服務網址與模型".into();
            cx.notify();
            return;
        }
        let selected_id = self.project.cues.get(self.selected).map(|cue| cue.id);
        if selected_only && selected_id.is_none() {
            self.status = "請先選取字幕".into();
            cx.notify();
            return;
        }
        let strategy = review_strategy(self.mode, selected_only);
        let previous_failed = self.flow.failed;
        let previous_smart = self.flow.smart.clone();
        self.flow.begin();
        self.flow.review("準備審校", 0, 0);
        cx.notify();
        self.starting = true;
        self.job_error = false;
        let snapshot = self.project.clone();
        let export_source = export_after_review
            .then(|| self.quick_export_source().map(std::path::Path::to_path_buf))
            .flatten();
        let mode = self.mode;
        let revision = self.revision;
        let model = if self.review_model.is_empty() {
            snapshot.settings.model.clone()
        } else {
            self.review_model.clone()
        };
        let password = cx.background_executor().spawn({
            let local = snapshot.settings.endpoint == LOCAL_ENDPOINT;
            #[cfg(test)]
            let local = local || valid_smoke_endpoint(&snapshot.settings.endpoint);
            async move {
                if local {
                    Some(String::new())
                } else {
                    dialog(&["--password", "--title=輸入 API 金鑰"])
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let Some(key) = password.await else {
                this.update(cx, |this, cx| {
                    this.starting = false;
                    this.flow.finish_review(true, 0);
                    cx.notify();
                })
                .ok();
                return;
            };
            let allowed = this
                .update(cx, |this, _| {
                    this.starting = false;
                    this.revision == revision
                })
                .unwrap_or(false);
            if !allowed {
                this.update(cx, |this, cx| {
                    this.flow.finish_review(true, 0);
                    this.status = "資料已變更，請重新開始審校".into();
                    cx.notify();
                })
                .ok();
                return;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let (tx, rx) = mpsc::channel();
            let config = engine::TranslationConfig {
                endpoint: snapshot.settings.endpoint.clone(),
                model: snapshot.settings.model.clone(),
                key: key.clone(),
                terms: qa::terms::retained_terms(&snapshot.cues, &snapshot.settings.advanced.terms),
                characters: snapshot.settings.advanced.characters.clone(),
                summary: snapshot.settings.advanced.summary.clone(),
                instructions: snapshot.settings.advanced.instructions.clone(),
                max_batch_chars: snapshot.settings.advanced.max_batch_chars,
                max_output_tokens: snapshot.settings.advanced.max_output_tokens,
                review_endpoint: snapshot.settings.endpoint.clone(),
                review_model: model.clone(),
                review_key: key,
                limits: snapshot.settings.advanced.clone(),
                manual_review: BTreeSet::new(),
            };
            let worker_snapshot = snapshot.clone();
            let worker_model = model.clone();
            std::thread::spawn(move || {
                let units = qa::review_units(&worker_snapshot.cues);
                let findings = quality(&worker_snapshot).findings;
                let manual: BTreeSet<usize> = selected_id.into_iter().collect();
                let mut chosen = qa::ai::select_with_sampling(
                    strategy,
                    &units,
                    &findings,
                    &manual,
                    config.limits.smart_seed,
                    config.limits.smart_percent,
                );
                if !selected_only {
                    for (index, ids) in units.iter().enumerate() {
                        if worker_snapshot.review_session.units.iter().any(|unit| {
                            unit.needs_retry() && unit.ids.iter().any(|id| ids.contains(id))
                        }) && !chosen.contains(&index)
                        {
                            chosen.push(index);
                        }
                    }
                }
                let _ = tx.send(ReviewEvent::Total(chosen.len()));
                let chars = serde_json::to_string(&config.characters).unwrap_or_default();
                let mut meter = engine::Meter::default();
                for index in chosen {
                    if worker_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if !units[index].iter().any(|id| {
                        worker_snapshot
                            .cues
                            .iter()
                            .any(|cue| cue.id == *id && !cue.translation.trim().is_empty())
                    }) {
                        let _ = tx.send(ReviewEvent::Skip);
                        continue;
                    }
                    let Ok(prompt) =
                        qa::ai::prompt(&worker_snapshot.cues, &units, index, &config.terms, &chars)
                    else {
                        let _ = tx.send(ReviewEvent::Skip);
                        continue;
                    };
                    let signature_prompt = if config.limits.review_v5 {
                        engine::review_signature_prompt(
                            &prompt,
                            &worker_snapshot.cues,
                            &units[index],
                            &config.terms,
                            config.limits.review_v6,
                        ) + &if config.limits.review_v10 {
                            engine::review_v10_signature(&worker_snapshot.cues, &units[index])
                        } else if config.limits.review_v9 {
                            "\nreview_v9".to_owned()
                        } else if config.limits.review_v8 {
                            "\nreview_v8".to_owned()
                        } else if config.limits.review_v7 {
                            "
review_v7"
                                .to_owned()
                        } else {
                            "".to_owned()
                        }
                    } else {
                        prompt.clone()
                    };
                    let decorated = decorate_review_prompt(
                        &signature_prompt,
                        &worker_model,
                        &config.endpoint,
                        &config.limits.tuning,
                    );
                    if !selected_only
                        && !worker_snapshot.review_session.units.iter().any(|unit| {
                            unit.needs_retry()
                                && unit.ids.iter().any(|id| units[index].contains(id))
                        })
                        && worker_snapshot.review_session.completed(
                            &units[index],
                            &qa::session::signature(&decorated),
                            &worker_model,
                        )
                    {
                        let _ = tx.send(ReviewEvent::Skip);
                        continue;
                    }
                    let result = if config.limits.review_v5 {
                        if config.limits.review_v6 {
                            let review = if config.limits.review_v10 {
                                qa::v6::review_v10
                            } else if config.limits.review_v8 {
                                qa::v6::review_v8
                            } else if config.limits.review_v7 {
                                qa::v6::review_v7
                            } else {
                                qa::v6::review
                            };
                            review(
                                &prompt,
                                &worker_snapshot.cues,
                                &units[index],
                                &config.terms,
                                &config.characters,
                                None,
                                &mut |text, level| {
                                    if worker_cancel.load(Ordering::Relaxed) {
                                        return Err("已取消".into());
                                    }
                                    let mut stage = config.clone();
                                    stage.limits.tuning = engine::review_stage_tuning(
                                        &config.limits.tuning,
                                        level,
                                        &config.review_endpoint,
                                        &worker_model,
                                    );
                                    engine::request(
                                        &stage,
                                        &mut meter,
                                        &config.review_endpoint,
                                        &worker_model,
                                        &config.review_key,
                                        text,
                                    )
                                },
                            )
                        } else {
                            qa::v5::review(
                                &prompt,
                                &worker_snapshot.cues,
                                &units[index],
                                &config.terms,
                                &config.characters,
                                None,
                                &mut |text, level| {
                                    if worker_cancel.load(Ordering::Relaxed) {
                                        return Err("已取消".into());
                                    }
                                    let mut stage = config.clone();
                                    stage.limits.tuning = engine::review_stage_tuning(
                                        &config.limits.tuning,
                                        level,
                                        &config.review_endpoint,
                                        &worker_model,
                                    );
                                    engine::request(
                                        &stage,
                                        &mut meter,
                                        &config.review_endpoint,
                                        &worker_model,
                                        &config.review_key,
                                        text,
                                    )
                                },
                            )
                        }
                    } else {
                        qa::ai::review_detailed(
                            &prompt,
                            &worker_snapshot.cues,
                            &units[index],
                            &config.terms,
                            &config.characters,
                            &mut |review_prompt| {
                                if worker_cancel.load(Ordering::Relaxed) {
                                    return Err("已取消".into());
                                }
                                engine::request(
                                    &config,
                                    &mut meter,
                                    &config.review_endpoint,
                                    &worker_model,
                                    &config.review_key,
                                    review_prompt,
                                )
                            },
                        )
                    };
                    if worker_cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if tx
                        .send(ReviewEvent::Unit(units[index].clone(), decorated, result))
                        .is_err()
                    {
                        break;
                    }
                }
                let usage = subtitle_crew::model::RunUsage {
                    prompt_tokens: meter.prompt_tokens,
                    completion_tokens: meter.completion_tokens,
                    cost_usd: meter.cost_usd,
                    complete: !meter.unknown
                        && config.limits.input_per_million_usd > 0.0
                        && config.limits.output_per_million_usd > 0.0,
                };
                let _ = tx.send(ReviewEvent::Usage(usage));
            });
            this.update(cx, |this, cx| {
                if measure_time {
                    this.start_translation_clock(cx);
                }
                this.cancel = Some(cancel.clone());
                if !selected_only {
                    this.begin_repair_review();
                    this.project.review_session.needs_resume = true;
                    this.flow.review_restart_needed = true;
                    this.revision += 1;
                }
                this.status = if strategy == qa::ai::Strategy::Smart {
                    "智慧抽查進行中"
                } else {
                    "字幕審校進行中"
                }
                .into();
                cx.notify();
            })
            .ok();
            let mut total = 0usize;
            let mut done = 0usize;
            let mut failed = 0usize;
            let mut retried_ids = BTreeSet::new();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let mut finished = false;
                loop {
                    match rx.try_recv() {
                        Ok(ReviewEvent::Total(count)) => {
                            total = count;
                            this.update(cx, |this, cx| {
                                this.flow.review("審校中", done, total);
                                cx.notify();
                            })
                            .ok();
                        }
                        Ok(ReviewEvent::Skip) => {
                            total = total.saturating_sub(1);
                        }
                        Ok(ReviewEvent::Unit(ids, prompt, result)) => {
                            done += 1;
                            this.update(cx, |this, cx| {
                                if this
                                    .cancel
                                    .as_ref()
                                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                {
                                    return;
                                }
                                this.flow.review("審校中", done, total);
                                let current = ids.first().and_then(|id| {
                                    review_prompt(&this.project, *id, &this.review_model)
                                });
                                if current.as_deref() != Some(prompt.as_str()) {
                                    if !this.job_error {
                                        // stop: 舊版手動審校途中改過內容，舊結果不可套用
                                        this.status = "審校內容已變更，結果已略過".into();
                                    }
                                    this.job_error = true;
                                    cx.notify();
                                    return;
                                }
                                match result {
                                    Ok(outcome) => {
                                        retried_ids.extend(ids.iter().copied());
                                        let suggestions = outcome.verified;
                                        if this.project.settings.advanced.review_v5 {
                                            let signature = qa::session::signature(&prompt);
                                            this.project
                                                .review_session
                                                .supersede(&ids, &signature, &model);
                                        }
                                        this.suggestions
                                            .retain(|suggestion| !ids.contains(&suggestion.cue_id));
                                        this.suggestion_prompts.retain(|id, _| !ids.contains(id));
                                        this.project.review_session.record(
                                            qa::session::UnitResult {
                                                ids,
                                                prompt: qa::session::signature(&prompt),
                                                model: model.clone(),
                                                audit: outcome.audit,
                                                pending: outcome.unresolved.clone(),
                                                succeeded: true,
                                                suggestions: suggestions.clone(),
                                            },
                                        );
                                        for suggestion in suggestions {
                                            this.suggestion_prompts
                                                .insert(suggestion.cue_id, prompt.clone());
                                            this.suggestions.push(suggestion);
                                        }
                                        if !outcome.unresolved.is_empty() {
                                            this.status = format!(
                                                "字幕 {:?} 仍需人工確認，可在集中終審處理",
                                                outcome.unresolved
                                            );
                                        } else if !this.job_error {
                                            this.status = "審校進度已更新，可儲存專案".into();
                                        }
                                    }
                                    Err(error) => {
                                        failed += 1;
                                        this.project.review_session.record(
                                            qa::session::UnitResult {
                                                ids: ids.clone(),
                                                prompt: qa::session::signature(&prompt),
                                                model: model.clone(),
                                                audit: vec![qa::ai::ReviewAudit {
                                                    ids: ids.clone(),
                                                    stage: "review".into(),
                                                    code: qa::session::error_code(&error).into(),
                                                }],
                                                pending: vec![],
                                                succeeded: false,
                                                suggestions: vec![],
                                            },
                                        );
                                        // stop: 舊版手動審校失敗，需確認服務
                                        this.job_error = true;
                                        this.status = format!("字幕 {:?} 審校失敗：{}", ids, error);
                                        this.flow.error_station = Some(3);
                                        this.flow.error = Some(this.status.clone());
                                    }
                                }
                                this.revision += 1;
                                cx.notify();
                            })
                            .ok();
                        }
                        Ok(ReviewEvent::Usage(usage)) => {
                            this.update(cx, |this, _| {
                                this.project.runs.push(usage);
                                this.revision += 1;
                            })
                            .ok();
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            finished = true;
                            break;
                        }
                    }
                }
                if finished {
                    this.update(cx, |this, cx| {
                        if measure_time {
                            this.translation_time.stop(Instant::now());
                        }
                        let cancelled = cancel.load(Ordering::Relaxed);
                        let export = this
                            .cancel
                            .as_ref()
                            .is_some_and(|active| Arc::ptr_eq(active, &cancel))
                            && this.mode == mode
                            && this.project.settings.endpoint == snapshot.settings.endpoint
                            && this.repair_export_matches(
                                &snapshot,
                                &snapshot.cues,
                                export_source.as_deref(),
                            );
                        this.cancel = None;
                        this.flow.review("審校中", done, total);
                        this.flow.finish_review(cancelled, failed);
                        if selected_only {
                            this.flow.failed = this.flow.failed.max(previous_failed);
                            this.flow.smart = previous_smart;
                        }
                        let succeeded =
                            !cancelled && failed == 0 && done == total && !this.job_error;
                        finish_review_session(
                            &mut this.project,
                            &mut this.flow,
                            selected_only,
                            succeeded,
                            &retried_ids,
                        );
                        if !selected_only {
                            this.translation_time.resume_review = measure_time && !succeeded;
                        }
                        this.revision += 1;
                        if !this.job_error {
                            this.status = if cancelled {
                                "審校已取消；請儲存專案以便續審".into()
                            } else {
                                if strategy == qa::ai::Strategy::Smart {
                                    "智慧抽查完成，請儲存專案"
                                } else {
                                    "審校完成，請儲存專案"
                                }
                                .into()
                            };
                        }
                        if export && succeeded && !this.review_incomplete() {
                            this.journey = crate::gui_journey::Journey::Done;
                            this.quick_export(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                    break;
                }
            }
        })
        .detach();
    }
}

/// IDs of translated, unlocked cues with an active quality finding or AI suggestion.
pub(crate) fn issue_ids(
    project: &Project,
    report: &qa::Report,
    suggestions: &[qa::ai::Suggestion],
    suggestion_prompts: &std::collections::HashMap<usize, String>,
    review_model: &str,
) -> std::collections::HashSet<usize> {
    let model = if review_model.is_empty() {
        &project.settings.model
    } else {
        review_model
    };
    let retained = std::cell::OnceCell::new();
    let review_terms = || {
        retained.get_or_init(|| {
            qa::terms::retained_terms(&project.cues, &project.settings.advanced.terms)
        })
    };
    project
        .cues
        .iter()
        .filter(|cue| {
            if cue.locked || cue.translation.trim().is_empty() {
                return false;
            }
            report
                .findings
                .iter()
                .any(|finding| finding.cue_id == cue.id)
                || project.review_session.units.iter().any(|unit| {
                    unit.ids.contains(&cue.id)
                        && ((project.settings.advanced.review_v11
                            && unit.pending.contains(&cue.id))
                            || (unit.pending.contains(&cue.id)
                                && (!project.settings.advanced.review_v5
                                    || unit.ids.iter().all(|id| {
                                        project
                                            .cues
                                            .iter()
                                            .find(|cue| cue.id == *id)
                                            .is_some_and(|cue| !cue.locked)
                                    }))
                                && unit.model == *model
                                && review_prompt_with_terms(
                                    project,
                                    cue.id,
                                    review_model,
                                    review_terms(),
                                )
                                .is_some_and(|prompt| {
                                    unit.prompt == qa::session::signature(&prompt)
                                })))
                })
                || suggestions.iter().any(|suggestion| {
                    if suggestion.cue_id != cue.id {
                        return false;
                    }
                    let Some(prompt) =
                        review_prompt_with_terms(project, cue.id, review_model, review_terms())
                    else {
                        return false;
                    };
                    suggestion_prompts.get(&cue.id) == Some(&prompt)
                        && !project.review_session.history.iter().enumerate().any(
                            |(index, decision)| {
                                !project.review_session.superseded.contains(&index)
                                    && decision.cue_id == cue.id
                                    && decision.model == model
                                    && decision.prompt == qa::session::signature(&prompt)
                            },
                        )
                })
        })
        .map(|cue| cue.id)
        .collect()
}

#[cfg(test)]
mod issue_tests {
    use super::*;
    use subtitle_crew::model::Cue;
    #[test]
    fn selected_review_keeps_full_resume_and_full_retry_clears_covered_groups() {
        let mut project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    locked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        project.review_session.needs_resume = true;
        project.review_session.record(qa::session::UnitResult {
            ids: vec![1, 2],
            prompt: "old".into(),
            model: "test".into(),
            audit: vec![],
            pending: vec![],
            succeeded: false,
            suggestions: vec![],
        });
        let mut flow = crate::gui_flow::Flow::default();
        flow.review_restart_needed = true;
        let retried = BTreeSet::from([1]);
        finish_review_session(&mut project, &mut flow, true, true, &retried);
        assert!(project.review_session.needs_resume && flow.review_restart_needed);
        assert_eq!(project.review_session.units.len(), 1);
        finish_review_session(&mut project, &mut flow, false, false, &retried);
        assert!(project.review_session.needs_resume);
        finish_review_session(&mut project, &mut flow, false, true, &retried);
        assert!(!project.review_session.needs_resume && !flow.review_restart_needed);
        assert!(project.review_session.units.is_empty());
    }
    #[test]
    fn interrupted_full_review_survives_reload_and_single_review() {
        let mut project = Project::default();
        let mut flow = crate::gui_flow::Flow::default();
        assert!(!project.review_session.needs_resume && !flow.review_restart_needed);
        finish_review_session(&mut project, &mut flow, false, false, &BTreeSet::new());
        assert!(project.review_session.needs_resume && flow.review_restart_needed);
        let mut restored: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        finish_review_session(&mut restored, &mut flow, true, true, &BTreeSet::new());
        assert!(restored.review_session.needs_resume && flow.review_restart_needed);
        finish_review_session(&mut restored, &mut flow, false, true, &BTreeSet::new());
        assert!(!restored.review_session.needs_resume && !flow.review_restart_needed);
    }
    #[test]
    fn issues_are_unique_translated_and_unlocked() {
        let mut project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    translation: "譯文".into(),
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    translation: " ".into(),
                    ..Default::default()
                },
                Cue {
                    id: 3,
                    translation: "保留".into(),
                    locked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let finding = |id| qa::Finding {
            cue_id: id,
            severity: qa::Severity::Warning,
            code: String::new(),
            detail: String::new(),
        };
        let report = qa::Report {
            findings: vec![finding(1), finding(1), finding(2), finding(3)],
            ..Default::default()
        };
        assert_eq!(
            issue_ids(&project, &report, &[], &Default::default(), ""),
            [1].into_iter()
                .collect::<std::collections::HashSet<usize>>()
        );
        project.cues[0].locked = true;
        assert!(issue_ids(&project, &report, &[], &Default::default(), "").is_empty());
    }
    #[test]
    fn suggestions_must_match_current_context_and_remain_undecided() {
        let mut project = Project::default();
        project.settings.model = "model".into();
        project.cues.push(Cue {
            id: 1,
            original: "hello".into(),
            translation: "你好".into(),
            end_ms: 1000,
            ..Default::default()
        });
        let suggestion = qa::ai::Suggestion {
            cue_id: 1,
            evidence: String::new(),
            reason: String::new(),
            replacement: "您好".into(),
        };
        let prompt = review_prompt(&project, 1, "").unwrap();
        let mut prompts = std::collections::HashMap::new();
        prompts.insert(1, prompt.clone());
        let report = qa::Report::default();
        assert!(issue_ids(
            &project,
            &report,
            std::slice::from_ref(&suggestion),
            &prompts,
            ""
        )
        .contains(&1));
        project.cues[0].translation = "嗨".into();
        assert!(issue_ids(
            &project,
            &report,
            std::slice::from_ref(&suggestion),
            &prompts,
            ""
        )
        .is_empty());
        project.cues[0].translation = "你好".into();
        project.review_session.decide(
            suggestion.clone(),
            qa::session::signature(&prompt),
            "model".into(),
            qa::decision::Decision::Rejected,
        );
        assert!(issue_ids(&project, &report, &[suggestion], &prompts, "").is_empty());
    }
    #[test]
    fn system_errors_are_separate_from_manual_pending() {
        let mut project = Project::default();
        project.settings.model = "model".into();
        project.cues.push(Cue {
            id: 1,
            original: "Wait!".into(),
            translation: "等等！".into(),
            end_ms: 1000,
            ..Default::default()
        });
        let prompt = review_prompt(&project, 1, "").unwrap();
        project.review_session.record(qa::session::UnitResult {
            ids: vec![1],
            prompt: qa::session::signature(&prompt),
            model: "model".into(),
            audit: vec![],
            pending: vec![],
            succeeded: false,
            suggestions: vec![],
        });
        assert!(issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .is_empty());
        let unit = &mut project.review_session.units[0];
        unit.succeeded = true;
        unit.pending.push(1);
        assert!(issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .contains(&1));
        project.cues[0].translation = "等一下！".into();
        assert!(issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .is_empty());
    }
    #[test]
    fn smart_route_keeps_legacy_manual_pending_visible() {
        let mut project = Project::default();
        project.settings.advanced.select_review(11);
        project.cues.push(Cue {
            id: 1,
            original: "Wait!".into(),
            translation: "等等！".into(),
            ..Default::default()
        });
        project.review_session.units.push(qa::session::UnitResult {
            ids: vec![1],
            prompt: "old".into(),
            model: "old model".into(),
            succeeded: true,
            audit: vec![],
            pending: vec![1],
            suggestions: vec![],
        });
        assert!(issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .contains(&1));
        project.cues[0].locked = true;
        assert!(!issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .contains(&1));
    }
    #[test]
    fn default_review_is_smart_and_requires_translated_content() {
        assert_eq!(
            review_strategy(Mode::Standard, false),
            qa::ai::Strategy::Smart
        );
        assert_eq!(review_strategy(Mode::Quick, false), qa::ai::Strategy::Smart);
        assert_eq!(
            review_strategy(Mode::Manual, false),
            qa::ai::Strategy::Smart
        );
        assert_eq!(review_strategy(Mode::Full, false), qa::ai::Strategy::Full);
        assert_eq!(review_strategy(Mode::Risk, false), qa::ai::Strategy::Risk);
        assert_eq!(
            review_strategy(Mode::Standard, true),
            qa::ai::Strategy::Manual
        );
        let mut project = Project::default();
        project.cues.push(Cue {
            translation: " ".into(),
            ..Default::default()
        });
        assert!(!has_translation(&project));
        project.cues[0].translation = "譯文".into();
        assert!(has_translation(&project));
    }
}
