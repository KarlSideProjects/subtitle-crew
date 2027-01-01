use super::*;
use gpui::{Animation, AnimationExt, ExternalPaths, FontWeight};

pub(super) fn drag_window(_: &gpui::MouseDownEvent, window: &mut Window, _: &mut App) {
    window.start_window_move();
}

pub(super) const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

pub(super) fn crew_logo() -> Div {
    static LOGO: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
    let logo = LOGO
        .get_or_init(|| {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                LOGO_PNG.to_vec(),
            ))
        })
        .clone();
    div()
        .relative()
        .w(px(48.))
        .h(px(38.))
        .flex_shrink_0()
        .overflow_hidden()
        .child(
            gpui::img(logo)
                .absolute()
                .top(px(-5.))
                .left(px(0.))
                .size(px(48.)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Journey {
    Home,
    Ready,
    Working,
    Review,
    Done,
    Workbench,
}

fn working_step(stage: crate::gui_cat::CatStage, pending: usize) -> usize {
    use crate::gui_cat::CatStage;
    match stage {
        CatStage::Glossary => 2,
        CatStage::Reviewing => 4,
        CatStage::Editing | CatStage::Verifying if pending == 0 => 5,
        _ => 3,
    }
}

pub(super) fn completed_journey(pending: usize, issues: usize, failed: bool) -> Journey {
    if pending > 0 || failed {
        Journey::Working
    } else if issues > 0 {
        Journey::Review
    } else {
        Journey::Done
    }
}

fn review_incomplete(flow: &crate::gui_flow::Flow, project: &Project) -> bool {
    flow.failed > 0
        || flow.smart.failed > 0
        || flow.review_restart_needed
        || project.review_session.needs_resume
        || project.smart_checkpoint.is_some()
        || failed_review_groups(project) > 0
}

pub(super) fn failed_review_groups(project: &Project) -> usize {
    if project.settings.advanced.review_v11 {
        return 0;
    }
    project
        .review_session
        .units
        .iter()
        .filter(|unit| {
            unit.needs_retry()
                && unit
                    .ids
                    .iter()
                    .any(|id| project.cues.iter().any(|cue| cue.id == *id && !cue.locked))
        })
        .count()
}

pub(super) fn suggested_filename(title: &str) -> String {
    let title = title
        .strip_prefix("已開啟 ")
        .or_else(|| title.strip_prefix("已載入 "))
        .unwrap_or(title);
    let stem = Path::new(title)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    if stem.is_empty() {
        "字幕.zh-TW.srt".into()
    } else {
        format!("{stem}.zh-TW.srt")
    }
}

fn is_saved(exported: Option<u64>, revision: u64, has_path: bool) -> bool {
    exported == Some(revision) && has_path
}

pub(super) struct FileLoading {
    label: &'static str,
    started: Instant,
    #[cfg(test)]
    elapsed_reported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileLoadingStatus {
    pub(super) label: &'static str,
    elapsed: u64,
}

impl FileLoading {
    pub(super) fn advance(
        loading: &mut Option<Self>,
        label: &'static str,
        started: Instant,
    ) -> bool {
        if let Some(current) = loading {
            return std::mem::replace(&mut current.label, label) != label;
        }
        *loading = Some(Self {
            label,
            started,
            #[cfg(test)]
            elapsed_reported: false,
        });
        true
    }

    fn status(&self, now: Instant) -> FileLoadingStatus {
        FileLoadingStatus {
            label: self.label,
            elapsed: now.duration_since(self.started).as_secs(),
        }
    }

    #[cfg(test)]
    fn report_elapsed(&mut self, status: FileLoadingStatus) -> bool {
        status.elapsed >= 1 && !std::mem::replace(&mut self.elapsed_reported, true)
    }
}

impl Studio {
    pub(super) fn review_incomplete(&self) -> bool {
        review_incomplete(&self.flow, &self.project)
    }

    pub(super) fn current_journey(&mut self) -> Journey {
        if self.no_file {
            return Journey::Home;
        }
        if self.starting
            || self.cancel.is_some()
            || !self.project.repair_ids.is_empty()
            || self.flow.review_restart_needed
            || self.project.review_session.needs_resume
        {
            return Journey::Working;
        }
        let (pending, _) = self.preview_cache.get(self.revision, &self.project.cues);
        if pending == self.project.cues.len() && !self.flow.stopped && self.flow.error.is_none() {
            return Journey::Ready;
        }
        self.journey_quality();
        let issues = self.issue_cache.as_ref().map_or(0, |(_, ids)| ids.len());
        completed_journey(
            pending,
            if self.project.original_baseline.is_some() {
                0
            } else {
                issues
            },
            self.flow.stopped
                || self.flow.error.is_some()
                || self.job_error
                || self.review_incomplete(),
        )
    }

    pub(super) fn journey_render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scene_width = (window.viewport_size().width / px(1.) - 48.) * 0.34 - 32.;
        let compact_scene = (self.journey == Journey::Ready && self.video_source.is_some())
            || (self.journey == Journey::Home && self.recovery.pending.is_some());
        let scene_height = if compact_scene {
            90.
        } else {
            scene_width * 2. / 3.
        };
        let image_width = if compact_scene { 135. } else { scene_width };
        if matches!(
            self.journey,
            Journey::Review | Journey::Done | Journey::Working
        ) {
            self.journey = self.current_journey();
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            let name = match self.journey {
                Journey::Home => "home",
                Journey::Ready => "ready",
                Journey::Working => "working",
                Journey::Review => "review",
                Journey::Done => "done",
                Journey::Workbench => "workbench",
            };
            eprintln!("SMOKE_JOURNEY {name}");
        }
        let (pending, _) = self.preview_cache.get(self.revision, &self.project.cues);
        let repairing = self.repair_visible();
        if !self.no_file {
            self.journey_quality();
        }
        let issues = self.issue_cache.as_ref().map_or(0, |(_, ids)| ids.len());
        let active = (self.starting || self.cancel.is_some())
            && !self.flow.stopped
            && !self
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let loading = self.file_loading.as_mut().map(|loading| {
            let status = loading.status(Instant::now());
            #[cfg(test)]
            if smoke_endpoint().is_some() && loading.report_elapsed(status) {
                eprintln!("SMOKE_FILE_ELAPSED 1");
            }
            status
        });
        let display = self.studio_display(pending, issues);
        let (step, stage_name) = match self.journey {
            Journey::Home if loading.is_some() => (1, "reading"),
            Journey::Home => (0, "home"),
            Journey::Ready => (1, "ready"),
            Journey::Working => {
                use crate::gui_cat::CatStage;
                if repairing {
                    (3, "translating")
                } else if !active && pending == 0 && self.review_incomplete() {
                    (4, "reviewing")
                } else {
                    let step = working_step(display.stage, pending);
                    let name = match display.stage {
                        CatStage::Glossary => "glossary",
                        CatStage::Reviewing => "reviewing",
                        CatStage::Editing => "editing",
                        CatStage::Verifying => "verifying",
                        _ => "translating",
                    };
                    (step, name)
                }
            }
            Journey::Review => (5, "review"),
            Journey::Done => (6, "done"),
            Journey::Workbench => unreachable!(),
        };
        #[cfg(test)]
        if smoke_endpoint().is_some() && self.last_smoke_stage != Some(stage_name) {
            self.last_smoke_stage = Some(stage_name);
            eprintln!("SMOKE_JOURNEY_STAGE {stage_name}");
        }
        #[cfg(not(test))]
        let _ = stage_name;
        let all_passed = self.journey == Journey::Done && self.final_ready();
        let quick_export = self.can_quick_export(pending);
        let page = match self.journey {
            Journey::Home => self.journey_home(loading, cx),
            Journey::Ready => self.journey_ready(window.viewport_size().width / px(1.) < 1100., cx),
            Journey::Working if repairing => self.repair_summary(pending, cx),
            Journey::Working => self.journey_working(window, cx),
            Journey::Review => self.journey_review(cx),
            Journey::Done => self.journey_done(all_passed, quick_export, cx),
            Journey::Workbench => unreachable!(),
        };
        let saved = is_saved(
            self.flow.exported,
            self.revision,
            self.output_path.is_some(),
        );
        let next = match self.journey {
            Journey::Home => "下一步：選擇影片、音訊或字幕檔",
            Journey::Ready if self.project.asr_track.is_some() => "下一步：校對、匯出或翻譯",
            Journey::Ready if self.project.video_path.is_some() => "下一步：翻譯字幕或改用音軌聽寫",
            Journey::Ready => "下一步：開始翻譯",
            Journey::Review if quick_export => "可以一鍵存 SRT，也可先核對這些句子。",
            Journey::Review => "下一步：確認問題句",
            Journey::Done if saved => "字幕已存檔",
            Journey::Done if quick_export => "可選看集中終審。",
            Journey::Done if all_passed => "下一步：正式匯出 SRT 或 ASS",
            Journey::Done if self.final_resume.is_some() => "下一步：繼續集中終審",
            Journey::Done if self.project.original_baseline.is_some() => "下一步：進入集中終審",
            Journey::Done => "下一步：儲存字幕",
            Journey::Working if (self.flow.error.is_some() || self.job_error) && pending > 0 => {
                "進度已保留，可重試或手動修改未翻句"
            }
            Journey::Working if self.flow.error.is_some() || self.flow.stopped => {
                "進度已保留，下一步：繼續未完成的部分"
            }
            Journey::Working if !active && pending == 0 && self.review_incomplete() => {
                "下一步：重試未完成的審校"
            }
            Journey::Working => display.next,
            Journey::Workbench => "",
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if let Some((id, _)) = this
                    .inline_editor
                    .as_ref()
                    .and_then(|editor| editor.repair_target)
                {
                    if event.keystroke.key == "escape" {
                        this.repair_cancel_edit(id, cx);
                    } else if event.keystroke.key == "enter" && event.keystroke.modifiers.control {
                        this.repair_save_edit(id, cx);
                    }
                    return;
                }
                this.history_shortcut(event, window, cx);
            }))
            .flex()
            .flex_col()
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
            .when(self.draft_prompt, |panel| panel.child(self.draft_panel(cx)))
            .child(
                div()
                    .h(px(64.))
                    .bg(rgb(0xfffdf9))
                    .border_b_1()
                    .border_color(rgb(0xead9c8))
                    .flex_shrink_0()
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(crew_logo())
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("字幕小隊"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .on_mouse_down(gpui::MouseButton::Left, drag_window),
                    )
                    .when(!self.no_file, |row| row.child(self.history_controls(cx)))
                    .when(self.no_file, |row| row.child(self.update_control(cx)))
                    .when(
                        !self.no_file
                            && matches!(
                                self.journey,
                                Journey::Ready | Journey::Review | Journey::Done
                            ),
                        |row| {
                            row.child(
                                div()
                                    .id("journey_series")
                                    .mr_5()
                                    .text_sm()
                                    .text_color(rgb(0x6b584e))
                                    .cursor_pointer()
                                    .child("跨集譯名")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action("series_manage", cx)
                                    })),
                            )
                        },
                    )
                    .child(
                        div()
                            .flex()
                            .gap_5()
                            .items_center()
                            .text_sm()
                            .text_color(rgb(0x6b584e))
                            .when(!self.no_file, |row| {
                                row.child(
                                    div()
                                        .id("journey_change_file")
                                        .cursor_pointer()
                                        .child("換檔")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action("choose", cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("journey_save_progress")
                                        .cursor_pointer()
                                        .child("儲存進度")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action("save", cx)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("first_open")
                                    .cursor_pointer()
                                    .child("開啟進度")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.action("open", cx)),
                                    ),
                            )
                            .when(self.journey == Journey::Home, |row| {
                                row.child(
                                    div()
                                        .id("journey_models")
                                        .cursor_pointer()
                                        .child("AI 模型管理")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_models(cx)),
                                        ),
                                )
                            })
                            .when(!self.no_file && self.journey == Journey::Ready, |row| {
                                row.child(
                                    div()
                                        .id("journey_trial")
                                        .cursor_pointer()
                                        .child("試譯")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_trial(cx)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("journey_workbench")
                                    .cursor_pointer()
                                    .child("翻譯設定")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_settings = true;
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!("SMOKE_JOURNEY_SETTINGS open");
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("journey_content")
                    .flex_1()
                    .min_h_0()
                    .px_6()
                    .pt_4()
                    .pb_4()
                    .flex()
                    .gap_4()
                    .child(
                        div()
                            .id("journey_left")
                            .w(px(scene_width + 32.))
                            .h_full()
                            .flex_shrink_0()
                            .overflow_y_scroll()
                            .rounded_2xl()
                            .border_1()
                            .border_color(rgb(0xead9c8))
                            .bg(rgb(0xfffdf9))
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(image_width))
                                    .h(px(scene_height))
                                    .when(compact_scene, |scene| scene.mx_auto())
                                    .flex_shrink_0()
                                    .rounded_xl()
                                    .overflow_hidden()
                                    .child(crate::gui_cat::cat_scene(
                                        step,
                                        active || loading.is_some(),
                                    )),
                            )
                            .child(div().id("journey_panel").w_full().child(page))
                            .when(repairing || self.journey == Journey::Review, |panel| {
                                panel.when_some(
                                    self.translation_time.label(Instant::now()),
                                    |panel, label| {
                                        panel.child(
                                            div().text_sm().text_color(rgb(0x6b584e)).child(label),
                                        )
                                    },
                                )
                            })
                            .children(self.recovery.warning.as_ref().map(|message| {
                                div()
                                    .text_sm()
                                    .text_color(rgb(0xa65e16))
                                    .child(message.clone())
                            }))
                            .when(loading.is_none() && !repairing, |panel| {
                                panel.child(div().text_sm().text_color(rgb(0x6b584e)).child(next))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when(repairing, |panel| {
                                panel.child(self.repair_list(pending, issues, cx))
                            })
                            .when(!repairing, |panel| {
                                panel.child(
                                    self.crew_sidebar(step, pending, issues, loading, display, cx),
                                )
                            }),
                    ),
            )
    }

    fn journey_home(&self, loading: Option<FileLoadingStatus>, cx: &mut Context<Self>) -> Div {
        let available = self.flow.dialog.is_none();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child("●  歡迎來到字幕小隊"),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("今天想處理哪個檔案？"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6b584e))
                    .child("影片和音訊都能聽寫，再校對或翻譯。"),
            )
            .children(self.recovery_card(cx))
            .child(self.version_choices(cx))
            .when_some(loading, |panel, FileLoadingStatus { label, elapsed }| {
                panel.child(
                    div()
                        .id("journey_file_loading")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .rounded_xl()
                        .bg(rgb(0xad452a))
                        .text_color(rgb(0xffffff))
                        .px_3()
                        .py_3()
                        .child(
                            div()
                                .size(px(8.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(0xffe7cd))
                                .with_animation(
                                    "journey-file-loading",
                                    Animation::new(Duration::from_millis(1200)).repeat(),
                                    |dot, t| {
                                        dot.opacity(0.35 + 0.65 * (t * std::f32::consts::PI).sin())
                                    },
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().font_weight(FontWeight::BOLD).child(label))
                                .child(div().text_xs().child(format!("已耗時 {elapsed} 秒"))),
                        )
                        .when_some(self.video_cancel.clone(), |bar, cancel| {
                            if cancel.load(Ordering::Relaxed) {
                                return bar.child(div().text_sm().child("取消中…"));
                            }
                            bar.child(
                                div()
                                    .id("cancel-video-import")
                                    .cursor_pointer()
                                    .rounded_lg()
                                    .bg(rgb(0xfff5eb))
                                    .text_color(rgb(0x96391f))
                                    .px_3()
                                    .py_2()
                                    .child("取消")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cancel.store(true, Ordering::Relaxed);
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .when(loading.is_none(), |panel| {
                panel
                    .child(
                        div()
                            .id("journey_drop")
                            .w_full()
                            .when(available, |drop| {
                                drop.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                                    if let Some(path) = paths.paths().first() {
                                        this.action_path(
                                            "choose",
                                            Some(path.to_string_lossy().into_owned()),
                                            cx,
                                        );
                                    }
                                }))
                            })
                            .child(
                                div()
                                    .id("first_import")
                                    .w_full()
                                    .rounded_xl()
                                    .bg(rgb(0xad452a))
                                    .text_color(rgb(0xffffff))
                                    .text_center()
                                    .font_weight(FontWeight::BOLD)
                                    .py_3()
                                    .child("選擇影片、音訊或字幕檔  →")
                                    .when(available, |button| {
                                        super::gui_pages::preview_smoke_control(
                                            button.cursor_pointer().on_click(cx.listener(
                                                |this, _, _, cx| this.action("choose", cx),
                                            )),
                                            "open",
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x6b584e))
                            .child("也可以把檔案拖放到這裡。"),
                    )
            })
            .child(
                div()
                    .id("recovery_cleanup")
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child("清理過期暫存")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let count = this.recovery.clean_expired() + asr::clean_expired_audio();
                        this.status =
                            format!("已清理 {count} 份過期暫存。救援副本、模型及個人檔案仍保留。");
                        cx.notify();
                    })),
            )
            .when(loading.is_none() && self.status != "準備好了", |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xa65e16))
                        .child(self.status.clone()),
                )
            })
    }

    pub(super) fn quick_export_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .cursor_pointer()
            .flex_shrink_0()
            .rounded_md()
            .bg(rgb(0xad452a))
            .text_color(rgb(0xffffff))
            .font_weight(FontWeight::BOLD)
            .px_2()
            .py_1()
            .child("一鍵存 SRT")
            .on_click(cx.listener(|this, _, _, cx| this.quick_export(cx)))
    }

    fn journey_done(
        &mut self,
        all_passed: bool,
        quick_export: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let resume = self
            .final_resume
            .as_ref()
            .filter(|r| r.revision == self.revision);
        let stale = self.preview_cache.stale_suggestions(
            self.revision,
            &self.project,
            &self.suggestions,
            &self.suggestion_prompts,
            &self.review_model,
        );
        let unreviewed = self
            .project
            .review_session
            .units
            .iter()
            .any(|unit| unit.needs_retry() && !unit.pending.is_empty());
        let saved = is_saved(
            self.flow.exported,
            self.revision,
            self.output_path.is_some(),
        );
        let export_error = self.status.starts_with("未匯出")
            || self.status.starts_with("操作失敗")
            || self.status.starts_with("已取消");

        let label = self
            .output_path
            .as_ref()
            .and_then(|path| Path::new(path).file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| suggested_filename(&self.file_title));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().text_color(rgb(0xad452a)).child(
                if let Some((6, label)) = self.flow.dialog {
                    label.into()
                } else if export_error {
                    self.status.clone()
                } else {
                    self.translation_time
                        .label(Instant::now())
                        .unwrap_or_else(|| "●  翻譯完成".into())
                },
            ))
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child(if saved {
                        "字幕已存檔！"
                    } else if all_passed {
                        "疑點都確認好了"
                    } else if quick_export {
                        "翻譯已完成"
                    } else if resume.is_some() {
                        "繼續核對譯文"
                    } else if self.project.original_baseline.is_some() {
                        "翻譯完成，準備終審"
                    } else if stale {
                        "翻譯已完成"
                    } else {
                        "太好了，全部確認好了！"
                    }),
            )
            .child(div().text_sm().text_color(rgb(0x6b584e)).child(if saved {
                format!("已儲存字幕{}，可開啟資料夾查看。", self.unconfirmed_note())
            } else if quick_export {
                format!(
                    "字幕可直接存到{}，未確認的句子會保留目前譯文。",
                    self.quick_export_location()
                )
            } else if all_passed {
                "可直接匯出 SRT 或 ASS。評讀與看片可自行選擇。".into()
            } else if resume.is_some() {
                "選過的句子都有保留。沒確認的照綠色譯文，也可以直接匯出。".into()
            } else if self.project.original_baseline.is_some() && unreviewed {
                "有幾句模型審不出來，已保留譯文並請你看看。其他沒有疑點的句子不用按。".into()
            } else if self.project.original_baseline.is_some() {
                "只列出有疑點的句子請你選，其他不用按。看完或不想看都能匯出。".into()
            } else if stale {
                "部分建議已過期，原譯保留；可重新審校。".into()
            } else {
                "字幕已準備好，可以另存新檔。".into()
            }))
            .child(
                div()
                    .rounded_xl()
                    .bg(rgb(0xfff4e8))
                    .p_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::BOLD).child(label))
                            .child(div().text_sm().text_color(rgb(0x6b584e)).child(
                                if all_passed {
                                    format!("共 {} 句　沒有未確認的句子", self.project.cues.len())
                                } else if let Some(r) = resume {
                                    format!(
                                        "共 {} 句　未確認 {} 句",
                                        self.project.cues.len(),
                                        r.pending
                                    )
                                } else {
                                    format!("{} 句已翻譯", self.project.cues.len())
                                },
                            )),
                    )
                    .when(quick_export, |card| {
                        card.child(self.quick_export_button("journey_quick_export", cx))
                    }),
            )
            .child(
                div()
                    .id("journey_save")
                    .cursor_pointer()
                    .rounded_xl()
                    .bg(rgb(if quick_export { 0xffeee3 } else { 0xad452a }))
                    .text_color(rgb(if quick_export { 0xad452a } else { 0xffffff }))
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .py_3()
                    .child(if all_passed {
                        "正式匯出 SRT"
                    } else if self.final_resume.is_some() {
                        "繼續集中終審"
                    } else if self.project.original_baseline.is_some() {
                        "進入集中終審"
                    } else {
                        "儲存繁中字幕  ↓"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.action(
                            if all_passed {
                                "export_passed"
                            } else {
                                "export"
                            },
                            cx,
                        );
                    })),
            )
            .child(self.ass_button("journey_ass", cx))
            .when(all_passed, |panel| {
                panel.child(
                    div()
                        .id("journey_formal_export")
                        .cursor_pointer()
                        .rounded_xl()
                        .bg(rgb(0xffeee3))
                        .text_color(rgb(0xad452a))
                        .text_center()
                        .py_2()
                        .child("查看終審紀錄")
                        .on_click(cx.listener(|this, _, _, cx| this.action("export", cx))),
                )
            })
            .when(saved, |panel| {
                panel.child(
                    div()
                        .id("journey_open_folder")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(rgb(0xad452a))
                        .child("開啟資料夾")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(parent) = this
                                .output_path
                                .as_ref()
                                .and_then(|p| Path::new(p).parent())
                            {
                                let folder = if parent.as_os_str().is_empty() {
                                    Path::new(".")
                                } else {
                                    parent
                                };
                                cx.open_with_system(folder);
                            }
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .gap_4()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child(
                        div()
                            .id("journey_back_review")
                            .cursor_pointer()
                            .child("前往工作台")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journey = Journey::Workbench;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("journey_another")
                            .cursor_pointer()
                            .child("翻譯另一個檔案")
                            .on_click(cx.listener(|this, _, _, cx| this.action("choose", cx))),
                    ),
            )
            .when(!export_error, |panel| {
                panel.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x6b584e))
                        .child(self.status.clone()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_status_consistency() {
        let mut loading = None;
        let started = Instant::now();
        let next = started + Duration::from_secs(1);
        assert!(FileLoading::advance(
            &mut loading,
            "尋找影片字幕軌",
            started
        ));
        assert!(!FileLoading::advance(&mut loading, "尋找影片字幕軌", next));
        let reading = loading.as_mut().unwrap();
        let before_one_second = reading.status(next - Duration::from_millis(1));
        assert_eq!(before_one_second.label, "尋找影片字幕軌");
        assert_eq!(before_one_second.elapsed, 0);
        assert!(!reading.report_elapsed(before_one_second));
        let one_second = reading.status(next);
        assert_eq!(one_second.elapsed, 1);
        assert!(reading.report_elapsed(one_second));
        assert!(!reading.report_elapsed(one_second));

        assert!(FileLoading::advance(&mut loading, "取出影片字幕", next));
        let reading = loading.as_mut().unwrap();
        let after_stage_change = reading.status(next);
        assert_eq!(after_stage_change.label, "取出影片字幕");
        assert_eq!(after_stage_change.elapsed, 1);
        assert!(!reading.report_elapsed(after_stage_change));
    }

    #[test]
    fn work_steps_follow_actual_stage_and_keep_untranslated_work_open() {
        use crate::gui_cat::CatStage;
        assert_eq!(working_step(CatStage::Glossary, 4), 2);
        assert_eq!(working_step(CatStage::Translating, 4), 3);
        assert_eq!(working_step(CatStage::Reviewing, 1), 4);
        assert_eq!(working_step(CatStage::Reviewing, 0), 4);
        assert_eq!(working_step(CatStage::Editing, 0), 5);
        assert_eq!(working_step(CatStage::Verifying, 0), 5);
    }

    #[test]
    fn route_requires_complete_success() {
        assert!(completed_journey(1, 0, false) == Journey::Working);
        assert!(completed_journey(0, 0, true) == Journey::Working);
        assert!(completed_journey(0, 1, false) == Journey::Review);
        assert!(completed_journey(0, 0, false) == Journey::Done);
        assert!(is_saved(Some(2), 2, true));
        assert!(!is_saved(Some(2), 3, true));
        assert!(!is_saved(Some(2), 2, false));
        assert_eq!(
            suggested_filename("已開啟 /tmp/example.srt"),
            "example.zh-TW.srt"
        );
        assert_eq!(suggested_filename(""), "字幕.zh-TW.srt");
    }

    #[test]
    fn saved_review_failure_requires_retry_until_replaced_by_success() {
        let mut flow = crate::gui_flow::Flow::default();
        let mut project = Project::default();
        project.cues.push(subtitle_crew::model::Cue {
            id: 1,
            ..Default::default()
        });
        assert!(!review_incomplete(&flow, &project));
        flow.failed = 1;
        assert!(review_incomplete(&flow, &project));
        flow.failed = 0;
        project
            .review_session
            .record(subtitle_crew::qa::session::UnitResult {
                ids: vec![1],
                prompt: "old".into(),
                model: "test".into(),
                succeeded: false,
                suggestions: vec![],
                audit: vec![],
                pending: vec![],
            });
        let mut project: Project =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert!(review_incomplete(&flow, &project));
        assert_eq!(failed_review_groups(&project), 1);
        project.cues[0].locked = true;
        assert!(!review_incomplete(&flow, &project));
        project.cues[0].locked = false;
        assert!(review_incomplete(&flow, &project));
        project.settings.advanced.select_review(11);
        project.review_session.needs_resume = true;
        assert!(review_incomplete(&flow, &project));
        project.review_session.needs_resume = false;
        assert!(!review_incomplete(&flow, &project));
        assert_eq!(project.review_session.units.len(), 1);
        project.settings.advanced.select_review(10);
        project
            .review_session
            .record(subtitle_crew::qa::session::UnitResult {
                ids: vec![1],
                prompt: "new".into(),
                model: "test".into(),
                succeeded: true,
                suggestions: vec![],
                audit: vec![],
                pending: vec![],
            });
        assert!(!review_incomplete(&flow, &project));
        project.review_session.needs_resume = true;
        assert!(review_incomplete(&flow, &project));
    }
}
