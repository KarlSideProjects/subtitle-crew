use crate::model::Cue;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transcript {
    pub lines: Vec<TranscriptLine>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranscriptLine {
    id: usize,
    pub text: String,
    pub low: Option<f32>,
    flagged: bool,
    pub semantic: Option<u8>,
    pub confirmed: bool,
}

impl TranscriptLine {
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
        Self { lines }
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
            })
        {
            return Err("逐字稿與原始字幕不符，請重新開啟正確的進度".into());
        }
        Ok(())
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
