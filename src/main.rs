#![cfg_attr(windows, windows_subsystem = "windows")]

mod asr;
mod buddy;
mod dependencies;
mod gui_ass;
mod gui_cat;
mod gui_completion;
mod gui_edit;
mod gui_files;
mod gui_film;
mod gui_final_review;
mod gui_flow;
mod gui_input;
mod gui_studio;
use gui_flow::Flow;
mod gui_glossary;
mod gui_journey;
mod gui_models;
mod gui_pages;
mod gui_repair;
mod gui_review;
mod gui_settings;
mod gui_timer;
mod gui_transcript;
mod gui_trial;
mod gui_undo;
mod gui_update;
mod recovery;
mod review_playback;
mod transcript_semantic;
mod transcript_work;
mod update;
mod update_install;
mod update_rate;
mod video;

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Div, FocusHandle, Focusable,
    KeyDownEvent, Stateful, Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;
#[cfg(not(windows))]
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use std::{fs, io::Write, path::Path};
use subtitle_crew::model::{Mode, ModelTuning, Project};
use subtitle_crew::{engine, qa, srt};

fn advanced_preset(
    settings: &subtitle_crew::model::AdvancedSettings,
) -> subtitle_crew::model::AdvancedSettings {
    let mut preset = settings.clone();
    preset.source_language = None;
    preset
}

fn apply_advanced_preset(
    project: &mut Project,
    mut preset: subtitle_crew::model::AdvancedSettings,
) {
    preset.source_language = project.settings.advanced.source_language.clone();
    let was_smart =
        project.settings.advanced.review_v11 && project.settings.advanced.v11.quality == 0;
    project.settings.advanced = preset;
    migrate_v10_project(project);
    if !was_smart
        && project.settings.advanced.review_v11
        && project.settings.advanced.v11.quality == 0
        && project
            .cues
            .iter()
            .any(|cue| !cue.translation.trim().is_empty())
    {
        project.review_session.needs_resume = true;
    }
}

fn select_gui_review(project: &mut Project) {
    let changed_to_smart =
        !project.settings.advanced.review_v11 || project.settings.advanced.v11.quality > 0;
    project.settings.advanced.select_review(11);
    if changed_to_smart
        && project
            .cues
            .iter()
            .any(|cue| !cue.translation.trim().is_empty())
    {
        project.review_session.needs_resume = true;
    }
}

fn select_story_quality(project: &mut Project, quality: u8) {
    if quality == 0 && project.settings.advanced.review_v10 && !project.settings.advanced.review_v11
    {
        select_gui_review(project);
    } else {
        project.settings.advanced.v11.quality = quality;
    }
}

fn record_smart_suggestion(session: &mut qa::session::Session, result: qa::session::UnitResult) {
    session.units.retain(|unit| {
        unit.ids != result.ids || unit.prompt != result.prompt || unit.model != result.model
    });
    session.units.push(result);
}

/// 把模型審不出的句子標成待人工確認，並清掉這次已審成的舊失敗紀錄。
fn record_deferred_reviews(
    project: &mut Project,
    outcome: &subtitle_crew::smart::Outcome,
    review_model: &str,
) {
    project.review_session.units.retain(|unit| {
        unit.succeeded || !unit.ids.iter().all(|id| outcome.routes.contains_key(id))
    });
    let model = if review_model.is_empty() {
        project.settings.model.clone()
    } else {
        review_model.to_owned()
    };
    for id in &outcome.deferred {
        let prompt = review_prompt(project, *id, review_model).unwrap_or_default();
        project.review_session.record(qa::session::UnitResult {
            ids: vec![*id],
            prompt: qa::session::signature(&prompt),
            model: model.clone(),
            audit: vec![qa::ai::ReviewAudit {
                ids: vec![*id],
                stage: "review".into(),
                code: "invalid_response".into(),
            }],
            pending: vec![*id],
            succeeded: false,
            suggestions: vec![],
        });
    }
}

fn smart_review_ready_for_export(
    cues: &[subtitle_crew::model::Cue],
    outcome: &subtitle_crew::smart::Outcome,
) -> bool {
    if outcome.counts.failed != 0 || outcome.counts.completed != outcome.counts.total {
        return false;
    }
    let mut covered: std::collections::HashSet<_> = outcome.routes.keys().copied().collect();
    if outcome.deferred.iter().any(|id| !covered.insert(*id)) {
        return false;
    }
    covered.len() == outcome.counts.total
        && cues
            .iter()
            .filter(|cue| !cue.locked)
            .all(|cue| covered.remove(&cue.id))
        && covered.is_empty()
}

fn migrate_v10_project(project: &mut Project) {
    let settings = &mut project.settings.advanced;
    if settings.review_v10 && !settings.review_v11 && settings.v11.quality == 0 {
        settings.select_review(11);
        project.review_session.needs_resume = true;
    }
}

fn recover_video_source(project: &Project) -> Option<(String, Vec<video::Track>, usize)> {
    let path = project.video_path.as_ref()?;
    if !Path::new(path).is_file() {
        return None;
    }
    match project.video_track {
        Some(index) => {
            let tracks = video::tracks(Path::new(path)).ok()?;
            tracks
                .iter()
                .any(|track| track.index == index)
                .then(|| (path.clone(), tracks, index))
        }
        None => Some((path.clone(), Vec::new(), usize::MAX)),
    }
}

fn new_baseline(cues: &[subtitle_crew::model::Cue]) -> Option<Vec<subtitle_crew::model::Cue>> {
    #[cfg(test)]
    if std::env::var_os("SUBTRANS_JOURNEY_LEGACY").is_some() {
        return None;
    }
    Some(cues.to_vec())
}

fn new_gui_project() -> Project {
    let mut project = Project::default();
    let settings = &mut project.settings.advanced;
    settings.select_review(11);
    settings.enable_memory = true;
    settings.tuning.temperature = Some(0.2);
    settings.mode = Mode::Full;
    settings.translation_mode = Some(Mode::Standard);
    settings.max_batch_chars = 1100;
    settings.max_output_tokens = 4096;
    project.series = subtitle_crew::series::Series::new_project();
    project
}

const LOCAL_MODEL_QUERY: &str = "查詢本機模型";

#[derive(Default)]
struct TranslationTime {
    started: Option<Instant>,
    total: Option<Duration>,
    resume_review: bool,
}

enum JobPass {
    Translation,
    Review { continue_translation: bool },
}

impl TranslationTime {
    fn start(&mut self, now: Instant) -> bool {
        if self.started.is_some() {
            return false;
        }
        self.total.get_or_insert(Duration::ZERO);
        self.started = Some(now);
        true
    }

    fn stop(&mut self, now: Instant) {
        if let Some(start) = self.started.take() {
            *self.total.get_or_insert(Duration::ZERO) += now.duration_since(start);
        }
    }

    fn seconds(&self, now: Instant) -> Option<u64> {
        let elapsed = self.total?
            + self
                .started
                .map_or(Duration::ZERO, |start| now.duration_since(start));
        Some(elapsed.as_secs())
    }

    fn parts(seconds: u64) -> [u64; 3] {
        [seconds / 3600, seconds / 60 % 60, seconds % 60]
    }
}

struct Studio {
    ass_panel: Option<gui_ass::Panel>,
    flow: Flow,
    journey: gui_journey::Journey,
    file_loading: Option<gui_journey::FileLoading>,
    video_cancel: Option<Arc<AtomicBool>>,
    show_settings: bool,
    video_source: Option<(String, Vec<video::Track>, usize)>,
    audio_import: Option<gui_files::AudioImport>,
    transcript: Option<gui_transcript::Panel>,
    transcript_check: Option<Arc<AtomicBool>>,
    original_path: Option<String>,
    saved_project: Option<String>,
    recovery: recovery::State,
    progress_file: Option<(std::path::PathBuf, Vec<u8>)>,
    series_panel: gui_glossary::SeriesPanel,
    draft_prompt: bool,
    final_review: Option<gui_final_review::FinalReview>,
    final_resume: Option<gui_final_review::ReviewResume>,
    critic_cache: Arc<Mutex<std::collections::HashMap<String, String>>>,
    track_menu: bool,
    output_path: Option<String>,
    preview_frame: Option<Arc<gpui::Image>>,
    preview_cache: gui_studio::PreviewCache,
    show_preview: bool,
    show_flow_details: bool,
    #[cfg(test)]
    last_smoke_stage: Option<&'static str>,
    lookup: gui_film::Lookup,
    focus: FocusHandle,
    dependency_status: Option<String>,
    dependency_running: bool,
    updater: gui_update::State,
    models: gui_models::State,
    trial: Option<gui_trial::Panel>,
    model_checks: usize,
    project: Project,
    selected: usize,
    show_tools: bool,
    show_modes: bool,
    show_tuning: bool,
    settings_tip: Option<&'static str>,
    settings_local_notice: Option<(u64, String)>,
    show_v11_changes: bool,
    no_file: bool,
    file_title: String,
    filter: bool,
    issue_filter: bool,
    quality_cache: qa::cache::Cache,
    quality_report: Option<(u64, qa::Report)>,
    issue_cache: Option<(u64, std::collections::HashSet<usize>)>,
    history: gui_undo::History,
    status: String,
    revision: u64,
    mode: Mode,
    job_mode: Option<Arc<Mutex<Mode>>>,
    cancel: Option<Arc<AtomicBool>>,
    translation_time: TranslationTime,
    starting: bool,
    job_error: bool,
    suggestions: Vec<qa::ai::Suggestion>,
    suggestion_prompts: std::collections::HashMap<usize, String>,
    review_model: String,
    inline_editor: Option<gui_edit::Editor>,
    repair_active: Vec<usize>,
    repair_context: Option<usize>,
}

fn resume_smart_only(local: bool, has_resume: bool, cues: &[subtitle_crew::model::Cue]) -> bool {
    !local
        && has_resume
        && !cues.is_empty()
        && cues.iter().all(|cue| !cue.translation.trim().is_empty())
}

fn repair_targets(project: &Project, only: Option<usize>, editing: Option<usize>) -> Vec<usize> {
    project
        .cues
        .iter()
        .filter(|cue| {
            !cue.locked
                && cue.translation.trim().is_empty()
                && project.repair_ids.contains(&cue.id)
                && only.is_none_or(|id| id == cue.id)
                && editing != Some(cue.id)
        })
        .map(|cue| cue.id)
        .collect()
}

fn workbench_start_label(count: usize, pending: usize, has_resume: bool) -> &'static str {
    if has_resume && count > 0 && pending == 0 {
        "2 接續審校"
    } else if pending > 0 && pending < count {
        "2 只補未翻句"
    } else {
        "2 翻成繁中  →"
    }
}

fn v11_tuning(options: &subtitle_crew::v11::Options, role: usize) -> &ModelTuning {
    match role {
        0 => &options.story_tuning,
        1 => &options.editor_tuning,
        _ => &options.judge_tuning,
    }
}

fn v11_tuning_mut(options: &mut subtitle_crew::v11::Options, role: usize) -> &mut ModelTuning {
    match role {
        0 => &mut options.story_tuning,
        1 => &mut options.editor_tuning,
        _ => &mut options.judge_tuning,
    }
}

fn apply_job_result(
    project: &mut Project,
    versions: &mut std::collections::HashMap<usize, u64>,
    id: usize,
    translation: String,
    source_version: Option<u64>,
    cancelled: bool,
) -> bool {
    if cancelled {
        return false;
    }
    let Some(version) = versions.get(&id).copied() else {
        return false;
    };
    let first_draft = project
        .cues
        .iter()
        .find(|cue| cue.id == id)
        .is_some_and(|cue| cue.translation.trim().is_empty());
    if source_version.is_some_and(|source| source != version.saturating_add(1))
        || !engine::apply_translation(project, id, version, translation)
    {
        versions.remove(&id);
        return false;
    }
    if let Some(cue) = project.cues.iter().find(|cue| cue.id == id) {
        versions.insert(id, cue.version);
        if first_draft {
            project
                .initial_drafts
                .entry(id)
                .or_insert_with(|| cue.translation.clone());
        }
    }
    true
}

fn can_restore_v11(project: &Project, index: usize) -> bool {
    let Some(record) = project.v11.records.get(index) else {
        return false;
    };
    let Some(cue) = project.cues.iter().find(|cue| cue.id == record.id) else {
        return false;
    };
    if record.outcome != "採用" || cue.locked || cue.translation != record.proposed {
        return false;
    }
    let later: Vec<_> = project.v11.records[index + 1..]
        .iter()
        .filter(|item| item.id == record.id && (item.outcome == "採用" || item.outcome == "已還原"))
        .collect();
    if later.iter().any(|item| item.outcome != "已還原") {
        return false;
    }
    let mut history = project
        .history
        .iter()
        .rev()
        .filter(|edit| edit.cue_id == cue.id);
    let mut version = cue.version;
    let expected = later
        .iter()
        .map(|item| (&item.proposed, &item.original))
        .chain(
            later
                .iter()
                .rev()
                .map(|item| (&item.original, &item.proposed)),
        )
        .chain(std::iter::once((&record.original, &record.proposed)));
    for (previous, replacement) in expected {
        let Some(edit) = history.next() else {
            return false;
        };
        if edit.version.checked_add(1) != Some(version)
            || &edit.previous != previous
            || &edit.replacement != replacement
        {
            return false;
        }
        version = edit.version;
    }
    true
}

fn restore_v11(project: &mut Project, index: usize) -> bool {
    let Some(record) = project.v11.records.get(index).cloned() else {
        return false;
    };
    if !can_restore_v11(project, index) {
        return false;
    }
    let Some(version) = project
        .cues
        .iter()
        .find(|cue| cue.id == record.id)
        .map(|cue| cue.version)
    else {
        return false;
    };
    if !engine::apply_translation(project, record.id, version, record.original) {
        return false;
    }
    project.series.manual_cues.insert(record.id);
    project.v11.records[index].outcome = "已還原".into();
    project.v11.applied = project.v11.applied.saturating_sub(1);
    true
}

fn set_chinese_punctuation(project: &mut Project, busy: bool, enabled: bool) -> bool {
    if busy || project.settings.advanced.postprocess.chinese_punctuation == enabled {
        return false;
    }
    project.settings.advanced.postprocess.chinese_punctuation = enabled;
    true
}

fn select_v11_depth(
    project: &mut Project,
    deep: bool,
    independent: bool,
    ranked: bool,
    semantic: bool,
) -> bool {
    if project.settings.advanced.v11.quality == 0
        || (
            project.settings.advanced.v11.deep,
            project.settings.advanced.v11.independent,
            project.settings.advanced.v11.ranked,
            project.settings.advanced.v11.semantic,
        ) == (deep, independent, ranked, semantic)
    {
        return false;
    }
    project.settings.advanced.v11.deep = deep;
    project.settings.advanced.v11.independent = independent;
    project.settings.advanced.v11.ranked = ranked;
    project.settings.advanced.v11.semantic = semantic;
    project.v11.complete = false;
    true
}

const LOCAL_ENDPOINT: &str = subtitle_crew::hybrid::LOCAL_ENDPOINT;

fn hybrid_endpoint_allowed(hybrid: bool, review_only: bool, endpoint: &str) -> bool {
    !hybrid || review_only || endpoint == LOCAL_ENDPOINT
}
const LOCAL_MODEL: &str = "qwen4-35b-a3b-gsq-rco-q4_k_s";
const LEGACY_LOCAL_MODEL: &str = "qwen4-35b-a3b-ud-q6_k_xl";

fn may_update_local_model(endpoint: &str, model: &str) -> bool {
    endpoint == LOCAL_ENDPOINT && model == LOCAL_MODEL
}

fn next_step(no_file: bool, count: usize, pending: usize) -> &'static str {
    if no_file || count == 0 {
        "import"
    } else if pending > 0 {
        "start_main"
    } else {
        "export"
    }
}

fn write_new(path: &str, data: impl AsRef<[u8]>) -> Result<(), String> {
    recovery::write_output(Path::new(path), data.as_ref())
}

fn project_result_current(action: &str, started: u64, current: u64, busy: bool) -> bool {
    started == current
        && !(busy
            && matches!(
                action,
                "video" | "track" | "series_in" | "glossary" | "edit_names"
            ))
}

fn project_changed(project: &Project, saved: Option<&str>) -> bool {
    serde_json::to_string(project).ok().as_deref() != saved
}

fn save_progress(
    path: &str,
    original: Option<&str>,
    project: &Project,
    current: Option<&(std::path::PathBuf, Vec<u8>)>,
) -> Result<(std::path::PathBuf, Vec<u8>), String> {
    if original.into_iter().chain(project.original_path.as_deref()).chain(project.video_path.as_deref()).any(|source| {
        path == source || matches!((fs::canonicalize(path), fs::canonicalize(source)), (Ok(a), Ok(b)) if a == b)
    }) {
        return Err("不能覆寫原始字幕或影片，請選擇其他位置".into());
    }
    let path = Path::new(path);
    let target = path.canonicalize().ok();
    let expected = current
        .filter(|(file, _)| Some(file) == target.as_ref())
        .map(|(_, snapshot)| snapshot.as_slice());
    let snapshot = serde_json::to_vec_pretty(project).map_err(|error| error.to_string())?;
    recovery::output_space(path, snapshot.len())?;
    engine::save_checked(path, project, expected, false)?;
    Ok((
        path.canonicalize().unwrap_or_else(|_| path.to_owned()),
        snapshot,
    ))
}

fn quality(project: &Project) -> qa::Report {
    qa::cache::Cache::default().refresh(
        &project.cues,
        &qa::terms::retained_terms(&project.cues, &project.settings.advanced.terms),
        &project.settings.advanced.qa_options,
    )
}

fn decorate_review_prompt(
    prompt: &str,
    model: &str,
    endpoint: &str,
    tuning: &subtitle_crew::model::ModelTuning,
) -> String {
    format!(
        "{}\n模型：{}\n服務：{}{}",
        prompt,
        model,
        endpoint,
        tuning.signature()
    )
}

fn review_prompt(project: &Project, id: usize, model: &str) -> Option<String> {
    let terms = qa::terms::retained_terms(&project.cues, &project.settings.advanced.terms);
    review_prompt_with_terms(project, id, model, &terms)
}

fn review_prompt_with_terms(
    project: &Project,
    id: usize,
    model: &str,
    terms: &[qa::Term],
) -> Option<String> {
    let model = if model.is_empty() {
        &project.settings.model
    } else {
        model
    };
    let units = qa::review_units(&project.cues);
    let index = units.iter().position(|unit| unit.contains(&id))?;
    let chars = serde_json::to_string(&project.settings.advanced.characters).ok()?;
    qa::ai::prompt(&project.cues, &units, index, terms, &chars)
        .ok()
        .map(|prompt| {
            let prompt = if project.settings.advanced.review_v5 {
                engine::review_signature_prompt(
                    &prompt,
                    &project.cues,
                    &units[index],
                    terms,
                    project.settings.advanced.review_v6,
                ) + &if project.settings.advanced.review_v11 {
                    "\nreview_v11".to_owned()
                } else if project.settings.advanced.review_v10 {
                    engine::review_v10_signature(&project.cues, &units[index])
                } else if project.settings.advanced.review_v9 {
                    "\nreview_v9".to_owned()
                } else if project.settings.advanced.review_v8 {
                    "\nreview_v8".to_owned()
                } else if project.settings.advanced.review_v7 {
                    "
review_v7"
                        .to_owned()
                } else {
                    "".to_owned()
                }
            } else {
                prompt
            };
            decorate_review_prompt(
                &prompt,
                model,
                &project.settings.endpoint,
                &project.settings.advanced.tuning,
            )
        })
}

fn preserve_unresolved(project: &mut Project, unit: &qa::session::UnitResult, model: &str) {
    if !project.settings.advanced.review_v6 || (unit.succeeded && unit.pending.is_empty()) {
        return;
    }
    let prompt = unit
        .ids
        .first()
        .and_then(|id| review_prompt(project, *id, model));
    if let Some(prompt) = prompt {
        if let Some(saved) = project
            .review_session
            .units
            .iter_mut()
            .find(|saved| saved.ids == unit.ids)
        {
            saved.prompt = qa::session::signature(&prompt);
            saved.suggestions.clear();
        }
    }
}

fn export_translation(project: &Project) -> Result<String, String> {
    let output = srt::export(&subtitle_crew::final_review::render(project)?, true);
    if output.is_empty() {
        return Err("目前沒有可輸出的譯文".into());
    }
    Ok(output)
}

fn complete_export(project: &Project, text: &str) -> bool {
    project.original_baseline.as_ref().is_none_or(|base| {
        subtitle_crew::final_review::validate_baseline(base, &project.cues).is_ok()
    }) && srt::parse(text).is_ok_and(|cues| {
        !cues.is_empty()
            && cues.len() == project.cues.len()
            && cues.iter().zip(&project.cues).all(|(exported, cue)| {
                (exported.id, exported.start_ms, exported.end_ms)
                    == (cue.id, cue.start_ms, cue.end_ms)
                    && !exported.original.trim().is_empty()
            })
    })
}

fn stage_v5(project: &Project, suggestions: &[qa::ai::Suggestion]) -> Option<Project> {
    let mut staged = project.clone();
    let terms = qa::terms::retained_terms(&project.cues, &project.settings.advanced.terms);
    for item in suggestions {
        let version = staged
            .cues
            .iter()
            .find(|cue| cue.id == item.cue_id)?
            .version;
        let (cues, replacement, guard_terms, characters) = if project.settings.advanced.review_v6 {
            (
                qa::v6::normalize_cues(&staged.cues).ok()?,
                subtitle_crew::opencc::to_tw(&item.replacement).ok()?,
                qa::v6::normalize_terms(&terms).ok()?,
                qa::v6::normalize_characters(&staged.settings.advanced.characters).ok()?,
            )
        } else {
            (
                staged.cues.clone(),
                item.replacement.clone(),
                terms.clone(),
                staged.settings.advanced.characters.clone(),
            )
        };
        if qa::guard::validate(&cues, item.cue_id, &replacement, &guard_terms, &characters).is_err()
            || !engine::apply_translation(
                &mut staged,
                item.cue_id,
                version,
                item.replacement.clone(),
            )
        {
            return None;
        }
    }
    let (before_cues, after_cues, guard_terms) = if project.settings.advanced.review_v6 {
        (
            qa::v6::normalize_cues(&project.cues).ok()?,
            qa::v6::normalize_cues(&staged.cues).ok()?,
            qa::v6::normalize_terms(&terms).ok()?,
        )
    } else {
        (project.cues.clone(), staged.cues.clone(), terms)
    };
    let before = qa::guard::alignment(&before_cues, &guard_terms);
    if qa::guard::alignment(&after_cues, &guard_terms)
        .iter()
        .any(|finding| {
            !before
                .iter()
                .any(|old| old.cue_id == finding.cue_id && old.code == finding.code)
        })
    {
        return None;
    }
    Some(staged)
}

#[cfg(windows)]
const UI_FONT: &str = "Microsoft JhengHei UI";
#[cfg(not(windows))]
const UI_FONT: &str = "Noto Sans CJK TC";

#[cfg(not(windows))]
fn dialog(args: &[&str]) -> Option<String> {
    let result = Command::new("zenity").args(args).output().ok()?;
    if !result.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&result.stdout)
            .trim_end_matches(['\n', '\r'])
            .to_string(),
    )
}

#[cfg(windows)]
fn dialog(args: &[&str]) -> Option<String> {
    let title = args.iter().find_map(|arg| arg.strip_prefix("--title="))?;
    let kind = if args.contains(&"--password") {
        "password"
    } else if args.contains(&"--save") {
        "save"
    } else {
        "open"
    };
    let filename = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--filename="))
        .unwrap_or_default();
    #[cfg(test)]
    let fixture = std::env::var("SUBTRANS_WINDOWS_GUI_FILE").ok();
    #[cfg(test)]
    let filename = if windows_gui_smoke() && kind == "open" {
        eprintln!("SMOKE_WINDOWS_PICKER");
        fixture.as_deref().expect("missing synthetic input")
    } else {
        filename
    };
    windows_dialog(kind, title, &[("SUBTRANS_DIALOG_FILENAME", filename)])
}

#[cfg(windows)]
fn windows_dialog(kind: &str, title: &str, fields: &[(&str, &str)]) -> Option<String> {
    let executable = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    // Keep paths and labels out of the command so PowerShell treats them as data.
    let script = r"
        $ErrorActionPreference = 'Stop'
        Add-Type -AssemblyName System.Windows.Forms
        [Windows.Forms.Application]::EnableVisualStyles()
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $kind = $env:SUBTRANS_DIALOG_KIND
        if ($kind -eq 'open' -or $kind -eq 'save') {
            $picker = if ($kind -eq 'save') {
                $save = [Windows.Forms.SaveFileDialog]::new()
                $save.OverwritePrompt = $env:SUBTRANS_DIALOG_TITLE -eq '儲存專案'
                $save
            } else {
                [Windows.Forms.OpenFileDialog]::new()
            }
            $picker.Title = $env:SUBTRANS_DIALOG_TITLE
            $picker.FileName = $env:SUBTRANS_DIALOG_FILENAME
            if ($picker.ShowDialog() -ne 'OK') { exit 1 }
            [Console]::Write($picker.FileName)
            exit 0
        }

        $form = [Windows.Forms.Form]::new()
        $form.Text = $env:SUBTRANS_DIALOG_TITLE
        $form.Font = [Drawing.SystemFonts]::MessageBoxFont
        $form.AutoSize = $true
        $form.AutoSizeMode = 'GrowAndShrink'
        $form.StartPosition = 'CenterScreen'
        $form.FormBorderStyle = 'FixedDialog'
        $form.MaximizeBox = $false
        $form.MinimizeBox = $false
        $form.TopMost = $true
        $body = [Windows.Forms.FlowLayoutPanel]::new()
        $body.FlowDirection = 'TopDown'
        $body.WrapContents = $false
        $body.AutoSize = $true
        $body.Padding = [Windows.Forms.Padding]::new(12)
        $form.Controls.Add($body)

        $buttons = [Windows.Forms.FlowLayoutPanel]::new()
        $buttons.WrapContents = $false
        $buttons.AutoSize = $true
        $ok = [Windows.Forms.Button]::new()
        $ok.AutoSize = $true
        $ok.DialogResult = 'OK'
        $buttons.Controls.Add($ok)
        $cancel = [Windows.Forms.Button]::new()
        $cancel.Text = '取消'
        $cancel.AutoSize = $true
        $cancel.DialogResult = 'Cancel'
        $form.CancelButton = $cancel

        if ($kind -eq 'password') {
            $key = [Windows.Forms.TextBox]::new()
            $key.AccessibleName = $env:SUBTRANS_DIALOG_TITLE
            $key.Width = 300
            $key.UseSystemPasswordChar = $true
            $ok.Text = '確定'
            $body.Controls.Add($key)
            $form.AcceptButton = $ok
        } else {
            $question = [Windows.Forms.Label]::new()
            $question.AutoSize = $true
            $question.Text = $env:SUBTRANS_DIALOG_QUESTION
            $body.Controls.Add($question)
            $ok.Text = $env:SUBTRANS_DIALOG_SAVE
            $discard = [Windows.Forms.Button]::new()
            $discard.AutoSize = $true
            $discard.Text = $env:SUBTRANS_DIALOG_DISCARD
            $discard.DialogResult = 'No'
            $buttons.Controls.Add($discard)
            $form.AcceptButton = $cancel
        }
        $buttons.Controls.Add($cancel)
        $body.Controls.Add($buttons)
        $form.ActiveControl = if ($kind -eq 'password') { $key } else { $cancel }
        switch ($form.ShowDialog()) {
            'OK' {
                if ($kind -eq 'password') { [Console]::Write($key.Text) }
                else { [Console]::Write('save') }
                exit 0
            }
            'No' { [Console]::Write('discard'); exit 0 }
            default { exit 1 }
        }
    ";
    let result = dependencies::command(executable)
        .args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", script])
        .env("SUBTRANS_DIALOG_KIND", kind)
        .env("SUBTRANS_DIALOG_TITLE", title)
        .envs(fields.iter().copied())
        .output()
        .ok()?;
    if result.status.success() {
        String::from_utf8(result.stdout).ok()
    } else {
        None
    }
}

fn should_save_changes(closing: bool) -> Option<bool> {
    let title = "尚未儲存的變更";
    let (question, save, discard) = if closing {
        ("關閉前要儲存目前進度嗎？", "儲存並關閉", "捨棄變更並關閉")
    } else {
        ("更換前要儲存目前進度嗎？", "儲存並更換", "捨棄變更")
    };
    #[cfg(not(windows))]
    {
        let output = Command::new("zenity")
            .args([
                "--question",
                &format!("--title={title}"),
                &format!("--text={question}"),
                &format!("--ok-label={save}"),
                "--cancel-label=取消",
                &format!("--extra-button={discard}"),
            ])
            .output()
            .ok()?;
        if String::from_utf8_lossy(&output.stdout).trim() == discard {
            Some(false)
        } else {
            output.status.success().then_some(true)
        }
    }
    #[cfg(windows)]
    match windows_dialog(
        "confirm",
        title,
        &[
            ("SUBTRANS_DIALOG_QUESTION", question),
            ("SUBTRANS_DIALOG_SAVE", save),
            ("SUBTRANS_DIALOG_DISCARD", discard),
        ],
    )?
    .as_str()
    {
        "save" => Some(true),
        "discard" => Some(false),
        _ => None,
    }
}

fn short_title(text: &str) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(32).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

// GPUI displays square pixels, so bake the video's display ratio into the PNG.
const PREVIEW_SCALE: &str = "scale='round(960*min(1,dar))':'round(960*min(1,1/dar))',setsar=1";

fn video_title(path: &Path, track: &video::Track) -> String {
    format!(
        "{} · 軌 {}：{}",
        short_title(&path.file_name().unwrap_or_default().to_string_lossy()),
        track.index,
        short_title(&track.label)
    )
}

impl Studio {
    fn check_dependencies(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if std::env::var_os("SUBTRANS_SMOKE_ENDPOINT").is_some() {
            return;
        }
        if self.dependency_running {
            return;
        }
        self.dependency_running = true;
        self.dependency_status = Some("正在檢查所需套件…".into());
        cx.notify();
        let check = cx
            .background_executor()
            .spawn(async { dependencies::missing() });
        cx.spawn(async move |this, cx| {
            let missing = check.await;
            if missing.is_empty() {
                this.update(cx, |this, cx| {
                    this.dependency_running = false;
                    this.dependency_status = None;
                    cx.notify();
                })
                .ok();
                return;
            }
            #[cfg(windows)]
            this.update(cx, |this, cx| {
                this.dependency_running = false;
                this.dependency_status = Some(format!(
                    "找不到或無法執行 {}。請重新安裝字幕小隊，再重新檢查。",
                    missing.join("、")
                ));
                cx.notify();
            })
            .ok();
            #[cfg(not(windows))]
            {
                let install = this.update(cx, |this, cx| {
                    this.dependency_status = Some(format!(
                        "正在補齊 {}，請在系統視窗授權…",
                        missing.join("、")
                    ));
                    cx.notify();
                    cx.background_executor()
                        .spawn(async move { dependencies::install(&missing) })
                });
                if let Ok(install) = install {
                    let result = install.await;
                    this.update(cx, |this, cx| {
                        this.dependency_running = false;
                        this.dependency_status =
                            result.err().map(|error| format!("套件安裝未完成：{error}"));
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    fn dependency_notice(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .text_sm()
            .text_color(rgb(0xa65e16))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(self.dependency_status.clone().unwrap_or_default()),
            )
            .when(
                !self.dependency_running && self.dependency_status.is_some(),
                |notice| {
                    notice.child(
                        div()
                            .id("retry_dependencies")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xad452a))
                            .text_color(rgb(0xfffdf9))
                            .child(if cfg!(windows) {
                                "重新檢查"
                            } else {
                                "重試安裝"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.check_dependencies(cx))),
                    )
                },
            )
    }

    fn decide_v5(&mut self, accept: bool) {
        let Some(id) = self.project.cues.get(self.selected).map(|cue| cue.id) else {
            return;
        };
        let Some(unit) = self
            .project
            .review_session
            .units
            .iter()
            .find(|unit| {
                (unit.succeeded || self.project.settings.advanced.review_v6)
                    && unit.suggestions.iter().any(|item| item.cue_id == id)
            })
            .cloned()
        else {
            self.status = "建議已過期，請重新審校".into();
            return;
        };
        if self.cancel.is_some()
            || self.starting
            || unit.ids.iter().any(|id| {
                self.project
                    .cues
                    .iter()
                    .find(|cue| cue.id == *id)
                    .is_none_or(|cue| cue.locked)
            })
            || unit.suggestions.iter().any(|item| {
                let current = review_prompt(&self.project, item.cue_id, &self.review_model);
                current.as_ref() != self.suggestion_prompts.get(&item.cue_id)
                    || !self
                        .suggestions
                        .iter()
                        .any(|active| active.cue_id == item.cue_id)
                    || self
                        .project
                        .cues
                        .iter()
                        .find(|cue| cue.id == item.cue_id)
                        .is_none_or(|cue| cue.locked)
            })
        {
            self.status = "建議已過期或字幕已鎖定，請重新審校".into();
            return;
        }
        let mut staged = if accept {
            match stage_v5(&self.project, &unit.suggestions) {
                Some(staged) => staged,
                None => {
                    self.status = "整組建議未通過檢查，原譯已保留".into();
                    return;
                }
            }
        } else {
            self.project.clone()
        };
        let previous = self.project.clone();
        let decision = if accept {
            qa::decision::Decision::Accepted
        } else {
            qa::decision::Decision::Rejected
        };
        for item in &unit.suggestions {
            if accept {
                staged.series.manual_cues.insert(item.cue_id);
            }
            staged.review_session.decide(
                item.clone(),
                unit.prompt.clone(),
                unit.model.clone(),
                decision.clone(),
            );
        }
        self.project = staged;
        self.preview_cache.invalidate();
        preserve_unresolved(&mut self.project, &unit, &self.review_model);
        self.record_change(
            &previous,
            if accept {
                "採用整組建議"
            } else {
                "保留整組原譯"
            },
        );
        self.restore_review();
        self.revision += 1;
        self.status = if accept {
            "已採用整組建議"
        } else {
            "已保留整組原譯"
        }
        .into();
    }

    fn current_tuning(&self) -> &ModelTuning {
        self.trial
            .as_ref()
            .and_then(gui_trial::Panel::tuning)
            .or_else(|| self.inline_editor.as_ref().and_then(|e| e.tuning.as_ref()))
            .unwrap_or(&self.project.settings.advanced.tuning)
    }

    fn change_tuning(
        &mut self,
        change: impl FnOnce(&mut subtitle_crew::model::ModelTuning),
    ) -> bool {
        if self.cancel.is_some() || self.starting {
            return false;
        }
        let mut tuning = self.current_tuning().clone();
        change(&mut tuning);
        if &tuning == self.current_tuning() || tuning.validate().is_err() {
            return false;
        }
        if let Some(panel) = &mut self.trial {
            return panel.replace_tuning(tuning);
        }
        if let Some(draft) = self.inline_editor.as_mut().and_then(|e| e.tuning.as_mut()) {
            *draft = tuning;
            #[cfg(test)]
            if smoke_endpoint().is_some() {
                eprintln!("SMOKE_TUNING_DRAFT {draft:?}");
            }
            return true;
        }
        let previous = self.project.clone();
        self.project.settings.advanced.tuning = tuning;
        self.record_change(&previous, "修改模型參數");
        self.revision += 1;
        self.restore_review();
        true
    }

    #[cfg(not(test))]
    fn detect_local_model(&mut self, cx: &mut Context<Self>) {
        self.model_checks += 1;
        self.status = "正在確認本機模型".into();
        let revision = self.revision;
        let work = cx
            .background_executor()
            .spawn(async move { subtitle_crew::film::local_model() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.model_checks -= 1;
                if this.revision != revision
                    || this.transcript.is_some()
                    || this.cancel.is_some()
                    || this.starting
                    || !may_update_local_model(
                        &this.project.settings.endpoint,
                        &this.project.settings.model,
                    )
                {
                    return;
                }
                match result {
                    Ok(model) => {
                        let clean = this.saved_project.as_ref()
                            == serde_json::to_string(&this.project).ok().as_ref();
                        this.project.settings.model = model.clone();
                        if clean {
                            this.saved_project = serde_json::to_string(&this.project).ok();
                        }
                        this.status = format!("已接上本機模型：{model}");
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn restore_review(&mut self) {
        self.review_model = self.project.settings.advanced.review_model.clone();
        if self.project.settings.endpoint.is_empty()
            && (self.project.settings.model.is_empty()
                || self.project.settings.model == LOCAL_MODEL
                || self.project.settings.model == LEGACY_LOCAL_MODEL)
        {
            self.project.settings.endpoint = LOCAL_ENDPOINT.into();
            if self.project.settings.model.is_empty() {
                self.project.settings.model = LOCAL_MODEL.into();
            }
        }
        self.suggestions.clear();
        self.suggestion_prompts.clear();
        let model = if self.review_model.is_empty() {
            &self.project.settings.model
        } else {
            &self.review_model
        };
        let terms =
            qa::terms::retained_terms(&self.project.cues, &self.project.settings.advanced.terms);
        for unit in &self.project.review_session.units {
            if self.project.settings.advanced.review_v5
                && unit.ids.iter().any(|id| {
                    self.project
                        .cues
                        .iter()
                        .find(|cue| cue.id == *id)
                        .is_none_or(|cue| cue.locked)
                })
            {
                continue;
            }
            for suggestion in &unit.suggestions {
                if let Some(prompt) = review_prompt_with_terms(
                    &self.project,
                    suggestion.cue_id,
                    &self.review_model,
                    &terms,
                ) {
                    let signature = qa::session::signature(&prompt);
                    if unit.model == *model
                        && unit.prompt == signature
                        && !self.project.review_session.history.iter().enumerate().any(
                            |(index, decision)| {
                                !self.project.review_session.superseded.contains(&index)
                                    && decision.cue_id == suggestion.cue_id
                                    && decision.prompt == signature
                                    && decision.model == *model
                            },
                        )
                    {
                        self.suggestion_prompts.insert(suggestion.cue_id, prompt);
                        self.suggestions.push(suggestion.clone());
                    }
                }
            }
        }
    }
    fn offer_corrected_translation(&self) -> bool {
        self.project.transcript.as_ref().is_some_and(|t| {
            t.lines
                .iter()
                .zip(&self.project.cues)
                .any(|(line, cue)| line.text != cue.original)
        }) && transcript_work::can_translate_transcript(&self.project)
    }

    fn start_from_source(&mut self, cx: &mut Context<Self>) {
        if self.offer_corrected_translation() {
            self.translate_transcript(cx);
        } else {
            self.start(false, cx);
        }
    }

    fn start(&mut self, local: bool, cx: &mut Context<Self>) {
        if !self.project.repair_ids.is_empty() {
            if self.repair_ready() && !local {
                self.repair_continue(false, cx);
                return;
            }
            let only = if local {
                let Some(cue) = self.project.cues.get(self.selected) else {
                    return;
                };
                Some(cue.id)
            } else {
                None
            };
            self.repair_retry(only, cx);
            return;
        }
        let review_only = resume_smart_only(
            local,
            self.project.smart_checkpoint.is_some(),
            &self.project.cues,
        );
        self.start_job(local, review_only, cx);
    }

    fn start_job(&mut self, local: bool, review_only: bool, cx: &mut Context<Self>) {
        let pass = if !review_only {
            JobPass::Translation
        } else {
            JobPass::Review {
                continue_translation: self.translation_time.resume_review,
            }
        };
        self.start_job_excluding(local, pass, vec![], None, false, cx);
    }

    fn start_translation_clock(&mut self, cx: &mut Context<Self>) {
        let started = Instant::now();
        if self.translation_time.start(started) {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let active = this
                    .update(cx, |this, cx| {
                        let active = this.translation_time.started == Some(started);
                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .unwrap_or(false);
                if !active {
                    break;
                }
            })
            .detach();
        }
    }

    fn cancel_job(&mut self) {
        if let Some(cancel) = &self.cancel {
            self.translation_time.stop(Instant::now());
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn repair_ready(&self) -> bool {
        !self.project.repair_ids.is_empty()
            && self
                .project
                .cues
                .iter()
                .all(|cue| cue.locked || !cue.translation.trim().is_empty())
    }

    fn repair_retry(&mut self, only: Option<usize>, cx: &mut Context<Self>) {
        let ids = repair_targets(&self.project, only, self.repair_editor_target());
        if !ids.is_empty() {
            self.start_job_excluding(false, JobPass::Translation, vec![], Some(ids), false, cx);
        }
    }

    fn repair_continue(&mut self, export: bool, cx: &mut Context<Self>) {
        if self.cancel.is_none() && !self.starting && self.repair_ready() {
            self.start_full_review_with_export(
                false,
                export,
                self.translation_time.total.is_some(),
                cx,
            );
        }
    }

    fn begin_repair_review(&mut self) {
        if self.project.repair_ids.is_empty() {
            return;
        }
        self.project.repair_ids.clear();
        self.project.translation_options.clear();
        self.repair_context = None;
        self.flow.review_restart_needed = true;
        self.project.review_session.needs_resume = true;
        self.revision += 1;
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_REPAIR_CONTINUE");
        }
    }

    fn restore_repair(&mut self) {
        self.repair_active.clear();
        self.repair_context = None;
        self.update_repair_ids();
        if !self.project.repair_ids.is_empty() {
            self.flow.start_station(2);
        }
    }

    fn update_repair_ids(&mut self) {
        let ids = std::mem::take(&mut self.project.repair_ids);
        if !ids.is_empty() {
            let ids: std::collections::HashSet<_> = ids.into_iter().collect();
            let cues = &self.project.cues;
            if cues.iter().any(|cue| !cue.locked && ids.contains(&cue.id)) {
                self.project.repair_ids = cues
                    .iter()
                    .filter(|cue| {
                        !cue.locked && (ids.contains(&cue.id) || cue.translation.trim().is_empty())
                    })
                    .map(|cue| cue.id)
                    .collect();
            }
        }
    }

    fn start_job_excluding(
        &mut self,
        local: bool,
        pass: JobPass,
        excluded_units: Vec<Vec<usize>>,
        repair_targets: Option<Vec<usize>>,
        export_after_review: bool,
        cx: &mut Context<Self>,
    ) {
        let (review_only, measure_time) = match pass {
            JobPass::Translation => (false, true),
            JobPass::Review {
                continue_translation,
            } => (true, continue_translation),
        };
        if review_only && !self.project.repair_ids.is_empty() && !self.repair_ready() {
            self.status = "補齊字幕後再繼續審校".into();
            cx.notify();
            return;
        }
        if self.model_checks > 0
            && may_update_local_model(
                &self.project.settings.endpoint,
                &self.project.settings.model,
            )
        {
            self.status = "正在確認本機模型，請稍候".into();
            cx.notify();
            return;
        }
        if self.flow.dialog.is_some() || self.cancel.is_some() || self.starting {
            self.status = "已有工作進行中".into();
            cx.notify();
            return;
        }
        if !review_only
            && repair_targets.is_none()
            && self.project.original_baseline.is_none()
            && self.project.glossary.complete
            && !self.project.glossary.pending.is_empty()
            && (self.project.settings.advanced.review_v9
                || self.project.settings.advanced.v11.quality > 0)
        {
            self.open_editor("confirm_names", cx);
            return;
        }
        if review_only
            && !self
                .project
                .cues
                .iter()
                .any(|cue| !cue.translation.trim().is_empty())
        {
            self.status = "請先翻譯字幕，再進行檢查".into();
            cx.notify();
            return;
        }
        if (self.project.settings.advanced.review_v9
            || self.project.settings.advanced.v11.quality > 0)
            && subtitle_crew::glossary::validate(&self.project.settings.advanced.terms).is_err()
        {
            self.status = "字庫有重複或不合法的詞，請編輯字庫".into();
            cx.notify();
            return;
        }
        if !hybrid_endpoint_allowed(
            self.project.settings.advanced.hybrid_draft,
            review_only,
            &self.project.settings.endpoint,
        ) {
            self.status = "混合初翻僅支援無憑證的本機服務，請先更改服務網址".into();
            cx.notify();
            return;
        }
        if self.project.settings.endpoint.is_empty() || self.project.settings.model.is_empty() {
            self.status = "請先設定服務網址與模型".into();
            cx.notify();
            return;
        }
        self.flow.begin();
        self.preview_cache.invalidate();
        self.starting = true;
        let preparation_cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(preparation_cancel.clone());
        if self.journey != gui_journey::Journey::Workbench {
            self.journey = gui_journey::Journey::Working;
        }
        cx.notify();
        self.job_error = false;
        let snapshot = self.project.clone();
        let export_source = export_after_review
            .then(|| self.quick_export_source().map(std::path::Path::to_path_buf))
            .flatten();
        let export_endpoint = export_source
            .as_ref()
            .map(|_| snapshot.settings.endpoint.clone());
        #[cfg(test)]
        let snapshot = if let Some(endpoint) = smoke_endpoint() {
            let mut snapshot = snapshot;
            snapshot.settings.endpoint = if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() {
                LOCAL_ENDPOINT.into()
            } else {
                endpoint
            };
            snapshot
        } else {
            snapshot
        };
        let local_id = if local {
            match snapshot.cues.get(self.selected) {
                Some(cue) if !cue.locked => Some(cue.id),
                _ => {
                    self.starting = false;
                    self.cancel = None;
                    self.status = "請選取未保留的字幕".into();
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let revision = self.revision;
        let mode = self.mode;
        let manual_id = snapshot.cues.get(self.selected).map(|cue| cue.id);
        let review_model = if self.review_model.is_empty() {
            snapshot.settings.model.clone()
        } else {
            self.review_model.clone()
        };
        let password = cx.background_executor().spawn({
            let local = snapshot.settings.endpoint == LOCAL_ENDPOINT;
            #[cfg(test)]
            let local = local || std::env::var_os("SUBTRANS_SMOKE_ENDPOINT").is_some();
            async move {
                if local {
                    Some(String::new())
                } else {
                    dialog(&["--password", "--title=輸入 API 金鑰"])
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let Some(key) = password.await else {
                this.update(cx, |this, cx| {
                    this.starting = false;
                    this.cancel = None;
                    this.status = "已取消，已完成的進度保留，可繼續".into();
                    cx.notify();
                })
                .ok();
                return;
            };
            let allowed = this
                .update(cx, |this, _| {
                    this.starting = false;
                    this.revision == revision && !preparation_cancel.load(Ordering::Relaxed)
                })
                .unwrap_or(false);
            if !allowed {
                this.update(cx, |this, cx| {
                    this.cancel = None;
                    this.status = if preparation_cancel.load(Ordering::Relaxed) {
                        "已取消，已完成的進度保留，可繼續"
                    } else {
                        "資料已變更，請重新開始翻譯"
                    }.into();
                    cx.notify();
                })
                .ok();
                return;
            }
            let mut snapshot = snapshot;
            let mut working = snapshot.clone();
            if let Some(id) = local_id {
                working.cues.retain(|cue| cue.id == id);
                if let Some(cue) = working.cues.first_mut() {
                    cue.translation.clear();
                }
            }
            let mut config = engine::TranslationConfig {
                endpoint: snapshot.settings.endpoint.clone(),
                model: snapshot.settings.model.clone(),
                key: key.clone(),
                terms: snapshot.settings.advanced.terms.clone(),
                characters: snapshot.settings.advanced.characters.clone(),
                summary: snapshot.context_summary(),
                instructions: snapshot.settings.advanced.instructions.clone(),
                max_batch_chars: snapshot.settings.advanced.max_batch_chars,
                max_output_tokens: if (snapshot.settings.advanced.review_v10
                    || snapshot.settings.advanced.v11.quality > 0)
                    && snapshot.settings.advanced.max_output_tokens == 2048
                {
                    4096
                } else {
                    snapshot.settings.advanced.max_output_tokens
                },
                review_endpoint: snapshot.settings.endpoint.clone(),
                review_model,
                review_key: key,
                limits: snapshot.settings.advanced.clone(),
                manual_review: manual_id.into_iter().collect(),
            };
            if !review_only && repair_targets.is_none()
                && (config.limits.review_v9 || config.limits.v11.quality > 0)
                && !snapshot.glossary.complete
            {
                if local_id.is_some() {
                    this.update(cx, |this, cx| {
                        this.cancel = None;
                        this.status = "請先按上方翻譯，整理全片名詞".into();
                        cx.notify();
                    })
                    .ok();
                    return;
                }
                let stop = preparation_cancel.clone();
                this.update(cx, |this, cx| {
                    this.cancel = Some(stop.clone());
                    this.start_translation_clock(cx);
                    this.flow.start_station(1);
                    this.flow.log("開始掃描全片名詞");
                    this.status = "正在整理全片名詞，完成後只要確認不確定的詞".into();
                    cx.notify();
                })
                .ok();
                let cfg = config.clone();
                let (progress, updates) = std::sync::mpsc::channel();
                let progress_job = stop.clone();
                let watch = this.clone();
                cx.spawn(async move |cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    match updates.try_recv() {
                        Ok((scan, confirming)) => {
                            let (scan, confirming) =
                                updates.try_iter().last().unwrap_or((scan, confirming));
                            if watch
                                .update(cx, |studio, cx| {
                                    if studio
                                        .cancel
                                        .as_ref()
                                        .is_some_and(|job| Arc::ptr_eq(job, &progress_job))
                                    {
                                        studio.flow.scan = scan;
                                        studio.flow.confirming = confirming;
                                        studio.flow.log(format!(
                                            "字庫掃描 · {scan} 句，待確認 {confirming} 個名詞"
                                        ));
                                        cx.notify();
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                })
                .detach();
                let (prepared, outcome) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut p = working;
                        let outcome = (|| -> Result<(), String> {
                            subtitle_crew::glossary::scan(
                                &p.cues,
                                &mut p.glossary,
                                &cfg,
                                &stop,
                                |book| {
                                    let _ = progress.send((book.scanned, 0));
                                    Ok(())
                                },
                            )?;
                            let conflicts = p.glossary.pending.clone();
                            p.settings.advanced.terms = subtitle_crew::glossary::assemble(
                                &mut p.glossary,
                                &p.cues,
                                &cfg.terms,
                            )?;
                            if p.original_baseline.is_some() {
                                for item in p.settings.advanced.terms.iter().filter(|item| {
                                    !cfg.terms.iter().any(|term| term.source == item.source)
                                }) {
                                    if !p
                                        .glossary
                                        .pending
                                        .iter()
                                        .any(|term| term.source == item.source)
                                    {
                                        p.glossary.pending.push(item.clone());
                                    }
                                }
                                p.settings.advanced.terms = cfg.terms.clone();
                            }
                            for item in conflicts {
                                if !p.glossary.pending.iter().any(|x| x.source == item.source) {
                                    p.glossary.pending.push(item)
                                }
                            }
                            if stop.load(Ordering::Acquire) {
                                return Err("整理已停止".into());
                            }
                            let _ = progress.send((p.glossary.scanned, p.glossary.pending.len()));
                            // 人工確認回到主執行緒，取消時保留掃描結果。
                            Ok(())
                        })();
                        if outcome.is_err() {
                            p.glossary.complete = false;
                        }
                        (p, outcome)
                    })
                    .await;
                let ready = this
                    .update(cx, |this, cx| {
                        let stopped = this
                            .cancel
                            .take()
                            .is_some_and(|s| s.load(Ordering::Acquire));
                        cx.notify();
                        this.flow.scan = 0;
                        this.flow.confirming = 0;
                        if this.revision != revision {
                            this.translation_time.stop(Instant::now());
                            this.status = "專案已改變，請重新整理名詞".into();
                            return false;
                        }
                        if stopped {
                            this.translation_time.stop(Instant::now());
                            this.project.glossary.found = prepared.glossary.found.clone();
                            this.project.glossary.scanned = prepared.glossary.scanned;
                            this.flow.log("掃描暫停");
                            this.flow.stopped = true;
                            this.status = "已停止，保留掃描進度".into();
                            return false;
                        }
                        this.project.glossary = prepared.glossary.clone();
                        this.revision += 1;
                        if let Err(e) = outcome {
                            this.translation_time.stop(Instant::now());
                            #[cfg(test)]
                            if smoke_endpoint().is_some() {
                                eprintln!("SMOKE_GLOSSARY_ERROR {e}");
                            }
                            this.flow.log("字庫尚未完成");
                            // stop: 名詞整理沒完成，缺詞表會讓全片譯名不一致
                            this.flow.error_station = Some(1);
                            this.flow.error = Some(e.clone());
                            this.status = e;
                            return false;
                        }
                        if !prepared.glossary.pending.is_empty()
                            && this.project.original_baseline.is_none()
                        {
                            this.translation_time.stop(Instant::now());
                            this.project.settings.advanced.terms =
                                prepared.settings.advanced.terms.clone();
                            this.status = "確認名詞後繼續翻譯；取消會保留掃描進度".into();
                            this.open_editor("confirm_names", cx);
                            return false;
                        }
                        this.flow.log(format!(
                            "字庫完成 · {} 個詞 → 翻譯",
                            prepared.settings.advanced.terms.len()
                        ));
                        this.project.settings.advanced.terms =
                            prepared.settings.advanced.terms.clone();
                        this.restore_review();

                        true
                    })
                    .unwrap_or(false);
                if !ready {
                    return;
                }
                working = prepared;
                snapshot = working.clone();
                config.terms = working.settings.advanced.terms.clone();
                config.limits = working.settings.advanced.clone();
            }
            config.terms = qa::terms::retained_terms(&working.cues, &config.terms);
            if config.limits.review_v9 { config.limits.enable_memory = true; }
            let checkpoint_config = config.clone();
            let previous = this.update(cx, |this, _| {
                if review_only && local_id.is_none() && config.limits.review_v11 && config.limits.v11.quality == 0 {
                    this.project.smart_checkpoint.as_ref()
                        .and_then(|value| serde_json::from_value::<subtitle_crew::smart_checkpoint::Checkpoint>(value.clone()).ok())
                        .and_then(|saved| saved.resume(&working.cues, &config, mode))
                } else { None }
            }).ok().flatten();
            let mut job_versions = snapshot
                .cues
                .iter()
                .map(|cue| (cue.id, cue.version))
                .collect();
            let mut skipped_v11 = std::collections::HashSet::new();
            let mut reviewed_semantic_units = excluded_units.clone();
            let mut counts_need_reconcile = false;
            let mut review_stale = false;
            let mut smart_export_ready = false;
            let mut failed_repair_ids = Vec::new();
            let repairing = repair_targets.is_some();
            #[cfg(test)]
            if smoke_endpoint().is_some() && std::env::var_os("SMOKE_ASR_VIDEO").is_some() {
                let t = working.transcript.as_ref().unwrap();
                assert_eq!(working.cues[0].start_ms, 300);
                assert_eq!(working.asr_audio_stream, snapshot.asr_audio_stream);
                assert!(t.original_srt(&working.cues).unwrap().contains("Second audio track"));
                if t.used_for_translation() {
                    assert_eq!(working.cues[0].original, "Reviewed audio track");
                    eprintln!("SMOKE_CORRECTED_SOURCE");
                } else {
                    assert_eq!(working.cues[0].original, "Second audio track");
                    eprintln!("SMOKE_DIRECT_SOURCE");
                }
            }
            let shared = Arc::new(Mutex::new(working));
            let job = if let Some(previous) = previous {
                engine::start_smart_resume(shared.clone(), config, mode, previous)
            } else if review_only {
                engine::start_review_excluding(shared.clone(), config, mode, excluded_units)
            } else if let Some(ids) = &repair_targets {
                engine::start_repair(shared.clone(), config, mode, ids.clone())
            } else {
                engine::start_translation(shared.clone(), config, mode)
            };
            this.update(cx, |this, cx| {
                if measure_time {
                    this.start_translation_clock(cx);
                }
                let resuming_repair = review_only && local_id.is_none() && !this.project.repair_ids.is_empty();
                if resuming_repair {
                    this.begin_repair_review();
                    this.flow.review("準備審校", 0, 0);
                } else {
                    let label = if repairing { "補譯未翻句" } else { "準備翻譯" };
                    this.flow.start_station(if review_only { 3 } else { 2 });
                    this.flow.log(label);
                    this.flow.translating = Some(label);
                }
                if let Some(ids) = repair_targets {
                    #[cfg(test)]
                    if smoke_endpoint().is_some() {
                        eprintln!("SMOKE_REPAIR_RETRY ids={ids:?}");
                    }
                    this.repair_active = ids;
                }
                this.cancel = Some(job.cancel.clone());
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_TRANSLATION_STARTED");
                }
                this.job_mode = Some(job.mode.clone());
                this.status = if resuming_repair { "審校進行中" } else { "翻譯進行中" }.into();
                cx.notify();
            })
            .ok();
            let mut displayed_wait = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let mut finished = false;
                while let Ok(event) = job.events.try_recv() {
                    this.update(cx, |this, cx| {
                        match event {
                            engine::TranslationEvent::Flow {
                                label,
                                done,
                                total,
                                review,
                            } => {
                                #[cfg(test)]
                                if smoke_endpoint().is_some() && label == "故事分析" {
                                    eprintln!("SMOKE_V11_STORY {done}/{total}");
                                }
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some()
                                    && label == "混合初翻"
                                {
                                    eprintln!("SMOKE_HYBRID_EVENT {done}/{total}");
                                }
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() && review {
                                    eprintln!("SMOKE_HYBRID_REVIEW {label}");
                                }
                                this.flow.update(label, done, total, review);
                            }
                            engine::TranslationEvent::TranslationProgress {
                                translated,
                                total,
                                translated_chars,
                                total_chars,
                            } => {
                                if counts_need_reconcile {
                                    let mut accepted = 0;
                                    let mut accepted_chars = 0;
                                    let mut actual_total_chars = 0;
                                    for cue in &this.project.cues {
                                        let chars = cue.original.chars().count();
                                        actual_total_chars += chars;
                                        if !cue.translation.trim().is_empty() {
                                            accepted += 1;
                                            accepted_chars += chars;
                                        }
                                    }
                                    this.flow.translation_counts = Some((
                                        accepted,
                                        this.project.cues.len(),
                                        accepted_chars,
                                        actual_total_chars,
                                    ));
                                } else {
                                    this.flow.translation_counts =
                                        Some((translated, total, translated_chars, total_chars));
                                }
                            }
                            engine::TranslationEvent::SmartStage {
                                stage,
                                done,
                                total,
                                active,
                            } => match stage {
                                engine::SmartStage::Editing => {
                                    this.flow.smart.editing_done = done;
                                    this.flow.smart.editing_total = total;
                                    this.flow.smart.editing_active = active;
                                }
                                engine::SmartStage::Voting => {
                                    this.flow.smart.voting_done = done;
                                    this.flow.smart.voting_total = total;
                                    this.flow.smart.voting_active = active;
                                }
                            },
                            engine::TranslationEvent::ModelWaiting { active } => {
                                if active == 0 {
                                    this.flow.waiting_since = None;
                                } else if this.flow.waiting_since.is_none() {
                                    this.flow.waiting_since = Some(std::time::Instant::now());
                                }
                            }
                            engine::TranslationEvent::SmartProgress(progress) => {
                                this.flow.start_station(3);
                                this.flow.translating = None;
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() {
                                    let left = this.project.cues.iter().filter(|cue| cue.translation.trim().is_empty()).count();
                                    eprintln!("SMOKE_HYBRID_REVIEW smart left={left}");
                                }
                                this.flow.smart_progress(&progress);
                            }
                            engine::TranslationEvent::SmartCheckpoint(cues, checkpoint) => {
                                if cues.len() == this.project.cues.len() && cues.iter().zip(&this.project.cues).all(|(a, b)| a.id == b.id && a.start_ms == b.start_ms && a.end_ms == b.end_ms && a.original == b.original && a.translation == b.translation && a.locked == b.locked && a.version == b.version)
                                    && serde_json::to_vec(&snapshot.settings).ok() == serde_json::to_vec(&this.project.settings).ok()
                                    && snapshot.settings.endpoint == this.project.settings.endpoint
                                    && job.mode.lock().is_ok_and(|current| *current == mode)
                                {
                                    this.project.smart_checkpoint = Some(checkpoint);
                                    this.revision += 1;
                                }
                            }
                            engine::TranslationEvent::SmartOutcome(cues, outcome) => {
                                if job.cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!(
                                        "SMOKE_SMART_OUTCOME {} {} {}",
                                        outcome.counts.completed,
                                        outcome.counts.total,
                                        outcome.counts.failed
                                    );
                                }
                                if outcome.counts.failed > 0 {
                                    // stop: 模型服務中斷或大量失敗，程式無法自行修復服務
                                    this.job_error = true;
                                    this.flow.message_open = true;
                                    this.flow.error_station = Some(3);
                                    this.flow.error = Some("模型服務沒有正常回應，或太多句審不出來。請檢查服務後接續審校".into());
                                }
                                if !job.cancel.load(Ordering::Relaxed)
                                    && serde_json::to_vec(&cues).ok()
                                        == serde_json::to_vec(&this.project.cues).ok()
                                    && serde_json::to_vec(&snapshot.settings).ok()
                                        == serde_json::to_vec(&this.project.settings).ok()
                                    && snapshot.settings.endpoint == this.project.settings.endpoint
                                {
                                    this.project.smart_checkpoint = if outcome.counts.failed > 0 && outcome.counts.completed > 0 && job.mode.lock().is_ok_and(|current| *current == mode) {
                                        subtitle_crew::smart_checkpoint::Checkpoint::new(&cues, &checkpoint_config, mode, outcome.clone()).and_then(|saved| serde_json::to_value(saved).ok())
                                    } else { None };
                                    record_deferred_reviews(&mut this.project, &outcome, &this.review_model);
                                    if !outcome.deferred.is_empty() {
                                        this.flow.log(format!(
                                            "模型審不出 {} 句，已保留譯文並標記，留到終審確認 · 字幕 {:?}",
                                            outcome.deferred.len(), outcome.deferred
                                        ));
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!("SMOKE_REVIEW_DEFERRED ids={:?}", outcome.deferred);
                                        }
                                    }
                                    this.revision += 1;
                                    smart_export_ready = smart_review_ready_for_export(&cues, &outcome);
                                    if smart_export_ready && outcome.deferred.is_empty() {
                                        this.project.smart_audit_snapshot =
                                            Some(subtitle_crew::blind_audit::Snapshot {
                                                settings_digest:
                                                    subtitle_crew::final_review::fingerprint(
                                                        &serde_json::to_vec(&this.project.settings)
                                                            .unwrap_or_default(),
                                                    ),
                                                cues: cues.clone(),
                                                outcome: outcome.clone(),
                                            });
                                        this.revision += 1;
                                    }
                                    for proposal in outcome.proposals {
                                        let valid = cues.iter().any(|cue| {
                                            cue.id == proposal.id
                                                && cue.version == proposal.version
                                                && cue.original == proposal.original
                                                && cue.translation == proposal.old
                                                && !cue.locked
                                        }) && qa::guard::validate(
                                            &cues,
                                            proposal.id,
                                            &proposal.translation,
                                            &snapshot.settings.advanced.terms,
                                            &snapshot.settings.advanced.characters,
                                        )
                                        .is_ok()
                                            && qa::v5::speaker_guard(
                                                &proposal.original,
                                                &proposal.old,
                                                &proposal.translation,
                                                &snapshot.settings.advanced.terms,
                                            );
                                        if !valid {
                                            continue;
                                        }
                                        if let Some(prompt) = review_prompt(
                                            &this.project,
                                            proposal.id,
                                            &this.review_model,
                                        ) {
                                            let suggestion = qa::ai::Suggestion {
                                                cue_id: proposal.id,
                                                evidence: proposal.original,
                                                reason: "智慧審校建議".into(),
                                                replacement: proposal.translation,
                                            };
                                            let model = if this.review_model.is_empty() {
                                                this.project.settings.model.clone()
                                            } else {
                                                this.review_model.clone()
                                            };
                                            record_smart_suggestion(
                                                &mut this.project.review_session,
                                                qa::session::UnitResult {
                                                    ids: vec![proposal.id],
                                                    prompt: qa::session::signature(&prompt),
                                                    model,
                                                    audit: vec![],
                                                    pending: vec![],
                                                    succeeded: true,
                                                    suggestions: vec![suggestion.clone()],
                                                },
                                            );
                                            this.suggestion_prompts.insert(proposal.id, prompt);
                                            this.suggestions
                                                .retain(|old| old.cue_id != proposal.id);
                                            this.suggestions.push(suggestion);
                                            this.revision += 1;
                                        }
                                    }
                                } else {
                                    review_stale = true;
                                    this.flow.log("審校途中改過字幕或設定，自動補審受影響的句子");
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() {
                                        eprintln!("SMOKE_REVIEW_STALE");
                                    }
                                }
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    for reason in gui_flow::unreviewed_reasons(&this.project) {
                                        eprintln!("SMOKE_REVIEW_REASON {reason}");
                                    }
                                }
                            }
                            engine::TranslationEvent::Applied(id) => {
                                let updated = shared
                                    .lock()
                                    .ok()
                                    .and_then(|p| p.cues.iter().find(|c| c.id == id).cloned());
                                if let Some(updated) = updated {
                                    if this.repair_editor_target() != Some(id) && apply_job_result(
                                        &mut this.project,
                                        &mut job_versions,
                                        id,
                                        updated.translation,
                                        None,
                                        job.cancel.load(Ordering::Relaxed),
                                    ) {
                                        let terms = qa::terms::retained_terms(
                                            &this.project.cues,
                                            &this.project.settings.advanced.terms,
                                        );
                                        let stale: Vec<_> = this
                                            .suggestion_prompts
                                            .iter()
                                            .filter_map(|(suggestion_id, prompt)| {
                                                (review_prompt_with_terms(
                                                    &this.project,
                                                    *suggestion_id,
                                                    &this.review_model,
                                                    &terms,
                                                )
                                                .as_deref()
                                                    != Some(prompt.as_str()))
                                                .then_some(*suggestion_id)
                                            })
                                            .collect();
                                        this.suggestions.retain(|suggestion| {
                                            !stale.contains(&suggestion.cue_id)
                                        });
                                        this.suggestion_prompts.retain(|suggestion_id, _| {
                                            !stale.contains(suggestion_id)
                                        });
                                        this.preview_cache.follow_applied(id);
                                        this.revision += 1;
                                        this.status = format!("已翻譯字幕 #{}", id);
                                    } else {
                                        counts_need_reconcile = true;
                                        this.status = format!("字幕 #{} 已變更，略過過期結果", id);
                                    }
                                }
                            }
                            engine::TranslationEvent::V11Draft(cue) => {
                                if this.repair_editor_target() != Some(cue.id) && apply_job_result(
                                    &mut this.project,
                                    &mut job_versions,
                                    cue.id,
                                    cue.translation,
                                    Some(cue.version),
                                    job.cancel.load(Ordering::Relaxed),
                                ) {
                                    this.preview_cache.follow_applied(cue.id);
                                    this.revision += 1;
                                    this.restore_review();
                                    this.status = format!("已翻譯字幕 #{}", cue.id);
                                } else {
                                    skipped_v11.insert(cue.id);
                                    counts_need_reconcile = true;
                                    this.status = format!("字幕 #{} 已變更，略過過期結果", cue.id);
                                }
                            }
                            engine::TranslationEvent::V11Applied(cue) => {
                                if apply_job_result(
                                    &mut this.project,
                                    &mut job_versions,
                                    cue.id,
                                    cue.translation,
                                    Some(cue.version),
                                    job.cancel.load(Ordering::Relaxed),
                                ) {
                                    this.preview_cache.follow_applied(cue.id);
                                    this.revision += 1;
                                    this.status = format!("已改善字幕 #{}", cue.id);
                                } else {
                                    skipped_v11.insert(cue.id);
                                    this.status = format!("字幕 #{} 已變更，略過過期結果", cue.id);
                                }
                            }
                            engine::TranslationEvent::FailureDiagnostic(diagnostic) => {
                                this.project.failure_diagnostics.push(diagnostic);
                                this.revision += 1;
                            }
                            engine::TranslationEvent::Options(id, options) => {
                                if this.project.cues.iter().any(|cue| {
                                    cue.id == id && !cue.locked && cue.translation.trim().is_empty()
                                }) {
                                    this.project.translation_options.insert(id, options);
                                    this.revision += 1;
                                }
                            }
                            engine::TranslationEvent::Failed(ids, error) => {
                                if job.cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_JOB_ERROR {error}");
                                }
                                if !review_only
                                    && !this.flow.reviewing
                                    && local_id.is_none()
                                    && !ids.is_empty()
                                    && (repairing || (!snapshot.settings.advanced.hybrid_draft
                                        && engine::flow_route(&snapshot.settings.advanced) == engine::FlowRoute::Smart))
                                    && engine::recoverable_translation_error(&error)
                                {
                                    this.flow.log(format!("需要補翻 · 字幕 {ids:?}"));
                                    failed_repair_ids.extend(ids);
                                    return;
                                }
                                // stop: 補譯次數已用完，或服務、憑證、額度有問題
                                this.flow.log(format!("翻譯未完成 · 字幕 {ids:?}"));
                                this.job_error = true;
                                this.flow.error_station = Some(if this.flow.reviewing || review_only { 3 } else { 2 });
                                this.flow.error = Some(if error == "Language validation failed" {
                                    "部分譯文未通過語言檢查，請查看「還沒翻」".into()
                                } else {
                                    format!("翻譯或審校失敗：{error}")
                                });
                                this.status = this.flow.error.clone().unwrap_or_default();
                            }
                            engine::TranslationEvent::Finished => {
                                if measure_time {
                                    this.translation_time.stop(Instant::now());
                                }
                                this.recovery.invalidate();
                                let mut export = false;
                                if let Ok(result) = shared.lock() {
                                    export = review_only
                                        && !review_stale
                                        && export_endpoint.as_deref() == Some(this.project.settings.endpoint.as_str())
                                        && this.mode == mode
                                        && job.mode.lock().is_ok_and(|current| *current == mode)
                                        && this.cancel.as_ref().is_some_and(|active| Arc::ptr_eq(active, &job.cancel))
                                        && this.repair_export_matches(&snapshot, &result.cues, export_source.as_deref())
                                        && (smart_export_ready
                                            || (snapshot.settings.advanced.v11.quality > 0 && result.v11.complete));
                                    this.project.runs.extend(
                                        result.runs.iter().skip(snapshot.runs.len()).cloned(),
                                    );
                                    this.project.batches.extend(
                                        result.batches.iter().skip(snapshot.batches.len()).cloned(),
                                    );
                                    if !job.cancel.load(Ordering::Relaxed) {
                                        this.project.memory = result.memory.clone();
                                    }
                                    this.project.v11 = result.v11.clone();
                                    if snapshot.settings.advanced.v11.quality > 0 {
                                        this.revision += 1;
                                    }
                                    for record in &mut this.project.v11.records {
                                        if skipped_v11.contains(&record.id)
                                            && record.outcome == "採用"
                                        {
                                            record.outcome = "已變更，未套用".into();
                                        }
                                    }
                                    this.project.v11.applied = this
                                        .project
                                        .v11
                                        .records
                                        .iter()
                                        .filter(|record| record.outcome == "採用")
                                        .count();
                                    if !skipped_v11.is_empty() || job.cancel.load(Ordering::Relaxed) {
                                        this.project.v11.complete = false;
                                    }
                                    for id in &skipped_v11 {
                                        if !this.project.v11.pending.contains(id) {
                                            this.project.v11.pending.push(*id);
                                        }
                                    }

                                    if !job.cancel.load(Ordering::Relaxed)
                                        && snapshot.settings.advanced.v11.quality > 0
                                        && !result.v11.error.is_empty()
                                    {
                                        this.flow.error_station = Some(if this.flow.reviewing || review_only { 3 } else { 2 });
                                        // stop: 舊版故事審校中斷，結果不完整
                                        this.flow.error = Some(result.v11.error.clone());
                                        this.job_error = true;
                                    }
                                    #[cfg(test)]
                                    if smoke_endpoint().is_some() && result.v11.complete {
                                        eprintln!("SMOKE_V11_COMPLETE");
                                    }
                                    if snapshot.settings.advanced.v11.quality > 0
                                        && this.project.v11.complete
                                    {
                                        this.flow.log(format!(
                                            "改善完成 · 修改 {} 句，{} 句待確認",
                                            result.v11.applied,
                                            result.v11.pending.len()
                                        ));
                                    }
                                    if snapshot.settings.advanced.review_v9
                                        || snapshot.settings.advanced.v11.quality > 0
                                    {
                                        this.project.glossary = result.glossary.clone();
                                    }
                                }
                                let stopped = this
                                    .cancel
                                    .take()
                                    .is_some_and(|flag| flag.load(Ordering::Relaxed));
                                this.repair_active.clear();
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_TRANSLATION_FINISHED");
                                }
                                this.flow.stopped = stopped;
                                this.flow.waiting_since = None;
                                let left = this
                                    .project
                                    .cues
                                    .iter()
                                    .filter(|c| c.translation.trim().is_empty())
                                    .count();
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() {
                                    eprintln!("SMOKE_HYBRID_FINISHED stopped={stopped} error={} left={left}", this.job_error);
                                }
                                this.flow.log(format!(
                                    "{} · 已翻 {} 句，未翻 {left} 句",
                                    if stopped { "已停止" } else { "工作結束" },
                                    this.project.cues.len() - left
                                ));
                                if !stopped && !this.job_error && this.flow.error.is_none()
                                    && this.project.repair_ids.is_empty() && !failed_repair_ids.is_empty()
                                {
                                    let missing: Vec<_> = this.project.cues.iter()
                                        .filter(|cue| !cue.locked && cue.translation.trim().is_empty())
                                        .map(|cue| cue.id)
                                        .collect();
                                    if !missing.is_empty() && missing.iter().all(|id| failed_repair_ids.contains(id)) {
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!("SMOKE_REPAIR_PENDING ids={missing:?}");
                                        }
                                        this.project.repair_ids = missing;
                                        this.revision += 1;
                                    }
                                }
                                if (stopped || this.job_error || this.flow.error.is_some())
                                    && (this.flow.reviewing || review_only)
                                {
                                    this.flow.review_restart_needed = true;
                                    this.project.review_session.needs_resume = true;
                                }
                                if review_only
                                    && !stopped
                                    && !this.job_error
                                    && this.flow.error.is_none()
                                {
                                    this.flow.review_restart_needed = false;
                                    this.project.review_session.needs_resume = false;
                                }
                                if review_stale && !stopped {
                                    this.flow.review_restart_needed = true;
                                    this.project.review_session.needs_resume = true;
                                }
                                this.flow.translating = None;
                                this.flow.reviewing = false;
                                this.job_mode = None;
                                if stopped {
                                    this.status = "已取消，已完成的進度保留，可繼續".into();
                                } else if let Some(error) = &this.flow.error {
                                    this.status = error.clone();
                                } else if !this.project.repair_ids.is_empty() {
                                    this.status = if this.repair_ready() {
                                        "字幕已補齊，可以繼續審校"
                                    } else {
                                        "還有字幕需要補翻"
                                    }.into();
                                } else if !this.job_error {
                                    this.status = if this.review_incomplete() && left == 0 {
                                        "審校尚未完成，請重試未完成的組別"
                                    } else if this
                                        .project
                                        .cues
                                        .iter()
                                        .all(|cue| !cue.translation.trim().is_empty())
                                    {
                                        if this.project.settings.advanced.review_v9
                                            && !this.project.glossary.pending.is_empty()
                                        {
                                            if this.project.original_baseline.is_some() {
                                                "翻譯結束；待定詞留到集中終審確認"
                                            } else {
                                                "翻完了！按「核對名詞」看新發現的詞"
                                            }
                                        } else {
                                            "翻譯結束，請看上方的確認進度"
                                        }
                                    } else {
                                        "翻譯已結束，還有字幕沒翻完，可以繼續翻譯"
                                    }
                                    .into();
                                }
                                let restart_review = (!review_only || review_stale)
                                    && this.project.repair_ids.is_empty()
                                    && !stopped
                                    && !this.job_error
                                    && this.flow.error.is_none()
                                    && left == 0
                                    && (this.flow.review_restart_needed
                                        || this.project.review_session.needs_resume);
                                this.translation_time.resume_review = measure_time
                                    && left == 0
                                    && (restart_review || this.review_incomplete());
                                if restart_review {
                                    this.start_job_excluding(
                                        false,
                                        JobPass::Review { continue_translation: measure_time },
                                        reviewed_semantic_units.clone(),
                                        None,
                                        false,
                                        cx,
                                    );
                                }
                                if this.journey == gui_journey::Journey::Working
                                    && this.project.repair_ids.is_empty()
                                    && !restart_review
                                    && !this.flow.review_restart_needed
                                    && !this.project.review_session.needs_resume
                                    && !stopped
                                    && this.flow.error.is_none()
                                    && !this.job_error
                                    && !this.review_incomplete()
                                    && left == 0
                                {
                                    let issues = gui_review::issue_ids(
                                        &this.project,
                                        &quality(&this.project),
                                        &this.suggestions,
                                        &this.suggestion_prompts,
                                        &this.review_model,
                                    );
                                    this.journey = gui_journey::completed_journey(
                                        left,
                                        if this.project.original_baseline.is_some() {
                                            0
                                        } else {
                                            issues.len()
                                        },
                                        this.project.cues.is_empty()
                                            || (this.project.original_baseline.is_none()
                                                && !this.project.glossary.pending.is_empty()),
                                    );
                                    if export && this.journey == gui_journey::Journey::Done {
                                        this.quick_export(cx);
                                    }
                                }
                                finished = true;
                            }
                            engine::TranslationEvent::Review {
                                audit,
                                suggestions,
                                unresolved,
                                ids,
                                prompt,
                                model,
                                fingerprint: _,
                            } => {
                                if this
                                    .cancel
                                    .as_ref()
                                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                {
                                    return;
                                }
                                let decorated = decorate_review_prompt(
                                    &prompt,
                                    &model,
                                    &snapshot.settings.endpoint,
                                    &snapshot.settings.advanced.tuning,
                                );
                                if review_only
                                    && this.project.review_session.completed(
                                        &ids,
                                        &qa::session::signature(&decorated),
                                        &model,
                                    )
                                {
                                    return;
                                }
                                if model
                                    == if this.review_model.is_empty() {
                                        this.project.settings.model.clone()
                                    } else {
                                        this.review_model.clone()
                                    }
                                    && ids
                                        .first()
                                        .and_then(|id| {
                                            review_prompt(&this.project, *id, &this.review_model)
                                        })
                                        .as_deref()
                                        == Some(decorated.as_str())
                                {
                                    if snapshot.settings.advanced.review_v10
                                        && engine::semantic_review_unresolved(
                                            &this.project.cues,
                                            &ids,
                                        )
                                        && !reviewed_semantic_units.contains(&ids)
                                    {
                                        reviewed_semantic_units.push(ids.clone());
                                    }
                                    if this.project.settings.advanced.review_v5 {
                                        let signature = qa::session::signature(&decorated);
                                        this.project
                                            .review_session
                                            .supersede(&ids, &signature, &model);
                                    }
                                    this.project.review_session.record(qa::session::UnitResult {
                                        ids,
                                        prompt: qa::session::signature(&decorated),
                                        model,
                                        audit,
                                        pending: unresolved.clone(),
                                        succeeded: true,
                                        suggestions: suggestions.clone(),
                                    });
                                    for suggestion in suggestions {
                                        this.suggestion_prompts
                                            .insert(suggestion.cue_id, decorated.clone());
                                        this.suggestions
                                            .retain(|old| old.cue_id != suggestion.cue_id);
                                        this.suggestions.push(suggestion);
                                    }
                                    this.status = if unresolved.is_empty() {
                                        "審校結果已記錄"
                                    } else {
                                        "部分審校結果仍待確認"
                                    }
                                    .into();
                                    this.revision += 1;
                                } else {
                                    // stop: 舊版審校途中改過內容，舊結果不可套用
                                    this.status = "審校結果已過期，未套用".into();
                                    this.job_error = true;
                                    this.flow.error_station = Some(3);
                                    this.flow.error = Some(this.status.clone());
                                }
                            }
                            engine::TranslationEvent::ReviewFailed {
                                ids,
                                prompt,
                                model,
                                fingerprint: _,
                                error,
                            } => {
                                if this
                                    .cancel
                                    .as_ref()
                                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                {
                                    return;
                                }
                                let decorated = decorate_review_prompt(
                                    &prompt,
                                    &model,
                                    &snapshot.settings.endpoint,
                                    &snapshot.settings.advanced.tuning,
                                );
                                if model
                                    == if this.review_model.is_empty() {
                                        this.project.settings.model.clone()
                                    } else {
                                        this.review_model.clone()
                                    }
                                    && ids
                                        .first()
                                        .and_then(|id| {
                                            review_prompt(&this.project, *id, &this.review_model)
                                        })
                                        .as_deref()
                                        == Some(decorated.as_str())
                                {
                                    this.project.review_session.record(qa::session::UnitResult {
                                        ids: ids.clone(),
                                        prompt: qa::session::signature(&decorated),
                                        model,
                                        audit: vec![qa::ai::ReviewAudit {
                                            ids: ids.clone(),
                                            stage: "review".into(),
                                            code: qa::session::error_code(&error).into(),
                                        }],
                                        pending: vec![],
                                        succeeded: false,
                                        suggestions: vec![],
                                    });
                                    this.revision += 1;
                                }
                                // stop: 舊版審校失敗，需確認服務或改用智慧審校
                                this.job_error = true;
                                this.flow.log("這組審校失敗");
                                this.flow.failed += 1;
                                this.status = format!("審校失敗：{}", error);
                                this.flow.error_station = Some(3);
                                this.flow.error = Some(this.status.clone());
                            }
                            engine::TranslationEvent::Skipped(_)
                            | engine::TranslationEvent::BatchTrace { .. } => {}
                            engine::TranslationEvent::Usage {
                                prompt_tokens,
                                completion_tokens,
                                cost_usd,
                                complete,
                            } => {
                                this.status = if complete {
                                    format!(
                                        "用量：輸入 {} / 輸出 {} tokens · ${:.4}",
                                        prompt_tokens, completion_tokens, cost_usd
                                    )
                                } else {
                                    "用量不完整，成本未知".into()
                                };
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                }
                if finished {
                    break;
                }
                this.update(cx, |this, cx| {
                    let seconds = this
                        .flow
                        .waiting_since
                        .map(|since| since.elapsed().as_secs());
                    if seconds != displayed_wait {
                        displayed_wait = seconds;
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn set_review_model(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.starting {
            self.status = "工作進行中，請稍後再更換審校模型".into();
            cx.notify();
            return;
        }
        self.open_editor("review_model", cx);
    }

    fn close_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let studio = cx.entity().downgrade();
        div()
            .id("close_app")
            .role(gpui::Role::Button)
            .aria_label("關閉視窗")
            .w(px(40.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(0x432d26))
            .text_xl()
            .hover(|button| button.bg(rgb(0xad452a)).text_color(rgb(0xffffff)))
            .child("×")
            .tooltip(|_, cx| cx.new(|_| CloseWindowTooltip).into())
            .on_click(cx.listener(|this, _, _, cx| this.action("close", cx)))
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, _, cx| {
                studio.update(cx, |this, cx| this.action("close", cx)).ok();
            })
    }

    fn action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        self.action_path(action, None, cx);
    }

    fn action_path(&mut self, action: &'static str, path: Option<String>, cx: &mut Context<Self>) {
        if self.transcript.is_some()
            && (self.transcript_dirty(cx) || self.transcript_check.is_some())
        {
            self.status = if self.transcript_check.is_some() {
                "請先取消語意檢查或等候完成"
            } else {
                "請先確認修改或放棄這次編輯"
            }
            .into();
            cx.notify();
            return;
        }
        let listen = action == "listen";
        let action = if listen { "video" } else { action };
        if action == "close" && self.inline_editor.is_some() {
            self.status = "請先儲存或取消目前的編輯，再關閉程式".into();
            cx.notify();
            return;
        }
        if self.series_panel.busy {
            return;
        }
        if action == "close" && self.models.busy() {
            self.open_models(cx);
            return;
        }
        if action == "close" && self.audio_import.is_some() {
            self.cancel_audio_import(cx);
            return;
        }
        if action == "close" && (self.cancel.is_some() || self.starting) {
            self.status = "工作進行中，請先取消任務並等候結束，再關閉程式".into();
            cx.notify();
            return;
        }
        if (self.cancel.is_some() || self.starting)
            && matches!(
                action,
                "open"
                    | "import"
                    | "video"
                    | "choose"
                    | "track"
                    | "translation"
                    | "series_in"
                    | "series_out"
                    | "edit_names"
                    | "glossary"
            )
        {
            self.status = "請先取消翻譯並等候結束，再更換字幕或專案".into();
            cx.notify();
            return;
        }
        if self.flow.dialog.is_some() {
            return;
        }
        if self.no_file
            && matches!(
                action,
                "series_in" | "series_out" | "edit_names" | "glossary"
            )
        {
            self.status = "請先開啟影片或字幕檔".into();
            cx.notify();
            return;
        }
        if action == "trial" {
            self.open_trial(cx);
            return;
        }
        if action == "series_manage" {
            self.open_series(cx);
            return;
        }
        if action == "glossary" && !self.project.glossary.pending.is_empty() {
            self.open_editor("confirm_glossary", cx);
            return;
        }
        if matches!(
            action,
            "edit"
                | "batch"
                | "edit_names"
                | "settings"
                | "advanced"
                | "v11_story_model"
                | "v11_editor_model"
                | "v11_judge_model"
        ) {
            self.open_editor(action, cx);
            return;
        }
        if action == "export" {
            self.open_final_review(cx);
            return;
        }
        let recovery_slot = if action == "recover" && self.no_file {
            match self.recovery.claim() {
                Ok(slot) => Some(slot),
                Err(error) => {
                    self.status = error;
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let retry_audio = match recovery_slot
            .as_ref()
            .map(|slot| slot.audio_job())
            .transpose()
        {
            Ok(job) => job.flatten(),
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let listen = listen || retry_audio.as_ref().is_some_and(|job| job.transcript);
        let action = if retry_audio.is_some() {
            "video"
        } else if recovery_slot.is_some() {
            "open"
        } else {
            action
        };
        let path = retry_audio.as_ref().map(|job| job.path.clone()).or(path);
        let retry_slot = retry_audio.as_ref().and_then(|_| recovery_slot.clone());
        let recovery_slot = recovery_slot.filter(|_| retry_audio.is_none());
        let recovery_dir = self.recovery.dir();
        let recovered = self.recovery.recovered;
        let rescue_source = recovery_slot.as_ref().map(|slot| slot.snapshot_path());
        let progress_file = self.progress_file.clone();
        let video_source = self.video_source.clone();
        let original_path = self.original_path.clone();
        let dirty = matches!(
            action,
            "choose" | "open" | "import" | "video" | "track" | "close"
        ) && !self.no_file
            && project_changed(&self.project, self.saved_project.as_deref());
        if action == "close" && !dirty {
            // Replacing files continues in the background if the window closes at that point.
            self.stop_install("已取消更新，目前版本未變更。");
            self.recovery.clear_work(self.revision);
            self.final_review = None;
            cx.quit();
            return;
        }
        let closing_snapshot = (action == "close")
            .then(|| serde_json::to_string(&self.project).ok())
            .flatten();
        let project = self.project.clone();
        let review_model = self.review_model.clone();
        let revision = self.revision;
        let filename = gui_journey::suggested_filename(&self.file_title);
        let filename = if action == "export_draft" {
            filename.replace(".srt", ".草稿.srt")
        } else if matches!(action, "transcript_txt" | "transcript_srt") {
            let stem = self
                .project
                .video_path
                .as_deref()
                .and_then(|p| Path::new(p).file_stem())
                .unwrap_or_default()
                .to_string_lossy();
            let draft = if project.transcript.as_ref().is_some_and(|t| t.complete()) {
                ""
            } else {
                ".草稿"
            };
            let ext = if action == "transcript_txt" {
                "txt"
            } else {
                "srt"
            };
            format!("{stem}.逐字稿{draft}.{ext}")
        } else if action == "original" {
            let stem = original_path
                .as_deref()
                .and_then(|path| Path::new(path).file_stem())
                .filter(|name| !name.is_empty());
            stem.map_or_else(
                || "原文.srt".to_string(),
                |name| format!("{}.原文.srt", name.to_string_lossy()),
            )
        } else {
            filename
        };
        let suggested = format!("--filename={filename}");
        let (station, task) = match action {
            "video" | "choose" => (0, "選影片或字幕"),
            "open" => (0, "開啟進度"),
            "import" => (0, "選原文字幕"),
            "translation" => (2, "對齊已有譯文"),
            "series_in" | "series_out" | "edit_names" | "glossary" => (1, "整理字庫"),
            "edit" | "batch" => (4, "修改譯文"),
            "report" => (4, "整理品質報告"),
            "independent_import" => (4, "匯入獨立評讀"),
            "transcript_txt" | "transcript_srt" => (5, "另存逐字稿"),
            "original" => (0, "另存原文字幕"),
            "save" => (5, "儲存工作進度"),
            "close" => (5, "關閉程式"),
            "export" | "export_draft" | "export_passed" | "final_export" => (5, "選擇字幕存放位置"),
            "local" => (2, LOCAL_MODEL_QUERY),
            _ => (2, "調整設定"),
        };
        if action == "local" {
            self.settings_local_notice = None;
        }
        self.flow.log(task);
        self.flow.dialog = Some((station, task));
        let home_file_load = action == "choose" && self.journey == gui_journey::Journey::Home;
        #[cfg(test)]
        let smoke_file = home_file_load && smoke_endpoint().is_some();
        #[cfg(test)]
        let smoke_local = action == "local" && smoke_endpoint().is_some();
        #[cfg(test)]
        if smoke_local {
            eprintln!("SMOKE_LOCAL_STARTED");
        }
        cx.notify();
        let (progress, updates) = std::sync::mpsc::channel();
        let (asr_live, asr_updates) = std::sync::mpsc::channel();
        let (audio_sender, audio_receiver) = std::sync::mpsc::channel();
        let (audio_rescue_sender, audio_rescue_receiver) = std::sync::mpsc::channel();
        let audio_cancel = Arc::new(AtomicBool::new(false));
        let transcribe_cancel = audio_cancel.clone();
        let (basename, selected_file) = std::sync::mpsc::channel();
        let (output_sender, output_receiver) = std::sync::mpsc::channel();
        let (kind_sender, kind_receiver) = std::sync::mpsc::channel();
        let (preview_sender, preview_receiver) = std::sync::mpsc::channel();
        let (video_sender, video_receiver) = std::sync::mpsc::channel();
        let (progress_file_sender, progress_file_receiver) = std::sync::mpsc::channel();
        let (saved_sender, saved_receiver) = std::sync::mpsc::channel();
        let (original_sender, original_receiver) = std::sync::mpsc::channel();
        let work = cx.background_executor().spawn(async move {
            let save_current = |path: &str, project: &Project| {
                if recovered && progress_file.is_none() {
                    let bytes = serde_json::to_vec_pretty(project).map_err(|e| e.to_string())?;
                    recovery::write_output(Path::new(path), &bytes).map_err(|error| {
                        format!("另存救回的進度失敗，請使用新的檔名（{error}）")
                    })?;
                    let path = Path::new(path);
                    return Ok((
                        path.canonicalize().unwrap_or_else(|_| path.to_owned()),
                        bytes,
                    ));
                }
                save_progress(
                    path,
                    original_path.as_deref(),
                    project,
                    progress_file.as_ref(),
                )
            };
            let path_arg_index = if action == "track" {
                path.as_deref().and_then(|p| p.parse::<usize>().ok())
            } else {
                None
            };
            let chosen = if action == "choose" {
                path.or_else(|| dialog(&["--file-selection", "--title=選擇影片、音訊或字幕檔"]))
            } else {
                path
            };
            let action = if action == "choose" {
                match chosen.as_ref() {
                    Some(p)
                        if Path::new(p)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("srt")) =>
                    {
                        "import"
                    }
                    Some(_) => "video",
                    None => return None,
                }
            } else {
                action
            };
            let _ = kind_sender.send(action);
            if matches!(action, "import" | "open" | "video" | "track" | "close")
                && dirty
                && should_save_changes(action == "close")?
            {
                let path = dialog(&["--file-selection", "--save", "--title=儲存專案"])?;
                match save_current(&path, &project) {
                    Ok(snapshot) => {
                        let _ = progress_file_sender.send(snapshot);
                    }
                    Err(error) => return Some(Err(error)),
                }
                let _ = saved_sender.send(serde_json::to_string(&project).ok());
            }
            match action {
                "close" => Some(Ok((None, String::new()))),
                "series_in" | "series_out" | "edit_names" | "glossary" => {
                    Some(gui_glossary::action(project, action))
                }
                "open" => rescue_source
                    .clone()
                    .or_else(|| {
                        dialog(&["--file-selection", "--title=開啟專案"])
                            .map(std::path::PathBuf::from)
                    })
                    .map(|path| {
                        engine::load_snapshot(&path).map(|(mut v, bytes)| {
                            if rescue_source.is_none() {
                                let _ = progress_file_sender.send((
                                    path.canonicalize().unwrap_or_else(|_| path.to_owned()),
                                    bytes,
                                ));
                            }
                            migrate_v10_project(&mut v);
                            if let Some(path) = &v.original_path {
                                let _ = original_sender.send(path.clone());
                            }
                            if let Some(source) = recover_video_source(&v) {
                                let _ = video_sender.send(source);
                            }
                            (
                                Some(v),
                                if rescue_source.is_some() {
                                    "已救回上次進度，請另存成新專案".into()
                                } else {
                                    format!(
                                        "已開啟 {}",
                                        path.file_name().unwrap_or_default().to_string_lossy()
                                    )
                                },
                            )
                        })
                    }),
                "save" => dialog(&["--file-selection", "--save", "--title=儲存專案"]).map(|p| {
                    save_current(&p, &project).map(|snapshot| {
                        let _ = progress_file_sender.send(snapshot);
                        (None, "已儲存專案".to_string())
                    })
                }),
                "import" => chosen
                    .or_else(|| dialog(&["--file-selection", "--title=匯入原文 SRT"]))
                    .map(|p| {
                        let _ = progress.send("讀取字幕檔");
                        let _ = basename.send(gui_film::basename(Path::new(&p)));
                        let _ = original_sender.send(p.clone());
                        srt::read(Path::new(&p))
                            .and_then(|data| {
                                let _ = progress.send("整理字幕");
                                srt::parse(&data)
                            })
                            .map(|cues| {
                                (
                                    Some(Project {
                                        original_baseline: new_baseline(&cues),
                                        original_path: Some(p.clone()),
                                        cues,
                                        series: subtitle_crew::series::Series::new_project(),
                                        settings: gui_glossary::fresh(
                                            project.settings,
                                            project.glossary.complete
                                                || project.glossary.scanned > 0,
                                        ),
                                        ..Default::default()
                                    }),
                                    format!(
                                        "已開啟 {}",
                                        Path::new(&p)
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                    ),
                                )
                            })
                    }),
                "video" | "track" => (if action == "track" {
                    video_source.as_ref().map(|source| source.0.clone())
                } else {
                    chosen
                        .or_else(|| dialog(&["--file-selection", "--title=選擇含有內嵌字幕的影片"]))
                })
                .and_then(|p| {
                    let path = Path::new(&p);
                    let result = (|| {
                        let _ = progress.send("尋找影片字幕軌");
                        let tracks = if listen {
                            Vec::new()
                        } else if action == "track" {
                            video_source.as_ref().unwrap().1.clone()
                        } else {
                            video::tracks_for_import(path, &transcribe_cancel)?
                        };
                        if retry_audio.is_some() && !tracks.is_empty() {
                            return Err("影片已變更，請重新選擇影片或放棄這次救援".into());
                        }
                        let (cues, track, asr_track, transcript) = if action == "video"
                            && tracks.is_empty()
                        {
                            let _ = progress.send("尋找影片音軌");
                            let audio = video::audio_tracks(path, &transcribe_cancel)?;
                            let prior = if let Some(job) = retry_audio.as_ref() {
                                let known = audio.iter().find(|track| track.index == job.index);
                                if !known.is_some_and(|track| job.matches(path, track)) {
                                    return Err(
                                        "影片或原音軌已變更，請重新選擇影片或放棄這次救援".into()
                                    );
                                }
                                Some(job.index)
                            } else {
                                None
                            };
                            let (select, selected) = std::sync::mpsc::channel();
                            let _ = progress.send("等待選擇音軌");
                            if audio_sender
                                .send((gui_film::basename(path), audio.clone(), select, prior))
                                .is_err()
                            {
                                return Ok(None);
                            }
                            let Ok(index) = selected.recv() else {
                                return Ok(None);
                            };
                            let track = audio
                                .into_iter()
                                .find(|track| track.index == index)
                                .ok_or("這條音軌已無法使用，請重新選擇影片")?;
                            if let Some(slot) = retry_slot.or_else(|| {
                                recovery_dir.as_deref().and_then(|base| {
                                    recovery::record_audio(base, path, &track, listen)
                                })
                            }) {
                                let _ = audio_rescue_sender.send(slot);
                            }
                            let result = asr::transcribe(
                                path,
                                &track,
                                &transcribe_cancel,
                                &progress,
                                &asr_live,
                            );
                            if transcribe_cancel.load(Ordering::Relaxed) {
                                return Ok(None);
                            }
                            let label = track.label.clone();
                            let (cues, scores) = result?;
                            let transcript = subtitle_crew::model::Transcript::new(&cues, &scores);
                            (cues, track, Some(label), Some(transcript))
                        } else {
                            let index = if action == "track" {
                                path_arg_index
                            } else {
                                video::preferred(&tracks)
                            };
                            let track = tracks
                                .iter()
                                .find(|track| Some(track.index) == index)
                                .ok_or("影片沒有可用的字幕軌")?;
                            let _ = progress.send("取出影片字幕");
                            let cues = video::extract(path, track, &transcribe_cancel)?;
                            let _ = progress.send("整理影片與字幕");
                            (cues, track.clone(), None, None)
                        };
                        if let Ok(frame) = video::run(
                            dependencies::command("ffmpeg")
                                .args(["-v", "error", "-i"])
                                .arg(path)
                                .args([
                                    "-frames:v",
                                    "1",
                                    "-vf",
                                    PREVIEW_SCALE,
                                    "-f",
                                    "image2pipe",
                                    "-vcodec",
                                    "png",
                                    "-",
                                ]),
                            "ffmpeg",
                            &transcribe_cancel,
                        ) {
                            if !frame.is_empty() {
                                let _ = preview_sender.send(frame);
                            }
                        }
                        let title = if asr_track.is_some() {
                            format!("語音辨識完成 · {}", gui_film::basename(path))
                        } else {
                            format!("已開啟 {}", video_title(path, &track))
                        };
                        let subtitle_track = asr_track.is_none().then_some(track.index);
                        let asr_audio_stream = asr_track.as_ref().map(|_| track.index);
                        let _ = video_sender.send((
                            p.clone(),
                            tracks,
                            subtitle_track.unwrap_or(usize::MAX),
                        ));
                        let mut settings = gui_glossary::fresh(
                            project.settings,
                            project.glossary.complete || project.glossary.scanned > 0,
                        );
                        settings.advanced.source_language =
                            Some(track.language.clone().unwrap_or_else(|| "und".into()));
                        let _ = basename.send(gui_film::basename(path));
                        let _ = original_sender.send(p.clone());
                        Ok(Some((
                            Some(Project {
                                original_baseline: new_baseline(&cues),
                                original_path: Some(p.clone()),
                                video_fps: video::fps(path, &transcribe_cancel),
                                video_path: Some(p.clone()),
                                video_track: subtitle_track,
                                asr_track,
                                asr_audio_stream,
                                transcript,
                                cues,
                                settings,
                                series: subtitle_crew::series::Series::new_project(),
                                ..Default::default()
                            }),
                            title,
                        )))
                    })();
                    match result {
                        Ok(Some(value)) => Some(Ok(value)),
                        Ok(None) => None,
                        Err(error) => Some(Err(error)),
                    }
                }),
                "independent_import" => dialog(&["--file-selection", "--title=匯入獨立評讀 JSON"])
                    .map(|p| {
                        let data = fs::read(&p).map_err(|e| e.to_string())?;
                        let value: serde_json::Value =
                            serde_json::from_slice(&data).map_err(|e| e.to_string())?;
                        let rows: Vec<subtitle_crew::final_review::IndependentRow> =
                            serde_json::from_value(
                                value.get("rows").cloned().ok_or("缺少評讀資料")?,
                            )
                            .map_err(|e| e.to_string())?;
                        let mut updated = project;
                        let base = updated.original_baseline.as_ref().ok_or("缺少原始時間軸")?;
                        subtitle_crew::final_review::assess_independent(
                            base,
                            &updated,
                            updated.video_fps,
                            &rows,
                        )?;
                        if updated.prior_independent_review.is_none() {
                            updated.prior_independent_review = updated.independent_review.clone();
                        }
                        updated.independent_review = Some(rows);
                        Ok((Some(updated), "已匯入完整獨立評讀".to_string()))
                    }),
                "transcript_txt" | "transcript_srt" => dialog(&[
                    "--file-selection",
                    "--save",
                    "--title=另存逐字稿",
                    &suggested,
                ])
                .map(|p| {
                    let t = project.transcript.as_ref().ok_or("找不到逐字稿")?;
                    write_new(&p, t.export(&project.cues, action == "transcript_srt")?)?;
                    let label = if t.complete() {
                        "已儲存完整逐字稿"
                    } else {
                        "已另存逐字稿草稿，仍有未完成的確認或檢查"
                    };
                    Ok((None, label.to_string()))
                }),
                "original" => dialog(&[
                    "--file-selection",
                    "--save",
                    "--title=另存原文字幕",
                    &suggested,
                ])
                .map(|p| {
                    let raw = match &project.transcript {
                        Some(t) => t.original_srt(&project.cues)?,
                        None => srt::export(&project.cues, false),
                    };
                    write_new(&p, raw).map(|()| (None, "已儲存原文字幕".to_string()))
                }),
                "translation" => dialog(&["--file-selection", "--title=匯入譯文 SRT"]).map(|p| {
                    srt::read(Path::new(&p)).and_then(|data| {
                        let mut updated = project;
                        srt::pair_translation(&mut updated.cues, &data)?;
                        updated
                            .series
                            .manual_cues
                            .extend(updated.cues.iter().map(|cue| cue.id));
                        Ok((Some(updated), "已匯入譯文字幕".to_string()))
                    })
                }),
                "final_export" | "export_passed" => dialog(&[
                    "--file-selection",
                    "--save",
                    if action == "export_passed" {
                        "--title=正式匯出 SRT"
                    } else {
                        "--title=確認並匯出"
                    },
                    &suggested,
                ])
                .map(|p| {
                    let _ = output_sender.send((p, None));
                    Ok((None, String::new()))
                }),
                "export" | "export_draft" => dialog(&[
                    "--file-selection",
                    "--save",
                    "--title=輸出譯文 SRT",
                    &suggested,
                ])
                .map(|p| {
                    if project.settings.advanced.review_v6 {
                        let _ = progress.send("轉成繁中，核對譯名");
                    }
                    export_translation(&project).and_then(|text| {
                        let _ = progress.send("寫入字幕檔");
                        write_new(&p, &text).map(|()| {
                            let copy = (action == "export" && complete_export(&project, &text))
                                .then_some(text);
                            let _ = output_sender.send((p, copy));
                            let message = if action == "export_draft" {
                                "字幕副本已另存為草稿 SRT"
                            } else if project.settings.advanced.review_v6 {
                                "已存檔，鎖定字幕保留原樣"
                            } else {
                                "字幕已存檔"
                            };
                            (None, message.to_string())
                        })
                    })
                }),
                "report" => {
                    dialog(&["--file-selection", "--save", "--title=儲存品質報告"]).map(|p| {
                        let result = quality(&project);
                        let mut progress = qa::report::ReviewProgress {
                            model: if review_model.is_empty() {
                                project.settings.model.clone()
                            } else {
                                review_model.clone()
                            },
                            ..Default::default()
                        };
                        let terms = qa::terms::retained_terms(
                            &project.cues,
                            &project.settings.advanced.terms,
                        );
                        for ids in qa::review_units(&project.cues) {
                            if !ids.iter().any(|id| {
                                project
                                    .cues
                                    .iter()
                                    .any(|cue| cue.id == *id && !cue.translation.trim().is_empty())
                            }) {
                                continue;
                            }
                            progress.eligible += 1;
                            if let Some(prompt) = ids.first().and_then(|id| {
                                review_prompt_with_terms(&project, *id, &review_model, &terms)
                            }) {
                                let signature = qa::session::signature(&prompt);
                                if let Some(unit) =
                                    project.review_session.units.iter().find(|unit| {
                                        unit.ids == ids
                                            && unit.prompt == signature
                                            && unit.model == progress.model
                                    })
                                {
                                    progress.attempted += 1;
                                    if unit.succeeded {
                                        progress.succeeded += 1;
                                    } else {
                                        progress.failed += 1;
                                    }
                                }
                            }
                        }
                        progress.pending = progress.eligible.saturating_sub(progress.succeeded);
                        if !project.runs.is_empty() && project.runs.iter().all(|run| run.complete) {
                            progress.input_tokens =
                                Some(project.runs.iter().map(|run| run.prompt_tokens).sum());
                            progress.output_tokens =
                                Some(project.runs.iter().map(|run| run.completion_tokens).sum());
                            progress.estimated_cost =
                                Some(project.runs.iter().map(|run| run.cost_usd).sum());
                        }
                        let summary = qa::report::summarize(&result, progress);
                        let mut report = format!(
                            "字幕品質報告\n字幕：{}　已翻譯：{}\n\n",
                            summary.total, summary.translated
                        );
                        for finding in result.findings {
                            report.push_str(&format!("#{}：{}\n", finding.cue_id, finding.detail));
                        }
                        let terminology = project.settings.advanced.review_v5.then(|| {
                            qa::report::terminology_text(
                                &project.cues,
                                &project.settings.advanced.terms,
                            )
                        });
                        let output = if p.to_lowercase().ends_with(".json") {
                            let mut value =
                                serde_json::to_value(&summary).map_err(|e| e.to_string())?;
                            if let (Some(object), Some(terminology)) =
                                (value.as_object_mut(), terminology)
                            {
                                object.insert("terminology".into(), terminology.into());
                            }
                            serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
                        } else {
                            if let Some(terminology) = terminology {
                                report.push_str(&terminology);
                            }
                            report
                        };
                        write_new(&p, output).map(|()| (None, "已輸出品質報告".to_string()))
                    })
                }
                "advanced_import" => {
                    dialog(&["--file-selection", "--title=匯入進階設定"]).map(|path| {
                        fs::read_to_string(path)
                            .map_err(|e| e.to_string())
                            .and_then(|text| {
                                serde_json::from_str::<subtitle_crew::model::AdvancedSettings>(
                                    &text,
                                )
                                .map_err(|e| e.to_string())
                            })
                            .and_then(|advanced| {
                                advanced.tuning.validate()?;
                                Ok(advanced)
                            })
                            .map(|advanced| {
                                let mut updated = project;
                                apply_advanced_preset(&mut updated, advanced);
                                (Some(updated), "已匯入進階設定".to_string())
                            })
                    })
                }
                "advanced_export" => {
                    dialog(&["--file-selection", "--save", "--title=匯出進階設定"]).map(|path| {
                        serde_json::to_string_pretty(&advanced_preset(&project.settings.advanced))
                            .map_err(|e| e.to_string())
                            .and_then(|data| write_new(&path, data))
                            .map(|()| (None, "已匯出進階設定".to_string()))
                    })
                }
                "local" => {
                    #[cfg(not(test))]
                    let endpoint = LOCAL_ENDPOINT.to_owned();
                    #[cfg(test)]
                    let Some(endpoint) = smoke_endpoint() else {
                        return Some(Err("未設定驗收用的本機模型服務。".into()));
                    };
                    Some(subtitle_crew::film::local_model_at(&endpoint).map(|model| {
                        let mut updated = project;
                        updated.settings.endpoint = endpoint;
                        updated.settings.model = model.clone();
                        (Some(updated), format!("已接上本機模型：{model}"))
                    }))
                }
                _ => None,
            }
        });
        cx.spawn(async move |this, cx| {
            let mut action = action;
            let mut progress_tick = None;
            loop {
                if let Ok((file, tracks, select, prior)) = audio_receiver.try_recv() {
                    progress_tick = Some(Instant::now());
                    this.update(cx, |this, cx| {
                        if this.revision != revision
                            || this.audio_import.is_some()
                            || audio_cancel.load(Ordering::Relaxed)
                        {
                            return;
                        }
                        this.file_loading = None;
                        this.video_cancel = None;
                        this.audio_import = Some(gui_files::AudioImport::new(
                            file,
                            tracks,
                            select,
                            audio_cancel.clone(),
                        ));
                        if let Some(index) = prior {
                            this.select_audio_track(index, cx);
                        }
                        #[cfg(test)]
                        if smoke_endpoint().is_some() {
                            eprintln!("SMOKE_ASR_PICKER");
                        }
                        cx.notify();
                    })
                    .ok();
                }
                // Read live values first so their corresponding step labels are already queued.
                let live = asr_updates.try_iter().last();
                let next = updates.try_recv();
                let tick = progress_tick.as_mut().is_some_and(|last| {
                    if last.elapsed() < Duration::from_secs(1) {
                        return false;
                    }
                    *last = Instant::now();
                    true
                });
                if next.is_ok() || live.is_some() || tick {
                    this.update(cx, |this, cx| {
                        if this.revision != revision
                            || audio_cancel.load(Ordering::Relaxed)
                            || this
                                .audio_import
                                .as_ref()
                                .is_some_and(|audio| !audio.belongs_to(&audio_cancel))
                        {
                            return;
                        }
                        let mut changed =
                            tick && (this.audio_import.is_some() || this.file_loading.is_some());
                        for label in next.into_iter().chain(updates.try_iter()) {
                            if let Some(audio) = &mut this.audio_import {
                                audio.advance(label);
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_ASR_DEVICE {label}");
                                }
                            } else if home_file_load {
                                action = kind_receiver.try_recv().unwrap_or(action);
                                if action == "video" {
                                    this.video_cancel = Some(audio_cancel.clone());
                                }
                                let started = *progress_tick.get_or_insert_with(Instant::now);
                                if !gui_journey::FileLoading::advance(
                                    &mut this.file_loading,
                                    label,
                                    started,
                                ) {
                                    continue;
                                }
                                #[cfg(test)]
                                if smoke_file {
                                    eprintln!("SMOKE_FILE_LOADING {label}");
                                }
                            }
                            this.flow.log(label);
                            this.flow.dialog = Some((station, label));
                            changed = true;
                        }
                        if let (Some(audio), Some(event)) = (&mut this.audio_import, live) {
                            #[cfg(test)]
                            let marker = match &event {
                                asr::Live::Download { .. } => "SMOKE_ASR_LIVE_DOWNLOAD",
                                asr::Live::Extract { done, total } if *done > 0 && done < total => {
                                    "SMOKE_ASR_LIVE_EXTRACT"
                                }
                                asr::Live::Extract { .. } => "SMOKE_ASR_EXTRACT",
                                asr::Live::Speech { .. } => "SMOKE_ASR_LIVE_SPEECH",
                            };
                            if audio.update_live(event) {
                                changed = true;
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("{marker}");
                                }
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .ok();
                }
                match next {
                    Ok(_) => continue,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
            let result = work.await;
            let action = kind_receiver.try_recv().unwrap_or(action);
            #[cfg(test)]
            let hold_success_for_cancel = smoke_file
                && action == "video"
                && matches!(result, Some(Ok((Some(_), _))))
                && std::env::var_os("SUBTRANS_SMOKE_VIDEO_RACE_FILE")
                    .and_then(|path| fs::read_to_string(path).ok())
                    .is_some_and(|fixture| fixture.trim() == "race");
            #[cfg(test)]
            if hold_success_for_cancel {
                eprintln!("SMOKE_FILE_RESULT_PENDING");
                let deadline = Instant::now() + Duration::from_secs(10);
                while !audio_cancel.load(Ordering::Relaxed) {
                    assert!(Instant::now() < deadline, "成功結果待套用時未收到取消");
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                }
            }
            this.update(cx, |this, cx| {
                if this
                    .audio_import
                    .as_ref()
                    .is_some_and(|audio| !audio.belongs_to(&audio_cancel))
                {
                    return;
                }
                this.file_loading = None;
                this.video_cancel = None;
                let last_device = this
                    .flow
                    .dialog
                    .take()
                    .and_then(|(_, label)| asr::device_name(label));
                let audio = this.audio_import.take();
                let audio_cancelled = audio.is_some() && audio_cancel.load(Ordering::Relaxed);
                #[cfg(test)]
                let before_cancel = hold_success_for_cancel
                    .then(|| (this.revision, serde_json::to_value(&this.project).unwrap()));
                #[cfg(test)]
                let mut local_succeeded = false;
                if let Ok(slot) = audio_rescue_receiver.try_recv() {
                    if audio_cancelled || matches!(result, Some(Ok((Some(_), _)))) {
                        let _ = slot.retire();
                    }
                    drop(slot);
                    this.recovery.reload_pending();
                }
                if let Ok(Some(saved)) = saved_receiver.try_recv() {
                    this.saved_project = Some(saved);
                    this.progress_file = progress_file_receiver.try_recv().ok();
                }
                if audio.is_none() && audio_cancel.load(Ordering::Relaxed) {
                    this.status = "已取消影片讀取，可以重新選檔".into();
                    this.flow.log("已取消影片讀取");
                    #[cfg(test)]
                    if smoke_file {
                        eprintln!("SMOKE_FILE_CANCELLED");
                    }
                } else if audio_cancelled {
                    this.flow.log("已取消語音辨識");
                    #[cfg(test)]
                    if smoke_endpoint().is_some() {
                        eprintln!("SMOKE_ASR_CANCELLED");
                    }
                    this.status = "已取消語音辨識，原專案已保留".into();
                } else if let Some(result) = result {
                    match result {
                        Ok((Some(project), message))
                            if project_result_current(
                                action,
                                revision,
                                this.revision,
                                this.cancel.is_some() || this.starting,
                            ) =>
                        {
                            #[cfg(test)]
                            {
                                local_succeeded = action == "local";
                            }
                            let previous = std::mem::replace(&mut this.project, project);
                            if action == "translation" {
                                this.update_repair_ids();
                            }
                            if !matches!(action, "open" | "import" | "video" | "track") {
                                this.record_change(
                                    &previous,
                                    match action {
                                        "translation" => "匯入整份譯文",
                                        "series_in" => "載入跨集詞表",
                                        "glossary" | "edit_names" => "修改字庫",
                                        _ => "更新設定",
                                    },
                                );
                            }
                            if let (Some(_), Some(device), Some(track)) =
                                (&audio, last_device, &mut this.project.asr_track)
                            {
                                *track = format!("{device} · {track}");
                            }
                            this.preview_cache.invalidate();
                            if matches!(action, "open" | "import" | "video" | "track") {
                                this.recovery.clear_work(this.revision);
                                this.recovery.recovered = false;
                                if let Some(slot) = recovery_slot.clone() {
                                    this.recovery.adopt(slot);
                                }
                                this.original_path = original_receiver.try_recv().ok();
                                this.progress_file = if action == "open" {
                                    progress_file_receiver.try_recv().ok()
                                } else {
                                    None
                                };
                                this.series_panel = Default::default();
                                this.transcript = None;
                                this.video_source = if matches!(action, "video" | "track" | "open")
                                {
                                    video_receiver.try_recv().ok()
                                } else {
                                    None
                                };
                                #[cfg(test)]
                                if let Some(index) = this.project.video_track {
                                    eprintln!("SMOKE_VIDEO_TRACK {index}");
                                }
                                this.flow = Flow::default();
                                this.translation_time = TranslationTime::default();
                                this.restore_repair();
                                this.inline_editor = None;
                                this.flow.log(format!(
                                    "{} · 讀入 {} 句",
                                    if audio.is_some() {
                                        "語音辨識完成"
                                    } else if action == "video" {
                                        "取出影片字幕"
                                    } else if action == "open" {
                                        "開啟進度"
                                    } else {
                                        "開啟字幕"
                                    },
                                    this.project.cues.len()
                                ));
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_FILE_LOADED");
                                }
                                this.no_file = false;
                                this.job_error = false;
                                this.output_path = None;
                                this.preview_frame =
                                    preview_receiver.try_recv().ok().map(|bytes| {
                                        Arc::new(gpui::Image::from_bytes(
                                            gpui::ImageFormat::Png,
                                            bytes,
                                        ))
                                    });
                                this.file_title = message.clone();
                                this.lookup = gui_film::Lookup::new(
                                    selected_file.try_recv().unwrap_or_default(),
                                );
                                this.history = Default::default();
                                this.filter = false;
                                this.issue_filter = false;
                                this.selected = 0;
                            }
                            if matches!(
                                action,
                                "open"
                                    | "settings"
                                    | "import"
                                    | "video"
                                    | "track"
                                    | "series_in"
                                    | "edit_names"
                                    | "glossary"
                            ) {
                                this.restore_review();
                            }
                            if matches!(action, "open" | "import" | "video" | "track") {
                                this.saved_project = if audio.is_some() || recovery_slot.is_some() {
                                    None
                                } else {
                                    serde_json::to_string(&this.project).ok()
                                };
                                this.show_preview = matches!(action, "video" | "track");
                                this.track_menu = false;
                                this.draft_prompt = false;
                                this.final_review = None;
                                this.final_resume = None;
                            }
                            this.mode = this.project.settings.advanced.mode;
                            if this.filter {
                                this.selected = this
                                    .project
                                    .cues
                                    .iter()
                                    .position(|c| c.translation.is_empty())
                                    .unwrap_or(this.project.cues.len());
                            } else if this.selected >= this.project.cues.len() {
                                this.selected = 0;
                            }
                            this.revision += 1;
                            if action == "open" {
                                this.restore_passed_review();
                            }
                            if matches!(action, "open" | "import" | "video" | "track" | "glossary")
                                && this.journey != gui_journey::Journey::Workbench
                            {
                                this.journey = this.current_journey();
                            }
                            #[cfg(all(test, windows))]
                            if home_file_load && action == "import" && windows_gui_smoke() {
                                assert!(this.journey == gui_journey::Journey::Ready);
                                assert_eq!(this.project.cues.len(), 2);
                                assert!(!project_changed(
                                    &this.project,
                                    this.saved_project.as_deref(),
                                ));
                                let (id, version) = {
                                    let first = &this.project.cues[0];
                                    (first.id, first.version)
                                };
                                assert!(engine::apply_translation(
                                    &mut this.project,
                                    id,
                                    version,
                                    "驗收用未存譯文".into(),
                                ));
                                this.revision += 1;
                                this.preview_cache.invalidate();
                                assert!(project_changed(
                                    &this.project,
                                    this.saved_project.as_deref(),
                                ));
                                eprintln!("SMOKE_WINDOWS_DIRTY");
                            }
                            #[cfg(not(test))]
                            if matches!(action, "import" | "video")
                                && may_update_local_model(
                                    &this.project.settings.endpoint,
                                    &this.project.settings.model,
                                )
                            {
                                this.detect_local_model(cx);
                            }
                            this.flow.error = None;
                            this.flow.stopped = false;
                            this.status = message;
                            if action == "independent_import" {
                                this.open_final_review(cx);
                            }
                            if action == "glossary" && !this.project.glossary.pending.is_empty() {
                                this.open_editor("glossary_details", cx);
                            }
                        }
                        Ok((Some(_), _)) => this.status = "資料已變更，操作結果未套用".into(),
                        Ok((None, message)) => {
                            if action == "close" {
                                if this.revision == revision
                                    && !project_changed(&this.project, closing_snapshot.as_deref())
                                    && this.cancel.is_none()
                                    && !this.starting
                                    && this.inline_editor.is_none()
                                    && !this.transcript_dirty(cx)
                                {
                                    this.recovery.clear_work(revision);
                                    this.final_review = None;
                                    #[cfg(all(test, windows))]
                                    if dirty && windows_gui_smoke() {
                                        eprintln!("SMOKE_WINDOWS_CLOSE_CONFIRMED");
                                    }
                                    cx.quit();
                                    return;
                                }
                                this.status = "工作狀態已變更，請確認後再關閉程式".into();
                                cx.notify();
                                return;
                            }
                            if matches!(action, "final_export" | "export_passed") {
                                if let Ok((path, _)) = output_receiver.try_recv() {
                                    if action == "export_passed" {
                                        this.export_passed(&path, revision, cx);
                                    } else {
                                        this.commit_final_review(&path, cx);
                                    }
                                }
                                return;
                            }
                            if action == "save" {
                                this.progress_file = progress_file_receiver.try_recv().ok();
                            }
                            if action == "save" && this.revision == revision {
                                this.recovery.clear_work(revision);
                                this.recovery.recovered = false;
                                this.saved_project = serde_json::to_string(&this.project).ok();
                            }
                            if matches!(action, "export" | "export_draft") {
                                this.track_menu = false;
                                this.draft_prompt = false;
                            }
                            #[cfg(test)]
                            if matches!(
                                action,
                                "save"
                                    | "export_draft"
                                    | "original"
                                    | "transcript_txt"
                                    | "transcript_srt"
                            ) && smoke_endpoint().is_some()
                            {
                                eprintln!("SMOKE_SAVED {action}");
                            }
                            if action == "export" {
                                let (path, text) = output_receiver.try_recv().ok().unzip();
                                this.output_path = path;
                                let copy = text.flatten();
                                this.flow.exported = copy.as_ref().map(|_| revision);
                                this.flow.record_export(copy);
                                #[cfg(test)]
                                if smoke_endpoint().is_some() {
                                    eprintln!("SMOKE_JOURNEY exported");
                                }
                                this.flow.log("字幕檔寫入成功");
                                this.flow.exported_pending = None;
                                if this.revision == revision && this.cancel.is_none() {
                                    this.flow.stopped = false;
                                    this.flow.error = None;
                                }
                            }
                            this.status = message;
                        }
                        Err(error) => {
                            #[cfg(test)]
                            if smoke_file && audio.is_none() {
                                eprintln!("SMOKE_FILE_FAILED");
                            }
                            this.flow.log(if audio.is_some() {
                                "語音辨識失敗".into()
                            } else {
                                format!("{task} · 失敗")
                            });
                            this.status = if audio.is_some() {
                                format!("操作失敗：{error}。可重選影片再試，或匯入外掛 SRT")
                            } else if action == "close" {
                                format!("關閉前儲存失敗：{error}")
                            } else if action == "local" {
                                error
                            } else {
                                format!("操作失敗：{error}")
                            };
                        }
                    }
                } else {
                    #[cfg(all(test, windows))]
                    if action == "close" && windows_gui_smoke() {
                        assert!(project_changed(
                            &this.project,
                            this.saved_project.as_deref()
                        ));
                        eprintln!("SMOKE_WINDOWS_CLOSE_CANCELLED");
                    }
                    #[cfg(test)]
                    if smoke_file {
                        eprintln!("SMOKE_FILE_CANCELLED");
                    }
                    this.flow.log(format!("{task} · 已取消"));
                    this.status = format!("已取消{task}");
                }
                #[cfg(test)]
                if let Some((revision, project)) = before_cancel {
                    assert_eq!(this.revision, revision);
                    assert_eq!(serde_json::to_value(&this.project).unwrap(), project);
                    eprintln!("SMOKE_FILE_PROJECT_PRESERVED");
                }
                #[cfg(test)]
                if action == "close" && smoke_endpoint().is_some() {
                    eprintln!("SMOKE_CLOSE_KEPT");
                }
                if action == "local" {
                    this.settings_local_notice = Some((this.revision, this.status.clone()));
                    #[cfg(test)]
                    if smoke_local {
                        let event = if local_succeeded { "SUCCESS" } else { "FAILED" };
                        let model = this.project.settings.model.as_str();
                        let endpoint = this.project.settings.endpoint.as_str();
                        assert!(
                            matches!(model, "mock" | "mock-alt") && valid_smoke_endpoint(endpoint)
                        );
                        eprintln!(
                            "SMOKE_LOCAL_{event} model={model} endpoint={endpoint} notice={}",
                            this.status
                        );
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Studio {
    fn render_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some(page) = self.update_page(cx) {
            return page;
        }
        if self.audio_import.is_some() {
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            return self.audio_import_page(cx);
        }
        if self.transcript.is_some() {
            return self.transcript_page(window, cx);
        }
        let repair_editor = self.repair_editor_target().is_some();
        if let Some(editor) = &mut self.inline_editor {
            if editor.needs_focus {
                editor.needs_focus = false;
                window.focus(&editor.first.read(cx).focus_handle(cx), cx);
            }
            if !repair_editor {
                return self.editor_page(cx);
            }
        }
        if self.ass_panel.is_some() {
            if !self.focus.is_focused(window) {
                window.focus(&self.focus, cx);
            }
            return self.ass_page(cx);
        }
        if self.trial.is_some() {
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            return self.trial_page(cx);
        }
        if self.series_panel.active {
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            return self.series_page(cx);
        }
        if !repair_editor && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        if self.history.visible {
            return self.history_panel(cx);
        }
        if self.final_review.is_some() {
            return self.final_review_page(cx);
        }
        if self.models.visible {
            return self.model_page(cx);
        }
        if self.show_settings {
            return self.settings_page(cx);
        }
        if self.lookup.open() {
            return self.film_page(cx);
        }
        if self.journey != gui_journey::Journey::Workbench {
            let page = self.journey_render(window, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .when(
                    self.journey == gui_journey::Journey::Review
                        && (self.status == "已儲存專案"
                            || self.status.starts_with("關閉前儲存失敗")),
                    |view| {
                        view.child(
                            div()
                                .px_4()
                                .py_2()
                                .bg(rgb(0xfff4e8))
                                .child(self.status.clone()),
                        )
                    },
                )
                .child(div().flex_1().min_h_0().child(page));
        }
        if self.no_file {
            return div()
                .size_full()
                .track_focus(&self.focus)
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(0xfaf3e7))
                .text_color(rgb(0x432d26))
                .font_family(UI_FONT)
                .child(
                    div()
                        .w(px(1120.))
                        .max_w_full()
                        .p_8()
                        .rounded_lg()
                        .bg(rgb(0xfffdf9))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_4()
                        .child(buddy::buddy(80.))
                        .child(
                            div()
                                .text_xl()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("把影片字幕翻成繁中"),
                        )
                        .child(self.flow_strip(0, 0, cx))
                        .child(
                            div()
                                .id(("home_review_version", 11usize))
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(if self.project.settings.advanced.review_v11 {
                                    0xffe7cd
                                } else {
                                    0xf4e6d5
                                }))
                                .child("智慧審校")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.cancel.is_none() && !this.starting {
                                        select_gui_review(&mut this.project);
                                        #[cfg(test)]
                                        if smoke_endpoint().is_some() {
                                            eprintln!("SMOKE_HOME_VERSION 11");
                                        }
                                        this.revision += 1;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(self.dependency_notice(cx))
                        .child(
                            div()
                                .id("journey_home_return")
                                .cursor_pointer()
                                .text_color(rgb(0xad452a))
                                .child("返回引導")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_tuning = false;
                                    this.journey = gui_journey::Journey::Home;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_center()
                                .gap_4()
                                .child(
                                    div()
                                        .id("first_video")
                                        .cursor_pointer()
                                        .px_5()
                                        .py_3()
                                        .rounded_lg()
                                        .bg(rgb(0xad452a))
                                        .text_color(rgb(0xfffdf9))
                                        .child("選影片")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action("video", cx)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("first_import")
                                        .cursor_pointer()
                                        .px_5()
                                        .py_3()
                                        .rounded_lg()
                                        .bg(rgb(0xad452a))
                                        .text_color(rgb(0xfffdf9))
                                        .child("開字幕檔")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.action("import", cx)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .id("first_open")
                                .cursor_pointer()
                                .px_4()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child("開啟進度")
                                .on_click(cx.listener(|this, _, _, cx| this.action("open", cx))),
                        )
                        .when(self.status != "準備好了", |card| {
                            card.child(div().text_color(rgb(0xa65e16)).child(self.status.clone()))
                        }),
                );
        }
        if self.filter
            && !self
                .project
                .cues
                .get(self.selected)
                .is_some_and(|cue| cue.translation.is_empty())
        {
            self.selected = self
                .project
                .cues
                .iter()
                .position(|cue| cue.translation.is_empty())
                .unwrap_or(self.project.cues.len());
        }
        let count = self.project.cues.len();
        let pending = self
            .project
            .cues
            .iter()
            .filter(|c| c.translation.trim().is_empty())
            .count();
        if self
            .quality_report
            .as_ref()
            .is_none_or(|(revision, _)| *revision != self.revision)
        {
            let report = self.quality_cache.refresh(
                &self.project.cues,
                &qa::terms::retained_terms(
                    &self.project.cues,
                    &self.project.settings.advanced.terms,
                ),
                &self.project.settings.advanced.qa_options,
            );
            self.quality_report = Some((self.revision, report));
        }
        let report = &self
            .quality_report
            .as_ref()
            .expect("quality report initialized")
            .1;
        if self
            .issue_cache
            .as_ref()
            .is_none_or(|(revision, _)| *revision != self.revision)
        {
            self.issue_cache = Some((
                self.revision,
                gui_review::issue_ids(
                    &self.project,
                    report,
                    &self.suggestions,
                    &self.suggestion_prompts,
                    &self.review_model,
                ),
            ));
        }
        let issue_ids = &self
            .issue_cache
            .as_ref()
            .expect("issue cache initialized")
            .1;
        let issues = issue_ids.len();
        if (self.issue_filter && issues == 0 && pending == 0) || (self.filter && pending == 0) {
            self.issue_filter = false;
            self.filter = false;
            if self.selected >= count && count > 0 {
                self.selected = count - 1;
            }
        }
        let first_issue = self
            .project
            .cues
            .iter()
            .position(|cue| issue_ids.contains(&cue.id))
            .unwrap_or(self.project.cues.len());
        if self.issue_filter
            && !self
                .project
                .cues
                .get(self.selected)
                .is_some_and(|cue| issue_ids.contains(&cue.id))
        {
            self.selected = self
                .project
                .cues
                .iter()
                .position(|cue| issue_ids.contains(&cue.id))
                .unwrap_or(self.project.cues.len());
        }
        let selected = self
            .project
            .cues
            .get(self.selected)
            .cloned()
            .unwrap_or_default();
        let selected_findings = report
            .findings
            .iter()
            .filter(|f| f.cue_id == selected.id && !selected.translation.trim().is_empty())
            .map(|f| f.detail.clone())
            .collect::<Vec<_>>()
            .join("\n");
        let suggestion = self
            .suggestions
            .iter()
            .find(|s| {
                s.cue_id == selected.id
                    && review_prompt(&self.project, s.cue_id, &self.review_model).as_ref()
                        == self.suggestion_prompts.get(&s.cue_id)
            })
            .cloned();
        let needs_v11 =
            self.project.settings.advanced.v11.quality > 0 && !self.project.v11.complete;
        let finished = self.current_export().is_some();
        let quick_export = !finished && self.can_quick_export(pending);
        let repairing = !self.project.repair_ids.is_empty();
        let next_step = if repairing {
            "start_main"
        } else {
            next_step(self.no_file, count, pending + usize::from(needs_v11))
        };
        let start_label = if self.workflow_state(pending, issues)
            == gui_studio::WorkflowState::Cancelling
        {
            "正在取消".into()
        } else if self.cancel.is_some() {
            "取消任務".into()
        } else if self.starting {
            "準備中…".into()
        } else if self.repair_ready() {
            "2 繼續審校".into()
        } else if repairing {
            format!(
                "2 AI 補翻剩下 {} 句",
                repair_targets(&self.project, None, None).len()
            )
        } else if self.offer_corrected_translation() {
            "2 用校對稿翻譯".into()
        } else if pending > 0
            && pending < count
            && (self.project.original_baseline.is_some()
                || !self.project.settings.advanced.review_v9
                || self.project.glossary.complete)
        {
            self.workflow_state(pending, issues).action(pending)
        } else if self.project.settings.advanced.review_v9
            && !self.project.glossary.complete
            && pending > 0
        {
            "2 整理名詞再翻譯".into()
        } else {
            workbench_start_label(count, pending, self.project.smart_checkpoint.is_some()).into()
        };
        let rows = self
            .project
            .cues
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (!self.filter || c.translation.is_empty())
                    && (!self.issue_filter || issue_ids.contains(&c.id))
            })
            .map(|(index, cue)| {
                let active = index == self.selected;
                div()
                    .id(index)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = index;
                        cx.notify();
                    }))
                    .flex()
                    .gap_4()
                    .p_4()
                    .border_b_1()
                    .border_color(rgb(0xe5d5c5))
                    .bg(rgb(if active { 0xffe7cd } else { 0xfffdf9 }))
                    .hover(|style| style.bg(rgb(0xfff2e3)))
                    .child(
                        div()
                            .w(px(12.))
                            .flex_shrink_0()
                            .text_color(rgb(if cue.translation.trim().is_empty() {
                                0xb18e64
                            } else if issue_ids.contains(&cue.id) {
                                0xd27647
                            } else {
                                0x449d85
                            }))
                            .child("●"),
                    )
                    .child(
                        div()
                            .w(px(105.))
                            .flex_shrink_0()
                            .text_color(rgb(0x806d62))
                            .child(format!(
                                "#{}  {:02}:{:02}.{:03}",
                                cue.id,
                                cue.start_ms / 60000,
                                cue.start_ms / 1000 % 60,
                                cue.start_ms % 1000
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(cue.original.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_color(rgb(if cue.translation.is_empty() {
                                0xa65e16
                            } else {
                                0x432d26
                            }))
                            .child(if cue.translation.is_empty() {
                                "尚未翻譯".to_string()
                            } else {
                                cue.translation.clone()
                            }),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.history_shortcut(event, window, cx) { return; }
                if event.keystroke.key != "up" && event.keystroke.key != "down" {
                    return;
                }
                let issue_ids = this.issue_cache.as_ref().filter(|(revision, _)| *revision == this.revision).map(|(_, ids)| ids.clone()).unwrap_or_else(|| {
                    gui_review::issue_ids(&this.project, &quality(&this.project), &this.suggestions, &this.suggestion_prompts, &this.review_model)
                });
                let visible: Vec<usize> = this
                    .project
                    .cues
                    .iter()
                    .enumerate()
                    .filter(|(_, cue)| {
                        (!this.filter || cue.translation.is_empty())
                            && (!this.issue_filter || issue_ids.contains(&cue.id))
                    })
                    .map(|(index, _)| index)
                    .collect();
                if visible.is_empty() {
                    return;
                }
                let position = visible
                    .iter()
                    .position(|index| *index == this.selected)
                    .unwrap_or(0);
                let next = if event.keystroke.key == "up" {
                    position.saturating_sub(1)
                } else {
                    (position + 1).min(visible.len() - 1)
                };
                this.selected = visible[next];
                cx.notify();
            }))
            .flex()
            .flex_col()
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family(UI_FONT)
            .child(self.dependency_notice(cx))
            .when(self.draft_prompt, |panel| panel.child(self.draft_panel(cx)))
            .child(
                div()
                    .min_h(px(58.))
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .bg(rgb(0xfffdf9))
                    .border_b_1()
                    .border_color(rgb(0xe5d5c5))
                    .child(
                        div()
                            .w(px(276.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .gap_2()
                                    .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window)
                                    .child(gui_journey::crew_logo())
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(rgb(0x432d26))
                                            .child("字幕小隊"),
                                    ),
                            )
                            .when(quick_export, |title| {
                                title.child(self.quick_export_button("workbench_quick_export", cx))
                            }),
                    )
                    .children(
                        [
                            ("import", "1 開字幕檔  →"),
                            ("start_main", "2 翻成繁中  →"),
                            ("export", if self.final_ready() { "3 查看終審" } else if self.project.original_baseline.is_some() {
                                "3 集中終審"
                            } else {
                                "3 存成字幕"
                            }),
                            ("open", "開啟進度"),
                            ("save", "儲存進度"),
                        ]
                        .into_iter()
                        .map(|(id, label)| {
                            let primary = !finished && id == next_step && self.cancel.is_none()
                                && (id != "export" || !quick_export)
                                && (repairing || pending > 0 || issues == 0 || needs_v11);
                            div()
                                .id(id)
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(if primary { 0xad452a } else { 0xffe7cd }))
                                .text_color(rgb(if primary { 0xfffdf9 } else { 0x432d26 }))
                                .child(if id == "start_main" { start_label.clone() } else { label.to_string() })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if id == "start_main" {
                                        if this.cancel.is_some() { this.cancel_job(); this.status = "正在取消，已完成的字幕會保留".into(); cx.notify(); } else if !this.starting { this.start_from_source(cx); }
                                    } else {
                                        this.action(id, cx);
                                    }
                                }))
                        }),
                    )
                    .when(self.project.video_path.is_some() && self.cancel.is_none() && !self.starting,|header|header.child(self.transcript_button("workbench_transcript",cx)))
                    .when(self.project.asr_track.is_some(), |header| {
                        header.child(self.original_srt_button("workbench_original_srt", cx))
                    })
                    .when(!finished && self.final_ready(), |header| header.child(div().id("workbench_export_passed").cursor_pointer().px_2().py_1().rounded_md().bg(rgb(0xad452a)).text_color(rgb(0xffffff)).child("正式匯出 SRT").on_click(cx.listener(|this,_,_,cx| this.action("export_passed", cx)))))
                    .when(!repairing && pending == 0 && issues > 0 && !needs_v11 && !self.final_ready(), |header| header.child(div().id("check_issues_next").cursor_pointer().px_3().py_2().rounded_md().bg(rgb(0xad452a)).text_color(rgb(0xfffdf9)).child(format!("檢查 {} 句", issues)).on_click(cx.listener(move |this, _, _, cx| { this.filter = false; this.issue_filter = true; this.selected = first_issue; cx.notify(); }))))
                    .child(div().id("journey_return").cursor_pointer().px_2().py_1().rounded_md().bg(rgb(0xffe7cd)).child("返回引導").on_click(cx.listener(|this, _, _, cx| { this.show_tuning = false; this.journey = this.current_journey(); cx.notify(); })))
                    .child(
                        div()
                            .id("toggle_tools")
                            .ml_auto()
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child(if self.show_tools {
                                "收起更多工具"
                            } else {
                                "更多工具"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_tools = !this.show_tools;
                                cx.notify();
                            })),
                    )
                    .when(self.show_tools, |header| {
                        header.child(
                            div().flex().flex_wrap().gap_1().children(
                                [
                                    ("video", "更換影片"),
                                    ("original", "另存原文字幕"),
                                    ("translation", "匯入譯文"),
                                    ("report", "報告"),
                                    ("batch", "批次"),
                                    ("local", "使用本機服務"),
                                    ("settings", "設定"),
                                    ("advanced", "進階"),
                                ]
                                .into_iter()
                                .filter(|(id, _)| *id != "original" || self.project.asr_track.is_none())
                                .map(|(id, label)| {
                                    div()
                                        .id(id)
                                        .cursor_pointer()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(0xf4e6d5))
                                        .child(label)
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| this.action(id, cx)),
                                        )
                                }),
                            ),
                        )
                    }),
            )
            .when(self.show_tools, |view| view.child(
                div().id("tool_settings_scroll").mx_4().max_h(px(180.)).overflow_y_scroll().child(div().flex().gap_2().items_center().children([("series_in","沿用字庫"),("glossary","核對名詞"),("edit_names","編輯字庫"),("series_out","另存字庫"),("series_manage","跨集譯名"),("trial","試譯")].into_iter().map(|(id,name)|div().id(id).cursor_pointer().px_2().py_1().rounded_md().bg(rgb(0xffe7cd)).child(name).on_click(cx.listener(move|this,_,_,cx|this.action(id,cx))))).child(self.ass_button("tools_ass",cx)).child(format!("{} 個詞 · {} 個待確認",self.project.settings.advanced.terms.len(),self.project.glossary.pending.len()))).child(div().id("toggle_tuning").cursor_pointer().py_1()
                    .child(if self.show_tuning { "收起模型參數" } else { "模型參數" })
                    .on_click(cx.listener(|this, _, _, cx| { this.show_tuning = !this.show_tuning; cx.notify(); })))
                    .when(self.show_tuning, |view| view.child(
                        div().flex().flex_col().gap_1().p_2().rounded_md().bg(rgb(0xfff2e3))
                            .child(div().flex().flex_wrap().gap_1().items_center()
                                .child("新譯文用全形標點")
                                .children([(false, "關閉"), (true, "開啟")].into_iter().map(|(enabled, label)| {
                                    div().id(("chinese_punctuation", enabled as usize)).px_2().rounded_md()
                                        .bg(rgb(if self.project.settings.advanced.postprocess.chinese_punctuation == enabled { 0xffe7cd } else { 0xfffdf9 }))
                                        .child(label).on_click(cx.listener(move |this, _, _, cx| {
                                            if set_chinese_punctuation(&mut this.project, this.cancel.is_some() || this.starting, enabled) {
                                                if std::env::var_os("SUBTRANS_SMOKE_ENDPOINT").is_some() { eprintln!("SMOKE_CHINESE_PUNCTUATION {}", if enabled { "ON" } else { "OFF" }); }
                                                this.revision += 1;
                                                cx.notify();
                                            }
                                        }))
                                }))
                                .child(div().text_sm().child(if self.cancel.is_some() || self.starting { "翻譯進行中不能更改" } else { "只處理新譯文，含英數的行保留原標點" })))
                            .children([("故事", "v11_story_model"), ("編輯", "v11_editor_model"), ("評審", "v11_judge_model")].into_iter().enumerate().map(|(role, (name, action))| {
                                let options = &self.project.settings.advanced.v11;
                                let model = match role { 0 => &options.story_model, 1 => &options.editor_model, _ => &options.judge_model };
                                let tuning = v11_tuning(options, role);
                                div().flex().flex_wrap().gap_1().items_center()
                                    .child(format!("{name}模型"))
                                    .child(div().id(("v11_model", role)).cursor_pointer().px_2().bg(rgb(0xfffdf9)).child(if model.is_empty() { "沿用翻譯模型".to_string() } else { model.clone() }).on_click(cx.listener(move |this, _, _, cx| { if this.cancel.is_none() && !this.starting { this.action(action, cx); } })))
                                    .child(if self.project.settings.advanced.tuning.thinking.is_some() { "思考（全域優先）" } else { "思考" })
                                    .children([("自動", None), ("關", Some(false)), ("低", Some(true)), ("中", Some(true)), ("高", Some(true))].into_iter().enumerate().map(|(i, (label, thinking))| {
                                        let effort = match i { 2 => Some("low"), 3 => Some("medium"), 4 => Some("high"), _ => None };
                                        div().id(("v11_thinking", role * 5 + i)).cursor_pointer().px_2().bg(rgb(if tuning.thinking == thinking && tuning.effort.as_deref() == effort { 0xffe7cd } else { 0xfffdf9 })).child(label).on_click(cx.listener(move |this, _, _, cx| {
                                            if this.cancel.is_none() && !this.starting { let t = v11_tuning_mut(&mut this.project.settings.advanced.v11, role); t.thinking = thinking; t.effort = effort.map(str::to_string); this.revision += 1; cx.notify(); }
                                        }))
                                    }))
                                    .child("溫度")
                                    .children([("預設", None), ("0", Some(0.0)), ("0.1", Some(0.1)), ("0.2", Some(0.2)), ("0.6", Some(0.6)), ("1", Some(1.0))].into_iter().enumerate().map(|(i, (label, value))| {
                                        div().id(("v11_temperature", role * 6 + i)).cursor_pointer().px_2().bg(rgb(if tuning.temperature == value { 0xffe7cd } else { 0xfffdf9 })).child(label).on_click(cx.listener(move |this, _, _, cx| {
                                            if this.cancel.is_none() && !this.starting { v11_tuning_mut(&mut this.project.settings.advanced.v11, role).temperature = value; this.revision += 1; cx.notify(); }
                                        }))
                                    }))
                            }))
                            .when(self.project.settings.advanced.review_v11, |view| view.child(div().flex().gap_2().child("智慧審校並行數").children([1usize, 2].into_iter().map(|n| {
                                div().id(("smart_concurrency", n)).cursor_pointer().px_2().rounded_md()
                                    .bg(rgb(if self.project.settings.advanced.smart_concurrency == n { 0xffe7cd } else { 0xfffdf9 }))
                                    .child(n.to_string()).on_click(cx.listener(move |this, _, _, cx| {
                                        if this.cancel.is_none() && !this.starting { this.project.settings.advanced.smart_concurrency = n; this.revision += 1; cx.notify(); }
                                    }))
                            }))))
                            .child(div().text_sm().child(if self.project.settings.advanced.review_v11 { "先分辨風險，再依需要核對譯文；無法確認的留給你看。" } else if self.project.settings.advanced.review_v10 { "先看前後句，再對照誰做了什麼。快速模式會跳過第二次核對。" } else if self.project.settings.advanced.review_v9 { "開始翻譯會先找出名詞。只要確認有疑問的詞，翻完再核對一次。" } else if self.project.settings.advanced.review_v8 { "先對照詞表，再看修改前後。兩次都認同才推薦，沒把握的留給你看。" } else if self.project.settings.advanced.review_v7 { "連著前後句看誰做了什麼，漏掉的修改再看一次。存字幕時轉成臺灣繁體。" } else if self.project.settings.advanced.review_v6 { "分開看每句，有關連的句子一起改。難句再多想一步。簡繁都能審，存字幕時由 OpenCC 轉成臺灣繁體。" } else { "自動思考會依難度調整；手動設定優先。切換方式會作廢舊建議。" }))
                            .child(self.model_controls(cx))
                    ))
            ))
            .when(self.show_tools && self.show_tuning, |view| view.child(div().mx_4().text_sm().child("模型參數區可向下捲動，查看更多設定。")))
            .child(div().mx_4().flex().flex_wrap().gap_2().items_center().child("審校流程").child(
                div().id(("quick_review_version", 11usize)).cursor_pointer().px_2().py_1().rounded_md()
                    .bg(rgb(if self.project.settings.advanced.review_v11 { 0xffe7cd } else { 0xf4e6d5 }))
                    .child("智慧審校").on_click(cx.listener(|this, _, _, cx| {
                        if this.cancel.is_none() && !this.starting && (!this.project.settings.advanced.review_v11 || this.project.settings.advanced.v11.quality > 0) {
                            let previous = this.project.clone();
                            select_gui_review(&mut this.project);
                            this.record_change(&previous, "切換審校方式");
                            this.flow.begin();
                            this.revision += 1;
                            #[cfg(test)]
                            if smoke_endpoint().is_some() { eprintln!("SMOKE_QUICK_VERSION 11"); }
                            cx.notify();
                        }
                    }))
            ))
            .when(self.project.settings.advanced.review_v11, |view| view.child(div().mx_4().text_sm().child("先分辨風險，再依需要核對譯文。")))
            .when(!self.project.settings.advanced.review_v11, |view| view.child(div().mx_4().flex().flex_wrap().gap_2().items_center().child("舊版故事校訂").children(
                [(0u8, "快速"), (1, "精緻"), (2, "極致")].into_iter().map(|(quality, label)| {
                    div().id(("quality", quality as usize)).cursor_pointer().px_2().py_1().rounded_md()
                        .bg(rgb(if self.project.settings.advanced.v11.quality == quality { 0xffe7cd } else { 0xf4e6d5 }))
                        .child(label).on_click(cx.listener(move |this, _, _, cx| {
                            if this.cancel.is_none() && !this.starting && !this.project.settings.advanced.review_v11 {
                                select_story_quality(&mut this.project, quality);
                                this.revision += 1;
                                cx.notify();
                            }
                        }))
                })
            ).when(self.project.settings.advanced.v11.quality > 0, |row| row.children([(false, false, false, false, "整段快看"), (true, false, false, false, "逐句細看"), (true, true, false, false, "獨立重譯"), (true, true, true, false, "多版比對（試用）"), (true, true, true, true, "語意重審（試用）")].into_iter().enumerate().map(|(index, (deep, independent, ranked, semantic, label))| {
                div().id(("v11_depth", index)).cursor_pointer().px_2().py_1().rounded_md()
                    .bg(rgb(if (self.project.settings.advanced.v11.deep, self.project.settings.advanced.v11.independent, self.project.settings.advanced.v11.ranked, self.project.settings.advanced.v11.semantic) == (deep, independent, ranked, semantic) { 0xffe7cd } else { 0xf4e6d5 }))
                    .child(label).on_click(cx.listener(move |this, _, _, cx| {
                        if this.cancel.is_none() && !this.starting && select_v11_depth(&mut this.project, deep, independent, ranked, semantic) {
                            if std::env::var_os("SUBTRANS_SMOKE_ENDPOINT").is_some() { eprintln!("SMOKE_V11_DEPTH {index}"); }
                            this.revision += 1; cx.notify();
                        }
                    }))
            }))).child(div().text_sm().child(if self.project.settings.advanced.v11.quality == 0 && self.project.settings.advanced.review_v10 { "先核對名詞，再看前後文。" } else if self.project.settings.advanced.v11.semantic { "先比較多版，再讀前後文找錯誤、改口語；平手保留原稿。" } else if self.project.settings.advanced.v11.ranked { "再翻兩版，換順序比兩次。意見不同就留原句。" } else if self.project.settings.advanced.v11.independent { "不看初稿再譯，比較新舊，不全覆寫。" } else if self.project.settings.advanced.v11.deep { "逐句核對前後譯文。" } else { "整段查看並找出問題。" }))))
            .when(!self.project.v11.pending.is_empty() || !self.project.v11.conflicts.is_empty(), |view| view.child(div().mx_4().id("v11_pending").cursor_pointer().child(format!("{} 項待確認，點此查看", self.project.v11.pending.len() + self.project.v11.conflicts.len())).on_click(cx.listener(|this, _, _, cx| {
                if let Some(index) = this.project.v11.pending.first().copied().or_else(|| this.project.v11.conflicts.first().map(|item| item.id)).and_then(|id| this.project.cues.iter().position(|cue| cue.id == id)) { this.selected = index; this.filter = false; this.issue_filter = false; this.show_v11_changes = true; cx.notify(); }
            }))))
            .when(self.project.v11.complete || !self.project.v11.records.is_empty() || !self.project.v11.conflicts.is_empty(), |view| view.child(
                div().mx_4().flex().flex_col().gap_1()
                    .child(div().id("v11_changes").cursor_pointer().child(format!("{} · 改善 {} 句，待確認 {} 項", if self.show_v11_changes { "收起改善紀錄" } else { "查看改善與還原" }, self.project.v11.applied, self.project.v11.pending.len() + self.project.v11.conflicts.len())).on_click(cx.listener(|this, _, _, cx| { this.show_v11_changes = !this.show_v11_changes; cx.notify(); })))
                    .when(self.show_v11_changes && !self.project.v11.conflicts.is_empty(), |view| view.child(div().id("v11_conflicts").max_h(px(90.)).overflow_y_scroll().children(self.project.v11.conflicts.iter().enumerate().map(|(index, conflict)| {
                        let id = conflict.id;
                        div().id(("v11_conflict", index)).cursor_pointer().child(format!("待查 #{} · {}：{} · 原文：{} · 建議譯名：{}", id, conflict.kind, conflict.claim, conflict.quote, conflict.preferred)).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(position) = this.project.cues.iter().position(|cue| cue.id == id) { this.selected = position; this.filter = false; this.issue_filter = false; cx.notify(); }
                        }))
                    }))))
                    .when(self.show_v11_changes, |view| view.child(div().id("v11_records").max_h(px(130.)).overflow_y_scroll().children(self.project.v11.records.iter().enumerate().map(|(index, record)| {
                        let can_restore = can_restore_v11(&self.project, index);
                        div().flex().flex_wrap().gap_2().child(format!("#{} · {} · {} → {}", record.id, record.outcome, record.original, record.proposed))
                            .when(can_restore, |row| row.child(div().id(("v11_restore", index)).cursor_pointer().px_2().bg(rgb(0xffe7cd)).child("還原這句").on_click(cx.listener(move |this, _, _, cx| {
                                if this.cancel.is_none() && !this.starting {
                                    let id = this.project.v11.records[index].id;
                                    if restore_v11(&mut this.project, index) {
                                        this.revision += 1;
                                        this.restore_review();
                                        this.status = format!("已還原字幕 #{}", id);
                                    }
                                    cx.notify();
                                }
                            }))))
                    }))))
            ))
            .child(self.flow_strip(pending, issues,cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("sidebar")
                            .w(px(180.))
                            .overflow_y_scroll()
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .bg(rgb(0xfaf3e7))
                            .border_r_1()
                            .border_color(rgb(0xe5d5c5))
                            .child(
                                div()
                                    .id("full_review")
                                    .cursor_pointer()
                                    .p_2()
                                    .rounded_md()
                                    .bg(rgb(0xf4e6d5))
                                    .child(match self.mode { Mode::Full => "AI 檢查全部", Mode::Risk => "AI 檢查問題句", _ => "AI 抽查字幕" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.no_file {
                                            this.status = "請先開啟自己的字幕檔".into();
                                            cx.notify();
                                        } else {
                                            this.start_full_review(false, cx);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .child("翻譯方式與設定 ▾")
                                    .id("toggle_modes")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_modes = !this.show_modes;
                                        cx.notify();
                                    })),
                            )
                            .when(self.show_modes, |sidebar| {
                                sidebar.child(
                                    div()
                                        .text_sm()
                                        .child(if self.project.settings.advanced.hybrid_draft { "混合初翻使用原版程式，固定本機 127.0.0.1:8080、溫度 0.2；下方選項影響審校，不改變原版初翻。" } else { "快速：先翻再看；標準：兼顧速度與品質；風險：優先檢查可疑句；智慧：依內容挑選；完整：每句都檢查；手動：自己決定。切換後下一批生效。" }),
                                )
                            })
                            .when(self.show_modes, |sidebar| {
                                sidebar.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .rounded_md()
                                        .p_1()
                                        .bg(rgb(0xfffdf9))
                                        .children(
                                            [
                                                (Mode::Quick, "快速"),
                                                (Mode::Standard, "標準"),
                                                (Mode::Risk, "風險"),
                                                (Mode::Smart, "智慧"),
                                                (Mode::Full, "完整"),
                                                (Mode::Manual, "手動"),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(
                                                |(i, (mode, label))| {
                                                    div()
                                                        .id(("mode", i))
                                                        .cursor_pointer()
                                                        .w(px(49.))
                                                        .text_center()
                                                        .py_1()
                                                        .rounded_md()
                                                        .text_color(rgb(if self.mode == mode {
                                                            0xfffdf9
                                                        } else {
                                                            0x432d26
                                                        }))
                                                        .bg(rgb(if self.mode == mode {
                                                            0xad452a
                                                        } else {
                                                            0xf4e6d5
                                                        }))
                                                        .child(label)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.mode = mode;
                                                                this.project
                                                                    .settings
                                                                    .advanced
                                                                    .mode = mode;
                                                                this.project.settings.advanced.translation_mode = None;
                                                                if let Some(active) = &this.job_mode
                                                                {
                                                                    if let Ok(mut active) =
                                                                        active.lock()
                                                                    {
                                                                        *active = mode;
                                                                    }
                                                                }
                                                                this.status =
                                                                    "流程已切換，下一批生效".into();
                                                                cx.notify();
                                                            },
                                                        ))
                                                },
                                            ),
                                        ),
                                )
                            })
                            .child(div().text_sm().text_color(rgb(0x806d62)).child(format!(
                                "已翻 {} / {}",
                                count - pending,
                                count
                            )))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(8.))
                                    .rounded_full()
                                    .bg(rgb(0xe5d5c5))
                                    .child(
                                        div()
                                            .w(gpui::relative(if count == 0 {
                                                0.
                                            } else {
                                                (count - pending) as f32 / count as f32
                                            }))
                                            .h_full()
                                            .rounded_full()
                                            .bg(rgb(0x13826f)),
                                    ),
                            )
                            .child(div().text_sm().text_color(rgb(0x806d62)).child("查看字幕"))
                            .child(
                                div()
                                    .rounded_md()
                                    .bg(rgb(0xfffdf9))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id("all")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter = false;
                                                this.issue_filter = false;
                                                cx.notify();
                                            }))
                                            .p_3()
                                            .rounded_md()
                                            .bg(rgb(if !self.filter && !self.issue_filter {
                                                0xffe7cd
                                            } else {
                                                0xfffdf9
                                            }))
                                            .flex()
                                            .justify_between()
                                            .child("全部字幕")
                                            .child(
                                                div()
                                                    .rounded_full()
                                                    .px_2()
                                                    .bg(rgb(0xf4e6d5))
                                                    .child(count.to_string()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("pending")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter = true;
                                                this.issue_filter = false;
                                                if let Some(index) = this
                                                    .project
                                                    .cues
                                                    .iter()
                                                    .position(|cue| cue.translation.is_empty())
                                                {
                                                    this.selected = index;
                                                }
                                                cx.notify();
                                            }))
                                            .p_3()
                                            .rounded_md()
                                            .bg(rgb(if self.filter { 0xffe7cd } else { 0xfffdf9 }))
                                            .flex()
                                            .justify_between()
                                            .child("還沒翻")
                                            .child(
                                                div()
                                                    .rounded_full()
                                                    .px_2()
                                                    .bg(rgb(0xf4e6d5))
                                                    .child(pending.to_string()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .p_3()
                                            .text_color(rgb(0xa65e16))
                                            .id("issues")
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.filter = false;
                                                this.issue_filter = true;
                                                cx.notify();
                                            }))
                                            .flex()
                                            .justify_between()
                                            .rounded_md()
                                            .bg(rgb(if self.issue_filter {
                                                0xffe7cd
                                            } else {
                                                0xfffdf9
                                            }))
                                            .child("需要看一下")
                                            .child(
                                                div()
                                                    .rounded_full()
                                                    .px_2()
                                                    .bg(rgb(0xf4e6d5))
                                                    .child(issues.to_string()),
                                            ),
                                    ),
                            )
                            .when(self.show_modes, |sidebar| {
                                sidebar.child(div().text_sm().child("更多設定"))
                            })
                            .when(self.show_modes, |sidebar| {
                                sidebar.child(
                                    div()
                                        .rounded_md()
                                        .bg(rgb(0xfffdf9))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .id("advanced_import")
                                                .cursor_pointer()
                                                .p_2()
                                                .rounded_md()
                                                .border_b_1()
                                                .border_color(rgb(0xf4e6d5))
                                                .hover(|style| style.bg(rgb(0xfff2e3)))
                                                .child("匯入進階設定")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action("advanced_import", cx)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("advanced_export")
                                                .cursor_pointer()
                                                .p_2()
                                                .rounded_md()
                                                .border_b_1()
                                                .border_color(rgb(0xf4e6d5))
                                                .hover(|style| style.bg(rgb(0xfff2e3)))
                                                .child("匯出進階設定")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.action("advanced_export", cx)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("review_model")
                                                .cursor_pointer()
                                                .p_2()
                                                .rounded_md()
                                                .border_b_1()
                                                .border_color(rgb(0xf4e6d5))
                                                .hover(|style| style.bg(rgb(0xfff2e3)))
                                                .child("選擇審校模型")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.set_review_model(cx)
                                                })),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .m_2()
                            .rounded_lg()
                            .bg(rgb(0xfffdf9))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .gap_4()
                                    .p_4()
                                    .text_sm()
                                    .text_color(rgb(0x806d62))
                                    .child(div().w(px(12.)).flex_shrink_0())
                                    .child(div().w(px(105.)).flex_shrink_0().child("時間"))
                                    .child(div().flex_1().min_w_0().child("原文"))
                                    .child(div().flex_1().min_w_0().child("譯文")),
                            )
                            .child(
                                div()
                                    .id("rows")
                                    .when_some(self.final_resume.as_ref(), |list, resume| list.track_scroll(&resume.workbench_scroll))
                                    .flex_1()
                                    .overflow_y_scroll()
                                    .when(rows.is_empty(), |list| {
                                        list.child(
                                            div()
                                                .p_4()
                                                .child("這裡都檢查好了，點「全部字幕」繼續。"),
                                        )
                                    })
                                    .children(rows),
                            ),
                    )
                    .child(
                        div()
                            .id("inspector")
                            .w(px(260.))
                            .m_2()
                            .rounded_lg()
                            .bg(rgb(0xfffdf9))
                            .overflow_y_scroll()
                            .p_5()
                            .border_l_1()
                            .border_color(rgb(0xe5d5c5))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .when(self.project.cues.get(self.selected).is_none(), |panel| panel.child("這裡都檢查好了，點「全部字幕」繼續。"))
                            .when(self.project.cues.get(self.selected).is_some(), |panel| panel
                            .child(div().text_sm().text_color(rgb(0x806d62)).child("改這一句"))
                            .child(div().text_xl().child(
                                if self.project.cues.get(self.selected).is_some() {
                                    format!("字幕 #{:02}", selected.id)
                                } else {
                                    "沒有可選字幕".to_string()
                                },
                            ))
                            .child(div().text_sm().text_color(rgb(0x806d62)).child("原文"))
                            .child(div().child(selected.original))
                            .child(div().text_sm().text_color(rgb(0x806d62)).child("譯文"))
                            .child(div().child(if selected.translation.is_empty() {
                                "尚未翻譯".to_string()
                            } else {
                                selected.translation.clone()
                            }))
                            .child(div().text_color(rgb(if selected_findings.is_empty() { 0x806d62 } else { 0xa65e16 })).child(
                                if suggestion.is_some() && selected_findings.is_empty() { String::new() } else if selected_findings.is_empty() {
                                    if selected.translation.trim().is_empty() {
                                        if self.cancel.is_some() || self.starting { "這句還沒翻好，請稍等。".to_string() } else { "這句還沒翻譯，按上方按鈕開始。".to_string() }
                                    } else {
                                        "這句目前沒有需要注意的地方。".to_string()
                                    }
                                } else {
                                    selected_findings
                                },
                            ))
                            .child(
                                div().text_color(rgb(0xad452a)).child(
                                    suggestion
                                        .as_ref()
                                        .map(|s| {
                                            format!(
                                                "建議：{}\n依據：{}\n原因：{}",
                                                s.replacement, s.evidence, s.reason
                                            )
                                        })
                                        .unwrap_or_default(),
                                ),
                            )
                            .when(self.project.settings.advanced.review_v5 && suggestion.is_some(), |panel| {
                                let members = self.project.review_session.units.iter()
                                    .find(|unit| unit.suggestions.iter().any(|item| item.cue_id == selected.id))
                                    .map(|unit| unit.suggestions.iter().filter(|item| item.cue_id != selected.id)
                                        .map(|item| format!("字幕 #{}：{}", item.cue_id, item.replacement))
                                        .collect::<Vec<_>>().join("\n"))
                                    .unwrap_or_default();
                                panel.child(div().text_color(rgb(0xad452a)).child(members))
                            })
                            .child(
                                div()
                                    .rounded_md()
                                    .bg(rgb(0xfffdf9))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id("retranslate")
                                            .cursor_pointer()
                                            .p_2()
                                            .rounded_md()
                                            .border_b_1()
                                            .border_color(rgb(0xf4e6d5))
                                            .hover(|style| style.bg(rgb(0xfff2e3)))
                                            .child("重翻這句")
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.start(true, cx)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("review")
                                            .cursor_pointer()
                                            .p_2()
                                            .rounded_md()
                                            .border_b_1()
                                            .border_color(rgb(0xf4e6d5))
                                            .hover(|style| style.bg(rgb(0xfff2e3)))
                                            .child(if self.project.settings.advanced.review_v11 { "智慧審校全片" } else { "請 AI 檢查" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.no_file {
                                                    this.status = "請先開啟自己的字幕檔".into();
                                                    cx.notify();
                                                } else {
                                                    this.start_full_review(!this.project.settings.advanced.review_v11, cx);
                                                }
                                            })),
                                    ),
                            )
                            .when(suggestion.is_some(), |panel| {
                                panel
                                    .child(
                                        div()
                                            .id("accept")
                                            .cursor_pointer()
                                            .p_2()
                                            .bg(rgb(0xffe7cd))
                                            .child(if self.project.settings.advanced.review_v5 { "採用整組建議" } else { "採用建議" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.project.settings.advanced.review_v5 {
                                                    this.decide_v5(true);
                                                    cx.notify();
                                                    return;
                                                }
                                                if this.project.cues.get(this.selected).and_then(
                                                    |cue| {
                                                        review_prompt(
                                                            &this.project,
                                                            cue.id,
                                                            &this.review_model,
                                                        )
                                                        .map(|prompt| {
                                                            this.suggestion_prompts.get(&cue.id)
                                                                == Some(&prompt)
                                                        })
                                                    },
                                                ) != Some(true)
                                                {
                                                    this.status = "建議已過期，請重新審校".into();
                                                } else if let Some(cue) =
                                                    this.project.cues.get(this.selected).cloned()
                                                {
                                                    if let Some(suggestion) = this
                                                        .suggestions
                                                        .iter()
                                                        .find(|s| s.cue_id == cue.id)
                                                    {
                                                        let replacement =
                                                            suggestion.replacement.clone();
                                                        let decision_suggestion =
                                                            suggestion.clone();
                                                        let decision_prompt = this
                                                            .suggestion_prompts
                                                            .get(&cue.id)
                                                            .cloned()
                                                            .unwrap_or_default();
                                                        let previous = this.project.clone();
                                                        if qa::guard::validate(&this.project.cues, cue.id, &replacement, &qa::terms::retained_terms(&this.project.cues, &this.project.settings.advanced.terms), &this.project.settings.advanced.characters).is_ok() && engine::apply_translation(
                                                            &mut this.project,
                                                            cue.id,
                                                            cue.version,
                                                            replacement,
                                                        ) {
                                                            this.project.series.manual_cues.insert(cue.id);
                                                            this.revision += 1;
                                                            this.status = "已接受建議".into();
                                                            this.project.review_session.decide(
                                                                decision_suggestion,
                                                                qa::session::signature(
                                                                    &decision_prompt,
                                                                ),
                                                                if this.review_model.is_empty() {
                                                                    this.project
                                                                        .settings
                                                                        .model
                                                                        .clone()
                                                                } else {
                                                                    this.review_model.clone()
                                                                },
                                                                qa::decision::Decision::Accepted,
                                                            );
                                                            this.record_change(&previous, "採用建議");
                                                            this.suggestions.retain(|item| {
                                                                item.cue_id != cue.id
                                                            });
                                                            this.suggestion_prompts.remove(&cue.id);
                                                        } else {
                                                            this.status =
                                                                "字幕已保留或資料過期".into();
                                                        }
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("reject")
                                            .cursor_pointer()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(0xf4e6d5))
                                            .child(if self.project.settings.advanced.review_v5 { "保留整組原譯" } else { "保留原譯" })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if this.project.settings.advanced.review_v5 {
                                                    this.decide_v5(false);
                                                    cx.notify();
                                                    return;
                                                }
                                                if let Some(cue) =
                                                    this.project.cues.get(this.selected)
                                                {
                                                    let id = cue.id;
                                                    if let Some(suggestion) = this
                                                        .suggestions
                                                        .iter()
                                                        .find(|s| s.cue_id == cue.id)
                                                        .cloned()
                                                    {
                                                        let prompt = this
                                                            .suggestion_prompts
                                                            .get(&cue.id)
                                                            .cloned()
                                                            .unwrap_or_default();
                                                        let previous = this.project.clone();
                                                        this.project.review_session.decide(
                                                            suggestion,
                                                            qa::session::signature(&prompt),
                                                            if this.review_model.is_empty() {
                                                                this.project.settings.model.clone()
                                                            } else {
                                                                this.review_model.clone()
                                                            },
                                                            qa::decision::Decision::Rejected,
                                                        );
                                                        this.record_change(&previous, "保留原譯");
                                                    }
                                                    this.suggestions.retain(|s| s.cue_id != id);
                                                    this.revision += 1;
                                                    this.status = "已忽略建議".into();
                                                    cx.notify();
                                                }
                                            })),
                                    )
                            })
                            .child(
                                div()
                                    .id("edit")
                                    .cursor_pointer()
                                    .p_3()
                                    .bg(rgb(0xffe7cd))
                                    .child("自己改")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.filter
                                            || this
                                                .project
                                                .cues
                                                .get(this.selected)
                                                .is_some_and(|cue| cue.translation.is_empty())
                                        {
                                            this.action("edit", cx);
                                        }
                                    })),
                            )
                            .child(
                                div()
                                    .id("lock")
                                    .cursor_pointer()
                                    .p_3()
                                    .rounded_md()
                                    .bg(rgb(0xf4e6d5))
                                    .child(if selected.locked {
                                        "解除鎖定"
                                    } else {
                                        "鎖定這句"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(cue) = this.project.cues.get(this.selected) {
                                            let id = cue.id;
                                            let previous = this.project.clone();
                                            if engine::toggle_lock(&mut this.project, id) {
                                                this.record_change(&previous, "切換字幕鎖定");
                                                this.revision += 1;
                                                this.restore_review();
                                                this.status = if this.project.settings.advanced.review_v5 { "已更新鎖定狀態；含鎖定字幕的整組建議已排除" } else { "已更新保留狀態" }.into();
                                            } else {
                                                this.status = "版本已達上限，無法更新鎖定狀態".into();
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(self.history_controls(cx))),
                    ),
            )
            .child(
                div()
                    .h(px(if self.video_source.is_some() { 48. } else { 36. }))
                    .px_5()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(self.video_source.is_none() || !self.track_menu, |bar| bar.border_t_1())
                    .border_color(rgb(0xe5d5c5))
                    .text_sm()
                    .text_color(rgb(0x806d62))
                    .justify_between()
                    .when(self.video_source.is_some(), |bar| bar.child(div().relative().w(px(300.)).h(px(32.)).flex_shrink_0().child(div().absolute().bottom(px(0.)).left(px(0.)).w(px(300.)).bg(rgb(0xfaf3e7)).child(self.track_choices(cx)))))
                    .child(div().min_w_0().overflow_hidden().child(if self.status == self.file_title { "準備好了".to_string() } else { self.status.clone() })),
            )
    }
}

fn needs_window_close_button(decorations: gpui::Decorations, blind_smoke: bool) -> bool {
    cfg!(target_os = "linux")
        && (matches!(decorations, gpui::Decorations::Client { .. }) || blind_smoke)
}

struct CloseWindowTooltip;

impl Render for CloseWindowTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .bg(rgb(0x432d26))
            .text_color(rgb(0xffffff))
            .text_sm()
            .px_2()
            .py_1()
            .child("關閉視窗")
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Stretch every redraw so GUI scripts that race the screen fail here, not in CI.
        #[cfg(test)]
        if let Some(ms) = std::env::var("SUBTRANS_SMOKE_SLOW_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
        {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        #[cfg(test)]
        if std::env::var_os("SUBTRANS_CREW_SMOKE").is_some() {
            return gui_cat::crew_smoke();
        }
        let page = self.render_page(window, cx);
        let page = self.download_overlay(page, cx);
        let blind_smoke = cfg!(test) && std::env::var_os("SUBTRANS_BLIND_SMOKE").is_some();
        if !needs_window_close_button(window.window_decorations(), blind_smoke) {
            return page;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .bg(rgb(0xf4e9de))
                    .border_b_1()
                    .border_color(rgb(0xe5d5c5))
                    .child(
                        div()
                            .flex_1()
                            .on_mouse_down(gpui::MouseButton::Left, gui_journey::drag_window),
                    )
                    .child(self.close_button(cx)),
            )
            .child(div().flex_1().min_h_0().child(page))
    }
}

#[cfg(test)]
fn valid_smoke_endpoint(endpoint: &str) -> bool {
    endpoint
        .strip_prefix("http://127.0.0.1:")
        .and_then(|value| value.strip_suffix("/v1/chat/completions"))
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port != 0 && port != 8080)
}

#[cfg(test)]
fn smoke_endpoint() -> Option<String> {
    std::env::var("SUBTRANS_SMOKE_ENDPOINT")
        .ok()
        .filter(|endpoint| valid_smoke_endpoint(endpoint))
}

#[cfg(all(test, windows))]
fn windows_gui_smoke() -> bool {
    std::env::var("SUBTRANS_WINDOWS_GUI_SMOKE").as_deref() == Ok("1")
}

#[cfg(windows)]
fn configure_windows_runtime() {
    use std::env;

    let Ok(exe) = env::current_exe() else {
        return;
    };
    let Some(directory) = exe.parent() else {
        return;
    };
    let runtime = directory.join("runtime");
    if !runtime.is_dir() {
        return;
    }
    let inherited_path = env::var_os("PATH").unwrap_or_default();
    let bundled_paths = [runtime.join("Library").join("bin"), runtime.clone()];
    let paths = bundled_paths
        .into_iter()
        .filter(|path| path.is_dir())
        .chain(env::split_paths(&inherited_path));
    if let Ok(path) = env::join_paths(paths) {
        env::set_var("PATH", path);
    }
    let tessdata = runtime.join("share").join("tessdata");
    if tessdata.is_dir() {
        env::set_var("TESSDATA_PREFIX", tessdata);
    }
}

fn main() {
    #[cfg(windows)]
    configure_windows_runtime();

    application().run(|cx: &mut App| {
        gui_input::bind(cx);
        let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                app_id: Some(
                    if cfg!(target_os = "linux")
                        && std::env::var("SUBTITLE_CREW_SYSTEM_LAUNCH").as_deref() == Ok("1")
                    {
                        "org.karlsideprojects.SubtitleCrew"
                    } else {
                        "subtitle-crew"
                    }
                    .into(),
                ),
                icon: image::load_from_memory_with_format(
                    gui_journey::LOGO_PNG,
                    image::ImageFormat::Png,
                )
                .ok()
                .map(|logo| Arc::new(logo.into_rgba8())),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("字幕小隊".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                #[cfg(not(test))]
                let path = std::env::args_os().nth(1);
                #[cfg(test)]
                let path: Option<std::ffi::OsString> = None;
                #[cfg(not(test))]
                let fresh = path.as_ref().is_none_or(|path| {
                    Path::new(path)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
                });
                let filename = path
                    .as_ref()
                    .map(Path::new)
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt")))
                    .map(gui_film::basename)
                    .unwrap_or_default();
                let original_path = path
                    .as_ref()
                    .map(Path::new)
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt")))
                    .map(|p| p.to_string_lossy().into_owned());
                let mut progress_file = None;
                let (initial, status) = match path {
                    Some(path) => {
                        let path = Path::new(&path);
                        let loaded = if path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
                        {
                            srt::read(path)
                                .and_then(|text| srt::parse(&text))
                                .map(|cues| Project {
                                    original_baseline: new_baseline(&cues),
                                    original_path: Some(path.to_string_lossy().into_owned()),
                                    cues,
                                    ..new_gui_project()
                                })
                        } else {
                            engine::load_snapshot(path).map(|(project, bytes)| {
                                progress_file = Some((path.canonicalize().unwrap_or_else(|_| path.to_owned()), bytes));
                                project
                            })
                        };
                        match loaded {
                            Ok(mut project) => {
                                migrate_v10_project(&mut project);
                                let name = path.file_name().unwrap_or_default().to_string_lossy();
                                let chars: Vec<char> = name.chars().collect();
                                let name = if chars.len() > 32 {
                                    format!(
                                        "{}…{}",
                                        chars[..18].iter().collect::<String>(),
                                        chars[chars.len() - 12..].iter().collect::<String>()
                                    )
                                } else {
                                    name.into_owned()
                                };
                                (Some(project), format!("已載入 {name}"))
                            }
                            Err(error) => (None, format!("載入失敗：{error}")),
                        }
                    }
                    None => (None, "準備好了".into()),
                };
                let initial_video = initial.as_ref().and_then(recover_video_source);
                let no_file = initial.is_none();
                // Detection would replace the reason the file could not be opened.
                #[cfg(not(test))]
                let fresh = fresh && !(no_file && original_path.is_some());
                let file_title = if no_file {
                    "尚未開啟字幕".to_string()
                } else {
                    status.clone()
                };
                let initial_mode = initial
                    .as_ref()
                    .map(|project| project.settings.advanced.mode)
                    .unwrap_or(Mode::Full);
                let studio = cx.new(|cx| {
                    let mut studio = Studio {
                        focus,
                        dependency_status: None,
                        updater: gui_update::State::Hidden,
                        models: Default::default(),
                        trial: None,
                        flow: Flow::default(),
                        journey: if cfg!(test)
                            && std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_none()
                        {
                            gui_journey::Journey::Workbench
                        } else if no_file {
                            gui_journey::Journey::Home
                        } else {
                            gui_journey::Journey::Ready
                        },
                        file_loading: None,
                        video_cancel: None,
                        video_source: initial_video,
                        audio_import: None,
                        transcript: None,
                        transcript_check: None,
                        original_path: if no_file { None } else { original_path },
                        recovery: if cfg!(test) && std::env::var_os("SUBTRANS_RECOVERY_SMOKE").is_none() {
                            Default::default()
                        } else {
                            recovery::State::new()
                        },
                        saved_project: initial
                            .as_ref()
                            .and_then(|project| serde_json::to_string(project).ok()),
                        progress_file,
                        series_panel: Default::default(),
                        draft_prompt: false,
                        ass_panel: None,
                        final_review: None,
                        final_resume: None,
                        critic_cache: Default::default(),
                        track_menu: false,
                        output_path: None,
                        preview_frame: None,
                        preview_cache: Default::default(),
                        show_preview: false,
                        show_flow_details: true,
                        #[cfg(test)]
                        last_smoke_stage: None,
                        lookup: gui_film::Lookup::new(filename),
                        dependency_running: false,
                        model_checks: 0,
                        show_settings: false,
                        project: initial.unwrap_or_else(new_gui_project),
                        selected: 0,
                        show_tools: false,
                        show_modes: false,
                        show_tuning: false,
                        settings_tip: None,
                        settings_local_notice: None,
                        show_v11_changes: false,
                        no_file,
                        file_title,
                        filter: false,
                        issue_filter: false,
                        quality_cache: Default::default(),
                        quality_report: None,
                        issue_cache: None,
                        history: Default::default(),
                        status,
                        revision: 0,
                        mode: initial_mode,
                        job_mode: None,
                        cancel: None,
                        translation_time: TranslationTime::default(),
                        starting: false,
                        job_error: false,
                        suggestions: Vec::new(),
                        suggestion_prompts: Default::default(),
                        review_model: String::new(),
                        inline_editor: None,
                        repair_active: Vec::new(),
                        repair_context: None,
                    };
                    #[cfg(test)]
                    if let Some(endpoint) = smoke_endpoint() {
                        studio.project.settings.endpoint = endpoint;
                        studio.project.settings.model = "mock".into();
                    }
                    #[cfg(test)]
                    if std::env::var_os("SUBTRANS_HYBRID_SMOKE").is_some() {
                        let cues = vec![subtitle_crew::model::Cue {
                            id: 1, start_ms: 1000, end_ms: 3000,
                            original: "A synthetic subtitle for testing the hybrid route.".into(),
                            ..Default::default()
                        }];
                        studio.project.cues = cues.clone();
                        studio.project.original_baseline = Some(cues);
                        studio.project.settings.endpoint = LOCAL_ENDPOINT.into();
                        studio.project.glossary.scanned = 1;
                        studio.project.glossary.complete = true;
                        studio.no_file = false;
                        studio.show_settings = true;
                        studio.show_tuning = true;
                        eprintln!("SMOKE_HYBRID_SETTINGS");
                    }
                    #[cfg(test)]
                    if std::env::var_os("SUBTRANS_BLIND_SMOKE").is_some() {
                        let cues: Vec<subtitle_crew::model::Cue> = (0..3).map(|i| subtitle_crew::model::Cue {
                            id: i + 1, start_ms: 1000 + i as u64 * 3000, end_ms: 3000 + i as u64 * 3000,
                            original: "Who brought the package back? I need to know what happened before we decide.".into(),
                            translation: "是誰把包裹帶回來？我們決定之前，需要先弄清楚發生了什麼事。".into(),
                            ..Default::default()
                        }).collect();
                        studio.project.cues = cues.clone();
                        studio.project.original_baseline = Some(cues.clone());
                        studio.project.video_fps = Some((24, 1));
                        studio.project.glossary.complete = true;
                        let rendered = subtitle_crew::final_review::render(&studio.project).unwrap();
                        studio.project.independent_review = Some(rendered.iter().map(|cue| subtitle_crew::final_review::IndependentRow {
                            id: cue.id, time: srt::export(std::slice::from_ref(cue), false).lines().nth(1).unwrap().into(),
                            grade: if cue.id == 1 { "存疑" } else { "可用" }.into(), original: cue.original.clone(), translation: cue.translation.clone(),
                            note: if cue.id == 1 { "模擬模型理由不應在盲表出現" } else { "" }.into(), status: "無候選".into(), candidate: String::new(), hint: String::new(),
                        }).collect());
                        let mut outcome = subtitle_crew::smart::Outcome::default();
                        outcome.counts.total = cues.len(); outcome.counts.completed = cues.len();
                        outcome.routes = cues.iter().map(|c| (c.id, "low".into())).collect();
                        studio.project.smart_audit_snapshot = Some(subtitle_crew::blind_audit::Snapshot {
                            settings_digest: subtitle_crew::final_review::fingerprint(&serde_json::to_vec(&studio.project.settings).unwrap()), cues, outcome,
                        });
                        studio.no_file = false;
                        studio.open_final_review(cx);
                    }
                    studio.restore_repair();
                    studio.restore_review();
                    studio.restore_passed_review();
                    if studio.journey == gui_journey::Journey::Ready {
                        studio.journey = studio.current_journey();
                    }
                    #[cfg(not(test))]
                    if fresh {
                        studio.detect_local_model(cx);
                    }
                    studio.check_dependencies(cx);
                    studio.check_updates(cx);
                    studio.autosave(cx);
                    studio
                });
                // F12 reports back once every earlier input has been handled and drawn.
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    cx.intercept_keystrokes(|event, window, cx| {
                        if event.keystroke.key == "f12" {
                            cx.stop_propagation();
                            // Callbacks run before a frame is drawn, so the second one follows the draw.
                            window.on_next_frame(|window, _| {
                                window.on_next_frame(|_, _| eprintln!("SMOKE_SYNC"));
                            });
                        }
                    })
                    .detach();
                }
                #[cfg(all(test, windows))]
                if windows_gui_smoke() {
                    let home = studio.downgrade();
                    window.on_next_frame(move |_, cx| {
                        home.update(cx, |studio, cx| studio.action("choose", cx))
                            .expect("home window closed before file selection");
                    });
                }
                let weak_studio = studio.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    #[cfg(all(test, windows))]
                    if windows_gui_smoke() {
                        eprintln!("SMOKE_WINDOWS_CLOSE_REQUESTED");
                    }
                    weak_studio
                        .update(cx, |studio, cx| studio.action("close", cx))
                        .is_err()
                });
                studio
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod gui_tests {
    use super::*;
    use subtitle_crew::model::Cue;

    #[test]
    fn translation_time_accumulates_active_segments_and_resets_for_new_file() {
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let mut time = TranslationTime::default();
        assert_eq!(time.seconds(now), None);
        assert!(time.start(now));
        assert_eq!(
            time.seconds(at(0)).map(TranslationTime::parts),
            Some([0, 0, 0])
        );
        assert!(!time.start(at(1_000)));
        time.stop(at(1_900));
        time.stop(at(10_000));
        assert_eq!(
            time.seconds(at(20_000)).map(TranslationTime::parts),
            Some([0, 0, 1])
        );
        assert!(time.start(at(20_000)));
        assert_eq!(
            time.seconds(at(20_100)).map(TranslationTime::parts),
            Some([0, 0, 2])
        );
        time.stop(at(3_679_100));
        assert_eq!(
            time.seconds(at(4_000_000)).map(TranslationTime::parts),
            Some([1, 1, 1])
        );
        time = TranslationTime::default();
        assert_eq!(time.seconds(at(4_000_000)), None);
    }

    #[test]
    fn close_button_is_only_drawn_without_linux_system_decorations() {
        assert!(!needs_window_close_button(gpui::Decorations::Server, false));
        let client = gpui::Decorations::Client {
            tiling: Default::default(),
        };
        assert_eq!(
            needs_window_close_button(client, false),
            cfg!(target_os = "linux")
        );
        assert_eq!(
            needs_window_close_button(gpui::Decorations::Server, true),
            cfg!(target_os = "linux")
        );
    }

    #[test]
    fn video_preview_preserves_display_ratio() {
        for (source, size) in [
            ("color=s=720x576,setsar=64/45", (960, 540)),
            ("color=s=180x320", (540, 960)),
        ] {
            let frame = dependencies::command("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    source,
                    "-vf",
                    PREVIEW_SCALE,
                    "-frames:v",
                    "1",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "png",
                    "-",
                ])
                .output()
                .unwrap();
            assert!(
                frame.status.success(),
                "{}",
                String::from_utf8_lossy(&frame.stderr)
            );
            let png = image::load_from_memory(&frame.stdout).unwrap();
            assert_eq!((png.width(), png.height()), size);
        }
    }

    #[test]
    fn reload_video_without_track_does_not_choose_subtitles() {
        let path =
            std::env::temp_dir().join(format!("subtitle-video-source-{}", std::process::id()));
        fs::write(&path, b"synthetic").unwrap();
        let project = Project {
            video_path: Some(path.to_string_lossy().into_owned()),
            video_track: None,
            ..Default::default()
        };
        let restored: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        let source = recover_video_source(&restored).unwrap();
        assert!(source.1.is_empty());
        assert_eq!(source.2, usize::MAX);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn saved_project_never_overwrites_its_video_even_without_original_argument() {
        let dir =
            std::env::temp_dir().join(format!("subtitle-protected-video-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let video = dir.join("video.mkv");
        fs::write(&video, b"synthetic video").unwrap();
        let project = Project {
            video_path: Some(video.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let restored: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        assert!(save_progress(video.to_str().unwrap(), None, &restored, None).is_err());
        #[cfg(unix)]
        {
            let alias = dir.join("alias.mkv");
            std::os::unix::fs::symlink(&video, &alias).unwrap();
            assert!(save_progress(alias.to_str().unwrap(), None, &restored, None).is_err());
        }
        assert_eq!(fs::read(&video).unwrap(), b"synthetic video");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_snapshot_tracks_persistent_changes_and_protects_original() {
        let mut project = Project::default();
        let saved = serde_json::to_string(&project).unwrap();
        assert!(!project_changed(&project, Some(&saved)));
        project.settings.model = "changed".into();
        assert!(project_changed(&project, Some(&saved)));
        project.settings.model.clear();
        assert!(!project_changed(&project, Some(&saved)));
        assert!(save_progress("original.srt", Some("original.srt"), &project, None).is_err());
    }

    #[test]
    fn advanced_presets_preserve_video_language_and_project_saves_it() {
        let mut project = Project::default();
        project.settings.advanced.source_language = Some("jpn".into());
        let preset = serde_json::to_string(&advanced_preset(&project.settings.advanced)).unwrap();
        assert!(!preset.contains("source_language"));
        let imported =
            serde_json::from_str(r#"{"source_language":"eng","max_batch_chars":1234}"#).unwrap();
        apply_advanced_preset(&mut project, imported);
        assert_eq!(
            project.settings.advanced.source_language.as_deref(),
            Some("jpn")
        );
        assert_eq!(project.settings.advanced.max_batch_chars, 1234);
        let saved = serde_json::to_string(&project).unwrap();
        let restored: Project = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            restored.settings.advanced.source_language.as_deref(),
            Some("jpn")
        );
        project.settings.advanced.source_language = None;
        apply_advanced_preset(&mut project, serde_json::from_str(&preset).unwrap());
        assert_eq!(project.settings.advanced.source_language, None);
    }

    #[test]
    fn new_gui_defaults_do_not_change_legacy_settings() {
        let project = new_gui_project();
        let settings = &project.settings.advanced;
        assert!(
            settings.review_v11
                && settings.review_v10
                && settings.review_v9
                && settings.enable_memory
        );
        assert_eq!(settings.mode, Mode::Full);
        assert_eq!(settings.translation_mode, Some(Mode::Standard));
        assert_eq!(settings.tuning.temperature, Some(0.2));
        assert_eq!(settings.max_batch_chars, 1100);
        assert_eq!(settings.max_output_tokens, 4096);
        assert_eq!(settings.v11.quality, 0);
        let saved = serde_json::to_string(&project).unwrap();
        let restored: Project = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            restored.settings.advanced.translation_mode,
            Some(Mode::Standard)
        );
        let legacy: subtitle_crew::model::AdvancedSettings = serde_json::from_str("{}").unwrap();
        assert!(!legacy.review_v10 && !legacy.enable_memory);
        assert_eq!(legacy.mode, Mode::Standard);
        assert_eq!(legacy.translation_mode, None);
        assert!(serde_json::to_value(legacy)
            .unwrap()
            .get("translation_mode")
            .is_none());
    }

    #[test]
    fn legacy_v10_migration_preserves_work_and_requires_smart_review() {
        let mut project = new_gui_project();
        project.settings.advanced.select_review(10);
        project.cues.push(Cue {
            id: 1,
            original: "hello".into(),
            translation: "你好".into(),
            locked: true,
            version: 3,
            ..Default::default()
        });
        project.review_session.needs_resume = false;
        let before = serde_json::to_value(&project.cues).unwrap();
        migrate_v10_project(&mut project);
        assert_eq!(project.settings.advanced.review_version(), 11);
        assert_eq!(project.settings.advanced.v11.quality, 0);
        assert!(project.review_session.needs_resume);
        assert_eq!(serde_json::to_value(&project.cues).unwrap(), before);
        let saved = serde_json::to_string(&project).unwrap();
        let mut loaded: Project = serde_json::from_str(&saved).unwrap();
        migrate_v10_project(&mut loaded);
        assert!(loaded.review_session.needs_resume);
        assert_eq!(serde_json::to_value(&loaded.cues).unwrap(), before);
        let mut story = new_gui_project();
        story.settings.advanced.select_review(10);
        story.settings.advanced.v11.quality = 1;
        migrate_v10_project(&mut story);
        assert_eq!(story.settings.advanced.v11.quality, 1);
        assert!(!story.review_session.needs_resume);
    }

    #[test]
    fn deferred_review_stays_flagged_until_a_later_review_succeeds() {
        let mut project = new_gui_project();
        project.cues = (1..=2)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 4000,
                end_ms: id as u64 * 4000 + 3000,
                original: "Hello.".into(),
                translation: "你好。".into(),
                ..Default::default()
            })
            .collect();
        let mut outcome = subtitle_crew::smart::Outcome {
            counts: subtitle_crew::smart::Progress {
                total: project.cues.len(),
                completed: project.cues.len(),
                ..Default::default()
            },
            deferred: vec![2],
            ..Default::default()
        };
        outcome.routes.insert(1, "low".into());
        assert!(smart_review_ready_for_export(&project.cues, &outcome));
        record_deferred_reviews(&mut project, &outcome, "");
        let flagged = |project: &Project| {
            subtitle_crew::final_review::assess_preview(&project.cues, project, None)
                .unwrap()
                .findings
                .iter()
                .filter(|finding| finding.code == "review_failed")
                .map(|finding| finding.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(flagged(&project), vec![2]);
        assert!(gui_review::issue_ids(
            &project,
            &qa::Report::default(),
            &[],
            &Default::default(),
            ""
        )
        .contains(&2));
        outcome.routes.insert(2, "low".into());
        outcome.deferred.clear();
        assert!(smart_review_ready_for_export(&project.cues, &outcome));
        record_deferred_reviews(&mut project, &outcome, "");
        assert!(flagged(&project).is_empty());
    }

    #[test]
    fn smart_export_requires_complete_unique_coverage() {
        let cues = [
            Cue {
                id: 7,
                ..Default::default()
            },
            Cue {
                id: 14,
                ..Default::default()
            },
            Cue {
                id: 21,
                locked: true,
                ..Default::default()
            },
        ];
        let mut outcome = subtitle_crew::smart::Outcome {
            counts: subtitle_crew::smart::Progress {
                total: 2,
                completed: 2,
                ..Default::default()
            },
            routes: [(7, "low".into())].into(),
            deferred: vec![14],
            ..Default::default()
        };
        assert!(smart_review_ready_for_export(&cues, &outcome));
        for deferred in [
            vec![],
            vec![7],
            vec![21],
            vec![28],
            vec![14, 14],
            vec![14, 7],
        ] {
            outcome.deferred = deferred;
            assert!(!smart_review_ready_for_export(&cues, &outcome));
        }
        outcome.deferred = vec![14];
        outcome.routes = [(28, "low".into())].into();
        assert!(!smart_review_ready_for_export(&cues, &outcome));
        outcome.routes = [(7, "low".into())].into();
        outcome.counts.completed = 1;
        assert!(!smart_review_ready_for_export(&cues, &outcome));
        outcome.counts.completed = 2;
        outcome.counts.failed = 1;
        assert!(!smart_review_ready_for_export(&cues, &outcome));
    }

    #[test]
    fn smart_switch_preserves_legacy_pending_and_never_returns_to_v10() {
        let mut project = new_gui_project();
        project.settings.advanced.select_review(10);
        project.settings.advanced.v11.quality = 1;
        project.cues.push(Cue {
            id: 1,
            translation: "譯文".into(),
            ..Default::default()
        });
        let unit = qa::session::UnitResult {
            ids: vec![1],
            prompt: "old".into(),
            model: "model".into(),
            succeeded: true,
            audit: vec![],
            pending: vec![1],
            suggestions: vec![],
        };
        project.review_session.units.push(unit.clone());
        select_story_quality(&mut project, 0);
        assert_eq!(
            engine::flow_route(&project.settings.advanced),
            engine::FlowRoute::Smart
        );
        assert!(project.review_session.needs_resume);
        let mut next = unit;
        next.prompt = "new".into();
        next.pending.clear();
        record_smart_suggestion(&mut project.review_session, next.clone());
        record_smart_suggestion(&mut project.review_session, next);
        assert_eq!(project.review_session.units.len(), 2);
        assert_eq!(project.review_session.units[0].pending, vec![1]);
        let mut older = new_gui_project();
        older.settings.advanced.select_review(9);
        older.settings.advanced.v11.quality = 1;
        select_story_quality(&mut older, 0);
        assert_eq!(older.settings.advanced.review_version(), 9);
    }

    #[test]
    fn selected_smart_review_survives_new_file_and_project_roundtrip() {
        let mut home = new_gui_project();
        home.settings.advanced.select_review(11);
        home.settings.advanced.smart_concurrency = 2;
        let opened = Project {
            cues: vec![Cue {
                id: 1,
                original: "hello".into(),
                ..Default::default()
            }],
            settings: gui_glossary::fresh(home.settings, false),
            ..Default::default()
        };
        assert_eq!(opened.settings.advanced.review_version(), 11);
        let restored: Project =
            serde_json::from_str(&serde_json::to_string(&opened).unwrap()).unwrap();
        assert_eq!(restored.settings.advanced.review_version(), 11);
        assert_eq!(restored.settings.advanced.smart_concurrency, 2);

        let legacy: subtitle_crew::model::AdvancedSettings =
            serde_json::from_str("{\"review_v10\":true}").unwrap();
        assert_eq!(legacy.review_version(), 10);
        assert_eq!(legacy.smart_concurrency, 1);
    }

    #[test]
    fn chinese_punctuation_setting_is_guarded_and_persisted() {
        let mut project = Project::default();
        assert!(!project.settings.advanced.postprocess.chinese_punctuation);
        assert!(!set_chinese_punctuation(&mut project, true, true));
        assert!(!project.settings.advanced.postprocess.chinese_punctuation);
        assert!(set_chinese_punctuation(&mut project, false, true));
        assert!(!set_chinese_punctuation(&mut project, false, true));
        let saved = serde_json::to_string(&project).unwrap();
        let mut restored: Project = serde_json::from_str(&saved).unwrap();
        assert!(restored.settings.advanced.postprocess.chinese_punctuation);
        assert!(!set_chinese_punctuation(&mut restored, true, false));
        assert!(set_chinese_punctuation(&mut restored, false, false));
    }

    #[test]
    fn workbench_resumes_smart_review_only_when_translation_is_complete() {
        let mut cues = vec![Cue {
            id: 1,
            translation: "譯文".into(),
            ..Default::default()
        }];
        assert!(resume_smart_only(false, true, &cues));
        assert!(!resume_smart_only(true, true, &cues));
        assert!(!resume_smart_only(false, false, &cues));
        cues.push(Cue {
            id: 2,
            translation: " ".into(),
            ..Default::default()
        });
        assert!(!resume_smart_only(false, true, &cues));
        assert_eq!(workbench_start_label(2, 1, true), "2 只補未翻句");
        assert_eq!(workbench_start_label(2, 0, true), "2 接續審校");
        assert_eq!(workbench_start_label(2, 2, false), "2 翻成繁中  →");
    }

    #[test]
    fn job_updates_follow_versions_without_overwriting_edits() {
        let mut project = Project::default();
        project.cues.push(Cue {
            id: 1,
            ..Default::default()
        });
        let mut versions = [(1, 0)].into_iter().collect();
        assert!(apply_job_result(
            &mut project,
            &mut versions,
            1,
            "first".into(),
            None,
            false
        ));
        assert!(apply_job_result(
            &mut project,
            &mut versions,
            1,
            "better".into(),
            Some(2),
            false
        ));
        assert!(!apply_job_result(
            &mut project,
            &mut versions,
            1,
            "cancelled".into(),
            Some(3),
            true
        ));
        assert_eq!(project.cues[0].translation, "better");
        assert_eq!(
            project.initial_drafts.get(&1).map(String::as_str),
            Some("first")
        );
        assert!(engine::apply_translation(
            &mut project,
            1,
            2,
            "human".into()
        ));
        assert!(!apply_job_result(
            &mut project,
            &mut versions,
            1,
            "late".into(),
            Some(3),
            false
        ));
        assert!(!apply_job_result(
            &mut project,
            &mut versions,
            1,
            "later".into(),
            None,
            false
        ));
        assert_eq!(project.cues[0].translation, "human");
    }

    #[test]
    fn repair_targets_skip_saved_translations_locks_and_open_manual_edit() {
        let mut project = Project {
            cues: (1..=5)
                .map(|id| Cue {
                    id,
                    ..Default::default()
                })
                .collect(),
            repair_ids: vec![1, 2, 3, 5],
            translation_options: [(1, vec!["譯法一".into()])].into(),
            ..Default::default()
        };
        project.cues[4].locked = true;
        assert!(engine::apply_translation(
            &mut project,
            2,
            0,
            "手動確認".into()
        ));
        let temp = tempfile::tempdir().unwrap();
        let saved = temp.path().join("progress.json");
        engine::save(&saved, &project).unwrap();
        let reopened = engine::load(&saved).unwrap();
        assert_eq!(reopened.repair_ids, [1, 2, 3, 5]);
        assert_eq!(reopened.translation_options, project.translation_options);
        assert_eq!(repair_targets(&reopened, None, None), [1, 3]);
        assert_eq!(repair_targets(&reopened, None, Some(1)), [3]);
        assert_eq!(repair_targets(&reopened, Some(1), None), [1]);
        assert!(repair_targets(&reopened, Some(4), None).is_empty());
    }

    #[test]
    fn restore_improvement_respects_later_edits() {
        let mut project = Project::default();
        project.cues.push(Cue {
            id: 1,
            translation: "old".into(),
            ..Default::default()
        });
        assert!(engine::apply_translation(&mut project, 1, 0, "new".into()));
        project.v11.records.push(subtitle_crew::v11::Record {
            id: 1,
            original: "old".into(),
            proposed: "new".into(),
            outcome: "採用".into(),
            reason: String::new(),
            votes: Vec::new(),
        });
        let mut edited = project.clone();
        assert!(engine::apply_translation(&mut edited, 1, 1, "human".into()));
        assert!(engine::apply_translation(&mut edited, 1, 2, "new".into()));
        assert!(!restore_v11(&mut edited, 0));
        assert!(restore_v11(&mut project, 0));
        assert_eq!(project.cues[0].translation, "old");
    }

    #[test]
    fn restore_semantic_edits_in_order_rejects_manual_changes() {
        let mut project = Project::default();
        project.settings.advanced.v11.semantic = true;
        project.cues.push(Cue {
            id: 1,
            translation: "原稿".into(),
            ..Default::default()
        });
        for (version, original, proposed) in [(0, "原稿", "多版"), (1, "多版", "語意重審")]
        {
            assert!(engine::apply_translation(
                &mut project,
                1,
                version,
                proposed.into()
            ));
            project.v11.records.push(subtitle_crew::v11::Record {
                id: 1,
                original: original.into(),
                proposed: proposed.into(),
                outcome: "採用".into(),
                reason: String::new(),
                votes: Vec::new(),
            });
        }
        let mut between = Project::default();
        between.cues.push(Cue {
            id: 1,
            translation: "原稿".into(),
            ..Default::default()
        });
        assert!(engine::apply_translation(&mut between, 1, 0, "多版".into()));
        between.v11.records.push(project.v11.records[0].clone());
        assert!(engine::apply_translation(&mut between, 1, 1, "人工".into()));
        assert!(engine::apply_translation(&mut between, 1, 2, "多版".into()));
        assert!(engine::apply_translation(
            &mut between,
            1,
            3,
            "語意重審".into()
        ));
        between.v11.records.push(project.v11.records[1].clone());
        assert!(restore_v11(&mut between, 1));
        assert!(!restore_v11(&mut between, 0));
        assert!(!restore_v11(&mut project.clone(), 0));
        let mut edited = project.clone();
        assert!(engine::apply_translation(&mut edited, 1, 2, "人工".into()));
        assert!(engine::apply_translation(
            &mut edited,
            1,
            3,
            "語意重審".into()
        ));
        assert!(!restore_v11(&mut edited, 1));
        let mut locked = project.clone();
        locked.cues[0].locked = true;
        assert!(!restore_v11(&mut locked, 1));
        assert!(restore_v11(&mut project, 1));
        let mut edited = project.clone();
        assert!(engine::apply_translation(&mut edited, 1, 3, "人工".into()));
        assert!(engine::apply_translation(&mut edited, 1, 4, "多版".into()));
        assert!(!restore_v11(&mut edited, 0));
        assert!(restore_v11(&mut project, 0));
        assert_eq!(project.cues[0].translation, "原稿");
    }

    #[test]
    fn depth_selection_preserves_edits_and_saved_progress() {
        let mut project = Project::default();
        project.cues.push(Cue {
            id: 1,
            translation: "人工修改".into(),
            version: 3,
            ..Default::default()
        });
        project.v11.complete = true;
        assert!(!select_v11_depth(&mut project, true, false, false, false));
        project.settings.advanced.v11.quality = 1;
        assert!(select_v11_depth(&mut project, true, false, false, false));
        assert_eq!(project.cues[0].translation, "人工修改");
        assert_eq!(project.cues[0].version, 3);
        assert!(!project.v11.complete);
        assert!(!select_v11_depth(&mut project, true, false, false, false));
        assert!(select_v11_depth(&mut project, true, true, false, false));
        assert!(project.settings.advanced.v11.independent);
        assert!(select_v11_depth(&mut project, true, false, false, false));
        assert!(!project.settings.advanced.v11.independent);
        assert!(select_v11_depth(&mut project, false, false, false, false));
        assert!(!project.settings.advanced.v11.independent);
        assert!(!project.settings.advanced.v11.deep);
        assert!(select_v11_depth(&mut project, true, true, false, false));
        assert!(select_v11_depth(&mut project, true, true, true, false));
        assert!(project.settings.advanced.v11.ranked);
        assert!(select_v11_depth(&mut project, true, true, true, true));
        assert!(project.settings.advanced.v11.semantic);
        assert!(!select_v11_depth(&mut project, true, true, true, true));
        assert!(select_v11_depth(&mut project, true, true, true, false));
        assert!(!project.settings.advanced.v11.semantic);
        assert_eq!(project.cues[0].translation, "人工修改");
        assert!(select_v11_depth(&mut project, true, true, false, false));
        assert!(!project.settings.advanced.v11.ranked);
        let saved = serde_json::to_string(&project).unwrap();
        let restored: Project = serde_json::from_str(&saved).unwrap();
        assert!(restored.settings.advanced.v11.deep);
        assert!(restored.settings.advanced.v11.independent);
        assert_eq!(restored.cues[0].translation, "人工修改");
    }

    #[test]
    fn automatic_local_detection_preserves_existing_models() {
        assert!(may_update_local_model(LOCAL_ENDPOINT, LOCAL_MODEL));
        assert!(!may_update_local_model(LOCAL_ENDPOINT, LEGACY_LOCAL_MODEL));
        assert!(!may_update_local_model(LOCAL_ENDPOINT, "mock"));
        assert!(!may_update_local_model(
            "http://localhost:1234",
            LOCAL_MODEL
        ));
    }

    #[test]
    fn partial_v6_decision_survives_reopening_and_old_versions_stay_unchanged() {
        let mut project = Project::default();
        project.settings.advanced.review_v5 = true;
        project.settings.advanced.review_v6 = true;
        project.cues.push(Cue {
            id: 1,
            original: "Hello".into(),
            translation: "你好".into(),
            ..Default::default()
        });
        let unit = qa::session::UnitResult {
            ids: vec![1],
            prompt: "old".into(),
            model: "model".into(),
            audit: vec![],
            pending: vec![],
            succeeded: false,
            suggestions: vec![qa::ai::Suggestion {
                cue_id: 1,
                evidence: "e".into(),
                reason: "r".into(),
                replacement: "您好".into(),
            }],
        };
        project.review_session.record(unit.clone());
        preserve_unresolved(&mut project, &unit, "model");
        let restored: Project =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        let saved = &restored.review_session.units[0];
        assert!(!saved.succeeded);
        assert!(saved.suggestions.is_empty());
        assert_eq!(
            saved.prompt,
            qa::session::signature(&review_prompt(&restored, 1, "model").unwrap())
        );
        project.settings.advanced.review_v6 = false;
        project.review_session.record(unit.clone());
        preserve_unresolved(&mut project, &unit, "model");
        assert_eq!(project.review_session.units[0].prompt, "old");
        assert_eq!(project.review_session.units[0].suggestions.len(), 1);
    }

    #[test]
    fn v6_export_converts_copy_and_respects_locked_cues() {
        let mut project = Project::default();
        project.settings.advanced.review_v5 = true;
        project.settings.advanced.review_v6 = true;
        project.cues = vec![
            Cue {
                id: 1,
                translation: "简体".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                translation: "简体".into(),
                locked: true,
                ..Default::default()
            },
        ];
        let output = export_translation(&project).unwrap();
        assert!(output.contains("簡體"));
        assert!(output.contains("简体"));
        assert_eq!(project.cues[0].translation, "简体");
        project.settings.advanced.review_v6 = false;
        assert!(!export_translation(&project).unwrap().contains("簡體"));
    }

    #[test]
    fn draft_srt_rejects_a_project_with_no_visible_translations() {
        let project = Project {
            cues: vec![Cue {
                id: 1,
                translation: "<i> </i>".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(export_translation(&project).is_err());
    }

    #[test]
    fn v6_staging_accepts_simplified_locked_term() {
        let mut project = Project::default();
        project.settings.advanced.review_v5 = true;
        project.settings.advanced.review_v6 = true;
        project.cues.push(Cue {
            id: 1,
            original: "dragon".into(),
            translation: "龍".into(),
            ..Default::default()
        });
        project.settings.advanced.terms.push(qa::Term {
            source: "dragon".into(),
            preferred: "龍".into(),
            aliases: vec![],
            forbidden: vec![],
        });
        let suggestion = qa::ai::Suggestion {
            cue_id: 1,
            evidence: "dragon".into(),
            reason: "fix".into(),
            replacement: "龙来了".into(),
        };
        assert!(stage_v5(&project, &[suggestion]).is_some());
    }

    #[test]
    fn v5_staging_is_atomic() {
        let mut project = Project {
            cues: (1..=2)
                .map(|id| Cue {
                    id,
                    original: "Hello".into(),
                    translation: "你好".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let suggestions: Vec<_> = (1..=2)
            .map(|cue_id| qa::ai::Suggestion {
                cue_id,
                evidence: "test".into(),
                reason: "test".into(),
                replacement: "您好".into(),
            })
            .collect();
        let staged = stage_v5(&project, &suggestions).unwrap();
        assert!(staged.cues.iter().all(|cue| cue.translation == "您好"));
        assert!(project.cues.iter().all(|cue| cue.translation == "你好"));
        project.cues[1].locked = true;
        assert!(stage_v5(&project, &suggestions).is_none());
        assert_eq!(project.cues[0].translation, "你好");
        project.cues[1].locked = false;
        project.cues[1].version = u64::MAX;
        assert!(stage_v5(&project, &suggestions).is_none());
        assert_eq!(project.cues[0].translation, "你好");
    }

    #[test]
    fn hybrid_endpoint_is_checked_before_initial_scan() {
        assert!(hybrid_endpoint_allowed(true, false, LOCAL_ENDPOINT));
        assert!(!hybrid_endpoint_allowed(
            true,
            false,
            "https://cloud.example/v1/chat/completions"
        ));
        assert!(!hybrid_endpoint_allowed(
            true,
            false,
            "http://127.0.0.1:34567/v1/chat/completions"
        ));
        assert!(hybrid_endpoint_allowed(
            false,
            false,
            "https://cloud.example/v1/chat/completions"
        ));
        assert!(hybrid_endpoint_allowed(
            true,
            true,
            "https://cloud.example/v1/chat/completions"
        ));
    }

    #[test]
    #[ignore]
    fn gui_smoke() {
        assert!(smoke_endpoint().is_some());
        main();
    }

    #[test]
    fn smoke_endpoint_rejects_other_services() {
        assert!(valid_smoke_endpoint(
            "http://127.0.0.1:34567/v1/chat/completions"
        ));
        for endpoint in [
            "http://127.0.0.1:0/v1/chat/completions",
            "http://127.0.0.1:8080/v1/chat/completions",
            "http://localhost:34567/v1/chat/completions",
            "http://127.0.0.1:34567/other",
        ] {
            assert!(!valid_smoke_endpoint(endpoint));
        }
    }

    #[test]
    fn tuning_changes_review_signature() {
        let mut project = Project::default();
        project.cues.push(Cue {
            id: 3,
            original: "Hello".into(),
            translation: "你好".into(),
            ..Default::default()
        });
        let old = review_prompt(&project, 3, "model").unwrap();
        project.settings.advanced.tuning.temperature = Some(0.2);
        let changed = review_prompt(&project, 3, "model").unwrap();
        assert_ne!(
            qa::session::signature(&old),
            qa::session::signature(&changed)
        );
    }

    #[test]
    fn v5_signature_tracks_distant_related_context() {
        let mut project = Project::default();
        project.settings.advanced.review_v5 = true;
        project.cues = (0..12)
            .map(|id| Cue {
                id,
                original: if id == 0 || id == 10 {
                    "Rareword".into()
                } else {
                    format!("line {id}")
                },
                translation: "譯文".into(),
                ..Default::default()
            })
            .collect();
        let before = review_prompt(&project, 0, "model").unwrap();
        project.cues[10].translation = "新的譯文".into();
        assert_ne!(before, review_prompt(&project, 0, "model").unwrap());
    }

    #[test]
    fn v5_signature_tracks_terms_from_distant_context() {
        let cues: Vec<_> = (0..12)
            .map(|id| Cue {
                id,
                original: if id == 0 {
                    "Rareword".into()
                } else if id == 10 {
                    "Rareword tracking".into()
                } else {
                    format!("line {id}")
                },
                ..Default::default()
            })
            .collect();
        let mut terms = vec![qa::Term {
            source: "tracking".into(),
            preferred: "追蹤".into(),
            aliases: vec![],
            forbidden: vec![],
        }];
        let before = qa::v5::context_prompt("prompt", &cues, &[0], &terms);
        terms[0].preferred = "跟蹤".into();
        assert_ne!(
            before,
            qa::v5::context_prompt("prompt", &cues, &[0], &terms)
        );
    }

    #[test]
    fn v5_setting_and_version_survive_round_trip_and_invalidate_signature() {
        let mut project = Project::default();
        project.settings.advanced.review_v5 = true;
        project.settings.advanced.review_model = "review-model".into();
        project.cues.push(Cue {
            id: 1,
            original: "Hello".into(),
            translation: "你好".into(),
            ..Default::default()
        });
        let before = review_prompt(&project, 1, "model").unwrap();
        let mut restored: Project =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert!(restored.settings.advanced.review_v5);
        assert_eq!(restored.settings.advanced.review_model, "review-model");
        restored.settings.endpoint = project.settings.endpoint.clone();
        assert_eq!(before, review_prompt(&restored, 1, "model").unwrap());
        restored.cues[0].version += 1;
        assert_ne!(before, review_prompt(&restored, 1, "model").unwrap());
    }

    #[test]
    fn video_title_keeps_track_after_long_filename() {
        let track = video::Track {
            duration_ms: None,
            index: 4,
            label: "繁體中文".into(),
            language: Some("zh".into()),
            default: false,
            forced: false,
        };
        let title = video_title(
            Path::new("abcdefghijklmnopqrstuvwxyz0123456789-long.mkv"),
            &track,
        );
        assert!(title.contains("軌 4：繁體中文"));
        assert!(title.contains('…'));
    }

    #[test]
    fn next_step_tracks_progress() {
        assert_eq!(next_step(true, 2, 0), "import");
        assert_eq!(next_step(false, 0, 0), "import");
        assert_eq!(next_step(false, 2, 1), "start_main");
        assert_eq!(next_step(false, 2, 0), "export");
    }

    #[test]
    fn review_prompt_uses_actual_model_for_signature() {
        let mut project = Project::default();
        project.settings.endpoint = LOCAL_ENDPOINT.into();
        project.settings.model = LOCAL_MODEL.into();
        project.cues.push(Cue {
            id: 3,
            original: "Hello".into(),
            translation: "你好".into(),
            ..Default::default()
        });
        let implicit = review_prompt(&project, 3, "").expect("prompt");
        let explicit = review_prompt(&project, 3, LOCAL_MODEL).expect("prompt");
        assert_eq!(
            qa::session::signature(&implicit),
            qa::session::signature(&explicit)
        );
    }
}
