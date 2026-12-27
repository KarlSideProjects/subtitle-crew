use super::*;
use update::Release;

pub(super) enum State {
    Hidden,
    Checking,
    Current,
    Failed,
    Available(Release),
    Downloading,
}

impl Studio {
    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if std::env::var_os("SUBTRANS_JOURNEY_SMOKE").is_some() {
            self.updater = State::Available(update::sample_release());
            return;
        }
        if !update::installed() || matches!(self.updater, State::Checking | State::Downloading) {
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
            State::Hidden | State::Downloading => return div(),
            State::Checking => return row.child("正在檢查更新…"),
            State::Available(release) => {
                return row.child(format!("v{version} → {}", release.tag)).child(
                    div()
                        .id("install_update")
                        .cursor_pointer()
                        .rounded_lg()
                        .px_3()
                        .py_2()
                        .bg(rgb(0xad452a))
                        .text_color(rgb(0xffffff))
                        .child("立即更新並重啟")
                        .on_click(cx.listener(|this, _, _, cx| this.download_update(cx))),
                )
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

    fn update_safe(&self) -> bool {
        self.no_file
            && self.journey == gui_journey::Journey::Home
            && self.flow.dialog.is_none()
            && self.audio_import.is_none()
            && !self.starting
            && self.cancel.is_none()
            && !self.dependency_running
            && !self.show_settings
            && self.inline_editor.is_none()
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let State::Available(release) = &self.updater else {
            return;
        };
        if !self.update_safe() {
            self.status = "請先等目前的工作結束，再按更新。".into();
            cx.notify();
            return;
        }
        let release = release.clone();
        self.updater = State::Downloading;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let result = stage(&release);
            (release, result)
        });
        cx.spawn(async move |this, cx| {
            let (release, result) = task.await;
            this.update(cx, |this, cx| {
                this.updater = State::Available(release.clone());
                if !this.update_safe() {
                    this.status = "工作狀態已變更，暫停更新。".into();
                } else if let Ok((dir, file)) = result {
                    if launch(dir, &file, &release.digest).is_ok() {
                        cx.quit();
                        return;
                    }
                    this.status = "無法啟動更新程式，請稍後重試。".into();
                } else {
                    this.status =
                        "下載或驗證失敗，已保留目前版本。請檢查網路與磁碟空間後重試。".into();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

fn stage(release: &Release) -> Result<(tempfile::TempDir, std::path::PathBuf), String> {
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
    let dir = builder.tempdir_in(temp).map_err(|e| e.to_string())?;
    let file = release.download(dir.path())?;
    Ok((dir, file))
}

fn launch(dir: tempfile::TempDir, file: &Path, digest: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let script = dir.path().join("Update.ps1");
        fs::write(&script, include_bytes!("../scripts/windows/Update.ps1"))?;
        let mut cmd = std::process::Command::new(
            Path::new(&std::env::var_os("SystemRoot").ok_or(std::io::ErrorKind::NotFound)?)
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        cmd.creation_flags(0x00000010); // CREATE_NEW_CONSOLE
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let script = dir.path().join("update.sh");
        fs::write(&script, include_bytes!("../scripts/linux/update.sh"))?;
        let mut cmd = Command::new("/bin/bash");
        cmd.arg(script);
        cmd
    };
    cmd.arg(std::process::id().to_string())
        .arg(file)
        .arg(digest)
        .arg(std::env::current_exe()?)
        .spawn()?;
    // The helper owns cleanup once it has started.
    let _ = dir.keep();
    Ok(())
}
