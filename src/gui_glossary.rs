use super::*;
use subtitle_crew::{glossary as g, model::Settings};

pub(super) fn fresh(mut settings: Settings, scanned: bool) -> Settings {
    settings.advanced.source_language = None;
    if settings.advanced.review_v9 || scanned {
        settings.advanced.terms.clear();
    }
    settings
}
pub(super) fn activate(p: &mut Project) {
    let a = &mut p.settings.advanced;
    a.review_v9 = true;
    a.review_v8 = true;
    a.review_v7 = true;
    a.review_v6 = true;
    a.review_v5 = true;
    p.review_session.units.clear();
}

pub(super) fn apply_rows(p: &mut Project, text: &str) -> Result<(), String> {
    let mut answers = std::collections::BTreeMap::new();
    for line in text
        .lines()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("# "))
    {
        let (src, value) = line
            .split_once(" = ")
            .ok_or("請保留英文和等號，只修改右邊的中文")?;
        if !p.glossary.pending.iter().any(|t| t.source == src)
            || answers.insert(src, value.trim()).is_some()
        {
            return Err("左邊的名字重複或已變更".into());
        }
    }
    let mut next = p.clone();
    for t in &p.glossary.pending {
        g::decide(
            &mut next.glossary,
            &mut next.settings.advanced.terms,
            &t.source,
            answers
                .get(t.source.as_str())
                .copied()
                .filter(|s| !s.is_empty()),
        )?;
    }
    next.review_session.units.clear();
    *p = next;
    Ok(())
}

pub(super) fn confirmation_text(p: &Project) -> String {
    let mut text = String::from("# 只修改等號右邊的譯名。刪掉整行就略過。取消會保留進度。\n");
    for t in &p.glossary.pending {
        if let Some(c) = p
            .cues
            .iter()
            .find(|c| qa::terms::contains(&c.original, &t.source))
        {
            text.push_str(&format!(
                "# {}  {}\n",
                c.id,
                c.original.replace(['\n', '\r'], " ")
            ));
        }
        let mut votes = std::collections::BTreeMap::new();
        for candidate in p.glossary.found.iter().filter(|c| c.source == t.source) {
            *votes.entry(&candidate.preferred).or_insert(0usize) += 1;
        }
        if votes.len() > 1 {
            text.push_str("# 以下是提議次數，不是字幕出現次數：\n");
            for (name, count) in votes {
                let safe_name: String = name
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                text.push_str(&format!("# {safe_name}：{count} 次\n"));
            }
        }
        text.push_str(&format!("{} = {}\n\n", t.source, t.preferred));
    }
    text
}

pub(super) fn action(mut p: Project, action: &str) -> Result<(Option<Project>, String), String> {
    match action {
        "series_in" => {
            let path =
                dialog(&["--file-selection", "--title=選上一集的字庫 JSON"]).ok_or("未選取字庫")?;
            let imported: Vec<qa::Term> =
                serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
                    .map_err(|_| "字庫格式不符")?;
            g::validate(&imported)?;
            let terms = &mut p.settings.advanced.terms;
            for t in imported {
                if let Some(existing) = terms.iter().find(|x| x.source == t.source) {
                    if existing.preferred != t.preferred
                        && !p.glossary.pending.iter().any(|x| x.source == t.source)
                    {
                        p.glossary.pending.push(t)
                    }
                } else {
                    terms.push(t)
                }
            }
            activate(&mut p);
            Ok((Some(p), "已載入字庫。按翻譯，先整理這集的名字。".into()))
        }
        "series_out" => {
            let terms = &p.settings.advanced.terms;
            if terms.is_empty() {
                return Err("先開啟字幕並翻譯，或載入已有的字庫".into());
            }
            g::validate(terms)?;
            let path = dialog(&[
                "--file-selection",
                "--save",
                "--title=另存已採用的字庫給下一集",
                "--filename=series.json",
            ])
            .ok_or("已取消另存")?;
            write_new(
                &path,
                serde_json::to_vec_pretty(terms).map_err(|e| e.to_string())?,
            )?;
            Ok((
                None,
                format!("已存 {} 筆。下一集開檔後選「沿用字庫」。", terms.len()),
            ))
        }
        _ => {
            let count = g::harmonize(&mut p)?;
            let missing = g::audit(&p.cues, &p.settings.advanced.terms)?;
            let mut summary = format!("已統一 {count} 條，還有 {} 處要確認。", missing.len());
            if let Some(first) = missing.first() {
                summary.push_str(&format!(
                    " 第 {} 條，{} → {}",
                    first.id, first.source, first.preferred
                ));
            }
            Ok((Some(p), summary))
        }
    }
}

pub(super) fn names_text(p: &Project) -> String {
    let mut text = String::from("# 每行一筆，格式為 英文 = 中文。刪除該行會移除詞條。\n");
    for t in &p.settings.advanced.terms {
        text.push_str(&format!("{} = {}\n", t.source, t.preferred));
    }
    text
}
pub(super) fn apply_names(p: &mut Project, text: &str) -> Result<(), String> {
    let current = &p.settings.advanced.terms;
    let mut next = vec![];
    for line in text
        .lines()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("# "))
    {
        let (key, value) = line
            .split_once(" = ")
            .ok_or("請依照 英文 = 中文 的格式填寫")?;
        let mut t = current
            .iter()
            .find(|t| t.source == key)
            .cloned()
            .unwrap_or_else(|| g::term(key.into(), String::new()));
        t.preferred = subtitle_crew::opencc::to_tw(value.trim())?;
        next.push(t);
    }
    g::validate(&next)?;
    p.glossary
        .pending
        .retain(|item| !next.iter().any(|t| t.source == item.source));
    p.series.record_names(current, &next);
    p.settings.advanced.terms = next;
    activate(p);
    Ok(())
}

pub(super) fn details(p: &Project) -> String {
    match g::audit(&p.cues, &p.settings.advanced.terms) {
        Ok(missing) if missing.is_empty() => "沒有待確認的名字".into(),
        Ok(missing) => missing
            .iter()
            .map(|m| {
                format!(
                    "第 {} 條　{} → {} {}",
                    m.id,
                    m.source,
                    m.preferred,
                    if m.locked { "（已鎖定）" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Err(e) => e,
    }
}

#[derive(Default)]
pub(super) struct SeriesPanel {
    pub active: bool,
    pub busy: bool,
    paths: Vec<std::path::PathBuf>,
    episodes: Vec<subtitle_crew::series::Episode>,
    warnings: Vec<String>,
    result: String,
}

fn series_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    run: impl Fn(&mut Studio, &mut Context<Studio>) + Copy + 'static,
    cx: &mut Context<Studio>,
) -> Stateful<Div> {
    div()
        .id(id)
        .tab_index(0)
        .rounded_md()
        .px_3()
        .py_1()
        .cursor_pointer()
        .bg(rgb(0xffe7cd))
        .hover(|button| button.bg(rgb(0xffd6ab)))
        .focus_visible(|button| button.bg(rgb(0x126250)).text_color(rgb(0xffffff)))
        .child(label.into())
        .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if !event.keystroke.modifiers.modified()
                && matches!(event.keystroke.key.as_str(), "enter" | "space")
            {
                run(this, cx);
                cx.stop_propagation();
            }
        }))
}

impl Studio {
    pub(super) fn open_series(&mut self, cx: &mut Context<Self>) {
        if self.no_file || self.cancel.is_some() || self.starting || self.flow.dialog.is_some() {
            self.status = "請先開啟專案並等目前工作結束".into();
            cx.notify();
            return;
        }
        self.series_panel.active = true;
        self.refresh_series(false, cx);
    }

    pub(super) fn preview_edited_names(&mut self, cx: &mut Context<Self>) {
        if !self.series_panel.paths.is_empty() {
            self.open_series(cx);
        }
    }

    fn refresh_series(&mut self, add_file: bool, cx: &mut Context<Self>) {
        if self.series_panel.busy {
            return;
        }
        self.series_panel.busy = true;
        self.series_panel.result.clear();
        let mut paths = self.series_panel.paths.clone();
        let project = self.project.clone();
        let current = self.progress_file.as_ref().map(|(path, _)| path.clone());
        let revision = self.revision;
        let work = cx.background_executor().spawn(async move {
            let mut warnings = Vec::new();
            if add_file {
                let path = dialog(&["--file-selection", "--title=選取同系列的另一集專案"])?;
                let selected = std::path::PathBuf::from(path);
                match subtitle_crew::series::selected_file(&selected) {
                    Ok(path) if Some(&path) == current.as_ref() => {
                        warnings.push("目前這集請直接編輯字庫。".into())
                    }
                    Ok(path)
                        if !paths.iter().any(|existing| {
                            existing.canonicalize().ok().as_ref() == Some(&path)
                        }) =>
                    {
                        paths.push(selected)
                    }
                    Ok(_) => warnings.push("已選取這份專案。".into()),
                    Err(error) => warnings.push(error),
                }
            }
            let (episodes, errors) = subtitle_crew::series::scan(
                &project.series,
                &paths,
                current.as_deref(),
                &project.cues,
                &project.settings.advanced.terms,
            );
            warnings.extend(errors);
            Some((paths, episodes, warnings))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.series_panel.busy = false;
                if this.revision == revision {
                    if let Some((paths, episodes, warnings)) = result {
                        this.series_panel.paths = paths;
                        this.series_panel.episodes = episodes;
                        this.series_panel.warnings = warnings;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_series(&mut self, target: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if self.series_panel.busy {
            return;
        }
        self.series_panel.busy = true;
        let mut episodes = std::mem::take(&mut self.series_panel.episodes);
        let work = cx.background_executor().spawn(async move {
            let mut applied = 0;
            let mut reports = Vec::new();
            for (index, episode) in episodes.iter_mut().enumerate() {
                let ids: Vec<_> = episode
                    .changes
                    .iter()
                    .filter(|item| {
                        item.protected.is_none()
                            && target.is_none_or(|(file, id)| file == index && id == item.cue.id)
                    })
                    .map(|item| item.cue.id)
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                match episode.apply(&ids) {
                    Ok((count, backup)) => {
                        applied += count;
                        reports.push(format!("{} 的備份　{}", episode.label, backup.display()));
                    }
                    Err(error) => reports.push(format!("{} 未套用　{error}", episode.label)),
                }
            }
            (
                episodes,
                format!("已套用 {applied} 句。\n{}", reports.join("\n")),
            )
        });
        cx.spawn(async move |this, cx| {
            let (episodes, result) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.series_panel.busy = false;
                this.series_panel.episodes = episodes;
                this.series_panel.result = result;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn series_page(&self, cx: &mut Context<Self>) -> Div {
        let panel = &self.series_panel;
        let eligible = panel
            .episodes
            .iter()
            .flat_map(|episode| &episode.changes)
            .filter(|item| item.protected.is_none())
            .count();
        div().size_full().track_focus(&self.focus).bg(rgb(0xfff8ef))
            .text_color(rgb(0x49372d)).font_family(UI_FONT).p_6()
            .flex().flex_col().gap_3()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && !this.series_panel.busy {
                    this.series_panel.active = false;
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .child(div().text_xl().child("跨集譯名"))
            .child(div().text_sm().child(
                "選取同系列各集的專案。儲存字庫的新譯名後，這裡會找出其他集的舊譯。套用前請比對原文和譯文。"
            ))
            .child(div().flex().flex_wrap().gap_2()
                .when(!panel.busy, |bar| bar
                    .child(series_button("series_add", "加入其他集", |this, cx| this.refresh_series(true, cx), cx))
                    .child(series_button("series_edit_names", "編輯字庫", |this, cx| this.action("edit_names", cx), cx))
                    .child(series_button("series_scan", "重新掃描", |this, cx| this.refresh_series(false, cx), cx))
                    .child(series_button("series_close", "返回", |this, cx| {
                        this.series_panel.active = false;
                        cx.notify();
                    }, cx))
                    .when(eligible > 0, |bar| bar.child(
                        series_button("series_apply_all", format!("確認套用全部 {eligible} 句"),
                            |this, cx| this.apply_series(None, cx), cx)
                    )))
                .when(panel.busy, |bar| bar.child("正在處理專案…")))
            .child(div().id("series_changes").flex_1().min_h_0().overflow_y_scroll()
                .child(div().flex().flex_col().gap_3()
                    .when(!panel.result.is_empty(), |body| body.child(panel.result.clone()))
                    .children(panel.warnings.iter().cloned())
                    .children(panel.paths.iter().enumerate().map(|(index, path)| {
                        div().flex().gap_2().items_center()
                            .child(div().flex_1().min_w_0().child(path.display().to_string()))
                            .when(!panel.busy, |row| row.child(
                                series_button(("series_remove", index), "移除", move |this, cx| {
                                    this.series_panel.paths.remove(index);
                                    this.refresh_series(false, cx);
                                }, cx)
                            ))
                    }))
                    .when(!panel.busy && !panel.paths.is_empty() && panel.episodes.iter().all(|episode| episode.changes.is_empty()),
                        |body| body.child("目前沒有找到需要核對的舊譯。"))
                    .children(panel.episodes.iter().enumerate().map(|(index, episode)| {
                        div().flex().flex_col().gap_2().child(episode.label.clone())
                            .children(episode.changes.iter().map(|item| {
                                let id = item.cue.id;
                                div().bg(rgb(0xfffdf9)).rounded_md().p_3().flex().flex_col().gap_1()
                                    .child(format!("第 {id} 句　{} → {}",
                                        srt::format_time(item.cue.start_ms),
                                        srt::format_time(item.cue.end_ms)))
                                    .child(format!("原文　{}", item.cue.original))
                                    .child(format!("舊譯　{}", item.cue.translation))
                                    .child(format!("新譯　{}", item.proposed))
                                    .when_some(item.protected, |row, reason| row.child(reason))
                                    .when(item.protected.is_none() && !panel.busy, |row| row.child(
                                        div().flex().child(series_button(
                                            gpui::SharedString::from(format!("series_apply_one_{index}_{id}")),
                                            "確認套用這句", move |this, cx| this.apply_series(Some((index, id)), cx), cx))
                                    ))
                            }))
                    }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_clears_source_language_after_project_roundtrip() {
        let mut project = Project::default();
        project.settings.advanced.source_language = Some("jpn".into());
        let saved = serde_json::to_string(&project).unwrap();
        let restored: Project = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            restored.settings.advanced.source_language.as_deref(),
            Some("jpn")
        );
        assert_eq!(
            fresh(restored.settings, false).advanced.source_language,
            None
        );
    }

    #[test]
    fn confirmation_counts_exact_candidates_and_keeps_single_quiet() {
        let mut p = Project::default();
        p.glossary.pending = vec![
            g::term("Pine".into(), "松".into()),
            g::term("Sky".into(), "天".into()),
        ];
        for (source, preferred) in [
            ("Pine", "松"),
            ("Pine", "松"),
            ("Pine", "松林\nSky = 壞"),
            ("Pines", "其他"),
            ("Sky", "天"),
        ] {
            p.glossary.found.push(g::Candidate {
                source: source.into(),
                preferred: preferred.into(),
                kind: String::new(),
                ambiguous: false,
            });
        }
        let text = confirmation_text(&p);
        assert!(text.contains("# 松：2 次"));
        assert!(text.contains("# 松林 Sky = 壞：1 次"));
        assert!(!text.contains("# 其他"));
        assert!(!text.contains("# 天："));
        apply_rows(&mut p, &text).unwrap();
        assert_eq!(p.settings.advanced.terms.len(), 2);
    }
    #[test]
    fn edits_are_atomic_and_skips_are_explicit() {
        let mut p = Project::default();
        p.glossary.pending = vec![
            g::term("Pine".into(), "松".into()),
            g::term("Sky".into(), "天".into()),
        ];
        assert!(apply_rows(&mut p, "Pine = 松林\nSky = <invalid>").is_err());
        assert!(p.settings.advanced.terms.is_empty());
        assert_eq!(p.glossary.pending.len(), 2);
        apply_rows(&mut p, "# example\nPine = 松林").unwrap();
        assert_eq!(p.settings.advanced.terms[0].preferred, "松林");
        assert_eq!(p.glossary.skipped, ["Sky"]);
        assert!(p.glossary.pending.is_empty());
        activate(&mut p);
        assert!(fresh(p.settings.clone(), true).advanced.terms.is_empty());
        p.settings.advanced.review_v9 = false;
        assert!(fresh(p.settings, true).advanced.terms.is_empty());
    }
}
