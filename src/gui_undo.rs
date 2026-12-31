use super::*;
use std::collections::{BTreeMap, VecDeque};
use subtitle_crew::{
    final_review,
    glossary::Book,
    model::{Cue, Edit, Settings},
};

const LIMIT: usize = 20;

#[derive(Clone)]
struct CueState {
    cue: Cue,
    manual: bool,
    passed: Option<String>,
}

struct CueChange {
    index: usize,
    before: CueState,
    after: CueState,
}

type Config = (Settings, Book);

struct Change {
    label: &'static str,
    cues: Vec<CueChange>,
    decisions: Vec<(usize, Vec<u8>)>,
    config: Option<(Config, Config)>,
}

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    versions: BTreeMap<usize, u64>,
    pub(super) visible: bool,
}

fn config(project: &Project) -> Config {
    (project.settings.clone(), project.glossary.clone())
}

fn same_config((a, b): &Config, (c, d): &Config) -> bool {
    a.endpoint == c.endpoint && serde_json::to_vec(&(a, b)).ok() == serde_json::to_vec(&(c, d)).ok()
}

fn same_cue(left: &Cue, right: &Cue) -> bool {
    left.id == right.id
        && left.start_ms == right.start_ms
        && left.end_ms == right.end_ms
        && left.original == right.original
        && left.translation == right.translation
        && left.locked == right.locked
}

fn pass_key(project: &Project, id: usize) -> Option<&str> {
    project
        .final_review_progress
        .as_ref()?
        .passes
        .get(&id)
        .map(String::as_str)
}

fn passed_text(project: &Project, rendered: &[Cue], index: usize) -> Option<String> {
    let cue = rendered.get(index)?;
    project
        .translation_passed(cue)
        .then(|| cue.translation.clone())
}

fn rendered_if_passes(project: &Project) -> Vec<Cue> {
    if project
        .final_review_progress
        .as_ref()
        .is_some_and(|progress| !progress.passes.is_empty())
    {
        final_review::render(project).unwrap_or_default()
    } else {
        Vec::new()
    }
}

impl History {
    pub(super) fn record(&mut self, before: &Project, after: &Project, label: &'static str) {
        if before.cues.len() != after.cues.len() {
            *self = Self::default();
            return;
        }
        let changed: Vec<_> = before
            .cues
            .iter()
            .zip(&after.cues)
            .enumerate()
            .filter(|(_, (a, b))| {
                *a != *b
                    || pass_key(before, a.id) != pass_key(after, b.id)
                    || before.series.manual_cues.contains(&a.id)
                        != after.series.manual_cues.contains(&b.id)
            })
            .collect();
        let mut cues = Vec::new();
        if !changed.is_empty() {
            let rendered_before = rendered_if_passes(before);
            let rendered_after = rendered_if_passes(after);
            for (index, (a, b)) in changed {
                if a.id != b.id
                    || a.original != b.original
                    || a.start_ms != b.start_ms
                    || a.end_ms != b.end_ms
                {
                    *self = Self::default();
                    return;
                }
                if self
                    .versions
                    .get(&a.id)
                    .is_some_and(|version| *version != a.version)
                {
                    let touches =
                        |step: &Change| step.cues.iter().any(|change| change.before.cue.id == a.id);
                    self.undo.retain(|step| !touches(step));
                    self.redo.retain(|step| !touches(step));
                }
                self.versions.insert(b.id, b.version);
                cues.push(CueChange {
                    index,
                    before: CueState {
                        cue: a.clone(),
                        passed: passed_text(before, &rendered_before, index),
                        manual: before.series.manual_cues.contains(&a.id),
                    },
                    after: CueState {
                        cue: b.clone(),
                        passed: passed_text(after, &rendered_after, index),
                        manual: after.series.manual_cues.contains(&b.id),
                    },
                });
            }
        }
        let decisions: Vec<_> = after
            .review_session
            .history
            .iter()
            .enumerate()
            .skip(before.review_session.history.len())
            .filter_map(|(index, record)| {
                serde_json::to_vec(record).ok().map(|bytes| (index, bytes))
            })
            .collect();
        let (old, new) = (config(before), config(after));
        let config = (!same_config(&old, &new)).then_some((old, new));
        if cues.is_empty() && decisions.is_empty() && config.is_none() {
            return;
        }
        self.redo.clear();
        self.undo.push_back(Change {
            label,
            cues,
            decisions,
            config,
        });
        if self.undo.len() > LIMIT {
            self.undo.pop_front();
        }
    }

    fn has_changes(&self) -> bool {
        !self.undo.is_empty() || !self.redo.is_empty()
    }

    fn apply(&mut self, project: &mut Project, redo: bool) -> Result<&'static str, &'static str> {
        let step = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        }
        .ok_or("目前沒有可套用的紀錄")?;
        let current = |change: &CueChange| {
            if redo {
                change.before.clone()
            } else {
                change.after.clone()
            }
        };
        let target = |change: &CueChange| {
            if redo {
                change.after.clone()
            } else {
                change.before.clone()
            }
        };
        let conflict = "這筆紀錄已有較新的修改，已略過";
        let result = (|| {
            let visible = rendered_if_passes(project);
            for change in &step.cues {
                let expected = current(change);
                let cue = project.cues.get(change.index).ok_or(conflict)?;
                if !same_cue(cue, &expected.cue)
                    || self.versions.get(&cue.id) != Some(&cue.version)
                    || project.series.manual_cues.contains(&cue.id) != expected.manual
                    || passed_text(project, &visible, change.index) != expected.passed
                {
                    return Err(conflict);
                }
            }
            if step.config.as_ref().is_some_and(|(before, after)| {
                !same_config(&config(project), if redo { before } else { after })
            }) || step.decisions.iter().any(|(index, bytes)| {
                project
                    .review_session
                    .history
                    .get(*index)
                    .and_then(|record| serde_json::to_vec(record).ok())
                    .as_ref()
                    != Some(bytes)
                    || project.review_session.superseded.contains(index) != redo
            }) {
                return Err(conflict);
            }
            let mut staged = project.clone();
            if let Some((before, after)) = &step.config {
                let (settings, glossary) = if redo { after } else { before };
                staged
                    .series
                    .record_names(&staged.settings.advanced.terms, &settings.advanced.terms);
                staged.settings = settings.clone();
                staged.glossary = glossary.clone();
            }
            for (index, _) in &step.decisions {
                if redo {
                    staged
                        .review_session
                        .superseded
                        .retain(|other| other != index);
                } else {
                    staged.review_session.superseded.push(*index);
                }
            }
            let mut changed_text = false;
            for change in &step.cues {
                let desired = target(change);
                let cue = &mut staged.cues[change.index];
                // Even replacing an identical human edit must advance the generation.
                if change.before.cue != change.after.cue {
                    let explicit_locked_edit = desired.cue.locked
                        && desired.manual
                        && cue.translation != desired.cue.translation;
                    let increment = 1 + u64::from(explicit_locked_edit);
                    let version = cue
                        .version
                        .checked_add(increment)
                        .filter(|n| *n < u64::MAX)
                        .ok_or("字幕版本已達上限，無法套用這筆紀錄")?;
                    if cue.translation != desired.cue.translation
                        || cue.locked == desired.cue.locked
                    {
                        staged.history.push(Edit {
                            cue_id: cue.id,
                            previous: cue.translation.clone(),
                            replacement: desired.cue.translation.clone(),
                            version: cue.version,
                        });
                    }
                    changed_text = true;
                    cue.version = version;
                    cue.translation = desired.cue.translation;
                    cue.locked = desired.cue.locked;
                }
                if desired.manual {
                    staged.series.manual_cues.insert(cue.id);
                } else {
                    staged.series.manual_cues.remove(&cue.id);
                }
                if let Some(progress) = &mut staged.final_review_progress {
                    progress.passes.remove(&cue.id);
                }
            }
            if changed_text || step.config.is_some() {
                staged.clear_final_decisions();
                staged.video_review_digest = None;
            }
            if step
                .cues
                .iter()
                .any(|change| target(change).passed.is_some())
            {
                let rendered = final_review::render(&staged).map_err(|_| conflict)?;
                let ids: Vec<_> = step
                    .cues
                    .iter()
                    .filter_map(|change| {
                        let desired = target(change).passed?;
                        let cue = rendered.get(change.index)?;
                        (cue.translation == desired).then_some(cue.id)
                    })
                    .collect();
                if ids.len()
                    != step
                        .cues
                        .iter()
                        .filter(|change| target(change).passed.is_some())
                        .count()
                {
                    return Err(conflict);
                }
                let digest = if let Some(progress) = staged
                    .final_review_progress
                    .as_ref()
                    .filter(|progress| !progress.digest.is_empty())
                {
                    progress.digest.clone()
                } else {
                    let baseline = staged.original_baseline.as_ref().ok_or(conflict)?;
                    final_review::assess(baseline, &staged, staged.video_fps)
                        .map_err(|_| conflict)?
                        .digest
                };
                staged
                    .pass_translations(&rendered, &digest, &ids)
                    .map_err(|_| conflict)?;
            }
            *project = staged;
            for change in &step.cues {
                let cue = &project.cues[change.index];
                self.versions.insert(cue.id, cue.version);
            }
            Ok(step.label)
        })();
        match result {
            Ok(_) if redo => self.undo.push_back(step),
            Ok(_) => self.redo.push(step),
            Err(error) if error != conflict && redo => self.redo.push(step),
            Err(error) if error != conflict => self.undo.push_back(step),
            Err(_) => {}
        }
        result
    }
}

fn history_button(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<Studio>,
    run: fn(&mut Studio, &mut Context<Studio>),
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .rounded_md()
        .bg(rgb(0xf4e6d5))
        .px_2()
        .py_1()
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
}

impl Studio {
    pub(super) fn record_change(&mut self, before: &Project, label: &'static str) {
        self.history.record(before, &self.project, label);
    }

    pub(super) fn history_controls(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_sm()
            .when(!self.history.undo.is_empty(), |bar| {
                bar.child(history_button("undo", "復原", cx, |this, cx| {
                    this.apply_history(false, cx)
                }))
            })
            .when(!self.history.redo.is_empty(), |bar| {
                bar.child(history_button("redo", "重做", cx, |this, cx| {
                    this.apply_history(true, cx)
                }))
            })
            .when(self.history.has_changes() && !self.history.visible, |bar| {
                bar.child(history_button(
                    "history_open",
                    "修改紀錄",
                    cx,
                    |this, cx| {
                        this.history.visible = true;
                        cx.notify();
                    },
                ))
            })
    }

    pub(super) fn history_panel(&self, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfff8ef))
            .text_color(rgb(0x49372d))
            .font_family(UI_FONT)
            .p_6()
            .flex()
            .flex_col()
            .gap_3()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this.history_shortcut(event, window, cx) && event.keystroke.key == "escape" {
                    this.history.visible = false;
                    cx.notify();
                }
            }))
            .child(div().text_xl().child("修改紀錄"))
            .child(
                div()
                    .text_sm()
                    .child("本次開啟期間保留最近 20 步，批次修改算一步。"),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(self.history_controls(cx))
                    .child(history_button("history_back", "返回", cx, |this, cx| {
                        this.history.visible = false;
                        cx.notify();
                    })),
            )
            .child(div().text_sm().child(self.status.clone()))
            .child(
                div()
                    .id("history_scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(
                        self.history
                            .undo
                            .iter()
                            .rev()
                            .map(|change| history_item(change, false)),
                    )
                    .children(
                        self.history
                            .redo
                            .iter()
                            .rev()
                            .map(|change| history_item(change, true)),
                    ),
            )
    }

    fn apply_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.no_file
            || self.starting
            || self.cancel.is_some()
            || self.flow.dialog.is_some()
            || self.inline_editor.is_some()
            || self.series_panel.busy
        {
            self.status = "請先完成目前的操作，再使用復原或重做".into();
            cx.notify();
            return;
        }
        match self.history.apply(&mut self.project, redo) {
            Ok(label) => {
                self.update_repair_ids();
                self.revision += 1;
                self.mode = self.project.settings.advanced.mode;
                self.preview_cache.invalidate();
                self.flow.translation_counts = None;
                self.restore_review();
                self.refresh_history_final(cx);
                self.restore_passed_review();
                self.status = format!("已{}「{label}」", if redo { "重做" } else { "復原" });
            }
            Err(error) => self.status = error.into(),
        }
        cx.notify();
    }

    pub(super) fn history_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        if event.is_held
            || !self.focus.is_focused(window)
            || self.inline_editor.is_some()
            || !(key.modifiers.control || key.modifiers.platform)
            || key.modifiers.alt
            || !matches!(key.key.as_str(), "z" | "y")
        {
            return false;
        }
        self.apply_history(key.key == "y" || key.modifiers.shift, cx);
        cx.stop_propagation();
        true
    }
}

fn history_item(change: &Change, redo: bool) -> Div {
    div()
        .rounded_md()
        .bg(rgb(0xfffdf9))
        .p_3()
        .mb_2()
        .flex()
        .flex_col()
        .gap_1()
        .child(format!(
            "{} · {} 句 · {}",
            change.label,
            change.cues.len(),
            if redo { "已復原" } else { "已套用" }
        ))
        .children(change.cues.iter().take(5).map(|item| {
            let before = &item.before;
            let after = &item.after;
            let label = |state: &CueState| {
                let text = state
                    .cue
                    .translation
                    .chars()
                    .take(100)
                    .collect::<String>()
                    .replace('\n', " ／ ");
                format!(
                    "{}{}　{}",
                    if state.cue.locked { "鎖定 " } else { "" },
                    if state.passed.is_some() {
                        "已確認"
                    } else {
                        "未確認"
                    },
                    text
                )
            };
            div().text_sm().child(format!(
                "#{}　{} → {}",
                before.cue.id,
                label(before),
                label(after)
            ))
        }))
        .when(change.cues.len() > 5, |item| {
            item.child(format!("另有 {} 句", change.cues.len() - 5))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut project = Project {
            cues: srt::parse(
                "1\n00:00:01,000 --> 00:00:03,000\nOne\n\n2\n00:00:03,100 --> 00:00:05,200\nTwo\n",
            )
            .unwrap(),
            ..Default::default()
        };
        project.original_baseline = Some(project.cues.clone());
        assert!(engine::apply_translation(
            &mut project,
            1,
            0,
            "第一句".into()
        ));
        assert!(engine::apply_translation(
            &mut project,
            2,
            0,
            "第二句".into()
        ));
        project
    }

    fn edit(project: &mut Project, id: usize, text: &str) {
        let version = project.cues[id - 1].version;
        assert!(engine::apply_translation(project, id, version, text.into()));
        project.series.manual_cues.insert(id);
    }

    #[test]
    fn history_retains_twenty_steps_and_versions_only_go_forward() {
        let mut p = project();
        let mut h = History::default();
        for index in 1..=22 {
            let before = p.clone();
            edit(&mut p, 1, &format!("修改 {index}"));
            h.record(&before, &p, "修改");
        }
        let old = p.cues[0].version;
        for _ in 0..20 {
            h.apply(&mut p, false).unwrap();
        }
        assert_eq!(p.cues[0].translation, "修改 2");
        assert!(h.apply(&mut p, false).is_err());
        assert!(!engine::apply_translation(&mut p, 1, old, "晚到".into()));
        assert_eq!(p.cues[0].version, old + 20);
        for _ in 0..20 {
            h.apply(&mut p, true).unwrap();
        }
        assert_eq!(p.cues[0].translation, "修改 22");
        assert_eq!(p.cues[0].version, old + 40);
        assert_eq!(p.cues[1].version, 1);
    }

    #[test]
    fn history_restores_batch_and_locks_with_passes() {
        let mut p = project();
        let mut h = History::default();
        let before = p.clone();
        edit(&mut p, 1, "新譯一");
        edit(&mut p, 2, "新譯二");
        assert!(engine::toggle_lock(&mut p, 1));
        let rendered = final_review::render(&p).unwrap();
        let report = final_review::assess(p.original_baseline.as_ref().unwrap(), &p, None).unwrap();
        assert_eq!(
            p.pass_translations(&rendered, &report.digest, &[1, 2])
                .unwrap(),
            [1, 2]
        );
        h.record(&before, &p, "整批");

        h.apply(&mut p, false).unwrap();
        assert!(!p.cues[0].locked);
        assert_eq!(p.cues[0].translation, "第一句");
        assert_eq!(p.cues[1].translation, "第二句");
        assert!(p.series.manual_cues.is_empty());
        assert!(p.cues.iter().all(|cue| !p.translation_passed(cue)));
        h.apply(&mut p, true).unwrap();
        assert!(p.cues[0].locked);
        assert_eq!(p.cues[0].translation, "新譯一");
        assert_eq!(p.cues[1].translation, "新譯二");
        assert!(p.series.manual_cues.contains(&1));
        let reloaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(final_review::render(&reloaded)
            .unwrap()
            .iter()
            .all(|cue| reloaded.translation_passed(cue)));
    }

    #[test]
    fn history_rejects_late_same_text_or_partial_batch_without_touching_project() {
        let mut p = project();
        let mut h = History::default();
        let before = p.clone();
        edit(&mut p, 1, "一");
        edit(&mut p, 2, "二");
        h.record(&before, &p, "批次取代");
        edit(&mut p, 2, "二");
        let snapshot = serde_json::to_vec(&p).unwrap();
        assert!(h.apply(&mut p, false).is_err());
        assert_eq!(serde_json::to_vec(&p).unwrap(), snapshot);
        let before = p.clone();
        edit(&mut p, 1, "新修改");
        h.record(&before, &p, "修改");
        edit(&mut p, 2, "其他更新");
        h.apply(&mut p, false).unwrap();
        assert_eq!(p.cues[1].translation, "其他更新");
    }

    #[test]
    fn replaying_only_passes_preserves_report_bound_exceptions() {
        let mut p = project();
        let mut h = History::default();
        let digest = final_review::fingerprint(b"previous report");
        let rendered = final_review::render(&p).unwrap();
        p.pass_translations(&rendered, &digest, &[1]).unwrap();
        p.final_review_progress
            .as_mut()
            .unwrap()
            .decisions
            .push(final_review::Decision {
                id: 1,
                code: "gap_under_2_frames".into(),
                reason: "合成測試".into(),
            });
        let before = p.clone();
        p.pass_translations(&rendered, &digest, &[2]).unwrap();
        h.record(&before, &p, "批次通過");
        h.apply(&mut p, false).unwrap();
        assert!(p.translation_passed(&rendered[0]));
        assert!(!p.translation_passed(&rendered[1]));
        h.apply(&mut p, true).unwrap();
        assert!(p.translation_passed(&rendered[1]));
        let progress = p.final_review_progress.unwrap();
        assert_eq!(progress.digest, digest);
        assert_eq!(progress.decisions.len(), 1);
    }

    #[test]
    fn editing_after_undo_drops_redo() {
        let mut p = project();
        let mut h = History::default();
        let before = p.clone();
        edit(&mut p, 1, "原路");
        h.record(&before, &p, "修改");
        h.apply(&mut p, false).unwrap();
        let before = p.clone();
        edit(&mut p, 2, "另一條路");
        h.record(&before, &p, "修改");
        assert!(h.apply(&mut p, true).is_err());
    }
}
