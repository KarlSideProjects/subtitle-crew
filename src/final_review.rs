//! Deterministic checks for the frozen export copy.
use crate::{
    model::{Cue, Project},
    qa, srt,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Finding {
    pub id: usize,
    pub code: String,
    pub detail: String,
    pub inherited: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    pub id: usize,
    pub code: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub digest: String,
    pub findings: Vec<Finding>,
    pub srt: String,
}

pub fn fingerprint(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn render(project: &Project) -> Result<Vec<Cue>, String> {
    let mut cues = render_words(project)?;
    for cue in &mut cues {
        if !cue.locked {
            cue.translation = srt::display_translation(cue);
        }
    }
    Ok(cues)
}

fn render_words(project: &Project) -> Result<Vec<Cue>, String> {
    let mut copy = if project.settings.advanced.review_v9 || project.settings.advanced.review_v6 {
        crate::opencc::finalize(project)?
    } else {
        project.clone()
    };
    if project.settings.advanced.review_v9 {
        crate::glossary::harmonize(&mut copy)?;
    }
    for (before, after) in project.cues.iter().zip(&copy.cues) {
        if before.locked && before.translation != after.translation {
            return Err(format!("第 {} 條鎖定內容遭更動", before.id));
        }
    }
    Ok(copy.cues)
}

fn tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^<>\n]+>|\{\\[^{}\n]+\}").unwrap())
}
fn hit(items: &mut Vec<Finding>, id: usize, code: &str, yes: bool, inherited: bool) {
    if yes {
        items.push(Finding {
            id,
            code: code.into(),
            detail: match code {
                "cpl_over_16" => "單行超過 16 字",
                "lines_over_2" => "字幕超過 2 行",
                "cps_over_9" => "每秒超過 9 字",
                "duration_under_830ms" => "時長短於 830 毫秒",
                "duration_over_7000ms" => "時長超過 7000 毫秒",
                "gap_under_2_frames" => "相鄰字幕不足 2 格",
                "overlap" => "相鄰字幕時間重疊",
                "period" => "含句號",
                "line_end_comma" => "行尾含逗號或頓號",
                "ellipsis" => "省略號格式需確認",
                "dialogue_spacing" => "對話標記後有空格",
                "dialogue_lines" => "對話分行需確認",
                "name_middle_dot" => "人名中點需確認",
                "banned_words" => "含地區用語",
                "english_residue" => "譯文可能殘留英文",
                "simplified" => "譯文可能含簡體或非台灣用語",
                "review_unverified" => "目前譯文尚未完成審校",
                "review_failed" => "審校失敗",
                "review_pending" => "仍有未處理審校項目",
                "review_manual" => "審校疑點需要人工確認",
                "glossary_pending" => "詞表尚未完成",
                "fps_unverified" => "未知影格率，無法檢查間距",
                "independent_issue" => "獨立評讀標記疑點",
                _ => "需要確認",
            }
            .into(),
            inherited,
        });
    }
}

pub const MAX_LINE: usize = 16;
pub const MAX_LINES: usize = 2;
pub const MAX_CPS: u128 = 9;
pub const MIN_DURATION_MS: u64 = 830;
pub const MAX_DURATION_MS: u64 = 7000;
const MIN_GAP_FRAMES: u128 = 2;

pub fn reading_rules_text() -> String {
    format!("去除格式標記後，每行最多 {MAX_LINE} 字、最多 {MAX_LINES} 行，每秒最多 {MAX_CPS} 字；停留 {MIN_DURATION_MS} 至 {MAX_DURATION_MS} 毫秒，有影片幀率時才檢查相鄰字幕至少間隔 {MIN_GAP_FRAMES} 格。超標只提示，不自動縮寫或改時間。")
}

pub struct ReadingMetrics {
    pub longest_line: usize,
    pub lines: usize,
    pub characters: usize,
    pub duration_ms: u64,
}

impl ReadingMetrics {
    pub fn over_line(&self) -> bool {
        self.longest_line > MAX_LINE
    }
    pub fn over_lines(&self) -> bool {
        self.lines > MAX_LINES
    }
    pub fn over_speed(&self) -> bool {
        self.characters as u128 * 1000 > MAX_CPS * u128::from(self.duration_ms)
    }
    pub fn short(&self) -> bool {
        self.duration_ms < MIN_DURATION_MS
    }
    pub fn long(&self) -> bool {
        self.duration_ms > MAX_DURATION_MS
    }
}

pub fn reading_metrics(cue: &Cue) -> Option<ReadingMetrics> {
    reading_metrics_for_text(cue, &srt::translated_text(cue))
}

pub fn reading_metrics_for_text(cue: &Cue, plain: &str) -> Option<ReadingMetrics> {
    let duration_ms = cue.end_ms.checked_sub(cue.start_ms).filter(|d| *d > 0)?;
    if plain.trim().is_empty() {
        return None;
    }
    let lines: Vec<_> = plain.split('\n').collect();
    Some(metrics_from_lines(&lines, duration_ms))
}

fn metrics_from_lines(lines: &[&str], duration_ms: u64) -> ReadingMetrics {
    ReadingMetrics {
        longest_line: lines
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0),
        lines: lines.len(),
        characters: lines.iter().map(|line| line.chars().count()).sum(),
        duration_ms,
    }
}

pub fn validate_translation<'a>(
    src: &Cue,
    translation: &'a str,
) -> Result<std::borrow::Cow<'a, str>, String> {
    let source_tags: Vec<_> = tags()
        .find_iter(&src.original)
        .map(|m| m.as_str())
        .collect();
    let output_tags: Vec<_> = tags().find_iter(translation).map(|m| m.as_str()).collect();
    if source_tags != output_tags {
        return Err(format!("第 {} 條格式標記不一致", src.id));
    }
    let plain = tags().replace_all(translation, "");

    if plain.split('\n').any(|line| line.trim().is_empty()) || plain.contains('\r') {
        return Err(format!("第 {} 條譯文空白或換行不合法", src.id));
    }
    Ok(plain)
}

pub fn export_text(id: usize, translation: &str) -> Result<String, String> {
    require_export_text(id, srt::plain_text(translation))
}

pub fn cue_export_text(cue: &Cue) -> Result<String, String> {
    require_export_text(cue.id, srt::translated_text(cue))
}

fn require_export_text(id: usize, plain: String) -> Result<String, String> {
    if plain.trim().is_empty() {
        return Err(format!("第 {id} 條譯文匯出後沒有文字，請先修改這句"));
    }
    Ok(plain)
}

pub fn inspect(
    base: &[Cue],
    output: &[Cue],
    fps: Option<(u32, u32)>,
) -> Result<Vec<Finding>, String> {
    inspect_cues(base, output, fps, false)
}

pub fn validate_baseline(base: &[Cue], output: &[Cue]) -> Result<(), String> {
    if base.is_empty() || base.len() != output.len() {
        return Err("字幕條數不一致或為空".into());
    }
    for (i, (src, cue)) in base.iter().zip(output).enumerate() {
        if src.id != i + 1
            || i.checked_sub(1)
                .is_some_and(|previous| src.start_ms < base[previous].start_ms)
            || src.id != cue.id
            || src.start_ms != cue.start_ms
            || src.end_ms != cue.end_ms
            || src.original != cue.original
            || src.end_ms <= src.start_ms
            || src.original.trim().is_empty()
        {
            return Err(format!("第 {} 條母本結構不一致", src.id));
        }
        if src.locked && src.translation != cue.translation {
            return Err(format!("第 {} 條鎖定內容遭更動", src.id));
        }
    }
    Ok(())
}

fn inspect_cues(
    base: &[Cue],
    output: &[Cue],
    fps: Option<(u32, u32)>,
    allow_untranslated: bool,
) -> Result<Vec<Finding>, String> {
    validate_baseline(base, output)?;
    if fps.is_some_and(|(n, d)| n == 0 || d == 0) {
        return Err("幀率必須大於零".into());
    }
    let mut items = Vec::new();
    for (i, (src, cue)) in base.iter().zip(output).enumerate() {
        let plain = match cue_export_text(cue) {
            Ok(plain) => plain,
            Err(detail) if allow_untranslated => {
                items.push(Finding {
                    id: cue.id,
                    code: "translation_empty".into(),
                    detail,
                    inherited: false,
                });
                continue;
            }
            Err(error) => return Err(error),
        };
        let lines: Vec<_> = plain.split('\n').collect();
        let english: usize = plain
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|w| {
                w.len() > 1
                    && !["OK", "TV", "DVD", "USA", "AI", "NASA", "FBI", "DNA"]
                        .contains(&w.to_ascii_uppercase().as_str())
            })
            .map(str::len)
            .sum();
        let visible = plain.chars().filter(|c| c.is_alphanumeric()).count();
        hit(
            &mut items,
            cue.id,
            "english_residue",
            english >= 4 && english * 2 > visible,
            false,
        );
        hit(
            &mut items,
            cue.id,
            "simplified",
            crate::opencc::to_tw(&plain)? != plain,
            false,
        );
        let metrics = metrics_from_lines(&lines, cue.end_ms - cue.start_ms);
        let id = cue.id;
        hit(&mut items, id, "cpl_over_16", metrics.over_line(), false);
        hit(&mut items, id, "lines_over_2", metrics.over_lines(), false);
        hit(&mut items, id, "cps_over_9", metrics.over_speed(), false);
        hit(
            &mut items,
            id,
            "duration_under_830ms",
            metrics.short(),
            true,
        );
        hit(&mut items, id, "duration_over_7000ms", metrics.long(), true);
        if let Some(next) = output.get(i + 1) {
            hit(&mut items, id, "overlap", next.start_ms < cue.end_ms, true);
            if let Some((n, d)) = fps {
                hit(
                    &mut items,
                    id,
                    "gap_under_2_frames",
                    next.start_ms >= cue.end_ms && {
                        let den = 1000 * u128::from(d);
                        let frame = |ms: u64| (u128::from(ms) * u128::from(n) + den / 2) / den;
                        frame(next.start_ms).saturating_sub(frame(cue.end_ms)) < MIN_GAP_FRAMES
                    },
                    true,
                );
            }
        }
        hit(&mut items, id, "period", plain.contains('。'), false);
        hit(
            &mut items,
            id,
            "line_end_comma",
            lines.iter().any(|s| s.trim_end().ends_with(['，', '、'])),
            false,
        );
        hit(
            &mut items,
            id,
            "ellipsis",
            plain.contains("..") || plain.contains('⋯') || plain.contains("……"),
            false,
        );
        let dialogue: Vec<_> = lines
            .iter()
            .filter(|s| s.trim_start().starts_with(['-', '－']))
            .collect();
        let src_plain = tags().replace_all(&src.original, "");
        let source_dialogue = src_plain
            .split('\n')
            .filter(|s| s.trim_start().starts_with(['-', '－']))
            .count();
        hit(
            &mut items,
            id,
            "dialogue_spacing",
            dialogue.iter().any(|s| {
                s.trim_start()
                    .chars()
                    .nth(1)
                    .is_some_and(char::is_whitespace)
            }),
            false,
        );
        hit(
            &mut items,
            id,
            "dialogue_lines",
            (!dialogue.is_empty() || source_dialogue == 2)
                && (lines.len() != 2 || dialogue.len() != 2),
            false,
        );
        let chars: Vec<_> = plain.chars().collect();
        hit(
            &mut items,
            id,
            "name_middle_dot",
            chars.windows(3).any(|c| {
                ('\u{3400}'..='\u{9fff}').contains(&c[0])
                    && "·・‧".contains(c[1])
                    && ('\u{3400}'..='\u{9fff}').contains(&c[2])
            }),
            false,
        );
        hit(
            &mut items,
            id,
            "banned_words",
            ["視頻", "軟件", "信息", "質量"]
                .iter()
                .any(|s| plain.contains(s)),
            false,
        );
    }
    if fps.is_none() {
        hit(&mut items, 0, "fps_unverified", true, false);
    }
    Ok(items)
}

fn review_signature(
    project: &Project,
    units: &[Vec<usize>],
    terms: &[qa::Term],
    ids: &[usize],
    model: &str,
) -> Option<String> {
    let index = units.iter().position(|unit| unit == ids)?;
    let chars = serde_json::to_string(&project.settings.advanced.characters).ok()?;
    let prompt = qa::ai::prompt(&project.cues, units, index, terms, &chars).ok()?;
    let settings = &project.settings.advanced;
    let prompt = if settings.review_v5 {
        crate::engine::review_signature_prompt(
            &prompt,
            &project.cues,
            ids,
            terms,
            settings.review_v6,
        ) + &if settings.review_v11 {
            "\nreview_v11".to_owned()
        } else if settings.review_v10 {
            crate::engine::review_v10_signature(&project.cues, ids)
        } else if settings.review_v9 {
            "\nreview_v9".to_owned()
        } else if settings.review_v8 {
            "\nreview_v8".to_owned()
        } else if settings.review_v7 {
            "\nreview_v7".to_owned()
        } else {
            String::new()
        }
    } else {
        prompt
    };
    Some(qa::session::signature(&format!(
        "{}\n模型：{}\n服務：{}{}",
        prompt,
        model,
        project.settings.endpoint,
        settings.tuning.signature()
    )))
}

pub fn assess(base: &[Cue], project: &Project, fps: Option<(u32, u32)>) -> Result<Report, String> {
    assess_cues(base, project, fps, false)
}

pub fn assess_preview(
    base: &[Cue],
    project: &Project,
    fps: Option<(u32, u32)>,
) -> Result<Report, String> {
    assess_cues(base, project, fps, true)
}

fn assess_cues(
    base: &[Cue],
    project: &Project,
    fps: Option<(u32, u32)>,
    allow_untranslated: bool,
) -> Result<Report, String> {
    let cues = render(project)?;
    let mut findings = inspect_cues(base, &cues, fps, allow_untranslated)?;
    let mut semantic_cues = cues.clone();
    for cue in &mut semantic_cues {
        cue.locked = false;
    }
    for f in qa::semantic::findings(&semantic_cues)
        .into_iter()
        .chain(qa::evidence::findings(&semantic_cues))
    {
        findings.push(Finding {
            id: f.cue_id,
            code: f.code,
            detail: f.detail,
            inherited: false,
        });
    }
    for f in qa::check_terms(&cues, &project.settings.advanced.terms) {
        findings.push(Finding {
            id: f.cue_id,
            code: f.code,
            detail: format!("已核定詞條不符：{}", f.detail),
            inherited: false,
        });
    }
    let session = &project.review_session;
    let groups = qa::review_units(&project.cues);
    let terms = qa::terms::retained_terms(&project.cues, &project.settings.advanced.terms);
    let valid: Vec<_> = session
        .units
        .iter()
        .filter(|u| {
            u.succeeded
                && review_signature(project, &groups, &terms, &u.ids, &u.model).as_deref()
                    == Some(&u.prompt)
        })
        .collect();
    for cue in &cues {
        let units: Vec<_> = session
            .units
            .iter()
            .filter(|u| u.ids.contains(&cue.id))
            .collect();
        hit(
            &mut findings,
            cue.id,
            "review_failed",
            units.iter().any(|u| !u.succeeded),
            false,
        );
        let current = valid.iter().find(|u| u.ids.contains(&cue.id));
        hit(
            &mut findings,
            cue.id,
            "review_unverified",
            current.is_none(),
            false,
        );
        hit(
            &mut findings,
            cue.id,
            "review_manual",
            valid.iter().any(|unit| unit.pending.contains(&cue.id)),
            false,
        );
        let pending = units.iter().any(|unit| {
            (!valid.iter().any(|v| std::ptr::eq(*v, *unit)) && unit.pending.contains(&cue.id))
                || unit
                    .suggestions
                    .iter()
                    .filter(|s| s.cue_id == cue.id)
                    .any(|s| {
                        !valid.iter().any(|v| std::ptr::eq(*v, *unit))
                            || !session.history.iter().enumerate().any(|(i, d)| {
                                !session.superseded.contains(&i)
                                    && d.cue_id == s.cue_id
                                    && serde_json::to_value(&d.suggestion).ok()
                                        == serde_json::to_value(s).ok()
                                    && d.prompt == unit.prompt
                                    && d.model == unit.model
                                    && d.decision != qa::decision::Decision::Pending
                            })
                    })
        });
        hit(&mut findings, cue.id, "review_pending", pending, false);
    }
    hit(
        &mut findings,
        0,
        "review_pending",
        session.needs_resume
            || !project.v11.pending.is_empty()
            || !project.v11.deferred_pending.is_empty(),
        false,
    );
    hit(
        &mut findings,
        0,
        "glossary_pending",
        !project.glossary.pending.is_empty() || !project.glossary.complete,
        false,
    );
    findings.sort_by(|a, b| (a.id, &a.code, &a.detail).cmp(&(b.id, &b.code, &b.detail)));
    let mut merged: Vec<Finding> = Vec::new();
    for finding in findings {
        if let Some(previous) = merged
            .last_mut()
            .filter(|p| p.id == finding.id && p.code == finding.code)
        {
            if !previous
                .detail
                .split("；")
                .any(|part| part == finding.detail)
            {
                previous.detail.push('；');
                previous.detail.push_str(&finding.detail);
            }
            previous.inherited &= finding.inherited;
        } else {
            merged.push(finding);
        }
    }
    let findings = merged;
    let srt = srt::export(&cues, true);
    let mut signed_project = project.clone();
    signed_project.final_review_progress = None;
    signed_project.video_review_digest = None;
    let canonical_project = serde_json::to_value(&signed_project).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(&(
        "final-review-v2",
        base,
        &canonical_project,
        fps,
        &findings,
        &srt,
    ))
    .map_err(|e| e.to_string())?;
    Ok(Report {
        digest: fingerprint(&bytes),
        findings,
        srt,
    })
}

pub fn approve(report: &Report, digest: &str, decisions: &[Decision]) -> Result<(), String> {
    if digest != report.digest {
        return Err("簽核版本已過期".into());
    }
    let allowed = [
        "cpl_over_16",
        "lines_over_2",
        "cps_over_9",
        "duration_under_830ms",
        "duration_over_7000ms",
        "gap_under_2_frames",
        "overlap",
        "period",
        "line_end_comma",
        "ellipsis",
        "dialogue_spacing",
        "dialogue_lines",
        "name_middle_dot",
        "banned_words",
        "english_residue",
        "simplified",
        "term_missing",
        "term_forbidden",
    ];
    let mut used = HashSet::new();
    for d in decisions {
        if d.reason.trim().is_empty()
            || !used.insert((d.id, d.code.as_str()))
            || !report.findings.iter().any(|f| {
                f.id == d.id
                    && f.code == d.code
                    && (allowed.contains(&f.code.as_str())
                        || semantic_allowed(&f.code)
                        || (f.code == "review_manual" && f.id != 0))
            })
        {
            return Err("例外不存在、不可豁免或理由空白".into());
        }
    }
    for f in &report.findings {
        if !(allowed.contains(&f.code.as_str())
            || semantic_allowed(&f.code)
            || (f.code == "review_manual" && f.id != 0))
            || !used.contains(&(f.id, f.code.as_str()))
        {
            return Err(format!("第 {} 條仍有未處理問題：{}", f.id, f.code));
        }
    }
    Ok(())
}

fn semantic_allowed(code: &str) -> bool {
    [
        "semantic_addition",
        "semantic_address",
        "semantic_condition",
        "semantic_classifier",
        "semantic_departure",
        "semantic_desire",
        "semantic_intent",
        "semantic_leave",
        "semantic_time",
        "semantic_wait",
        "independent_issue",
        "evidence_greeting",
        "evidence_roles",
        "evidence_object",
        "evidence_answer",
        "evidence_direction",
        "evidence_certainty",
        "evidence_word",
        "evidence_action",
        "evidence_aspect",
        "evidence_glyph",
    ]
    .contains(&code)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndependentRow {
    pub id: usize,
    pub time: String,
    pub grade: String,
    pub original: String,
    pub translation: String,
    pub note: String,
    pub status: String,
    pub candidate: String,
    pub hint: String,
}

pub fn assess_independent(
    base: &[Cue],
    project: &Project,
    fps: Option<(u32, u32)>,
    rows: &[IndependentRow],
) -> Result<Report, String> {
    let rendered = render(project)?;
    if rows.len() != rendered.len() {
        return Err("獨立評讀未完整覆蓋".into());
    }
    let mut seen = HashSet::new();
    for row in rows {
        let cue = rendered
            .iter()
            .find(|c| c.id == row.id)
            .ok_or("評讀 ID 不存在")?;
        let stamp = srt::export(std::slice::from_ref(cue), false)
            .lines()
            .nth(1)
            .unwrap_or("")
            .to_owned();
        if !seen.insert(row.id)
            || row.time != stamp
            || row.original != cue.original
            || row.translation != cue.translation
            || !["可用", "潤飾", "需修", "存疑", "未驗"].contains(&row.grade.as_str())
            || !["無候選", "待確認", "有候選"].contains(&row.status.as_str())
            || (["需修", "存疑"].contains(&row.grade.as_str()) && row.note.trim().is_empty())
        {
            return Err("評讀的 ID、時間、內容或狀態不符".into());
        }
    }
    let mut report = assess(base, project, fps)?;
    report.findings.retain(|f| f.code != "review_unverified");
    for row in rows {
        if row.grade == "未驗" {
            report.findings.push(Finding {
                id: row.id,
                code: "review_unverified".into(),
                detail: row.note.clone(),
                inherited: false,
            });
        }
        if ["需修", "存疑"].contains(&row.grade.as_str())
            || row.status != "無候選"
            || !row.candidate.trim().is_empty()
        {
            report.findings.push(Finding {
                id: row.id,
                code: "independent_issue".into(),
                detail: format!(
                    "{}；{}；候選：{}；{}",
                    row.status, row.note, row.candidate, row.hint
                ),
                inherited: false,
            });
        }
    }
    report
        .findings
        .sort_by(|a, b| (a.id, &a.code, &a.detail).cmp(&(b.id, &b.code, &b.detail)));
    report.findings.dedup();
    let data = serde_json::to_vec(&(
        "independent-review-v1",
        &report.digest,
        rows,
        &report.findings,
        &report.srt,
    ))
    .map_err(|e| e.to_string())?;
    report.digest = fingerprint(&data);
    Ok(report)
}

pub mod critic;

/// Prepare an editable copy before independent review, preserving locked and tagged cues.
pub fn format_preview(project: &Project) -> Result<Project, String> {
    static ELLIPSIS: OnceLock<Regex> = OnceLock::new();
    static DIALOGUE: OnceLock<Regex> = OnceLock::new();
    let ellipsis = ELLIPSIS.get_or_init(|| Regex::new(r"\.{2,}|⋯+|…{2,}").unwrap());
    let dialogue = DIALOGUE.get_or_init(|| Regex::new(r"^(\s*[-－])\s+").unwrap());
    let rendered = render_words(project)?;
    let mut result = project.clone();
    let mut changed = false;
    for (original, copy) in project.cues.iter().zip(&rendered) {
        if original.locked
            || tags().is_match(&original.original)
            || tags().is_match(&original.translation)
            || tags().is_match(&copy.translation)
        {
            continue;
        }
        let formatted = copy
            .translation
            .split('\n')
            .map(|line| {
                let line = ellipsis.replace_all(line, "…");
                let line = dialogue.replace(&line, "$1");
                let trimmed = line.trim_end();
                let end = trimmed.len();
                if trimmed.ends_with(['。', '，', '、']) {
                    let char_start = trimmed.trim_end_matches(['。', '，', '、']).len();
                    format!("{}{}", &line[..char_start], &line[end..])
                } else {
                    line.into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if formatted.split('\n').any(|line| line.trim().is_empty()) {
            continue;
        }
        if formatted != original.translation {
            if !crate::engine::apply_translation(
                &mut result,
                original.id,
                original.version,
                formatted,
            ) {
                return Err(format!("第 {} 條無法安全更新", original.id));
            }
            changed = true;
        }
    }
    if changed {
        result.independent_review = None;
        result.clear_final_decisions();
    }
    Ok(result)
}

#[cfg(test)]
mod reading_tests {
    use super::*;

    fn cue(text: &str, duration: u64) -> Cue {
        Cue {
            translation: text.into(),
            end_ms: duration,
            ..Cue::default()
        }
    }

    #[test]
    fn voice_output_matches_ass_srt_and_reading_metrics() {
        let cue = Cue {
            id: 1,
            original: "<i>いやあああああ</i>".into(),
            translation: "<i>不要啊啊啊啊啊</i>".into(),
            start_ms: 1250,
            end_ms: 3010,
            ..Default::default()
        };
        let mut locked = cue.clone();
        locked.id = 2;
        locked.start_ms = 3500;
        locked.end_ms = 4500;
        locked.locked = true;
        let project = Project {
            cues: vec![cue.clone(), locked.clone()],
            ..Default::default()
        };
        let rendered = render(&project).unwrap();
        assert_eq!(rendered[0].translation, "<i>不要——！</i>");
        assert_eq!(rendered[1], locked);
        assert_eq!(project.cues[0], cue);
        assert_eq!(cue_export_text(&cue).unwrap(), "不要——！");
        assert_eq!(reading_metrics(&cue).unwrap().characters, 5);
        assert_eq!(reading_metrics(&locked).unwrap().characters, 7);

        let output = srt::parse(&srt::export(&project.cues, true)).unwrap();
        assert_eq!(
            (output[0].id, output[0].start_ms, output[0].end_ms),
            (1, 1250, 3010)
        );
        assert_eq!(output[0].original, "不要——！");
        assert_eq!(output[1].original, "不要啊啊啊啊啊");
        let original = srt::parse(&srt::export(&project.cues, false)).unwrap();
        assert_eq!(original[0].original, cue.original);
        let style = crate::ass::Style::default();
        assert_eq!(
            crate::ass::layout(&cue, crate::ass::Track::Original, style),
            "いやー！"
        );
        let track = crate::ass::Track::Both;
        assert_eq!(crate::ass::layout(&cue, track, style), "不要——！\nいやー！");
        assert!(crate::ass::encode(&rendered, style, track)
            .unwrap()
            .contains(",,不要——！\\Nいやー！\n"));
    }

    #[test]
    fn digest_is_stable_across_map_insertion_orders_and_roundtrips() {
        let source = Cue {
            id: 1,
            original: "Hello.".into(),
            translation: "你好。".into(),
            end_ms: 2000,
            ..Cue::default()
        };
        let make = |order: &[usize]| {
            let mut outcome = crate::smart::Outcome::default();
            for id in order {
                outcome.routes.insert(*id, "low".into());
            }
            let mut project = Project {
                cues: vec![source.clone()],
                ..Project::default()
            };
            project.smart_audit_snapshot = Some(crate::blind_audit::Snapshot {
                settings_digest: String::new(),
                cues: vec![source.clone()],
                outcome,
            });
            project
        };
        let left = make(&[1, 2, 3, 4, 5]);
        let right = make(&[5, 4, 3, 2, 1]);
        let expected = assess(std::slice::from_ref(&source), &left, None)
            .unwrap()
            .digest;
        assert_eq!(
            expected,
            assess(std::slice::from_ref(&source), &right, None)
                .unwrap()
                .digest
        );
        let loaded: Project = serde_json::from_slice(&serde_json::to_vec(&left).unwrap()).unwrap();
        assert_eq!(
            expected,
            assess(std::slice::from_ref(&source), &loaded, None)
                .unwrap()
                .digest
        );
        let mut changed = loaded;
        changed
            .smart_audit_snapshot
            .as_mut()
            .unwrap()
            .outcome
            .routes
            .insert(1, "high".into());
        assert_ne!(expected, assess(&[source], &changed, None).unwrap().digest);
    }
    #[test]
    fn preview_and_inspect_agree_on_reading_findings() {
        let source = Cue {
            id: 1,
            original: "一".into(),
            translation: "一二三四五六七八九十".into(),
            end_ms: 1000,
            ..Cue::default()
        };
        let metrics = reading_metrics(&source).unwrap();
        let findings = inspect(
            std::slice::from_ref(&source),
            std::slice::from_ref(&source),
            None,
        )
        .unwrap();
        let codes: Vec<_> = findings
            .iter()
            .filter(|f| {
                matches!(
                    f.code.as_str(),
                    "cpl_over_16"
                        | "lines_over_2"
                        | "cps_over_9"
                        | "duration_under_830ms"
                        | "duration_over_7000ms"
                )
            })
            .map(|f| f.code.as_str())
            .collect();
        assert_eq!(codes, vec!["cps_over_9"]);
        assert!(metrics.over_speed());
    }

    #[test]
    fn reading_boundaries_and_invalid_inputs() {
        let m = reading_metrics(&cue("<i>一二三四五六七八九</i>", 1000)).unwrap();
        assert_eq!(
            (m.longest_line, m.lines, m.characters, m.duration_ms),
            (9, 1, 9, 1000)
        );
        assert!(!m.over_speed());
        assert!(reading_metrics(&cue("一二三四五六七八九十", 1000))
            .unwrap()
            .over_speed());
        assert!(
            !reading_metrics(&cue("一二三四五六七八九十一二三四五六", 7000))
                .unwrap()
                .over_line()
        );
        assert!(
            reading_metrics(&cue("一二三四五六七八九十一二三四五六七", 7000))
                .unwrap()
                .over_line()
        );
        assert!(!reading_metrics(&cue("一\n二", 830)).unwrap().over_lines());
        let m = reading_metrics(&cue("一\n二\n三", 829)).unwrap();
        assert!(m.over_lines() && m.short());
        assert!(!reading_metrics(&cue("一", 7000)).unwrap().long());
        assert!(reading_metrics(&cue("一", 7001)).unwrap().long());
        assert!(reading_metrics(&cue("", 1000)).is_none());
        assert!(reading_metrics(&cue("一", 0)).is_none());
        assert_eq!(reading_metrics(&cue("一\r\n\n二", 1000)).unwrap().lines, 2);
        assert!(reading_metrics(&cue("&lt;i&gt;&lt;/i&gt;", 1000)).is_none());
    }
}
