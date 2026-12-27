use std::process::{Command, Stdio};

const TOOLS: &[(&str, &str)] = &[
    ("ffmpeg", "-version"),
    ("ffprobe", "-version"),
    #[cfg(not(windows))]
    ("zenity", "--version"),
];

fn find_missing(mut works: impl FnMut(&str, &str) -> bool) -> Vec<&'static str> {
    TOOLS
        .iter()
        .filter_map(|&(name, arg)| (!works(name, arg)).then_some(name))
        .collect()
}

pub fn missing() -> Vec<&'static str> {
    find_missing(|name, arg| {
        command(name)
            .arg(arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let command = Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    };
    command
}

#[cfg(any(not(windows), test))]
fn packages(missing: &[&str]) -> Result<Vec<&'static str>, String> {
    let mut result = Vec::new();
    for name in missing {
        let package = match *name {
            "ffmpeg" | "ffprobe" => "ffmpeg",
            "zenity" => "zenity",
            _ => return Err("無法辨識所需工具，請手動安裝後重新啟動。".into()),
        };
        if !result.contains(&package) {
            result.push(package);
        }
    }
    Ok(result)
}

#[cfg(any(not(windows), test))]
fn install_with(
    missing: &[&str],
    run: impl FnOnce(&[&str]) -> Result<(), &'static str>,
    check: impl FnOnce() -> Vec<&'static str>,
) -> Result<(), String> {
    let packages = packages(missing)?;
    if packages.is_empty() {
        return Ok(());
    }
    if let Err(reason) = run(&packages) {
        return Err(format!(
            "{reason} 請手動安裝 {} 後重新啟動。",
            packages.join("、")
        ));
    }
    let remaining = check();
    if remaining.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "安裝後仍找不到或無法執行：{}。請檢查 PATH 或手動安裝後重新啟動。",
            remaining.join("、")
        ))
    }
}

#[cfg(not(windows))]
pub fn install(tools: &[&str]) -> Result<(), String> {
    install_with(
        tools,
        |packages| {
            let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
            let supported = os.lines().any(|line| {
                let Some((key, value)) = line.split_once('=') else {
                    return false;
                };
                (key == "ID" || key == "ID_LIKE")
                    && value
                        .trim_matches('"')
                        .split_whitespace()
                        .any(|id| id == "ubuntu" || id == "debian")
            });
            if !supported {
                return Err("此系統不支援自動安裝。");
            }
            if !std::path::Path::new("/usr/bin/pkexec").is_file()
                || !std::path::Path::new("/usr/bin/apt-get").is_file()
            {
                return Err("找不到系統授權工具 pkexec 或套件管理工具 apt-get。");
            }
            let success = Command::new("/usr/bin/pkexec")
                .arg("/usr/bin/apt-get")
                .args([
                    "install",
                    "-y",
                    "--no-remove",
                    "--no-upgrade",
                    "--no-install-recommends",
                ])
                .args(packages)
                .current_dir("/")
                .stdin(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if success {
                Ok(())
            } else {
                Err("安裝失敗或授權遭取消，請確認管理員權限及網路連線。")
            }
        },
        missing,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_deduplicates() {
        assert_eq!(find_missing(|name, _| name != "ffprobe"), vec!["ffprobe"]);
        assert_eq!(
            find_missing(|name, _| name != "zenity"),
            if cfg!(windows) {
                vec![]
            } else {
                vec!["zenity"]
            }
        );
        assert_eq!(
            packages(&["ffmpeg", "ffprobe", "zenity"]).unwrap(),
            vec!["ffmpeg", "zenity"]
        );
    }

    #[test]
    fn handles_cancel_and_rechecks() {
        assert!(install_with(&["zenity"], |_| Err("取消"), || panic!("must not recheck")).is_err());
        assert!(install_with(&["zenity"], |_| Ok(()), || vec!["zenity"]).is_err());
        assert!(install_with(&["zenity"], |_| Ok(()), Vec::new).is_ok());
    }
}
