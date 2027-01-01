//! 優先抽查：用獨立評讀再讀一遍沒有疑點的句子。結果只供選看，不進必看清單，也不擋匯出。
use crate::{final_review, model::Cue, qa};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 一次送出的字幕範圍。
const WINDOW: usize = 20;

/// 前後各附幾句。數字取自同題評分，Q4 附 3 句最準，其餘照 IQ3 的最佳設定。
pub fn context_for(model: &str) -> usize {
    if model.to_ascii_lowercase().contains("q4_k") {
        3
    } else {
        6
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Clear,
    /// 模型的回覆不能採信，不可算成沒問題。
    Unread,
    Doubt(Vec<Doubt>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doubt {
    pub category: String,
    pub note: String,
}

impl Doubt {
    pub fn label(&self) -> &'static str {
        match self.category.as_str() {
            "negation" => "否定可能相反",
            "number" => "數字可能不符",
            "person" => "人物可能弄錯",
            "omission" => "可能漏譯",
            "term" => "名詞可能不符",
            "ambiguity" => "意思不夠明確",
            _ => "語意可能有誤",
        }
    }

    /// 理由只談語氣或用詞風格。
    // shortcut: 靠理由的用字判斷，只決定排在哪裡，若評讀改回傳語氣類別就改用那個類別。
    fn is_tone(&self) -> bool {
        let says = |words: &[&str]| words.iter().any(|word| self.note.contains(word));
        ["meaning", "ambiguity", "term"].contains(&self.category.as_str())
            && says(&["語氣", "口語", "語域", "語感"])
            && !says(&["相反", "方向", "矛盾", "不通", "偏離", "漏", "遺失", "未譯"])
    }
}

/// 每個理由都只談語氣才算，夾帶其他問題就照常列出。
pub fn only_tone(doubts: &[Doubt]) -> bool {
    !doubts.is_empty() && doubts.iter().all(Doubt::is_tone)
}

/// 只對當時讀過的文字有效，改過字就不算讀過。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    text: String,
    verdict: Verdict,
}

pub type Checks = BTreeMap<usize, Check>;

fn text_key(cue: &Cue) -> String {
    final_review::fingerprint(format!("{}\0{}", cue.original, cue.translation).as_bytes())[..16]
        .to_owned()
}

pub fn verdict<'a>(checks: &'a Checks, cue: &Cue) -> Option<&'a Verdict> {
    checks
        .get(&cue.id)
        .filter(|check| check.text == text_key(cue))
        .map(|check| &check.verdict)
}

/// 能不能送去讀。缺譯或時間無效的句子另有檢查。
pub fn readable(cue: &Cue) -> bool {
    cue.id != 0
        && !cue.original.trim().is_empty()
        && !cue.translation.trim().is_empty()
        && cue.end_ms > cue.start_ms
}

#[derive(Debug)]
pub struct Batch {
    pub targets: Vec<Cue>,
    context: Vec<Cue>,
}

/// 依片中順序取下一批，`wanted` 決定哪些句子要讀。
pub fn next_batch(
    rendered: &[Cue],
    checks: &Checks,
    context: usize,
    wanted: impl Fn(usize) -> bool,
) -> Option<Batch> {
    let open = |index: &usize| {
        wanted(*index)
            && readable(&rendered[*index])
            && verdict(checks, &rendered[*index]).is_none()
    };
    let first = (0..rendered.len()).find(open)?;
    let end = (first + WINDOW).min(rendered.len());
    Some(Batch {
        targets: (first..end)
            .filter(open)
            .map(|i| rendered[i].clone())
            .collect(),
        context: rendered[first.saturating_sub(context)..(end + context).min(rendered.len())]
            .to_vec(),
    })
}

/// 把評讀的說明拆回類別與理由，已被反證或引文不符的不算。
// shortcut: 靠評讀說明的固定格式拆解，若評讀改回傳結構化問題就改用那份資料。
fn doubts(note: &str) -> Vec<Doubt> {
    let mut found: Vec<Doubt> = Vec::new();
    for part in note.split('；') {
        let Some((category, note)) = part.split_once('：') else {
            continue;
        };
        if ![
            "negation",
            "number",
            "person",
            "omission",
            "meaning",
            "ambiguity",
            "term",
        ]
        .contains(&category)
        {
            continue;
        }
        let doubt = Doubt {
            category: category.into(),
            note: note.into(),
        };
        if !found.contains(&doubt) {
            found.push(doubt);
        }
    }
    found
}

/// 整批請求失敗時改逐句讀。回覆太長而逾時的那批，照原樣重送只會再逾時一次。
/// 連續兩句都失敗才當成服務沒回應。
pub fn read(
    batch: &Batch,
    terms: &[qa::Term],
    mut call: impl FnMut(&str) -> Result<String, String>,
) -> Result<Checks, String> {
    let whole = read_targets(&batch.targets, &batch.context, terms, &mut call);
    if whole.is_ok() || batch.targets.len() == 1 {
        return whole;
    }
    let mut checks = Checks::new();
    let mut failed_before = false;
    for cue in &batch.targets {
        match read_targets(std::slice::from_ref(cue), &batch.context, terms, &mut call) {
            Ok(found) => {
                checks.extend(found);
                failed_before = false;
            }
            Err(error) if failed_before => return Err(error),
            Err(_) => {
                checks.insert(
                    cue.id,
                    Check {
                        text: text_key(cue),
                        verdict: Verdict::Unread,
                    },
                );
                failed_before = true;
            }
        }
    }
    Ok(checks)
}

fn read_targets(
    targets: &[Cue],
    context: &[Cue],
    terms: &[qa::Term],
    call: impl FnMut(&str) -> Result<String, String>,
) -> Result<Checks, String> {
    let rows = final_review::critic::evaluate_targets(targets, context, terms, call)?;
    Ok(targets
        .iter()
        .map(|cue| {
            let verdict = rows
                .iter()
                .find(|row| row.id == cue.id)
                .map_or(Verdict::Unread, |row| {
                    let doubts = doubts(&row.note);
                    match row.grade.as_str() {
                        "可用" => Verdict::Clear,
                        _ if doubts.is_empty() => Verdict::Unread,
                        _ => Verdict::Doubt(doubts),
                    }
                });
            (
                cue.id,
                Check {
                    text: text_key(cue),
                    verdict,
                },
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(count: usize) -> Vec<Cue> {
        (1..=count)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 1000,
                end_ms: id as u64 * 1000 + 900,
                original: format!("Line {id}"),
                translation: format!("第 {id} 句"),
                ..Default::default()
            })
            .collect()
    }

    fn reply(ids: &[usize], issues: serde_json::Value) -> String {
        serde_json::json!({"covered": ids, "issues": issues}).to_string()
    }

    #[test]
    fn reads_every_wanted_cue_once_and_again_after_an_edit() {
        let mut cues = cues(50);
        cues[4].translation.clear();
        let mut checks = Checks::new();
        let wanted = |index: usize| index != 2;
        let mut seen = Vec::new();
        while let Some(batch) = next_batch(&cues, &checks, 6, wanted) {
            assert!(batch.targets.len() <= WINDOW && batch.context.len() <= WINDOW + 2 * 6);
            let ids: Vec<_> = batch.targets.iter().map(|cue| cue.id).collect();
            let found = read(&batch, &[], |_| Ok(reply(&ids, serde_json::json!([])))).unwrap();
            assert!(found.values().all(|check| check.verdict == Verdict::Clear));
            checks.extend(found);
            seen.extend(ids);
        }
        // 必看的第 3 句和缺譯的第 5 句不送。
        assert_eq!(
            seen,
            (1..=50)
                .filter(|id| ![3, 5].contains(id))
                .collect::<Vec<_>>()
        );
        cues[9].translation.push('！');
        assert!(verdict(&checks, &cues[9]).is_none());
        let again = next_batch(&cues, &checks, 6, wanted).unwrap();
        assert_eq!(again.targets.len(), 1);
        assert_eq!(again.targets[0].id, 10);
    }

    #[test]
    fn neighbours_follow_the_model() {
        let mut checks = Checks::new();
        let cues = cues(60);
        let first = next_batch(&cues, &checks, 6, |_| true).unwrap();
        let ids: Vec<_> = first.targets.iter().map(|cue| cue.id).collect();
        checks.extend(read(&first, &[], |_| Ok(reply(&ids, serde_json::json!([])))).unwrap());
        for (model, from, to) in [
            ("qwen4-35b-a3b-gsq-rco-iq3_s", 15, 46),
            ("qwen4-35b-a3b-gsq-rco-Q4_K_S", 18, 43),
            ("other", 15, 46),
        ] {
            let batch = next_batch(&cues, &checks, context_for(model), |_| true).unwrap();
            assert_eq!((batch.targets[0].id, batch.targets.len()), (21, 20));
            let ends = (batch.context[0].id, batch.context.last().unwrap().id);
            assert_eq!(ends, (from, to), "{model}");
        }
    }

    #[test]
    fn only_evidenced_doubts_are_reported_and_bad_replies_are_not_clear() {
        let cues = cues(3);
        let batch = next_batch(&cues, &Checks::new(), 6, |_| true).unwrap();
        let found = read(&batch, &[], |prompt| {
            let good = serde_json::json!([{"id":1,"category":"negation","source_quote":"Line","target_quote":"句","note":"意思相反"}]);
            let bad = serde_json::json!([{"id":2,"category":"meaning","source_quote":"沒有這段","target_quote":"句","note":"亂引"}]);
            Ok(if prompt.contains("目標：[1,2,3]") {
                let all: Vec<_> = [good, bad].iter().flat_map(|v| v.as_array().unwrap().clone()).collect();
                reply(&[1, 2, 3], all.into())
            } else {
                reply(&[2], bad)
            })
        })
        .unwrap();
        assert_eq!(
            found[&1].verdict,
            Verdict::Doubt(vec![Doubt {
                category: "negation".into(),
                note: "意思相反（Line／句）".into()
            }])
        );
        assert_eq!(found[&2].verdict, Verdict::Unread);
        assert_eq!(found[&3].verdict, Verdict::Clear);
        assert!(read(&batch, &[], |_| Err("斷線".into())).is_err());
    }

    #[test]
    fn only_remarks_about_tone_are_set_aside() {
        let doubt = |category: &str, note: &str| Doubt {
            category: category.into(),
            note: note.into(),
        };
        let tone = doubt("meaning", "語氣偏軟，可更口語");
        assert!(only_tone(std::slice::from_ref(&tone)));
        for other in [
            doubt("meaning", "動作者弄錯"),
            doubt("meaning", "條件相反，語氣也不同"),
            doubt("meaning", "語氣詞譯得不通"),
            doubt("omission", "漏了反問語氣"),
            doubt("person", "語氣像對另一人說"),
        ] {
            assert!(!only_tone(std::slice::from_ref(&other)), "{}", other.note);
            assert!(!only_tone(&[tone.clone(), other]));
        }
        assert!(!only_tone(&[]));
    }

    #[test]
    fn a_batch_that_times_out_is_read_one_by_one() {
        let batch = next_batch(&cues(4), &Checks::new(), 6, |_| true).unwrap();
        let target = |prompt: &str| {
            let (_, ids) = prompt.rsplit_once("目標：").unwrap();
            serde_json::from_str::<Vec<usize>>(ids.lines().next().unwrap()).unwrap()
        };
        let fail_on = |stuck: &'static [usize]| {
            move |prompt: &str| {
                let ids = target(prompt);
                if ids.len() > 1 || stuck.contains(&ids[0]) {
                    return Err("逾時".into());
                }
                Ok(reply(&ids, serde_json::json!([])))
            }
        };
        // 每句都有結果才會往下一批走，單獨仍失敗的句子不能算沒問題。
        let found = read(&batch, &[], fail_on(&[1, 3])).unwrap();
        assert_eq!(found.len(), 4);
        for id in [1, 3] {
            assert_eq!(found[&id].verdict, Verdict::Unread);
        }
        for id in [2, 4] {
            assert_eq!(found[&id].verdict, Verdict::Clear);
        }
        // 連續失敗是服務斷線，不能把剩下的句子都記成讀過。
        assert!(read(&batch, &[], fail_on(&[2, 3])).is_err());
    }

    #[test]
    fn disproved_and_rejected_notes_never_become_doubts() {
        let note = "meaning：走錯方向（go／走）；已核實反證，撤除此項（一致）：number：距離（2 km／2公里）；證據不符，未驗（不符）：person：人（a／b）；meaning：走錯方向（go／走）";
        assert_eq!(
            doubts(note),
            [Doubt {
                category: "meaning".into(),
                note: "走錯方向（go／走）".into()
            }]
        );
        assert!(doubts("").is_empty());
    }
}
