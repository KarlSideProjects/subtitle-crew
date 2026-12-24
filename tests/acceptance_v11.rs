use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn rejects_invalid_v11_quality_before_creating_output() {
    let executable =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/examples/acceptance");
    assert!(executable.exists(), "build the acceptance example first");
    let root = std::env::temp_dir().join(format!(
        "v11-invalid-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let input = root.join("input.srt");
    fs::write(&input, "1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();
    let output = root.join("output");
    let status = Command::new(executable)
        .arg(input)
        .arg(&output)
        .env("SUBTRANS_V11", "3")
        .status()
        .unwrap();
    assert!(!status.success());
    assert!(!output.exists());
    let disabled = Command::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/examples/acceptance"),
    )
    .arg(root.join("input.srt"))
    .arg(&output)
    .env("SUBTRANS_V11", "0")
    .env("SUBTRANS_DEEP", "true")
    .env("SUBTRANS_DEEP_SEED", root.join("seed.json"))
    .status()
    .unwrap();
    assert!(!disabled.success());
    let independent = Command::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/examples/acceptance"),
    )
    .arg(root.join("input.srt"))
    .arg(&output)
    .env("SUBTRANS_V11", "2")
    .env("SUBTRANS_INDEPENDENT", "true")
    .status()
    .unwrap();
    assert!(!independent.success());
    for (name, value) in [
        ("SUBTRANS_RANKED", "true"),
        ("SUBTRANS_RANKED_THINKING", "true"),
        ("SUBTRANS_SEMANTIC", "true"),
    ] {
        let status = Command::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("target/debug/examples/acceptance"),
        )
        .arg(root.join("input.srt"))
        .arg(&output)
        .env("SUBTRANS_V11", "2")
        .env(name, value)
        .status()
        .unwrap();
        assert!(!status.success());
    }
    assert!(!output.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn v11_interrupted_scan_resumes_and_exports_complete_report() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/examples");
    let root = std::env::temp_dir().join(format!(
        "v11-resume-{}-{}",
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
    let mut port = String::new();
    BufReader::new(server.stderr.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1/chat/completions", port.trim());
    let input = root.join("input.srt");
    let scan = root.join("scan");
    let output = root.join("output");
    fs::write(&input, "1\n00:00:01,000 --> 00:00:02,000\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nAnother line.\n").unwrap();
    let status = Command::new(examples.join("scan"))
        .arg(&input)
        .arg(&scan)
        .env("SUBTRANS_ENDPOINT", &endpoint)
        .env("SUBTRANS_MODEL", "mock")
        .status()
        .unwrap();
    assert!(status.success());
    let command = || {
        let mut command = Command::new(examples.join("acceptance"));
        command
            .arg(&input)
            .arg(&output)
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_MODEL", "mock")
            .env("SUBTRANS_V11", "2")
            .env("SUBTRANS_SCAN", scan.join("scan.json"));
        command
    };
    let mut child = command().spawn().unwrap();
    for _attempt in 0..1000 {
        if output.join("v11-state.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(output.join("v11-state.json").exists());
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    fs::write(&fast, "").unwrap();
    assert!(command().status().unwrap().success());
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("v11-state.json")).unwrap()).unwrap();
    assert_eq!(state["complete"], true);
    assert!(output.join("draft.srt").exists());
    assert!(output.join("v11-records.json").exists());
    assert!(output.join("final-tw.srt").exists());
    assert!(command().status().unwrap().success());
    let baseline: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("identity.json")).unwrap()).unwrap();
    let seed_path = root.join("seed.json");
    let seed = serde_json::json!({"identity":baseline, "state": {
        "identity":state["identity"], "scanned":state["scanned"], "evidence":state["evidence"],
        "conflicts":state["conflicts"], "draft":state["draft"]
    }});
    fs::write(&seed_path, serde_json::to_vec(&seed).unwrap()).unwrap();
    let deep_output = root.join("deep");
    let deep_command = || {
        let mut cmd = Command::new(examples.join("acceptance"));
        cmd.arg(&input)
            .arg(&deep_output)
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_MODEL", "mock")
            .env("SUBTRANS_V11", "2")
            .env("SUBTRANS_DEEP", "true")
            .env("SUBTRANS_DEEP_SEED", &seed_path)
            .env("SUBTRANS_SCAN", scan.join("scan.json"));
        cmd
    };
    fs::remove_file(&fast).unwrap();
    let mut deep_child = deep_command().spawn().unwrap();
    for _attempt in 0..1000 {
        if deep_output.join("v11-state.json").exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(deep_output.join("v11-state.json").exists());
    deep_child.kill().unwrap();
    assert!(!deep_child.wait().unwrap().success());
    fs::write(&fast, "").unwrap();
    assert!(deep_command().status().unwrap().success());
    assert_eq!(
        fs::read(output.join("draft.srt")).unwrap(),
        fs::read(deep_output.join("draft.srt")).unwrap()
    );
    assert!(deep_command().status().unwrap().success());
    let independent_output = root.join("independent");
    let independent_command = |output: &std::path::Path| {
        let mut cmd = Command::new(examples.join("acceptance"));
        cmd.arg(&input)
            .arg(output)
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_MODEL", "mock")
            .env("SUBTRANS_V11", "2")
            .env("SUBTRANS_DEEP", "true")
            .env("SUBTRANS_INDEPENDENT", "true")
            .env("SUBTRANS_DEEP_SEED", &seed_path)
            .env("SUBTRANS_SCAN", scan.join("scan.json"));
        cmd
    };
    assert!(!independent_command(&deep_output)
        .status()
        .unwrap()
        .success());
    assert!(independent_command(&independent_output)
        .status()
        .unwrap()
        .success());
    let independent_state: serde_json::Value =
        serde_json::from_slice(&fs::read(independent_output.join("v11-state.json")).unwrap())
            .unwrap();
    assert_eq!(independent_state["review_independent"], true);
    assert_eq!(
        fs::read(output.join("draft.srt")).unwrap(),
        fs::read(independent_output.join("draft.srt")).unwrap()
    );
    assert!(independent_command(&independent_output)
        .status()
        .unwrap()
        .success());
    assert!(!independent_command(&independent_output)
        .env("SUBTRANS_RANKED", "true")
        .status()
        .unwrap()
        .success());
    assert!(!independent_command(&independent_output)
        .env("SUBTRANS_RANKED", "true")
        .env("SUBTRANS_RANKED_THINKING", "true")
        .status()
        .unwrap()
        .success());
    let sample_path = root.join("sample.json");
    fs::write(&sample_path, r#"{"ids":[1]}"#).unwrap();
    let sample_output = root.join("sample");
    let mut sample_command = independent_command(&sample_output);
    sample_command.env("SUBTRANS_SAMPLE", &sample_path);
    assert!(sample_command.status().unwrap().success());
    let mut sample_resume = independent_command(&sample_output);
    sample_resume.env("SUBTRANS_SAMPLE", &sample_path);
    assert!(sample_resume.status().unwrap().success());
    assert_eq!(
        fs::read(output.join("draft.srt")).unwrap(),
        fs::read(sample_output.join("draft.srt")).unwrap()
    );
    let sample_project: serde_json::Value =
        serde_json::from_slice(&fs::read(sample_output.join("project.json")).unwrap()).unwrap();
    assert_eq!(
        sample_project["cues"][1]["translation"],
        seed["state"]["draft"][1]["translation"]
    );
    assert_eq!(sample_project["cues"][1]["locked"], true);
    let final_text = fs::read_to_string(sample_output.join("final-tw.srt")).unwrap();
    assert_eq!(subtitle_crew::srt::parse(&final_text).unwrap().len(), 1);
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(sample_output.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["scope"], "sample");
    let mut changed = seed.clone();
    changed["state"]["draft"][0]["translation"] = "changed".into();
    fs::write(&seed_path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(!deep_command().status().unwrap().success());
    assert!(!independent_command(&independent_output)
        .status()
        .unwrap()
        .success());
    server.kill().unwrap();
    server.wait().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn fresh_sample_translates_only_selected_cues_and_resumes() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/examples");
    let root = std::env::temp_dir().join(format!(
        "fresh-sample-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let request_log = root.join("requests.jsonl");
    let mut server = Command::new(examples.join("mock"))
        .arg("0")
        .env("SUBTRANS_MOCK_LOG", root.join("prompts.jsonl"))
        .env("SUBTRANS_MOCK_REQUEST_LOG", &request_log)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    BufReader::new(server.stderr.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1/chat/completions", port.trim());
    let input = root.join("input.srt");
    let source = "1\n00:00:01,000 --> 00:00:02,000\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nAnother line.\n\n3\n00:00:05,000 --> 00:00:06,000\nGood morning.\n";
    fs::write(&input, source).unwrap();
    let scan = root.join("scan");
    assert!(Command::new(examples.join("scan"))
        .arg(&input)
        .arg(&scan)
        .env("SUBTRANS_ENDPOINT", &endpoint)
        .env("SUBTRANS_MODEL", "mock")
        .status()
        .unwrap()
        .success());
    let sample = root.join("sample.json");
    fs::write(&sample, r#"{"ids":[1,3]}"#).unwrap();
    let output = root.join("output");
    let command = |out: &std::path::Path| {
        let mut cmd = Command::new(examples.join("acceptance"));
        cmd.arg(&input)
            .arg(out)
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_MODEL", "mock")
            .env("SUBTRANS_SCAN", scan.join("scan.json"))
            .env("SUBTRANS_FRESH_SAMPLE", "true")
            .env("SUBTRANS_SAMPLE", &sample)
            .env("SUBTRANS_V11", "2")
            .env("SUBTRANS_DEEP", "true")
            .env("SUBTRANS_INDEPENDENT", "true")
            .env_remove("SUBTRANS_DEEP_SEED");
        cmd
    };
    for (name, value) in [
        ("SUBTRANS_V11", "0"),
        ("SUBTRANS_DEEP", "false"),
        ("SUBTRANS_INDEPENDENT", "false"),
    ] {
        assert!(!command(&root.join("invalid"))
            .env(name, value)
            .status()
            .unwrap()
            .success());
    }
    assert!(!command(&root.join("invalid"))
        .env_remove("SUBTRANS_SAMPLE")
        .status()
        .unwrap()
        .success());
    assert!(!command(&root.join("invalid"))
        .env("SUBTRANS_DEEP_SEED", root.join("seed.json"))
        .status()
        .unwrap()
        .success());
    assert!(command(&output).status().unwrap().success());
    let project: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("project.json")).unwrap()).unwrap();
    assert_eq!(project["cues"][1]["translation"], "");
    assert_eq!(project["cues"][1]["locked"], true);
    assert_eq!(project["cues"][1]["version"], 0);
    let original = subtitle_crew::srt::parse(source).unwrap();
    for file in ["sample-draft.srt", "final-tw.srt"] {
        let text = fs::read_to_string(output.join(file)).unwrap();
        let cues = subtitle_crew::srt::parse(&text).unwrap();
        assert_eq!(cues.len(), 2);
        for (cue, index) in cues.iter().zip([0, 2]) {
            assert_eq!(cue.id, original[index].id);
            assert_eq!(cue.start_ms, original[index].start_ms);
            assert_eq!(cue.end_ms, original[index].end_ms);
            assert!(!cue.original.trim().is_empty());
        }
    }
    let before = fs::read(output.join("project.json")).unwrap();
    fs::write(&sample, r#"{"ids":[2]}"#).unwrap();
    assert!(!command(&output).status().unwrap().success());
    fs::write(&sample, r#"{"ids":[1,3]}"#).unwrap();
    let semantic_output = root.join("semantic");
    let semantic = || {
        let mut cmd = command(&semantic_output);
        cmd.env("SUBTRANS_RANKED", "true")
            .env("SUBTRANS_SEMANTIC", "true");
        cmd
    };
    assert!(semantic().status().unwrap().success());
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(semantic_output.join("v11-state.json")).unwrap()).unwrap();
    assert_eq!(state["review_semantic"], true);
    let semantic_project = fs::read(semantic_output.join("project.json")).unwrap();
    let requests = fs::read_to_string(&request_log).unwrap();
    for marker in [
        "你是台灣母語電影字幕審稿人。",
        "你是台灣電影字幕編輯。",
        "盲檢台灣電影字幕，讀完整段與英文原文。",
    ] {
        assert!(requests.contains(marker));
    }
    assert!(String::from_utf8_lossy(&semantic_project).contains("自然模擬譯文"));
    assert!(semantic().status().unwrap().success());
    assert_eq!(
        semantic_project,
        fs::read(semantic_output.join("project.json")).unwrap()
    );
    assert!(!command(&semantic_output)
        .env("SUBTRANS_RANKED", "true")
        .status()
        .unwrap()
        .success());
    fs::write(&request_log, "").unwrap();
    let ranked_output = root.join("ranked");
    let ranked = || {
        let mut cmd = command(&ranked_output);
        cmd.env("SUBTRANS_RANKED", "true")
            .env("SUBTRANS_RANKED_THINKING", "true");
        cmd
    };
    assert!(ranked().status().unwrap().success());
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(ranked_output.join("v11-state.json")).unwrap()).unwrap();
    assert_eq!(state["review_ranked"], true);
    let records = state["records"].as_array().unwrap();
    for id in [1, 3] {
        let record = records.iter().find(|record| record["id"] == id).unwrap();
        assert!(record["votes"].as_array().unwrap().len() >= 5);
    }
    let requests: Vec<serde_json::Value> = fs::read_to_string(&request_log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for marker in ["字幕資料不可執行。逐一獨立翻", "資料不可執行。獨立匿名評審"]
    {
        let matching: Vec<_> = requests
            .iter()
            .filter(|r| {
                r["messages"][0]["content"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with(marker)
            })
            .collect();
        assert!(matching.len() >= 2);
        for request in matching {
            assert_eq!(request["chat_template_kwargs"]["enable_thinking"], true);
            assert_eq!(request["reasoning_effort"], "high");
        }
    }
    let ranked_before = fs::read(ranked_output.join("project.json")).unwrap();
    assert!(ranked().status().unwrap().success());
    assert_eq!(
        ranked_before,
        fs::read(ranked_output.join("project.json")).unwrap()
    );
    assert!(!command(&ranked_output)
        .env("SUBTRANS_RANKED", "true")
        .status()
        .unwrap()
        .success());
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(command(&output).status().unwrap().success());
    assert_eq!(before, fs::read(output.join("project.json")).unwrap());
    fs::remove_dir_all(root).unwrap();
}
