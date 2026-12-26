use super::*;
use gpui::FontWeight;

fn toggle_tip(current: Option<&'static str>, id: &'static str) -> Option<&'static str> {
    if current == Some(id) {
        None
    } else {
        Some(id)
    }
}

fn select_version(project: &mut Project, busy: bool, version: u8) -> bool {
    if busy
        || version != 11
        || (project.settings.advanced.review_version() == version
            && project.settings.advanced.v11.quality == 0)
    {
        return false;
    }
    select_gui_review(project, version);
    project.settings.advanced.v11.quality = 0;
    true
}

impl Studio {
    pub(super) fn settings_help(
        &self,
        id: &'static str,
        label: &'static str,
        detail: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.settings_tip == Some(id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div().flex().items_center().gap_2().child(label).child(
                    div()
                        .id(gpui::SharedString::from(format!("settings_help_{id}")))
                        .cursor_pointer()
                        .px_2()
                        .rounded_md()
                        .bg(rgb(0xf4e6d5))
                        .text_color(rgb(0x713f2d))
                        .child(if open { "? 收起" } else { "?" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings_tip = toggle_tip(this.settings_tip, id);
                            #[cfg(test)]
                            if smoke_endpoint().is_some() {
                                eprintln!(
                                    "SMOKE_SETTINGS_HELP {id} {}",
                                    this.settings_tip.is_some()
                                );
                            }
                            cx.notify();
                        })),
                ),
            )
            .when(open, |view| {
                view.child(div().text_sm().text_color(rgb(0x60483b)).child(detail))
            })
    }
    pub(super) fn version_choices(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.cancel.is_some() || self.starting;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(
                [(11u8, "第十一版 智慧審校", "重點查疑難句")]
                    .into_iter()
                    .map(|(version, label, detail)| {
                        let selected = self.project.settings.advanced.review_version() == version;
                        div()
                            .id(("journey_version", version as usize))
                            .when(!busy, |choice| {
                                choice
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(0xffd9b5)))
                            })
                            .px_2()
                            .py_1()
                            .text_sm()
                            .rounded_md()
                            .bg(rgb(if busy {
                                0xeee7df
                            } else if selected {
                                0xffe7cd
                            } else {
                                0xfaf3e7
                            }))
                            .text_color(rgb(if busy {
                                0x6b584e
                            } else if selected {
                                0x92361f
                            } else {
                                0x432d26
                            }))
                            .when(selected, |choice| choice.font_weight(FontWeight::BOLD))
                            .child(format!(
                                "{}  {} · {}",
                                if selected { "●" } else { "○" },
                                label,
                                detail
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let previous = this.project.clone();
                                if select_version(
                                    &mut this.project,
                                    this.cancel.is_some() || this.starting,
                                    version,
                                ) {
                                    this.undo = Some(previous);
                                    this.restore_review();
                                    this.revision += 1;
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!("SMOKE_JOURNEY_VERSION {version}");
                                    }
                                    cx.notify();
                                }
                            }))
                    }),
            )
            .when(self.project.settings.advanced.v11.quality > 0, |view| {
                view.child(
                    div()
                        .text_sm()
                        .child("此進度使用舊版故事校訂；選擇上方流程可切換。"),
                )
            })
            .when(busy, |view| {
                view.child(div().text_sm().child("工作進行中，請先停止再切換"))
            })
    }

    pub(super) fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.cancel.is_some() || self.starting;
        let tuning = &self.project.settings.advanced.tuning;
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family("Noto Sans CJK TC")
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(64.))
                    .bg(rgb(0xfffdf9))
                    .border_b_1()
                    .border_color(rgb(0xead9c8))
                    .px_6()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(crate::gui_journey::crew_logo())
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("字幕小隊 · 設定"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window),
                    )
                    .child(
                        div()
                            .id("settings_close")
                            .cursor_pointer()
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xad452a))
                            .text_color(rgb(0xffffff))
                            .child("完成，返回")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_settings = false;
                                this.show_tuning = false;
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() && this.project.settings.advanced.hybrid_draft {
                                    this.start(false, cx);
                                }
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_JOURNEY_SETTINGS close");
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("settings_scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .child(
                        div()
                            .max_w(px(850.))
                            .mx_auto()
                            .p_6()
                            .rounded_2xl()
                            .bg(rgb(0xfffdf9))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child("翻譯與審校"),
                            )
                            .child(self.version_choices(cx))
                            .when(!self.project.settings.advanced.hybrid_draft, |view| view
                            .child(self.settings_help("quality", "內建初譯品質", "決定初譯處理方式；先選標準即可。例如趕時間可選快速，想多做處理可選完整。", cx))
                            .child(
                                div().flex().flex_wrap().gap_2().children(
                                    [
                                        (Mode::Quick, "快速"),
                                        (Mode::Standard, "標準"),
                                        (Mode::Full, "完整"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(
                                        |(index, (mode, label))| {
                                            div()
                                                .id(("settings_quality", index))
                                                .cursor_pointer()
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(
                                                    if self
                                                        .project
                                                        .settings
                                                        .advanced
                                                        .translation_mode
                                                        .unwrap_or(
                                                            self.project.settings.advanced.mode,
                                                        )
                                                        == mode
                                                    {
                                                        0xffe7cd
                                                    } else {
                                                        0xfaf3e7
                                                    },
                                                ))
                                                .child(label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.cancel.is_none() && !this.starting {
                                                        this.undo = Some(this.project.clone());
                                                        this.project
                                                            .settings
                                                            .advanced
                                                            .translation_mode = Some(mode);
                                                        this.revision += 1;
                                                        this.restore_review();
                                                        cx.notify();
                                                    }
                                                }))
                                        },
                                    ),
                                ),
                            ))
                            .when(self.project.settings.advanced.hybrid_draft, |view| view.child(div().text_sm().child("原版混合初翻固定使用本機 127.0.0.1:8080，溫度 0.2；內建初譯品質選項不適用。")))
                            .child(self.settings_help("model", "模型與參數", "先填服務網址和模型名稱；使用本機服務可選「使用本機模型」。例如網址 http://127.0.0.1:8080，模型名稱請照服務顯示填寫。需要金鑰時會另開隱藏輸入視窗。", cx))
                            .child(
                                div().flex().flex_wrap().gap_2().children(
                                    [
                                        ("settings", "設定服務網址與模型"),
                                        ("local", "使用本機模型"),
                                    ]
                                    .into_iter()
                                    .map(|(id, label)| {
                                        div()
                                            .id(id)
                                            .cursor_pointer()
                                            .px_3()
                                            .py_2()
                                            .rounded_md()
                                            .bg(rgb(0xfaf3e7))
                                            .child(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.cancel.is_none() && !this.starting {
                                                    this.action(id, cx);
                                                }
                                            }))
                                    }),
                                ),
                            )
                            .child(div().text_sm().child(format!(
                                "目前模型：{}",
                                if self.project.settings.model.is_empty() {
                                    "尚未設定"
                                } else {
                                    &self.project.settings.model
                                }
                            )))
                            .child(
                                div()
                                    .id("settings_advanced_toggle")
                                    .cursor_pointer()
                                    .text_color(rgb(0xad452a))
                                    .child(if self.show_tuning {
                                        "進階設定 ▴"
                                    } else {
                                        "進階設定 ▾"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_tuning = !this.show_tuning;
                                        cx.notify();
                                    })),
                            )
                            .when(self.show_tuning, |view| {
                                view.child(
                                    div().flex().flex_col().gap_2()
                                        .child(self.settings_help("engine", "初翻引擎", "選擇產生初稿的程式。例如一般使用字幕小隊；混合初翻需先安裝原版並啟動本機服務。", cx))
                                        .children([(false, "字幕小隊"), (true, "原版 llm-subtrans 混合初翻")].into_iter().map(|(hybrid, label)| {
                                            div().id(("settings_hybrid_draft", hybrid as usize))
                                                .cursor_pointer().px_3().py_1().rounded_md()
                                                .bg(rgb(if self.project.settings.advanced.hybrid_draft == hybrid { 0xffe7cd } else { 0xfaf3e7 }))
                                                .child(label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.cancel.is_none() && !this.starting && this.project.settings.advanced.hybrid_draft != hybrid {
                                                        this.undo = Some(this.project.clone());
                                                        this.project.settings.advanced.hybrid_draft = hybrid;
                                                        #[cfg(test)]
                                                        if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() {
                                                            eprintln!("SMOKE_HYBRID_SELECTED {hybrid}");
                                                        }
                                                        this.revision += 1;
                                                        this.restore_review();
                                                        cx.notify();
                                                    }
                                                }))
                                        }))
                                        .child(div().text_sm().child(if subtitle_crew::hybrid::available() {
                                            "混合初翻固定使用無憑證的本機 127.0.0.1:8080、溫度 0.2；失敗時停止，不會自動切回。"
                                        } else {
                                            "找不到原版程式；請先安裝，或以 SUBTRANS_CMD 指定執行檔的絕對路徑。"
                                        }))
                                ).child(
                                    div().flex().flex_col().gap_2().child(self.settings_help("advanced", "進階參數與設定檔", "進階參數可調整詳細設定；匯出設定可備份，匯入可套用先前設定。例如先匯出備份，再嘗試調整。", cx)).child(div().flex().flex_wrap().gap_2().children(
                                        [
                                            ("advanced", "進階參數"),
                                            ("advanced_import", "匯入設定"),
                                            ("advanced_export", "匯出設定"),
                                        ]
                                        .into_iter()
                                        .map(
                                            |(id, label)| {
                                                div()
                                                    .id(id)
                                                    .cursor_pointer()
                                                    .px_3()
                                                    .py_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xfaf3e7))
                                                    .child(label)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if this.cancel.is_none() && !this.starting {
                                                            this.action(id, cx);
                                                        }
                                                    }))
                                            },
                                        ),
                                    )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(self.settings_help("temperature", if self.project.settings.advanced.hybrid_draft { "審校模型溫度" } else { "溫度" }, "控制模型回答的隨機程度；不確定時選預設。例如 0.2 較穩定，較高數值可能產生更多變化。", cx))
                                        .children(
                                            [
                                                ("預設", None),
                                                ("0", Some(0.0)),
                                                ("0.2", Some(0.2)),
                                                ("0.6", Some(0.6)),
                                                ("1", Some(1.0)),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(
                                                |(i, (label, value))| {
                                                    div()
                                                        .id(("settings_temperature", i))
                                                        .cursor_pointer()
                                                        .px_3()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(if tuning.temperature == value {
                                                            0xffe7cd
                                                        } else {
                                                            0xfaf3e7
                                                        }))
                                                        .child(label)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if this.change_tuning(|t| {
                                                                    t.temperature = value
                                                                }) {
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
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
                                        .child(self.settings_help("thinking", "思考強度", "調整支援此功能的模型思考量；不確定時選自動。例如選高可能花較多時間，實際效果依模型而定。", cx))
                                        .children(
                                            [
                                                ("自動", None, None),
                                                ("關閉", Some(false), None),
                                                ("低", Some(true), Some("low")),
                                                ("中", Some(true), Some("medium")),
                                                ("高", Some(true), Some("high")),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(
                                                |(i, (label, thinking, effort))| {
                                                    div()
                                                        .id(("settings_thinking", i))
                                                        .cursor_pointer()
                                                        .px_3()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(
                                                            if tuning.thinking == thinking
                                                                && tuning.effort.as_deref()
                                                                    == effort
                                                            {
                                                                0xffe7cd
                                                            } else {
                                                                0xfaf3e7
                                                            },
                                                        ))
                                                        .child(label)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if this.change_tuning(|t| {
                                                                    t.thinking = thinking;
                                                                    t.effort =
                                                                        effort.map(str::to_string);
                                                                }) {
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                },
                                            ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(self.settings_help("concurrency", "智慧審校並行數", "同時送出幾組審校；例如選 2 可同時處理兩組，但服務負擔較高。遇到資源不足可改回 1。", cx))
                                        .children([1usize, 2].into_iter().map(|n| {
                                            div()
                                                .id(("settings_concurrency", n))
                                                .cursor_pointer()
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(
                                                    if self
                                                        .project
                                                        .settings
                                                        .advanced
                                                        .smart_concurrency
                                                        == n
                                                    {
                                                        0xffe7cd
                                                    } else {
                                                        0xfaf3e7
                                                    },
                                                ))
                                                .child(n.to_string())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.cancel.is_none() && !this.starting {
                                                        this.project
                                                            .settings
                                                            .advanced
                                                            .smart_concurrency = n;
                                                        this.revision += 1;
                                                        cx.notify();
                                                    }
                                                }))
                                        })),
                                )
                            })
                            .when(busy, |view| {
                                view.child(div().text_sm().child("工作進行中，設定暫時無法修改。"))
                            })
                            .child(self.settings_help("progress", "工作進度", "儲存進度可保留目前工作，下次用開啟進度接續。例如翻譯到一半先存檔，之後再開啟。", cx))
                            .child(
                                div().flex().flex_wrap().gap_2().children(
                                    [("open", "開啟進度"), ("save", "儲存進度")]
                                        .into_iter()
                                        .map(|(id, label)| {
                                            div()
                                                .id(id)
                                                .cursor_pointer()
                                                .px_3()
                                                .py_2()
                                                .rounded_md()
                                                .bg(rgb(0xfaf3e7))
                                                .child(label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.action(id, cx)
                                                }))
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .id("settings_workbench")
                                    .cursor_pointer()
                                    .text_color(rgb(0xad452a))
                                    .child("開啟專業編輯 ›")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_settings = false;
                                        this.show_tuning = false;
                                        this.journey = gui_journey::Journey::Workbench;
                                        cx.notify();
                                    })),
                            )
                            .child(div().text_sm().child(self.status.clone())),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn help_toggles_and_switches_without_changing_settings() {
        assert_eq!(toggle_tip(None, "model"), Some("model"));
        assert_eq!(toggle_tip(Some("model"), "model"), None);
        assert_eq!(
            toggle_tip(Some("model"), "temperature"),
            Some("temperature")
        );
    }

    #[test]
    fn version_switch_is_guarded_and_keeps_subtitles() {
        let mut project = new_gui_project();
        project.cues.push(Default::default());
        project.settings.advanced.select_review(9);
        assert!(!select_version(&mut project, true, 11));
        assert_eq!(project.settings.advanced.review_version(), 9);
        assert!(select_version(&mut project, false, 11));
        assert_eq!(project.cues.len(), 1);
        assert!(!select_version(&mut project, false, 11));
        assert!(!select_version(&mut project, false, 9));
        project.settings.advanced.v11.quality = 1;
        assert!(!select_version(&mut project, false, 10));
        assert!(select_version(&mut project, false, 11));
        assert_eq!(project.settings.advanced.v11.quality, 0);
    }
}
