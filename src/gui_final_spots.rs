//! 「優先抽查」分頁：背景重讀沒有疑點的句子，可疑的列出來選看。
//! 結果和「想請你看」分開，題數不會中途變多，也不擋匯出。
use super::*;
use subtitle_crew::spot_check::{self, Verdict};

/// 評讀用的服務設定，全片評讀和抽查共用。
pub(super) struct Critic {
    pub endpoint: String,
    pub model: String,
    pub limit: u32,
    pub tuning: subtitle_crew::model::ModelTuning,
    pub local: bool,
}

/// 離開終審或換檔時一起丟掉，丟掉就停止。
pub(super) struct SpotRun {
    stop: Arc<AtomicBool>,
    needs_key: bool,
}

impl Drop for SpotRun {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// 沒標疑點的句子讀到哪裡。`unread` 是送過但回覆不能採信的句數。
#[derive(Clone, Copy, Default)]
pub(super) struct SpotCounts {
    done: usize,
    total: usize,
    unread: usize,
}

/// 一批的下一步。
enum Step {
    Wait,
    Stop,
    Read(Box<(spot_check::Batch, Critic, Vec<qa::Term>)>),
}

/// 只有本機服務才自動送出字幕，區域網路和網際網路都要使用者按下。
fn is_local(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).ok().is_some_and(|url| {
        matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            && matches!(url.scheme(), "http" | "https")
    })
}

impl FinalReview {
    /// 只抽沒有疑點、也還沒確認過的句子。
    fn spot_wanted(&self, index: usize) -> bool {
        self.rows
            .binary_search_by_key(&index, |row| row.index)
            .is_ok_and(|at| {
                let row = &self.rows[at];
                row.disputes.is_empty()
                    && !row.passed
                    && row.has_translation
                    && !self.rendered[index].locked
            })
    }

    /// 重算句數，隨題目一起更新，不在每次重畫時計算。
    pub(super) fn count_spots(&mut self, project: &Project) {
        let mut counts = SpotCounts::default();
        for (index, cue) in self.rendered.iter().enumerate() {
            if self.spot_wanted(index) && spot_check::readable(cue) {
                let verdict = spot_check::verdict(&project.spot_checks, cue);
                counts.total += 1;
                counts.done += usize::from(verdict.is_some());
                counts.unread += usize::from(verdict == Some(&Verdict::Unread));
            }
        }
        self.spot_counts = counts;
    }

    pub(super) fn spots_read(&self) -> bool {
        self.spot_counts.done == self.spot_counts.total
    }

    pub(super) fn spot_open_count(&self) -> usize {
        self.spots[..self.spot_main]
            .iter()
            .filter(|question| !self.answered(question))
            .count()
    }
}

impl Studio {
    pub(super) fn critic(&self) -> Critic {
        let endpoint = self.project.settings.endpoint.clone();
        let local = is_local(&endpoint);
        let advanced = &self.project.settings.advanced;
        let mut tuning = advanced.tuning.clone();
        tuning.temperature = Some(0.0);
        Critic {
            endpoint,
            model: if self.review_model.is_empty() {
                self.project.settings.model.clone()
            } else {
                self.review_model.clone()
            },
            limit: advanced.max_output_tokens.max(2048),
            tuning,
            local,
        }
    }

    /// 全片評讀還有效時，每句都讀過了，不必再抽。
    fn spot_covered(&self) -> bool {
        self.project.independent_review.is_some()
            && self
                .final_review
                .as_ref()
                .is_some_and(|review| !review.independent_stale)
    }

    /// 進入終審就在背景開始。遠端服務可能計費，要使用者按下才送。
    pub(super) fn auto_spot_check(&mut self, cx: &mut Context<Self>) {
        let idle = self.final_review.as_ref().is_some_and(|review| {
            review.spot_run.is_none() && review.browser.spot_paused.is_none()
        });
        if idle && self.critic().local {
            self.start_spot_check(cx);
        }
    }

    fn pause_spot_check(&mut self, reason: &str, cx: &mut Context<Self>) {
        if let Some(review) = &mut self.final_review {
            review.spot_run = None;
            review.browser.spot_paused = Some(reason.into());
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_SPOT_PAUSED");
        }
        cx.notify();
    }

    fn spot_step(&self, token: &Arc<AtomicBool>, endpoint: &str, loaded: Option<&str>) -> Step {
        let Some(review) = self.final_review.as_ref().filter(|review| {
            review
                .spot_run
                .as_ref()
                .is_some_and(|run| Arc::ptr_eq(&run.stop, token))
        }) else {
            return Step::Stop;
        };
        let critic = self.critic();
        if critic.endpoint != endpoint || self.spot_covered() {
            return Step::Stop;
        }
        // 主要工作先做，抽查讓出模型。存檔期間也不改專案。
        if self.cancel.is_some() || self.starting || review.cards_running {
            return Step::Wait;
        }
        match spot_check::next_batch(
            &review.rendered,
            &self.project.spot_checks,
            spot_check::context_for(loaded.unwrap_or(&critic.model)),
            |index| review.spot_wanted(index),
        ) {
            Some(batch) => {
                let terms = self.project.settings.advanced.terms.clone();
                Step::Read(Box::new((batch, critic, terms)))
            }
            None => Step::Stop,
        }
    }

    fn start_spot_check(&mut self, cx: &mut Context<Self>) {
        let Critic {
            endpoint, local, ..
        } = self.critic();
        if endpoint.is_empty() || self.spot_covered() || self.blind_review_open() {
            return;
        }
        let Some(review) = &mut self.final_review else {
            return;
        };
        let SpotCounts { done, total, .. } = review.spot_counts;
        review.browser.spot_paused = None;
        if done == total {
            return;
        }
        let token = Arc::new(AtomicBool::new(false));
        review.spot_run = Some(SpotRun {
            stop: token.clone(),
            needs_key: !local,
        });
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_SPOT_STARTED {}", total - done);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let pause = std::time::Duration::from_millis(500);
            // 金鑰只留在這次抽查，不寫入進度檔。
            let mut key = String::new();
            if !local {
                let answer = cx
                    .background_executor()
                    .spawn(async { dialog(&["--password", "--title=輸入 API 金鑰"]) })
                    .await;
                let current = this.update(cx, |this, cx| {
                    let run = this
                        .final_review
                        .as_mut()
                        .and_then(|review| review.spot_run.as_mut())
                        .filter(|run| Arc::ptr_eq(&run.stop, &token));
                    let Some(run) = run else {
                        return false;
                    };
                    run.needs_key = false;
                    if answer.is_none() {
                        this.pause_spot_check("沒有輸入金鑰，尚未送出", cx);
                    }
                    cx.notify();
                    answer.is_some()
                });
                match (current, answer) {
                    (Ok(true), Some(answer)) => key = answer,
                    _ => return,
                }
            }
            // 進度檔可能記著上次的模型，附幾句要看現在載入的是哪個。
            let loaded = if local {
                let endpoint = endpoint.clone();
                cx.background_executor()
                    .spawn(async move { subtitle_crew::film::local_model_at(&endpoint).ok() })
                    .await
            } else {
                None
            };
            loop {
                let Ok(step) = this.update(cx, |this, _| {
                    this.spot_step(&token, &endpoint, loaded.as_deref())
                }) else {
                    return;
                };
                let (batch, critic, terms) = match step {
                    Step::Stop => break,
                    Step::Wait => {
                        cx.background_executor().timer(pause).await;
                        continue;
                    }
                    Step::Read(work) => *work,
                };
                let stop = token.clone();
                let key = key.clone();
                let mut found = Some(
                    cx.background_executor()
                        .spawn(async move {
                            spot_check::read(&batch, &terms, |prompt| {
                                if stop.load(Ordering::Acquire) {
                                    return Err("已停止".into());
                                }
                                subtitle_crew::provider::complete_reread(
                                    &critic.endpoint,
                                    &critic.model,
                                    &key,
                                    prompt,
                                    critic.limit,
                                    &critic.tuning,
                                )
                                .map(|result| result.0)
                            })
                        })
                        .await,
                );
                // 存檔或其他工作進行中先不寫入，等它結束。
                while let Some(result) = found.take() {
                    let waiting = this.update(cx, |this, cx| {
                        if token.load(Ordering::Acquire) {
                            return None;
                        }
                        if this.cancel.is_some() || this.starting {
                            return Some(result);
                        }
                        match result {
                            Ok(checks) => this.take_spot_checks(checks, cx),
                            Err(_) => {
                                this.pause_spot_check("模型服務沒有回應，已讀的結果都保留", cx)
                            }
                        }
                        None
                    });
                    match waiting {
                        Ok(Some(result)) => {
                            found = Some(result);
                            cx.background_executor().timer(pause).await;
                        }
                        Ok(None) => {}
                        Err(_) => return,
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                let Some(review) = &mut this.final_review else {
                    return;
                };
                if review
                    .spot_run
                    .as_ref()
                    .is_some_and(|run| Arc::ptr_eq(&run.stop, &token))
                {
                    review.spot_run = None;
                    #[cfg(test)]
                    if smoke_endpoint().is_some() {
                        eprintln!("SMOKE_SPOT_DONE {}", review.spot_main);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 結果跟著當時的文字存，讀取期間改過的句子不會套到舊結果。
    fn take_spot_checks(&mut self, checks: spot_check::Checks, cx: &mut Context<Self>) {
        self.project.spot_checks.extend(checks);
        if let Some(review) = &mut self.final_review {
            review.collect_spots(&self.project);
            if review.browser.filter == CueFilter::Spot
                && review.question_of(self.selected).is_none()
            {
                if let Some(first) = review.spots.first() {
                    self.selected = first[0];
                }
            }
        }
        cx.notify();
    }

    /// 展開就跳到第一句語氣類，收合就回到主要清單。
    fn toggle_tones(&mut self, cx: &mut Context<Self>) {
        let Some(review) = &mut self.final_review else {
            return;
        };
        let open = !review.browser.tones_open;
        review.browser.tones_open = open;
        review.collect_spots(&self.project);
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_SPOT_TONES {open} {}", review.spots.len());
        }
        let next = if open {
            review.spots.get(review.spot_main)
        } else if review.question_of(self.selected).is_none() {
            review.spots.last()
        } else {
            None
        }
        .map(|question| question[0]);
        if let Some(index) = next {
            self.select_final_cue(index, cx);
        }
        cx.notify();
    }

    pub(super) fn tone_bar(&self, review: &FinalReview, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .child(
                review_caption(format!(
                    "另有 {} 句只挑語氣或用詞，有空再看。",
                    review.spot_tones
                ))
                .flex_1()
                .min_w(px(240.)),
            )
            .child(
                review_button(
                    "spot_tones",
                    if review.browser.tones_open {
                        "收合"
                    } else {
                        "展開"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_tones(cx))),
            )
    }

    pub(super) fn spot_bar(&self, review: &FinalReview, cx: &mut Context<Self>) -> Div {
        let SpotCounts {
            done,
            total,
            unread,
        } = review.spot_counts;
        let running = review.spot_run.is_some();
        let unset = self.project.settings.endpoint.is_empty();
        let waiting = running && (self.cancel.is_some() || self.starting);
        let mut text = if self.spot_covered() {
            "這一版已做過逐條評讀，有疑點的句子都在「想請你看」。".to_owned()
        } else if done == total {
            "沒標疑點的句子都讀完了。沒列出來不代表一定正確。".to_owned()
        } else if review.spot_run.as_ref().is_some_and(|run| run.needs_key) {
            "等候輸入 API 金鑰，尚未送出。".to_owned()
        } else if waiting {
            format!("先讓其他工作用模型，已讀 {done} / {total} 句。")
        } else if running {
            format!("AI 正在背景重讀沒標疑點的句子，已讀 {done} / {total} 句。")
        } else if unset {
            format!(
                "還有 {} 句沒讀。按「返回引導」，到「翻譯設定」選好模型服務再回來。",
                total - done
            )
        } else if let Some(reason) = &review.browser.spot_paused {
            format!("{reason}。已讀 {done} / {total} 句。")
        } else if self.critic().local {
            format!("已讀 {done} / {total} 句。")
        } else {
            format!(
                "還有 {} 句可以重讀，會使用你設定的線上模型額度。",
                total - done
            )
        };
        if review.spot_tones > 0
            && !review.browser.tones_open
            && review.spot_main > questions::QUESTIONS_PER_PAGE
        {
            text.push_str(&format!(
                "另有 {} 句只挑語氣，收在最後一頁。",
                review.spot_tones
            ));
        }
        if unread > 0 {
            text.push_str(&format!("另有 {unread} 句 AI 讀不出結果。"));
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .child(review_caption(text).flex_1().min_w(px(240.)))
            .when(!self.spot_covered() && !unset && done < total, |bar| {
                bar.child(if running {
                    review_button("spot_pause", "暫停")
                        .on_click(cx.listener(|this, _, _, cx| this.pause_spot_check("已暫停", cx)))
                } else {
                    review_button(
                        "spot_start",
                        if done == 0 {
                            "開始抽查"
                        } else {
                            "繼續抽查"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.start_spot_check(cx)))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::is_local;

    #[test]
    fn spot_check_only_starts_alone_on_this_computer() {
        for local in [
            "http://localhost:8080/v1/chat/completions",
            "http://127.0.0.1:34567/v1/chat/completions",
            "http://[::1]:8080/v1/chat/completions",
        ] {
            assert!(is_local(local), "{local}");
        }
        for remote in [
            "https://api.example.com/v1/chat/completions",
            "http://127.0.0.1.example.com/v1/chat/completions",
            "http://localhost@example.com/v1/chat/completions",
            "http://192.168.1.20:8080/v1/chat/completions",
            "",
        ] {
            assert!(!is_local(remote), "{remote}");
        }
    }
}
