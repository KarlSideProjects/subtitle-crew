//! Persisted review outcomes and human decisions.
use super::{
    ai::{ReviewAudit, Suggestion},
    decision::Decision,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub units: Vec<UnitResult>,
    pub history: Vec<DecisionRecord>,
    pub superseded: Vec<usize>,
    pub needs_resume: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnitResult {
    pub ids: Vec<usize>,
    pub prompt: String,
    pub model: String,
    pub succeeded: bool,
    #[serde(default)]
    pub audit: Vec<ReviewAudit>,
    #[serde(default)]
    pub pending: Vec<usize>,
    pub suggestions: Vec<Suggestion>,
}

impl UnitResult {
    pub fn needs_retry(&self) -> bool {
        !self.succeeded
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub cue_id: usize,
    pub suggestion: Suggestion,
    pub prompt: String,
    pub model: String,
    pub decision: Decision,
}

/// Classify known validation errors without persisting service responses.
pub fn error_code(error: &str) -> &'static str {
    match error {
        "審校回應不是有效的結構化資料"
        | "校訂格式錯誤"
        | "複核編號或格式錯誤"
        | "複核回應無效"
        | "受約束重譯格式無效"
        | "盲審結果格式無效"
        | "反向核對格式無效"
        | "語意清單格式無效" => "parse_error",
        "審校回應過大"
        | "審校建議數量超出範圍"
        | "審校結果包含範圍以外的字幕"
        | "審校建議未通過驗證"
        | "複核結果超出範圍"
        | "校訂編號超出範圍"
        | "校訂編號重複"
        | "複核編號錯誤"
        | "複核漏掉字幕" => "invalid_response",
        _ => "request_error",
    }
}

/// Stable, non-secret cache key for review context.
pub fn signature(prompt: &str) -> String {
    let mut hash = 14695981039346656037u64;
    for byte in prompt.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
    }
    format!("{hash:016x}")
}

impl Session {
    pub fn supersede(&mut self, ids: &[usize], prompt: &str, model: &str) {
        for (index, decision) in self.history.iter().enumerate() {
            if ids.contains(&decision.cue_id)
                && decision.prompt == prompt
                && decision.model == model
                && !self.superseded.contains(&index)
            {
                self.superseded.push(index);
            }
        }
    }
    pub fn completed(&self, ids: &[usize], prompt: &str, model: &str) -> bool {
        self.units.iter().any(|unit| {
            unit.ids == ids && unit.prompt == prompt && unit.model == model && unit.succeeded
        })
    }

    pub fn record(&mut self, result: UnitResult) {
        self.units.retain(|unit| unit.ids != result.ids);
        self.units.push(result);
    }

    pub fn decide(
        &mut self,
        suggestion: Suggestion,
        prompt: String,
        model: String,
        decision: Decision,
    ) {
        self.history.push(DecisionRecord {
            cue_id: suggestion.cue_id,
            suggestion,
            prompt,
            model,
            decision,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_review_flag_round_trips_and_old_files_default_to_clear() {
        let old: Session = serde_json::from_str("{}").unwrap();
        assert!(!old.needs_resume);
        let interrupted = Session {
            needs_resume: true,
            ..Default::default()
        };
        let restored: Session =
            serde_json::from_str(&serde_json::to_string(&interrupted).unwrap()).unwrap();
        assert!(restored.needs_resume);
        assert!(!Session::default().needs_resume);
    }

    #[test]
    fn superseded_decisions_keep_history_after_serialization() {
        let mut session = Session::default();
        session.decide(
            Suggestion {
                cue_id: 1,
                evidence: "e".into(),
                reason: "r".into(),
                replacement: "x".into(),
            },
            "p".into(),
            "m".into(),
            Decision::Rejected,
        );
        session.supersede(&[1], "p", "m");
        let restored: Session =
            serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        assert_eq!(restored.history.len(), 1);
        assert_eq!(restored.superseded, vec![0]);
    }
    #[test]
    fn human_decisions_survive_serialization() {
        let mut session = Session::default();
        let suggestion = Suggestion {
            cue_id: 4,
            evidence: "test".into(),
            reason: "數字".into(),
            replacement: "修正".into(),
        };
        session.decide(
            suggestion,
            signature("prompt with endpoint"),
            "model".into(),
            Decision::Rejected,
        );
        let json = serde_json::to_string(&session).unwrap();
        assert!(!json.contains("prompt with endpoint"));
        let restored: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.history[0].decision, Decision::Rejected);
    }

    #[test]
    fn error_codes_do_not_store_service_text() {
        assert_eq!(error_code("校訂格式錯誤"), "parse_error");
        assert_eq!(error_code("校訂編號重複"), "invalid_response");
        assert_eq!(error_code("private endpoint and response"), "request_error");
    }

    #[test]
    fn legacy_failures_retry_but_manual_pending_does_not() {
        let old: UnitResult = serde_json::from_str(
            r#"{"ids":[1],"prompt":"p","model":"m","succeeded":false,"suggestions":[]}"#,
        )
        .unwrap();
        assert!(old.needs_retry());
        assert!(old.audit.is_empty() && old.pending.is_empty());
        let mut manual = old;
        manual.succeeded = true;
        manual.pending = vec![1];
        let restored: UnitResult =
            serde_json::from_str(&serde_json::to_string(&manual).unwrap()).unwrap();
        assert!(!restored.needs_retry());
        assert_eq!(restored.pending, vec![1]);
    }

    #[test]
    fn failed_and_stale_results_are_retried_after_round_trip() {
        let mut session = Session::default();
        session.record(UnitResult {
            ids: vec![1],
            prompt: "A".into(),
            model: "M".into(),
            audit: vec![],
            pending: vec![],
            succeeded: false,
            suggestions: vec![],
        });
        assert!(!session.completed(&[1], "A", "M"));
        session.record(UnitResult {
            ids: vec![1],
            prompt: "A".into(),
            model: "M".into(),
            audit: vec![],
            pending: vec![],
            succeeded: true,
            suggestions: vec![],
        });
        let restored: Session =
            serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        assert!(restored.completed(&[1], "A", "M"));
        assert!(!restored.completed(&[1], "B", "M"));
        assert!(!restored.completed(&[1], "A", "N"));
    }
}
