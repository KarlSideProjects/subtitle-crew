use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use subtitle_crew::{
    final_review::{
        approve, assess, assess_independent, fingerprint, Decision, IndependentRow as Row, Report,
    },
    model::{Cue, Project},
    srt,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Serialize, Deserialize)]
struct Bundle {
    base: Vec<Cue>,
    project: Project,
    fps: Option<(u32, u32)>,
    rows: Option<Vec<Row>>,
    report: Report,
    video_hash: Option<String>,
    #[serde(deserialize_with = "sorted_option")]
    v10_review: Option<serde_json::Value>,
    #[serde(default)]
    prior_assessment: Option<Vec<Row>>,
    #[serde(deserialize_with = "sorted_option")]
    assessment_provenance: Option<serde_json::Value>,
}
#[derive(Serialize, Deserialize)]
struct Review {
    digest: String,
    watched: bool,
    video_id: String,
    decisions: Vec<Decision>,
    triage: Vec<Triage>,
    #[serde(default)]
    glossary: Vec<GlossaryDecision>,
}
#[derive(Serialize, Deserialize)]
struct GlossaryDecision {
    term: subtitle_crew::qa::Term,
    action: String,
    reason: String,
}
#[derive(Serialize, Deserialize)]
struct Triage {
    id: usize,
    reason: String,
}
fn sorted_option<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<serde_json::Value>, D::Error> {
    let mut value = Option::<serde_json::Value>::deserialize(deserializer)?;
    if let Some(value) = &mut value {
        value.sort_all_objects();
    }
    Ok(value)
}
fn json<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let mut b = serde_json::to_vec_pretty(value)?;
    b.push(b'\n');
    Ok(b)
}
fn time(c: &Cue) -> String {
    srt::export(std::slice::from_ref(c), false)
        .lines()
        .nth(1)
        .unwrap_or("")
        .to_owned()
}
fn read_rows(path: &str, _project: &Project, prior: bool) -> Result<Vec<Row>> {
    let v: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    let values = v
        .get("rows")
        .and_then(|x| x.as_array())
        .ok_or("評讀缺少 rows")?;
    let mut rows = Vec::new();
    for value in values {
        let row: Row = if let Some(a) = value.as_array() {
            if a.len() != 9 {
                return Err("評讀欄位數錯誤".into());
            }
            Row {
                id: serde_json::from_value(a[0].clone())?,
                time: serde_json::from_value(a[1].clone())?,
                grade: serde_json::from_value(a[2].clone())?,
                original: serde_json::from_value(a[3].clone())?,
                translation: serde_json::from_value(a[4].clone())?,
                note: serde_json::from_value(a[5].clone())?,
                status: serde_json::from_value(a[6].clone())?,
                candidate: serde_json::from_value(a[7].clone())?,
                hint: serde_json::from_value(a[8].clone())?,
            }
        } else {
            serde_json::from_value(value.clone())?
        };
        if !(["可用", "潤飾", "需修", "存疑", "未驗"].contains(&row.grade.as_str())
            || prior && row.grade == "未標")
            || !["無候選", "待確認", "有候選"].contains(&row.status.as_str())
        {
            return Err("評讀分級或狀態無效".into());
        }
        rows.push(row);
    }
    rows.sort_by_key(|r| r.id);
    Ok(rows)
}
fn triage(bundle: &Bundle) -> BTreeSet<usize> {
    let mut ids = BTreeSet::new();
    if let Some(rows) = &bundle.rows {
        for r in rows {
            if ["需修", "存疑", "未驗"].contains(&r.grade.as_str())
                || ["待確認", "有候選"].contains(&r.status.as_str())
                || !r.candidate.trim().is_empty()
            {
                ids.insert(r.id);
            }
        }
    }
    if let Some(review) = &bundle.v10_review {
        for entry in review.as_object().into_iter().flatten().map(|(_, v)| v) {
            if let Some(outcome) = entry.get("outcome") {
                for field in ["detected", "verified"] {
                    for item in outcome[field].as_array().into_iter().flatten() {
                        if let Some(id) = item["cue_id"].as_u64() {
                            ids.insert(id as usize);
                        }
                    }
                }
                for id in outcome["unresolved"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_u64())
                {
                    ids.insert(id as usize);
                }
            }
        }
    }
    if let Some(rows) = &bundle.prior_assessment {
        for r in rows {
            if ["需修", "存疑", "未驗"].contains(&r.grade.as_str())
                || ["待確認", "有候選"].contains(&r.status.as_str())
            {
                ids.insert(r.id);
            }
        }
    }
    for unit in &bundle.project.review_session.units {
        for s in &unit.suggestions {
            ids.insert(s.cue_id);
        }
    }
    ids
}
fn video_hash(path: &str) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
fn format_draft(args: &[String]) -> Result<()> {
    if args.len() != 2 {
        return Err("format PROJECT OUT".into());
    }
    let project: Project = serde_json::from_slice(&fs::read(&args[0])?)?;
    let formatted = subtitle_crew::final_review::format_preview(&project)?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    out.write_all(&json(&formatted)?)?;
    out.sync_all()?;
    Ok(())
}
fn independent_assess(args: &[String], offline: bool) -> Result<()> {
    if args.len() != 5 {
        return Err("assess PROJECT OUT ENDPOINT MODEL CACHE".into());
    }
    let project: Project = serde_json::from_slice(&fs::read(&args[0])?)?;
    let url = reqwest::Url::parse(&args[2])?;
    if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        || !["http", "https"].contains(&url.scheme())
        || args[3].trim().is_empty()
    {
        return Err("必須明確指定本機服務和模型".into());
    }
    if Path::new(&args[1]).exists() {
        return Err("評讀輸出已存在".into());
    }
    let settings = &project.settings.advanced;
    let mut tuning = settings.tuning.clone();
    tuning.temperature = Some(0.0);
    let key = fingerprint(&json(&(
        url.as_str(),
        &args[3],
        &tuning,
        settings.max_output_tokens,
    ))?);
    let cache = Path::new(&args[4]).join(key);
    if !offline {
        fs::create_dir_all(&cache)?;
    }
    let cues = subtitle_crew::final_review::render(&project)?;
    let load = |key: &str| match fs::read_to_string(cache.join(key)) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    };
    let (rows, calls, unresolved) = if offline {
        let rows = subtitle_crew::final_review::critic::evaluate_offline(
            &cues,
            &project.settings.advanced.terms,
            load,
        )?;
        let unresolved = rows
            .iter()
            .filter(|r| r.grade == "未驗")
            .map(|r| (r.id, r.note.clone()))
            .collect::<Vec<_>>();
        (rows, 0, unresolved)
    } else {
        let result = subtitle_crew::final_review::critic::evaluate_cached_with_stats_and_terms(
            &cues,
            &project.settings.advanced.terms,
            load,
            |key, value| {
                let tmp = cache.join(format!("{}.{}", key, std::process::id()));
                fs::write(&tmp, value)
                    .and_then(|_| fs::rename(&tmp, cache.join(key)))
                    .map_err(|e| e.to_string())
            },
            |prompt| {
                subtitle_crew::provider::complete_with_tuning(
                    url.as_str(),
                    &args[3],
                    "",
                    prompt,
                    settings.max_output_tokens,
                    &tuning,
                )
                .map(|x| x.0)
            },
        )?;
        result
    };
    eprintln!(
        "評讀請求 {calls} 次，未驗 {} 條：{:?}",
        unresolved.len(),
        unresolved
    );
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    out.write_all(&json(&serde_json::json!({"rows":rows,"provenance":{"model":args[3],"temperature":0,"tuning":tuning,"max_output_tokens":settings.max_output_tokens}}))?)?;
    out.sync_all()?;
    Ok(())
}
fn prepare(args: &[String]) -> Result<()> {
    if !(4..=8).contains(&args.len()) {
        return Err("prepare PROJECT BASE FPS OUT [ASSESSMENT|-] [VIDEO|-] [V10_REVIEW|-] [PRIOR_ASSESSMENT]".into());
    }
    let project: Project = serde_json::from_slice(&fs::read(&args[0])?)?;
    let base = srt::parse(&fs::read_to_string(&args[1])?)?;
    let fps = if args[2] == "-" {
        None
    } else {
        let (n, d) = args[2].split_once('/').unwrap_or((&args[2], "1"));
        Some((n.parse()?, d.parse()?))
    };
    let rows = args
        .get(4)
        .filter(|p| p.as_str() != "-")
        .map(|p| read_rows(p, &project, false))
        .transpose()?;
    let mut assessment_provenance = args
        .get(4)
        .filter(|p| p.as_str() != "-")
        .map(|p| -> Result<Option<serde_json::Value>> {
            let value: serde_json::Value = serde_json::from_slice(&fs::read(p)?)?;
            Ok(value.get("provenance").cloned())
        })
        .transpose()?
        .flatten();
    let video_hash = args
        .get(5)
        .filter(|p| !p.is_empty() && p.as_str() != "-")
        .map(|p| video_hash(p))
        .transpose()?;
    let mut v10_review: Option<serde_json::Value> = args
        .get(6)
        .filter(|p| !p.is_empty() && p.as_str() != "-")
        .map(|p| -> Result<serde_json::Value> { Ok(serde_json::from_slice(&fs::read(p)?)?) })
        .transpose()?;
    if let Some(value) = &mut assessment_provenance {
        value.sort_all_objects();
    }
    if let Some(value) = &mut v10_review {
        value.sort_all_objects();
    }
    if let Some(review) = &v10_review {
        let entries = review.as_object().ok_or("V10 審校格式無效")?;
        let known: BTreeSet<_> = project.cues.iter().map(|c| c.id).collect();
        for entry in entries.values() {
            let ids = entry["ids"].as_array().ok_or("V10 缺少 ID")?;
            let unit: BTreeSet<_> = ids
                .iter()
                .map(|v| v.as_u64().map(|n| n as usize).ok_or("V10 ID 無效"))
                .collect::<std::result::Result<_, _>>()?;
            if unit.len() != ids.len() || !unit.is_subset(&known) {
                return Err("V10 ID 不符".into());
            }
            if entry["skipped"] == true {
                continue;
            }
            let outcome = &entry["outcome"];
            for key in ["detected", "verified", "unresolved"] {
                for item in outcome[key].as_array().ok_or("V10 結果不完整")? {
                    let value = if key == "unresolved" {
                        item
                    } else {
                        &item["cue_id"]
                    };
                    if !value
                        .as_u64()
                        .is_some_and(|id| unit.contains(&(id as usize)))
                    {
                        return Err("V10 候選不屬於單位".into());
                    }
                }
            }
        }
    }
    let prior_assessment = args
        .get(7)
        .filter(|p| !p.is_empty() && p.as_str() != "-")
        .map(|p| read_rows(p, &project, true))
        .transpose()?;
    if let Some(prior) = &prior_assessment {
        let source: std::collections::BTreeMap<_, _> = base.iter().map(|c| (c.id, c)).collect();
        if prior.len() != base.len()
            || prior.iter().map(|r| r.id).collect::<BTreeSet<_>>().len() != base.len()
            || prior.iter().any(|r| {
                source.get(&r.id).is_none_or(|c| {
                    r.time != time(c)
                        || r.original != c.original
                        || r.original.trim().is_empty()
                        || r.translation.trim().is_empty()
                })
            })
        {
            return Err("歷史評讀與母本不符或覆蓋不完整".into());
        }
    }
    let report = if let Some(rows) = &rows {
        assess_independent(&base, &project, fps, rows)?
    } else {
        assess(&base, &project, fps)?
    };
    let bundle = Bundle {
        base,
        project,
        fps,
        rows,
        report,
        video_hash,
        v10_review,
        prior_assessment,
        assessment_provenance,
    };
    let digest = fingerprint(&json(&bundle)?);
    let ids = triage(&bundle);
    let review = Review {
        digest: digest.clone(),
        glossary: bundle
            .project
            .glossary
            .pending
            .iter()
            .map(|term| GlossaryDecision {
                term: term.clone(),
                action: String::new(),
                reason: String::new(),
            })
            .collect(),
        watched: false,
        video_id: bundle.video_hash.clone().unwrap_or_default(),
        decisions: bundle
            .report
            .findings
            .iter()
            .filter(|f| f.code != "independent_issue" && f.code != "glossary_pending")
            .map(|f| Decision {
                id: f.id,
                code: f.code.clone(),
                reason: String::new(),
            })
            .collect(),
        triage: ids
            .iter()
            .map(|id| Triage {
                id: *id,
                reason: String::new(),
            })
            .collect(),
    };
    let out = Path::new(&args[3]);
    fs::create_dir(out)?;
    fs::write(out.join("draft.srt"), &bundle.report.srt)?;
    fs::write(out.join("bundle.json"), json(&bundle)?)?;
    fs::write(out.join("decisions.json"), json(&review)?)?;
    let cues = &bundle.base;
    let dense = cues
        .windows(10)
        .min_by_key(|w| w[9].end_ms.saturating_sub(w[0].start_ms))
        .and_then(|w| w.first());
    let mut point_ids: BTreeSet<usize> = [0, cues.len() / 2, cues.len().saturating_sub(1)]
        .into_iter()
        .filter_map(|i| cues.get(i).map(|c| c.id))
        .collect();
    if let Some(c) = dense {
        point_ids.insert(c.id);
    }
    point_ids.extend(ids.iter().copied());
    let points: Vec<_> = cues
        .iter()
        .filter(|c| point_ids.contains(&c.id))
        .map(|c| serde_json::json!({"id":c.id,"time":time(c)}))
        .collect();
    let flagged: Vec<_> = bundle
        .rows
        .as_ref()
        .into_iter()
        .flatten()
        .filter(|r| ids.contains(&r.id))
        .collect();
    let mut grades = std::collections::BTreeMap::new();
    let mut statuses = std::collections::BTreeMap::new();
    for row in bundle.rows.iter().flatten() {
        *grades.entry(&row.grade).or_insert(0usize) += 1;
        *statuses.entry(&row.status).or_insert(0usize) += 1;
    }
    let mut detected = BTreeSet::new();
    let mut verified = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    if let Some(review) = &bundle.v10_review {
        for item in review
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, v)| &v["outcome"])
        {
            for (field, ids) in [("detected", &mut detected), ("verified", &mut verified)] {
                ids.extend(
                    item[field]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v["cue_id"].as_u64()),
                );
            }
            unresolved.extend(
                item["unresolved"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_u64()),
            );
        }
    }
    let mut skipped = Vec::new();
    let mut reported_units = BTreeSet::new();
    if let Some(review) = &bundle.v10_review {
        for entry in review.as_object().into_iter().flatten().map(|(_, v)| v) {
            let unit: Vec<_> = entry["ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|id| id as usize))
                .collect();
            reported_units.insert(unit.clone());
            if entry["skipped"] == true {
                skipped.push(unit);
            }
        }
    }
    let missing: Vec<_> = if bundle.v10_review.is_some() {
        subtitle_crew::qa::review_units(&bundle.project.cues)
            .into_iter()
            .filter(|unit| !reported_units.contains(unit))
            .collect()
    } else {
        Vec::new()
    };
    let counts = serde_json::json!({"v10_skipped_units":skipped.len(), "v10_missing_units":missing.len(), "independent_grades":grades, "independent_statuses":statuses, "v10_detected_ids":detected.len(), "v10_verified_ids":verified.len(), "v10_unresolved_ids":unresolved.len(), "union_ids":ids.len()});
    let mut findings = serde_json::json!({"digest": digest, "status":"草稿，影片未驗", "independent_review":bundle.rows.is_some(), "assessment_provenance":bundle.assessment_provenance, "counts":counts, "triage_ids":ids, "triage_rows":flagged, "historical_hints":bundle.prior_assessment.as_ref().map(|rows| rows.iter().filter(|r| ["需修", "存疑", "未驗"].contains(&r.grade.as_str()) || ["待確認", "有候選"].contains(&r.status.as_str())).collect::<Vec<_>>()), "historical_note":"歷史評讀僅供提示，不代表核准或當前評讀", "v10_review":bundle.v10_review, "v10_review_present":bundle.v10_review.is_some(), "v10_skipped_units":skipped, "v10_missing_units":missing, "v10_note":bundle.v10_review.as_ref().map(|_| "既有紀錄缺少可驗證版本指紋；僅供人工分流"), "pending_glossary":bundle.project.glossary.pending, "findings":bundle.report.findings, "viewing_points":points, "densest_dialogue_start":dense.map(|c| c.id), "viewing_note":"自動定位僅供參考，轉折及疑義聲畫須人工確認"});
    findings.sort_all_objects();
    fs::write(out.join("report.json"), json(&findings)?)?;
    Ok(())
}
fn release(args: &[String]) -> Result<()> {
    if args.len() != 4 {
        return Err("release PREPARED DECISIONS OUT VIDEO".into());
    }
    let bundle: Bundle =
        serde_json::from_slice(&fs::read(Path::new(&args[0]).join("bundle.json"))?)?;
    let review: Review = serde_json::from_slice(&fs::read(&args[1])?)?;
    if review.digest != fingerprint(&json(&bundle)?) {
        return Err("審核版本不符".into());
    }
    if bundle.rows.is_none()
        || !review.watched
        || bundle.video_hash.is_none()
        || Some(&review.video_id) != bundle.video_hash.as_ref()
        || Some(video_hash(&args[3])?) != bundle.video_hash
    {
        return Err("缺少完整評讀或影片確認".into());
    }
    let ids = triage(&bundle);
    let mut seen = BTreeSet::new();
    for d in &review.triage {
        if d.reason.trim().is_empty() || !ids.contains(&d.id) || !seen.insert(d.id) {
            return Err("分流決定無效".into());
        }
    }
    if seen != ids {
        return Err("分流決定未完成".into());
    }
    let report = assess_independent(
        &bundle.base,
        &bundle.project,
        bundle.fps,
        bundle.rows.as_ref().ok_or("缺少評讀")?,
    )?;
    if json(&report)? != json(&bundle.report)? {
        return Err("檢查結果已變更".into());
    }
    let original_report = report;
    let mut project = bundle.project.clone();
    let mut pending: BTreeSet<String> = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for term in &project.glossary.pending {
        if !sources.insert(&term.source) || !pending.insert(serde_json::to_string(term)?) {
            return Err("待定詞條重複".into());
        }
    }
    let mut selected = BTreeSet::new();
    for item in &review.glossary {
        if item.action != "保留現有翻譯"
            || item.reason.trim().is_empty()
            || !selected.insert(serde_json::to_string(&item.term)?)
        {
            return Err("詞表決定無效".into());
        }
    }
    let expected_order: Vec<_> = project
        .glossary
        .pending
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<_, _>>()?;
    let selected_order: Vec<_> = review
        .glossary
        .iter()
        .map(|item| serde_json::to_string(&item.term))
        .collect::<std::result::Result<_, _>>()?;
    if selected != pending
        || selected_order != expected_order
        || (!pending.is_empty() && !project.glossary.complete)
    {
        return Err("詞表未完成掃描或逐項決定".into());
    }
    for item in &review.glossary {
        subtitle_crew::glossary::decide(
            &mut project.glossary,
            &mut project.settings.advanced.terms,
            &item.term.source,
            None,
        )?;
    }
    let report = assess_independent(
        &bundle.base,
        &project,
        bundle.fps,
        bundle.rows.as_ref().ok_or("缺少評讀")?,
    )?;
    let before: Vec<_> = original_report
        .findings
        .iter()
        .filter(|f| f.code != "glossary_pending")
        .collect();
    let after: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.code != "glossary_pending")
        .collect();
    if json(&before)? != json(&after)? || original_report.srt != report.srt {
        return Err("詞表決議造成其他檢查結果或字幕變更".into());
    }
    let mut decisions = review.decisions.clone();
    for d in &review.triage {
        if report
            .findings
            .iter()
            .any(|f| f.id == d.id && f.code == "independent_issue")
        {
            decisions.push(Decision {
                id: d.id,
                code: "independent_issue".into(),
                reason: d.reason.clone(),
            });
        }
    }
    approve(&report, &report.digest, &decisions)?;
    let parsed = srt::parse(&report.srt)?;
    if parsed.len() != bundle.base.len()
        || parsed
            .iter()
            .zip(&bundle.base)
            .any(|(a, b)| a.id != b.id || a.start_ms != b.start_ms || a.end_ms != b.end_ms)
    {
        return Err("組裝後回讀不符".into());
    }
    let out = Path::new(&args[2]);
    if out.exists() {
        return Err("輸出已存在".into());
    }
    let commit = Path::new(&args[0]).join("commit.sha256");
    let signed = fingerprint(&json(&review)?);
    if commit.exists() && fs::read_to_string(&commit)? != signed {
        return Err("已有不同的簽核決定".into());
    }
    let tmp = out.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&tmp)?;
    let audit = json(
        &serde_json::json!({"review":review,"original_report":original_report,"report":report,"final_glossary":project.glossary}),
    )?;
    fs::write(tmp.join("final.srt"), &bundle.report.srt)?;
    fs::write(tmp.join("audit.json"), &audit)?;
    fs::write(
        tmp.join("SHA256SUMS"),
        format!(
            "{}  final.srt\n{}  audit.json\n",
            fingerprint(bundle.report.srt.as_bytes()),
            fingerprint(&audit)
        ),
    )?;
    let commit_tmp = commit.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    let mut staged = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&commit_tmp)?;
    staged.write_all(signed.as_bytes())?;
    staged.sync_all()?;
    match fs::hard_link(&commit_tmp, &commit) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if fs::read_to_string(&commit)? != signed {
                return Err("已有不同的簽核決定".into());
            }
        }
        Err(e) => return Err(e.into()),
    }
    fs::File::open(Path::new(&args[0]))?.sync_all()?;
    fs::remove_file(commit_tmp)?;
    let status = Command::new("mv")
        .args(["-T", "-n"])
        .arg(&tmp)
        .arg(out)
        .status()?;
    if !status.success() || tmp.exists() {
        return Err("發布失敗或輸出已存在；暫存保留".into());
    }
    Ok(())
}
fn preflight(args: &[String]) -> Result<()> {
    if args.len() != 9 || args.iter().any(|arg| arg.trim().is_empty()) {
        return Err("preflight PROJECT BASE FPS VIDEO ENDPOINT MODEL OUT CACHE FORMAT(0|1)".into());
    }
    if !["0", "1"].contains(&args[8].as_str()) {
        return Err("FORMAT 必須是 0 或 1".into());
    }
    let out = Path::new(&args[6]);
    if out.exists() {
        return Err("輸出已存在".into());
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = out.file_name().ok_or("輸出路徑無效")?.to_string_lossy();
    let scratch = parent.join(format!(
        ".{name}.preflight-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir(&scratch)?;
    let result = (|| -> Result<()> {
        let staged_project = scratch.join("project.json");
        let project_path = if args[8] == "1" {
            format_draft(&[
                args[0].clone(),
                staged_project.to_string_lossy().into_owned(),
            ])?;
            staged_project.to_string_lossy().into_owned()
        } else {
            args[0].clone()
        };
        let mut project: Project = serde_json::from_slice(&fs::read(&project_path)?)?;
        let base = srt::parse(&fs::read_to_string(&args[1])?)?;
        if let Some(existing) = &project.original_baseline {
            if existing.len() != base.len()
                || existing.iter().zip(&base).any(|(a, b)| {
                    a.id != b.id
                        || a.start_ms != b.start_ms
                        || a.end_ms != b.end_ms
                        || a.original != b.original
                })
            {
                return Err("既有母本與指定母本不符".into());
            }
        }
        let (n, d) = args[2].split_once('/').unwrap_or((&args[2], "1"));
        let fps = Some((n.parse()?, d.parse()?));
        assess(&base, &project, fps)?;
        video_hash(&args[3])?;
        let rating = scratch.join("assessment.json");
        independent_assess(
            &[
                project_path.clone(),
                rating.to_string_lossy().into_owned(),
                args[4].clone(),
                args[5].clone(),
                args[7].clone(),
            ],
            false,
        )?;
        project.original_baseline = Some(base);
        project.video_fps = fps;
        project.video_path = Some(args[3].clone());
        project.independent_review = Some(read_rows(&rating.to_string_lossy(), &project, false)?);
        project.final_review_progress = None;
        project.video_review_digest = None;
        fs::write(&staged_project, json(&project)?)?;
        let prepared = scratch.join("prepared");
        prepare(&[
            staged_project.to_string_lossy().into_owned(),
            args[1].clone(),
            args[2].clone(),
            prepared.to_string_lossy().into_owned(),
            rating.to_string_lossy().into_owned(),
            args[3].clone(),
        ])?;
        fs::write(prepared.join("project.json"), json(&project)?)?;
        fs::copy(&rating, prepared.join("assessment.json"))?;
        let status = Command::new("mv")
            .args(["-T", "-n"])
            .arg(&prepared)
            .arg(out)
            .status()?;
        if !status.success() || prepared.exists() {
            return Err("輸出已存在或發布失敗".into());
        }
        let cleanup = (|| -> std::io::Result<()> {
            if staged_project.exists() {
                fs::remove_file(staged_project)?;
            }
            fs::remove_file(rating)?;
            fs::remove_dir(&scratch)
        })();
        if cleanup.is_err() {
            eprintln!("清理暫存失敗：{}", scratch.display());
        }
        Ok(())
    })();
    if result.is_err() {
        eprintln!("備料保留於 {}", scratch.display());
    }
    result
}
fn blind_prepare(args: &[String]) -> Result<()> {
    if !(5..=6).contains(&args.len()) {
        return Err(
            "blind-prepare SMART PROJECT ASSESSMENT SEED OUT_DIR [PRIOR_ASSESSMENT]".into(),
        );
    }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&args[0])?)?;
    let cues: Vec<Cue> = serde_json::from_value(value.get("cues").cloned().ok_or("缺少分流字幕")?)?;
    let outcome: subtitle_crew::smart::Outcome =
        serde_json::from_value(value.get("outcome").cloned().ok_or("缺少分流結果")?)?;
    if outcome.counts.failed != 0
        || outcome.counts.completed != outcome.counts.total
        || outcome.counts.total != cues.iter().filter(|cue| !cue.locked).count()
    {
        return Err("分流尚未完整完成".into());
    }
    let project: Project = serde_json::from_slice(&fs::read(&args[1])?)?;
    if serde_json::to_vec(&cues)? != serde_json::to_vec(&project.cues)? {
        return Err("分流快照與目前字幕或版本不符，請重新審校".into());
    }
    let rows = read_rows(&args[2], &project, false)?;
    // The export copy can differ from screening, but the assessment must match it exactly.
    assess_independent(&cues, &project, project.video_fps, &rows)?;
    let prior = args
        .get(5)
        .map(|path| read_rows(path, &project, true))
        .transpose()?;
    let (blind, key) = subtitle_crew::blind_audit::prepare(
        &cues,
        &outcome.routes,
        &rows,
        prior.as_deref(),
        args[3].parse()?,
    )?;
    let blind_digest = fingerprint(&json(&blind)?);
    let out = Path::new(&args[4]);
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(out)?;
    }
    fs::write(
        out.join("blind.json"),
        json(&serde_json::json!({"digest":blind_digest,"rows":blind}))?,
    )?;
    let routes: std::collections::BTreeMap<_, _> = outcome.routes.into_iter().collect();
    fs::write(
        out.join("private-key.json"),
        json(
            &serde_json::json!({"blind_digest":blind_digest,"seed":args[3],"key":key,"cues":cues,"routes":routes,"assessment":rows,"historical_assessment":prior}),
        )?,
    )?;
    Ok(())
}
fn blind_reveal(args: &[String]) -> Result<()> {
    if args.len() != 3 {
        return Err("blind-reveal PRIVATE_KEY VERDICTS OUTPUT".into());
    }
    let private: serde_json::Value = serde_json::from_slice(&fs::read(&args[0])?)?;
    let key: subtitle_crew::blind_audit::Key = serde_json::from_value(private["key"].clone())?;
    let decisions: serde_json::Value = serde_json::from_slice(&fs::read(&args[1])?)?;
    if decisions["blind_digest"].as_str().is_none()
        || decisions["blind_digest"] != private["blind_digest"]
    {
        return Err("盲審判定不屬於這份盲表".into());
    }
    let verdicts: Vec<subtitle_crew::blind_audit::Verdict> =
        serde_json::from_value(decisions["verdicts"].clone())?;
    let estimate = subtitle_crew::blind_audit::estimate(&key, &verdicts)?;
    let strata: Vec<_> = key.strata.iter().map(|(name, stratum)| {
        let errors = stratum.sampled.iter().filter(|id| verdicts.iter().any(|v| v.id == **id && v.judgment == "error")).count();
        let uncertain = stratum.sampled.iter().filter(|id| verdicts.iter().any(|v| v.id == **id && v.judgment == "uncertain")).count();
        serde_json::json!({"stratum":name,"population":stratum.population,"sampled":stratum.sampled.len(),"errors":errors,"uncertain":uncertain})
    }).collect();
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[2])?;
    out.write_all(&json(
        &serde_json::json!({"weighted_error_rate":estimate,"strata":strata,"verdicts":verdicts,"reveal":private}),
    )?)?;
    out.sync_all()?;
    Ok(())
}
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("blind-prepare") => blind_prepare(&args[1..]),
        Some("blind-reveal") => blind_reveal(&args[1..]),
        Some("preflight") => preflight(&args[1..]),
        Some("format") => format_draft(&args[1..]),
        Some("assess") => independent_assess(&args[1..], false),
        Some("assess-offline") => independent_assess(&args[1..], true),
        Some("prepare") => prepare(&args[1..]),
        Some("release") => release(&args[1..]),
        _ => Err("使用 assess、prepare 或 release".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[derive(Serialize, Deserialize)]
    struct Example {
        first: usize,
        #[serde(deserialize_with = "sorted_option")]
        data: Option<serde_json::Value>,
        last: usize,
    }

    #[test]
    fn blind_cli_requires_bound_complete_verdicts_and_replays() {
        let root = std::env::temp_dir().join(format!(
            "blind-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let cue = Cue {
            id: 1,
            start_ms: 1000,
            end_ms: 3000,
            original: "Hello".into(),
            translation: "你好。".into(),
            ..Default::default()
        };
        let project = Project {
            cues: vec![cue.clone()],
            ..Default::default()
        };
        let row = Row {
            id: 1,
            time: time(&cue),
            grade: "可用".into(),
            original: cue.original.clone(),
            translation: cue.translation.clone(),
            note: "隱藏理由".into(),
            status: "無候選".into(),
            candidate: String::new(),
            hint: String::new(),
        };
        let mut outcome = subtitle_crew::smart::Outcome::default();
        outcome.counts.total = 1;
        outcome.counts.completed = 1;
        outcome.routes.insert(1, "low".into());
        let smart = root.join("smart.json");
        let proj = root.join("project.json");
        let assessment = root.join("assessment.json");
        fs::write(
            &smart,
            json(&serde_json::json!({"cues":[cue],"outcome":outcome})).unwrap(),
        )
        .unwrap();
        fs::write(&proj, json(&project).unwrap()).unwrap();
        fs::write(
            &assessment,
            json(&serde_json::json!({"rows":[row]})).unwrap(),
        )
        .unwrap();
        let mut prior: serde_json::Value =
            serde_json::from_slice(&fs::read(&assessment).unwrap()).unwrap();
        prior["rows"][0]["grade"] = "未標".into();
        let prior_file = root.join("prior.json");
        fs::write(&prior_file, json(&prior).unwrap()).unwrap();
        assert!(read_rows(prior_file.to_str().unwrap(), &project, true).is_ok());
        assert!(read_rows(prior_file.to_str().unwrap(), &project, false).is_err());
        let mut changed = project.clone();
        changed.cues[0].version += 1;
        fs::write(&proj, json(&changed).unwrap()).unwrap();
        assert!(blind_prepare(&[
            smart.to_string_lossy().into(),
            proj.to_string_lossy().into(),
            assessment.to_string_lossy().into(),
            "11".into(),
            root.join("bad").to_string_lossy().into()
        ])
        .is_err());
        changed.cues[0].version -= 1;
        changed.cues[0].translation = "不同譯文".into();
        fs::write(&proj, json(&changed).unwrap()).unwrap();
        assert!(blind_prepare(&[
            smart.to_string_lossy().into(),
            proj.to_string_lossy().into(),
            assessment.to_string_lossy().into(),
            "11".into(),
            root.join("bad").to_string_lossy().into()
        ])
        .is_err());
        fs::write(&proj, json(&project).unwrap()).unwrap();
        let mut sheets = Vec::new();
        for i in 0..3 {
            let out = root.join(format!("out{i}"));
            blind_prepare(&[
                smart.to_string_lossy().into(),
                proj.to_string_lossy().into(),
                assessment.to_string_lossy().into(),
                "11".into(),
                out.to_string_lossy().into(),
            ])
            .unwrap();
            sheets.push(fs::read(out.join("blind.json")).unwrap());
        }
        assert_eq!(sheets[0], sheets[1]);
        assert_eq!(sheets[1], sheets[2]);
        assert!(!String::from_utf8_lossy(&sheets[0]).contains("隱藏理由"));
        let sheet: serde_json::Value = serde_json::from_slice(&sheets[0]).unwrap();
        let decisions = root.join("verdicts.json");
        let result = root.join("result.json");
        let key = root.join("out0/private-key.json");
        let args = [
            key.to_string_lossy().into_owned(),
            decisions.to_string_lossy().into_owned(),
            result.to_string_lossy().into_owned(),
        ];
        fs::write(
            &decisions,
            json(&serde_json::json!({"blind_digest":sheet["digest"],"verdicts":[]})).unwrap(),
        )
        .unwrap();
        assert!(blind_reveal(&args).is_err());
        fs::write(&decisions, json(&serde_json::json!({"blind_digest":"wrong","verdicts":[{"id":1,"judgment":"ok","reason":"核對"}]})).unwrap()).unwrap();
        assert!(blind_reveal(&args).is_err());
        fs::write(&decisions, json(&serde_json::json!({"blind_digest":sheet["digest"],"verdicts":[{"id":1,"judgment":"ok","reason":"核對"}]})).unwrap()).unwrap();
        blind_reveal(&args).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blind_three_outputs_are_stable_with_multiple_routes() {
        let root = std::env::temp_dir().join(format!(
            "blind-multi-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let cues: Vec<Cue> = (1..=4)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 3000,
                end_ms: id as u64 * 3000 + 2000,
                original: format!("Hello {id}"),
                translation: format!("你好{id}。"),
                locked: id == 4,
                ..Default::default()
            })
            .collect();
        let project = Project {
            cues: cues.clone(),
            ..Default::default()
        };
        let rows: Vec<Row> = cues
            .iter()
            .map(|c| Row {
                id: c.id,
                time: time(c),
                grade: "可用".into(),
                original: c.original.clone(),
                translation: c.translation.clone(),
                note: String::new(),
                status: "無候選".into(),
                candidate: String::new(),
                hint: String::new(),
            })
            .collect();
        let mut outcome = subtitle_crew::smart::Outcome::default();
        outcome.counts.total = 3;
        outcome.counts.completed = 3;
        for id in [3, 1, 2] {
            outcome.routes.insert(id, "low".into());
        }
        let smart = root.join("smart.json");
        let proj = root.join("project.json");
        let assessment = root.join("assessment.json");
        fs::write(
            &smart,
            json(&serde_json::json!({"cues":cues,"outcome":outcome})).unwrap(),
        )
        .unwrap();
        fs::write(&proj, json(&project).unwrap()).unwrap();
        fs::write(
            &assessment,
            json(&serde_json::json!({"rows":rows})).unwrap(),
        )
        .unwrap();
        let mut outputs = Vec::new();
        for i in 0..3 {
            let dir = root.join(format!("out{i}"));
            blind_prepare(&[
                smart.to_string_lossy().into(),
                proj.to_string_lossy().into(),
                assessment.to_string_lossy().into(),
                "11".into(),
                dir.to_string_lossy().into(),
            ])
            .unwrap();
            let sheet: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join("blind.json")).unwrap()).unwrap();
            let decisions = root.join(format!("decisions{i}"));
            let result = root.join(format!("reveal{i}"));
            let verdicts: Vec<_> = sheet["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| serde_json::json!({"id":r["id"],"judgment":"ok","reason":"核對"}))
                .collect();
            fs::write(
                &decisions,
                json(&serde_json::json!({"blind_digest":sheet["digest"],"verdicts":verdicts}))
                    .unwrap(),
            )
            .unwrap();
            blind_reveal(&[
                dir.join("private-key.json").to_string_lossy().into(),
                decisions.to_string_lossy().into(),
                result.to_string_lossy().into(),
            ])
            .unwrap();
            outputs.push((
                fs::read(dir.join("blind.json")).unwrap(),
                fs::read(dir.join("private-key.json")).unwrap(),
                fs::read(result).unwrap(),
            ));
        }
        assert_eq!(outputs[0], outputs[1]);
        assert_eq!(outputs[1], outputs[2]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dynamic_objects_sort_without_reordering_struct_fields() {
        let input = r#"{"first":1,"data":{"z":{"b":2,"a":1},"a":0},"last":2}"#;
        let value: Example = serde_json::from_str(input).unwrap();
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            r#"{"first":1,"data":{"a":0,"z":{"a":1,"b":2}},"last":2}"#
        );
    }
}
