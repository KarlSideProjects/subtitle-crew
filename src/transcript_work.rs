use super::*;
use subtitle_crew::model::Transcript;

pub(super) fn transcript_button_label(
    has_asr: bool,
    transcript: Option<&Transcript>,
) -> &'static str {
    if !has_asr {
        "製作逐字稿"
    } else if transcript.is_some_and(Transcript::complete) {
        "查看逐字稿"
    } else {
        "校對逐字稿"
    }
}

impl Studio {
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
    fn transcript_entry_names_the_next_action() {
        assert_eq!(transcript_button_label(false, None), "製作逐字稿");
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
