//! Persistable human decisions; applying edits remains the caller's responsibility.
use super::ai::Suggestion;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReviewItem {
    pub suggestion: Suggestion,
    /// The exact serialized prompt captures context, terminology and configuration.
    pub reviewed_prompt: String,
    pub decision: Decision,
}

impl ReviewItem {
    pub fn is_stale(&self, current_prompt: &str) -> bool {
        self.reviewed_prompt != current_prompt
    }
    pub fn can_apply(&self, current_prompt: &str) -> bool {
        self.decision == Decision::Accepted && !self.is_stale(current_prompt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_need_acceptance_and_current_context() {
        let mut item = ReviewItem {
            suggestion: Suggestion {
                cue_id: 1,
                evidence: "one".into(),
                reason: "數字".into(),
                replacement: "一".into(),
            },
            reviewed_prompt: "before".into(),
            decision: Decision::Pending,
        };
        assert!(!item.can_apply("before"));
        item.decision = Decision::Accepted;
        assert!(item.can_apply("before"));
        assert!(!item.can_apply("changed"));
    }
}
