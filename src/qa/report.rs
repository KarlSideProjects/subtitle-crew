//! Review progress and cost reporting; missing cost data stays unknown.
use super::{counts, Report};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReviewProgress {
    pub eligible: usize,
    pub attempted: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub pending: usize,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub estimated_cost: Option<f64>,
    pub model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    pub total: usize,
    pub translated: usize,
    pub issues: BTreeMap<String, usize>,
    pub progress: ReviewProgress,
}

pub fn summarize(report: &Report, progress: ReviewProgress) -> Summary {
    Summary {
        total: report.total,
        translated: report.translated,
        issues: counts(report),
        progress,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub first_model: String,
    pub second_model: String,
    pub translated_delta: i128,
    pub issue_deltas: BTreeMap<String, i128>,
    pub successful_reviews_delta: i128,
    pub failed_reviews_delta: i128,
    pub estimated_cost_delta: Option<f64>,
}

/// Compare recorded metrics without inferring quality from missing data.
pub fn compare(first: &Summary, second: &Summary) -> Comparison {
    let mut deltas = BTreeMap::new();
    for key in first.issues.keys().chain(second.issues.keys()) {
        let before = *first.issues.get(key).unwrap_or(&0) as i128;
        let after = *second.issues.get(key).unwrap_or(&0) as i128;
        deltas.insert(key.clone(), after - before);
    }
    Comparison {
        first_model: first.progress.model.clone(),
        second_model: second.progress.model.clone(),
        translated_delta: second.translated as i128 - first.translated as i128,
        issue_deltas: deltas,
        successful_reviews_delta: second.progress.succeeded as i128
            - first.progress.succeeded as i128,
        failed_reviews_delta: second.progress.failed as i128 - first.progress.failed as i128,
        estimated_cost_delta: first
            .progress
            .estimated_cost
            .zip(second.progress.estimated_cost)
            .map(|(a, b)| b - a),
    }
}

/// Render explicit terminology and separately identified unconfirmed names.
pub fn terminology_text(cues: &[crate::model::Cue], terms: &[super::Term]) -> String {
    let index = super::terms::index(cues, terms);
    let mut text = String::from("\n全片詞表一致性\n");
    for term in index.confirmed {
        text.push_str(&format!(
            "{} → {}（別名：{}）\n",
            term.source,
            term.preferred,
            term.aliases.join("、")
        ));
        for occurrence in term.occurrences {
            text.push_str(&format!(
                "  字幕 {:?}：{}；{}\n",
                occurrence.cue_ids,
                occurrence.matched_forms.join("、"),
                if occurrence.differs {
                    "與指定譯名不同，請確認"
                } else {
                    "符合指定譯名"
                }
            ));
        }
    }
    text.push_str("\n未確認的重複名稱候選（僅供參考）\n");
    for candidate in index.unconfirmed_candidates {
        text.push_str(&format!(
            "{}：字幕 {:?}\n",
            candidate.source, candidate.cue_ids
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_keeps_unknown_cost_and_counts_removed_issues() {
        let a = Summary {
            total: 2,
            translated: 1,
            issues: BTreeMap::from([("empty".into(), 1)]),
            progress: ReviewProgress::default(),
        };
        let b = Summary {
            total: 2,
            translated: 2,
            issues: BTreeMap::new(),
            progress: ReviewProgress::default(),
        };
        let c = compare(&a, &b);
        assert_eq!(c.translated_delta, 1);
        assert_eq!(c.issue_deltas["empty"], -1);
        assert_eq!(c.estimated_cost_delta, None);
        assert!(serde_json::to_string(&c).is_ok());
    }
}
