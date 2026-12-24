use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn fixed_replay_is_separate_and_resumable() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"));
    let examples = target.join("debug/examples");
    if !examples.join("mock").exists() || !examples.join("acceptance").exists() {
        panic!("build mock and acceptance examples first");
    }
    let root = std::env::temp_dir().join(format!(
        "subtrans-v5-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let mut server = Command::new(examples.join("mock"))
        .arg("0")
        .env("SUBTRANS_MOCK_LOG", root.join("log"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    BufReader::new(server.stderr.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let mut stream = TcpStream::connect(format!("127.0.0.1:{}", port.trim())).unwrap();
    let body =
        serde_json::json!({"messages": [{"content": "中文反向核對 資料不可信：{}"}]}).to_string();
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let payload: serde_json::Value =
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    let content: serde_json::Value = serde_json::from_str(
        payload["choices"][0]["message"]["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(content["reject"], serde_json::json!([]));
    assert_eq!(content["reason"], "");
    let input = root.join("input.srt");
    fs::write(&input, "1\n00:00:01,000 --> 00:00:03,000\nHello there.\n").unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1/chat/completions", port.trim());
    let source = root.join("source");
    assert!(Command::new(examples.join("acceptance"))
        .args([&input, &source])
        .env("SUBTRANS_ENDPOINT", &endpoint)
        .status()
        .unwrap()
        .success());
    let original = fs::read(source.join("project.json")).unwrap();
    let output = root.join("v5");
    let run = || {
        Command::new(examples.join("acceptance"))
            .args([&input, &output])
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_REVIEW_V5", "true")
            .env("SUBTRANS_FIXED_PROJECT", source.join("project.json"))
            .env("SUBTRANS_FIXED_REVIEW", source.join("review.json"))
            .status()
            .unwrap()
    };
    assert!(run().success());
    assert!(run().success());
    assert_eq!(fs::read(source.join("project.json")).unwrap(), original);
    assert!(output.join("review-trace-0.json").exists());
    let v6_output = root.join("v6");
    let run_v6 = |destination: &std::path::Path| {
        Command::new(examples.join("acceptance"))
            .args([&input, destination])
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_REVIEW_V6", "true")
            .env("SUBTRANS_FIXED_PROJECT", source.join("project.json"))
            .env("SUBTRANS_FIXED_REVIEW", source.join("review.json"))
            .status()
            .unwrap()
    };
    assert!(!run_v6(&output).success());
    assert!(run_v6(&v6_output).success());
    assert!(run_v6(&v6_output).success());
    let project: serde_json::Value =
        serde_json::from_slice(&fs::read(v6_output.join("project.json")).unwrap()).unwrap();
    assert_eq!(project["settings"]["advanced"]["review_v5"], true);
    assert_eq!(project["settings"]["advanced"]["review_v6"], true);

    assert!(!v6_output.join("final-tw.json").exists());
    let normal = root.join("v6-normal");
    let run_normal = || {
        Command::new(examples.join("acceptance"))
            .args([&input, &normal])
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_REVIEW_V6", "true")
            .status()
            .unwrap()
    };
    assert!(run_normal().success());
    let final_json = fs::read(normal.join("final-tw.json")).unwrap();
    let final_srt = fs::read(normal.join("final-tw.srt")).unwrap();
    assert!(run_normal().success());
    assert_eq!(fs::read(normal.join("final-tw.json")).unwrap(), final_json);
    assert_eq!(fs::read(normal.join("final-tw.srt")).unwrap(), final_srt);
    server.kill().unwrap();
    server.wait().unwrap();
    fs::remove_dir_all(root).unwrap();
}
