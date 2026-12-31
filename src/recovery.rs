use super::*;
use std::{fs::File, io, path::PathBuf};

const SNAPSHOT: &str = "progress.json";
const AUDIO_JOB: &str = "audio.json";
const SLOT: &str = "work-";
const MIB: u64 = 1024 * 1024;

#[cfg(unix)]
fn free_bytes(path: &Path) -> io::Result<u64> {
    let output = Command::new("df")
        .env("LC_ALL", "C")
        .args(["-Pk", "--"])
        .arg(path)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other("df failed"));
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3))
        .and_then(|size| size.parse::<u64>().ok())
        .map(|size| size.saturating_mul(1024))
        .ok_or_else(|| io::Error::other("invalid df output"))
}

#[cfg(windows)]
fn free_bytes(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0;
    // Windows can report quotas and available space for the current user.
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

fn compare_space(path: &Path, name: &str, free: u64, needed: u64) -> Result<(), String> {
    if free < needed {
        let missing = needed.saturating_sub(free).div_ceil(MIB);
        return Err(format!(
            "{name}還缺約 {missing} MB（{}），請釋放空間或換位置後再試",
            path.display()
        ));
    }
    Ok(())
}

pub(super) fn check_space(dir: &Path, name: &str, needed: u64) -> Result<(), String> {
    let path = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let path = path
        .canonicalize()
        .map_err(|_| format!("無法開啟{name}（{}）", path.display()))?;
    if !path.is_dir() {
        return Err(format!("{name}不是資料夾（{}）", path.display()));
    }
    let free =
        free_bytes(&path).map_err(|_| format!("無法查詢{name}的可用空間（{}）", path.display()))?;
    compare_space(&path, name, free, needed)
}

pub(super) fn output_space(path: &Path, bytes: usize) -> Result<(), String> {
    check_space(
        path.parent().unwrap_or_else(|| Path::new(".")),
        "輸出位置",
        bytes as u64,
    )
}

pub(super) fn write_output(path: &Path, bytes: &[u8]) -> Result<(), String> {
    output_space(path, bytes.len())?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(bytes)
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist_noclobber(path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => "已有同名檔案，請換個檔名再存".into(),
            _ => e.error.to_string(),
        })?;
    Ok(())
}

fn safe_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|info| info.is_dir() && !is_link(&info))
}

fn is_link(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        info.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    info.is_symlink()
}

fn base_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(unix)]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|path| PathBuf::from(path).join(".local/share")));
    let base = base
        .filter(|path| path.is_absolute())
        .ok_or("找不到本機資料目錄")?;
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let mut dir = base;
    for name in ["subtitle-crew", "recovery"] {
        dir.push(name);
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        if let Err(error) = builder.create(&dir) {
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error.to_string());
            }
        }
        if !safe_directory(&dir) {
            return Err("救援目錄不是一般資料夾".into());
        }
    }
    Ok(dir)
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct AudioJob {
    #[serde(default)]
    pub transcript: bool,
    pub path: String,
    pub index: usize,
    label: String,
    size: u64,
    modified: std::time::SystemTime,
}

impl AudioJob {
    fn new(path: &Path, track: &video::Track) -> io::Result<Self> {
        let path = path.canonicalize()?;
        let file = fs::metadata(&path)?;
        if !file.is_file() {
            return Err(io::Error::other("not a local file"));
        }
        Ok(Self {
            transcript: false,
            path: path
                .into_os_string()
                .into_string()
                .map_err(|_| io::Error::other("invalid video path"))?,
            index: track.index,
            label: track.label.clone(),
            size: file.len(),
            modified: file.modified()?,
        })
    }

    pub fn matches(&self, path: &Path, track: &video::Track) -> bool {
        Self::new(path, track).is_ok_and(|current| {
            self.path == current.path
                && self.index == current.index
                && self.label == current.label
                && self.size == current.size
                && self.modified == current.modified
        })
    }
}

pub(super) fn record_audio(
    base: &Path,
    path: &Path,
    track: &video::Track,
    transcript: bool,
) -> Option<Arc<Slot>> {
    let mut job = AudioJob::new(path, track).ok()?;
    job.transcript = transcript;
    let data = serde_json::to_vec(&job).ok()?;
    let slot = Slot::create(base).ok()?;
    if write_output(&slot.path.join(AUDIO_JOB), &data).is_err() {
        let _ = slot.retire();
        return None;
    }
    Some(Arc::new(slot))
}

pub(super) struct Slot {
    path: PathBuf,
    lease: Option<File>,
    retired: Mutex<bool>,
    last_written: std::sync::atomic::AtomicU64,
}

impl Slot {
    fn open(path: PathBuf) -> io::Result<Self> {
        if !safe_directory(&path) {
            return Err(io::Error::other("invalid recovery directory"));
        }
        let lock_path = path.join("session.lock");
        if fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file() || is_link(&m)) {
            return Err(io::Error::other("invalid recovery lock"));
        }
        let lease = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lease.try_lock()?;
        Ok(Self {
            path,
            lease: Some(lease),
            retired: Mutex::new(false),
            last_written: Default::default(),
        })
    }

    fn create(base: &Path) -> Result<Self, String> {
        let dir = tempfile::Builder::new()
            .prefix(SLOT)
            .tempdir_in(base)
            .map_err(|e| e.to_string())?;
        let slot = Self::open(dir.path().to_owned()).map_err(|e| e.to_string())?;
        let _ = dir.keep();
        Ok(slot)
    }

    fn write(&self, project: &Project, revision: u64) -> Result<(), String> {
        let retired = self.retired.lock().map_err(|e| e.to_string())?;
        if *retired || revision < self.last_written.load(Ordering::Relaxed) {
            return Ok(());
        }
        engine::save(&self.path.join(SNAPSHOT), project)?;
        self.last_written.store(revision, Ordering::Relaxed);
        Ok(())
    }

    pub fn snapshot_path(&self) -> PathBuf {
        self.path.join(SNAPSHOT)
    }

    pub fn audio_job(&self) -> Result<Option<AudioJob>, String> {
        let path = self.path.join(AUDIO_JOB);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() && !is_link(&m) && m.len() <= 128 * 1024 => {
                let bytes = fs::read(path).map_err(|e| e.to_string())?;
                serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|_| "無法讀取辨識救援紀錄".into())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            _ => Err("無法讀取辨識救援紀錄".into()),
        }
    }

    pub fn retire(&self) -> io::Result<()> {
        let mut retired = self
            .retired
            .lock()
            .map_err(|_| io::Error::other("recovery write failed"))?;
        for name in [SNAPSHOT, AUDIO_JOB] {
            match fs::remove_file(self.path.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        *retired = true;
        Ok(())
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            let _ = lease.unlock();
        }
        if self.retired.get_mut().is_ok_and(|retired| *retired) {
            let _ = fs::remove_file(self.path.join("session.lock"));
            let _ = fs::remove_file(self.path.join("progress.json.subtrans-lock"));
            let _ = fs::remove_dir(&self.path);
        }
    }
}

pub(super) struct Candidate {
    path: PathBuf,
    pub description: String,
    pub audio: bool,
}

#[derive(Default)]
pub(super) struct State {
    base: Option<PathBuf>,
    pub pending: Option<Candidate>,
    active: Option<Arc<Slot>>,
    pub confirmation: bool,
    pub recovered: bool,
    pub warning: Option<String>,
    seen: Option<u64>,
}

impl State {
    pub fn new() -> Self {
        match base_dir() {
            Ok(base) => {
                let pending = find_pending(&base);
                Self {
                    base: Some(base),
                    pending,
                    ..Default::default()
                }
            }
            Err(error) => Self {
                warning: Some(format!("無法啟用自動儲存（{error}）")),
                ..Default::default()
            },
        }
    }

    pub fn claim(&self) -> Result<Arc<Slot>, String> {
        let path = &self.pending.as_ref().ok_or("找不到要救回的進度")?.path;
        Slot::open(path.clone())
            .map(Arc::new)
            .map_err(|_| "進度正在另一個視窗使用，請稍後再試".into())
    }

    pub fn discard(&mut self) -> Result<(), String> {
        let slot = self.claim()?;
        slot.retire().map_err(|e| e.to_string())?;
        self.reload_pending();
        Ok(())
    }

    pub fn adopt(&mut self, slot: Arc<Slot>) {
        self.active = Some(slot);
        self.recovered = true;
        self.reload_pending();
    }

    pub fn dir(&self) -> Option<PathBuf> {
        self.base.clone()
    }

    pub fn reload_pending(&mut self) {
        self.pending = self.base.as_deref().and_then(find_pending);
        self.confirmation = false;
    }

    pub fn invalidate(&mut self) {
        self.seen = None;
    }

    pub fn clear_work(&mut self, revision: u64) {
        if let Some(slot) = self.active.take() {
            if let Err(error) = slot.retire() {
                self.warning = Some(format!("無法清除自動儲存副本（{error}）"));
            }
        }
        self.seen = Some(revision);
    }

    pub fn save_now(&mut self, project: &Project, revision: u64) -> Result<(), String> {
        let Some(slot) = self.collect(project, revision) else {
            self.invalidate();
            return Err(self
                .warning
                .clone()
                .unwrap_or_else(|| "無法建立本機進度副本".into()));
        };
        if let Err(e) = slot.write(project, revision) {
            self.invalidate();
            return Err(e);
        }
        self.warning = None;
        Ok(())
    }

    fn collect(&mut self, project: &Project, revision: u64) -> Option<Arc<Slot>> {
        if self.seen == Some(revision) || project.cues.is_empty() {
            return None;
        }
        let base = self.base.as_ref()?;
        self.seen = Some(revision);
        if self.active.is_none() {
            match Slot::create(base) {
                Ok(slot) => self.active = Some(Arc::new(slot)),
                Err(error) => {
                    self.warning = Some(format!("無法自動儲存，請手動儲存進度（{error}）"))
                }
            }
        }
        self.active.clone()
    }

    pub fn clean_expired(&mut self) -> usize {
        let Some(base) = self.base.as_deref() else {
            return 0;
        };
        slots(base)
            .filter(|path| {
                if [SNAPSHOT, AUDIO_JOB]
                    .iter()
                    .any(|name| fs::symlink_metadata(path.join(name)).is_ok())
                    || !old(path)
                {
                    return false;
                }
                let Ok(slot) = Slot::open(path.clone()) else {
                    return false;
                };
                if [SNAPSHOT, AUDIO_JOB]
                    .iter()
                    .any(|name| fs::symlink_metadata(path.join(name)).is_ok())
                {
                    return false;
                }
                if let Ok(entries) = fs::read_dir(path) {
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        if name.to_string_lossy().starts_with("progress.subtrans-tmp-")
                            && old(&entry.path())
                            && entry.file_type().is_ok_and(|t| t.is_file())
                        {
                            let _ = fs::remove_file(entry.path());
                        }
                    }
                }
                slot.retire().is_ok()
            })
            .count()
    }
}

fn old(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.elapsed().ok())
        .is_some_and(|age| age.as_secs() >= 86_400)
}

fn slots(base: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(base)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let suffix = name.to_str()?.strip_prefix(SLOT)?;
            (suffix.len() == 6
                && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                && safe_directory(&entry.path()))
            .then(|| entry.path())
        })
}

fn find_pending(base: &Path) -> Option<Candidate> {
    let mut found = slots(base)
        .filter_map(|path| {
            let modified = [SNAPSHOT, AUDIO_JOB].iter().find_map(|name| {
                fs::symlink_metadata(path.join(name))
                    .ok()
                    .filter(|m| m.is_file() && !is_link(m))?
                    .modified()
                    .ok()
            })?;
            Some((modified, path))
        })
        .collect::<Vec<_>>();
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    found.into_iter().find_map(|(_, path)| {
        let slot = Slot::open(path.clone()).ok()?;
        if let Ok(Some(job)) = slot.audio_job() {
            let name = Path::new(&job.path).file_name()?.to_string_lossy();
            let description = format!("{name} · {}", job.label);
            return Some(Candidate {
                path,
                description,
                audio: true,
            });
        }
        let project = engine::load(&slot.snapshot_path()).ok()?;
        let name = project
            .original_path
            .as_ref()
            .and_then(|path| Path::new(path).file_name())
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| "字幕專案".into());
        let done = project
            .cues
            .iter()
            .filter(|cue| !cue.translation.trim().is_empty())
            .count();
        let locked = project.cues.iter().filter(|cue| cue.locked).count();
        let age = fs::metadata(slot.snapshot_path())
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| m.elapsed().ok())
            .map(|age| age.as_secs() / 60)
            .unwrap_or(0);
        Some(Candidate {
            path,
            audio: false,
            description: format!(
                "{name} · 已翻 {done}/{} 句 · 鎖定 {locked} 句 · {age} 分鐘前",
                project.cues.len()
            ),
        })
    })
}

impl Studio {
    pub(super) fn autosave(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if smoke_endpoint().is_some() && std::env::var_os("SUBTRANS_RECOVERY_SMOKE").is_none() {
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let Ok(snapshot) = this.update(cx, |this, cx| {
                if this.no_file {
                    return None;
                }
                let snapshot = this.recovery.collect(&this.project, this.revision);
                if this.recovery.warning.is_some() {
                    cx.notify();
                }
                snapshot.map(|slot| (slot, this.project.clone(), this.revision))
            }) else {
                break;
            };
            let Some((slot, project, revision)) = snapshot else {
                continue;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let result = slot.write(&project, revision);
                    (slot, result)
                })
                .await;
            if this
                .update(cx, |this, cx| {
                    if this
                        .recovery
                        .active
                        .as_ref()
                        .is_some_and(|slot| Arc::ptr_eq(slot, &result.0))
                        && this.revision == revision
                    {
                        this.recovery.warning = result.1.err().map(|error| {
                            format!("自動儲存失敗，上一份副本已保留。請手動儲存進度（{error}）")
                        });
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    pub(super) fn recovery_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let candidate = self.recovery.pending.as_ref()?;
        let button = |id, label| {
            div()
                .id(id)
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .bg(rgb(0xffe7cd))
                .child(label)
        };
        Some(
            div()
                .rounded_lg()
                .border_1()
                .border_color(rgb(0xead9c8))
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().child(if candidate.audio {
                    "上次的語音辨識尚未完成"
                } else {
                    "找到上次的自動儲存"
                }))
                .child(div().text_xs().child(candidate.description.clone()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .when(self.recovery.confirmation, |row| {
                            row.child(button("recovery_confirm", "確認放棄進度").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.status = this
                                        .recovery
                                        .discard()
                                        .err()
                                        .unwrap_or_else(|| "已放棄救援副本".into());
                                    this.recovery.confirmation = false;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                button("recovery_keep", "取消").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.recovery.confirmation = false;
                                        cx.notify();
                                    },
                                )),
                            )
                        })
                        .when(!self.recovery.confirmation, |row| {
                            row.child(
                                button(
                                    "recovery_open",
                                    if candidate.audio {
                                        "重新辨識原音軌"
                                    } else {
                                        "救回進度"
                                    },
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.action("recover", cx);
                                    },
                                )),
                            )
                            .child(
                                button("recovery_discard", "放棄").on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.recovery.confirmation = true;
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_the_location_that_is_short() {
        assert!(compare_space(Path::new("model"), "模型碟", 2 * MIB, MIB).is_ok());
        let err = compare_space(Path::new("preview"), "暫存碟", MIB, 2 * MIB + 1).unwrap_err();
        assert_eq!(
            err,
            "暫存碟還缺約 2 MB（preview），請釋放空間或換位置後再試"
        );
    }

    #[test]
    fn active_copy_cannot_be_claimed_and_recovery_keeps_its_last_good_state() {
        let base = tempfile::tempdir().unwrap();
        let slot = Slot::create(base.path()).unwrap();
        let mut project = Project {
            cues: vec![subtitle_crew::model::Cue {
                id: 1,
                start_ms: 5,
                end_ms: 20,
                translation: "人工修改".into(),
                locked: true,
                version: 6,
                ..Default::default()
            }],
            ..Default::default()
        };
        project.settings.endpoint = "fixture-test-endpoint".into();
        slot.write(&project, 1).unwrap();
        assert!(find_pending(base.path()).is_none());
        project.cues[0].end_ms = 0;
        assert!(slot.write(&project, 1).is_err());
        drop(slot);
        let pending = find_pending(base.path()).unwrap();
        let mut state = State {
            base: Some(base.path().to_owned()),
            pending: Some(pending),
            ..Default::default()
        };
        let slot = state.claim().unwrap();
        let restored = engine::load(&slot.snapshot_path()).unwrap();
        assert!(restored.settings.endpoint.is_empty());
        assert_eq!(
            (restored.cues[0].locked, restored.cues[0].version),
            (true, 6)
        );
        assert_eq!(restored.cues[0].end_ms, 20);
        state.adopt(slot.clone());
        assert!(state.pending.is_none());
        state.clear_work(2);
        slot.write(&restored, 2).unwrap();
        assert!(!slot.snapshot_path().exists());
    }

    #[test]
    fn transcript_confirmation_survives_late_autosave_and_reload() {
        let base = tempfile::tempdir().unwrap();
        let mut state = State {
            base: Some(base.path().to_owned()),
            ..Default::default()
        };
        let mut p = Project {
            cues: vec![subtitle_crew::model::Cue {
                id: 1,
                original: "原始辨識".into(),
                end_ms: 1500,
                ..Default::default()
            }],
            ..Default::default()
        };
        let slot = state.collect(&p, 1).unwrap();
        let before = p.clone();
        let mut transcript = subtitle_crew::model::Transcript::new(&p.cues, &[Some(0.4)]);
        transcript.lines[0].confirmed = true;
        transcript.lines[0].text = "人工修正".into();
        p.transcript = Some(transcript);
        state.save_now(&p, 2).unwrap();
        slot.write(&before, 1).unwrap();
        let reload = engine::load(&slot.snapshot_path()).unwrap();
        assert_eq!(reload.cues[0].original, "原始辨識");
        let t = reload.transcript.unwrap();
        assert!(t.complete());
        assert_eq!(t.lines[0].text, "人工修正");
        p.transcript.as_mut().unwrap().lines.clear();
        assert!(state.save_now(&p, 3).is_err());
        assert!(engine::load(&slot.snapshot_path())
            .unwrap()
            .transcript
            .unwrap()
            .complete());
    }

    #[test]
    fn interrupted_audio_can_only_be_retried_with_the_same_file_and_track() {
        let base = tempfile::tempdir().unwrap();
        let video = base.path().join("video.mkv");
        fs::write(&video, b"synthetic track").unwrap();
        let mut track = video::Track {
            index: 2,
            label: "音軌 2 · English".into(),
            language: Some("eng".into()),
            default: false,
            forced: false,
            duration_ms: Some(7500),
        };
        let slot = record_audio(base.path(), &video, &track, true).unwrap();
        assert!(find_pending(base.path()).is_none());
        drop(slot);
        let candidate = find_pending(base.path()).unwrap();
        assert!(candidate.audio);
        assert!(candidate.description.contains("音軌 2"));
        let slot = Slot::open(candidate.path).unwrap();
        let job = slot.audio_job().unwrap().unwrap();
        assert!(job.matches(&video, &track));
        track.index = 1;
        assert!(!job.matches(&video, &track));
        track.index = 2;
        fs::write(&video, b"changed source").unwrap();
        assert!(!job.matches(&video, &track));
        slot.retire().unwrap();
        assert!(find_pending(base.path()).is_none());
    }

    #[test]
    fn every_output_keeps_an_existing_file_intact() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("test");
        write_output(&path, b"first").unwrap();
        assert!(write_output(&path, b"new")
            .unwrap_err()
            .contains("同名檔案"));
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 1);
    }
}
