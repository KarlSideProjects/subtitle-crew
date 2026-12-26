use subtitle_crew::{final_review::critic::evaluate, model::Cue};
fn cue(id: usize) -> Cue {
    Cue {
        id,
        start_ms: (id as u64) * 2000,
        end_ms: (id as u64) * 2000 + 1000,
        original: "Do not go".into(),
        translation: "不要走".into(),
        ..Default::default()
    }
}
#[test]
fn validates_coverage_and_retries_fabricated_quotes() {
    let cues = vec![cue(1), cue(2)];
    let mut calls = 0;
    let rows = evaluate(&cues, |_| { calls += 1; Ok(if calls == 1 { r#"{"covered":[1,2],"issues":[{"id":1,"category":"negation","source_quote":"假的","target_quote":"不要","note":"疑點"}]}"# } else { r#"{"covered":[1],"issues":[{"id":1,"category":"negation","source_quote":"not","target_quote":"不要","note":"疑點"}]}"# }.into()) }).unwrap();
    assert_eq!(calls, 2);
    assert_eq!(rows[0].grade, "未驗");
    assert!(rows[0].note.contains("假的"));
    assert!(rows[0].note.contains("疑點"));
    assert_eq!(rows[1].grade, "可用");
    assert_eq!(rows[0].translation, cues[0].translation);
    let mut attempts = 0;
    let rows = evaluate(&cues, |_| {
        attempts += 1;
        Ok(r#"{"covered":[1,1],"issues":[]}"#.into())
    })
    .unwrap();
    assert!(rows.iter().all(|r| r.grade == "未驗"));
    assert_eq!(attempts, 9);
}
#[test]
fn batches_all_targets_without_writing_cues() {
    let cues: Vec<_> = (1..=21).map(cue).collect();
    let mut calls = 0;
    let rows = evaluate(&cues, |_| {
        calls += 1;
        let ids: Vec<_> = if calls == 1 {
            (1..=20).collect()
        } else {
            vec![21]
        };
        Ok(serde_json::json!({"covered":ids,"issues":[]}).to_string())
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(rows.len(), 21);
    assert_eq!(rows[20].original, cues[20].original);
}
#[test]
fn only_validated_batches_are_cached_and_rechecked() {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use subtitle_crew::final_review::critic::evaluate_cached;
    let cache = RefCell::new(HashMap::<String, String>::new());
    let mut calls = 0;
    let run = |calls: &mut usize| {
        evaluate_cached(
            &[cue(1)],
            |key| Ok(cache.borrow().get(key).cloned()),
            |key, value| {
                cache.borrow_mut().insert(key.into(), value.into());
                Ok(())
            },
            |_| {
                *calls += 1;
                Ok(r#"{"covered":[1],"issues":[]}"#.into())
            },
        )
    };
    run(&mut calls).unwrap();
    run(&mut calls).unwrap();
    assert_eq!(calls, 1);
    for value in cache.borrow_mut().values_mut() {
        *value = "invalid".into();
    }
    run(&mut calls).unwrap();
    assert_eq!(calls, 2);
}
#[test]
fn accepts_only_complete_fenced_json() {
    let good = "```json\n{\"covered\":[1],\"issues\":[]}\n```";
    assert!(evaluate(&[cue(1)], |_| Ok(good.into())).is_ok());
    assert_eq!(
        evaluate(&[cue(1)], |_| Ok(format!("{good} extra"))).unwrap()[0].grade,
        "未驗"
    );
    assert_eq!(
        evaluate(&[cue(1)], |_| Ok(format!("prefix {good}"))).unwrap()[0].grade,
        "未驗"
    );
}
#[test]
fn mixed_evidence_retries_only_bad_id_and_keeps_valid_findings() {
    let cues = vec![cue(1), cue(2)];
    let mut calls = 0;
    let rows=evaluate(&cues, |prompt| { calls+=1; if calls==1 { Ok(r#"{"covered":[1,2],"issues":[{"id":1,"category":"meaning","source_quote":"Do","target_quote":"走","note":"保留"},{"id":2,"category":"meaning","source_quote":"捏造","target_quote":"走","note":"無效"}]}"#.into()) } else { assert!(prompt.contains("Do not go")); Ok(r#"{"covered":[2],"issues":[]}"#.into()) } }).unwrap();
    assert_eq!(calls, 2);
    assert_eq!(rows[0].grade, "存疑");
    assert!(rows[0].note.contains("保留"));
    assert_eq!(rows[1].grade, "未驗");
    assert!(rows[1].note.contains("捏造"));
}
#[test]
fn network_failure_stops_immediately() {
    let mut calls = 0;
    assert!(evaluate(&[cue(1), cue(2)], |_| {
        calls += 1;
        Err("network".into())
    })
    .is_err());
    assert_eq!(calls, 1);
}
#[test]
fn mixed_partial_cache_survives_interruption() {
    use std::{cell::RefCell, collections::HashMap};
    use subtitle_crew::final_review::critic::evaluate_cached;
    let cache = RefCell::new(HashMap::<String, String>::new());
    let cues = [cue(1), cue(2)];
    let mut calls = 0;
    let run = |calls: &mut usize, fail: bool| {
        evaluate_cached(
            &cues,
            |k| Ok(cache.borrow().get(k).cloned()),
            |k, v| {
                cache.borrow_mut().insert(k.into(), v.into());
                Ok(())
            },
            |_| {
                *calls += 1;
                if *calls == 1 {
                    Ok(r#"{"covered":[1,2],"issues":[{"id":2,"category":"meaning","source_quote":"假的","target_quote":"走","note":"疑點"}]}"#.into())
                } else if fail {
                    Err("offline".into())
                } else {
                    Ok(r#"{"covered":[2],"issues":[]}"#.into())
                }
            },
        )
    };
    assert!(run(&mut calls, true).is_err());
    let before = calls;
    let rows = run(&mut calls, false).unwrap();
    assert_eq!(calls - before, 1);
    assert_eq!(rows[0].grade, "可用");
    assert_eq!(rows[1].grade, "未驗");
    assert!(rows[1].note.contains("假的"));
}
#[test]
fn accepts_long_and_multiline_quotes_but_rejects_empty_or_fabricated() {
    let mut c = cue(1);
    c.original = "一二三四五六七八九十\n下一行".into();
    c.translation = "甲乙丙丁戊己庚辛壬癸\n第二行".into();
    let response = |source: &str, target: &str| {
        serde_json::json!({"covered":[1],"issues":[{"id":1,"category":"meaning","source_quote":source,"target_quote":target,"note":"疑點"}]}).to_string()
    };
    let good = response(&c.original, &c.translation);
    assert_eq!(
        evaluate(&[c.clone()], |_| Ok(good.clone())).unwrap()[0].grade,
        "存疑"
    );
    for bad in [
        response("不存在", "甲"),
        response(" ", "甲"),
        response("一", " "),
    ] {
        assert_eq!(
            evaluate(&[c.clone()], |_| Ok(bad.clone())).unwrap()[0].grade,
            "未驗"
        );
    }
}
#[test]
fn split_cache_replays_without_network() {
    use std::{cell::RefCell, collections::HashMap};
    use subtitle_crew::final_review::critic::evaluate_cached;
    let cache = RefCell::new(HashMap::<String, String>::new());
    let cues = [cue(1), cue(2)];
    let mut calls = 0;
    let run = |calls: &mut usize| {
        evaluate_cached(
            &cues,
            |k| Ok(cache.borrow().get(k).cloned()),
            |k, v| {
                cache.borrow_mut().insert(k.into(), v.into());
                Ok(())
            },
            |prompt| {
                *calls += 1;
                if *calls <= 3 {
                    Ok("invalid".into())
                } else {
                    let id = if prompt.contains("目標：[1]") {
                        1
                    } else {
                        2
                    };
                    Ok(serde_json::json!({"covered":[id],"issues":[]}).to_string())
                }
            },
        )
    };
    let first = run(&mut calls).unwrap();
    assert_eq!(calls, 5);
    let second = run(&mut calls).unwrap();
    assert_eq!(calls, 5);
    assert_eq!(
        first.iter().map(|r| &r.grade).collect::<Vec<_>>(),
        second.iter().map(|r| &r.grade).collect::<Vec<_>>()
    );
}
#[test]
fn retains_valid_evidence_after_invalid_retry() {
    let mut calls = 0;
    let rows=evaluate(&[cue(1)], |_| {calls+=1; Ok(if calls==1 {r#"{"covered":[1],"issues":[{"id":1,"category":"negation","source_quote":"not","target_quote":"不要","note":"反轉"},{"id":1,"category":"meaning","source_quote":"假的","target_quote":"走","note":"無效"}]}"#} else {r#"{"covered":[1],"issues":[]}"#}.into())}).unwrap();
    assert_eq!(rows[0].grade, "未驗");
    assert!(rows[0].note.contains("反轉"));
    assert!(rows[0].note.contains("假的"));
}
#[test]
fn final_single_retry_uses_focused_prompt_and_can_succeed() {
    let mut prompts = Vec::new();
    let rows = evaluate(&[cue(1)], |prompt| {
        prompts.push(prompt.to_owned());
        Ok(if prompts.len() < 3 {
            "invalid"
        } else {
            r#"{"covered":[1],"issues":[]}"#
        }
        .into())
    })
    .unwrap();
    assert_eq!(prompts.len(), 3);
    assert_eq!(prompts[0], prompts[1]);
    assert_ne!(prompts[1], prompts[2]);
    assert!(prompts[2].contains("最後重試"));
    assert_eq!(rows[0].grade, "可用");
    let rows = evaluate(&[cue(1)], |_| Ok("invalid".into())).unwrap();
    assert_eq!(rows[0].grade, "未驗");
}
