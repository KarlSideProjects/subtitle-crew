use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
    sync::{Arc, Mutex},
};
use subtitle_crew::{
    engine::{self, Meter, TranslationConfig, TranslationEvent},
    model::{Mode, ModelTuning, Project},
    qa::{self, Term},
    srt,
};

fn write_json(
    path: &Path,
    value: &impl serde::Serialize,
) -> Result<(), Box<dyn std::error::Error>> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}
fn trace_private(entry: &mut Value, enabled: bool, prompt: &str, result: &Result<String, String>) {
    if enabled {
        entry["prompt"] = json!(prompt);
        if let Ok(raw) = result {
            entry["raw_response"] = json!(raw);
        }
    }
}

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

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoryCache {
    version: u8,
    executable: u64,
    model_revision: String,
    identity: String,
    scanned: usize,
    evidence: Vec<subtitle_crew::v11::Evidence>,
    conflicts: Vec<subtitle_crew::v11::Evidence>,
    rejected_evidence: usize,
    checksum: u64,
}

fn cache_checksum(cache: &StoryCache) -> Result<u64, Box<dyn std::error::Error>> {
    use std::hash::{Hash, Hasher};
    let mut value = serde_json::to_value(cache)?;
    value
        .as_object_mut()
        .ok_or("Invalid story cache")?
        .remove("checksum");
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_vec(&value)?.hash(&mut hash);
    Ok(hash.finish())
}

fn file_fingerprint(path: &Path) -> Result<u64, Box<dyn std::error::Error>> {
    use std::hash::{Hash, Hasher};
    if fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        return Err("Story cache too large".into());
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    fs::read(path)?.hash(&mut hash);
    Ok(hash.finish())
}

fn story_cache_binding(
    input: Option<&str>,
    output: Option<&str>,
    revision: Option<&str>,
    exe: Option<u64>,
) -> Result<Option<Value>, Box<dyn std::error::Error>> {
    if input.is_some() && output.is_some() {
        return Err("Choose exactly one story cache direction".into());
    }
    if let Some(path) = input {
        Ok(Some(
            json!({"direction":"in", "path":path, "revision":revision, "executable":exe, "input_fingerprint":file_fingerprint(Path::new(path))?}),
        ))
    } else {
        Ok(output.map(
            |path| json!({"direction":"out", "path":path, "revision":revision, "executable":exe}),
        ))
    }
}

fn same_story(a: &Project, b: &Project) -> Result<bool, Box<dyn std::error::Error>> {
    Ok(a.v11.identity == b.v11.identity
        && a.v11.scanned == b.v11.scanned
        && a.v11.rejected_evidence == b.v11.rejected_evidence
        && serde_json::to_value(&a.v11.evidence)? == serde_json::to_value(&b.v11.evidence)?
        && serde_json::to_value(&a.v11.conflicts)? == serde_json::to_value(&b.v11.conflicts)?)
}

fn executable_fingerprint() -> Result<u64, Box<dyn std::error::Error>> {
    use std::hash::{Hash, Hasher};
    let bytes = fs::read(env::current_exe()?)?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    Ok(hash.finish())
}

fn validate_story_cache(
    cache: &StoryCache,
    project: &Project,
    config: &TranslationConfig,
    exe: u64,
    revision: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if cache.checksum != cache_checksum(cache)?
        || cache.version != 1
        || cache.executable != exe
        || cache.model_revision != revision
        || revision.trim().is_empty()
        || cache.scanned != project.cues.len()
        || cache.identity.is_empty()
    {
        return Err("Story cache identity or completeness mismatch".into());
    }
    for evidence in cache.evidence.iter().chain(&cache.conflicts) {
        let cue = project
            .cues
            .iter()
            .find(|cue| cue.id == evidence.id)
            .ok_or("Story cache unknown cue")?;
        if evidence.quote.is_empty()
            || !cue.original.contains(&evidence.quote)
            || evidence.claim.trim().is_empty()
            || evidence.claim.len() > 1000
        {
            return Err("Story cache invalid evidence".into());
        }
    }
    let mut trial = project.clone();
    trial.v11.identity = cache.identity.clone();
    trial.v11.scanned = cache.scanned;
    if !subtitle_crew::v11::matches_story(&trial, config) {
        return Err("Story cache does not match source or settings".into());
    }
    Ok(())
}

fn import_story_cache(
    path: &Path,
    project: &mut Project,
    config: &TranslationConfig,
    exe: u64,
    revision: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if fs::metadata(path)?.len() > 16 * 1024 * 1024 {
        return Err("Story cache too large".into());
    }
    let cache: StoryCache = serde_json::from_slice(&fs::read(path)?)?;
    validate_story_cache(&cache, project, config, exe, revision)?;
    project.v11.identity = cache.identity;
    project.v11.scanned = cache.scanned;
    project.v11.evidence = cache.evidence;
    project.v11.conflicts = cache.conflicts;
    project.v11.rejected_evidence = cache.rejected_evidence;
    Ok(())
}

fn export_story_cache(
    path: &Path,
    project: &Project,
    config: &TranslationConfig,
    exe: u64,
    revision: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    if !subtitle_crew::v11::matches_story(project, config) {
        return Err("Story scan incomplete".into());
    }
    let mut cache = StoryCache {
        version: 1,
        executable: exe,
        model_revision: revision.to_owned(),
        identity: project.v11.identity.clone(),
        scanned: project.v11.scanned,
        evidence: project.v11.evidence.clone(),
        conflicts: project.v11.conflicts.clone(),
        rejected_evidence: project.v11.rejected_evidence,
        checksum: 0,
    };
    cache.checksum = cache_checksum(&cache)?;
    validate_story_cache(&cache, project, config, exe, revision)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(&serde_json::to_vec(&cache)?)?;
    file.sync_all()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var("SUBTRANS_REVIEW_V10").as_deref() == Ok("true") {
        return Err("第十版已移除，請改用 smart_film 執行智慧審校".into());
    }
    let args: Vec<String> = env::args().collect();
    if !(3..=5).contains(&args.len()) {
        return Err(
            "usage: acceptance INPUT.srt OUTPUT_DIR [TERMS.json] [INSTRUCTIONS.txt]".into(),
        );
    }
    let input = fs::read_to_string(&args[1])?;
    let cues = srt::parse(&input)?;
    let configured: Vec<Term> = if args.len() > 3 {
        serde_json::from_slice(&fs::read(&args[3])?)?
    } else {
        vec![]
    };
    let terms = qa::terms::retained_terms(&cues, &configured);
    let instructions = if args.len() > 4 {
        fs::read_to_string(&args[4])?
    } else {
        String::new()
    };
    let tuning = tuning_from_env()?;
    let quality: u8 = optional_env("SUBTRANS_V11")?
        .unwrap_or_else(|| "0".into())
        .parse()?;
    if quality > 2 {
        return Err("Invalid V11 quality".into());
    }
    let deep = env::var("SUBTRANS_DEEP").as_deref() == Ok("true");
    let independent = env::var("SUBTRANS_INDEPENDENT").as_deref() == Ok("true");
    let ranked = env::var("SUBTRANS_RANKED").as_deref() == Ok("true");
    let semantic = env::var("SUBTRANS_SEMANTIC").as_deref() == Ok("true");
    if semantic && !ranked {
        return Err("Semantic mode requires ranked mode".into());
    }
    let ranked_thinking = env::var("SUBTRANS_RANKED_THINKING").as_deref() == Ok("true");
    if ranked_thinking && !ranked {
        return Err("Ranked thinking requires ranked mode".into());
    }
    if ranked && (!independent || !deep || quality == 0) {
        return Err("Ranked mode requires V11, deep and independent".into());
    }
    if independent && !deep {
        return Err("Independent mode requires deep mode".into());
    }
    let deep_seed = optional_env("SUBTRANS_DEEP_SEED")?;
    let fresh = env::var("SUBTRANS_FRESH_SAMPLE").as_deref() == Ok("true");
    let sample: Option<BTreeSet<usize>> = optional_env("SUBTRANS_SAMPLE")?
        .map(|path| -> Result<_, Box<dyn std::error::Error>> {
            let value: Value = serde_json::from_slice(&fs::read(path)?)?;
            let ids: Vec<usize> = serde_json::from_value(value["ids"].clone())?;
            let unique: BTreeSet<_> = ids.iter().copied().collect();
            if ids.is_empty()
                || unique.len() != ids.len()
                || unique.iter().any(|id| !cues.iter().any(|c| c.id == *id))
            {
                return Err("Invalid sample IDs".into());
            }
            Ok(unique)
        })
        .transpose()?;
    if sample.is_some() && !independent {
        return Err("Sample requires independent mode".into());
    }
    if fresh && (sample.is_none() || !independent || quality == 0 || deep_seed.is_some()) {
        return Err(
            "Fresh sample requires V11, deep, independent and sample, without a seed".into(),
        );
    }
    if (!fresh && deep != deep_seed.is_some()) || (deep && quality == 0) {
        return Err("Deep mode requires V11 quality and a seed".into());
    }
    let mut v11 = subtitle_crew::v11::Options {
        quality,
        deep,
        independent,
        ranked,
        semantic,
        ..Default::default()
    };
    if ranked_thinking {
        for tuning in [&mut v11.editor_tuning, &mut v11.judge_tuning] {
            tuning.thinking = Some(true);
            tuning.effort = Some("high".into());
        }
    }
    let v10 = quality > 0;
    let v9 = v10 || env::var("SUBTRANS_REVIEW_V9").as_deref() == Ok("true");
    if v9 {
        subtitle_crew::glossary::validate(&configured)?;
    }
    let endpoint = env::var("SUBTRANS_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8080/v1/chat/completions".into());
    let model = subtitle_crew::film::configured_model(&endpoint)?;
    let film: Option<subtitle_crew::film::Film> = env::var("SUBTRANS_FILM")
        .ok()
        .map(|path| -> Result<_, Box<dyn std::error::Error>> {
            let f: subtitle_crew::film::Film = serde_json::from_slice(&fs::read(path)?)?;
            if !f.usable() {
                return Err("Invalid film".into());
            }
            Ok(f)
        })
        .transpose()?;
    let scanned = if v9 {
        let saved = engine::load(Path::new(&env::var("SUBTRANS_SCAN")?))?;
        if saved.settings.model != model
            || !saved.glossary.complete
            || saved.glossary.scanned != cues.len()
            || saved.cues.len() != cues.len()
            || saved.cues.iter().zip(&cues).any(|(a, b)| {
                a.id != b.id
                    || a.original != b.original
                    || a.start_ms != b.start_ms
                    || a.end_ms != b.end_ms
            })
        {
            return Err("Scan input changed or incomplete".into());
        }
        Some(saved.glossary)
    } else {
        None
    };
    let v8 = v9 || env::var("SUBTRANS_REVIEW_V8").as_deref() == Ok("true");
    let v7 = v8 || env::var("SUBTRANS_REVIEW_V7").as_deref() == Ok("true");
    let v6 = v7 || env::var("SUBTRANS_REVIEW_V6").as_deref() == Ok("true");
    let v5 = v6 || env::var("SUBTRANS_REVIEW_V5").as_deref() == Ok("true");
    let fixed_review = optional_env("SUBTRANS_FIXED_REVIEW")?;
    let fixed_project = optional_env("SUBTRANS_FIXED_PROJECT")?;
    if fresh && (fixed_review.is_some() || fixed_project.is_some()) {
        return Err("Fresh sample cannot use fixed replay".into());
    }
    if fixed_review.is_some() != fixed_project.is_some() || (fixed_review.is_some() && !v5) {
        return Err("Fixed replay requires V5 and both fixed paths".into());
    }
    let fixed: Option<BTreeMap<usize, Value>> = fixed_review
        .as_ref()
        .map(|path| {
            fs::read(path).and_then(|bytes| serde_json::from_slice(&bytes).map_err(Into::into))
        })
        .transpose()?;
    let cache_in = optional_env("SUBTRANS_STORY_CACHE_IN")?;
    let cache_out = optional_env("SUBTRANS_STORY_CACHE_OUT")?;
    let cache_revision = optional_env("SUBTRANS_STORY_MODEL_VERSION")?;
    let cache_enabled = cache_in.is_some() || cache_out.is_some();
    if cache_in.is_some() && cache_out.is_some() {
        return Err("Choose exactly one story cache direction".into());
    }
    if cache_enabled
        && (!fresh
            || quality == 0
            || deep_seed.is_some()
            || fixed.is_some()
            || fixed_project.is_some()
            || cache_revision
                .as_deref()
                .is_none_or(|v| v.trim().is_empty()))
    {
        return Err("Story cache requires fresh V11 and an explicit model version".into());
    }
    let cache_exe = if cache_enabled {
        Some(executable_fingerprint()?)
    } else {
        None
    };
    let cache_identity = story_cache_binding(
        cache_in.as_deref(),
        cache_out.as_deref(),
        cache_revision.as_deref(),
        cache_exe,
    )?;
    let dir = Path::new(&args[2]);
    let mut identity = json!({"input":input,"configured_terms":configured,"instructions":instructions,"endpoint":endpoint,"model":model});
    identity["draft_pipeline"] = json!("context-4");
    if let Some(cache) = cache_identity {
        identity["story_cache"] = cache;
    }
    if quality > 0 {
        identity["v11"] = serde_json::to_value(&v11)?;
    }
    if film.is_some() {
        identity["film"] = serde_json::to_value(&film)?;
    }
    if v5 {
        identity["review_v5"] = json!(true);
    }
    if v6 {
        identity["review_v6"] = json!(true);
    }
    if v9 {
        if v10 {
            identity["review_v10"] = json!(true);
            identity["review_v10_revision"] = json!(subtitle_crew::engine::REVIEW_V10_REVISION);
        }
        identity["review_v9"] = json!(true);
        identity["scan"] = json!(scanned);
    }
    if v8 {
        identity["review_v8"] = json!(true);
    }
    if v7 {
        identity["review_v7"] = json!(true);
    }
    if let (Some(review), Some(project)) = (&fixed_review, &fixed_project) {
        identity["fixed_review"] = json!(fixed
            .as_ref()
            .unwrap()
            .iter()
            .map(|(key, entry)| (
                key,
                json!({"ids": entry["ids"], "detected": entry["outcome"]["detected"]})
            ))
            .collect::<BTreeMap<_, _>>());
        identity["fixed_project"] = serde_json::from_slice(&fs::read(project)?)?;
        if fs::canonicalize(project)?.parent()
            == Some(fs::canonicalize(dir).unwrap_or_default().as_path())
            || fs::canonicalize(review)?.parent()
                == Some(fs::canonicalize(dir).unwrap_or_default().as_path())
        {
            return Err("Output directory must differ from fixed sources".into());
        }
    }
    if tuning != ModelTuning::default() {
        identity["tuning"] = serde_json::to_value(&tuning)?;
    }
    let seed: Option<Value> = deep_seed
        .as_ref()
        .map(|path| -> Result<Value, Box<dyn std::error::Error>> {
            Ok(serde_json::from_slice(&fs::read(path)?)?)
        })
        .transpose()?;
    if let Some(seed) = &seed {
        let mut original_identity = identity.clone();
        original_identity["v11"]
            .as_object_mut()
            .ok_or("Missing V11 options")?
            .remove("deep");
        original_identity["v11"]
            .as_object_mut()
            .ok_or("Missing V11 options")?
            .remove("independent");
        original_identity["v11"]
            .as_object_mut()
            .ok_or("Missing V11 options")?
            .remove("ranked");
        original_identity["v11"]
            .as_object_mut()
            .ok_or("Missing V11 options")?
            .remove("semantic");
        if ranked_thinking {
            let defaults = subtitle_crew::v11::Options::default();
            original_identity["v11"]["editor_tuning"] =
                serde_json::to_value(defaults.editor_tuning)?;
            original_identity["v11"]["judge_tuning"] = serde_json::to_value(defaults.judge_tuning)?;
        }
        if seed["identity"] != original_identity {
            return Err("Deep seed settings differ".into());
        }
        identity["deep_seed"] = seed.clone();
    }
    if fresh {
        identity["fresh_sample"] = json!(true);
    }
    if let Some(ids) = &sample {
        identity["sample_ids"] = serde_json::to_value(ids)?;
    }
    if dir.exists() {
        let path = dir.join("identity.json");
        if !path.exists() || serde_json::from_slice::<Value>(&fs::read(path)?)? != identity {
            return Err("Output directory is not an identical checkpoint".into());
        }
    } else {
        fs::create_dir(dir)?;
        write_json(&dir.join("identity.json"), &identity)?;
    }
    let project_path = dir.join("project.json");
    let mut project = if project_path.exists() {
        engine::load(&project_path)?
    } else if let Some(path) = &fixed_project {
        engine::load(Path::new(path))?
    } else {
        Project {
            cues: cues.clone(),
            ..Default::default()
        }
    };
    if project.cues.len() != cues.len()
        || project.cues.iter().zip(&cues).any(|(saved, source)| {
            saved.id != source.id
                || saved.original != source.original
                || saved.start_ms != source.start_ms
                || saved.end_ms != source.end_ms
        })
    {
        return Err("Project checkpoint does not match input".into());
    }
    if fresh
        && project_path.exists()
        && project
            .cues
            .iter()
            .any(|cue| sample.as_ref().is_some_and(|ids| ids.contains(&cue.id)) && cue.locked)
    {
        return Err("Sample checkpoint contains locked targets".into());
    }
    if project_path.exists() && project.settings.advanced.tuning != tuning {
        return Err("Project checkpoint model parameters differ".into());
    }
    if project_path.exists()
        && serde_json::to_value(&project.settings.advanced.v11)? != serde_json::to_value(&v11)?
    {
        return Err("Project checkpoint V11 parameters differ".into());
    }
    if project_path.exists() && project.film != film {
        return Err("Project checkpoint film differs".into());
    }
    project.set_film(film);
    project.settings.model = model.clone();
    project.settings.advanced.tuning = tuning.clone();
    project.settings.advanced.review_v5 = v5;
    project.settings.advanced.review_v6 = v6;
    project.settings.advanced.review_v7 = v7;
    project.settings.advanced.review_v8 = v8;
    project.settings.advanced.review_v9 = v9;
    project.settings.advanced.review_v10 = v10;
    project.settings.advanced.v11 = v11.clone();
    if v10 {
        project.settings.advanced.max_output_tokens = 4096;
        project.settings.advanced.max_batch_chars = 1100;
    }
    if v9 {
        if !project_path.exists() {
            if let Some(mut book) = scanned {
                for t in &book.pending {
                    if !configured.iter().any(|v| v.source == t.source) {
                        book.skipped.push(t.source.clone());
                    }
                }
                book.pending.clear();
                project.glossary = book;
            }
        }
        project.settings.advanced.enable_memory = true;
    }
    project.settings.advanced.terms = terms.clone();
    if !project_path.exists() {
        if let Some(seed) = &seed {
            let state: subtitle_crew::v11::State = serde_json::from_value(seed["state"].clone())?;
            if state.scanned != cues.len()
                || state.identity.is_empty()
                || state.draft.len() != cues.len()
                || state.draft.iter().zip(&cues).any(|(draft, source)| {
                    draft.id != source.id
                        || draft.original != source.original
                        || draft.start_ms != source.start_ms
                        || draft.end_ms != source.end_ms
                        || draft.translation.trim().is_empty()
                })
            {
                return Err("Deep seed draft or story is incomplete".into());
            }
            project.cues = state.draft.clone();
            if let Some(ids) = &sample {
                for cue in &mut project.cues {
                    if !ids.contains(&cue.id) {
                        cue.locked = true;
                    }
                }
            }
            project.v11 = state;
        }
    }
    if fresh && !project_path.exists() {
        for cue in &mut project.cues {
            cue.locked = !sample.as_ref().ok_or("Missing sample")?.contains(&cue.id);
        }
    }
    if let Some(ids) = &sample {
        let original = if let Some(seed) = &seed {
            serde_json::from_value::<subtitle_crew::v11::State>(seed["state"].clone())?.draft
        } else {
            cues.clone()
        };
        if project.cues.iter().zip(&original).any(|(cue, before)| {
            !ids.contains(&cue.id)
                && (!cue.locked
                    || cue.translation != before.translation
                    || cue.version != before.version)
        }) {
            return Err("Non-sample checkpoint changed".into());
        }
    }
    write_json(&dir.join("terms.json"), &terms)?;
    let config = TranslationConfig {
        endpoint: endpoint.clone(),
        model: model.clone(),
        key: String::new(),
        terms: terms.clone(),
        characters: vec![],
        summary: project.context_summary(),
        instructions: instructions.clone(),
        max_batch_chars: 1100,
        max_output_tokens: 4096,
        review_endpoint: endpoint.clone(),
        review_model: model.clone(),
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits: subtitle_crew::model::AdvancedSettings {
            tuning,
            v11,
            review_v5: v5,
            review_v6: v6,
            review_v7: v7,
            review_v8: v8,
            review_v9: v9,
            review_v10: v10,
            ..Default::default()
        },
    };
    let mut cache_exported = false;
    if let Some(path) = &cache_out {
        if Path::new(path).exists() {
            if !project_path.exists() {
                return Err("Story cache output already exists".into());
            }
            let mut trial = project.clone();
            import_story_cache(
                Path::new(path),
                &mut trial,
                &config,
                cache_exe.ok_or("Missing executable identity")?,
                cache_revision.as_deref().ok_or("Missing model version")?,
            )?;
            if !same_story(&project, &trial)? {
                return Err("Story cache differs from checkpoint".into());
            }
            cache_exported = true;
        }
    }
    if let Some(path) = &cache_in {
        if project_path.exists() {
            let mut trial = project.clone();
            import_story_cache(
                Path::new(path),
                &mut trial,
                &config,
                cache_exe.ok_or("Missing executable identity")?,
                cache_revision.as_deref().ok_or("Missing model version")?,
            )?;
            if !same_story(&project, &trial)? {
                return Err("Story cache differs from checkpoint".into());
            }
        } else {
            import_story_cache(
                Path::new(path),
                &mut project,
                &config,
                cache_exe.ok_or("Missing executable identity")?,
                cache_revision.as_deref().ok_or("Missing model version")?,
            )?;
        }
    }
    if deep && !fresh && !subtitle_crew::v11::matches_story(&project, &config) {
        return Err("Deep seed story identity differs".into());
    }
    engine::save(&project_path, &project)?;
    let state_path = dir.join("translation-status.json");
    let mut status: BTreeMap<usize, String> = if state_path.exists() {
        serde_json::from_slice(&fs::read(&state_path)?)?
    } else {
        BTreeMap::new()
    };
    if fixed.is_some()
        && project
            .cues
            .iter()
            .any(|cue| cue.translation.trim().is_empty())
    {
        return Err("Fixed project has untranslated cues".into());
    }
    let shared = Arc::new(Mutex::new(project));
    let round_path = dir.join("translation-round.json");
    let mut round: usize = if round_path.exists() {
        serde_json::from_slice(&fs::read(&round_path)?)?
    } else {
        0
    };
    let mut draft_checked = false;
    for _attempt in 0..3 {
        let done = {
            let project = shared.lock().map_err(|_| "lock poisoned")?;
            project
                .cues
                .iter()
                .all(|c| c.locked || !c.translation.trim().is_empty())
                && (quality == 0 || project.v11.complete)
        };
        if done {
            break;
        }
        let first_round = round == 0;
        round += 1;
        let mut run_config = config.clone();
        if !first_round && quality == 0 {
            run_config.max_batch_chars = 1;
            run_config.instructions.push_str(
                "\nTranslate only the requested subtitle. Return only the requested format.",
            );
        }
        let job = engine::start_translation(Arc::clone(&shared), run_config, Mode::Standard);
        let mut finished = false;
        for event in job.events {
            match &event {
                TranslationEvent::Failed(ids, error) => {
                    eprintln!("Translation failed {ids:?}: {error}")
                }
                TranslationEvent::BatchTrace {
                    ids,
                    translations,
                    rejected,
                    action,
                } if action == "draft" => {
                    write_json(
                        &dir.join(format!("draft-{round}-{}.json", ids[0])),
                        &json!({"draft":translations,"changed":rejected}),
                    )?;
                }
                TranslationEvent::BatchTrace {
                    ids,
                    translations,
                    rejected,
                    ..
                } if !rejected.is_empty()
                    && env::var("SUBTRANS_TRACE_REJECTED").as_deref() == Ok("true") =>
                {
                    write_json(
                        &dir.join(format!("translation-rejected-{round}-{}.json", ids[0])),
                        &translations,
                    )?;
                }
                _ => {}
            }
            if let TranslationEvent::Applied(id) = event {
                status
                    .entry(id)
                    .or_insert_with(|| if first_round { "first" } else { "retry" }.to_owned());
            }
            if let TranslationEvent::Finished = event {
                finished = true;
            }
            let locked = shared.lock().map_err(|_| "lock poisoned")?;
            if let Some(path) = &cache_out {
                if !cache_exported && subtitle_crew::v11::matches_story(&locked, &config) {
                    export_story_cache(
                        Path::new(path),
                        &locked,
                        &config,
                        cache_exe.ok_or("Missing executable identity")?,
                        cache_revision.as_deref().ok_or("Missing model version")?,
                    )?;
                    cache_exported = true;
                }
            }
            engine::save(&project_path, &locked)?;
            if quality > 0 {
                write_json(&dir.join("v11-state.json"), &locked.v11)?;
                write_json(&dir.join("v11-records.json"), &locked.v11.records)?;
                if !draft_checked && !locked.v11.draft.is_empty() {
                    let mut draft_project = locked.clone();
                    draft_project.cues = locked.v11.draft.clone();
                    if sample.is_some() && !fresh {
                        let original: subtitle_crew::v11::State = serde_json::from_value(
                            seed.as_ref().ok_or("Missing seed")?["state"].clone(),
                        )?;
                        for (cue, source) in draft_project.cues.iter_mut().zip(&original.draft) {
                            cue.locked = source.locked;
                        }
                    }
                    if fresh {
                        draft_project
                            .cues
                            .retain(|c| sample.as_ref().is_some_and(|ids| ids.contains(&c.id)));
                    }
                    let mut draft_project = subtitle_crew::opencc::finalize(&draft_project)?;
                    subtitle_crew::glossary::harmonize(&mut draft_project)?;
                    let draft_path = dir.join("draft.srt");
                    let draft = srt::export(&draft_project.cues, true);
                    if draft_path.exists() && fs::read_to_string(&draft_path)? != draft {
                        return Err("Draft checkpoint differs".into());
                    }
                    fs::write(draft_path, draft)?;
                    draft_checked = true;
                }
            }
            drop(locked);
            write_json(&state_path, &status)?;
        }
        if !finished {
            return Err("Translation interrupted; rerun to resume".into());
        }
        // Only a completed pass may switch missing cues to single-line retries.
        write_json(&round_path, &round)?;
    }
    let project = shared.lock().map_err(|_| "lock poisoned")?;
    if fresh
        && (project.cues.len() != cues.len()
            || project.cues.iter().zip(&cues).any(|(saved, source)| {
                saved.id != source.id
                    || saved.original != source.original
                    || saved.start_ms != source.start_ms
                    || saved.end_ms != source.end_ms
                    || (sample.as_ref().is_some_and(|ids| ids.contains(&saved.id)) && saved.locked)
            }))
    {
        return Err("Fresh sample checkpoint changed source or target locks".into());
    }
    if quality > 0 {
        write_json(&dir.join("v11-state.json"), &project.v11)?;
        write_json(&dir.join("v11-records.json"), &project.v11.records)?;
        if !draft_checked && !project.v11.draft.is_empty() {
            let mut draft_project = project.clone();
            draft_project.cues = project.v11.draft.clone();
            if sample.is_some() && !fresh {
                let original: subtitle_crew::v11::State =
                    serde_json::from_value(seed.as_ref().ok_or("Missing seed")?["state"].clone())?;
                for (cue, source) in draft_project.cues.iter_mut().zip(&original.draft) {
                    cue.locked = source.locked;
                }
            }
            if fresh {
                draft_project
                    .cues
                    .retain(|c| sample.as_ref().is_some_and(|ids| ids.contains(&c.id)));
            }
            let mut draft_project = subtitle_crew::opencc::finalize(&draft_project)?;
            subtitle_crew::glossary::harmonize(&mut draft_project)?;
            let draft_path = dir.join("draft.srt");
            let draft = srt::export(&draft_project.cues, true);
            if draft_path.exists() && fs::read_to_string(&draft_path)? != draft {
                return Err("Draft checkpoint differs".into());
            }
            fs::write(draft_path, draft)?;
        }
    }
    if let Some(ids) = &sample {
        let original = if let Some(seed) = &seed {
            serde_json::from_value::<subtitle_crew::v11::State>(seed["state"].clone())?.draft
        } else {
            cues.clone()
        };
        if project.cues.iter().zip(&original).any(|(cue, before)| {
            !ids.contains(&cue.id)
                && (!cue.locked
                    || cue.translation != before.translation
                    || cue.version != before.version)
        }) {
            return Err("Non-sample subtitle changed".into());
        }
    }
    let missing: Vec<_> = project
        .cues
        .iter()
        .filter(|c| {
            sample.as_ref().is_none_or(|ids| ids.contains(&c.id))
                && srt::plain_text(&c.translation).is_empty()
        })
        .map(|c| c.id)
        .collect();
    let export_cues: Vec<_> = project
        .cues
        .iter()
        .filter(|cue| !fresh || sample.as_ref().is_some_and(|ids| ids.contains(&cue.id)))
        .cloned()
        .collect();
    let exported = srt::export(&export_cues, true);
    if missing.is_empty() {
        let parsed = srt::parse(&exported)?;
        if parsed.len() != export_cues.len()
            || parsed.iter().zip(&export_cues).any(|(a, b)| {
                a.id != b.id
                    || a.start_ms != b.start_ms
                    || a.end_ms != b.end_ms
                    || a.original != srt::plain_text(&b.translation)
            })
        {
            return Err("Exported subtitles do not round-trip".into());
        }
    }
    if let Some(ids) = &sample {
        let selected: Vec<_> = project
            .cues
            .iter()
            .filter(|c| ids.contains(&c.id))
            .cloned()
            .collect();
        fs::write(dir.join("translated.srt"), srt::export(&selected, true))?;
    } else {
        fs::write(dir.join("translated.srt"), exported)?;
    }
    let review_path = dir.join("review.json");
    let mut reviews: BTreeMap<usize, Value> = if review_path.exists() {
        serde_json::from_slice(&fs::read(&review_path)?)?
    } else {
        BTreeMap::new()
    };
    let mut review_failures = Vec::new();
    if missing.is_empty() && quality == 0 {
        let snapshot_path = dir.join("review-snapshot.json");
        let snapshot = serde_json::to_value(&project.cues)?;
        if snapshot_path.exists() {
            if serde_json::from_slice::<Value>(&fs::read(&snapshot_path)?)? != snapshot {
                return Err("Review checkpoint does not match project".into());
            }
        } else {
            write_json(&snapshot_path, &snapshot)?;
        }
        let units = qa::review_units(&project.cues);
        let mut meter = Meter::default();
        for (index, ids) in units.iter().enumerate() {
            if reviews.contains_key(&index) {
                continue;
            }
            let prompt = format!(
                "Reference instructions: {}\n{}",
                instructions,
                qa::ai::prompt(&project.cues, &units, index, &terms, "[]")?
            );
            let proposals: Option<Vec<qa::ai::Suggestion>> = fixed
                .as_ref()
                .map(|entries| {
                    let entry = entries.get(&index).ok_or("Missing fixed unit")?;
                    let saved_ids: Vec<usize> = serde_json::from_value(entry["ids"].clone())?;
                    if saved_ids != *ids {
                        return Err("Fixed unit IDs differ".into());
                    }
                    Ok::<_, Box<dyn std::error::Error>>(serde_json::from_value(
                        entry["outcome"]["detected"].clone(),
                    )?)
                })
                .transpose()?;
            if proposals.as_ref().is_some_and(Vec::is_empty) {
                reviews.insert(index, json!({"ids":ids, "skipped":true}));
                write_json(&review_path, &reviews)?;
                continue;
            }
            eprintln!("Review unit {}/{}", index + 1, units.len());
            let started = std::time::Instant::now();
            let mut trace = Vec::new();
            let result = if v5 {
                let review = if v10 {
                    qa::v6::review_v10
                } else if v8 {
                    qa::v6::review_v8
                } else if v7 {
                    qa::v6::review_v7
                } else if v6 {
                    qa::v6::review
                } else {
                    qa::v5::review
                };
                review(
                    &prompt,
                    &project.cues,
                    ids,
                    &terms,
                    &[],
                    proposals.as_deref(),
                    &mut |text, level| {
                        let mut stage = config.clone();
                        stage.limits.tuning = engine::review_stage_tuning(
                            &config.limits.tuning,
                            level,
                            &endpoint,
                            &model,
                        );
                        let result =
                            engine::request(&stage, &mut meter, &endpoint, &model, "", text);
                        let parsed = result.as_ref().ok().and_then(|raw| {
                            serde_json::from_str::<Value>(subtitle_crew::provider::json_content(
                                raw,
                            ))
                            .ok()
                        });
                        let mut entry = json!({"level":level,"response":parsed,"parse_ok":parsed.is_some(),"request_ok":result.is_ok(),"prompt_tokens":meter.prompt_tokens,"completion_tokens":meter.completion_tokens});
                        trace_private(
                            &mut entry,
                            env::var("SUBTRANS_PRIVATE_TRACE").as_deref() == Ok("1"),
                            text,
                            &result,
                        );
                        trace.push(entry);
                        write_json(&dir.join(format!("review-trace-{index}.json")), &trace)
                            .map_err(|error| error.to_string())?;
                        eprintln!(
                            "Review stage {level} ({:.1}s): {}",
                            started.elapsed().as_secs_f64(),
                            if result.is_ok() { "ok" } else { "failed" }
                        );
                        result
                    },
                )
            } else {
                qa::ai::review_detailed(&prompt, &project.cues, ids, &terms, &[], &mut |text| {
                    let result = engine::request(&config, &mut meter, &endpoint, &model, "", text);
                    let parsed = result.as_ref().ok().and_then(|raw| {
                        serde_json::from_str::<Value>(subtitle_crew::provider::json_content(raw))
                            .ok()
                    });
                    let mut entry = json!({"level": 0, "response": parsed, "parse_ok": parsed.is_some(), "request_ok": result.is_ok(), "prompt_tokens": meter.prompt_tokens, "completion_tokens": meter.completion_tokens});
                    trace_private(
                        &mut entry,
                        env::var("SUBTRANS_PRIVATE_TRACE").as_deref() == Ok("1"),
                        text,
                        &result,
                    );
                    trace.push(entry);
                    write_json(&dir.join(format!("review-trace-{index}.json")), &trace)
                        .map_err(|error| error.to_string())?;
                    result
                })
            };
            match result {
                Ok(outcome) => {
                    reviews.insert(index, json!({"ids":ids, "outcome":outcome}));
                    write_json(&review_path, &reviews)?;
                }
                Err(error) => {
                    eprintln!("Review failed: {error}");
                    review_failures.push(json!({"ids":ids,"error":error}));
                }
            }
        }
    }
    let mut report = json!({"cues":project.cues,"translation_status":status,"failed":missing,"reviews":reviews,"corrected":0,"review_units_expected":qa::review_units(&project.cues).len(),"review_failures":review_failures,"qa":qa::check_with_terms(&project.cues, &Default::default(), &terms),"term_findings":qa::check_terms(&project.cues, &terms)});
    if v5 {
        report["terminology_index"] =
            serde_json::to_value(qa::terms::index(&project.cues, &configured))?;
    }
    if let Some(ids) = &sample {
        report["sample_ids"] = serde_json::to_value(ids)?;
        report["scope"] = json!("sample");
    }
    if quality > 0 {
        report["v11"] = serde_json::to_value(&project.v11)?;
        write_json(&review_path, &reviews)?;
    }
    write_json(&dir.join("report.json"), &report)?;
    if !missing.is_empty()
        || (quality == 0 && reviews.len() != qa::review_units(&project.cues).len())
        || (quality > 0 && !project.v11.complete)
    {
        return Err("Incomplete; rerun to resume".into());
    }
    if fresh && !subtitle_crew::v11::matches_story(&project, &config) {
        return Err("Fresh sample story is incomplete or differs".into());
    }
    if v6 && fixed.is_none() {
        let mut final_source = project.clone();
        if fresh {
            final_source
                .cues
                .retain(|c| sample.as_ref().is_some_and(|ids| ids.contains(&c.id)));
        }
        let mut final_project = subtitle_crew::opencc::finalize(&final_source)?;
        if v9 {
            let changed = subtitle_crew::glossary::harmonize(&mut final_project)?;
            let missing = subtitle_crew::glossary::audit(&final_project.cues, &terms)?;
            write_json(
                &dir.join("glossary-audit.json"),
                &json!({"repaired":changed,"missing":missing,"pending":project.glossary.pending,"skipped":project.glossary.skipped}),
            )?;
        }
        let final_srt = srt::export(&final_project.cues, true);
        let parsed = srt::parse(&final_srt)?;
        if parsed.len() != final_project.cues.len()
            || parsed.iter().zip(&final_project.cues).any(|(a, b)| {
                a.id != b.id
                    || a.start_ms != b.start_ms
                    || a.end_ms != b.end_ms
                    || a.original != srt::plain_text(&b.translation)
            })
        {
            return Err("Final subtitles do not round-trip".into());
        }
        if let Some(ids) = &sample {
            let mut selected_project = final_project.clone();
            selected_project.cues.retain(|c| ids.contains(&c.id));
            write_json(&dir.join("final-tw.json"), &selected_project)?;
            let selected: Vec<_> = final_project
                .cues
                .iter()
                .filter(|c| ids.contains(&c.id))
                .cloned()
                .collect();
            fs::write(dir.join("final-tw.srt"), srt::export(&selected, true))?;
            let mut draft_project = project.clone();
            draft_project.cues = if fresh {
                project.v11.draft.clone()
            } else {
                serde_json::from_value::<subtitle_crew::v11::State>(
                    seed.as_ref().ok_or("Missing seed")?["state"].clone(),
                )?
                .draft
            };
            if fresh {
                if draft_project.cues.len() != cues.len()
                    || draft_project.cues.iter().zip(&cues).any(|(draft, source)| {
                        draft.id != source.id
                            || draft.original != source.original
                            || draft.start_ms != source.start_ms
                            || draft.end_ms != source.end_ms
                            || (ids.contains(&draft.id)
                                && (draft.locked || draft.translation.trim().is_empty()))
                            || (!ids.contains(&draft.id)
                                && (!draft.locked
                                    || draft.translation != source.translation
                                    || draft.version != source.version))
                    })
                {
                    return Err("Fresh sample draft differs from source or is incomplete".into());
                }
                draft_project.cues.retain(|c| ids.contains(&c.id));
            }
            let mut draft_project = subtitle_crew::opencc::finalize(&draft_project)?;
            subtitle_crew::glossary::harmonize(&mut draft_project)?;
            let selected: Vec<_> = draft_project
                .cues
                .into_iter()
                .filter(|c| ids.contains(&c.id))
                .collect();
            let draft = srt::export(&selected, true);
            let parsed = srt::parse(&draft)?;
            if parsed.len() != selected.len()
                || parsed.iter().zip(&selected).any(|(a, b)| {
                    a.id != b.id
                        || a.start_ms != b.start_ms
                        || a.end_ms != b.end_ms
                        || a.original != srt::plain_text(&b.translation)
                })
            {
                return Err("Sample draft does not round-trip".into());
            }
            fs::write(dir.join("sample-draft.srt"), draft)?;
        } else {
            write_json(&dir.join("final-tw.json"), &final_project)?;
            fs::write(dir.join("final-tw.srt"), final_srt)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod story_cache_tests {
    use super::*;
    use std::hash::{Hash, Hasher};
    use subtitle_crew::model::Cue;

    #[test]
    fn private_trace_is_opt_in_and_excludes_errors() {
        let mut entry = json!({"level": 2});
        trace_private(&mut entry, false, "prompt", &Ok("bad json".into()));
        assert!(entry.get("prompt").is_none());
        trace_private(&mut entry, true, "prompt", &Ok("bad json".into()));
        assert_eq!(entry["raw_response"], "bad json");
        let mut failed = json!({"level": 2});
        trace_private(&mut failed, true, "prompt", &Err("secret error".into()));
        assert!(failed.get("raw_response").is_none());
        assert!(!failed.to_string().contains("secret error"));
    }

    fn fixture() -> (Project, TranslationConfig, StoryCache) {
        let cues = vec![Cue {
            id: 1,
            start_ms: 1,
            end_ms: 2,
            original: "Original source".into(),
            ..Default::default()
        }];
        let config = TranslationConfig {
            endpoint: "http://127.0.0.1".into(),
            model: "model".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1100,
            max_output_tokens: 4096,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        };
        let mut options = config.limits.v11.clone();
        options.deep = false;
        options.independent = false;
        options.ranked = false;
        options.semantic = false;
        let serialized = serde_json::to_string(&(
            cues.iter()
                .map(|c| (c.id, c.start_ms, c.end_ms, &c.original))
                .collect::<Vec<_>>(),
            &config.terms,
            &options,
            &config.model,
            &config.endpoint,
            &config.summary,
            &config.instructions,
            &config.limits.tuning,
        ))
        .unwrap();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        serialized.hash(&mut h);
        let project = Project {
            cues,
            ..Default::default()
        };
        let mut cache = StoryCache {
            version: 1,
            executable: 7,
            model_revision: "model-revision".into(),
            identity: format!("{:016x}", h.finish()),
            scanned: 1,
            evidence: vec![],
            conflicts: vec![],
            rejected_evidence: 0,
            checksum: 0,
        };
        cache.checksum = cache_checksum(&cache).unwrap();
        (project, config, cache)
    }
    #[test]
    fn accepts_matching_story_and_rejects_changes() {
        let (mut project, config, mut cache) = fixture();
        assert!(validate_story_cache(&cache, &project, &config, 7, "model-revision").is_ok());
        assert!(validate_story_cache(&cache, &project, &config, 8, "model-revision").is_err());
        assert!(validate_story_cache(&cache, &project, &config, 7, "other").is_err());
        project.cues[0].original.push('x');
        assert!(validate_story_cache(&cache, &project, &config, 7, "model-revision").is_err());
        cache.scanned = 0;
        assert!(validate_story_cache(&cache, &project, &config, 7, "model-revision").is_err());
    }
    #[test]
    fn imports_only_story_and_refuses_overwrite() {
        let (mut project, config, cache) = fixture();
        project.v11.identity = cache.identity.clone();
        project.v11.scanned = cache.scanned;
        project.cues[0].translation = "private draft".into();
        let path = std::env::temp_dir().join(format!(
            "studio-story-cache-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        export_story_cache(&path, &project, &config, 7, "model-revision").unwrap();
        assert!(export_story_cache(&path, &project, &config, 7, "model-revision").is_err());
        let contents = fs::read_to_string(&path).unwrap();
        assert!(!contents.contains("private draft"));
        let mut target = project.clone();
        target.cues[0].translation.clear();
        target.v11 = Default::default();
        import_story_cache(&path, &mut target, &config, 7, "model-revision").unwrap();
        assert!(target.cues[0].translation.is_empty());
        assert!(target.v11.draft.is_empty());
        assert!(target.v11.records.is_empty());
        assert_eq!(target.v11.scanned, 1);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn checkpoint_binding_distinguishes_modes_versions_and_input_changes() {
        let path = std::env::temp_dir().join(format!(
            "studio-story-binding-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::write(&path, b"one").unwrap();
        let name = path.to_str().unwrap();
        let first = story_cache_binding(Some(name), None, Some("v1"), Some(7)).unwrap();
        assert_eq!(
            first,
            story_cache_binding(Some(name), None, Some("v1"), Some(7)).unwrap()
        );
        assert_ne!(
            first,
            story_cache_binding(None, Some(name), Some("v1"), Some(7)).unwrap()
        );
        assert_ne!(
            first,
            story_cache_binding(Some(name), None, Some("v2"), Some(7)).unwrap()
        );
        assert_ne!(
            first,
            story_cache_binding(Some(name), None, Some("v1"), Some(8)).unwrap()
        );
        fs::write(&path, b"two").unwrap();
        assert_ne!(
            first,
            story_cache_binding(Some(name), None, Some("v1"), Some(7)).unwrap()
        );
        assert!(story_cache_binding(Some(name), Some(name), Some("v1"), Some(7)).is_err());
        assert_ne!(first, story_cache_binding(None, None, None, None).unwrap());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn checkpoint_story_comparison_checks_evidence() {
        let (mut project, _config, cache) = fixture();
        project.v11.identity = cache.identity;
        project.v11.scanned = cache.scanned;
        let other = project.clone();
        assert!(same_story(&project, &other).unwrap());
        project.v11.rejected_evidence += 1;
        assert!(!same_story(&project, &other).unwrap());
    }

    #[test]
    fn rejects_corruption_and_extra_fields() {
        let (project, config, mut cache) = fixture();
        cache.rejected_evidence = 1;
        assert!(validate_story_cache(&cache, &project, &config, 7, "model-revision").is_err());
        let mut value = serde_json::to_value(&cache).unwrap();
        value["draft"] = json!([]);
        assert!(serde_json::from_value::<StoryCache>(value).is_err());
    }
}
