//! 終審的一頁選擇題。只列有疑點的句子，綠色永遠是現在會匯出的那句。
use super::*;
use qa::ai::Suggestion;
use std::collections::BTreeMap;
use subtitle_crew::spot_check::{self, Doubt, Verdict};

pub(super) const QUESTIONS_PER_PAGE: usize = 40;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Answer {
    /// 確認現在會匯出的譯文，不改字。
    Keep,
    /// 換回第一次問到時的譯文。
    Before,
    Ai,
}

/// 第一次問到這句時的樣子。選過以後疑點會消失，留著才能在原位改選。
#[derive(Clone, Debug)]
pub(super) struct Asked {
    key: String,
    before: String,
    /// 使用者自己改的字。
    custom: Option<String>,
    ai: Vec<Suggestion>,
    pub(super) label: String,
    pub(super) detail: String,
    /// 抽查理由只談語氣，收在清單最下面。
    tone: bool,
}

/// 最近一次審校提出、使用者還沒決定的譯法。
fn undecided<'a>(project: &'a Project, cue: &Cue) -> Option<&'a Suggestion> {
    let session = &project.review_session;
    session
        .units
        .iter()
        .rev()
        .flat_map(|unit| &unit.suggestions)
        .find(|item| item.cue_id == cue.id)
        .filter(|item| {
            item.replacement != cue.translation
                && !session.history.iter().enumerate().any(|(at, record)| {
                    !session.superseded.contains(&at)
                        && record.cue_id == cue.id
                        && record.suggestion.replacement == item.replacement
                        && record.decision != qa::decision::Decision::Pending
                })
        })
}

impl Asked {
    fn spot(cue: &Cue, doubts: &[Doubt]) -> Self {
        let tone = spot_check::only_tone(doubts);
        Self {
            key: String::new(),
            before: cue.translation.clone(),
            custom: None,
            ai: Vec::new(),
            label: if tone {
                "語氣或用詞"
            } else {
                doubts.first().map_or("可能有誤", Doubt::label)
            }
            .into(),
            detail: doubts
                .iter()
                .map(|doubt| format!("AI 的理由　{}", doubt.note))
                .collect::<Vec<_>>()
                .join("\n"),
            tone,
        }
    }

    fn new(
        project: &Project,
        suggestions: &[Suggestion],
        findings: &[Finding],
        cue: &Cue,
        disputes: &[DisputeReason],
    ) -> Self {
        let before = cue.translation.clone();
        // 改過鄰近句子的候選會過期，但仍是可參考的譯法。選用時會重新檢查。
        let own: Vec<_> = suggestions
            .iter()
            .find(|item| item.cue_id == cue.id)
            .or_else(|| undecided(project, cue))
            .into_iter()
            .cloned()
            .collect();
        // 成組候選通過的是整組檢查，不能拆開套用。
        let unit = project
            .review_session
            .units
            .iter()
            .rev()
            .filter(|_| project.settings.advanced.review_v5 && !own.is_empty())
            .find(|unit| {
                unit.suggestions.len() > 1 && unit.suggestions.iter().any(|i| i.cue_id == cue.id)
            });
        let ai = unit.map_or(own, |unit| unit.suggestions.clone());
        // 有候選就一定同時標成「待處理」，不必再說一次。
        let mut disputes: Vec<_> = disputes.iter().collect();
        if !ai.is_empty() {
            disputes.retain(|reason| {
                !matches!(reason, DisputeReason::Finding(index) if findings[*index].code == "review_pending")
            });
        }
        let mut label = disputes
            .first()
            .map_or(DisputeReason::Candidate.label(findings), |reason| {
                reason.label(findings)
            })
            .to_owned();
        if disputes.len() > 1 {
            label.push_str(&format!("等 {} 項", disputes.len()));
        }
        let mut detail: Vec<String> = disputes
            .iter()
            .filter(|reason| !matches!(reason, DisputeReason::Candidate))
            .map(|reason| reason.detail(findings))
            .collect();
        detail.extend(
            ai.iter()
                .filter(|item| {
                    item.cue_id == cue.id && !["", "智慧審校建議"].contains(&item.reason.trim())
                })
                .map(|item| format!("AI 建議的理由　{}", item.reason)),
        );
        let term = disputes.iter().find_map(|reason| match reason {
            DisputeReason::Finding(index) if findings[*index].code.starts_with("term_") => {
                Some(findings[*index].detail.as_str())
            }
            _ => None,
        });
        let key = if unit.is_some() {
            let ids: Vec<_> = ai.iter().map(|item| item.cue_id).collect();
            format!("unit {ids:?}")
        } else if let Some(term) = term.filter(|_| ai.is_empty()) {
            label = "同一個名詞".into();
            format!("term {term}")
        } else {
            let replacement = ai.first().map(|item| item.replacement.as_str());
            format!(
                "same {:?}",
                (cue.original.trim(), &before, replacement, &detail)
            )
        };
        Self {
            key,
            before,
            custom: None,
            ai,
            label,
            detail: detail.join("\n"),
            tone: false,
        }
    }

    pub(super) fn replacement(&self, id: usize) -> Option<&str> {
        self.ai
            .iter()
            .find(|item| item.cue_id == id)
            .map(|item| item.replacement.as_str())
    }

    fn offers(&self, id: usize, text: &str) -> bool {
        self.before == text
            || self.custom.as_deref() == Some(text)
            || self.replacement(id) == Some(text)
    }
}

/// 補上新疑點，並把同一句、同一組或同一個名詞併成一題。
pub(super) fn collect(
    project: &Project,
    suggestions: &[Suggestion],
    findings: &[Finding],
    rows: &mut [ReviewRow],
    asked: &mut BTreeMap<usize, Asked>,
) -> Vec<Vec<usize>> {
    let mut questions: Vec<Vec<usize>> = Vec::new();
    let mut groups = HashMap::<String, usize>::new();
    for row in rows {
        let Some(cue) = project.cues.get(row.index) else {
            continue;
        };
        let known = asked
            .get(&cue.id)
            .is_some_and(|item| row.passed || item.offers(cue.id, &cue.translation));
        if !known {
            asked.remove(&cue.id);
            if row.disputes.is_empty() {
                continue;
            }
            asked.insert(
                cue.id,
                Asked::new(project, suggestions, findings, cue, &row.disputes),
            );
        }
        let item = &asked[&cue.id];
        if row.disputes.is_empty() {
            // 採用後又取消確認，仍要請使用者決定。
            row.disputes.push(if item.ai.is_empty() {
                DisputeReason::Pending
            } else {
                DisputeReason::Candidate
            });
        }
        if let Some(&at) = groups.get(&item.key) {
            questions[at].push(row.index);
        } else {
            groups.insert(item.key.clone(), questions.len());
            questions.push(vec![row.index]);
        }
    }
    questions
}

fn shown(id: usize, text: &str) -> String {
    final_review::export_text(id, text).unwrap_or_else(|_| "尚無譯文".into())
}

impl FinalReview {
    /// 現在這個分頁的題目。
    pub(super) fn deck(&self) -> &Vec<Vec<usize>> {
        if self.browser.filter == CueFilter::Spot {
            &self.spots
        } else {
            &self.questions
        }
    }

    /// 重整抽查題目。選過或改過的留在原位，變成必看的就讓給「想請你看」。
    pub(super) fn collect_spots(&mut self, project: &Project) {
        self.spots.clear();
        let mut tones = Vec::new();
        for row in &mut self.rows {
            row.spotted = false;
            let (cue, shown) = (&project.cues[row.index], &self.rendered[row.index]);
            let asked = &mut self.browser.spot_asked;
            let known = row.disputes.is_empty()
                && asked
                    .get(&cue.id)
                    .is_some_and(|item| row.passed || item.offers(cue.id, &cue.translation));
            if !known {
                asked.remove(&cue.id);
                let Some(Verdict::Doubt(doubts)) = spot_check::verdict(&project.spot_checks, shown)
                    .filter(|_| row.disputes.is_empty())
                else {
                    continue;
                };
                asked.insert(cue.id, Asked::spot(cue, doubts));
            }
            row.spotted = true;
            if asked[&cue.id].tone {
                tones.push(vec![row.index]);
            } else {
                self.spots.push(vec![row.index]);
            }
        }
        self.spot_main = self.spots.len();
        self.spot_tones = tones.len();
        if self.browser.tones_open {
            self.spots.append(&mut tones);
        }
        self.count_spots(project);
    }

    pub(super) fn question_of(&self, index: usize) -> Option<&Vec<usize>> {
        self.deck().iter().find(|ids| ids.contains(&index))
    }

    fn row(&self, index: usize) -> &ReviewRow {
        &self.rows[self
            .rows
            .binary_search_by_key(&index, |row| row.index)
            .expect("題目只收清單裡的句子")]
    }

    fn asked(&self, index: usize) -> &Asked {
        let id = self.rendered[index].id;
        if self.browser.filter == CueFilter::Spot {
            &self.browser.spot_asked[&id]
        } else {
            &self.browser.asked[&id]
        }
    }

    pub(super) fn answered(&self, question: &[usize]) -> bool {
        question.iter().all(|&index| self.row(index).passed)
    }

    /// 原文和譯文都相同才能套用同一個改法。
    fn same_text(&self, question: &[usize]) -> bool {
        question.iter().all(|&index| {
            self.rendered[index].original.trim() == self.rendered[question[0]].original.trim()
                && self.asked(index).before == self.asked(question[0]).before
        })
    }
}

impl Studio {
    fn question_idle(&self) -> bool {
        self.flow.dialog.is_none()
            && self.cancel.is_none()
            && !self.starting
            && self.inline_editor.is_none()
            && !self.blind_review_open()
            && self.final_review.as_ref().is_some_and(|r| !r.cards_running)
    }

    pub(super) fn confirm_rows(&mut self, indices: &[usize]) -> Result<(), String> {
        let review = self.final_review.as_mut().ok_or("終審已關閉")?;
        let ids: Vec<_> = indices
            .iter()
            .map(|&index| review.rendered[index].id)
            .collect();
        let added =
            self.project
                .pass_translations(&review.rendered, &review.report.digest, &ids)?;
        for row in &mut review.rows {
            row.passed |= indices.contains(&row.index);
        }
        if !added.is_empty() {
            self.revision += 1;
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            for id in added {
                eprintln!("SMOKE_FINAL_PASS {id} true");
            }
        }
        Ok(())
    }

    /// 把整題換成選中的譯文。全部成功才算數，失敗由呼叫端還原。
    fn set_answer(&mut self, question: &[usize], answer: Answer) -> Result<(), String> {
        let review = self.final_review.as_ref().ok_or("終審已關閉")?;
        let mut seen = HashSet::new();
        let mut wanted = Vec::new();
        for &index in question {
            let item = review.asked(index);
            match answer {
                Answer::Keep => {}
                Answer::Before => wanted.push(Suggestion {
                    cue_id: review.rendered[index].id,
                    evidence: String::new(),
                    reason: String::new(),
                    replacement: item.before.clone(),
                }),
                Answer::Ai => {
                    wanted.extend(item.ai.iter().filter(|s| seen.insert(s.cue_id)).cloned());
                }
            }
        }
        let differs = |project: &Project, item: &Suggestion| {
            project
                .cues
                .iter()
                .any(|cue| cue.id == item.cue_id && cue.translation != item.replacement)
        };
        wanted.retain(|item| differs(&self.project, item));
        // 使用者自己改字留下的鎖，由使用者改選時可以解開。原檔的鎖不動。
        for item in &wanted {
            let index = self.project.cues.iter().position(|c| c.id == item.cue_id);
            let index = index.ok_or("字幕已變更，請重新開啟終審")?;
            if !self.can_edit_translation(index) {
                return Err("字幕已鎖定，譯文沒有變更".into());
            }
            self.project.cues[index].locked = false;
        }
        // 先走原本的候選決定，保留審校紀錄。已失效的候選再重新檢查後套用。
        for &index in question {
            let id = self.project.cues[index].id;
            if self.suggestions.iter().any(|item| item.cue_id == id) {
                self.selected = index;
                self.journey_decide(answer == Answer::Ai);
            }
        }
        wanted.retain(|item| differs(&self.project, item));
        if wanted.is_empty() {
            return Ok(());
        }
        if answer == Answer::Ai {
            self.project =
                stage_v5(&self.project, &wanted).ok_or("AI 建議沒有通過檢查，目前譯文已保留")?;
        } else {
            for item in &wanted {
                let cue = self.project.cues.iter().find(|cue| cue.id == item.cue_id);
                let version = cue.map_or(0, |cue| cue.version);
                if !engine::apply_translation(
                    &mut self.project,
                    item.cue_id,
                    version,
                    item.replacement.clone(),
                ) {
                    return Err("字幕版本已達上限，譯文沒有變更".into());
                }
            }
        }
        self.project
            .series
            .manual_cues
            .extend(wanted.iter().map(|item| item.cue_id));
        self.revision += 1;
        Ok(())
    }

    pub(super) fn answer_question(&mut self, index: usize, answer: Answer, cx: &mut Context<Self>) {
        if !self.question_idle() {
            return;
        }
        let Some(question) = self
            .final_review
            .as_ref()
            .and_then(|review| review.question_of(index))
            .cloned()
        else {
            return;
        };
        let (previous, revision) = (self.project.clone(), self.revision);
        let history = std::mem::take(&mut self.history);
        let result = self.set_answer(&question, answer);
        self.history = history;
        self.selected = question[0];
        let result = result.and_then(|()| {
            if self.revision != revision {
                self.preview_cache.invalidate();
                self.restore_review();
                self.open_final_review(cx);
                if self.final_review.is_none() {
                    return Err(self.status.clone());
                }
            }
            self.confirm_rows(&question)
        });
        match result {
            Ok(()) => {
                self.record_change(
                    &previous,
                    match answer {
                        Answer::Keep => "確認譯文",
                        Answer::Before => "換回原本譯文",
                        Answer::Ai => "改用 AI 建議",
                    },
                );
                self.status = if question.len() > 1 {
                    format!("已選好，{} 句一起確認", question.len())
                } else {
                    format!("第 {} 句已選好", self.project.cues[index].id)
                };
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!(
                        "SMOKE_FINAL_ANSWER {} {answer:?}",
                        self.project.cues[question[0]].id
                    );
                }
            }
            Err(error) => {
                self.project = previous;
                self.preview_cache.invalidate();
                self.restore_review();
                self.open_final_review(cx);
                self.status = error;
            }
        }
        cx.notify();
    }

    fn reopen_question(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.question_idle() {
            return;
        }
        let Some(review) = &mut self.final_review else {
            return;
        };
        let Some(question) = review.question_of(index).cloned() else {
            return;
        };
        let previous = self.project.clone();
        if let Some(progress) = &mut self.project.final_review_progress {
            for &index in &question {
                progress.passes.remove(&review.rendered[index].id);
            }
        }
        for row in &mut review.rows {
            row.passed &= !question.contains(&row.index);
        }
        self.record_change(&previous, "取消確認");
        self.revision += 1;
        self.status = "已取消確認，譯文沒有變更".into();
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_FINAL_REOPEN {}", self.project.cues[question[0]].id);
        }
        cx.notify();
    }

    fn edited_together(&self, index: usize) -> Vec<usize> {
        self.final_review
            .as_ref()
            .filter(|review| review.browser.filter == CueFilter::Disputed)
            .and_then(|review| {
                review
                    .question_of(index)
                    .filter(|question| review.same_text(question))
                    .cloned()
            })
            .unwrap_or_else(|| vec![index])
    }

    pub(crate) fn question_edit_label(&self) -> String {
        match self.edited_together(self.selected).len() {
            1 => "譯文（儲存後就算你確認過）".into(),
            count => format!("譯文（儲存後 {count} 句一起改好並確認）"),
        }
    }

    /// 從題目改字時，同文同譯的句子一起換。
    pub(super) fn apply_edit_to_question(&mut self, index: usize) -> Vec<usize> {
        let same = self.edited_together(index);
        let text = self.project.cues[index].translation.clone();
        let changed: Vec<_> = same
            .into_iter()
            .filter(|&other| {
                if other == index {
                    return true;
                }
                if !self.can_edit_translation(other) {
                    return false;
                }
                // 和單句手改一樣，改完就鎖定。
                let cue = &mut self.project.cues[other];
                cue.locked = false;
                let (id, version) = (cue.id, cue.version);
                engine::apply_translation(&mut self.project, id, version, text.clone())
                    && engine::toggle_lock(&mut self.project, id)
            })
            .collect();
        for &other in &changed {
            let id = self.project.cues[other].id;
            self.project.series.manual_cues.insert(id);
            if let Some(review) = &mut self.final_review {
                let browser = &mut review.browser;
                for asked in [&mut browser.asked, &mut browser.spot_asked] {
                    if let Some(item) = asked.get_mut(&id) {
                        item.custom = Some(text.clone());
                    }
                }
            }
        }
        if changed.len() > 1 {
            self.preview_cache.invalidate();
            self.restore_review();
        }
        changed
    }

    /// P 確認目前譯文，並移到下一題還沒決定的。
    pub(super) fn confirm_selected_question(&mut self, cx: &mut Context<Self>) {
        let index = self.selected;
        let Some((answered, ready)) = self.final_review.as_ref().and_then(|review| {
            let question = review.question_of(index)?;
            Some((
                review.answered(question),
                question.iter().all(|&i| review.row(i).has_translation),
            ))
        }) else {
            return;
        };
        if !ready || !self.question_idle() {
            return;
        }
        // 已選好的題目只換題，不重複確認。
        if !answered {
            self.answer_question(index, Answer::Keep, cx);
        }
        let next = self.final_review.as_ref().and_then(|review| {
            let open = |q: &&Vec<usize>| !review.answered(q);
            review
                .deck()
                .iter()
                .skip_while(|q| !q.contains(&index))
                .skip(1)
                .find(open)
                .or_else(|| review.deck().iter().find(open))
                .map(|q| q[0])
        });
        if let Some(next) = next {
            self.select_final_cue(next, cx);
        }
    }

    fn answer_box(
        &self,
        id: (&'static str, usize),
        title: &'static str,
        lines: Vec<String>,
        state: (bool, bool),
        cx: &mut Context<Self>,
        answer: Option<Answer>,
    ) -> Stateful<Div> {
        let (green, answered) = state;
        let index = id.1;
        div()
            .id(id)
            .flex_1()
            .min_w_0()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(rgb(if green { GREEN } else { BORDER }))
            .bg(rgb(if green { GREEN_TINT } else { PAPER }))
            .text_color(rgb(if green { GREEN } else { INK }))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(rgb(if green { GREEN } else { MUTED }))
                    .child(title)
                    .when(green && answered, |line| line.child("✓ 已選")),
            )
            .children(lines.into_iter().map(|line| {
                div()
                    .line_height(px(24.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(line)
            }))
            .when_some(answer, |card, answer| {
                card.cursor_pointer()
                    .hover(|card| card.border_color(rgb(GREEN)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.answer_question(index, answer, cx)
                    }))
            })
    }

    fn question_card(
        &self,
        review: &FinalReview,
        question: &[usize],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let first = question[0];
        let asked = review.asked(first);
        let answered = review.answered(question);
        let same = review.same_text(question);
        let translated = question.iter().all(|&i| review.row(i).has_translation);
        let now = |i: usize| self.project.cues[i].translation.as_str();
        let id = |i: usize| review.rendered[i].id;
        let is_before = question.iter().all(|&i| now(i) == review.asked(i).before);
        let has_ai = question
            .iter()
            .all(|&i| review.asked(i).replacement(id(i)).is_some());
        let is_ai = has_ai
            && question
                .iter()
                .all(|&i| review.asked(i).replacement(id(i)) == Some(now(i)));
        let lines = |text: &dyn Fn(usize) -> String| -> Vec<String> {
            if same {
                vec![text(first)]
            } else {
                question
                    .iter()
                    .map(|&i| format!("#{}　{}", id(i), text(i)))
                    .collect()
            }
        };
        let before = lines(&|i| {
            if now(i) == review.asked(i).before {
                export_translation(&review.rendered[i])
            } else {
                shown(id(i), &review.asked(i).before)
            }
        });
        let can_keep = question
            .iter()
            .all(|&i| final_review::export_text(id(i), &review.asked(i).before).is_ok());
        let options = div()
            .flex()
            .gap_2()
            .child(self.answer_box(
                ("final_current", first),
                if is_before {
                    "目前譯文"
                } else {
                    "原本譯文"
                },
                before,
                (is_before && translated, answered),
                cx,
                can_keep.then_some(if is_before {
                    Answer::Keep
                } else {
                    Answer::Before
                }),
            ))
            .when(has_ai, |options| {
                options.child(self.answer_box(
                    ("final_ai", first),
                    "AI 建議",
                    lines(&|i| {
                        shown(
                            id(i),
                            review.asked(i).replacement(id(i)).unwrap_or_default(),
                        )
                    }),
                    (is_ai, answered),
                    cx,
                    Some(if is_ai { Answer::Keep } else { Answer::Ai }),
                ))
            })
            .when(!is_before && !is_ai, |options| {
                options.child(self.answer_box(
                    ("final_custom", first),
                    "你改的",
                    lines(&|i| export_translation(&review.rendered[i])),
                    (translated, answered),
                    cx,
                    translated.then_some(Answer::Keep),
                ))
            });
        let heading = if question.len() == 1 {
            format!("#{}", id(first))
        } else {
            let ids: Vec<_> = question.iter().map(|&i| format!("#{}", id(i))).collect();
            format!("{} 句一起決定　{}", question.len(), ids.join("、"))
        };
        // 不同句子不能共用一次改字，各給一個入口。
        let edits: Vec<(usize, String)> = if same {
            vec![(first, "自己改".into())]
        } else {
            question
                .iter()
                .map(|&i| (i, format!("自己改 #{}", id(i))))
                .collect()
        };
        div()
            .id(("final_question", first))
            .flex_shrink_0()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(if question.contains(&self.selected) {
                0xfdf6ee
            } else {
                PAPER
            }))
            .flex()
            .flex_col()
            .gap_2()
            .on_click(cx.listener(move |this, _, _, cx| this.select_final_cue(first, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(div().min_w_0().text_color(rgb(MUTED)).child(heading))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(rgb(ACCENT))
                            .child(asked.label.clone()),
                    )
                    .child(review_badge(review.row(first), answered))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .ml_auto()
                            .children(edits.into_iter().map(|(index, label)| {
                                if self.can_edit_translation(index) {
                                    review_button("final_question_edit", label)
                                        .id(("final_question_edit", index))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.edit_final_cue(index, cx);
                                        }))
                                } else {
                                    review_button("final_question_edit", "已鎖定")
                                        .id(("final_question_edit", index))
                                        .opacity(0.45)
                                        .cursor_default()
                                }
                            }))
                            .child(
                                review_button("final_question_more", "看前後句")
                                    .id(("final_question_more", first))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.select_final_cue(first, cx);
                                        this.filter_final_cues(CueFilter::All, cx);
                                    })),
                            )
                            .when(self.video_source.is_some(), |row| {
                                row.child(
                                    review_button("final_question_play", "聽原音")
                                        .id(("final_question_play", first))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.select_final_cue(first, cx);
                                            this.play_final_clip(cx);
                                        })),
                                )
                            })
                            .when(answered, |row| {
                                row.child(
                                    review_button("final_question_reopen", "取消確認")
                                        .id(("final_question_reopen", first))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.reopen_question(first, cx);
                                        })),
                                )
                            }),
                    ),
            )
            .children(
                lines(&|i| review.rendered[i].original.clone())
                    .into_iter()
                    .map(|line| div().font_weight(gpui::FontWeight::SEMIBOLD).child(line)),
            )
            .when(!asked.detail.is_empty(), |card| {
                card.children(
                    asked
                        .detail
                        .lines()
                        .map(|line| review_caption(line.to_owned())),
                )
            })
            .child(options)
    }

    pub(super) fn question_page(&self, review: &FinalReview, cx: &mut Context<Self>) -> Div {
        let spot = review.browser.filter == CueFilter::Spot;
        let deck = review.deck();
        // 抽查的句數只算主要清單，不因展開語氣類而變動。
        let asked: usize = if spot {
            review.spot_main
        } else {
            deck.iter().map(Vec::len).sum()
        };
        let open = if spot {
            review.spot_open_count()
        } else {
            review.disputed_count()
        };
        let names = if spot {
            0
        } else {
            self.project.glossary.pending.len()
        };
        let at = deck
            .iter()
            .position(|question| question.contains(&self.selected))
            .unwrap_or(0);
        let page = at / QUESTIONS_PER_PAGE;
        let pages = deck.len().div_ceil(QUESTIONS_PER_PAGE).max(1);
        let head = |page: usize| {
            deck.get(page * QUESTIONS_PER_PAGE)
                .map(|question| question[0])
        };
        let turn = |id, label, target: Option<usize>, cx: &mut Context<Self>| {
            review_button(id, label)
                .when_some(target, |button, index| {
                    button.on_click(
                        cx.listener(move |this, _, _, cx| this.select_final_cue(index, cx)),
                    )
                })
                .when(target.is_none(), |button| {
                    button.opacity(0.45).cursor_default()
                })
        };
        let title = if spot {
            match (asked, open) {
                (0, _) if review.spots_read() => "沒有句子需要優先看".to_owned(),
                (0, _) => "還沒有可疑的句子".to_owned(),
                (_, 0) => format!("{asked} 句都看過了"),
                _ => format!("{asked} 句可以優先看"),
            }
        } else if asked == 0 {
            "沒有句子需要你確認".to_owned()
        } else if open == 0 {
            format!("{asked} 句都確認好了")
        } else {
            format!("{asked} 句想請你看看")
        };
        let help = if spot {
            "選看，不影響匯出。AI 也可能多疑，沒問題就不用動。".to_owned()
        } else if asked == 0 {
            if review.spot_main == 0 {
                "可以直接匯出。想再看一遍，按上方的「全部字幕」。".to_owned()
            } else {
                "可以直接匯出。想多看幾句，按上方的「優先抽查」。".to_owned()
            }
        } else {
            let merged = if deck.len() < asked {
                format!("同類的已合併成 {} 題。", deck.len())
            } else {
                String::new()
            };
            format!("{merged}綠色是現在會匯出的那句，點哪句就選哪句。")
        };
        review_card()
            .flex_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_3()
                    .flex_shrink_0()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    )
                    .child(review_caption(help))
                    .when(
                        deck.iter().any(|question| !review.answered(question)),
                        |header| {
                            header.child(
                                div()
                                    .ml_auto()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child("P 確認綠色 · ←／→ 換題"),
                            )
                        },
                    )
                    .when(names > 0, |header| {
                        header.child(
                            div()
                                .text_sm()
                                .text_color(rgb(ACCENT))
                                .child(format!("另有 {names} 個譯名還沒確認，請按「查看詞表」")),
                        )
                    }),
            )
            .when(spot, |card| card.child(self.spot_bar(review, cx)))
            .child(
                div()
                    .id("final_questions")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&review.browser.list_scroll)
                    .flex()
                    .flex_col()
                    .children(
                        deck.iter()
                            .enumerate()
                            .skip(page * QUESTIONS_PER_PAGE)
                            .take(QUESTIONS_PER_PAGE)
                            .map(|(at, question)| {
                                let card = self.question_card(review, question, cx);
                                // 和第一張卡片放在同一格，捲動位置才對得上題號。
                                if spot && at == review.spot_main {
                                    div()
                                        .flex_shrink_0()
                                        .child(self.tone_bar(review, cx))
                                        .child(card)
                                        .into_any_element()
                                } else {
                                    card.into_any_element()
                                }
                            }),
                    )
                    .when(
                        spot && !review.browser.tones_open
                            && review.spot_tones > 0
                            && page + 1 == pages,
                        |list| list.child(self.tone_bar(review, cx)),
                    ),
            )
            .when(pages > 1, |card| {
                card.child(
                    div()
                        .flex()
                        .justify_center()
                        .items_center()
                        .gap_3()
                        .p_2()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .child(turn(
                            "final_questions_prev",
                            "上一頁",
                            page.checked_sub(1).and_then(head),
                            cx,
                        ))
                        .child(review_caption(format!("{} / {pages} 頁", page + 1)))
                        .child(turn("final_questions_next", "下一頁", head(page + 1), cx)),
                )
            })
    }

    /// 匯出列固定在底部，隨時看得到還有幾句沒確認。
    pub(super) fn final_export_bar(&self, review: &FinalReview, cx: &mut Context<Self>) -> Div {
        let missing = review.missing_count();
        let open = review.disputed_count();
        let (title, help) = if missing > 0 {
            (format!("還有 {missing} 句沒有譯文"), "補上譯文才能正式匯出")
        } else if open > 0 {
            (format!("還有 {open} 句未確認"), "沒看的照綠色譯文匯出")
        } else {
            (
                "都處理好了".to_owned(),
                if review.spot_open_count() > 0 {
                    "可以直接匯出，也可看「優先抽查」"
                } else {
                    "可以直接匯出"
                },
            )
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .text_right()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(help)),
            )
            .child(self.ass_button("final_ass", cx))
            .child(if missing > 0 {
                review_button("final_missing", "看缺譯的句子")
                    .py_2()
                    .bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = this.final_review.as_ref().and_then(|review| {
                            review
                                .rows
                                .iter()
                                .find(|row| !row.has_translation)
                                .map(|row| row.index)
                        });
                        this.filter_final_cues(CueFilter::Disputed, cx);
                        if let Some(index) = next {
                            this.select_final_cue(index, cx);
                        }
                    }))
            } else {
                self.passed_export_button(
                    if open > 0 {
                        "其餘照綠色譯文，匯出 SRT"
                    } else {
                        "正式匯出 SRT"
                    },
                    cx,
                )
                .py_2()
            })
    }
}
