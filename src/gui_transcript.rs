use super::*;
use crate::gui_input::TextInput;
use crate::review_playback::{self, Playback};
use gpui::{ElementId, Entity, FontWeight, SharedString, Subscription};
use subtitle_crew::model::{Transcript, TranscriptLine};

const PAPER: u32 = 0xfffdf9;
const BORDER: u32 = 0xe4d2c2;
const ACCENT: u32 = 0xad452a;
const MUTED: u32 = 0x6b584e;
const PAGE_SIZE: usize = 5;

#[derive(Default)]
pub(super) struct Panel {
    index: Option<usize>,
    all: bool,
    input: Option<(Entity<TextInput>, Subscription)>,
    playback: Option<Playback>,
    playback_status: String,
    confirm_held: bool,
}

fn pending_after(lines: &[TranscriptLine], index: Option<usize>) -> Option<usize> {
    let start = index.map_or(0, |at| at + 1).min(lines.len());
    (start..lines.len())
        .chain(0..start)
        .find(|&at| Some(at) != index && lines[at].pending())
}

fn timestamp(ms: u64) -> String {
    let seconds = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1000
    )
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_sm().text_color(rgb(MUTED)).child(text.into())
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap_4()
        .p_5()
        .rounded_xl()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PAPER))
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    cx: &mut Context<Studio>,
    run: impl Fn(&mut Studio, &mut Window, &mut Context<Studio>) + Clone + 'static,
) -> Stateful<Div> {
    let key_run = run.clone();
    let accessible_run = run.clone();
    let studio = cx.entity().downgrade();
    div()
        .id(id)
        .tab_index(0)
        .role(gpui::Role::Button)
        .cursor_pointer()
        .px_3()
        .py_2()
        .rounded_md()
        .text_sm()
        .flex_shrink_0()
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { BORDER }))
        .bg(rgb(if primary { ACCENT } else { PAPER }))
        .text_color(rgb(if primary { 0xffffff } else { 0x713820 }))
        .hover(move |style| style.bg(rgb(if primary { 0x94351e } else { 0xffecdc })))
        .focus_visible(move |style| style.bg(rgb(if primary { 0x94351e } else { 0xffecdc })))
        .child(label.into())
        .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                key_run(this, window, cx);
                cx.stop_propagation();
            }
        }))
        .on_a11y_action(gpui::AccessibleAction::Click, move |_, window, cx| {
            let _ = studio.update(cx, |this, cx| accessible_run(this, window, cx));
        })
}

impl Studio {
    pub(super) fn show_transcript(&mut self, cx: &mut Context<Self>) {
        if self.transcript.is_none() && self.project.transcript.is_some() {
            self.transcript = Some(Panel::default());
            self.refresh_transcript(cx);
        }
    }

    pub(super) fn refresh_transcript(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.transcript {
            panel.all = false;
            let first = self
                .project
                .transcript
                .as_ref()
                .and_then(|transcript| pending_after(&transcript.lines, None));
            self.select_transcript_line(first, cx);
        }
    }

    fn select_transcript_line(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.transcript else {
            return;
        };
        panel.index = index;
        panel.playback = None;
        panel.playback_status.clear();
        panel.input = index
            .and_then(|at| self.project.transcript.as_ref()?.lines.get(at))
            .map(|line| {
                let text = line.text.clone();
                let input = cx.new(|cx| TextInput::new(text, true, cx).with_height(px(102.)));
                let observer = cx.observe(&input, |_, _, cx| cx.notify());
                (input, observer)
            });
        cx.notify();
    }

    pub(super) fn transcript_dirty(&self, cx: &App) -> bool {
        self.transcript
            .as_ref()
            .and_then(|panel| {
                let line = self.project.transcript.as_ref()?.lines.get(panel.index?)?;
                let input = panel.input.as_ref()?.0.read(cx);
                Some(input.composing() || input.value() != line.text)
            })
            .unwrap_or(false)
    }

    fn guard_transcript_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.transcript_dirty(cx) {
            self.status = "請先確認這句，或按「取消修改」再繼續。".into();
            cx.notify();
            return false;
        }
        true
    }

    fn switch_transcript_view(&mut self, cx: &mut Context<Self>) {
        if !self.guard_transcript_edit(cx) {
            return;
        }
        let (Some(panel), Some(transcript)) = (&mut self.transcript, &self.project.transcript)
        else {
            return;
        };
        panel.all = !panel.all;
        let first = pending_after(&transcript.lines, None);
        let index = if panel.all {
            panel
                .index
                .or(first)
                .or_else(|| (!transcript.lines.is_empty()).then_some(0))
        } else {
            panel
                .index
                .filter(|&at| transcript.lines[at].pending())
                .or(first)
        };
        self.select_transcript_line(index, cx);
    }

    fn submit_transcript_line(&mut self, cx: &mut Context<Self>) {
        if self.transcript_check.is_some() {
            return;
        }
        let Some(panel) = &self.transcript else {
            return;
        };
        let (Some(index), Some((input, _))) = (panel.index, &panel.input) else {
            return;
        };
        let input = input.read(cx);
        if input.composing() {
            self.status = "請先完成輸入法選字，再確認這句。".into();
            cx.notify();
            return;
        }
        let text = input.value();
        let all = panel.all;
        if self.confirm_transcript(index, text, cx) {
            let next = if all {
                Some(index)
            } else {
                self.project
                    .transcript
                    .as_ref()
                    .and_then(|transcript| pending_after(&transcript.lines, Some(index)))
            };
            self.select_transcript_line(next, cx);
        }
    }

    fn transcript_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "enter"
            || !event.keystroke.modifiers.control
            || self.transcript_check.is_some()
        {
            return;
        }
        let Some(panel) = &mut self.transcript else {
            return;
        };
        let Some((input, _)) = &panel.input else {
            return;
        };
        let input = input.read(cx);
        if !input.focus_handle(cx).is_focused(window) || input.composing() {
            return;
        }
        cx.stop_propagation();
        // X11 連發可能未設定 is_held。等 Enter 放開才接受下一次確認。
        if std::mem::replace(&mut panel.confirm_held, true) || event.is_held {
            return;
        }
        self.submit_transcript_line(cx);
        let focus = self
            .transcript
            .as_ref()
            .and_then(|panel| panel.input.as_ref())
            .map_or_else(
                || self.focus.clone(),
                |(input, _)| input.read(cx).focus_handle(cx),
            );
        window.focus(&focus, cx);
    }

    fn leave_transcript(&mut self, cx: &mut Context<Self>) {
        if self.transcript_check.is_some() {
            self.status = "請等語意檢查結束，或先停止檢查。".into();
        } else if self.guard_transcript_edit(cx) {
            self.transcript = None;
        }
        cx.notify();
    }

    fn play_transcript(&mut self, context: bool, cx: &mut Context<Self>) {
        let (Some((path, _, _)), Some(panel)) = (&self.video_source, &mut self.transcript) else {
            return;
        };
        let Some(cue) = panel.index.and_then(|index| self.project.cues.get(index)) else {
            return;
        };
        let (start, duration) = if context {
            review_playback::cue_window(cue.start_ms, cue.end_ms)
        } else {
            (cue.start_ms, cue.end_ms.saturating_sub(cue.start_ms))
        };
        let path = path.clone();
        let stream = self.project.asr_audio_stream;
        let track = self.project.asr_track.clone();
        let playback = Playback::default();
        let job = playback.job();
        let player = job.clone();
        panel.playback = Some(playback);
        panel.playback_status = "正在播放原音".into();
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let command = video::review_playback_command(
                Path::new(&path),
                stream,
                track.as_deref(),
                start,
                duration,
                None,
            )?;
            player.play(command)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = &mut this.transcript else {
                    return;
                };
                if panel.playback.as_ref().is_some_and(|p| p.matches(&job)) {
                    panel.playback = None;
                    panel.playback_status = match result {
                        Ok(true) => "播放結束".into(),
                        Ok(false) => "已停止播放".into(),
                        Err(error) => format!("無法播放：{error}"),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn transcript_list(&self, transcript: &Transcript, at: usize, cx: &mut Context<Self>) -> Div {
        let start = at / PAGE_SIZE * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(transcript.lines.len());
        let page_buttons = row().children(
            [
                start
                    .checked_sub(PAGE_SIZE)
                    .map(|i| ("transcript_prev", "上一頁", i)),
                (end < transcript.lines.len()).then_some(("transcript_next", "下一頁", end)),
            ]
            .into_iter()
            .flatten()
            .map(|(id, title, index)| {
                button(id, title, false, cx, move |this, _, cx| {
                    if this.guard_transcript_edit(cx) {
                        this.select_transcript_line(Some(index), cx);
                    }
                })
            }),
        );
        card()
            .w(px(240.))
            .flex_shrink_0()
            .p_3()
            .gap_1()
            .child(muted(format!("第 {}–{} 句", start + 1, end)))
            .children((start..end).map(|index| {
                let line = &transcript.lines[index];
                let title = if line.pending() {
                    format!("第 {} 句 · 待確認", index + 1)
                } else {
                    format!("第 {} 句", index + 1)
                };
                button(
                    ("transcript_line", index),
                    title,
                    index == at,
                    cx,
                    move |this, _, cx| {
                        if index != at && this.guard_transcript_edit(cx) {
                            this.select_transcript_line(Some(index), cx);
                        }
                    },
                )
                .w_full()
                .py_1()
                .child(div().truncate().child(line.text.clone()))
            }))
            .child(page_buttons)
    }

    fn transcript_card(
        &self,
        panel: &Panel,
        transcript: &Transcript,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(index) = panel.index else {
            return card()
                .flex_1()
                .child("目前沒有需要複聽的句子。語意檢查完成後就會更新結果。");
        };
        let (Some(cue), Some(line)) = (self.project.cues.get(index), transcript.lines.get(index))
        else {
            return card().child("找不到這句的時間碼或逐字稿。");
        };
        let checking = self.transcript_check.is_some();
        let dirty = self.transcript_dirty(cx);
        let heading = row()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("第 {} 句", index + 1)),
            )
            .child(muted(format!(
                "{} – {}",
                timestamp(cue.start_ms),
                timestamp(cue.end_ms)
            )))
            .child(
                div()
                    .px_2()
                    .rounded_md()
                    .text_sm()
                    .text_color(rgb(0x843c1b))
                    .when(line.pending(), |label| label.bg(rgb(0xffe9cc)))
                    .child(line.reason()),
            )
            .when(dirty, |heading| {
                heading
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ACCENT))
                            .child("這句有修改，確認後才會保存（Ctrl+Enter）"),
                    )
                    .child(
                        button(
                            "transcript_discard",
                            "取消修改",
                            false,
                            cx,
                            move |this, _, cx| {
                                this.select_transcript_line(Some(index), cx);
                                this.status = "已取消這句未確認的修改。".into();
                            },
                        )
                        .py_0(),
                    )
            });
        let mut controls = row();
        if self.video_source.is_some() {
            let playing = panel.playback.is_some();
            let (id, label) = if playing {
                ("transcript_stop", "停止播放")
            } else {
                ("transcript_play", "播放這句")
            };
            controls = controls
                .child(
                    button(id, label, false, cx, move |this, _, cx| {
                        if playing {
                            if let Some(panel) = &mut this.transcript {
                                panel.playback = None;
                                panel.playback_status = "已停止播放".into();
                                cx.notify();
                            }
                        } else {
                            this.play_transcript(false, cx);
                        }
                    })
                    .w(px(88.))
                    .text_center(),
                )
                .child(button(
                    "transcript_play_context",
                    "前後各多聽 3 秒",
                    false,
                    cx,
                    |this, _, cx| this.play_transcript(true, cx),
                ));
        } else {
            controls = controls.child(muted("找不到來源檔，無法回放"));
        }

        if !checking {
            controls = controls.child(div().flex_1());
            if panel.all && line.text != line.raw_text(cue) {
                controls = controls.child(button(
                    "transcript_restore",
                    "恢復原文",
                    false,
                    cx,
                    move |this, window, cx| {
                        let Some((input, _)) = this
                            .transcript
                            .as_ref()
                            .and_then(|panel| panel.input.as_ref())
                        else {
                            return;
                        };
                        let cue = this.project.cues.get(index);
                        let line = this
                            .project
                            .transcript
                            .as_ref()
                            .and_then(|t| t.lines.get(index));
                        if let (Some(cue), Some(line)) = (cue, line) {
                            input.update(cx, |input, cx| {
                                input.set_value(line.raw_text(cue), window, cx)
                            });
                        }
                    },
                ));
            }
            let next = (!panel.all)
                .then(|| pending_after(&transcript.lines, Some(index)))
                .flatten();
            if let Some(next) = next {
                controls = controls.child(button(
                    "transcript_later",
                    "稍後確認",
                    false,
                    cx,
                    move |this, _, cx| {
                        if this.guard_transcript_edit(cx) {
                            this.select_transcript_line(Some(next), cx);
                        }
                    },
                ));
            }
            let label = if next.is_some() {
                "確認並看下一句"
            } else {
                "確認這句"
            };
            controls = controls.child(button(
                "transcript_confirm",
                label,
                true,
                cx,
                |this, _, cx| {
                    this.submit_transcript_line(cx);
                },
            ));
        }

        let mut view = card().flex_1().child(heading);
        if checking {
            view = view.child(
                div()
                    .id("transcript_read_only")
                    .max_h(px(106.))
                    .overflow_y_scroll()
                    .child(line.text.clone()),
            );
        } else if let Some((input, _)) = &panel.input {
            view = view.child(
                div()
                    .border_1()
                    .border_color(if dirty {
                        rgb(ACCENT).into()
                    } else {
                        gpui::transparent_black()
                    })
                    .rounded_md()
                    .p(px(1.))
                    .child(input.clone()),
            );
        }
        view.child(controls)
            .when(!panel.playback_status.is_empty(), |view| {
                view.child(muted(panel.playback_status.clone()))
            })
    }

    pub(super) fn transcript_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (Some(panel), Some(transcript)) = (&self.transcript, &self.project.transcript) else {
            return div();
        };
        let pending = transcript
            .lines
            .iter()
            .filter(|line| line.pending())
            .count();
        let count = transcript.lines.len();
        let checking = self.transcript_check.is_some();
        let complete = !checking && transcript.complete();
        let show_completion = complete && !panel.all;
        let used_for_translation = transcript.used_for_translation();
        let step = if used_for_translation {
            "已用校對稿銜接翻譯"
        } else if complete {
            "已完成校對 → 匯出或翻譯"
        } else {
            "已完成聽寫 → 校對逐字稿"
        };
        let title = self
            .project
            .video_path
            .as_deref()
            .map(Path::new)
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.file_title.clone());
        let header = div()
            .h(px(60.))
            .flex_shrink_0()
            .bg(rgb(PAPER))
            .border_b_1()
            .border_color(rgb(BORDER))
            .flex()
            .items_center()
            .px_6()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .gap_2()
                    .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window)
                    .child(gui_journey::crew_logo())
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child("字幕小隊 · 逐字稿"),
                    )
                    .child(muted(step)),
            )
            .child(button(
                "transcript_back",
                "返回",
                false,
                cx,
                |this, _, cx| this.leave_transcript(cx),
            ));

        let (summary, toggle) = if panel.all {
            (format!("全部 {count} 句"), "返回待確認".into())
        } else {
            (
                format!("待確認 {pending} 句 · 共 {count} 句"),
                format!("查看全部 {count} 句"),
            )
        };
        let mut content = div()
            .w_full()
            .max_w(px(1040.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                row()
                    .child(gui_cat::station_character(
                        3,
                        px(37.),
                        gui_cat::Motion::Still,
                    ))
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child(title)),
            )
            .child(
                row()
                    .child(div().font_weight(FontWeight::BOLD).child(summary))
                    .when(!panel.all && pending > 0, |row| {
                        row.child(muted("複聽原音，有需要就改字，再確認這句。"))
                    })
                    .child(div().flex_1())
                    .child(button(
                        "transcript_toggle_all",
                        toggle,
                        false,
                        cx,
                        |this, _, cx| this.switch_transcript_view(cx),
                    )),
            );
        if checking || transcript.needs_check() {
            let (state, label) = if checking {
                ("正在檢查語意，完成後可繼續改字。", "停止檢查")
            } else {
                ("語意檢查尚未完成。", "重試語意檢查")
            };
            content = content.child(row().child(muted(state)).child(button(
                "transcript_check",
                label,
                false,
                cx,
                move |this, _, cx| {
                    if checking {
                        this.cancel_transcript_check(cx);
                    } else if this.guard_transcript_edit(cx) {
                        this.start_transcript_check(cx);
                    }
                },
            )));
        }

        let file_button = |action, label, cx: &mut Context<Self>| {
            button(
                action,
                label,
                complete && action == "transcript_srt",
                cx,
                move |this, _, cx| {
                    if this.guard_transcript_edit(cx) {
                        this.action(action, cx);
                    }
                },
            )
        };
        let export_labels = if complete {
            ["匯出 TXT", "匯出 SRT"]
        } else {
            ["另存 TXT 草稿", "另存 SRT 草稿"]
        };
        let exports = row()
            .child(file_button("transcript_txt", export_labels[0], cx))
            .child(file_button("transcript_srt", export_labels[1], cx));
        let mut files = row()
            .justify_end()
            .child(file_button("save", "儲存進度", cx));
        if show_completion {
            let next = if super::transcript_work::can_translate_transcript(&self.project) {
                row()
                    .child(button(
                        "transcript_translate",
                        "用校對稿翻譯",
                        false,
                        cx,
                        |this, _, cx| {
                            this.translate_transcript(cx);
                        },
                    ))
                    .child(muted("免重新聽寫，翻譯直接使用校對後的文字。"))
            } else {
                row().child(muted(if used_for_translation {
                    "可返回繼續原專案。後續校對會保留於逐字稿。"
                } else {
                    "可返回繼續原專案的翻譯。"
                }))
            };
            content = content.child(
                card()
                    .w_full()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("逐字稿可以匯出了"),
                    )
                    .child(muted(format!(
                        "匯出全部 {count} 句。TXT 是純文字，SRT 含時間碼。"
                    )))
                    .child(
                        exports.child(next.ml_3().pl_4().border_l_1().border_color(rgb(BORDER))),
                    ),
            );
        } else {
            content = content.child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .when_some(panel.index.filter(|_| panel.all), |view, index| {
                        view.child(self.transcript_list(transcript, index, cx))
                    })
                    .child(self.transcript_card(panel, transcript, cx)),
            );
            files = files.child(exports);
        }
        let footer = div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .px_6()
            .py_3()
            .child(
                row()
                    .w_full()
                    .max_w(px(1040.))
                    .mx_auto()
                    .child(
                        div()
                            .id("transcript_status")
                            .flex_1()
                            .min_w(px(240.))
                            .max_h(px(68.))
                            .overflow_y_scroll()
                            .child(muted(self.status.clone())),
                    )
                    .child(files),
            );
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::transcript_shortcut))
            .on_key_up(cx.listener(|this, event: &gpui::KeyUpEvent, _, _| {
                if event.keystroke.key == "enter" {
                    if let Some(panel) = &mut this.transcript {
                        panel.confirm_held = false;
                    }
                }
            }))
            .font_family(UI_FONT)
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("transcript_scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .child(content),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_selection_skips_confirmed_and_wraps_after_deferring() {
        let cues = (1..=4)
            .map(|id| subtitle_crew::model::Cue {
                id,
                original: "測試逐字稿".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let mut transcript = Transcript::new(&cues, &[]);
        transcript.lines[0].confirmed = true;
        transcript.lines[2].confirmed = true;
        let lines = &transcript.lines;
        assert_eq!(pending_after(lines, None), Some(1));
        assert_eq!(pending_after(lines, Some(1)), Some(3));
        assert_eq!(pending_after(lines, Some(3)), Some(1));
        assert_eq!(pending_after(&lines[1..2], Some(0)), None);
        assert_eq!(pending_after(&lines[..1], None), None);
    }
}
