//! Reproducible stratified audit; the key must stay separate from the blind sheet.
use crate::{final_review::IndependentRow, model::Cue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub settings_digest: String,
    pub cues: Vec<Cue>,
    pub outcome: crate::smart::Outcome,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlindRow {
    pub id: usize,
    pub time: String,
    pub original: String,
    pub translation: String,
    pub context: Vec<(usize, String, String)>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stratum {
    pub population: usize,
    pub sampled: Vec<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Key {
    pub strata: BTreeMap<String, Stratum>,
    pub flagged: Vec<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Progress {
    pub digest: String,
    pub rows: Vec<BlindRow>,
    pub key: Key,
    pub verdicts: Vec<Verdict>,
    pub revealed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Verdict {
    pub id: usize,
    /// `error`, `ok`, or `uncertain`; uncertainty is never counted as a pass.
    pub judgment: String,
    pub reason: String,
}

fn rank(seed: u64, id: usize) -> Vec<u8> {
    Sha256::digest(format!("{seed}:{id}").as_bytes()).to_vec()
}

pub fn prepare(
    cues: &[Cue],
    routes: &std::collections::HashMap<usize, String>,
    rows: &[IndependentRow],
    prior: Option<&[IndependentRow]>,
    seed: u64,
) -> Result<(Vec<BlindRow>, Key), String> {
    if cues.is_empty()
        || cues.len() != rows.len()
        || routes.len() != cues.iter().filter(|c| !c.locked).count()
    {
        return Err("分流或評讀未完整覆蓋".into());
    }
    if prior.is_some_and(|p| p.len() != cues.len()) {
        return Err("歷史評讀未完整覆蓋".into());
    }
    let mut seen = BTreeSet::new();
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut flagged = Vec::new();
    let mut scene = 0usize;
    let mut scenes = Vec::new();
    for (i, c) in cues.iter().enumerate() {
        if i > 0 && c.start_ms.saturating_sub(cues[i - 1].end_ms) >= 5000 {
            scene += 1;
        }
        scenes.push(scene);
    }
    for (i, (c, row)) in cues.iter().zip(rows).enumerate() {
        let stamp = crate::srt::export(std::slice::from_ref(c), false)
            .lines()
            .nth(1)
            .unwrap_or("")
            .to_owned();
        if !seen.insert(c.id)
            || row.id != c.id
            || row.time != stamp
            || row.original != c.original
            || row.translation.trim().is_empty()
            || (!c.locked
                && !matches!(
                    routes.get(&c.id).map(String::as_str),
                    Some("low" | "medium" | "high")
                ))
            || (c.locked && routes.contains_key(&c.id))
        {
            return Err("分流與評讀的編號、時間或原文不符".into());
        }
        let suspect = matches!(row.grade.as_str(), "需修" | "存疑" | "未驗")
            || matches!(row.status.as_str(), "待確認" | "有候選")
            || !row.candidate.trim().is_empty();
        let historical = if let Some(prior) = prior {
            let p = &prior[i];
            if p.id != c.id
                || p.time != stamp
                || p.original != c.original
                || p.translation.trim().is_empty()
            {
                return Err("歷史評讀與原文或時間不符".into());
            }
            matches!(p.grade.as_str(), "需修" | "存疑" | "未驗")
                || matches!(p.status.as_str(), "待確認" | "有候選")
                || !p.candidate.trim().is_empty()
        } else {
            false
        };
        if c.locked {
            continue;
        }
        if routes[&c.id] == "low" && (suspect || historical) {
            flagged.push(c.id);
        } else if routes[&c.id] == "low" {
            let text = c.original.to_ascii_lowercase();
            let feature = text.chars().any(|ch| ch.is_ascii_digit())
                || text.contains('?')
                || text.contains("n't")
                || text
                    .split(|ch: char| !ch.is_ascii_alphabetic())
                    .any(|word| matches!(word, "not" | "no" | "never"));
            let group = scenes[i] * 5 / (scene + 1);
            groups
                .entry(format!("{group}:{}", u8::from(feature)))
                .or_default()
                .push(c.id);
        }
    }
    let total: usize = groups.values().map(Vec::len).sum();
    let n = total.min(300);
    let mut allocations: BTreeMap<String, usize> = groups
        .iter()
        .map(|(k, v)| (k.clone(), (n * v.len() / total).max(1)))
        .collect();
    while allocations.values().sum::<usize>() > n {
        let k = allocations
            .iter()
            .filter(|(_, a)| **a > 1)
            .max_by_key(|(k, a)| (**a * total).saturating_sub(n * groups[*k].len()))
            .map(|(k, _)| k.clone())
            .ok_or("分層數超過樣本數")?;
        *allocations.get_mut(&k).unwrap() -= 1;
    }
    while allocations.values().sum::<usize>() < n {
        let k = allocations
            .iter()
            .filter(|(k, a)| **a < groups[*k].len())
            .max_by_key(|(k, a)| (n * groups[*k].len()).saturating_sub(**a * total))
            .map(|(k, _)| k.clone())
            .ok_or("抽樣配置失敗")?;
        *allocations.get_mut(&k).unwrap() += 1;
    }
    let mut strata = BTreeMap::new();
    let mut selected: BTreeSet<_> = flagged.iter().copied().collect();
    for (k, mut ids) in groups {
        let population = ids.len();
        ids.sort_by_key(|id| (rank(seed, *id), *id));
        ids.truncate(allocations[&k]);
        selected.extend(ids.iter().copied());
        strata.insert(
            k,
            Stratum {
                population,
                sampled: ids,
            },
        );
    }
    let mut blind: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| selected.contains(&r.id))
        .map(|(i, r)| BlindRow {
            id: r.id,
            time: r.time.clone(),
            original: r.original.clone(),
            translation: r.translation.clone(),
            context: rows[i.saturating_sub(2)..(i + 3).min(rows.len())]
                .iter()
                .filter(|x| x.id != r.id)
                .map(|x| (x.id, x.original.clone(), x.translation.clone()))
                .collect(),
        })
        .collect();
    blind.sort_by_key(|r| (rank(seed.wrapping_add(1), r.id), r.id));
    Ok((blind, Key { strata, flagged }))
}

pub fn estimate(key: &Key, verdicts: &[Verdict]) -> Result<Option<f64>, String> {
    let mut by_id = BTreeMap::new();
    for v in verdicts {
        if !matches!(v.judgment.as_str(), "error" | "ok" | "uncertain")
            || v.reason.trim().is_empty()
            || by_id.insert(v.id, v).is_some()
        {
            return Err("判定無效或重複".into());
        }
    }
    let required: BTreeSet<_> = key
        .flagged
        .iter()
        .copied()
        .chain(key.strata.values().flat_map(|s| s.sampled.iter().copied()))
        .collect();
    if by_id.keys().copied().collect::<BTreeSet<_>>() != required {
        return Err("須先完成所有盲審判定".into());
    }
    let total: usize = key.strata.values().map(|s| s.population).sum();
    if total == 0 {
        return Ok(None);
    }
    let mut estimate = 0.0;
    for s in key.strata.values() {
        if s.sampled.is_empty() || s.sampled.len() > s.population {
            return Err("抽樣有未定判定，無法估計錯誤率".into());
        }
        if s.sampled.iter().any(|id| by_id[id].judgment == "uncertain") {
            return Ok(None);
        }
        let errors = s
            .sampled
            .iter()
            .filter(|id| by_id[id].judgment == "error")
            .count();
        estimate += s.population as f64 / total as f64 * errors as f64 / s.sampled.len() as f64;
    }
    Ok(Some(estimate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn data() -> (Vec<Cue>, Vec<IndependentRow>, HashMap<usize, String>) {
        let cues: Vec<_> = (1..=420)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 1000,
                end_ms: id as u64 * 1000 + 500,
                original: format!("{}?", id),
                translation: format!("譯{id}"),
                locked: false,
                version: 0,
            })
            .collect();
        let rows = cues
            .iter()
            .map(|c| IndependentRow {
                id: c.id,
                time: crate::srt::export(std::slice::from_ref(c), false)
                    .lines()
                    .nth(1)
                    .unwrap()
                    .into(),
                grade: if c.id == 1 { "存疑" } else { "可用" }.into(),
                original: c.original.clone(),
                translation: c.translation.clone(),
                note: "模型理由".into(),
                status: "無候選".into(),
                candidate: String::new(),
                hint: String::new(),
            })
            .collect();
        let routes = cues.iter().map(|c| (c.id, "low".to_owned())).collect();
        (cues, rows, routes)
    }
    #[test]
    fn deterministic_blind_and_weighted_estimate() {
        let (cues, rows, routes) = data();
        let (blind, key) = prepare(&cues, &routes, &rows, None, 42).unwrap();
        assert_eq!(blind.len(), 301);
        assert_eq!(
            serde_json::to_vec(&blind).unwrap(),
            serde_json::to_vec(&prepare(&cues, &routes, &rows, None, 42).unwrap().0).unwrap()
        );
        assert!(!serde_json::to_string(&blind).unwrap().contains("模型理由"));
        let mut decisions: Vec<_> = blind
            .iter()
            .map(|r| Verdict {
                id: r.id,
                judgment: "ok".into(),
                reason: "核對".into(),
            })
            .collect();
        assert_eq!(estimate(&key, &decisions).unwrap(), Some(0.0));
        decisions[0].judgment = "uncertain".into();
        if key
            .strata
            .values()
            .any(|s| s.sampled.contains(&decisions[0].id))
        {
            assert_eq!(estimate(&key, &decisions).unwrap(), None);
        }
        decisions.pop();
        assert!(estimate(&key, &decisions).is_err());
    }
    #[test]
    fn historical_suspicion_and_non_low_are_kept_separate() {
        let (cues, rows, mut routes) = data();
        let mut prior = rows.clone();
        prior[1].grade = "需修".into();
        routes.insert(1, "high".into());
        let (blind, key) = prepare(&cues, &routes, &rows, Some(&prior), 7).unwrap();
        assert_eq!(key.flagged, vec![2]);
        assert!(blind.iter().all(|r| r.id != 1));
        assert!(blind.iter().any(|r| r.id == 2));
        prior[1].time = "錯誤".into();
        assert!(prepare(&cues, &routes, &rows, Some(&prior), 7).is_err());
    }
    #[test]
    fn weights_each_stratum_by_its_population() {
        let key = Key {
            flagged: vec![],
            strata: BTreeMap::from([
                (
                    "a".into(),
                    Stratum {
                        population: 90,
                        sampled: vec![1, 2],
                    },
                ),
                (
                    "b".into(),
                    Stratum {
                        population: 10,
                        sampled: vec![3, 4],
                    },
                ),
            ]),
        };
        let decisions = vec![
            Verdict {
                id: 1,
                judgment: "error".into(),
                reason: "核對".into(),
            },
            Verdict {
                id: 2,
                judgment: "ok".into(),
                reason: "核對".into(),
            },
            Verdict {
                id: 3,
                judgment: "ok".into(),
                reason: "核對".into(),
            },
            Verdict {
                id: 4,
                judgment: "ok".into(),
                reason: "核對".into(),
            },
        ];
        assert!((estimate(&key, &decisions).unwrap().unwrap() - 0.45).abs() < 1e-10);
    }
    #[test]
    fn locked_cues_remain_context_without_becoming_targets() {
        let (mut cues, rows, mut routes) = data();
        cues[1].locked = true;
        routes.remove(&cues[1].id);
        let (blind, _) = prepare(&cues, &routes, &rows, None, 42).unwrap();
        assert!(blind.iter().all(|r| r.id != cues[1].id));
        assert!(blind
            .iter()
            .any(|r| r.context.iter().any(|(id, _, _)| *id == cues[1].id)));
        routes.insert(cues[1].id, "low".into());
        assert!(prepare(&cues, &routes, &rows, None, 42).is_err());
    }
    #[test]
    fn small_population_is_a_census() {
        let (mut cues, mut rows, mut routes) = data();
        cues.truncate(10);
        rows.truncate(10);
        routes.retain(|id, _| *id <= 10);
        let (blind, key) = prepare(&cues, &routes, &rows, None, 7).unwrap();
        assert_eq!(blind.len(), 10);
        assert_eq!(
            key.strata.values().map(|s| s.sampled.len()).sum::<usize>(),
            9
        );
    }
    #[test]
    fn rejects_missing_routes_and_mismatched_source() {
        let (cues, mut rows, mut routes) = data();
        routes.remove(&1);
        assert!(prepare(&cues, &routes, &rows, None, 42).is_err());
        routes.insert(1, "low".into());
        rows[0].original = "不同".into();
        assert!(prepare(&cues, &routes, &rows, None, 42).is_err());
    }
}
