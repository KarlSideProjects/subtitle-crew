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

impl Studio {
    pub(super) fn studio_display(&self, pending: usize, issues: usize) -> Display {
        let flow = &self.flow;
        let active = self.starting || self.cancel.is_some();
        let smart = self.project.settings.advanced.review_v11 && flow.smart.total > 0;
        let (stage, title, count, fraction, next) =
            if !active && !self.project.glossary.pending.is_empty() {
                (
                    CatStage::Glossary,
                    "等待核對名詞",
                    format!("{} 個名詞待確認", self.project.glossary.pending.len()),
                    None,
                    "核對名詞並繼續",
                )
            } else if !active
                && (flow.error.is_some()
                    || flow.review_restart_needed
                    || self.project.review_session.needs_resume)
                && pending == 0
            {
                (
                    CatStage::Reviewing,
                    "審校尚未完成",
                    String::new(),
                    None,
                    "重新審校",
                )
            } else if active && (flow.reviewing || smart) {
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
            } else if active && flow.translating.is_none() {
                let total = self.project.cues.len();
                (
                    CatStage::Glossary,
                    "整理名詞",
                    format!("{} / {} 句", flow.scan.min(total), total),
                    ratio(flow.scan, total),
                    "確認名詞並開始翻譯",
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
                    "翻譯字幕",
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
    fn counts_never_invent_progress() {
        assert_eq!(ratio(0, 0), None);
        assert_eq!(ratio(15, 36), Some(15. / 36.));
        assert_eq!(ratio(1, 2), Some(0.5));
        assert_eq!(ratio(3, 2), Some(1.));
    }
}
