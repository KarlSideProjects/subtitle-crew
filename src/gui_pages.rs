use super::*;
use crate::gui_journey::Journey;
use gpui::{FontWeight, SharedString, Stateful};

fn first_editable_untranslated(cues: &[subtitle_crew::model::Cue]) -> Option<usize> {
    cues.iter()
        .position(|cue| !cue.locked && cue.translation.trim().is_empty())
}

fn primary(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .rounded_xl()
        .bg(rgb(0xad452a))
        .text_color(rgb(0xffffff))
        .px_5()
        .py_3()
        .text_center()
        .font_weight(FontWeight::BOLD)
        .child(label.into())
}

#[cfg(test)]
fn working_status(
    active: bool,
    stopping: bool,
    stopped: bool,
    error: bool,
    retry_review: bool,
) -> &'static str {
    if active {
        if stopping {
            "●  正在取消"
        } else {
            "●  正在處理"
        }
    } else if stopped {
        "●  已取消，進度已保留"
    } else if error {
        "●  工作需要處理"
    } else if retry_review {
        "●  審校未完成"
    } else {
        "●  等待下一步"
    }
}

fn working_message(active: bool, pending: usize, failed: bool, status: &str) -> String {
    if !active && pending > 0 && failed {
        let reason = status.replace("請重新審校", "補翻後再續審");
        format!("{reason} 已保留進度，可重試或手動修改剩餘 {pending} 句。")
    } else {
        status.into()
    }
}

impl Studio {
    pub(super) fn journey_quality(&mut self) {
        if self
            .quality_report
            .as_ref()
            .is_none_or(|(revision, _)| *revision != self.revision)
        {
            let report = self.quality_cache.refresh(
                &self.project.cues,
                &qa::terms::retained_terms(
                    &self.project.cues,
                    &self.project.settings.advanced.terms,
                ),
                &self.project.settings.advanced.qa_options,
            );
            self.quality_report = Some((self.revision, report));
        }
        if self
            .issue_cache
            .as_ref()
            .is_none_or(|(revision, _)| *revision != self.revision)
        {
            let report = &self
                .quality_report
                .as_ref()
                .expect("quality report initialized")
                .1;
            self.issue_cache = Some((
                self.revision,
                gui_review::issue_ids(
                    &self.project,
                    report,
                    &self.suggestions,
                    &self.suggestion_prompts,
                    &self.review_model,
                ),
            ));
        }
    }
    pub(super) fn journey_ready(&mut self, compact: bool, cx: &mut Context<Self>) -> Div {
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!(
                "SMOKE_JOURNEY_READY_VERSION {}",
                self.project.settings.advanced.review_version()
            );
        }
        let title = self
            .video_source
            .as_ref()
            .map(|(path, _, _)| {
                let name = Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let chars: Vec<char> = name.chars().collect();
                if chars.len() > 16 {
                    format!(
                        "{}…{}",
                        chars[..8].iter().collect::<String>(),
                        chars[chars.len() - 7..].iter().collect::<String>()
                    )
                } else {
                    name.into_owned()
                }
            })
            .unwrap_or_else(|| self.file_title.clone());
        div()
            .w_full()
            .flex()
            .flex_col()
            .when(compact, |panel| panel.gap_2())
            .when(!compact, |panel| panel.gap_3())
            .when(!compact, |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xad452a))
                        .child("●  準備開始"),
                )
            })
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("一切就緒，準備翻譯"),
            )
            .child(
                div()
                    .rounded_xl()
                    .bg(rgb(0xfff4e8))
                    .p_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().font_weight(FontWeight::BOLD).child(title))
                            .child(div().text_sm().text_color(rgb(0x6b584e)).child(
                                if self.project.asr_track.is_some() {
                                    format!("已辨識 {} 句", self.project.cues.len())
                                } else {
                                    format!("共 {} 句 · 原文 → 繁體中文", self.project.cues.len())
                                },
                            )),
                    )
                    .when(self.project.asr_track.is_some(), |card| {
                        card.child(
                            self.original_srt_button("ready_original_srt", cx)
                                .flex_shrink_0(),
                        )
                    }),
            )
            .when(self.video_source.is_some(), |panel| {
                panel.child(self.track_choices(cx))
            })
            .child(self.version_choices(cx))
            .child(
                div()
                    .id("journey_film")
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child("＋ 提供片名、連結或劇情介紹")
                    .on_click(cx.listener(|this, _, _, cx| this.find_film(cx))),
            )
            .child(
                primary("journey_start", "開始全片翻譯  →").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.skip_film();
                        this.start(false, cx);
                        if this.starting || this.cancel.is_some() {
                            this.journey = Journey::Working;
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x6b584e))
                    .child("只用字幕也能翻譯，不會自動上網。"),
            )
            .child(
                div()
                    .id("ready_preview")
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child(if self.show_preview {
                        "收合原文與影片畫格 ▴"
                    } else {
                        "查看原文與影片畫格 ▾"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_preview = !this.show_preview;
                        cx.notify();
                    })),
            )
            .child(self.ass_button("ready_ass", cx))
            .when(self.show_preview, |panel| {
                panel.child(
                    div()
                        .id("journey_ready_rows")
                        .max_h(px(150.))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .bg(rgb(0xfff4e8))
                        .p_2()
                        .text_sm()
                        .when_some(self.preview_frame.clone(), |preview, frame| {
                            preview.child(
                                gpui::img(frame)
                                    .w_full()
                                    .h(px(70.))
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                        })
                        .when(self.preview_frame.is_none(), |preview| {
                            preview.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0x6b584e))
                                    .child("目前沒有影片畫格"),
                            )
                        })
                        .children(self.project.cues.iter().take(3).map(|cue| {
                            div()
                                .py_1()
                                .child(subtitle_crew::v11::without_tags(&cue.original))
                        })),
                )
            })
            .when(!self.status.is_empty(), |panel| {
                panel.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x6b584e))
                        .child(self.status.clone()),
                )
            })
    }

    pub(super) fn journey_working(&mut self, cx: &mut Context<Self>) -> Div {
        let (pending, cue) = self.preview_cache.get(self.revision, &self.project.cues);
        self.journey_quality();
        let issues = self.issue_cache.as_ref().map_or(0, |(_, ids)| ids.len());
        let display = self.studio_display(pending, issues);
        let state = self.workflow_state(pending, issues);
        let active = self.starting || self.cancel.is_some();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        let retry_review = state == crate::gui_studio::WorkflowState::Blocked
            && pending == 0
            && self.review_incomplete();
        let percent = display
            .fraction
            .map(|value| format!("{}%", (value * 100.).floor() as usize));
        let wait = self
            .flow
            .waiting_since
            .filter(|_| active && !stopping)
            .map(|at| format!("等待模型回覆 {} 秒，無需操作", at.elapsed().as_secs()));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .child(if retry_review {
                                "審校尚未完成"
                            } else {
                                display.title
                            }),
                    )
                    .child(div().text_sm().text_color(rgb(0xad452a)).child(format!(
                        "●  {}",
                        if !active
                            && !self.flow.stopped
                            && (self.flow.error.is_some() || self.review_system_error())
                        {
                            "系統錯誤"
                        } else {
                            state.status()
                        }
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().text_color(rgb(0x6b584e)).child(
                        if retry_review
                            && super::gui_journey::failed_review_groups(&self.project) > 0
                        {
                            format!(
                                "{} 組審校未完成",
                                super::gui_journey::failed_review_groups(&self.project)
                            )
                        } else {
                            display.count
                        },
                    ))
                    .when_some(percent, |row, value| {
                        row.child(
                            div()
                                .text_2xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0xad452a))
                                .child(value),
                        )
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6b584e))
                    .child(wait.unwrap_or_else(|| {
                        if stopping {
                            "正在取消，已完成的進度會保留".into()
                        } else if !active && self.flow.stopped {
                            "已取消，已完成的進度已保留，可以繼續".into()
                        } else if retry_review && self.flow.error.is_none() && !self.job_error {
                            "審校尚未完成，請重試未完成的組別".into()
                        } else {
                            working_message(
                                active,
                                pending,
                                self.flow.error.is_some() || self.job_error,
                                if !active && pending > 0 {
                                    self.flow.error.as_deref().unwrap_or(&self.status)
                                } else {
                                    &self.status
                                },
                            )
                        }
                    })),
            )
            .when_some(display.fraction, |panel, value| {
                panel.child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(0xf1e1d0))
                        .child(
                            div()
                                .w(gpui::relative(value))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(0xad452a)),
                        ),
                )
            })
            .when(active, |panel| {
                panel.child(
                    div()
                        .id("journey_pause")
                        .cursor_pointer()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(0xead9c8))
                        .px_4()
                        .py_2()
                        .child(
                            if self
                                .cancel
                                .as_ref()
                                .is_some_and(|c| c.load(Ordering::Relaxed))
                            {
                                "正在取消，進度會保留"
                            } else {
                                "取消任務"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(cancel) = &this.cancel {
                                cancel.store(true, Ordering::Relaxed);
                            }
                            cx.notify();
                        })),
                )
            })
            .when(
                !active
                    && (pending > 0
                        || self.flow.error.is_some()
                        || self.flow.stopped
                        || self.job_error
                        || self.review_incomplete()
                        || self.flow.review_restart_needed
                        || self.project.review_session.needs_resume),
                |panel| {
                    panel.child(primary("journey_resume", state.action(pending)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if pending > 0 {
                                this.start(false, cx);
                            } else {
                                this.start_full_review(false, cx);
                            }
                            cx.notify();
                        }),
                    ))
                },
            )
            .when(
                !active
                    && pending > 0
                    && (self.flow.error.is_some() || self.job_error)
                    && first_editable_untranslated(&self.project.cues).is_some(),
                |panel| {
                    panel.child(
                        div()
                            .id("journey_manual_edit")
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child("手動修改 ›")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(index) = first_editable_untranslated(&this.project.cues)
                                {
                                    this.selected = index;
                                    this.open_editor("edit", cx);
                                }
                                cx.notify();
                            })),
                    )
                },
            )
            .when(retry_review, |panel| {
                panel.child(
                    div()
                        .id("journey_review_edit")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(rgb(0xad452a))
                        .child("前往工作台")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.journey = Journey::Workbench;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("toggle_preview")
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child(if self.show_preview {
                        "收合雙語預覽 ▴"
                    } else {
                        "展開雙語預覽 ▾"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_preview = !this.show_preview;
                        cx.notify();
                    })),
            )
            .when(self.show_preview, |panel| {
                panel.child(
                    div()
                        .id("journey_preview_text")
                        .max_h(px(145.))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .bg(rgb(0xfff4e8))
                        .p_3()
                        .text_sm()
                        .when_some(self.preview_frame.clone(), |preview, frame| {
                            preview.child(
                                gpui::img(frame)
                                    .w_full()
                                    .h(px(70.))
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                        })
                        .child(div().child(subtitle_crew::v11::without_tags(&cue.original)))
                        .child(div().font_weight(FontWeight::BOLD).child(
                            if cue.translation.is_empty() {
                                "等待翻譯…".to_string()
                            } else {
                                subtitle_crew::v11::without_tags(&cue.translation)
                            },
                        )),
                )
            })
    }

    pub(super) fn journey_review(&mut self, cx: &mut Context<Self>) -> Div {
        self.journey_quality();
        let report = &self
            .quality_report
            .as_ref()
            .expect("quality report initialized")
            .1;
        let ids = &self
            .issue_cache
            .as_ref()
            .expect("issue cache initialized")
            .1;
        let index = if self
            .project
            .cues
            .get(self.selected)
            .is_some_and(|cue| ids.contains(&cue.id))
        {
            self.selected
        } else {
            self.project
                .cues
                .iter()
                .position(|cue| ids.contains(&cue.id))
                .unwrap_or(self.project.cues.len())
        };
        self.selected = index;
        if std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_some() {
            eprintln!("SMOKE_JOURNEY_ISSUES {}", ids.len());
        }
        let cue = self.project.cues.get(index).cloned().unwrap_or_default();
        let suggestion = self
            .suggestions
            .iter()
            .find(|s| {
                s.cue_id == cue.id
                    && review_prompt(&self.project, s.cue_id, &self.review_model).as_ref()
                        == self.suggestion_prompts.get(&s.cue_id)
            })
            .cloned();
        let reason = suggestion
            .as_ref()
            .map(|s| s.reason.clone())
            .or_else(|| {
                report
                    .findings
                    .iter()
                    .find(|f| f.cue_id == cue.id)
                    .map(|f| f.detail.clone())
            })
            .unwrap_or_else(|| "請查看這句和前後文。".into());
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child("●  確認譯文"),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("有一句想請你看看"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6b584e))
                    .child(format!("還有 {} 句待確認，由你決定最後的譯法。", ids.len())),
            )
            .child(div().text_xs().text_color(rgb(0x6b584e)).child(reason))
            .child(
                div()
                    .rounded_lg()
                    .bg(rgb(0xfff4e8))
                    .p_2()
                    .text_sm()
                    .child(format!(
                        "原文  {}",
                        subtitle_crew::v11::without_tags(&cue.original)
                    )),
            )
            .child(
                div()
                    .rounded_lg()
                    .bg(rgb(0xfff4e8))
                    .p_2()
                    .text_sm()
                    .child(format!(
                        "譯文  {}",
                        subtitle_crew::v11::without_tags(&cue.translation)
                    )),
            )
            .when_some(suggestion.clone(), |panel, item| {
                panel.child(
                    div()
                        .rounded_lg()
                        .bg(rgb(0xeaf7f2))
                        .p_2()
                        .text_sm()
                        .child(format!("建議  {}", item.replacement)),
                )
            })
            .when(suggestion.is_some(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(primary("journey_accept", "採用建議").flex_1().on_click(
                            cx.listener(|this, _, _, cx| {
                                this.journey_decide(true);
                                cx.notify();
                            }),
                        ))
                        .child(
                            primary("journey_reject", "保留原譯")
                                .flex_1()
                                .bg(rgb(0xffe7cd))
                                .text_color(rgb(0x432d26))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.journey_decide(false);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(suggestion.is_none() && !ids.is_empty(), |panel| {
                panel.child(
                    primary("journey_keep", "保留這句並鎖定").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(cue) = this.project.cues.get(this.selected) {
                                let id = cue.id;
                                let previous = this.project.clone();
                                if engine::toggle_lock(&mut this.project, id) {
                                    this.record_change(&previous, "鎖定字幕");
                                    this.revision += 1;
                                    this.status = "已保留並鎖定這句".into();
                                }
                            }
                            cx.notify();
                        },
                    )),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_5()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child(
                        div()
                            .id("journey_edit")
                            .cursor_pointer()
                            .child("自己改這句 ›")
                            .on_click(cx.listener(|this, _, _, cx| this.action("edit", cx))),
                    )
                    .child(
                        div()
                            .id("journey_all")
                            .cursor_pointer()
                            .child("查看前後文 ›")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journey = Journey::Workbench;
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn journey_decide(&mut self, accept: bool) {
        if self.project.settings.advanced.review_v5 {
            self.decide_v5(accept);
            if std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_some() {
                eprintln!(
                    "SMOKE_JOURNEY_DECIDE {}",
                    if accept { "accept" } else { "reject" }
                );
            }
            return;
        }
        let Some(cue) = self.project.cues.get(self.selected).cloned() else {
            return;
        };
        let Some(suggestion) = self
            .suggestions
            .iter()
            .find(|s| s.cue_id == cue.id)
            .cloned()
        else {
            return;
        };
        let Some(prompt) = review_prompt(&self.project, cue.id, &self.review_model) else {
            return;
        };
        if self.cancel.is_some()
            || self.starting
            || cue.locked
            || self.suggestion_prompts.get(&cue.id) != Some(&prompt)
        {
            self.status = "建議已過期，請重新審校".into();
            return;
        }
        let previous = self.project.clone();
        if accept
            && (qa::guard::validate(
                &self.project.cues,
                cue.id,
                &suggestion.replacement,
                &qa::terms::retained_terms(
                    &self.project.cues,
                    &self.project.settings.advanced.terms,
                ),
                &self.project.settings.advanced.characters,
            )
            .is_err()
                || !engine::apply_translation(
                    &mut self.project,
                    cue.id,
                    cue.version,
                    suggestion.replacement.clone(),
                ))
        {
            self.status = "字幕已保留或資料過期".into();
            return;
        }
        if accept {
            self.project.series.manual_cues.insert(cue.id);
        }
        self.project.review_session.decide(
            suggestion,
            qa::session::signature(&prompt),
            if self.review_model.is_empty() {
                self.project.settings.model.clone()
            } else {
                self.review_model.clone()
            },
            if accept {
                qa::decision::Decision::Accepted
            } else {
                qa::decision::Decision::Rejected
            },
        );
        self.record_change(
            &previous,
            if accept {
                "採用建議"
            } else {
                "保留原譯"
            },
        );
        self.suggestions.retain(|s| s.cue_id != cue.id);
        self.suggestion_prompts.remove(&cue.id);
        self.revision += 1;
        if std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_some() {
            eprintln!(
                "SMOKE_JOURNEY_DECIDE {}",
                if accept { "accept" } else { "reject" }
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use subtitle_crew::model::Cue;

    #[test]
    fn manual_edit_selects_first_unlocked_missing_translation() {
        let cues = vec![
            Cue {
                locked: true,
                ..Default::default()
            },
            Cue {
                translation: "已有譯文".into(),
                ..Default::default()
            },
            Cue::default(),
        ];
        assert_eq!(first_editable_untranslated(&cues), Some(2));
        assert_eq!(first_editable_untranslated(&cues[..2]), None);
    }

    #[test]
    fn working_status_prioritizes_running_and_cancellation() {
        assert_eq!(working_status(true, true, true, true, true), "●  正在取消");
        assert_eq!(working_status(true, false, true, true, true), "●  正在處理");
        assert_eq!(
            working_status(false, false, true, true, true),
            "●  已取消，進度已保留"
        );
        assert_eq!(
            working_status(false, false, false, true, true),
            "●  工作需要處理"
        );
        assert_eq!(
            working_status(false, false, false, false, true),
            "●  審校未完成"
        );
        assert_eq!(
            working_status(false, false, false, false, false),
            "●  等待下一步"
        );
    }

    #[test]
    fn missing_translation_takes_priority_over_review_retry_message() {
        let message = working_message(false, 7, true, "部分字幕審校失敗，請重新審校");
        assert!(message.contains("重試或手動修改剩餘 7 句"));
        assert!(message.contains("已保留進度"));
        assert!(message.contains("部分字幕審校失敗"));
        assert!(message.contains("補翻後再續審"));
        assert!(!message.contains("請重新審校"));
        for error in ["API 認證失敗", "額度不足", "混合初翻失敗"] {
            assert!(working_message(false, 7, true, error).contains(error));
        }
        assert_eq!(working_message(false, 0, true, "重新審校"), "重新審校");
        assert_eq!(working_message(true, 7, true, "處理中"), "處理中");
        assert_eq!(working_message(false, 7, false, "連線失敗"), "連線失敗");
    }

    #[test]
    fn manual_edits_clear_only_the_changed_suggestion() {
        let mut project = Project::default();
        project.settings.model = "model".into();
        for id in 1..=6 {
            project.cues.push(Cue {
                id,
                original: format!("source {id}."),
                translation: format!("初譯 {id}"),
                end_ms: 1000,
                ..Default::default()
            });
        }
        let suggestions: Vec<_> = [1, 6]
            .into_iter()
            .map(|cue_id| qa::ai::Suggestion {
                cue_id,
                evidence: String::new(),
                reason: String::new(),
                replacement: "建議".into(),
            })
            .collect();
        let prompts = [1, 6]
            .into_iter()
            .map(|id| (id, review_prompt(&project, id, "").unwrap()))
            .collect();
        let report = qa::Report::default();
        assert_eq!(
            gui_review::issue_ids(&project, &report, &suggestions, &prompts, "").len(),
            2
        );
        assert!(engine::apply_translation(
            &mut project,
            1,
            0,
            "修改一".into()
        ));
        let remaining = gui_review::issue_ids(&project, &report, &suggestions, &prompts, "");
        assert!(!remaining.contains(&1));
        assert!(remaining.contains(&6));
        assert!(engine::apply_translation(
            &mut project,
            6,
            0,
            "修改六".into()
        ));
        assert!(gui_review::issue_ids(&project, &report, &suggestions, &prompts, "").is_empty());
    }
}
