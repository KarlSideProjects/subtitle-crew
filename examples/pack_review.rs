use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use subtitle_crew::{
    engine,
    final_review::{self, IndependentRow as Row},
    model::Project,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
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
fn parse_fps(value: &str) -> Result<(u32, u32)> {
    let (n, d) = value.split_once('/').ok_or("影格率須為分子/分母")?;
    let (n, d): (u32, u32) = (n.parse()?, d.parse()?);
    if n == 0 || d == 0 {
        return Err("影格率須大於零".into());
    }
    Ok((n, d))
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    if args.len() != 6 {
        return Err(
            "pack_review PROJECT.json ASSESSMENT.json PRIOR.json FPS_NUM/DEN NEW_PROJECT.json"
                .into(),
        );
    }
    let fps = parse_fps(&args[4])?;
    let mut project = engine::load(Path::new(&args[1]))?;
    let base = project.original_baseline.as_ref().ok_or("缺少原始時間軸")?;
    let rows = read_rows(&args[2], &project, false)?;
    let prior = read_rows(&args[3], &project, true)?;
    let snapshot = project
        .smart_audit_snapshot
        .as_ref()
        .ok_or("缺少智慧審校快照")?;
    if snapshot.settings_digest
        != final_review::fingerprint(&serde_json::to_vec(&project.settings)?)
        || serde_json::to_value(&snapshot.cues)? != serde_json::to_value(&project.cues)?
        || snapshot.outcome.counts.failed != 0
        || snapshot.outcome.counts.completed != project.cues.len()
        || snapshot.outcome.counts.total != project.cues.len()
        || snapshot.outcome.routes.len() != project.cues.len()
    {
        return Err("智慧審校快照不完整或已過期".into());
    }
    if project.blind_audit_progress.is_some() || project.final_review_progress.is_some() {
        return Err("專案已有審查進度，請保留原檔".into());
    }
    final_review::assess_independent(base, &project, Some(fps), &rows)?;
    subtitle_crew::blind_audit::prepare(
        &snapshot.cues,
        &snapshot.outcome.routes,
        &rows,
        Some(&prior),
        11,
    )?;
    project.independent_review = Some(rows);
    project.prior_independent_review = Some(prior);
    project.video_fps = Some(fps);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&args[5])?;
    file.write_all(&serde_json::to_vec_pretty(&project)?)?;
    file.sync_all()?;
    println!("已建立待盲審工作檔");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fps_must_be_positive_fraction() {
        assert_eq!(parse_fps("24000/1001").unwrap(), (24000, 1001));
        for bad in ["24", "0/1", "24/0", "-1/1", "1/2/3"] {
            assert!(parse_fps(bad).is_err());
        }
    }
    #[test]
    fn prior_ungraded_is_accepted_only_for_prior() {
        let path = std::env::temp_dir().join(format!("pack-prior-{}.json", std::process::id()));
        let row = serde_json::json!({"rows":[[1,"00:00:00,000 --> 00:00:01,000","未標","Hello","你好","","無候選","",""]]});
        fs::write(&path, serde_json::to_vec(&row).unwrap()).unwrap();
        assert!(read_rows(path.to_str().unwrap(), &Project::default(), true).is_ok());
        assert!(read_rows(path.to_str().unwrap(), &Project::default(), false).is_err());
        fs::remove_file(path).unwrap();
    }
}
