use super::*;
use gpui::{ExternalPaths, FontWeight};

pub(super) fn crew_logo() -> Div {
    div()
        .relative()
        .w(px(38.))
        .h(px(38.))
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(26.))
                .w(px(9.))
                .h(px(10.))
                .rounded_sm()
                .bg(rgb(0xad452a)),
        )
        .child(
            div()
                .absolute()
                .top(px(2.))
                .w(px(38.))
                .h(px(30.))
                .rounded_xl()
                .bg(rgb(0xad452a))
                .child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top(px(9.))
                        .size(px(5.))
                        .rounded_full()
                        .bg(rgb(0xffffff)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(23.))
                        .top(px(9.))
                        .size(px(5.))
                        .rounded_full()
                        .bg(rgb(0xffffff)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top(px(20.))
                        .w(px(18.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(0xffffff)),
                ),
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
        CatStage::Reviewing if pending == 0 => 4,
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

impl Studio {
    pub(super) fn current_journey(&mut self) -> Journey {
        if self.no_file {
            return Journey::Home;
        }
        if self.starting
            || self.cancel.is_some()
            || self.flow.review_restart_needed
            || self.project.review_session.needs_resume
            || !self.project.glossary.pending.is_empty()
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
            issues,
            self.flow.stopped || self.flow.error.is_some() || self.job_error,
        )
    }

    pub(super) fn journey_render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scene_width = (window.viewport_size().width / px(1.) - 48.) * 0.34 - 32.;
        let scene_height = scene_width * 2. / 3.;
        if self.journey == Journey::Review && self.current_journey() == Journey::Done {
            self.journey = Journey::Done;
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
        let issues = self.issue_cache.as_ref().map_or(0, |(_, ids)| ids.len());
        let active = (self.starting || self.cancel.is_some())
            && !self.flow.stopped
            && !self
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let display = self.studio_display(pending, issues);
        let (step, stage_name) = match self.journey {
            Journey::Home => (0, "home"),
            Journey::Ready => (1, "ready"),
            Journey::Working => {
                use crate::gui_cat::CatStage;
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
        let page = match self.journey {
            Journey::Home => self.journey_home(cx),
            Journey::Ready => self.journey_ready(cx),
            Journey::Working => self.journey_working(cx),
            Journey::Review => self.journey_review(cx),
            Journey::Done => self.journey_done(cx),
            Journey::Workbench => unreachable!(),
        };
        let saved = is_saved(
            self.flow.exported,
            self.revision,
            self.output_path.is_some(),
        );
        let next = match self.journey {
            Journey::Home => "下一步：確認字幕",
            Journey::Ready => "下一步：開始翻譯",
            Journey::Review => "下一步：確認問題句",
            Journey::Done if saved => "字幕已存檔",
            Journey::Done => "下一步：儲存字幕",
            Journey::Working if !self.project.glossary.pending.is_empty() && !active => {
                "下一步：核對名詞"
            }
            Journey::Working if self.flow.error.is_some() || self.flow.stopped => {
                "下一步：接續工作"
            }
            Journey::Working => display.next,
            Journey::Workbench => "",
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family("Noto Sans CJK TC")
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
                            .flex()
                            .gap_5()
                            .items_center()
                            .text_sm()
                            .text_color(rgb(0x806d62))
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
                                    .w(px(scene_width))
                                    .h(px(scene_height))
                                    .flex_shrink_0()
                                    .rounded_xl()
                                    .overflow_hidden()
                                    .child(crate::gui_cat::cat_scene(step, active)),
                            )
                            .child(div().id("journey_panel").w_full().child(page))
                            .child(div().text_sm().text_color(rgb(0x806d62)).child(next)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.crew_sidebar(step, pending, issues, cx)),
                    ),
            )
    }

    fn journey_home(&self, cx: &mut Context<Self>) -> Div {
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
                    .child("今天想翻哪部片？"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x806d62))
                    .child("選好檔案，剩下的就交給我們。"),
            )
            .child(self.version_choices(cx))
            .child(
                div()
                    .id("journey_drop")
                    .w_full()
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        if let Some(path) = paths.paths().first() {
                            this.action_path(
                                "choose",
                                Some(path.to_string_lossy().into_owned()),
                                cx,
                            );
                        }
                    }))
                    .child(
                        div()
                            .id("first_import")
                            .cursor_pointer()
                            .w_full()
                            .rounded_xl()
                            .bg(rgb(0xad452a))
                            .text_color(rgb(0xffffff))
                            .text_center()
                            .font_weight(FontWeight::BOLD)
                            .py_3()
                            .child("選擇影片或字幕檔  →")
                            .on_click(cx.listener(|this, _, _, cx| this.action("choose", cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x806d62))
                    .child("也可以將檔案拖放到這裡。"),
            )
            .when(self.status != "準備好了", |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xa65e16))
                        .child(self.status.clone()),
                )
            })
    }

    fn journey_done(&mut self, cx: &mut Context<Self>) -> Div {
        let stale = self.preview_cache.stale_suggestions(
            self.revision,
            &self.project,
            &self.suggestions,
            &self.suggestion_prompts,
            &self.review_model,
        );
        let saved = is_saved(
            self.flow.exported,
            self.revision,
            self.output_path.is_some(),
        );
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
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child("●  翻譯完成"),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child(if saved {
                        "字幕已存檔！"
                    } else if stale {
                        "翻譯已完成"
                    } else {
                        "太好了，全部確認好了！"
                    }),
            )
            .child(div().text_sm().text_color(rgb(0x806d62)).child(if stale {
                "部分建議已過期，原譯保留；可重新審校。"
            } else {
                "字幕已準備好，可以另存新檔。"
            }))
            .child(
                div()
                    .rounded_xl()
                    .bg(rgb(0xfff4e8))
                    .p_3()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::BOLD).child(label))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x806d62))
                            .child(format!("{} 句已翻譯", self.project.cues.len())),
                    ),
            )
            .child(
                div()
                    .id("journey_save")
                    .cursor_pointer()
                    .rounded_xl()
                    .bg(rgb(0xad452a))
                    .text_color(rgb(0xffffff))
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .py_3()
                    .child("儲存繁中字幕  ↓")
                    .on_click(cx.listener(|this, _, _, cx| this.action("export", cx))),
            )
            .when(saved, |panel| {
                panel.child(
                    div()
                        .id("journey_open_folder")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(rgb(0xad452a))
                        .child("開啟資料夾")
                        .on_click(cx.listener(|this, _, _, _| {
                            if let Some(parent) = this
                                .output_path
                                .as_ref()
                                .and_then(|p| Path::new(p).parent())
                            {
                                let _ = Command::new("xdg-open").arg(parent).spawn();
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
                            .child("開啟專業編輯")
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
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x806d62))
                    .child(self.status.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_steps_follow_actual_stage_and_keep_untranslated_work_open() {
        use crate::gui_cat::CatStage;
        assert_eq!(working_step(CatStage::Glossary, 4), 2);
        assert_eq!(working_step(CatStage::Translating, 4), 3);
        assert_eq!(working_step(CatStage::Reviewing, 1), 3);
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
}
