use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cue {
    pub id: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub original: String,
    pub translation: String,
    pub locked: bool,
    pub version: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(skip)]
    pub endpoint: String,
    pub model: String,
    #[serde(default)]
    pub advanced: AdvancedSettings,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)]
    pub failure_diagnostics: Vec<crate::diagnostics::FailureDiagnostic>,
    #[serde(default)]
    pub v11: crate::v11::State,
    #[serde(default)]
    pub film: Option<crate::film::Film>,
    #[serde(default)]
    pub glossary: crate::glossary::Book,
    pub cues: Vec<Cue>,
    #[serde(default)]
    pub original_baseline: Option<Vec<Cue>>,
    #[serde(default)]
    pub original_path: Option<String>,
    #[serde(default)]
    pub final_review_progress: Option<FinalReviewProgress>,
    #[serde(default)]
    pub video_fps: Option<(u32, u32)>,
    #[serde(default)]
    pub video_path: Option<String>,
    #[serde(default)]
    pub video_track: Option<usize>,
    #[serde(default)]
    pub independent_review: Option<Vec<crate::final_review::IndependentRow>>,
    #[serde(default)]
    pub smart_audit_snapshot: Option<crate::blind_audit::Snapshot>,
    #[serde(default)]
    pub smart_checkpoint: Option<serde_json::Value>,
    #[serde(default)]
    pub blind_audit_progress: Option<crate::blind_audit::Progress>,
    #[serde(default)]
    pub previous_blind_audits: Vec<crate::blind_audit::Progress>,
    #[serde(default)]
    pub prior_independent_review: Option<Vec<crate::final_review::IndependentRow>>,
    #[serde(default)]
    pub video_review_digest: Option<String>,
    pub settings: Settings,
    #[serde(default)]
    pub history: Vec<Edit>,
    #[serde(default)]
    pub runs: Vec<RunUsage>,
    #[serde(default)]
    pub batches: Vec<BatchRecord>,
    #[serde(default)]
    pub memory: TranslationMemory,
    #[serde(default)]
    pub review_session: crate::qa::session::Session,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FinalReviewProgress {
    pub digest: String,
    pub decisions: Vec<crate::final_review::Decision>,
}

impl Project {
    pub fn set_film(&mut self, film: Option<crate::film::Film>) {
        if self.film != film {
            self.memory = TranslationMemory::default();
            self.film = film;
        }
    }

    pub fn context_summary(&self) -> String {
        let mut summary = self.settings.advanced.summary.clone();
        if let Some(film) = &self.film {
            if !summary.is_empty() {
                summary.push('\n');
            }
            summary.push_str(&film.context());
        }
        summary
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    Quick,
    #[default]
    Standard,
    Smart,
    Full,
    Risk,
    Manual,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Term {
    pub source: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Character {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edit {
    pub cue_id: usize,
    pub previous: String,
    pub replacement: String,
    pub version: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_language: Option<String>,
    pub v11: crate::v11::Options,
    #[serde(skip_serializing_if = "is_false")]
    pub hybrid_draft: bool,
    pub tuning: ModelTuning,
    pub review_v5: bool,
    pub review_v6: bool,
    pub review_v7: bool,
    pub review_v8: bool,
    pub review_v9: bool,
    pub review_v10: bool,
    pub review_v11: bool,
    pub smart_concurrency: usize,
    pub review_model: String,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_mode: Option<Mode>,
    pub max_batch_chars: usize,
    pub max_output_tokens: u32,
    pub input_per_million_usd: f64,
    pub output_per_million_usd: f64,
    pub run_budget_usd: f64,
    pub run_token_limit: u64,
    pub qa_options: crate::qa::extra::Options,
    pub smart_seed: u64,
    pub smart_percent: u8,
    pub enable_memory: bool,
    pub max_summaries: usize,
    pub input_replacements: Vec<Replacement>,
    pub output_replacements: Vec<Replacement>,
    pub postprocess: Postprocess,
    pub summary: String,
    pub instructions: String,
    pub terms: Vec<crate::qa::Term>,
    pub characters: Vec<Character>,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            source_language: None,
            v11: crate::v11::Options::default(),
            hybrid_draft: false,
            tuning: ModelTuning::default(),
            review_v5: false,
            review_v6: false,
            review_v7: false,
            review_v8: false,
            review_v9: false,
            review_v10: false,
            review_v11: false,
            smart_concurrency: 1,
            review_model: String::new(),
            mode: Mode::Standard,
            translation_mode: None,
            max_batch_chars: 4000,
            max_output_tokens: 2048,
            input_per_million_usd: 0.0,
            output_per_million_usd: 0.0,
            run_budget_usd: 0.0,
            run_token_limit: 0,
            qa_options: Default::default(),
            smart_seed: 0,
            smart_percent: 10,
            enable_memory: false,
            max_summaries: 5,
            input_replacements: Vec::new(),
            output_replacements: Vec::new(),
            postprocess: Default::default(),
            summary: String::new(),
            instructions: String::new(),
            terms: Vec::new(),
            characters: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelTuning {
    pub temperature: Option<f64>,
    pub thinking: Option<bool>,
    pub effort: Option<String>,
}

impl ModelTuning {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .temperature
            .is_some_and(|value| !value.is_finite() || !(0.0..=2.0).contains(&value))
            || self.effort.as_deref().is_some_and(|value| {
                self.thinking != Some(true) || !matches!(value, "low" | "medium" | "high")
            })
        {
            return Err("Invalid model parameters".into());
        }
        Ok(())
    }

    pub fn signature(&self) -> String {
        if self == &Self::default() {
            String::new()
        } else {
            format!(
                "{:?}:{:?}:{:?}",
                self.temperature.map(f64::to_bits),
                self.thinking,
                self.effort
            )
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cost_usd: f64,
    pub complete: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TranslationMemory {
    pub summaries: Vec<String>,
    pub terms: Vec<crate::qa::Term>,
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchRecord {
    pub timestamp_unix: u64,
    pub mode: Mode,
    pub cue_ids: Vec<usize>,
    pub succeeded: Vec<usize>,
    pub failed: Vec<usize>,
    pub model: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Replacement {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Postprocess {
    pub normalize_dialogue: bool,
    pub normalize_spaces: bool,
    pub wrap_column: usize,
    #[serde(skip_serializing_if = "is_false")]
    pub chinese_punctuation: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl AdvancedSettings {
    pub fn review_version(&self) -> u8 {
        if self.review_v11 {
            11
        } else if self.review_v10 {
            10
        } else if self.review_v9 {
            9
        } else if self.review_v8 {
            8
        } else if self.review_v7 {
            7
        } else if self.review_v6 {
            6
        } else if self.review_v5 {
            5
        } else {
            4
        }
    }
    pub fn select_review(&mut self, version: u8) {
        self.review_v5 = version >= 5;
        self.review_v6 = version >= 6;
        self.review_v7 = version >= 7;
        self.review_v8 = version >= 8;
        self.review_v9 = version >= 9;
        self.review_v10 = version >= 10;
        self.review_v11 = version == 11;
        if self.review_v11 {
            self.v11.quality = 0;
        }
    }
}

#[cfg(test)]
mod tuning_tests {
    use super::{AdvancedSettings, ModelTuning, Postprocess};

    #[test]
    fn chinese_punctuation_preserves_old_serialization() {
        let old = r#"{"normalize_dialogue":false,"normalize_spaces":false,"wrap_column":0}"#;
        let settings: Postprocess = serde_json::from_str(old).unwrap();
        assert!(!settings.chinese_punctuation);
        assert_eq!(serde_json::to_string(&settings).unwrap(), old);
        let enabled = Postprocess {
            chinese_punctuation: true,
            ..settings
        };
        let value = serde_json::to_value(&enabled).unwrap();
        assert_eq!(value["chinese_punctuation"], true);
    }

    #[test]
    fn old_settings_default_tuning_and_validate_combinations() {
        let settings: AdvancedSettings = serde_json::from_str("{}").unwrap();
        assert!(!settings.hybrid_draft);
        assert!(serde_json::to_value(&settings)
            .unwrap()
            .get("hybrid_draft")
            .is_none());
        assert!(!settings.review_v5);
        assert!(!settings.review_v6);
        assert!(!settings.review_v7);
        assert!(!settings.review_v8);
        assert!(!settings.review_v9);
        assert!(!settings.review_v10);
        assert_eq!(settings.tuning, ModelTuning::default());
        assert_eq!(settings.tuning.signature(), "");
        let mut tuning = ModelTuning {
            temperature: Some(0.2),
            thinking: Some(true),
            effort: Some("low".into()),
        };
        assert!(tuning.validate().is_ok());
        assert_ne!(tuning.signature(), settings.tuning.signature());
        tuning.thinking = None;
        assert!(tuning.validate().is_err());
        tuning.effort = None;
        tuning.temperature = Some(f64::NAN);
        assert!(tuning.validate().is_err());
    }
}

#[cfg(test)]
mod film_tests {
    use super::*;

    #[test]
    fn film_context_changes_clear_memory_and_preserve_project_data() {
        let mut p = Project::default();
        p.settings.advanced.summary = "existing".into();
        p.memory.summaries.push("old".into());
        p.cues.push(Cue {
            translation: "draft".into(),
            locked: true,
            ..Default::default()
        });
        let f = crate::film::Film {
            title: "First".into(),
            summary: "A night guard".into(),
            hints: vec!["night guard".into()],
            ..Default::default()
        };
        p.set_film(Some(f.clone()));
        assert!(p.memory.summaries.is_empty());
        assert!(p.context_summary().contains("existing"));
        assert!(p.context_summary().contains("First"));
        p.memory.summaries.push("kept".into());
        p.set_film(Some(f));
        assert_eq!(p.memory.summaries.len(), 1);
        p.set_film(None);
        assert_eq!(p.context_summary(), "existing");
        assert!(p.memory.summaries.is_empty());
        assert_eq!(p.cues[0].translation, "draft");
        assert!(p.cues[0].locked);
        let mut value = serde_json::to_value(&p).unwrap();
        value.as_object_mut().unwrap().remove("film");
        let old: Project = serde_json::from_value(value).unwrap();
        assert!(old.film.is_none());
    }
}
