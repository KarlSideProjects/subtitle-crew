use crate::{dependencies, video};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};
use subtitle_crew::{model::Cue, srt};

const MODEL: &str = "ggml-base.bin";
const URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin";
const SIZE: u64 = 147_951_465;
const HASH: &str = "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";
const CANCELLED: &str = "已取消語音辨識";
const SPACE: &str = "無法寫入語音辨識檔案，請檢查磁碟空間和資料夾權限";
const DOWNLOAD: &str = "Whisper 模型下載失敗，請檢查網路後重新選擇音軌";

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
        .join("SubtitleCrew/asr");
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

fn verified(
    mut src: impl Read,
    mut dst: impl Write,
    size: u64,
    hash: &str,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let mut left = size;
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        check(cancel)?;
        let n = src.read(&mut buf).map_err(|_| DOWNLOAD)?;
        if n == 0 {
            break;
        }
        let Some(rest) = left.checked_sub(n as u64) else {
            return Ok(false);
        };
        left = rest;
        sha.update(&buf[..n]);
        dst.write_all(&buf[..n]).map_err(|_| SPACE)?;
    }
    Ok(left == 0
        && sha
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            == hash)
}

fn ensure_model(
    cache: &Path,
    work: &Path,
    cancel: &AtomicBool,
    progress: &Sender<&'static str>,
) -> Result<(), String> {
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        return Ok(());
    }
    let model = cache.join(MODEL);
    let _ = progress.send("檢查本機語音模型");
    if let Ok(file) = File::open(&model) {
        if verified(file, std::io::sink(), SIZE, HASH, cancel)? {
            return Ok(());
        }
    }
    let _ = progress.send("下載 Whisper 多語模型（約 148 MB）");
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(1200))
        .build()
        .and_then(|c| c.get(URL).send())
        .and_then(|r| r.error_for_status())
        .map_err(|_| DOWNLOAD)?;
    let part = work.join("model.part");
    if !verified(
        response,
        File::create(&part).map_err(|_| SPACE)?,
        SIZE,
        HASH,
        cancel,
    )? {
        return Err("語音模型校驗失敗，請重新選擇音軌下載".into());
    }
    check(cancel)?;
    fs::rename(part, model).map_err(|_| SPACE.to_owned())
}

fn run(cmd: &mut Command, cancel: &AtomicBool, error: &str) -> Result<(), String> {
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
        if let Some(status) = child.try_wait().map_err(|_| error)? {
            return if status.success() {
                Ok(())
            } else {
                Err(error.into())
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn recognize(work: &Path, mut cli: Command, cancel: &AtomicBool) -> Result<Vec<Cue>, String> {
    // Relative ASCII names also work with narrow Windows builds of whisper-cli.
    cli.current_dir(work).args([
        "-m",
        "../ggml-base.bin",
        "-f",
        "audio.wav",
        "-l",
        "auto",
        "-ng",
        "-osrt",
        "-of",
        "speech",
    ]);
    run(
        &mut cli,
        cancel,
        "本機語音辨識失敗，請確認音軌可播放或改用外掛 SRT",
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
    run(
        dependencies::command("whisper-cli").arg("--help"),
        cancel,
        if cfg!(windows) {
            "找不到語音辨識工具，請重新執行新版 Install.cmd"
        } else {
            "請安裝 whisper.cpp 的 whisper-cli 後重新選擇音軌"
        },
    )?;
    ensure_model(&cache, work.path(), cancel, progress)?;
    let _ = progress.send("擷取所選音軌");
    let mut audio = video::audio_command(path, track, &work.path().join("audio.wav"))?;
    run(&mut audio, cancel, "無法擷取所選音軌，請檢查影片及暫存空間")?;
    let _ = progress.send("正在本機辨識所選音軌，產生原文字幕");
    recognize(work.path(), dependencies::command("whisper-cli"), cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_download_before_installing() {
        let cancel = AtomicBool::new(false);
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        for data in ["abc", "ab", "abd", "abcd"] {
            let mut written = Vec::new();
            let ok = verified(data.as_bytes(), &mut written, 3, hash, &cancel).unwrap();
            assert_eq!(ok, data == "abc");
            if ok {
                assert_eq!(written, b"abc");
            }
        }
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            verified(&b"abc"[..], std::io::sink(), 3, hash, &cancel).unwrap_err(),
            CANCELLED
        );
    }

    #[cfg(unix)]
    #[test]
    fn local_recognizer_preserves_srt_times_and_rejects_empty_or_failed_results() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let simulate = |script: &str| {
            let mut cmd = Command::new("sh");
            cmd.args(["-ec", script, "mock"]);
            recognize(dir.path(), cmd, &cancel)
        };
        let cues = simulate(
            r#"test "$*" = '-m ../ggml-base.bin -f audio.wav -l auto -ng -osrt -of speech'
printf '1\n00:00:01,200 --> 00:00:02,500\n Test \n\n' > speech.srt"#,
        )
        .unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1200, 2500));
        assert_eq!(cues[0].original, "Test");
        assert!(cues[0].translation.is_empty());
        assert!(simulate("exit 1").is_err());
        assert!(simulate(": >speech.srt").is_err());
        assert!(simulate("echo invalid >speech.srt").is_err());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                cancel.store(true, Ordering::Relaxed);
            });
            assert_eq!(simulate("exec sleep 10").unwrap_err(), CANCELLED);
        });
    }
}
