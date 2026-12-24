//! Optional language checks and global statistical checks.
use super::{Finding, Severity};
use crate::model::Cue;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub traditional_chinese: bool,
    pub taiwan_terms: bool,
    pub max_cps: f64,
    pub max_line_chars: usize,
    pub max_lines: usize,
    pub term_rules: Vec<super::terms::Rule>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            traditional_chinese: false,
            taiwan_terms: false,
            max_cps: 20.0,
            max_line_chars: 42,
            max_lines: 2,
            term_rules: Vec::new(),
        }
    }
}

fn finding(id: usize, code: &str, detail: &str) -> Finding {
    Finding {
        cue_id: id,
        severity: Severity::Warning,
        code: code.into(),
        detail: detail.into(),
    }
}

pub fn check(cues: &[Cue], options: &Options) -> Vec<Finding> {
    let mut result = Vec::new();
    let mut lengths: Vec<f64> = cues
        .iter()
        .filter(|c| !c.original.trim().is_empty() && !c.translation.trim().is_empty())
        .map(|c| c.translation.chars().count() as f64 / c.original.chars().count().max(1) as f64)
        .collect();
    lengths.sort_by(f64::total_cmp);
    let midpoint = median(&lengths);
    let mut deviations: Vec<_> = lengths.iter().map(|x| (x - midpoint).abs()).collect();
    deviations.sort_by(f64::total_cmp);
    let mad = median(&deviations);
    for cue in cues {
        let source = cue.original.to_lowercase();
        let text = cue.translation.trim();
        if text.is_empty() {
            continue;
        }
        let source_negation = [" not ", " never ", " no ", "n't "]
            .iter()
            .any(|word| format!(" {source} ").contains(word));
        let target_negation = ["不", "沒", "無", "未", "別", "莫"]
            .iter()
            .any(|word| text.contains(word));
        if options.traditional_chinese && source_negation != target_negation {
            result.push(finding(cue.id, "negation", "否定語意可能與原文不同"));
        }
        if options.traditional_chinese {
            let comparison = [" more than ", " less than ", " at least ", " at most "];
            let translated = [
                "超過",
                "多於",
                "少於",
                "至少",
                "至多",
                "不超過",
                "以上",
                "以下",
            ];
            if comparison
                .iter()
                .any(|word| format!(" {source} ").contains(word))
                && !translated.iter().any(|word| text.contains(word))
            {
                result.push(finding(cue.id, "comparison", "比較或範圍語意可能遺失"));
            }
        }
        if lengths.len() >= 5 && mad > 0.0 && !cue.original.is_empty() {
            let ratio = text.chars().count() as f64 / cue.original.chars().count() as f64;
            if (ratio - midpoint).abs() > 4.5 * mad {
                result.push(finding(cue.id, "length_outlier", "譯文長度異常"));
            }
        }
        if options.traditional_chinese
            && text.chars().any(|c| {
                matches!(
                    c,
                    '这' | '个'
                        | '们'
                        | '为'
                        | '说'
                        | '来'
                        | '时'
                        | '会'
                        | '发'
                        | '对'
                        | '国'
                        | '后'
                        | '里'
                )
            })
        {
            result.push(finding(cue.id, "script", "可能含有簡體字"));
        }
        if options.taiwan_terms
            && ["視頻", "軟件", "網絡", "出租車", "打印機"]
                .iter()
                .any(|word| text.contains(word))
        {
            result.push(finding(cue.id, "taiwan_term", "可考慮改用台灣用語"));
        }
        if [
            "以下是翻譯",
            "翻譯如下",
            "here is the translation",
            "as an ai",
        ]
        .iter()
        .any(|phrase| text.to_lowercase().contains(phrase))
        {
            result.push(finding(cue.id, "model_chatter", "可能含有模型多餘說明"));
        }
    }
    result
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else if values.len().is_multiple_of(2) {
        (values[values.len() / 2 - 1] + values[values.len() / 2]) / 2.0
    } else {
        values[values.len() / 2]
    }
}

/// A conservative candidate frequency table; human review is required.
pub fn candidates(cues: &[Cue]) -> BTreeMap<String, usize> {
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        regex::Regex::new(r"\b[A-Z][a-z]{2,}(?:\s+[A-Z][a-z]{2,})*").expect("valid regex")
    });
    let mut counts = BTreeMap::new();
    for cue in cues {
        for term in pattern.find_iter(&cue.original) {
            *counts.entry(term.as_str().to_owned()).or_default() += 1;
        }
    }
    counts.retain(|_, count| *count > 1);
    counts
}

/// Remove duplicate findings by cue and code while preserving their first occurrence.
pub fn deduplicate(findings: &mut Vec<Finding>) {
    let mut seen = BTreeSet::new();
    findings.retain(|f| seen.insert((f.cue_id, f.code.clone(), f.detail.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_language_and_candidates() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Alice is not here".into(),
                translation: "愛麗絲在這".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Alice left".into(),
                translation: "愛麗絲離開".into(),
                ..Default::default()
            },
        ];
        assert!(check(
            &cues,
            &Options {
                traditional_chinese: true,
                taiwan_terms: false,
                ..Options::default()
            }
        )
        .iter()
        .any(|f| f.code == "negation"));
        assert_eq!(candidates(&cues).get("Alice"), Some(&2));
    }
}
