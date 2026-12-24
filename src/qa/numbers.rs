//! Conservative normalization of Chinese numerals when followed by a known unit.
use regex::{Captures, Regex};
use std::sync::OnceLock;

fn digit(c: char) -> Option<u64> {
    match c {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '兩' | '贰' | '貳' => Some(2),
        '三' | '參' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陸' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn chinese_number(text: &str) -> Option<u64> {
    if text.chars().all(|c| digit(c).is_some()) {
        return text
            .chars()
            .try_fold(0u64, |n, c| n.checked_mul(10)?.checked_add(digit(c)?));
    }
    let (mut total, mut section, mut current) = (0u64, 0u64, 0u64);
    for c in text.chars() {
        if let Some(d) = digit(c) {
            current = d;
            continue;
        }
        let scale = match c {
            '十' | '拾' => 10,
            '百' | '佰' => 100,
            '千' | '仟' => 1000,
            '萬' | '万' => 10000,
            '億' | '亿' => 100000000,
            _ => return None,
        };
        if scale < 10000 {
            section = section.checked_add(current.max(1) * scale)?;
        } else {
            total = total.checked_add(section.checked_add(current)?.checked_mul(scale)?)?;
            section = 0;
        }
        current = 0;
    }
    total.checked_add(section)?.checked_add(current)
}

pub fn normalize(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let pattern = RE.get_or_init(|| Regex::new(r"([零〇一壹二兩贰貳三參四肆五伍六陸七柒八捌九玖十拾百佰千仟萬万億亿]+)(年|月|日|號|公里|千米|公尺|米|公斤|克|小時|分鐘|秒|元|塊|美元|台幣|%|％)").expect("valid regex"));
    let converted =
        pattern.replace_all(text, |caps: &Captures<'_>| match chinese_number(&caps[1]) {
            Some(number) => format!("{}{}", number, &caps[2]),
            None => caps[0].to_owned(),
        });
    static DATES: OnceLock<Regex> = OnceLock::new();
    let dates = DATES.get_or_init(|| {
        Regex::new(r"(\d{4})[年/-](\d{1,2})[月/-](\d{1,2})[日號]?").expect("valid regex")
    });
    let converted = dates.replace_all(&converted, |caps: &Captures<'_>| {
        format!(
            "{}/{}/{}",
            &caps[1],
            caps[2].parse::<u32>().unwrap_or(0),
            caps[3].parse::<u32>().unwrap_or(0)
        )
    });
    static DOLLARS: OnceLock<Regex> = OnceLock::new();
    let dollars =
        DOLLARS.get_or_init(|| Regex::new(r"\$\s*(\d[\d,]*(?:\.\d+)?)").expect("valid regex"));
    dollars.replace_all(&converted, "$1美元").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_chinese_numerals_only_with_units() {
        assert_eq!(normalize("二零二四年十二月三日"), "2024/12/3");
        assert_eq!(normalize("兩千三百公里"), "2300公里");
        assert_eq!(normalize("一個人"), "一個人");
        assert_eq!(normalize("一萬二千元"), "12000元");
    }
}
