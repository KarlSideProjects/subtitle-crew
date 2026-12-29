use crate::model::Cue;
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

fn timestamp(value: &str) -> Result<u64, String> {
    let parts: Vec<&str> = value.trim().split([':', ',']).collect();
    if parts.len() != 4 {
        return Err("Invalid timestamp".into());
    }
    let values: Vec<u64> = parts
        .iter()
        .map(|part| part.parse::<u64>())
        .collect::<Result<_, _>>()
        .map_err(|_| "Invalid timestamp")?;
    if values[1] >= 60 || values[2] >= 60 || values[3] >= 1000 {
        return Err("Invalid timestamp".into());
    }
    values[0]
        .checked_mul(3_600_000)
        .and_then(|hours| hours.checked_add(values[1] * 60_000 + values[2] * 1000 + values[3]))
        .ok_or_else(|| "Invalid timestamp".into())
}

pub fn parse(input: &str) -> Result<Vec<Cue>, String> {
    let normalized = input.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    let mut ids = HashSet::new();
    for block in normalized
        .split("\n\n")
        .filter(|block| !block.trim().is_empty())
    {
        let mut lines = block.lines();
        let id = lines
            .next()
            .ok_or("Missing index")?
            .trim()
            .parse()
            .map_err(|_| "Invalid index")?;
        let times = lines.next().ok_or("Missing time")?;
        let (start, end) = times.split_once(" --> ").ok_or("Invalid time range")?;
        let start_ms = timestamp(start)?;
        let end_ms = timestamp(end)?;
        if end_ms < start_ms {
            return Err("Invalid time range".into());
        }
        if !ids.insert(id) {
            return Err("Duplicate index".into());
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
    if translated.len() != cues.len()
        || cues.iter().zip(&translated).any(|(source, target)| {
            source.id != target.id
                || source.start_ms != target.start_ms
                || source.end_ms != target.end_ms
        })
    {
        return Err("Subtitle tracks do not match".into());
    }
    if cues
        .iter()
        .any(|cue| cue.locked || crate::engine::next_version(cue.version).is_none())
    {
        return Err("Subtitle is locked or version limit reached".into());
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
