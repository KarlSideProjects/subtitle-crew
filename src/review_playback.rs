use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub fn cue_window(start_ms: u64, end_ms: u64) -> (u64, u64) {
    let start = start_ms.saturating_sub(3000);
    (start, end_ms.saturating_add(3000).saturating_sub(start))
}

#[derive(Default)]
struct State {
    child: Option<Child>,
    cancelled: bool,
}

#[derive(Default)]
pub struct Playback {
    job: Job,
}

#[derive(Clone, Default)]
pub struct Job(Arc<Mutex<State>>);

impl Playback {
    pub fn job(&self) -> Job {
        self.job.clone()
    }

    pub fn matches(&self, job: &Job) -> bool {
        Arc::ptr_eq(&self.job.0, &job.0)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let mut state = self.job.0.lock().unwrap();
        state.cancelled = true;
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Job {
    pub fn play(&self, mut command: Command) -> Result<bool, String> {
        let error_log = tempfile::tempfile().map_err(|e| e.to_string())?;
        let stderr = error_log.try_clone().map_err(|e| e.to_string())?;
        {
            let mut state = self.0.lock().unwrap();
            if state.cancelled {
                return Ok(false);
            }
            state.child = Some(
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(stderr)
                    .spawn()
                    .map_err(|error| {
                        if error.kind() == std::io::ErrorKind::NotFound {
                            "找不到 ffplay，請安裝 FFmpeg 並加入 PATH".to_string()
                        } else {
                            format!("無法啟動 ffplay：{error}")
                        }
                    })?,
            );
        }
        loop {
            {
                let mut state = self.0.lock().unwrap();
                let Some(child) = &mut state.child else {
                    return Ok(false);
                };
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    state.child = None;
                    // ffplay 可能在音訊裝置開啟失敗時仍以 0 結束。
                    let logged_error = error_log.metadata().map_err(|e| e.to_string())?.len() > 0;
                    if !status.success() || logged_error {
                        return Err("ffplay 無法完整播放片段，請確認影片和音訊輸出裝置可用".into());
                    }
                    return Ok(true);
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_extends_three_seconds_on_each_side_without_crossing_zero() {
        assert_eq!(cue_window(8_000, 9_000), (5_000, 7_000));
        assert_eq!(cue_window(1_000, 2_500), (0, 5_500));
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_reaps_previous_player_and_ignores_pending_start() {
        let playback = Playback::default();
        let job = playback.job();
        let worker = std::thread::spawn(move || {
            let mut command = Command::new("sleep");
            command.arg("30");
            job.play(command)
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while playback.job.0.lock().unwrap().child.is_none() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let cancelled_job = playback.job();
        drop(playback);
        assert!(!worker.join().unwrap().unwrap());
        assert!(cancelled_job.0.lock().unwrap().child.is_none());
        assert!(!cancelled_job.play(Command::new("does-not-exist")).unwrap());
        let next = Playback::default();
        assert!(!next.matches(&cancelled_job));
        assert!(next.job().play(Command::new("true")).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn playback_error_blocks_recording_even_when_process_exits_zero() {
        let playback = Playback::default();
        let mut command = Command::new("sh");
        command.args(["-c", "printf 'SDL audio device failed' >&2"]);
        assert!(playback.job().play(command).is_err());
    }
}
