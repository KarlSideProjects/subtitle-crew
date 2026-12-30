pub use crate::transcript::{Transcript, TranscriptLine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

const INVALID_TRANSLATION_PASS: &str = "字幕已變更或無法匯出，請重新核對";

fn validate_final_review_digest(digest: &str) -> Result<(), String> {
    if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("終審版本不合法".into());
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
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
    pub subtitle_style: crate::ass::Style,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr_track: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr_audio_stream: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<Transcript>,
    #[serde(default)]
    pub independent_review: Option<Vec<crate::final_review::IndependentRow>>,
    #[serde(default)]
    pub smart_audit_snapshot: Option<crate::blind_audit::Snapshot>,
    #[serde(default)]
    pub smart_checkpoint: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repair_ids: Vec<usize>,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub initial_drafts: BTreeMap<usize, String>,
    #[serde(default)]
    pub runs: Vec<RunUsage>,
    #[serde(default)]
    pub batches: Vec<BatchRecord>,
    #[serde(default)]
    pub memory: TranslationMemory,
    #[serde(default)]
    pub review_session: crate::qa::session::Session,
    #[serde(default, skip_serializing_if = "crate::series::Series::is_empty")]
    pub series: crate::series::Series,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FinalReviewProgress {
    pub digest: String,
    pub decisions: Vec<crate::final_review::Decision>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub passes: BTreeMap<usize, String>,
}

impl Project {
    /// Check a cue from the current export preview.
    pub fn translation_passed(&self, rendered: &Cue) -> bool {
        self.final_review_progress
            .as_ref()
            .and_then(|progress| progress.passes.get(&rendered.id))
            .is_some_and(|saved| {
                crate::final_review::reading_metrics(rendered).is_some()
                    && self
                        .translation_pass_fingerprint(rendered)
                        .is_some_and(|current| &current == saved)
            })
    }

    /// `digest` is the current report fingerprint, used to keep exceptions bound to that report.
    pub fn toggle_translation_pass(
        &mut self,
        rendered: &Cue,
        digest: &str,
    ) -> Result<bool, String> {
        validate_final_review_digest(digest)?;
        let error = || INVALID_TRANSLATION_PASS.to_owned();
        let index = rendered.id.checked_sub(1).ok_or_else(error)?;
        let source = self.cues.get(index).ok_or_else(error)?;
        // 轉繁和統一譯名只用本句、設定與詞表，按 Pass 時不必重算整片。
        let current = if !source.locked
            && (self.settings.advanced.review_v6 || self.settings.advanced.review_v9)
        {
            crate::final_review::render(&Self {
                cues: vec![source.clone()],
                settings: self.settings.clone(),
                glossary: self.glossary.clone(),
                ..Default::default()
            })?
            .pop()
            .ok_or_else(error)?
        } else {
            let mut current = source.clone();
            if !current.locked {
                current.translation = crate::srt::display_translation(&current);
            }
            current
        };
        if current != *rendered {
            return Err(error());
        }
        let fingerprint = self.validate_translation_pass(rendered)?;
        let progress = self.translation_pass_progress(digest);
        if progress.passes.get(&rendered.id) == Some(&fingerprint) {
            progress.passes.remove(&rendered.id);
            Ok(false)
        } else {
            progress.passes.insert(rendered.id, fingerprint);
            Ok(true)
        }
    }

    /// Record the selected passes from a current export preview, returning only newly passed IDs.
    pub fn pass_translations(
        &mut self,
        rendered: &[Cue],
        digest: &str,
        ids: &[usize],
    ) -> Result<Vec<usize>, String> {
        let mut passes = self.validate_translation_passes(rendered, digest, ids)?;
        if let Some(progress) = &self.final_review_progress {
            passes.retain(|(id, fingerprint)| progress.passes.get(id) != Some(fingerprint));
        }
        if passes.is_empty() {
            return Ok(Vec::new());
        }
        let progress = self.translation_pass_progress(digest);
        let mut added = Vec::with_capacity(passes.len());
        for (id, fingerprint) in passes {
            progress.passes.insert(id, fingerprint);
            added.push(id);
        }
        Ok(added)
    }

    /// Remove the IDs returned by the last batch while its review version still matches.
    pub fn undo_translation_passes(
        &mut self,
        rendered: &[Cue],
        digest: &str,
        ids: &[usize],
    ) -> Result<(), String> {
        let passes = self.validate_translation_passes(rendered, digest, ids)?;
        if passes.is_empty() {
            return Ok(());
        }
        let progress = self
            .final_review_progress
            .as_mut()
            .filter(|progress| {
                progress.digest == digest
                    && passes
                        .iter()
                        .all(|(id, fingerprint)| progress.passes.get(id) == Some(fingerprint))
            })
            .ok_or("這批 Pass 已變更，無法撤回")?;
        for (id, _) in passes {
            progress.passes.remove(&id);
        }
        Ok(())
    }

    fn validate_translation_passes(
        &self,
        rendered: &[Cue],
        digest: &str,
        ids: &[usize],
    ) -> Result<Vec<(usize, String)>, String> {
        validate_final_review_digest(digest)?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if crate::final_review::render(self)?.as_slice() != rendered {
            return Err(INVALID_TRANSLATION_PASS.into());
        }
        let mut seen = HashSet::new();
        ids.iter()
            .copied()
            .filter(|id| seen.insert(*id))
            .map(|id| {
                let cue = id
                    .checked_sub(1)
                    .and_then(|index| rendered.get(index))
                    .filter(|cue| cue.id == id)
                    .ok_or(INVALID_TRANSLATION_PASS)?;
                Ok((id, self.validate_translation_pass(cue)?))
            })
            .collect()
    }

    fn validate_translation_pass(&self, rendered: &Cue) -> Result<String, String> {
        if rendered.original.trim().is_empty()
            || crate::final_review::reading_metrics(rendered).is_none()
        {
            return Err(INVALID_TRANSLATION_PASS.into());
        }
        self.translation_pass_fingerprint(rendered)
            .ok_or_else(|| INVALID_TRANSLATION_PASS.to_owned())
    }

    fn translation_pass_progress(&mut self, digest: &str) -> &mut FinalReviewProgress {
        let progress = self
            .final_review_progress
            .get_or_insert_with(Default::default);
        if progress.digest != digest {
            progress.digest = digest.to_owned();
            progress.decisions.clear();
        }
        progress
    }

    pub fn clear_final_decisions(&mut self) {
        if let Some(progress) = self.final_review_progress.as_mut() {
            if progress.passes.is_empty() {
                self.final_review_progress = None;
            } else {
                progress.digest.clear();
                progress.decisions.clear();
            }
        }
    }

    fn translation_pass_fingerprint(&self, rendered: &Cue) -> Option<String> {
        let source = self
            .cues
            .get(rendered.id.checked_sub(1)?)
            .filter(|cue| cue.id == rendered.id)?;
        let bytes = serde_json::to_vec(&(source, rendered)).ok()?;
        Some(crate::final_review::fingerprint(&bytes))
    }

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,
}

impl ModelTuning {
    pub fn validate(&self) -> Result<(), String> {
        if [
            (self.temperature, 0.0..=2.0),
            (self.top_p, 0.0..=1.0),
            (self.presence_penalty, -2.0..=2.0),
            (self.frequency_penalty, -2.0..=2.0),
        ]
        .into_iter()
        .any(|(value, range)| value.is_some_and(|value| !range.contains(&value)))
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
            return String::new();
        }
        use std::fmt::Write;
        let mut signature = format!(
            "{:?}:{:?}:{:?}",
            self.temperature.map(f64::to_bits),
            self.thinking,
            self.effort
        );
        for (name, value) in [
            ("top_p", self.top_p),
            ("presence_penalty", self.presence_penalty),
            ("frequency_penalty", self.frequency_penalty),
        ] {
            if let Some(value) = value {
                let _ = write!(signature, ":{name}={}", value.to_bits());
            }
        }
        signature
    }

    pub(crate) fn with_global(&self, global: &Self) -> Self {
        let mut tuning = self.clone();
        if global.thinking.is_some() {
            tuning.thinking = global.thinking;
            tuning.effort = global.effort.clone();
        }
        tuning.top_p = tuning.top_p.or(global.top_p);
        tuning.presence_penalty = tuning.presence_penalty.or(global.presence_penalty);
        tuning.frequency_penalty = tuning.frequency_penalty.or(global.frequency_penalty);
        tuning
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
            ..Default::default()
        };
        assert!(tuning.validate().is_ok());
        assert_ne!(tuning.signature(), settings.tuning.signature());
        tuning.thinking = None;
        assert!(tuning.validate().is_err());
        tuning.effort = None;
        tuning.temperature = Some(f64::NAN);
        assert!(tuning.validate().is_err());
    }

    #[test]
    fn sampling_values_preserve_legacy_serialization_and_change_signatures() {
        let old = r#"{"temperature":0.2,"thinking":false,"effort":null}"#;
        let mut tuning: ModelTuning = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&tuning).unwrap(), old);
        let signature = format!("Some({}):Some(false):None", 0.2f64.to_bits());
        assert_eq!(tuning.signature(), signature);
        tuning.top_p = Some(0.0);
        assert!(tuning.validate().is_ok());
        assert_ne!(tuning.signature(), signature);
        let signature = tuning.signature();
        tuning.presence_penalty = Some(-2.0);
        assert_ne!(tuning.signature(), signature);
        let signature = tuning.signature();
        tuning.frequency_penalty = Some(2.0);
        assert_ne!(tuning.signature(), signature);
        assert!(tuning.validate().is_ok());
        assert_eq!(
            serde_json::from_str::<ModelTuning>(&serde_json::to_string(&tuning).unwrap()).unwrap(),
            tuning
        );
        for invalid in [
            ModelTuning {
                top_p: Some(1.01),
                ..Default::default()
            },
            ModelTuning {
                top_p: Some(f64::NAN),
                ..Default::default()
            },
            ModelTuning {
                presence_penalty: Some(-2.01),
                ..Default::default()
            },
            ModelTuning {
                frequency_penalty: Some(f64::INFINITY),
                ..Default::default()
            },
        ] {
            assert!(invalid.validate().is_err());
        }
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
