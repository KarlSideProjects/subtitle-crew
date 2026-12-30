use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use subtitle_crew::{model::Cue, srt};

#[derive(Clone, Debug)]
pub struct Track {
    pub index: usize,
    pub label: String,
    pub language: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub duration_ms: Option<u64>,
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

pub fn run(command: &mut Command, tool: &str, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("已取消影片讀取".into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                format!("找不到 {tool}，請安裝 FFmpeg 並加入 PATH")
            } else {
                format!("無法啟動 {tool}：{error}")
            }
        })?;
    // Drain the pipe concurrently so large subtitle tracks cannot block the child.
    let mut stdout = child.stdout.take().expect("piped stdout");
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut data = Vec::new();
            stdout.read_to_end(&mut data).map(|_| data)
        });
        loop {
            let status = child.try_wait();
            if cancel.load(Ordering::Relaxed) || status.is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(status
                    .err()
                    .map_or_else(|| "已取消影片讀取".into(), |e| e.to_string()));
            }
            if let Ok(Some(status)) = status {
                if !status.success() {
                    return Err(format!("{tool} 無法讀取此影片或字幕軌"));
                }
                return reader
                    .join()
                    .map_err(|_| format!("無法讀取 {tool} 輸出"))?
                    .map_err(|e| e.to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    })
}

fn valid_language(code: &str) -> bool {
    let mut parts = code.split(['-', '_']);
    let Some(base) = parts.next() else {
        return false;
    };
    code.len() <= 63
        && (2..=3).contains(&base.len())
        && base.bytes().all(|c| c.is_ascii_alphabetic())
        && !matches!(base.to_ascii_lowercase().as_str(), "und" | "unk")
        && parts.all(|part| {
            !part.is_empty() && part.len() <= 8 && part.bytes().all(|c| c.is_ascii_alphanumeric())
        })
}

fn language_name(code: &str) -> &'static str {
    match code
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "zho" | "chi" | "zh" => "中文",
        "eng" | "en" => "英文",
        "jpn" | "ja" => "日文",
        "kor" | "ko" => "韓文",
        "fra" | "fre" | "fr" => "法文",
        "deu" | "ger" | "de" => "德文",
        "spa" | "es" => "西班牙文",
        "tel" | "te" => "泰盧固文",
        "hin" | "hi" => "印地文",
        "tam" | "ta" => "泰米爾文",
        "ita" | "it" => "義大利文",
        "por" | "pt" => "葡萄牙文",
        "rus" | "ru" => "俄文",
        "tha" | "th" => "泰文",
        "vie" | "vi" => "越南文",
        "ind" | "id" => "印尼文",
        "ara" | "ar" => "阿拉伯文",
        _ => "其他語言",
    }
}

pub fn preferred(tracks: &[Track]) -> Option<usize> {
    tracks
        .iter()
        .min_by_key(|track| {
            let english = track.language.as_deref().is_some_and(|language| {
                matches!(language.split(['-', '_']).next(), Some("en" | "eng"))
            });
            if english && !track.forced {
                0
            } else if english {
                1
            } else if track.default {
                2
            } else {
                3
            }
        })
        .map(|track| track.index)
}

#[derive(serde::Deserialize)]
struct Probe {
    streams: Vec<serde_json::Value>,
    #[serde(default)]
    format: serde_json::Value,
}

fn probe_streams(path: &Path, cancel: &AtomicBool) -> Result<Probe, String> {
    let path = local_path(path)?;
    let output = run(
        input_options(&mut crate::dependencies::command("ffprobe"))
            .args(["-show_streams", "-show_format", "-of", "json"])
            .arg(path),
        "ffprobe",
        cancel,
    )
    .map_err(|error| {
        if error.starts_with("ffprobe 無法讀取") {
            "無法辨識或不支援此影片格式，請改用外掛 SRT 字幕".to_string()
        } else {
            error
        }
    })?;
    serde_json::from_slice::<Probe>(&output).map_err(|_| "無法解析影片軌道資訊".into())
}

fn track_info(stream: &serde_json::Value) -> Result<Track, String> {
    let index = stream["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("無法辨識影片軌道編號")?;
    let raw = stream["tags"]["language"].as_str().unwrap_or("und");
    let language = valid_language(raw).then(|| raw.to_ascii_lowercase());
    let name = language
        .as_deref()
        .map(language_name)
        .unwrap_or("未知語言（自動判讀）");
    let mut label = format!("{name} ({})", language.as_deref().unwrap_or("und"));
    let title: String = stream["tags"]["title"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    if !title.is_empty() {
        label.push_str(&format!(" - {title}"));
    }
    let forced = stream["disposition"]["forced"].as_i64() == Some(1);
    let default = stream["disposition"]["default"].as_i64() == Some(1);
    if forced {
        label.push_str(" [強制]");
    }
    if default {
        label.push_str(" [影片預設]");
    }
    Ok(Track {
        index,
        label,
        language,
        default,
        forced,
        duration_ms: None,
    })
}

pub fn tracks(path: &Path) -> Result<Vec<Track>, String> {
    tracks_for_import(path, &AtomicBool::new(false))
}

pub fn tracks_for_import(path: &Path, cancel: &AtomicBool) -> Result<Vec<Track>, String> {
    let mut tracks = Vec::new();
    let mut image_count = 0;
    let mut unknown_count = 0;
    for stream in probe_streams(path, cancel)?.streams {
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
        tracks.push(track_info(&stream)?);
    }
    if tracks.is_empty() {
        if unknown_count > 0 {
            return Err("影片的字幕格式不支援，請改用外掛 SRT 字幕".into());
        }
        if image_count > 0 {
            return Err("影片只有圖片字幕，無法直接讀取文字，請改用外掛 SRT 字幕".into());
        }
    }
    Ok(tracks)
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_str()?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn audio_duration_ms(stream: &serde_json::Value, format: &serde_json::Value) -> Option<u64> {
    fn millis(seconds: f64) -> Option<u64> {
        let value = (seconds * 1000.).round();
        (value > 0. && value < u64::MAX as f64).then_some(value as u64)
    }
    let origin = number(&format["start_time"]).unwrap_or_default();
    number(&stream["duration"])
        .filter(|duration| *duration > 0.)
        .and_then(|duration| {
            millis(duration + number(&stream["start_time"]).unwrap_or(origin) - origin)
        })
        .or_else(|| {
            // Matroska can store the end timestamp as an audio stream tag.
            let tag = stream["tags"]["DURATION"].as_str()?;
            let (hours, rest) = tag.split_once(':')?;
            let (minutes, seconds) = rest.split_once(':')?;
            let hours = f64::from(hours.parse::<u32>().ok()?);
            let minutes = f64::from(minutes.parse::<u8>().ok()?);
            let seconds = seconds.parse::<f64>().ok()?;
            if minutes >= 60. || !(0. ..60.).contains(&seconds) {
                return None;
            }
            millis(hours * 3600. + minutes * 60. + seconds - origin)
        })
        .or_else(|| number(&format["duration"]).and_then(millis))
}

pub fn audio_tracks(path: &Path, cancel: &AtomicBool) -> Result<Vec<Track>, String> {
    probed_audio_tracks(&probe_streams(path, cancel)?)
}

fn probed_audio_tracks(probe: &Probe) -> Result<Vec<Track>, String> {
    let tracks = probe
        .streams
        .iter()
        .filter(|stream| stream["codec_type"].as_str() == Some("audio"))
        .enumerate()
        .map(|(i, stream)| {
            let mut track = track_info(stream)?;
            track.label = format!("音軌 {} · {}", i + 1, track.label);
            track.duration_ms = audio_duration_ms(stream, &probe.format);
            Ok(track)
        })
        .collect::<Result<Vec<_>, String>>()?;
    if tracks.is_empty() {
        return Err("影片沒有音軌，無法辨識語音。請匯入外掛 SRT 字幕。".into());
    }
    Ok(tracks)
}

pub struct Overlay<'a> {
    pub dir: &'a Path,
    pub style: subtitle_crew::ass::Style,
    pub track: subtitle_crew::ass::Track,
    pub cues: &'a [Cue],
    pub speed: f64,
}

impl Overlay<'_> {
    #[cfg(not(windows))]
    fn filter(&self) -> Result<String, String> {
        let data = subtitle_crew::ass::encode(self.cues, self.style, self.track)?;
        std::fs::write(self.dir.join("preview.ass"), data).map_err(|e| e.to_string())?;
        Ok("scale=-2:720,ass=preview.ass".into())
    }

    // The Windows runtime has drawtext but no libass. Text stays outside the filter language.
    #[cfg(windows)]
    fn filter(&self) -> Result<String, String> {
        let s = self.style.normalized();
        let fonts = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .ok_or("找不到系統字型")?
            .join("Fonts");
        let preferred = if s.serif {
            "mingliu.ttc"
        } else if s.bold {
            "msjhbd.ttc"
        } else {
            "msjh.ttc"
        };
        let font = [
            preferred,
            "msjh.ttc",
            "msyh.ttc",
            "mingliu.ttc",
            "meiryo.ttc",
            "arial.ttf",
        ]
        .into_iter()
        .map(|name| fonts.join(name))
        .find(|file| file.is_file())
        .ok_or("找不到預覽用字型")?;
        let font = font.to_string_lossy().replace('\\', "/");
        if !font
            .chars()
            .all(|c| c.is_alphanumeric() || " :./_-".contains(c))
        {
            return Err("字型位置無法用於預覽".into());
        }
        let font = font.replace(':', r"\:");
        let mut filters = vec!["scale=-2:720".to_string()];
        let y = if s.top {
            s.margin.to_string()
        } else {
            format!("h-text_h-{}", s.margin)
        };
        for (i, c) in self.cues.iter().enumerate() {
            let text = subtitle_crew::ass::layout(c, self.track, s);
            if text.is_empty() {
                continue;
            }
            let file = format!("line{i}.txt");
            std::fs::write(self.dir.join(&file), text).map_err(|e| e.to_string())?;
            filters.push(format!("drawtext=fontfile='{font}':textfile={file}:expansion=none:fontsize={}:fontcolor=0x{:06x}:box=1:boxcolor=0x{:06x}@{:.2}:boxborderw=3:x=(w-text_w)/2:y={y}:enable='gte(t,{:.3})*lt(t,{:.3})'",s.size,s.ink,s.paper,s.opacity as f64/100.,c.start_ms as f64/1000.,c.end_ms as f64/1000.));
        }
        Ok(filters.join(","))
    }
}

pub fn review_playback_command(
    path: &Path,
    asr_stream: Option<usize>,
    asr_label: Option<&str>,
    start_ms: u64,
    duration_ms: u64,
    overlay: Option<Overlay<'_>>,
) -> Result<Command, String> {
    let path = local_path(path)?;
    let probe = probe_streams(&path, &AtomicBool::new(false))?;
    let duration = duration_ms as f64 / 1000.0;
    let seek = start_ms as f64 / 1000.0;
    let start = number(&probe.format["start_time"]).unwrap_or_default() + seek;
    // ffplay can seek back to a keyframe, so trim both streams on the video timeline.
    let range = format!("start={start:.6}:end={:.6}", start + duration);
    let mut command = crate::dependencies::command("ffplay");
    let mut vf = format!("trim={range}");
    let mut af = format!("atrim={range}");
    if let Some(overlay) = overlay {
        let speed = overlay.speed;
        let origin = start - seek;
        let filter = overlay.filter()?;
        command.current_dir(overlay.dir).arg("-sn");
        vf.push_str(&format!(
            ",setpts=PTS-({origin:.6})/TB,{filter},setpts=(PTS-{seek:.6}/TB)/{speed}"
        ));
        af.push_str(&format!(
            ",asetpts=(PTS-({start:.6})/TB)/{speed},atempo={speed}"
        ));
    }
    input_options(&mut command).args([
        "-noinfbuf",
        "-autoexit",
        "-x",
        "640",
        "-y",
        "360",
        "-window_title",
        "字幕小隊・片段播放",
        "-ss",
        &format!("{seek:.3}"),
        "-t",
        &format!("{duration:.3}"),
        "-vf",
        &vf,
        "-af",
        &af,
    ]);
    if asr_stream.is_some() || asr_label.is_some() {
        let tracks = probed_audio_tracks(&probe)?;
        let index = match asr_stream {
            Some(index) if tracks.iter().any(|track| track.index == index) => index,
            Some(_) => return Err("影片已找不到辨識時選用的音軌".into()),
            None => tracks
                .iter()
                .find(|track| {
                    asr_label.is_some_and(|label| {
                        label == track.label
                            || label
                                .split_once(" · ")
                                .is_some_and(|(_, original)| original == track.label)
                    })
                })
                .map(|track| track.index)
                .ok_or(
                    "無法確認舊專案的辨識音軌。請在影片播放器手動選軌，核對原音後再回來審校。",
                )?,
        };
        command.args(["-ast", &index.to_string()]);
    }
    command.arg("-i").arg(path);
    Ok(command)
}

pub fn audio_command(path: &Path, track: &Track, wav: &Path) -> Result<Command, String> {
    let path = local_path(path)?;
    if !std::fs::symlink_metadata(wav).is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
    {
        return Err("無法建立新的音訊暫存檔".into());
    }
    let mut command = crate::dependencies::command("ffmpeg");
    // WAV starts at zero, so pad delayed audio to match the film timeline.
    input_options(&mut command).args(["-nostdin", "-n", "-copyts", "-start_at_zero"]);
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        command.arg("-re");
    }
    command.arg("-i").arg(path).args([
        "-map",
        &format!("0:{}", track.index),
        "-vn",
        "-sn",
        "-dn",
        "-map_metadata",
        "-1",
        "-af",
        "aresample=16000:async=1:first_pts=0",
        "-ac",
        "1",
        "-c:a",
        "pcm_s16le",
        "-f",
        "wav",
    ]);
    #[cfg(test)]
    if crate::smoke_endpoint().is_some() {
        command.args(["-flush_packets", "1"]);
    }
    command.arg(wav);
    Ok(command)
}

fn wav_data_start(wav: &Path) -> Option<u64> {
    let mut wav = File::open(wav).ok()?;
    let mut header = [0; 12];
    wav.read_exact(&mut header).ok()?;
    if !matches!(&header[..4], b"RIFF" | b"RF64") || &header[8..] != b"WAVE" {
        return None;
    }
    loop {
        let mut chunk = [0; 8];
        wav.read_exact(&mut chunk).ok()?;
        if &chunk[..4] == b"data" {
            return wav.stream_position().ok();
        }
        let length = i64::from(u32::from_le_bytes(chunk[4..].try_into().ok()?));
        wav.seek(SeekFrom::Current(length + length % 2)).ok()?;
    }
}

pub fn extracted_audio_ms(wav: &Path, data_start: &mut Option<u64>) -> Option<u64> {
    if data_start.is_none() {
        *data_start = wav_data_start(wav);
    }
    let length = std::fs::metadata(wav).ok()?.len();
    // The extractor always writes 16 kHz mono s16 PCM, which uses 32 bytes per millisecond.
    Some(length.saturating_sub((*data_start)?) / 32)
}

pub fn extract(path: &Path, track: &Track, cancel: &AtomicBool) -> Result<Vec<Cue>, String> {
    let path = local_path(path)?;
    let output = run(
        input_options(&mut crate::dependencies::command("ffmpeg"))
            .arg("-i")
            .arg(path)
            .args(["-map", &format!("0:{}", track.index), "-f", "srt", "pipe:1"]),
        "ffmpeg",
        cancel,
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
    fn language_codes_and_preferred_track() {
        assert_eq!(super::language_name("en-US"), "英文");
        assert_eq!(super::language_name("tel"), "泰盧固文");
        assert_eq!(super::language_name("xyz"), "其他語言");
        assert_eq!(super::language_name("ita"), "義大利文");
        assert_eq!(super::language_name("por-BR"), "葡萄牙文");
        assert!(!super::valid_language(&format!("en-{}", "a-".repeat(40))));
        assert!(!super::valid_language("und"));
        assert!(!super::valid_language("en\nINJECT"));
        assert!(super::valid_language("zh-Hant"));
        let track = |index, language: Option<&str>, default, forced| super::Track {
            index,
            label: String::new(),
            language: language.map(str::to_owned),
            default,
            forced,
            duration_ms: None,
        };
        let mut tracks = vec![
            track(2, Some("ja"), true, false),
            track(5, Some("en"), false, true),
            track(9, Some("en-us"), false, false),
        ];
        assert_eq!(super::preferred(&tracks), Some(9));
        tracks.truncate(1);
        assert_eq!(super::preferred(&tracks), Some(2));
        tracks[0].default = false;
        assert_eq!(super::preferred(&tracks), Some(2));
        assert_eq!(super::preferred(&[]), None);
    }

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
        assert_eq!(
            extract(&video, &found[1], &AtomicBool::new(false)).unwrap()[0].original,
            "second"
        );
        assert!(audio_tracks(&video, &AtomicBool::new(false))
            .unwrap_err()
            .contains("沒有音軌"));
        #[cfg(target_os = "linux")]
        {
            let cues = extract(&video, &found[0], &AtomicBool::new(false)).unwrap();
            let overlay = Overlay {
                dir: &dir,
                style: Default::default(),
                track: subtitle_crew::ass::Track::Original,
                cues: &cues,
                speed: 1.,
            };
            let preview = review_playback_command(&video, None, None, 0, 2_000, Some(overlay));
            assert!(preview.unwrap().get_args().any(|arg| arg == "-sn"));
            let playback = review_playback_command(&video, None, None, 0, 2_000, None);
            assert!(!playback.unwrap().get_args().any(|arg| arg == "-sn"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn estimates_audio_duration_on_the_extracted_timeline() {
        use serde_json::json;
        assert_eq!(
            audio_duration_ms(
                &json!({"start_time":"2.5","duration":"1.2"}),
                &json!({"start_time":"2","duration":"4"})
            ),
            Some(1700)
        );
        assert_eq!(
            audio_duration_ms(&json!({"duration":"N/A"}), &json!({"duration":"3.5"})),
            Some(3500)
        );
        assert_eq!(
            audio_duration_ms(&json!({"duration":"NaN"}), &json!({"duration":"-1"})),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ass_default_renders_white_on_black_at_the_right_time() {
        let dir = tempfile::tempdir().unwrap();
        let cue = Cue {
            id: 1,
            start_ms: 500,
            end_ms: 1500,
            translation: "<i>字幕</i>{\\b1}&lt;b&gt;測試&lt;/b&gt;".into(),
            ..Default::default()
        };
        let overlay = Overlay {
            dir: dir.path(),
            style: Default::default(),
            track: subtitle_crew::ass::Track::Translated,
            cues: &[cue],
            speed: 1.,
        };
        let filter = overlay.filter().unwrap();
        assert!(std::fs::read_to_string(dir.path().join("preview.ass"))
            .unwrap()
            .ends_with(",,字幕測試\n"));
        let result = Command::new("ffmpeg")
            .current_dir(dir.path())
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=gray:s=1280x720:r=1:d=3",
                "-vf",
                &filter,
                "-pix_fmt",
                "gray",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let (frames, remainder) = result.stdout.as_chunks::<{ 1280 * 720 }>();
        assert!(remainder.is_empty());
        assert_eq!(frames.len(), 3);
        assert!(frames[0] == frames[2] && frames[0].iter().all(|p| (110..145).contains(p)));
        assert!(frames[1].iter().any(|&p| p <= 20) && frames[1].iter().any(|&p| p >= 230));
    }

    #[test]
    fn wav_progress_counts_only_audio_bytes() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("audio.wav");
        let mut data_start = None;
        assert_eq!(extracted_audio_ms(&wav, &mut data_start), None);
        let mut stream = File::create(&wav).unwrap();
        stream
            .write_all(b"RIFF\0\0\0\0WAVEJUNK\x03\0\0\0AB")
            .unwrap();
        assert_eq!(extracted_audio_ms(&wav, &mut data_start), None);
        stream.write_all(b"C\0data\xff\xff\xff\xff").unwrap();
        assert_eq!(extracted_audio_ms(&wav, &mut data_start), Some(0));
        stream.write_all(&[0; 32_000]).unwrap();
        assert_eq!(extracted_audio_ms(&wav, &mut data_start), Some(1000));
        stream.write_all(&[0; 3200]).unwrap();
        assert_eq!(extracted_audio_ms(&wav, &mut data_start), Some(1100));
    }

    #[test]
    fn extracts_selected_audio_with_its_original_delay() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("雙音軌 測試.mkv");
        let wav = dir.path().join("第二軌.wav");
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-n"])
            .args(["-f", "lavfi", "-i", "color=s=32x32:d=2"])
            .args(["-f", "lavfi", "-i", "sine=frequency=330:duration=1"])
            .args([
                "-itsoffset",
                "0.5",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:duration=1",
            ])
            .args(["-map", "0:v", "-map", "1:a", "-map", "2:a"])
            .args(["-metadata:s:a:0", "language=eng"])
            .args(["-metadata:s:a:1", "language=jpn"])
            .args(["-metadata:s:a:1", "title=測試音軌"])
            .args(["-disposition:a:0", "default", "-disposition:a:1", "0"])
            .args(["-c:v", "mpeg4", "-c:a", "pcm_s16le"])
            .args(["-output_ts_offset", "2"])
            .arg(&video)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(tracks(&video).unwrap().is_empty());
        let audio = audio_tracks(&video, &AtomicBool::new(false)).unwrap();
        assert_eq!(audio.len(), 2);
        assert!(audio[0].default);
        assert_eq!(audio[1].index, 2);
        assert_eq!(audio[1].duration_ms, Some(1500));
        assert_eq!(audio[1].language.as_deref(), Some("jpn"));
        assert_eq!(audio[1].label, "音軌 2 · 日文 (jpn) - 測試音軌");
        let project = subtitle_crew::model::Project {
            asr_track: Some(audio[1].label.clone()),
            asr_audio_stream: Some(audio[1].index),
            ..Default::default()
        };
        let snapshot = dir.path().join("辨識進度.json");
        subtitle_crew::engine::save(&snapshot, &project).unwrap();
        let loaded = subtitle_crew::engine::load(&snapshot).unwrap();
        assert_eq!(loaded.asr_audio_stream, Some(2));
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(snapshot).unwrap()).unwrap();
        saved.as_object_mut().unwrap().remove("asr_audio_stream");
        let old: subtitle_crew::model::Project = serde_json::from_value(saved).unwrap();
        assert_eq!(old.asr_audio_stream, None);
        let old_label = format!("CPU · {}", old.asr_track.unwrap());
        let old_command =
            review_playback_command(&video, None, Some(&old_label), 0, 1800, None).unwrap();
        assert!(old_command
            .get_args()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|args| args == ["-ast", "2"]));
        assert!(review_playback_command(&video, None, Some("來源不明"), 0, 1800, None).is_err());
        assert!(review_playback_command(&video, Some(0), Some(&old_label), 0, 1800, None).is_err());
        let command = review_playback_command(
            &video,
            loaded.asr_audio_stream,
            loaded.asr_track.as_deref(),
            650,
            250,
            None,
        )
        .unwrap();
        assert!(command
            .get_args()
            .collect::<Vec<_>>()
            .windows(2)
            .any(|args| args == ["-ast", "2"]));
        #[cfg(target_os = "linux")]
        {
            let mut command = command;
            let audio_filter = command
                .get_args()
                .collect::<Vec<_>>()
                .windows(2)
                .find(|args| args[0] == "-af")
                .unwrap()[1]
                .to_string_lossy();
            let stats = format!("{audio_filter},astats");
            let playback = command
                .env("SDL_AUDIODRIVER", "dummy")
                .args(["-v", "info", "-vn", "-nodisp", "-af", &stats])
                .output()
                .unwrap();
            assert!(playback.status.success());
            let log = String::from_utf8_lossy(&playback.stderr);
            assert!(
                log.lines().any(|line| {
                    line.split_once("Zero crossings: ")
                        .and_then(|(_, count)| count.parse::<usize>().ok())
                        .is_some_and(|count| (430..=450).contains(&count))
                }),
                "預期 ffplay 播放第二軌的 880 Hz：{log}"
            );
        }
        assert!(audio_command(&video, &audio[1], &wav)
            .unwrap()
            .status()
            .unwrap()
            .success());
        assert!(matches!(
            extracted_audio_ms(&wav, &mut None),
            Some(1499..=1501)
        ));
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&wav)
            .args(["-f", "s16le", "pipe:1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let (samples, remainder) = output.stdout.as_chunks::<2>();
        assert!(remainder.is_empty());
        let samples: Vec<_> = samples.iter().copied().map(i16::from_le_bytes).collect();
        assert!((23970..=24030).contains(&samples.len()));
        assert!(samples[..7950].iter().all(|&s| s == 0));
        let cycles = samples[8800..16800]
            .windows(2)
            .filter(|w| w[0] <= 0 && w[1] > 0)
            .count();
        assert!(
            (438..=442).contains(&cycles),
            "期望第二軌的 880 Hz，得到 {cycles} 個週期"
        );
        assert!(audio_command(&video, &audio[1], &wav).is_err());
        assert!(tracks(&dir.path().join("不存在的影片.mkv")).is_err());
    }
}

pub fn fps(path: &Path, cancel: &AtomicBool) -> Option<(u32, u32)> {
    let path = local_path(path).ok()?;
    let output = run(
        input_options(&mut crate::dependencies::command("ffprobe"))
            .args([
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=avg_frame_rate,r_frame_rate",
                "-of",
                "json",
            ])
            .arg(&path),
        "ffprobe",
        cancel,
    )
    .ok()?;
    let data: serde_json::Value = serde_json::from_slice(&output).ok()?;
    let stream = data["streams"].as_array()?.first()?;
    let parse = |value: &str| {
        let (n, d) = value.split_once('/')?;
        let n = n.parse::<u32>().ok()?;
        let d = d.parse::<u32>().ok()?;
        (n > 0 && d > 0).then_some((n, d))
    };
    let avg = parse(stream["avg_frame_rate"].as_str()?)?;
    let rate = parse(stream["r_frame_rate"].as_str()?)?;
    if u64::from(avg.0) * u64::from(rate.1) != u64::from(rate.0) * u64::from(avg.1) {
        return None;
    }
    let frames = run(
        input_options(&mut crate::dependencies::command("ffprobe"))
            .args([
                "-select_streams",
                "v:0",
                "-show_packets",
                "-show_entries",
                "packet=pts_time",
                "-of",
                "csv=p=0",
            ])
            .arg(path),
        "ffprobe",
        cancel,
    )
    .ok()?;
    let text = std::str::from_utf8(&frames).ok()?;
    if timestamps_match(text, avg) {
        Some(avg)
    } else {
        None
    }
}

fn timestamps_match(text: &str, avg: (u32, u32)) -> bool {
    let mut timestamps = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let Some(timestamp) = line.split(',').next().and_then(|s| s.parse::<f64>().ok()) else {
            return false;
        };
        if !timestamp.is_finite() {
            return false;
        }
        timestamps.push(timestamp);
    }
    timestamps.sort_by(f64::total_cmp);
    let Some(&origin) = timestamps.first() else {
        return false;
    };
    if timestamps.len() < 2 || avg.0 == 0 || avg.1 == 0 {
        return false;
    }
    for (i, &timestamp) in timestamps.iter().enumerate() {
        if i > 0 && timestamp <= timestamps[i - 1] {
            return false;
        }
        let expected = origin + i as f64 * f64::from(avg.1) / f64::from(avg.0);
        if (timestamp - expected).abs() > 0.002 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod fps_tests {
    use super::*;
    #[test]
    fn packet_timestamps_detect_vfr_and_duplicates() {
        assert!(timestamps_match("-0.500\n-0.417\n-0.458\n", (24, 1)));
        assert!(!timestamps_match("0\n0.041667\n0.12\n", (24, 1)));
        assert!(!timestamps_match("0\n0.041667\n0.041667\n", (24, 1)));
    }
}
