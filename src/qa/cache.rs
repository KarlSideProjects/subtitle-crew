//! Incremental review cache. Global statistics are recalculated each time.
use super::{check_terms, check_with_terms, extra, review_units, Finding, Report, Term};
use crate::model::Cue;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Cache {
    units: BTreeMap<usize, (String, Vec<Finding>)>,
}

impl Cache {
    pub fn refresh(&mut self, cues: &[Cue], terms: &[Term], options: &extra::Options) -> Report {
        let mut next = BTreeMap::new();
        let mut findings = Vec::new();
        let mut offset = 0;
        for ids in review_units(cues) {
            let Some(first) = ids.first().copied() else {
                continue;
            };
            let start = offset;
            offset += ids.len();
            let end = (start + ids.len()).min(cues.len());
            let context_start = start.saturating_sub(1);
            let context = &cues[context_start..end];
            let group = &cues[start..end];
            let key =
                serde_json::to_string(&(context, terms, options)).expect("cache serialization");
            let local = match self.units.get(&first) {
                Some((old_key, old_findings)) if old_key == &key => old_findings.clone(),
                _ => {
                    let mut local = check_with_terms(group, options, terms).findings;
                    local.retain(|finding| {
                        finding.code != "alignment"
                            && finding.code != "alignment_number"
                            && !finding.code.starts_with("semantic_")
                    });
                    local.extend(super::terms::check(group, &options.term_rules));
                    local.extend(check_terms(group, terms));
                    if start > 0 && cues[start].start_ms < cues[start - 1].end_ms {
                        local.push(Finding {
                            cue_id: first,
                            severity: super::Severity::Warning,
                            code: "overlap".into(),
                            detail: "與上一條字幕時間重疊".into(),
                        });
                    }
                    if start > 0
                        && !cues[start].translation.trim().is_empty()
                        && cues[start].translation.trim() == cues[start - 1].translation.trim()
                        && cues[start].original.trim() != cues[start - 1].original.trim()
                    {
                        local.push(Finding {
                            cue_id: first,
                            severity: super::Severity::Warning,
                            code: "duplicate".into(),
                            detail: "不同原文的相鄰譯文重複".into(),
                        });
                    }
                    local
                }
            };
            findings.extend(local.clone());
            next.insert(first, (key, local));
        }
        self.units = next;
        findings.extend(extra::check(cues, options));
        let alignment = super::guard::alignment(cues, terms);
        findings.extend(super::number_alignment(cues).into_iter().filter(|item| {
            !alignment
                .iter()
                .any(|existing| existing.cue_id == item.cue_id)
        }));
        findings.extend(alignment);
        findings.extend(super::semantic::findings(cues));
        extra::deduplicate(&mut findings);
        Report {
            total: cues.len(),
            translated: cues
                .iter()
                .filter(|c| !c.translation.trim().is_empty())
                .count(),
            findings,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn semantic_context_updates_across_units() {
        let mut cues = vec![
            Cue {
                id: 1,
                original: "The doctor is here.".into(),
                translation: "醫生來了。".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Yes, sir.".into(),
                translation: "是，長官。".into(),
                ..Default::default()
            },
        ];
        let mut cache = Cache::default();
        let options = extra::Options::default();
        assert!(cache
            .refresh(&cues, &[], &options)
            .findings
            .iter()
            .any(|f| f.code == "semantic_address"));
        cues[0].original = "The captain is here.".into();
        cues[0].translation = "隊長來了。".into();
        assert!(!cache
            .refresh(&cues, &[], &options)
            .findings
            .iter()
            .any(|f| f.code == "semantic_address"));
    }
    #[test]
    fn changing_neighbor_invalidates_results() {
        let mut cues = vec![
            Cue {
                id: 1,
                start_ms: 0,
                end_ms: 1000,
                original: "One.".into(),
                translation: "一".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                start_ms: 1100,
                end_ms: 2000,
                original: "Two.".into(),
                translation: "二".into(),
                ..Default::default()
            },
        ];
        let mut cache = Cache::default();
        assert!(!cache
            .refresh(&cues, &[], &extra::Options::default())
            .findings
            .iter()
            .any(|f| f.code == "overlap"));
        cues[0].end_ms = 1200;
        assert!(cache
            .refresh(&cues, &[], &extra::Options::default())
            .findings
            .iter()
            .any(|f| f.code == "overlap"));
    }
}

#[cfg(test)]
mod option_tests {
    use super::*;
    #[test]
    fn options_default_and_changes_invalidate_cache() {
        let defaults: extra::Options = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.max_lines, 2);
        let cues = vec![Cue {
            id: 1,
            original: "Hi.".into(),
            translation: "一二三".into(),
            start_ms: 0,
            end_ms: 1000,
            ..Default::default()
        }];
        let mut cache = Cache::default();
        assert!(!cache
            .refresh(&cues, &[], &defaults)
            .findings
            .iter()
            .any(|f| f.code == "lines"));
        let changed = extra::Options {
            max_line_chars: 2,
            ..defaults
        };
        assert!(cache
            .refresh(&cues, &[], &changed)
            .findings
            .iter()
            .any(|f| f.code == "lines"));
    }
}
