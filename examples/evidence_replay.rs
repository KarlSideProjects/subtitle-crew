//! Offline replay of structured independent-review issues. No model calls.
use serde::Deserialize;
use std::{collections::HashSet, env, fs};
use subtitle_crew::{
    final_review::critic::{verify_evidence, EvidenceIssue},
    model::Cue,
    qa::Term,
};

#[derive(Deserialize)]
struct Input {
    cues: Vec<Cue>,
    issues: Vec<EvidenceIssue>,
    #[serde(default)]
    terms: Vec<Term>,
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let path = args.next().ok_or("用法：evidence_replay INPUT.json")?;
    if args.next().is_some() {
        return Err("只接受一個輸入檔案".into());
    }
    let input: Input = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| format!("輸入 JSON 無效：{e}"))?;
    let mut ids = HashSet::new();
    if input
        .cues
        .iter()
        .any(|cue| cue.id == 0 || !ids.insert(cue.id))
    {
        return Err("字幕編號無效或重複".into());
    }
    let output: Vec<_> = input
        .issues
        .iter()
        .map(|issue| {
            let assessment = match input.cues.iter().find(|cue| cue.id == issue.id) {
                Some(cue) => verify_evidence(cue, issue, &input.terms),
                None => subtitle_crew::final_review::critic::EvidenceAssessment {
                    status: "unverified".into(),
                    reason: "找不到目標字幕".into(),
                },
            };
            serde_json::json!({"issue": issue, "assessment": assessment})
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&output).map_err(|e| e.to_string())?
    );
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
