//! Persisted smart-review work is reusable only for the same inputs.
use crate::{
    engine::TranslationConfig,
    model::{Cue, Mode},
    smart::Outcome,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    version: u32,
    config: String,
    cues: BTreeMap<usize, String>,
    outcome: Outcome,
    digest: String,
}

fn hash(value: &impl Serialize) -> Option<String> {
    serde_json::to_vec(value)
        .ok()
        .map(|bytes| crate::final_review::fingerprint(&bytes))
}

fn identity(config: &TranslationConfig, mode: Mode) -> Option<String> {
    hash(&(
        "smart-checkpoint-rules-v1",
        [
            crate::smart::GUIDE_COMPARE,
            crate::smart::GUIDE_SINGLE,
            crate::smart::GUIDE_BATCH,
            crate::smart::GUIDE_RETRY,
            crate::smart::GUIDE_FINAL_RISK,
            crate::smart::GUIDE_FINAL_EDIT,
            crate::smart::GUIDE_RISK,
        ],
        (
            &config.endpoint,
            &config.model,
            &config.terms,
            &config.characters,
            &config.summary,
            &config.instructions,
            config.max_batch_chars,
            config.max_output_tokens,
            &config.review_endpoint,
            &config.review_model,
            &config.limits,
            mode,
        ),
    ))
}

fn cue_hashes(cues: &[Cue], config: &TranslationConfig) -> Option<BTreeMap<usize, String>> {
    let checks = crate::smart::precheck_findings(cues, config);
    cues.iter()
        .enumerate()
        .map(|(i, cue)| {
            let context = &cues[i.saturating_sub(1)..(i + 2).min(cues.len())];
            hash(&(context, checks.get(&cue.id))).map(|digest| (cue.id, digest))
        })
        .collect()
}

impl Checkpoint {
    pub fn new(
        cues: &[Cue],
        config: &TranslationConfig,
        mode: Mode,
        outcome: Outcome,
    ) -> Option<Self> {
        let mut saved = Self {
            version: 1,
            config: identity(config, mode)?,
            cues: cue_hashes(cues, config)?,
            outcome,
            digest: String::new(),
        };
        saved.digest = hash(&(&saved.version, &saved.config, &saved.cues, &saved.outcome))?;
        Some(saved)
    }

    pub fn with_outcome(&self, outcome: Outcome) -> Option<Self> {
        let mut saved = self.clone();
        saved.outcome = outcome;
        saved.digest = hash(&(&saved.version, &saved.config, &saved.cues, &saved.outcome))?;
        Some(saved)
    }

    pub fn resume(&self, cues: &[Cue], config: &TranslationConfig, mode: Mode) -> Option<Outcome> {
        if self.version != 1
            || self.config != identity(config, mode)?
            || self.digest != hash(&(&self.version, &self.config, &self.cues, &self.outcome))?
        {
            return None;
        }
        let hashes = cue_hashes(cues, config)?;
        let mut outcome = self.outcome.clone();
        outcome.routes.retain(|id, risk| {
            matches!(risk.as_str(), "low" | "medium" | "high")
                && self
                    .cues
                    .get(id)
                    .is_some_and(|old| hashes.get(id) == Some(old))
                && cues
                    .iter()
                    .any(|c| c.id == *id && !c.locked && !c.translation.trim().is_empty())
        });
        let mut seen = std::collections::HashSet::new();
        let invalid: std::collections::HashSet<_> = outcome
            .proposals
            .iter()
            .filter_map(|p| {
                let valid = seen.insert(p.id)
                    && cues.iter().any(|c| {
                        c.id == p.id
                            && c.version == p.version
                            && c.original == p.original
                            && c.translation == p.old
                    })
                    && crate::qa::guard::validate(
                        cues,
                        p.id,
                        &p.translation,
                        &config.terms,
                        &config.characters,
                    )
                    .is_ok()
                    && crate::qa::v5::speaker_guard(
                        &p.original,
                        &p.old,
                        &p.translation,
                        &config.terms,
                    );
                (!valid).then_some(p.id)
            })
            .collect();
        outcome.routes.retain(|id, _| !invalid.contains(id));
        outcome.proposals.retain(|p| {
            outcome.routes.contains_key(&p.id)
                && cues.iter().any(|c| {
                    c.id == p.id
                        && c.version == p.version
                        && c.original == p.original
                        && c.translation == p.old
                })
        });
        outcome
            .prechecks
            .retain(|id, _| outcome.routes.contains_key(id));
        if outcome.routes.is_empty() {
            return None;
        }
        outcome.counts = Default::default();
        outcome.counts.completed = outcome.routes.len();
        outcome.counts.proposed = outcome.proposals.len();
        Some(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{self, TranslationEvent},
        model::Project,
    };
    use std::{
        collections::BTreeSet,
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    #[test]
    fn changed_context_and_corruption_invalidate_only_affected_routes() {
        let config = TranslationConfig {
            endpoint: "private-endpoint".into(),
            model: "mock".into(),
            key: "key".into(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1000,
            max_output_tokens: 1000,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        };
        let cues: Vec<_> = (1..=5)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 4000,
                end_ms: id as u64 * 4000 + 3000,
                original: format!("Source {id}."),
                translation: format!("譯文{id}。"),
                ..Default::default()
            })
            .collect();
        let mut outcome = Outcome::default();
        for id in 1..=5 {
            outcome.routes.insert(id, "low".into());
        }
        let checkpoint = Checkpoint::new(&cues, &config, Mode::Standard, outcome).unwrap();
        let mut changed = cues.clone();
        changed[0].version += 1;
        let resumed = checkpoint
            .resume(&changed, &config, Mode::Standard)
            .unwrap();
        assert_eq!(
            resumed
                .routes
                .keys()
                .copied()
                .collect::<std::collections::BTreeSet<_>>(),
            [3, 4, 5].into_iter().collect()
        );
        let mut corrupted = checkpoint.clone();
        corrupted.outcome.routes.insert(1, "high".into());
        assert!(corrupted.resume(&cues, &config, Mode::Standard).is_none());
        let mut changed_config = config.clone();
        changed_config.endpoint.push('x');
        assert!(checkpoint
            .resume(&cues, &changed_config, Mode::Standard)
            .is_none());
    }

    #[test]
    fn cancelled_review_persists_multiple_completed_units() {
        check_cancelled_review(0);
        check_cancelled_review(10_000);
    }

    fn check_cancelled_review(token_limit: u64) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for expected in [vec![1, 2, 3], vec![3]] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let n = stream.read(&mut buffer).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let length: usize = header
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.parse().ok())
                            })
                            .unwrap();
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let end = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
                let body: serde_json::Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
                let prompt = body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|m| m["content"].as_str())
                    .collect::<String>();
                let rows = prompt.split_once(crate::smart::GUIDE_RISK).unwrap().1;
                let rows: serde_json::Value = serde_json::Deserializer::from_str(rows)
                    .into_iter()
                    .next()
                    .unwrap()
                    .unwrap();
                let ids: Vec<_> = rows
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["id"].as_u64().unwrap())
                    .collect();
                assert_eq!(ids, expected);
                let risks = ids
                    .iter()
                    .map(|id| serde_json::json!({"id":id,"risk":"low"}))
                    .collect::<Vec<_>>();
                let response = serde_json::json!({"choices":[{"message":{"content":serde_json::to_string(&risks).unwrap()}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}).to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });
        let mut config = TranslationConfig {
            endpoint,
            model: "mock".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1000,
            max_output_tokens: 1024,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        };
        config.limits.run_token_limit = token_limit;
        let mut project = Project {
            cues: (1..=3)
                .map(|id| Cue {
                    id,
                    start_ms: id as u64 * 4000,
                    end_ms: id as u64 * 4000 + 3000,
                    original: format!("Source {id}."),
                    translation: format!("譯文{id}。"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let completed = Mutex::new(Outcome::default());
        let targets = [1, 2, 3].into_iter().collect();
        let result = crate::smart::review_selected_checkpoint(
            &project.cues,
            &targets,
            &config,
            &cancel,
            1,
            |_| {},
            &mut engine::Meter::default(),
            &|part| {
                let mut saved = completed.lock().unwrap();
                saved.routes.extend(part.routes.clone());
                saved.prechecks.extend(part.prechecks.clone());
                saved.proposals.extend(part.proposals.clone());
                if saved.routes.len() == 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert!(result.is_err());
        let outcome = completed.into_inner().unwrap();
        assert_eq!(outcome.routes.len(), 2);
        project.smart_checkpoint = Some(
            serde_json::to_value(
                Checkpoint::new(&project.cues, &config, Mode::Standard, outcome).unwrap(),
            )
            .unwrap(),
        );
        let path = std::env::temp_dir().join(format!("smart-cancel-{}.json", std::process::id()));
        engine::save(&path, &project).unwrap();
        let reopened = engine::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let checkpoint: Checkpoint =
            serde_json::from_value(reopened.smart_checkpoint.clone().unwrap()).unwrap();
        let previous = checkpoint
            .resume(&reopened.cues, &config, Mode::Standard)
            .unwrap();
        let job = engine::start_smart_resume(
            Arc::new(Mutex::new(reopened)),
            config,
            Mode::Standard,
            previous,
        );
        let events: Vec<_> = job.events.iter().collect();
        server.join().unwrap();
        assert!(events.iter().any(|event| matches!(event, TranslationEvent::SmartOutcome(_, result) if result.routes.len() == 3 && result.counts.failed == 0)));
    }

    #[test]
    fn parallel_cancellation_keeps_completed_units() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let server = std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::yield_now();
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                let mut bytes = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&bytes[..end]);
                        let length: usize = header
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.parse().ok())
                            })
                            .unwrap();
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let end = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
                let body: serde_json::Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
                let prompt = body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|m| m["content"].as_str())
                    .collect::<String>();
                let rows = prompt.split_once(crate::smart::GUIDE_RISK).unwrap().1;
                let rows: serde_json::Value = serde_json::Deserializer::from_str(rows)
                    .into_iter()
                    .next()
                    .unwrap()
                    .unwrap();
                let risks: Vec<_> = rows
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| serde_json::json!({"id":row["id"],"risk":"low"}))
                    .collect();
                let response = serde_json::json!({"choices":[{"message":{"content":serde_json::to_string(&risks).unwrap()}}]}).to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });
        let config = TranslationConfig {
            endpoint,
            model: "mock".into(),
            key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1000,
            max_output_tokens: 1024,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: String::new(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        };
        let cues: Vec<_> = (1..=21)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 4000,
                end_ms: id as u64 * 4000 + 3000,
                original: format!("Source {id}."),
                translation: format!("譯文{id}。"),
                ..Default::default()
            })
            .collect();
        let cancel = AtomicBool::new(false);
        let completed = Mutex::new(Outcome::default());
        let targets = (1..=21).collect();
        let result = crate::smart::review_selected_checkpoint(
            &cues,
            &targets,
            &config,
            &cancel,
            2,
            |_| {},
            &mut engine::Meter::default(),
            &|part| {
                let mut saved = completed.lock().unwrap();
                if !cancel.load(Ordering::Relaxed) {
                    saved.routes.extend(part.routes.clone());
                }
                if saved.routes.len() == 2 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        stop.store(true, Ordering::Relaxed);
        server.join().unwrap();
        assert!(result.is_err());
        let saved = completed.into_inner().unwrap();
        assert_eq!(saved.routes.len(), 2);
        let checkpoint = Checkpoint::new(&cues, &config, Mode::Standard, saved).unwrap();
        assert_eq!(
            checkpoint
                .resume(&cues, &config, Mode::Standard)
                .unwrap()
                .routes
                .len(),
            2
        );
    }

    #[test]
    fn resume_after_restart_preserves_completed_work() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let n = stream.read(&mut buffer).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buffer[..n]);
                if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&bytes[..end]);
                    let length: usize = header
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .and_then(|v| v.parse().ok())
                        })
                        .unwrap();
                    if bytes.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let end = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
            let prompt = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["content"].as_str())
                .collect::<String>();
            let rows = prompt.split_once(crate::smart::GUIDE_RISK).unwrap().1;
            let rows: serde_json::Value = serde_json::Deserializer::from_str(rows)
                .into_iter()
                .next()
                .unwrap()
                .unwrap();
            assert_eq!(
                rows.as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["id"].as_u64().unwrap())
                    .collect::<Vec<_>>(),
                vec![2]
            );
            let response = serde_json::json!({"choices":[{"message":{"content":"[{\"id\":2,\"risk\":\"low\"}]"}}]}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
        });
        let config = TranslationConfig {
            endpoint,
            model: "mock".into(),
            key: "secret-key".into(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 1000,
            max_output_tokens: 1024,
            review_endpoint: String::new(),
            review_model: String::new(),
            review_key: "secret-key".into(),
            manual_review: BTreeSet::new(),
            limits: Default::default(),
        };
        let mut project = Project {
            cues: vec![
                Cue {
                    id: 1,
                    end_ms: 3000,
                    original: "Hello.".into(),
                    translation: "你好。".into(),
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    start_ms: 4000,
                    end_ms: 7000,
                    original: "Goodbye.".into(),
                    translation: "再見。".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut outcome = Outcome::default();
        outcome.routes.insert(1, "low".into());
        outcome.counts.completed = 1;
        outcome.counts.failed = 1;
        project.smart_checkpoint = Some(
            serde_json::to_value(
                Checkpoint::new(&project.cues, &config, Mode::Standard, outcome).unwrap(),
            )
            .unwrap(),
        );
        let path =
            std::env::temp_dir().join(format!("smart-checkpoint-{}.json", std::process::id()));
        engine::save(&path, &project).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("secret-key"));
        assert!(!String::from_utf8_lossy(&bytes).contains(&config.endpoint));
        let reopened = engine::load(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let checkpoint: Checkpoint =
            serde_json::from_value(reopened.smart_checkpoint.clone().unwrap()).unwrap();
        let previous = checkpoint
            .resume(&reopened.cues, &config, Mode::Standard)
            .unwrap();
        let job = engine::start_smart_resume(
            Arc::new(Mutex::new(reopened)),
            config,
            Mode::Standard,
            previous,
        );
        let events: Vec<_> = job.events.iter().collect();
        server.join().unwrap();
        assert!(events.iter().any(|event| matches!(event, TranslationEvent::SmartOutcome(_, outcome) if outcome.routes.len() == 2 && outcome.counts.failed == 0)));
    }
}
