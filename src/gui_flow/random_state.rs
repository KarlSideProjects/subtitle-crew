use super::*;
use engine::{TranslationConfig, TranslationEvent};
use proptest::prelude::*;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::thread;
use subtitle_crew::{final_review, glossary};

fn film(name: &str, start: u64) -> Project {
    let cues = srt::parse(&format!(
        "1\n{} --> {}\nHello {name}\n",
        srt::format_time(start),
        srt::format_time(start + 3000)
    ))
    .unwrap();
    Project {
        original_baseline: Some(cues.clone()),
        cues,
        video_path: Some(format!("{name}.mkv")),
        video_track: Some(1),
        ..Default::default()
    }
}

proptest! {
    #[test]
    fn switch_with_pending_loads(steps in prop::collection::vec((0..2usize, 0..6u8), 1..48)) {
        let mut current = film("Nora", 0);
        let mut revision = 0;
        let mut pending = [None, None];
        let mut expected = "Nora";
        let mut valid = [false; 2];
        for (slot, op) in steps {
            match op {
                0 | 1 => {
                    let name = if op == 0 { "Nora" } else { "Liam" };
                    pending[slot] = Some((revision, name, film(name, 0)));
                    valid[slot] = true;
                }
                2 => {
                    let v = current.cues[0].version;
                    prop_assert!(engine::apply_translation(&mut current, 1, v, "手改".into()));
                    revision += 1;
                    valid.fill(false);
                }
                _ => {
                    let Some((started, name, incoming)) = pending[slot].take() else { continue };
                    let action = if op == 4 { "track" } else { "video" };
                    let accept = project_result_current(action, started, revision, op == 5);
                    prop_assert_eq!(accept, valid[slot] && op != 5);
                    if accept {
                        let mut old_job = [(1, current.cues[0].version)].into_iter().collect();
                        current = incoming;
                        valid.fill(false);
                        prop_assert!(!apply_job_result(&mut current, &mut old_job, 1, "前一部影片".into(), None, true));
                        expected = name;
                        revision += 1;
                        prop_assert!(current.history.is_empty());
                        prop_assert!(current.cues[0].translation.is_empty());
                    }
                }
            }
            prop_assert_eq!(current.video_path.as_ref().unwrap(), &format!("{expected}.mkv"));
            prop_assert_eq!(&current.cues[0].original, &format!("Hello {expected}"));
        }
    }
}

fn service() -> (TcpListener, TranslationConfig) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/", listener.local_addr().unwrap());
    (
        listener,
        TranslationConfig {
            review_endpoint: endpoint.clone(),
            endpoint,
            model: "mock".into(),
            review_model: "review".into(),
            key: String::new(),
            review_key: String::new(),
            terms: vec![],
            characters: vec![],
            summary: String::new(),
            instructions: String::new(),
            max_batch_chars: 500,
            max_output_tokens: 1000,
            manual_review: Default::default(),
            limits: Default::default(),
        },
    )
}

// 收完請求才放行回覆，不靠睡眠時間猜測工作進度。
fn request(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    let stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "等待模型請求逾時");
                thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("{e}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut length = None;
    for line in reader.by_ref().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            length = Some(n.parse::<usize>().unwrap());
        }
    }
    reader.read_exact(&mut vec![0; length.unwrap()]).unwrap();
    stream
}

fn reply(mut stream: TcpStream, content: &str) {
    let body = serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn events(job: &engine::TranslationJob) -> Vec<TranslationEvent> {
    let mut events = vec![];
    loop {
        let event = job.events.recv_timeout(Duration::from_secs(5)).unwrap();
        match event {
            TranslationEvent::Finished => return events,
            TranslationEvent::Failed(_, e) | TranslationEvent::ReviewFailed { error: e, .. } => {
                panic!("{e}")
            }
            _ => events.push(event),
        }
    }
}

proptest! {
    #[test]
    fn competing_workers(reverse: bool, cancel in 0..4u8, edit in 0..4u8, start in 0..5000u64) {
        let shared = Arc::new(Mutex::new(film("Nora", start)));
        let (listener, config) = service();
        // 兩個工作都已送出同一版本，持鎖到人工操作結束才讓它們競爭寫回。
        let workers = [0, 1].map(|_| {
            let job = engine::start_translation_only(shared.clone(), config.clone(), Mode::Quick);
            (job, request(&listener))
        });
        let mut project = shared.lock().unwrap();
        for (i, (job, _)) in workers.iter().enumerate() {
            job.cancel.store(cancel & (1 << i) != 0, Ordering::SeqCst);
        }
        let [(a, first), (b, second)] = workers;
        let mut replies = [(first, "第一份"), (second, "第二份")];
        if reverse { replies.reverse(); }
        for (stream, text) in replies {
            reply(stream, &format!(r#"[{{"index":0,"translation":"{text}"}}]"#));
        }
        match edit {
            1 => prop_assert!(engine::apply_translation(&mut project, 1, 0, "人工".into())),
            2 | 3 => {
                prop_assert!(engine::toggle_lock(&mut project, 1));
                if edit == 3 { prop_assert!(engine::toggle_lock(&mut project, 1)); }
            }
            _ => {}
        }
        drop(project);
        let mut winners = vec![];
        for (i, job) in [a,b].iter().enumerate() {
            for event in events(job) {
                if let TranslationEvent::Applied(1) = event {
                    prop_assert_eq!(cancel & (1 << i), 0);
                    winners.push(i);
                }
            }
        }
        let p = shared.lock().unwrap();
        prop_assert_eq!(winners.len(), usize::from(edit == 0 && cancel != 3));
        let expected = if edit == 1 { "人工" } else { winners.first().map_or("", |&i| ["第一份","第二份"][i]) };
        prop_assert_eq!(p.cues[0].translation.as_str(), expected);
        prop_assert_eq!(p.history.len(), usize::from(!expected.is_empty()));
        prop_assert_eq!(p.cues[0].locked, edit == 2);
        prop_assert_eq!(p.cues[0].version, if edit == 3 { 2 } else { u64::from(edit != 0 || cancel != 3) });
    }
}

proptest! {
    #[test]
    fn seven_stations(start in 0..3_600_000u64, cancel_scan: bool, cancel_draft: bool,
                      smart: bool, reload: bool, edits in prop::collection::vec(any::<bool>(), 0..5)) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Nora.mkv");
        let mut flow = Flow::default();
        let mut p = film("Nora", start);
        fs::write(&source, b"synthetic").unwrap();
        let base = p.cues.clone();
        let (listener, mut config) = service();
        p.settings.endpoint = config.endpoint.clone();
        if smart {
            select_gui_review(&mut p);
            config.limits = p.settings.advanced.clone();
        }
        flow.start_station(0);
        prop_assert_eq!(p.cues[0].start_ms, start);
        prop_assert!(gui_final_review::formal_cues(&p).is_err());

        flow.start_station(1);
        if cancel_scan {
            let result = glossary::scan(&p.cues, &mut p.glossary, &config, &AtomicBool::new(true), |_| Ok(()));
            prop_assert!(result.is_err());
            prop_assert!(glossary::assemble(&mut p.glossary, &p.cues, &[]).is_err());
            prop_assert!(!p.glossary.complete);
        }
        thread::scope(|scope| {
            scope.spawn(|| reply(request(&listener), r#"{"terms":[{"source":"Nora","preferred":"諾拉","kind":"person"}]}"#));
            glossary::scan(&p.cues, &mut p.glossary, &config, &AtomicBool::new(false), |_| Ok(())).unwrap();
        });
        config.terms = glossary::assemble(&mut p.glossary, &p.cues, &[]).unwrap();
        prop_assert_eq!(config.terms.len(), 1);
        prop_assert!(p.glossary.complete);
        p.settings.advanced.terms = config.terms.clone();
        let shared = Arc::new(Mutex::new(p));
        let draft = r#"[{"index":0,"translation":"你好諾拉"}]"#;
        if cancel_draft {
            let job = engine::start_translation_only(shared.clone(), config.clone(), Mode::Quick);
            let stream = request(&listener);
            job.cancel.store(true, Ordering::SeqCst);
            reply(stream, draft);
            events(&job);
            prop_assert_eq!(&shared.lock().unwrap().cues, &base);
        }

        flow.begin();
        let job = engine::start_translation(shared.clone(), config, Mode::Full);
        reply(request(&listener), draft);
        let review = if smart { r#"[{"id":1,"risk":"low"}]"# } else { r#"{"suggestions":[]}"# };
        reply(request(&listener), review);
        let mut stages = vec![];
        let mut smart_ready = false;
        let received = events(&job);
        let mut p = shared.lock().unwrap().clone();
        for event in received {
            match event {
                TranslationEvent::Flow {label, done, total, review} => {
                    flow.update(label, done, total, review);
                    stages.push(flow.last_station.unwrap());
                }
                TranslationEvent::SmartProgress(progress) => {
                    flow.smart_progress(&progress);
                    stages.push(flow.last_station.unwrap());
                }
                TranslationEvent::SmartOutcome(cues, outcome) => {
                    smart_ready = smart_review_ready_for_export(&cues, &outcome);
                    prop_assert_eq!(cues, p.cues.clone());
                }
                TranslationEvent::Review {ids, prompt, model, audit, suggestions, unresolved, ..} => {
                    let signed = decorate_review_prompt(&prompt, &model, &p.settings.endpoint, &p.settings.advanced.tuning);
                    p.review_session.record(qa::session::UnitResult {
                        ids, prompt: qa::session::signature(&signed), model, audit,
                        pending: unresolved, succeeded: true, suggestions,
                    });
                }
                _ => {}
            }
        }
        prop_assert_eq!(smart_ready, smart);
        stages.dedup();
        prop_assert_eq!(stages, [2, 3]);
        prop_assert_eq!(p.review_session.units.len(), usize::from(!smart));
        prop_assert_eq!(p.cues[0].translation.as_str(), "你好諾拉");
        let reviewed = if smart {
            flow.smart.total == 1 && flow.smart.completed == 1 && flow.smart.failed == 0
        } else {
            flow.total > 0 && flow.done == flow.total
        };
        let pending = p.cues.iter().filter(|c| c.translation.is_empty()).count();
        for mode in [Mode::Full, Mode::Quick] {
            let route = flow_text(&p.settings.advanced, mode);
            let done = review_station_complete(pending, route.review_off, false, flow.stopped, flow.failed > 0, reviewed);
            prop_assert_eq!(done, smart || mode == Mode::Full);
        }
        if reload {
            let path = dir.path().join("progress.json");
            engine::save(&path, &p).unwrap();
            p = engine::load(&path).unwrap();
            p.settings.endpoint = shared.lock().unwrap().settings.endpoint.clone();
        }

        let report = final_review::assess(&base, &p, Some((24,1))).unwrap();
        flow.technical_checked();
        prop_assert_eq!(flow.relay.get().station, 5);
        // 智慧審校的低風險判斷不等於逐組簽核，仍可匯出完整譯文。
        let codes: Vec<_> = report.findings.iter().map(|f| f.code.as_str()).collect();
        if smart {
            prop_assert_eq!(codes, ["review_unverified"]);
        } else {
            prop_assert!(codes.is_empty(), "{:?}", codes);
        }
        prop_assert_eq!(final_review::approve(&report, &report.digest, &[]).is_ok(), !smart);
        let mut last = None;
        let mut revision = 1;
        for edit in std::iter::once(None).chain(edits.into_iter().map(Some)) {
            if let Some(clear) = edit {
                let version = p.cues[0].version;
                let text = if clear { "" } else { "諾拉你好" };
                prop_assert!(engine::apply_translation(&mut p, 1, version, text.into()));
                revision += 1;
                prop_assert!(!gui_journey::is_saved(flow.exported, revision, last.is_some()));
                if clear {
                    prop_assert!(gui_final_review::formal_cues(&p).is_err());
                    continue;
                }
                let updated = final_review::assess(&base, &p, Some((24,1))).unwrap();
                prop_assert!(final_review::approve(&updated, &report.digest, &[]).is_err());
            }
            let text = srt::export(&gui_final_review::formal_cues(&p).unwrap(), true);
            prop_assert!(complete_export(&p, &text));
            if edit.is_none() { prop_assert_eq!(&text, &report.srt); }
            let path = gui_final_review::write_adjacent_srt(&source, &text).unwrap();
            prop_assert_eq!(fs::read_to_string(&path).unwrap(), text.clone());
            flow.exported = Some(revision);
            prop_assert!(gui_journey::is_saved(flow.exported, revision, Path::new(&path).is_file()));
            prop_assert_eq!(fs::read(&source).unwrap(), b"synthetic");
            if let Some((old_path, old_text)) = last.replace((path, text)) {
                prop_assert_eq!(fs::read_to_string(old_path).unwrap(), old_text);
            }
        }
    }
}
