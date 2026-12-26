use std::{env, fs, process::ExitCode};
use subtitle_crew::{
    model::Cue,
    qa::{evidence, semantic},
    srt,
};

fn pair(source: &str, translated: &str) -> Result<Vec<Cue>, String> {
    let mut cues = srt::parse(source)?;
    let translations = srt::parse(translated)?;
    if cues.is_empty() || cues.len() != translations.len() {
        return Err("字幕不可為空，且原文與譯文數量必須相同".into());
    }
    if cues
        .windows(2)
        .any(|pair| pair[0].start_ms > pair[1].start_ms)
        || cues.iter().zip(&translations).any(|(source, target)| {
            source.id != target.id
                || source.start_ms != target.start_ms
                || source.end_ms != target.end_ms
                || source.original.trim().is_empty()
                || target.original.trim().is_empty()
        })
    {
        return Err("字幕內容、編號或時間順序不符".into());
    }
    for (cue, target) in cues.iter_mut().zip(translations) {
        cue.translation = target.original;
    }
    Ok(cues)
}

fn run() -> Result<bool, String> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 {
        return Err("用法：semantic_check SOURCE.srt TRANSLATED.srt".into());
    }
    let source = fs::read_to_string(&args[1]).map_err(|_| "無法讀取原文字幕")?;
    let translated = fs::read_to_string(&args[2]).map_err(|_| "無法讀取譯文字幕")?;
    let cues = pair(&source, &translated)?;
    let mut findings = semantic::findings(&cues);
    findings.extend(evidence::findings(&cues));
    findings.sort_by(|a, b| (a.cue_id, &a.code, &a.detail).cmp(&(b.cue_id, &b.code, &b.detail)));
    findings.dedup_by(|a, b| a.cue_id == b.cue_id && a.code == b.code);
    println!(
        "{}",
        serde_json::to_string(&findings).map_err(|_| "無法輸出結果")?
    );
    Ok(!findings.is_empty())
}

fn main() -> ExitCode {
    match run() {
        Ok(false) => ExitCode::SUCCESS,
        Ok(true) => ExitCode::from(2),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SOURCE: &str = "1\n00:00:01,000 --> 00:00:02,000\nI understand.\n\n2\n00:00:03,000 --> 00:00:04,000\nHello.\n";
    const TARGET: &str =
        "1\n00:00:01,000 --> 00:00:02,000\n我明白。\n\n2\n00:00:03,000 --> 00:00:04,000\n你好。\n";

    #[test]
    fn pairs_and_checks_synthetic_subtitles() {
        assert!(semantic::findings(&pair(SOURCE, TARGET).unwrap()).is_empty());
        let risky = TARGET.replace("我明白。", "我明白，別再提了。");
        assert_eq!(
            semantic::findings(&pair(SOURCE, &risky).unwrap())[0].code,
            "semantic_addition"
        );
    }

    #[test]
    fn rejects_invalid_or_unmatched_tracks() {
        assert!(pair("", "").is_err());
        assert!(pair(SOURCE, "").is_err());
        assert!(pair(SOURCE, &TARGET.replace("你好。", " ")).is_err());
        assert!(pair(SOURCE, &TARGET.replace("\n2\n", "\n1\n")).is_err());
        assert!(pair(SOURCE, &TARGET.replace("\n2\n", "\n3\n")).is_err());
        assert!(pair(SOURCE, &TARGET.replace("00:00:04,000", "00:00:05,000")).is_err());
        let reversed =
            "1\n00:00:03,000 --> 00:00:04,000\nA\n\n2\n00:00:01,000 --> 00:00:02,000\nB\n";
        assert!(pair(reversed, reversed).is_err());
    }
}
