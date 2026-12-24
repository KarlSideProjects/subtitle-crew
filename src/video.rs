use std::path::{Path, PathBuf};
use std::process::Command;
use subtitle_crew::{model::Cue, srt};

#[derive(Clone, Debug)]
pub struct Track {
    pub index: usize,
    pub label: String,
}

fn local_path(path: &Path) -> Result<PathBuf, String> {
    let path = path
        .canonicalize()
        .map_err(|_| "無法讀取影片檔案".to_string())?;
    if !path.is_file() {
        return Err("請選擇本機一般影片檔案".into());
    }
    Ok(path)
}

fn input_options(command: &mut Command) -> &mut Command {
    command.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "matroska,mov,avi,mpegts,mpeg,flv,ogg,asf,webm",
    ])
}

fn run(command: &mut Command, tool: &str) -> Result<Vec<u8>, String> {
    let output = command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!("找不到 {tool}，請安裝 FFmpeg 並加入 PATH")
        } else {
            format!("無法啟動 {tool}：{error}")
        }
    })?;
    if !output.status.success() {
        return Err(format!("{tool} 無法讀取此影片或字幕軌"));
    }
    Ok(output.stdout)
}

pub fn tracks(path: &Path) -> Result<Vec<Track>, String> {
    let path = local_path(path)?;
    let output = run(
        input_options(&mut Command::new("ffprobe"))
            .args(["-show_streams", "-of", "json"])
            .arg(path),
        "ffprobe",
    )
    .map_err(|error| {
        if error.starts_with("ffprobe 無法讀取") {
            "無法辨識或不支援此影片格式，請改用外掛 SRT 字幕".to_string()
        } else {
            error
        }
    })?;
    let data: serde_json::Value =
        serde_json::from_slice(&output).map_err(|_| "無法解析影片字幕資訊".to_string())?;
    let mut tracks = Vec::new();
    let mut image_count = 0;
    let mut unknown_count = 0;
    for stream in data["streams"].as_array().into_iter().flatten() {
        if stream["codec_type"].as_str() != Some("subtitle") {
            continue;
        }
        if !matches!(
            stream["codec_name"].as_str(),
            Some(
                "subrip"
                    | "ass"
                    | "ssa"
                    | "mov_text"
                    | "webvtt"
                    | "text"
                    | "srt"
                    | "microdvd"
                    | "sami"
                    | "realtext"
                    | "subviewer"
                    | "subviewer1"
                    | "mpl2"
                    | "jacosub"
                    | "pjs"
                    | "vplayer"
            )
        ) {
            if matches!(
                stream["codec_name"].as_str(),
                Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
            ) {
                image_count += 1;
            } else {
                unknown_count += 1;
            }
            continue;
        }
        let Some(index) = stream["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
        else {
            continue;
        };
        let language = stream["tags"]["language"].as_str().unwrap_or("und");
        let name = match language.to_ascii_lowercase().as_str() {
            "zho" | "chi" | "zh" => "中文",
            "eng" | "en" => "英文",
            "jpn" | "ja" => "日文",
            "kor" | "ko" => "韓文",
            "fra" | "fre" | "fr" => "法文",
            "deu" | "ger" | "de" => "德文",
            "spa" | "es" => "西班牙文",
            "und" => "未知語言",
            _ => "其他語言",
        };
        let title = stream["tags"]["title"].as_str().unwrap_or("");
        let mut label = format!("{name} ({language})");
        if !title.is_empty() {
            label.push_str(&format!(" - {title}"));
        }
        if stream["disposition"]["forced"].as_i64() == Some(1) {
            label.push_str(" [強制]");
        }
        if stream["disposition"]["default"].as_i64() == Some(1) {
            label.push_str(" [預設]");
        }
        tracks.push(Track {
            index,
            label: label.chars().filter(|c| !c.is_control()).collect(),
        });
    }
    if tracks.is_empty() {
        return Err(if unknown_count > 0 {
            "影片的字幕格式不支援，請改用外掛 SRT 字幕"
        } else if image_count > 0 {
            "影片只有圖片字幕，無法直接讀取文字，請改用外掛 SRT 字幕"
        } else {
            "影片沒有內嵌字幕，請使用外掛 SRT 字幕"
        }
        .into());
    }
    Ok(tracks)
}

pub fn extract(path: &Path, track: &Track) -> Result<Vec<Cue>, String> {
    let path = local_path(path)?;
    let output = run(
        input_options(&mut Command::new("ffmpeg"))
            .arg("-i")
            .arg(path)
            .args(["-map", &format!("0:{}", track.index), "-f", "srt", "pipe:1"]),
        "ffmpeg",
    )?;
    let text = String::from_utf8(output).map_err(|_| "字幕文字不是有效的 UTF-8".to_string())?;
    let cues = srt::parse(&text).map_err(|_| "無法解析擷取的字幕".to_string())?;
    if cues.is_empty() {
        return Err("字幕軌沒有文字，請使用外掛 SRT 字幕".into());
    }
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_second_track() {
        for tool in ["ffmpeg", "ffprobe"] {
            assert!(Command::new(tool)
                .arg("-version")
                .output()
                .expect("缺少必要的影片工具")
                .status
                .success());
        }
        let dir = std::env::temp_dir().join(format!(
            "subtrans-video-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let a = dir.join("a.srt");
        let b = dir.join("b.srt");
        let video = dir.join("test.mkv");
        std::fs::write(&a, "1\n00:00:01,000 --> 00:00:02,000\nfirst\n\n").unwrap();
        std::fs::write(&b, "1\n00:00:01,000 --> 00:00:02,000\nsecond\n\n").unwrap();
        assert!(Command::new("ffmpeg")
            .args(["-v", "error", "-n", "-i"])
            .arg(&a)
            .arg("-i")
            .arg(&b)
            .args(["-map", "0:0", "-map", "1:0", "-c:s", "srt"])
            .arg(&video)
            .status()
            .unwrap()
            .success());
        let found = tracks(&video).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(extract(&video, &found[1]).unwrap()[0].original, "second");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
