use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use subtitle_crew::engine::{self, TranslationConfig, TranslationEvent};
use subtitle_crew::model::{Cue, Mode, Project};

fn config(endpoint: String) -> TranslationConfig {
    TranslationConfig {
        endpoint,
        model: "mock".into(),
        key: String::new(),
        terms: vec![],
        characters: vec![],
        summary: String::new(),
        instructions: String::new(),
        max_batch_chars: 10000,
        max_output_tokens: 1000,
        review_endpoint: String::new(),
        review_model: String::new(),
        review_key: String::new(),
        manual_review: BTreeSet::new(),
        limits: Default::default(),
    }
}

fn finish(events: &mpsc::Receiver<TranslationEvent>) -> Vec<TranslationEvent> {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut result = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let event = events
            .recv_timeout(remaining)
            .expect("等待完成事件逾時或中斷");
        let finished = matches!(event, TranslationEvent::Finished);
        result.push(event);
        if finished {
            return result;
        }
    }
}

#[test]
fn resume_work_conservation_2500() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let (requests_tx, requests_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let mut requests = Vec::new();
        while std::time::Instant::now() < deadline {
            let (mut stream, _) = match listener.accept() {
                Ok(value) => value,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if stop_rx.try_recv().is_ok() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut data = Vec::new();
            let mut buf = [0; 4096];
            let end = loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0);
                data.extend_from_slice(&buf[..n]);
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&data[..end]);
                    let length: usize = headers
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length: ")
                                .and_then(|n| n.parse().ok())
                        })
                        .unwrap();
                    if data.len() >= end + 4 + length {
                        break end + 4;
                    }
                }
            };
            let body: serde_json::Value = serde_json::from_slice(&data[end..]).unwrap();
            let prompt = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["content"].as_str())
                .collect::<String>();
            let target = prompt.rsplit_once("Subtitles: ").unwrap().1;
            let rows: Vec<serde_json::Value> = serde_json::from_str(target).unwrap();
            let ids: Vec<usize> = rows
                .iter()
                .map(|row| {
                    row["text"]
                        .as_str()
                        .unwrap()
                        .strip_prefix("source-")
                        .unwrap()
                        .parse()
                        .unwrap()
                })
                .collect();
            let response: Vec<_> = rows
                .iter()
                .map(|row| serde_json::json!({"index":row["index"],"translation":"譯文"}))
                .collect();
            requests.push(ids);
            let body = serde_json::json!({"choices":[{"message":{"content":serde_json::to_string(&response).unwrap()}}]}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
        requests_tx.send(requests).unwrap();
    });
    let mut project = Project::default();
    let missing = [2, 40, 500, 1200, 1800, 2450, 2500];
    project.cues = (1..=2500)
        .map(|id| Cue {
            id,
            start_ms: id as u64 * 1000,
            end_ms: id as u64 * 1000 + 500,
            original: format!("source-{id}"),
            translation: if !missing.contains(&id) {
                "已完成".into()
            } else if id == 2 {
                "  ".into()
            } else {
                String::new()
            },
            locked: id == 1 || id == 501,
            ..Default::default()
        })
        .collect();
    project.glossary.complete = true;
    project.glossary.pending = (0..379)
        .map(|id| subtitle_crew::qa::Term {
            source: format!("term{id}"),
            preferred: "詞".into(),
            aliases: vec![],
            forbidden: vec![],
        })
        .collect();
    project
        .review_session
        .units
        .push(subtitle_crew::qa::session::UnitResult {
            ids: (1..=188).collect(),
            prompt: String::new(),
            model: String::new(),
            succeeded: true,
            audit: vec![],
            pending: (1..=188).collect(),
            suggestions: vec![],
        });
    let project = Arc::new(Mutex::new(project));
    let cfg = config(format!("http://{address}/chat/completions"));
    let job = engine::start_translation_only(project.clone(), cfg.clone(), Mode::Quick);
    let events = finish(&job.events);
    assert!(events
        .iter()
        .any(|e| matches!(e, TranslationEvent::Finished)));
    assert!(!events
        .iter()
        .any(|e| matches!(e, TranslationEvent::Failed(..))));
    let p = project.lock().unwrap();
    assert_eq!(
        p.cues
            .iter()
            .filter(|c| c.translation.trim().is_empty())
            .count(),
        0
    );
    assert_eq!(p.cues[0].translation, "已完成");
    assert_eq!(p.glossary.pending.len(), 379);
    assert_eq!(p.review_session.units[0].pending.len(), 188);
    drop(p);
    let retry = engine::start_translation_only(project.clone(), cfg, Mode::Quick);
    let events = finish(&retry.events);
    assert!(events
        .iter()
        .any(|e| matches!(e, TranslationEvent::Finished)));
    assert!(!events
        .iter()
        .any(|e| matches!(e, TranslationEvent::Failed(..))));
    stop_tx.send(()).unwrap();
    let requests = requests_rx.recv_timeout(Duration::from_secs(20)).unwrap();
    server.join().unwrap();
    let mut ids: Vec<_> = requests.into_iter().flatten().collect();
    ids.sort_unstable();
    assert_eq!(ids, missing);
}

#[test]
fn cancellation_keeps_manual_edit_and_stops_dispatch() {
    use std::sync::atomic::Ordering;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (arrived_tx, arrived_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut data = Vec::new();
        let mut buf = [0; 4096];
        loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0);
            data.extend_from_slice(&buf[..n]);
            if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..end]);
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|n| n.parse().ok())
                    })
                    .unwrap();
                if data.len() >= end + 4 + length {
                    break;
                }
            }
        }
        arrived_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let body = serde_json::json!({"choices":[{"message":{"content":"[{\"index\":0,\"translation\":\"晚到譯文\"}]"}}]}).to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        listener.set_nonblocking(true).unwrap();
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
    });
    let project = Arc::new(Mutex::new(Project {
        cues: (1..=3)
            .map(|id| Cue {
                id,
                start_ms: id as u64 * 1000,
                end_ms: id as u64 * 1000 + 500,
                original: format!("source-{id}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }));
    let mut cfg = config(format!("http://{address}/chat/completions"));
    cfg.max_batch_chars = 1;
    let job = engine::start_translation_only(project.clone(), cfg, Mode::Quick);
    arrived_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(engine::apply_translation(
        &mut project.lock().unwrap(),
        1,
        0,
        "人工修改".into()
    ));
    job.cancel.store(true, Ordering::SeqCst);
    release_tx.send(()).unwrap();
    loop {
        let event = job
            .events
            .recv_timeout(Duration::from_secs(5))
            .expect("等待完成事件逾時或中斷");
        if matches!(event, TranslationEvent::Finished) {
            break;
        }
    }
    done_tx.send(()).unwrap();
    server.join().unwrap();
    let p = project.lock().unwrap();
    assert_eq!(p.cues[0].translation, "人工修改");
    assert!(p.cues[1..].iter().all(|cue| cue.translation.is_empty()));
}
