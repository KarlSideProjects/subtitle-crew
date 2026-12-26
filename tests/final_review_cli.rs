use std::{
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use subtitle_crew::model::{Cue, Project};

fn run(args: &[&Path]) -> bool {
    let binary = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
        .join("debug/examples/final_review");
    let mut cmd = Command::new(binary);
    for arg in args {
        cmd.arg(arg);
    }
    cmd.output().unwrap().status.success()
}
fn text(p: &str) -> &Path {
    Path::new(p)
}

#[test]
fn replay_rejects_stale_or_unwatched_and_never_replaces_output() {
    assert!(Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--offline",
            "--no-default-features",
            "--example",
            "final_review"
        ])
        .status()
        .unwrap()
        .success());
    let root = std::env::temp_dir().join(format!(
        "final-review-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let base = root.join("base.srt");
    let project = root.join("project.json");
    let rating = root.join("rating.json");
    let video = root.join("video.bin");
    let prepared = root.join("prepared");
    let output = root.join("output");
    let replay = root.join("replay");
    fs::write(&base, "1\n00:00:01,000 --> 00:00:03,000\nHello\n\n").unwrap();
    let mut p = Project::default();
    p.glossary.complete = true;
    p.glossary.pending.push(subtitle_crew::qa::Term {
        source: "Nora".into(),
        preferred: "諾拉".into(),
        aliases: vec![],
        forbidden: vec![],
    });
    p.cues = vec![Cue {
        id: 1,
        start_ms: 1000,
        end_ms: 3000,
        original: "Hello".into(),
        translation: "你好。".into(),
        ..Default::default()
    }];
    fs::write(&project, serde_json::to_vec(&p).unwrap()).unwrap();
    fs::write(&video, b"synthetic video").unwrap();
    let row = serde_json::json!({"rows":[[1,"00:00:01,000 --> 00:00:03,000","可用","Hello","你好。","","無候選","",""]]});
    fs::write(&rating, serde_json::to_vec(&row).unwrap()).unwrap();
    assert!(run(&[
        text("prepare"),
        &project,
        &base,
        text("24"),
        &prepared,
        &rating,
        &video
    ]));
    let prior = root.join("prior.json");
    let historical = serde_json::json!({"rows":[[1,"00:00:01,000 --> 00:00:03,000","需修","Hello","舊譯","舊疑點","無候選","",""]]});
    fs::write(&prior, serde_json::to_vec(&historical).unwrap()).unwrap();
    let with_prior = root.join("with-prior");
    assert!(run(&[
        text("prepare"),
        &project,
        &base,
        text("24"),
        &with_prior,
        &rating,
        &video,
        text("-"),
        &prior
    ]));
    let historical_report: serde_json::Value =
        serde_json::from_slice(&fs::read(with_prior.join("report.json")).unwrap()).unwrap();
    assert_eq!(historical_report["triage_ids"], serde_json::json!([1]));
    assert_eq!(historical_report["historical_hints"][0]["grade"], "需修");
    let mut bad_prior = historical;
    bad_prior["rows"][0][3] = "錯誤原文".into();
    fs::write(&prior, serde_json::to_vec(&bad_prior).unwrap()).unwrap();
    assert!(!run(&[
        text("prepare"),
        &project,
        &base,
        text("24"),
        &root.join("wrong-prior"),
        &rating,
        &video,
        text("-"),
        &prior
    ]));
    let incomplete_path = root.join("incomplete.json");
    p.glossary.complete = false;
    fs::write(&incomplete_path, serde_json::to_vec(&p).unwrap()).unwrap();
    let incomplete = root.join("incomplete");
    assert!(run(&[
        text("prepare"),
        &incomplete_path,
        &base,
        text("24"),
        &incomplete,
        &rating,
        &video
    ]));
    let incomplete_decisions = incomplete.join("decisions.json");
    let mut unfinished: serde_json::Value =
        serde_json::from_slice(&fs::read(&incomplete_decisions).unwrap()).unwrap();
    unfinished["watched"] = true.into();
    unfinished["decisions"][0]["reason"] = "人工確認".into();
    unfinished["glossary"][0]["action"] = "保留現有翻譯".into();
    unfinished["glossary"][0]["reason"] = "不採用".into();
    fs::write(
        &incomplete_decisions,
        serde_json::to_vec(&unfinished).unwrap(),
    )
    .unwrap();
    assert!(!run(&[
        text("release"),
        &incomplete,
        &incomplete_decisions,
        &root.join("incomplete-output"),
        &video
    ]));
    let decisions = prepared.join("decisions.json");
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    let mut d: serde_json::Value = serde_json::from_slice(&fs::read(&decisions).unwrap()).unwrap();
    d["watched"] = true.into();
    d["decisions"][0]["reason"] = "人工確認".into();
    fs::write(&decisions, serde_json::to_vec(&d).unwrap()).unwrap();
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    d["glossary"][0]["action"] = "保留現有翻譯".into();
    d["glossary"][0]["reason"] = "本次不採用".into();
    let mut forbidden_action = d.clone();
    forbidden_action["glossary"][0]["action"] = "採用候選".into();
    fs::write(&decisions, serde_json::to_vec(&forbidden_action).unwrap()).unwrap();
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    let mut wrong_term = d.clone();
    wrong_term["glossary"][0]["term"]["source"] = "other".into();
    fs::write(&decisions, serde_json::to_vec(&wrong_term).unwrap()).unwrap();
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    let mut invalid = d.clone();
    invalid["digest"] = "stale".into();
    fs::write(&decisions, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    fs::write(&decisions, serde_json::to_vec(&d).unwrap()).unwrap();
    fs::write(prepared.join("commit.tmp-interrupted"), "").unwrap();
    let mut other = d.clone();
    other["decisions"][0]["reason"] = "另一份有效理由".into();
    let other_decisions = root.join("other-decisions.json");
    fs::write(&other_decisions, serde_json::to_vec(&other).unwrap()).unwrap();
    let binary = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
        .join("debug/examples/final_review");
    let other_output = root.join("competing-output");
    let mut first = Command::new(&binary)
        .args([text("release"), &prepared, &decisions, &output, &video])
        .spawn()
        .unwrap();
    let mut second = Command::new(&binary)
        .args([
            text("release"),
            &prepared,
            &other_decisions,
            &other_output,
            &video,
        ])
        .spawn()
        .unwrap();
    let first_ok = first.wait().unwrap().success();
    let second_ok = second.wait().unwrap().success();
    assert_ne!(first_ok, second_ok);
    if second_ok {
        d = other;
        fs::write(&decisions, serde_json::to_vec(&d).unwrap()).unwrap();
        fs::rename(&other_output, &output).unwrap();
    }
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &output,
        &video
    ]));
    assert!(run(&[
        text("release"),
        &prepared,
        &decisions,
        &replay,
        &video
    ]));
    assert_eq!(
        fs::read(output.join("final.srt")).unwrap(),
        fs::read(replay.join("final.srt")).unwrap()
    );
    d["decisions"][0]["reason"] = "另一決定".into();
    fs::write(&decisions, serde_json::to_vec(&d).unwrap()).unwrap();
    assert!(!run(&[
        text("release"),
        &prepared,
        &decisions,
        &root.join("other"),
        &video
    ]));
    let mut bad = row;
    bad["rows"][0][4] = "不同".into();
    fs::write(&rating, serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(!run(&[
        text("prepare"),
        &project,
        &base,
        text("24"),
        &root.join("bad"),
        &rating,
        &video
    ]));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn independent_review_retries_invalid_reply_and_reuses_valid_cache() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    assert!(Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--offline",
            "--no-default-features",
            "--example",
            "final_review"
        ])
        .status()
        .unwrap()
        .success());
    let root = std::env::temp_dir().join(format!(
        "final review assess-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let project = root.join("project.json");
    let output = root.join("rating.json");
    let replay = root.join("replay.json");
    let cache = root.join("cache");
    let mut p = Project::default();
    p.settings.advanced.max_output_tokens = 1024;
    p.cues = vec![Cue {
        id: 1,
        start_ms: 1000,
        end_ms: 3000,
        original: "Hello".into(),
        translation: "你好".into(),
        ..Default::default()
    }];
    fs::write(&project, serde_json::to_vec(&p).unwrap()).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        server.local_addr().unwrap()
    );
    let worker = thread::spawn(move || {
        for attempt in 0..2 {
            let (mut stream, _) = server.accept().unwrap();
            let mut buf = [0u8; 65536];
            let _ = stream.read(&mut buf).unwrap();
            let content = if attempt == 0 {
                "invalid"
            } else {
                "```json\n{\"covered\":[1],\"issues\":[]}\n```"
            };
            let body = serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
        }
    });
    assert!(run(&[
        text("assess"),
        &project,
        &output,
        text(&endpoint),
        text("mock"),
        &cache
    ]));
    worker.join().unwrap();
    assert!(run(&[
        text("assess"),
        &project,
        &replay,
        text(&endpoint),
        text("mock"),
        &cache
    ]));
    assert_eq!(fs::read(output).unwrap(), fs::read(replay).unwrap());
    let base = root.join("source with space.srt");
    let video = root.join("video with space.bin");
    let prepared = root.join("output with space");
    fs::write(&base, "1\n00:00:01,000 --> 00:00:03,000\nHello\n\n").unwrap();
    fs::write(&video, b"synthetic").unwrap();
    assert!(!run(&[text("preflight"), &project]));
    let command = [
        text("preflight"),
        &project,
        &base,
        text("24"),
        &video,
        text(&endpoint),
        text("mock"),
        &prepared,
        &cache,
        text("1"),
    ];
    assert!(run(&command));
    assert!(!run(&command));
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(prepared.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["v10_review_present"], false);
    assert!(report["v10_note"].is_null());
    let exported: Project =
        serde_json::from_slice(&fs::read(prepared.join("project.json")).unwrap()).unwrap();
    assert_eq!(
        exported.original_baseline.as_ref().unwrap()[0].original,
        "Hello"
    );
    assert_eq!(exported.video_fps, Some((24, 1)));
    assert_eq!(exported.independent_review.as_ref().unwrap().len(), 1);
    assert!(prepared.join("assessment.json").exists());
    let mut mismatched = exported;
    mismatched.original_baseline.as_mut().unwrap()[0].original = "Different".into();
    let mismatch_project = root.join("mismatch.json");
    fs::write(&mismatch_project, serde_json::to_vec(&mismatched).unwrap()).unwrap();
    assert!(!run(&[
        text("preflight"),
        &mismatch_project,
        &base,
        text("24"),
        &video,
        text(&endpoint),
        text("mock"),
        &root.join("mismatch output"),
        &cache,
        text("0")
    ]));
    assert!(!run(&[
        text("assess"),
        &project,
        &root.join("remote"),
        text("https://example.com/api"),
        text("mock"),
        &cache
    ]));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn preflight_resumes_completed_batch_after_provider_failure() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    assert!(Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--offline",
            "--no-default-features",
            "--example",
            "final_review"
        ])
        .status()
        .unwrap()
        .success());
    let root = std::env::temp_dir().join(format!(
        "preflight resume {} {}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let mut p = Project::default();
    p.settings.advanced.max_output_tokens = 1024;
    p.cues = (1..=21)
        .map(|id| Cue {
            id,
            start_ms: (id as u64) * 3000,
            end_ms: (id as u64) * 3000 + 2000,
            original: "Hello".into(),
            translation: "你好".into(),
            ..Default::default()
        })
        .collect();
    let project = root.join("project.json");
    let base = root.join("source.srt");
    let video = root.join("video.bin");
    let output = root.join("output");
    let cache = root.join("cache");
    fs::write(&project, serde_json::to_vec(&p).unwrap()).unwrap();
    fs::write(&base, subtitle_crew::srt::export(&p.cues, false)).unwrap();
    fs::write(&video, b"video").unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        server.local_addr().unwrap()
    );
    let (signal, notified) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        for attempt in 0..3 {
            let (mut stream, _) = server.accept().unwrap();
            let mut buf = [0u8; 65536];
            let _ = stream.read(&mut buf).unwrap();
            if attempt == 1 {
                signal.send(()).unwrap();
                let _ = stream.read(&mut buf);
                continue;
            }
            let ids: Vec<usize> = if attempt == 0 {
                (1..=20).collect()
            } else {
                vec![21]
            };
            let content = serde_json::json!({"covered":ids,"issues":[]}).to_string();
            let body = serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
        }
    });
    let args = [
        text("preflight"),
        &project,
        &base,
        text("24"),
        &video,
        text(&endpoint),
        text("mock"),
        &output,
        &cache,
        text("0"),
    ];
    let binary = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
        .join("debug/examples/final_review");
    let mut interrupted = Command::new(binary).args(args).spawn().unwrap();
    notified
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    interrupted.kill().unwrap();
    interrupted.wait().unwrap();
    assert!(!output.exists());
    assert!(run(&args));
    worker.join().unwrap();
    assert!(output.join("bundle.json").exists());
    fs::remove_dir_all(root).unwrap();
}
