use super::*;
use subtitle_crew::model::Transcript;

pub(super) fn transcript_button_label(
    has_asr: bool,
    transcript: Option<&Transcript>,
) -> &'static str {
    if !has_asr {
        "改用音軌聽寫"
    } else if transcript.is_some_and(Transcript::complete) {
        "查看逐字稿"
    } else {
        "校對逐字稿"
    }
}

pub(super) fn can_translate_transcript(project: &Project) -> bool {
    let Some(transcript) = &project.transcript else {
        return false;
    };
    if project.asr_track.is_none()
        || project.video_track.is_some()
        || project.cues.is_empty()
        || transcript.lines.len() != project.cues.len()
        || !transcript.complete()
        || project
            .cues
            .iter()
            .any(|cue| cue.locked || cue.version != 0 || !cue.translation.is_empty())
        || project
            .original_baseline
            .as_ref()
            .is_some_and(|base| base != &project.cues)
    {
        return false;
    }
    let glossary = &project.glossary;
    let review = &project.review_session;
    let memory = &project.memory;
    project.history.is_empty()
        && project.initial_drafts.is_empty()
        && project.runs.is_empty()
        && project.batches.is_empty()
        && project.failure_diagnostics.is_empty()
        && project.repair_ids.is_empty()
        && project.smart_checkpoint.is_none()
        && project.smart_audit_snapshot.is_none()
        && project.final_review_progress.is_none()
        && project.independent_review.is_none()
        && project.prior_independent_review.is_none()
        && project.blind_audit_progress.is_none()
        && project.previous_blind_audits.is_empty()
        && project.video_review_digest.is_none()
        && review.units.is_empty()
        && review.history.is_empty()
        && review.superseded.is_empty()
        && !review.needs_resume
        && !glossary.complete
        && glossary.scanned == 0
        && glossary.found.is_empty()
        && glossary.pending.is_empty()
        && glossary.skipped.is_empty()
        && memory.summaries.is_empty()
        && memory.terms.is_empty()
        && memory.conflicts.is_empty()
        && serde_json::to_value(&project.v11).is_ok_and(|state| {
            serde_json::to_value(subtitle_crew::v11::State::default())
                .is_ok_and(|empty| state == empty)
        })
        && (project.series.is_empty()
            || serde_json::to_value(&project.series).is_ok_and(|series| {
                serde_json::to_value(subtitle_crew::series::Series::new_project())
                    .is_ok_and(|empty| series == empty)
            }))
}

impl Studio {
    pub(super) fn translate_transcript(&mut self, cx: &mut Context<Self>) {
        if self.flow.dialog.is_some()
            || self.cancel.is_some()
            || self.starting
            || self.video_cancel.is_some()
            || self.file_loading.is_some()
            || self.transcript_check.is_some()
        {
            self.status = "請等目前的工作完成，再用校對稿翻譯。".into();
            cx.notify();
            return;
        }
        if self.transcript_dirty(cx) {
            self.status = "請先確認或取消這句的修改。".into();
            cx.notify();
            return;
        }
        if !can_translate_transcript(&self.project)
            || self.review_incomplete()
            || self.flow.stopped
            || self.flow.error.is_some()
            || self.job_error
        {
            self.status = "請先完成逐字稿校對。已有翻譯進度時，請從原本的工作接續。".into();
            cx.notify();
            return;
        }

        let mut project = self.project.clone();
        let transcript = project.transcript.as_mut().expect("已確認專案有逐字稿");
        if let Err(error) = transcript.apply_to_translation(&mut project.cues) {
            self.status = error;
            cx.notify();
            return;
        }
        project.original_baseline = Some(project.cues.clone());
        let revision = self.revision + 1;
        if let Err(error) = self.recovery.save_now(&project, revision) {
            self.status = format!("校對稿仍在。無法備份翻譯用的版本，請再試一次。{error}");
            cx.notify();
            return;
        }
        self.project = project;
        self.revision = revision;
        self.transcript = None;
        self.start_job(false, false, cx);
    }

    pub(super) fn transcript_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = transcript_button_label(
            self.project.asr_track.is_some(),
            self.project.transcript.as_ref(),
        );
        let studio = cx.entity().downgrade();
        div()
            .id(id)
            .tab_index(0)
            .role(gpui::Role::Button)
            .cursor_pointer()
            .px(px(7.))
            .py(px(3.))
            .rounded_md()
            .whitespace_nowrap()
            .border_1()
            .border_color(rgb(0xce906c))
            .bg(rgb(0xffe7cd))
            .text_color(rgb(0x92361f))
            .hover(|s| s.bg(rgb(0xffd9b5)))
            .focus_visible(|s| s.bg(rgb(0xffd9b5)))
            .child(label)
            .on_click(cx.listener(|this, _, _, cx| this.enter_transcript(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.enter_transcript(cx);
                    cx.stop_propagation();
                }
            }))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, _, cx| {
                studio.update(cx, |this, cx| this.enter_transcript(cx)).ok();
            })
    }

    pub(super) fn enter_transcript(&mut self, cx: &mut Context<Self>) {
        if self.flow.dialog.is_some()
            || self.cancel.is_some()
            || self.starting
            || self.transcript.is_some()
        {
            return;
        }
        if self.project.asr_track.is_none() {
            if let Some(path) = self.project.video_path.clone() {
                self.action_path("listen", Some(path), cx);
            }
            return;
        }
        if self.project.transcript.is_none() {
            self.project.transcript = Some(Transcript::new(&self.project.cues, &[]));
            self.revision += 1;
        }
        self.status = "可複聽原音，確認後會保留修改。".into();
        self.show_transcript(cx);
        self.start_transcript_check(cx);
    }

    pub(super) fn confirm_transcript(
        &mut self,
        index: usize,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.transcript_check.is_some() || self.flow.dialog.is_some() {
            return false;
        }
        let number = index + 1;
        let text = text.trim();
        if text.is_empty() || text.lines().any(|l| l.trim().is_empty()) || text.contains('\0') {
            self.status = format!("請填寫第 {number} 句，句中不能有空白行。");
            cx.notify();
            return false;
        }
        let Some(line) = self
            .project
            .transcript
            .as_mut()
            .and_then(|t| t.lines.get_mut(index))
        else {
            return false;
        };
        let previous = line.clone();
        line.text = text.to_owned();
        line.confirmed = true;
        let revision = self.revision + 1;
        let saved = self.recovery.save_now(&self.project, revision);
        cx.notify();
        if let Err(e) = saved {
            self.project.transcript.as_mut().unwrap().lines[index] = previous;
            self.status = format!("第 {number} 句自動備份失敗。修改還在編輯欄，請再確認一次。{e}");
            return false;
        }
        self.revision = revision;
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_TRANSCRIPT_CONFIRMED {index}");
        }
        self.status = format!("第 {number} 句已確認並自動備份。下次要接著做，請按「儲存進度」。");
        true
    }

    pub(super) fn cancel_transcript_check(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.transcript_check {
            cancel.store(true, Ordering::Relaxed);
            self.status = "正在取消語意檢查".into();
            cx.notify();
        }
    }

    pub(super) fn start_transcript_check(&mut self, cx: &mut Context<Self>) {
        if self.transcript.is_none()
            || self.transcript_check.is_some()
            || self.flow.dialog.is_some()
            || self.transcript_dirty(cx)
        {
            return;
        }
        let Some(t) = self.project.transcript.as_ref() else {
            return;
        };
        let (indices, lines): (Vec<_>, Vec<_>) = t
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.confirmed && l.semantic.is_none())
            .map(|(i, l)| (i, l.text.clone()))
            .unzip();
        if lines.is_empty() {
            return;
        }
        let total = lines.len();
        self.status = format!("正在連接本機 Qwen4，待檢查 {total} 句");
        let cancel = Arc::new(AtomicBool::new(false));
        self.transcript_check = Some(cancel.clone());
        let worker = cancel.clone();
        let (send, recv) = std::sync::mpsc::channel();
        let mut revision = self.revision;
        let task = cx.background_executor().spawn(async move {
            transcript_semantic::check(&lines, &worker, |batch| {
                let _ = send.send(batch.to_vec());
            })
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut done = 0;
            loop {
                match recv.try_recv() {
                    Ok(batch) => {
                        let active = this.update(cx, |this, cx| {
                            if !this
                                .transcript_check
                                .as_ref()
                                .is_some_and(|flag| Arc::ptr_eq(flag, &cancel))
                                || this.transcript.is_none()
                                || this.revision != revision
                            {
                                return false;
                            }
                            let Some(t) = this.project.transcript.as_mut() else {
                                return false;
                            };
                            for score in batch {
                                let line = &mut t.lines[indices[done]];
                                if !line.confirmed {
                                    line.semantic = Some(score);
                                }
                                done += 1;
                            }
                            this.revision += 1;
                            revision = this.revision;
                            this.status = format!("本機 Qwen4 已檢查 {done}／{total} 句");
                            cx.notify();
                            true
                        });
                        if !matches!(active, Ok(true)) {
                            cancel.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(70))
                            .await
                    }
                }
            }
            let result = task.await;
            this.update(cx, |this, cx| {
                if !this
                    .transcript_check
                    .as_ref()
                    .is_some_and(|flag| Arc::ptr_eq(flag, &cancel))
                {
                    return;
                }
                this.transcript_check = None;
                if this.transcript.is_none() || this.revision != revision {
                    return;
                }
                this.status = if cancel.load(Ordering::Relaxed) {
                    format!("已取消，保留已檢查的 {done} 句。可接續檢查。")
                } else if let Err(error) = result {
                    format!("語意檢查未完成，保留已檢查的 {done} 句。{error}")
                } else if this
                    .project
                    .transcript
                    .as_ref()
                    .is_some_and(Transcript::complete)
                {
                    "語意檢查完成，沒有待確認的句子，可以匯出逐字稿。".into()
                } else {
                    "語意檢查完成。請複聽待確認的句子。".into()
                };
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_TRANSCRIPT_CHECKED {done}/{total}");
                }
                this.refresh_transcript(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use subtitle_crew::model::Cue;

    #[test]
    fn translating_transcript_requires_clean_asr_progress() {
        let cues = vec![Cue {
            id: 1,
            original: "原先聽寫".into(),
            ..Default::default()
        }];
        let mut transcript = Transcript::new(&cues, &[Some(0.99)]);
        let mut project = Project {
            asr_track: Some("cohere".into()),
            asr_audio_stream: Some(2),
            original_baseline: Some(cues.clone()),
            transcript: Some(transcript.clone()),
            cues,
            series: subtitle_crew::series::Series::new_project(),
            ..Default::default()
        };
        assert!(!can_translate_transcript(&project));
        transcript.lines[0].semantic = Some(2);
        project.transcript = Some(transcript.clone());
        assert!(!can_translate_transcript(&project));
        transcript.lines[0].confirmed = true;
        transcript.lines[0].text = "人工校正".into();
        project.transcript = Some(transcript);
        assert!(can_translate_transcript(&project));

        let changes: [fn(&mut Project); 11] = [
            |p| p.asr_track = None,
            |p| p.cues[0].translation = "已有譯文".into(),
            |p| p.cues[0].locked = true,
            |p| p.cues[0].version += 1,
            |p| p.repair_ids.push(1),
            |p| p.review_session.needs_resume = true,
            |p| p.glossary.scanned = 1,
            |p| p.glossary.complete = true,
            |p| p.v11.scanned = 1,
            |p| p.runs.push(Default::default()),
            |p| {
                p.series.manual_cues.insert(1);
            },
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut used = project.clone();
            change(&mut used);
            assert!(!can_translate_transcript(&used), "已有進度的案例 {index}");
        }
        project
            .transcript
            .as_mut()
            .unwrap()
            .apply_to_translation(&mut project.cues)
            .unwrap();
        project.original_baseline = Some(project.cues.clone());
        assert!(can_translate_transcript(&project));
        assert_eq!(project.asr_audio_stream, Some(2));
    }

    #[test]
    fn transcript_entry_names_the_next_action() {
        assert_eq!(transcript_button_label(false, None), "改用音軌聽寫");
        assert_eq!(transcript_button_label(true, None), "校對逐字稿");
        let cues = [Cue {
            id: 1,
            original: "測試句。".into(),
            ..Default::default()
        }];
        let mut transcript = Transcript::new(&cues, &[Some(0.99)]);
        assert_eq!(
            transcript_button_label(true, Some(&transcript)),
            "校對逐字稿"
        );
        transcript.lines[0].semantic = Some(1);
        assert_eq!(
            transcript_button_label(true, Some(&transcript)),
            "校對逐字稿"
        );
        transcript.lines[0].confirmed = true;
        assert_eq!(
            transcript_button_label(true, Some(&transcript)),
            "查看逐字稿"
        );
    }
}
