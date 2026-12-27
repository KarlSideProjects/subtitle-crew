use crate::{
    engine, film, final_review, glossary,
    model::{Cue, Project},
    qa::Term,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    renames: Vec<Rename>,
    pub manual_cues: BTreeSet<usize>,
    applied_versions: BTreeMap<usize, u64>,
    #[serde(default)]
    tracked_edits: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Rename {
    source: String,
    old: String,
    new: String,
}

impl Series {
    pub fn new_project() -> Self {
        Self {
            tracked_edits: true,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.tracked_edits
            && self.renames.is_empty()
            && self.manual_cues.is_empty()
            && self.applied_versions.is_empty()
    }

    pub(crate) fn preserve_in_harmonize(&self, cue: &Cue) -> bool {
        self.manual_cues.contains(&cue.id)
            || self.applied_versions.get(&cue.id) == Some(&cue.version)
    }

    pub fn record_names(&mut self, before: &[Term], after: &[Term]) {
        self.renames
            .retain(|rename| after.iter().any(|term| term.source == rename.source));
        for term in after {
            let Some(old) = before.iter().find(|old| old.source == term.source) else {
                continue;
            };
            if term.preferred == old.preferred {
                continue;
            }
            for rename in self
                .renames
                .iter_mut()
                .filter(|rename| rename.source == term.source)
            {
                rename.new.clone_from(&term.preferred);
            }
            self.renames.push(Rename {
                source: term.source.clone(),
                old: old.preferred.clone(),
                new: term.preferred.clone(),
            });
        }
        self.renames.retain(|rename| rename.old != rename.new);
        let mut seen = BTreeSet::new();
        self.renames
            .retain(|rename| seen.insert((rename.source.clone(), rename.old.clone())));
    }
}

#[derive(Clone, Debug)]
pub struct Change {
    pub cue: Cue,
    pub proposed: String,
    pub protected: Option<&'static str>,
    names: Vec<(String, String)>,
}

pub struct Episode {
    pub file: PathBuf,
    pub label: String,
    pub changes: Vec<Change>,
    snapshot: Vec<u8>,
    selected: PathBuf,
}

pub fn scan(
    series: &Series,
    projects: &[PathBuf],
    current_path: Option<&Path>,
    current_cues: &[Cue],
    terms: &[Term],
) -> (Vec<Episode>, Vec<String>) {
    let mut episodes = Vec::new();
    let mut errors = Vec::new();
    for path in projects {
        match read_episode(path, series, current_path, current_cues, terms) {
            Ok(episode) => episodes.push(episode),
            Err(error) => errors.push(format!("{}：{error}", file_label(path))),
        }
    }
    (episodes, errors)
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn selected_file(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.to_string_lossy().starts_with(r"\\") {
        return Err("請選取電腦上的本機專案".into());
    }
    checked_file(path)?;
    path.canonicalize().map_err(|error| error.to_string())
}

fn checked_file(path: &Path) -> Result<(), String> {
    for parent in path.ancestors().filter(|part| part.has_root()) {
        let metadata = std::fs::symlink_metadata(parent).map_err(|error| error.to_string())?;
        if metadata.is_symlink() || (parent == path && !metadata.is_file()) {
            return Err("請選取一般專案檔案，勿使用連結".into());
        }
    }
    Ok(())
}

fn read_episode(
    path: &Path,
    series: &Series,
    current_path: Option<&Path>,
    current_cues: &[Cue],
    terms: &[Term],
) -> Result<Episode, String> {
    let file = selected_file(path)?;
    if Some(file.as_path()) == current_path {
        return Err("這是目前開啟的專案".into());
    }
    let (project, snapshot) = engine::load_snapshot(&file)?;
    if !current_cues.is_empty()
        && project.cues.len() == current_cues.len()
        && project
            .cues
            .iter()
            .zip(current_cues)
            .all(|(other, current)| {
                other.id == current.id
                    && other.start_ms == current.start_ms
                    && other.end_ms == current.end_ms
                    && other.original == current.original
            })
    {
        return Err("字幕原文與時間軸和目前這集相同".into());
    }
    let filename = file_label(&file);
    let parsed = film::parse(project.original_path.as_deref().unwrap_or(&filename));
    let episode = project
        .film
        .as_ref()
        .and_then(|film| film.episode)
        .or(parsed.episode);
    let season = project
        .film
        .as_ref()
        .and_then(|film| film.season)
        .or(parsed.season);
    let label = match (season, episode) {
        (Some(season), Some(episode)) => format!("第 {season} 季第 {episode} 集 · {filename}"),
        (_, Some(episode)) => format!("第 {episode} 集 · {filename}"),
        _ => format!("{filename} · 集數未標示"),
    };
    Ok(Episode {
        file,
        label,
        changes: propose(&project, series, terms),
        snapshot,
        selected: path.to_owned(),
    })
}

fn propose(project: &Project, series: &Series, terms: &[Term]) -> Vec<Change> {
    let confirmed = &project.settings.advanced.terms;
    let mut all_names = confirmed.clone();
    all_names.extend_from_slice(terms);
    let aliases: Vec<_> = series
        .renames
        .iter()
        .filter(|rename| {
            terms
                .iter()
                .any(|term| term.source == rename.source && term.preferred == rename.new)
                && glossary::validate(&[glossary::term(rename.source.clone(), rename.old.clone())])
                    .is_ok()
                && glossary::validate(&[glossary::term(rename.source.clone(), rename.new.clone())])
                    .is_ok()
        })
        .collect();
    let history_protected: BTreeSet<_> = project
        .history
        .iter()
        .filter(|edit| !edit.previous.trim().is_empty())
        .map(|edit| edit.cue_id)
        .collect();
    let machine_drafts: BTreeSet<_> = project
        .batches
        .iter()
        .flat_map(|batch| batch.succeeded.iter().copied())
        .collect();
    project
        .cues
        .iter()
        .filter_map(|cue| {
            let present: BTreeSet<_> = glossary::spans(&cue.original, &all_names)
                .into_iter()
                .map(|(_, _, term)| term.source.as_str())
                .collect();
            let mut replacements = Vec::new();
            let mut names = BTreeMap::new();
            for rename in aliases
                .iter()
                .copied()
                .filter(|rename| present.contains(rename.source.as_str()))
            {
                if confirmed.iter().any(|term| {
                    (term.source == rename.source
                        && term.preferred != rename.old
                        && term.preferred != rename.new
                        && !aliases.iter().any(|alias| {
                            alias.source == rename.source && alias.old == term.preferred
                        }))
                        || (term.source != rename.source
                            && (term.preferred == rename.old || term.preferred == rename.new))
                }) {
                    continue;
                }
                if all_names
                    .iter()
                    .any(|term| term.source != rename.source && term.preferred == rename.old)
                    || aliases
                        .iter()
                        .any(|alias| alias.source != rename.source && alias.old == rename.old)
                {
                    continue;
                }
                // Full known names take precedence over short forms in translated text too.
                let mut blockers: Vec<_> = all_names
                    .iter()
                    .map(|term| glossary::term(term.preferred.clone(), term.preferred.clone()))
                    .collect();
                blockers.insert(0, glossary::term(rename.old.clone(), rename.new.clone()));
                let spans = glossary::spans(&cue.translation, &blockers);
                let matches: Vec<_> = spans
                    .iter()
                    .filter(|(_, _, term)| term.source == rename.old)
                    .collect();
                if matches.len() != 1
                    || (rename.old.chars().count() == 1 && cue.translation.trim() != rename.old)
                {
                    continue;
                }
                let (start, end, _) = *matches[0];
                replacements.push((start, end, rename.new.as_str()));
                names.insert(rename.source.clone(), rename.new.clone());
            }
            replacements.sort_unstable_by_key(|&(start, end, _)| (start, end));
            if replacements.is_empty() || replacements.windows(2).any(|pair| pair[0].1 > pair[1].0)
            {
                return None;
            }
            let mut proposed = cue.translation.clone();
            for (start, end, replacement) in replacements.into_iter().rev() {
                proposed.replace_range(start..end, replacement);
            }
            let protected = if cue.locked {
                Some("已鎖定")
            } else if project.series.manual_cues.contains(&cue.id) {
                Some("曾手動修改")
            } else if project
                .final_review_progress
                .as_ref()
                .is_some_and(|review| review.passes.contains_key(&cue.id))
            {
                Some("已人工通過")
            } else if !project.series.tracked_edits
                && project.series.applied_versions.get(&cue.id) != Some(&cue.version)
                && (cue.version != 1
                    || !machine_drafts.contains(&cue.id)
                    || history_protected.contains(&cue.id))
            {
                Some("舊專案的譯文來源需要人工核對")
            } else if engine::next_version(cue.version).is_none() {
                Some("版本已達上限")
            } else if final_review::validate_translation(cue, &proposed).is_err() {
                Some("格式需人工核對")
            } else {
                None
            };
            Some(Change {
                cue: cue.clone(),
                proposed,
                protected,
                names: names.into_iter().collect(),
            })
        })
        .collect()
}

impl Episode {
    /// Commit a confirmed group together within one project.
    pub fn apply(&mut self, ids: &[usize]) -> Result<(usize, PathBuf), String> {
        if selected_file(&self.selected)? != self.file {
            return Err("專案路徑已變更，請重新選取".into());
        }
        let (mut project, bytes) = engine::load_snapshot(&self.file)?;
        if bytes != self.snapshot {
            return Err("專案已變更，請重新掃描後確認".into());
        }
        let selected: Vec<_> = self
            .changes
            .iter()
            .filter(|change| ids.contains(&change.cue.id))
            .collect();
        if selected.len() != ids.len()
            || selected.is_empty()
            || selected.iter().any(|item| item.protected.is_some())
        {
            return Err("選取內容已變更或包含受保護句子".into());
        }
        let mut names = BTreeMap::new();
        for item in selected {
            if !engine::apply_translation(
                &mut project,
                item.cue.id,
                item.cue.version,
                item.proposed.clone(),
            ) {
                return Err("句子已變更，請重新掃描後確認".into());
            }
            project
                .series
                .applied_versions
                .insert(item.cue.id, item.cue.version + 1);
            names.extend(item.names.iter().cloned());
        }
        let terms = &mut project.settings.advanced.terms;
        for (source, preferred) in names {
            if self.changes.iter().any(|item| {
                !ids.contains(&item.cue.id) && item.names.iter().any(|(name, _)| name == &source)
            }) {
                continue;
            }
            if let Some(term) = terms.iter_mut().find(|term| term.source == source) {
                term.preferred = preferred;
            } else {
                terms.push(glossary::term(source, preferred));
            }
        }
        glossary::validate(terms)?;
        project.review_session.units.clear();
        project.smart_checkpoint = None;
        project.memory = Default::default();
        project.v11.memory = Default::default();
        let next = serde_json::to_vec_pretty(&project).map_err(|e| e.to_string())?;
        let backup = engine::save_checked(&self.file, &project, Some(&self.snapshot), true)?
            .ok_or("無法取得備份位置")?;
        self.snapshot = next;
        self.changes.retain(|item| !ids.contains(&item.cue.id));
        Ok((ids.len(), backup))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cue(id: usize, original: &str, translation: &str) -> Cue {
        Cue {
            id,
            start_ms: id as u64 * 5_000,
            end_ms: id as u64 * 5_000 + 2_000,
            original: original.into(),
            translation: translation.into(),
            version: 1,
            ..Cue::default()
        }
    }

    fn names() -> (Series, Vec<Term>, Vec<Term>) {
        let mut series = Series::default();
        let before = vec![
            glossary::term("Taro".into(), "塔羅".into()),
            glossary::term("Taro Pine".into(), "塔羅派恩".into()),
        ];
        let after = vec![
            glossary::term("Taro".into(), "太郎".into()),
            before[1].clone(),
        ];
        series.record_names(&before, &after);
        (series, before, after)
    }

    #[test]
    fn only_exact_names_make_proposals_and_edits_stay_protected() {
        let (series, before, after) = names();
        let mut project = Project {
            series: Series::new_project(),
            cues: vec![
                cue(1, "<i>Taro</i>?", "<i>塔羅</i>？"),
                cue(2, "Taro Pine", "塔羅派恩"),
                cue(3, "Tarot", "塔羅牌"),
                cue(4, "<i name=\"Taro\">You</i>", "<i name=\"Taro\">塔羅</i>"),
                cue(5, "Taro met Taro Pine", "塔羅派恩看見塔羅。"),
                cue(6, "Taro", "塔羅到了。"),
                cue(7, "Taro", "塔羅又回來了。"),
                cue(8, "Taro", "塔羅和塔羅"),
            ],
            ..Project::default()
        };
        project.settings.advanced.terms = before;
        project.cues[5].locked = true;
        project.series.manual_cues.insert(7);
        let rows = propose(&project, &series, &after);
        assert_eq!(
            rows.iter().map(|row| row.cue.id).collect::<Vec<_>>(),
            [1, 5, 6, 7]
        );
        assert_eq!(rows[0].proposed, "<i>太郎</i>？");
        assert_eq!(rows[1].proposed, "塔羅派恩看見太郎。");
        assert_eq!(rows[2].protected, Some("已鎖定"));
        assert_eq!(rows[3].protected, Some("曾手動修改"));
        project.series = Series::default();
        assert!(propose(&project, &series, &after)
            .iter()
            .all(|row| row.protected.is_some()));
    }

    #[test]
    fn episode_commit_rechecks_the_disk_and_keeps_complete_backups() {
        let dir = std::env::temp_dir().join(format!(
            "subtitle-series-test-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("Trees.S03E07.json");
        let (series, before, after) = names();
        let mut original = Project {
            series: Series::new_project(),
            cues: vec![
                cue(1, "Taro", "塔羅！"),
                cue(2, "Taro?", "塔羅？"),
                cue(3, "Someone", "某人"),
            ],
            ..Project::default()
        };
        original.settings.advanced.terms = before;
        engine::save(&path, &original).unwrap();
        let before_bytes = fs::read(&path).unwrap();
        let scan_project = || {
            let (mut results, failures) =
                scan(&series, std::slice::from_ref(&path), None, &[], &after);
            assert!(failures.is_empty());
            results.pop().unwrap()
        };
        let mut episode = scan_project();
        assert!(episode.label.contains("第 3 季第 7 集"));
        assert!(episode.apply(&[1, 404]).is_err());
        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("Trees.S03E07.json.subtrans-lock"))
            .unwrap();
        lock.try_lock().unwrap();
        assert!(episode.apply(&[1]).is_err());
        assert_eq!(fs::read(&path).unwrap(), before_bytes);
        drop(lock);

        let (_, first_backup) = episode.apply(&[1]).unwrap();
        assert_eq!(fs::read(&first_backup).unwrap(), before_bytes);
        assert_eq!(episode.changes.len(), 1);
        let saved = engine::load(&path).unwrap();
        assert_eq!(
            saved.cues[0],
            Cue {
                version: 2,
                translation: "太郎！".into(),
                ..original.cues[0].clone()
            }
        );
        assert_eq!(saved.cues[1..], original.cues[1..]);
        assert_eq!(saved.settings.advanced.terms[0].preferred, "塔羅");
        assert!(saved.series.preserve_in_harmonize(&saved.cues[0]));

        assert!(engine::save_checked(&path, &original, Some(&before_bytes), false).is_err());
        let mut competing = saved.clone();
        assert!(engine::apply_translation(
            &mut competing,
            3,
            1,
            "人工修改".into()
        ));
        engine::save(&path, &competing).unwrap();
        let second_bytes = fs::read(&path).unwrap();
        assert!(episode.apply(&[2]).is_err());
        assert_eq!(fs::read(&path).unwrap(), second_bytes);

        let (_, second_backup) = scan_project().apply(&[2]).unwrap();
        assert_ne!(first_backup, second_backup);
        assert_eq!(fs::read(second_backup).unwrap(), second_bytes);
        let saved = engine::load(&path).unwrap();
        assert_eq!(saved.cues[1].translation, "太郎？");
        assert_eq!(saved.cues[2], competing.cues[2]);
        assert_eq!(saved.settings.advanced.terms[0].preferred, "太郎");

        #[cfg(unix)]
        {
            let link = dir.join("linked.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(selected_file(&link).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_rename_history_rechecks_every_prior_name() {
        let (mut series, _, first) = names();
        let after = vec![
            glossary::term("Taro".into(), "達郎".into()),
            first[1].clone(),
        ];
        series.record_names(&first, &after);
        let state: Series = serde_json::from_slice(&serde_json::to_vec(&series).unwrap()).unwrap();
        let mut project = Project {
            series: Series::new_project(),
            cues: vec![cue(1, "Taro", "塔羅"), cue(2, "Taro", "太郎")],
            ..Project::default()
        };
        project.settings.advanced.terms = first;
        let items = propose(&project, &state, &after);
        assert_eq!(items.len(), 2);
        assert!(items
            .iter()
            .all(|item| item.proposed == "達郎" && item.protected.is_none()));
    }
}
