use crate::model::Cue;
use regex::Regex;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

fn timestamp(value: &str) -> Option<u64> {
    let parts: Vec<&str> = value.trim().split([':', ',']).collect();
    if parts.len() != 4 {
        return None;
    }
    let values: Vec<u64> = parts
        .iter()
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    if values[1] >= 60 || values[2] >= 60 || values[3] >= 1000 {
        return None;
    }
    values[0]
        .checked_mul(3_600_000)?
        .checked_add(values[1] * 60_000 + values[2] * 1000 + values[3])
}

pub fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| match error.kind() {
        ErrorKind::InvalidData => "字幕檔不是 UTF-8（可能是 Big5），請另存成 UTF-8 再開".into(),
        ErrorKind::NotFound => "找不到這個字幕檔，可能已搬走或改名".into(),
        ErrorKind::PermissionDenied => "沒有權限讀取這個字幕檔".into(),
        _ => format!("無法讀取字幕檔：{error}"),
    })
}

pub fn parse(input: &str) -> Result<Vec<Cue>, String> {
    let normalized = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    let mut ids = HashSet::new();
    for (position, block) in normalized
        .split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .enumerate()
    {
        let position = position + 1;
        let mut lines = block.lines();
        let id = lines
            .next()
            .and_then(|line| line.trim().parse().ok())
            .ok_or_else(|| format!("第 {position} 段開頭不是字幕編號，請確認這是 SRT 字幕檔"))?;
        let (start_ms, end_ms) = lines
            .next()
            .and_then(|times| times.split_once(" --> "))
            .and_then(|(start, end)| Some((timestamp(start)?, timestamp(end)?)))
            .ok_or_else(|| {
                format!("第 {position} 段的時間格式不對，應該像 00:00:01,000 --> 00:00:02,000")
            })?;
        if end_ms < start_ms {
            return Err(format!("第 {position} 段的結束時間早於開始時間"));
        }
        if !ids.insert(id) {
            return Err(format!("第 {position} 段的字幕編號 {id} 重複了"));
        }
        cues.push(Cue {
            id,
            start_ms,
            end_ms,
            original: lines.collect::<Vec<_>>().join("\n"),
            ..Default::default()
        });
    }
    Ok(cues)
}

pub fn format_time(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub(crate) fn markup() -> &'static Regex {
    static MARKUP: OnceLock<Regex> = OnceLock::new();
    MARKUP.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)",
            r"</?(?:[bius]|font)(?:[\t ][^<>\r\n]*)?/?>",
            r"|&lt;/?(?:[bius]|font)(?:[\t ](?:[^&\r\n]|&(?:quot|apos|amp|#[0-9]+|\#x[0-9a-f]+);)*)?/?&gt;",
            r"|\{\\[^{}\r\n]+\}",
        ))
        .expect("valid subtitle markup regex")
    })
}

pub fn plain_text(input: &str) -> String {
    // An empty line inside an SRT cue would split it into separate blocks.
    markup()
        .replace_all(input, "")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn display_translation(cue: &Cue) -> String {
    if cue.locked {
        cue.translation.clone()
    } else {
        crate::voice::translated(&cue.translation)
    }
}

pub fn translated_text(cue: &Cue) -> String {
    plain_text(&display_translation(cue))
}

pub fn export(cues: &[Cue], translated: bool) -> String {
    cues.iter()
        .filter_map(|cue| {
            let text = if translated {
                let text = translated_text(cue);
                if text.is_empty() {
                    return None;
                }
                std::borrow::Cow::Owned(text)
            } else {
                std::borrow::Cow::Borrowed(cue.original.as_str())
            };
            Some(format!(
                "{}\n{} --> {}\n{}\n\n",
                cue.id,
                format_time(cue.start_ms),
                format_time(cue.end_ms),
                text
            ))
        })
        .collect()
}

pub fn pair_translation(cues: &mut [Cue], input: &str) -> Result<(), String> {
    let translated = parse(input)?;
    if translated.len() != cues.len() {
        return Err(format!(
            "譯文有 {} 句，原文有 {} 句，請確認是同一部影片的字幕",
            translated.len(),
            cues.len()
        ));
    }
    if let Some((source, _)) = cues.iter().zip(&translated).find(|(source, target)| {
        source.id != target.id
            || source.start_ms != target.start_ms
            || source.end_ms != target.end_ms
    }) {
        return Err(format!(
            "譯文和原文對不上，從原文第 {} 句開始編號或時間不同",
            source.id
        ));
    }
    if let Some(cue) = cues.iter().find(|cue| cue.locked) {
        return Err(format!("第 {} 句已鎖定，請先解除鎖定再匯入譯文", cue.id));
    }
    if let Some(cue) = cues
        .iter()
        .find(|cue| crate::engine::next_version(cue.version).is_none())
    {
        return Err(format!("第 {} 句的修改次數已達上限，無法匯入譯文", cue.id));
    }
    for (source, target) in cues.iter_mut().zip(translated) {
        source.translation = target.original;
        source.version =
            crate::engine::next_version(source.version).expect("versions checked above");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_files_explain_which_part_is_wrong() {
        let good = "1\n00:00:01,000 --> 00:00:02,000\n你好\n\n";
        for (bad, reason) in [
            ("not a subtitle", "第 2 段開頭不是字幕編號"),
            ("2", "第 2 段的時間格式不對"),
            ("2\n00:00:03 --> 00:00:04", "第 2 段的時間格式不對"),
            ("2\n00:99:03,000 --> 00:99:04,000", "第 2 段的時間格式不對"),
            (
                "2\n99999999999999999:00:03,000 --> 00:00:04,000",
                "第 2 段的時間格式不對",
            ),
            (
                "2\n00:00:04,000 --> 00:00:03,000",
                "第 2 段的結束時間早於開始時間",
            ),
            (
                "1\n00:00:03,000 --> 00:00:04,000",
                "第 2 段的字幕編號 1 重複了",
            ),
        ] {
            let error = parse(&format!("{good}{bad}")).unwrap_err();
            assert!(error.starts_with(reason), "{error}");
        }
    }
    #[test]
    fn unreadable_files_and_mismatched_translations_explain_why() {
        let path =
            std::env::temp_dir().join(format!("subtitle-crew-big5-{}.srt", std::process::id()));
        assert!(read(&path).unwrap_err().contains("找不到"));
        // "你好" in Big5.
        std::fs::write(
            &path,
            b"1\n00:00:01,000 --> 00:00:02,000\n\xa7\x41\xa6\x6e\n",
        )
        .unwrap();
        let error = read(&path).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert!(error.contains("Big5"));

        let first = "1\n00:00:01,000 --> 00:00:02,000\n一\n\n";
        let mut cues = parse(&format!("{first}2\n00:00:03,000 --> 00:00:04,000\n二")).unwrap();
        let shifted = format!("{first}2\n00:00:03,500 --> 00:00:04,000\n二");
        assert!(pair_translation(&mut cues, first)
            .unwrap_err()
            .starts_with("譯文有 1 句，原文有 2 句"));
        assert!(pair_translation(&mut cues, &shifted)
            .unwrap_err()
            .contains("第 2 句開始"));
        cues[1].locked = true;
        let same = export(&cues, false);
        assert!(pair_translation(&mut cues, &same)
            .unwrap_err()
            .starts_with("第 2 句已鎖定"));
        cues[1].locked = false;
        cues[0].version = u64::MAX;
        assert!(pair_translation(&mut cues, &same)
            .unwrap_err()
            .starts_with("第 1 句的修改次數"));
    }
    #[test]
    fn pairing_missing_cue_does_not_modify_existing_translations() {
        let mut cues = vec![
            Cue {
                id: 1,
                start_ms: 1000,
                end_ms: 2000,
                translation: "old".into(),
                version: 3,
                ..Default::default()
            },
            Cue {
                id: 2,
                start_ms: 3000,
                end_ms: 4000,
                translation: "kept".into(),
                version: 2,
                ..Default::default()
            },
        ];
        let input = "1\n00:00:01,000 --> 00:00:02,000\nnew\n\n";
        assert!(pair_translation(&mut cues, input).is_err());
        assert_eq!(cues[0].translation, "old");
        assert_eq!(cues[0].version, 3);
        assert_eq!(cues[1].translation, "kept");
        assert_eq!(cues[1].version, 2);
    }

    #[test]
    fn pairing_rejects_version_limit_and_locked_cues_atomically() {
        let input =
            "1\n00:00:01,000 --> 00:00:02,000\nnew\n\n2\n00:00:03,000 --> 00:00:04,000\nnew\n\n";
        let mut cues = parse(input).unwrap();
        cues[1].version = u64::MAX - 1;
        let before = serde_json::to_value(&cues).unwrap();
        assert!(pair_translation(&mut cues, input).is_err());
        assert_eq!(before, serde_json::to_value(&cues).unwrap());
        cues[1].version = u64::MAX - 2;
        cues[1].locked = true;
        let before = serde_json::to_value(&cues).unwrap();
        assert!(pair_translation(&mut cues, input).is_err());
        assert_eq!(before, serde_json::to_value(&cues).unwrap());
        cues[1].locked = false;
        assert!(pair_translation(&mut cues, input).is_ok());
        assert_eq!(cues[1].version, u64::MAX - 1);
    }

    #[test]
    fn trailing_model_newline_does_not_hide_next_index() {
        let input="5\n00:00:00,000 --> 00:00:02,000\nFirst\n\n8\n00:00:02,000 --> 00:00:04,000\nSecond\n\n";
        let mut cues = parse(input).unwrap();
        cues[0].translation = "說話聲\n你好。\r\n".into();
        cues[1].translation = "再見。".into();
        let result = parse(&export(&cues, true)).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].original, "說話聲\n你好。");
        assert_eq!(result[1].id, 8);
        assert_eq!(result[1].original, "再見。");
        assert!(cues[0].translation.ends_with("\r\n"));
        assert_eq!(export(&cues, false), input);
    }

    #[test]
    fn translation_export_removes_only_subtitle_markup_and_empty_lines() {
        let input = concat!(
            "1\n00:00:00,000 --> 00:00:00,500\nUntranslated\n\n",
            "2\n00:00:00,500 --> 00:00:01,000\nMissing translation\n\n",
            "5\n00:00:01,250 --> 00:00:03,010\n<i>Original</i>\n\n",
        );
        let mut cues = parse(input).unwrap();
        cues[1].translation = "<i> </i>".into();
        cues[2].translation = "<I>你好</I> <font color=\"red\">朋友</font>\r\n<i> </i>\r\n{\\i1}&lt;font color=&quot;red&quot;&gt;留下&lt;/font&gt; 2 < 3 > 1 <代碼>".into();
        let translation = &cues[2].translation;
        let output = parse(&export(&cues, true)).unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].original, "你好 朋友\n留下 2 < 3 > 1 <代碼>");
        assert_eq!(
            (output[0].id, output[0].start_ms, output[0].end_ms),
            (5, 1250, 3010)
        );
        assert_eq!(export(&cues, false), input);
        assert!(translation.contains("<I>你好</I>"));
        assert!(plain_text("<i> </i>\n{\\i0}").is_empty());
    }

    #[test]
    fn round_trip() {
        let input = "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n";
        assert_eq!(export(&parse(input).unwrap(), false), input);
    }
}
