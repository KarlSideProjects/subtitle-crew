//! Identify repeated dialogue only when its adjacent context is identical.
use crate::model::Cue;
use crate::{engine::TranslationConfig, qa, smart};
use std::collections::{HashMap, HashSet};

fn context(cue: &Cue) -> (&str, &str, bool) {
    (&cue.original, &cue.translation, cue.locked)
}

pub fn duplicates(cues: &[Cue]) -> HashMap<usize, usize> {
    let mut seen = HashMap::new();
    let mut duplicates = HashMap::new();
    for (index, cue) in cues.iter().enumerate() {
        if cue.locked || cue.translation.trim().is_empty() {
            continue;
        }
        let key = (
            index.checked_sub(1).and_then(|i| cues.get(i)).map(context),
            context(cue),
            cues.get(index + 1).map(context),
        );
        if let Some(first) = seen.get(&key) {
            duplicates.insert(cue.id, *first);
        } else {
            seen.insert(key, cue.id);
        }
    }
    duplicates
}

pub fn targets(
    cues: &[Cue],
    config: &TranslationConfig,
) -> (HashSet<usize>, HashMap<usize, usize>) {
    let mut duplicates = duplicates(cues);
    let prechecks = smart::precheck_findings(cues, config);
    let reasons = |id: &usize| {
        prechecks
            .get(id)
            .into_iter()
            .flatten()
            .map(|f| (&f.code, &f.detail))
            .collect::<Vec<_>>()
    };
    duplicates.retain(|id, first| reasons(id) == reasons(first));
    let targets = cues
        .iter()
        .filter(|c| {
            !c.locked && !c.translation.trim().is_empty() && !duplicates.contains_key(&c.id)
        })
        .map(|c| c.id)
        .collect();
    (targets, duplicates)
}

pub fn expand(
    outcome: &mut smart::Outcome,
    cues: &[Cue],
    config: &TranslationConfig,
    duplicates: &HashMap<usize, usize>,
) {
    outcome.counts.total += duplicates.len();
    let prechecks = smart::precheck_findings(cues, config);
    let mut ordered: Vec<_> = duplicates.iter().collect();
    ordered.sort_by_key(|(id, _)| **id);
    for (id, first) in ordered {
        if let Some(findings) = prechecks.get(id) {
            outcome.prechecks.insert(*id, findings.clone());
        }
        let Some(risk) = outcome.routes.get(first).cloned() else {
            outcome.counts.failed += 1;
            continue;
        };
        match risk.as_str() {
            "low" => {
                outcome.counts.low += 1;
                outcome.counts.low_done += 1;
            }
            "medium" => {
                outcome.counts.medium += 1;
                outcome.counts.medium_done += 1;
            }
            "high" => {
                outcome.counts.high += 1;
                outcome.counts.high_done += 1;
            }
            _ => {
                outcome.counts.failed += 1;
                continue;
            }
        }
        outcome.counts.cached += 1;
        outcome.counts.completed += 1;
        outcome.routes.insert(*id, risk);
        if let (Some(source), Some(cue)) = (
            outcome.proposals.iter().find(|p| p.id == *first).cloned(),
            cues.iter().find(|c| c.id == *id),
        ) {
            if qa::guard::validate(
                cues,
                *id,
                &source.translation,
                &config.terms,
                &config.characters,
            )
            .is_ok()
                && qa::v5::speaker_guard(
                    &cue.original,
                    &cue.translation,
                    &source.translation,
                    &config.terms,
                )
            {
                outcome.proposals.push(smart::Proposal {
                    id: *id,
                    version: cue.version,
                    original: cue.original.clone(),
                    old: cue.translation.clone(),
                    translation: source.translation,
                });
                outcome.counts.proposed += 1;
            }
        }
    }
    outcome.proposals.sort_by_key(|proposal| proposal.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn cue(id: usize, text: &str) -> Cue {
        Cue {
            id,
            original: text.into(),
            translation: text.into(),
            ..Cue::default()
        }
    }

    #[test]
    fn only_identical_dialogue_and_neighbors_match() {
        let cues = vec![
            cue(1, "a"),
            cue(2, "b"),
            cue(3, "c"),
            cue(4, "a"),
            cue(5, "b"),
            cue(6, "c"),
            cue(7, "a"),
            cue(8, "b"),
            cue(9, "different"),
        ];
        let found = duplicates(&cues);
        assert_eq!(found.get(&5), Some(&2));
        assert!(!found.contains_key(&8));
        assert!(!found.contains_key(&1));
        assert!(!found.contains_key(&9));
    }

    #[test]
    fn changed_translation_or_lock_breaks_match() {
        let mut cues = vec![
            cue(1, "a"),
            cue(2, "b"),
            cue(3, "c"),
            cue(4, "a"),
            cue(5, "b"),
            cue(6, "c"),
        ];
        cues[3].translation = "changed".into();
        assert!(!duplicates(&cues).contains_key(&5));
        cues[3].translation = "a".into();
        cues[4].locked = true;
        assert!(!duplicates(&cues).contains_key(&5));
    }

    #[test]
    fn expansion_counts_only_completed_routes_as_cached() {
        let cues = vec![cue(1, "a"), cue(2, "a"), cue(3, "b"), cue(4, "b")];
        let config = TranslationConfig {
            endpoint: String::new(),
            model: String::new(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 100,
            max_output_tokens: 100,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            limits: Default::default(),
            manual_review: BTreeSet::new(),
        };
        let mut outcome = smart::Outcome::default();
        outcome.routes.insert(1, "medium".into());
        expand(
            &mut outcome,
            &cues,
            &config,
            &HashMap::from([(2, 1), (4, 3)]),
        );
        assert_eq!(outcome.counts.total, 2);
        assert_eq!((outcome.counts.medium, outcome.counts.medium_done), (1, 1));
        assert_eq!(
            (
                outcome.counts.completed,
                outcome.counts.cached,
                outcome.counts.failed
            ),
            (1, 1, 1)
        );
        assert!(!outcome.routes.contains_key(&4));
    }

    #[test]
    fn duplicate_proposals_expand_in_id_order() {
        let cues: Vec<_> = (1..=4)
            .map(|id| Cue {
                id,
                original: "Hello.".into(),
                translation: "你好。".into(),
                start_ms: (id as u64) * 2000,
                end_ms: (id as u64) * 2000 + 1000,
                ..Cue::default()
            })
            .collect();
        let config = TranslationConfig {
            endpoint: String::new(),
            model: String::new(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 100,
            max_output_tokens: 100,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            limits: Default::default(),
            manual_review: BTreeSet::new(),
        };
        let mut outcome = smart::Outcome::default();
        outcome.routes.insert(1, "medium".into());
        outcome.proposals.push(smart::Proposal {
            id: 1,
            version: 0,
            original: "Hello.".into(),
            old: "你好。".into(),
            translation: "您好。".into(),
        });
        expand(
            &mut outcome,
            &cues,
            &config,
            &HashMap::from([(4, 1), (2, 1), (3, 1)]),
        );
        assert_eq!(
            outcome.proposals.iter().map(|p| p.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
    }
}
