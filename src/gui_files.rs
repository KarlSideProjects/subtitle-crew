use super::*;

impl Studio {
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
                    .overflow_y_scroll()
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
                choices = choices.child(list);
            }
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
            .child(format!("還有 {pending} 句未翻譯"))
            .child(
                div()
                    .id("draft_back")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xad452a))
                    .text_color(rgb(0xffffff))
                    .child("返回補翻")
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
    }
}
