use super::*;
use crate::gui_journey::Journey;
use gpui::{Animation, AnimationExt};

#[derive(Default)]
pub(super) struct Flow {
    history: std::collections::VecDeque<String>,
    expanded: bool,
    selected: Option<usize>,
    pub(super) smart: subtitle_crew::smart::Progress,
    pub(super) translation_counts: Option<(usize, usize, usize, usize)>,
    pub(super) waiting_since: Option<std::time::Instant>,
    pub scan: usize,
    pub confirming: usize,
    pub translating: Option<&'static str>,
    pub batch: usize,
    progress: usize,
    pub retries: usize,
    pub reviewing: bool,
    pub(super) review_restart_needed: bool,
    pub(super) review_label: &'static str,
    pub(super) done: usize,
    pub(super) total: usize,
    previous: usize,
    pub failed: usize,
    pub stopped: bool,
    pub exported: Option<u64>,
    pub dialog: Option<(usize, &'static str)>,
    pub error: Option<String>,
}

impl Flow {
    pub fn smart_progress(&mut self, progress: &subtitle_crew::smart::Progress) {
        self.smart = progress.clone();
    }

    pub fn begin(&mut self) {
        *self = Self {
            history: std::mem::take(&mut self.history),
            expanded: self.expanded,
            exported: self.exported,
            review_restart_needed: self.review_restart_needed,
            ..Default::default()
        };
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.history.front() != Some(&msg) {
            self.history.push_front(msg);
            self.history.truncate(80);
        }
    }
    pub fn review(&mut self, label: &'static str, done: usize, total: usize) {
        if total == 0 {
            self.log(label);
        } else {
            self.log(format!("{label} · 已處理 {done}/{total} 組"));
        }
        self.reviewing = true;
        self.review_label = label;
        self.done = done;
        self.total = total;
        self.stopped = false;
    }

    pub fn finish_review(&mut self, stopped: bool, failed: usize) {
        self.reviewing = false;
        self.stopped = stopped;
        self.failed = failed;
        self.log(format!(
            "{} · 已處理 {} 組，{} 組需再看",
            if stopped {
                "停止審校"
            } else {
                "審校結束"
            },
            self.done,
            failed
        ));
        if !stopped {
            self.total = self.done;
        }
    }

    // Automatic review follows each translated batch. Never treat a batch as the whole film.
    pub fn update(&mut self, label: &'static str, done: usize, total: usize, review: bool) {
        if review {
            self.review(label, self.previous + done, self.previous + total);
        } else {
            self.log(if total == 0 {
                label.to_string()
            } else {
                format!("{label} · 本批 {total} 句")
            });
            self.previous = self.done;
            self.reviewing = false;
            self.translating = Some(label);
            self.batch = total;
            self.progress = done;
            if label.contains("重試") || label == "重新初譯" {
                self.retries += 1;
            }
        }
    }
}

fn flow_motion(busy: bool, stopping: bool, stopped: bool) -> bool {
    busy && !stopping && !stopped
}

impl Studio {
    pub(super) fn crew_sidebar(
        &self,
        step: usize,
        pending: usize,
        issues: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let f = &self.flow;
        let active = (self.starting || self.cancel.is_some())
            && !f.stopped
            && !self
                .cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let saved = f.exported == Some(self.revision) && self.output_path.is_some();
        let scan_seen = self.project.glossary.scanned > 0 || self.project.glossary.complete;
        let review_seen =
            f.total > 0 || f.smart.total > 0 || !self.project.review_session.units.is_empty();
        let review_done = if self.project.settings.advanced.review_v11 {
            f.smart.total > 0 && f.smart.completed == f.smart.total && f.smart.failed == 0
        } else {
            f.total > 0 && f.done >= f.total && f.failed == 0
        };
        let labels = ["選檔", "準備", "整理名詞", "翻譯", "審查", "校對", "儲存"];
        let hints = [
            "載入字幕",
            "核對原文",
            "建立專名字庫",
            "翻譯字幕",
            "找問題",
            "確認譯文",
            "另存新檔",
        ];
        let detail = match self.journey {
            Journey::Home => "選擇影片或字幕檔開始".to_string(),
            Journey::Ready => "確認字幕後開始翻譯".to_string(),
            Journey::Working if f.error.is_some() => f.error.clone().unwrap_or_default(),
            Journey::Working if f.stopped => "已停止，完成的進度已保留".to_string(),
            Journey::Working if pending > 0 && !active => format!("還有 {pending} 句尚未翻譯"),
            Journey::Working => self.status.clone(),
            Journey::Review => format!("還有 {issues} 句待確認"),
            Journey::Done if saved => "字幕已存檔".to_string(),
            Journey::Done => "儲存字幕".to_string(),
            Journey::Workbench => String::new(),
        };
        div()
            .id("crew_sidebar")
            .border_1()
            .border_color(rgb(0xead9c8))
            .w_full()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .rounded_2xl()
            .bg(rgb(0xfffdf9))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(0x432d26))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("即時流程"),
                    )
                    .child(
                        div()
                            .id("crew_flow_collapse")
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(0xad452a))
                            .child(if self.show_flow_details {
                                "收合 ▴"
                            } else {
                                "展開 ▾"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_flow_details = !this.show_flow_details;
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!(
                                        "SMOKE_FLOW_DETAILS {}",
                                        if this.show_flow_details {
                                            "open"
                                        } else {
                                            "closed"
                                        }
                                    );
                                }
                                cx.notify();
                            })),
                    ),
            )
            .children(labels.into_iter().enumerate().map(|(i, label)| {
                let skipped = i < step && ((i == 2 && !scan_seen) || (i == 4 && !review_seen));
                let complete =
                    (i < step && !skipped && !(i == 3 && pending > 0) && !(i == 4 && !review_done))
                        || (i == 6 && saved);
                let current = i == step;
                let failed = current
                    && self.journey == Journey::Working
                    && (f.error.is_some() || f.failed > 0 || f.smart.failed > 0);
                let value = if current && failed {
                    "失敗".to_string()
                } else if current && self.journey == Journey::Working && f.stopped {
                    "已停止".to_string()
                } else if current && i == 0 && f.dialog.is_some() {
                    "選檔中".to_string()
                } else if current && active {
                    "進行中".to_string()
                } else if current
                    && (i == 1 || i == 5 || (i == 2 && !self.project.glossary.pending.is_empty()))
                {
                    "待確認".to_string()
                } else if current && i == 4 {
                    "待處理".to_string()
                } else if current && i == 0 {
                    "待選檔".to_string()
                } else if current && i == 6 && !saved {
                    "待儲存".to_string()
                } else if skipped {
                    "略過".to_string()
                } else if i == 0 && complete {
                    "已讀取".to_string()
                } else if i == 1 && complete {
                    format!("{} 句", self.project.cues.len())
                } else if i == 2 && complete {
                    "已建立".to_string()
                } else if i == 3 && (complete || current) {
                    format!(
                        "{} / {}",
                        self.project.cues.len().saturating_sub(pending),
                        self.project.cues.len()
                    )
                } else if i == 6 && saved {
                    "已存檔".to_string()
                } else if complete {
                    "完成".to_string()
                } else {
                    "等待".to_string()
                };
                div()
                    .relative()
                    .flex()
                    .gap_3()
                    .items_start()
                    .flex_shrink_0()
                    .when(i < 6, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left(px(17.))
                                .top(px(34.))
                                .bottom(px(-8.))
                                .w(px(2.))
                                .bg(rgb(0xead9c8)),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .size(px(36.))
                            .flex_shrink_0()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(if current {
                                0xad452a
                            } else if complete {
                                0xd5efe5
                            } else {
                                0xf0e1cf
                            }))
                            .text_color(rgb(if current {
                                0xffffff
                            } else if complete {
                                0x13826f
                            } else {
                                0x806d62
                            }))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(if failed {
                                "!".to_string()
                            } else if complete {
                                "✓".to_string()
                            } else if skipped {
                                "–".to_string()
                            } else {
                                (i + 1).to_string()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(current && self.show_flow_details, |card| {
                                card.rounded_xl()
                                    .border_1()
                                    .border_color(rgb(0xf2c5a0))
                                    .bg(rgb(0xfff3e6))
                                    .p_3()
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .min_h(px(36.))
                                    .child(div().font_weight(gpui::FontWeight::BOLD).child(label))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .text_color(rgb(0x806d62))
                                            .child(hints[i]),
                                    )
                                    .child(div().text_sm().text_color(rgb(0x806d62)).child(value)),
                            )
                            .when(current && self.show_flow_details, |card| {
                                card.child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(0x806d62))
                                        .child(detail.clone()),
                                )
                                .when(
                                    self.journey == Journey::Working,
                                    |card| {
                                        card.when(f.smart.total > 0, |card| {
                                            card.children(
                                                [
                                                    ("保留原譯", f.smart.low_done, f.smart.low),
                                                    (
                                                        "一起修正",
                                                        f.smart.medium_done,
                                                        f.smart.medium,
                                                    ),
                                                    ("仔細核對", f.smart.high_done, f.smart.high),
                                                ]
                                                .into_iter()
                                                .map(|(label, done, total)| {
                                                    div()
                                                        .flex()
                                                        .justify_between()
                                                        .text_sm()
                                                        .text_color(rgb(0xad452a))
                                                        .child(label)
                                                        .child(format!("{done} / {total}"))
                                                }),
                                            )
                                        })
                                        .child(
                                            div()
                                                .mt_2()
                                                .flex()
                                                .justify_between()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rgb(0xad452a))
                                                .child("交接紀錄")
                                                .child(
                                                    div()
                                                        .id("crew_history_toggle")
                                                        .cursor_pointer()
                                                        .child(if f.expanded {
                                                            "收起 ▴"
                                                        } else {
                                                            "查看全部 ›"
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.flow.expanded =
                                                                !this.flow.expanded;
                                                            cx.notify();
                                                        })),
                                                ),
                                        )
                                        .when(f.history.is_empty(), |card| {
                                            card.child(
                                                div()
                                                    .text_sm()
                                                    .text_color(rgb(0x806d62))
                                                    .child("工作開始後會顯示紀錄"),
                                            )
                                        })
                                        .children(
                                            f.history
                                                .iter()
                                                .take(if f.expanded { 80 } else { 3 })
                                                .map(|item| div().text_sm().child(item.clone())),
                                        )
                                    },
                                )
                            }),
                    )
            }))
    }

    pub(super) fn flow_strip(
        &self,
        pending: usize,
        issues: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let f = &self.flow;
        let p = &self.project;
        let n = p.cues.len();
        let names = p.settings.advanced.review_v9 || p.settings.advanced.v11.quality > 0;
        let scan = p.glossary.scanned.max(f.scan).min(n);
        let needs_scan = names && !p.glossary.complete && pending > 0;
        let saved = f.exported == Some(self.revision);
        let active = self.cancel.is_some() || self.starting;
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        let reviewing = f.reviewing && active;
        let smart_running = active && p.settings.advanced.review_v11 && f.smart.total > 0;
        let waiting = p.glossary.pending.len().max(f.confirming);
        let current = if reviewing || smart_running {
            3
        } else if active && f.translating.is_some() {
            2
        } else if needs_scan {
            1
        } else if pending > 0 {
            2
        } else if waiting > 0 {
            1
        } else if issues > 0 {
            4
        } else {
            5
        };
        let (_step, mut hint) = if let Some((i, label)) = f.dialog {
            (i, label.to_owned())
        } else if stopping {
            (current, "正在停止，已完成的部分會保留".into())
        } else if smart_running {
            (
                3,
                format!("找問題 · 已處理 {}/{} 句", f.smart.completed, f.smart.total),
            )
        } else if reviewing {
            (
                3,
                format!(
                    "{} · 本次已處理 {} 組 → {}",
                    f.review_label,
                    f.done,
                    if pending > 0 && f.translating.is_some() {
                        "下一批翻譯"
                    } else {
                        "確認建議"
                    }
                ),
            )
        } else if self.starting {
            (current, "準備連線…".into())
        } else if active && f.translating.is_none() && f.confirming > 0 {
            (1, format!("請確認 {} 個名詞  →  開始翻譯", f.confirming))
        } else if active && f.translating.is_none() {
            (1, "掃描全片  →  核對名詞".into())
        } else if let Some(label) = f.translating.filter(|_| active) {
            let mut msg = label.to_string();
            if f.batch > 0 {
                msg.push_str(&format!(" · 已處理 {}/{} 句", f.progress, f.batch));
            }
            if f.retries > 0 {
                msg.push_str(&format!(" · 重試 {} 次", f.retries));
            }
            if label != "檢查譯文" {
                msg.push_str("  →  檢查譯文");
            }
            (2, msg)
        } else if f.stopped {
            (
                current,
                if needs_scan {
                    "已暫停 → 按「整理名詞再翻譯」繼續"
                } else if pending > 0 {
                    "已暫停 → 按「翻成繁中」繼續"
                } else {
                    "已停止，保留已完成的進度"
                }
                .into(),
            )
        } else if self.should_offer_film() {
            (2, "上網查片名再翻，或只用字幕翻譯".into())
        } else if needs_scan {
            (1, "按「整理名詞再翻譯」開始".into())
        } else if pending > 0 {
            (2, format!("還有 {pending} 句  →  按「翻成繁中」"))
        } else if waiting > 0 {
            (1, "更多工具  →  核對名詞".into())
        } else if issues > 0 {
            (
                4,
                if saved {
                    format!("已存檔，仍有 {issues} 句要檢查")
                } else {
                    format!("檢查 {issues} 句  →  存成字幕")
                },
            )
        } else if saved {
            (5, "已匯出，字幕存好了".into())
        } else {
            (5, "下一步  →  存成字幕".into())
        };
        if !active
            && !self.no_file
            && pending == 0
            && p.settings.advanced.v11.quality > 0
            && !p.v11.complete
            && f.error.is_none()
        {
            hint = "改善尚未完成，按「翻成繁中」繼續".into();
        }
        if !active && f.dialog.is_none() && f.error.as_ref() == Some(&self.status) {
            hint = if pending > 0 {
                "有句子沒翻完，請看下方原因"
            } else {
                "工作未完成，請看下方原因"
            }
            .into();
        }
        if self.no_file {
            hint = "開始後，燈號會跟著進度亮起".into();
        }
        let v11 = p.settings.advanced.review_v11;
        let loaded = !self.no_file && n > 0;
        let translated = loaded && pending == 0;
        let scan_done = loaded && (!names || p.glossary.complete);
        let review_done = translated
            && !reviewing
            && (if v11 {
                f.smart.total > 0
                    && f.smart.completed + f.smart.failed >= f.smart.total
                    && f.smart.failed == 0
            } else {
                f.total > 0 && f.done >= f.total
            });
        let steps: Vec<(&str, String, bool, bool)> = if v11 {
            vec![
                (
                    "讀取",
                    format!("{n} 句"),
                    loaded,
                    f.dialog.is_some_and(|d| d.0 == 0),
                ),
                (
                    "建字庫",
                    if names {
                        format!("{scan}/{n} 句")
                    } else {
                        "略過".into()
                    },
                    scan_done,
                    active && !scan_done && f.translating.is_none(),
                ),
                (
                    "翻譯",
                    format!("{}/{} 句", n.saturating_sub(pending), n),
                    translated,
                    active && f.translating.is_some() && !reviewing && f.smart.total == 0,
                ),
                (
                    "找問題",
                    if f.smart.total > 0 {
                        format!("{}/{} 句", f.smart.completed, f.smart.total)
                    } else {
                        "等待".into()
                    },
                    review_done,
                    active && f.smart.total > 0 && !review_done,
                ),
                (
                    "匯出",
                    if saved { "已存檔" } else { "等待" }.into(),
                    saved,
                    f.dialog.is_some_and(|d| d.0 == 5),
                ),
            ]
        } else {
            vec![
                (
                    "讀取",
                    format!("{n} 句"),
                    loaded,
                    f.dialog.is_some_and(|d| d.0 == 0),
                ),
                (
                    "建字庫",
                    if names {
                        format!("{scan}/{n} 句")
                    } else {
                        "略過".into()
                    },
                    scan_done,
                    active && !scan_done && f.translating.is_none(),
                ),
                (
                    "初譯與比對",
                    format!("{}/{} 句", n.saturating_sub(pending), n),
                    translated,
                    active && f.translating.is_some() && !reviewing,
                ),
                (
                    "逐組審校",
                    if f.total > 0 {
                        format!("{}/{} 組", f.done, f.total)
                    } else {
                        "等待".into()
                    },
                    review_done,
                    reviewing,
                ),
                (
                    "轉成繁中",
                    if saved { "已完成" } else { "等待" }.into(),
                    saved,
                    false,
                ),
                (
                    "匯出",
                    if saved { "已存檔" } else { "等待" }.into(),
                    saved,
                    f.dialog.is_some_and(|d| d.0 == 5),
                ),
            ]
        };
        let running = active || f.dialog.is_some();
        div()
            .w_full()
            .flex_shrink_0()
            .my_2()
            .px_4()
            .py_3()
            .rounded_lg()
            .bg(rgb(0xfffdf9))
            .flex()
            .flex_col()
            .gap_3()
            .text_color(rgb(0x432d26))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(0x432d26))
                            .child("即時流程"),
                    )
                    .child(div().text_sm().child(if f.error.is_some() {
                        "● 錯誤"
                    } else if f.stopped {
                        "● 已暫停"
                    } else if running {
                        "● 進行中"
                    } else if saved {
                        "● 已完成"
                    } else if review_done {
                        "● 審校完成"
                    } else {
                        "● 尚未開始"
                    }))
                    .child(div().flex_1())
                    .when(
                        self.journey == crate::gui_journey::Journey::Workbench
                            && !running && !self.should_offer_film() && self.can_find_film(),
                        |row| row.child(self.film_button(cx)),
                    )
                    .child(
                        div().flex().items_center().gap_2().text_sm().children(
                            [
                                ("等待", 0x9e8c7d),
                                ("執行中", 0xad452a),
                                ("完成", 0x13826f),
                                ("需要你", 0xc78335),
                            ]
                            .into_iter()
                            .map(|(label, color)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                                    .child(label)
                            }),
                        ),
                    )
                    .child(
                        div()
                            .id("flow_history")
                            .cursor_pointer()
                            .text_sm()
                            .child(if f.expanded {
                                "收起紀錄 ▴"
                            } else {
                                "交接紀錄 ▾"
                            })
                            .on_click(cx.listener(|studio, _, _, cx| {
                                studio.flow.expanded = !studio.flow.expanded;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .w_full()
                    .child(
                        div()
                            .absolute()
                            .left(px(30.))
                            .right(px(30.))
                            .top(px(18.))
                            .h(px(2.))
                            .bg(rgb(0xead9c8)),
                    )
                    .children(steps.into_iter().enumerate().map(
                        |(i, (title, value, complete, busy))| {
                            let moving = flow_motion(busy, stopping, f.stopped);
                            let color = if (i == 1 && waiting > 0)
                                || (v11 && i == 3 && f.smart.failed > 0)
                            {
                                0xc78335
                            } else if busy {
                                0xad452a
                            } else if complete {
                                0x13826f
                            } else {
                                0xead9c8
                            };
                            let value = if !loaded && !busy {
                                "等待".to_string()
                            } else {
                                value
                            };
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .flex_1()
                                .min_w_0()
                                .children(moving.then(|| {
                                    div()
                                        .absolute()
                                        .left(px(0.))
                                        .w(gpui::relative(0.5))
                                        .top(px(15.))
                                        .h(px(8.))
                                        .child(
                                            div()
                                                .absolute()
                                                .w(px(28.))
                                                .h(px(6.))
                                                .rounded_full()
                                                .bg(rgb(0xad452a))
                                                .child(div().absolute().right(px(0.)).size(px(6.)).rounded_full().bg(rgb(0xffe7cd)))
                                                .with_animation(
                                                    ("flow-travel", i),
                                                    Animation::new(Duration::from_millis(1600)).repeat(),
                                                    |spark, t| spark.left(gpui::relative(t)),
                                                ),
                                        )
                                }))
                                .when(v11 && i == 3, |row| row.min_w(px(240.)))
                                .child(
                                    div()
                                        .id(("flow_node", i))
                                        .cursor_pointer()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap_1()
                                        .on_click(cx.listener(move |studio, _, _, cx| {
                                            studio.flow.selected = Some(i);
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .relative()
                                                .size(px(36.))
                                                .children(moving.then(|| {
                                                    div()
                                                        .absolute()
                                                        .left(px(-5.))
                                                        .top(px(-5.))
                                                        .size(px(46.))
                                                        .rounded_full()
                                                        .bg(rgb(0xffd5b3))
                                                        .with_animation(
                                                            ("flow-halo", i),
                                                            Animation::new(Duration::from_millis(1300)).repeat(),
                                                            |halo, t| halo.opacity(0.25 + 0.5 * (t * std::f32::consts::PI).sin()),
                                                        )
                                                }))
                                                .child(div()
                                                .size(px(36.))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .bg(rgb(color))
                                                .text_color(rgb(if busy || complete {
                                                    0xfffdf9
                                                } else {
                                                    0x432d26
                                                }))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(if busy {
                                                    "…".to_string()
                                                } else if complete {
                                                    "✓".to_string()
                                                } else {
                                                    (i + 1).to_string()
                                                })
                                                )
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(if color == 0xead9c8 {
                                                    0x806d62
                                                } else {
                                                    color
                                                }))
                                                .child(value),
                                        ),
                                )
                                .when(v11 && i == 3, |row| {
                                    row.child(
                                        div()
                                            .relative()
                                            .w(px(155.))
                                            .flex_shrink_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left(px(0.))
                                                    .top(px(12.))
                                                    .bottom(px(12.))
                                                    .w(px(2.))
                                                    .bg(rgb(0xead9c8)),
                                            )
                                            .child(
                                                div().absolute().right(px(0.)).top(px(12.)).bottom(px(12.)).w(px(2.)).bg(rgb(0xead9c8)),
                                            )
                                            .children(
                                                [
                                                    ("保留原譯", f.smart.low_done, f.smart.low),
                                                    (
                                                        "一起修正",
                                                        f.smart.medium_done,
                                                        f.smart.medium,
                                                    ),
                                                    ("仔細核對", f.smart.high_done, f.smart.high),
                                                ]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(branch, (label, done, count))| {
                                                    let seen = f.smart.total > 0;
                                                    let complete = seen && count > 0 && done == count;
                                                    div()
                                                        .id(("flow_branch", branch))
                                                        .relative()
                                                        .mx_2()
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(if complete {
                                                            0xd5efe5
                                                        } else if seen && count > 0 {
                                                            0xffe7cd
                                                        } else {
                                                            0xf5e9da
                                                        }))
                                                        .text_xs()
                                                        .text_color(rgb(if complete {
                                                            0x13826f
                                                        } else if seen && count > 0 {
                                                            0xad452a
                                                        } else {
                                                            0x806d62
                                                        }))
                                                        .child(
                                                            div().absolute().left(px(-8.)).top(px(12.)).w(px(8.)).h(px(2.)).bg(rgb(if count > 0 { 0xd8ad8f } else { 0xead9c8 })),
                                                        )
                                                        .child(
                                                            div().absolute().right(px(-8.)).top(px(12.)).w(px(8.)).h(px(2.)).bg(rgb(if count > 0 { 0xd8ad8f } else { 0xead9c8 })),
                                                        )
                                                        .child(
                                                            div().size(px(6.)).rounded_full().bg(rgb(if complete {
                                                                0x13826f
                                                            } else if count > 0 {
                                                                0xad452a
                                                            } else {
                                                                0xead9c8
                                                            })),
                                                        )
                                                        .child(format!(
                                                            "{label}　{}",
                                                            if count > 0 {
                                                                format!("{done}/{count}")
                                                            } else if seen && !active {
                                                                "未使用".into()
                                                            } else {
                                                                "等待".into()
                                                            }
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |studio, _, _, cx| {
                                                                studio.flow.selected =
                                                                    Some(7 + branch);
                                                                cx.notify();
                                                            },
                                                        ))
                                                }),
                                            ),
                                    )
                                })
                        },
                    )),
            )
            .child(
                div()
                    .text_sm()
                    .child(if let Some(i) = f.selected.filter(|i| *i >= 7) {
                        let (label, done, count) = [
                            ("保留原譯", f.smart.low_done, f.smart.low),
                            ("一起修正", f.smart.medium_done, f.smart.medium),
                            ("仔細核對", f.smart.high_done, f.smart.high),
                        ][i - 7];
                        if f.smart.total == 0 {
                            format!("{label} · 等待資料 · 並行上限 {}", p.settings.advanced.smart_concurrency)
                        } else {
                            format!(
                                "{label} · 已完成 {done}/{count} 句 · 全片沿用 {} 句、失敗 {} 句、建議 {} 項 · 並行上限 {}",
                                f.smart.cached, f.smart.failed, f.smart.proposed, p.settings.advanced.smart_concurrency
                            )
                        }
                    } else if let Some(i) = f.selected {
                        format!(
                            "{} · {}",
                            if v11 {
                                ["讀取", "建字庫", "翻譯", "找問題", "匯出"].get(i)
                            } else {
                                [
                                    "讀取",
                                    "建字庫",
                                    "初譯與比對",
                                    "逐組審校",
                                    "轉成繁中",
                                    "匯出",
                                ]
                                .get(i)
                            }
                            .copied()
                            .unwrap_or("流程"),
                            hint
                        )
                    } else {
                        hint
                    }),
            )
            .when(f.expanded, |view| {
                view.child(
                    div()
                        .id("flow_log")
                        .max_h(px(96.))
                        .overflow_y_scroll()
                        .text_sm()
                        .when(f.history.is_empty(), |list| {
                            list.child("工作開始後會在這裡顯示最新紀錄")
                        })
                        .children(f.history.iter().map(|item| div().child(item.clone()))),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn motion_only_runs_for_active_work() {
        assert!(flow_motion(true, false, false));
        assert!(!flow_motion(false, false, false));
        assert!(!flow_motion(true, true, false));
        assert!(!flow_motion(true, false, true));
    }

    #[test]
    fn handoff_counts_only_processed_groups() {
        let mut f = Flow::default();
        let progress = subtitle_crew::smart::Progress {
            total: 5,
            completed: 3,
            low: 1,
            medium: 1,
            high: 1,
            failed: 1,
            proposed: 1,
            cached: 1,
            ..Default::default()
        };
        f.smart_progress(&progress);
        assert_eq!(
            (
                f.smart.total,
                f.smart.completed,
                f.smart.failed,
                f.smart.cached
            ),
            (5, 3, 1, 1)
        );
        f.review("準備審校", 0, 0);
        assert_eq!(f.history[0], "準備審校");
        f.update("初譯", 0, 10, false);
        f.update("審校", 0, 3, true);
        f.update("核對", 0, 3, true);
        f.update("審校", 3, 3, true);
        f.update("拆批重試", 0, 0, false);
        assert!(!f.reviewing);
        f.update("審校", 1, 2, true);
        assert_eq!((f.done, f.total, f.retries), (4, 5, 1));
        f.finish_review(true, 1);
        assert!(f.stopped && !f.reviewing);
        for i in 0..100 {
            f.log(i.to_string());
        }
        f.log("99");
        f.review_restart_needed = true;
        f.begin();
        assert!(f.review_restart_needed);
        assert_eq!(f.history.len(), 80);
        assert_eq!(f.history[1], "98");
        assert!(!f.stopped && f.total == 0);
    }
}
