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
use subtitle_crew::{model::Cue, srt};

const CANCELLED: &str = "已取消語音辨識";
const SPACE: &str = "無法寫入語音辨識檔案，請檢查磁碟空間和資料夾權限";
const DOWNLOAD: &str = "Cohere 模型下載或校驗失敗，請檢查網路和磁碟空間後重選音軌";
const GPU: &str = "正在用 NVIDIA GPU 辨識所選音軌";
const CPU: &str = "正在用 CPU 辨識所選音軌";
const CPU_FALLBACK: &str = "NVIDIA GPU 無法完成辨識，改用 CPU 重試";

fn cache_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")));
    let dir = base
        .filter(|p| p.is_absolute())
        .ok_or(SPACE)?
        .join("SubtitleCrew/asr/cohere-transcribe-2.0");
    fs::create_dir_all(&dir).map_err(|_| SPACE)?;
    Ok(dir)
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

fn recognizer(work: &Path, action: &str, language: &str) -> Result<Command, String> {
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
        (
            dependencies::command(root.join("runtime/python.exe")),
            root.join("scripts/cohere_asr.py"),
        )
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

fn run(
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
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CANCELLED.into());
        }
        let status = child.try_wait().map_err(|_| error)?;
        poll();
        if let Some(status) = status {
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

fn recognize(
    work: &Path,
    mut cli: Command,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
) -> Result<Vec<Cue>, String> {
    cli.current_dir(work);
    let device_file = work.join("asr-device.txt");
    let mut previous = None;
    run(
        &mut cli,
        cancel,
        "Cohere 語音辨識失敗，請確認記憶體充足及音軌可播放，或改用外掛 SRT",
        || {
            let Ok(device) = fs::read_to_string(&device_file) else {
                return;
            };
            let status = match device.trim() {
                "cuda" => GPU,
                "cpu" => CPU,
                "cpu-fallback" => CPU_FALLBACK,
                _ => return,
            };
            if previous != Some(status) {
                previous = Some(status);
                let _ = progress.send(status);
            }
        },
    )?;
    check(cancel)?;
    let text = fs::read_to_string(work.join("speech.srt")).map_err(|_| "語音辨識未產生字幕檔")?;
    let mut cues = srt::parse(&text).map_err(|_| "語音辨識產生的字幕格式有誤")?;
    for cue in &mut cues {
        cue.original = cue.original.trim().to_owned();
    }
    cues.retain(|cue| !cue.original.is_empty() && cue.end_ms > cue.start_ms);
    if cues.is_empty() {
        return Err("所選音軌未辨識出對白，請改選音軌或使用外掛 SRT".into());
    }
    Ok(cues)
}

pub fn transcribe(
    path: &Path,
    track: &video::Track,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
) -> Result<Vec<Cue>, String> {
    check(cancel)?;
    let cache = cache_dir()?;
    let work = tempfile::tempdir_in(&cache).map_err(|_| SPACE)?;
    let lock = File::create(cache.join("prepare.lock")).map_err(|_| SPACE)?;
    lock.try_lock()
        .map_err(|_| "另一個視窗正在準備語音模型，請稍後再試")?;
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
        || {},
    )?;
    drop(lock);
    let _ = progress.send("擷取所選音軌");
    let mut audio = video::audio_command(path, track, &work.path().join("audio.wav"))?;
    run(
        &mut audio,
        cancel,
        "無法擷取所選音軌，請檢查影片及暫存空間",
        || {},
    )?;
    let _ = progress.send("正在準備本機語音辨識");
    recognize(
        work.path(),
        recognizer(work.path(), "transcribe", language)?,
        cancel,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需先授權使用完整 Cohere 模型與合成語音"]
    fn cohere_synthetic_second_track() {
        let input = std::env::var_os("COHERE_SYNTHETIC_MOVIE").unwrap();
        let path = Path::new(&input);
        assert!(video::tracks(path).unwrap().is_empty());
        let tracks = video::audio_tracks(path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let cues = transcribe(path, &tracks[1], &AtomicBool::new(false), &tx).unwrap();
        let device = match rx.try_iter().last() {
            Some(GPU) => "cuda",
            Some(CPU | CPU_FALLBACK) => "cpu",
            progress => panic!("缺少辨識裝置進度，最後收到 {progress:?}"),
        };
        println!("Cohere 辨識裝置為 {device}");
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
        let simulate = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-ec", script, "mock"]);
            recognize(dir.path(), cmd, &cancel, &tx)
        };
        let cues =
            simulate(r#"printf '1\n00:00:01,200 --> 00:00:02,500\n Test \n\n' > speech.srt"#)
                .unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1200, 2500));
        assert_eq!(cues[0].original, "Test");
        assert!(cues[0].translation.is_empty());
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
}
