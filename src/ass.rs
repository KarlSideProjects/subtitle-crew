use crate::model::Cue;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Track {
    Original,
    #[default]
    Translated,
    Both,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Style {
    pub ink: u32,
    pub paper: u32,
    pub opacity: u8,
    pub size: u8,
    pub margin: u8,
    pub top: bool,
    pub bold: bool,
    pub serif: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            ink: 0xffffff,
            paper: 0,
            opacity: 100,
            size: 44,
            margin: 42,
            top: false,
            bold: false,
            serif: false,
        }
    }
}

impl Style {
    pub fn normalized(self) -> Self {
        Self {
            ink: self.ink & 0xffffff,
            paper: self.paper & 0xffffff,
            opacity: self.opacity.min(100),
            size: self.size.clamp(20, 88),
            margin: self.margin.clamp(6, 180),
            ..self
        }
    }

    pub fn font(self) -> &'static str {
        match (cfg!(windows), self.serif) {
            (true, false) => "Microsoft JhengHei",
            (true, true) => "MingLiU",
            (false, false) => "Noto Sans CJK TC",
            (false, true) => "Noto Serif CJK TC",
        }
    }
}

pub fn text(c: &Cue, track: Track) -> String {
    match track {
        Track::Original => crate::voice::source(&c.original),
        Track::Translated => crate::srt::display_translation(c),
        Track::Both => format!(
            "{}\n{}",
            crate::srt::display_translation(c),
            crate::voice::source(&c.original)
        ),
    }
}

// libass cannot always break CJK lines without spaces. Only lay out the output copy.
pub fn layout(c: &Cue, track: Track, style: Style) -> String {
    let budget = 2240 / usize::from(style.normalized().size);
    let mut lines = Vec::new();
    let source = crate::srt::plain_text(&text(c, track));
    for mut line in source.split('\n') {
        loop {
            let mut units = 0;
            let mut boundary = 0;
            let mut cut = 0;
            for (i, ch) in line.char_indices() {
                units += if ch.is_ascii() { 1 } else { 2 };
                if units > budget {
                    cut = if boundary > 0 { boundary } else { i };
                    break;
                }
                if ch.is_whitespace() || !ch.is_ascii() {
                    boundary = i + ch.len_utf8();
                }
            }
            if cut == 0 {
                lines.push(line);
                break;
            }
            let (left, right) = line.split_at(cut);
            lines.push(left);
            line = right;
        }
    }
    lines.join("\n")
}

fn clock(cs: u64) -> String {
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}
fn colour(rgb: u32, opacity: u8) -> String {
    let alpha = 255 - (opacity as u32 * 255 + 50) / 100;
    format!(
        "&H{alpha:02X}{:02X}{:02X}{:02X}",
        rgb & 255,
        rgb >> 8 & 255,
        rgb >> 16 & 255
    )
}

pub fn encode(cues: &[Cue], style: Style, track: Track) -> Result<String, String> {
    let s = style.normalized();
    let fg = colour(s.ink, 100);
    let bg = colour(s.paper, s.opacity);
    let mut out=format!("\u{feff}[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,{},{},{fg},{fg},{bg},{bg},{},0,0,0,100,100,0,0,3,3,0,{},32,32,{},1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",s.font(),s.size,if s.bold {-1}else{0},if s.top {8}else{2},s.margin);
    if cues.is_empty() {
        return Err("目前沒有可輸出的字幕".into());
    }
    for c in cues {
        let line = layout(c, track, s);
        if line.is_empty() {
            continue;
        }
        if c.end_ms <= c.start_ms || c.end_ms >= 36_000_000 {
            return Err(format!("第 {} 句超出 ASS 時間範圍，請改用 SRT", c.id));
        }
        // Round once from the source timeline. ASS stores hundredths of a second.
        let start = (c.start_ms + 5) / 10;
        let end = ((c.end_ms + 5) / 10).max(start + 1);
        if end >= 3_600_000 {
            return Err("ASS 無法表示十小時以上的時間碼，請改用 SRT".into());
        }
        // Neutralize override blocks and literal ASS escape sequences in untrusted text.
        let line = line
            .replace('\0', "�")
            .replace('\\', "\\\u{2060}")
            .replace('{', "\\{")
            .replace('}', "\\}")
            .replace('\n', "\\N");
        writeln!(
            out,
            "Dialogue: 0,{},{},Default,,0,0,0,,{}",
            clock(start),
            clock(end),
            line
        )
        .unwrap();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styles_times_and_literal_overrides() {
        let mut cue = Cue {
            id: 1,
            start_ms: 59997,
            end_ms: 60001,
            translation: "紅,白\r\n{\\pos(1,1)}\\N".into(),
            original: "Hi".into(),
            locked: true,
            version: 1,
        };
        let a = encode(&[cue.clone()], Style::default(), Track::Both).unwrap();
        assert!(a.contains("44,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000"));
        assert!(a.contains("0:01:00.00,0:01:00.01"));
        assert!(a.contains("紅,白\\N") && a.ends_with("\\NHi\n") && !a.contains("{\\pos"));
        assert_eq!(a.matches("Dialogue:").count(), 1);
        let s = Style {
            ink: 0xff8020,
            opacity: 0,
            bold: true,
            top: true,
            ..Style::default()
        };
        let a = encode(&[cue.clone()], s, Track::Original).unwrap();
        assert!(a.contains("&H002080FF") && a.contains("&HFF000000") && a.ends_with(",,Hi\n"));
        cue.translation = "測試一行很長的中文字幕".repeat(6);
        let layout = layout(&cue, Track::Translated, s);
        assert!(layout.lines().count() >= 3);
        assert_eq!(layout.replace('\n', ""), cue.translation);
        cue.end_ms = 36_000_000;
        assert!(encode(&[cue], s, Track::Original).is_err());
    }

    #[test]
    fn overlay_and_export_keep_dialogue_without_markup() {
        let cue = Cue {
            id: 5,
            start_ms: 1250,
            end_ms: 3010,
            translation: "<i>你好</i> <b>朋友</b>\n<i> </i>".into(),
            original: "{\\an8}&lt;i&gt;Hello&lt;/i&gt; 2 < 3".into(),
            ..Default::default()
        };
        let style = Style::default();
        assert_eq!(layout(&cue, Track::Both, style), "你好 朋友\nHello 2 < 3");
        let empty = Cue {
            id: 6,
            start_ms: 3500,
            end_ms: 4500,
            translation: "<i> </i>".into(),
            ..Default::default()
        };
        let ass = encode(&[cue, empty], style, Track::Both).unwrap();
        assert_eq!(ass.matches("Dialogue: ").count(), 1);
        assert!(ass.ends_with(
            "Dialogue: 0,0:00:01.25,0:00:03.01,Default,,0,0,0,,你好 朋友\\NHello 2 < 3\n"
        ));
    }
}
