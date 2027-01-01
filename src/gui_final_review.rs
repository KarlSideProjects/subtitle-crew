use super::*;
use gpui::{ScrollHandle, SharedString, Stateful};
use std::collections::{BTreeMap, HashMap, HashSet};
use subtitle_crew::final_review::{self, Decision, Finding, Report};
use subtitle_crew::model::Cue;

#[path = "gui_final_questions.rs"]
mod questions;
#[path = "gui_final_spots.rs"]
mod spots;

#[cfg(unix)]
type VideoIdentity = (u64, u64, u64, i64, i64, i64, i64);
#[cfg(windows)]
type VideoIdentity = (u64, [u8; 16], u64, i64, i64);

pub(super) struct ReviewResume {
    pub revision: u64,
    /// 還沒確認的爭議句數，包含缺譯句。
    pub pending: usize,
    pub workbench_scroll: ScrollHandle,
    digest: String,
    filter: CueFilter,
    asked: BTreeMap<usize, questions::Asked>,
    spot_asked: BTreeMap<usize, questions::Asked>,
    spot_paused: Option<String>,
    tones_open: bool,
}

pub(super) struct FinalReview {
    pub report: Report,
    pub decisions: Vec<Decision>,
    pub selected: usize,
    pub independent_stale: bool,
    pub playback_digest: Option<String>,
    pub playback_cache: Option<(String, VideoIdentity)>,
    pub(super) playback: Option<crate::review_playback::Playback>,
    pub cards_enabled: bool,
    pub cards_output: Option<String>,
    pub cards_report: Option<serde_json::Value>,
    pub cards_running: bool,
    pub blind_choice: Option<&'static str>,
    rendered: Vec<Cue>,
    rows: Vec<ReviewRow>,
    findings_by_id: HashMap<usize, Vec<usize>>,
    film_findings: Vec<usize>,
    browser: ReviewBrowser,
    shortcut_focus: Option<[gpui::Subscription; 2]>,
    /// 每題是 `rendered` 的位置，同類句子合成一題。
    questions: Vec<Vec<usize>>,
    /// 優先抽查的題目，不算進未確認。
    spots: Vec<Vec<usize>>,
    /// `spots` 前面這麼多題是主要清單，後面是展開的語氣類。
    spot_main: usize,
    spot_tones: usize,
    spot_run: Option<spots::SpotRun>,
    spot_counts: spots::SpotCounts,
}

/// 目前譯文的檢查結果，開啟終審和重開專案共用。
struct Assessment {
    report: Report,
    rendered: Vec<Cue>,
    rows: Vec<ReviewRow>,
    findings_by_id: HashMap<usize, Vec<usize>>,
    film_findings: Vec<usize>,
    independent_stale: bool,
}

const CUES_PER_PAGE: usize = 12;
const BORDER: u32 = 0xe5d9cc;
const PAPER: u32 = 0xfffcf8;
const INK: u32 = 0x30231b;
const MUTED: u32 = 0x6b594d;
const ACCENT: u32 = 0xad452a;
const ACTIVE: u32 = 0xf9ebe2;
const GREEN: u32 = 0x145d48;
const GREEN_TINT: u32 = 0xe1eee5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum CueFilter {
    All,
    Pending,
    Passed,
    /// 一頁選擇題，只列有疑點的句子。
    #[default]
    Disputed,
    /// 背景重讀找到的可疑句，選看。
    Spot,
}

impl CueFilter {
    fn includes(self, row: &ReviewRow) -> bool {
        match self {
            Self::All => true,
            Self::Pending => !row.passed,
            Self::Passed => row.passed,
            Self::Disputed => !row.disputes.is_empty(),
            // 由抽查題目決定，不看疑點。
            Self::Spot => false,
        }
    }

    fn is_questions(self) -> bool {
        matches!(self, Self::Disputed | Self::Spot)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReviewPanel {
    Film,
    Terms,
    Tools,
    Message,
}

#[derive(Clone, Default)]
struct ReviewBrowser {
    filter: CueFilter,
    panel: Option<ReviewPanel>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    panel_scroll: ScrollHandle,
    shortcut_keys: [bool; 3],
    pass_released: Option<std::time::Instant>,
    asked: BTreeMap<usize, questions::Asked>,
    spot_asked: BTreeMap<usize, questions::Asked>,
    /// 暫停的原因。有值就不自動開始。
    spot_paused: Option<String>,
    tones_open: bool,
}

#[derive(PartialEq)]
enum PassAction {
    Toggle,
    Accept,
}

struct ReviewRow {
    index: usize,
    passed: bool,
    has_translation: bool,
    disputes: Vec<DisputeReason>,
    /// 列在「優先抽查」。
    spotted: bool,
}

impl ReviewRow {
    fn is_disputed(&self) -> bool {
        !self.passed && !self.disputes.is_empty()
    }
}

fn disputed_count(rows: &[ReviewRow]) -> usize {
    rows.iter().filter(|row| row.is_disputed()).count()
}

#[derive(Clone, Copy)]
enum DisputeReason {
    Finding(usize),
    Candidate,
    Pending,
    Deferred,
    Conflict,
    Stale,
}

impl DisputeReason {
    fn label(self, findings: &[Finding]) -> &'static str {
        match self {
            Self::Finding(index) => match findings[index].code.as_str() {
                "english_residue" => "英文殘留",
                "translation_empty" => "匯出後沒有譯文",
                "simplified" => "簡體或用語",
                "banned_words" => "地區用語",
                "review_manual" => "人工核對",
                "review_pending" => "審校待處理",
                "glossary_pending" => "待定名詞",
                "review_unverified" => "尚未評讀",
                "review_failed" => "審校失敗",
                "independent_issue" => "評讀疑點",
                _ => "需要核對",
            },
            Self::Candidate => "AI 有另一種譯法",
            Self::Pending => "審校待確認",
            Self::Deferred => "延後確認",
            Self::Conflict => "審校分歧",
            Self::Stale => "評讀疑點",
        }
    }

    fn detail(self, findings: &[Finding]) -> String {
        let explanation = match self {
            Self::Finding(index) => findings[index].detail.as_str(),
            Self::Candidate => "請比較候選與目前譯文。",
            Self::Pending => "審校仍有疑點，請核對這句譯文。",
            Self::Deferred => "這句保留給人工確認。",
            Self::Conflict => "審校結果有分歧，請核對下方的說明。",
            Self::Stale => "之前的獨立評讀對這句有疑問，請再看一次。",
        };
        format!("{}　{explanation}", self.label(findings))
    }
}

fn review_rows(
    cues: &[Cue],
    passed: impl Fn(&Cue) -> bool,
    mut disputes: HashMap<usize, Vec<DisputeReason>>,
) -> Vec<ReviewRow> {
    let mut seen = HashSet::new();
    cues.iter()
        .enumerate()
        .filter(|(_, cue)| seen.insert(cue.id))
        .map(|(index, cue)| ReviewRow {
            index,
            passed: passed(cue),
            has_translation: final_review::cue_export_text(cue).is_ok(),
            disputes: disputes.remove(&cue.id).unwrap_or_default(),
            spotted: false,
        })
        .collect()
}

fn nearest_cue(rows: &[&ReviewRow], index: usize) -> Option<usize> {
    let position = rows.partition_point(|row| row.index < index);
    rows.get(position)
        .or_else(|| rows.last())
        .map(|row| row.index)
}

fn adjacent_cue(rows: &[&ReviewRow], index: usize, forward: bool) -> Option<usize> {
    // 抽查把語氣類排在最後，清單不一定照片中順序。
    if let Some(at) = rows.iter().position(|row| row.index == index) {
        let next = if forward {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        return next.and_then(|at| rows.get(at)).map(|row| row.index);
    }
    if forward {
        let position = rows.partition_point(|row| row.index <= index);
        rows.get(position).map(|row| row.index)
    } else {
        let position = rows.partition_point(|row| row.index < index);
        position.checked_sub(1).map(|at| rows[at].index)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReviewShortcut {
    Pass,
    Previous,
    Next,
}

fn review_shortcut(key: &str) -> Option<ReviewShortcut> {
    match key {
        "p" => Some(ReviewShortcut::Pass),
        "left" => Some(ReviewShortcut::Previous),
        "right" => Some(ReviewShortcut::Next),
        _ => None,
    }
}

fn begin_review_shortcut(keys: &mut [bool; 3], event: &KeyDownEvent) -> Option<ReviewShortcut> {
    let shortcut = review_shortcut(&event.keystroke.key)?;
    // X11 過濾連發的放開事件，卻不會設定 is_held。
    let was_held = std::mem::replace(&mut keys[shortcut as usize], true);
    (!was_held
        && !event.is_held
        && !event.prefer_character_input
        && !event.keystroke.modifiers.modified())
    .then_some(shortcut)
}

fn index_findings(
    findings: &[Finding],
    cues: &[Cue],
    independent_current: bool,
) -> (HashMap<usize, Vec<usize>>, Vec<usize>) {
    let known: HashSet<_> = cues.iter().map(|cue| cue.id).collect();
    let mut by_cue = HashMap::<_, Vec<_>>::new();
    let mut by_film = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        // 未取得本版評讀時，整片提示一次即可。
        if !independent_current && finding.code == "review_unverified" {
            continue;
        }
        if finding.id != 0 && known.contains(&finding.id) {
            by_cue.entry(finding.id).or_default().push(index);
        } else {
            by_film.push(index);
        }
    }
    (by_cue, by_film)
}

fn is_format_finding(code: &str) -> bool {
    matches!(
        code,
        "cpl_over_16"
            | "lines_over_2"
            | "cps_over_9"
            | "duration_under_830ms"
            | "duration_over_7000ms"
            | "gap_under_2_frames"
            | "overlap"
            | "period"
            | "line_end_comma"
            | "ellipsis"
            | "dialogue_spacing"
            | "dialogue_lines"
            | "name_middle_dot"
    )
}

fn index_disputes(
    project: &Project,
    suggestions: &[qa::ai::Suggestion],
    findings: &[Finding],
    findings_by_id: &HashMap<usize, Vec<usize>>,
    independent_stale: bool,
) -> HashMap<usize, Vec<DisputeReason>> {
    let mut disputes = HashMap::<_, Vec<_>>::new();
    for (&id, indices) in findings_by_id {
        for &index in indices {
            if !is_format_finding(&findings[index].code) {
                disputes
                    .entry(id)
                    .or_default()
                    .push(DisputeReason::Finding(index));
            }
        }
    }
    for (ids, reason) in [
        (
            suggestions
                .iter()
                .map(|item| item.cue_id)
                .collect::<HashSet<_>>(),
            DisputeReason::Candidate,
        ),
        (
            project.v11.pending.iter().copied().collect(),
            DisputeReason::Pending,
        ),
        (
            project.v11.deferred_pending.iter().copied().collect(),
            DisputeReason::Deferred,
        ),
        (
            project.v11.conflicts.iter().map(|item| item.id).collect(),
            DisputeReason::Conflict,
        ),
    ] {
        for id in ids {
            disputes.entry(id).or_default().push(reason);
        }
    }
    // 評讀過期只保留原本有疑問的句子。整片過期另外在頁尾提示。
    if independent_stale {
        for row in project.independent_review.iter().flatten() {
            if ["需修", "存疑"].contains(&row.grade.as_str()) || row.status != "無候選" {
                disputes
                    .entry(row.id)
                    .or_default()
                    .push(DisputeReason::Stale);
            }
        }
    }
    disputes
}

fn can_reason(finding: &Finding) -> bool {
    let sample = Report {
        digest: String::new(),
        findings: vec![finding.clone()],
        srt: String::new(),
    };
    final_review::approve(
        &sample,
        &sample.digest,
        &[Decision {
            id: finding.id,
            code: finding.code.clone(),
            reason: "確認".into(),
        }],
    )
    .is_ok()
}

fn review_button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PAPER))
        .text_sm()
        .cursor_pointer()
        .hover(|button| button.border_color(rgb(MUTED)))
        .child(label.into())
}

fn review_card() -> Div {
    div()
        .min_w_0()
        .min_h_0()
        .bg(rgb(PAPER))
        .rounded_lg()
        .border_1()
        .border_color(rgb(BORDER))
        .overflow_hidden()
        .flex()
        .flex_col()
}

fn review_caption(label: impl Into<SharedString>) -> Div {
    div().text_sm().text_color(rgb(MUTED)).child(label.into())
}

fn review_stamp(cue: &Cue) -> String {
    srt::export(std::slice::from_ref(cue), false)
        .lines()
        .nth(1)
        .unwrap_or_default()
        .replace(',', ".")
        .replace(" --> ", "–")
}

fn review_badge(row: &ReviewRow, passed: bool) -> Div {
    let (label, back, text) = if passed {
        ("✓ 已確認", GREEN_TINT, GREEN)
    } else if row.spotted {
        ("選看", 0xeee8df, MUTED)
    } else if row.disputes.is_empty() {
        ("沒有疑點", 0xeee8df, MUTED)
    } else {
        ("未確認", ACTIVE, ACCENT)
    };
    div()
        .px_2()
        .rounded_sm()
        .text_xs()
        .flex_shrink_0()
        .bg(rgb(back))
        .text_color(rgb(text))
        .child(label)
}

fn export_translation(cue: &Cue) -> String {
    final_review::cue_export_text(cue).unwrap_or_else(|_| "尚無譯文".into())
}

impl FinalReview {
    /// 選擇題只以每題第一句定位。
    fn visible_rows(&self) -> Vec<&ReviewRow> {
        if self.browser.filter.is_questions() {
            return self
                .deck()
                .iter()
                .filter_map(|question| {
                    self.rows
                        .binary_search_by_key(&question[0], |row| row.index)
                        .ok()
                        .map(|at| &self.rows[at])
                })
                .collect();
        }
        self.rows
            .iter()
            .filter(|row| self.browser.filter.includes(row))
            .collect()
    }

    fn page_size(&self) -> usize {
        if self.browser.filter.is_questions() {
            questions::QUESTIONS_PER_PAGE
        } else {
            CUES_PER_PAGE
        }
    }

    fn missing_count(&self) -> usize {
        self.rows.iter().filter(|row| !row.has_translation).count()
    }

    pub(super) fn disputed_count(&self) -> usize {
        disputed_count(&self.rows)
    }

    fn toggle_cards(&mut self) {
        self.cards_enabled = !self.cards_enabled;
    }

    fn cards_allowed(&self) -> bool {
        self.cards_enabled
    }
}

fn video_digest(project: &Project, path: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    hash.update(
        serde_json::to_vec(&(
            &project.cues,
            final_review::render(project)?,
            &project.settings.advanced.terms,
            project.video_fps,
        ))
        .map_err(|e| e.to_string())?,
    );
    if let Some(index) = project.asr_audio_stream {
        hash.update(format!("\nasr_audio_stream={index}"));
    }
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

#[cfg(unix)]
fn video_identity(path: &str) -> Result<VideoIdentity, String> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() {
        return Err("影片不是一般檔案".into());
    }
    Ok((
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    ))
}

#[cfg(windows)]
fn video_identity(path: &str) -> Result<VideoIdentity, String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_ID_INFO,
    };
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("影片不是一般檔案".into());
    }
    let mut id = FILE_ID_INFO::default();
    let mut times = FILE_BASIC_INFO::default();
    // Both buffers are writable Win32 structures of the requested class.
    unsafe {
        if GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            std::mem::size_of_val(&id) as u32,
        ) == 0
            || GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut times).cast(),
                std::mem::size_of_val(&times) as u32,
            ) == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok((
        id.VolumeSerialNumber,
        id.FileId.Identifier,
        metadata.len(),
        times.LastWriteTime,
        times.ChangeTime,
    ))
}

fn verify_playback(success: bool, before: &str, after: &str) -> Result<(), String> {
    if !success {
        return Err("影片播放失敗".into());
    }
    if before != after {
        return Err("影片在播放期間改變".into());
    }
    Ok(())
}

fn finding_group(code: &str) -> u8 {
    if code == "glossary_pending" {
        0
    } else if code.starts_with("review_")
        || code.starts_with("semantic_")
        || code == "independent_issue"
    {
        1
    } else if matches!(
        code,
        "duration_under_830ms"
            | "duration_over_7000ms"
            | "overlap"
            | "gap_under_2_frames"
            | "fps_unverified"
    ) {
        2
    } else {
        3
    }
}
fn finding_label(code: &str) -> &'static str {
    match finding_group(code) {
        0 => "待定名詞",
        1 => "需要核對",
        2 => "原始時間",
        _ => "文字格式",
    }
}

fn write_final(path: &str, text: &str) -> Result<(), String> {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let target = Path::new(path);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or("輸出檔名不合法")?
        .to_string_lossy();
    let temp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        if fs::read(&temp).map_err(|e| e.to_string())? != text.as_bytes() {
            return Err("輸出回讀不一致".into());
        }
        fs::hard_link(&temp, target).map_err(|e| e.to_string())?;
        Ok(())
    })();
    let _ = fs::remove_file(temp);
    result
}

fn submission_directory() -> Result<std::path::PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("無法找到提交紀錄位置")?;
    #[cfg(unix)]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|p| std::path::PathBuf::from(p).join(".local/share"))
        })
        .ok_or("無法找到提交紀錄位置")?;
    Ok(base.join("subtitle-crew/submissions"))
}

fn private_directory(path: &Path, recursive: bool) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(recursive)
        .create(path)
        .map_err(|e| e.to_string())
}

fn publish_final(
    report: &Report,
    digest: &str,
    decisions: &[Decision],
    path: &str,
    directory: &Path,
    video_digest: &str,
) -> Result<(), String> {
    final_review::approve(report, digest, decisions)?;
    if digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || video_digest.len() != 64
        || !video_digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("簽核指紋不合法".into());
    }
    let mut ordered = decisions.to_vec();
    ordered.sort_by(|a, b| (a.id, &a.code).cmp(&(b.id, &b.code)));
    let record = serde_json::to_string(&serde_json::json!({
        "format": "subtitle-crew-submission-v1", "digest": digest,
        "srt_sha256": final_review::fingerprint(report.srt.as_bytes()), "video_review_digest": video_digest,
        "findings": report.findings, "decisions": ordered,
    }))
    .map_err(|e| e.to_string())?;
    private_directory(directory, true)?;
    let record_path = directory.join(format!("{digest}.json"));
    if let Err(error) = write_final(record_path.to_str().ok_or("紀錄路徑不合法")?, &record) {
        if fs::read(&record_path).ok().as_deref() != Some(record.as_bytes()) {
            return Err(format!("此版本已有不同的提交紀錄或無法保存：{error}"));
        }
    }
    match write_final(path, &report.srt) {
        Ok(()) => Ok(()),
        Err(_error) if fs::read(path).ok().as_deref() == Some(report.srt.as_bytes()) => Ok(()),
        Err(error) => Err(error),
    }
}

fn blind_input_digest(project: &Project) -> String {
    let mut value = serde_json::to_value((
        &project.smart_audit_snapshot,
        &project.cues,
        &project.independent_review,
        &project.prior_independent_review,
        &project.settings.advanced.terms,
    ))
    .unwrap_or_default();
    value.sort_all_objects();
    final_review::fingerprint(&serde_json::to_vec(&value).unwrap_or_default())
}

fn formal_srt(project: &Project) -> Result<String, String> {
    formal_cues(project).map(|cues| srt::export(&cues, true))
}

pub(super) fn write_adjacent_srt(source: &Path, text: &str) -> Result<String, String> {
    use std::io::ErrorKind;

    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("原始檔名不合法")?;
    let mut number = 1;
    loop {
        let filename = if number == 1 {
            format!("{stem}.zh-TW.srt")
        } else {
            format!("{stem}.{number}.zh-TW.srt")
        };
        let target = source.with_file_name(filename);
        number += 1;
        match fs::symlink_metadata(&target) {
            Ok(_) => continue,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
        let path = target.to_str().ok_or("輸出路徑不合法")?;
        match write_new(path, text) {
            Ok(()) => return Ok(path.to_owned()),
            // 另一個程序可能在查詢後先寫入同名檔案。
            Err(_) if fs::symlink_metadata(&target).is_ok() => continue,
            Err(error) => return Err(error),
        }
    }
}

/// 正式匯出的字幕。沒確認的爭議句照目前譯文，缺譯或時間軸不符才擋下。
pub(super) fn formal_cues(project: &Project) -> Result<Vec<Cue>, String> {
    let rendered = final_review::render(project)?;
    let base = project
        .original_baseline
        .as_deref()
        .ok_or("缺少原始時間軸")?;
    final_review::validate_baseline(base, &rendered)?;
    if rendered.is_empty() {
        return Err("沒有字幕可以匯出".into());
    }
    if let Some(cue) = rendered
        .iter()
        .find(|cue| final_review::cue_export_text(cue).is_err())
    {
        return Err(format!("第 {} 句還沒有譯文", cue.id));
    }
    Ok(rendered)
}

impl Studio {
    pub(super) fn export_passed(&mut self, path: &str, revision: u64, cx: &mut Context<Self>) {
        let result = if self.revision != revision || self.cancel.is_some() || self.starting {
            Err("工作狀態已變更，請重新匯出".into())
        } else {
            Self::prepare_formal_export(
                &self.project,
                &self.suggestions,
                self.current_review_count(),
            )
            .and_then(|(text, count)| {
                write_new(path, &text)?;
                Ok((path.to_owned(), count, text))
            })
        };
        self.finish_formal_export(result, revision, cx);
    }

    pub(super) fn quick_export_source(&self) -> Option<&Path> {
        if let Some((path, _)) = &self.progress_file {
            Some(path)
        } else if self.recovery.recovered {
            None
        } else {
            self.original_path.as_deref().map(Path::new)
        }
    }

    pub(super) fn quick_export(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.starting || self.flow.dialog.is_some() {
            self.status = "未匯出：請先等目前的工作結束".into();
            cx.notify();
            return;
        }
        let Some(source) = self.quick_export_source().map(Path::to_owned) else {
            self.status = "未匯出：找不到原始檔案的位置，請選擇存放位置".into();
            cx.notify();
            return;
        };
        let project = self.project.clone();
        let suggestions = self.suggestions.clone();
        let count = self.current_review_count();
        let revision = self.revision;
        let dialog = Some((6, "儲存繁中字幕"));
        self.flow.dialog = dialog;
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { Self::prepare_formal_export(&project, &suggestions, count) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.flow.dialog != dialog {
                    return;
                }
                this.flow.dialog = None;
                let result = if this.revision != revision || this.cancel.is_some() || this.starting
                {
                    Err("工作狀態已變更，請重新匯出".into())
                } else {
                    result.and_then(|(text, count)| {
                        write_adjacent_srt(&source, &text).map(|path| (path, count, text))
                    })
                };
                this.finish_formal_export(result, revision, cx);
            });
        })
        .detach();
    }

    fn prepare_formal_export(
        project: &Project,
        suggestions: &[qa::ai::Suggestion],
        count: Option<usize>,
    ) -> Result<(String, usize), String> {
        let text = formal_srt(project)?;
        let count = match count {
            Some(count) => count,
            None => disputed_count(&Self::assess_rows(project, suggestions)?.rows),
        };
        Ok((text, count))
    }

    fn finish_formal_export(
        &mut self,
        result: Result<(String, usize, String), String>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((path, count, text)) => {
                self.output_path = Some(path.clone());
                self.flow.exported = Some(revision);
                self.flow.exported_pending = Some((revision, count));
                self.flow.record_export(Some(text));
                let note = self.unconfirmed_note();
                self.flow.log(format!("已正式匯出 SRT{note}"));
                self.status = format!("已正式匯出 SRT{note}：{path}");
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_PASSED_EXPORT");
                }
            }
            Err(error) => self.status = format!("未匯出：{error}"),
        }
        cx.notify();
    }

    /// 沒有未確認的爭議句，也沒有缺譯。
    pub(super) fn final_ready(&self) -> bool {
        self.final_resume
            .as_ref()
            .is_some_and(|r| r.revision == self.revision && r.pending == 0)
    }

    pub(super) fn unconfirmed_count(&self) -> usize {
        self.current_review_count().unwrap_or_else(|| {
            self.flow
                .exported_pending
                .filter(|(revision, _)| *revision == self.revision)
                .map_or(0, |(_, count)| count)
        })
    }

    fn current_review_count(&self) -> Option<usize> {
        self.final_review
            .as_ref()
            .map(FinalReview::disputed_count)
            .or_else(|| {
                self.final_resume
                    .as_ref()
                    .filter(|r| r.revision == self.revision)
                    .map(|r| r.pending)
            })
    }

    /// 匯出訊息和紀錄要寫明還有幾句沒看過。
    pub(super) fn unconfirmed_note(&self) -> String {
        match self.unconfirmed_count() {
            0 => String::new(),
            count => format!("（其中 {count} 句未確認）"),
        }
    }

    pub(super) fn refresh_history_final(&mut self, cx: &mut Context<Self>) {
        self.final_resume = None;
        if self.final_review.is_some() {
            self.open_final_review(cx);
        }
    }

    pub(super) fn restore_passed_review(&mut self) {
        let confirmed = self
            .project
            .final_review_progress
            .as_ref()
            .is_some_and(|progress| !progress.passes.is_empty());
        if !confirmed || formal_cues(&self.project).is_err() {
            return;
        }
        let Ok(found) = Self::assess_rows(&self.project, &self.suggestions) else {
            return;
        };
        if !found.rows.iter().any(ReviewRow::is_disputed) {
            self.final_resume = Some(ReviewResume {
                revision: self.revision,
                pending: 0,
                workbench_scroll: ScrollHandle::new(),
                digest: found.report.digest,
                filter: CueFilter::default(),
                asked: BTreeMap::new(),
                spot_asked: BTreeMap::new(),
                spot_paused: None,
                tones_open: false,
            });
        }
    }

    fn leave_final_review(&mut self, guide: bool, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.starting || self.flow.dialog.is_some() {
            self.status = "請先等目前的工作結束，再離開終審".into();
            cx.notify();
            return;
        }
        let Some(review) = self.final_review.take() else {
            return;
        };
        let workbench_scroll = ScrollHandle::new();
        workbench_scroll.scroll_to_top_of_item(self.selected);
        self.final_resume = Some(ReviewResume {
            revision: self.revision,
            pending: review.disputed_count(),
            workbench_scroll,
            digest: review.report.digest,
            filter: review.browser.filter,
            asked: review.browser.asked,
            spot_asked: review.browser.spot_asked,
            spot_paused: review.browser.spot_paused,
            tones_open: review.browser.tones_open,
        });
        self.journey = if guide {
            self.show_tuning = false;
            self.current_journey()
        } else {
            // 工作台的舊篩選可能會把正在核對的句子移出選取。
            self.filter = false;
            self.issue_filter = false;
            gui_journey::Journey::Workbench
        };
        self.status = "已保留終審位置，離開前請儲存進度".into();
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!(
                "SMOKE_FINAL_BACK {}",
                if guide { "guide" } else { "workbench" }
            );
        }
        cx.notify();
    }

    fn passed_export_button(&self, label: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        review_button("export_passed", label)
            .bg(rgb(GREEN))
            .text_color(rgb(0xffffff))
            .on_click(cx.listener(|this, _, _, cx| this.action("export_passed", cx)))
    }

    fn final_navigation(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap_2()
            .child(
                review_button("final_back", "返回工作台")
                    .on_click(cx.listener(|this, _, _, cx| this.leave_final_review(false, cx))),
            )
            .child(
                review_button("final_guide", "返回引導")
                    .on_click(cx.listener(|this, _, _, cx| this.leave_final_review(true, cx))),
            )
    }

    pub(super) fn open_final_review(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.starting {
            self.status = "請先停止工作並等候結束，再進行終審".into();
        } else if self.project.original_baseline.is_some() {
            match Self::assess_rows(&self.project, &self.suggestions) {
                Ok(Assessment {
                    report,
                    rendered,
                    mut rows,
                    findings_by_id,
                    film_findings,
                    independent_stale,
                }) => {
                    self.draft_prompt = false;
                    self.flow.log_kind(
                        crate::gui_flow::HistoryKind::Rule,
                        format!("技術全檢完成 · 共 {} 項待檢視", report.findings.len()),
                    );
                    let decisions = self
                        .project
                        .final_review_progress
                        .as_ref()
                        .filter(|p| p.digest == report.digest)
                        .map(|p| p.decisions.clone())
                        .unwrap_or_default();
                    let mut browser = self
                        .final_review
                        .as_ref()
                        .map(|r| r.browser.clone())
                        .unwrap_or_default();
                    let resume = self
                        .final_resume
                        .take()
                        .filter(|r| r.digest == report.digest);
                    let resumed = resume.is_some();
                    if let Some(resume) = resume {
                        browser.filter = resume.filter;
                        browser.asked = resume.asked;
                        browser.spot_asked = resume.spot_asked;
                        browser.spot_paused = resume.spot_paused;
                        browser.tones_open = resume.tones_open;
                        #[cfg(test)]
                        if smoke_endpoint().is_some() {
                            eprintln!(
                                "SMOKE_FINAL_RESUME {:?} {}",
                                browser.filter,
                                self.selected + 1
                            );
                        }
                    }
                    if browser.filter == CueFilter::Passed
                        && rows.get(self.selected).is_some_and(|row| !row.passed)
                    {
                        browser.filter = CueFilter::Pending;
                    }
                    let questions = questions::collect(
                        &self.project,
                        &self.suggestions,
                        &report.findings,
                        &mut rows,
                        &mut browser.asked,
                    );
                    let keep_place = self.final_review.is_some() || resumed;
                    let playback_cache = self
                        .final_review
                        .as_ref()
                        .filter(|old| old.report.digest == report.digest)
                        .and_then(|old| old.playback_cache.clone());
                    let cards_enabled = self.final_review.as_ref().is_some_and(|r| r.cards_enabled);
                    let cards_output = self
                        .final_review
                        .as_ref()
                        .and_then(|r| r.cards_output.clone());
                    let cards_report = self
                        .final_review
                        .as_ref()
                        .and_then(|r| r.cards_report.clone());
                    let cards_running = self.final_review.as_ref().is_some_and(|r| r.cards_running);
                    let shortcut_focus = self
                        .final_review
                        .as_mut()
                        .and_then(|review| review.shortcut_focus.take());
                    let spot_run = self
                        .final_review
                        .as_mut()
                        .and_then(|review| review.spot_run.take());
                    if self.final_review.is_none() && !resumed {
                        self.flow.technical_checked();
                    }
                    self.final_review = Some(FinalReview {
                        report,
                        decisions,
                        selected: 0,
                        independent_stale,
                        playback_digest: None,
                        playback_cache,
                        playback: None,
                        cards_enabled,
                        cards_output,
                        cards_report,
                        cards_running,
                        blind_choice: None,
                        rendered,
                        rows,
                        findings_by_id,
                        film_findings,
                        browser,
                        shortcut_focus,
                        questions,
                        spots: Vec::new(),
                        spot_main: 0,
                        spot_tones: 0,
                        spot_run,
                        spot_counts: Default::default(),
                    });
                    if let Some(review) = &mut self.final_review {
                        review.collect_spots(&self.project);
                    }
                    let first_open = !keep_place;
                    self.place_final_selection(first_open);
                    if !independent_stale
                        && self
                            .project
                            .blind_audit_progress
                            .as_ref()
                            .is_none_or(|progress| {
                                progress.digest != blind_input_digest(&self.project)
                            })
                    {
                        if let (Some(snapshot), Some(rows)) = (
                            &self.project.smart_audit_snapshot,
                            &self.project.independent_review,
                        ) {
                            if serde_json::to_vec(&snapshot.cues).ok()
                                == serde_json::to_vec(&self.project.cues).ok()
                                && snapshot.settings_digest
                                    == final_review::fingerprint(
                                        &serde_json::to_vec(&self.project.settings)
                                            .unwrap_or_default(),
                                    )
                            {
                                if let Ok((blind, key)) = subtitle_crew::blind_audit::prepare(
                                    &snapshot.cues,
                                    &snapshot.outcome.routes,
                                    rows,
                                    self.project.prior_independent_review.as_deref(),
                                    11,
                                ) {
                                    let digest = blind_input_digest(&self.project);
                                    if let Some(previous) = self.project.blind_audit_progress.take()
                                    {
                                        self.project.previous_blind_audits.push(previous);
                                    }
                                    self.project.blind_audit_progress =
                                        Some(subtitle_crew::blind_audit::Progress {
                                            digest,
                                            rows: blind,
                                            key,
                                            verdicts: Vec::new(),
                                            revealed: false,
                                        });
                                    self.revision += 1;
                                }
                            }
                        }
                    }
                    self.status = if independent_stale {
                        "獨立評讀已過期，請重新評讀或匯入"
                    } else if self.project.independent_review.is_some()
                        && self
                            .project
                            .blind_audit_progress
                            .as_ref()
                            .is_none_or(|p| p.digest != blind_input_digest(&self.project))
                    {
                        "缺少可綁定的智慧分流紀錄；低風險盲審需重新審校"
                    } else if resumed {
                        "已回到上次的終審清單。"
                    } else {
                        "選好的句子會記成你確認過。記得儲存進度。"
                    }
                    .into();
                    #[cfg(test)]
                    if smoke_endpoint().is_some() {
                        eprintln!("SMOKE_FINAL_REVIEW");
                    }
                    self.auto_spot_check(cx);
                }
                Err(error) => {
                    self.final_review = None;
                    self.status = format!("無法建立終審：{error}；可另存草稿");
                    self.draft_prompt = true;
                }
            }
        } else {
            self.status = "此專案沒有保存原始時間軸，無法正式匯出；可另存草稿".into();
            self.draft_prompt = true;
        }
        cx.notify();
    }

    fn assess_rows(
        project: &Project,
        suggestions: &[qa::ai::Suggestion],
    ) -> Result<Assessment, String> {
        let base = project.original_baseline.as_ref().ok_or("缺少原始時間軸")?;
        let strict = Self::assess_final(project, base, true);
        let independent_stale = strict.is_err() && project.independent_review.is_some();
        let mut report = if independent_stale {
            strict.or_else(|_| final_review::assess_preview(base, project, project.video_fps))?
        } else {
            strict?
        };
        let rendered = final_review::render(project)?;
        report
            .findings
            .sort_by_key(|f| (finding_group(&f.code), f.id));
        let (findings_by_id, film_findings) = index_findings(
            &report.findings,
            &rendered,
            project.independent_review.is_some() && !independent_stale,
        );
        let rows = review_rows(
            &rendered,
            |cue| project.translation_passed(cue),
            index_disputes(
                project,
                suggestions,
                &report.findings,
                &findings_by_id,
                independent_stale,
            ),
        );
        Ok(Assessment {
            report,
            rendered,
            rows,
            findings_by_id,
            film_findings,
            independent_stale,
        })
    }

    /// 重算後盡量留在原句，首次進入才從第一題開始。
    fn place_final_selection(&mut self, first_open: bool) {
        let Some(review) = &mut self.final_review else {
            return;
        };
        let disputed = review.browser.filter.is_questions();
        let visible = review.visible_rows();
        let next = if first_open && disputed {
            visible.first().map(|row| row.index)
        } else if disputed && review.question_of(self.selected).is_some() {
            None
        } else {
            nearest_cue(&visible, self.selected)
        };
        let position = next.and_then(|index| {
            visible
                .iter()
                .position(|row| row.index == index)
                .map(|at| (index, at))
        });
        if let Some((index, at)) = position {
            self.selected = index;
            review
                .browser
                .list_scroll
                .scroll_to_item(at % review.page_size());
        }
        review.selected = review
            .rendered
            .get(self.selected)
            .and_then(|cue| review.findings_by_id.get(&cue.id))
            .map_or(0, |findings| findings[0]);
    }

    fn assess_final(project: &Project, base: &[Cue], preview: bool) -> Result<Report, String> {
        let mut report = match &project.independent_review {
            Some(rows) => final_review::assess_independent(base, project, project.video_fps, rows),
            None if preview => final_review::assess_preview(base, project, project.video_fps),
            None => final_review::assess(base, project, project.video_fps),
        }?;
        let mut issues: Vec<(usize, String)> = Vec::new();
        if let Some(progress) = project
            .blind_audit_progress
            .as_ref()
            .filter(|p| p.revealed && p.digest == blind_input_digest(project))
        {
            for verdict in &progress.verdicts {
                if verdict.judgment == "error" || verdict.judgment == "uncertain" {
                    issues.push((
                        verdict.id,
                        format!(
                            "{}：{}",
                            if verdict.judgment == "error" {
                                "盲審人工標記有錯"
                            } else {
                                "盲審人工標記待確認"
                            },
                            verdict.reason
                        ),
                    ));
                }
            }
        }
        if let Some(prior) = &project.prior_independent_review {
            for row in prior {
                let valid = base.iter().any(|cue| {
                    cue.id == row.id
                        && cue.original == row.original
                        && subtitle_crew::srt::export(std::slice::from_ref(cue), false)
                            .lines()
                            .nth(1)
                            == Some(row.time.as_str())
                });
                if valid
                    && (matches!(row.grade.as_str(), "需修" | "存疑" | "未驗")
                        || matches!(row.status.as_str(), "待確認" | "有候選")
                        || !row.candidate.trim().is_empty())
                {
                    issues.push((row.id, "歷史評讀疑點，需人工重新核對".into()));
                }
            }
        }
        for (id, detail) in issues {
            if let Some(finding) = report
                .findings
                .iter_mut()
                .find(|f| f.id == id && f.code == "independent_issue")
            {
                finding.detail.push('；');
                finding.detail.push_str(&detail);
            } else {
                report.findings.push(final_review::Finding {
                    id,
                    code: "independent_issue".into(),
                    detail,
                    inherited: false,
                });
            }
        }
        Ok(report)
    }

    fn start_independent_review(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
            self.status = "正在停止評讀".into();
            cx.notify();
            return;
        }
        if self.starting {
            return;
        }
        let spots::Critic {
            endpoint,
            model,
            limit,
            tuning,
            local,
        } = self.critic();
        if !local {
            self.status = "請先設定本機模型服務；不會自動傳送到遠端".into();
            cx.notify();
            return;
        }
        let cues = match final_review::render(&self.project) {
            Ok(cues) => cues,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let project = self.project.clone();
        let revision = self.revision;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.status = "逐條評讀中；可按停止".into();
        cx.notify();
        let worker_cancel = cancel.clone();
        let cache = self.critic_cache.clone();
        let prefix = final_review::fingerprint(
            format!("{endpoint}\n{model}\n{limit}\n{}", tuning.signature()).as_bytes(),
        );
        let terms = project.settings.advanced.terms.clone();
        let work = cx.background_executor().spawn(async move {
            final_review::critic::evaluate_cached_with_terms(
                &cues,
                &terms,
                |key| {
                    Ok(cache
                        .lock()
                        .map_err(|_| "評讀快取無法讀取")?
                        .get(&format!("{prefix}{key}"))
                        .cloned())
                },
                |key, value| {
                    cache
                        .lock()
                        .map_err(|_| "評讀快取無法儲存")?
                        .insert(format!("{prefix}{key}"), value.to_string());
                    Ok(())
                },
                |prompt| {
                    if worker_cancel.load(Ordering::Acquire) {
                        return Err("已停止".into());
                    }
                    subtitle_crew::provider::complete_with_tuning(
                        &endpoint, &model, "", prompt, limit, &tuning,
                    )
                    .map(|result| result.0)
                },
            )
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .cancel
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancel))
                {
                    return;
                }
                this.cancel = None;
                if cancel.load(Ordering::Acquire) {
                    this.status = "已停止評讀，保留原進度".into();
                } else if this.revision != revision {
                    this.status = "資料已變更，評讀結果未套用".into();
                } else {
                    match outcome {
                        Ok(rows) => {
                            let valid = project
                                .original_baseline
                                .as_ref()
                                .ok_or("缺少原始時間軸".to_string())
                                .and_then(|base| {
                                    final_review::assess_independent(
                                        base,
                                        &project,
                                        project.video_fps,
                                        &rows,
                                    )
                                    .map(|_| ())
                                });
                            match valid {
                                Ok(()) => {
                                    if this.project.prior_independent_review.is_none() {
                                        this.project.prior_independent_review =
                                            this.project.independent_review.clone();
                                    }
                                    this.project.independent_review = Some(rows);
                                    this.revision += 1;
                                    this.open_final_review(cx);
                                    this.status = "獨立評讀完成，請核對問題並儲存進度".into();
                                }
                                Err(error) => this.status = format!("評讀未通過：{error}"),
                            }
                        }
                        Err(error) => this.status = format!("評讀失敗：{error}"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_screen_cards(&mut self, cx: &mut Context<Self>) {
        if !self
            .final_review
            .as_ref()
            .is_some_and(FinalReview::cards_allowed)
        {
            self.status = "請先開啟畫面字卡補譯".into();
            cx.notify();
            return;
        }
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
            self.status = "正在停止字卡掃描".into();
            cx.notify();
            return;
        }
        if self.starting {
            return;
        }
        let Some(video) = self.video_source.as_ref().map(|v| v.0.clone()) else {
            self.status = "請先載入影片".into();
            cx.notify();
            return;
        };
        let endpoint = self.project.settings.endpoint.clone();
        if !reqwest::Url::parse(&endpoint).ok().is_some_and(|u| {
            matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                && matches!(u.scheme(), "http" | "https")
        }) {
            self.status = "請先設定本機模型服務".into();
            cx.notify();
            return;
        }
        let model = self.project.settings.model.clone();
        let base = match final_review::render(&self.project) {
            Ok(cues) => srt::export(&cues, false),
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let revision = self.revision;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        if let Some(r) = &mut self.final_review {
            r.cards_running = true;
        }
        self.status = "畫面字卡掃描中；可按停止".into();
        cx.notify();
        let worker_cancel = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            let root = submission_directory()?
                .parent()
                .ok_or("無法找到資料位置")?
                .join("screen-cards");
            private_directory(&root, true)?;
            use sha2::{Digest, Sha256};
            use std::io::Read;
            let mut file = fs::File::open(&video).map_err(|e| e.to_string())?;
            let mut hash = Sha256::new();
            let mut buffer = [0u8; 65536];
            loop {
                if worker_cancel.load(Ordering::Acquire) {
                    return Err("已停止".to_string());
                }
                let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                hash.update(&buffer[..n]);
            }
            let video_hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            let cache = root.join("cache").join(video_hash);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos();
            let out = root.join(format!("{}-{stamp}", std::process::id()));
            private_directory(&out, false)?;
            let base_path = out.join("base.srt");
            fs::write(&base_path, base).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            let mut command = {
                use std::os::unix::process::CommandExt;
                let script = out.join("screen_cards.py");
                fs::write(&script, include_str!("../scripts/screen_cards.py"))
                    .map_err(|e| e.to_string())?;
                let mut command = Command::new("python3");
                command.process_group(0).arg(script);
                command
            };
            #[cfg(windows)]
            let mut command = {
                let executable = std::env::current_exe().map_err(|e| e.to_string())?;
                let script = executable
                    .parent()
                    .ok_or("找不到字卡工具目錄")?
                    .join("scripts/screen_cards.py");
                if !script.is_file() {
                    return Err("缺少 scripts/screen_cards.py，請重新安裝字幕小隊".into());
                }
                let mut command = crate::dependencies::command("python.exe");
                command.args(["-X", "utf8"]).arg(script);
                command
            };
            let mut child = command
                .arg(&video)
                .arg(&base_path)
                .arg(&out)
                .arg(endpoint)
                .arg(model)
                .arg(cache)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| format!("無法啟動字卡工具：{e}"))?;
            loop {
                if worker_cancel.load(Ordering::Acquire) {
                    #[cfg(unix)]
                    let _ = Command::new("/bin/kill")
                        .args(["-TERM", "--", &format!("-{}", child.id())])
                        .status();
                    #[cfg(windows)]
                    {
                        let _ = crate::dependencies::command("taskkill.exe")
                            .args(["/F", "/T", "/PID", &child.id().to_string()])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("已停止".to_string());
                }
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    if !status.success() {
                        return Err(format!("字卡掃描失敗（{status}）"));
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if !out.join("cards.json").is_file() || !out.join("fn.zh-TW.srt").is_file() {
                return Err("字卡結果不完整".to_string());
            }
            let report = serde_json::from_slice::<serde_json::Value>(
                &fs::read(out.join("cards.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if !report.get("candidates").is_some_and(|v| v.is_array()) {
                return Err("字卡報告格式不合法".into());
            }
            Ok::<_, String>((out.to_string_lossy().into_owned(), report))
        });
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .cancel
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancel))
                {
                    return;
                }
                this.cancel = None;
                if let Some(r) = &mut this.final_review {
                    r.cards_running = false;
                }
                if cancel.load(Ordering::Acquire) {
                    this.status = "已停止字卡掃描，保留原字幕".into();
                } else if this.revision != revision {
                    this.status = "資料已變更，字卡結果未接入；草稿仍保留".into();
                } else {
                    match outcome {
                        Ok((path, report)) => {
                            if let Some(r) = &mut this.final_review {
                                r.cards_output = Some(path.clone());
                                r.cards_report = Some(report);
                            }
                            this.status = format!("字卡草稿已另存：{path}；請逐項核對");
                        }
                        Err(error) => this.status = format!("字卡掃描未完成：{error}"),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn request_final_export(&mut self, cx: &mut Context<Self>) {
        let result = (|| {
            if self.cancel.is_some() || self.starting {
                return Err("工作仍在進行".to_string());
            }
            let review = self.final_review.as_ref().ok_or("終審已關閉")?;
            if self.project.independent_review.is_none() {
                return Err("尚未匯入完整獨立評讀，只能另存草稿".into());
            }
            if self.project.video_review_digest.is_none() || self.video_source.is_none() {
                return Err("尚未記錄看片抽查，只能另存草稿".into());
            }
            let base = self
                .project
                .original_baseline
                .as_ref()
                .ok_or("缺少原始時間軸")?;
            let current = Self::assess_final(&self.project, base, false)?;
            final_review::approve(&current, &review.report.digest, &review.decisions)
        })();
        match result {
            Ok(()) => self.action("final_export", cx),
            Err(error) => {
                self.status = format!("未匯出：{error}");
                cx.notify();
            }
        }
    }

    pub(super) fn commit_final_review(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(video_path) = self.video_source.as_ref().map(|v| v.0.clone()) else {
            self.status = "未載入影片".into();
            cx.notify();
            return;
        };
        let project = self.project.clone();
        let revision = self.revision;
        let output = path.to_string();
        self.starting = true;
        self.status = "正在核對影片與輸出版本".into();
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let identity = video_identity(&video_path)?;
            let digest = video_digest(&project, &video_path)?;
            if identity != video_identity(&video_path)? {
                return Err("影片已改變".to_string());
            }
            Ok::<_, String>((video_path, digest, identity))
        });
        cx.spawn(async move |this, cx| {
            let checked = work.await;
            let _ = this.update(cx, |this, cx| {
                this.starting = false;
                let result = (|| {
                    let (video_path, digest, identity) = checked?;
                    if this.revision != revision
                        || this.cancel.is_some()
                        || this.video_source.as_ref().is_none_or(|v| v.0 != video_path)
                        || video_identity(&video_path)? != identity
                    {
                        return Err("專案或影片已改變，請重新確認".to_string());
                    }
                    if this.project.video_review_digest.as_deref() != Some(&digest) {
                        return Err("看片紀錄已過期，只能另存草稿".to_string());
                    }
                    let review = this.final_review.as_ref().ok_or("終審已關閉")?;
                    let base = this
                        .project
                        .original_baseline
                        .as_ref()
                        .ok_or("缺少原始時間軸")?;
                    let current = Self::assess_final(&this.project, base, false)?;
                    final_review::approve(&current, &review.report.digest, &review.decisions)?;
                    publish_final(
                        &current,
                        &review.report.digest,
                        &review.decisions,
                        &output,
                        &submission_directory()?,
                        &digest,
                    )?;
                    Ok::<String, String>(current.srt)
                })();
                match result {
                    Ok(text) => {
                        this.output_path = Some(output);
                        this.flow.exported = Some(revision);
                        this.flow.exported_pending = None;
                        this.flow.record_export(Some(text));
                        this.flow.log("終審字幕寫入成功");
                        this.final_review = None;
                        this.status = "終審字幕已存檔；影音同步未驗".into();
                    }
                    Err(error) => this.status = format!("未匯出：{error}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn record_blind_verdict(&mut self, judgment: &str, reason: &str, cx: &mut Context<Self>) {
        if let Some(progress) = &mut self.project.blind_audit_progress {
            if let Some(row) = progress.rows.get(progress.verdicts.len()) {
                progress.verdicts.push(subtitle_crew::blind_audit::Verdict {
                    id: row.id,
                    judgment: judgment.into(),
                    reason: reason.into(),
                });
                self.revision += 1;
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_BLIND_VERDICT {judgment} {reason}");
                }
            }
        }
        if let Some(review) = &mut self.final_review {
            review.blind_choice = None;
        }
        cx.notify();
    }

    fn blind_review_page(&self, all_passed: bool, cx: &mut Context<Self>) -> Div {
        let progress = self.project.blind_audit_progress.as_ref().unwrap();
        #[cfg(test)]
        if std::env::var_os("SUBTRANS_BLIND_SMOKE").is_some() {
            eprintln!("SMOKE_BLIND_PAGE {}", progress.verdicts.len());
        }
        let mut page = div()
            .size_full()
            .bg(rgb(0xfff8ef))
            .text_color(rgb(0x3a2821))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                            .child(crate::gui_journey::crew_logo()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_lg().child("一起核對字幕"))
                            .child("先看原文、譯文和前後句，再記錄判定"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.final_relay(all_passed, cx)),
                    ),
            )
            .child(div().text_sm().child(format!(
                "盲審進度　{} / {}",
                progress.verdicts.len(),
                progress.rows.len()
            )));
        if let Some(row) = progress.rows.get(progress.verdicts.len()) {
            let current = div()
                .id("blind_current")
                .max_h(px(160.))
                .overflow_y_scroll()
                .rounded_md()
                .bg(rgb(0xffffff))
                .p_3()
                .child(
                    div()
                        .text_sm()
                        .child(format!("本句　第 {} 句　{}", row.id, row.time)),
                )
                .child(div().mt_2().child(format!("原文：{}", row.original)))
                .child(div().mt_2().child(format!("譯文：{}", row.translation)));
            page = page.child(current);
            let mut context = div()
                .id("blind_context")
                .max_h(px(150.))
                .overflow_y_scroll()
                .rounded_md()
                .bg(rgb(0xffeedc))
                .p_3()
                .child(div().text_sm().child("前後句（唯讀參考）"));
            for (id, source, translation) in &row.context {
                let position = |cue_id| self.project.cues.iter().position(|cue| cue.id == cue_id);
                let direction = if position(*id) < position(row.id) {
                    "前句"
                } else {
                    "後句"
                };
                context = context.child(
                    div()
                        .mt_2()
                        .child(format!("{direction}・第 {id} 句　{source} → {translation}")),
                );
            }
            page = page.child(context);
            let mut buttons = div().flex().flex_wrap().gap_2();
            for (id, label, verdict) in [
                ("blind_ok", "可用", "ok"),
                ("blind_error", "有錯", "error"),
                ("blind_uncertain", "待確認", "uncertain"),
            ] {
                buttons = buttons.child(
                    div()
                        .id(id)
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0xffe7cd))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if verdict == "ok" {
                                this.record_blind_verdict("ok", "人工核對可用", cx);
                            } else if let Some(review) = &mut this.final_review {
                                review.blind_choice = Some(verdict);
                                cx.notify();
                            }
                        })),
                );
            }
            page = page.child(buttons);
            if let Some(choice) = self
                .final_review
                .as_ref()
                .and_then(|review| review.blind_choice)
            {
                page = page.child(if choice == "error" {
                    "有錯：選擇主要原因"
                } else {
                    "待確認：選擇要核對的原因"
                });
                let mut reasons = div().flex().flex_wrap().gap_2();
                for (id, reason) in [
                    ("person", "人稱"),
                    ("meaning", "詞義"),
                    ("negation", "否定"),
                    ("tone", "語氣"),
                    ("quantity", "數量"),
                    ("context", "前後文"),
                    ("av", "需聲畫"),
                    ("other", "其他"),
                ] {
                    reasons = reasons.child(
                        div()
                            .id(id)
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child(reason)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.record_blind_verdict(choice, reason, cx)
                            })),
                    );
                }
                page = page.child(reasons);
            }
        } else {
            page = page.child("已完成所有判定，可揭露評讀與統計。").child(
                div()
                    .id("blind_reveal")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child("完成判定，查看評讀與終審")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(progress) = &mut this.project.blind_audit_progress {
                            if subtitle_crew::blind_audit::estimate(
                                &progress.key,
                                &progress.verdicts,
                            )
                            .is_ok()
                            {
                                progress.revealed = true;
                                this.revision += 1;
                                this.open_final_review(cx);
                                #[cfg(test)]
                                if std::env::var_os("SUBTRANS_BLIND_SMOKE").is_some() {
                                    this.status = (1..=40)
                                        .map(|n| {
                                            format!("第 {n} 筆測試訊息　請核對這一行的完整內容。")
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    if let Some(review) = &this.final_review {
                                        let decisions: Vec<_> = review
                                            .report
                                            .findings
                                            .iter()
                                            .map(|f| Decision {
                                                id: f.id,
                                                code: f.code.clone(),
                                                reason: "人工核對".into(),
                                            })
                                            .collect();
                                        eprintln!(
                                            "SMOKE_BLIND_ISSUES {:?}",
                                            review
                                                .report
                                                .findings
                                                .iter()
                                                .map(|f| (&f.code, &f.detail))
                                                .collect::<Vec<_>>()
                                        );
                                        eprintln!(
                                            "SMOKE_BLIND_APPROVAL blocked={} accepted={}",
                                            final_review::approve(
                                                &review.report,
                                                &review.report.digest,
                                                &[]
                                            )
                                            .is_err(),
                                            final_review::approve(
                                                &review.report,
                                                &review.report.digest,
                                                &decisions
                                            )
                                            .is_ok()
                                        );
                                    }
                                }
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        if !progress.verdicts.is_empty() {
            page = page.child(
                div()
                    .id("blind_undo")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .child("重看上一題")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(progress) = &mut this.project.blind_audit_progress {
                            progress.verdicts.pop();
                            this.revision += 1;
                        }
                        cx.notify();
                    })),
            );
        }
        page.child(
            self.final_navigation(cx)
                .child(
                    review_button("blind_save", "儲存進度")
                        .on_click(cx.listener(|this, _, _, cx| this.action("save", cx))),
                )
                .when(all_passed, |nav| {
                    nav.child(self.passed_export_button("正式匯出 SRT", cx))
                }),
        )
        .child(
            div()
                .id("blind_status")
                .min_h_0()
                .overflow_y_scroll()
                .child(review_caption(self.status.clone())),
        )
    }

    fn edit_final_cue(&mut self, index: usize, cx: &mut Context<Self>) {
        self.select_final_cue(index, cx);
        if let Some(review) = &mut self.final_review {
            review.playback = None;
            self.open_editor("edit", cx);
        }
    }

    pub(super) fn pass_edited_cue(&mut self, cx: &mut Context<Self>) {
        let index = self.selected;
        let changed = self.apply_edit_to_question(index);
        self.open_final_review(cx);
        if self.final_review.is_none() {
            return;
        }
        self.status = match self.confirm_rows(&changed) {
            Ok(()) if changed.len() > 1 => format!("{} 句已改好並確認", changed.len()),
            Ok(()) => format!("第 {} 句已改好並確認", self.project.cues[index].id),
            Err(error) => error,
        };
        cx.notify();
    }

    pub(super) fn select_final_cue(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(review) = &mut self.final_review else {
            return;
        };
        let Some(cue) = review.rendered.get(index) else {
            return;
        };
        let id = cue.id;
        if self.selected != index {
            if review.playback.take().is_some() && self.status.starts_with("正在播放") {
                self.status = "已停止播放".into();
            }
            review.playback_digest = None;
        }
        self.selected = index;
        review.selected = review
            .findings_by_id
            .get(&id)
            .map_or(0, |findings| findings[0]);
        review.browser.detail_scroll.scroll_to_top_of_item(0);
        if let Some(position) = review
            .visible_rows()
            .iter()
            .position(|row| row.index == index)
        {
            review
                .browser
                .list_scroll
                .scroll_to_item(position % review.page_size());
        }
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_FINAL_CUE {id}");
        }
        cx.notify();
    }

    fn navigate_final_cue(&mut self, index: usize, cx: &mut Context<Self>) {
        let was_playing = self
            .final_review
            .as_ref()
            .is_some_and(|review| review.playback.is_some());
        self.select_final_cue(index, cx);
        if was_playing {
            self.play_final_clip(cx);
        }
    }

    fn filter_final_cues(&mut self, filter: CueFilter, cx: &mut Context<Self>) {
        let Some(review) = &mut self.final_review else {
            return;
        };
        let entering_questions = filter.is_questions() && review.browser.filter != filter;
        review.browser.filter = filter;
        review.browser.list_scroll.scroll_to_top_of_item(0);
        let rows = review.visible_rows();
        let next = if entering_questions {
            rows.first().map(|row| row.index)
        } else {
            nearest_cue(&rows, self.selected)
        };
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            let name = match filter {
                CueFilter::All => "all",
                CueFilter::Pending => "pending",
                CueFilter::Passed => "passed",
                CueFilter::Disputed => "disputed",
                CueFilter::Spot => "spot",
            };
            eprintln!("SMOKE_FINAL_FILTER {name} {}", rows.len());
        }
        if let Some(index) = next {
            self.select_final_cue(index, cx);
        } else {
            if review.playback.take().is_some() && self.status.starts_with("正在播放") {
                self.status = "已停止播放".into();
            }
            review.playback_digest = None;
            cx.notify();
        }
    }

    fn toggle_final_panel(&mut self, panel: ReviewPanel, cx: &mut Context<Self>) {
        let Some(review) = &mut self.final_review else {
            return;
        };
        review.browser.panel = (review.browser.panel != Some(panel)).then_some(panel);
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            let name = match panel {
                ReviewPanel::Film => "film",
                ReviewPanel::Terms => "terms",
                ReviewPanel::Tools => "tools",
                ReviewPanel::Message => {
                    let scroll = &review.browser.panel_scroll;
                    if review.browser.panel.is_none()
                        && scroll.max_offset().y > px(0.)
                        && -scroll.offset().y >= scroll.max_offset().y - px(1.)
                    {
                        eprintln!("SMOKE_MESSAGE_END");
                    }
                    "message"
                }
            };
            eprintln!(
                "SMOKE_FINAL_PANEL {name} {}",
                review.browser.panel.is_some()
            );
        }
        review.browser.panel_scroll.scroll_to_top_of_item(0);
        cx.notify();
    }

    fn handle_final_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_editor.is_some() || !self.focus.is_focused(window) {
            return;
        }
        if self.history_shortcut(event, window, cx) {
            return;
        }
        let Some(review) = &mut self.final_review else {
            return;
        };
        if review.shortcut_focus.is_none() {
            review.shortcut_focus = Some([
                cx.on_blur(&self.focus, window, Self::clear_final_shortcuts),
                cx.observe_window_activation(window, Self::clear_final_shortcuts),
            ]);
        }
        let Some(shortcut) = begin_review_shortcut(&mut review.browser.shortcut_keys, event) else {
            return;
        };
        if self.flow.dialog.is_some() || self.cancel.is_some() || self.starting {
            return;
        }
        match shortcut {
            ReviewShortcut::Pass => {
                // X11 的連發放開與按下偶爾會分兩批送達。
                if review
                    .browser
                    .pass_released
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(50))
                {
                    return;
                }
                if review.browser.filter.is_questions() {
                    self.confirm_selected_question(cx);
                } else {
                    self.toggle_final_pass(self.selected, PassAction::Accept, cx);
                }
            }
            ReviewShortcut::Previous | ReviewShortcut::Next => {
                let forward = shortcut == ReviewShortcut::Next;
                if let Some(index) = adjacent_cue(&review.visible_rows(), self.selected, forward) {
                    self.navigate_final_cue(index, cx);
                }
            }
        }
        cx.stop_propagation();
    }

    fn release_final_shortcut(
        &mut self,
        event: &gpui::KeyUpEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        if let (Some(key), Some(review)) = (
            review_shortcut(&event.keystroke.key),
            &mut self.final_review,
        ) {
            review.browser.shortcut_keys[key as usize] = false;
            if key == ReviewShortcut::Pass {
                review.browser.pass_released = Some(std::time::Instant::now());
            }
        }
    }

    fn clear_final_shortcuts(&mut self, _: &mut Window, _: &mut Context<Self>) {
        if let Some(review) = &mut self.final_review {
            review.browser.shortcut_keys = [false; 3];
        }
    }

    fn blind_review_open(&self) -> bool {
        self.project
            .blind_audit_progress
            .as_ref()
            .is_some_and(|progress| {
                !progress.revealed && progress.digest == blind_input_digest(&self.project)
            })
    }

    fn toggle_final_pass(&mut self, index: usize, action: PassAction, cx: &mut Context<Self>) {
        if self.flow.dialog.is_some()
            || self.cancel.is_some()
            || self.starting
            || self.selected != index
        {
            return;
        }
        let Some(review) = &mut self.final_review else {
            return;
        };
        let Ok(position) = review.rows.binary_search_by_key(&index, |row| row.index) else {
            return;
        };
        let row = &review.rows[position];
        let cue = &review.rendered[index];
        if !review.browser.filter.includes(row)
            || (action != PassAction::Toggle
                && (row.passed || self.project.translation_passed(cue)))
            || (!row.passed && !row.has_translation)
        {
            return;
        }
        let id = cue.id;
        let previous = self.project.clone();
        match self
            .project
            .toggle_translation_pass(cue, &review.report.digest)
        {
            Ok(passed) => {
                self.history.record(
                    &previous,
                    &self.project,
                    if passed {
                        "確認譯文"
                    } else {
                        "取消確認"
                    },
                );
                self.revision += 1;
                review.rows[position].passed = passed;
                self.status = format!(
                    "第 {id} 句{}",
                    if passed {
                        "已確認"
                    } else {
                        "已取消確認"
                    }
                );
                #[cfg(test)]
                if smoke_endpoint().is_some() {
                    eprintln!("SMOKE_FINAL_PASS {id} {passed}");
                }
                if review.browser.panel == Some(ReviewPanel::Message) {
                    review.browser.panel = None;
                }
                if passed || review.browser.filter == CueFilter::Passed {
                    let rows = review.visible_rows();
                    let next = nearest_cue(&rows, index + usize::from(passed));
                    if let Some(next) = next.filter(|next| *next != index) {
                        self.select_final_cue(next, cx);
                        return;
                    }
                    if next.is_none() {
                        review.playback = None;
                        review.playback_digest = None;
                    }
                }
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    fn final_finding_card(
        &self,
        review: &FinalReview,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let finding = &review.report.findings[index];
        let (label, detail) = if finding.code == "review_unverified" {
            (
                "獨立評讀未驗",
                if finding.detail.trim().is_empty() {
                    "獨立評讀還沒核實這句。"
                } else {
                    finding.detail.as_str()
                },
            )
        } else {
            (finding_label(&finding.code), finding.detail.as_str())
        };
        let reason = review
            .decisions
            .iter()
            .find(|d| d.id == finding.id && d.code == finding.code);
        div()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(0xfaf6f0))
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(label),
                    )
                    .when(can_reason(finding), |row| {
                        row.child(
                            review_button(
                                "final_reason",
                                if reason.is_some() {
                                    "修改例外理由"
                                } else {
                                    "填例外理由"
                                },
                            )
                            .id(("final_reason", index))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(review) = &mut this.final_review {
                                        review.selected = index;
                                        this.open_editor("final_reason", cx);
                                    }
                                },
                            )),
                        )
                    }),
            )
            .child(div().text_sm().child(detail.to_owned()))
            .when_some(reason, |card, decision| {
                card.child(review_caption(format!("例外理由　{}", decision.reason)))
            })
    }

    fn final_cue_detail(
        &self,
        review: &FinalReview,
        row: &ReviewRow,
        cx: &mut Context<Self>,
    ) -> Div {
        let cue = &review.rendered[row.index];
        let suggestions: Vec<_> = self
            .suggestions
            .iter()
            .filter(|s| s.cue_id == cue.id)
            .collect();
        let grouped = self.project.settings.advanced.review_v5;
        #[cfg(test)]
        if !suggestions.is_empty() && smoke_endpoint().is_some() {
            eprintln!("SMOKE_FINAL_SUGGESTION");
        }
        let mut detail = div()
            .flex()
            .flex_col()
            .gap_3()
            .when(!row.disputes.is_empty(), |detail| {
                detail.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(ACTIVE))
                        .text_color(rgb(ACCENT))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child("為什麼請你看"),
                        )
                        .children(row.disputes.iter().map(|reason| {
                            div()
                                .text_sm()
                                .child(reason.detail(&review.report.findings))
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(review_caption("繁中譯文"))
                    .child(
                        div()
                            .text_xl()
                            .line_height(px(31.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(export_translation(cue)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(review_caption("原文"))
                    .child(div().text_color(rgb(MUTED)).child(cue.original.clone())),
            );
        if let Some(asked) = review.browser.spot_asked.get(&cue.id) {
            detail = detail.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(ACTIVE))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(format!("優先抽查　{}", asked.label)),
                    )
                    .children(
                        asked
                            .detail
                            .lines()
                            .map(|line| review_caption(line.to_owned())),
                    ),
            );
        }
        for (label, index) in [
            ("前一句", self.selected.checked_sub(1)),
            ("後一句", Some(self.selected + 1)),
        ] {
            if let Some(other) = index.and_then(|at| review.rendered.get(at)) {
                detail = detail.child(review_caption(format!(
                    "{label} #{}　{}",
                    other.id,
                    export_translation(other)
                )));
            }
        }
        if !suggestions.is_empty() {
            let mut candidates = div()
                .p_3()
                .rounded_md()
                .bg(rgb(ACTIVE))
                .flex()
                .flex_col()
                .gap_2()
                .child(div().font_weight(gpui::FontWeight::BOLD).child("AI 建議"));
            for suggestion in suggestions {
                candidates = candidates.child(div().text_sm().child(format!(
                    "{}（{}）",
                    suggestion.replacement, suggestion.reason
                )));
            }
            if grouped {
                if let Some(unit) = self
                    .project
                    .review_session
                    .units
                    .iter()
                    .find(|unit| unit.suggestions.iter().any(|item| item.cue_id == cue.id))
                    .filter(|unit| unit.suggestions.len() > 1)
                {
                    candidates = candidates.child(review_caption("選擇後會一次決定以下整組候選"));
                    for item in unit.suggestions.iter().filter(|item| item.cue_id != cue.id) {
                        candidates = candidates.child(div().text_sm().child(format!(
                            "#{}　{}（{}）",
                            item.cue_id, item.replacement, item.reason
                        )));
                    }
                }
            }
            detail = detail.child(
                candidates.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            review_button(
                                "final_accept",
                                if grouped {
                                    "採用整組候選"
                                } else {
                                    "採用候選"
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                {
                                    this.answer_question(this.selected, questions::Answer::Ai, cx)
                                }
                            })),
                        )
                        .child(
                            review_button(
                                "final_reject",
                                if grouped {
                                    "保留整組原譯"
                                } else {
                                    "保留原譯"
                                },
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                {
                                    this.answer_question(this.selected, questions::Answer::Keep, cx)
                                }
                            })),
                        ),
                ),
            );
        }
        if let Some(findings) = review.findings_by_id.get(&cue.id) {
            detail = detail
                .child(review_caption(format!("這句有 {} 項問題", findings.len())))
                .children(
                    findings
                        .iter()
                        .map(|&index| self.final_finding_card(review, index, cx)),
                );
        }
        let v11 = &self.project.v11;
        if v11.pending.contains(&cue.id) || v11.deferred_pending.contains(&cue.id) {
            detail = detail.child(review_caption("審校仍有疑點，請核對這句譯文。"));
        }
        for conflict in v11.conflicts.iter().filter(|item| item.id == cue.id) {
            detail = detail.child(review_caption(format!("審校發現分歧：{}", conflict.claim)));
        }
        detail
    }

    fn final_review_list(
        &self,
        review: &FinalReview,
        rows: &[&ReviewRow],
        position: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = position.unwrap_or(0) / CUES_PER_PAGE;
        let page_count = rows.len().div_ceil(CUES_PER_PAGE).max(1);
        let start = page * CUES_PER_PAGE;
        let prev = start.checked_sub(CUES_PER_PAGE).map(|at| rows[at].index);
        let next = rows.get(start + CUES_PER_PAGE).map(|row| row.index);
        let mut list = div()
            .id("final_cues")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&review.browser.list_scroll)
            .flex()
            .flex_col();
        if rows.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .child(review_caption(match review.browser.filter {
                        CueFilter::All => "沒有字幕",
                        CueFilter::Pending => "每句都確認過了",
                        CueFilter::Passed => "還沒有確認過的字幕",
                        CueFilter::Disputed | CueFilter::Spot => "沒有需要確認的句子",
                    })),
            );
        }
        for row in rows.iter().skip(start).take(CUES_PER_PAGE) {
            let index = row.index;
            let cue = &review.rendered[index];
            let selected = index == self.selected;
            list = list.child(
                div()
                    .id(("final_cue", index))
                    .flex()
                    .items_start()
                    .gap_2()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .relative()
                    .when(selected, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(rgb(ACCENT)),
                        )
                    })
                    .bg(rgb(if selected { ACTIVE } else { PAPER }))
                    .cursor_pointer()
                    .hover(|row| row.bg(rgb(ACTIVE)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_final_cue(index, cx)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .pt_1()
                            .flex_shrink_0()
                            .child(format!("#{}", cue.id)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .line_height(px(21.))
                                    .line_clamp(3)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(export_translation(cue)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_x_2()
                                    .gap_y_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child(review_stamp(cue)),
                                    )
                                    .child(review_badge(row, row.passed)),
                            ),
                    ),
            );
        }
        review_card()
            .w(gpui::relative(0.36))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(div().font_weight(gpui::FontWeight::BOLD).child("字幕清單"))
                    .child(review_caption(format!("{} 句", rows.len()))),
            )
            .child(list)
            .when(page_count > 1, |card| {
                card.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .child(
                            review_button("final_prev", "上一頁")
                                .when_some(prev, |button, at| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_final_cue(at, cx)
                                    }))
                                })
                                .when(prev.is_none(), |button| {
                                    button.opacity(0.45).cursor_default()
                                }),
                        )
                        .child(review_caption(format!("{} / {} 頁", page + 1, page_count)))
                        .child(
                            review_button("final_next", "下一頁")
                                .when_some(next, |button, at| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_final_cue(at, cx)
                                    }))
                                })
                                .when(next.is_none(), |button| {
                                    button.opacity(0.45).cursor_default()
                                }),
                        ),
                )
            })
    }

    fn final_detail_card(
        &self,
        review: &FinalReview,
        rows: &[&ReviewRow],
        position: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        let prev = adjacent_cue(rows, self.selected, false);
        let next = adjacent_cue(rows, self.selected, true);
        let row = position.map(|at| rows[at]);
        let cue = row.map(|row| &review.rendered[row.index]);
        let editable = self.can_edit_translation(self.selected);
        let body = div()
            .id("final_detail")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&review.browser.detail_scroll)
            .p_4()
            .child(row.map_or_else(
                || {
                    review_caption(if review.browser.filter == CueFilter::Pending {
                        "每句都確認過了，可切到「全部字幕」查看。"
                    } else {
                        "這個篩選沒有字幕可查看"
                    })
                },
                |row| self.final_cue_detail(review, row, cx),
            ));
        review_card()
            .flex_1()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(div().font_weight(gpui::FontWeight::BOLD).child("字幕詳情"))
                    .when_some(cue.zip(row), |header, (cue, row)| {
                        header.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(ACCENT))
                                        .child(format!("#{}", cue.id)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(MUTED))
                                        .child(review_stamp(cue)),
                                )
                                .child(review_badge(row, row.passed)),
                        )
                    }),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(div().flex().flex_wrap().gap_2().when_some(
                        cue.zip(row),
                        |buttons, (_, row)| {
                            let can_pass = (row.has_translation || row.passed)
                                && self.cancel.is_none()
                                && !self.starting;
                            let index = row.index;
                            buttons
                                .child(
                                    review_button(
                                        "final_pass",
                                        if row.passed {
                                            "取消確認"
                                        } else {
                                            "確認這句"
                                        },
                                    )
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .bg(rgb(if row.passed { GREEN_TINT } else { GREEN }))
                                    .text_color(rgb(if row.passed { GREEN } else { 0xffffff }))
                                    .when(can_pass, |button| {
                                        button.on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_final_pass(index, PassAction::Toggle, cx)
                                        }))
                                    })
                                    .when(!can_pass, |button| {
                                        button.opacity(0.45).cursor_default()
                                    }),
                                )
                                .child(
                                    review_button(
                                        "final_edit",
                                        if !editable {
                                            "譯文已鎖定"
                                        } else {
                                            "修改譯文"
                                        },
                                    )
                                    .when(editable, |button| {
                                        button.on_click(cx.listener(|this, _, _, cx| {
                                            this.edit_final_cue(this.selected, cx)
                                        }))
                                    })
                                    .when(!editable, |button| {
                                        button.opacity(0.45).cursor_default()
                                    }),
                                )
                                .when(self.video_source.is_some(), |buttons| {
                                    buttons.child(
                                        review_button("final_play", "播放原音（前後 3 秒）")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.play_final_clip(cx)
                                            })),
                                    )
                                })
                                .when(review.playback_digest.is_some(), |buttons| {
                                    buttons.child(
                                        review_button("final_watched", "記錄已抽看").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.record_final_clip(cx)
                                            }),
                                        ),
                                    )
                                })
                        },
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                review_button("final_video_prev", "‹ 上一句")
                                    .when_some(prev, |button, at| {
                                        button.on_click(cx.listener(move |this, _, _, cx| {
                                            this.navigate_final_cue(at, cx)
                                        }))
                                    })
                                    .when(prev.is_none(), |button| {
                                        button.opacity(0.45).cursor_default()
                                    }),
                            )
                            .child(
                                review_button("final_video_next", "下一句 ›")
                                    .when_some(next, |button, at| {
                                        button.on_click(cx.listener(move |this, _, _, cx| {
                                            this.navigate_final_cue(at, cx)
                                        }))
                                    })
                                    .when(next.is_none(), |button| {
                                        button.opacity(0.45).cursor_default()
                                    }),
                            ),
                    ),
            )
    }

    fn play_final_clip(&mut self, cx: &mut Context<Self>) {
        let Some(cue) = self.project.cues.get(self.selected) else {
            return;
        };
        #[cfg(test)]
        if smoke_endpoint().is_some() {
            eprintln!("SMOKE_FINAL_PLAY {}", cue.id);
        }
        let (start, duration) = crate::review_playback::cue_window(cue.start_ms, cue.end_ms);
        self.play_final_media(start, duration, true, cx);
    }

    fn play_final_media(
        &mut self,
        start: u64,
        duration: u64,
        dialogue: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((path, _, _)) = self.video_source.clone() else {
            self.status = "請載入影片後再播放".into();
            cx.notify();
            return;
        };
        let Some(review) = &mut self.final_review else {
            return;
        };
        let playback = crate::review_playback::Playback::default();
        let job = playback.job();
        review.playback = Some(playback);
        review.playback_digest = None;
        let cached = review.playback_cache.clone();
        let project = self.project.clone();
        let revision = self.revision;
        let index = self.selected;
        let player = job.clone();
        let playing_path = path.clone();
        self.status = if dialogue {
            "正在播放原音"
        } else {
            "正在播放字卡附近片段"
        }
        .into();
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let identity = video_identity(&playing_path)?;
            let command = video::review_playback_command(
                Path::new(&playing_path),
                project.asr_audio_stream,
                project.asr_track.as_deref(),
                start,
                duration,
                None,
            )?;
            if identity != video_identity(&playing_path)? {
                return Err("影片已改變".to_string());
            }
            let success = player.play(command)?;
            let after = video_identity(&playing_path)?;
            verify_playback(success, &format!("{identity:?}"), &format!("{after:?}"))?;
            if !dialogue {
                return Ok(None);
            }
            let digest = match cached {
                Some((digest, cached_identity)) if cached_identity == identity => digest,
                _ => video_digest(&project, &playing_path)?,
            };
            Ok::<_, String>(Some((digest, identity)))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(review) = &mut this.final_review else {
                    return;
                };
                if !review
                    .playback
                    .as_ref()
                    .is_some_and(|playback| playback.matches(&job))
                {
                    return;
                }
                review.playback = None;
                if this.selected != index
                    || this.revision != revision
                    || this.video_source.as_ref().is_none_or(|v| v.0 != path)
                {
                    this.status = "資料已改變，請重新播放".into();
                } else {
                    this.status = match result {
                        Ok(Some((digest, identity)))
                            if video_identity(&path).ok() == Some(identity) =>
                        {
                            review.playback_cache = Some((digest.clone(), identity));
                            review.playback_digest = Some(digest);
                            "播放完成，抽查後可記錄看片結果".into()
                        }
                        Ok(Some(_)) => "影片已改變，請重新播放".into(),
                        Ok(None) => "已播放字卡附近片段".into(),
                        Err(error) => format!("無法播放：{error}"),
                    };
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn record_final_clip(&mut self, cx: &mut Context<Self>) {
        if let Some(digest) = self
            .final_review
            .as_ref()
            .and_then(|r| r.playback_digest.clone())
        {
            self.project.video_review_digest = Some(digest);
            self.revision += 1;
            self.open_final_review(cx);
            self.status = "已記錄此版本的看片抽查；請儲存進度".into();
        } else {
            self.status = "請先完整播放片段，再記錄看片抽查".into();
        }
        cx.notify();
    }

    fn final_blind_summary(&self) -> Option<String> {
        self.project
            .blind_audit_progress
            .as_ref()
            .filter(|p| p.revealed && p.digest == blind_input_digest(&self.project))
            .map(|p| {
                let rate = subtitle_crew::blind_audit::estimate(&p.key, &p.verdicts)
                    .ok()
                    .flatten()
                    .map(|n| format!("加權錯誤率 {:.1}%", n * 100.0))
                    .unwrap_or_else(|| "待確認，暫不估計錯誤率".into());
                let strata = p
                    .key
                    .strata
                    .iter()
                    .map(|(name, s)| {
                        format!(
                            "層 {name}：母體 {}、抽 {}、有錯 {}、待確認 {}",
                            s.population,
                            s.sampled.len(),
                            s.sampled
                                .iter()
                                .filter(|id| p
                                    .verdicts
                                    .iter()
                                    .any(|v| v.id == **id && v.judgment == "error"))
                                .count(),
                            s.sampled
                                .iter()
                                .filter(|id| p
                                    .verdicts
                                    .iter()
                                    .any(|v| v.id == **id && v.judgment == "uncertain"))
                                .count()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("；");
                format!("{rate}；{strata}")
            })
    }

    fn final_review_tools(&self, review: &FinalReview, cx: &mut Context<Self>) -> Div {
        let buttons = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(self.history_controls(cx))
            .child(
                div()
                    .id("final_auto_critic")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child(if self.cancel.is_some() {
                        "停止評讀"
                    } else {
                        "開始逐條評讀"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.start_independent_review(cx))),
            )
            .child(
                div()
                    .id("final_cards_toggle")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child(if review.cards_enabled {
                        "字卡補譯：開"
                    } else {
                        "字卡補譯：關"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.final_review {
                            r.toggle_cards();
                        }
                        if this
                            .final_review
                            .as_ref()
                            .is_some_and(|r| !r.cards_enabled && r.cards_running)
                        {
                            if let Some(cancel) = &this.cancel {
                                cancel.store(true, Ordering::Release);
                            }
                        }
                        cx.notify();
                    })),
            )
            .when(review.cards_enabled, |group| {
                group.child(
                    div()
                        .id("final_cards_start")
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0xffe7cd))
                        .child(if self.cancel.is_some() {
                            "停止字卡掃描"
                        } else {
                            "掃描畫面字卡"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.start_screen_cards(cx))),
                )
            })
            .when(review.cards_output.is_some(), |group| {
                group.child(
                    div()
                        .id("final_cards_open")
                        .cursor_pointer()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0xffe7cd))
                        .child("查看字卡草稿")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(path) = this
                                .final_review
                                .as_ref()
                                .and_then(|r| r.cards_output.as_ref())
                            {
                                let path = Path::new(path);
                                if path.is_dir() {
                                    cx.open_with_system(path);
                                } else {
                                    this.status = "找不到字卡草稿資料夾".into();
                                }
                            }
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("final_import_critic")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child("匯入獨立評讀")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.action("independent_import", cx);
                    })),
            )
            .child(
                div()
                    .id("final_glossary")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child("核對詞表")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.final_review = None;
                        this.action("glossary", cx);
                    })),
            )
            .child(
                div()
                    .id("final_refresh")
                    .cursor_pointer()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(0xffe7cd))
                    .child("重新檢查")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_final_review(cx);
                    })),
            );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(buttons)
            .when(review.cards_report.is_some(), |page| {
                let mut list = div()
                    .id("final_cards_list")
                    .max_h(px(110.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col();
                if let Some(rows) = review
                    .cards_report
                    .as_ref()
                    .and_then(|v| v.get("candidates"))
                    .and_then(|v| v.as_array())
                {
                    for (index, row) in rows.iter().enumerate() {
                        let start = row
                            .get("start")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0)
                            .max(0.0);
                        let source = row.get("source").and_then(|v| v.as_str()).unwrap_or("");
                        let translation = row
                            .get("translation")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let status = row.get("status").and_then(|v| v.as_str()).unwrap_or("未知");
                        list = list.child(
                            div()
                                .id(("final_card", index))
                                .cursor_pointer()
                                .child(format!(
                                    "{start:.1} 秒　{source} → {translation}（{status}）"
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.play_final_media((start * 1000.0) as u64, 5000, false, cx);
                                })),
                        );
                    }
                }
                page.child(list)
            })
    }

    fn final_review_panel(
        &self,
        review: &FinalReview,
        selected: ReviewPanel,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let content = match selected {
            ReviewPanel::Film => {
                let mut film = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().font_weight(gpui::FontWeight::BOLD).child("全片問題"));
                if review.film_findings.is_empty() {
                    film = film.child(review_caption("沒有全片層級的問題"));
                }
                film.children(
                    review
                        .film_findings
                        .iter()
                        .map(|index| self.final_finding_card(review, *index, cx)),
                )
                .when_some(self.final_blind_summary(), |film, summary| {
                    film.child(review_caption(summary))
                })
            }
            ReviewPanel::Terms => {
                let pending = &self.project.glossary.pending;
                let confirmed = &self.project.settings.advanced.terms;
                let mut terms = div().flex().flex_col().gap_1().child(
                    div().font_weight(gpui::FontWeight::BOLD).child(format!(
                        "詞表 · 待定 {} 個 · 已採用 {} 個",
                        pending.len(),
                        confirmed.len()
                    )),
                );
                for (label, entries) in [("待定", pending), ("已採用", confirmed)] {
                    if !entries.is_empty() {
                        terms = terms.child(review_caption(label));
                    }
                    for entry in entries {
                        let mut row = format!("{} → {}", entry.source, entry.preferred);
                        if !entry.aliases.is_empty() {
                            row.push_str(&format!("　別名 {}", entry.aliases.join("、")));
                        }
                        if !entry.forbidden.is_empty() {
                            row.push_str(&format!("　不用 {}", entry.forbidden.join("、")));
                        }
                        terms = terms.child(div().text_sm().child(row));
                    }
                }
                terms
            }
            ReviewPanel::Tools => self.final_review_tools(review, cx),
            ReviewPanel::Message => div()
                .text_sm()
                .line_height(px(22.))
                .child(self.status.clone()),
        };
        div()
            .id("final_panel")
            .flex_shrink_0()
            .border_1()
            .border_color(rgb(BORDER))
            .rounded_md()
            .bg(rgb(PAPER))
            .p_2()
            .child(
                div()
                    .id(match selected {
                        ReviewPanel::Film => "final_film_findings",
                        ReviewPanel::Terms => "final_terms",
                        ReviewPanel::Tools => "final_review_tools",
                        ReviewPanel::Message => "final_message",
                    })
                    .max_h(px(110.))
                    .overflow_y_scroll()
                    .track_scroll(&review.browser.panel_scroll)
                    .child(content),
            )
    }

    pub(super) fn final_review_page(&self, cx: &mut Context<Self>) -> Div {
        let review = self.final_review.as_ref().unwrap();
        let total = review.rows.len();
        let passed = review.rows.iter().filter(|row| row.passed).count();
        let ready = total > 0 && review.disputed_count() == 0;
        if self.blind_review_open() {
            return self.blind_review_page(ready, cx);
        }
        let rows = review.visible_rows();
        let position = rows
            .binary_search_by_key(&self.selected, |row| row.index)
            .ok();
        let asked: usize = review.questions.iter().map(Vec::len).sum();
        let browsing = !review.browser.filter.is_questions();
        let spotted = review.spot_main;
        let independent = if review.independent_stale {
            "獨立評讀已過期"
        } else if let Some(rows) = &self.project.independent_review {
            if rows.iter().any(|row| row.grade == "未驗") {
                "獨立評讀仍有未驗"
            } else {
                "獨立評讀已完成"
            }
        } else {
            "尚無獨立評讀"
        };
        let can_submit = !review.independent_stale
            && self.cancel.is_none()
            && !self.starting
            && self.project.independent_review.is_some()
            && self.video_source.is_some()
            && self.project.video_review_digest.is_some()
            && final_review::approve(&review.report, &review.report.digest, &review.decisions)
                .is_ok();
        let source_path = self
            .video_source
            .as_ref()
            .map(|v| v.0.as_str())
            .or(self.original_path.as_deref());
        let title = source_path
            .and_then(|path| Path::new(path).file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "字幕專案".into());
        let panel = review.browser.panel;
        let panel_buttons = [
            (
                "final_film",
                format!("全片問題 {}", review.film_findings.len()),
                ReviewPanel::Film,
            ),
            (
                "final_terms_toggle",
                format!(
                    "查看詞表{}",
                    if panel == Some(ReviewPanel::Terms) {
                        " ▴"
                    } else {
                        " ▾"
                    }
                ),
                ReviewPanel::Terms,
            ),
            (
                "final_tools",
                format!(
                    "其他終審操作{}",
                    if panel == Some(ReviewPanel::Tools) {
                        " ▴"
                    } else {
                        " ▾"
                    }
                ),
                ReviewPanel::Tools,
            ),
        ];
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::handle_final_shortcut))
            .on_key_up(cx.listener(Self::release_final_shortcut))
            .bg(rgb(0xf5f1eb))
            .text_color(rgb(INK))
            .font_family(UI_FONT)
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap_1()
                            .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                            .child(gui_journey::crew_logo())
                            .child(div().font_weight(gpui::FontWeight::BOLD).child("字幕小隊")),
                    )
                    .child(div().flex().gap_2().children(panel_buttons.into_iter().map(
                        |(id, label, target)| {
                            review_button(id, label)
                                .when(panel == Some(target), |button| {
                                    button.bg(rgb(ACTIVE)).text_color(rgb(ACCENT))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_final_panel(target, cx)
                                }))
                        },
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .max_w(px(180.))
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child("集中終審"),
                            )
                            .child(review_caption(title).whitespace_nowrap().text_ellipsis()),
                    )
                    .child(div().flex_1().min_w_0().child(self.final_relay(ready, cx))),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div().flex().gap_1().children(
                            [
                                (
                                    "final_disputed",
                                    format!("想請你看 {asked}"),
                                    CueFilter::Disputed,
                                    true,
                                ),
                                (
                                    "final_spots",
                                    format!("優先抽查 {spotted}"),
                                    CueFilter::Spot,
                                    true,
                                ),
                                (
                                    "final_all",
                                    format!("全部字幕 {total}"),
                                    CueFilter::All,
                                    true,
                                ),
                                (
                                    "final_pending",
                                    format!("沒確認過 {}", total - passed),
                                    CueFilter::Pending,
                                    browsing,
                                ),
                                (
                                    "final_passed",
                                    format!("已確認 {passed}"),
                                    CueFilter::Passed,
                                    browsing,
                                ),
                            ]
                            .into_iter()
                            .filter(|tab| tab.3)
                            .map(|(id, label, filter, _)| {
                                review_button(id, label)
                                    .border_color(rgb(0xf5f1eb))
                                    .bg(rgb(0xf5f1eb))
                                    .when(review.browser.filter == filter, |button| {
                                        button
                                            .bg(rgb(ACTIVE))
                                            .text_color(rgb(ACCENT))
                                            .font_weight(gpui::FontWeight::BOLD)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter_final_cues(filter, cx)
                                    }))
                            }),
                        ),
                    )
                    .when(total > asked + spotted + review.spot_tones, |line| {
                        line.child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(GREEN_TINT))
                                .text_sm()
                                .text_color(rgb(GREEN))
                                .child(format!(
                                    "✓ {} 句沒有標出疑點，不用你按",
                                    total - asked - spotted - review.spot_tones
                                )),
                        )
                    }),
            )
            .when_some(panel, |page, panel| {
                page.child(self.final_review_panel(review, panel, cx))
            })
            .when(!browsing, |page| page.child(self.question_page(review, cx)))
            .when(browsing, |page| {
                page.child(
                    div()
                        .flex()
                        .gap_3()
                        .flex_1()
                        .min_h_0()
                        .child(self.final_review_list(review, &rows, position, cx))
                        .child(self.final_detail_card(review, &rows, position, cx)),
                )
            })
            .when(browsing, |page| {
                page.child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_2()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!(
                            "問題 {} 項 · {independent} · 影音同步未驗",
                            review.film_findings.len()
                                + review.findings_by_id.values().map(Vec::len).sum::<usize>()
                        ))
                        .child("P 確認這句 · ←／→ 上下句")
                        .child(if self.project.video_review_digest.is_some() {
                            "已記錄看片抽查"
                        } else {
                            "未記錄看片抽查"
                        }),
                )
            })
            .child(
                div()
                    .id("final_status")
                    .flex_shrink_0()
                    .flex()
                    .gap_2()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.status.lines().next().unwrap_or_default().to_owned()),
                    )
                    .when(
                        panel == Some(ReviewPanel::Message)
                            || self.status.contains('\n')
                            || self.status.chars().count() > 42,
                        |bar| {
                            bar.child(
                                div()
                                    .id("toggle_final_message")
                                    .cursor_pointer()
                                    .text_color(rgb(ACCENT))
                                    .child(if panel == Some(ReviewPanel::Message) {
                                        "可捲動閱讀 · 收合訊息 ▴"
                                    } else {
                                        "查看完整訊息 ▾"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_final_panel(ReviewPanel::Message, cx)
                                    })),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        self.final_navigation(cx)
                            .child(
                                review_button("final_save_progress", "儲存進度").on_click(
                                    cx.listener(|this, _, _, cx| this.action("save", cx)),
                                ),
                            )
                            .when(review.missing_count() > 0, |nav| {
                                nav.child(review_button("final_draft", "另存草稿").on_click(
                                    cx.listener(|this, _, _, cx| this.action("export_draft", cx)),
                                ))
                            }),
                    )
                    .when(can_submit, |footer| {
                        footer.child(
                            review_button("final_submit", "含稽核紀錄匯出")
                                .bg(rgb(ACCENT))
                                .text_color(rgb(0xffffff))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.request_final_export(cx)),
                                ),
                        )
                    })
                    .child(self.final_export_bar(review, cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_review_opens_with_mixed_markup_and_flags_empty_export_cue() {
        let base: Vec<_> = (1..=983)
            .map(|id| Cue {
                id,
                original: "<i>Testing the subtitle.</i>".into(),
                start_ms: id as u64 * 2000,
                end_ms: id as u64 * 2000 + 1500,
                ..Default::default()
            })
            .collect();
        let mut project = Project {
            cues: base.clone(),
            original_baseline: Some(base.clone()),
            ..Default::default()
        };
        for cue in &mut project.cues {
            cue.translation = "{\\an8}合成字幕".into();
        }
        let report = final_review::assess_preview(&base, &project, None).unwrap();
        assert_eq!(export_translation(&project.cues[0]), "合成字幕");
        let exported = srt::parse(&report.srt).unwrap();
        assert_eq!(exported.len(), base.len());
        assert_eq!(exported[0].original, "合成字幕");
        assert_eq!(
            exported.last().unwrap().start_ms,
            base.last().unwrap().start_ms
        );

        let id = base.len() / 2;
        project.cues[id - 1].translation = "&lt;i&gt;&lt;/i&gt;".into();
        assert!(project
            .cues
            .iter()
            .all(|cue| !cue.translation.trim().is_empty()));
        let report = final_review::assess_preview(&base, &project, None).unwrap();
        assert!(final_review::assess(&base, &project, None).is_err());
        assert!(final_review::approve(&report, &report.digest, &[]).is_err());
        let (by_cue, _) = index_findings(&report.findings, &project.cues, false);
        let disputes = index_disputes(&project, &[], &report.findings, &by_cue, false);
        let rows = review_rows(&project.cues, |_| false, disputes);
        assert!(CueFilter::Disputed.includes(&rows[id - 1]));
        assert!(!rows[id - 1].has_translation);
        assert!(formal_cues(&project).unwrap_err().contains(&id.to_string()));
        let rendered = final_review::render(&project).unwrap();
        assert!(project
            .toggle_translation_pass(&rendered[id - 1], &report.digest)
            .is_err());
        assert!(project
            .pass_translations(&rendered, &report.digest, &[1, id])
            .is_err());
        assert!(project.final_review_progress.is_none());

        project.cues[id - 1].translation = "修正後的合成字幕".into();
        assert!(final_review::assess_preview(&base, &project, None).is_ok());
        project.cues[id - 1].start_ms += 1;
        assert!(final_review::assess_preview(&base, &project, None).is_err());
    }

    #[test]
    fn formal_export_needs_text_and_original_timing_but_no_confirmation() {
        let mut project = Project::default();
        assert!(formal_srt(&project).is_err());
        project.cues = (1..=2)
            .map(|id| Cue {
                id,
                original: "Hello".into(),
                translation: "哈囉".into(),
                start_ms: 1000 * id as u64,
                end_ms: 1000 * id as u64 + 900,
                ..Default::default()
            })
            .collect();
        assert!(formal_srt(&project).is_err());
        project.original_baseline = Some(project.cues.clone());
        let rendered = final_review::render(&project).unwrap();
        assert_eq!(formal_srt(&project).unwrap(), srt::export(&rendered, true));
        // 匯出不能順手代替使用者確認。
        assert!(project.final_review_progress.is_none());
        project.cues[1].translation.clear();
        assert!(formal_srt(&project).unwrap_err().contains("第 2 句"));
        project.cues[1].translation = "哈囉".into();
        project.original_baseline.as_mut().unwrap()[0].start_ms -= 1;
        assert!(formal_srt(&project).is_err());
    }

    #[test]
    fn quick_export_counts_each_unconfirmed_cue_before_review_opens() {
        let base = srt::parse("1\n00:00:01,000 --> 00:00:03,000\nHello\n").unwrap();
        let mut project = Project {
            cues: base.clone(),
            original_baseline: Some(base),
            ..Default::default()
        };
        let cue = &mut project.cues[0];
        cue.translation = "你好".into();
        project.v11.pending.push(cue.id);
        project.v11.deferred_pending.push(cue.id);
        let (text, count) = Studio::prepare_formal_export(&project, &[], None).unwrap();
        assert_eq!(text, formal_srt(&project).unwrap());
        assert_eq!(count, 1);
        assert!(project.final_review_progress.is_none());

        let assessment = Studio::assess_rows(&project, &[]).unwrap();
        project
            .toggle_translation_pass(&assessment.rendered[0], &assessment.report.digest)
            .unwrap();
        assert_eq!(
            Studio::prepare_formal_export(&project, &[], None)
                .unwrap()
                .1,
            0
        );
    }

    #[test]
    fn quick_export_preserves_existing_files_and_uses_next_filename() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("合成字幕.srt");
        fs::write(&source, "原始字幕").unwrap();
        let first = write_adjacent_srt(&source, "第一版譯文").unwrap();
        let second = write_adjacent_srt(&source, "第二版譯文").unwrap();
        assert_eq!(Path::new(&first), folder.path().join("合成字幕.zh-TW.srt"));
        assert_eq!(
            Path::new(&second),
            folder.path().join("合成字幕.2.zh-TW.srt")
        );
        assert_eq!(fs::read_to_string(first).unwrap(), "第一版譯文");
        assert_eq!(fs::read_to_string(second).unwrap(), "第二版譯文");
        assert_eq!(fs::read_to_string(&source).unwrap(), "原始字幕");
        assert!(write_adjacent_srt(&folder.path().join("缺少資料夾/a.srt"), "譯文").is_err());
    }

    #[test]
    fn shortened_voice_needs_fresh_confirmation_and_exports_current_output() {
        let cue = Cue {
            id: 1,
            original: "ああああああ".into(),
            translation: "ああああああ".into(),
            start_ms: 1000,
            end_ms: 2500,
            ..Default::default()
        };
        let digest = "b".repeat(64);
        let old_pass = final_review::fingerprint(&serde_json::to_vec(&(&cue, &cue)).unwrap());
        let mut project = Project {
            cues: vec![cue.clone()],
            original_baseline: Some(vec![cue.clone()]),
            final_review_progress: Some(subtitle_crew::model::FinalReviewProgress {
                digest: digest.clone(),
                passes: [(cue.id, old_pass)].into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = final_review::render(&project).unwrap();
        assert!(!project.translation_passed(&rendered[0]));
        assert_eq!(export_translation(&rendered[0]), "啊——！");
        assert!(project
            .toggle_translation_pass(&rendered[0], &digest)
            .unwrap());
        let output = srt::parse(&formal_srt(&project).unwrap()).unwrap();
        assert_eq!(output[0].original, "啊——！");
        assert_eq!(project.cues[0], cue);
        project.cues[0].locked = true;
        let locked = final_review::render(&project).unwrap();
        assert!(!project.translation_passed(&locked[0]));
        assert_eq!(export_translation(&locked[0]), cue.translation);
        assert!(project
            .toggle_translation_pass(&locked[0], &digest)
            .unwrap());
        project.cues[0].translation = "手改的發聲".into();
        let edited = final_review::render(&project).unwrap();
        assert!(!project.translation_passed(&edited[0]));
    }

    fn review_of(
        project: &Project,
        suggestions: &[qa::ai::Suggestion],
        findings: Vec<Finding>,
        passed: &[usize],
        stale: bool,
        mut asked: BTreeMap<usize, questions::Asked>,
    ) -> FinalReview {
        let rendered = project.cues.clone();
        let (findings_by_id, film_findings) = index_findings(&findings, &rendered, !stale);
        let mut rows = review_rows(
            &rendered,
            |cue| passed.contains(&cue.id),
            index_disputes(project, suggestions, &findings, &findings_by_id, stale),
        );
        let questions = questions::collect(project, suggestions, &findings, &mut rows, &mut asked);
        FinalReview {
            report: Report {
                digest: String::new(),
                srt: String::new(),
                findings,
            },
            decisions: Vec::new(),
            selected: 0,
            independent_stale: stale,
            playback_digest: None,
            playback_cache: None,
            playback: None,
            cards_enabled: false,
            cards_output: None,
            cards_report: None,
            cards_running: false,
            blind_choice: None,
            rendered,
            rows,
            findings_by_id,
            film_findings,
            browser: ReviewBrowser {
                asked,
                ..Default::default()
            },
            shortcut_focus: None,
            questions,
            spots: Vec::new(),
            spot_main: 0,
            spot_tones: 0,
            spot_run: None,
            spot_counts: Default::default(),
        }
    }

    fn numbered(count: usize) -> Project {
        Project {
            cues: (1..=count)
                .map(|id| Cue {
                    id,
                    original: format!("Line {id}"),
                    translation: format!("第 {id} 句"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn found(id: usize, code: &str, detail: &str) -> Finding {
        Finding {
            id,
            code: code.into(),
            detail: detail.into(),
            inherited: false,
        }
    }

    fn suggest(cue_id: usize, replacement: &str) -> qa::ai::Suggestion {
        qa::ai::Suggestion {
            cue_id,
            evidence: String::new(),
            reason: String::new(),
            replacement: replacement.into(),
        }
    }

    #[test]
    fn only_doubtful_cues_become_questions() {
        let mut project = numbered(16);
        project.cues[14].translation.clear();
        project.v11.pending.extend([10, 15]);
        project.v11.deferred_pending.push(11);
        project.v11.conflicts.push(subtitle_crew::v11::Evidence {
            id: 12,
            quote: String::new(),
            claim: String::new(),
            kind: String::new(),
            entity: String::new(),
            preferred: String::new(),
        });
        let findings: Vec<_> = [
            (2, "cpl_over_16"),
            (2, "overlap"),
            (3, "semantic_address"),
            (4, "review_manual"),
            (5, "review_failed"),
            (6, "independent_issue"),
            (7, "review_unverified"),
            (8, "unknown_rule"),
            (9, "review_pending"),
        ]
        .into_iter()
        .map(|(id, code)| found(id, code, ""))
        .collect();
        let suggestions = [suggest(13, "另一種")];
        let ids = |review: &FinalReview| -> Vec<usize> {
            review
                .questions
                .iter()
                .flatten()
                .map(|&index| review.rendered[index].id)
                .collect()
        };
        let review = review_of(
            &project,
            &suggestions,
            findings.clone(),
            &[],
            false,
            BTreeMap::new(),
        );
        // 排版提醒和沒有疑點的句子不占用使用者的時間。
        assert_eq!(ids(&review), (3..=13).chain([15]).collect::<Vec<_>>());
        assert_eq!(review.disputed_count(), 12);
        assert_eq!(review.missing_count(), 1);
        assert_eq!(review.visible_rows().len(), review.questions.len());

        // 選過的題目留在原位，只是不再計入未確認。
        let review = review_of(
            &project,
            &suggestions,
            findings,
            &[3],
            false,
            review.browser.asked,
        );
        assert_eq!(review.questions.len(), 12);
        assert_eq!(review.disputed_count(), 11);

        // 評讀過期時只留原本有疑問的句子，不能整片重問。
        let row = |id, grade: &str| final_review::IndependentRow {
            id,
            time: String::new(),
            grade: grade.into(),
            original: String::new(),
            translation: String::new(),
            note: String::new(),
            status: "無候選".into(),
            candidate: String::new(),
            hint: String::new(),
        };
        let mut project = numbered(4);
        project.independent_review = Some(vec![
            row(1, "可用"),
            row(2, "需修"),
            row(3, "未驗"),
            row(4, "存疑"),
        ]);
        let review = review_of(&project, &[], Vec::new(), &[], true, BTreeMap::new());
        assert_eq!(ids(&review), [2, 4]);
    }

    #[test]
    fn repeated_lines_terms_and_units_are_asked_once() {
        let mut project = numbered(9);
        for index in [0, 4] {
            project.cues[index].original = "Copy that.".into();
            project.cues[index].translation = "複製那個。".into();
        }
        project.settings.advanced.review_v5 = true;
        project.review_session.units.push(qa::session::UnitResult {
            ids: vec![7, 8],
            prompt: String::new(),
            model: String::new(),
            suggestions: vec![suggest(7, "甲"), suggest(8, "乙")],
            succeeded: true,
            audit: Vec::new(),
            pending: Vec::new(),
        });
        let suggestions = [suggest(7, "甲"), suggest(8, "乙")];
        let findings = vec![
            found(1, "review_manual", "請核對"),
            found(5, "review_manual", "請核對"),
            found(2, "term_missing", "Reyes"),
            found(6, "term_missing", "Reyes"),
            found(3, "term_missing", "Nolan"),
            // 說明相同但句子不同，仍要分開問。
            found(4, "review_manual", "請核對"),
        ];
        let review = review_of(
            &project,
            &suggestions,
            findings,
            &[],
            false,
            BTreeMap::new(),
        );
        assert_eq!(
            review.questions,
            [vec![0, 4], vec![1, 5], vec![2], vec![3], vec![6, 7]]
        );
        assert_eq!(review.question_of(7), Some(&vec![6, 7]));
        assert_eq!(review.disputed_count(), 8);
    }

    #[test]
    fn accepted_suggestion_stays_answerable_after_the_doubt_disappears() {
        let mut project = numbered(3);
        let suggestions = [suggest(2, "AI 的句子")];
        let first = review_of(
            &project,
            &suggestions,
            Vec::new(),
            &[],
            false,
            BTreeMap::new(),
        );
        assert_eq!(first.questions, [[1]]);
        project.cues[1].translation = "AI 的句子".into();
        let kept = review_of(
            &project,
            &[],
            Vec::new(),
            &[],
            false,
            first.browser.asked.clone(),
        );
        assert_eq!(kept.questions, [[1]]);
        assert_eq!(kept.disputed_count(), 1);
        // 譯文在別處改成其他內容，舊題目就不能再套回來。
        project.cues[1].translation = "工作台改過".into();
        let gone = review_of(&project, &[], Vec::new(), &[], false, first.browser.asked);
        assert!(gone.questions.is_empty());
        assert!(gone.browser.asked.is_empty());
    }

    #[test]
    fn expired_suggestions_are_still_offered_until_the_user_decides() {
        let mut project = numbered(3);
        project.review_session.units.push(qa::session::UnitResult {
            ids: vec![2],
            prompt: "改字前的提示詞".into(),
            model: String::new(),
            suggestions: vec![suggest(2, "AI 的句子")],
            succeeded: true,
            audit: Vec::new(),
            pending: Vec::new(),
        });
        let offered = |project: &Project| {
            let findings = vec![found(2, "review_pending", "")];
            let review = review_of(project, &[], findings, &[], false, BTreeMap::new());
            assert_eq!(review.questions, [[1]]);
            review.browser.asked[&2].replacement(2).map(str::to_owned)
        };
        assert_eq!(offered(&project).as_deref(), Some("AI 的句子"));
        project.review_session.decide(
            suggest(2, "AI 的句子"),
            String::new(),
            String::new(),
            qa::decision::Decision::Rejected,
        );
        assert_eq!(offered(&project), None);
    }

    #[test]
    fn spot_checks_stay_optional_and_leave_when_the_text_changes() {
        use subtitle_crew::spot_check;
        let mut project = numbered(4);
        for cue in &mut project.cues {
            (cue.start_ms, cue.end_ms) = (cue.id as u64 * 1000, cue.id as u64 * 1000 + 900);
        }
        let batch =
            spot_check::next_batch(&project.cues, &Default::default(), 6, |_| true).unwrap();
        project.spot_checks = spot_check::read(&batch, &[], |_| {
            Ok(r#"{"covered":[1,2,3,4],"issues":[{"id":2,"category":"omission","source_quote":"2","target_quote":"2","note":"甲"},{"id":3,"category":"meaning","source_quote":"3","target_quote":"3","note":"乙"}]}"#.into())
        })
        .unwrap();
        let spots = |project: &Project, passed: &[usize], old: Option<FinalReview>| {
            let findings = vec![found(1, "review_failed", "")];
            let mut review = review_of(project, &[], findings, passed, false, BTreeMap::new());
            if let Some(old) = old {
                review.browser.spot_asked = old.browser.spot_asked;
            }
            review.collect_spots(project);
            review
        };
        let review = spots(&project, &[], None);
        assert_eq!(review.spots, [[1], [2]]);
        // 可疑句是選看，不能變成必看，也不能算進未確認。
        assert_eq!(review.questions, [[0]]);
        assert_eq!((review.disputed_count(), review.spot_open_count()), (1, 2));
        // 看過的留在原位。
        let review = spots(&project, &[2], Some(review));
        assert_eq!(review.spots, [[1], [2]]);
        assert_eq!(review.spot_open_count(), 1);
        // 存檔重開仍在，改過的字不套用舊結果。
        let mut project: Project =
            serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
        project.cues[2].translation = "改過".into();
        assert_eq!(spots(&project, &[], None).spots, [[1]]);
        assert_eq!(spots(&project, &[], Some(review)).spots, [[1]]);
        // 後來變成必看，就只出現在「想請你看」。
        project.v11.pending.push(2);
        let review = spots(&project, &[], None);
        assert!(review.spots.is_empty());
        assert_eq!(review.questions, [[0], [1]]);
    }

    #[test]
    fn tone_remarks_stay_folded_below_the_main_spots() {
        use subtitle_crew::spot_check;
        let mut project = numbered(3);
        for cue in &mut project.cues {
            (cue.start_ms, cue.end_ms) = (cue.id as u64 * 1000, cue.id as u64 * 1000 + 900);
        }
        let batch =
            spot_check::next_batch(&project.cues, &Default::default(), 6, |_| true).unwrap();
        project.spot_checks = spot_check::read(&batch, &[], |_| {
            Ok(r#"{"covered":[1,2,3],"issues":[{"id":1,"category":"meaning","source_quote":"1","target_quote":"1","note":"語氣偏軟"},{"id":3,"category":"meaning","source_quote":"3","target_quote":"3","note":"動作者弄錯"}]}"#.into())
        })
        .unwrap();
        let mut review = review_of(&project, &[], Vec::new(), &[], false, BTreeMap::new());
        review.browser.filter = CueFilter::Spot;
        review.collect_spots(&project);
        assert_eq!(review.spots, [[2]]);
        assert_eq!((review.spot_open_count(), review.spot_tones), (1, 1));
        // 展開後接在主要清單後面，句數不變，換題照畫面順序走。
        review.browser.tones_open = true;
        review.collect_spots(&project);
        assert_eq!(review.spots, [[2], [0]]);
        assert_eq!((review.spot_open_count(), review.spot_tones), (1, 1));
        let rows = review.visible_rows();
        assert_eq!(adjacent_cue(&rows, 2, true), Some(0));
        assert_eq!(adjacent_cue(&rows, 0, true), None);
        assert_eq!(adjacent_cue(&rows, 0, false), Some(2));
    }

    #[test]
    fn review_navigation_crosses_pages_and_respects_visible_rows() {
        let rows: Vec<_> = (0..CUES_PER_PAGE + 2)
            .map(|index| ReviewRow {
                index,
                passed: index == CUES_PER_PAGE,
                has_translation: true,
                disputes: vec![DisputeReason::Candidate],
                spotted: false,
            })
            .collect();
        let all: Vec<_> = rows.iter().collect();
        let before_page = CUES_PER_PAGE - 1;
        assert_eq!(adjacent_cue(&all, before_page, true), Some(CUES_PER_PAGE));
        assert_eq!(adjacent_cue(&all, CUES_PER_PAGE, false), Some(before_page));
        assert_eq!(adjacent_cue(&all, 0, false), None);
        assert_eq!(adjacent_cue(&all, CUES_PER_PAGE + 1, true), None);

        let pending: Vec<_> = rows
            .iter()
            .filter(|row| CueFilter::Pending.includes(row))
            .collect();
        assert_eq!(
            adjacent_cue(&pending, before_page, true),
            Some(CUES_PER_PAGE + 1)
        );
        assert_eq!(
            adjacent_cue(&pending, CUES_PER_PAGE, false),
            Some(before_page)
        );
        assert_eq!(adjacent_cue(&pending, CUES_PER_PAGE + 1, true), None);
        assert_eq!(adjacent_cue(&[], 0, true), None);
        assert_eq!(
            nearest_cue(&pending, before_page + 1),
            Some(CUES_PER_PAGE + 1)
        );
        assert_eq!(
            nearest_cue(&all, CUES_PER_PAGE + 2),
            Some(CUES_PER_PAGE + 1)
        );
    }

    #[test]
    fn review_shortcuts_require_unmodified_discrete_keys() {
        let mut keys = [false; 3];
        let mut event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse("p").unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(
            begin_review_shortcut(&mut keys, &event),
            Some(ReviewShortcut::Pass)
        );
        assert_eq!(begin_review_shortcut(&mut keys, &event), None);
        keys[ReviewShortcut::Pass as usize] = false;
        event.is_held = true;
        assert_eq!(begin_review_shortcut(&mut keys, &event), None);
        keys[ReviewShortcut::Pass as usize] = false;
        event.is_held = false;
        event.prefer_character_input = true;
        assert_eq!(begin_review_shortcut(&mut keys, &event), None);
        event.prefer_character_input = false;
        for key in ["ctrl-p", "shift-p", "alt-left", "super-right", "enter"] {
            keys = [false; 3];
            event.keystroke = gpui::Keystroke::parse(key).unwrap();
            assert_eq!(begin_review_shortcut(&mut keys, &event), None, "{key}");
        }
        event.keystroke = gpui::Keystroke::parse("left").unwrap();
        assert_eq!(
            begin_review_shortcut(&mut keys, &event),
            Some(ReviewShortcut::Previous)
        );
        event.keystroke = gpui::Keystroke::parse("right").unwrap();
        assert_eq!(
            begin_review_shortcut(&mut keys, &event),
            Some(ReviewShortcut::Next)
        );
    }

    #[test]
    fn blind_digest_survives_project_reload() {
        let mut project = Project::default();
        let mut outcome = subtitle_crew::smart::Outcome::default();
        for id in 1..100 {
            outcome.routes.insert(id, "low".into());
        }
        project.smart_audit_snapshot = Some(subtitle_crew::blind_audit::Snapshot {
            settings_digest: String::new(),
            cues: Vec::new(),
            outcome,
        });
        let digest = blind_input_digest(&project);
        for _ in 0..3 {
            project = serde_json::from_slice(&serde_json::to_vec(&project).unwrap()).unwrap();
            assert_eq!(digest, blind_input_digest(&project));
        }
    }
    #[test]
    fn rows_cover_cues_once_and_keep_the_next_selection_after_filtering() {
        let cues: Vec<_> = [15, 2, 15, 20]
            .into_iter()
            .map(|id| Cue {
                id,
                ..Default::default()
            })
            .collect();
        let rows = review_rows(&cues, |cue| cue.id == 2, HashMap::new());
        assert_eq!(
            rows.iter().map(|row| row.index).collect::<Vec<_>>(),
            [0, 1, 3]
        );
        let pending = rows
            .iter()
            .filter(|row| CueFilter::Pending.includes(row))
            .collect::<Vec<_>>();
        assert_eq!(nearest_cue(&pending, 1), Some(3));
        assert_eq!(nearest_cue(&pending, 4), Some(3));
        assert_eq!(nearest_cue(&[], 2), None);
        let findings: Vec<_> = [0, 2, 31, 2]
            .into_iter()
            .map(|id| Finding {
                id,
                code: "period".into(),
                detail: String::new(),
                inherited: false,
            })
            .collect();
        let (by_cue, by_film) = index_findings(&findings, &cues, false);
        assert_eq!(by_cue.get(&2), Some(&vec![1, 3]));
        assert_eq!(by_film, [0, 2]);
        let unverified = [Finding {
            code: "review_unverified".into(),
            ..findings[1].clone()
        }];
        assert!(index_findings(&unverified, &cues, false).0.is_empty());
        assert_eq!(index_findings(&unverified, &cues, true).0[&2], [0]);
        assert!(can_reason(&findings[1]));
        assert!(!can_reason(&Finding {
            code: "review_unverified".into(),
            ..findings[1].clone()
        }));
    }

    #[test]
    fn playback_failure_or_changed_video_cannot_be_recorded() {
        assert!(verify_playback(false, "a", "a").is_err());
        assert!(verify_playback(true, "a", "b").is_err());
        assert!(verify_playback(true, "a", "a").is_ok());
    }

    #[test]
    fn playback_identity_detects_replacement_of_same_length() {
        let root =
            std::env::temp_dir().join(format!("subtitle-video-identity-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let video = root.join("片段.mp4");
        let replacement = root.join("另一段.mp4");
        fs::write(&video, b"first").unwrap();
        fs::write(&replacement, b"other").unwrap();
        let path = video.to_str().unwrap();
        let before = video_identity(path).unwrap();
        assert_eq!(before, video_identity(path).unwrap());
        fs::rename(&replacement, &video).unwrap();
        assert_ne!(before, video_identity(path).unwrap());
        assert!(video_identity(root.to_str().unwrap()).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn approved_submission_replays_but_rejects_changed_decision() {
        let root = std::env::temp_dir().join(format!("subtitle-submit-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let report = Report {
            digest: "a".repeat(64),
            srt: "synthetic".into(),
            findings: vec![final_review::Finding {
                id: 1,
                code: "period".into(),
                detail: "標點".into(),
                inherited: false,
            }],
        };
        let first = Decision {
            id: 1,
            code: "period".into(),
            reason: "保留".into(),
        };
        let output = root.join("first.srt");
        let directory = root.join("records");
        assert!(publish_final(
            &report,
            &report.digest,
            std::slice::from_ref(&first),
            output.to_str().unwrap(),
            &directory,
            &"b".repeat(64)
        )
        .is_ok());
        assert!(publish_final(
            &report,
            &report.digest,
            std::slice::from_ref(&first),
            output.to_str().unwrap(),
            &directory,
            &"b".repeat(64)
        )
        .is_ok());
        let other = Decision {
            reason: "變更".into(),
            ..first
        };
        assert!(publish_final(
            &report,
            &report.digest,
            &[other],
            root.join("second.srt").to_str().unwrap(),
            &directory,
            &"b".repeat(64)
        )
        .is_err());
        assert!(!root.join("second.srt").exists());
        assert!(publish_final(
            &report,
            &report.digest,
            &[Decision {
                id: 1,
                code: "period".into(),
                reason: "保留".into()
            }],
            root.join("third.srt").to_str().unwrap(),
            &directory,
            &"c".repeat(64)
        )
        .is_err());
        assert_eq!(fs::read_to_string(output).unwrap(), "synthetic");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn video_review_digest_changes_with_terminology_or_video() {
        let path =
            std::env::temp_dir().join(format!("subtitle-video-digest-{}", std::process::id()));
        fs::write(&path, b"synthetic").unwrap();
        let mut project = Project::default();
        let before = video_digest(&project, path.to_str().unwrap()).unwrap();
        project.settings.advanced.terms.push(qa::Term {
            source: "Alex".into(),
            preferred: "小艾".into(),
            aliases: vec![],
            forbidden: vec![],
        });
        let changed = video_digest(&project, path.to_str().unwrap()).unwrap();
        assert_ne!(before, changed);
        project.asr_audio_stream = Some(2);
        let with_audio = video_digest(&project, path.to_str().unwrap()).unwrap();
        assert_ne!(changed, with_audio);
        fs::write(&path, b"changed").unwrap();
        assert_ne!(
            with_audio,
            video_digest(&project, path.to_str().unwrap()).unwrap()
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn final_output_never_overwrites_existing_file() {
        let dir = std::env::temp_dir().join(format!("subtitle-final-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let output = dir.join("output.srt");
        let path = output.to_str().unwrap();
        write_final(path, "first").unwrap();
        assert!(write_final(path, "second").is_err());
        assert_eq!(fs::read_to_string(&output).unwrap(), "first");
        fs::remove_dir_all(dir).unwrap();
    }
}
