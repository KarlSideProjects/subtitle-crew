use super::*;

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) tab: Tab,
    cue: usize,
    page: usize,
    review_page: usize,
    filter: Filter,
    event: Option<std::time::SystemTime>,
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Route,
    Cues,
    Batches,
}

#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Model,
    Rule,
}

fn matches_filter(filter: Filter, kind: HistoryKind) -> bool {
    match filter {
        Filter::All => true,
        Filter::Model => kind == HistoryKind::Model,
        Filter::Rule => kind == HistoryKind::Rule,
    }
}

fn page_bounds(page: usize, len: usize) -> (usize, usize) {
    let start = page.min(len.saturating_sub(1) / 8) * 8;
    (start, (start + 8).min(len))
}

fn timecode(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn heading(text: impl Into<String>) -> Div {
    div().text_sm().text_color(rgb(0x806d62)).child(text.into())
}

fn reading_preview(cue: &subtitle_crew::model::Cue) -> String {
    use subtitle_crew::final_review::{
        self, MAX_CPS, MAX_DURATION_MS, MAX_LINE, MAX_LINES, MIN_DURATION_MS,
    };
    let Some(m) = final_review::reading_metrics(cue) else {
        return "無譯文、換行不合法或時間無效，無法試算；尚未通過檢查。".into();
    };
    let result = |over| if over { "超標" } else { "未超標" };
    let thousandths = (m.characters as u128 * 1_000_000 + u128::from(m.duration_ms) / 2)
        / u128::from(m.duration_ms);
    let speed = if m.over_speed() && thousandths == MAX_CPS * 1000 {
        format!("略高於 {MAX_CPS} 字／秒")
    } else {
        format!("約 {}.{:03} 字／秒", thousandths / 1000, thousandths % 1000)
    };
    format!(
        "去標籤後最長 {} 字／行（最多 {MAX_LINE} 字：{}）\n{} 行（最多 {MAX_LINES} 行：{}）\n{} 字 ÷ {:.3} 秒 = {}（最多 {MAX_CPS} 字／秒：{}）\n停留 {} 毫秒（{MIN_DURATION_MS}～{MAX_DURATION_MS} 毫秒：{}）\n以未四捨五入的數值判定。原軸 {} → {}；僅提示，不自動縮寫。",
        m.longest_line,
        result(m.over_line()),
        m.lines,
        result(m.over_lines()),
        m.characters,
        m.duration_ms as f64 / 1000.0,
        speed,
        result(m.over_speed()),
        m.duration_ms,
        result(m.short() || m.long()),
        timecode(cue.start_ms),
        timecode(cue.end_ms)
    )
}

fn classifier_preview(cue: &subtitle_crew::model::Cue) -> String {
    let mut cue = cue.clone();
    cue.locked = false;
    qa::semantic::findings(&[cue])
        .into_iter()
        .find(|finding| finding.code == "semantic_classifier")
        .map(|finding| finding.detail)
        .unwrap_or_else(|| "未發現固定量詞提示；仍需人工確認。".into())
}

pub(super) fn audit_label(stage: &str, code: &str) -> &'static str {
    match (stage, code) {
        ("review", "parse_error") => "審校回覆格式無法讀取",
        ("review", "invalid_response") => "審校回覆未通過驗證",
        ("review", "request_error") => "審校請求未完成，請檢查模型服務或設定",
        ("detection", "proposed") => "發現修正候選",
        ("detection", "no_proposal") => "檢查後沒有修正候選",
        ("detection", "invalid_then_empty") => "首次回覆無效，重試沒有候選；需人工確認",
        ("detection", "unresolved") => "未能判定，需人工確認",
        ("blind_order", "candidate_a") => "盲評新譯排在 A，原譯排在 B",
        ("blind_order", "candidate_b") => "盲評新譯排在 B，原譯排在 A",
        ("guard", "passed") => "候選通過固定檢查",
        ("guard", "unresolved") => "未產生合格候選，需人工確認",
        ("guard", "rejected") => "候選未通過固定檢查",
        ("reverse", "passed") => "回查通過",
        ("reverse", "rejected") => "回查未通過",
        ("blind", "candidate") => "盲評選擇新譯",
        ("blind", "original") => "盲評選擇原譯",
        ("blind", "both") => "盲評認為兩版皆可",
        ("blind" | "reverse" | "final", "unresolved") => "結果不確定，需人工確認",
        ("final", "passed") => "通過後續回查，提出建議",
        ("final", "original") => "保留原譯",
        ("final", "invalid_evidence") => "終驗證據無效，需人工確認",
        ("final", "not_approved") => "終驗未同意候選，需人工確認",
        ("final", "not_material") => "未證實原譯有實質錯誤，需人工確認",
        ("final", "residual_error") => "新譯仍有問題，需人工確認",
        ("final", "group_blocked") => "同組候選未全部通過，需人工確認",
        _ => "其他審校紀錄",
    }
}

fn unit_status(unit: &qa::session::UnitResult) -> &'static str {
    if unit.needs_retry() && unit.audit.is_empty() {
        "舊紀錄未完成"
    } else if unit.needs_retry() && !unit.pending.is_empty() {
        "模型審不出，需人工確認"
    } else if unit.needs_retry() {
        "系統錯誤，需重新審校"
    } else if !unit.pending.is_empty() {
        "需人工確認"
    } else if !unit.suggestions.is_empty() {
        "審校處理完成；建議仍需確認"
    } else {
        "審校處理完成"
    }
}

fn cue_status(locked: bool, untranslated: bool, suggestion: bool, issue: bool) -> &'static str {
    if locked {
        "已鎖定"
    } else if untranslated {
        "未翻譯"
    } else if suggestion {
        "有建議待確認"
    } else if issue {
        "待確認"
    } else {
        "已有譯文"
    }
}

impl Studio {
    pub(super) fn inspector_body(&self, cx: &mut Context<Self>) -> Div {
        match self.flow.inspect.tab {
            Tab::Cues => self.inspect_cues(cx),
            Tab::Batches => self.inspect_batches(cx),
            Tab::Route => div(),
        }
    }

    fn inspect_cues(&self, cx: &mut Context<Self>) -> Div {
        let cues = &self.project.cues;
        let issues = self
            .issue_cache
            .as_ref()
            .filter(|(revision, _)| *revision == self.revision)
            .map(|(_, ids)| ids);
        let (start, end) = page_bounds(self.flow.inspect.page, cues.len());
        let selected = cues.get(self.flow.inspect.cue);
        let mut list = div().flex().flex_col().gap_1();
        for (index, cue) in cues.iter().enumerate().skip(start).take(end - start) {
            let caption = if cue.translation.trim().is_empty() {
                "尚未翻譯"
            } else {
                &cue.translation
            };
            let issue = issues.is_some_and(|ids| ids.contains(&cue.id));
            list = list.child(
                div()
                    .id(("inspect-cue", index))
                    .cursor_pointer()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(
                        if selected.is_some() && index == self.flow.inspect.cue {
                            0xf2e5d7
                        } else {
                            0xfffcf7
                        },
                    ))
                    .child(heading(format!(
                        "{}　{}{}",
                        cue.id,
                        timecode(cue.start_ms),
                        if issue { "　待確認" } else { "" }
                    )))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x806d62))
                            .child(cue.original.clone()),
                    )
                    .child(div().text_sm().child(caption.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow.inspect.cue = index;
                        #[cfg(test)]
                        if smoke_endpoint().is_some() {
                            eprintln!("SMOKE_INSPECT_CUE {}", index + 1);
                        }
                        cx.notify();
                    })),
            );
        }
        let mut detail = div().flex().flex_col().gap_2();
        if let Some(cue) = selected {
            let suggestion = self
                .suggestions
                .iter()
                .find(|s| s.cue_id == cue.id)
                .filter(|_| {
                    if cue.locked || cue.translation.trim().is_empty() {
                        return false;
                    }
                    let model = if self.review_model.is_empty() {
                        &self.project.settings.model
                    } else {
                        &self.review_model
                    };
                    review_prompt(&self.project, cue.id, &self.review_model).is_some_and(|prompt| {
                        self.suggestion_prompts.get(&cue.id) == Some(&prompt)
                            && !self.project.review_session.history.iter().enumerate().any(
                                |(index, decision)| {
                                    !self.project.review_session.superseded.contains(&index)
                                        && decision.cue_id == cue.id
                                        && decision.model == *model
                                        && decision.prompt == qa::session::signature(&prompt)
                                },
                            )
                    })
                });
            let risks = self
                .quality_report
                .as_ref()
                .filter(|(rev, _)| *rev == self.revision)
                .map(|(_, report)| {
                    report
                        .findings
                        .iter()
                        .filter(|f| f.cue_id == cue.id)
                        .map(|f| f.detail.as_str())
                        .collect::<Vec<_>>()
                        .join("；")
                })
                .unwrap_or_default();
            detail = detail
                .child(heading(format!(
                    "第 {} 句　{} → {}",
                    cue.id,
                    timecode(cue.start_ms),
                    timecode(cue.end_ms)
                )))
                .child(heading("原文"))
                .child(div().child(cue.original.clone()))
                .child(heading("目前譯文"))
                .child(div().child(if cue.translation.trim().is_empty() {
                    "尚未翻譯".into()
                } else {
                    cue.translation.clone()
                }))
                .child(heading("固定檢查試算（目前譯文預覽，並非已完成終審）"))
                .child(div().child(reading_preview(cue)))
                .child(div().child(classifier_preview(cue)))
                .child(heading("建議與理由"))
                .child(
                    div().child(
                        suggestion
                            .map(|s| {
                                format!(
                                    "{}\n依據：{}\n原因：{}",
                                    s.replacement, s.evidence, s.reason
                                )
                            })
                            .unwrap_or_else(|| "目前沒有可顯示的建議".into()),
                    ),
                )
                .child(heading("檢查提示"))
                .child(div().child(if risks.is_empty() {
                    "沒有可顯示的檢查提示".to_string()
                } else {
                    risks
                }))
                .child(heading("狀態"))
                .child(div().child(cue_status(
                    cue.locked,
                    cue.translation.trim().is_empty(),
                    suggestion.is_some(),
                    issues.is_some_and(|ids| ids.contains(&cue.id)),
                )));
            if cues.len() > 1 {
                detail = detail.child(heading("相鄰句"));
            }
            for adjacent in [
                self.flow.inspect.cue.checked_sub(1),
                self.flow.inspect.cue.checked_add(1),
            ] {
                if let Some(other) = adjacent.and_then(|i| cues.get(i)) {
                    detail = detail.child(
                        div()
                            .text_sm()
                            .child(format!("{}　{}", other.id, other.original)),
                    );
                }
            }
        } else {
            detail = detail.child("選擇字幕後查看內容");
        }
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .gap_3()
            .text_color(rgb(0x432d26))
            .child(
                div()
                    .w_1_2()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(heading(format!(
                        "字幕逐句對照　{}–{} / {}",
                        if end == 0 { 0 } else { start + 1 },
                        end,
                        cues.len()
                    )))
                    .child(
                        div()
                            .id("inspect-cue-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(list),
                    )
                    .when(cues.len() > 8, |panel| {
                        panel.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .gap_3()
                                .when(start > 0, |buttons| {
                                    buttons.child(
                                        div()
                                            .id("inspect-prev")
                                            .cursor_pointer()
                                            .text_color(rgb(0xad452a))
                                            .child("上一頁")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.flow.inspect.page =
                                                    this.flow.inspect.page.saturating_sub(1);
                                                this.flow.inspect.cue = this.flow.inspect.page * 8;
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when(end < cues.len(), |buttons| {
                                    buttons.child(
                                        div()
                                            .id("inspect-next")
                                            .cursor_pointer()
                                            .text_color(rgb(0xad452a))
                                            .child("下一頁")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let n = this.project.cues.len();
                                                if (this.flow.inspect.page + 1) * 8 < n {
                                                    this.flow.inspect.page += 1;
                                                    this.flow.inspect.cue =
                                                        this.flow.inspect.page * 8;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .id("inspect-cue-detail")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .bg(rgb(0xfffcf7))
                    .child(detail),
            )
    }

    fn inspect_batches(&self, cx: &mut Context<Self>) -> Div {
        let inspector = &self.flow.inspect;
        let events: Vec<_> = self
            .flow
            .history
            .iter()
            .filter(|e| matches_filter(inspector.filter, e.kind))
            .collect();
        let selected = inspector
            .event
            .and_then(|at| events.iter().find(|e| e.at == at).copied())
            .or_else(|| events.first().copied());
        let mut list = div().flex().flex_col().gap_1();
        if inspector.filter != Filter::Rule && !self.project.failure_diagnostics.is_empty() {
            list = list.child(heading("過去的失敗紀錄（不代表現在仍失敗）"));
            for diagnostic in self.project.failure_diagnostics.iter().rev().take(80) {
                list = list.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0xfffcf7))
                        .text_sm()
                        .child(diagnostic.display_history()),
                );
            }
        }
        let mut groups = div().flex().flex_col().gap_1();
        let mut units: Vec<_> = self.project.review_session.units.iter().collect();
        units.sort_by_key(|unit| !(unit.needs_retry() || !unit.pending.is_empty()));
        let (start, end) = page_bounds(inspector.review_page, units.len());
        if inspector.filter != Filter::Rule {
            for unit in &units[start..end] {
                let ids = unit
                    .ids
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join("、");
                let mut group = div()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(0xfffcf7))
                    .child(heading(format!("字幕 {ids}　{}", unit_status(unit))));
                if !unit.pending.is_empty() {
                    let pending = unit
                        .pending
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    group = group.child(div().text_sm().child(format!("待人工確認：{pending}")));
                }
                for audit in &unit.audit {
                    let ids = audit
                        .ids
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join("、");
                    group = group.child(
                        div()
                            .text_sm()
                            .child(format!("{ids}：{}", audit_label(&audit.stage, &audit.code))),
                    );
                }
                groups = groups.child(group);
            }
        }
        for entry in &events {
            let at = entry.at;
            list = list.child(
                div()
                    .id(("inspect-event", list_id(at)))
                    .cursor_pointer()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(if selected.is_some_and(|s| s.at == at) {
                        0xf2e5d7
                    } else {
                        0xfffcf7
                    }))
                    .child(heading(event_time(at)))
                    .child(div().text_sm().child(entry.message.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow.inspect.event = Some(at);
                        cx.notify();
                    })),
            );
        }
        let mut detail = div().flex().flex_col().gap_2();
        if let Some(event) = selected {
            let kind = match event.kind {
                HistoryKind::Model => "模型",
                HistoryKind::Rule => "規則",
                HistoryKind::Other => "一般",
            };
            detail = detail
                .child(heading(format!("{} · {}", event_time(event.at), kind)))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(event.message.clone()),
                )
                .child(heading(event_detail(&event.message)));
        } else {
            detail = detail.child("目前沒有符合條件的工作紀錄");
        }
        let mut filters = div().flex().gap_2();
        for (index, (filter, _id, label)) in [
            (Filter::All, "all", "全部"),
            (Filter::Model, "model", "模型"),
            (Filter::Rule, "rule", "規則"),
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(
                div()
                    .id(("inspect-filter", index))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if inspector.filter == filter {
                        0xad452a
                    } else {
                        0xf2e5d7
                    }))
                    .text_color(rgb(if inspector.filter == filter {
                        0xffffff
                    } else {
                        0x432d26
                    }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.flow.inspect.filter = filter;
                        this.flow.inspect.event = None;
                        #[cfg(test)]
                        if smoke_endpoint().is_some() {
                            eprintln!("SMOKE_INSPECT_FILTER {_id}");
                        }
                        cx.notify();
                    })),
            );
        }
        let units_len = units.len();
        div()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_2()
            .text_color(rgb(0x432d26))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading("最近 80 筆工作紀錄"))
                    .child(filters),
            )
            .when(
                inspector.filter != Filter::Rule && !units.is_empty(),
                |panel| {
                    panel.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(heading(format!(
                                "上次審校紀錄 {}–{} / {}；改稿後不代表本輪有效",
                                start + 1,
                                end,
                                units.len()
                            )))
                            .child(
                                div()
                                    .id("review-groups")
                                    .h(px(120.))
                                    .overflow_y_scroll()
                                    .child(groups),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id("review-prev")
                                            .cursor_pointer()
                                            .child("上一頁")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.flow.inspect.review_page =
                                                    this.flow.inspect.review_page.saturating_sub(1);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("review-next")
                                            .cursor_pointer()
                                            .child("下一頁")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if end < units_len {
                                                    this.flow.inspect.review_page += 1;
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(
                        div()
                            .id("inspect-events")
                            .w_1_2()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(list),
                    )
                    .child(
                        div()
                            .id("inspect-event-detail")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .bg(rgb(0xfffcf7))
                            .child(detail),
                    ),
            )
    }
}

fn event_time(at: std::time::SystemTime) -> String {
    match at.duration_since(std::time::UNIX_EPOCH) {
        Ok(t) => {
            let seconds = t.as_secs();
            format!(
                "{:02}:{:02}:{:02} UTC",
                seconds / 3600 % 24,
                seconds / 60 % 60,
                seconds % 60
            )
        }
        Err(_) => "時間不明".to_string(),
    }
}

fn event_detail(message: &str) -> &'static str {
    if message.starts_with("混合初翻") {
        "原版程式處理初翻；收到此事件不代表已完成。"
    } else if message.starts_with("正在初譯")
        || message.starts_with("補譯未翻句")
        || message.starts_with("再次補譯未翻句")
        || message.starts_with("準備譯法選項")
        || message.starts_with("重試本批未翻句")
        || message.starts_with("補救初譯")
    {
        "模型處理本批原文與詞表；收到此事件不代表本批已完成。"
    } else if message.starts_with("校訂草稿") || message.starts_with("比較兩份譯文") {
        "模型核對初稿或比較候選；此事件不代表候選已採用。"
    } else if message.starts_with("檢查譯文") {
        "規則檢查譯文的語言與其他限制；此事件不代表檢查已通過。"
    } else if message.starts_with("智慧審校") {
        "顯示實際處理數、建議數及失敗數；建議仍由你決定是否採用。"
    } else if message.starts_with("工作結束") {
        "本次工作已結束；請查看未翻句數與待確認項目，再決定下一步。"
    } else if message.starts_with("審校") || message.starts_with("核對原意") {
        "模型核對字幕；顯示的組數反映收到的工作進度。"
    } else if message.starts_with("技術全檢完成") {
        "已產出檢查報告；列出的項目仍需檢視，並包含其他待處理問題。"
    } else {
        "此紀錄顯示工作回報的動作或結果。"
    }
}

fn list_id(at: std::time::SystemTime) -> usize {
    // Only used as a stable element ID while the history entry exists.
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    at.hash(&mut hash);
    hash.finish() as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifier_preview_shows_current_text() {
        let cue = subtitle_crew::model::Cue {
            original: "We formed a team.".into(),
            translation: "組了一個人馬。".into(),
            locked: true,
            ..Default::default()
        };
        assert!(classifier_preview(&cue).contains("量詞可能不自然"));
    }
    #[test]
    fn reading_preview_keeps_exact_speed_at_boundary() {
        let cue = subtitle_crew::model::Cue {
            translation: "一二三四五六七八九十".into(),
            end_ms: 1111,
            ..Default::default()
        };
        let text = reading_preview(&cue);
        assert!(text.contains("約 9.001 字／秒（最多 9 字／秒：超標）"));
        assert!(text.contains("未四捨五入"));
        let barely_over = subtitle_crew::model::Cue {
            translation: "一".repeat(900),
            end_ms: 99_999,
            ..Default::default()
        };
        assert!(reading_preview(&barely_over).contains("略高於 9 字／秒（最多 9 字／秒：超標）"));
        let mut exact = cue;
        exact.end_ms = 1250;
        assert!(reading_preview(&exact).contains("最多 9 字／秒：未超標"));
    }
    #[test]
    fn audit_status_separates_human_review_from_retry() {
        let mut unit = qa::session::UnitResult {
            ids: vec![1],
            prompt: String::new(),
            model: String::new(),
            succeeded: true,
            suggestions: vec![],
            audit: vec![],
            pending: vec![1],
        };
        assert_eq!(unit_status(&unit), "需人工確認");
        unit.succeeded = false;
        assert_eq!(unit_status(&unit), "舊紀錄未完成");
        unit.audit.push(qa::ai::ReviewAudit {
            ids: vec![1],
            stage: "guard".into(),
            code: "rejected".into(),
        });
        assert_eq!(unit_status(&unit), "模型審不出，需人工確認");
        unit.pending.clear();
        assert_eq!(unit_status(&unit), "系統錯誤，需重新審校");
        assert_eq!(audit_label("blind", "both"), "盲評認為兩版皆可");
        assert_eq!(
            audit_label("detection", "no_proposal"),
            "檢查後沒有修正候選"
        );
        assert!(audit_label("detection", "invalid_then_empty").contains("人工"));
        assert!(audit_label("blind_order", "candidate_a").contains("排在 A"));
        assert!(audit_label("blind_order", "candidate_b").contains("排在 B"));
        for code in ["invalid_evidence", "not_approved", "group_blocked"] {
            assert!(audit_label("final", code).contains("人工"));
        }
        assert_eq!(audit_label("final", "unresolved"), "結果不確定，需人工確認");
        assert_eq!(audit_label("unknown", "unknown"), "其他審校紀錄");
    }

    #[test]
    fn cue_status_distinguishes_issues_and_other_states() {
        assert_eq!(cue_status(false, false, false, true), "待確認");
        assert_eq!(cue_status(false, false, false, false), "已有譯文");
        assert_eq!(cue_status(false, false, true, true), "有建議待確認");
        assert_eq!(cue_status(false, true, false, true), "未翻譯");
        assert_eq!(cue_status(true, false, true, true), "已鎖定");
    }
    #[test]
    fn filters_only_match_recorded_kind() {
        assert!(matches_filter(Filter::All, HistoryKind::Other));
        assert!(matches_filter(Filter::Model, HistoryKind::Model));
        assert!(!matches_filter(Filter::Model, HistoryKind::Rule));
        assert!(matches_filter(Filter::Rule, HistoryKind::Rule));
        assert!(!matches_filter(Filter::Rule, HistoryKind::Other));
    }
    #[test]
    fn event_time_does_not_change_after_first_display() {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(90_061);
        assert_eq!(event_time(at), "01:01:01 UTC");
        assert_eq!(event_time(at), event_time(at));
        assert_eq!(
            event_time(std::time::UNIX_EPOCH - std::time::Duration::from_secs(1)),
            "時間不明"
        );
    }
    #[test]
    fn pagination_handles_empty_and_shorter_projects() {
        assert_eq!(page_bounds(0, 0), (0, 0));
        assert_eq!(page_bounds(0, 9), (0, 8));
        assert_eq!(page_bounds(1, 9), (8, 9));
        assert_eq!(page_bounds(99, 2), (0, 2));
    }
}
