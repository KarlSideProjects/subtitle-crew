use reqwest::{blocking::Client, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const LATEST: &str = "https://api.github.com/repos/KarlSideProjects/subtitle-crew/releases/latest";
const DOWNLOAD: &str = "https://github.com/KarlSideProjects/subtitle-crew/releases/download";
const METADATA_LIMIT: u64 = 1024 * 1024;
const PACKAGE_LIMIT: u64 = 256 * 1024 * 1024;
const NOTES_LIMIT: usize = 4_000;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
pub(crate) struct Release {
    pub tag: String,
    pub digest: String,
    pub notes: String,
    pub size: u64,
    filename: &'static str,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

fn version(value: &str) -> Option<[u64; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

fn installed_package() -> Option<&'static str> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    #[cfg(target_os = "windows")]
    {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("SubtitleCrew")
            .canonicalize()
            .ok()?;
        let prefix = exe.strip_prefix(base).ok()?.parent()?.to_str()?;
        (prefix.len() == 12
            && prefix.bytes().all(|byte| byte.is_ascii_hexdigit())
            && exe
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("subtitle-crew.exe"))
        .then_some("SubtitleCrew-Windows-x64.zip")
    }
    #[cfg(target_os = "linux")]
    {
        if exe == Path::new("/usr/lib/subtitle-crew/subtitle-crew") {
            return Some("SubtitleCrew-Linux-x64.deb");
        }
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        let expected = data
            .canonicalize()
            .ok()?
            .join("SubtitleCrew/target/release/subtitle-crew");
        (exe == expected).then_some("SubtitleCrew-Linux-x64.tar.gz")
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = exe;
        None
    }
}

pub(crate) fn installed() -> bool {
    installed_package().is_some()
}

fn client(redirect: Policy) -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(redirect)
        .user_agent(concat!("SubtitleCrew/", env!("CARGO_PKG_VERSION")))
        .timeout(READ_TIMEOUT)
        .build()
        .map_err(|_| "無法建立更新連線".into())
}

fn latest_release(filename: &'static str, current: [u64; 3]) -> Result<Option<Release>, String> {
    let start = Instant::now();
    let response = client(Policy::none())?
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|_| "連不上 GitHub，請稍後再試")?;
    if !response.status().is_success() {
        return Err(format!("GitHub 無法提供版本資料（{}）", response.status()));
    }
    let mut bytes = Vec::new();
    copy_body(
        response,
        &mut bytes,
        METADATA_LIMIT,
        start,
        READ_TIMEOUT,
        &AtomicBool::new(false),
        |_| {},
    )?;
    let metadata = serde_json::from_slice(&bytes).map_err(|_| "GitHub 版本資料的格式有誤")?;
    release_from_metadata(metadata, filename, current)
}

fn release_notes(body: Option<&str>) -> String {
    // shortcut: 支援發佈說明常用的 Markdown，需要完整語法時改用事件式解析器
    let tags = regex::Regex::new(r"(?s)<!--.*?(?:-->|\z)|</?[A-Za-z][^>\r\n]*>").unwrap();
    let links = regex::Regex::new(r"!?\[([^\]\r\n]*)\]\((?:[^()\r\n]|\([^()\r\n]*\))*\)").unwrap();
    let headings = regex::Regex::new(r"(?m)^[ \t]*#{1,6}[ \t]+").unwrap();
    let bullets = regex::Regex::new(r"(?m)^[ \t]*[-*+][ \t]+").unwrap();
    let body = tags.replace_all(body.unwrap_or_default(), "");
    let body = links.replace_all(&body, "$1");
    let body = headings.replace_all(&body, "");
    let body = bullets.replace_all(&body, "• ");
    let plain: String = body
        .replace("**", "")
        .replace("__", "")
        .chars()
        .filter(|&ch| {
            ch == '\n'
                || !(ch.is_control()
                    || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect();
    let plain = plain.trim();
    if plain.is_empty() {
        return "此版本沒有提供更新說明。".into();
    }
    let mut boundaries = plain.char_indices().skip(NOTES_LIMIT - 1);
    if let (Some((end, _)), Some(_)) = (boundaries.next(), boundaries.next()) {
        return format!("{}…", plain[..end].trim_end());
    }
    plain.into()
}

fn release_from_metadata(
    metadata: Metadata,
    filename: &'static str,
    current: [u64; 3],
) -> Result<Option<Release>, String> {
    if metadata.draft || metadata.prerelease {
        return Ok(None);
    }
    let latest = metadata
        .tag_name
        .strip_prefix('v')
        .and_then(version)
        .ok_or("GitHub 的版本標籤格式有誤")?;
    if latest <= current {
        return Ok(None);
    }
    let asset = metadata
        .assets
        .into_iter()
        .find(|asset| asset.name == filename)
        .ok_or("新版缺少適用於此安裝方式的更新檔")?;
    if !(1..=PACKAGE_LIMIT).contains(&asset.size) {
        return Err("GitHub 提供的更新檔大小不合規格".into());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("GitHub 未提供有效的更新檔 SHA-256 校驗值")?;
    Ok(Some(Release {
        tag: metadata.tag_name,
        digest: digest.to_ascii_lowercase(),
        notes: release_notes(metadata.body.as_deref()),
        filename,
        size: asset.size,
    }))
}

pub(crate) fn check() -> Result<Option<Release>, String> {
    let Some(filename) = installed_package() else {
        return Ok(None);
    };
    let current = version(env!("CARGO_PKG_VERSION")).ok_or("目前的版本格式有誤")?;
    latest_release(filename, current)
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消更新下載".into());
    }
    Ok(())
}

fn copy_body(
    input: impl Read,
    mut output: impl Write,
    limit: u64,
    start: Instant,
    timeout: Duration,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<(u64, Sha256), String> {
    let mut input = input.take(limit + 1);
    let mut buffer = [0; 64 * 1024];
    let mut total = 0;
    let mut hash = Sha256::new();
    loop {
        check_cancelled(cancel)?;
        if start.elapsed() >= timeout {
            return Err("更新下載逾時".into());
        }
        let read = input.read(&mut buffer);
        check_cancelled(cancel)?;
        let count = read.map_err(|_| "讀取更新資料時中斷")?;
        if count == 0 {
            return Ok((total, hash));
        }
        total += count as u64;
        if total > limit {
            return Err("更新資料超過大小限制".into());
        }
        output
            .write_all(&buffer[..count])
            .map_err(|error| format!("無法儲存更新資料（{error}）"))?;
        check_cancelled(cancel)?;
        progress(total);
        hash.update(&buffer[..count]);
    }
}

fn save_verified(
    input: impl Read,
    destination: &Path,
    size: u64,
    digest: &str,
    start: Instant,
    cancel: &AtomicBool,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    check_cancelled(cancel)?;
    let dir = destination.parent().ok_or("更新檔缺少儲存目錄")?;
    let mut file = tempfile::NamedTempFile::new_in(dir)
        .map_err(|error| format!("無法建立暫存更新檔（{error}）"))?;
    let (actual, hash) = copy_body(
        input,
        &mut file,
        size,
        start,
        DOWNLOAD_TIMEOUT,
        cancel,
        progress,
    )?;
    if actual != size {
        return Err("更新檔大小與 GitHub 公布的不符".into());
    }
    let actual_digest: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual_digest != digest {
        return Err("更新檔的 SHA-256 校驗失敗".into());
    }
    check_cancelled(cancel)?;
    file.persist_noclobber(destination)
        .map_err(|error| format!("無法儲存已驗證的更新檔（{}）", error.error))?;
    if let Err(cancelled) = check_cancelled(cancel) {
        std::fs::remove_file(destination)
            .map_err(|error| format!("無法清除已取消的更新檔（{error}）"))?;
        return Err(cancelled);
    }
    Ok(())
}

impl Release {
    #[cfg(target_os = "linux")]
    fn reuse_deb(&self, cache: &Path, destination: &Path, cancel: &AtomicBool) -> bool {
        let file = cache.join("SubtitleCrew/updates").join(self.filename);
        if self.filename != "SubtitleCrew-Linux-x64.deb"
            || !file
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() == self.size)
        {
            return false;
        }
        let Ok(input) = std::fs::File::open(file) else {
            return false;
        };
        // Copy into our private staging directory and verify against this release's GitHub digest.
        save_verified(
            input,
            destination,
            self.size,
            &self.digest,
            Instant::now(),
            cancel,
            |_| {},
        )
        .is_ok()
    }

    pub fn download(
        &self,
        dir: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64),
    ) -> Result<PathBuf, String> {
        check_cancelled(cancel)?;
        if self.tag.strip_prefix('v').and_then(version).is_none() {
            return Err("更新版本格式有誤".into());
        }
        let destination = dir.join(self.filename);
        #[cfg(target_os = "linux")]
        {
            let cache = std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache"))
                });
            if cache.is_some_and(|cache| self.reuse_deb(&cache, &destination, cancel)) {
                check_cancelled(cancel)?;
                return Ok(destination);
            }
            check_cancelled(cancel)?;
        }
        let start = Instant::now();
        let response = client(Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() <= 3
                && url.scheme() == "https"
                && url.host_str() == Some("release-assets.githubusercontent.com")
                && url.port().is_none()
            {
                attempt.follow()
            } else {
                attempt.error("更新檔下載位置不符")
            }
        }))?
        .get(format!("{DOWNLOAD}/{}/{}", self.tag, self.filename))
        .send();
        check_cancelled(cancel)?;
        let response = response.map_err(|_| "連不上 GitHub 更新檔，請稍後再試")?;
        if !response.status().is_success() {
            return Err(format!("GitHub 無法提供更新檔（{}）", response.status()));
        }
        if response
            .content_length()
            .is_some_and(|length| length != self.size)
        {
            return Err("更新檔大小與 GitHub 公布的不符".into());
        }
        save_verified(
            response,
            &destination,
            self.size,
            &self.digest,
            start,
            cancel,
            progress,
        )?;
        Ok(destination)
    }
}

#[cfg(test)]
pub(crate) fn sample_release() -> Release {
    Release {
        tag: "v1.2.3".into(),
        digest: "0".repeat(64),
        notes: "更新內容\n\n• 改善字幕工作台的操作提示，開啟專案後可以在同一個畫面確認目前處理到哪一步、還有哪些字幕需要人工檢查，以及完成確認後要從哪裡匯出字幕。\n• 調整小視窗的版面，讓換行後的說明和按鈕都有足夠的空間。\n\n問題修正\n\n• 修正重新開啟專案時可能出現的進度顯示問題。".into(),
        filename: "SubtitleCrew-Linux-x64.deb",
        size: 32 * 1024 * 1024,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEB: &str = "SubtitleCrew-Linux-x64.deb";

    #[test]
    fn update_notes_are_plain_text_and_bounded() {
        assert_eq!(
            release_notes(Some(
                "### 新功能\r\n\r\n* **工作台**與[說明](https://example.invalid/說明(1))\n+ <b>可讀的文字</b>\u{202e}\0 <!-- 隱藏文字 -->\n1. 保留順序"
            )),
            "新功能\n\n• 工作台與說明\n• 可讀的文字 \n1. 保留順序"
        );
        for body in [None, Some(" \r\n<!-- 說明模板 -->\n")] {
            assert_eq!(release_notes(body), "此版本沒有提供更新說明。");
        }
        let long = "長".repeat(NOTES_LIMIT);
        assert_eq!(release_notes(Some(&long)), long);
        let truncated = release_notes(Some(&(long + "超過")));
        assert_eq!(truncated.chars().count(), NOTES_LIMIT);
        assert!(truncated.ends_with("長…"));
    }

    #[test]
    fn update_compares_three_numeric_parts() {
        assert!(version("0.1.10") > version("0.1.9"));
        for invalid in ["0.01.2", "0.1", "0.1.2.3", "0.1.2-rc1", "0.1.+2", "0.1."] {
            assert_eq!(version(invalid), None);
        }
    }

    #[test]
    fn update_requires_digest_for_matching_newer_stable_asset() {
        let metadata = |tag: &str, prerelease, size, digest: Option<&str>| Metadata {
            tag_name: tag.into(),
            draft: false,
            prerelease,
            body: Some("### 更新說明".into()),
            assets: vec![Asset {
                name: DEB.into(),
                size,
                digest: digest.map(str::to_owned),
            }],
        };
        let valid_digest = format!("sha256:{}", "AB".repeat(32));
        let parse = |metadata| release_from_metadata(metadata, DEB, [0, 1, 9]);
        let release = parse(metadata("v0.1.10", false, 3, Some(&valid_digest)))
            .unwrap()
            .unwrap();
        assert_eq!(release.digest, "ab".repeat(32));
        assert_eq!(release.notes, "更新說明");
        assert!(parse(metadata("v0.1.9", false, 3, None)).unwrap().is_none());
        assert!(parse(metadata("v0.1.10", true, 3, None)).unwrap().is_none());
        assert!(parse(metadata("v0.1.10", false, 3, None)).is_err());
        assert!(parse(metadata("v0.1.10", false, 3, Some("sha256:12"))).is_err());
        assert!(parse(metadata(
            "v0.1.10",
            false,
            PACKAGE_LIMIT + 1,
            Some(&valid_digest)
        ))
        .is_err());
        let mut missing = metadata("v0.1.10", false, 3, Some(&valid_digest));
        missing.assets[0].name.push_str(".sha256");
        assert!(parse(missing).is_err());
    }

    #[test]
    fn update_only_publishes_complete_verified_package() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join(DEB);
        let contents = b"abc";
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let save = |input: &[u8], digest| {
            save_verified(
                input,
                &destination,
                3,
                digest,
                Instant::now(),
                &AtomicBool::new(false),
                |_| {},
            )
        };
        for (input, digest) in [
            (b"ab".as_slice(), digest),
            (b"abcd".as_slice(), digest),
            (b"abc".as_slice(), "wrong"),
        ] {
            assert!(save(input, digest).is_err());
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        }
        save(contents, digest).unwrap();
        assert!(save(contents, digest).is_err());
        assert_eq!(std::fs::read(destination).unwrap(), contents);
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn update_reports_written_bytes_before_sha256_validation() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join(DEB);
        let contents = vec![b'a'; 64 * 1024 + 3];
        let mut updates = Vec::new();
        let result = save_verified(
            contents.as_slice(),
            &destination,
            contents.len() as u64,
            &"0".repeat(64),
            Instant::now(),
            &AtomicBool::new(false),
            |written| {
                assert!(!destination.exists());
                updates.push(written);
            },
        );
        assert_eq!(updates, [64 * 1024, contents.len() as u64]);
        assert_eq!(result.unwrap_err(), "更新檔的 SHA-256 校驗失敗");
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn retry_checks_cached_deb_against_latest_digest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("SubtitleCrew/updates").join(DEB);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let dest = dir.path().join(DEB);
        let cancel = AtomicBool::new(false);
        let mut release = sample_release();
        release.size = 3;
        release.digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into();
        std::fs::write(&file, b"bad").unwrap();
        assert!(!release.reuse_deb(dir.path(), &dest, &cancel));
        assert!(!dest.exists());
        std::fs::write(&file, b"abc").unwrap();
        assert!(release.reuse_deb(dir.path(), &dest, &cancel));
        assert_eq!(std::fs::read(dest).unwrap(), b"abc");
    }

    #[test]
    fn update_cancellation_removes_partial_package() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join(DEB);
        let contents = vec![b'a'; 64 * 1024 + 3];
        let digest = "2063eabf1a5e48a6a7569d05cbe722c522a6d050b1d07c5e70c906a5d0fceb18";
        let cancel = AtomicBool::new(false);
        let mut updates = Vec::new();
        let result = save_verified(
            contents.as_slice(),
            &destination,
            contents.len() as u64,
            digest,
            Instant::now(),
            &cancel,
            |written| {
                updates.push(written);
                cancel.store(true, Ordering::Relaxed);
            },
        );
        assert_eq!(updates, [64 * 1024]);
        assert_eq!(result.unwrap_err(), "已取消更新下載");
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);

        let result = sample_release().download(dir.path(), &cancel, |_| unreachable!());
        assert_eq!(result.unwrap_err(), "已取消更新下載");
    }

    #[test]
    #[ignore = "需要連線到 GitHub"]
    fn update_github_release_asset() {
        if std::env::var("SUBTITLE_CREW_TEST_GITHUB_UPDATE").as_deref() != Ok("1") {
            return;
        }
        for name in [
            DEB,
            "SubtitleCrew-Linux-x64.tar.gz",
            "SubtitleCrew-Windows-x64.zip",
        ] {
            let release = latest_release(name, [0, 0, 0]).unwrap().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = release
                .download(dir.path(), &AtomicBool::new(false), |_| {})
                .unwrap();
            assert_eq!(path.metadata().unwrap().len(), release.size);
        }
    }
}
