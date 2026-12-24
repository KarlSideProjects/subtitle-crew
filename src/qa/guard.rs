//! Conservative checks for review replacements and adjacent cue alignment.
use super::{quantities, Finding, Severity, Term};
use crate::model::{Character, Cue};
use regex::Regex;
use std::sync::OnceLock;

const RELATIONS: &[(&str, &[&str])] = &[
    ("wife", &["妻子", "妻", "夫人", "老婆"]),
    ("husband", &["丈夫", "夫君", "老公"]),
    ("father", &["父親", "爸爸", "爹", "父王"]),
    ("mother", &["母親", "媽媽", "娘", "母后"]),
    ("older brother", &["哥哥", "兄長", "皇兄"]),
    ("younger brother", &["弟弟", "皇弟"]),
    ("older sister", &["姐姐", "姊姊", "皇姐"]),
    ("younger sister", &["妹妹", "皇妹"]),
    ("sister-in-law", &["嫂嫂", "嫂子"]),
];

pub(crate) fn tags(text: &str) -> Vec<&str> {
    static TAGS: OnceLock<Regex> = OnceLock::new();
    TAGS.get_or_init(|| Regex::new(r"<[^>]+>|\{\\[^}]+\}").expect("valid regex"))
        .find_iter(text)
        .map(|m| m.as_str())
        .collect()
}

fn contains_source(text: &str, source: &str) -> bool {
    if source.is_empty() {
        return false;
    }
    text.match_indices(source).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + source.len()..].chars().next();
        (!source.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !before.is_some_and(|c| c.is_ascii_alphanumeric()))
            && (!source.ends_with(|c: char| c.is_ascii_alphanumeric())
                || !after.is_some_and(|c| c.is_ascii_alphanumeric()))
    })
}

/// Reject newly introduced deterministic problems, while permitting existing errors to be fixed.
pub fn validate(
    cues: &[Cue],
    id: usize,
    replacement: &str,
    terms: &[Term],
    characters: &[Character],
) -> Result<(), String> {
    let Some(index) = cues.iter().position(|cue| cue.id == id) else {
        return Err("找不到字幕".into());
    };
    let cue = &cues[index];
    super::language::validate(&cue.original, replacement, terms)?;
    if replacement.trim().is_empty() {
        return Err("譯文不可為空".into());
    }
    if tags(&cue.original) == tags(&cue.translation) && tags(&cue.original) != tags(replacement) {
        return Err("格式標籤有變動".into());
    }
    let before = quantities(&cue.translation);
    let after = quantities(replacement);
    if before != after && after != quantities(&cue.original) {
        return Err("數字或單位有變動".into());
    }
    for term in terms {
        let forms = std::iter::once(&term.preferred).chain(term.aliases.iter());
        let had = forms
            .clone()
            .any(|v| !v.is_empty() && cue.translation.contains(v));
        let has = forms
            .clone()
            .any(|v| !v.is_empty() && replacement.contains(v));
        if contains_source(&cue.original, &term.source) && !term.source.is_empty() && had && !has {
            return Err("鎖定術語遭移除".into());
        }
        if term
            .forbidden
            .iter()
            .any(|v| !v.is_empty() && replacement.contains(v) && !cue.translation.contains(v))
        {
            return Err("出現禁止的譯名".into());
        }
    }
    for (source, variants) in RELATIONS {
        if contains_source(&cue.original.to_lowercase(), source)
            && variants.iter().any(|v| cue.translation.contains(v))
            && !variants.iter().any(|v| replacement.contains(v))
        {
            return Err("親屬稱謂遭移除".into());
        }
    }
    for character in characters {
        if character.name.is_empty() {
            continue;
        }
        let mappings: Vec<_> = terms
            .iter()
            .filter(|term| {
                contains_source(&character.name, &term.source)
                    || term.preferred == character.name
                    || term.aliases.iter().any(|alias| alias == &character.name)
            })
            .collect();
        let mentioned = contains_source(&cue.original, &character.name)
            || mappings
                .iter()
                .any(|term| contains_source(&cue.original, &term.source));
        if !mentioned {
            continue;
        }
        let names =
            std::iter::once(character.name.as_str()).chain(mappings.iter().flat_map(|term| {
                std::iter::once(term.preferred.as_str())
                    .chain(term.aliases.iter().map(String::as_str))
            }));
        if names
            .clone()
            .any(|v| !v.is_empty() && cue.translation.contains(v))
            && !names
                .clone()
                .any(|v| !v.is_empty() && replacement.contains(v))
        {
            return Err("角色名稱遭移除".into());
        }
        for (_, variants) in RELATIONS {
            for other in characters.iter().filter(|other| {
                !other.name.is_empty()
                    && other.name != character.name
                    && character.description.contains(&other.name)
            }) {
                for relation in variants
                    .iter()
                    .filter(|v| character.description.contains(*v))
                {
                    let correct = format!("{}是{}的{}", character.name, other.name, relation);
                    let reversed = format!("{}是{}的{}", other.name, character.name, relation);
                    if cue.translation.contains(&correct) && replacement.contains(&reversed) {
                        return Err("角色關係方向遭顛倒".into());
                    }
                }
            }
            if variants.iter().any(|v| character.description.contains(v))
                && variants.iter().any(|v| cue.translation.contains(v))
                && !variants.iter().any(|v| replacement.contains(v))
            {
                return Err("角色關係遭變更".into());
            }
        }
    }
    let start = index.saturating_sub(1);
    let end = (index + 2).min(cues.len());
    let window = &cues[start..end];
    let mut changed = window.to_vec();
    changed[index - start].translation = replacement.into();
    let old = alignment(window, terms);
    if alignment(&changed, terms)
        .iter()
        .any(|f| !old.iter().any(|x| x.cue_id == f.cue_id && x.code == f.code))
    {
        return Err("可能造成相鄰字幕錯位".into());
    }
    Ok(())
}

/// Detect terms or numeric anchors that appear on an adjacent, complete sentence instead.
pub fn alignment(cues: &[Cue], terms: &[Term]) -> Vec<Finding> {
    let mut result = Vec::new();
    for pair in cues.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if !a
            .original
            .trim_end()
            .ends_with(['.', '!', '?', '。', '！', '？'])
            || a.translation.trim().is_empty()
            || b.translation.trim().is_empty()
        {
            continue;
        }
        let shifted = |source: &Cue, other: &Cue| {
            let term = terms.iter().any(|term| {
                let forms = std::iter::once(&term.preferred).chain(term.aliases.iter());
                contains_source(&source.original, &term.source)
                    && !contains_source(&other.original, &term.source)
                    && !forms
                        .clone()
                        .any(|v| !v.is_empty() && source.translation.contains(v))
                    && forms
                        .clone()
                        .any(|v| !v.is_empty() && other.translation.contains(v))
            });
            let numbers = quantities(&source.original);
            let number = !numbers.is_empty()
                && numbers != quantities(&source.translation)
                && numbers == quantities(&other.translation)
                && quantities(&other.original) != numbers;
            let relative = RELATIONS.iter().any(|(name, variants)| {
                contains_source(&source.original.to_lowercase(), name)
                    && !contains_source(&other.original.to_lowercase(), name)
                    && !variants.iter().any(|v| source.translation.contains(v))
                    && variants.iter().any(|v| other.translation.contains(v))
            });
            term || number || relative
        };
        if shifted(a, b) || shifted(b, a) {
            for cue in [a, b] {
                if !result
                    .iter()
                    .any(|finding: &Finding| finding.cue_id == cue.id)
                {
                    result.push(Finding {
                        cue_id: cue.id,
                        severity: Severity::Warning,
                        code: "alignment".into(),
                        detail: "相鄰字幕的譯文可能錯位，請查看上下文".into(),
                    });
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_anchor_shift_and_allows_alias() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Bharat!".into(),
                translation: "你好".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Hello.".into(),
                translation: "印度！".into(),
                ..Default::default()
            },
        ];
        let terms = vec![Term {
            source: "Bharat".into(),
            preferred: "印度".into(),
            aliases: vec!["婆羅多".into()],
            forbidden: vec![],
        }];
        assert_eq!(alignment(&cues, &terms).len(), 2);
        let mut fixed = cues.clone();
        fixed[0].translation = "印度".into();
        assert!(validate(&fixed, 1, "婆羅多", &terms, &[]).is_ok());
        assert!(validate(&fixed, 1, "其他", &terms, &[]).is_err());
        fixed[0].original = "Bharat".into();
        assert!(alignment(&fixed, &terms).is_empty());
    }
    #[test]
    fn protects_relationships_and_allows_corrections() {
        let cue = Cue {
            id: 1,
            original: "My younger sister.".into(),
            translation: "我的妹妹。".into(),
            ..Default::default()
        };
        assert!(validate(std::slice::from_ref(&cue), 1, "我的嫂子。", &[], &[]).is_err());
        assert!(validate(std::slice::from_ref(&cue), 1, "我的皇妹。", &[], &[]).is_ok());
        let wrong = Cue {
            translation: "我的嫂子。".into(),
            ..cue
        };
        assert!(validate(&[wrong], 1, "我的妹妹。", &[], &[]).is_ok());
    }
    #[test]
    fn checks_both_directions_and_respects_split_lines() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Father!".into(),
                translation: "你好".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Hello!".into(),
                translation: "父王！".into(),
                ..Default::default()
            },
            Cue {
                id: 3,
                original: "Mother!".into(),
                translation: "別走".into(),
                ..Default::default()
            },
            Cue {
                id: 4,
                original: "Stay!".into(),
                translation: "母后！".into(),
                ..Default::default()
            },
        ];
        assert_eq!(alignment(&cues, &[]).len(), 4);
        let reversed = vec![
            Cue {
                translation: "父王".into(),
                original: "Hello!".into(),
                ..cues[0].clone()
            },
            Cue {
                original: "Father!".into(),
                translation: "你好".into(),
                ..cues[1].clone()
            },
        ];
        assert_eq!(alignment(&reversed, &[]).len(), 2);
        let split = vec![
            Cue {
                original: "Father".into(),
                translation: "♪父王".into(),
                ..cues[0].clone()
            },
            Cue {
                original: "I sing.".into(),
                translation: "我歌唱♪".into(),
                ..cues[1].clone()
            },
        ];
        assert!(alignment(&split, &[]).is_empty());
    }
    #[test]
    fn protects_chinese_character_name_and_explicit_relationship() {
        let character = Character {
            name: "悉多".into(),
            description: "羅摩的妻子".into(),
        };
        let term = Term {
            source: "Sita".into(),
            preferred: "悉多".into(),
            aliases: vec!["希妲".into()],
            forbidden: vec![],
        };
        let cue = Cue {
            id: 1,
            original: "Sita is my wife.".into(),
            translation: "悉多是我的妻子。".into(),
            ..Default::default()
        };
        assert!(validate(
            std::slice::from_ref(&cue),
            1,
            "希妲是我的夫人。",
            std::slice::from_ref(&term),
            std::slice::from_ref(&character)
        )
        .is_ok());
        assert!(validate(
            std::slice::from_ref(&cue),
            1,
            "她是我的妻子。",
            std::slice::from_ref(&term),
            std::slice::from_ref(&character)
        )
        .is_err());
        assert!(validate(&[cue], 1, "悉多是我的丈夫。", &[term], &[character]).is_err());
    }
    #[test]
    fn synonyms_do_not_cause_alignment_and_relationship_direction_is_locked() {
        let cues = vec![
            Cue {
                id: 1,
                original: "Father!".into(),
                translation: "爸爸！".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Hello!".into(),
                translation: "父親您好！".into(),
                ..Default::default()
            },
        ];
        assert!(alignment(&cues, &[]).is_empty());
        let characters = vec![
            Character {
                name: "愛麗絲".into(),
                description: "鮑伯的妻子".into(),
            },
            Character {
                name: "鮑伯".into(),
                description: String::new(),
            },
        ];
        let terms = vec![Term {
            source: "Alice".into(),
            preferred: "愛麗絲".into(),
            aliases: vec![],
            forbidden: vec![],
        }];
        let cue = Cue {
            id: 1,
            original: "Alice is Bob's wife.".into(),
            translation: "愛麗絲是鮑伯的妻子".into(),
            ..Default::default()
        };
        assert!(validate(&[cue], 1, "鮑伯是愛麗絲的妻子", &terms, &characters).is_err());
    }
}
