use crate::model::Cue;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transcript {
    pub lines: Vec<TranscriptLine>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    used_for_translation: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranscriptLine {
    id: usize,
    pub text: String,
    pub low: Option<f32>,
    flagged: bool,
    pub semantic: Option<u8>,
    pub confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    raw: Option<String>,
}

impl TranscriptLine {
    pub fn raw_text<'a>(&'a self, cue: &'a Cue) -> &'a str {
        self.raw.as_deref().unwrap_or(&cue.original)
    }

    pub fn pending(&self) -> bool {
        !self.confirmed
            && (self.flagged || self.low.is_none() || self.semantic.is_some_and(|s| s > 0))
    }

    pub fn reason(&self) -> &'static str {
        if self.confirmed {
            "已人工確認"
        } else if self.low.is_none() {
            "缺少辨識信心資料"
        } else if self.flagged && self.semantic.is_some_and(|s| s > 0) {
            "辨識信心較低，語意也有疑慮"
        } else if self.flagged {
            "辨識信心較低"
        } else if self.semantic.is_some_and(|s| s > 0) {
            "語意可能有誤"
        } else if self.semantic.is_none() {
            "尚未檢查語意"
        } else {
            "自動保留"
        }
    }
}

impl Transcript {
    pub fn new(cues: &[Cue], scores: &[Option<f32>]) -> Self {
        let mut lines: Vec<_> = cues
            .iter()
            .enumerate()
            .map(|(i, c)| TranscriptLine {
                id: c.id,
                text: c.original.clone(),
                low: scores.get(i).copied().flatten(),
                flagged: false,
                confirmed: false,
                semantic: None,
                raw: None,
            })
            .collect();
        let mut ranked: Vec<_> = lines
            .iter_mut()
            .filter_map(|line| Some((line.low?, line)))
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        // 短片或全部清楚時，不為湊足兩成而要求重聽高信心句。
        let count = ranked.len().div_ceil(5);
        for (score, line) in ranked.into_iter().take(count) {
            line.flagged = score < 0.9;
        }
        Self {
            lines,
            used_for_translation: false,
        }
    }

    pub fn needs_check(&self) -> bool {
        self.lines
            .iter()
            .any(|l| !l.confirmed && l.semantic.is_none())
    }

    pub fn complete(&self) -> bool {
        !self.needs_check() && !self.lines.iter().any(TranscriptLine::pending)
    }

    pub(crate) fn validate(&self, cues: &[Cue]) -> Result<(), String> {
        if cues.is_empty()
            || self.lines.len() != cues.len()
            || self.lines.iter().zip(cues).any(|(l, c)| {
                l.id != c.id
                    || l.low.is_some_and(|s| !(0.0..=1.0).contains(&s))
                    || l.semantic.is_some_and(|s| s > 2)
                    || l.text.trim().is_empty()
                    || (!l.confirmed && l.text != c.original)
                    || l.raw.as_ref().is_some_and(|raw| {
                        !self.used_for_translation || !l.confirmed || raw.trim().is_empty()
                    })
            })
        {
            return Err("逐字稿與原始字幕不符，請重新開啟正確的進度".into());
        }
        Ok(())
    }

    pub fn used_for_translation(&self) -> bool {
        self.used_for_translation
    }

    pub fn apply_to_translation(&mut self, cues: &mut [Cue]) -> Result<(), String> {
        self.validate(cues)?;
        if !self.complete() {
            return Err("請先完成逐字稿校對。".into());
        }
        if cues
            .iter()
            .any(|cue| cue.locked || !cue.translation.is_empty() || cue.version != 0)
        {
            return Err("這個專案已有翻譯進度。".into());
        }
        for (line, cue) in self.lines.iter_mut().zip(cues) {
            if line.confirmed && line.text != cue.original {
                let previous = std::mem::replace(&mut cue.original, line.text.clone());
                let raw = line.raw.take().unwrap_or(previous);
                if raw != cue.original {
                    line.raw = Some(raw);
                }
            }
        }
        self.used_for_translation = true;
        Ok(())
    }

    pub fn original_srt(&self, cues: &[Cue]) -> Result<String, String> {
        self.validate(cues)?;
        let mut raw = cues.to_vec();
        for (cue, line) in raw.iter_mut().zip(&self.lines) {
            if let Some(text) = &line.raw {
                cue.original.clone_from(text);
            }
        }
        Ok(crate::srt::export(&raw, false))
    }

    pub fn export(&self, cues: &[Cue], srt: bool) -> Result<String, String> {
        self.validate(cues)?;
        if !srt {
            return Ok(self
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"));
        }
        let mut copy = cues.to_vec();
        for (c, l) in copy.iter_mut().zip(&self.lines) {
            c.original.clone_from(&l.text);
        }
        Ok(crate::srt::export(&copy, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_transcript_keeps_original_audio_text_after_translation() {
        let mut cues = [
            Cue {
                id: 1,
                original: "原先聽寫".into(),
                start_ms: 120,
                end_ms: 160,
                ..Default::default()
            },
            Cue {
                id: 2,
                original: "自動保留".into(),
                start_ms: 170,
                end_ms: 300,
                ..Default::default()
            },
        ];
        let legacy = serde_json::json!({"lines": [
            {"id": 1, "text": "人工校正", "low": 0.7, "flagged": true, "semantic": 2, "confirmed": true},
            {"id": 2, "text": "自動保留", "low": 0.99, "flagged": false, "semantic": 0, "confirmed": false},
        ]});
        let mut transcript: Transcript = serde_json::from_value(legacy).unwrap();
        let original = crate::srt::export(&cues, false);
        assert!(!transcript.used_for_translation());
        assert_eq!(transcript.original_srt(&cues).unwrap(), original);
        assert_eq!(transcript.lines[0].raw_text(&cues[0]), "原先聽寫");

        transcript.apply_to_translation(&mut cues).unwrap();
        assert!(transcript.used_for_translation());
        assert_eq!(cues[0].original, "人工校正");
        assert_eq!(
            (cues[0].id, cues[0].start_ms, cues[0].end_ms),
            (1, 120, 160)
        );
        let saved = serde_json::to_value(&transcript).unwrap();
        assert_eq!(saved["lines"][0]["raw"], "原先聽寫");
        assert!(saved["lines"][1].get("raw").is_none());
        let mut loaded: Transcript = serde_json::from_value(saved).unwrap();
        assert!(loaded.used_for_translation());
        assert_eq!(loaded.lines[0].raw_text(&cues[0]), "原先聽寫");
        assert_eq!(loaded.original_srt(&cues).unwrap(), original);

        loaded.lines[0].text = "再次校正".into();
        loaded.apply_to_translation(&mut cues).unwrap();
        assert_eq!(cues[0].original, "再次校正");
        assert_eq!(loaded.original_srt(&cues).unwrap(), original);
        loaded.lines[0].text = loaded.lines[0].raw_text(&cues[0]).to_owned();
        loaded.apply_to_translation(&mut cues).unwrap();
        assert!(loaded.lines[0].raw.is_none());
        assert_eq!(loaded.original_srt(&cues).unwrap(), original);
    }

    #[test]
    fn cannot_apply_an_incomplete_transcript_or_rewrite_existing_translation() {
        let mut cues = [Cue {
            id: 1,
            original: "原先聽寫".into(),
            ..Default::default()
        }];
        let mut transcript = Transcript::new(&cues, &[Some(0.99)]);
        assert!(transcript.apply_to_translation(&mut cues).is_err());
        transcript.lines[0].text = "人工校正".into();
        transcript.lines[0].confirmed = true;
        cues[0].translation = "已有譯文".into();
        assert!(transcript.apply_to_translation(&mut cues).is_err());
        assert_eq!(cues[0].original, "原先聽寫");
        assert_eq!(cues[0].translation, "已有譯文");
        assert!(!transcript.used_for_translation());
    }

    #[test]
    fn review_only_risks_and_keep_human_text_separate() {
        let cues: Vec<_> = (1..=5)
            .map(|id| Cue {
                id,
                original: format!("原句{id}"),
                start_ms: 1000 * id as u64,
                end_ms: 1000 * id as u64 + 500,
                ..Default::default()
            })
            .collect();
        let mut t = Transcript::new(
            &cues,
            &[Some(0.99), Some(0.6), Some(0.8), Some(0.92), Some(0.98)],
        );
        assert!(t.needs_check());
        assert!(!t.complete());
        for l in &mut t.lines {
            l.semantic = Some(0);
        }
        t.lines[3].semantic = Some(1);
        assert_eq!(
            t.lines
                .iter()
                .map(TranscriptLine::pending)
                .collect::<Vec<_>>(),
            [false, true, false, true, false]
        );
        t.lines[1].text = "更正".into();
        t.lines[1].confirmed = true;
        t.lines[3].confirmed = true;
        assert!(t.complete());
        let text = t.export(&cues, false).unwrap();
        assert_eq!(text, "原句1\n更正\n原句3\n原句4\n原句5");
        let srt = crate::srt::parse(&t.export(&cues, true).unwrap()).unwrap();
        assert_eq!(srt[1].original, "更正");
        assert_eq!(srt[1].start_ms, 2000);
        assert_eq!(cues[1].original, "原句2");
        t.lines.swap(1, 2);
        assert!(t.validate(&cues).is_err());
        assert!(Transcript::new(&cues, &[])
            .lines
            .iter()
            .all(TranscriptLine::pending));
        assert!(!Transcript::new(&cues, &[Some(0.99); 5])
            .lines
            .iter()
            .any(TranscriptLine::pending));
    }
}
