use super::*;
use std::{sync::mpsc::Sender, time::Instant};

pub(super) struct AudioImport {
    file: String,
    tracks: Vec<video::Track>,
    select: Option<Sender<usize>>,
    selected: Option<(String, Instant)>,
    cancel: Arc<AtomicBool>,
    stage: AudioStage,
    live: Option<asr::Live>,
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum AudioStage {
    Model,
    Extract,
    Speech,
}

impl AudioImport {
    pub(super) fn new(
        file: String,
        tracks: Vec<video::Track>,
        select: Sender<usize>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            file,
            tracks,
            select: Some(select),
            selected: None,
            cancel,
            stage: AudioStage::Model,
            live: None,
        }
    }

    pub(super) fn belongs_to(&self, cancel: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.cancel, cancel)
    }

    pub(super) fn advance(&mut self, label: &str) {
        let next = match label {
            asr::EXTRACT => AudioStage::Extract,
            asr::PREPARE_SPEECH => AudioStage::Speech,
            _ => return,
        };
        if next > self.stage {
            self.stage = next;
            self.live = None;
        }
    }

    pub(super) fn update_live(&mut self, live: asr::Live) -> bool {
        if self.selected.is_none()
            || self.cancel.load(Ordering::Relaxed)
            || !matches!(
                (self.stage, &live),
                (AudioStage::Model, asr::Live::Download { .. })
                    | (AudioStage::Extract, asr::Live::Extract { .. })
                    | (AudioStage::Speech, asr::Live::Speech { .. })
            )
        {
            return false;
        }
        self.live = Some(live);
        true
    }

    fn live_panel(&self, started: Instant) -> Div {
        let mut steps = div().flex().items_center().text_sm();
        for (stage, number, label) in [
            (AudioStage::Model, "1", "準備模型"),
            (AudioStage::Extract, "2", "擷取音軌"),
            (AudioStage::Speech, "3", "辨識語音"),
        ] {
            let (bg, fg, marker) = match stage.cmp(&self.stage) {
                std::cmp::Ordering::Less => (0xe1f4eb, 0x126250, "✓"),
                std::cmp::Ordering::Equal => (0xad452a, 0xffffff, number),
                std::cmp::Ordering::Greater => (0xf0efed, 0x635e5b, number),
            };
            if stage != AudioStage::Model {
                steps = steps.child(div().w(px(24.)).h(px(2.)).bg(rgb(if stage <= self.stage {
                    0x34846c
                } else {
                    0xe2ded8
                })));
            }
            steps = steps.child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(bg))
                    .text_color(rgb(fg))
                    .when(stage == self.stage, |step| {
                        step.font_weight(gpui::FontWeight::BOLD)
                    })
                    .child(marker)
                    .child(label),
            );
        }
        let mut panel = div().flex().flex_col().gap_3().child(steps);
        match self.live.as_ref() {
            Some(asr::Live::Download { done, total }) if *total > 0 => {
                let status = if done >= total {
                    "正在校驗模型".to_string()
                } else {
                    format!(
                        "正在下載模型 · {:.1} / {:.1} MB",
                        *done as f64 / 1_000_000.,
                        *total as f64 / 1_000_000.
                    )
                };
                panel = panel.child(transfer_progress(*done, *total, status));
            }
            Some(asr::Live::Extract { done, total }) => {
                let status = format!("已擷取音訊 · {}", audio_time(*done));
                panel = if *total == 0 {
                    panel.child(div().text_sm().child(status))
                } else if done >= total {
                    panel.child(div().text_sm().child(format!("{status}　正在整理音檔")))
                } else {
                    panel.child(transfer_progress(
                        *done,
                        *total,
                        format!("{status} / {}", audio_time(*total)),
                    ))
                };
            }
            Some(asr::Live::Speech {
                done,
                total,
                cues,
                latest,
            }) => {
                if *total > 0 {
                    panel = panel.child(transfer_progress(
                        *done,
                        *total,
                        format!(
                            "已處理音訊 · {} / {}",
                            audio_time(*done),
                            audio_time(*total)
                        ),
                    ));
                }
                panel = panel.child(div().text_sm().child(format!("已辨識 {cues} 句")));
                if !latest.is_empty() {
                    panel = panel.child(
                        div()
                            .rounded_md()
                            .bg(rgb(0xfff4e8))
                            .p_3()
                            .child(div().text_xs().text_color(rgb(0x6b584e)).child("最新一句"))
                            .child(
                                div()
                                    .id("asr_latest")
                                    .max_h(px(100.))
                                    .overflow_y_scroll()
                                    .whitespace_normal()
                                    .child(latest.clone()),
                            ),
                    );
                }
            }
            _ => {}
        }
        let next = match self.stage {
            AudioStage::Model => "接著會擷取所選音軌",
            AudioStage::Extract => "接著會測試 GPU 並開始辨識",
            AudioStage::Speech => "聽寫後可校對逐字稿或直接翻譯",
        };
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .text_sm()
                .text_color(rgb(0x6b584e))
                .child(format!(
                    "已用時間　{}",
                    audio_time(started.elapsed().as_secs() * 1000)
                ))
                .child(next),
        )
    }
}

/// A scrolling list inside a scrolling page. GPUI scrolls both at once, which
/// moves the list away from the pointer, so an overflowing list keeps the wheel.
#[derive(IntoElement)]
pub(super) struct InnerScroll(pub(super) gpui::Stateful<Div>);

impl gpui::RenderOnce for InnerScroll {
    fn render(mut self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let key = self.0.interactivity().element_id.clone();
        let handle = window
            .use_keyed_state(key.expect("inner scroll id"), cx, |_, _| {
                gpui::ScrollHandle::new()
            })
            .read(cx)
            .clone();
        self.0
            .overflow_y_scroll()
            .track_scroll(&handle)
            .on_scroll(move |_, _, cx| {
                if handle.max_offset().y > px(0.) {
                    cx.stop_propagation();
                }
            })
    }
}

fn audio_time(ms: u64) -> String {
    let seconds = ms / 1_000;
    if seconds < 3600 {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

#[test]
fn extraction_progress_only_updates_the_current_step() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut audio = AudioImport::new(String::new(), vec![], tx, Arc::new(AtomicBool::new(false)));
    audio.selected = Some(("音軌 2".into(), Instant::now()));
    let event = asr::Live::Extract {
        done: 3_723_500,
        total: 0,
    };
    assert_eq!(audio_time(3_723_500), "01:02:03");
    assert!(!audio.update_live(event.clone()));
    audio.advance(asr::EXTRACT);
    assert!(audio.update_live(event.clone()));
    audio.advance(asr::PREPARE_SPEECH);
    assert!(audio.live.is_none());
    assert!(!audio.update_live(event));
}

pub(super) fn transfer_progress(done: u64, total: u64, status: String) -> Div {
    let ratio = (done.min(total) as f64 / total as f64) as f32;
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .text_sm()
                .child(status)
                .child(format!("{}%", u128::from(done) * 100 / u128::from(total))),
        )
        .child(
            div()
                .h(px(8.))
                .rounded_md()
                .overflow_hidden()
                .bg(rgb(0xf1e1cf))
                .child(div().h_full().w(gpui::relative(ratio)).bg(rgb(0xad452a))),
        )
}

fn audio_button(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .px_4()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(0xe5d5c5))
        .bg(rgb(0xfffdf9))
        .hover(|button| button.bg(rgb(0xffe7cd)))
        .focus_visible(|button| button.bg(rgb(0xffe7cd)))
}

impl Studio {
    pub(super) fn original_srt_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        audio_button(id)
            .text_color(rgb(0x92361f))
            .font_weight(gpui::FontWeight::BOLD)
            .whitespace_nowrap()
            .child("下載原文 SRT")
            .on_click(cx.listener(|this, _, _, cx| this.action("original", cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.action("original", cx);
                    cx.stop_propagation();
                }
            }))
    }

    pub(super) fn select_audio_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(audio) = self.audio_import.as_mut() else {
            return;
        };
        let Some(track) = audio.tracks.iter().find(|track| track.index == index) else {
            return;
        };
        if let Some(select) = audio.select.take() {
            let _ = select.send(index);
            audio.selected = Some((track.label.clone(), Instant::now()));
            self.flow.dialog = Some((0, "準備語音辨識"));
            #[cfg(test)]
            if smoke_endpoint().is_some() {
                eprintln!("SMOKE_ASR_SELECTED {index}");
            }
            cx.notify();
        }
    }

    pub(super) fn cancel_audio_import(&mut self, cx: &mut Context<Self>) {
        if let Some(audio) = self.audio_import.as_mut() {
            audio.cancel.store(true, Ordering::Relaxed);
            audio.select = None;
            self.flow.dialog = Some((0, "正在取消語音辨識"));
            cx.notify();
        }
    }

    pub(super) fn audio_import_page(&self, cx: &mut Context<Self>) -> Div {
        let audio = self.audio_import.as_ref().expect("audio import page");
        let choosing = audio.select.is_some();
        let cancelled = audio.cancel.load(Ordering::Relaxed);
        let running = !choosing && !cancelled;
        let heading = if choosing {
            "選擇要辨識的音軌"
        } else {
            self.flow.dialog.map_or("準備語音辨識", |(_, label)| label)
        };
        let tracks = div()
            .id("audio_tracks")
            .w_full()
            .max_h(px(290.))
            .flex()
            .flex_col()
            .gap_2()
            .children(audio.tracks.iter().map(|track| {
                let index = track.index;
                audio_button(("audio_track", index))
                    .child(track.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.select_audio_track(index, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.select_audio_track(index, cx);
                            cx.stop_propagation();
                        }
                    }))
            }));
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => this.cancel_audio_import(cx),
                    "tab" if ev.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .h(px(64.))
                    .flex_shrink_0()
                    .bg(rgb(0xfffdf9))
                    .border_b_1()
                    .border_color(rgb(0xead9c8))
                    .flex()
                    .items_center()
                    .px_6()
                    .gap_2()
                    .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window)
                    .child(gui_journey::crew_logo())
                    .child(div().font_weight(gpui::FontWeight::BOLD).child("字幕小隊 · 語音辨識")),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id("audio_import")
                    .overflow_y_scroll()
                    .p_6()
                    .child(
                        div()
                            .mx_auto()
                            .w(px(840.))
                            .max_w_full()
                            .flex()
                            .gap_5()
                            .p_5()
                            .rounded_lg()
                            .bg(rgb(0xfffdf9))
                            .child(div().w(px(168.)).h(px(112.)).flex_shrink_0().child(
                                gui_cat::cat_scene(1, running)
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).child(heading))
                                    .when(running && heading == asr::CPU_LOW_VRAM, |panel| {
                                        panel.child(div().text_sm().text_color(rgb(0x6b584e))
                                            .whitespace_normal()
                                            .child("聽寫會繼續，速度可能較慢。下次開始前可先關閉其他占用顯卡的程式。"))
                                    })
                                    .child(div().text_sm().text_color(rgb(0x6b584e)).child(short_title(&audio.file)))
                                    .when(choosing, |panel| {
                                        panel
                                            .child("選擇要聽寫的音軌，完成後可校對逐字稿或直接翻譯。")
                                            .child(div().text_sm().child("首次下載 Cohere Transcribe 2 約 4.3 GB，支援 14 種語言。先測試 GPU，不可用時自動改用 CPU。影音留在本機。"))
                                            .child(InnerScroll(tracks))
                                    })
                                    .when_some(audio.selected.clone(), |panel, (selected, started)| {
                                        panel.child(div().whitespace_normal().child(selected))
                                            .when(running, |panel| panel.child(audio.live_panel(started)))
                                    })
                            )
                    )
            )
            .when(!cancelled, |panel| panel.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .justify_center()
                    .p_3()
                    .border_t_1()
                    .border_color(rgb(0xead9c8))
                    .bg(rgb(0xfffdf9))
                    .child(
                        div().w(px(840.)).max_w_full().flex().justify_end().child(
                            audio_button("audio_cancel")
                                .child("取消（Esc）")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_audio_import(cx)))
                                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        this.cancel_audio_import(cx);
                                        cx.stop_propagation();
                                    }
                                })),
                        ),
                    ),
            ))
    }

    pub(super) fn track_choices(&self, cx: &mut Context<Self>) -> Div {
        let mut choices = div().flex().flex_col().gap_2();
        if let Some((_, tracks, selected)) = &self.video_source {
            if let Some(track) = tracks.iter().find(|track| track.index == *selected) {
                choices = choices.child(
                    div()
                        .id("track_menu")
                        .cursor_pointer()
                        .text_sm()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(if self.track_menu { 0xffe7cd } else { 0xfaf3e7 }))
                        .text_color(rgb(0x92361f))
                        .font_weight(gpui::FontWeight::BOLD)
                        .hover(|style| style.bg(rgb(0xffd9b5)))
                        .child(format!(
                            "字幕語言　{}（軌 {}） {}",
                            track.label.split(" (").next().unwrap_or(&track.label),
                            track.index,
                            if self.track_menu { "▴" } else { "▾" }
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.track_menu = !this.track_menu;
                            cx.notify();
                        })),
                );
            }
            if self.track_menu {
                let mut list = div()
                    .id("track_list")
                    .bg(rgb(0xfaf3e7))
                    .px_2()
                    .max_h(px(120.))
                    .flex()
                    .flex_col()
                    .gap_2();
                for track in tracks {
                    let index = track.index;
                    let active = index == *selected;
                    list = list.child(
                        div()
                            .id(("video_track", index))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(if active { 0xad452a } else { 0x432d26 }))
                            .child(format!(
                                "{} 軌 {}：{}",
                                if active { "●" } else { "○" },
                                index,
                                track.label
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.track_menu = false;
                                if !active {
                                    this.action_path("track", Some(index.to_string()), cx);
                                }
                                cx.notify();
                            })),
                    );
                }
                choices = choices.child(InnerScroll(list));
            }
        }
        if let Some(track) = &self.project.asr_track {
            choices = choices.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x92361f))
                    .truncate()
                    .child(format!("語音辨識 · {track}")),
            );
        }
        choices
    }

    pub(super) fn draft_panel(&self, cx: &mut Context<Self>) -> Div {
        let pending = self
            .project
            .cues
            .iter()
            .filter(|cue| cue.translation.trim().is_empty())
            .count();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .p_2()
            .bg(rgb(0xfff4e8))
            .text_color(rgb(0x432d26))
            .child(if pending == 0 {
                "無法開啟終審".into()
            } else {
                format!("還有 {pending} 句未翻譯")
            })
            .child(
                div()
                    .id("draft_back")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xad452a))
                    .text_color(rgb(0xffffff))
                    .child(if pending == 0 {
                        "關閉提示"
                    } else {
                        "返回補翻"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.draft_prompt = false;
                        if let Some(index) = this
                            .project
                            .cues
                            .iter()
                            .position(|cue| cue.translation.trim().is_empty())
                        {
                            this.selected = index;
                            this.filter = false;
                            this.issue_filter = false;
                            this.journey = crate::gui_journey::Journey::Workbench;
                        }
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("draft_export")
                    .cursor_pointer()
                    .child("另存未完成草稿")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.draft_prompt = false;
                        this.action("export_draft", cx);
                    })),
            )
            .when(pending == 0, |panel| {
                panel.child(div().w_full().text_sm().child(self.status.clone()))
            })
    }
}
