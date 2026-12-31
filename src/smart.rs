//! Independent, conservative post-translation review.
pub(crate) const GUIDE_COMPARE: &str =
    "比較兩個譯文忠實度；只回 JSON 物件，包含 id 和 better（A、B、tie）。原文：";
pub(crate) const GUIDE_SINGLE: &str = "核對字幕並以台灣繁體中文修正錯誤；只回 JSON 物件，包含 id 和 translation。若無需修改，translation 為原譯。詞表：";
pub(crate) const GUIDE_BATCH: &str = "批次核對字幕並以台灣繁體中文修正，逐一回傳 JSON 陣列，每項含 id 和 translation；無須修改時保留原譯。詞表：";
pub(crate) const GUIDE_RETRY: &str = "只可輸出下列目標 ID；前後文僅供閱讀，絕不可輸出前後文。每個目標回傳 id 和 translation 的 JSON 陣列。詞表：";
pub(crate) const GUIDE_FINAL_RISK: &str = "只評指定目標，前後文僅供閱讀，不可輸出背景。核對忠實度、動作方向、否定與確定程度。只回一筆 JSON 物件或單項陣列，包含 id 與 risk；risk 只能是 low、medium、high。字幕：";
pub(crate) const GUIDE_FINAL_EDIT: &str = "只修正指定目標，前後文僅供閱讀，不可輸出背景。只回一筆 JSON 物件或單項陣列，包含 id 與 translation；無須修改時保留原譯。詞表：";
pub(crate) const GUIDE_RISK: &str = "先依英文核對誰對誰做什麼、動作方向、否定和確定程度，再逐分句對照中文與上下文；留意漏譯、數字、術語、說話者和需聲畫確認的歧義。low 表示忠實無需修改；medium 表示局部措辭或術語問題；high 表示否定、主詞、數量或跨句矛盾等嚴重問題。逐一回傳 JSON 陣列，每項含 id 與 risk（low、medium、high），不得遺漏或增加編號。字幕：";
use crate::engine::{self, Meter, TranslationConfig};
use crate::model::Cue;
use crate::qa;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Progress {
    pub total: usize,
    pub completed: usize,
    pub low: usize,
    pub medium: usize,
    pub high: usize,
    #[serde(default)]
    pub low_done: usize,
    #[serde(default)]
    pub medium_done: usize,
    #[serde(default)]
    pub high_done: usize,
    pub failed: usize,
    pub proposed: usize,
    #[serde(default)]
    pub cached: usize,
    #[serde(default)]
    pub editing_total: usize,
    #[serde(default)]
    pub editing_done: usize,
    #[serde(default)]
    pub editing_active: usize,
    #[serde(default)]
    pub voting_total: usize,
    #[serde(default)]
    pub voting_done: usize,
    #[serde(default)]
    pub voting_active: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Proposal {
    pub id: usize,
    pub version: u64,
    pub original: String,
    pub old: String,
    pub translation: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Outcome {
    #[serde(default)]
    pub diagnostics: Vec<crate::diagnostics::FailureDiagnostic>,
    pub proposals: Vec<Proposal>,
    pub counts: Progress,
    #[serde(default, serialize_with = "serialize_routes")]
    pub routes: HashMap<usize, String>,
    #[serde(default)]
    pub prechecks: BTreeMap<usize, Vec<qa::Finding>>,
    /// 模型反覆審不出、改由集中終審確認的字幕。空值不寫入，舊續審紀錄的雜湊才不會改變。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deferred: Vec<usize>,
}

fn serialize_routes<S: serde::Serializer>(
    routes: &HashMap<usize, String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    routes
        .iter()
        .collect::<BTreeMap<_, _>>()
        .serialize(serializer)
}

/// Calculate fixed checks once for a frozen snapshot, without changing locks.
pub fn precheck_findings(
    cues: &[Cue],
    config: &TranslationConfig,
) -> BTreeMap<usize, Vec<qa::Finding>> {
    let mut findings =
        qa::check_with_terms(cues, &config.limits.qa_options, &config.terms).findings;
    findings.extend(qa::check_terms(cues, &config.terms));
    findings.sort_by(|a, b| (a.cue_id, &a.code, &a.detail).cmp(&(b.cue_id, &b.code, &b.detail)));
    let mut result: BTreeMap<usize, Vec<qa::Finding>> = BTreeMap::new();
    for finding in findings {
        result.entry(finding.cue_id).or_default().push(finding);
    }
    result
}

#[derive(Deserialize)]
struct Screening {
    id: usize,
    risk: String,
}
#[derive(Deserialize)]
struct Edit {
    id: usize,
    translation: String,
}
#[derive(Deserialize)]
struct Vote {
    id: usize,
    better: String,
}

fn batches(cues: &[Cue], max_chars: usize) -> Vec<Vec<&Cue>> {
    let mut result = Vec::new();
    let mut current = Vec::new();
    let mut chars = 0;
    for cue in cues
        .iter()
        .filter(|c| !c.locked && !c.translation.trim().is_empty())
    {
        let size = cue.original.chars().count() + cue.translation.chars().count();
        if !current.is_empty()
            && (current.len() >= 20 || (current.len() >= 10 && chars + size > max_chars))
        {
            result.push(std::mem::take(&mut current));
            chars = 0;
        }
        current.push(cue);
        chars += size;
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Option<T> {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let (language, body) = rest.split_once('\n')?;
        if !language.trim().eq_ignore_ascii_case("json") {
            return None;
        }
        let (json, trailing) = body.split_once("```")?;
        let trailing = trailing.trim();
        if trailing.contains(['`', '{', '}', '[', ']'])
            || trailing.lines().any(|line| {
                let line = line.trim();
                !line.is_empty() && serde_json::from_str::<serde_json::Value>(line).is_ok()
            })
        {
            return None;
        }
        return serde_json::from_str(json.trim()).ok();
    }
    serde_json::from_str(crate::provider::json_content(raw)).ok()
}

pub(crate) type AttemptTracker =
    std::sync::Arc<std::sync::Mutex<HashMap<(usize, &'static str), usize>>>;

fn next_attempt(tracker: &AttemptTracker, id: usize, stage: &'static str) -> usize {
    let mut attempts = tracker.lock().unwrap_or_else(|error| error.into_inner());
    let count = attempts.entry((id, stage)).or_default();
    *count += 1;
    *count
}

fn record_diagnostic(
    out: &mut Outcome,
    checkpoint: Option<&(dyn Fn(&Outcome) + Sync)>,
    diagnostic: crate::diagnostics::FailureDiagnostic,
) {
    if let Some(checkpoint) = checkpoint {
        checkpoint(&Outcome {
            diagnostics: vec![diagnostic.clone()],
            ..Default::default()
        });
    }
    out.diagnostics.push(diagnostic);
}

fn add_progress(total: &mut Progress, batch: &Progress) {
    total.completed += batch.completed;
    total.low += batch.low;
    total.medium += batch.medium;
    total.high += batch.high;
    total.low_done += batch.low_done;
    total.medium_done += batch.medium_done;
    total.high_done += batch.high_done;
    total.failed += batch.failed;
    total.proposed += batch.proposed;
    total.cached += batch.cached;
    total.editing_total += batch.editing_total;
    total.editing_done += batch.editing_done;
    total.editing_active += batch.editing_active;
    total.voting_total += batch.voting_total;
    total.voting_done += batch.voting_done;
    total.voting_active += batch.voting_active;
}

/// Review a frozen snapshot. Callers must revalidate it before applying any proposal.
pub fn review<F: FnMut(&Progress)>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
) -> Result<Outcome, String> {
    review_prechecked(cues, config, cancel, progress, None)
}

fn review_prechecked<F: FnMut(&Progress)>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    prechecked: Option<&BTreeMap<usize, Vec<qa::Finding>>>,
) -> Result<Outcome, String> {
    let mut meter = Meter::default();
    review_prechecked_meter(cues, config, cancel, progress, prechecked, &mut meter)
}

fn review_prechecked_meter<F: FnMut(&Progress)>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    prechecked: Option<&BTreeMap<usize, Vec<qa::Finding>>>,
    meter: &mut Meter,
) -> Result<Outcome, String> {
    review_prechecked_meter_mode(cues, config, cancel, progress, prechecked, meter, 0, None)
}

#[allow(clippy::too_many_arguments)]
fn review_prechecked_meter_mode<F: FnMut(&Progress)>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    prechecked: Option<&BTreeMap<usize, Vec<qa::Finding>>>,
    meter: &mut Meter,
    retry: u8,
    checkpoint: Option<&(dyn Fn(&Outcome) + Sync)>,
) -> Result<Outcome, String> {
    let url = reqwest::Url::parse(&config.endpoint).map_err(|_| "無效的本機端點")?;
    if !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        return Err("V11 僅支援本機端點".into());
    }
    let tracker = meter.smart_attempts.clone();
    let mut ask = |prompt: &str, deep: bool| {
        let mut stage = config.clone();
        let role = if deep {
            &config.limits.v11.editor_tuning
        } else {
            &config.limits.v11.story_tuning
        };
        stage.limits.tuning = role.with_global(&config.limits.tuning);
        if config.limits.tuning.thinking.is_none() {
            stage.limits.tuning.thinking = deep.then_some(true);
            stage.limits.tuning.effort = deep.then(|| "high".into());
        }
        let result = engine::request_with_default_off(
            &stage,
            meter,
            &config.endpoint,
            &config.model,
            &config.key,
            &format!("{prompt}\n只回 JSON，不要審核摘要、說明或 Markdown。"),
            !deep,
        );
        if let Some(path) = std::env::var_os("SUBTRANS_SMART_TRACE") {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|_| "無法保存智慧審校紀錄".to_string())?;
            let record = match &result {
                Ok(raw) => json!({"prompt": prompt, "deep": deep, "response": raw}),
                Err(error) => json!({"prompt": prompt, "deep": deep, "error": error}),
            };
            writeln!(file, "{record}").map_err(|_| "無法保存智慧審校紀錄".to_string())?;
        }
        if std::env::var("SUBTRANS_SMART_DIAGNOSTIC").as_deref() == Ok("1") {
            match &result {
                Ok(raw) => eprintln!("智慧審校回覆：{raw}"),
                Err(error) => eprintln!("智慧審校請求失敗：{error}"),
            }
        }
        result
    };
    let outcome = review_with_mode(
        cues, config, cancel, progress, &mut ask, prechecked, retry, checkpoint, &tracker,
    )?;
    if (config.limits.run_budget_usd > 0.0 || config.limits.run_token_limit > 0)
        && (meter.unknown
            || (config.limits.run_budget_usd > 0.0
                && meter.cost_usd >= config.limits.run_budget_usd)
            || (config.limits.run_token_limit > 0
                && meter.prompt_tokens.saturating_add(meter.completion_tokens)
                    >= config.limits.run_token_limit))
    {
        return Err("用量上限已達或無法取得用量".into());
    }
    Ok(outcome)
}

/// Run independent screening batches with at most two local requests at once.
pub fn review_parallel<F: FnMut(&Progress)>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    concurrency: usize,
    progress: F,
) -> Result<Outcome, String> {
    let targets = cues
        .iter()
        .filter(|c| !c.locked && !c.translation.trim().is_empty())
        .map(|c| c.id)
        .collect();
    review_selected(cues, &targets, config, cancel, concurrency, progress)
}

pub fn review_selected<F: FnMut(&Progress)>(
    cues: &[Cue],
    targets: &HashSet<usize>,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    concurrency: usize,
    progress: F,
) -> Result<Outcome, String> {
    review_selected_meter(
        cues,
        targets,
        config,
        cancel,
        concurrency,
        progress,
        &mut Meter::default(),
    )
}

pub fn review_selected_meter<F: FnMut(&Progress)>(
    cues: &[Cue],
    targets: &HashSet<usize>,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    concurrency: usize,
    progress: F,
    meter: &mut Meter,
) -> Result<Outcome, String> {
    review_selected_impl(
        cues,
        targets,
        config,
        cancel,
        concurrency,
        progress,
        meter,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn review_selected_checkpoint<F: FnMut(&Progress)>(
    cues: &[Cue],
    targets: &HashSet<usize>,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    concurrency: usize,
    progress: F,
    meter: &mut Meter,
    checkpoint: &(dyn Fn(&Outcome) + Sync),
) -> Result<Outcome, String> {
    review_selected_impl(
        cues,
        targets,
        config,
        cancel,
        concurrency,
        progress,
        meter,
        None,
        Some(checkpoint),
    )
}

type OfflineReply<'a> = dyn FnMut(&str, bool) -> Result<String, String> + 'a;

pub fn review_selected_offline<F: FnMut(&Progress)>(
    cues: &[Cue],
    targets: &HashSet<usize>,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    ask: &mut OfflineReply<'_>,
) -> Result<Outcome, String> {
    review_selected_impl(
        cues,
        targets,
        config,
        cancel,
        1,
        progress,
        &mut Meter::default(),
        Some(ask),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn review_selected_impl<F: FnMut(&Progress)>(
    cues: &[Cue],
    targets: &HashSet<usize>,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    concurrency: usize,
    mut progress: F,
    meter: &mut Meter,
    mut offline: Option<&mut OfflineReply<'_>>,
    checkpoint: Option<&(dyn Fn(&Outcome) + Sync)>,
) -> Result<Outcome, String> {
    if offline.is_some()
        && (concurrency != 1
            || config.limits.run_budget_usd > 0.0
            || config.limits.run_token_limit > 0)
    {
        return Err("離線重播僅支援無用量限制的單線程".into());
    }
    if !(1..=2).contains(&concurrency) {
        return Err("並行數只能是 1 或 2".into());
    }
    let mut seen = HashSet::new();
    if cues.iter().any(|c| c.id == 0 || !seen.insert(c.id)) {
        return Err("字幕編號重複或無效".into());
    }
    let selected: Vec<_> = cues
        .iter()
        .cloned()
        .map(|mut c| {
            if !targets.contains(&c.id) {
                c.locked = true;
            }
            c
        })
        .collect();
    let prechecks = precheck_findings(cues, config);
    if config.limits.run_budget_usd > 0.0 || config.limits.run_token_limit > 0 {
        return review_prechecked_meter_mode(
            &selected,
            config,
            cancel,
            progress,
            Some(&prechecks),
            meter,
            0,
            checkpoint,
        );
    }
    let groups: Vec<Vec<usize>> = batches(&selected, config.max_batch_chars.max(1))
        .into_iter()
        .map(|g| g.into_iter().map(|c| c.id).collect())
        .collect();
    let mut result = Outcome::default();
    result.counts.total = groups.iter().map(Vec::len).sum();
    progress(&result.counts);
    if concurrency == 1 {
        for ids in &groups {
            let targets: HashSet<_> = ids.iter().copied().collect();
            let snapshot: Vec<_> = cues
                .iter()
                .cloned()
                .map(|mut cue| {
                    if !targets.contains(&cue.id) {
                        cue.locked = true;
                    }
                    cue
                })
                .collect();
            let tracker = meter.smart_attempts.clone();
            let mut run = || {
                if let Some(ask) = offline.as_mut() {
                    review_with_mode(
                        &snapshot,
                        config,
                        cancel,
                        |batch| {
                            let mut current = result.counts.clone();
                            add_progress(&mut current, batch);
                            progress(&current);
                        },
                        ask,
                        Some(&prechecks),
                        0,
                        checkpoint,
                        &tracker,
                    )
                } else {
                    review_prechecked_meter_mode(
                        &snapshot,
                        config,
                        cancel,
                        |batch| {
                            let mut current = result.counts.clone();
                            add_progress(&mut current, batch);
                            progress(&current);
                        },
                        Some(&prechecks),
                        meter,
                        0,
                        checkpoint,
                    )
                }
            };
            let outcome = run();
            let mut outcome = match outcome {
                Ok(outcome) if outcome.counts.failed == 0 || outcome.counts.completed > 0 => {
                    outcome
                }
                _ => run()?,
            };
            add_progress(&mut result.counts, &outcome.counts);
            result.diagnostics.append(&mut outcome.diagnostics);
            result.proposals.append(&mut outcome.proposals);
            result.routes.extend(outcome.routes);
            result.prechecks.extend(outcome.prechecks);
            progress(&result.counts);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        return Ok(result);
    }
    let mut serial = false;
    let shared_meter = std::sync::Mutex::new(meter);
    let mut offset = 0;
    while offset < groups.len() {
        let size = if serial { 1 } else { 2 }.min(groups.len() - offset);
        let pair = &groups[offset..offset + size];
        offset += size;
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let run = |ids: &Vec<usize>, report: &mut dyn FnMut(&Progress)| {
            let targets: HashSet<_> = ids.iter().copied().collect();
            let snapshot: Vec<_> = cues
                .iter()
                .cloned()
                .map(|mut c| {
                    if !targets.contains(&c.id) {
                        c.locked = true;
                    }
                    c
                })
                .collect();
            let (waiting, smart_attempts) = {
                let meter = shared_meter.lock().unwrap();
                (meter.waiting.clone(), meter.smart_attempts.clone())
            };
            let mut batch_meter = Meter {
                waiting,
                smart_attempts,
                ..Default::default()
            };
            let outcome = review_prechecked_meter_mode(
                &snapshot,
                config,
                cancel,
                report,
                Some(&prechecks),
                &mut batch_meter,
                0,
                checkpoint,
            );
            let mut total = shared_meter.lock().unwrap();
            total.prompt_tokens = total
                .prompt_tokens
                .saturating_add(batch_meter.prompt_tokens);
            total.completion_tokens = total
                .completion_tokens
                .saturating_add(batch_meter.completion_tokens);
            total.cost_usd += batch_meter.cost_usd;
            total.unknown |= batch_meter.unknown;
            outcome
        };
        let outcomes = if serial || pair.len() == 1 {
            pair.iter()
                .map(|ids| {
                    run(ids, &mut |batch| {
                        let mut current = result.counts.clone();
                        add_progress(&mut current, batch);
                        progress(&current);
                    })
                })
                .collect::<Vec<_>>()
        } else {
            std::thread::scope(|scope| {
                let (sender, receiver) = std::sync::mpsc::channel();
                let first_sender = sender.clone();
                let first = scope.spawn(move || {
                    run(&pair[0], &mut |batch| {
                        let _sent = first_sender.send((0, batch.clone()));
                    })
                });
                let second = scope.spawn(move || {
                    run(&pair[1], &mut |batch| {
                        let _sent = sender.send((1, batch.clone()));
                    })
                });
                let mut latest = [Progress::default(), Progress::default()];
                while let Ok((index, batch)) = receiver.recv() {
                    latest[index] = batch;
                    let mut current = result.counts.clone();
                    for batch in &latest {
                        add_progress(&mut current, batch);
                    }
                    progress(&current);
                }
                vec![
                    first
                        .join()
                        .unwrap_or_else(|_| Err("審校執行緒失敗".into())),
                    second
                        .join()
                        .unwrap_or_else(|_| Err("審校執行緒失敗".into())),
                ]
            })
        };
        for (ids, outcome) in pair.iter().zip(outcomes) {
            let mut outcome = match outcome {
                Ok(outcome) if outcome.counts.failed == 0 => outcome,
                Ok(outcome) if outcome.counts.completed > 0 => {
                    serial = true;
                    outcome
                }
                _ => {
                    serial = true;
                    run(ids, &mut |batch| {
                        let mut current = result.counts.clone();
                        add_progress(&mut current, batch);
                        progress(&current);
                    })?
                }
            };
            add_progress(&mut result.counts, &outcome.counts);
            result.diagnostics.append(&mut outcome.diagnostics);
            result.proposals.append(&mut outcome.proposals);
            result.routes.extend(outcome.routes);
            result.prechecks.extend(outcome.prechecks);
        }
        progress(&result.counts);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    Ok(result)
}

pub fn review_failed_one<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
) -> Result<Outcome, String> {
    let mut meter = Meter::default();
    review_failed_one_meter(cues, id, config, cancel, progress, &mut meter)
}

pub fn review_failed_one_meter<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    meter: &mut Meter,
) -> Result<Outcome, String> {
    let prechecks = precheck_findings(cues, config);
    let selected = retry_snapshot(cues, id)?;
    review_prechecked_meter_mode(
        &selected,
        config,
        cancel,
        progress,
        Some(&prechecks),
        meter,
        1,
        None,
    )
}

pub fn review_failed_one_offline<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    ask: &mut OfflineReply<'_>,
) -> Result<Outcome, String> {
    let prechecks = precheck_findings(cues, config);
    let selected = retry_snapshot(cues, id)?;
    review_with_mode(
        &selected,
        config,
        cancel,
        progress,
        ask,
        Some(&prechecks),
        1,
        None,
        &Default::default(),
    )
}

pub fn review_failed_one_final<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
) -> Result<Outcome, String> {
    review_failed_one_final_meter(cues, id, config, cancel, progress, &mut Meter::default())
}
pub fn review_failed_one_final_meter<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    meter: &mut Meter,
) -> Result<Outcome, String> {
    let prechecks = precheck_findings(cues, config);
    let selected = retry_snapshot(cues, id)?;
    review_prechecked_meter_mode(
        &selected,
        config,
        cancel,
        progress,
        Some(&prechecks),
        meter,
        2,
        None,
    )
}
pub fn review_failed_one_final_offline<F: FnMut(&Progress)>(
    cues: &[Cue],
    id: usize,
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    ask: &mut OfflineReply<'_>,
) -> Result<Outcome, String> {
    let prechecks = precheck_findings(cues, config);
    let selected = retry_snapshot(cues, id)?;
    review_with_mode(
        &selected,
        config,
        cancel,
        progress,
        ask,
        Some(&prechecks),
        2,
        None,
        &Default::default(),
    )
}

fn retry_snapshot(cues: &[Cue], id: usize) -> Result<Vec<Cue>, String> {
    if cues
        .iter()
        .filter(|c| c.id == id && !c.locked && !c.translation.trim().is_empty())
        .count()
        != 1
    {
        return Err("重試目標不存在、重複、鎖定或未翻譯".into());
    }
    Ok(cues
        .iter()
        .cloned()
        .map(|mut c| {
            if c.id != id {
                c.locked = true;
            }
            c
        })
        .collect())
}

#[cfg(test)]
fn review_with<F, A>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    progress: F,
    ask: &mut A,
    prechecked: Option<&BTreeMap<usize, Vec<qa::Finding>>>,
) -> Result<Outcome, String>
where
    F: FnMut(&Progress),
    A: FnMut(&str, bool) -> Result<String, String>,
{
    review_with_mode(
        cues,
        config,
        cancel,
        progress,
        ask,
        prechecked,
        0,
        None,
        &Default::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn review_with_mode<F, A>(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    mut progress: F,
    ask: &mut A,
    prechecked: Option<&BTreeMap<usize, Vec<qa::Finding>>>,
    retry: u8,
    checkpoint: Option<&(dyn Fn(&Outcome) + Sync)>,
    tracker: &AttemptTracker,
) -> Result<Outcome, String>
where
    F: FnMut(&Progress),
    A: FnMut(&str, bool) -> Result<String, String> + ?Sized,
{
    let mut ids = HashSet::new();
    if cues.iter().any(|c| c.id == 0 || !ids.insert(c.id)) {
        return Err("字幕編號重複或無效".into());
    }
    let mut out = Outcome::default();
    let groups = batches(cues, config.max_batch_chars.max(1));
    out.counts.total = groups.iter().map(Vec::len).sum();
    progress(&out.counts);
    let owned_prechecks;
    let prechecks = if let Some(prechecks) = prechecked {
        prechecks
    } else {
        owned_prechecks = precheck_findings(cues, config);
        &owned_prechecks
    };
    let positions: HashMap<_, _> = cues.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    let row_data = |c: &Cue| {
        let position = positions[&c.id];
        let context: Vec<_> = cues[position.saturating_sub(1)..(position + 2).min(cues.len())].iter().filter(|other| other.id != c.id).map(|other| json!({"id":other.id,"original":other.original,"translation":other.translation})).collect();
        let reasons: Vec<_> = prechecks
            .get(&c.id)
            .into_iter()
            .flatten()
            .map(|f| json!({"code":f.code,"detail":f.detail}))
            .collect();
        json!({"id":c.id,"original":c.original,"translation":c.translation,"precheck":prechecks.contains_key(&c.id),"precheck_reasons":reasons,"context":context})
    };
    for group in groups {
        for cue in &group {
            if let Some(findings) = prechecks.get(&cue.id) {
                out.prechecks.insert(cue.id, findings.clone());
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        let rows: Vec<_> = group
            .iter()
            .map(|c| {
                let mut row = row_data(c);
                if retry == 2 {
                    if let Some(context) = row["context"].as_array_mut() {
                        for item in context {
                            item.as_object_mut().unwrap().remove("id");
                        }
                    }
                }
                row
            })
            .collect();
        let prompt = if retry == 2 {
            format!(
                "唯一目標 ID：{}。{}{}",
                group[0].id,
                GUIDE_FINAL_RISK,
                json!(rows)
            )
        } else {
            format!("{}{}", GUIDE_RISK, json!(rows))
        };
        let screening_attempts: HashMap<_, _> = group
            .iter()
            .map(|cue| (cue.id, next_attempt(tracker, cue.id, "screening")))
            .collect();
        let mut screening_error = "Invalid translation response".to_owned();
        let response = ask(&prompt, false)
            .map_err(|error| screening_error = error)
            .ok()
            .and_then(|s| {
                if retry == 2 {
                    parse::<Vec<Screening>>(&s)
                        .filter(|v| v.len() == 1)
                        .or_else(|| parse::<Screening>(&s).map(|v| vec![v]))
                } else {
                    parse::<Vec<Screening>>(&s)
                }
            });
        let mut risks = HashMap::new();
        let mut invalid = HashSet::new();
        if let Some(response) = response {
            for row in response {
                if !group.iter().any(|c| c.id == row.id) {
                    risks.clear();
                    break;
                }
                if !matches!(row.risk.as_str(), "low" | "medium" | "high")
                    || risks.contains_key(&row.id)
                    || invalid.contains(&row.id)
                {
                    risks.remove(&row.id);
                    invalid.insert(row.id);
                } else {
                    risks.insert(row.id, row.risk);
                }
            }
        }
        for cue in &group {
            if let Some(risk) = risks.get(&cue.id) {
                match risk.as_str() {
                    "low" if !prechecks.contains_key(&cue.id) => out.counts.low += 1,
                    "high" => out.counts.high += 1,
                    _ => out.counts.medium += 1,
                }
            }
        }
        progress(&out.counts);
        let medium: Vec<_> = group
            .iter()
            .filter(|c| {
                risks
                    .get(&c.id)
                    .is_some_and(|r| r == "medium" || (r == "low" && prechecks.contains_key(&c.id)))
            })
            .collect();
        let mut edits = HashMap::new();
        let mut editing_error = "Invalid translation response".to_owned();
        let mut editing_attempts = HashMap::new();
        if !medium.is_empty() {
            let rows: Vec<_> = medium
                .iter()
                .map(|c| {
                    let mut row = row_data(c);
                    if retry > 0 {
                        if let Some(context) = row["context"].as_array_mut() {
                            for item in context {
                                item.as_object_mut().unwrap().remove("id");
                            }
                        }
                    }
                    row
                })
                .collect();
            let prompt = if retry == 2 {
                format!(
                    "唯一目標 ID：{}。{}{}；字幕：{}",
                    medium[0].id,
                    GUIDE_FINAL_EDIT,
                    json!(config.terms),
                    json!(rows)
                )
            } else if retry == 1 {
                format!(
                    "{}{}；唯一目標 ID：{}；字幕：{}",
                    GUIDE_RETRY,
                    json!(config.terms),
                    json!(medium.iter().map(|c| c.id).collect::<Vec<_>>()),
                    json!(rows)
                )
            } else {
                format!(
                    "{}{}；字幕：{}",
                    GUIDE_BATCH,
                    json!(config.terms),
                    json!(rows)
                )
            };
            out.counts.editing_total += medium.len();
            out.counts.editing_active += medium.len();
            progress(&out.counts);
            for cue in &medium {
                editing_attempts.insert(cue.id, next_attempt(tracker, cue.id, "editing"));
            }
            if let Some(response) = ask(&prompt, false)
                .map_err(|error| editing_error = error)
                .ok()
                .and_then(|s| {
                    if retry == 2 {
                        parse::<Vec<Edit>>(&s)
                            .filter(|v| v.len() == 1)
                            .or_else(|| parse::<Edit>(&s).map(|v| vec![v]))
                    } else {
                        parse::<Vec<Edit>>(&s)
                    }
                })
            {
                let mut invalid = HashSet::new();
                for edit in response {
                    if !medium.iter().any(|c| c.id == edit.id) {
                        edits.clear();
                        break;
                    }
                    let id = edit.id;
                    if edits.contains_key(&id) || invalid.contains(&id) {
                        edits.remove(&id);
                        invalid.insert(id);
                    } else {
                        edits.insert(id, edit);
                    }
                }
            }
            out.counts.editing_active -= medium.len();
            out.counts.editing_done += edits
                .values()
                .filter(|edit| !edit.translation.trim().is_empty())
                .count();
            progress(&out.counts);
        }
        for cue in group {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消".into());
            }
            let Some(risk) = risks.get(&cue.id) else {
                record_diagnostic(
                    &mut out,
                    checkpoint,
                    crate::diagnostics::FailureDiagnostic::new(
                        Some(cue.id),
                        "smart_screening",
                        screening_attempts[&cue.id],
                        &screening_error,
                        retry < 2,
                    ),
                );
                out.counts.failed += 1;
                progress(&out.counts);
                continue;
            };
            let risk = if risk == "low" && prechecks.contains_key(&cue.id) {
                "medium"
            } else {
                risk.as_str()
            };
            if risk != "low" {
                let position = positions[&cue.id];
                let context: Vec<_> = cues
                    [position.saturating_sub(1)..(position + 2).min(cues.len())]
                    .iter()
                    .map(|c| json!({"id":c.id,"original":c.original,"translation":c.translation}))
                    .collect();
                let prompt = format!(
                    "{}{}，上下文：{}，目標 id：{}",
                    GUIDE_SINGLE,
                    json!(config.terms),
                    json!(context),
                    cue.id
                );
                let edit = if risk == "high" {
                    out.counts.editing_total += 1;
                    out.counts.editing_active += 1;
                    progress(&out.counts);
                    editing_attempts.insert(cue.id, next_attempt(tracker, cue.id, "editing"));
                    let edit = ask(&prompt, true)
                        .map_err(|error| editing_error = error)
                        .ok()
                        .and_then(|s| parse::<Edit>(&s));
                    out.counts.editing_active -= 1;
                    if edit
                        .as_ref()
                        .is_some_and(|e| e.id == cue.id && !e.translation.trim().is_empty())
                    {
                        out.counts.editing_done += 1;
                    }
                    progress(&out.counts);
                    edit
                } else {
                    edits.remove(&cue.id)
                };
                if !edit
                    .as_ref()
                    .is_some_and(|e| e.id == cue.id && !e.translation.trim().is_empty())
                {
                    record_diagnostic(
                        &mut out,
                        checkpoint,
                        crate::diagnostics::FailureDiagnostic::new(
                            Some(cue.id),
                            "smart_editing",
                            editing_attempts[&cue.id],
                            &editing_error,
                            retry < 2,
                        ),
                    );
                    out.counts.failed += 1;
                    progress(&out.counts);
                    continue;
                }
                if let Some(edit) = edit.filter(|e| {
                    e.id == cue.id
                        && e.translation.trim() != cue.translation.trim()
                        && qa::guard::validate(
                            cues,
                            cue.id,
                            &e.translation,
                            &config.terms,
                            &config.characters,
                        )
                        .is_ok()
                        && qa::v5::speaker_guard(
                            &cue.original,
                            &cue.translation,
                            &e.translation,
                            &config.terms,
                        )
                }) {
                    let mut accepted = true;
                    let mut valid_votes = true;
                    let mut voting_error = "Invalid translation response".to_owned();
                    let mut voting_attempt = 0;
                    out.counts.voting_total += 1;
                    out.counts.voting_active += 1;
                    progress(&out.counts);
                    for reverse in [false, true] {
                        if cancel.load(Ordering::Relaxed) {
                            out.counts.voting_active -= 1;
                            progress(&out.counts);
                            return Err("已取消".into());
                        }
                        let (a, b) = if reverse {
                            (&edit.translation, &cue.translation)
                        } else {
                            (&cue.translation, &edit.translation)
                        };
                        let prompt = format!(
                            "{}{}；鄰句原文：{}；A：{}；B：{}；id：{}",
                            GUIDE_COMPARE,
                            cue.original,
                            json!(
                                cues[position.saturating_sub(1)..(position + 2).min(cues.len())]
                                    .iter()
                                    .filter(|c| c.id != cue.id)
                                    .map(|c| &c.original)
                                    .collect::<Vec<_>>()
                            ),
                            a,
                            b,
                            cue.id
                        );
                        voting_attempt = next_attempt(tracker, cue.id, "voting");
                        let vote = ask(&prompt, risk == "high")
                            .map_err(|error| voting_error = error)
                            .ok()
                            .and_then(|s| parse::<Vote>(&s));
                        match vote {
                            Some(v)
                                if v.id == cue.id
                                    && matches!(v.better.as_str(), "A" | "B" | "tie") =>
                            {
                                if v.better != if reverse { "A" } else { "B" } {
                                    accepted = false;
                                }
                            }
                            _ => {
                                valid_votes = false;
                                break;
                            }
                        }
                    }
                    out.counts.voting_active -= 1;
                    if valid_votes {
                        out.counts.voting_done += 1;
                    }
                    progress(&out.counts);
                    if !valid_votes {
                        record_diagnostic(
                            &mut out,
                            checkpoint,
                            crate::diagnostics::FailureDiagnostic::new(
                                Some(cue.id),
                                "smart_voting",
                                voting_attempt,
                                &voting_error,
                                retry < 2,
                            ),
                        );
                        out.counts.failed += 1;
                        progress(&out.counts);
                        continue;
                    }
                    if accepted {
                        out.proposals.push(Proposal {
                            id: cue.id,
                            version: cue.version,
                            original: cue.original.clone(),
                            old: cue.translation.clone(),
                            translation: edit.translation,
                        });
                        out.counts.proposed += 1;
                    }
                }
            }
            match risk {
                "low" => out.counts.low_done += 1,
                "medium" => out.counts.medium_done += 1,
                _ => out.counts.high_done += 1,
            }
            out.routes.insert(cue.id, risk.to_owned());
            out.counts.completed += 1;
            if let Some(checkpoint) = checkpoint {
                let mut completed = Outcome::default();
                completed.routes.insert(cue.id, risk.to_owned());
                if let Some(findings) = out.prechecks.get(&cue.id) {
                    completed.prechecks.insert(cue.id, findings.clone());
                }
                completed
                    .proposals
                    .extend(out.proposals.iter().filter(|p| p.id == cue.id).cloned());
                checkpoint(&completed);
            }
            progress(&out.counts);
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn config() -> TranslationConfig {
        TranslationConfig {
            endpoint: "http://127.0.0.1:8080".into(),
            model: "test".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1000,
            max_output_tokens: 4096,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        }
    }
    fn cue(id: usize) -> Cue {
        Cue {
            id,
            start_ms: 0,
            end_ms: 5000,
            original: "Hello.".into(),
            translation: "你好。".into(),
            ..Default::default()
        }
    }
    #[test]
    fn offline_replays_error_then_serial_retry() {
        let cues = vec![cue(1)];
        let mut calls = 0;
        let mut ask = |_: &str, _: bool| {
            calls += 1;
            if calls == 1 {
                Err("合成錯誤".into())
            } else {
                Ok(r#"[{"id":1,"risk":"low"}]"#.into())
            }
        };
        let out = review_selected_offline(
            &cues,
            &HashSet::from([1]),
            &config(),
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(out.counts.completed, 1);
        assert_eq!(out.counts.failed, 0);
    }

    #[test]
    fn first_failed_review_is_reported_before_retry_succeeds() {
        let cues = vec![cue(1)];
        let mut calls = 0;
        let mut ask = |_: &str, _: bool| {
            calls += 1;
            if calls == 1 {
                Err("Request failed".into())
            } else {
                Ok(r#"[{"id":1,"risk":"low"}]"#.into())
            }
        };
        let events = std::sync::Mutex::new(Vec::new());
        let out = review_selected_impl(
            &cues,
            &HashSet::from([1]),
            &config(),
            &AtomicBool::new(false),
            1,
            |_| {},
            &mut Meter::default(),
            Some(&mut ask),
            Some(&|partial| {
                events.lock().unwrap().extend(partial.diagnostics.clone());
            }),
        )
        .unwrap();
        assert_eq!(out.counts.completed, 1);
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].cue_id, Some(1));
        assert_eq!(events[0].reason, crate::diagnostics::Reason::Service);
    }

    #[test]
    fn consecutive_review_failures_have_sequential_attempts() {
        let cues = vec![cue(1)];
        let mut ask = |_: &str, _: bool| Err("Request failed".into());
        let events = std::sync::Mutex::new(Vec::new());
        let out = review_selected_impl(
            &cues,
            &HashSet::from([1]),
            &config(),
            &AtomicBool::new(false),
            1,
            |_| {},
            &mut Meter::default(),
            Some(&mut ask),
            Some(&|partial| {
                events.lock().unwrap().extend(partial.diagnostics.clone());
            }),
        )
        .unwrap();
        assert_eq!(out.counts.failed, 1);
        let attempts: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.attempt)
            .collect();
        assert_eq!(attempts, vec![1, 2]);
    }

    #[test]
    fn low_pass_missing_and_duplicate_fail_safely() {
        let cues = vec![cue(1), cue(2), cue(3)];
        let mut ask = |_: &str, _: bool| {
            Ok(r#"[{"id":1,"risk":"low"},{"id":3,"risk":"low"},{"id":3,"risk":"low"},{"id":3,"risk":"low"}]"#.into())
        };
        let out = review_with(
            &cues,
            &config(),
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
            None,
        )
        .unwrap();
        assert_eq!(
            (out.counts.completed, out.counts.failed, out.counts.low),
            (1, 2, 1)
        );
        assert!(out.proposals.is_empty());
    }
    #[test]
    fn numeric_precheck_promotes_and_medium_is_batched() {
        let mut first = cue(1);
        first.original = "There are 42.".into();
        first.translation = "有 41 個。".into();
        let cues = vec![first, cue(2)];
        let mut requests = 0;
        let mut ask = |prompt: &str, _: bool| {
            requests += 1;
            assert!(prompt.contains("precheck_reasons"));
            assert!(prompt.contains("context"));
            assert!(prompt.contains("numbers"));
            Ok(if requests == 1 {
                r#"[{"id":1,"risk":"low"},{"id":2,"risk":"medium"}]"#
            } else {
                r#"[{"id":1,"translation":"有 41 個。"},{"id":2,"translation":"你好。"}]"#
            }
            .into())
        };
        let out = review_with(
            &cues,
            &config(),
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
            None,
        )
        .unwrap();
        assert_eq!(requests, 2);
        assert!(out
            .prechecks
            .get(&1)
            .unwrap()
            .iter()
            .any(|finding| finding.code == "numbers"));
        assert_eq!((out.counts.medium, out.counts.completed), (2, 2));
        assert_eq!((out.counts.editing_total, out.counts.editing_done), (2, 2));
        assert_eq!(out.counts.voting_total, 0);
    }
    #[test]
    fn term_mismatch_promotes_only_the_affected_cue() {
        let mut first = cue(1);
        first.original = "Alice".into();
        first.translation = "錯名".into();
        first.end_ms = 1000;
        let mut second = cue(2);
        second.original = "Alice".into();
        second.translation = "愛麗絲".into();
        second.start_ms = 3000;
        second.end_ms = 4000;
        let mut cfg = config();
        cfg.terms.push(qa::Term {
            source: "Alice".into(),
            preferred: "愛麗絲".into(),
            aliases: vec![],
            forbidden: vec![],
        });
        let mut step = 0;
        let mut ask = |_: &str, _: bool| {
            step += 1;
            Ok(if step == 1 {
                r#"[{"id":1,"risk":"low"},{"id":2,"risk":"low"}]"#
            } else {
                r#"[{"id":1,"translation":"錯名"}]"#
            }
            .into())
        };
        let out = review_with(
            &[first, second],
            &cfg,
            &AtomicBool::new(false),
            |_| {},
            &mut ask,
            None,
        )
        .unwrap();
        assert_eq!(
            (out.counts.low, out.counts.medium, out.counts.failed),
            (1, 1, 0)
        );
    }

    #[test]
    fn cancellation_and_locked_rows_never_produce_proposals() {
        let mut locked = cue(1);
        locked.locked = true;
        let mut ask = |_: &str, _: bool| -> Result<String, String> { panic!("unexpected request") };
        let result = review_with(
            &[locked],
            &config(),
            &AtomicBool::new(true),
            |_| {},
            &mut ask,
            None,
        );
        assert!(result.is_err());
        assert_eq!(batches(&[], 1).len(), 0);
    }
    #[test]
    fn single_json_fence_with_prose_is_accepted_but_ambiguity_is_rejected() {
        let valid = "```json\n[{\"id\":1,\"risk\":\"low\"}]\n```\n\n**審核摘要：** 沒有問題。";
        assert_eq!(parse::<Vec<Screening>>(valid).unwrap().len(), 1);
        for suffix in ["\n```json\n[]\n```", "\n[{\"id\":2}]", "\n{}", "\ntrue"] {
            assert!(parse::<Vec<Screening>>(&format!("{valid}{suffix}")).is_none());
        }
        assert!(parse::<Vec<Screening>>("```json\n[invalid]\n```\n摘要").is_none());
        assert!(parse::<Vec<Screening>>(r#"[{"id":1,"risk":"low"}]"#).is_some());
    }

    #[test]
    fn failed_single_retry_hides_context_ids_and_rejects_extra_rows() {
        let cues = vec![cue(1), cue(2), cue(3)];
        for bad in [false, true] {
            let mut n = 0;
            let mut ask = |prompt: &str, _: bool| {
                n += 1;
                if n == 1 {
                    return Ok(r#"[{"id":2,"risk":"medium"}]"#.into());
                }
                assert!(prompt.contains(GUIDE_RETRY));
                let rows: Vec<serde_json::Value> =
                    serde_json::from_str(prompt.split_once("；字幕：").unwrap().1).unwrap();
                assert_eq!(rows[0]["id"], 2);
                assert!(rows[0]["context"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c.get("id").is_none()));
                Ok(if bad {
                    r#"[{"id":2,"translation":"你好。"},{"id":1,"translation":"錯"}]"#
                } else {
                    r#"[{"id":2,"translation":"你好。"}]"#
                }
                .into())
            };
            let out = review_failed_one_offline(
                &cues,
                2,
                &config(),
                &AtomicBool::new(false),
                |_| {},
                &mut ask,
            )
            .unwrap();
            assert_eq!(out.counts.failed, usize::from(bad));
            assert_eq!(out.routes.contains_key(&2), !bad);
        }
    }
    #[test]
    fn final_retry_accepts_one_object_or_one_row_only() {
        let cues = vec![cue(1), cue(2), cue(3)];
        for (risk, edit, failed) in [
            (
                r#"{"id":2,"risk":"medium"}"#,
                r#"{"id":2,"translation":"你好。"}"#,
                false,
            ),
            (
                r#"[{"id":2,"risk":"medium"}]"#,
                r#"[{"id":2,"translation":"你好。"}]"#,
                false,
            ),
            (r#"{"id":1,"risk":"medium"}"#, "", true),
            (
                r#"[{"id":2,"risk":"medium"},{"id":1,"risk":"low"}]"#,
                "",
                true,
            ),
            (
                r#"{"id":2,"risk":"medium"}"#,
                r#"{"id":1,"translation":"你好。"}"#,
                true,
            ),
            (
                r#"{"id":2,"risk":"medium"}"#,
                r#"[{"id":2,"translation":"你好。"},{"id":1,"translation":"你好。"}]"#,
                true,
            ),
        ] {
            let mut n = 0;
            let mut ask = |prompt: &str, _: bool| {
                n += 1;
                let header = prompt.split_once("字幕：").unwrap().0;
                assert!(header.starts_with("唯一目標 ID：2。"));
                if n == 1 {
                    assert!(header.contains(GUIDE_FINAL_RISK.trim_end_matches("字幕：")));
                    assert!(!header.contains("translation"));
                } else {
                    assert!(header.contains(GUIDE_FINAL_EDIT));
                    assert!(!header.contains("risk"));
                }
                let rows: Vec<serde_json::Value> =
                    serde_json::from_str(prompt.split_once("字幕：").unwrap().1).unwrap();
                assert!(rows[0]["context"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c.get("id").is_none()));
                Ok(if n == 1 { risk } else { edit }.into())
            };
            let out = review_failed_one_final_offline(
                &cues,
                2,
                &config(),
                &AtomicBool::new(false),
                |_| {},
                &mut ask,
            )
            .unwrap();
            assert_eq!(out.counts.failed, usize::from(failed), "{risk} {edit}");
        }
    }
    #[test]
    fn outcomes_serialize_stably_and_load_older_data() {
        let mut a = Outcome::default();
        let mut b = Outcome::default();
        for id in [1, 2, 3, 4] {
            a.routes.insert(id, "low".into());
        }
        for id in [4, 3, 2, 1] {
            b.routes.insert(id, "low".into());
        }
        assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
        let mut old = serde_json::to_value(&a).unwrap();
        old.as_object_mut().unwrap().remove("prechecks");
        assert!(serde_json::from_value::<Outcome>(old)
            .unwrap()
            .prechecks
            .is_empty());
    }
    #[test]
    fn batch_sizes_include_short_tail_and_long_rows() {
        let cues: Vec<_> = (1..=23).map(cue).collect();
        let groups = batches(&cues, 1);
        assert_eq!(
            groups.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![10, 10, 3]
        );
        let groups = batches(&cues, usize::MAX);
        assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), vec![20, 3]);
    }

    #[test]
    fn votes_require_both_orders_and_missing_edits_fail() {
        for (second, expected) in [("A", 1), ("B", 0), ("tie", 0)] {
            let mut step = 0;
            let mut ask = |_: &str, _: bool| {
                step += 1;
                Ok(match step {
                    1 => r#"[{"id":1,"risk":"medium"},{"id":2,"risk":"high"}]"#.to_owned(),
                    2 => r#"[{"id":1,"translation":"您好。"}]"#.to_owned(),
                    3 => r#"{"id":1,"better":"B"}"#.to_owned(),
                    4 => format!(r#"{{"id":1,"better":"{second}"}}"#),
                    5 => r#"{"id":99,"translation":"您好。"}"#.to_owned(),
                    _ => panic!("unexpected request"),
                })
            };
            let out = review_with(
                &[cue(1), cue(2)],
                &config(),
                &AtomicBool::new(false),
                |_| {},
                &mut ask,
                None,
            )
            .unwrap();
            assert_eq!(out.proposals.len(), expected);
            assert_eq!(
                (
                    out.counts.editing_total,
                    out.counts.editing_done,
                    out.counts.editing_active
                ),
                (2, 1, 0)
            );
            assert_eq!(
                (
                    out.counts.voting_total,
                    out.counts.voting_done,
                    out.counts.voting_active
                ),
                (1, 1, 0)
            );
            assert_eq!((out.counts.completed, out.counts.failed), (1, 1));
            assert_eq!(out.routes.get(&1).map(String::as_str), Some("medium"));
            assert!(!out.routes.contains_key(&2));
        }
    }

    #[test]
    fn bounded_runs_stop_before_requests() {
        let mut cfg = config();
        cfg.limits.run_token_limit = 1;
        let mut meter = Meter {
            prompt_tokens: 1,
            ..Default::default()
        };
        assert!(review_selected_meter(
            &[cue(1)],
            &HashSet::from([1]),
            &cfg,
            &AtomicBool::new(false),
            2,
            |_| {},
            &mut meter
        )
        .is_err());
    }

    #[test]
    fn selected_serial_and_failed_batch_retry() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        for fail_first in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!(
                "http://{}/v1/chat/completions",
                listener.local_addr().unwrap()
            );
            let server = std::thread::spawn(move || {
                let mut seen = Vec::new();
                for request_index in 0..(2 + usize::from(fail_first)) {
                    let (mut stream, _) = listener.accept().unwrap();
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                        .unwrap();
                    let mut data = Vec::new();
                    let mut buf = [0; 8192];
                    loop {
                        let n = stream.read(&mut buf).unwrap();
                        assert_ne!(n, 0);
                        data.extend_from_slice(&buf[..n]);
                        if let Some(end) = data.windows(4).position(|v| v == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&data[..end]).to_lowercase();
                            let len: usize = headers
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length: "))
                                .unwrap()
                                .parse()
                                .unwrap();
                            if data.len() >= end + 4 + len {
                                break;
                            }
                        }
                    }
                    let end = data.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
                    let request: serde_json::Value =
                        serde_json::from_slice(&data[end + 4..]).unwrap();
                    assert_eq!(request["chat_template_kwargs"]["enable_thinking"], false);
                    assert_eq!(
                        request
                            .get("reasoning_effort")
                            .and_then(|value| value.as_str()),
                        fail_first.then_some("none")
                    );
                    assert_eq!(request["temperature"], 0.7);
                    assert_eq!(request["top_p"], 0.8);
                    assert_eq!(request["presence_penalty"], -0.3);
                    assert_eq!(request["frequency_penalty"], 0.4);
                    let prompt = request["messages"][0]["content"].as_str().unwrap();
                    let rows: Vec<serde_json::Value> = serde_json::from_str(
                        prompt
                            .split_once("字幕：")
                            .unwrap()
                            .1
                            .split_once("\n只回 JSON")
                            .unwrap()
                            .0,
                    )
                    .unwrap();
                    seen.push(
                        rows.iter()
                            .map(|r| r["id"].as_u64().unwrap())
                            .collect::<Vec<_>>(),
                    );
                    if fail_first && request_index == 0 {
                        write!(stream, "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    } else {
                        let reply: Vec<_> = rows
                            .iter()
                            .map(|r| json!({"id":r["id"],"risk":"low"}))
                            .collect();
                        let body = json!({"choices":[{"message":{"content":serde_json::to_string(&reply).unwrap()}}],"usage":{"prompt_tokens":7,"completion_tokens":3}}).to_string();
                        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                    }
                }
                seen
            });
            let cues: Vec<_> = (1..=25)
                .map(|id| {
                    let mut c = cue(id);
                    c.start_ms = id as u64 * 6000;
                    c.end_ms = c.start_ms + 5000;
                    c
                })
                .collect();
            let targets: HashSet<_> = (1..=21).collect();
            let mut cfg = config();
            cfg.endpoint = endpoint;
            cfg.limits.tuning.thinking = fail_first.then_some(false);
            cfg.limits.tuning.top_p = Some(0.8);
            cfg.limits.tuning.presence_penalty = Some(1.0);
            cfg.limits.tuning.frequency_penalty = Some(0.4);
            cfg.limits.v11.story_tuning.temperature = Some(0.7);
            cfg.limits.v11.story_tuning.presence_penalty = Some(-0.3);
            let mut updates = Vec::new();
            let out = review_selected(&cues, &targets, &cfg, &AtomicBool::new(false), 1, |p| {
                updates.push(p.clone())
            })
            .unwrap();
            assert!(updates.iter().any(|p| p.low == 20 && p.low_done == 0));
            assert!(updates.iter().any(|p| p.low_done > 0 && p.low_done < 20));
            assert!(updates.iter().all(|p| p.completed <= 21 && p.low <= 21));
            assert!(updates
                .windows(2)
                .all(|pair| pair[0].completed <= pair[1].completed));
            let seen = server.join().unwrap();
            if fail_first {
                assert_eq!(seen[0], seen[1]);
            }
            assert_eq!(seen.last().unwrap(), &vec![21]);
            assert_eq!(
                (out.counts.total, out.counts.completed, out.counts.failed),
                (21, 21, 0)
            );
            assert!(!out.routes.contains_key(&22));
        }
    }

    #[test]
    fn parallel_batches_actually_overlap() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Barrier};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = std::thread::spawn(move || {
            let barrier = Arc::new(Barrier::new(2));
            let mut workers = vec![];
            for _index in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let barrier = Arc::clone(&barrier);
                workers.push(std::thread::spawn(move || {
                    stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
                    let mut data = Vec::new();
                    let mut buf = [0; 8192];
                    loop {
                        let n = stream.read(&mut buf).unwrap();
                        if n == 0 { break; }
                        data.extend_from_slice(&buf[..n]);
                        if let Some(end) = data.windows(4).position(|v| v == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&data[..end]).to_lowercase();
                            let len: usize = headers.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().parse().unwrap();
                            if data.len() >= end + 4 + len { break; }
                        }
                    }
                    let end = data.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
                    let request: serde_json::Value = serde_json::from_slice(&data[end + 4..]).unwrap();
                    let prompt = request["messages"][0]["content"].as_str().unwrap();
                    let rows: Vec<serde_json::Value> = serde_json::from_str(prompt.split_once("字幕：").unwrap().1.split_once("\n只回 JSON").unwrap().0).unwrap();
                    let reply: Vec<_> = rows.iter().map(|r| json!({"id":r["id"],"risk":"low"})).collect();
                    barrier.wait();
                    let body = json!({"choices":[{"message":{"content":serde_json::to_string(&reply).unwrap()}}],"usage":{"prompt_tokens":7,"completion_tokens":3}}).to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        let cues: Vec<_> = (1..=40)
            .map(|id| {
                let mut c = cue(id);
                c.start_ms = id as u64 * 6000;
                c.end_ms = c.start_ms + 5000;
                c
            })
            .collect();
        let mut cfg = config();
        cfg.endpoint = endpoint;
        let mut meter = Meter::default();
        let targets = cues.iter().map(|c| c.id).collect();
        let mut updates = Vec::new();
        let out = review_selected_meter(
            &cues,
            &targets,
            &cfg,
            &AtomicBool::new(false),
            2,
            |p| updates.push(p.clone()),
            &mut meter,
        )
        .unwrap();
        assert!(updates.iter().any(|p| p.low > 0 && p.completed < 40));
        assert!(updates.iter().all(|p| p.low <= 40 && p.completed <= 40));
        assert!(updates
            .windows(2)
            .all(|pair| pair[0].completed <= pair[1].completed));
        assert_eq!(
            (meter.prompt_tokens, meter.completion_tokens, meter.unknown),
            (14, 6, false)
        );
        server.join().unwrap();
        assert_eq!((out.counts.completed, out.counts.failed), (40, 0));
    }
}
