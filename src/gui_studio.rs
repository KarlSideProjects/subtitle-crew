use super::*;
use crate::gui_cat::CatStage;

#[derive(Default)]
pub(super) struct PreviewCache {
    cached: Option<(u64, usize, usize, usize, subtitle_crew::model::Cue)>,
    stale: Option<(u64, bool)>,
}

impl PreviewCache {
    pub(super) fn invalidate(&mut self) {
        self.cached = None;
        self.stale = None;
    }

    pub(super) fn stale_suggestions(
        &mut self,
        revision: u64,
        project: &Project,
        suggestions: &[qa::ai::Suggestion],
        prompts: &std::collections::HashMap<usize, String>,
        model: &str,
    ) -> bool {
        if self.stale.as_ref().is_none_or(|(old, _)| *old != revision) {
            let stale = suggestions.iter().any(|suggestion| {
                !review_prompt(project, suggestion.cue_id, model)
                    .as_ref()
                    .is_some_and(|prompt| prompts.get(&suggestion.cue_id) == Some(prompt))
            });
            self.stale = Some((revision, stale));
        }
        self.stale.expect("suggestion cache initialized").1
    }

    pub(super) fn get(
        &mut self,
        revision: u64,
        cues: &[subtitle_crew::model::Cue],
    ) -> (usize, subtitle_crew::model::Cue) {
        let source = cues.as_ptr() as usize;
        if self
            .cached
            .as_ref()
            .is_none_or(|(old_revision, old_source, old_len, _, _)| {
                *old_revision != revision || *old_source != source || *old_len != cues.len()
            })
        {
            let pending = cues
                .iter()
                .filter(|cue| cue.translation.trim().is_empty())
                .count();
            let cue = cues
                .iter()
                .rev()
                .find(|cue| !cue.translation.trim().is_empty())
                .or_else(|| cues.first())
                .cloned()
                .unwrap_or_default();
            self.cached = Some((revision, source, cues.len(), pending, cue));
        }
        let (_, _, _, pending, cue) = self.cached.as_ref().expect("preview cache initialized");
        (*pending, cue.clone())
    }
}

pub(super) struct Display {
    pub(super) stage: CatStage,
    pub(super) title: &'static str,
    pub(super) count: String,
    pub(super) fraction: Option<f32>,
    pub(super) next: &'static str,
}

fn ratio(done: usize, total: usize) -> Option<f32> {
    (total > 0).then(|| done.min(total) as f32 / total as f32)
}

fn stopped_stage(station: Option<usize>) -> CatStage {
    match station {
        Some(1) => CatStage::Glossary,
        Some(2) => CatStage::Translating,
        Some(3) => CatStage::Reviewing,
        _ => CatStage::Reading,
    }
}

fn review_error(flow: &crate::gui_flow::Flow, active: bool) -> bool {
    !active && flow.error.is_some() && flow.error_station == Some(3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkflowState {
    Cancelling,
    Scanning,
    Translating,
    Reviewing,
    Repairing,
    Cancelled,
    Blocked,
    NeedsDecision,
    Complete,
    Ready,
}

#[allow(clippy::too_many_arguments)]
fn workflow_state(
    active: bool,
    stopping: bool,
    stopped: bool,
    reviewing: bool,
    translating: bool,
    pending: usize,
    total: usize,
    failed: bool,
    issues: usize,
    loaded: bool,
) -> WorkflowState {
    if active && stopping {
        WorkflowState::Cancelling
    } else if active && reviewing {
        WorkflowState::Reviewing
    } else if active && translating {
        WorkflowState::Translating
    } else if active {
        WorkflowState::Scanning
    } else if stopped {
        WorkflowState::Cancelled
    } else if failed {
        WorkflowState::Blocked
    } else if pending > 0 && pending < total {
        WorkflowState::Repairing
    } else if pending > 0 {
        WorkflowState::Ready
    } else if issues > 0 {
        WorkflowState::NeedsDecision
    } else if loaded {
        WorkflowState::Complete
    } else {
        WorkflowState::Ready
    }
}

impl WorkflowState {
    pub(super) fn status(self) -> &'static str {
        match self {
            Self::Cancelling => "正在取消，進度會保留",
            Self::Scanning | Self::Translating | Self::Reviewing => "正在處理",
            Self::Repairing => "等待補翻未翻句",
            Self::Cancelled => "已取消，進度已保留",
            Self::Blocked => "工作未完成",
            Self::NeedsDecision => "等待人工確認",
            Self::Complete => "處理完成",
            Self::Ready => "尚未開始",
        }
    }
    pub(super) fn station(self, pending: usize) -> usize {
        if pending > 0
            && matches!(
                self,
                Self::Blocked | Self::Cancelled | Self::Repairing | Self::Ready
            )
        {
            2
        } else {
            match self {
                Self::Scanning => 1,
                Self::Translating | Self::Repairing => 2,
                Self::Reviewing | Self::Blocked => 3,
                Self::NeedsDecision => 4,
                _ => 5,
            }
        }
    }
    pub(super) fn action(self, pending: usize) -> String {
        if self == Self::Ready {
            "開始翻譯".into()
        } else if pending > 0 && self == Self::Blocked {
            format!("重試剩餘 {pending} 句")
        } else if pending > 0 {
            format!("繼續補翻剩餘 {pending} 句")
        } else if matches!(self, Self::Blocked | Self::Cancelled) {
            "接續審校".into()
        } else {
            "繼續".into()
        }
    }
}

impl Studio {
    pub(super) fn workflow_state(&self, pending: usize, issues: usize) -> WorkflowState {
        let active = self.starting || self.cancel.is_some();
        workflow_state(
            active,
            self.cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed)),
            self.flow.stopped,
            self.flow.reviewing || (self.flow.smart.total > 0 && self.flow.last_station == Some(3)),
            self.flow.translating.is_some(),
            pending,
            self.project.cues.len(),
            self.flow.error.is_some() || self.job_error || self.review_incomplete(),
            issues,
            !self.no_file && !self.project.cues.is_empty(),
        )
    }

    pub(super) fn studio_display(&self, pending: usize, issues: usize) -> Display {
        let flow = &self.flow;
        let active = self.starting || self.cancel.is_some();
        let state = self.workflow_state(pending, issues);
        let smart = crate::gui_flow::flow_text(&self.project.settings.advanced, self.mode).smart
            && flow.smart.total > 0;
        let (stage, title, count, fraction, next) = if state == WorkflowState::Cancelling {
            (
                stopped_stage(flow.last_station),
                "正在取消",
                String::new(),
                None,
                "已完成的進度會保留",
            )
        } else if self.starting {
            (
                CatStage::Reading,
                "準備工作",
                String::new(),
                None,
                "準備完成後開始處理",
            )
        } else if !active && flow.stopped {
            (
                stopped_stage(flow.last_station),
                "已取消",
                format!(
                    "已翻 {} 句，未翻 {} 句",
                    self.project.cues.len().saturating_sub(pending),
                    pending
                ),
                None,
                "進度已保留，可以繼續",
            )
        } else if !active && pending > 0 && (flow.error.is_some() || self.job_error) {
            (
                CatStage::Translating,
                "翻譯尚未完成",
                format!(
                    "已翻 {} 句，未翻 {} 句",
                    self.project.cues.len().saturating_sub(pending),
                    pending
                ),
                None,
                "進度已保留，可重試或手動修改未翻句",
            )
        } else if review_error(flow, active) {
            (
                CatStage::Reviewing,
                "審校尚未完成",
                format!(
                    "已翻 {} 句，未翻 {} 句",
                    self.project.cues.len().saturating_sub(pending),
                    pending
                ),
                None,
                if pending > 0 {
                    "已保留進度，先補翻未翻句，再處理未完成的審校"
                } else {
                    "已保留進度，重新審校未完成的部分"
                },
            )
        } else if !active
            && pending == 0
            && (flow.review_restart_needed || self.project.review_session.needs_resume)
        {
            (
                CatStage::Reviewing,
                "審校尚未完成",
                String::new(),
                None,
                "重新審校未完成的部分",
            )
        } else if state == WorkflowState::Reviewing {
            if smart && flow.smart.voting_active > 0 {
                (
                    CatStage::Verifying,
                    "複核建議",
                    format!(
                        "{} / {} 句",
                        flow.smart.voting_done, flow.smart.voting_total
                    ),
                    ratio(flow.smart.voting_done, flow.smart.voting_total),
                    "確認需要人工查看的建議",
                )
            } else if smart && flow.smart.editing_active > 0 {
                (
                    CatStage::Editing,
                    "校對字幕",
                    format!(
                        "{} / {} 句",
                        flow.smart.editing_done, flow.smart.editing_total
                    ),
                    ratio(flow.smart.editing_done, flow.smart.editing_total),
                    "複核修改建議",
                )
            } else if smart {
                (
                    CatStage::Reviewing,
                    "智慧審校",
                    format!("{} / {} 句", flow.smart.completed, flow.smart.total),
                    ratio(flow.smart.completed, flow.smart.total),
                    "確認需要人工查看的建議",
                )
            } else {
                (
                    CatStage::Reviewing,
                    flow.review_label,
                    format!("{} / {} 組", flow.done, flow.total),
                    ratio(flow.done, flow.total),
                    "繼續處理字幕",
                )
            }
        } else if state == WorkflowState::Scanning {
            let total = self.project.cues.len();
            (
                CatStage::Glossary,
                "整理名詞",
                format!("{} / {} 句", flow.scan.min(total), total),
                ratio(flow.scan, total),
                "整理完成後繼續翻譯",
            )
        } else if active || pending > 0 {
            let (translated, total, chars, all_chars) = flow.translation_counts.unwrap_or((
                self.project.cues.len().saturating_sub(pending),
                self.project.cues.len(),
                0,
                0,
            ));
            let count = if all_chars > 0 {
                format!("{chars}/{all_chars} 字 · {translated}/{total} 句")
            } else {
                format!("{translated} / {total} 句")
            };
            (
                CatStage::Translating,
                flow.translating.unwrap_or("翻譯字幕"),
                count,
                if all_chars > 0 {
                    ratio(chars, all_chars)
                } else {
                    ratio(translated, total)
                },
                "繼續翻譯並檢查譯文",
            )
        } else if issues > 0 {
            (
                CatStage::Editing,
                "等待人工確認",
                format!("{issues} 句待確認"),
                None,
                "查看並確認問題句",
            )
        } else {
            (
                CatStage::Reading,
                "準備工作",
                String::new(),
                None,
                "確認進度後繼續",
            )
        };
        Display {
            stage,
            title,
            count,
            fraction,
            next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_cache_refreshes_on_revision_source_and_explicit_invalidation() {
        let mut cache = PreviewCache::default();
        let mut first = vec![subtitle_crew::model::Cue {
            original: "a".into(),
            ..Default::default()
        }];
        assert_eq!(cache.get(1, &first).0, 1);
        first[0].translation = "譯".into();
        assert_eq!(cache.get(2, &first).0, 0);
        let second = vec![subtitle_crew::model::Cue {
            original: "b".into(),
            ..Default::default()
        }];
        assert_eq!(cache.get(2, &second).0, 1);
        first[0].translation.clear();
        cache.invalidate();
        assert_eq!(cache.get(2, &first).0, 1);
        assert_eq!(cache.get(2, &[]).0, 0);
    }

    #[test]
    fn review_failure_keeps_its_station_with_untranslated_lines() {
        let mut flow = crate::gui_flow::Flow::default();
        flow.error = Some("部分審校失敗".into());
        flow.error_station = Some(3);
        assert!(review_error(&flow, false));
        assert!(!review_error(&flow, true));
        flow.error_station = Some(1);
        assert!(!review_error(&flow, false));
        flow.error = None;
        flow.error_station = Some(3);
        assert!(!review_error(&flow, false));
    }

    #[test]
    fn cancelled_stage_tracks_the_interrupted_work() {
        assert!(matches!(stopped_stage(None), CatStage::Reading));
        assert!(matches!(stopped_stage(Some(1)), CatStage::Glossary));
        assert!(matches!(stopped_stage(Some(2)), CatStage::Translating));
        assert!(matches!(stopped_stage(Some(3)), CatStage::Reviewing));
    }

    #[test]
    fn counts_never_invent_progress() {
        assert_eq!(ratio(0, 0), None);
        assert_eq!(ratio(15, 36), Some(15. / 36.));
        assert_eq!(ratio(1, 2), Some(0.5));
        assert_eq!(ratio(3, 2), Some(1.));
    }

    #[test]
    fn workflow_state_matrix() {
        use WorkflowState::*;
        let state =
            |active, stopping, stopped, reviewing, translating, pending, failed, issues, loaded| {
                workflow_state(
                    active,
                    stopping,
                    stopped,
                    reviewing,
                    translating,
                    pending,
                    2500,
                    failed,
                    issues,
                    loaded,
                )
            };
        assert_eq!(
            state(true, true, false, true, true, 7, true, 188, true),
            Cancelling
        );
        assert_eq!(
            state(true, false, false, false, true, 7, true, 188, true),
            Translating
        );
        assert_eq!(
            state(true, false, false, true, false, 0, false, 0, true),
            Reviewing
        );
        assert_eq!(
            state(true, false, false, false, false, 7, false, 0, true),
            Scanning
        );
        assert_eq!(
            state(false, false, true, false, false, 7, true, 188, true),
            Cancelled
        );
        // 2493 translated, 7 missing, 379 tentative terms, 188 review cues, failed review.
        assert_eq!(
            state(false, false, false, false, false, 7, true, 188, true),
            Blocked
        );
        let blocked = state(false, false, false, false, false, 7, true, 188, true);
        assert_eq!(blocked.station(7), 2);
        assert_eq!(blocked.action(7), "重試剩餘 7 句");
        assert_eq!(blocked.status(), "工作未完成");
        assert_eq!(
            state(false, false, false, false, false, 7, false, 188, true),
            Repairing
        );
        assert_eq!(
            state(false, false, false, false, false, 0, false, 188, true),
            NeedsDecision
        );
        assert_eq!(
            state(false, false, false, false, false, 0, false, 0, true),
            Complete
        );
        assert_eq!(
            state(false, false, false, false, false, 0, false, 0, false),
            Ready
        );
    }
}
