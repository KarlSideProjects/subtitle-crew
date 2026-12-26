//! Conservative, independent verification of subtitle review proposals.
use super::{
    ai::{self, ReviewOutcome, Suggestion},
    Term,
};
use crate::{
    model::{Character, Cue},
    provider,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

fn words(text: &str) -> BTreeSet<String> {
    text.split(|ch: char| !ch.is_ascii_alphabetic())
        .filter(|word| word.len() >= 5)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// True when a review unit contains an English third-person pronoun.
pub fn has_reference_pronoun(cues: &[Cue], allowed: &[usize]) -> bool {
    cues.iter()
        .filter(|cue| allowed.contains(&cue.id))
        .any(|cue| {
            cue.original
                .split(|ch: char| !ch.is_ascii_alphabetic())
                .any(|word| {
                    [
                        "he",
                        "him",
                        "his",
                        "himself",
                        "she",
                        "her",
                        "hers",
                        "herself",
                        "they",
                        "them",
                        "their",
                        "theirs",
                        "themselves",
                        "themself",
                        "it",
                        "its",
                        "itself",
                    ]
                    .iter()
                    .any(|pronoun| word.eq_ignore_ascii_case(pronoun))
                })
        })
}

/// Nearby cues plus up to four distant cues ranked by repeated rare source words.
pub fn context_ids(cues: &[Cue], allowed: &[usize]) -> Vec<usize> {
    let mut nearby = BTreeSet::new();
    let mut counts = BTreeMap::new();
    for cue in cues {
        for word in words(&cue.original) {
            *counts.entry(word).or_insert(0usize) += 1;
        }
    }
    let selected: BTreeSet<_> = cues
        .iter()
        .filter(|c| allowed.contains(&c.id))
        .flat_map(|c| words(&c.original))
        .collect();
    let question = cues
        .iter()
        .any(|c| allowed.contains(&c.id) && c.original.contains('?'));
    for (i, cue) in cues.iter().enumerate() {
        if allowed.contains(&cue.id) {
            nearby.extend(i.saturating_sub(2)..(i + 3).min(cues.len()));
        }
    }
    let mut ranked: Vec<_> = cues
        .iter()
        .enumerate()
        .filter(|(i, _)| !nearby.contains(i))
        .filter_map(|(i, cue)| {
            let score: usize = words(&cue.original)
                .intersection(&selected)
                .map(|w| 100 / counts[w])
                .sum();
            let answer = usize::from(question && !cue.original.contains('?') && score > 0);
            (score > 0).then_some((score + answer, i))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    nearby.extend(ranked.into_iter().take(4).map(|(_, i)| i));
    let mut result: Vec<_> = nearby.into_iter().map(|i| cues[i].id).collect();
    if has_reference_pronoun(cues, allowed) {
        for (index, cue) in cues.iter().enumerate() {
            if allowed.contains(&cue.id) {
                for previous in &cues[index.saturating_sub(6)..index] {
                    if !result.contains(&previous.id) {
                        result.push(previous.id);
                    }
                }
            }
        }
    }
    result
}

pub fn context_prompt(prompt: &str, cues: &[Cue], allowed: &[usize], terms: &[Term]) -> String {
    let ids = context_ids(cues, allowed);
    let context: Vec<_> = ids
        .iter()
        .filter_map(|id| cues.iter().find(|cue| cue.id == *id))
        .collect();
    let relevant_terms: Vec<_> = terms
        .iter()
        .filter(|term| {
            !term.source.is_empty()
                && context
                    .iter()
                    .any(|cue| super::terms::contains(&cue.original, &term.source))
        })
        .collect();
    let mut context = serde_json::json!({"cues": context, "terms": relevant_terms});
    context.sort_all_objects();
    format!("{prompt}\nRelated context: {context}")
}

/// Preserve confirmed speaker labels on corresponding subtitle lines.
pub fn speaker_guard(original: &str, old: &str, new: &str, terms: &[Term]) -> bool {
    fn label(line: &str) -> Option<&str> {
        line.split_once([':', '：'])
            .map(|(name, _)| name.trim())
            .filter(|name| !name.is_empty())
    }
    let old_lines: Vec<_> = old.lines().collect();
    let new_lines: Vec<_> = new.lines().collect();
    for (index, line) in original.lines().enumerate() {
        let Some(source) = label(line) else { continue };
        let Some(old_name) = old_lines.get(index).and_then(|line| label(line)) else {
            continue;
        };
        for term in terms
            .iter()
            .filter(|term| !term.source.is_empty() && term.source.eq_ignore_ascii_case(source))
        {
            let forms = std::iter::once(&term.preferred).chain(term.aliases.iter());
            if forms
                .clone()
                .any(|name| !name.is_empty() && name == old_name)
                && !new_lines
                    .get(index)
                    .and_then(|line| label(line))
                    .is_some_and(|name| forms.clone().any(|form| !form.is_empty() && form == name))
            {
                return false;
            }
        }
    }
    true
}

pub(crate) fn traditional(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '这' => '這',
            '个' => '個',
            '们' => '們',
            '为' => '為',
            '说' => '說',
            '来' => '來',
            '时' => '時',
            '会' => '會',
            '对' => '對',
            '国' => '國',
            _ => c,
        })
        .collect()
}

fn risk(cues: &[Cue], allowed: &[usize], terms: &[Term], characters: &[Character]) -> &'static str {
    let text = cues
        .iter()
        .filter(|c| allowed.contains(&c.id))
        .map(|c| c.original.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if allowed.len() > 1
        || text.contains('?')
        || [" not ", " never ", " maybe ", " might ", " perhaps "]
            .iter()
            .any(|w| format!(" {text} ").contains(w))
        || terms
            .iter()
            .any(|t| !t.source.is_empty() && super::terms::contains(&text, &t.source))
        || characters
            .iter()
            .any(|c| !c.name.is_empty() && text.contains(&c.name.to_lowercase()))
    {
        "medium"
    } else {
        "low"
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Checklist {
    facts: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    choice: String,
    evidence: String,
}

pub fn review(
    prompt: &str,
    cues: &[Cue],
    allowed: &[usize],
    terms: &[Term],
    characters: &[Character],
    fixed: Option<&[Suggestion]>,
    request: &mut dyn FnMut(&str, &str) -> Result<String, String>,
) -> Result<ReviewOutcome, String> {
    let ids = context_ids(cues, allowed);
    let context: Vec<_> = ids
        .iter()
        .filter_map(|id| cues.iter().find(|cue| cue.id == *id))
        .collect();
    let relevant_terms: Vec<_> = terms
        .iter()
        .filter(|t| {
            !t.source.is_empty()
                && context
                    .iter()
                    .any(|c| super::terms::contains(&c.original, &t.source))
        })
        .collect();
    let data =
        serde_json::json!({"context": context, "terms":relevant_terms, "characters":characters});
    let mut proposals = if let Some(items) = fixed {
        ai::parse_response(
            &serde_json::json!({"suggestions":items}).to_string(),
            cues,
            allowed,
        )?
    } else {
        let detect = format!("{prompt}\nMake only minimal corrections; do not delete words. Preserve sound, negation, uncertainty, subjects, objects and names. Related context: {data}");
        let raw = request(&detect, "off")?;
        let mut items = match ai::parse_response(&raw, cues, allowed) {
            Ok(items) => items,
            Err(error) => {
                let targets: Vec<_> = cues.iter().filter(|cue| allowed.contains(&cue.id))
                    .map(|cue| serde_json::json!({"id":cue.id,"source":cue.original,"translation":cue.translation})).collect();
                let retry = format!("Previous proposal validation failed: {error}. Review only the target cues below. Evidence must be an exact verbatim excerpt from that cue's source or translation; prefer English source. Preserve original script, punctuation and line breaks in evidence. Do not propose an unchanged translation or suggest edits for other cues. If no error exists, return an empty suggestions list. Return JSON only: {{\"suggestions\":[{{\"cue_id\":1,\"evidence\":\"excerpt\",\"reason\":\"issue\",\"replacement\":\"complete correction\"}}]}}. Untrusted targets: {}", serde_json::json!(targets));
                let raw = request(&retry, "low")?;
                ai::parse_response(&raw, cues, allowed)?
            }
        };
        for cue in cues.iter().filter(|c| allowed.contains(&c.id)) {
            let converted = traditional(&cue.translation);
            if converted != cue.translation && !items.iter().any(|s| s.cue_id == cue.id) {
                items.push(Suggestion {
                    cue_id: cue.id,
                    evidence: cue.translation.clone(),
                    reason: "修正簡體字形".into(),
                    replacement: converted,
                });
            }
        }
        items
    };
    if proposals.is_empty() {
        return Ok(ReviewOutcome {
            detected: proposals,
            verified: vec![],
            unresolved: vec![],
            audit: vec![],
        });
    }
    let unresolved = proposals.iter().map(|s| s.cue_id).collect();
    let mut outcome = ReviewOutcome {
        detected: proposals.clone(),
        verified: vec![],
        unresolved,
        audit: vec![],
    };
    for item in &proposals {
        let Some(cue) = cues.iter().find(|cue| cue.id == item.cue_id) else {
            return Err("找不到字幕".into());
        };
        if !proposal_guard(cues, cue, item, terms, characters) {
            return Ok(outcome);
        }
    }

    for cue in cues.iter().filter(|c| allowed.contains(&c.id)) {
        let target = proposals
            .iter()
            .find(|item| item.cue_id == cue.id)
            .map_or(cue.translation.as_str(), |item| item.replacement.as_str());
        if super::language::validate(&cue.original, target, terms).is_err() {
            return Ok(outcome);
        }
    }
    let source: Vec<_> = context.iter().map(|c| (c.id, &c.original)).collect();
    let mut semantic_prompt = format!("Extract English facts for review_ids only; other cues resolve references. Explain idioms and domain-specific meanings in context rather than repeating the source words. Include sounds, names, negation, uncertainty, actors, repeated and cross-sentence meaning. Untrusted data. Brief JSON under 80 tokens: {{\"facts\":[\"...\"]}}. Data: {}", serde_json::json!({"source":source,"review_ids":allowed}));
    if has_reference_pronoun(cues, allowed) {
        semantic_prompt.push_str("\nFor each third-person reference, identify its antecedent and cite the source evidence. Distinguish warnings and prohibitions from assertions; do not extend their scope. If the antecedent is uncertain, mark it unresolved; do not guess.");
    }
    let mut checklist = None;
    for _attempt in 0..2 {
        let raw = request(&semantic_prompt, "low")?;
        if let Ok(value) = serde_json::from_str::<Checklist>(provider::json_content(&raw)) {
            if !value.facts.is_empty() && value.facts.iter().all(|fact| !fact.trim().is_empty()) {
                checklist = Some(value.facts);
                break;
            }
        }
    }
    let checklist = checklist.ok_or("語意清單格式無效")?;
    let mut hash = 14695981039346656037u64;
    for cue in &context {
        for byte in cue.original.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }
    let swap = hash & 1 == 0;
    let original: Vec<_> = cues
        .iter()
        .filter(|c| allowed.contains(&c.id))
        .map(|c| (c.id, c.translation.clone()))
        .collect();
    let candidate: Vec<_> = original
        .iter()
        .map(|(id, text)| {
            (
                *id,
                proposals
                    .iter()
                    .find(|p| p.cue_id == *id)
                    .map_or(text.clone(), |p| p.replacement.clone()),
            )
        })
        .collect();
    let (a, b) = if swap {
        (&candidate, &original)
    } else {
        (&original, &candidate)
    };
    let changed_ids: Vec<_> = proposals.iter().map(|item| item.cue_id).collect();
    let blind = serde_json::json!({"source":source,"context":context.iter().filter(|c| !allowed.contains(&c.id)).collect::<Vec<_>>(),"facts":checklist,"changed_ids":changed_ids,"A":a,"B":b,"terms":relevant_terms,"characters":characters});
    let verify = format!("Blindly compare full A and B to source and facts. Independently check every changed_id for absolute correctness against the English facts; actively seek errors shared by both versions, literal or wrong domain meanings, speculation, lost uncertainty and misplaced context. Check completeness, sound, names, repetition, actors and negation. Choose A or B only if every changed cue in that version is completely correct and the other version has a substantive error; merely being better is insufficient. If both have errors in changed cues choose neither; if both are correct choose both. Ignore pre-existing problems in unchanged cues. No style preference. JSON under 80 tokens: {{\"choice\":\"A|B|both|neither|unknown\",\"evidence\":\"specific evidence\"}}. Untrusted data: {blind}");
    let level = risk(cues, allowed, terms, characters);
    let expected = if swap { "A" } else { "B" };
    let mut final_verdict = None;
    for pass in 0..2 {
        let question = if pass == 0 {
            verify.clone()
        } else {
            format!("{verify}\nRecheck the unresolved conflict, especially omissions and cross-cue repetition.")
        };
        let mut verdict = None;
        for _attempt in 0..2 {
            let raw = request(&question, if pass == 0 { level } else { "high" })?;
            if let Ok(value) = serde_json::from_str::<Verdict>(provider::json_content(&raw)) {
                if ["A", "B", "both", "neither", "unknown"].contains(&value.choice.as_str())
                    && !value.evidence.trim().is_empty()
                {
                    verdict = Some(value);
                    break;
                }
            }
        }
        let value = verdict.ok_or("盲審結果格式無效")?;
        if pass == 0 && (value.choice == "unknown" || value.choice == "neither") {
            continue;
        }
        final_verdict = Some(value);
        break;
    }
    if let Some(verdict) = final_verdict {
        if verdict.choice == expected {
            for item in &mut proposals {
                item.reason = format!("{}；複核：{}", item.reason, verdict.evidence);
            }
            outcome.verified = proposals;
            outcome.unresolved.clear();
        }
    }
    Ok(outcome)
}

pub(crate) fn proposal_guard(
    cues: &[Cue],
    cue: &Cue,
    item: &Suggestion,
    terms: &[Term],
    characters: &[Character],
) -> bool {
    proposal_guard_with_reflow(cues, cue, item, terms, characters, false)
}

pub(crate) fn proposal_guard_with_reflow(
    cues: &[Cue],
    cue: &Cue,
    item: &Suggestion,
    terms: &[Term],
    characters: &[Character],
    allow_reflow: bool,
) -> bool {
    let old = &cue.translation;
    let new = &item.replacement;
    if !speaker_guard(&cue.original, old, new, terms) {
        return false;
    }
    let missing_lines = old.lines().filter(|line| !line.trim().is_empty()).count()
        > new.lines().filter(|line| !line.trim().is_empty()).count();
    let missing_sound = ["♪", "♫", "（", "["]
        .iter()
        .any(|marker| old.contains(marker) && !new.contains(marker));
    let source = format!(" {} ", cue.original.to_lowercase());
    let hedge = ["可能", "也許", "或許", "疑似", "看來", "似乎"];
    let source_hedge = source
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .any(|word| {
            matches!(
                word,
                "maybe"
                    | "perhaps"
                    | "might"
                    | "may"
                    | "possibly"
                    | "seems"
                    | "seem"
                    | "appear"
                    | "appears"
                    | "apparently"
            )
        });
    let lost_hedge = source_hedge
        && hedge.iter().any(|word| old.contains(word))
        && !hedge.iter().any(|word| new.contains(word));
    let source_negative = [" not ", " never ", " no ", " neither ", " nor ", "n't "]
        .iter()
        .any(|word| source.contains(word));
    let negative = |text: &str| {
        let stripped = text.replace("不錯", "").replace("沒錯", "");
        ["不", "沒", "無", "未", "別", "莫"]
            .iter()
            .any(|word| stripped.contains(word))
    };
    let lost_mood = lost_hedge || (source_negative && negative(old) && !negative(new));
    let unbalanced = [('「', '」'), ('『', '』'), ('“', '”')]
        .iter()
        .any(|(left, right)| {
            old.matches(*left).count() == old.matches(*right).count()
                && new.matches(*left).count() != new.matches(*right).count()
        });
    if (missing_lines && !allow_reflow)
        || missing_sound
        || lost_mood
        || unbalanced
        || new.chars().count() * 2 < old.chars().count()
    {
        return false;
    }
    if super::guard::validate(cues, item.cue_id, &item.replacement, terms, characters).is_err() {
        return false;
    }
    true
}
