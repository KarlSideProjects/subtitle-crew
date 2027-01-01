use crate::{gui_edit, gui_final_review};
use std::{collections::HashMap, path::Path, sync::Arc};
use subtitle_crew::{
    final_review,
    model::{Cue, Project},
    srt,
};

pub(super) const NAMES: [&str; 7] = [
    "讀取字幕",
    "整理名詞",
    "初譯",
    "審校",
    "技術全檢",
    "集中終審",
    "匯出副本",
];

#[derive(Default)]
pub(super) struct Copies {
    completed: [bool; 7],
    texts: [Option<Arc<str>>; 7],
    initial_uses_current: bool,
}

impl Copies {
    pub(super) fn observe(&mut self, project: &Project, completed: [bool; 7]) {
        let mut formal = None;
        for (station, &done) in completed.iter().enumerate().take(6).skip(2) {
            if !done {
                self.texts[station] = None;
            } else if !self.completed[station] {
                match station {
                    2 => {
                        (self.texts[station], self.initial_uses_current) = initial_srt(project);
                    }
                    3 => self.texts[station] = stage_srt(project, &project.cues),
                    4 | 5 => {
                        self.texts[station] = formal
                            .get_or_insert_with(|| {
                                gui_final_review::formal_cues(project)
                                    .ok()
                                    .map(|cues| Arc::from(srt::export(&cues, true)))
                            })
                            .clone();
                    }
                    _ => {}
                }
            }
        }
        self.completed = completed;
    }

    pub(super) fn get(&self, station: usize) -> Option<Arc<str>> {
        if !*self.completed.get(station)? {
            return None;
        }
        self.texts[station].clone()
    }

    pub(super) fn initial_uses_current(&self) -> bool {
        self.texts[2].is_some() && self.initial_uses_current
    }

    pub(super) fn record_export(&mut self, text: Option<String>) {
        // Opening another save dialog can hide this copy until the dialog closes.
        self.texts[6] = text.map(Arc::from);
    }
}

fn initial_srt(project: &Project) -> (Option<Arc<str>>, bool) {
    let legacy: HashMap<_, _> = project.v11.draft.iter().map(|cue| (cue.id, cue)).collect();
    let mut cues = project.cues.clone();
    let mut uses_current = false;
    for (index, cue) in cues.iter_mut().enumerate() {
        if project
            .original_baseline
            .as_ref()
            .and_then(|base| base.get(index))
            .is_some_and(|base| base.locked)
        {
            continue;
        }
        let draft = gui_edit::initial_draft(project, cue, || {
            legacy
                .get(&cue.id)
                .copied()
                .filter(|_| !project.series.manual_cues.contains(&cue.id))
        });
        if cue.locked {
            uses_current |= draft != Some(cue.translation.as_str());
        } else if let Some(draft) = draft {
            cue.translation = draft.to_owned();
        } else {
            uses_current = true;
        }
    }
    (stage_srt(project, &cues), uses_current)
}

fn stage_srt(project: &Project, cues: &[Cue]) -> Option<Arc<str>> {
    if cues.is_empty()
        || project.original_baseline.as_ref().is_some_and(|base| {
            base.len() != cues.len()
                || base.iter().zip(cues).any(|(original, cue)| {
                    !gui_edit::same_source(original, cue)
                        || (original.locked && original.translation != cue.translation)
                })
        })
        || cues
            .iter()
            .any(|cue| final_review::cue_export_text(cue).is_err())
    {
        return None;
    }
    Some(Arc::from(srt::export(cues, true)))
}

pub(super) fn save(source: &Path, station: usize, text: &str) -> Result<String, String> {
    let name = NAMES
        .get(station)
        .filter(|_| station >= 2)
        .ok_or("這一站沒有譯文副本")?;
    let stem = source
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or("原始檔名不合法")?;
    let source = source.with_file_name(format!("{stem}.{}-{name}.srt", station + 1));
    gui_final_review::write_adjacent_srt(&source, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let base = srt::parse(concat!(
            "1\n00:00:01,000 --> 00:00:02,000\nFirst\n\n",
            "2\n00:00:03,000 --> 00:00:04,000\nSecond\n",
        ))
        .unwrap();
        let mut project = Project {
            cues: base.clone(),
            original_baseline: Some(base),
            ..Default::default()
        };
        project.cues[0].translation = "審過的第一句".into();
        project.cues[1].translation = "鎖定的第二句".into();
        project.cues[1].locked = true;
        project.initial_drafts.insert(1, "AI 初稿".into());
        project
    }

    fn through(station: usize) -> [bool; 7] {
        std::array::from_fn(|index| index <= station)
    }

    #[test]
    fn each_station_keeps_its_text_until_it_becomes_incomplete() {
        let mut copies = Copies::default();
        let mut project = project();
        let locked = project.cues[1].clone();
        let mut old_draft = project.cues[0].clone();
        old_draft.translation = "較舊的 AI 初稿".into();
        project.v11.draft = vec![old_draft, locked.clone()];
        copies.observe(&project, through(3));
        let first = copies.get(2).unwrap();
        let review = copies.get(3).unwrap();
        assert!(first.contains("AI 初稿\n"));
        assert!(!first.contains("較舊"));
        assert!(first.contains("鎖定的第二句"));
        assert!(review.contains("審過的第一句"));
        assert!(!copies.initial_uses_current());
        assert_eq!(project.cues[1], locked);
        assert!(copies.get(1).is_none());
        assert!(copies.get(4).is_none());

        project.cues[0].translation = "技術檢查版".into();
        copies.observe(&project, through(4));
        let technical = copies.get(4).unwrap();
        assert!(technical.contains("技術檢查版"));
        project.cues[0].translation = "人工確認版".into();
        copies.observe(&project, through(5));
        assert!(Arc::ptr_eq(&copies.get(2).unwrap(), &first));
        assert!(Arc::ptr_eq(&copies.get(3).unwrap(), &review));
        assert!(Arc::ptr_eq(&copies.get(4).unwrap(), &technical));
        assert!(copies.get(5).unwrap().contains("人工確認版"));

        copies.observe(&project, through(2));
        assert!(Arc::ptr_eq(&copies.get(2).unwrap(), &first));
        assert!(copies.get(3).is_none());
        assert!(copies.get(4).is_none());
        assert!(copies.get(5).is_none());
        copies.observe(&project, through(3));
        assert!(copies.get(3).unwrap().contains("人工確認版"));
    }

    #[test]
    fn current_text_is_identified_when_the_initial_record_is_missing_or_mismatched() {
        let mut copies = Copies::default();
        let mut project = project();
        let mut older = project.cues[1].clone();
        older.start_ms += 1;
        older.translation = "舊時間軸的譯文".into();
        project.v11.draft = vec![older];
        copies.observe(&project, through(2));
        let first = copies.get(2).unwrap();
        assert!(copies.initial_uses_current());
        assert!(first.contains("鎖定的第二句"));
        assert!(!first.contains("舊時間軸"));

        project.original_baseline = None;
        project.initial_drafts.clear();
        project.cues[0].translation = "手動補好的第一句".into();
        copies.observe(&project, through(1));
        copies.observe(&project, through(2));
        assert!(copies.initial_uses_current());
        assert!(copies.get(2).unwrap().contains("手動補好的第一句"));
    }

    #[test]
    fn partial_and_misaligned_copies_are_unavailable() {
        let mut copies = Copies::default();
        let mut project = project();
        project.cues[1].translation = "<i> </i>".into();
        copies.observe(&project, through(6));
        assert!((2..=6).all(|station| copies.get(station).is_none()));

        copies.observe(&project, through(1));
        project.cues[1].translation = "已補翻".into();
        project.cues[1].end_ms -= 1;
        copies.observe(&project, through(6));
        assert!((2..=6).all(|station| copies.get(station).is_none()));
    }

    #[test]
    fn early_copies_keep_original_nonconsecutive_srt_numbers() {
        let mut copies = Copies::default();
        let mut project = project();
        project.cues[1].id = 7;
        project.original_baseline.as_mut().unwrap()[1].id = 7;
        copies.observe(&project, through(3));
        for station in [2, 3] {
            let copy = copies.get(station).unwrap();
            assert_eq!(srt::parse(&copy).unwrap()[1].id, 7);
        }
    }

    #[test]
    fn export_copy_retains_actual_srt_when_a_dialog_reopens() {
        let mut copies = Copies::default();
        let project = project();
        let mut written_cues = project.cues.clone();
        written_cues[0].translation = "正式存下的版本".into();
        let written = srt::export(&written_cues, true);
        assert!(crate::complete_export(&project, &written));
        assert!(!crate::complete_export(
            &project,
            &srt::export(&written_cues[..1], true),
        ));
        written_cues[1].end_ms += 1;
        assert!(!crate::complete_export(
            &project,
            &srt::export(&written_cues, true),
        ));
        copies.observe(&project, through(6));
        assert!(copies.get(6).is_none());
        copies.record_export(Some(written.clone()));
        copies.observe(&project, through(6));
        assert_eq!(copies.get(6).as_deref(), Some(written.as_str()));
        copies.observe(&project, through(5));
        assert!(copies.get(6).is_none());
        copies.observe(&project, through(6));
        assert_eq!(copies.get(6).as_deref(), Some(written.as_str()));
        copies.record_export(None);
        assert!(copies.get(6).is_none());
    }

    #[test]
    fn saving_uses_the_station_name_without_overwriting_source_or_previous_copy() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("來源.srt");
        std::fs::write(&source, "原文").unwrap();
        let first = save(&source, 2, "第一次下載").unwrap();
        let second = save(&source, 2, "第二次下載").unwrap();
        assert!(first.ends_with("來源.3-初譯.zh-TW.srt"));
        assert!(second.ends_with("來源.3-初譯.2.zh-TW.srt"));
        assert_eq!(std::fs::read_to_string(first).unwrap(), "第一次下載");
        assert_eq!(std::fs::read_to_string(second).unwrap(), "第二次下載");
        assert_eq!(std::fs::read_to_string(&source).unwrap(), "原文");
        assert!(save(&source, 1, "空站").is_err());
        assert!(save(&directory.path().join("缺少資料夾/來源.srt"), 2, "譯文").is_err());
    }
}
