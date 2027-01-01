use super::*;
use crate::gui_journey::Journey;
use gpui::{FontWeight, SharedString, Stateful};

pub(super) fn first_editable_untranslated(cues: &[subtitle_crew::model::Cue]) -> Option<usize> {
    cues.iter()
        .position(|cue| !cue.locked && cue.translation.trim().is_empty())
}

fn preview_context(index: usize) -> std::ops::Range<usize> {
    index.saturating_sub(3)..index + 1
}

fn preview_can_roll(active: bool, stopping: bool, collapsed: bool, stopped: bool) -> bool {
    active && !stopping && !collapsed && !stopped
}

#[cfg(test)]
fn preview_smoke_enabled() -> bool {
    smoke_endpoint().is_some() && std::env::var("SUBTRANS_PREVIEW_SMOKE").as_deref() == Ok("1")
}

#[cfg(test)]
fn preview_smoke_bounds(rect: Bounds<gpui::Pixels>, sep: char) -> String {
    let [x, y, w, h] = [
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    ]
    .map(f32::from);
    format!("{x}{sep}{y}{sep}{w}{sep}{h}")
}

pub(super) fn preview_smoke_control(button: Stateful<Div>, name: &'static str) -> Stateful<Div> {
    #[cfg(test)]
    if preview_smoke_enabled() {
        return button.relative().child(
            gpui::canvas(
                move |bounds, window, _| {
                    let visible = bounds.intersect(&window.content_mask().bounds);
                    if visible.size.width > px(0.) && visible.size.height > px(0.) {
                        let viewport = window.viewport_size();
                        eprintln!(
                            "PREVIEW_SMOKE control {name} {} window={}x{}",
                            preview_smoke_bounds(visible, ' '),
                            f32::from(viewport.width),
                            f32::from(viewport.height),
                        );
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full(),
        );
    }
    let _ = name;
    button
}

#[cfg(test)]
fn preview_smoke_layout(
    current: usize,
    moving: bool,
    visible: Bounds<gpui::Pixels>,
    mut rows: Vec<(usize, Bounds<gpui::Pixels>)>,
) -> String {
    use std::fmt::Write as _;
    rows.sort_by_key(|(_, rect)| rect.origin.y);
    let mut line = format!(
        "PREVIEW_SMOKE layout {current} {} {}",
        u8::from(moving),
        preview_smoke_bounds(visible, ' '),
    );
    for (id, rect) in rows {
        write!(line, " {id}:{}", preview_smoke_bounds(rect, ':')).unwrap();
    }
    line
}

fn preview_pair(
    cue: &subtitle_crew::model::Cue,
    waiting: bool,
    current: bool,
    top: f32,
    height: f32,
) -> Div {
    let line_height = height / 2. - 2.;
    let translated = !cue.translation.trim().is_empty();
    let translation = if translated {
        subtitle_crew::v11::without_tags(&cue.translation)
    } else if waiting && !cue.locked {
        "等待翻譯…".into()
    } else {
        "尚未翻譯".into()
    };
    let row = |label: &'static str, text: String, is_translation: bool| {
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(if is_translation { 0x176b55 } else { 0x806d62 }))
                    .child(label),
            )
            .child(
                div()
                    .id((label, cue.id))
                    .flex_1()
                    .min_w_0()
                    .max_h(px(line_height))
                    .overflow_y_scroll()
                    .when(is_translation, |line| line.text_color(rgb(0x176b55)))
                    .when(is_translation && current, |line| {
                        line.font_weight(FontWeight::BOLD)
                    })
                    .child(text),
            )
    };
    div()
        .absolute()
        .top(px(top))
        .w_full()
        .h(px(height))
        .px_2()
        .rounded_md()
        .when(current, |pair| pair.bg(rgb(0xffead3)))
        .flex()
        .flex_col()
        .justify_center()
        .text_size(px(if height < 40. { 12. } else { 14. }))
        .line_height(px(line_height))
        .text_color(rgb(if current { 0x442519 } else { 0x705e54 }))
        .child(row(
            "原文",
            subtitle_crew::v11::without_tags(&cue.original),
            false,
        ))
        .child(row("譯文", translation, true))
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
    pub(super) fn listen_next_step(&self) -> &'static str {
        if self.offer_corrected_translation() {
            "可匯出逐字稿，或用校對稿翻譯。"
        } else if self
            .project
            .transcript
            .as_ref()
            .is_some_and(|t| t.complete())
        {
            "可查看全文、匯出逐字稿或翻譯。"
        } else {
            "只需複聽疑句，也可以直接翻譯。"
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
        let from_audio = self.project.asr_track.is_some();
        let translate_label = if self.offer_corrected_translation() {
            "用校對稿翻譯"
        } else if from_audio {
            "直接翻譯"
        } else {
            "開始全片翻譯  →"
        };
        let translate = preview_smoke_control(primary("journey_start", translate_label), "start")
            .on_click(cx.listener(|this, _, _, cx| {
                this.start_from_source(cx);
                if this.starting || this.cancel.is_some() {
                    this.journey = Journey::Working;
                }
                cx.notify();
            }));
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
            .child(if self.project.video_path.is_some() {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xl().font_weight(FontWeight::BOLD).child(
                        if self.project.asr_track.is_some() {
                            "已完成聽寫"
                        } else {
                            "準備翻譯"
                        },
                    ))
                    .when(!from_audio, |row| {
                        row.child(self.transcript_button("ready_transcript", cx))
                    })
            } else {
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("一切就緒，準備翻譯")
            })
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
                            .child(div().truncate().font_weight(FontWeight::BOLD).child(title))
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
            .child(if from_audio {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        self.transcript_button("ready_transcript", cx)
                            .flex_1()
                            .rounded_xl()
                            .py(px(11.))
                            .text_center()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(translate.flex_1().px_1())
            } else {
                div().child(translate)
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .id("ready_preview")
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(if from_audio && self.preview_frame.is_none() {
                                if self.show_preview {
                                    "收合原文 ▴"
                                } else {
                                    "查看原文 ▾"
                                }
                            } else if self.show_preview {
                                "收合原文與影片畫格 ▴"
                            } else {
                                "查看原文與影片畫格 ▾"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_preview = !this.show_preview;
                                cx.notify();
                            })),
                    )
                    .child(self.film_button("journey_film", cx)),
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
                        .when(!from_audio && self.preview_frame.is_none(), |preview| {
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

    pub(super) fn journey_working(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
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
        let cues = &self.project.cues;
        let find = |id: usize| {
            let index = id.wrapping_sub(1);
            cues.get(index)
                .filter(|cue| cue.id == id)
                .map(|_| index)
                .or_else(|| cues.iter().position(|cue| cue.id == id))
        };
        let rolling = if preview_can_roll(
            active,
            stopping,
            self.flow.preview_collapsed,
            self.flow.stopped,
        ) {
            self.preview_cache
                .rolling_pair(Instant::now())
                .and_then(|(old, new, t)| Some((find(old)?, find(new)?, t)))
        } else {
            self.preview_cache.skip_roll();
            None
        };
        let current = if let Some((old, new, t)) = rolling {
            window.request_animation_frame();
            if t < 0.5 {
                old
            } else {
                new
            }
        } else {
            find(cue.id).unwrap_or_default()
        };
        let preview_id = cues.get(current).map_or(cue.id, |cue| cue.id);
        #[cfg(test)]
        if preview_smoke_enabled() {
            if stopping {
                eprintln!("PREVIEW_SMOKE cancelling");
            } else if !active && self.flow.stopped {
                eprintln!("PREVIEW_SMOKE cancelled");
            }
            if self.flow.preview_collapsed {
                eprintln!("PREVIEW_SMOKE collapsed");
            }
        }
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
                    .gap_1()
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
                panel.child(preview_smoke_control(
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
                            this.cancel_job();
                            cx.notify();
                        })),
                    "cancel",
                ))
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
                                this.start_full_review_with_export(
                                    false,
                                    false,
                                    this.translation_time.resume_review,
                                    cx,
                                );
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
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(preview_smoke_control(
                        div()
                            .id("toggle_preview")
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(if self.flow.preview_collapsed {
                                "展開雙語預覽 ▾".to_owned()
                            } else {
                                format!("即時雙語預覽　#{preview_id} ▴")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flow.preview_collapsed = !this.flow.preview_collapsed;
                                cx.notify();
                            })),
                        "toggle",
                    ))
                    .when_some(
                        self.translation_time.seconds(Instant::now()),
                        |row, seconds| {
                            row.child(
                                div()
                                    .text_xs()
                                    .flex_shrink_0()
                                    .text_color(rgb(0x6b584e))
                                    .child(format!(
                                        "總耗時 {:02}:{:02}:{:02}",
                                        seconds / 3600,
                                        seconds / 60 % 60,
                                        seconds % 60
                                    )),
                            )
                        },
                    ),
            )
            .when(
                !self.flow.preview_collapsed && !self.project.cues.is_empty(),
                |panel| {
                    let (height, gap) = if window.viewport_size().height < px(730.) {
                        (32., 4.)
                    } else {
                        (40., 8.)
                    };
                    let step = height + gap;
                    let mut viewport = div().relative().w_full().overflow_hidden();
                    // Backfills switch to their own neighbours instead of joining unrelated scenes.
                    let (anchor, next, t) = rolling
                        .filter(|(old, new, _)| *new == old + 1)
                        .unwrap_or((current, current, 0.));
                    let context = preview_context(anchor);
                    let count = context.len();
                    let shift = if count == 4 { t } else { 0. };
                    viewport = viewport.h(px((count as f32 + t - shift) * step - gap));
                    for (row, index) in (context.start..=next).enumerate() {
                        let entry = if count < 4 && index > anchor {
                            0.5 * (1. - t)
                        } else {
                            0.
                        };
                        viewport = viewport.child(preview_pair(
                            &cues[index],
                            index == current && active && !stopping,
                            index == current,
                            (row as f32 + entry - shift) * step,
                            height,
                        ));
                    }
                    #[cfg(test)]
                    if preview_smoke_enabled() {
                        let ids: Vec<_> = cues[context.start..=next]
                            .iter()
                            .map(|cue| cue.id)
                            .collect();
                        viewport = viewport.on_children_prepainted(move |bounds, window, _| {
                            eprintln!(
                                "{}",
                                preview_smoke_layout(
                                    preview_id,
                                    t > 0.,
                                    window.content_mask().bounds,
                                    ids.iter().copied().zip(bounds).collect(),
                                ),
                            );
                        });
                    }
                    panel.child(div().rounded_lg().bg(rgb(0xfff8f1)).child(viewport))
                },
            )
    }

    pub(super) fn journey_review(&mut self, cx: &mut Context<Self>) -> Div {
        let (pending, _) = self.preview_cache.get(self.revision, &self.project.cues);
        let quick_export = self.can_quick_export(pending);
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
            .when(quick_export, |panel| {
                panel.child(self.quick_export_button("journey_quick_export", cx))
            })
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
    fn preview_context_keeps_three_preceding_cues_and_follows_backfills() {
        assert_eq!(preview_context(0), 0..1);
        assert_eq!(preview_context(7), 4..8);
        assert_eq!(preview_context(2), 0..3);
    }

    #[test]
    fn preview_smoke_reports_visual_order_and_unmodified_spacing() {
        let rect = |top, height| Bounds {
            origin: gpui::point(px(20.), px(top)),
            size: size(px(300.), px(height)),
        };
        assert_eq!(
            preview_smoke_layout(
                9,
                true,
                rect(100., 104.),
                vec![
                    (10, rect(167., 32.)),
                    (8, rect(95., 32.)),
                    (9, rect(131., 32.))
                ],
            ),
            "PREVIEW_SMOKE layout 9 1 20 100 300 104 8:20:95:300:32 9:20:131:300:32 10:20:167:300:32"
        );
        assert_eq!(
            preview_smoke_layout(
                10,
                false,
                rect(100., 104.),
                vec![(9, rect(138., 32.)), (10, rect(100., 32.))],
            ),
            "PREVIEW_SMOKE layout 10 0 20 100 300 104 10:20:100:300:32 9:20:138:300:32"
        );
    }

    #[test]
    fn preview_cannot_roll_while_cancelling_or_stopped() {
        assert!(preview_can_roll(true, false, false, false));
        assert!(!preview_can_roll(true, true, false, false));
        assert!(!preview_can_roll(true, false, false, true));
        assert!(!preview_can_roll(true, false, true, false));
        assert!(!preview_can_roll(false, false, false, false));
    }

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
