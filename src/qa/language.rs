//! Conservative detection of untranslated Latin text.
use super::Term;
use regex::Regex;
use std::sync::OnceLock;

pub fn validate(original: &str, translation: &str, terms: &[Term]) -> Result<(), String> {
    static TAGS: OnceLock<Regex> = OnceLock::new();
    static URL: OnceLock<Regex> = OnceLock::new();
    static WORD: OnceLock<Regex> = OnceLock::new();
    let tags = TAGS.get_or_init(|| Regex::new(r"<[^>]+>|\{\\[^}]+\}").unwrap());
    let url = URL.get_or_init(|| {
        Regex::new(r"https?://[^\s<>，。！？、]+|www\.[^\s<>，。！？、]+").unwrap()
    });
    let word = WORD.get_or_init(|| Regex::new(r"[A-Za-z]+").unwrap());
    let source = tags.replace_all(original, " ");
    let mut target = tags.replace_all(translation, " ").into_owned();
    let original_target = target.clone();
    let mut remaining_source = source.to_string();
    for item in url.find_iter(&target.clone()) {
        if source.contains(item.as_str()) {
            remaining_source = remaining_source.replace(item.as_str(), " ");
            target = target.replace(item.as_str(), " ");
        }
    }
    if target
        .chars()
        .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
    {
        static TOKEN: OnceLock<Regex> = OnceLock::new();
        static BRACKET: OnceLock<Regex> = OnceLock::new();
        static QUOTED: OnceLock<Regex> = OnceLock::new();
        static PLAY: OnceLock<Regex> = OnceLock::new();
        let token = TOKEN.get_or_init(|| Regex::new(r"[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*").unwrap());
        let bracket = BRACKET.get_or_init(|| Regex::new(r"[\[［（(][^\]］）)]*[\]］）)]").unwrap());
        let quoted = QUOTED.get_or_init(|| {
            Regex::new(
                r#"["“「『〈《]([A-Za-z0-9][A-Za-z0-9 '\-]*[A-Za-z0-9]|[A-Za-z0-9])["”」』〉》]"#,
            )
            .unwrap()
        });
        let play = PLAY.get_or_init(|| Regex::new(r"(?i)\b(?:playing|plays)\b").unwrap());
        let titles: Vec<String> = bracket
            .find_iter(&source)
            .filter(|m| play.is_match(m.as_str()))
            .flat_map(|m| quoted.captures_iter(m.as_str()).map(|c| c[1].to_string()))
            .collect();
        target = bracket
            .replace_all(&target, |c: &regex::Captures<'_>| {
                if !c[0].contains("播放") {
                    return c[0].to_string();
                }
                quoted
                    .replace_all(&c[0], |q: &regex::Captures<'_>| {
                        if titles.iter().any(|title| title == &q[1]) {
                            " ".to_string()
                        } else {
                            q[0].to_string()
                        }
                    })
                    .into_owned()
            })
            .into_owned();
        target = token
            .replace_all(&target, |c: &regex::Captures<'_>| {
                let v = &c[0];
                let letters = v.chars().any(|ch| ch.is_ascii_alphabetic());
                let digits = v.chars().any(|ch| ch.is_ascii_digit());
                let upper = v.chars().all(|ch| ch.is_ascii_uppercase());
                let one_vowel = (5..=6).contains(&v.len())
                    && upper
                    && v.chars().filter(|ch| "AEIOU".contains(*ch)).count() == 1
                    && v.as_bytes()
                        .windows(3)
                        .any(|w| w.iter().all(|ch| !b"AEIOU".contains(ch)))
                    && source.chars().any(|ch| ch.is_ascii_lowercase());
                let code = letters && digits
                    || v.len() == 1 && upper && v != "I"
                    || !v.contains('-')
                        && v.char_indices().any(|(i, ch)| {
                            ch.is_ascii_uppercase()
                                && v[..i].chars().any(|c| c.is_ascii_lowercase())
                        })
                    || v.len() >= 2 && upper && !v.chars().any(|ch| "AEIOU".contains(ch))
                    || one_vowel;
                let plural_brand = v.bytes().all(|b| b.is_ascii_alphabetic())
                    && v.char_indices().any(|(i, ch)| {
                        ch.is_ascii_uppercase() && v[..i].chars().any(|c| c.is_ascii_lowercase())
                    })
                    && token
                        .find_iter(&source)
                        .any(|m| m.as_str().strip_suffix('s') == Some(v));
                let initial = v.len() == 1
                    && upper
                    && v != "I"
                    && v != "A"
                    && token.find_iter(&source).any(|m| {
                        let part = m.as_str();
                        part.starts_with(v)
                            && part.as_bytes().get(1) == Some(&b'-')
                            && part.len() > 2
                            && part[2..].bytes().all(|b| b.is_ascii_lowercase())
                    });
                if initial
                    || plural_brand
                    || code && token.find_iter(&source).any(|m| m.as_str() == v)
                {
                    " ".to_string()
                } else {
                    v.to_string()
                }
            })
            .into_owned();
    }
    for optional in ["MI5", "MI6"] {
        if super::terms::contains(&source, optional) && super::terms::contains(&target, optional) {
            remaining_source = remaining_source.replace(optional, " ");
            target = target.replace(optional, " ");
        }
    }
    for term in terms {
        if term.source == term.preferred
            && super::terms::contains(&source, &term.source)
            && !super::terms::contains(&original_target, &term.preferred)
        {
            return Err("譯文缺少必須保留的代號".into());
        }
        for allowed in std::iter::once(&term.preferred).chain(term.aliases.iter()) {
            if !allowed.is_empty()
                && !term.source.is_empty()
                && super::terms::contains(&source, &term.source)
                && super::terms::contains(&target, allowed)
                && allowed.chars().any(|c| c.is_ascii_alphabetic())
            {
                remaining_source = remaining_source.replace(&term.source, " ");
                target = target.replace(allowed, " ");
            }
        }
    }
    for item in word.find_iter(&target.clone()) {
        let value = item.as_str();
        if matches!(
            value,
            "AI" | "RFID"
                | "NASA"
                | "DNA"
                | "USA"
                | "USB"
                | "TV"
                | "DVD"
                | "GPS"
                | "UN"
                | "EU"
                | "FBI"
                | "CIA"
                | "OK"
        ) && word.find_iter(&source).any(|part| part.as_str() == value)
        {
            remaining_source = word
                .replace_all(&remaining_source, |caps: &regex::Captures<'_>| {
                    if &caps[0] == value {
                        " ".to_string()
                    } else {
                        caps[0].to_string()
                    }
                })
                .into_owned();
            target = word
                .replace_all(&target, |caps: &regex::Captures<'_>| {
                    if &caps[0] == value {
                        " ".to_string()
                    } else {
                        caps[0].to_string()
                    }
                })
                .into_owned();
        }
    }
    if remaining_source.chars().any(|c| c.is_alphabetic())
        && !target.chars().any(|c| c.is_alphabetic())
    {
        return Err("譯文可能含有未翻譯內容".into());
    }
    if target.chars().any(|c| {
        c.is_alphabetic()
            && !c.is_ascii()
            && !('\u{3400}'..='\u{9fff}').contains(&c)
            && !('\u{20000}'..='\u{323af}').contains(&c)
    }) {
        return Err("譯文可能含有未翻譯內容".into());
    }
    for token in word.find_iter(&target) {
        let value = token.as_str();
        let acronym = matches!(
            value,
            "AI" | "RFID"
                | "NASA"
                | "DNA"
                | "USA"
                | "USB"
                | "TV"
                | "DVD"
                | "GPS"
                | "UN"
                | "EU"
                | "FBI"
                | "CIA"
                | "OK"
        ) && word.find_iter(&source).any(|item| item.as_str() == value);
        if !acronym {
            return Err("譯文可能含有未翻譯內容".into());
        }
    }
    Ok(())
}
