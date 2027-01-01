use crate::{dependencies, video};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};
use subtitle_crew::{final_review::fingerprint, model::Cue, srt};

pub(super) const CANCELLED: &str = "已取消語音辨識";
pub(super) const SPACE: &str = "無法寫入語音辨識檔案，請檢查磁碟空間和資料夾權限";
const DOWNLOAD: &str = "Cohere 模型下載或校驗失敗，請檢查網路和磁碟空間後重選音軌";
const PROBE: &str = "正在測試可用的 GPU";
const NVIDIA: &str = "正在用 NVIDIA GPU 辨識所選音軌";
const AMD: &str = "正在用 AMD GPU（ROCm）辨識所選音軌";
const CPU: &str = "沒有可用的 GPU，改用 CPU 辨識所選音軌";
const CPU_FALLBACK: &str = "GPU 無法完成辨識，改用 CPU 重試";
const LOW_VRAM: &str = "顯示卡記憶體不足，正在嘗試其他裝置";
pub const CPU_LOW_VRAM: &str = "顯示卡記憶體不足，已改用 CPU 辨識";
const AMD_RETRY: &str = "AMD GPU 無法完成辨識，正在切換辨識裝置";
const AMD_FALLBACK: &str = "AMD GPU 無法完成辨識，改用 CPU 重試";
const LIVE_FILE: &str = "asr-live.json";
const DEVICE_FILE: &str = "asr-device.txt";
const SRT_FILE: &str = "speech.srt";
const SCORE_FILE: &str = "speech.scores.json";
const SCORE_PART: &str = "speech.scores.json.part";
pub const EXTRACT: &str = "擷取所選音軌";
pub const PREPARE_SPEECH: &str = "正在準備本機語音辨識";

pub fn device_name(label: &str) -> Option<&'static str> {
    match label {
        NVIDIA => Some("NVIDIA GPU"),
        AMD => Some("AMD GPU"),
        CPU => Some("CPU"),
        CPU_FALLBACK => Some("GPU 失敗後改用 CPU"),
        CPU_LOW_VRAM => Some("CPU（顯示卡記憶體不足）"),
        AMD_FALLBACK => Some("AMD GPU 失敗後改用 CPU"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(tag = "stage", rename_all = "lowercase")]
pub enum Live {
    Download {
        done: u64,
        total: u64,
    },
    Extract {
        done: u64,
        total: u64,
    },
    Speech {
        done: u64,
        total: u64,
        cues: usize,
        latest: String,
    },
}

fn live_updates<'a>(work: &Path, live: &'a Sender<Live>, speech: bool) -> impl FnMut() + 'a {
    let path = work.join(LIVE_FILE);
    let mut previous = None;
    move || {
        let Ok(bytes) = fs::read(&path) else {
            return;
        };
        let Ok(update) = serde_json::from_slice::<Live>(&bytes) else {
            return;
        };
        let valid = match &update {
            Live::Download { done, total } => !speech && *total > 0 && done <= total,
            Live::Speech { done, total, .. } => speech && *total > 0 && done <= total,
            Live::Extract { .. } => false,
        };
        if valid && previous.as_ref() != Some(&update) {
            previous = Some(update.clone());
            let _ = live.send(update);
        }
    }
}

pub(super) fn cache_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")));
    let base = base.filter(|p| p.is_absolute()).ok_or(SPACE)?;
    fs::create_dir_all(&base).map_err(|_| SPACE)?;
    let mut dir = base.canonicalize().map_err(|_| SPACE)?;
    for name in ["SubtitleCrew", "asr", "cohere-transcribe-2.0"] {
        dir.push(name);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(SPACE.into()),
        }
        let info = fs::symlink_metadata(&dir).map_err(|_| SPACE)?;
        if !info.is_dir() || is_link(&info) {
            return Err(SPACE.into());
        }
    }
    Ok(dir)
}

fn is_link(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        info.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    info.is_symlink()
}

pub(super) struct ModelLock(File);

impl Drop for ModelLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) fn lock_cache(cache: &Path) -> Result<ModelLock, String> {
    let path = cache.join("prepare.lock");
    match fs::symlink_metadata(&path) {
        Ok(info) if info.is_file() && !is_link(&info) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err(SPACE.into()),
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|_| SPACE)?;
    lock.try_lock()
        .map_err(|_| "另一個視窗正在下載或使用語音模型，請稍後再試")?;
    Ok(ModelLock(lock))
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

pub(super) fn recognizer(work: &Path, action: &str, language: &str) -> Result<Command, String> {
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        let mut cmd = dependencies::command("cohere-test-cli");
        cmd.current_dir(work).args([action, language]);
        return Ok(cmd);
    }
    #[cfg(windows)]
    let (mut cmd, script) = {
        let exe = std::env::current_exe().map_err(|_| SPACE)?;
        let root = exe.parent().ok_or(SPACE)?;
        let cmd = if matches!(action, "transcribe-gpu" | "probe-rocm") {
            let runtime = root.join("runtime");
            let runtime_bin = runtime.join("Library").join("bin");
            let amd = root.join("amd");
            let inherited = std::env::var_os("PATH").unwrap_or_default();
            let paths = std::iter::once(amd.clone()).chain(
                std::env::split_paths(&inherited)
                    .filter(|path| path != &runtime && path != &runtime_bin),
            );
            let mut cmd = dependencies::command(amd.join("python.exe"));
            cmd.env("PATH", std::env::join_paths(paths).map_err(|_| SPACE)?)
                .env("ROCM_SDK_TARGET_FAMILY", "custom");
            cmd
        } else {
            dependencies::command(root.join("runtime/python.exe"))
        };
        (cmd, root.join("scripts/cohere_asr.py"))
    };
    #[cfg(not(windows))]
    let (mut cmd, script) = {
        for (name, source) in [
            ("cohere_asr.py", include_str!("../scripts/cohere_asr.py")),
            (
                "cohere_infer.py",
                include_str!("../scripts/cohere_infer.py"),
            ),
            (
                "cohere-model.json",
                include_str!("../scripts/cohere-model.json"),
            ),
        ] {
            fs::write(work.join(name), source).map_err(|_| SPACE)?;
        }
        (dependencies::command("python3"), work.join("cohere_asr.py"))
    };
    cmd.current_dir(work)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(script)
        .arg(action)
        .arg(work.parent().ok_or(SPACE)?)
        .arg(language);
    Ok(cmd)
}

pub(super) fn run(
    cmd: &mut Command,
    cancel: &AtomicBool,
    error: &str,
    mut poll: impl FnMut(),
) -> Result<(), String> {
    check(cancel)?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error)?;
    #[cfg(test)]
    let timed = std::env::var_os("COHERE_SYNTHETIC_MOVIE").is_some()
        && cmd
            .get_args()
            .any(|arg| arg == "transcribe" || arg == "transcribe-gpu" || arg == "transcribe-cpu");
    #[cfg(test)]
    let started = timed.then(|| {
        eprintln!("ASR_PID {}", child.id());
        std::time::Instant::now()
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        let status = child.try_wait().map_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
            error
        })?;
        poll();
        if let Some(status) = status {
            #[cfg(test)]
            if let Some(started) = started {
                eprintln!("ASR_MS {}", started.elapsed().as_millis());
            }
            if status.code() == Some(2) {
                return Err("找不到 Cohere 辨識套件，請重新安裝語音工具".into());
            }
            return if status.success() {
                Ok(())
            } else {
                Err(error.into())
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn recognition_attempt(
    work: &Path,
    mut cli: Command,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
    live: &Sender<Live>,
    cpu_fallback: Option<&'static str>,
) -> (Result<(), String>, Option<&'static str>) {
    cli.current_dir(work);
    let device_file = work.join(DEVICE_FILE);
    let mut previous = None;
    let mut poll_live = live_updates(work, live, true);
    let result = run(
        &mut cli,
        cancel,
        "Cohere 語音辨識失敗，請確認記憶體充足及音軌可播放，或改用外掛 SRT",
        || {
            poll_live();
            let Ok(device) = fs::read_to_string(&device_file) else {
                return;
            };
            let status = match device.trim() {
                "probe" => PROBE,
                "cuda" => NVIDIA,
                "rocm" => AMD,
                "low-vram" => LOW_VRAM,
                // AMD 和後續裝置的失敗原因不同時，不能只歸因於顯存。
                "cpu-low-vram" if cpu_fallback == Some(AMD_FALLBACK) => CPU_FALLBACK,
                "cpu-low-vram" => CPU_LOW_VRAM,
                "cpu" => cpu_fallback.unwrap_or(CPU),
                "cpu-fallback" if cpu_fallback == Some(CPU_LOW_VRAM) => CPU_FALLBACK,
                "cpu-fallback" => cpu_fallback.unwrap_or(CPU_FALLBACK),
                _ => return,
            };
            if previous != Some(status) {
                previous = Some(status);
                let _ = progress.send(status);
            }
        },
    );
    (result, previous)
}

fn reset_recognition(work: &Path, live: &Sender<Live>) -> Result<bool, String> {
    let total =
        fs::read(work.join(LIVE_FILE)).ok().and_then(|bytes| {
            match serde_json::from_slice::<Live>(&bytes) {
                Ok(Live::Speech { total, .. }) if total > 0 => Some(total),
                _ => None,
            }
        });
    if let Some(total) = total {
        let _ = live.send(Live::Speech {
            done: 0,
            total,
            cues: 0,
            latest: String::new(),
        });
    }
    for name in [
        SRT_FILE,
        "speech.srt.part",
        DEVICE_FILE,
        LIVE_FILE,
        "asr-live.tmp",
    ] {
        match fs::remove_file(work.join(name)) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(SPACE.into()),
        }
    }
    let _ = fs::remove_file(work.join(SCORE_PART));
    match fs::remove_file(work.join(SCORE_FILE)) {
        Ok(()) => Ok(true),
        Err(error) => Ok(error.kind() == std::io::ErrorKind::NotFound),
    }
}

pub type RecognizedSpeech = (Vec<Cue>, Vec<Option<f32>>);

fn recognize(
    work: &Path,
    cli: Command,
    amd: Option<Command>,
    cpu: impl FnOnce() -> Result<Command, String>,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
    live: &Sender<Live>,
) -> Result<RecognizedSpeech, String> {
    let mut fallback = None;
    let mut fresh_scores = true;
    if let Some(amd) = amd {
        let (result, device) = recognition_attempt(work, amd, cancel, progress, live, None);
        check(cancel)?;
        if result.is_ok() {
            return recognized_cues(work, fresh_scores);
        }
        fresh_scores = reset_recognition(work, live)?;
        if device == Some(LOW_VRAM) {
            fallback = Some(CPU_LOW_VRAM);
        } else {
            let _ = progress.send(AMD_RETRY);
            fallback = Some(AMD_FALLBACK);
        }
    }
    let (result, device) = recognition_attempt(work, cli, cancel, progress, live, fallback);
    check(cancel)?;
    if result.is_err() && matches!(device, Some(PROBE | NVIDIA | AMD)) {
        fresh_scores = reset_recognition(work, live)?;
        let fallback = if device == Some(AMD) {
            AMD_FALLBACK
        } else {
            CPU_FALLBACK
        };
        recognition_attempt(work, cpu()?, cancel, progress, live, Some(fallback)).0?;
    } else {
        result?;
    }
    check(cancel)?;
    recognized_cues(work, fresh_scores)
}

fn read_scores(work: &Path, text: &str, cues: &[Cue]) -> Option<Vec<Option<f32>>> {
    #[derive(serde::Deserialize)]
    struct Sidecar {
        srt_sha256: String,
        scores: Vec<(usize, Option<f64>)>,
    }
    let data = fs::read(work.join(SCORE_FILE)).ok()?;
    let sidecar: Sidecar = serde_json::from_slice(&data).ok()?;
    if sidecar.srt_sha256 != fingerprint(text.as_bytes())
        || sidecar.scores.len() != cues.len()
        || sidecar.scores.iter().zip(cues).any(|((id, score), cue)| {
            *id != cue.id || score.is_some_and(|value| !(0.0..=1.0).contains(&value))
        })
    {
        return None;
    }
    Some(
        sidecar
            .scores
            .into_iter()
            .map(|(_, score)| score.map(|value| value as f32))
            .collect(),
    )
}

fn recognized_cues(work: &Path, fresh_scores: bool) -> Result<RecognizedSpeech, String> {
    let text = fs::read_to_string(work.join(SRT_FILE)).map_err(|_| "語音辨識未產生字幕檔")?;
    let cues = srt::parse(&text).map_err(|_| "語音辨識產生的字幕格式有誤")?;
    let scores = fresh_scores
        .then(|| read_scores(work, &text, &cues))
        .flatten()
        .unwrap_or_else(|| vec![None; cues.len()]);
    let (cues, scores): RecognizedSpeech = cues
        .into_iter()
        .zip(scores)
        .filter_map(|(mut cue, score)| {
            cue.original = cue.original.trim().to_owned();
            (!cue.original.is_empty() && cue.end_ms > cue.start_ms).then_some((cue, score))
        })
        .unzip();
    if cues.is_empty() {
        return Err("所選音軌未辨識出對白，請改選音軌或使用外掛 SRT".into());
    }
    Ok((cues, scores))
}

const ASR_JOB: &str = "subtitle-crew-asr-";

fn check_asr_space(cache: &Path, duration_ms: Option<u64>) -> Result<(), String> {
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        return Ok(());
    }

    #[derive(serde::Deserialize)]
    struct FileSize {
        path: String,
        size: u64,
    }
    #[derive(serde::Deserialize)]
    struct Manifest {
        files: Vec<FileSize>,
    }
    let manifest: Manifest = serde_json::from_str(include_str!("../scripts/cohere-model.json"))
        .expect("valid pinned model manifest");
    let size_at = |file: &Path| {
        fs::symlink_metadata(file)
            .ok()
            .filter(|m| m.is_file() && !is_link(m))
            .map_or(0, |m| m.len())
    };
    let remaining = manifest
        .files
        .iter()
        .map(|file| {
            let path = cache.join(&file.path);
            if size_at(&path) == file.size {
                0
            } else {
                let partial = cache.join(format!("{}.part", file.path));
                let received = size_at(&partial);
                if received < file.size {
                    file.size - received
                } else {
                    file.size
                }
            }
        })
        .sum::<u64>();
    let audio_bytes = duration_ms.unwrap_or_default().saturating_mul(32);
    crate::recovery::check_space(
        cache,
        "模型與音訊暫存",
        remaining
            .saturating_add(audio_bytes)
            .saturating_add(1024 * 1024),
    )
}

fn remove_audio_work(path: &Path) -> std::io::Result<()> {
    const FILES: &[&str] = &[
        "cohere_asr.py",
        "cohere_infer.py",
        "cohere-model.json",
        "audio.wav",
        SRT_FILE,
        "speech.srt.part",
        SCORE_FILE,
        SCORE_PART,
        DEVICE_FILE,
        LIVE_FILE,
        "asr-live.tmp",
    ];
    let files = fs::read_dir(path)?
        .map(|entry| {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if !entry
                .file_name()
                .to_str()
                .is_some_and(|name| FILES.contains(&name))
                || !metadata.is_file()
                || is_link(&metadata)
            {
                return Err(std::io::Error::other("invalid audio temporary file"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.nlink() != 1 {
                    return Err(std::io::Error::other("linked audio temporary file"));
                }
            }
            Ok(entry.path())
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    for file in files {
        fs::remove_file(file)?;
    }
    fs::remove_dir(path)
}

pub(super) fn clean_expired_audio() -> usize {
    let Ok(cache) = cache_dir() else {
        return 0;
    };
    let Ok(_lock) = lock_cache(&cache) else {
        return 0;
    };
    fs::read_dir(cache)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix(ASR_JOB)) else {
                return false;
            };
            if suffix.len() != 6 || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return false;
            }
            let path = entry.path();
            if !fs::symlink_metadata(&path).is_ok_and(|m| {
                m.is_dir()
                    && !is_link(&m)
                    && m.modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age.as_secs() > 7 * 86_400)
            }) {
                return false;
            }
            remove_audio_work(&path).is_ok()
        })
        .count()
}

pub fn transcribe(
    path: &Path,
    track: &video::Track,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
    live: &Sender<Live>,
) -> Result<RecognizedSpeech, String> {
    check(cancel)?;
    let cache = cache_dir()?;
    let _lock = lock_cache(&cache)?;
    check_asr_space(&cache, track.duration_ms)?;
    let work = tempfile::Builder::new()
        .prefix(ASR_JOB)
        .tempdir_in(&cache)
        .map_err(|_| SPACE)?;
    let language = track.language.as_deref().unwrap_or_default();
    let _ = progress.send(if cache.join("model.safetensors").exists() {
        "校驗本機 Cohere Transcribe 2 模型"
    } else {
        "下載並校驗 Cohere Transcribe 2 模型（約 4.3 GB）"
    });
    run(
        &mut recognizer(work.path(), "prepare", language)?,
        cancel,
        DOWNLOAD,
        live_updates(work.path(), live, false),
    )?;
    let _ = progress.send(EXTRACT);
    let wav = work.path().join("audio.wav");
    let mut audio = video::audio_command(path, track, &wav)?;
    let total = track.duration_ms.unwrap_or_default();
    let _ = live.send(Live::Extract { done: 0, total });
    let mut data_start = None;
    let mut previous = 0;
    run(
        &mut audio,
        cancel,
        "無法擷取所選音軌，請檢查影片及暫存空間",
        || {
            if let Some(done) = video::extracted_audio_ms(&wav, &mut data_start) {
                if done > previous {
                    previous = done;
                    let _ = live.send(Live::Extract { done, total });
                }
            }
        },
    )?;
    let _ = progress.send(PREPARE_SPEECH);
    #[cfg(windows)]
    let amd = {
        let exe = std::env::current_exe().map_err(|_| SPACE)?;
        let root = exe.parent().ok_or(SPACE)?;
        root.join("amd/ready")
            .is_file()
            .then(|| recognizer(work.path(), "transcribe-gpu", language))
            .transpose()?
    };
    #[cfg(not(windows))]
    let amd = None;
    recognize(
        work.path(),
        recognizer(work.path(), "transcribe", language)?,
        amd,
        || recognizer(work.path(), "transcribe-cpu", language),
        cancel,
        progress,
        live,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn shell(script: &str) -> Command {
        let mut cmd = Command::new("sh");
        cmd.args(["-ec", script, "mock"]);
        cmd
    }

    #[test]
    #[ignore = "需先授權使用完整 Cohere 模型與合成語音"]
    fn cohere_synthetic_second_track() {
        let input = std::env::var_os("COHERE_SYNTHETIC_MOVIE").unwrap();
        let path = Path::new(&input);
        assert!(video::tracks(path).unwrap().is_empty());
        let tracks = video::audio_tracks(path, &AtomicBool::new(false)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, live_rx) = std::sync::mpsc::channel();
        let (cues, scores) =
            transcribe(path, &tracks[1], &AtomicBool::new(false), &tx, &live).unwrap();
        assert_eq!(scores.len(), cues.len());
        assert!(scores.iter().all(Option::is_some));
        let updates: Vec<_> = live_rx.try_iter().collect();
        assert!(updates
            .iter()
            .any(|update| matches!(update, Live::Extract { done: 0, .. })));
        assert!(updates
            .iter()
            .any(|update| matches!(update, Live::Extract { done, .. } if *done > 0)));
        let Some(Live::Speech {
            done,
            total,
            cues: count,
            latest,
        }) = updates.last()
        else {
            panic!("缺少最後一筆辨識進度");
        };
        assert_eq!(done, total);
        assert!(*count > 0 && !latest.trim().is_empty());
        let final_progress = rx.try_iter().last();
        let device = match final_progress {
            Some(NVIDIA) => "cuda",
            Some(AMD) => "rocm",
            Some(CPU | CPU_FALLBACK | AMD_FALLBACK | CPU_LOW_VRAM) => "cpu",
            progress => panic!("缺少辨識裝置進度，最後收到 {progress:?}"),
        };
        println!("Cohere 辨識裝置為 {device}");
        let reason = match final_progress {
            Some(CPU_LOW_VRAM) => "low-vram",
            Some(CPU_FALLBACK | AMD_FALLBACK) => "gpu-error",
            Some(CPU) => "no-gpu",
            _ => "none",
        };
        println!("ASR_REASON {reason}");
        if std::env::var("COHERE_EXPECT_FALLBACK").as_deref() == Ok("1") {
            assert!(
                matches!(
                    final_progress,
                    Some(CPU_FALLBACK | AMD_FALLBACK | CPU_LOW_VRAM)
                ),
                "本次使用 CPU，但沒有觀察到 GPU 失敗後重試",
            );
        }
        if let Ok(expected) = std::env::var("COHERE_EXPECT_DEVICE") {
            assert_eq!(device, expected);
        }
        let text = srt::export(&cues, false).to_lowercase();
        assert!(
            text.contains("train") && text.contains("water") && !text.contains("orange"),
            "{text}"
        );
        assert!(
            cues[0].start_ms >= 500 && cues.last().unwrap().end_ms > 4000,
            "{text}"
        );
        println!("{text}");
    }

    #[cfg(unix)]
    #[test]
    fn local_recognizer_preserves_srt_times_and_rejects_empty_or_failed_results() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, _live_rx) = std::sync::mpsc::channel();
        let simulate = |script: &str| {
            recognize(
                dir.path(),
                shell(script),
                None,
                || panic!("未進入 GPU"),
                &cancel,
                &tx,
                &live,
            )
        };
        let (cues, scores) =
            simulate(r#"printf '1\n00:00:01,200 --> 00:00:02,500\n Test \n\n' > speech.srt"#)
                .unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1200, 2500));
        assert_eq!(cues[0].original, "Test");
        assert!(cues[0].translation.is_empty());
        assert_eq!(scores, [None]);
        assert!(simulate("exit 1").is_err());
        assert!(simulate(": >speech.srt").is_err());
        assert!(simulate("echo invalid >speech.srt").is_err());
        assert!(simulate("echo invalid >asr-device.txt").is_err());
        assert!(rx.try_iter().next().is_none());
        assert!(simulate("echo cpu-fallback >asr-device.txt; sleep 0.35").is_err());
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [CPU_FALLBACK]);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(simulate("exec sleep 10").unwrap_err(), CANCELLED);
        });
    }

    #[test]
    fn recognition_scores_match_srt_ids_order_and_hash_before_filtering() {
        let dir = tempfile::tempdir().unwrap();
        let srt = "1\n00:00:00,000 --> 00:00:01,000\nFirst.\n\n\
                   2\n00:00:01,000 --> 00:00:01,000\nZero duration.\n\n\
                   3\n00:00:01,000 --> 00:00:02,000\nThird.\n\n\
                   4\n00:00:02,000 --> 00:00:03,000\nFourth.\n\n";
        fs::write(dir.path().join(SRT_FILE), srt).unwrap();
        let hash = fingerprint(srt.as_bytes());
        use serde_json::json;
        let sidecar = |srt_sha256: &str, scores| {
            fs::write(
                dir.path().join(SCORE_FILE),
                json!({ "srt_sha256": srt_sha256, "scores": scores }).to_string(),
            )
            .unwrap();
        };
        sidecar(&hash, json!([[1, 0.25], [2, 0.1], [3, 0.75], [4, null]]));
        let (cues, scores) = recognized_cues(dir.path(), true).unwrap();
        assert_eq!(cues.iter().map(|cue| cue.id).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(scores, [Some(0.25), Some(0.75), None]);
        assert_eq!(recognized_cues(dir.path(), false).unwrap().1, [None; 3]);

        for (digest, scores) in [
            ("old", json!([[1, 0.25], [2, 0.1], [3, 0.75], [4, null]])),
            (hash.as_str(), json!([[1, 0.25], [3, 0.75]])),
            (
                hash.as_str(),
                json!([[1, 0.25], [3, 0.75], [2, 0.1], [4, null]]),
            ),
            (
                hash.as_str(),
                json!([[1, 0.25], [2, 0.1], [3, 1.75], [4, null]]),
            ),
            (
                hash.as_str(),
                json!([[1, 0.25], [2, 0.1], [3, -0.75], [4, null]]),
            ),
            (
                hash.as_str(),
                json!([[1, 0.25], [2, 0.1], [3, "0.75"], [4, null]]),
            ),
        ] {
            sidecar(digest, scores);
            assert_eq!(recognized_cues(dir.path(), true).unwrap().1, [None; 3]);
        }
        fs::write(dir.path().join(SCORE_FILE), b"{").unwrap();
        assert_eq!(recognized_cues(dir.path(), true).unwrap().1, [None; 3]);
    }

    #[cfg(unix)]
    #[test]
    fn low_vram_waits_for_the_actual_device_after_amd_retry() {
        for (first, device, interim, expected) in [
            ("low-vram", "cuda", vec![LOW_VRAM], NVIDIA),
            ("low-vram", "cpu", vec![LOW_VRAM], CPU_LOW_VRAM),
            ("low-vram", "cpu-fallback", vec![LOW_VRAM], CPU_FALLBACK),
            ("rocm", "cpu-low-vram", vec![AMD, AMD_RETRY], CPU_FALLBACK),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let (live, _) = std::sync::mpsc::channel();
            recognize(
                dir.path(),
                shell(&format!(
                    r#"echo {device} >asr-device.txt
                    printf '1\n00:00:00,000 --> 00:00:01,000\nTest\n\n' >speech.srt"#
                )),
                Some(shell(&format!("echo {first} >asr-device.txt; exit 1"))),
                || panic!("不應再次重試"),
                &AtomicBool::new(false),
                &tx,
                &live,
            )
            .unwrap();
            let mut events = rx.try_iter().collect::<Vec<_>>();
            assert_eq!(events.pop(), Some(expected));
            assert_eq!(events, interim);
        }
        assert_eq!(device_name(LOW_VRAM), None);
        assert_eq!(device_name(CPU_LOW_VRAM), Some("CPU（顯示卡記憶體不足）"));
    }

    #[cfg(unix)]
    #[test]
    fn amd_native_failure_restarts_with_clean_files_and_reports_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, live_rx) = std::sync::mpsc::channel();
        let amd = shell(
            r#"
            echo rocm > asr-device.txt
            echo old > speech.srt
            echo part > speech.srt.part
            echo old > speech.scores.json
            echo part > speech.scores.json.part
            printf '{"stage":"speech","done":500,"total":2000,"cues":1,"latest":"old"}' > asr-live.json
            echo part > asr-live.tmp
            kill -KILL $$
        "#,
        );
        let base = shell(
            r#"
            for name in asr-device.txt asr-live.json asr-live.tmp speech.srt speech.srt.part speech.scores.json speech.scores.json.part; do
                test ! -e "$name"
            done
            echo cpu > asr-device.txt
            printf '1\n00:00:01,200 --> 00:00:02,500\n fresh \n\n' > speech.srt
        "#,
        );
        let (cues, scores) = recognize(
            dir.path(),
            base,
            Some(amd),
            || panic!("已使用 CPU"),
            &AtomicBool::new(false),
            &tx,
            &live,
        )
        .unwrap();
        assert_eq!(cues[0].original, "fresh");
        assert_eq!(scores, [None]);
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [AMD, AMD_RETRY, AMD_FALLBACK]
        );
        assert_eq!(
            live_rx.try_iter().last(),
            Some(Live::Speech {
                done: 0,
                total: 2000,
                cues: 0,
                latest: String::new()
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn retries_native_gpu_failure_once_with_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, _) = std::sync::mpsc::channel();
        let (cues, scores) = recognize(
            dir.path(), shell("echo probe > asr-device.txt; kill -KILL $$"), None,
            || Ok(shell(r#"echo cpu > asr-device.txt; printf '1\n00:00:00,000 --> 00:00:01,000\n Hello \n\n' > speech.srt"#)),
            &AtomicBool::new(false), &tx, &live,
        ).unwrap();
        assert_eq!(cues[0].original, "Hello");
        assert_eq!(scores, [None]);
        assert_eq!(rx.try_iter().next(), Some(PROBE));
        assert_eq!(rx.try_iter().last(), Some(CPU_FALLBACK));
    }

    #[cfg(unix)]
    #[test]
    fn amd_no_dialogue_or_cancel_does_not_retry() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (live, _) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);
        let run = |script| {
            recognize(
                dir.path(),
                shell("echo cpu > asr-device.txt; exit 1"),
                Some(shell(script)),
                || panic!("不應重試"),
                &cancel,
                &tx,
                &live,
            )
        };
        assert!(run("echo rocm > asr-device.txt; : > speech.srt")
            .unwrap_err()
            .contains("未辨識出對白"));
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [AMD]);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(
                run("echo rocm > asr-device.txt; exec sleep 10").unwrap_err(),
                CANCELLED
            );
        });
        assert!(rx.try_iter().all(|label| label == AMD));
    }

    #[test]
    fn cleanup_validates_all_entries_before_removing_audio_files() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        fs::create_dir(&work).unwrap();
        let wav = work.join("audio.wav");
        let unrelated = work.join("notes.txt");
        fs::write(&wav, b"synthetic").unwrap();
        fs::write(&unrelated, b"personal").unwrap();
        assert!(remove_audio_work(&work).is_err());
        assert_eq!(fs::read(&unrelated).unwrap(), b"personal");
        assert_eq!(fs::read(&wav).unwrap(), b"synthetic");
        fs::remove_file(unrelated).unwrap();
        #[cfg(unix)]
        {
            let link = work.join("speech.srt");
            std::os::unix::fs::symlink(&wav, &link).unwrap();
            assert!(remove_audio_work(&work).is_err());
            assert_eq!(fs::read(&wav).unwrap(), b"synthetic");
            fs::remove_file(&link).unwrap();
            fs::hard_link(&wav, &link).unwrap();
            assert!(remove_audio_work(&work).is_err());
            fs::remove_file(&link).unwrap();
        }
        remove_audio_work(&work).unwrap();
        assert!(!work.exists());
    }

    #[test]
    fn model_cache_mutation_waits_until_recognition_releases_lock() {
        let cache = tempfile::tempdir().unwrap();
        let lock = lock_cache(cache.path()).unwrap();
        assert!(lock_cache(cache.path()).is_err());
        drop(lock);
        assert!(lock_cache(cache.path()).is_ok());
    }

    #[test]
    fn live_updates_follow_current_stage_and_ignore_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("asr-live.json");
        let (live, rx) = std::sync::mpsc::channel();
        let mut poll_download = live_updates(dir.path(), &live, false);
        let mut poll_speech = live_updates(dir.path(), &live, true);
        for data in [
            "{",
            r#"{"stage":"other","done":1,"total":2}"#,
            r#"{"stage":"extract","done":1,"total":2}"#,
            r#"{"stage":"download","done":11,"total":10}"#,
        ] {
            fs::write(&path, data).unwrap();
            poll_download();
        }
        assert!(rx.try_iter().next().is_none());
        fs::write(&path, r#"{"stage":"download","done":9,"total":10}"#).unwrap();
        poll_download();
        poll_download();
        poll_speech();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [Live::Download { done: 9, total: 10 }]
        );
        fs::write(
            &path,
            r#"{"stage":"speech","done":500,"total":2000,"cues":1,"latest":"測試字幕"}"#,
        )
        .unwrap();
        poll_download();
        poll_speech();
        poll_speech();
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [Live::Speech {
                done: 500,
                total: 2000,
                cues: 1,
                latest: "測試字幕".into()
            }]
        );
    }
}
