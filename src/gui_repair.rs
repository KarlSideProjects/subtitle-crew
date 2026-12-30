use super::*;
use gpui::FontWeight;

fn repair_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(0xe1cbb6))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

impl Studio {
    pub(super) fn repair_visible(&self) -> bool {
        !self.no_file
            && self.journey == gui_journey::Journey::Working
            && (!self.project.repair_ids.is_empty()
                || (self.cancel.is_some()
                    && matches!(self.flow.translating, Some("補譯未翻句" | "再次補譯未翻句"))))
    }

    pub(super) fn repair_summary(&self, pending: usize, cx: &mut Context<Self>) -> Div {
        let total = self.project.cues.len();
        let translated = total.saturating_sub(pending);
        let fraction = translated as f32 / total.max(1) as f32;
        let progress =
            ((fraction * 1000.).round() as usize).min(if pending > 0 { 999 } else { 1000 });
        let running = self.starting || self.cancel.is_some();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let editing = self.inline_editor.is_some();
        let remaining = self
            .project
            .cues
            .iter()
            .filter(|cue| !cue.locked && cue.translation.trim().is_empty())
            .count();
        let done = self.repair_ready() && !running;
        let color = if done { 0x185744 } else { 0x96391f };
        let (status, title) = if stopping {
            ("正在取消", "正在停止補翻".into())
        } else if running {
            ("AI 補翻中", format!("正在補翻 · 剩 {remaining} 句"))
        } else if done {
            if pending == 0 {
                ("字幕已補齊", "字幕都補齊了".into())
            } else {
                ("可編輯字幕已補齊", "可以繼續審校".into())
            }
        } else if self.flow.stopped {
            ("已取消，進度已保留", format!("還有 {remaining} 句需要補翻"))
        } else if self.flow.error.is_some() {
            ("系統錯誤", format!("還有 {remaining} 句需要補翻"))
        } else {
            ("需要補翻", format!("還有 {remaining} 句需要補翻"))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(color))
                    .child(format!("●  {status}")),
            )
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child(title))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_sm()
                    .child(format!("已翻 {translated} / {total} 句"))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(color))
                            .child(format!("{}.{}%", progress / 10, progress % 10)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(7.))
                    .rounded_full()
                    .bg(rgb(0xf1e1d0))
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(fraction))
                            .rounded_full()
                            .bg(rgb(0x438970)),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x6b584e))
                    .child(if stopping {
                        "已完成的譯文會保留。"
                    } else if running {
                        "已寫入的譯文會即時更新在右欄。"
                    } else if done && pending > 0 {
                        "鎖定的空白句會保留。"
                    } else if done {
                        "先看右欄補上的譯文，準備好就可以繼續審校。"
                    } else {
                        "可以請 AI 再翻一次，或自己輸入譯文。已翻好的句子會保留。"
                    }),
            )
            .children(self.flow.error.as_ref().filter(|_| !running).map(|reason| {
                div()
                    .text_sm()
                    .text_color(rgb(0xa65e16))
                    .child(reason.clone())
            }))
            .when(!self.status.is_empty() && editing, |panel| {
                panel.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xa65e16))
                        .child(self.status.clone()),
                )
            })
            .when(running, |panel| {
                panel.child(gui_pages::preview_smoke_control(
                    repair_button(
                        "journey_pause",
                        if stopping {
                            "正在取消…"
                        } else {
                            "取消任務"
                        },
                    )
                    .text_center()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(cancel) = &this.cancel {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        cx.notify();
                    })),
                    "cancel",
                ))
            })
            .when(!running && !editing, |panel| {
                panel
                    .child(
                        repair_button(
                            "journey_resume",
                            if done {
                                "繼續審校".into()
                            } else {
                                format!("AI 補翻剩下 {remaining} 句")
                            },
                        )
                        .py_3()
                        .text_center()
                        .bg(rgb(color))
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if done {
                                this.repair_continue(cx);
                            } else {
                                this.repair_retry(None, cx);
                            }
                        })),
                    )
                    .when(!done, |panel| {
                        panel.child(
                            div()
                                .text_sm()
                                .text_center()
                                .text_color(rgb(0x6b584e))
                                .child("補齊後就能繼續審校"),
                        )
                    })
            })
    }

    pub(super) fn repair_list(
        &self,
        pending: usize,
        issues: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let running = self.starting || self.cancel.is_some();
        let remaining = self
            .project
            .cues
            .iter()
            .filter(|cue| !cue.locked && cue.translation.trim().is_empty())
            .count();
        let done = self.repair_ready() && !running;
        let ids: std::collections::HashSet<_> = self.project.repair_ids.iter().copied().collect();
        const PAGE_SIZE: usize = 24;
        let rows: Vec<_> = self
            .project
            .cues
            .iter()
            .enumerate()
            .filter(|(_, cue)| ids.contains(&cue.id) || cue.translation.trim().is_empty())
            .collect();
        let page_count = rows.len().div_ceil(PAGE_SIZE);
        let page = self.flow.repair_page.min(page_count.saturating_sub(1));
        div()
            .id("repair_list")
            .h_full()
            .overflow_y_scroll()
            .rounded_2xl()
            .border_1()
            .border_color(rgb(0xead9c8))
            .bg(rgb(0xfffdf9))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.repair_route(pending, issues))
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0xead9c8))
                    .flex_shrink_0()
                    .child(
                        div()
                            .rounded_lg()
                            .bg(rgb(0xfaf3e7))
                            .p_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_lg().font_weight(FontWeight::BOLD).child(
                                if running {
                                    "AI 正在補翻"
                                } else if done {
                                    "補翻完成"
                                } else {
                                    "補翻清單"
                                },
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(if done { 0x185744 } else { 0x96391f }))
                                    .child(if done {
                                        "已補齊".into()
                                    } else {
                                        format!("待補翻 {remaining} 句")
                                    }),
                            ),
                    )
                    .when(page_count > 1, |list| {
                        list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .p_2()
                                .text_sm()
                                .when(page > 0 && self.inline_editor.is_none(), |row| {
                                    row.child(repair_button("repair_prev", "上一頁").on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.flow.repair_page = page - 1;
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .child(format!("第 {} / {page_count} 頁", page + 1))
                                .when(
                                    page + 1 < page_count && self.inline_editor.is_none(),
                                    |row| {
                                        row.child(repair_button("repair_next", "下一頁").on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.flow.repair_page = page + 1;
                                                cx.notify();
                                            }),
                                        ))
                                    },
                                ),
                        )
                    })
                    .children(
                        rows.into_iter()
                            .skip(page * PAGE_SIZE)
                            .take(PAGE_SIZE)
                            .map(|(index, cue)| self.repair_row(index, cue, running, cx)),
                    ),
            )
    }

    fn repair_row(
        &self,
        index: usize,
        cue: &subtitle_crew::model::Cue,
        running: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = cue.id;
        let translated = !cue.translation.trim().is_empty();
        let editor = self
            .inline_editor
            .as_ref()
            .filter(|editor| editor.repair_target.is_some_and(|(target, _)| target == id));
        let expanded = self.repair_context == Some(id);
        let actionable = !running && self.inline_editor.is_none() && !translated && !cue.locked;
        div()
            .border_t_1()
            .border_color(rgb(0xead9c8))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(rgb(0x6b584e))
                    .child(format!(
                        "#{id}   {} – {}",
                        srt::format_time(cue.start_ms),
                        srt::format_time(cue.end_ms)
                    ))
                    .child(
                        div()
                            .text_color(rgb(if translated { 0x185744 } else { 0x96391f }))
                            .child(
                                if translated && self.project.series.manual_cues.contains(&id) {
                                    "已手動確認"
                                } else if translated {
                                    "已補齊"
                                } else if editor.is_some() {
                                    "手動草稿"
                                } else if cue.locked {
                                    "已鎖定"
                                } else if running && self.repair_active.contains(&id) {
                                    "本次補翻"
                                } else if running {
                                    "等待補翻"
                                } else {
                                    "待補翻"
                                },
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(subtitle_crew::v11::without_tags(&cue.original)),
                    )
                    .when(actionable || editor.is_some(), |row| {
                        row.child(
                            repair_button(
                                ("repair_context", id),
                                if expanded {
                                    "上下文 ▴"
                                } else {
                                    "上下文 ▾"
                                },
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.repair_context = (!expanded).then_some(id);
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!("SMOKE_REPAIR_CONTEXT {id}");
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .when(actionable, |row| {
                            row.child(repair_button(("repair_retry", id), "AI 重翻").on_click(
                                cx.listener(move |this, _, _, cx| this.repair_retry(Some(id), cx)),
                            ))
                            .child(
                                repair_button(("repair_edit", id), "手動輸入")
                                    .text_color(rgb(0x96391f))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected = index;
                                        this.repair_context = Some(id);
                                        this.open_editor("edit", cx);
                                    })),
                            )
                        })
                    }),
            )
            .when(expanded, |row| {
                row.child(
                    div()
                        .rounded_md()
                        .bg(rgb(0xfaf3e7))
                        .p_2()
                        .text_sm()
                        .text_color(rgb(0x6b584e))
                        .children(
                            [
                                ("前一句", index.checked_sub(1)),
                                ("後一句", Some(index + 1)),
                            ]
                            .into_iter()
                            .map(|(label, neighbor)| {
                                div().child(format!(
                                    "{label}   {}",
                                    neighbor
                                        .and_then(|neighbor| self.project.cues.get(neighbor))
                                        .map_or_else(
                                            || "無".into(),
                                            |cue| subtitle_crew::v11::without_tags(&cue.original)
                                        )
                                ))
                            }),
                        ),
                )
            })
            .when(translated, |row| {
                row.child(
                    div()
                        .text_color(rgb(0x185744))
                        .child(subtitle_crew::v11::without_tags(&cue.translation)),
                )
            })
            .when_some(editor, |row, editor| {
                row.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("繁中譯文"),
                )
                .child(editor.first.clone())
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(repair_button(("repair_cancel_edit", id), "取消").on_click(
                            cx.listener(move |this, _, _, cx| this.repair_cancel_edit(id, cx)),
                        ))
                        .child(
                            repair_button(("repair_save_edit", id), "確認譯文")
                                .bg(rgb(0x96391f))
                                .text_color(rgb(0xffffff))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.repair_save_edit(id, cx)
                                    }),
                                ),
                        ),
                )
            })
    }

    pub(super) fn repair_cancel_edit(&mut self, _id: usize, cx: &mut Context<Self>) {
        self.close_repair_editor(cx);
        #[cfg(test)]
        if self.inline_editor.is_none() && smoke_endpoint().is_some() {
            eprintln!("SMOKE_REPAIR_CANCEL_EDIT {_id}");
        }
        cx.notify();
    }

    pub(super) fn repair_save_edit(&mut self, _id: usize, cx: &mut Context<Self>) {
        self.save_editor(cx);
        #[cfg(test)]
        if self.inline_editor.is_none() && smoke_endpoint().is_some() {
            eprintln!("SMOKE_REPAIR_SAVE_EDIT {_id}");
        }
    }
}
