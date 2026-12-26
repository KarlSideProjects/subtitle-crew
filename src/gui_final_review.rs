use super::*;
use subtitle_crew::final_review::{self, Decision, Report};

type VideoIdentity = (u64, u64, u64, i64, i64, i64, i64);

pub(super) struct FinalReview {
    pub report: Report,
    pub decisions: Vec<Decision>,
    pub selected: usize,
    pub independent_stale: bool,
    pub playback_digest: Option<String>,
    pub playback_cache: Option<(String, VideoIdentity)>,
    pub cards_enabled: bool,
    pub cards_output: Option<String>,
    pub cards_report: Option<serde_json::Value>,
    pub cards_running: bool,
    pub blind_choice: Option<&'static str>,
}

impl FinalReview {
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
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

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

fn finding_index(review: &FinalReview, project: &Project) -> Option<usize> {
    let id = review.report.findings.get(review.selected)?.id;
    project.cues.iter().position(|cue| cue.id == id && id != 0)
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
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|p| std::path::PathBuf::from(p).join(".local/share"))
        })
        .ok_or("無法找到提交紀錄位置")?;
    Ok(base.join("subtitle-crew/submissions"))
}

fn publish_final(
    report: &Report,
    digest: &str,
    decisions: &[Decision],
    path: &str,
    directory: &Path,
    video_digest: &str,
) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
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
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|e| e.to_string())?;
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

impl Studio {
    pub(super) fn open_final_review(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.starting {
            self.status = "請先停止工作並等候結束，再進行終審".into();
        } else if let Some(base) = &self.project.original_baseline {
            let strict = self.assess_final(base);
            let independent_stale = strict.is_err() && self.project.independent_review.is_some();
            let assessment = strict
                .or_else(|_| final_review::assess(base, &self.project, self.project.video_fps));
            match assessment {
                Ok(mut report) => {
                    self.flow.log_kind(
                        crate::gui_flow::HistoryKind::Rule,
                        format!("技術全檢完成 · 共 {} 項待檢視", report.findings.len()),
                    );
                    report
                        .findings
                        .sort_by_key(|f| (finding_group(&f.code), f.id));
                    let decisions = self
                        .project
                        .final_review_progress
                        .as_ref()
                        .filter(|p| p.digest == report.digest)
                        .map(|p| p.decisions.clone())
                        .unwrap_or_default();
                    if let Some(index) = report
                        .findings
                        .first()
                        .and_then(|f| self.project.cues.iter().position(|c| c.id == f.id))
                    {
                        self.selected = index;
                    }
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
                    self.final_review = Some(FinalReview {
                        report,
                        decisions,
                        selected: 0,
                        independent_stale,
                        playback_digest: None,
                        playback_cache,
                        cards_enabled,
                        cards_output,
                        cards_report,
                        cards_running,
                        blind_choice: None,
                    });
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
                    } else {
                        "請核對問題，再確認並匯出"
                    }
                    .into();
                    #[cfg(test)]
                    if smoke_endpoint().is_some() {
                        eprintln!("SMOKE_FINAL_REVIEW");
                    }
                }
                Err(error) => {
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

    fn assess_final(&self, base: &[subtitle_crew::model::Cue]) -> Result<Report, String> {
        let mut report = match &self.project.independent_review {
            Some(rows) => {
                final_review::assess_independent(base, &self.project, self.project.video_fps, rows)
            }
            None => final_review::assess(base, &self.project, self.project.video_fps),
        }?;
        let mut issues: Vec<(usize, String)> = Vec::new();
        if let Some(progress) = self
            .project
            .blind_audit_progress
            .as_ref()
            .filter(|p| p.revealed && p.digest == blind_input_digest(&self.project))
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
        if let Some(prior) = &self.project.prior_independent_review {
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
        let endpoint = self.project.settings.endpoint.clone();
        let local = reqwest::Url::parse(&endpoint).ok().is_some_and(|u| {
            matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                && matches!(u.scheme(), "http" | "https")
        });
        if !local {
            self.status = "請先設定本機模型服務；不會自動傳送到遠端".into();
            cx.notify();
            return;
        }
        let model = if self.review_model.is_empty() {
            self.project.settings.model.clone()
        } else {
            self.review_model.clone()
        };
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
        let mut tuning = self.project.settings.advanced.tuning.clone();
        tuning.temperature = Some(0.0);
        let limit = self.project.settings.advanced.max_output_tokens.max(2048);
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
            use std::os::unix::fs::DirBuilderExt;
            let root = submission_directory()?
                .parent()
                .ok_or("無法找到資料位置")?
                .join("screen-cards");
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&root)
                .map_err(|e| e.to_string())?;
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
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&out)
                .map_err(|e| e.to_string())?;
            let base_path = out.join("base.srt");
            fs::write(&base_path, base).map_err(|e| e.to_string())?;
            let script = out.join("screen_cards.py");
            fs::write(&script, include_str!("../scripts/screen_cards.py"))
                .map_err(|e| e.to_string())?;
            use std::os::unix::process::CommandExt;
            let mut child = Command::new("python3")
                .arg(script)
                .arg(&video)
                .arg(&base_path)
                .arg(&out)
                .arg(endpoint)
                .arg(model)
                .arg(cache)
                .process_group(0)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            loop {
                if worker_cancel.load(Ordering::Acquire) {
                    let _ = Command::new("/bin/kill")
                        .args(["-TERM", "--", &format!("-{}", child.id())])
                        .status();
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
            let current = self.assess_final(base)?;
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
                    let current = this.assess_final(base)?;
                    final_review::approve(&current, &review.report.digest, &review.decisions)?;
                    publish_final(
                        &current,
                        &review.report.digest,
                        &review.decisions,
                        &output,
                        &submission_directory()?,
                        &digest,
                    )?;
                    Ok::<(), String>(())
                })();
                match result {
                    Ok(()) => {
                        this.output_path = Some(output);
                        this.flow.exported = Some(revision);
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

    fn blind_review_page(&self, cx: &mut Context<Self>) -> Div {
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
                    .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(crate::gui_journey::crew_logo())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_lg().child("一起核對字幕"))
                            .child("先看原文、譯文和前後句，再記錄判定"),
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
            div()
                .id("blind_pause")
                .cursor_pointer()
                .px_3()
                .py_2()
                .child("暫停，返回工作台保存進度")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.final_review = None;
                    this.journey = gui_journey::Journey::Workbench;
                    cx.notify();
                })),
        )
    }

    pub(super) fn final_review_page(&self, cx: &mut Context<Self>) -> Div {
        if let Some(progress) = &self.project.blind_audit_progress {
            if !progress.revealed && progress.digest == blind_input_digest(&self.project) {
                return self.blind_review_page(cx);
            }
        }
        let review = self.final_review.as_ref().unwrap();
        let blind_summary = self
            .project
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
            });
        let mut list = div()
            .id("final_findings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let start = (review.selected / 50) * 50;
        for (index, finding) in review
            .report
            .findings
            .iter()
            .enumerate()
            .skip(start)
            .take(50)
        {
            let id = finding.id;
            let decided = review
                .decisions
                .iter()
                .any(|d| d.id == id && d.code == finding.code);
            let location = if id == 0 {
                "全片".to_string()
            } else {
                format!("第 {id} 句")
            };
            let text = format!(
                "{}　{}：{}{}",
                finding_label(&finding.code),
                location,
                finding.detail,
                if decided { "（已填理由）" } else { "" }
            );
            list = list.child(
                div()
                    .id(("final_finding", index))
                    .cursor_pointer()
                    .p_2()
                    .bg(rgb(if index == review.selected {
                        0xffe7cd
                    } else {
                        0xfffdf9
                    }))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(review) = &mut this.final_review {
                            review.selected = index;
                        }
                        if let Some(i) = this.project.cues.iter().position(|c| c.id == id) {
                            this.selected = i;
                        }
                        cx.notify();
                    })),
            );
        }
        let rendered = final_review::render(&self.project).unwrap_or_default();
        let cue = review
            .report
            .findings
            .get(review.selected)
            .and_then(|finding| rendered.iter().find(|cue| cue.id == finding.id));
        let has_suggestion =
            cue.is_some_and(|cue| self.suggestions.iter().any(|s| s.cue_id == cue.id));
        #[cfg(test)]
        if has_suggestion && smoke_endpoint().is_some() {
            eprintln!("SMOKE_FINAL_SUGGESTION");
        }
        let can_edit = cue.is_some_and(|cue| !cue.locked);
        let can_reason = review
            .report
            .findings
            .get(review.selected)
            .is_some_and(|finding| {
                let mut sample = review.report.clone();
                sample.findings = vec![finding.clone()];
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
            });
        let can_submit = !review.independent_stale
            && self.cancel.is_none()
            && !self.starting
            && self.project.independent_review.is_some()
            && self.video_source.is_some()
            && self.project.video_review_digest.is_some()
            && final_review::approve(&review.report, &review.report.digest, &review.decisions)
                .is_ok();
        let mut detail = div().flex().flex_col().gap_2();
        if let Some(cue) = cue {
            detail = detail
                .child(format!("#{}　原文：{}", cue.id, cue.original))
                .child(format!("目前譯文：{}", cue.translation));
            if self.project.settings.advanced.review_v5 {
                if let Some(unit) = self
                    .project
                    .review_session
                    .units
                    .iter()
                    .find(|unit| unit.suggestions.iter().any(|item| item.cue_id == cue.id))
                {
                    if unit.suggestions.len() > 1 {
                        detail = detail.child("此操作會一次決定以下整組候選：");
                        for item in unit.suggestions.iter().filter(|item| item.cue_id != cue.id) {
                            detail = detail.child(format!(
                                "#{}：{}（{}）",
                                item.cue_id, item.replacement, item.reason
                            ));
                        }
                    }
                }
            }
            for suggestion in self.suggestions.iter().filter(|s| s.cue_id == cue.id) {
                detail = detail.child(format!(
                    "審校候選：{}（{}）",
                    suggestion.replacement, suggestion.reason
                ));
            }
        }
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfaf3e7))
            .text_color(rgb(0x432d26))
            .font_family("Noto Sans CJK TC")
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .on_mouse_down(gpui::MouseButton::Left, crate::gui_journey::drag_window)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("集中終審"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x806d62))
                            .child("技術全檢 → 目前：集中終審 → 匯出副本"),
                    ),
            )
            .when_some(blind_summary, |page, summary| page.child(div().id("blind_summary").max_h(px(80.)).overflow_y_scroll().child(summary)))
            .child(div().child(format!(
                "終審另計 {} 項問題（技術檢查及審校、名詞待確認）；影音同步未驗。修改後須重新檢查。",
                review.report.findings.len()
            )))
            .child(
                div()
                    .id("final_terms")
                    .max_h(px(64.))
                    .overflow_y_scroll()
                    .child(format!(
                        "待定詞表：{}",
                        self.project
                            .glossary
                            .pending
                            .iter()
                            .map(|t| format!("{} → {}", t.source, t.preferred))
                            .collect::<Vec<_>>()
                            .join("、")
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("final_prev")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("上一頁")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(r) = &mut this.final_review {
                                    r.selected = r.selected.saturating_sub(50);
                                    if let Some(i) = finding_index(r, &this.project) {
                                        this.selected = i;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(format!("第 {} 頁", start / 50 + 1))
                    .child(
                        div()
                            .id("final_next")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("下一頁")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(r) = &mut this.final_review {
                                    if start + 50 < r.report.findings.len() {
                                        r.selected = start + 50;
                                        if let Some(i) = finding_index(r, &this.project) {
                                            this.selected = i;
                                        }
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(list)
            .child(
                div()
                    .id("final_detail")
                    .max_h(px(150.))
                    .overflow_y_scroll()
                    .child(detail),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("final_video_prev")
                            .cursor_pointer()
                            .px_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("上一句")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected = this.selected.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(format!(
                        "看片定位：{}",
                        self.project
                            .cues
                            .get(self.selected)
                            .map(|c| format!("第 {} 句", c.id))
                            .unwrap_or_else(|| "沒有字幕".into())
                    ))
                    .child(
                        div()
                            .id("final_video_next")
                            .cursor_pointer()
                            .px_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("下一句")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected = (this.selected + 1)
                                    .min(this.project.cues.len().saturating_sub(1));
                                cx.notify();
                            })),
                    ),
            )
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
                                    if let Some((path, _, _)) = &this.video_source {
                                        let result = Command::new("ffplay")
                                            .args([
                                                "-autoexit",
                                                "-ss",
                                                &start.to_string(),
                                                "-t",
                                                "5",
                                                "-i",
                                            ])
                                            .arg(path)
                                            .spawn();
                                        this.status = match result {
                                            Ok(_) => "播放字卡附近片段，請核對畫面".into(),
                                            Err(e) => format!("無法播放：{e}"),
                                        };
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
                page.child(list)
            })
            .child(div().text_sm().child(self.status.clone()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(self.video_source.is_some(), |group| {
                        group.child(
                            div()
                                .id("final_play")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child("播放片段")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let index = (!this.project.cues.is_empty())
                                        .then_some(this.selected.min(this.project.cues.len() - 1));
                                    let Some((path, cue)) =
                                        this.video_source.as_ref().and_then(|v| {
                                            index.and_then(|i| {
                                                this.project
                                                    .cues
                                                    .get(i)
                                                    .map(|c| (v.0.clone(), c.clone()))
                                            })
                                        })
                                    else {
                                        this.status = "請選擇字幕問題並載入影片".into();
                                        cx.notify();
                                        return;
                                    };
                                    let project = this.project.clone();
                                    let cached = this
                                        .final_review
                                        .as_ref()
                                        .and_then(|r| r.playback_cache.clone());
                                    let revision = this.revision;
                                    if let Some(r) = &mut this.final_review {
                                        r.playback_digest = None;
                                    }
                                    this.status = "播放中，請看完片段".into();
                                    cx.notify();
                                    let work = cx.background_executor().spawn(async move {
                                        let identity = video_identity(&path)?;
                                        let before = match cached {
                                            Some((digest, cached_identity))
                                                if cached_identity == identity =>
                                            {
                                                digest
                                            }
                                            _ => video_digest(&project, &path)?,
                                        };
                                        if identity != video_identity(&path)? {
                                            return Err("影片已改變".to_string());
                                        }
                                        let start =
                                            cue.start_ms.saturating_sub(3000) as f64 / 1000.0;
                                        let duration =
                                            (cue.end_ms.saturating_sub(cue.start_ms) + 6000) as f64
                                                / 1000.0;
                                        let status = Command::new("ffplay")
                                            .args([
                                                "-autoexit",
                                                "-ss",
                                                &start.to_string(),
                                                "-t",
                                                &duration.to_string(),
                                                "-i",
                                            ])
                                            .arg(&path)
                                            .status()
                                            .map_err(|e| e.to_string())?;
                                        let after = video_identity(&path)?;
                                        verify_playback(
                                            status.success(),
                                            &format!("{identity:?}"),
                                            &format!("{after:?}"),
                                        )?;
                                        Ok::<_, String>((path, before, identity))
                                    });
                                    cx.spawn(async move |this, cx| {
                                        let result = work.await;
                                        let _ = this.update(cx, |this, cx| {
                                            match result {
                                                Ok((path, digest, identity))
                                                    if video_identity(&path).ok()
                                                        == Some(identity)
                                                        && this.revision == revision
                                                        && this
                                                            .video_source
                                                            .as_ref()
                                                            .is_some_and(|v| v.0 == path) =>
                                                {
                                                    if let Some(r) = &mut this.final_review {
                                                        r.playback_cache =
                                                            Some((digest.clone(), identity));
                                                        r.playback_digest = Some(digest);
                                                    }
                                                    this.status =
                                                        "播放完成，抽查後可記錄看片結果".into();
                                                }
                                                Ok(_) => {
                                                    this.status = "資料已改變，請重新播放".into()
                                                }
                                                Err(error) => {
                                                    this.status = format!("無法播放：{error}")
                                                }
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                })),
                        )
                    })
                    .when(review.playback_digest.is_some(), |group| {
                        group.child(
                            div()
                                .id("final_watched")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child("記錄已抽看")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(digest) = this
                                        .final_review
                                        .as_ref()
                                        .and_then(|r| r.playback_digest.clone())
                                    {
                                        this.project.video_review_digest = Some(digest);
                                        this.revision += 1;
                                        this.open_final_review(cx);
                                        this.status = "已記錄此版本的看片抽查；請儲存進度".into();
                                    } else {
                                        this.status = "請先完整播放片段，再記錄看片抽查".into();
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(has_suggestion, |group| {
                        group.child(
                            div()
                                .id("final_accept")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child(if self.project.settings.advanced.review_v5 {
                                    "採用整組候選"
                                } else {
                                    "採用候選"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(index) = this
                                        .final_review
                                        .as_ref()
                                        .and_then(|r| finding_index(r, &this.project))
                                    {
                                        this.selected = index;
                                        let revision = this.revision;
                                        this.journey_decide(true);
                                        if this.revision != revision {
                                            this.open_final_review(cx);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(has_suggestion, |group| {
                        group.child(
                            div()
                                .id("final_reject")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child(if self.project.settings.advanced.review_v5 {
                                    "保留整組原譯"
                                } else {
                                    "保留原譯"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(index) = this
                                        .final_review
                                        .as_ref()
                                        .and_then(|r| finding_index(r, &this.project))
                                    {
                                        this.selected = index;
                                        let revision = this.revision;
                                        this.journey_decide(false);
                                        if this.revision != revision {
                                            this.open_final_review(cx);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(can_edit, |group| {
                        group.child(
                            div()
                                .id("final_edit")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child("修改這句")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(index) = this
                                        .final_review
                                        .as_ref()
                                        .and_then(|r| finding_index(r, &this.project))
                                    {
                                        this.selected = index;
                                        this.open_editor("edit", cx);
                                    } else {
                                        this.status = "請先選擇字幕問題".into();
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(can_reason, |group| {
                        group.child(
                            div()
                                .id("final_reason")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .child("填例外理由")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_editor("final_reason", cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("final_back")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("返回工作台")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.final_review = None;
                                this.journey = gui_journey::Journey::Workbench;
                                cx.notify();
                            })),
                    )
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
                            .on_click(
                                cx.listener(|this, _, _, cx| this.start_independent_review(cx)),
                            ),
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
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.start_screen_cards(cx)),
                                ),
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
                                        if let Err(error) =
                                            Command::new("xdg-open").arg(path).spawn()
                                        {
                                            this.status = format!("無法開啟資料夾：{error}");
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
                            .id("final_save_progress")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("儲存進度")
                            .on_click(cx.listener(|this, _, _, cx| this.action("save", cx))),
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
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .id("final_draft")
                            .cursor_pointer()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(0xffe7cd))
                            .child("另存草稿")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action("export_draft", cx);
                            })),
                    )
                    .when(can_submit, |group| {
                        group.child(
                            div()
                                .id("final_submit")
                                .cursor_pointer()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xffe7cd))
                                .bg(rgb(0xad452a))
                                .text_color(rgb(0xffffff))
                                .child("確認並匯出")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_final_export(cx);
                                })),
                        )
                    })
                    .when(!can_submit, |group| {
                        group.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0xe5d5c5))
                                .text_color(rgb(0x806d62))
                                .child("處理完成後才能匯出"),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn page_selection_uses_finding_id_and_rejects_global_findings() {
        let project = Project {
            cues: (1..=51)
                .map(|id| subtitle_crew::model::Cue {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut review = FinalReview {
            report: Report {
                digest: String::new(),
                srt: String::new(),
                findings: (1..=51)
                    .map(|id| final_review::Finding {
                        id,
                        code: String::new(),
                        detail: String::new(),
                        inherited: false,
                    })
                    .collect(),
            },
            decisions: vec![],
            selected: 2,
            independent_stale: false,
            playback_digest: None,
            playback_cache: None,
            cards_enabled: false,
            cards_output: None,
            cards_report: None,
            cards_running: false,
            blind_choice: None,
        };
        assert!(!review.cards_allowed());
        review.toggle_cards();
        assert!(review.cards_allowed());
        review.toggle_cards();
        assert!(!review.cards_allowed());
        assert_eq!(finding_index(&review, &project), Some(2));
        review.selected = 50;
        assert_eq!(finding_index(&review, &project), Some(50));
        review.report.findings[50].id = 0;
        assert_eq!(finding_index(&review, &project), None);
    }

    #[test]
    fn playback_failure_or_changed_video_cannot_be_recorded() {
        assert!(verify_playback(false, "a", "a").is_err());
        assert!(verify_playback(true, "a", "b").is_err());
        assert!(verify_playback(true, "a", "a").is_ok());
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
        fs::write(&path, b"changed").unwrap();
        assert_ne!(
            changed,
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
