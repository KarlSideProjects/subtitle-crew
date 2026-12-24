use super::*;
use subtitle_crew::{glossary as g, model::Settings};

pub(super) fn fresh(mut settings: Settings, scanned: bool) -> Settings {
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

fn apply_rows(p: &mut Project, text: &str) -> Result<(), String> {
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

fn confirmation_text(p: &Project) -> String {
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

pub(super) fn confirm(p: &mut Project) -> Result<(), String> {
    if p.glossary.pending.is_empty() {
        return Ok(());
    }
    let text = confirmation_text(p);
    let edited = edit_named(&text, "確認不確定的名詞").ok_or("已暫停，按翻譯可繼續確認")?;
    apply_rows(p, &edited)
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
        "edit_names" => {
            let mut text = String::from(
                "# 每行一筆，格式為 英文 = 中文。新增或改名後按確定。刪除該行會移除詞條。\n",
            );
            let current = &p.settings.advanced.terms;
            for t in current {
                text.push_str(&format!("{} = {}\n", t.source, t.preferred));
            }
            let edited = edit_named(&text, "編輯這集的字庫").ok_or("已取消修改")?;
            let mut next = vec![];
            for line in edited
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
            p.settings.advanced.terms = next;
            activate(&mut p);
            Ok((Some(p), "字庫已更新。按「核對名詞」檢查已有的譯文。".into()))
        }
        "series_out" => {
            let terms = &p.settings.advanced.terms;
            if terms.is_empty() {
                return Err("先開字幕，選第九版開始翻譯".into());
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
            confirm(&mut p)?;
            let count = g::harmonize(&mut p)?;
            let missing = g::audit(&p.cues, &p.settings.advanced.terms)?;
            let mut summary = format!("已統一 {count} 條，還有 {} 處要確認。", missing.len());
            if let Some(first) = missing.first() {
                summary.push_str(&format!(
                    " 第 {} 條，{} → {}",
                    first.id, first.source, first.preferred
                ));
            }
            if !missing.is_empty() {
                let detail = missing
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
                    .join("\n");
                let _ = dialog(&[
                    "--info",
                    "--no-markup",
                    "--title=請查看這些名字",
                    "--text",
                    &detail,
                ]);
            }
            Ok((Some(p), summary))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
