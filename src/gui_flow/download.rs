use super::*;
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Downloads {
    copies: RefCell<copies::Copies>,
    hint: Cell<Option<(usize, Instant)>>,
    dialog: Option<Download>,
}

struct Download {
    station: usize,
    text: Arc<str>,
    includes_current: bool,
    saving: bool,
    result: Option<Result<String, String>>,
}

impl Flow {
    pub(crate) fn record_export(&mut self, text: Option<String>) {
        self.export_details = false;
        self.message_open = false;
        self.downloads.copies.get_mut().record_export(text);
    }
}

impl Studio {
    pub(super) fn stage_downloads(
        &self,
        mut strip: Div,
        completed: [bool; 7],
        loading: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if loading || self.no_file {
            return strip;
        }
        let downloads = &self.flow.downloads;
        let mut copies = downloads.copies.borrow_mut();
        let before = std::array::from_fn::<_, 7, _>(|i| copies.get(i).is_some());
        copies.observe(&self.project, completed);
        let mut new = None;
        for i in 2..7 {
            if !completed[i] || copies.get(i).is_none() {
                continue;
            }
            if !before[i] && new.is_none() {
                new = Some(i);
            }
            strip = strip.child(
                div()
                    .absolute()
                    .left(gpui::relative(gui_cat::station_center(i)))
                    .top(px(0.))
                    .child(
                        div()
                            .id(("download_stage", i))
                            .absolute()
                            .left(px(12.))
                            .top(px(0.))
                            .tab_index(0)
                            .size(px(24.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(0xfffdf9))
                            .bg(rgb(0x126250))
                            .text_color(rgb(0xffffff))
                            .text_center()
                            .text_size(px(17.))
                            .line_height(px(21.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .cursor_pointer()
                            .block_mouse_except_scroll()
                            .hover(|d| d.bg(rgb(0xad452a)))
                            .focus_visible(|d| d.bg(rgb(0xad452a)))
                            .child("↓")
                            .child(
                                div()
                                    .absolute()
                                    .left(px(6.))
                                    .bottom(px(3.))
                                    .w(px(10.))
                                    .h(px(1.5))
                                    .bg(rgb(0xffffff)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.open_download(i, cx);
                            }))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.open_download(i, cx);
                                }
                            })),
                    ),
            );
        }
        if let Some(i) = new {
            let hint = Some((i, Instant::now()));
            downloads.hint.set(hint);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.flow.downloads.hint.get() == hint {
                        this.flow.downloads.hint.set(None);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if let Some((i, _)) = downloads
            .hint
            .get()
            .filter(|(i, _)| completed[*i] && copies.get(*i).is_some())
        {
            let name = match i {
                2 if copies.initial_uses_current() => "草稿",
                4 => "全檢",
                5 => "終審",
                6 => "副本",
                _ => copies::NAMES[i],
            };
            strip = strip.child(
                div()
                    .absolute()
                    .left(gpui::relative(gui_cat::station_center(i)))
                    .top(px(52.))
                    .child(
                        div()
                            .absolute()
                            .left(px(-35.))
                            .w(px(70.))
                            .h(px(17.))
                            .bg(rgb(0x126250))
                            .rounded_md()
                            .text_color(rgb(0xffffff))
                            .text_size(px(11.))
                            .text_center()
                            .line_height(px(17.))
                            .child(format!("{name}可下載")),
                    ),
            );
        }
        strip
    }

    fn open_download(&mut self, station: usize, cx: &mut Context<Self>) {
        let d = &mut self.flow.downloads;
        let copies = d.copies.get_mut();
        let Some(text) = copies.get(station) else {
            return;
        };
        d.hint.set(None);
        d.dialog = Some(Download {
            station,
            text,
            includes_current: station == 2 && copies.initial_uses_current(),
            saving: false,
            result: None,
        });
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_STAGE_OPEN {}", station + 1);
        }
        cx.notify();
    }

    fn save_download(&mut self, cx: &mut Context<Self>) {
        let source = self.quick_export_source().map(Path::to_owned);
        let Some(d) = self.flow.downloads.dialog.as_mut() else {
            return;
        };
        if d.saving || matches!(d.result, Some(Ok(_))) {
            return;
        }
        d.saving = true;
        let station = d.station;
        let text = d.text.clone();
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            if let Some(source) = source {
                return Some(copies::save(&source, station, &text));
            }
            let filename = format!("--filename={}.zh-TW.srt", copies::NAMES[station]);
            let path = dialog(&[
                "--file-selection",
                "--save",
                "--title=另存階段字幕",
                &filename,
            ])?;
            Some(write_new(&path, text.as_bytes()).map(|()| path))
        });
        let active = d.text.clone();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(d) = this.flow.downloads.dialog.as_mut() else {
                    return;
                };
                if !Arc::ptr_eq(&active, &d.text) {
                    return;
                }
                d.saving = false;
                #[cfg(test)]
                if smoke_endpoint().is_some() && matches!(result, Some(Ok(_))) {
                    eprintln!("SMOKE_STAGE_SAVED {}", station + 1);
                }
                d.result = result;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn download_overlay(&self, page: Div, cx: &mut Context<Self>) -> Div {
        let Some(d) = &self.flow.downloads.dialog else {
            return page;
        };
        let name = if d.station == 6 {
            "已匯出的"
        } else if d.includes_current {
            "第 3 站草稿"
        } else {
            copies::NAMES[d.station]
        };
        let saved = matches!(d.result, Some(Ok(_)));
        let title = if saved {
            format!("已儲存{name}字幕")
        } else {
            format!("下載{name}字幕？")
        };
        let detail = match &d.result {
            Some(Ok(path)) => path.clone(),
            Some(Err(error)) => format!("無法儲存，請再試一次。{error}"),
            None if d.includes_current => "缺少初譯紀錄或已鎖定的句子會保留當時的譯文。".into(),
            None if d.station == 2 => "初譯還沒完整審校。下載副本不會中斷審校。".into(),
            None if d.station == 6 => "再存一份已正式匯出的 SRT，內容和上次匯出相同。".into(),
            None => format!("這是第 {} 站完成時的版本，不含後續修改。", d.station + 1),
        };
        let close = |this: &mut Studio, cx: &mut Context<Studio>| {
            this.flow.downloads.dialog = None;
            cx.notify();
        };
        div()
            .relative()
            .size_full()
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                cx.stop_propagation();
                if this.flow.downloads.dialog.as_ref().is_none_or(|d| d.saving) {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => close(this, cx),
                    "enter" if saved => close(this, cx),
                    "enter" => this.save_download(cx),
                    _ => {}
                }
            }))
            .child(page)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(gpui::rgba(0x30201555))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(420.))
                            .rounded_2xl()
                            .bg(rgb(0xfffdf9))
                            .text_color(rgb(0x432d26))
                            .font_family(UI_FONT)
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(gui_cat::station_character(
                                        d.station,
                                        px(54.),
                                        Motion::Still,
                                    ))
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .child(title),
                                    ),
                            )
                            .child(
                                div()
                                    .id("stage_download_detail")
                                    .max_h(px(130.))
                                    .overflow_y_scroll()
                                    .text_sm()
                                    .child(detail),
                            )
                            .when(!saved, |panel| {
                                panel.child(div().text_sm().text_color(rgb(0x6b584e)).child(
                                    if self.quick_export_source().is_none() {
                                        "請選擇存放位置。下載副本不會中斷工作。"
                                    } else if self.progress_file.is_some() {
                                        "存到進度檔旁，遇到同名檔會自動加編號。"
                                    } else {
                                        "存到原檔旁，遇到同名檔會自動加編號。"
                                    },
                                ))
                            })
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .items_center()
                                    .gap_3()
                                    .when(!d.saving, |row| {
                                        row.child(
                                            div()
                                                .id("stage_cancel")
                                                .cursor_pointer()
                                                .px_3()
                                                .py_2()
                                                .rounded_md()
                                                .bg(rgb(0xf4ebde))
                                                .child(if saved {
                                                    "關閉"
                                                } else {
                                                    "取消（Esc）"
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    close(this, cx)
                                                })),
                                        )
                                    })
                                    .when(!saved, |row| {
                                        row.child(
                                            div()
                                                .id("stage_save")
                                                .cursor_pointer()
                                                .px_4()
                                                .py_2()
                                                .rounded_md()
                                                .bg(rgb(0x126250))
                                                .text_color(rgb(0xffffff))
                                                .child(if d.saving {
                                                    "儲存中…"
                                                } else {
                                                    "下載 SRT"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_download(cx)
                                                })),
                                        )
                                    }),
                            ),
                    ),
            )
    }
}
