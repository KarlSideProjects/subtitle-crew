use super::*;
use gpui::FontWeight;

const GREEN: u32 = 0x115e4b;
const CREAM: u32 = 0xfff6e7;

fn file_label(path: &str) -> (&str, &str) {
    let file = Path::new(path);
    let name = file.file_name().and_then(|s| s.to_str()).unwrap_or(path);
    let kind = if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ass"))
    {
        "ASS"
    } else {
        "SRT"
    };
    (name, kind)
}

impl Studio {
    pub(super) fn export_unconfirmed(&self) -> usize {
        self.flow
            .exported_pending
            .filter(|(r, _)| *r == self.revision)
            .map_or_else(|| self.unconfirmed_count(), |(_, n)| n)
    }

    pub(super) fn export_changed(&self) -> bool {
        self.flow
            .exported
            .is_some_and(|revision| revision != self.revision)
            && self.output_path.is_some()
            && !self.no_file
            && self.file_loading.is_none()
            && !self.starting
            && self.cancel.is_none()
    }

    fn open_output_folder(&self, dark: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("open_output_folder")
            .cursor_pointer()
            .rounded_lg()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .font_weight(FontWeight::BOLD)
            .text_sm()
            .bg(rgb(if dark { CREAM } else { GREEN }))
            .text_color(rgb(if dark { GREEN } else { 0xffffff }))
            .hover(|b| b.bg(rgb(if dark { 0xffe3b6 } else { 0x084434 })))
            .child("開啟資料夾")
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(parent) = this.current_export().and_then(|p| Path::new(p).parent()) {
                    cx.open_with_system(if parent.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        parent
                    });
                }
            }))
    }

    pub(super) fn completion_banner(&self, guide: bool, cx: &mut Context<Self>) -> Option<Div> {
        let Some(path) = self.current_export() else {
            return self.export_changed().then(|| {
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!(
                        "SMOKE_COMPLETION_STALE {}",
                        if guide { "guide" } else { "workbench" }
                    );
                }
                div()
                    .flex_shrink_0()
                    .rounded_lg()
                    .bg(rgb(0xffebce))
                    .text_color(rgb(0x84421d))
                    .px_2()
                    .py(px(1.))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(guide, |b| b.mx_6().mt_3())
                    .child(if guide {
                        "已修改，尚未重新匯出　·　先前的字幕檔仍保留舊版。"
                    } else {
                        "已修改，尚未重新匯出"
                    })
            });
        };
        let (name, kind) = file_label(path);
        let count = self.project.cues.len();
        let pending = self.export_unconfirmed();
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!(
                "SMOKE_COMPLETION {} {pending}",
                if guide { "guide" } else { "workbench" }
            );
        }
        let check = div()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::BOLD)
            .flex_shrink_0()
            .size(px(if guide { 30. } else { 24. }))
            .bg(rgb(if guide { CREAM } else { GREEN }))
            .text_color(rgb(if guide { GREEN } else { 0xffffff }))
            .child("✓");
        let row = div().flex().items_center().gap_3().flex_shrink_0();
        if guide {
            return Some(
                row.mx_6()
                    .mt(px(16.))
                    .h(px(112.))
                    .px_6()
                    .gap_5()
                    .rounded_2xl()
                    .bg(rgb(GREEN))
                    .text_color(rgb(0xffffff))
                    .child(
                        div()
                            .size(px(82.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(0xffeab8))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(gui_cat::station_character(
                                6,
                                px(76.),
                                gui_cat::Motion::Live(
                                    gui_cat::Action::Done,
                                    self.revision as usize,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(check)
                                    .child(
                                        div()
                                            .text_2xl()
                                            .font_weight(FontWeight::BOLD)
                                            .child("翻譯任務完成"),
                                    )
                                    .child(
                                        div()
                                            .rounded_full()
                                            .bg(rgb(0x317864))
                                            .text_color(rgb(0xffecbd))
                                            .text_sm()
                                            .px_3()
                                            .py_1()
                                            .child(format!("{kind} 已存檔")),
                                    ),
                            )
                            .child(div().truncate().text_sm().child(name.to_owned()))
                            .child(div().text_sm().text_color(rgb(0xdaefdf)).child(format!(
                                "共 {count} 句，已依你的選擇匯出。字幕可以直接使用。"
                            ))),
                    )
                    .child(self.open_output_folder(true, cx)),
            );
        }
        let note = if pending > 0 {
            format!("　·　{pending} 句未確認，已沿用當時譯文")
        } else {
            String::new()
        };
        let expanded = self.flow.export_details;
        Some(
            div()
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(rgb(0xe3f3e9))
                .text_color(rgb(GREEN))
                .px_3()
                .py_1()
                .child(
                    row.child(check)
                        .child(div().font_weight(FontWeight::BOLD).child("任務完成"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .child(format!("已匯出 {kind}　·　{count} 句{note}")),
                        )
                        .child(
                            div()
                                .id("export_details")
                                .cursor_pointer()
                                .text_sm()
                                .py_2()
                                .px_2()
                                .child(if expanded {
                                    "收合明細 ▴"
                                } else {
                                    "匯出明細 ▾"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flow.export_details = !this.flow.export_details;
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!(
                                            "SMOKE_COMPLETION_DETAILS {}",
                                            this.flow.export_details
                                        );
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(self.open_output_folder(false, cx)),
                )
                .when(expanded, |b| {
                    b.child(
                        div()
                            .id("export_path")
                            .max_h(px(54.))
                            .overflow_y_scroll()
                            .text_sm()
                            .pb_2()
                            .child(path.to_owned()),
                    )
                }),
        )
    }

    pub(super) fn completion_summary(&self, untranslated: usize, cx: &mut Context<Self>) -> Div {
        let count = self.project.cues.len();
        let pending = self.export_unconfirmed();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("這次的翻譯"),
            )
            .child(
                div().flex().gap_4().children(
                    [
                        ("已翻譯", count.saturating_sub(untranslated)),
                        ("未翻譯", untranslated),
                    ]
                    .into_iter()
                    .map(|(label, n)| {
                        div()
                            .flex_1()
                            .child(div().text_sm().text_color(rgb(0x806858)).child(label))
                            .child(
                                div()
                                    .text_2xl()
                                    .text_color(rgb(GREEN))
                                    .font_weight(FontWeight::BOLD)
                                    .child(format!("{n} 句")),
                            )
                    }),
                ),
            )
            .children(
                self.translation_time
                    .timer(gui_studio::WorkflowState::Complete, false),
            )
            .child(
                div()
                    .id("journey_another")
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(rgb(GREEN))
                    .hover(|b| b.bg(rgb(0x084434)))
                    .text_color(rgb(0xffffff))
                    .text_center()
                    .py_3()
                    .font_weight(FontWeight::BOLD)
                    .child("翻譯下一個檔案")
                    .on_click(cx.listener(|this, _, _, cx| this.action("choose", cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_sm()
                    .text_color(rgb(0xad452a))
                    .child(
                        div()
                            .id("journey_back_review")
                            .cursor_pointer()
                            .py_1()
                            .child("前往工作台")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journey = gui_journey::Journey::Workbench;
                                cx.notify();
                            })),
                    )
                    .when(self.project.original_baseline.is_some(), |r| {
                        r.child(
                            div()
                                .id("journey_save")
                                .cursor_pointer()
                                .py_1()
                                .child(if pending > 0 {
                                    "選看未確認的句子"
                                } else {
                                    "查看集中終審"
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.action("export", cx))),
                        )
                    }),
            )
            .child(self.ass_button("journey_ass", cx))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6b584e))
                    .child("想保留編輯紀錄，請在換檔前按「儲存進度」。"),
            )
            .when(!self.status.is_empty(), |v| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x806858))
                        .child(self.status.clone()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn banner_shows_the_actual_filename_and_format() {
        assert_eq!(
            file_label("/tmp/標題.2.zh-TW.srt"),
            ("標題.2.zh-TW.srt", "SRT")
        );
        assert_eq!(file_label("字幕.ASS"), ("字幕.ASS", "ASS"));
    }
}
