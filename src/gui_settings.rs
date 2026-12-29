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

struct SamplingControl {
    name: &'static str,
    title: &'static str,
    help: &'static str,
    presets: [f64; 3],
    min: f64,
    max: f64,
    value: Option<f64>,
    set: fn(&mut ModelTuning, Option<f64>),
}

fn tuning_step(value: f64, delta: f64, min: f64, max: f64) -> f64 {
    (((value + delta) * 100.).round() / 100.).clamp(min, max)
}

fn tuning_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    active: bool,
    change: impl Fn(&mut ModelTuning) + Copy + 'static,
    cx: &mut Context<Studio>,
) -> Stateful<Div> {
    let apply = move |this: &mut Studio, cx: &mut Context<Studio>| {
        if this.change_tuning(change) {
            cx.notify();
        }
    };
    div()
        .id(id)
        .tab_index(0)
        .cursor_pointer()
        .px_2()
        .py_1()
        .rounded_md()
        .whitespace_nowrap()
        .bg(rgb(if active { 0xad452a } else { 0xf4e6d5 }))
        .text_color(rgb(if active { 0xffffff } else { 0x5c382d }))
        .hover(|b| b.bg(rgb(if active { 0x92361f } else { 0xffd6ab })))
        .focus_visible(|b| b.bg(rgb(0x126250)).text_color(rgb(0xffffff)))
        .child(label.into())
        .on_click(cx.listener(move |this, _, _, cx| apply(this, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if !event.keystroke.modifiers.modified()
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                apply(this, cx);
                cx.stop_propagation();
            }
        }))
}

impl Studio {
    pub(super) fn model_controls(&self, cx: &mut Context<Self>) -> Div {
        let tuning = self.current_tuning();
        let hint = |text| div().text_color(rgb(0x6b584e)).child(text);
        let row = || div().flex().items_center().flex_wrap().gap_1();
        let mut thinking = row();
        for (i, (label, enabled)) in [("自動", None), ("關閉", Some(false)), ("開啟", Some(true))]
            .into_iter()
            .enumerate()
        {
            thinking = thinking.child(tuning_button(
                ("settings_thinking", i),
                label,
                tuning.thinking == enabled,
                move |t| {
                    t.thinking = enabled;
                    if enabled != Some(true) {
                        t.effort = None;
                    }
                },
                cx,
            ));
        }
        if tuning.thinking == Some(true) {
            let mut effort = row().child("強度");
            for (i, (label, value)) in [
                ("預設", None),
                ("低", Some("low")),
                ("中", Some("medium")),
                ("高", Some("high")),
            ]
            .into_iter()
            .enumerate()
            {
                effort = effort.child(tuning_button(
                    ("settings_effort", i),
                    label,
                    tuning.effort.as_deref() == value,
                    move |t| t.effort = value.map(str::to_owned),
                    cx,
                ));
            }
            thinking = thinking.child(effort);
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(rgb(0xfffdf9))
            .text_sm()
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window)
                            .child("模型參數"),
                    )
                    .child(tuning_button(
                        "reset_tuning",
                        "還原全部預設",
                        false,
                        |t| *t = ModelTuning::default(),
                        cx,
                    )),
            )
            .child(hint(
                "智慧審校各角色的溫度可分別設定。混合初翻使用固定設定，不受這裡的調整影響。",
            ))
            .child(
                row()
                    .justify_between()
                    .child(row().child(div().font_weight(FontWeight::BOLD).child("思考模式")).child(hint("reasoning_effort")))
                    .child(thinking),
            )
            .child(hint(
                "自動由程式決定。關閉可減少等待。開啟後，強度越高，模型通常思考越久。部分模型不支援。",
            ));
        for option in [
            SamplingControl {
                name: "temperature",
                title: "溫度",
                help: "低時用字較一致，高時譯法較多變。翻字幕可先試 0.2。",
                presets: [0.2, 0.3, 0.6],
                min: 0.,
                max: 2.,
                value: tuning.temperature,
                set: |t, v| t.temperature = v,
            },
            SamplingControl {
                name: "top_p",
                title: "取樣範圍",
                help: "低時集中選常見的詞，高時保留更多選擇。建議先只調溫度或取樣範圍其中一項。",
                presets: [0.85, 0.9, 1.],
                min: 0.,
                max: 1.,
                value: tuning.top_p,
                set: |t, v| t.top_p = v,
            },
            SamplingControl {
                name: "presence_penalty",
                title: "重複用詞懲罰",
                help: "高時少用已出現過的詞，負值則鼓勵重用。太高可能讓人名和專有名詞不一致。",
                presets: [0., 0.05, 0.1],
                min: -2.,
                max: 2.,
                value: tuning.presence_penalty,
                set: |t, v| t.presence_penalty = v,
            },
            SamplingControl {
                name: "frequency_penalty",
                title: "重複次數懲罰",
                help: "高時越常出現的詞越不容易再用，負值則相反。太高可能省略刻意重複的台詞。",
                presets: [0., 0.05, 0.1],
                min: -2.,
                max: 2.,
                value: tuning.frequency_penalty,
                set: |t, v| t.frequency_penalty = v,
            },
        ] {
            let set = option.set;
            let mut choices = row();
            for (i, value) in std::iter::once(None)
                .chain(option.presets.map(Some))
                .enumerate()
            {
                choices = choices.child(tuning_button(
                    (option.name, i),
                    value.map_or_else(|| "預設".into(), |v| v.to_string()),
                    option.value == value,
                    move |t| set(t, value),
                    cx,
                ));
            }
            let mut adjust = row();
            for (i, (label, delta)) in [("−", -0.05), ("＋", 0.05)].into_iter().enumerate() {
                if i == 1 {
                    adjust = adjust.child(
                        div()
                            .min_w(px(54.))
                            .text_center()
                            .font_weight(FontWeight::BOLD)
                            .child(
                                option
                                    .value
                                    .map_or_else(|| "預設".into(), |v| v.to_string()),
                            ),
                    );
                }
                let next = tuning_step(
                    option.value.unwrap_or(option.presets[0]),
                    delta,
                    option.min,
                    option.max,
                );
                adjust = adjust.child(tuning_button(
                    (option.name, 4 + i),
                    label,
                    false,
                    move |t| set(t, Some(next)),
                    cx,
                ));
            }
            panel = panel.child(
                div()
                    .border_t_1()
                    .border_color(rgb(0xead9c8))
                    .pt_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        row()
                            .justify_between()
                            .child(
                                row()
                                    .child(div().font_weight(FontWeight::BOLD).child(option.title))
                                    .child(hint(option.name)),
                            )
                            .child(row().gap_3().child(choices).child(adjust)),
                    )
                    .child(hint(option.help)),
            );
        }
        panel
    }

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
                                    this.record_change(&previous, "切換審校方式");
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

    fn model_settings_blocker(&self) -> Option<&'static str> {
        if self
            .flow
            .dialog
            .is_some_and(|(_, task)| task == LOCAL_MODEL_QUERY)
        {
            Some("正在查詢本機模型…")
        } else if self.cancel.is_some() || self.starting {
            Some("工作進行中，設定暫時無法修改。")
        } else if self.flow.dialog.is_some() || self.series_panel.busy {
            Some("請等目前操作結束，再修改模型設定。")
        } else {
            None
        }
    }

    pub(super) fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let model_blocker = self.model_settings_blocker();
        let model_notice = self
            .settings_local_notice
            .as_ref()
            .filter(|(revision, _)| *revision == self.revision)
            .map(|(_, message)| message.as_str());
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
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
                    .when(!self.no_file, |row| {
                        row.child(div().id("settings_trial").cursor_pointer().mr_3().px_3().py_2()
                            .text_color(rgb(0xad452a)).child("試譯")
                            .on_click(cx.listener(|this, _, _, cx| this.open_trial(cx))))
                    })
                    .child(
                        div()
                            .id("settings_models")
                            .cursor_pointer()
                            .mr_3()
                            .px_3()
                            .py_2()
                            .text_color(rgb(0xad452a))
                            .child("AI 模型管理")
                            .on_click(cx.listener(|this, _, _, cx| this.open_models(cx))),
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
                                                        let previous = this.project.clone();
                                                        this.project
                                                            .settings
                                                            .advanced
                                                            .translation_mode = Some(mode);
                                                        this.record_change(&previous, "切換初譯方式");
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
                            .child(self.settings_help("model", "模型與參數", "填寫服務網址，例如 http://127.0.0.1:8080，就會自動查詢可用模型。你可以從清單選擇或手動填寫名稱。使用本機服務也可選「使用本機模型」。", cx))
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
                                            .px_3()
                                            .py_2()
                                            .rounded_md()
                                            .bg(rgb(0xfaf3e7))
                                            .child(label)
                                            .when(model_blocker.is_some(), |button| button.opacity(0.45).cursor_default())
                                            .when(model_blocker.is_none(), |button| button.cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.model_settings_blocker().is_none() {
                                                        this.settings_local_notice = None;
                                                        this.action(id, cx);
                                                    }
                                                })))
                                    }),
                                ),
                            )
                            .child(div().flex().flex_wrap().gap_2().text_sm()
                                .child(div().min_w_0().child(format!(
                                    "目前模型：{}",
                                    if self.project.settings.model.is_empty() {
                                        "尚未設定"
                                    } else {
                                        &self.project.settings.model
                                    }
                                )))
                                .children(model_blocker.or(model_notice).map(|notice| {
                                    div().min_w_0().text_color(rgb(0x6b584e)).child(notice.to_owned())
                                })))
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
                                                        let previous = this.project.clone();
                                                        this.project.settings.advanced.hybrid_draft = hybrid;
                                                        this.record_change(&previous, "切換初譯引擎");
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
                                .child(self.model_controls(cx))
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
                                    .child("前往工作台 ›")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_settings = false;
                                        this.show_tuning = false;
                                        this.journey = gui_journey::Journey::Workbench;
                                        cx.notify();
                                    })),
                            )
                            .when(model_notice != Some(self.status.as_str()), |view| {
                                view.child(div().text_sm().child(self.status.clone()))
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tuning_steps_avoid_float_noise_and_respect_limits() {
        assert_eq!(tuning_step(0.9, -0.05, 0., 1.), 0.85);
        assert_eq!(tuning_step(0.25, 0.05, 0., 2.), 0.3);
        assert_eq!(tuning_step(-2., -0.05, -2., 2.), -2.);
        assert_eq!(tuning_step(1., 0.05, 0., 1.), 1.);
    }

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
