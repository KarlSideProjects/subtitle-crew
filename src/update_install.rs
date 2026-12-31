//! Runs the Windows installer in the background and notices when it stops making progress.
use std::{io, path::Path, time::Duration};

pub(super) const STALL: Duration = Duration::from_secs(180);
pub(super) const STEPS: usize = 4;
const RESUME_GAP: Duration = Duration::from_secs(10);
const CPU_TICKS: u64 = 500_000; // 50 ms in 100 ns units
const IO_BYTES: u64 = 64 * 1024;

#[derive(Debug, Default, PartialEq)]
pub(super) struct Log {
    pub step: usize,
    pub text: String,
    pub failure: Option<String>,
    pub done: bool,
}

pub(super) fn read_log(log: &str) -> Log {
    let mut result = Log {
        step: 1,
        text: "正在準備更新".into(),
        ..Default::default()
    };
    for line in log
        .lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim())
    {
        if let Some(reason) = line.strip_prefix("安裝未完成：") {
            // The installer reports the cause first, its wrapper only repeats that it failed.
            result.failure.get_or_insert_with(|| reason.into());
        } else if line.starts_with("更新完成") {
            result.done = true;
        } else if line.starts_with("正在") || line.starts_with("偵測到") {
            result.step = match line {
                _ if line.contains("更新檔") => 1,
                _ if line.starts_with("正在安裝字幕小隊") => 3,
                _ if line.starts_with("正在等待新版") => 4,
                _ => 2,
            };
            result.text = line.into();
        }
    }
    result
}

/// Total CPU time (100 ns units) and bytes moved by the installer and every tool it started.
#[derive(Clone, Copy, Default)]
pub(super) struct Activity {
    pub cpu: u64,
    pub io: u64,
}

#[derive(Default)]
pub(super) struct Watchdog {
    mark: Activity,
    active: Duration,
    checked: Duration,
}

impl Watchdog {
    /// Returns how long the installer has been completely idle.
    pub fn tick(&mut self, now: Duration, activity: Activity) -> Duration {
        let resumed = now.saturating_sub(self.checked) > RESUME_GAP;
        self.checked = now;
        if resumed
            || activity.cpu.saturating_sub(self.mark.cpu) >= CPU_TICKS
            || activity.io.saturating_sub(self.mark.io) >= IO_BYTES
        {
            self.mark = activity;
            self.active = now;
        }
        now.saturating_sub(self.active)
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Next {
    Wait,
    /// The new version is open.
    Finish,
    /// The installer ended by itself without finishing.
    Failed(String),
    /// Nothing moved for the whole limit, so the installer has to be stopped.
    Stalled(String),
}

/// Decides what to do from observations only, so tests can replay a run without real time.
#[derive(Default)]
pub(super) struct Monitor {
    pub log: Log,
    pub now: Duration,
    pub step_started: Duration,
    pub idle: Duration,
    watchdog: Watchdog,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            log: read_log(""),
            ..Default::default()
        }
    }

    pub fn observe(&mut self, now: Duration, log: Log, exited: bool, activity: Activity) -> Next {
        if log.done {
            return Next::Finish;
        }
        if exited {
            let reason = log.failure.unwrap_or_else(|| "安裝程式提前結束。".into());
            return Next::Failed(format!("更新未完成：{reason}已保留目前版本。"));
        }
        self.now = now;
        if self.log.text != log.text {
            self.step_started = now;
        }
        self.log = log;
        self.idle = self.watchdog.tick(now, activity);
        if self.idle < STALL {
            return Next::Wait;
        }
        Next::Stalled(format!(
            "「{}」{} 分鐘沒有回應，已自動停止。目前版本未變更，可以再試一次。",
            self.log.text.trim_end_matches('…'),
            STALL.as_secs() / 60
        ))
    }
}

#[cfg(not(windows))]
pub(super) struct Installer;

#[cfg(not(windows))]
impl Installer {
    pub fn start(_: &Path, _: tempfile::TempDir, _: &Path, _: &str) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn id(&self) -> u32 {
        0
    }
    pub fn log(&self) -> String {
        String::new()
    }
    pub fn activity(&self) -> Activity {
        Activity::default()
    }
    pub fn exited(&mut self) -> bool {
        false
    }
    pub fn stop(&mut self) -> bool {
        true
    }
}

#[cfg(windows)]
pub(super) use native::Installer;

#[cfg(windows)]
mod native {
    use super::{io, Activity, Path};
    use std::{
        fs::{self, File, OpenOptions},
        os::windows::{
            fs::OpenOptionsExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        path::PathBuf,
        process::{Child, Command, Stdio},
    };
    use windows_sys::Win32::System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAndIoAccountingInformation,
            QueryInformationJobObject, TerminateJobObject,
            JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION,
        },
        Threading::CREATE_NO_WINDOW,
    };

    pub(crate) struct Installer {
        child: Child,
        // The new version is started inside this job, so closing the handle must not end it.
        job: OwnedHandle,
        base: PathBuf,
        dir: PathBuf,
    }

    impl Installer {
        pub fn start(
            base: &Path,
            dir: tempfile::TempDir,
            package: &Path,
            digest: &str,
        ) -> io::Result<Self> {
            let script = dir.path().join("Update.ps1");
            fs::write(&script, include_bytes!("../scripts/windows/Update.ps1"))?;
            let log = File::create(base.join("update.log"))?;
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = unsafe { OwnedHandle::from_raw_handle(job) };
            let powershell =
                Path::new(&std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?)
                    .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
            let mut child = Command::new(powershell)
                .creation_flags(CREATE_NO_WINDOW)
                .args(["-NoProfile", "-NonInteractive"])
                .args(["-ExecutionPolicy", "Bypass", "-File"])
                .arg(script)
                .arg(std::process::id().to_string())
                .arg(package)
                .arg(digest)
                .current_dir(base)
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()?;
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                let error = io::Error::last_os_error();
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            // The script removes this directory when it ends.
            Ok(Self {
                child,
                job,
                base: base.into(),
                dir: dir.keep(),
            })
        }

        pub fn id(&self) -> u32 {
            self.child.id()
        }

        pub fn log(&self) -> String {
            fs::read(self.base.join("update.log"))
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default()
        }

        pub fn activity(&self) -> Activity {
            let mut info = JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION::default();
            let read = unsafe {
                QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectBasicAndIoAccountingInformation,
                    (&raw mut info).cast(),
                    size_of_val(&info) as u32,
                    std::ptr::null_mut(),
                )
            };
            if read == 0 {
                return Activity::default();
            }
            let (cpu, io) = (info.BasicInfo, info.IoInfo);
            Activity {
                cpu: (cpu.TotalUserTime + cpu.TotalKernelTime) as u64,
                io: io.ReadTransferCount + io.WriteTransferCount + io.OtherTransferCount,
            }
        }

        pub fn exited(&mut self) -> bool {
            !matches!(self.child.try_wait(), Ok(None))
        }

        /// Ends the installer and its tools. Refuses while program files are being replaced.
        pub fn stop(&mut self) -> bool {
            // The installer holds this file while replacing files, and cannot start while we hold it.
            let Ok(_guard) = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(self.base.join("swap.lock"))
            else {
                return false;
            };
            if unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0 {
                return false;
            }
            let _ = self.child.wait();
            for _ in 0..10 {
                if fs::remove_dir_all(&self.dir).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(value: u64) -> Duration {
        Duration::from_secs(value)
    }

    #[test]
    fn update_log_reports_step_cause_and_completion() {
        assert_eq!(read_log("").step, 1);
        let log = read_log("正在核對更新檔…\r\n正在檢查語音辨識工具…\r\nLinking python\r\n");
        assert_eq!((log.step, log.text.as_str()), (2, "正在檢查語音辨識工具…"));
        assert!(!log.done && log.failure.is_none());
        let log = read_log("正在安裝字幕小隊與桌面捷徑…\n正在等待新版主視窗啟動…\n更新完成。\n");
        assert!(log.done && log.step == 4);
        let log = read_log("安裝未完成：請關閉其他視窗。\nAt line 1\n安裝未完成：安裝失敗。\n");
        assert_eq!(log.failure.as_deref(), Some("請關閉其他視窗。"));
    }

    #[test]
    fn watchdog_counts_only_time_without_cpu_or_io() {
        let mut dog = Watchdog::default();
        let mut activity = Activity::default();
        for now in 1..=170 {
            assert_eq!(dog.tick(secs(now), activity), secs(now));
        }
        // A download uses almost no CPU but keeps moving bytes.
        activity.io += IO_BYTES;
        assert_eq!(dog.tick(secs(171), activity), secs(0));
        activity.cpu += CPU_TICKS;
        assert_eq!(dog.tick(secs(175), activity), secs(0));
        // Background noise below the threshold does not hide a hang.
        activity.cpu += 1;
        let mut quiet = secs(0);
        for now in 176..=175 + STALL.as_secs() {
            quiet = dog.tick(secs(now), activity);
        }
        assert_eq!(quiet, STALL);
    }

    #[test]
    fn waking_the_computer_does_not_trip_the_watchdog() {
        let mut dog = Watchdog::default();
        dog.tick(secs(1), Activity::default());
        assert_eq!(dog.tick(secs(3_600), Activity::default()), secs(0));
    }

    /// Replays a run in half-second steps, as the app polls it, until the outcome is known.
    fn replay(
        limit: u64,
        mut frame: impl FnMut(f64) -> (&'static str, bool, Activity),
    ) -> (f64, Next) {
        let mut monitor = Monitor::new();
        for tick in 1..=limit * 2 {
            let at = tick as f64 / 2.;
            let (log, exited, activity) = frame(at);
            let next =
                monitor.observe(Duration::from_secs_f64(at), read_log(log), exited, activity);
            if next != Next::Wait {
                return (at, next);
            }
        }
        (limit as f64, Next::Wait)
    }

    #[test]
    fn frozen_check_stops_at_the_limit_and_names_the_step() {
        // The tool works for ten seconds, then freezes, as in the reported update.
        let (at, next) = replay(3_600, |at| {
            let cpu = (at.min(10.) * 1e7) as u64;
            ("正在檢查語音辨識工具…", false, Activity { cpu, io: 0 })
        });
        assert_eq!(at, 10. + STALL.as_secs_f64());
        let Next::Stalled(message) = next else {
            panic!("{next:?}")
        };
        assert!(message.starts_with("「正在檢查語音辨識工具」3 分鐘沒有回應"));
    }

    #[test]
    fn long_download_is_never_stopped_while_bytes_arrive() {
        // About 1 KB/s for an hour without a single new log line.
        let (_, next) = replay(3_600, |at| {
            let io = (at * 1024.) as u64;
            ("正在下載加速工具…", false, Activity { cpu: 0, io })
        });
        assert_eq!(next, Next::Wait);
    }

    #[test]
    fn every_ending_leads_to_one_outcome() {
        let idle = Activity::default();
        let done = "正在等待新版主視窗啟動…\n更新完成。\n";
        for (log, exited, expected) in [
            (done, false, Next::Finish),
            // The installer may exit before the app reads the last line.
            (done, true, Next::Finish),
            (
                "安裝未完成：請先關閉其他字幕小隊視窗。\n安裝未完成：安裝失敗。\n",
                true,
                Next::Failed("更新未完成：請先關閉其他字幕小隊視窗。已保留目前版本。".into()),
            ),
            (
                "正在檢查顯示卡…\n",
                true,
                Next::Failed("更新未完成：安裝程式提前結束。已保留目前版本。".into()),
            ),
            ("正在檢查顯示卡…\n", false, Next::Wait),
            // The wrapper is still cleaning up, so wait for it to exit.
            ("安裝未完成：磁碟空間不足。\n", false, Next::Wait),
        ] {
            assert_eq!(replay(1, |_| (log, exited, idle)).1, expected, "{log}");
        }
    }

    #[test]
    fn step_time_restarts_only_when_the_step_changes() {
        let mut monitor = Monitor::new();
        let mut at = |now, text| {
            monitor.observe(secs(now), read_log(text), false, Activity::default());
            monitor.step_started
        };
        assert_eq!(at(1, "正在檢查影片工具…"), secs(1));
        assert_eq!(at(5, "正在檢查影片工具…\nLinking python"), secs(1));
        assert_eq!(at(9, "正在檢查影片工具…\n正在檢查顯示卡…"), secs(9));
    }

    #[cfg(windows)]
    mod windows {
        use super::*;
        use sha2::{Digest, Sha256};
        use std::{fs, process::Command, time::Instant};

        fn run(script: &str) -> (tempfile::TempDir, std::path::PathBuf, Installer) {
            let base = tempfile::tempdir().unwrap();
            let dir = tempfile::Builder::new()
                .prefix("subtitle-crew-update-")
                .tempdir()
                .unwrap();
            let source = base.path().join("Install.ps1");
            fs::write(
                &source,
                format!("\u{feff}param([int]$FromProcess)\n{script}"),
            )
            .unwrap();
            let package = dir.path().join("SubtitleCrew-Windows-x64.zip");
            let packed = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Compress-Archive -LiteralPath $env:SRC -DestinationPath $env:DST",
                ])
                .env("SRC", &source)
                .env("DST", &package)
                .status()
                .unwrap();
            assert!(packed.success());
            let digest: String = Sha256::digest(fs::read(&package).unwrap())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let work = dir.path().to_owned();
            let installer = Installer::start(base.path(), dir, &package, &digest).unwrap();
            (base, work, installer)
        }

        fn wait(what: &str, mut check: impl FnMut() -> bool) {
            let start = Instant::now();
            while !check() {
                assert!(start.elapsed() < secs(60), "timed out: {what}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        fn running(pid: &str) -> bool {
            let output = Command::new("tasklist.exe")
                .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
        }

        #[test]
        fn hung_tool_is_idle_and_stopped_with_its_whole_tree() {
            let (base, work, mut installer) = run(
                "Write-Host '正在檢查影片工具…'\n$p = Start-Process ping.exe '-n 300 -w 60000 192.0.2.1' -NoNewWindow -PassThru\nWrite-Host \"PID $($p.Id)\"\nStart-Sleep 300",
            );
            wait("tool start", || installer.log().contains("PID "));
            assert_eq!(read_log(&installer.log()).text, "正在檢查影片工具…");
            assert!(installer.activity().cpu > 0 && installer.activity().io > 0);
            let log = installer.log();
            let pid = log
                .lines()
                .find_map(|line| line.strip_prefix("PID "))
                .unwrap()
                .trim();
            assert!(running(pid));
            let (start, mut dog) = (Instant::now(), Watchdog::default());
            wait("idle detection", || {
                dog.tick(start.elapsed(), installer.activity()) > secs(5)
            });
            assert!(!installer.exited());
            assert!(installer.stop());
            assert!(installer.exited() && !work.exists());
            wait("tool exit", || !running(pid));
            drop(base);
        }

        #[test]
        fn replacing_files_cannot_be_interrupted() {
            let (_base, work, mut installer) = run(
                "$lock = [IO.File]::Open(\"$PWD\\swap.lock\", 'OpenOrCreate', 'ReadWrite', 'None')\nWrite-Host '正在安裝字幕小隊與桌面捷徑…'\nStart-Sleep 5\nWrite-Host '更新完成。'",
            );
            wait("swap", || read_log(&installer.log()).step == 3);
            assert!(!installer.stop() && !installer.exited());
            wait("finish", || installer.exited());
            assert!(read_log(&installer.log()).done && !work.exists());
        }

        #[test]
        fn failed_install_reports_its_cause() {
            let (_base, work, mut installer) =
                run("Write-Host '安裝未完成：磁碟空間不足。'\nexit 7");
            wait("exit", || installer.exited());
            let log = read_log(&installer.log());
            assert_eq!(log.failure.as_deref(), Some("磁碟空間不足。"));
            assert!(!log.done && !work.exists());
        }
    }
}
