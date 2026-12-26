use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    sync::{atomic::AtomicBool, Arc, Mutex},
};
use subtitle_crew::{
    engine::{self, TranslationConfig, TranslationEvent},
    model::{Mode, Project},
    qa::Term,
    smart, srt,
};

fn record_build(
    dir: &Path,
    phase: &str,
    live: bool,
    new_run: bool,
    settings: serde_json::Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let path = dir.join("build-provenance.json");
    let executable = subtitle_crew::final_review::fingerprint(&fs::read(env::current_exe()?)?);
    let mut record = if path.exists() {
        serde_json::from_slice::<serde_json::Value>(&fs::read(&path)?)?
    } else if new_run || !live {
        serde_json::json!({"version":1,"live_build":null,"events":[]})
    } else {
        return Err("舊資料沒有版本證據，只能離線驗證".into());
    };
    if record["version"] != 1 || !record["events"].is_array() {
        return Err("版本證據格式錯誤".into());
    }
    if live {
        if new_run && record["live_build"].is_null() {
            record["live_build"] = executable.clone().into();
        }
        if record["live_build"] != executable {
            return Err("執行檔不同或缺少原始版本證據，只能離線驗證".into());
        }
    }
    let prompt_sources = [
        include_bytes!("../src/engine.rs").as_slice(),
        include_bytes!("../src/smart.rs").as_slice(),
        include_bytes!("../src/hybrid.rs").as_slice(),
        include_bytes!("../src/v11.rs").as_slice(),
        include_bytes!("../src/qa.rs").as_slice(),
        include_bytes!("../src/film.rs").as_slice(),
        include_bytes!("../src/glossary.rs").as_slice(),
        include_bytes!("../src/qa/ai.rs").as_slice(),
        include_bytes!("../src/qa/v5.rs").as_slice(),
        include_bytes!("../src/qa/v6.rs").as_slice(),
        include_bytes!("../src/qa/v6/constrained.rs").as_slice(),
        include_bytes!("../src/qa/v10.rs").as_slice(),
        include_bytes!("../src/v11/ballots.rs").as_slice(),
        include_bytes!("../src/v11/semantic.rs").as_slice(),
    ]
    .concat();
    let identity: serde_json::Value = fs::read(dir.join("identity.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let settings = if settings.is_null() {
        serde_json::json!({"model":identity["model"],"application_temperature":identity["temperature"],"application_batch_chars":identity["batch"],"application_max_tokens":identity["tokens"],"hybrid":identity["hybrid_draft"],"external_batch_and_tokens":"unknown"})
    } else {
        settings
    };
    let external = (settings["hybrid"] == true)
        .then(subtitle_crew::hybrid::command_path)
        .flatten()
        .and_then(|p| fs::canonicalize(p).ok())
        .and_then(|p| p.parent().map(|p| p.join("instructions/instructions.txt")))
        .and_then(|p| fs::read(p).ok())
        .map(|bytes| subtitle_crew::final_review::fingerprint(&bytes));
    let event = serde_json::json!({
        "phase":phase,"kind":if live {"live"} else {"offline"},
        "executable_sha256":executable,"package_version":env!("CARGO_PKG_VERSION"),
        "prompt_sources_sha256":subtitle_crew::final_review::fingerprint(&prompt_sources),
        "external_instructions_sha256":external,"settings":settings,"status":"started"
    });
    if live {
        for previous in record["events"].as_array().unwrap() {
            if previous["kind"] == "live"
                && (previous["prompt_sources_sha256"] != event["prompt_sources_sha256"]
                    || previous["external_instructions_sha256"]
                        != event["external_instructions_sha256"]
                    || previous["settings"] != event["settings"])
            {
                return Err("提示詞來源已變，只能離線驗證".into());
            }
        }
    }
    record["events"].as_array_mut().unwrap().push(event);
    let tmp = dir.join(".build-provenance.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&record)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn verify_hybrid(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("identity.json"))?)?;
    if identity["hybrid_draft"] != true {
        return Err("不是混合初翻資料".into());
    }
    if identity.get("hybrid_instructions_hash").is_some()
        || identity.get("hybrid_extra_terms_hash").is_some()
    {
        return Err("補充指示或詞表的原始資料未保存在 identity，無法離線驗證".into());
    }
    let command = subtitle_crew::hybrid::command_path().ok_or("找不到混合翻譯程式")?;
    if !command.is_absolute()
        || identity["hybrid_command_hash"]
            != serde_json::json!(Sha256::digest(fs::read(command)?).to_vec())
    {
        return Err("混合翻譯程式雜湊不符".into());
    }
    let baseline: Vec<subtitle_crew::model::Cue> =
        serde_json::from_value(identity["cues"].clone())?;
    let terms: Vec<Term> = serde_json::from_value(identity["terms"].clone())?;
    let project = engine::load(&dir.join("project.json"))?;
    if !project.settings.advanced.hybrid_draft
        || identity["model"] != project.settings.model
        || baseline.len() != project.cues.len()
    {
        return Err("設定或字幕數量不符".into());
    }
    let mut invalid = Vec::new();
    for (original, cue) in baseline.iter().zip(&project.cues) {
        if original.id != cue.id
            || original.start_ms != cue.start_ms
            || original.end_ms != cue.end_ms
            || original.original != cue.original
        {
            return Err("字幕編號、時間或原文與母本不符".into());
        }
        if engine::validate_hybrid_draft(cue, &cue.translation, &terms).is_err() {
            invalid.push(cue.id);
        }
    }
    if !invalid.is_empty() {
        return Err(format!("混合初翻驗證失敗：{invalid:?}").into());
    }
    println!("混合初翻離線驗證通過：{} 句", baseline.len());
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    let directory = match args.get(1).map(String::as_str) {
        Some("verify-hybrid" | "replay") => args.get(2),
        Some("retry" | "retry-init" | "retry-upgrade" | "retry-replay") => None,
        _ => args.get(4),
    };
    let path = directory.map(|dir| Path::new(dir).join("build-provenance.json"));
    let count = |path: &Path| -> usize {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value["events"].as_array().map(Vec::len))
            .unwrap_or(0)
    };
    let before = path.as_deref().map(count).unwrap_or(0);
    let result = run();
    if let Some(path) = path.filter(|path| count(path) == before + 1) {
        let update = || -> Result<(), Box<dyn std::error::Error>> {
            let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
            record["events"][before]["status"] = if result.is_ok() {
                "completed"
            } else {
                "failed"
            }
            .into();
            let tmp = path.with_file_name(".build-provenance.tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(&record)?)?;
            fs::rename(tmp, path)?;
            Ok(())
        };
        if let Err(error) = update() {
            eprintln!("無法更新版本證據狀態：{error}");
            if result.is_ok() {
                return Err(error);
            }
        }
    }
    result
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    if args.get(1).is_some_and(|x| x == "verify-hybrid") {
        if args.len() != 3 {
            return Err("smart_film verify-hybrid OUTPUT_DIR".into());
        }
        record_build(
            Path::new(&args[2]),
            "verify-hybrid",
            false,
            false,
            serde_json::Value::Null,
        )?;
        return verify_hybrid(Path::new(&args[2]));
    }
    if args.get(1).is_some_and(|x| x == "retry-upgrade") {
        return retry_upgrade(&args);
    }
    if args.get(1).is_some_and(|x| x == "retry-replay") {
        return retry_replay(&args);
    }
    if args.get(1).is_some_and(|x| x == "retry") {
        return retry_failed(&args);
    }
    if args.get(1).is_some_and(|x| x == "retry-init") {
        return retry_init(&args);
    }
    if args.get(1).is_some_and(|x| x == "replay") {
        if args.len() == 4 {
            record_build(
                Path::new(&args[2]),
                "replay",
                false,
                false,
                serde_json::Value::Null,
            )?;
        }
        return replay(&args);
    }
    if !(5..=8).contains(&args.len()) {
        return Err("smart_film INPUT.srt SCAN.json GLOSSARY.json OUTPUT_DIR [translate|review] [補充指示] [補充詞表.json]".into());
    }
    let phase = args.get(5).map(String::as_str).unwrap_or("translate");
    if !matches!(phase, "translate" | "review") {
        return Err("階段須為 translate 或 review".into());
    }
    let instructions = args.get(6).cloned().unwrap_or_default();
    let cues = srt::parse(&fs::read_to_string(&args[1])?)?;
    let scan = engine::load(Path::new(&args[2]))?;
    let terms: Vec<Term> = serde_json::from_slice(&fs::read(&args[3])?)?;
    subtitle_crew::glossary::validate(&terms)?;
    if !scan.glossary.complete
        || scan.glossary.scanned != cues.len()
        || scan.cues.len() != cues.len()
        || scan.cues.iter().zip(&cues).any(|(a, b)| {
            a.id != b.id
                || a.original != b.original
                || a.start_ms != b.start_ms
                || a.end_ms != b.end_ms
        })
    {
        return Err("掃描未完成或來源字幕不符".into());
    }
    let endpoint = env::var("SUBTRANS_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8080/v1/chat/completions".into());
    let url = reqwest::Url::parse(&endpoint)?;
    if !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        return Err("僅允許本機端點".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err("本機端點不可包含憑證或查詢字串".into());
    }
    let model = subtitle_crew::film::configured_model(&endpoint)?;
    if scan.settings.model != model {
        return Err("掃描模型不符".into());
    }
    let dir = Path::new(&args[4]);
    let hybrid_draft = env::var("SUBTRANS_HYBRID").as_deref() == Ok("1");
    let mut identity = serde_json::json!({"cues":cues,"scan":scan.glossary,"terms":terms,"endpoint_hash":Sha256::digest(endpoint.as_bytes()).to_vec(),"model":model,"temperature":0.2,"batch":1100,"tokens":4096,"instructions":""});
    if hybrid_draft {
        let command = subtitle_crew::hybrid::command_path().ok_or("找不到混合翻譯程式")?;
        let command = command.as_path();
        if !command.is_absolute() || !command.is_file() {
            return Err("SUBTRANS_CMD 須為絕對檔案路徑".into());
        }
        if !instructions.is_empty() {
            identity["hybrid_instructions_hash"] =
                serde_json::json!(Sha256::digest(instructions.as_bytes()).to_vec());
        }
        if let Some(extra) = args.get(7) {
            let data = fs::read(extra)?;
            let additions: Vec<Term> = serde_json::from_slice(&data)?;
            subtitle_crew::glossary::validate(&additions)?;
            if !additions.is_empty() {
                identity["hybrid_extra_terms_hash"] =
                    serde_json::json!(Sha256::digest(&data).to_vec());
            }
        }
        identity["hybrid_draft"] = true.into();
        identity["hybrid_command_hash"] =
            serde_json::json!(Sha256::digest(fs::read(command)?).to_vec());
    }
    let new_run = !dir.exists();
    if !new_run {
        if serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join("identity.json"))?)?
            != identity
        {
            return Err("續跑資料不符".into());
        }
        if fs::metadata(dir)?.permissions().mode() & 0o077 != 0 {
            return Err("輸出目錄必須只供本人存取".into());
        }
    } else {
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        fs::write(
            dir.join("identity.json"),
            serde_json::to_vec_pretty(&identity)?,
        )?;
    }
    record_build(
        dir,
        phase,
        true,
        new_run,
        serde_json::json!({"model":model,"application_temperature":0.2,"application_batch_chars":1100,"application_max_tokens":4096,"hybrid":hybrid_draft,"external_batch_and_tokens":"unknown","supplementary_instructions_sha256":subtitle_crew::final_review::fingerprint(instructions.as_bytes())}),
    )?;
    let path = dir.join("project.json");
    let mut project = if path.exists() {
        engine::load(&path)?
    } else {
        Project {
            cues: cues.clone(),
            glossary: scan.glossary,
            ..Default::default()
        }
    };
    ensure_baseline(&mut project, &cues, phase == "review")?;
    let mut advanced = subtitle_crew::model::AdvancedSettings::default();
    advanced.select_review(11);
    advanced.hybrid_draft = hybrid_draft;
    advanced.enable_memory = true;
    advanced.mode = Mode::Full;
    advanced.translation_mode = Some(Mode::Standard);
    advanced.max_batch_chars = 1100;
    advanced.max_output_tokens = 4096;
    advanced.tuning.temperature = Some(0.2);
    advanced.terms = terms.clone();
    project.settings.model = model.clone();
    project.settings.advanced = advanced.clone();
    let mut effective_terms = terms.clone();
    if let Some(extra) = args.get(7) {
        let additions: Vec<Term> = serde_json::from_slice(&fs::read(extra)?)?;
        subtitle_crew::glossary::validate(&additions)?;
        for term in additions {
            effective_terms.retain(|t| !t.source.eq_ignore_ascii_case(&term.source));
            effective_terms.push(term);
        }
    }
    let mut config = TranslationConfig {
        endpoint: endpoint.clone(),
        model: model.clone(),
        key: String::new(),
        terms: effective_terms,
        characters: vec![],
        summary: String::new(),
        instructions,
        max_batch_chars: 1100,
        max_output_tokens: 4096,
        review_endpoint: endpoint,
        review_model: model,
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits: advanced,
    };
    if phase == "review" {
        project.settings.advanced.terms = config.terms.clone();
    }
    if phase == "translate" && dir.join("smart.json").exists() {
        return Err("審校已開始，禁止更動初譯".into());
    }
    let shared = Arc::new(Mutex::new(project));
    env::set_var("SUBTRANS_SMART_TRACE", dir.join("smart-requests.jsonl"));
    if phase == "translate" {
        if dir.join("smart.json").exists() {
            return Err("審校已開始，禁止更動初譯".into());
        }
        engine::save(&path, &*shared.lock().map_err(|_| "專案鎖定失敗")?)?;
        let job = engine::start_translation_only(Arc::clone(&shared), config, Mode::Standard);
        let mut finished = false;
        for event in job.events {
            let save = matches!(
                event,
                TranslationEvent::Applied(_)
                    | TranslationEvent::V11Draft(_)
                    | TranslationEvent::Failed(_, _)
                    | TranslationEvent::Finished
            );
            match event {
                TranslationEvent::TranslationProgress {
                    translated, total, ..
                } => eprintln!("初譯 {translated}/{total}"),
                TranslationEvent::Flow {
                    label: "混合初翻",
                    done,
                    total,
                    ..
                } => eprintln!("混合初翻處理 {done}/{total}"),
                TranslationEvent::Failed(ids, error) => eprintln!("初譯失敗 {ids:?}: {error}"),
                TranslationEvent::Finished => finished = true,
                _ => {}
            }
            if save {
                let project = shared.lock().map_err(|_| "專案鎖定失敗")?;
                engine::save(&path, &project)?;
            }
        }
        if !finished
            || shared
                .lock()
                .map_err(|_| "專案鎖定失敗")?
                .cues
                .iter()
                .any(|c| c.translation.trim().is_empty())
        {
            return Err("初譯尚未完成，可用相同命令續跑".into());
        }
        eprintln!("初譯完成，可開始智慧審校");
        return Ok(());
    }
    let cues = shared.lock().map_err(|_| "專案鎖定失敗")?.cues.clone();
    if cues.iter().any(|c| c.translation.trim().is_empty()) {
        return Err("初譯尚未完成，禁止開始智慧審校".into());
    }
    config.terms = subtitle_crew::qa::terms::retained_terms(&cues, &config.terms);
    let review_identity = serde_json::json!({"instructions":config.instructions,"terms":config.terms,"limits":config.limits,"executable_hash":Sha256::digest(fs::read(env::current_exe()?)?).to_vec()});
    let review_identity_path = dir.join("review-identity.json");
    if review_identity_path.exists() {
        if serde_json::from_slice::<serde_json::Value>(&fs::read(&review_identity_path)?)?
            != review_identity
        {
            return Err("續審指示、詞表、設定或程式版本不符".into());
        }
    } else {
        fs::write(
            &review_identity_path,
            serde_json::to_vec_pretty(&review_identity)?,
        )?;
    }
    engine::save(&path, &*shared.lock().map_err(|_| "專案鎖定失敗")?)?;
    let eligible: HashSet<_> = cues.iter().filter(|c| !c.locked).map(|c| c.id).collect();
    let smart_path = dir.join("smart.json");
    let mut attempts = Vec::<serde_json::Value>::new();
    let mut outcome = if smart_path.exists() {
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(&smart_path)?)?;
        if saved["cues"] != serde_json::to_value(&cues)? {
            return Err("審校快照與專案不符".into());
        }
        attempts = serde_json::from_value(saved["attempts"].clone())?;
        let old: smart::Outcome = serde_json::from_value(saved["outcome"].clone())?;
        if old.routes.keys().any(|id| !eligible.contains(id))
            || old.counts.total != eligible.len()
            || old.counts.completed != old.routes.len()
            || old.counts.failed != eligible.len() - old.routes.len()
        {
            return Err("審校統計不符".into());
        }
        old
    } else {
        smart::Outcome::default()
    };
    if !smart_path.exists() {
        let marker = dir.join("smart-started");
        if marker.exists() {
            return Err("前次批次審校中斷，請保留紀錄，勿重跑整片".into());
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(marker)?;
        let (targets, duplicates) = subtitle_crew::smart_cache::targets(&cues, &config);
        let mut meter = engine::Meter::default();
        outcome = smart::review_selected_meter(
            &cues,
            &targets,
            &config,
            &AtomicBool::new(false),
            config.limits.smart_concurrency,
            |progress| {
                eprintln!(
                    "批次審校 {}/{}，失敗 {}",
                    progress.completed, progress.total, progress.failed
                );
            },
            &mut meter,
        )?;
        subtitle_crew::smart_cache::expand(&mut outcome, &cues, &config, &duplicates);
        if outcome.counts.total != eligible.len()
            || outcome.counts.completed != outcome.routes.len()
            || outcome.counts.failed != eligible.len() - outcome.routes.len()
        {
            return Err("批次審校統計不符".into());
        }
        attempts.push(serde_json::json!({"stage":"batch","counts":outcome.counts}));
        let data = serde_json::to_vec_pretty(
            &serde_json::json!({"cues":cues,"outcome":outcome,"attempts":attempts}),
        )?;
        let temp = dir.join("smart.json.tmp");
        fs::write(&temp, data)?;
        fs::rename(temp, &smart_path)?;
    }
    let pending: Vec<_> = cues
        .iter()
        .filter(|c| eligible.contains(&c.id) && !outcome.routes.contains_key(&c.id))
        .map(|c| c.id)
        .collect();
    for id in pending {
        let result = smart::review_selected(
            &cues,
            &HashSet::from([id]),
            &config,
            &AtomicBool::new(false),
            1,
            |_| {},
        );
        match result {
            Ok(result) => {
                if result.counts.total != 1
                    || result.counts.completed != result.routes.len()
                    || result.counts.completed + result.counts.failed != 1
                    || result.routes.keys().any(|x| *x != id)
                    || result.proposals.iter().any(|p| p.id != id)
                {
                    return Err("單句審校結果不符".into());
                }
                attempts.push(serde_json::json!({"id":id,"counts":result.counts}));
                outcome.counts.editing_total += result.counts.editing_total;
                outcome.counts.editing_done += result.counts.editing_done;
                outcome.counts.voting_total += result.counts.voting_total;
                outcome.counts.voting_done += result.counts.voting_done;
                outcome.routes.extend(result.routes);
                outcome.prechecks.extend(result.prechecks);
                outcome.proposals.extend(result.proposals);
            }
            Err(error) => attempts.push(serde_json::json!({"id":id,"error":error})),
        }
        outcome.counts.total = eligible.len();
        outcome.counts.completed = outcome.routes.len();
        outcome.counts.failed = eligible.len() - outcome.routes.len();
        outcome.counts.proposed = outcome.proposals.len();
        outcome.counts.low = outcome.routes.values().filter(|r| *r == "low").count();
        outcome.counts.medium = outcome.routes.values().filter(|r| *r == "medium").count();
        outcome.counts.high = outcome.routes.values().filter(|r| *r == "high").count();
        outcome.counts.low_done = outcome.counts.low;
        outcome.counts.medium_done = outcome.counts.medium;
        outcome.counts.high_done = outcome.counts.high;
        let data = serde_json::to_vec_pretty(
            &serde_json::json!({"cues":cues,"outcome":outcome,"attempts":attempts}),
        )?;
        let temp = dir.join("smart.json.tmp");
        fs::write(&temp, data)?;
        fs::rename(temp, &smart_path)?;
        eprintln!(
            "智慧審校 {}/{}，失敗或待跑 {}",
            outcome.counts.completed, outcome.counts.total, outcome.counts.failed
        );
    }
    if outcome.counts.failed != 0 {
        return Err("智慧審校未完成，可用相同命令逐條續跑".into());
    }
    if outcome.counts.completed == outcome.counts.total && outcome.routes.len() == cues.len() {
        let mut project = shared.lock().map_err(|_| "專案鎖定失敗")?;
        project.smart_audit_snapshot = Some(subtitle_crew::blind_audit::Snapshot {
            settings_digest: subtitle_crew::final_review::fingerprint(&serde_json::to_vec(
                &project.settings,
            )?),
            cues: cues.clone(),
            outcome: outcome.clone(),
        });
        engine::save(&path, &project)?;
    }
    eprintln!("初譯與智慧審校完成，建議未自動套用");
    Ok(())
}

fn ensure_baseline(
    project: &mut Project,
    cues: &[subtitle_crew::model::Cue],
    review: bool,
) -> Result<(), String> {
    if project.cues.len() != cues.len()
        || project.cues.iter().zip(cues).any(|(a, b)| {
            a.id != b.id
                || a.original != b.original
                || a.start_ms != b.start_ms
                || a.end_ms != b.end_ms
        })
    {
        return Err("專案與來源字幕不符".into());
    }
    if review && project.original_baseline.is_none() {
        project.original_baseline = Some(cues.to_vec());
    }
    Ok(())
}

fn replay_source(source: &Path) -> Result<(), Box<dyn std::error::Error>> {
    replay(&[
        "smart_film".into(),
        "replay".into(),
        source.to_str().ok_or("無效路徑")?.into(),
        source
            .join("smart-requests.jsonl")
            .to_str()
            .ok_or("無效路徑")?
            .into(),
    ])
}

fn retry_replay(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let hash = subtitle_crew::final_review::fingerprint(&fs::read(env::current_exe()?)?);
    retry_replay_version(args, &hash, false)
}

fn retry_replay_version(
    args: &[String],
    expected_hash: &str,
    verify_only: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 3 {
        return Err("smart_film retry-replay NEW_DIR".into());
    }
    let dir = Path::new(&args[2]);
    let old = dir.join("original");
    let old_id: serde_json::Value =
        serde_json::from_slice(&fs::read(old.join("review-identity.json"))?)?;
    replay_source(&old)?;
    if fs::read_to_string(dir.join("retry-version.txt"))? != expected_hash {
        return Err("補審程式版本不符".into());
    }
    let mut project = engine::load(&old.join("project.json"))?;
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(old.join("smart.json"))?)?;
    if saved["cues"] != serde_json::to_value(&project.cues)? {
        return Err("來源快照不符".into());
    }
    let limits = project.settings.advanced.clone();
    let config = TranslationConfig {
        endpoint: "http://127.0.0.1:1".into(),
        model: project.settings.model.clone(),
        key: String::new(),
        terms: serde_json::from_value(old_id["terms"].clone())?,
        characters: vec![],
        summary: String::new(),
        instructions: old_id["instructions"].as_str().ok_or("缺少指示")?.into(),
        max_batch_chars: limits.max_batch_chars,
        max_output_tokens: limits.max_output_tokens,
        review_endpoint: String::new(),
        review_model: String::new(),
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits,
    };
    let raw = fs::read_to_string(dir.join("retry-requests.jsonl"))?;
    if !raw.is_empty() && !raw.ends_with('\n') {
        return Err("補審回覆不完整".into());
    }
    let records: Vec<serde_json::Value> = raw
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let mut pos = 0;
    let mut poisoned = false;
    let mut ask = |prompt: &str, deep: bool| -> Result<String, String> {
        if poisoned {
            return Err("重播已鎖定".into());
        }
        let record = records.get(pos);
        pos += 1;
        let Some(record) = record else {
            poisoned = true;
            return Err("紀錄不足".into());
        };
        if record["prompt"].as_str() != Some(prompt) || record["deep"].as_bool() != Some(deep) {
            poisoned = true;
            return Err("提示或深度不符".into());
        }
        match (record["response"].as_str(), record["error"].as_str()) {
            (Some(v), None) => Ok(v.into()),
            (None, Some(v)) => Err(v.into()),
            _ => {
                poisoned = true;
                Err("紀錄格式不符".into())
            }
        }
    };
    let mut outcome: smart::Outcome = serde_json::from_value(saved["outcome"].clone())?;
    let eligible: HashSet<_> = project
        .cues
        .iter()
        .filter(|c| !c.locked && !c.translation.trim().is_empty())
        .map(|c| c.id)
        .collect();
    let mut retries = Vec::new();
    for round in 1..=2 {
        for cue in &project.cues {
            if !eligible.contains(&cue.id) || outcome.routes.contains_key(&cue.id) {
                continue;
            }
            let file = dir.join(format!("retry-{}-{round}.json", cue.id));
            if !file.exists() {
                continue;
            }
            let value: serde_json::Value = serde_json::from_slice(&fs::read(file)?)?;
            if value["id"].as_u64() != Some(cue.id as u64) {
                return Err("補審編號不符".into());
            }
            let result = if round == 1 {
                smart::review_failed_one_offline(
                    &project.cues,
                    cue.id,
                    &config,
                    &AtomicBool::new(false),
                    |_| {},
                    &mut ask,
                )
            } else {
                smart::review_failed_one_final_offline(
                    &project.cues,
                    cue.id,
                    &config,
                    &AtomicBool::new(false),
                    |_| {},
                    &mut ask,
                )
            };
            match result {
                Ok(result) => {
                    if value["outcome"] != serde_json::to_value(&result)? {
                        return Err("補審結果不符".into());
                    }
                    outcome.counts.editing_total += result.counts.editing_total;
                    outcome.counts.editing_done += result.counts.editing_done;
                    outcome.counts.voting_total += result.counts.voting_total;
                    outcome.counts.voting_done += result.counts.voting_done;
                    outcome.routes.extend(result.routes);
                    outcome.prechecks.extend(result.prechecks);
                    outcome.proposals.extend(result.proposals);
                }
                Err(error) => {
                    if value["error"].as_str() != Some(&error) {
                        return Err("補審錯誤不符".into());
                    }
                }
            }
            retries.push(value);
        }
    }
    drop(ask);
    if poisoned || pos != records.len() {
        return Err("補審回覆不符或未全部使用".into());
    }
    outcome.counts.total = eligible.len();
    outcome.counts.completed = outcome.routes.len();
    outcome.counts.failed = eligible.len() - outcome.routes.len();
    outcome.counts.proposed = outcome.proposals.len();
    outcome.counts.low = outcome.routes.values().filter(|r| *r == "low").count();
    outcome.counts.medium = outcome.routes.values().filter(|r| *r == "medium").count();
    outcome.counts.high = outcome.routes.values().filter(|r| *r == "high").count();
    outcome.counts.low_done = outcome.counts.low;
    outcome.counts.medium_done = outcome.counts.medium;
    outcome.counts.high_done = outcome.counts.high;
    if outcome.counts.failed != 0 {
        return Err("補審仍未全部完成".into());
    }
    if verify_only {
        return Ok(());
    }
    project.smart_audit_snapshot = Some(subtitle_crew::blind_audit::Snapshot {
        settings_digest: subtitle_crew::final_review::fingerprint(&serde_json::to_vec(
            &project.settings,
        )?),
        cues: project.cues.clone(),
        outcome: outcome.clone(),
    });
    let smart_path = dir.join("smart.json");
    let project_path = dir.join("project.json");
    let smart_value = serde_json::json!({"cues":project.cues,"outcome":outcome,"source_attempts":saved["attempts"],"retry_attempts":retries});
    if smart_path.exists() {
        if serde_json::from_slice::<serde_json::Value>(&fs::read(&smart_path)?)? != smart_value {
            return Err("已有審校結果不符".into());
        }
    } else {
        fs::write(&smart_path, serde_json::to_vec_pretty(&smart_value)?)?;
    }
    if project_path.exists() {
        if serde_json::to_value(engine::load(&project_path)?)? != serde_json::to_value(&project)? {
            return Err("已有專案不符".into());
        }
    } else {
        engine::save(&project_path, &project)?;
    }
    eprintln!("新補審離線核對及合併完成");
    Ok(())
}

fn retry_upgrade(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 5 {
        return Err("smart_film retry-upgrade WORK FIRST_RETRY_EXECUTABLE NEW_DIR".into());
    }
    let work = Path::new(&args[2]);
    let old_hash = subtitle_crew::final_review::fingerprint(&fs::read(&args[3])?);
    if fs::read_to_string(work.join("retry-version.txt"))? != old_hash {
        return Err("首輪執行檔雜湊不符".into());
    }
    let original = work.join("original");
    let names = [
        "project.json",
        "smart.json",
        "review-identity.json",
        "identity.json",
        "smart-requests.jsonl",
    ];
    let original_data: Vec<_> = names
        .iter()
        .map(|n| fs::read(original.join(n)))
        .collect::<Result<_, _>>()?;
    let project = engine::load(&original.join("project.json"))?;
    let source: serde_json::Value = serde_json::from_slice(&original_data[1])?;
    let outcome: smart::Outcome = serde_json::from_value(source["outcome"].clone())?;
    let mut files = Vec::new();
    for cue in &project.cues {
        if cue.locked || cue.translation.trim().is_empty() || outcome.routes.contains_key(&cue.id) {
            continue;
        }
        if work.join(format!("retry-{}-2.json", cue.id)).exists()
            || work.join(format!("retry-{}-2.started", cue.id)).exists()
        {
            return Err("已有第二輪紀錄，禁止升版".into());
        }
        let name = format!("retry-{}-1.json", cue.id);
        files.push((name.clone(), fs::read(work.join(name))?));
    }
    let trace = fs::read(work.join("retry-requests.jsonl"))?;
    let replay_args = vec!["smart_film".into(), "retry-replay".into(), args[2].clone()];
    match retry_replay_version(&replay_args, &old_hash, true) {
        Err(error) if error.to_string() == "補審仍未全部完成" => {}
        Ok(()) => return Err("首輪已全部完成，無須升版".into()),
        Err(error) => return Err(error),
    }
    for (name, data) in names.iter().zip(&original_data) {
        if fs::read(original.join(name))? != *data {
            return Err("來源已改變".into());
        }
    }
    for (name, data) in &files {
        if fs::read(work.join(name))? != *data {
            return Err("首輪結果已改變".into());
        }
    }
    if fs::read(work.join("retry-requests.jsonl"))? != trace
        || fs::read_to_string(work.join("retry-version.txt"))? != old_hash
    {
        return Err("首輪紀錄已改變".into());
    }
    let out = Path::new(&args[4]);
    fs::DirBuilder::new().mode(0o700).create(out)?;
    let dest = out.join("original");
    fs::DirBuilder::new().mode(0o700).create(&dest)?;
    for (name, data) in names.iter().zip(&original_data) {
        fs::write(dest.join(name), data)?;
    }
    for (name, data) in files {
        fs::write(out.join(name), data)?;
    }
    fs::write(out.join("retry-requests.jsonl"), trace)?;
    fs::write(out.join("first-retry-version.txt"), old_hash)?;
    fs::write(
        out.join("retry-version.txt"),
        subtitle_crew::final_review::fingerprint(&fs::read(env::current_exe()?)?),
    )?;
    eprintln!("已核對首輪並建立新續跑目錄");
    Ok(())
}

fn retry_failed(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 3 {
        return Err("smart_film retry NEW_DIR".into());
    }
    let dir = Path::new(&args[2]);
    let source_dir = dir.join("original");
    replay_source(&source_dir)?;
    let project = engine::load(&source_dir.join("project.json"))?;
    let source: serde_json::Value =
        serde_json::from_slice(&fs::read(source_dir.join("smart.json"))?)?;
    if source["cues"] != serde_json::to_value(&project.cues)? {
        return Err("來源快照不符".into());
    }
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(source_dir.join("review-identity.json"))?)?;
    let original_identity: serde_json::Value =
        serde_json::from_slice(&fs::read(source_dir.join("identity.json"))?)?;
    let endpoint = env::var("SUBTRANS_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:8080/v1/chat/completions".into());
    let url = reqwest::Url::parse(&endpoint)?;
    if !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || original_identity["endpoint_hash"]
            != serde_json::json!(Sha256::digest(endpoint.as_bytes()).to_vec())
    {
        return Err("本機端點與來源不符".into());
    }
    if subtitle_crew::film::configured_model(&endpoint)? != project.settings.model {
        return Err("模型不符".into());
    }
    let limits = project.settings.advanced.clone();
    let config = TranslationConfig {
        endpoint: endpoint.clone(),
        model: project.settings.model.clone(),
        key: String::new(),
        terms: serde_json::from_value(identity["terms"].clone())?,
        characters: vec![],
        summary: String::new(),
        instructions: identity["instructions"].as_str().ok_or("缺少指示")?.into(),
        max_batch_chars: limits.max_batch_chars,
        max_output_tokens: limits.max_output_tokens,
        review_endpoint: endpoint,
        review_model: project.settings.model.clone(),
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits,
    };
    let current_hash = subtitle_crew::final_review::fingerprint(&fs::read(env::current_exe()?)?);
    let lock = dir.join("retry-version.txt");
    if lock.exists() {
        if fs::read_to_string(&lock)? != current_hash {
            return Err("補審程式版本不符".into());
        }
    } else {
        fs::write(lock, &current_hash)?;
    }
    let original: smart::Outcome = serde_json::from_value(source["outcome"].clone())?;
    let eligible: HashSet<_> = project
        .cues
        .iter()
        .filter(|c| !c.locked && !c.translation.trim().is_empty())
        .map(|c| c.id)
        .collect();
    if original.counts.total != eligible.len()
        || original.counts.completed != original.routes.len()
        || original.counts.failed != eligible.len() - original.routes.len()
        || original.routes.keys().any(|id| !eligible.contains(id))
    {
        return Err("原始統計不符".into());
    }
    env::set_var("SUBTRANS_SMART_TRACE", dir.join("retry-requests.jsonl"));
    let missing: Vec<_> = project
        .cues
        .iter()
        .filter(|c| eligible.contains(&c.id) && !original.routes.contains_key(&c.id))
        .collect();
    let round = if missing
        .iter()
        .all(|c| dir.join(format!("retry-{}-1.json", c.id)).exists())
    {
        2
    } else {
        1
    };
    if round == 2 {
        let replay_args = vec!["smart_film".into(), "retry-replay".into(), args[2].clone()];
        match retry_replay(&replay_args) {
            Ok(()) => return Ok(()),
            Err(error) if error.to_string() == "補審仍未全部完成" => {}
            Err(error) => return Err(error),
        }
    }
    for cue in &project.cues {
        if !eligible.contains(&cue.id) || original.routes.contains_key(&cue.id) {
            continue;
        }
        if round == 2 {
            let first: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join(format!("retry-{}-1.json", cue.id)))?)?;
            if first["outcome"]["routes"].get(cue.id.to_string()).is_some() {
                continue;
            }
        }
        let result_path = dir.join(format!("retry-{}-{round}.json", cue.id));
        if result_path.exists() {
            continue;
        }
        let marker = dir.join(format!("retry-{}-{round}.started", cue.id));
        if marker.exists() {
            return Err("單句補審中斷，保留紀錄供檢查".into());
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(marker)?;
        let result = if round == 1 {
            smart::review_failed_one(
                &project.cues,
                cue.id,
                &config,
                &AtomicBool::new(false),
                |_| {},
            )
        } else {
            smart::review_failed_one_final(
                &project.cues,
                cue.id,
                &config,
                &AtomicBool::new(false),
                |_| {},
            )
        };
        let value = match result {
            Ok(outcome) => serde_json::json!({"id":cue.id,"outcome":outcome}),
            Err(error) => serde_json::json!({"id":cue.id,"error":error}),
        };
        let tmp = dir.join(format!("retry-{}-{round}.tmp", cue.id));
        fs::write(&tmp, serde_json::to_vec_pretty(&value)?)?;
        fs::rename(tmp, result_path)?;
    }
    eprintln!("補審紀錄已保存；尚須離線核對後合併");
    Ok(())
}

fn retry_init(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 5 {
        return Err("smart_film retry-init SOURCE_DIR ORIGINAL_EXECUTABLE NEW_DIR".into());
    }
    let source = Path::new(&args[2]);
    let names = [
        "project.json",
        "smart.json",
        "review-identity.json",
        "identity.json",
        "smart-requests.jsonl",
    ];
    let contents: Vec<_> = names
        .iter()
        .map(|name| fs::read(source.join(name)))
        .collect::<Result<_, _>>()?;
    let identity: serde_json::Value = serde_json::from_slice(&contents[2])?;
    let executable = fs::read(&args[3])?;
    if identity["executable_hash"] != serde_json::json!(Sha256::digest(&executable).to_vec()) {
        return Err("原始執行檔雜湊不符".into());
    }
    replay_source(source)?;
    for (name, original) in names.iter().zip(&contents) {
        if fs::read(source.join(name))? != *original {
            return Err("來源資料已變動".into());
        }
    }
    let out = Path::new(&args[4]);
    fs::DirBuilder::new().mode(0o700).create(out)?;
    let original_dir = out.join("original");
    fs::DirBuilder::new().mode(0o700).create(&original_dir)?;
    for (name, data) in names.iter().zip(&contents) {
        fs::write(original_dir.join(name), data)?;
    }
    fs::write(
        out.join("source-executable.sha256"),
        format!(
            "{}\n",
            subtitle_crew::final_review::fingerprint(&executable)
        ),
    )?;
    fs::write(out.join("source-replay.txt"), b"offline replay succeeded\n")?;
    eprintln!("已核對舊版重播並保存來源證據");
    Ok(())
}

fn replay(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 4 {
        return Err("smart_film replay OUTPUT_DIR SMART_REQUESTS.jsonl".into());
    }
    let dir = Path::new(&args[2]);
    let project = engine::load(&dir.join("project.json"))?;
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("smart.json"))?)?;
    if saved["cues"] != serde_json::to_value(&project.cues)? {
        return Err("審校快照不符".into());
    }
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("review-identity.json"))?)?;
    let limits = project.settings.advanced.clone();
    let config = TranslationConfig {
        endpoint: "http://127.0.0.1:1".into(),
        model: project.settings.model.clone(),
        key: String::new(),
        terms: serde_json::from_value(identity["terms"].clone())?,
        characters: vec![],
        summary: String::new(),
        instructions: identity["instructions"].as_str().ok_or("缺少指示")?.into(),
        max_batch_chars: limits.max_batch_chars,
        max_output_tokens: limits.max_output_tokens,
        review_endpoint: String::new(),
        review_model: String::new(),
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits,
    };
    let contents = fs::read_to_string(&args[3])?;
    if !contents.is_empty() && !contents.ends_with('\n') {
        return Err("回覆紀錄不完整".into());
    }
    let records: Vec<serde_json::Value> = contents
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let mut index = 0usize;
    let mut poisoned = false;
    let mut ask = |prompt: &str, deep: bool| -> Result<String, String> {
        if poisoned {
            return Err("重播已鎖定".into());
        }
        let record = records.get(index);
        index += 1;
        let Some(record) = record else {
            poisoned = true;
            return Err("回覆紀錄不足".into());
        };
        if record["prompt"].as_str() != Some(prompt) || record["deep"].as_bool() != Some(deep) {
            poisoned = true;
            return Err("提示或深度不符".into());
        }
        match (record["response"].as_str(), record["error"].as_str()) {
            (Some(response), None) => Ok(response.to_owned()),
            (None, Some(error)) => Err(error.to_owned()),
            _ => {
                poisoned = true;
                Err("回覆格式錯誤".into())
            }
        }
    };
    let (targets, duplicates) = subtitle_crew::smart_cache::targets(&project.cues, &config);
    let mut outcome = smart::review_selected_offline(
        &project.cues,
        &targets,
        &config,
        &AtomicBool::new(false),
        |_| {},
        &mut ask,
    )?;
    subtitle_crew::smart_cache::expand(&mut outcome, &project.cues, &config, &duplicates);
    let attempts = saved["attempts"].as_array().ok_or("缺少嘗試紀錄")?;
    if attempts.first().map(|x| &x["counts"]) != Some(&serde_json::to_value(&outcome.counts)?) {
        return Err("批次統計不符".into());
    }
    let eligible: HashSet<_> = project
        .cues
        .iter()
        .filter(|c| !c.locked)
        .map(|c| c.id)
        .collect();
    for attempt in attempts.iter().skip(1) {
        let id = attempt["id"].as_u64().ok_or("缺少補審編號")? as usize;
        if !eligible.contains(&id) || outcome.routes.contains_key(&id) {
            return Err("補審編號不符".into());
        }
        let result = smart::review_selected_offline(
            &project.cues,
            &HashSet::from([id]),
            &config,
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
        );
        match result {
            Ok(result) => {
                if attempt["counts"] != serde_json::to_value(&result.counts)? {
                    return Err("補審統計不符".into());
                }
                outcome.counts.editing_total += result.counts.editing_total;
                outcome.counts.editing_done += result.counts.editing_done;
                outcome.counts.voting_total += result.counts.voting_total;
                outcome.counts.voting_done += result.counts.voting_done;
                outcome.routes.extend(result.routes);
                outcome.prechecks.extend(result.prechecks);
                outcome.proposals.extend(result.proposals);
            }
            Err(error) => {
                if attempt["error"].as_str() != Some(&error) {
                    return Err("補審錯誤不符".into());
                }
            }
        }
        outcome.counts.total = eligible.len();
        outcome.counts.completed = outcome.routes.len();
        outcome.counts.failed = eligible.len() - outcome.routes.len();
        outcome.counts.proposed = outcome.proposals.len();
        outcome.counts.low = outcome.routes.values().filter(|r| *r == "low").count();
        outcome.counts.medium = outcome.routes.values().filter(|r| *r == "medium").count();
        outcome.counts.high = outcome.routes.values().filter(|r| *r == "high").count();
        outcome.counts.low_done = outcome.counts.low;
        outcome.counts.medium_done = outcome.counts.medium;
        outcome.counts.high_done = outcome.counts.high;
    }
    drop(ask);
    if poisoned || index != records.len() {
        return Err("回覆不符或未全部使用".into());
    }
    if serde_json::to_value(outcome)? != saved["outcome"] {
        return Err("路線、提案或統計不符".into());
    }
    eprintln!("離線重播通過，共核對 {index} 筆回覆");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_mixed_build_is_replay_only() {
        use super::*;
        let dir = env::temp_dir().join(format!("mixed-build-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        record_build(&dir, "translate", true, true, serde_json::json!({})).unwrap();
        let path = dir.join("build-provenance.json");
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["live_build"] = "another-build".into();
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(record_build(&dir, "review", true, false, serde_json::json!({})).is_err());
        record_build(&dir, "replay", false, false, serde_json::Value::Null).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(record["events"][1]["kind"], "offline");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn verify_hybrid_rejects_changed_ids_and_untranslated_text() {
        use super::*;
        let dir = env::temp_dir().join(format!("verify-hybrid-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let command = env::current_exe().unwrap();
        env::set_var("SUBTRANS_CMD", &command);
        let cue = subtitle_crew::model::Cue {
            id: 1,
            original: "Hello there".into(),
            ..Default::default()
        };
        let identity = serde_json::json!({"hybrid_draft":true,"hybrid_command_hash":Sha256::digest(fs::read(command).unwrap()).to_vec(),"cues":[cue.clone()],"terms":[],"model":"test"});
        fs::write(
            dir.join("identity.json"),
            serde_json::to_vec(&identity).unwrap(),
        )
        .unwrap();
        let mut project = Project {
            cues: vec![cue],
            ..Default::default()
        };
        project.settings.model = "test".into();
        project.settings.advanced.hybrid_draft = true;
        project.cues[0].translation = "你好".into();
        engine::save(&dir.join("project.json"), &project).unwrap();
        assert!(verify_hybrid(&dir).is_ok());
        project.cues[0].id = 2;
        engine::save(&dir.join("project.json"), &project).unwrap();
        assert!(verify_hybrid(&dir).is_err());
        project.cues[0].id = 1;
        project.cues[0].translation = "Hello there".into();
        engine::save(&dir.join("project.json"), &project).unwrap();
        assert!(verify_hybrid(&dir).is_err());
        env::remove_var("SUBTRANS_CMD");
        fs::remove_dir_all(dir).unwrap();
    }

    use super::*;

    #[test]
    fn offline_replay_checks_prompt_and_complete_log() {
        let dir = std::env::temp_dir().join(format!("smart-replay-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut project = Project::default();
        project.settings.model = "synthetic".into();
        project.settings.advanced.select_review(11);
        project.cues.push(subtitle_crew::model::Cue {
            id: 1,
            original: "Hello.".into(),
            translation: "你好。".into(),
            end_ms: 1000,
            ..Default::default()
        });
        engine::save(&dir.join("project.json"), &project).unwrap();
        fs::write(
            dir.join("review-identity.json"),
            r#"{"terms":[],"instructions":""}"#,
        )
        .unwrap();
        let limits = project.settings.advanced.clone();
        let config = TranslationConfig {
            endpoint: "http://127.0.0.1:1".into(),
            model: "synthetic".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: limits.max_batch_chars,
            max_output_tokens: limits.max_output_tokens,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits,
        };
        let (targets, duplicates) = subtitle_crew::smart_cache::targets(&project.cues, &config);
        let mut records = Vec::new();
        let mut ask = |prompt: &str, deep: bool| {
            let response = r#"[{"id":1,"risk":"low"}]"#;
            records.push(serde_json::json!({"prompt":prompt,"deep":deep,"response":response}));
            Ok(response.to_owned())
        };
        let mut out = smart::review_selected_offline(
            &project.cues,
            &targets,
            &config,
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
        )
        .unwrap();
        subtitle_crew::smart_cache::expand(&mut out, &project.cues, &config, &duplicates);
        let saved = serde_json::json!({"cues":project.cues,"outcome":out,"attempts":[{"stage":"batch","counts":out.counts}]});
        fs::write(dir.join("smart.json"), serde_json::to_vec(&saved).unwrap()).unwrap();
        let log = dir.join("records.jsonl");
        fs::write(&log, format!("{}\n", records[0])).unwrap();
        let args = vec![
            "smart_film".into(),
            "replay".into(),
            dir.to_str().unwrap().into(),
            log.to_str().unwrap().into(),
        ];
        assert!(replay(&args).is_ok());
        fs::write(&log, format!("{}\n{}\n", records[0], records[0])).unwrap();
        assert!(replay(&args).is_err());
        let prompt = records[0]["prompt"].clone();
        records[0]["prompt"] = serde_json::json!("不同提示");
        fs::write(&log, format!("{}\n", records[0])).unwrap();
        assert!(replay(&args).is_err());
        records[0]["prompt"] = prompt;
        records[0]["deep"] = serde_json::json!(true);
        fs::write(&log, format!("{}\n", records[0])).unwrap();
        assert!(replay(&args).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn synthetic_retry_replay_preserves_success_and_is_repeatable() {
        let dir = std::env::temp_dir().join(format!("smart-e2e-{}", std::process::id()));
        fs::create_dir_all(dir.join("original")).unwrap();
        let old = dir.join("original");
        let mut project = Project::default();
        project.settings.model = "synthetic".into();
        project.settings.advanced.select_review(11);
        project.cues = vec![
            subtitle_crew::model::Cue {
                id: 1,
                original: "Hello.".into(),
                translation: "你好。".into(),
                end_ms: 1000,
                ..Default::default()
            },
            subtitle_crew::model::Cue {
                id: 2,
                original: "Thanks.".into(),
                translation: "謝謝。".into(),
                start_ms: 1100,
                end_ms: 2000,
                ..Default::default()
            },
        ];
        engine::save(&old.join("project.json"), &project).unwrap();
        fs::write(
            old.join("review-identity.json"),
            r#"{"terms":[],"instructions":""}"#,
        )
        .unwrap();
        fs::write(
            dir.join("retry-version.txt"),
            subtitle_crew::final_review::fingerprint(
                &fs::read(env::current_exe().unwrap()).unwrap(),
            ),
        )
        .unwrap();
        let limits = project.settings.advanced.clone();
        let config = TranslationConfig {
            endpoint: "http://127.0.0.1:1".into(),
            model: "synthetic".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: limits.max_batch_chars,
            max_output_tokens: limits.max_output_tokens,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits,
        };
        let (targets, duplicates) = subtitle_crew::smart_cache::targets(&project.cues, &config);
        let mut logs = Vec::new();
        let mut ask = |prompt: &str, deep: bool| {
            let response = r#"[{"id":1,"risk":"low"}]"#;
            logs.push(serde_json::json!({"prompt":prompt,"deep":deep,"response":response}));
            Ok(response.to_owned())
        };
        let mut original = smart::review_selected_offline(
            &project.cues,
            &targets,
            &config,
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
        )
        .unwrap();
        subtitle_crew::smart_cache::expand(&mut original, &project.cues, &config, &duplicates);
        assert_eq!(original.counts.completed, 1);
        assert_eq!(original.counts.failed, 1);
        fs::write(old.join("smart.json"),serde_json::to_vec(&serde_json::json!({"cues":project.cues,"outcome":original,"attempts":[{"counts":original.counts}]})).unwrap()).unwrap();
        fs::write(
            old.join("smart-requests.jsonl"),
            logs.iter().map(|x| format!("{x}\n")).collect::<String>(),
        )
        .unwrap();
        let mut retry_logs = Vec::new();
        for round in 1..=2 {
            let mut ask = |prompt: &str, deep: bool| {
                if round == 1 {
                    retry_logs
                        .push(serde_json::json!({"prompt":prompt,"deep":deep,"error":"synthetic"}));
                    Err("synthetic".into())
                } else {
                    let response = r#"[{"id":2,"risk":"low"}]"#;
                    retry_logs
                        .push(serde_json::json!({"prompt":prompt,"deep":deep,"response":response}));
                    Ok(response.into())
                }
            };
            let result = if round == 1 {
                smart::review_failed_one_offline(
                    &project.cues,
                    2,
                    &config,
                    &AtomicBool::new(false),
                    |_| {},
                    &mut ask,
                )
            } else {
                smart::review_failed_one_final_offline(
                    &project.cues,
                    2,
                    &config,
                    &AtomicBool::new(false),
                    |_| {},
                    &mut ask,
                )
            };
            let value = match result {
                Ok(outcome) => serde_json::json!({"id":2,"outcome":outcome}),
                Err(error) => serde_json::json!({"id":2,"error":error}),
            };
            fs::write(
                dir.join(format!("retry-2-{round}.json")),
                serde_json::to_vec(&value).unwrap(),
            )
            .unwrap();
            if round == 1 {
                fs::write(old.join("identity.json"), b"{}").unwrap();
                fs::write(
                    dir.join("retry-requests.jsonl"),
                    retry_logs
                        .iter()
                        .map(|x| format!("{x}\n"))
                        .collect::<String>(),
                )
                .unwrap();
                let upgraded = dir.join("upgraded");
                let args = vec![
                    "smart_film".into(),
                    "retry-upgrade".into(),
                    dir.to_str().unwrap().into(),
                    env::current_exe().unwrap().to_str().unwrap().into(),
                    upgraded.to_str().unwrap().into(),
                ];
                assert!(retry_upgrade(&args).is_ok());
                assert!(upgraded.join("retry-2-1.json").exists());
                assert!(!dir.join("smart.json").exists());
                assert!(retry_upgrade(&args).is_err());
            }
        }
        fs::write(
            dir.join("retry-requests.jsonl"),
            retry_logs
                .iter()
                .map(|x| format!("{x}\n"))
                .collect::<String>(),
        )
        .unwrap();
        let upgraded = dir.join("upgraded");
        fs::copy(dir.join("retry-2-2.json"), upgraded.join("retry-2-2.json")).unwrap();
        fs::copy(
            dir.join("retry-requests.jsonl"),
            upgraded.join("retry-requests.jsonl"),
        )
        .unwrap();
        let args = vec![
            "smart_film".into(),
            "retry-replay".into(),
            upgraded.to_str().unwrap().into(),
        ];
        assert!(retry_replay(&args).is_ok());
        assert!(retry_replay(&args).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retry_init_rejects_wrong_executable_without_creating_output() {
        let dir = std::env::temp_dir().join(format!("smart-retry-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source");
        fs::create_dir(&source).unwrap();
        for name in [
            "project.json",
            "smart.json",
            "identity.json",
            "smart-requests.jsonl",
        ] {
            fs::write(source.join(name), b"{}").unwrap();
        }
        fs::write(
            source.join("review-identity.json"),
            br#"{"executable_hash":[]}"#,
        )
        .unwrap();
        let executable = dir.join("old-bin");
        fs::write(&executable, b"synthetic").unwrap();
        let output = dir.join("out");
        let args = vec![
            "smart_film".into(),
            "retry-init".into(),
            source.to_str().unwrap().into(),
            executable.to_str().unwrap().into(),
            output.to_str().unwrap().into(),
        ];
        assert!(retry_init(&args).is_err());
        assert!(!output.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn baseline_requires_matching_source_and_only_changes_review() {
        let source = vec![subtitle_crew::model::Cue {
            id: 1,
            original: "Hello".into(),
            end_ms: 1000,
            ..Default::default()
        }];
        let mut project = Project {
            cues: source.clone(),
            ..Default::default()
        };
        project.cues[0].translation = "你好".into();
        ensure_baseline(&mut project, &source, false).unwrap();
        assert!(project.original_baseline.is_none());
        ensure_baseline(&mut project, &source, true).unwrap();
        assert_eq!(
            project.original_baseline.as_ref().unwrap()[0].translation,
            ""
        );
        let mut different = source.clone();
        different[0].end_ms += 1;
        assert!(ensure_baseline(&mut project, &different, true).is_err());
    }

    #[test]
    fn explicit_retained_term_allows_only_requested_english() {
        let terms = vec![Term {
            source: "GOAT".into(),
            preferred: "GOAT".into(),
            aliases: vec![],
            forbidden: vec![],
        }];
        assert!(
            subtitle_crew::qa::language::validate("The GOAT is here", "GOAT 在這裡", &terms)
                .is_ok()
        );
        assert!(
            subtitle_crew::qa::language::validate("The GOAT is here", "GOAT is here", &terms)
                .is_err()
        );
        assert!(
            subtitle_crew::qa::language::validate("The GOAT is here", "他在這裡", &terms).is_err()
        );
    }
}
