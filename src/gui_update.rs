use super::*;
use crate::update_rate as rate;
use std::time::Instant;
use update::Release;
use update_install::{Installer, Monitor, Next, STALL, STEPS};

const SLOW: Duration = Duration::from_secs(20);

pub(super) struct Transfer {
    done: u64,
    estimate: String,
    cancel: Arc<AtomicBool>,
}

pub(super) struct Install {
    installer: Installer,
    started: Instant,
    monitor: Monitor,
}

impl Install {
    fn new(installer: Installer) -> Self {
        Self {
            installer,
            started: Instant::now(),
            monitor: Monitor::new(),
        }
    }

    fn detail(&self) -> String {
        if self.monitor.idle >= STALL {
            return "替換程式時沒有回應。請重新開機。若桌面捷徑打不開，請重新安裝，專案資料會保留。"
                .into();
        }
        if self.monitor.idle >= SLOW {
            return format!(
                "已經 {} 秒沒有動靜。滿 {} 分鐘會自動停止，並保留目前版本。",
                self.monitor.idle.as_secs(),
                STALL.as_secs() / 60
            );
        }
        format!(
            "這一步已進行 {} 秒。新版開啟後，這個視窗會自動關閉。",
            self.monitor
                .now
                .saturating_sub(self.monitor.step_started)
                .as_secs()
        )
    }
}

pub(super) enum State {
    Hidden,
    Checking,
    Current,
    Failed,
    Available(Release),
    Preview(Release, Option<String>),
    Downloading(Release, Transfer),
    Installing(Release, Box<Install>),
}

impl Studio {
    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_some() {
            let release = update::sample_release();
            // Draws the installation page without installing anything.
            self.updater = match std::env::var("SUBTRANS_UPDATE_SMOKE").as_deref() {
                #[cfg(not(windows))]
                Ok(kind) => {
                    let mut install = Install::new(Installer);
                    install.monitor.log.step = 2;
                    install.monitor.log.text =
                        "偵測到相容的 NVIDIA GPU，正在下載加速工具（約 2.87 GB）…".into();
                    install.monitor.now = Duration::from_secs(150);
                    if kind == "idle" {
                        install.monitor.idle = Duration::from_secs(95);
                    }
                    State::Installing(release, Box::new(install))
                }
                _ => State::Available(release),
            };
            return;
        }
        if !update::installed()
            || matches!(
                self.updater,
                State::Checking | State::Downloading(..) | State::Installing(..)
            )
        {
            return;
        }
        self.updater = State::Checking;
        cx.notify();
        let task = cx.background_executor().spawn(async { update::check() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.updater = match result {
                    Ok(Some(release)) => State::Available(release),
                    Ok(None) => State::Current,
                    Err(_) => State::Failed,
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn update_control(&self, cx: &mut Context<Self>) -> Div {
        let version = env!("CARGO_PKG_VERSION");
        let row = div()
            .mr_5()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .text_color(rgb(0x6b584e));
        let label = match &self.updater {
            State::Hidden | State::Preview(..) | State::Downloading(..) | State::Installing(..) => {
                return div()
            }
            State::Checking => return row.child("正在檢查更新…"),
            State::Available(release) => {
                return row
                    .child(format!("v{version} → {}", release.tag))
                    .child(
                        div()
                            .id("update_notes")
                            .cursor_pointer()
                            .text_color(rgb(0xad452a))
                            .child("更新內容")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let State::Available(release) = &this.updater {
                                    this.updater = State::Preview(release.clone(), None);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(self.install_button(cx));
            }
            State::Current => format!("v{version} 已是最新版"),
            State::Failed => "無法檢查更新".into(),
        };
        row.child(label).child(
            div()
                .id("check_update")
                .cursor_pointer()
                .text_color(rgb(0xad452a))
                .child("重新檢查")
                .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
        )
    }

    fn install_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("install_update")
            .cursor_pointer()
            .rounded_lg()
            .px_3()
            .py_2()
            .bg(rgb(0xad452a))
            .text_color(rgb(0xffffff))
            .text_sm()
            .child("立即更新並重啟")
            .on_click(cx.listener(|this, _, _, cx| this.download_update(cx)))
    }

    pub(super) fn update_page(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (release, footer) = match &self.updater {
            State::Preview(release, error) => {
                let buttons = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("update_back")
                            .cursor_pointer()
                            .text_sm()
                            .py_2()
                            .child("← 回到首頁")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let State::Preview(release, _) = &this.updater {
                                    this.updater = State::Available(release.clone());
                                    cx.notify();
                                }
                            })),
                    )
                    .child(self.install_button(cx));
                let footer = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when_some(error.clone(), |panel, msg| {
                        panel.child(div().text_sm().text_color(rgb(0xad452a)).child(msg))
                    })
                    .child(buttons);
                (release, footer)
            }
            State::Downloading(release, transfer) => {
                let done = transfer.done;
                let label = if done == release.size {
                    "下載完成，正在驗證更新檔"
                } else {
                    "正在下載"
                };
                let status = format!(
                    "{label}　{:.1} / {:.1} MB",
                    done as f64 / 1e6,
                    release.size as f64 / 1e6
                );
                let footer = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(gui_files::transfer_progress(done, release.size, status))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .text_color(rgb(0x6b584e))
                                    .child(transfer.estimate.clone()),
                            )
                            .child(
                                div()
                                    .id("cancel_update")
                                    .cursor_pointer()
                                    .rounded_lg()
                                    .px_3()
                                    .py_2()
                                    .bg(rgb(0xf4e6d5))
                                    .child("取消更新")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let State::Downloading(release, transfer) = &this.updater
                                        {
                                            transfer.cancel.store(true, Ordering::Release);
                                            this.updater = State::Preview(
                                                release.clone(),
                                                Some("已取消更新，目前版本未變更。".into()),
                                            );
                                            cx.notify();
                                        }
                                    })),
                            ),
                    );
                (release, footer)
            }
            State::Installing(release, install) => {
                let bars = (1..=STEPS).map(|step| {
                    div().flex_1().h(px(8.)).rounded_md().bg(rgb(
                        if step <= install.monitor.log.step {
                            0xad452a
                        } else {
                            0xf1e1cf
                        },
                    ))
                });
                let footer = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(install.monitor.log.text.clone()),
                            )
                            .child(format!("第 {} 步，共 {STEPS} 步", install.monitor.log.step)),
                    )
                    .child(div().flex().gap_1().children(bars))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgb(0x6b584e))
                                    .child(install.detail()),
                            )
                            .when(install.monitor.log.step < 3, |row| {
                                row.child(
                                    div()
                                        .id("cancel_install")
                                        .cursor_pointer()
                                        .rounded_lg()
                                        .px_3()
                                        .py_2()
                                        .bg(rgb(0xf4e6d5))
                                        .child("取消更新")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.stop_install("已取消更新，目前版本未變更。");
                                            cx.notify();
                                        })),
                                )
                            }),
                    );
                (release, footer)
            }
            _ => return None,
        };
        Some(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .bg(rgb(0xfaf3e7))
                .text_color(rgb(0x432d26))
                .font_family(UI_FONT)
                .child(
                    div()
                        .w_full()
                        .max_w(px(720.))
                        .h_full()
                        .max_h(px(530.))
                        .flex()
                        .flex_col()
                        .p_6()
                        .gap_4()
                        .bg(rgb(0xfffdf9))
                        .rounded_2xl()
                        .border_1()
                        .border_color(rgb(0xead9c8))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(gui_journey::crew_logo())
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child("更新內容"),
                                ),
                        )
                        .child(div().text_sm().text_color(rgb(0x6b584e)).child(format!(
                            "字幕小隊 v{} → {}　·　{:.1} MB",
                            env!("CARGO_PKG_VERSION"),
                            release.tag,
                            release.size as f64 / 1e6
                        )))
                        .child(
                            div()
                                .id("release_notes")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .rounded_lg()
                                .bg(rgb(0xfaf3e7))
                                .p_4()
                                .child(release.notes.clone()),
                        )
                        .child(footer),
                ),
        )
    }

    fn update_safe(&self) -> bool {
        self.no_file
            && self.journey == gui_journey::Journey::Home
            && self.flow.dialog.is_none()
            && self.audio_import.is_none()
            && !self.starting
            && self.cancel.is_none()
            && !self.dependency_running
            && !self.show_settings
            && !self.models.visible
            && !self.models.busy()
            && self.inline_editor.is_none()
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let (State::Available(release) | State::Preview(release, _)) = &self.updater else {
            return;
        };
        let release = release.clone();
        if !self.update_safe() {
            self.updater = State::Preview(release, Some("請先等目前的工作結束，再按更新。".into()));
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.updater = State::Downloading(
            release.clone(),
            Transfer {
                done: 0,
                estimate: "正在連線，驗證通過後會自動重啟。".into(),
                cancel: cancel.clone(),
            },
        );
        cx.notify();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_cancel = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            let result = stage(&release, &worker_cancel, move |bytes| {
                let _ = tx.send(bytes);
            });
            (release, result)
        });
        cx.spawn(async move |this, cx| {
            let started = std::time::Instant::now();
            let mut rate = rate::Rate::default();
            let mut done = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match rx.try_recv() {
                    Ok(bytes) => done = rx.try_iter().last().unwrap_or(bytes),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    Err(_) => {}
                }
                if this
                    .update(cx, |this, cx| {
                        if let State::Downloading(release, transfer) = &mut this.updater {
                            let estimate = rate.tick(started.elapsed(), done, release.size);
                            if transfer.done != done || transfer.estimate != estimate {
                                transfer.done = done;
                                transfer.estimate = estimate;
                                cx.notify();
                            }
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let (release, result) = task.await;
            this.update(cx, |this, cx| {
                // Cancellation can race the last chunk, including a retry of the same release.
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                if !this.update_safe() {
                    this.updater = State::Available(release);
                    this.status = "工作狀態已變更，暫停更新。".into();
                } else {
                    let error = match result {
                        Ok((dir, file)) if cfg!(windows) => {
                            match start_install(dir, &file, &release.digest) {
                                Ok(installer) => {
                                    this.watch_install(release, installer, cx);
                                    return;
                                }
                                Err(_) => "無法啟動更新程式，請稍後重試。".into(),
                            }
                        }
                        Ok((dir, file)) => {
                            if launch(dir, &file, &release.digest).is_ok() {
                                cx.quit();
                                return;
                            }
                            "無法啟動更新程式，請稍後重試。".into()
                        }
                        Err(message) => format!("{message}。已保留目前版本，可重新下載。"),
                    };
                    this.updater = State::Preview(release, Some(error));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Returns false while program files are being replaced, which must run to the end.
    pub(super) fn stop_install(&mut self, message: &str) -> bool {
        let State::Installing(release, install) = &mut self.updater else {
            return true;
        };
        if !install.installer.stop() {
            return false;
        }
        self.updater = State::Preview(release.clone(), Some(message.into()));
        #[cfg(test)]
        eprintln!("SMOKE_UPDATE_STOPPED");
        true
    }

    fn watch_install(&mut self, release: Release, installer: Installer, cx: &mut Context<Self>) {
        let id = installer.id();
        self.updater = State::Installing(release, Box::new(Install::new(installer)));
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            match this.update(cx, |this, cx| this.check_install(id, cx)) {
                Ok(true) => {}
                _ => return,
            }
        })
        .detach();
    }

    fn check_install(&mut self, id: u32, cx: &mut Context<Self>) -> bool {
        let safe = self.update_safe();
        let State::Installing(release, install) = &mut self.updater else {
            return false;
        };
        if install.installer.id() != id {
            return false;
        }
        // Check for the exit first, so lines written just before it are not missed.
        let exited = install.installer.exited();
        let log = update_install::read_log(&install.installer.log());
        let activity = install.installer.activity();
        let now = install.started.elapsed();
        cx.notify();
        match install.monitor.observe(now, log, exited, activity) {
            Next::Wait => true,
            Next::Finish if safe => {
                cx.quit();
                false
            }
            Next::Finish => {
                self.updater = State::Hidden;
                self.status = "新版已開啟。請儲存這裡的工作，再關閉這個舊版視窗。".into();
                false
            }
            Next::Failed(message) => {
                self.updater = State::Preview(release.clone(), Some(message));
                false
            }
            Next::Stalled(message) => !self.stop_install(&message),
        }
    }
}

fn start_install(dir: tempfile::TempDir, file: &Path, digest: &str) -> std::io::Result<Installer> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?;
    Installer::start(&Path::new(&base).join("SubtitleCrew"), dir, file, digest)
}

fn stage(
    release: &Release,
    cancel: &AtomicBool,
    progress: impl FnMut(u64),
) -> Result<(tempfile::TempDir, std::path::PathBuf), String> {
    if !update::installed() {
        return Err("未安裝".into());
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("subtitle-crew-update-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    let temp = temp.canonicalize().map_err(|e| e.to_string())?;
    // Downloading and extracting the package both consume space on the temporary drive.
    let needed = release.size.saturating_mul(4);
    recovery::check_space(&temp, "更新暫存位置", needed)?;
    let dir = builder.tempdir_in(temp).map_err(|e| e.to_string())?;
    let file = release.download(dir.path(), cancel, progress)?;
    Ok((dir, file))
}

fn launch(dir: tempfile::TempDir, file: &Path, digest: &str) -> std::io::Result<()> {
    let script = dir.path().join("update.sh");
    fs::write(&script, include_bytes!("../scripts/linux/update.sh"))?;
    std::process::Command::new("/bin/bash")
        .arg(script)
        .arg(std::process::id().to_string())
        .arg(file)
        .arg(digest)
        .arg(std::env::current_exe()?)
        .spawn()?;
    // The helper owns cleanup once it has started.
    let _ = dir.keep();
    Ok(())
}
