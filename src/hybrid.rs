use crate::{engine::TranslationConfig, model::Cue, srt};
#[cfg(unix)]
use std::os::unix::{fs::DirBuilderExt, process::CommandExt};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temporary_dir() -> Result<TempDir, String> {
    let base = std::env::temp_dir();
    for attempt in 0..100 {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "無法建立暫存目錄")?
            .as_nanos();
        let path = base.join(format!(
            "subtitle-crew-{}-{nonce}-{attempt}",
            std::process::id()
        ));
        #[cfg(unix)]
        let created = fs::DirBuilder::new().mode(0o700).create(&path);
        #[cfg(not(unix))]
        let created = fs::create_dir(&path);
        match created {
            Ok(()) => return Ok(TempDir(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("無法建立暫存目錄".into()),
        }
    }
    Err("無法建立暫存目錄".into())
}

fn validate_output(input: &[Cue], data: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(data).map_err(|_| "翻譯輸出不是 UTF-8")?;
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.contains('\0') {
        return Err("翻譯輸出格式錯誤".into());
    }
    let parsed = srt::parse(&normalized).map_err(|_| "翻譯輸出格式錯誤")?;
    if parsed.len() != input.len() {
        return Err("翻譯輸出數量不符".into());
    }
    let blocks: Vec<_> = normalized.trim_end_matches('\n').split("\n\n").collect();
    if blocks.len() != input.len() {
        return Err("翻譯輸出格式錯誤".into());
    }
    let mut translations = Vec::with_capacity(input.len());
    for (index, ((source, target), block)) in input.iter().zip(parsed).zip(blocks).enumerate() {
        let expected = Cue {
            id: index + 1,
            start_ms: source.start_ms,
            end_ms: source.end_ms,
            original: target.original.clone(),
            ..Default::default()
        };
        if target.id != expected.id
            || target.start_ms != expected.start_ms
            || target.end_ms != expected.end_ms
            || target.original.trim().is_empty()
            || block != srt::export(&[expected], false).trim_end_matches('\n')
        {
            return Err("翻譯輸出編號、時間或內容不符".into());
        }
        translations.push(target.original);
    }
    Ok(translations)
}

fn progress_line(line: &str, total: usize) -> Option<usize> {
    let (_, rest) = line.split_once("INFO: Translated batch ")?;
    let (batch, rest) = rest.split_once(": ")?;
    let (scene, batch) = batch.split_once('.')?;
    if scene.is_empty()
        || batch.is_empty()
        || !scene.bytes().all(|c| c.is_ascii_digit())
        || !batch.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let (counts, _) = rest.split_once(" lines")?;
    let (done, count) = counts.split_once('/')?;
    let (done, count) = (done.parse::<usize>().ok()?, count.parse::<usize>().ok()?);
    (count == total && done <= total).then_some(done)
}

fn record_line(line: &str, total: usize, completed: &mut bool, failed: &mut bool) -> Option<usize> {
    if line.starts_with("ERROR:") || line.starts_with("Traceback (most recent call last):") {
        *failed = true;
    }
    if line == format!("INFO: Translation status: completed ({total}/{total} lines translated)") {
        *completed = true;
    }
    progress_line(line, total)
}

pub const LOCAL_ENDPOINT: &str = "http://127.0.0.1:8080/v1/chat/completions";

pub fn command_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SUBTRANS_CMD") {
        return Some(path.into());
    }
    #[cfg(unix)]
    {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })?;
        Some(data.join("subtitle-crew/llm-subtrans/subtrans"))
    }
    #[cfg(not(unix))]
    None
}

/// Extract only the installed instruction section; this is not the complete runtime prompt.
pub fn instruction_excerpt() -> Option<String> {
    let path = fs::canonicalize(command_path()?)
        .ok()?
        .parent()?
        .join("instructions/instructions.txt");
    let content = fs::read_to_string(path).ok()?.replace("\r\n", "\n");
    let (_, suffix) = content.split_once("### instructions\n")?;
    let (body, _) = suffix.split_once("\n### ")?;
    let body = body.trim();
    let excerpt = body.split("\n\n").take(2).collect::<Vec<_>>().join("\n\n");
    (!excerpt.is_empty() && excerpt.len() <= 4096).then_some(excerpt)
}

pub fn available() -> bool {
    executable_path().is_some()
}

fn executable_path() -> Option<PathBuf> {
    command_path().filter(|path| {
        if !path.is_absolute() || !path.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            path.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(windows)]
        {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        }
    })
}

pub fn draft(
    cues: &[Cue],
    config: &TranslationConfig,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Result<Vec<String>, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("翻譯已取消".into());
    }
    if cues.is_empty() {
        return Ok(Vec::new());
    }
    if config.endpoint != LOCAL_ENDPOINT || !config.key.is_empty() {
        return Err("混合翻譯僅支援無憑證的本機服務".into());
    }
    let executable = executable_path().ok_or("未設定有效的 SUBTRANS_CMD")?;
    let dir = temporary_dir()?;
    let input = dir.0.join("input.srt");
    let output = dir.0.join("output.srt");
    let local: Vec<Cue> = cues
        .iter()
        .enumerate()
        .map(|(i, cue)| Cue {
            id: i + 1,
            original: crate::voice::source(&cue.original),
            ..cue.clone()
        })
        .collect();
    let input_text = srt::export(&local, false);
    if validate_output(&local, input_text.as_bytes()).is_err() {
        return Err("來源字幕格式錯誤".into());
    }
    fs::write(&input, input_text).map_err(|_| "無法建立暫存字幕")?;
    let mut cmd = Command::new(&executable);
    cmd.env_clear();
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin").env("LANG", "C.UTF-8");
    #[cfg(windows)]
    {
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        for key in ["SystemRoot", "WINDIR", "PATH"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        for key in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"] {
            cmd.env(key, &dir.0);
        }
    }
    cmd.current_dir(&dir.0)
        .env("HOME", &dir.0)
        .env("PYTHONUTF8", "1")
        .env("PYTHON_DOTENV_DISABLED", "true")
        .args([input.as_os_str(), "-o".as_ref(), output.as_os_str()])
        .args([
            "-s",
            "http://127.0.0.1:8080",
            "-e",
            "/v1/chat/completions",
            "--chat",
            "--systemmessages",
            "-m",
            &config.model,
            "--temperature",
            "0.2",
            "-l",
            "Traditional Chinese (Taiwan)",
            "--configpath",
        ])
        .arg(dir.0.join("config"))
        .arg("--project");
    if !config.terms.is_empty() {
        let mut terms = String::new();
        for term in &config.terms {
            if term.source.contains(['\n', '\r'])
                || term.preferred.contains(['\n', '\r'])
                || term.source.contains("::")
                || term.source.trim().is_empty()
                || term.preferred.trim().is_empty()
            {
                return Err("詞表格式錯誤".into());
            }
            terms.push_str(&format!("{}::{}\n", term.source, term.preferred));
        }
        let path = dir.0.join("terms.txt");
        fs::write(&path, terms).map_err(|_| "無法建立暫存詞表")?;
        cmd.arg("--terminology").arg(path);
    }
    if !config.instructions.trim().is_empty() {
        let original = fs::canonicalize(&executable)
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("instructions/instructions.txt")))
            .ok_or("找不到原版指示檔")?;
        let default = fs::read_to_string(original)
            .map_err(|_| "找不到原版指示檔")?
            .replace("\r\n", "\n");
        let (prefix, suffix) = default
            .split_once("### instructions\n")
            .ok_or("原版指示檔格式錯誤")?;
        let (body, tail) = suffix.split_once("\n### ").ok_or("原版指示檔格式錯誤")?;
        if config
            .instructions
            .lines()
            .any(|line| line.trim_start().starts_with("###"))
        {
            return Err("自訂指示格式錯誤".into());
        }
        let path = dir.0.join("instructions.txt");
        fs::write(
            &path,
            format!(
                "{prefix}### instructions\n{body}\n{}\n\n### {tail}",
                config.instructions
            ),
        )
        .map_err(|_| "無法建立暫存指示")?;
        cmd.arg("--instructionfile").arg(path);
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "無法啟動混合翻譯程式")?;
    let (tx, rx) = mpsc::channel();
    for stream in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                if let Ok(line) = line {
                    if tx.send(line).is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut completed = false;
    let mut failed = false;
    let mut last = 0;
    loop {
        while let Ok(line) = rx.try_recv() {
            if let Some(done) = record_line(&line, cues.len(), &mut completed, &mut failed) {
                if done > last {
                    last = done;
                    progress(done);
                }
            }
        }
        if cancel.load(Ordering::SeqCst) {
            #[cfg(unix)]
            unsafe {
                unsafe extern "C" {
                    fn kill(pid: i32, signal: i32) -> i32;
                }
                kill(-(child.id() as i32), 9);
            }
            #[cfg(windows)]
            {
                let _ = Command::new("taskkill.exe")
                    .args(["/F", "/T", "/PID", &child.id().to_string()])
                    .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err("翻譯已取消".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                while let Ok(line) = rx.recv_timeout(Duration::from_secs(1)) {
                    if cancel.load(Ordering::SeqCst) {
                        return Err("翻譯已取消".into());
                    }
                    if let Some(done) = record_line(&line, cues.len(), &mut completed, &mut failed)
                    {
                        if done > last {
                            last = done;
                            progress(done);
                        }
                    }
                }
                if !status.success() || !completed || failed {
                    return Err("混合翻譯未完成".into());
                }
                if cancel.load(Ordering::SeqCst) {
                    return Err("翻譯已取消".into());
                }
                let data = fs::read(output).map_err(|_| "無法讀取翻譯輸出")?;
                let translations = validate_output(&local, &data)?;
                return Ok(cues
                    .iter()
                    .zip(translations)
                    .map(|(cue, text)| crate::engine::finish_voice_translation(cue, &text))
                    .collect());
            }
            Ok(None) => thread::sleep(Duration::from_millis(30)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("無法等待翻譯程式".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_rejects_wrong_id_time_empty_and_malformed() {
        let cues = vec![Cue {
            id: 99,
            start_ms: 1000,
            end_ms: 2000,
            original: "hello".into(),
            ..Default::default()
        }];
        let good = "1\n00:00:01,000 --> 00:00:02,000\n你好\n\n";
        assert_eq!(validate_output(&cues, good.as_bytes()).unwrap(), ["你好"]);
        for bad in [
            good.replace("1\n", "2\n"),
            good.replace("02,000", "02,001"),
            good.replace("你好", " "),
            good.replace("01,000", "1,000"),
            format!("{good}\n{good}"),
        ] {
            assert!(validate_output(&cues, bad.as_bytes()).is_err());
        }
        assert!(validate_output(&cues, &[0xff]).is_err());
    }
    #[test]
    fn progress_uses_real_batch_counts() {
        assert_eq!(
            progress_line("INFO: Translated batch 1.1: 96/2020 lines (4%)", 2020),
            Some(96)
        );
        assert_eq!(
            progress_line("INFO: Translated batch 1.1: 96/2020 lines (4%)", 100),
            None
        );
        assert_eq!(
            progress_line("INFO: Translation status: completed", 100),
            None
        );
    }

    #[test]
    fn completion_and_errors_are_recorded_independently() {
        let (mut completed, mut failed) = (false, false);
        record_line(
            "INFO: Translation status: preview completed (no translation was requested)",
            2,
            &mut completed,
            &mut failed,
        );
        record_line(
            "INFO: Translation status: completed (1/2 lines translated)",
            2,
            &mut completed,
            &mut failed,
        );
        assert!(!completed && !failed);
        record_line(
            "INFO: Translation status: completed (2/2 lines translated)",
            2,
            &mut completed,
            &mut failed,
        );
        assert!(completed && !failed);
        record_line("ERROR: synthetic failure", 2, &mut completed, &mut failed);
        assert!(completed && failed);
        let mut failed = false;
        record_line(
            "Traceback (most recent call last):",
            2,
            &mut completed,
            &mut failed,
        );
        assert!(failed);
    }
}
