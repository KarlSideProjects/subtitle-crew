//! Terminology policies and observed translation candidates.
use super::{review_units, Finding, Severity};
use crate::model::Cue;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Policy {
    Fixed,
    Suggested,
    Forbidden,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub source: String,
    pub translation: String,
    pub aliases: Vec<String>,
    pub policy: Policy,
}

/// Match complete ASCII word boundaries without treating Chinese as part of a code.
pub fn contains(text: &str, value: &str) -> bool {
    !value.is_empty()
        && text.match_indices(value).any(|(start, _)| {
            let before = text[..start].chars().next_back();
            let after = text[start + value.len()..].chars().next();
            (!value.starts_with(|c: char| c.is_ascii_alphanumeric())
                || !before.is_some_and(|c| c.is_ascii_alphanumeric()))
                && (!value.ends_with(|c: char| c.is_ascii_alphanumeric())
                    || !after.is_some_and(|c| c.is_ascii_alphanumeric()))
        })
}

/// Collect conservative source identifiers while preserving explicit user choices.
pub fn retained_terms(cues: &[Cue], configured: &[super::Term]) -> Vec<super::Term> {
    use std::sync::OnceLock;
    static CODES: OnceLock<regex::Regex> = OnceLock::new();
    static NAMES: OnceLock<regex::Regex> = OnceLock::new();
    static URL: OnceLock<regex::Regex> = OnceLock::new();
    let codes = CODES.get_or_init(|| regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}|[A-Z]{1,2}[0-9][A-Z0-9]? ?[0-9][A-Z]{2}|[A-Z][0-9]{1,4}|[A-Z]{2,}[0-9]+|[0-9]{5}(?:-[0-9]{4})?|\b(?:AI|NASA|DNA|USB|TV|DVD|GPS|FBI|CIA|CBRN)\b").unwrap());
    let names =
        NAMES.get_or_init(|| regex::Regex::new(r"\b[A-Z][a-z]+(?: [A-Z][a-z]+)+\b").unwrap());
    let mut counts = BTreeMap::<String, (usize, bool)>::new();
    for cue in cues {
        let source = URL
            .get_or_init(|| {
                regex::Regex::new(r"https?://[^\s<>，。！？、]+|www\.[^\s<>，。！？、]+").unwrap()
            })
            .replace_all(&cue.original, " ");
        for item in codes.find_iter(&source) {
            let value = item.as_str();
            if value != "MI5" && value != "MI6" && contains(&source, value) {
                counts.entry(value.to_owned()).or_default().0 += 1;
            }
        }
        for item in names.find_iter(&cue.original) {
            let mut name = item.as_str();
            for prefix in [
                "The ", "Black ", "White ", "Red ", "Blue ", "Silver ", "Green ",
            ] {
                name = name.strip_prefix(prefix).unwrap_or(name);
            }
            if !name.contains(' ') {
                continue;
            }
            let start = item.end() - name.len();
            let before = cue.original[..start]
                .split_whitespace()
                .next_back()
                .unwrap_or("")
                .to_ascii_lowercase();
            let after = cue.original[item.end()..]
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_ascii_alphabetic())
                .to_ascii_lowercase();
            let vehicle = [
                "red", "blue", "black", "white", "silver", "green", "car", "vehicle", "suv",
                "truck",
            ]
            .contains(&before.as_str())
                || ["car", "vehicle", "suv", "truck"].contains(&after.as_str());
            let entry = counts.entry(name.to_owned()).or_default();
            entry.0 += 1;
            entry.1 |= vehicle;
        }
    }
    let mut result = configured.to_vec();
    for (source, (count, vehicle)) in counts {
        let is_name = source.contains(' ') && names.is_match(&source);
        if (is_name && (count < 2 || !vehicle))
            || result
                .iter()
                .any(|term| term.source.eq_ignore_ascii_case(&source))
        {
            continue;
        }
        result.push(super::Term {
            preferred: source.clone(),
            source,
            aliases: vec![],
            forbidden: vec![],
        });
    }
    result
}

/// Candidates are complete observed subtitle-unit translations, not inferred term alignments.
pub fn observed(cues: &[Cue], source: &str) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    if source.is_empty() {
        return result;
    }
    let mut offset = 0;
    for ids in review_units(cues) {
        let group = &cues[offset..offset + ids.len()];
        offset += ids.len();
        let original = group
            .iter()
            .map(|cue| cue.original.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if original.contains(source) {
            let translated = group
                .iter()
                .map(|cue| cue.translation.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !translated.is_empty() {
                *result.entry(translated).or_default() += 1;
            }
        }
    }
    result
}

pub fn check(cues: &[Cue], rules: &[Rule]) -> Vec<Finding> {
    let mut results = Vec::new();
    let mut offset = 0;
    for ids in review_units(cues) {
        let group = &cues[offset..offset + ids.len()];
        offset += ids.len();
        let source = group
            .iter()
            .map(|cue| cue.original.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let target = group
            .iter()
            .map(|cue| cue.translation.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        for rule in rules {
            if rule.source.is_empty()
                || rule.translation.is_empty()
                || !source.contains(&rule.source)
            {
                continue;
            }
            let matches = target.contains(&rule.translation)
                || rule
                    .aliases
                    .iter()
                    .any(|a| !a.is_empty() && target.contains(a));
            let violated = match rule.policy {
                Policy::Forbidden => matches,
                _ => !matches,
            };
            if violated {
                results.push(Finding {
                    cue_id: ids[0],
                    severity: if rule.policy == Policy::Suggested {
                        Severity::Info
                    } else {
                        Severity::Warning
                    },
                    code: match rule.policy {
                        Policy::Fixed => "term_fixed",
                        Policy::Suggested => "term_suggested",
                        Policy::Forbidden => "term_forbidden",
                    }
                    .into(),
                    detail: format!("術語：{} → {}", rule.source, rule.translation),
                });
            }
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_and_observed_counts() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Alice.".into(),
                translation: "愛麗絲".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Alice.".into(),
                translation: "艾莉絲".into(),
                ..Default::default()
            },
        ];
        let rules = vec![Rule {
            source: "Alice".into(),
            translation: "愛麗絲".into(),
            aliases: vec![],
            policy: Policy::Fixed,
        }];
        assert_eq!(check(&cues, &rules).len(), 1);
        assert_eq!(observed(&cues, "Alice").len(), 2);
    }
}

/// A subtitle reference, not an inferred translation of a name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TermReference {
    pub cue_ids: Vec<usize>,
    pub matched_forms: Vec<String>,
    pub differs: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConfirmedTerm {
    pub source: String,
    pub preferred: String,
    pub aliases: Vec<String>,
    pub occurrences: Vec<TermReference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateName {
    pub source: String,
    pub cue_ids: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerminologyIndex {
    pub confirmed: Vec<ConfirmedTerm>,
    pub unconfirmed_candidates: Vec<CandidateName>,
}

/// Index configured names and uncertain repeated capitalized source words.
pub fn index(cues: &[Cue], configured: &[super::Term]) -> TerminologyIndex {
    use std::collections::BTreeSet;
    use std::sync::OnceLock;
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    let names =
        NAME.get_or_init(|| regex::Regex::new(r"\b[A-Z][a-z]{2,}\b").expect("name pattern"));
    let stop = [
        "The",
        "This",
        "That",
        "They",
        "There",
        "Here",
        "What",
        "When",
        "Where",
        "Why",
        "How",
        "Who",
        "You",
        "Your",
        "And",
        "But",
        "For",
        "Not",
        "Yes",
        "Sir",
        "Madam",
        "Please",
        "Well",
        "Okay",
        "God",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let mut candidates: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for cue in cues {
        for found in names.find_iter(&cue.original) {
            let name = found.as_str();
            let prior = cue.original[..found.start()].trim_end();
            if prior.is_empty()
                || prior.ends_with(['.', '?', '!', '。', '？', '！'])
                || stop.contains(&name)
                || configured.iter().any(|term| {
                    !term.source.is_empty()
                        && (contains(&term.source.to_lowercase(), &name.to_lowercase())
                            || contains(&name.to_lowercase(), &term.source.to_lowercase()))
                })
            {
                continue;
            }
            candidates.entry(name.into()).or_default().insert(cue.id);
        }
    }
    // Once a candidate is discovered away from sentence starts, include all its references.
    for (name, ids) in &mut candidates {
        for cue in cues {
            if contains(&cue.original, name) {
                ids.insert(cue.id);
            }
        }
    }
    let mut confirmed = Vec::new();
    for term in configured.iter().filter(|term| !term.source.is_empty()) {
        let mut occurrences = Vec::new();
        let mut offset = 0;
        for ids in review_units(cues) {
            let group = &cues[offset..offset + ids.len()];
            offset += ids.len();
            let source = group
                .iter()
                .map(|cue| cue.original.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if !contains(&source.to_lowercase(), &term.source.to_lowercase()) {
                continue;
            }
            let target = group
                .iter()
                .map(|cue| cue.translation.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let matched_forms: Vec<_> = std::iter::once(&term.preferred)
                .chain(term.aliases.iter())
                .filter(|form| !form.is_empty() && target.contains(form.as_str()))
                .cloned()
                .collect();
            let differs = !term.preferred.is_empty() && !target.contains(&term.preferred);
            occurrences.push(TermReference {
                cue_ids: ids,
                matched_forms,
                differs,
            });
        }
        confirmed.push(ConfirmedTerm {
            source: term.source.clone(),
            preferred: term.preferred.clone(),
            aliases: term.aliases.clone(),
            occurrences,
        });
    }
    TerminologyIndex {
        confirmed,
        unconfirmed_candidates: candidates
            .into_iter()
            .filter(|(_, ids)| (2..=10).contains(&ids.len()))
            .map(|(source, ids)| CandidateName {
                source,
                cue_ids: ids.into_iter().collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    #[test]
    fn indexes_configured_names_and_marks_unconfirmed_candidates() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Ask Alice about Nora.".into(),
                translation: "問愛麗絲關於諾拉。".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Nora met Alice.".into(),
                translation: "諾拉遇到艾莉絲。".into(),
                ..Default::default()
            },
            Cue {
                id: 3,
                original: "Tell Nora now.".into(),
                translation: "現在告訴諾拉。".into(),
                ..Default::default()
            },
        ];
        let terms = vec![super::super::Term {
            source: "Alice".into(),
            preferred: "愛麗絲".into(),
            aliases: vec!["艾莉絲".into()],
            forbidden: vec![],
        }];
        let result = index(&cues, &terms);
        assert_eq!(result.confirmed.len(), 1);
        assert_eq!(result.confirmed[0].occurrences.len(), 2);
        assert!(result.confirmed[0].occurrences[1].differs);
        assert_eq!(
            result.confirmed[0].occurrences[1].matched_forms,
            vec!["艾莉絲"]
        );
        assert_eq!(result.unconfirmed_candidates.len(), 1);
        assert_eq!(result.unconfirmed_candidates[0].source, "Nora");
        assert_eq!(result.unconfirmed_candidates[0].cue_ids, vec![1, 2, 3]);
    }
}
