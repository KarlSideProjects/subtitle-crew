use crate::{model::Cue, qa::Term};
use std::collections::{BTreeMap, BTreeSet};

fn has_dialogue(line: &str, end: usize) -> bool {
    let mut rest = line[end..].trim_start();
    loop {
        if let Some(tag) = ["</i>", "</b>", "</u>"]
            .iter()
            .find(|tag| rest.starts_with(**tag))
        {
            rest = rest[tag.len()..].trim_start();
        } else {
            return !rest.is_empty();
        }
    }
}

pub(super) struct Speakers {
    source: regex::Regex,
    translated: regex::Regex,
    stable: BTreeMap<String, String>,
}

impl Speakers {
    pub(super) fn new(cues: &[Cue]) -> Self {
        let prefix = r"^\s*(?:[-－–—]\s*|</?(?:i|b|u)>\s*)*";
        let source =
            regex::Regex::new(&format!(r"{prefix}\[([A-Z][a-z]*(?:[ -][A-Z][a-z]*)*)\]")).unwrap();
        let translated = regex::Regex::new(&format!(
            r"{prefix}(?:\[([\p{{Han}}]+)\]|【([\p{{Han}}]+)】|［([\p{{Han}}]+)］)"
        ))
        .unwrap();
        let mut names: BTreeMap<String, BTreeMap<String, BTreeSet<usize>>> = BTreeMap::new();
        for cue in cues {
            let original: Vec<_> = cue.original.lines().collect();
            let translation: Vec<_> = cue.translation.lines().collect();
            if original.len() != translation.len() {
                continue;
            }
            for (a, b) in original.iter().zip(translation) {
                if let (Some(a), Some(b)) = (
                    source
                        .captures(a)
                        .filter(|m| has_dialogue(a, m.get(0).unwrap().end())),
                    translated.captures(b),
                ) {
                    let name = (1..=3).find_map(|i| b.get(i)).unwrap().as_str();
                    names
                        .entry(a[1].into())
                        .or_default()
                        .entry(name.into())
                        .or_default()
                        .insert(cue.id);
                }
            }
        }
        let stable = names
            .into_iter()
            .filter_map(|(source, names)| {
                if names.len() != 1 {
                    return None;
                }
                let (name, ids) = names.into_iter().next().unwrap();
                (ids.len() >= 2).then_some((source, name))
            })
            .collect();
        Self {
            source,
            translated,
            stable,
        }
    }

    pub(super) fn changed(&self, cue: &Cue, proposal: &str, terms: &[Term]) -> bool {
        let original: Vec<_> = cue.original.lines().collect();
        let current: Vec<_> = cue.translation.lines().collect();
        let proposed: Vec<_> = proposal.lines().collect();
        if original.len() != current.len() || original.len() != proposed.len() {
            return false;
        }
        original
            .iter()
            .zip(current)
            .zip(proposed)
            .any(|((a, b), c)| {
                let (Some(a), Some(b), Some(c)) = (
                    self.source
                        .captures(a)
                        .filter(|m| has_dialogue(a, m.get(0).unwrap().end())),
                    self.translated.captures(b),
                    self.translated.captures(c),
                ) else {
                    return false;
                };
                let old = (1..=3).find_map(|i| b.get(i)).unwrap().as_str();
                let new = (1..=3).find_map(|i| c.get(i)).unwrap().as_str();
                self.stable.get(&a[1]).is_some_and(|s| s == old)
                    && old != new
                    && !terms.iter().any(|t| t.source == a[1] && t.preferred == new)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(id: usize, source: &str, text: &str) -> Cue {
        Cue {
            id,
            original: source.into(),
            translation: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn speaker_guards_only_consistent_names() {
        let cues = vec![
            cue(1, "Hello\n— [John Doe] Hi", "你好\n－【約翰】嗨"),
            cue(2, "[John Doe] Yes", "[約翰]是"),
            cue(3, "[Music]</i>", "[音樂]"),
            cue(4, "[Music]", "[音樂]"),
        ];
        let guard = Speakers::new(&cues);
        assert!(guard.changed(&cues[0], "你好\n－【強尼】嗨", &[]));
        assert!(!guard.changed(&cues[0], "您好\n－【約翰】嗨", &[]));
        assert!(!guard.changed(&cues[0], "你好", &[]));
        assert!(!guard.changed(&cues[2], "[笑笑]", &[]));
        let term = Term {
            source: "John Doe".into(),
            preferred: "強尼".into(),
            aliases: vec![],
            forbidden: vec![],
        };
        assert!(!guard.changed(&cues[0], "你好\n－【強尼】嗨", &[term]));
        assert!(!Speakers::new(&cues[..1]).changed(&cues[0], "你好\n－【強尼】嗨", &[]));
        let mut inconsistent = cues.clone();
        inconsistent[1].translation = "[強尼]是".into();
        assert!(!Speakers::new(&inconsistent).changed(&cues[0], "你好\n－【強尼】嗨", &[]));
    }
}
