use super::*;

pub(super) fn run(
    project: &Arc<Mutex<Project>>,
    config: &TranslationConfig,
    meter: &mut Meter,
    cancel: &AtomicBool,
    events: &Sender<TranslationEvent>,
) -> Result<(), String> {
    let mut width = 12;
    loop {
        let (cues, cursor, round, key) = {
            let p = project.lock().map_err(|_| "專案鎖定失敗")?;
            if p.v11.checkpoint != p.cues.iter().map(|c| (c.id, c.version)).collect::<Vec<_>>() {
                return Err("校訂結果已過期".into());
            }
            (
                p.cues.clone(),
                p.v11.cursor,
                p.v11.round,
                p.v11.identity.clone(),
            )
        };
        if round > 1 || (round == 1 && !config.limits.v11.semantic) {
            return Err("校訂輪次無效".into());
        }
        if cursor >= cues.len() {
            if config.limits.v11.semantic && round == 0 {
                let mut p = project.lock().map_err(|_| "專案鎖定失敗")?;
                p.v11.round = 1;
                p.v11.cursor = 0;
                width = 8;
                continue;
            }
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("已停止".into());
        }
        if round > 0 {
            width = width.min(8);
        }
        let end = (cursor + width).min(cues.len());
        let indices: Vec<_> = (cursor..end).filter(|&i| !cues[i].locked).collect();
        let decisions = if indices.is_empty() {
            Vec::new()
        } else {
            let result = if round == 0 {
                ballots::choose(&cues, &indices, config, meter, cancel, events)
            } else {
                semantic::choose(&cues, &indices, config, meter, cancel, events)
            };
            match result {
                Ok(value) => value,
                Err(_err) if end - cursor > 1 && !cancel.load(Ordering::Relaxed) => {
                    width = (end - cursor).div_ceil(2);
                    continue;
                }
                Err(err) => return Err(err),
            }
        };
        let mut p = project.lock().map_err(|_| "專案鎖定失敗")?;
        if cancel.load(Ordering::Relaxed)
            || identity(&p.cues, config) != key
            || p.cues.len() != cues.len()
            || p.cues.iter().zip(&cues).any(|(a, b)| {
                a.id != b.id
                    || a.version != b.version
                    || a.locked != b.locked
                    || a.translation != b.translation
            })
        {
            return Err("校訂結果已過期或停止".into());
        }
        let expected: std::collections::BTreeSet<_> = indices.iter().map(|&i| cues[i].id).collect();
        let actual: std::collections::BTreeSet<_> = decisions.iter().map(|d| d.id).collect();
        if expected != actual || decisions.len() != expected.len() {
            return Err("校訂決議編號無效".into());
        }
        for index in indices {
            let cue = &cues[index];
            let matches: Vec<_> = decisions.iter().filter(|d| d.id == cue.id).collect();
            let decision = (matches.len() == 1).then(|| matches[0]);
            let candidate = decision.and_then(|d| d.chosen.as_deref());
            let keep = candidate.is_some_and(|text| text == cue.translation);
            let neighbors_safe = neighbors_unchanged(&p.cues, &cues, index);
            let quoted_lost =
                candidate.is_some_and(|text| quoted_reference_lost(&p.cues, index, text));
            let safe = candidate.is_some_and(|text| {
                !text.trim().is_empty()
                    && !text.chars().any(|c| c.is_control() && c != '\n')
                    && text.chars().count()
                        <= cue
                            .translation
                            .chars()
                            .count()
                            .saturating_mul(4)
                            .saturating_add(80)
                    && !unsupported_name(cue, text, config)
                    && !lost_acronym(cue, text, config)
                    && crate::qa::v10::safe_change(cue, text)
                    && crate::glossary::missing(&cue.original, text, &config.terms).is_empty()
                    && crate::qa::guard::validate(
                        &cues,
                        cue.id,
                        text,
                        &config.terms,
                        &config.characters,
                    )
                    .is_ok()
                    && neighbors_safe
                    && !quoted_lost
                    && !repeated_neighbor(&p.cues, index, text)
                    && !repeated_split_phrase(&p.cues, index, text)
            });
            let applied = safe
                && !keep
                && engine::apply_translation(
                    &mut p,
                    cue.id,
                    cue.version,
                    candidate.unwrap_or_default().to_owned(),
                );
            if applied {
                p.v11.applied += 1;
                if let Some(updated) = p.cues.iter().find(|c| c.id == cue.id) {
                    let _sent = events.send(TranslationEvent::V11Applied(updated.clone()));
                }
            } else if !keep {
                p.v11.deferred_pending.push(cue.id);
            }
            p.v11.records.push(Record {
                id: cue.id,
                original: cue.translation.clone(),
                proposed: candidate.unwrap_or_default().to_owned(),
                outcome: if applied {
                    "採用"
                } else if keep {
                    "保留原譯"
                } else {
                    "待確認"
                }
                .into(),
                reason: if !applied && !keep && candidate.is_some() {
                    if quoted_lost {
                        "前句引文遺失"
                    } else if neighbors_safe {
                        "未通過安全檢查"
                    } else {
                        "相鄰字幕已變動"
                    }
                    .into()
                } else {
                    decision.map(|d| d.reason.clone()).unwrap_or_default()
                },
                votes: decision.map(|d| d.votes.clone()).unwrap_or_default(),
            });
        }
        p.v11.cursor = end;
        p.v11.checkpoint = p.cues.iter().map(|c| (c.id, c.version)).collect();
        let _sent = events.send(TranslationEvent::Flow {
            label: "全片校訂",
            done: end,
            total: cues.len(),
            review: true,
        });
        width = if round == 0 { 12 } else { 8 };
    }
    Ok(())
}
