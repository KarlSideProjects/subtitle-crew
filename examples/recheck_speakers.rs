//! Recheck saved proposals without contacting a model or modifying input files.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
};
use subtitle_crew::{
    model::Project,
    qa::{self, ai::Suggestion, Term},
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().collect();
    if args.len() != 6 {
        return Err(
            "usage: recheck_speakers PROJECT.json TERMS.json REVIEW.json OUTPUT.json REPORT.json"
                .into(),
        );
    }
    let project: Project = serde_json::from_slice(&fs::read(&args[1])?)?;
    let terms: Vec<Term> = serde_json::from_slice(&fs::read(&args[2])?)?;
    let mut reviews: BTreeMap<String, Value> = serde_json::from_slice(&fs::read(&args[3])?)?;
    let mut affected = BTreeMap::new();
    for (unit, entry) in &mut reviews {
        if entry.get("skipped").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let outcome = entry
            .get_mut("outcome")
            .and_then(Value::as_object_mut)
            .ok_or("missing review outcome")?;
        let proposals: Vec<Suggestion> =
            serde_json::from_value(outcome.get("detected").ok_or("missing detected")?.clone())?;
        let mut failed = Vec::new();
        for item in &proposals {
            let cue = project
                .cues
                .iter()
                .find(|cue| cue.id == item.cue_id)
                .ok_or("proposal cue missing")?;
            if !qa::v5::speaker_guard(&cue.original, &cue.translation, &item.replacement, &terms) {
                failed.push(item.cue_id);
            }
        }
        if !failed.is_empty() {
            let verified: Vec<Suggestion> =
                serde_json::from_value(outcome.get("verified").ok_or("missing verified")?.clone())?;
            let mut unresolved: BTreeSet<usize> = serde_json::from_value::<Vec<usize>>(
                outcome
                    .get("unresolved")
                    .ok_or("missing unresolved")?
                    .clone(),
            )?
            .into_iter()
            .collect();
            unresolved.extend(verified.iter().map(|item| item.cue_id));
            outcome.insert("verified".into(), json!([]));
            outcome.insert("unresolved".into(), json!(unresolved));
            affected.insert(unit.clone(), json!({"failed_ids":failed,"withdrawn_ids":verified.iter().map(|item| item.cue_id).collect::<Vec<_>>()}));
        }
    }
    let review_bytes = serde_json::to_vec_pretty(&reviews)?;
    let report_bytes = serde_json::to_vec_pretty(&json!({"affected_units": affected}))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[4])?;
    let mut report = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[5])?;
    output.write_all(&review_bytes)?;
    report.write_all(&report_bytes)?;
    Ok(())
}
