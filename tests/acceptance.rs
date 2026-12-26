use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn removed_v10_option_fails_before_accessing_input() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    let example = target.join("debug/examples/acceptance");
    if !example.exists() {
        eprintln!("SKIP: build examples before the acceptance test");
        return;
    }
    let output = Command::new(example)
        .env("SUBTRANS_REVIEW_V10", "true")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("smart_film"));
}

#[test]
fn synthetic_run_resumes_and_rejects_changed_input() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    let examples = target.join("debug/examples");
    if !examples.join("mock").exists() || !examples.join("acceptance").exists() {
        eprintln!("SKIP: build examples before the acceptance test");
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "subtrans-acceptance-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let fast = root.join("fast");
    let mut server = Command::new(examples.join("mock"))
        .arg("0")
        .env("SUBTRANS_MOCK_FAST_FILE", &fast)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(server.stderr.take().unwrap());
    let mut port = String::new();
    output.read_line(&mut port).unwrap();
    let input = root.join("input.srt");
    let destination = root.join("output");
    fs::write(&input, "1\n00:00:01,000 --> 00:00:03,000\nHello there.\n").unwrap();
    let command = || {
        let mut cmd = Command::new(examples.join("acceptance"));
        cmd.arg(&input).arg(&destination).env(
            "SUBTRANS_ENDPOINT",
            format!("http://127.0.0.1:{}/v1/chat/completions", port.trim()),
        );
        cmd
    };
    let mut interrupted = command().spawn().unwrap();
    for _ in 0..200 {
        if destination.join("translation-status.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    interrupted.kill().unwrap();
    assert!(!interrupted.wait().unwrap().success());
    fs::write(&fast, "").unwrap();
    assert!(destination.join("translation-status.json").exists());
    let round = destination.join("translation-round.json");
    assert!(!round.exists());
    let run = || command().status().unwrap();
    let first = run();
    assert_eq!(fs::read_to_string(&round).unwrap(), "1");
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(destination.join("report.json")).unwrap()).unwrap();
    assert!(!report["reviews"]["0"]["outcome"]["detected"]
        .as_array()
        .unwrap()
        .is_empty());
    let second = run();
    fs::write(
        &input,
        "1\n00:00:01,000 --> 00:00:03,000\nDifferent input.\n",
    )
    .unwrap();
    let changed = run();
    fs::write(&input, "1\n00:00:01,000 --> 00:00:03,000\nHello there.\n").unwrap();
    let project_path = destination.join("project.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&project_path).unwrap()).unwrap();
    project["cues"][0]["original"] = "tampered".into();
    fs::write(&project_path, serde_json::to_vec(&project).unwrap()).unwrap();
    let tampered = run();
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(first.success());
    assert!(second.success());
    assert!(!changed.success());
    assert!(!tampered.success());
    assert!(destination.join("report.json").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn retries_only_failed_review_and_missing_translation() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    let examples = target.join("debug/examples");
    if !examples.join("mock").exists() || !examples.join("acceptance").exists() {
        eprintln!("SKIP: build examples before the acceptance test");
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "subtrans-retry-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let log = root.join("requests.jsonl");
    let failure = root.join("fail-review");
    fs::write(&failure, "").unwrap();
    let mut server = Command::new(examples.join("mock"))
        .arg("0")
        .env("SUBTRANS_MOCK_LOG", &log)
        .env("SUBTRANS_MOCK_FAIL_REVIEW", &failure)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(server.stderr.take().unwrap());
    let mut port = String::new();
    output.read_line(&mut port).unwrap();
    let input = root.join("input.srt");
    let destination = root.join("output");
    let terms = root.join("terms.json");
    let instructions = root.join("instructions.txt");
    let film = root.join("film.json");
    let mut metadata = serde_json::json!({"title":"Blue Hour","year":2026,"url":"https://example.org/movie","source":"fixture","summary":"A watchmaker works near the river at midnight.","hints":["watchmaker"]});
    fs::write(&film, metadata.to_string()).unwrap();
    fs::write(&terms, "[]").unwrap();
    fs::write(&instructions, "Keep this instruction.").unwrap();
    fs::write(&input, "1\n00:00:01,000 --> 00:00:03,000\nHello there.\n\n2\n00:00:05,000 --> 00:00:07,000\nGood morning.\n").unwrap();
    let run = || {
        Command::new(examples.join("acceptance"))
            .arg(&input)
            .arg(&destination)
            .arg(&terms)
            .arg(&instructions)
            .env("SUBTRANS_FILM", &film)
            .env("SUBTRANS_MODEL", "mock")
            .env(
                "SUBTRANS_ENDPOINT",
                format!("http://127.0.0.1:{}/v1/chat/completions", port.trim()),
            )
            .status()
            .unwrap()
    };
    assert!(!run().success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(destination.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["review_failures"][0]["ids"], serde_json::json!([1]));
    assert_eq!(report["reviews"]["1"]["ids"], serde_json::json!([2]));
    let retained = report["reviews"]["1"].clone();
    fs::remove_file(&failure).unwrap();
    fs::write(&log, "").unwrap();
    assert!(run().success());
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(destination.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["reviews"]["1"], retained);
    assert_eq!(report["reviews"]["0"]["ids"], serde_json::json!([1]));
    let requests = fs::read_to_string(&log).unwrap();
    assert!(requests.contains("review_ids\\\":[1]"));
    assert!(!requests.contains("review_ids\\\":[2]"));

    let project_path = destination.join("project.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&project_path).unwrap()).unwrap();
    let first_translation = project["cues"][0]["translation"].clone();
    project["cues"][1]["translation"] = "".into();
    fs::write(&project_path, serde_json::to_vec(&project).unwrap()).unwrap();
    fs::remove_file(destination.join("review.json")).unwrap();
    fs::remove_file(destination.join("review-snapshot.json")).unwrap();
    fs::write(&log, "").unwrap();
    assert!(run().success());
    let project: serde_json::Value =
        serde_json::from_slice(&fs::read(&project_path).unwrap()).unwrap();
    assert_eq!(project["cues"][0]["translation"], first_translation);
    assert!(!project["cues"][1]["translation"]
        .as_str()
        .unwrap()
        .is_empty());
    let prompts: Vec<String> = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let translation_prompts: Vec<_> = prompts
        .iter()
        .filter_map(|prompt| prompt.rsplit_once("Subtitles: ").map(|(_, data)| data))
        .collect();
    assert_eq!(translation_prompts.len(), 1);
    assert!(prompts
        .iter()
        .any(|prompt| prompt.contains("Keep this instruction.") && prompt.contains("Subtitles: ")));
    let entries: Vec<serde_json::Value> = serde_json::from_str(translation_prompts[0]).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["text"], "Good morning.");
    assert!(prompts
        .iter()
        .any(|p| p.contains("Subtitles: ") && p.contains("watchmaker")));
    assert!(prompts
        .iter()
        .all(|p| !p.contains("near the river at midnight")));
    assert!(prompts
        .iter()
        .filter(|p| p.contains("review_ids"))
        .all(|p| !p.contains("watchmaker")));
    metadata["hints"] = serde_json::json!(["river"]);
    fs::write(&film, metadata.to_string()).unwrap();
    assert!(!run().success());
    server.kill().unwrap();
    server.wait().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn semantic_check_cli_is_deterministic_and_offline() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    let executable = target.join("debug/examples/semantic_check");
    assert!(
        executable.exists(),
        "build the semantic_check example first"
    );
    let root = std::env::temp_dir().join(format!(
        "subtrans-semantic-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let source = root.join("source.srt");
    let translated = root.join("translated.srt");
    let cases = [
        (
            "The doctor is here.\n\n2\n00:00:03,000 --> 00:00:04,000\nYes, sir.",
            "醫生來了。\n\n2\n00:00:03,000 --> 00:00:04,000\n是，長官。",
            2,
            Some("semantic_address"),
        ),
        (
            "I understand.",
            "我明白，別再提了。",
            2,
            Some("semantic_addition"),
        ),
        (
            "If you wish to continue, take some food.",
            "如果你想吃三份，就繼續。",
            2,
            Some("semantic_intent"),
        ),
        ("Hello.", "你好。", 0, None),
        ("Hello.", "", 1, None),
    ];
    for (original, translation, expected_exit, expected_code) in cases {
        fs::write(
            &source,
            format!("1\n00:00:01,000 --> 00:00:02,000\n{original}\n"),
        )
        .unwrap();
        fs::write(
            &translated,
            format!("1\n00:00:01,000 --> 00:00:02,000\n{translation}\n"),
        )
        .unwrap();
        let run = || {
            Command::new(&executable)
                .arg(&source)
                .arg(&translated)
                .output()
                .unwrap()
        };
        let first = run();
        let second = run();
        assert_eq!(first.status.code(), Some(expected_exit));
        assert_eq!(second.status.code(), Some(expected_exit));
        assert_eq!(first.stdout, second.stdout);
        if expected_exit == 1 {
            assert!(first.stdout.is_empty());
        } else {
            let findings: Vec<serde_json::Value> = serde_json::from_slice(&first.stdout).unwrap();
            match expected_code {
                Some(code) => assert!(findings.iter().any(|finding| finding["code"] == code)),
                None => assert!(findings.is_empty()),
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
}
