use std::{
    collections::BTreeSet,
    env, fs,
    path::Path,
    sync::{Arc, Mutex},
};
use subtitle_crew::{
    engine::{self, TranslationConfig, TranslationEvent},
    model::{Mode, ModelTuning, Project},
    qa::session::{signature, UnitResult},
    srt,
};

fn optional_env(name: &str) -> Result<Option<String>, env::VarError> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error),
    }
}

fn tuning_from_env() -> Result<ModelTuning, Box<dyn std::error::Error>> {
    let tuning = ModelTuning {
        temperature: optional_env("SUBTRANS_TEMPERATURE")?
            .map(|v| v.parse())
            .transpose()?,
        thinking: optional_env("SUBTRANS_THINKING")?
            .map(|v| v.parse())
            .transpose()?,
        effort: optional_env("SUBTRANS_EFFORT")?,
        ..Default::default()
    };
    tuning.validate()?;
    Ok(tuning)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = env::args_os()
        .nth(1)
        .ok_or("Usage: local_trial <input.srt>")?;
    let original = srt::parse(&fs::read_to_string(input)?)?;
    if original.len() < 10 {
        return Err("Fewer than 10 cues".into());
    }
    let tuning = tuning_from_env()?;
    let endpoint = env::var("SUBTRANS_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8080/v1/chat/completions".to_owned());
    let model = subtitle_crew::film::configured_model(&endpoint)?;
    let mut project = Project {
        cues: original.clone(),
        ..Default::default()
    };
    project.settings.model = model.clone();
    project.settings.advanced.tuning = tuning.clone();
    let trial = Arc::new(Mutex::new(Project {
        cues: original[..10].to_vec(),
        settings: project.settings.clone(),
        ..Default::default()
    }));
    let config = TranslationConfig {
        endpoint: endpoint.clone(),
        model: model.clone(),
        key: String::new(),
        terms: vec![],
        characters: vec![],
        summary: String::new(),
        instructions: String::new(),
        max_batch_chars: 4000,
        max_output_tokens: 4096,
        review_endpoint: endpoint.clone(),
        review_model: model,
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits: subtitle_crew::model::AdvancedSettings {
            tuning: tuning.clone(),
            ..Default::default()
        },
    };
    let job = engine::start_translation(Arc::clone(&trial), config, Mode::Full);
    let mut reviewed = false;
    for event in job.events {
        match event {
            TranslationEvent::Applied(id) => eprintln!("Translated {id}"),
            TranslationEvent::Failed(ids, error) => eprintln!("Failed {ids:?}: {error}"),
            TranslationEvent::Review {
                audit,
                ids,
                suggestions,
                unresolved,
                prompt,
                model,
                ..
            } => {
                eprintln!("Reviewed {ids:?}: {} suggestions", suggestions.len());
                reviewed = true;
                let decorated = format!(
                    "{}\n模型：{}\n服務：{}{}",
                    prompt,
                    model,
                    endpoint,
                    tuning.signature()
                );
                project.review_session.record(UnitResult {
                    ids,
                    prompt: signature(&decorated),
                    model,
                    audit,
                    pending: if project.settings.advanced.review_v10 {
                        unresolved.clone()
                    } else {
                        vec![]
                    },
                    succeeded: project.settings.advanced.review_v10 || unresolved.is_empty(),
                    suggestions,
                });
            }
            TranslationEvent::ReviewFailed {
                ids,
                error,
                prompt,
                model,
                ..
            } => {
                eprintln!("Review failed {ids:?}: {error}");
                let decorated = format!(
                    "{}\n模型：{}\n服務：{}{}",
                    prompt,
                    model,
                    endpoint,
                    tuning.signature()
                );
                project.review_session.record(UnitResult {
                    ids: ids.clone(),
                    prompt: signature(&decorated),
                    model,
                    audit: vec![subtitle_crew::qa::ai::ReviewAudit {
                        ids: ids.clone(),
                        stage: "review".into(),
                        code: subtitle_crew::qa::session::error_code(&error).into(),
                    }],
                    pending: vec![],
                    succeeded: false,
                    suggestions: vec![],
                });
            }
            TranslationEvent::Finished => break,
            _ => {}
        }
    }
    let trial = trial.lock().map_err(|_| "Lock poisoned")?;
    for (source, translated) in original.iter().zip(&trial.cues) {
        if source.id != translated.id
            || source.start_ms != translated.start_ms
            || source.end_ms != translated.end_ms
            || translated.translation.trim().is_empty()
        {
            return Err("Trial verification failed".into());
        }
    }
    project.cues[..10].clone_from_slice(&trial.cues);
    project.batches = trial.batches.clone();
    project.runs = trial.runs.clone();
    project.history = trial.history.clone();
    engine::save(Path::new("target/ramayana-trial.json"), &project)?;
    fs::write(
        "target/ramayana-trial.srt",
        srt::export(&project.cues[..10], true),
    )?;
    if !reviewed {
        return Err("AI review failed".into());
    }
    Ok(())
}
