use regex::Regex;
use std::sync::OnceLock;

use crate::srt::markup;

const SOUNDS: &str = "あアおオうウはハえエぁァぉォぅゥぇェ啊嗚唔嗯哈欸";

fn runs() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        // Join a wrap within a long vocalization, but keep separate spoken lines.
        let repeated = SOUNDS
            .chars()
            .map(|sound| format!(r"{sound}(?:(?:\r\n|[\r\n])[\t ]*{sound}|{sound}){{3,}}"))
            .collect::<Vec<_>>()
            .join("|");
        Regex::new(&format!(
            "(?P<markup>{})|(?P<voice>{repeated})|(?P<punct>[！!]{{5,}}|—{{5,}}|ー{{5,}}|～{{5,}}|〜{{5,}}|~{{5,}})",
            markup().as_str()
        ))
        .expect("subtitle markup and extended sounds")
    })
}

/// Shorten extended sounds in model input while retaining the source language.
pub fn source(text: &str) -> String {
    shorten(text, false)
}

/// Shorten extended sounds in translated text.
pub fn translated(text: &str) -> String {
    shorten(text, true)
}

/// Translate a cue locally only when its entire visible text is one extended sound.
pub fn standalone(text: &str) -> Option<String> {
    let visible = markup().replace_all(text, "");
    let visible = visible.trim();
    let found = runs().captures(visible)?.name("voice")?;
    if found.start() != 0
        || found
            .as_str()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .count()
            < 5
        || !visible[found.end()..].chars().all(terminal_punctuation)
    {
        return None;
    }
    let shortened = translated(text);
    (shortened != text).then_some(shortened)
}

fn terminal_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '!' | '！' | '?' | '？' | '.' | '。' | '…' | '‥' | '、' | '，' | ','
    )
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '々' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ')
}

fn shorten(text: &str, translate: bool) -> String {
    let mut output = String::with_capacity(text.len());
    let mut last_end = 0;
    for captures in runs().captures_iter(text) {
        if let Some(found) = captures.name("punct") {
            let ch = found.as_str().chars().next().expect("nonempty punctuation");
            output.push_str(&text[last_end..found.start()]);
            match ch {
                '—' => output.push_str("——"),
                'ー' if translate => output.push_str("——"),
                _ => output.push(ch),
            }
            last_end = found.end();
            continue;
        }
        let Some(found) = captures.name("voice") else {
            continue;
        };
        let prefix = &text[..found.start()];
        let suffix = &text[found.end()..];
        let before = prefix
            .ends_with(['>', '}', ';'])
            .then(|| markup().replace_all(prefix, ""));
        let after = suffix
            .starts_with(['<', '{', '&'])
            .then(|| markup().replace_all(suffix, ""));
        let before = before.as_deref().unwrap_or(prefix);
        let after = after.as_deref().unwrap_or(suffix);
        if after.starts_with(word_char) {
            continue;
        }
        let sound = found.as_str().chars().next().expect("nonempty voice");
        let attached = before.ends_with(word_char);
        let japanese_tail =
            attached && matches!(sound, 'あ' | 'ア' | 'ぁ' | 'ァ' | 'お' | 'オ' | 'ぉ' | 'ォ');
        if !japanese_tail && found.as_str().chars().filter(|&ch| ch == sound).count() < 5 {
            continue;
        }
        let existing_tail = after.starts_with(['ー', '—', '～', '〜', '~']);
        let (short, tail, ending) = match sound {
            _ if japanese_tail => (Some(""), if translate { "——" } else { "ー" }, "！"),
            'あ' | 'ア' | 'ぁ' | 'ァ' | 'お' | 'オ' | 'ぉ' | 'ォ' if translate => {
                (Some("啊"), "——", "！")
            }
            'え' | 'エ' | 'ぇ' | 'ェ' if translate && !attached => (Some("欸"), "——", "！"),
            'う' | 'ウ' | 'ぅ' | 'ゥ' if translate && !attached => (Some("唔"), "", "……"),
            'は' | 'ハ' if attached => continue,
            'は' | 'ハ' if translate => (Some("哈哈哈"), "", "！"),
            'は' => (Some("ははは"), "", "！"),
            'ハ' => (Some("ハハハ"), "", "！"),
            '啊' if attached => (Some(""), "——", "！"),
            '啊' | '欸' => (None, "——", "！"),
            '嗚' | '唔' | '嗯' => (None, "", "……"),
            '哈' => (Some("哈哈哈"), "", "！"),
            _ if translate => continue,
            'う' | 'ウ' | 'ぅ' | 'ゥ' => (None, "ー", "……"),
            _ => (None, "ー", "！"),
        };
        output.push_str(&text[last_end..found.start()]);
        match short {
            Some(short) => output.push_str(short),
            None => output.push(sound),
        }
        if !existing_tail {
            output.push_str(tail);
        }
        let rest = after.trim_start_matches([' ', '\t']);
        if rest.is_empty() || rest.starts_with(['\n', '\r', '」', '』', '”', '’', '）', ')', '】'])
        {
            output.push_str(ending);
        }
        last_end = found.end();
    }
    output.push_str(&text[last_end..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_sounds() {
        for (text, expected) in [
            ("ああああああああああ", "啊——！"),
            ("ううううううう", "唔……"),
            ("ははははははは", "哈哈哈！"),
            ("哈哈哈哈哈", "哈哈哈！"),
            ("啊啊啊啊啊", "啊——！"),
            ("唔唔唔唔唔", "唔……"),
            ("{\\i1}<i>あああ\r\n あああ</i>？", "{\\i1}<i>啊——</i>？"),
        ] {
            assert_eq!(standalone(text).as_deref(), Some(expected));
            assert_eq!(translated(text), expected);
            assert_eq!(translated(expected), expected);
        }
    }

    #[test]
    fn dialogue_keeps_words_and_compacts_only_voice() {
        let wrapped = format!("これはな{}\n{}！", "あ".repeat(300), "あ".repeat(300));
        for (text, expected) in [
            ("いやあああああ", "いやー！"),
            ("もう一回いくぞおおおお", "もう一回いくぞー！"),
            (&wrapped, "これはなー！"),
            (
                "&lt;i&gt;いやあああああ&lt;/i&gt;?!",
                "&lt;i&gt;いやー&lt;/i&gt;?!",
            ),
        ] {
            assert_eq!(source(text), expected);
            assert_eq!(source(expected), expected);
            assert_eq!(standalone(text), None);
        }
        assert_eq!(translated("不要啊啊啊啊啊"), "不要——！");
        assert_eq!(
            translated("<i>再來一次啊啊啊啊啊</i>\nはははははは"),
            "<i>再來一次——！</i>\n哈哈哈！"
        );
        assert_eq!(translated("啊啊啊啊啊——————！！！！！！"), "啊——！");
        assert_eq!(translated("好～～～～～～"), "好～");
        assert_eq!(translated("好ーーーーーー"), "好——");
        assert_eq!(translated("再來一次——！"), "再來一次——！");
    }

    #[test]
    fn ordinary_words_short_sounds_and_markup_are_preserved() {
        for text in [
            "ああ、そうなんだ。",
            "哈、哈哈！",
            "哈哈哈哈",
            "不要，不要，不要！",
            "111111 888888 漂漂亮亮",
            "ははははは母",
            "あああああいうえお",
            "<font face=\"あああああ\">你好</font>",
            "{\\fnあああああ}你好",
        ] {
            assert_eq!(translated(text), text);
            assert_eq!(source(text), text);
            assert_eq!(standalone(text), None);
        }
        assert_eq!(standalone("ああああ！！！！！"), None);
        assert_eq!(translated("ううううう！\nううううう！"), "唔！\n唔！");
    }
}
