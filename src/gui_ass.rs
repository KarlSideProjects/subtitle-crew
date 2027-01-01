use super::*;
use crate::review_playback::Playback;
use subtitle_crew::{
    ass::{self, Style, Track},
    final_review,
    model::Cue,
    srt::{plain_text, translated_text},
};

pub(super) struct Panel {
    cues: Vec<Cue>,
    index: usize,
    track: Track,
    style: Style,
    video: Option<String>,
    player: Option<Playback>,
    speed: f64,
    repeat: bool,
    busy: bool,
    message: String,
    formal: bool,
}

fn split_line(text: &str) -> Option<String> {
    if text.contains(['\n', '\r', '<', '{']) {
        return None;
    }
    let chars: Vec<_> = text.chars().collect();
    let n = chars.len();
    if n < 6 {
        return None;
    }
    let at = (n / 3..=2 * n / 3)
        .filter(|&i| {
            !("，。！？、：；,.?!」』）》".contains(chars[i])
                || "「『（《".contains(chars[i - 1])
                || chars[i - 1].is_ascii_alphanumeric() && chars[i].is_ascii_alphanumeric())
        })
        .min_by_key(|&i| {
            let boundary =
                chars[i - 1].is_whitespace() || "，。！？、：；,.?!".contains(chars[i - 1]);
            (!boundary, i.abs_diff(n / 2))
        })?;
    let (a, b) = text.split_at(text.char_indices().nth(at)?.0);
    Some(format!("{}\n{}", a.trim_end(), b.trim_start()))
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    active: bool,
    cx: &mut Context<Studio>,
    run: impl Fn(&mut Studio, &mut Window, &mut Context<Studio>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .px_3()
        .py_2()
        .rounded_md()
        .text_sm()
        .flex_shrink_0()
        .border_1()
        .border_color(rgb(if active { 0xaa4227 } else { 0xe4d2c2 }))
        .bg(rgb(if active { 0xad452a } else { 0xfffdf9 }))
        .text_color(rgb(if active { 0xffffff } else { 0x713820 }))
        .child(label.into())
        .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
}
fn row() -> Div {
    div().flex().flex_wrap().gap_2().items_center()
}
fn label(text: &'static str) -> Div {
    div().w(px(64.)).text_color(rgb(0x6f594d)).child(text)
}
fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .bg(rgb(0xfffdf9))
        .rounded_xl()
}
const COLORS: [u32; 10] = [
    0xffffff, 0x000000, 0xffe15a, 0xff9a44, 0xff6a77, 0xffbee0, 0x96ffac, 0x8df2ff, 0x153561,
    0x484651,
];

impl Studio {
    pub(super) fn ass_button(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .cursor_pointer()
            .rounded_md()
            .px_2()
            .py_1()
            .text_sm()
            .bg(rgb(0xffe7cd))
            .text_color(rgb(0x893621))
            .child("字幕樣式與 ASS")
            .on_click(cx.listener(|this, _, _, cx| this.open_ass(cx)))
    }

    fn open_ass(&mut self, cx: &mut Context<Self>) {
        if self.no_file
            || self.project.cues.is_empty()
            || self.starting
            || self.cancel.is_some()
            || self.flow.dialog.is_some()
        {
            self.status = "請先開檔並等目前工作完成".into();
            cx.notify();
            return;
        }
        if let Some(review) = &mut self.final_review {
            review.playback = None;
        }
        let cues = match final_review::render(&self.project) {
            Ok(cues) => cues,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        let index = self.selected.min(cues.len() - 1);
        let track = if translated_text(&cues[index]).is_empty() {
            Track::Original
        } else {
            Track::Translated
        };
        self.ass_panel = Some(Panel {
            cues,
            index,
            track,
            style: self.project.subtitle_style.normalized(),
            video: self.video_source.as_ref().map(|v| v.0.clone()),
            player: None,
            speed: 1.,
            repeat: false,
            busy: false,
            message: String::new(),
            formal: (self.final_review.is_some() || self.final_ready())
                && gui_final_review::formal_cues(&self.project).is_ok(),
        });
        cx.notify();
    }

    fn close_ass(&mut self, cx: &mut Context<Self>) {
        if self.ass_panel.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        if let Some(p) = self.ass_panel.take() {
            self.project.subtitle_style = p.style;
            self.recovery.invalidate();
        }
        cx.notify();
    }

    fn ass_change(&mut self, change: impl FnOnce(&mut Panel), cx: &mut Context<Self>) {
        let Some(p) = &mut self.ass_panel else { return };
        if p.busy {
            return;
        }
        let playing = p.player.take().is_some();
        p.message.clear();
        change(p);
        p.style = p.style.normalized();
        if playing {
            self.ass_play(cx)
        }
        cx.notify();
    }

    fn ass_play(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ass_panel else { return };
        if p.busy {
            return;
        }
        let Some(path) = p.video.clone() else {
            p.busy = true;
            let select = cx.background_executor().spawn(async {
                dialog(&["--file-selection", "--title=選擇同步預覽用的影片"])
            });
            cx.spawn(async move |this, cx| {
                let path = select.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(p) = &mut this.ass_panel {
                        p.busy = false;
                        p.video = path;
                        if p.video.is_some() {
                            this.ass_play(cx)
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        };
        let c = &p.cues[p.index];
        let (start, duration) = if p.repeat {
            (c.start_ms, c.end_ms.saturating_sub(c.start_ms).max(100))
        } else {
            review_playback::cue_window(c.start_ms, c.end_ms)
        };
        let cues: Vec<_> = p
            .cues
            .iter()
            .filter(|c| c.start_ms < start.saturating_add(duration) && c.end_ms > start)
            .cloned()
            .collect();
        let (style, track, speed, repeat) = (p.style, p.track, p.speed, p.repeat);
        let stream = self.project.asr_audio_stream;
        let label = self.project.asr_track.clone();
        p.player = Some(Playback::default());
        let job = p.player.as_ref().unwrap().job();
        let worker = job.clone();
        let work = cx.background_executor().spawn(async move {
            let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
            loop {
                let cmd = video::review_playback_command(
                    Path::new(&path),
                    stream,
                    label.as_deref(),
                    start,
                    duration,
                    Some(video::Overlay {
                        dir: temp.path(),
                        style,
                        track,
                        cues: &cues,
                        speed,
                    }),
                )?;
                let began = std::time::Instant::now();
                if !worker.play(cmd)?
                    || !repeat
                    || began.elapsed().as_secs_f64() + 0.1 < duration as f64 / 1000. / speed
                {
                    break;
                }
            }
            Ok::<_, String>(())
        });
        p.message = if repeat {
            "單句循環中，按停止即可結束"
        } else {
            "播放中，按空白鍵可暫停播放視窗"
        }
        .into();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = &mut this.ass_panel {
                    if p.player.as_ref().is_some_and(|v| v.matches(&job)) {
                        p.player = None;
                        p.message = match result {
                            Ok(()) => "播放結束".into(),
                            Err(e) => format!("預覽失敗　{e}"),
                        };
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn save_ass(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ass_panel else { return };
        if p.busy {
            return;
        }
        p.player = None;
        let track = p.track;
        let formal = p.formal && track != Track::Original;
        let title = if track == Track::Original {
            "原文"
        } else if formal {
            "正式"
        } else {
            "草稿"
        };
        let suffix = match track {
            Track::Original => "原文",
            Track::Both => "雙語",
            Track::Translated => "繁中",
        };
        let filename = gui_journey::suggested_filename(&self.file_title);
        let stem = filename.trim_end_matches(".zh-TW.srt");
        let name = format!(
            "--filename={stem}.{suffix}{}.ass",
            if title == "草稿" { ".草稿" } else { "" }
        );
        let style = p.style;
        let revision = self.revision;
        p.busy = true;
        p.message = "請選擇新檔案".into();
        let picker = cx.background_executor().spawn(async move {
            dialog(&[
                "--file-selection",
                "--save",
                &format!("--title=匯出{title} ASS"),
                &name,
            ])
        });
        cx.spawn(async move |this, cx| {
            let path = picker.await;
            let _ = this.update(cx, |this, cx| {
                let pending = this.unconfirmed_count();
                let note = if formal {
                    this.unconfirmed_note()
                } else {
                    String::new()
                };
                let Some(p) = &mut this.ass_panel else { return };
                p.busy = false;
                let Some(mut path) = path else {
                    p.message = "已取消匯出".into();
                    cx.notify();
                    return;
                };
                if !path.to_ascii_lowercase().ends_with(".ass") {
                    path.push_str(".ass")
                }
                let result = (|| {
                    if this.revision != revision || this.starting || this.cancel.is_some() {
                        return Err("專案已改變，請重新預覽".into());
                    }
                    let mut cues = if formal {
                        gui_final_review::formal_cues(&this.project)?
                    } else if track == Track::Original {
                        this.project.cues.clone()
                    } else {
                        final_review::render(&this.project)?
                    };
                    if !formal {
                        cues.retain(|cue| {
                            if track == Track::Original {
                                !plain_text(&cue.original).is_empty()
                            } else {
                                !translated_text(cue).is_empty()
                            }
                        });
                    }
                    write_new(&path, ass::encode(&cues, style, track)?)
                })();
                p.message = match result {
                    Ok(()) => {
                        this.project.subtitle_style = style;
                        this.recovery.invalidate();
                        if formal {
                            this.flow.exported = Some(revision);
                            this.flow.exported_pending = Some((revision, pending));
                            this.output_path = Some(path.clone());
                            this.flow.record_export(None);
                            this.flow.log(format!("已正式匯出 ASS{note}"));
                        }
                        this.status = format!("已匯出{title} ASS{note}　{path}");
                        this.status.clone()
                    }
                    Err(e) => format!("未匯出　{e}"),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn ass_edit(&mut self, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.ass_panel else { return };
        if p.busy {
            return;
        }
        let index = p.index;
        let suggestion = split
            .then(|| split_line(&self.project.cues[index].translation))
            .flatten();
        self.close_ass(cx);
        self.selected = index;
        self.select_final_cue(index, cx);
        self.open_editor("edit", cx);
        if let (Some(editor), Some(text)) = (&self.inline_editor, suggestion) {
            editor
                .first
                .update(cx, |input, cx| input.set_value(&text, window, cx));
        }
    }

    pub(super) fn ass_page(&self, cx: &mut Context<Self>) -> Div {
        let p = self.ass_panel.as_ref().unwrap();
        let s = p.style;
        let cue = &p.cues[p.index];
        let demo = ass::layout(cue, p.track, s);
        let stats = final_review::reading_metrics_for_text(cue, &demo).map_or_else(
            || "這句沒有可預覽的文字".into(),
            |m| {
                let rate = m.characters as f64 * 1000. / m.duration_ms as f64;
                format!(
                    "每秒 {rate:.1} 字　{} 行　{}{}",
                    m.lines,
                    if m.over_speed() {
                        "閱讀較快"
                    } else {
                        "速度適中"
                    },
                    if m.over_lines() || m.over_line() || m.longest_line * s.size as usize > 1180 {
                        "　可能遮擋畫面，請看片確認"
                    } else {
                        ""
                    }
                )
            },
        );
        let palette = |ink: bool, cx: &mut Context<Self>| {
            let value = if ink { s.ink } else { s.paper };
            row()
                .child(label(if ink { "字色" } else { "底色" }))
                .children(COLORS.into_iter().enumerate().map(|(i, color)| {
                    div()
                        .id((if ink { "ink" } else { "paper" }, i))
                        .cursor_pointer()
                        .size(px(24.))
                        .rounded_full()
                        .border_2()
                        .border_color(rgb(if value == color { 0xc44926 } else { 0xe2d7c9 }))
                        .bg(rgb(color))
                        .flex()
                        .justify_center()
                        .items_center()
                        .text_color(rgb(if matches!(color, 0 | 0x153561 | 0x484651) {
                            0xffffff
                        } else {
                            0x332416
                        }))
                        .when(color == value, |el| el.child("✓"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ass_change(
                                |p| {
                                    if ink {
                                        p.style.ink = color
                                    } else {
                                        p.style.paper = color
                                    }
                                },
                                cx,
                            )
                        }))
                }))
        };
        let sample = div()
            .h(px(205.))
            .w_full()
            .bg(rgb(0x455765))
            .rounded_lg()
            .overflow_hidden()
            .px_3()
            .flex()
            .flex_col()
            .items_center()
            .py(px(s.margin as f32 * 0.28))
            .when(!s.top, |el| el.justify_end())
            .child(
                div()
                    .bg(gpui::rgba((s.paper << 8) | (s.opacity as u32 * 255 / 100)))
                    .text_color(rgb(s.ink))
                    .font_family(s.font())
                    .text_size(px((s.size as f32 * 0.36).max(13.)))
                    .px_1()
                    .when(s.bold, |el| el.font_weight(gpui::FontWeight::BOLD))
                    .text_center()
                    .child(demo),
            );
        let playing = p.player.is_some();
        let settings =
            card()
                .child(
                    row()
                        .justify_between()
                        .child(div().font_weight(gpui::FontWeight::BOLD).child("字幕樣式"))
                        .child(button(
                            "ass_reset",
                            "還原黑底白字",
                            false,
                            cx,
                            |t, _, cx| t.ass_change(|p| p.style = Style::default(), cx),
                        )),
                )
                .child(palette(true, cx))
                .child(palette(false, cx))
                .child(row().child(label("底色濃度")).children(
                    [0, 25, 50, 75, 100].into_iter().map(|v| {
                        button(
                            ("ass_opacity", v as usize),
                            if v == 0 {
                                "透明".into()
                            } else {
                                format!("{v}%")
                            },
                            s.opacity == v,
                            cx,
                            move |t, _, cx| t.ass_change(|p| p.style.opacity = v, cx),
                        )
                    }),
                ))
                .child(
                    row()
                        .child(label("字型"))
                        .child(button("ass_sans", "黑體", !s.serif, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.serif = false, cx)
                        }))
                        .child(button("ass_serif", "明體", s.serif, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.serif = true, cx)
                        }))
                        .child(button("ass_bold", "粗體", s.bold, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.bold = !p.style.bold, cx)
                        })),
                )
                .child(
                    row()
                        .child(label("字號"))
                        .child(button("ass_smaller", "−", false, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.size -= 2, cx)
                        }))
                        .child(format!("{} ", s.size))
                        .child(button("ass_larger", "＋", false, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.size += 2, cx)
                        })),
                )
                .child(
                    row()
                        .child(label("位置"))
                        .child(button("ass_bottom", "下方", !s.top, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.top = false, cx)
                        }))
                        .child(button("ass_top", "上方", s.top, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.top = true, cx)
                        })),
                )
                .child(
                    row()
                        .child(label("離邊距離"))
                        .child(button("ass_near", "−", false, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.margin -= 6, cx)
                        }))
                        .child(s.margin.to_string())
                        .child(button("ass_far", "＋", false, cx, |t, _, cx| {
                            t.ass_change(|p| p.style.margin += 6, cx)
                        })),
                )
                .child(div().text_sm().text_color(rgb(0x87533b)).child(
                    if s.ink == s.paper && s.opacity > 0 {
                        "字色與底色相同，建議換色。"
                    } else {
                        "樣式隨專案保存。實際效果依播放器與已安裝字型而定。"
                    },
                ));
        let preview = card()
            .flex_1()
            .min_w_0()
            .child(
                row().children(
                    [
                        (Track::Translated, "繁中"),
                        (Track::Original, "原文"),
                        (Track::Both, "雙語"),
                    ]
                    .into_iter()
                    .map(|(track, name)| {
                        button(name, name, p.track == track, cx, move |t, _, cx| {
                            t.ass_change(|p| p.track = track, cx)
                        })
                    }),
                ),
            )
            .child(sample)
            .child(div().text_sm().child(format!(
                "第 {} 句　{} → {}",
                cue.id,
                srt::format_time(cue.start_ms),
                srt::format_time(cue.end_ms)
            )))
            .child(div().text_sm().text_color(rgb(0x855135)).child(stats))
            .child(
                row()
                    .child(button(
                        "ass_prev",
                        "‹ 上一句",
                        false,
                        cx,
                        |t, _, cx| t.ass_change(|p| p.index = p.index.saturating_sub(1), cx),
                    ))
                    .child(button(
                        "ass_play",
                        if playing {
                            "停止"
                        } else if p.video.is_some() {
                            "播放片段"
                        } else {
                            "選影片預覽"
                        },
                        true,
                        cx,
                        |t, _, cx| {
                            let p = t.ass_panel.as_mut().unwrap();
                            if p.player.take().is_some() {
                                p.message = "已停止".into();
                                cx.notify()
                            } else {
                                t.ass_play(cx)
                            }
                        },
                    ))
                    .child(button(
                        "ass_next",
                        "下一句 ›",
                        false,
                        cx,
                        |t, _, cx| {
                            t.ass_change(|p| p.index = (p.index + 1).min(p.cues.len() - 1), cx)
                        },
                    ))
                    .child(button(
                        "ass_loop",
                        "單句循環",
                        p.repeat,
                        cx,
                        |t, _, cx| t.ass_change(|p| p.repeat = !p.repeat, cx),
                    )),
            )
            .child(
                row()
                    .child("速度")
                    .children([0.75, 1., 1.25, 1.5].into_iter().enumerate().map(|(i, v)| {
                        button(
                            ("ass_speed", i),
                            format!("{v}×"),
                            p.speed == v,
                            cx,
                            move |t, _, cx| t.ass_change(|p| p.speed = v, cx),
                        )
                    }))
                    .when(p.video.is_some() && self.video_source.is_none(), |r| {
                        r.child(button("ass_replace", "換片", false, cx, |t, _, cx| {
                            let p = t.ass_panel.as_mut().unwrap();
                            if !p.busy {
                                p.player = None;
                                p.video = None;
                                t.ass_play(cx)
                            }
                        }))
                    }),
            )
            .when(self.can_edit_translation(p.index), |el| {
                el.child(
                    row()
                        .child(button("ass_edit", "修改譯文", false, cx, |t, w, cx| {
                            t.ass_edit(false, w, cx)
                        }))
                        .when(
                            split_line(&self.project.cues[p.index].translation).is_some(),
                            |r| {
                                r.child(button(
                                    "ass_split",
                                    "建議斷行",
                                    false,
                                    cx,
                                    |t, w, cx| t.ass_edit(true, w, cx),
                                ))
                            },
                        ),
                )
            });
        let export = if p.track == Track::Original {
            "匯出原文 ASS"
        } else if p.formal {
            "正式匯出 ASS"
        } else {
            "另存草稿 ASS"
        };
        div()
            .size_full()
            .track_focus(&self.focus)
            .font_family(UI_FONT)
            .text_color(rgb(0x432d26))
            .bg(rgb(0xfff8ef))
            .flex()
            .flex_col()
            .p_4()
            .gap_3()
            .on_key_down(cx.listener(|t, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    t.close_ass(cx);
                    cx.stop_propagation()
                }
            }))
            .child(
                row()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("字幕樣式與 ASS"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(36.))
                            .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window),
                    )
                    .child(button("ass_close", "返回", false, cx, |t, _, cx| {
                        t.close_ass(cx)
                    }))
                    .child(button("ass_save", export, true, cx, |t, _, cx| {
                        t.save_ass(cx)
                    })),
            )
            .child(
                div()
                    .id("ass_body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(preview)
                            .child(settings.w(px(430.))),
                    ),
            )
            .child(
                div()
                    .id("ass_hint")
                    .max_h(px(58.))
                    .overflow_y_scroll()
                    .text_sm()
                    .child(if p.message.is_empty() {
                        "樣式示意　·　實際回放會另開影片視窗。ASS 時間取到 0.01 秒，原專案不改軸。"
                            .to_string()
                    } else {
                        p.message.clone()
                    }),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn break_suggestion_preserves_words() {
        assert_eq!(
            split_line("想一下，明天出發").unwrap(),
            "想一下，\n明天出發"
        );
        assert!(split_line("abcdefghij").is_none());
        assert!(split_line("已經\n換行").is_none());
    }
}
