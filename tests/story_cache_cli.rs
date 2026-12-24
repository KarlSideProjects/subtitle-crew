use std::{
    fs,
    hash::{Hash, Hasher},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn examples() -> PathBuf {
    let executable = std::env::current_exe().unwrap();
    executable
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "debug"))
        .unwrap()
        .join("examples")
}

fn prompts(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn ordered_cache_bytes(value: &serde_json::Value) -> Vec<u8> {
    fn evidence(items: &serde_json::Value) -> String {
        let values: Vec<String> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let fields = ["id", "quote", "claim", "kind", "entity", "preferred"];
                format!(
                    "{{{}}}",
                    fields
                        .iter()
                        .map(|field| format!(
                            "\"{}\":{}",
                            field,
                            serde_json::to_string(&item[*field]).unwrap()
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect();
        format!("[{}]", values.join(","))
    }
    let fields = [
        "version",
        "executable",
        "model_revision",
        "identity",
        "scanned",
        "evidence",
        "conflicts",
        "rejected_evidence",
    ];
    format!(
        "{{{}}}",
        fields
            .iter()
            .map(|field| {
                let encoded = if *field == "evidence" || *field == "conflicts" {
                    evidence(&value[*field])
                } else {
                    serde_json::to_string(&value[*field]).unwrap()
                };
                format!("\"{}\":{}", field, encoded)
            })
            .collect::<Vec<_>>()
            .join(",")
    )
    .into_bytes()
}

fn cache_checksum(value: &serde_json::Value, ordered: bool) -> u64 {
    let bytes = if ordered {
        ordered_cache_bytes(value)
    } else {
        let mut sorted = value.clone();
        sorted.as_object_mut().unwrap().remove("checksum");
        sorted.sort_all_objects();
        serde_json::to_vec(&sorted).unwrap()
    };
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}

fn write_signed_cache(mut value: serde_json::Value, output: &Path, ordered: bool) {
    value["checksum"] = serde_json::json!(cache_checksum(&value, ordered));
    fs::write(output, serde_json::to_vec(&value).unwrap()).unwrap();
}

#[test]
fn cli_story_cache_reuses_only_verified_story_for_fresh_sample() {
    let root = std::env::temp_dir().join(format!(
        "studio-story-cache-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let log = root.join("prompts.jsonl");
    let fast = root.join("fast");
    fs::write(&fast, "").unwrap();
    let mut child = Command::new(examples().join("mock"))
        .env_clear()
        .arg("0")
        .env("SUBTRANS_MOCK_FAST_FILE", &fast)
        .env("SUBTRANS_MOCK_LOG", &log)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let _server = Server(child);
    let endpoint = format!("http://127.0.0.1:{}/v1/chat/completions", port.trim());
    let input = root.join("input.srt");
    fs::write(&input, "1\n00:00:01,000 --> 00:00:02,000\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nAnother line.\n\n3\n00:00:05,000 --> 00:00:06,000\nGood morning.\n").unwrap();
    let scan = root.join("scan");
    assert!(Command::new(examples().join("scan"))
        .env_clear()
        .arg(&input)
        .arg(&scan)
        .env("SUBTRANS_ENDPOINT", &endpoint)
        .env("SUBTRANS_MODEL", "mock")
        .status()
        .unwrap()
        .success());
    let first_sample = root.join("first.json");
    let second_sample = root.join("second.json");
    fs::write(&first_sample, r#"{"ids":[1]}"#).unwrap();
    fs::write(&second_sample, r#"{"ids":[2]}"#).unwrap();
    let cache = root.join("story.json");
    let command = |source: &Path, output: &Path, sample: &Path| {
        let mut cmd = Command::new(examples().join("acceptance"));
        cmd.env_clear()
            .arg(source)
            .arg(output)
            .env("SUBTRANS_ENDPOINT", &endpoint)
            .env("SUBTRANS_MODEL", "mock")
            .env("SUBTRANS_SCAN", scan.join("scan.json"))
            .env("SUBTRANS_FRESH_SAMPLE", "true")
            .env("SUBTRANS_SAMPLE", sample)
            .env("SUBTRANS_V11", "2")
            .env("SUBTRANS_DEEP", "true")
            .env("SUBTRANS_INDEPENDENT", "true")
            .env("SUBTRANS_STORY_MODEL_VERSION", "mock-v1")
            .env_remove("SUBTRANS_STORY_CACHE_IN")
            .env_remove("SUBTRANS_STORY_CACHE_OUT")
            .env_remove("SUBTRANS_DEEP_SEED");
        cmd
    };
    let first = root.join("first");
    assert!(command(&input, &first, &first_sample)
        .env("SUBTRANS_STORY_CACHE_OUT", &cache)
        .status()
        .unwrap()
        .success());
    let first_prompts = prompts(&log);
    assert!(first_prompts.iter().any(|p| p.contains("分析字幕故事")));
    let cached = read_json(&cache);
    let stored_checksum = cached["checksum"].as_u64().unwrap();
    let ordered = if cache_checksum(&cached, false) == stored_checksum {
        false
    } else {
        assert_eq!(cache_checksum(&cached, true), stored_checksum);
        true
    };
    assert_eq!(cached["scanned"], 3);
    let second = root.join("second");
    assert!(command(&input, &second, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .status()
        .unwrap()
        .success());
    let all = prompts(&log);
    let later = &all[first_prompts.len()..];
    assert!(!later.iter().any(|p| p.contains("分析字幕故事")));
    assert!(
        !later.is_empty(),
        "new sample must perform fresh model work"
    );
    let a = read_json(&first.join("project.json"));
    let b = read_json(&second.join("project.json"));
    assert_eq!(a["v11"]["evidence"], b["v11"]["evidence"]);
    assert_eq!(a["v11"]["conflicts"], b["v11"]["conflicts"]);
    assert!(!b["cues"][1]["translation"].as_str().unwrap().is_empty());
    assert_eq!(b["cues"][0]["translation"], "");
    assert_eq!(b["cues"][0]["locked"], true);
    assert_eq!(a["cues"][1]["translation"], "");

    // The mock emits no evidence; a signed synthetic record checks that import preserves it.
    let enriched = root.join("enriched.json");
    let mut enriched_value = cached.clone();
    enriched_value["evidence"] = serde_json::json!([{"id":1,"quote":"Hello there.","claim":"A greeting", "kind":"", "entity":"", "preferred":""}]);
    write_signed_cache(enriched_value.clone(), &enriched, ordered);
    let third = root.join("third");
    assert!(command(&input, &third, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &enriched)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        read_json(&third.join("project.json"))["v11"]["evidence"],
        enriched_value["evidence"]
    );
    // Resume is bound to cache direction, version, path, content, and checkpoint evidence.
    assert!(command(&input, &first, &first_sample)
        .env("SUBTRANS_STORY_CACHE_OUT", &cache)
        .output()
        .unwrap()
        .status
        .success());
    assert!(command(&input, &second, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .output()
        .unwrap()
        .status
        .success());
    let first_checkpoint = fs::read(first.join("project.json")).unwrap();
    let second_checkpoint = fs::read(second.join("project.json")).unwrap();
    assert!(!command(&input, &first, &first_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!command(&input, &first, &first_sample)
        .env("SUBTRANS_STORY_CACHE_OUT", &cache)
        .env("SUBTRANS_STORY_MODEL_VERSION", "mock-v2")
        .output()
        .unwrap()
        .status
        .success());
    assert!(!command(&input, &second, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &enriched)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!command(&input, &second, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .env("SUBTRANS_STORY_CACHE_OUT", root.join("also.json"))
        .output()
        .unwrap()
        .status
        .success());
    let legacy = root.join("legacy");
    assert!(command(&input, &legacy, &first_sample)
        .output()
        .unwrap()
        .status
        .success());
    let legacy_checkpoint = fs::read(legacy.join("project.json")).unwrap();
    assert!(!command(&input, &legacy, &first_sample)
        .env("SUBTRANS_STORY_CACHE_OUT", root.join("new-cache.json"))
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(
        fs::read(legacy.join("project.json")).unwrap(),
        legacy_checkpoint
    );
    let saved_cache = fs::read(&cache).unwrap();
    write_signed_cache(enriched_value.clone(), &cache, ordered);
    assert!(!command(&input, &first, &first_sample)
        .env("SUBTRANS_STORY_CACHE_OUT", &cache)
        .output()
        .unwrap()
        .status
        .success());
    assert!(!command(&input, &second, &second_sample)
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(
        fs::read(first.join("project.json")).unwrap(),
        first_checkpoint
    );
    assert_eq!(
        fs::read(second.join("project.json")).unwrap(),
        second_checkpoint
    );
    fs::write(&cache, saved_cache).unwrap();
    let changed = root.join("changed.srt");
    let original = fs::read_to_string(&input).unwrap();
    fs::write(
        &changed,
        original.replace("Hello there.", "Hello stranger."),
    )
    .unwrap();
    let changed_scan = root.join("changed-scan");
    assert!(Command::new(examples().join("scan"))
        .env_clear()
        .arg(&changed)
        .arg(&changed_scan)
        .env("SUBTRANS_ENDPOINT", &endpoint)
        .env("SUBTRANS_MODEL", "mock")
        .status()
        .unwrap()
        .success());
    assert!(
        !command(&changed, &root.join("wrong-source"), &second_sample)
            .env("SUBTRANS_SCAN", changed_scan.join("scan.json"))
            .env("SUBTRANS_STORY_CACHE_IN", &cache)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !command(&input, &root.join("wrong-settings"), &second_sample)
            .env("SUBTRANS_TEMPERATURE", "0.7")
            .env("SUBTRANS_STORY_CACHE_IN", &cache)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(!command(&input, &root.join("wrong-model"), &second_sample)
        .env("SUBTRANS_STORY_MODEL_VERSION", "mock-v2")
        .env("SUBTRANS_STORY_CACHE_IN", &cache)
        .output()
        .unwrap()
        .status
        .success());
    let corrupt = root.join("corrupt.json");
    fs::write(&corrupt, "{invalid").unwrap();
    assert!(
        !command(&input, &root.join("corrupt-output"), &second_sample)
            .env("SUBTRANS_STORY_CACHE_IN", &corrupt)
            .output()
            .unwrap()
            .status
            .success()
    );
    let incomplete = root.join("incomplete.json");
    let mut partial = cached.clone();
    partial["scanned"] = serde_json::json!(0);
    write_signed_cache(partial, &incomplete, ordered);
    assert!(
        !command(&input, &root.join("incomplete-output"), &second_sample)
            .env("SUBTRANS_STORY_CACHE_IN", &incomplete)
            .output()
            .unwrap()
            .status
            .success()
    );
    drop(_server);
    fs::remove_dir_all(root).unwrap();
}
