//! Offline subtitle quality checks. Findings are advisory and never modify subtitles.
pub mod evidence;
pub mod semantic;
use crate::model::Cue;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub cue_id: usize,
    pub severity: Severity,
    pub code: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub total: usize,
    pub translated: usize,
    pub findings: Vec<Finding>,
}

/// Run deterministic checks against the current subtitle snapshot.
pub fn check(cues: &[Cue]) -> Report {
    check_with_options(cues, &extra::Options::default())
}

pub fn check_with_options(cues: &[Cue], options: &extra::Options) -> Report {
    check_with_terms(cues, options, &[])
}

pub fn check_with_terms(cues: &[Cue], options: &extra::Options, terms: &[Term]) -> Report {
    static TAGS: OnceLock<Regex> = OnceLock::new();
    let tags = TAGS.get_or_init(|| Regex::new(r"<[^>]+>|\{\\[^}]+\}").expect("valid regex"));
    let mut findings = Vec::new();
    let mut add = |cue_id, severity, code: &str, detail: &str| {
        findings.push(Finding {
            cue_id,
            severity,
            code: code.into(),
            detail: detail.into(),
        })
    };
    for (index, cue) in cues.iter().enumerate() {
        let text = cue.translation.trim();
        if text.is_empty() {
            add(cue.id, Severity::Error, "empty", "譯文為空");
        }
        if !text.is_empty() && text == cue.original.trim() {
            add(cue.id, Severity::Warning, "untranslated", "譯文與原文相同");
        }
        if !text.is_empty() && language::validate(&cue.original, text, terms).is_err() {
            add(
                cue.id,
                Severity::Warning,
                "language",
                "譯文可能含有未翻譯內容",
            );
        }
        let source_tags: Vec<_> = tags.find_iter(&cue.original).map(|m| m.as_str()).collect();
        let target_tags: Vec<_> = tags.find_iter(text).map(|m| m.as_str()).collect();
        if source_tags != target_tags {
            add(cue.id, Severity::Warning, "tags", "格式標籤與原文不同");
        }
        if cue.end_ms <= cue.start_ms {
            add(cue.id, Severity::Error, "duration", "字幕時間長度無效");
        } else if text.chars().filter(|c| !c.is_whitespace()).count() as f64 * 1000.0
            / (cue.end_ms - cue.start_ms) as f64
            > options.max_cps
        {
            add(cue.id, Severity::Warning, "cps", "閱讀速度超過設定門檻");
        }
        if text.lines().count() > options.max_lines
            || text
                .lines()
                .any(|line| line.chars().count() > options.max_line_chars)
        {
            add(cue.id, Severity::Info, "lines", "字幕行數過多或單行過長");
        }
        if let Some(previous) = index.checked_sub(1).and_then(|i| cues.get(i)) {
            if cue.start_ms < previous.end_ms {
                add(cue.id, Severity::Warning, "overlap", "與上一條字幕時間重疊");
            }
            if !previous.translation.trim().is_empty()
                && text == previous.translation.trim()
                && cue.original.trim() != previous.original.trim()
            {
                add(
                    cue.id,
                    Severity::Warning,
                    "duplicate",
                    "不同原文的相鄰譯文重複",
                );
            }
        }
    }
    let mut offset = 0;
    for ids in review_units(cues) {
        let group = &cues[offset..offset + ids.len()];
        offset += ids.len();
        let source = group
            .iter()
            .map(|cue| cue.original.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let target = group
            .iter()
            .map(|cue| cue.translation.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !target.trim().is_empty() && quantities(&source) != quantities(&target) {
            if let Some(id) = ids.first() {
                add(*id, Severity::Warning, "numbers", "數字或單位與原文不同");
            }
        }
    }
    let alignment = guard::alignment(cues, terms);
    findings.extend(number_alignment(cues).into_iter().filter(|item| {
        !alignment
            .iter()
            .any(|existing| existing.cue_id == item.cue_id)
    }));
    findings.extend(alignment);
    findings.extend(semantic::findings(cues));
    findings.extend(evidence::findings(cues));
    Report {
        total: cues.len(),
        translated: cues
            .iter()
            .filter(|c| !c.translation.trim().is_empty())
            .count(),
        findings,
    }
}

/// Identify individual numeric anchors shifted between complete adjacent sentences.
pub fn number_alignment(cues: &[Cue]) -> Vec<Finding> {
    let mut result = Vec::new();
    for pair in cues.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        if !first
            .original
            .trim_end()
            .ends_with(['.', '!', '?', '。', '！', '？'])
            || first.translation.trim().is_empty()
            || second.translation.trim().is_empty()
        {
            continue;
        }
        let shifted = |source: &Cue, other: &Cue| {
            let origin = quantities(&source.original);
            let target = quantities(&source.translation);
            let other_origin = quantities(&other.original);
            let other_target = quantities(&other.translation);
            origin.iter().any(|number| {
                !target.contains(number)
                    && !other_origin.contains(number)
                    && other_target.contains(number)
            })
        };
        if shifted(first, second) || shifted(second, first) {
            for cue in pair {
                if !result
                    .iter()
                    .any(|finding: &Finding| finding.cue_id == cue.id)
                {
                    result.push(Finding {
                        cue_id: cue.id,
                        severity: Severity::Warning,
                        code: "alignment_number".into(),
                        detail: "相鄰字幕的數字可能錯位，請查看上下文".into(),
                    });
                }
            }
        }
    }
    result
}

/// Count findings by check code for a compact report.
pub fn counts(report: &Report) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for finding in &report.findings {
        *counts.entry(finding.code.clone()).or_default() += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cue(id: usize, original: &str, translation: &str, start_ms: u64, end_ms: u64) -> Cue {
        Cue {
            id,
            original: original.into(),
            translation: translation.into(),
            start_ms,
            end_ms,
            locked: false,
            version: 0,
        }
    }
    #[test]
    fn finds_empty_numbers_tags_and_overlap() {
        let report = check(&[
            cue(1, "<i>12</i>", "<i>13</i>", 0, 2000),
            cue(2, "Hello", "", 1000, 3000),
        ]);
        assert_eq!(report.total, 2);
        assert_eq!(report.translated, 1);
        assert!(report.findings.iter().any(|f| f.code == "numbers"));
        assert!(report.findings.iter().any(|f| f.code == "empty"));
        assert!(report.findings.iter().any(|f| f.code == "overlap"));
    }
}

/// Groups nearby cues for review without crossing long pauses or duration limits.
pub fn review_units(cues: &[Cue]) -> Vec<Vec<usize>> {
    let mut units: Vec<Vec<usize>> = Vec::new();
    let mut first_start = 0;
    let mut last_end = 0;
    for (index, cue) in cues.iter().enumerate() {
        let split = units.last().is_none_or(|unit| {
            let previous = index.checked_sub(1).and_then(|i| cues.get(i));
            let boundary = previous.is_some_and(|item| {
                item.original
                    .trim_end()
                    .ends_with(['.', '!', '?', '。', '！', '？'])
                    || (cue.original.trim_start().starts_with('-')
                        && item.original.trim_start().starts_with('-'))
            });
            boundary
                || unit.len() >= 4
                || cue.start_ms.saturating_sub(last_end) > 1200
                || cue.end_ms.saturating_sub(first_start) > 12000
        });
        if split {
            units.push(Vec::new());
            first_start = cue.start_ms;
        }
        units.last_mut().expect("unit exists").push(cue.id);
        last_end = cue.end_ms;
    }
    units
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Term {
    pub source: String,
    pub preferred: String,
    pub aliases: Vec<String>,
    pub forbidden: Vec<String>,
}

/// Flags translations that omit required terminology or contain forbidden terms.
pub fn check_terms(cues: &[Cue], terms: &[Term]) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut offset = 0;
    for ids in review_units(cues) {
        let group = &cues[offset..offset + ids.len()];
        offset += ids.len();
        let source = group
            .iter()
            .map(|cue| cue.original.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let target = group
            .iter()
            .map(|cue| cue.translation.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let Some(id) = ids.first().copied() else {
            continue;
        };
        for term in terms {
            if term.source.is_empty() || !terms::contains(&source, &term.source) {
                continue;
            }
            if !term.preferred.is_empty()
                && !target.contains(&term.preferred)
                && !term
                    .aliases
                    .iter()
                    .any(|alias| !alias.is_empty() && target.contains(alias))
            {
                findings.push(Finding {
                    cue_id: id,
                    severity: Severity::Warning,
                    code: "term_missing".into(),
                    detail: term.source.clone(),
                });
            }
            if term
                .forbidden
                .iter()
                .any(|word| !word.is_empty() && target.contains(word))
            {
                findings.push(Finding {
                    cue_id: id,
                    severity: Severity::Warning,
                    code: "term_forbidden".into(),
                    detail: term.source.clone(),
                });
            }
        }
    }
    findings
}

#[cfg(test)]
mod advanced_tests {
    use super::*;
    #[test]
    fn splits_units_at_pause_and_checks_terms() {
        let a = Cue {
            id: 1,
            start_ms: 0,
            end_ms: 1000,
            original: "Alice".into(),
            translation: "愛麗絲".into(),
            ..Default::default()
        };
        let b = Cue {
            id: 2,
            start_ms: 2301,
            end_ms: 3000,
            original: "Alice".into(),
            translation: "錯名".into(),
            ..Default::default()
        };
        let cues = vec![a, b];
        assert_eq!(review_units(&cues), vec![vec![1], vec![2]]);
        let terms = vec![Term {
            source: "Alice".into(),
            preferred: "愛麗絲".into(),
            aliases: vec![],
            forbidden: vec!["錯名".into()],
        }];
        assert_eq!(check_terms(&cues, &terms).len(), 2);
    }
}

pub mod language;

pub mod guard;

pub mod ai;

/// Normalize common numeric forms and conservative, exact unit conversions.
pub(crate) fn quantities(text: &str) -> Vec<String> {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| Regex::new(r"(?i)(\d[\d,]*(?:\.\d+)?(?:[:/\-]\d+)*)(?:\s*)((?:people|persons?|dollars?|usd|twd|ntd|kilometers?|km|miles?|meters?|m|hours?|hrs?|minutes?|mins?|seconds?|secs?|kg|g)(?-u:\b)|人|美元|新台幣|台幣|元|塊|公里|千米|英里|公尺|米|小時|分鐘|秒|公斤|克|%|％)?").expect("valid regex"));
    let normalized = numbers::normalize(text);
    let mut result = Vec::new();
    for cap in pattern.captures_iter(&normalized) {
        let raw = cap[1].replace(',', "");
        let unit = cap.get(2).map_or("", |m| m.as_str());
        let unit_lower = unit.to_lowercase();
        let factor = match unit_lower.as_str() {
            "people" | "person" | "persons" | "人" => Some((1.0, "people")),
            "dollar" | "dollars" | "usd" | "美元" => Some((1.0, "usd")),
            "twd" | "ntd" | "新台幣" | "台幣" => Some((1.0, "twd")),
            "元" | "塊" => Some((1.0, "currency")),
            "km" | "kilometer" | "kilometers" | "公里" | "千米" => Some((1000.0, "length")),
            "mile" | "miles" | "英里" => Some((1609.344, "length")),
            "m" | "meter" | "meters" | "公尺" | "米" => Some((1.0, "length")),
            "kg" | "公斤" => Some((1000.0, "mass")),
            "g" | "克" => Some((1.0, "mass")),
            "hour" | "hours" | "hr" | "hrs" | "小時" => Some((3600.0, "time")),
            "minute" | "minutes" | "min" | "mins" | "分鐘" => Some((60.0, "time")),
            "second" | "seconds" | "sec" | "secs" | "秒" => Some((1.0, "time")),
            "%" | "％" => Some((1.0, "percent")),
            _ => None,
        };
        let normalized = match (raw.parse::<f64>(), factor) {
            (Ok(value), Some((scale, kind))) if value.is_finite() => {
                format!("{kind}:{:.6}", value * scale)
            }
            (Ok(value), None) if value.is_finite() => format!("number:{value:.6}"),
            _ => format!("literal:{}", raw.replace('-', "/")),
        };
        result.push(normalized);
    }
    result.sort();
    result
}

pub mod extra;

pub mod cache;

pub mod report;

#[cfg(test)]
mod quantity_tests {
    use super::*;
    #[test]
    fn converts_common_units_and_dates() {
        assert_eq!(quantities("12 miles"), quantities("12 英里"));
        assert_ne!(quantities("12 miles"), quantities("20 英里"));
        assert_eq!(quantities("12 monkeys"), quantities("12"));
        assert_eq!(quantities("2 km"), quantities("2000 公尺"));
        assert_eq!(quantities("1 hour"), quantities("60 分鐘"));
        assert_eq!(quantities("$100"), quantities("一百美元"));
        assert_eq!(quantities("2024-12-03"), quantities("二零二四年十二月三日"));
        assert_eq!(quantities("2025-01-02"), quantities("2025/01/02"));
        assert_ne!(quantities("10 km"), quantities("10 m"));
        assert_ne!(quantities("15 人 50 元"), quantities("50 人 15 元"));
    }
    #[test]
    fn compares_numbers_across_a_unit() {
        let cues = vec![
            Cue {
                id: 1,
                original: "It costs 10".into(),
                translation: "價格為".into(),
                start_ms: 0,
                end_ms: 1000,
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "dollars.".into(),
                translation: "10 美元。".into(),
                start_ms: 1100,
                end_ms: 2000,
                ..Default::default()
            },
        ];
        assert!(!check(&cues).findings.iter().any(|f| f.code == "numbers"));
    }
}

pub mod decision;

pub mod terms;

pub mod numbers;

pub mod session;

pub mod v5;

pub(crate) mod v10;
pub mod v6;
