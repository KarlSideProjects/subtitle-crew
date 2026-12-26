use crate::{engine, glossary, model::Project};
use ferrous_opencc::{config::BuiltinConfig, OpenCC};
use std::sync::OnceLock;

static CONVERTER: OnceLock<Result<OpenCC, String>> = OnceLock::new();

fn split_ambiguous_phrase(ch: char, tail: &str) -> bool {
    if tail.starts_with("出獄") || tail.starts_with("出狱") {
        return true;
    }
    if matches!(ch, '違' | '违') && tail.starts_with('背') {
        return true;
    }
    if ch == '家' {
        return tail.starts_with("俱樂部") || tail.starts_with("俱乐部");
    }
    let adverb = matches!(ch, '那' | '這' | '这')
        && [
            "只解決",
            "只解决",
            "只代表",
            "只意味著",
            "只意味着",
            "只會讓",
            "只会让",
            "只能靠",
            "只需要",
            "只剩下",
        ]
        .iter()
        .any(|phrase| tail.starts_with(phrase));
    if !adverb {
        return false;
    }
    // shortcut: only common animal names, expand when further cases are verified.
    let animal = tail
        .split(|c: char| {
            c.is_ascii_punctuation() || c.is_whitespace() || "，。；：！？、".contains(c)
        })
        .next()
        .unwrap_or_default()
        .split('的')
        .skip(1)
        .any(|part| {
            part.chars()
                .next()
                .is_some_and(|c| "猫貓狗鸟鳥鱼魚兔鸡雞鸭鴨".contains(c))
        });
    !animal
}

pub fn to_tw(text: &str) -> Result<String, String> {
    let converter = CONVERTER
        .get_or_init(|| OpenCC::from_config(BuiltinConfig::S2tw).map_err(|error| error.to_string()))
        .as_ref()
        .map_err(Clone::clone)?;
    let convert = |output: &mut String, segment: &str| {
        let mut remaining = segment;
        // Split ambiguous phrases before OpenCC chooses the wrong meaning.
        while let Some((start, ch)) = remaining.char_indices().find(|(start, ch)| {
            let tail = &remaining[start + ch.len_utf8()..];
            split_ambiguous_phrase(*ch, tail)
        }) {
            let end = start + ch.len_utf8();
            output.push_str(&converter.convert(&remaining[..end]));
            remaining = &remaining[end..];
            if matches!(ch, '違' | '违') && remaining.starts_with('背') {
                output.push('背');
                remaining = &remaining['背'.len_utf8()..];
            }
        }
        output.push_str(&converter.convert(remaining));
    };
    let mut output = String::new();
    let mut remaining = text;
    while let Some(start) = remaining.find('<') {
        let Some(end) = remaining[start..].find('>') else {
            break;
        };
        convert(&mut output, &remaining[..start]);
        output.push_str(&remaining[start..start + end + 1]);
        remaining = &remaining[start + end + 1..];
    }
    convert(&mut output, remaining);
    Ok(output)
}

fn convert_with_confirmed_terms(
    source: &str,
    translation: &str,
    terms: &[crate::qa::Term],
) -> Result<String, String> {
    static HAN: OnceLock<regex::Regex> = OnceLock::new();
    let han = HAN.get_or_init(|| regex::Regex::new(r"\p{Han}").expect("valid regex"));
    let tags = crate::qa::guard::tags(translation);
    let tag_ranges: Vec<_> = tags
        .iter()
        .flat_map(|tag| {
            translation
                .match_indices(tag)
                .map(|(start, value)| (start, start + value.len()))
        })
        .collect();
    let mut ranges = Vec::new();
    let mut source_ranges: Vec<_> = terms
        .iter()
        .flat_map(|term| glossary::spans(source, std::slice::from_ref(term)))
        .collect();
    source_ranges.sort_by_key(|(start, end, _)| (std::cmp::Reverse(end - start), *start));
    let mut chosen_source = Vec::new();
    for (start, end, term) in source_ranges {
        if chosen_source.iter().any(|(a, b)| start < *b && *a < end) {
            continue;
        }
        chosen_source.push((start, end));
        if source[start..end].contains(['<', '>', '{', '}', '\n', '\r'])
            || term.preferred.contains(['<', '>', '{', '}', '\n', '\r'])
            || han.find_iter(&term.preferred).count() < 2
        {
            continue;
        }
        let needs_protection = to_tw(&term.preferred)? != term.preferred;
        for (start, value) in translation.match_indices(&term.preferred) {
            let end = start + value.len();
            if !tag_ranges.iter().any(|(a, b)| start < *b && *a < end) {
                ranges.push((start, end, needs_protection));
            }
        }
    }
    ranges.sort_by_key(|(start, end, _)| (std::cmp::Reverse(end - start), *start));
    let mut chosen = Vec::new();
    for range in ranges {
        if !chosen
            .iter()
            .any(|(start, end, _)| range.0 < *end && *start < range.1)
        {
            chosen.push(range);
        }
    }
    chosen.sort_by_key(|(start, _, _)| *start);
    let mut output = String::new();
    let mut position = 0;
    for (start, end, needs_protection) in chosen {
        if !needs_protection {
            continue;
        }
        output.push_str(&to_tw(&translation[position..start])?);
        output.push_str(&translation[start..end]);
        position = end;
    }
    output.push_str(&to_tw(&translation[position..])?);
    Ok(output)
}

pub fn finalize(project: &Project) -> Result<Project, String> {
    let mut result = project.clone();
    let mut changed = false;
    for cue in &project.cues {
        if cue.locked {
            continue;
        }
        let advanced = &project.settings.advanced;
        let converted = if advanced.review_v9 || advanced.v11.quality > 0 {
            convert_with_confirmed_terms(&cue.original, &cue.translation, &advanced.terms)?
        } else {
            to_tw(&cue.translation)?
        };
        if converted != cue.translation {
            if !engine::apply_translation(&mut result, cue.id, cue.version, converted) {
                return Err("無法更新繁體譯文".into());
            }
            changed = true;
        }
    }
    if changed {
        result.review_session.units.clear();
        result.review_session.superseded = (0..result.review_session.history.len()).collect();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cue;
    #[test]
    fn converts_copy_and_preserves_locked_text_and_tags() {
        let project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    translation: "<font title=\"简体\">简体中文\n软件</font>".into(),
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    translation: "简体".into(),
                    locked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let result = finalize(&project).unwrap();
        assert_eq!(
            result.cues[0].translation,
            "<font title=\"简体\">簡體中文\n軟件</font>"
        );
        assert_eq!(result.cues[1].translation, "简体");
        assert_eq!(project.cues[0].version, 0);
        assert_eq!(result.cues[0].version, 1);
    }
    #[test]
    fn test_opencc_context_sensitive_conversion() {
        let input = "违反规定、違背承諾、违背原则；揹包、背包、背負、背叛；<font title=\"违背\">违背</font>";
        let expected = "違反規定、違背承諾、違背原則；揹包、背包、背負、背叛；<font title=\"违背\">違背</font>";
        let converted = to_tw(input).unwrap();
        assert_eq!(converted, expected);
        assert_eq!(to_tw(&converted).unwrap(), expected);
        let raw = OpenCC::from_config(BuiltinConfig::S2tw).unwrap();
        assert_eq!(raw.convert("違背我的意願"), "違揹我的意願");
        assert_eq!(to_tw("違背我的意願").unwrap(), "違背我的意願");
        assert_eq!(
            raw.convert("揹包、背包、背負、背叛"),
            to_tw("揹包、背包、背負、背叛").unwrap()
        );
        assert_eq!(to_tw("違背").unwrap(), "違背");
        assert_eq!(to_tw("違<i>背</i>").unwrap(), "違<i>背</i>");
    }
    #[test]
    fn prison_release_is_not_converted_to_performance_classifier() {
        let input = "一出獄、才出狱；一出戲、三齣戲；<i>一出獄</i>";
        let expected = "一出獄、才出獄；一齣戲、三齣戲；<i>一出獄</i>";
        assert_eq!(to_tw(input).unwrap(), expected);
        assert_eq!(to_tw(expected).unwrap(), expected);
    }
    #[test]
    fn preserves_classifier_before_club_without_altering_furniture() {
        let input = "一家俱樂部、两家俱乐部；家具、家俱、傢俱、傢伙、傢俱樂部；<font title=\"家俱乐部\">一家俱乐部</font>";
        let result = to_tw(input).unwrap();
        assert_eq!(result, "一家俱樂部、兩家俱樂部；傢俱、傢俱、傢俱、傢伙、傢俱樂部；<font title=\"家俱乐部\">一家俱樂部</font>");
        assert_eq!(to_tw(&result).unwrap(), result);
    }
    #[test]
    fn preserves_adverb_only_without_changing_classifiers() {
        let input = concat!(
            "那只解決了问题，这只解决了问题；這只代表、那只意味著、这只会让、那只能靠、這只需要、那只剩下；",
            "那只需要照顾的猫、那只解决了问题的狗、那只会让人笑的鸟、那只解決了我的問題；",
            "那只猫、这只狗、一只鸟、那隻會說話的鳥、那只会说话的鸟、这只能飞的猫、那只手；",
            "<font title=\"那只解决\">那只解决</font>"
        );
        let expected = concat!(
            "那只解決了問題，這只解決了問題；這只代表、那只意味著、這只會讓、那只能靠、這只需要、那只剩下；",
            "那隻需要照顧的貓、那隻解決了問題的狗、那隻會讓人笑的鳥、那只解決了我的問題；",
            "那隻貓、這隻狗、一隻鳥、那隻會說話的鳥、那隻會說話的鳥、這隻能飛的貓、那隻手；",
            "<font title=\"那只解决\">那只解決</font>"
        );
        let converted = to_tw(input).unwrap();
        assert_eq!(converted, expected);
        assert_eq!(to_tw(&converted).unwrap(), expected);
        assert_eq!(
            to_tw("那只解决了问题，走来的猫").unwrap(),
            "那只解決了問題，走來的貓"
        );
        let project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    translation: input.into(),
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    translation: input.into(),
                    locked: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let result = finalize(&project).unwrap();
        assert_eq!(result.cues[0].translation, expected);
        assert_eq!(result.cues[1].translation, input);
    }
    #[test]
    fn confirmed_terms_keep_exact_spelling_during_finalize() {
        let mut project = Project::default();
        project.settings.advanced.review_v9 = true;
        project.settings.advanced.terms = vec![
            crate::qa::Term {
                source: "Neruda".into(),
                preferred: "范辛".into(),
                aliases: vec![],
                forbidden: vec![],
            },
            crate::qa::Term {
                source: "Orion".into(),
                preferred: "史特弗里茲".into(),
                aliases: vec![],
                forbidden: vec![],
            },
        ];
        project.cues = vec![Cue {
            id: 1,
            original: "Neruda and Orion".into(),
            translation: "范辛和史特弗里茲去俱乐部".into(),
            ..Default::default()
        }];
        let result = finalize(&project).unwrap();
        assert_eq!(result.cues[0].translation, "范辛和史特弗里茲去俱樂部");
    }
    #[test]
    fn term_protection_has_strict_boundaries_and_keeps_original_project() {
        let term = |source: &str, preferred: &str| crate::qa::Term {
            source: source.into(),
            preferred: preferred.into(),
            aliases: vec![],
            forbidden: vec![],
        };
        let mut project = Project::default();
        project.settings.advanced.review_v9 = true;
        project.settings.advanced.terms = vec![
            term("Neruda", "范辛"),
            term("Neruda Long", "范辛里"),
            term("One", "范"),
            term("Across", "范辛"),
            term("Ordinary", "其他"),
        ];
        project.cues = vec![
            Cue {
                id: 1,
                original: "Neruda Long".into(),
                translation: "范辛里去俱乐部".into(),
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "Nerudax".into(),
                translation: "范辛".into(),
                ..Default::default()
            },
            Cue {
                id: 3,
                original: "One".into(),
                translation: "范".into(),
                ..Default::default()
            },
            Cue {
                id: 4,
                original: "Across".into(),
                translation: "范\n辛和范<i>辛</i>".into(),
                ..Default::default()
            },
            Cue {
                id: 5,
                original: "Neruda".into(),
                translation: "<font title=\"范辛\">范辛</font> 和家具".into(),
                ..Default::default()
            },
            Cue {
                id: 6,
                original: "Neruda".into(),
                translation: "范辛".into(),
                locked: true,
                ..Default::default()
            },
            Cue {
                id: 7,
                original: "Ordinary".into(),
                translation: "家具和一家俱乐部".into(),
                ..Default::default()
            },
            Cue {
                id: 8,
                original: "Neruda".into(),
                translation: "范辛、范辛和软件".into(),
                ..Default::default()
            },
            Cue {
                id: 9,
                original: "<font title=\"Neruda\">其他</font>".into(),
                translation: "范辛".into(),
                ..Default::default()
            },
        ];
        let result = finalize(&project).unwrap();
        assert_eq!(result.cues[0].translation, "范辛里去俱樂部");
        assert_eq!(result.cues[1].translation, "範辛");
        assert_eq!(result.cues[2].translation, "範");
        assert_eq!(result.cues[3].translation, "範\n辛和範<i>辛</i>");
        assert_eq!(
            result.cues[4].translation,
            "<font title=\"范辛\">范辛</font> 和傢俱"
        );
        assert_eq!(result.cues[5].translation, "范辛");
        assert_eq!(result.cues[6].translation, "傢俱和一家俱樂部");
        assert_eq!(result.cues[7].translation, "范辛、范辛和軟件");
        assert_eq!(result.cues[8].translation, "範辛");
        assert_eq!(
            project.cues[4].translation,
            "<font title=\"范辛\">范辛</font> 和家具"
        );
        assert_eq!(
            finalize(&result)
                .unwrap()
                .cues
                .iter()
                .map(|c| &c.translation)
                .collect::<Vec<_>>(),
            result
                .cues
                .iter()
                .map(|c| &c.translation)
                .collect::<Vec<_>>()
        );
        project.settings.advanced.review_v9 = false;
        assert_eq!(
            finalize(&project).unwrap().cues[4].translation,
            "<font title=\"范辛\">範辛</font> 和傢俱"
        );
        project.settings.advanced.v11.quality = 1;
        assert_eq!(
            finalize(&project).unwrap().cues[4].translation,
            "<font title=\"范辛\">范辛</font> 和傢俱"
        );
    }
    #[test]
    fn stable_long_term_reserves_overlap_without_breaking_classifier() {
        let term = |source: &str, preferred: &str| crate::qa::Term {
            source: source.into(),
            preferred: preferred.into(),
            aliases: vec![],
            forbidden: vec![],
        };
        let mut project = Project::default();
        project.settings.advanced.review_v9 = true;
        project.settings.advanced.terms =
            vec![term("Club", "一家俱樂部"), term("Furniture", "家俱")];
        project.cues = vec![Cue {
            id: 1,
            original: "Club Furniture".into(),
            translation: "一家俱樂部和家具".into(),
            ..Default::default()
        }];
        assert_eq!(
            finalize(&project).unwrap().cues[0].translation,
            "一家俱樂部和傢俱"
        );
    }
    #[test]
    fn longest_overlapping_source_wins_even_if_it_starts_later() {
        let term = |source: &str, preferred: &str| crate::qa::Term {
            source: source.into(),
            preferred: preferred.into(),
            aliases: vec![],
            forbidden: vec![],
        };
        let mut project = Project::default();
        project.settings.advanced.review_v9 = true;
        project.settings.advanced.terms = vec![
            term("Alpha Beta", "范辛"),
            term("Beta Gamma Delta", "范辛里"),
        ];
        project.cues = vec![Cue {
            id: 1,
            original: "Alpha Beta Gamma Delta".into(),
            translation: "范辛里".into(),
            ..Default::default()
        }];
        assert_eq!(finalize(&project).unwrap().cues[0].translation, "范辛里");
    }

    #[test]
    fn unconfirmed_suggestion_does_not_protect_spelling() {
        let mut project = Project::default();
        project.settings.advanced.review_v9 = true;
        project.glossary.pending.push(crate::qa::Term {
            source: "Neruda".into(),
            preferred: "范辛".into(),
            aliases: vec![],
            forbidden: vec![],
        });
        project.cues = vec![Cue {
            id: 1,
            original: "Neruda".into(),
            translation: "范辛".into(),
            ..Default::default()
        }];
        assert_eq!(finalize(&project).unwrap().cues[0].translation, "範辛");
    }

    #[test]
    fn concurrent_conversion_is_consistent() {
        let threads: Vec<_> = (0..8)
            .map(|_| std::thread::spawn(|| to_tw("简体中文").unwrap()))
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap(), "簡體中文");
        }
    }
}
