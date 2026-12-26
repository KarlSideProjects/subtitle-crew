#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, sync::atomic::AtomicBool};
use subtitle_crew::{engine::TranslationConfig, hybrid, model::Cue};

#[test]
fn rejects_false_success_and_accepts_complete_output() {
    let dir = std::env::temp_dir().join(format!("hybrid-process-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let command = dir.join("subtrans");
    std::env::set_var("SUBTRANS_CMD", &command);
    let config = TranslationConfig {
        endpoint: hybrid::LOCAL_ENDPOINT.into(),
        model: "test".into(),
        key: String::new(),
        terms: vec![],
        characters: vec![],
        summary: String::new(),
        instructions: String::new(),
        max_batch_chars: 100,
        max_output_tokens: 100,
        review_endpoint: String::new(),
        review_model: String::new(),
        review_key: String::new(),
        manual_review: Default::default(),
        limits: Default::default(),
    };
    let cues: Vec<_> = (0..2)
        .map(|i| Cue {
            id: i + 1,
            start_ms: i as u64 * 2000,
            end_ms: i as u64 * 2000 + 1000,
            original: format!("source {i}"),
            ..Default::default()
        })
        .collect();
    let complete = "echo 'INFO: Translation status: completed (2/2 lines translated)'";
    for (body, ok) in [
        (format!("cp \"$1\" \"$3\"\n{complete}"), true),
        (
            format!("cp \"$1\" \"$3\"\n{complete}\necho 'ERROR: synthetic failure' >&2"),
            false,
        ),
        ("cp \"$1\" \"$3\"".into(), false),
        (format!("sed '/^2$/,$d' \"$1\" > \"$3\"\n{complete}"), false),
        (
            format!("sed 's/source 1/ /' \"$1\" > \"$3\"\n{complete}"),
            false,
        ),
        (format!("cp \"$1\" \"$3\"\n{complete}\nexit 1"), false),
    ] {
        fs::write(&command, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&command, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            hybrid::draft(&cues, &config, &AtomicBool::new(false), |_| {}).is_ok(),
            ok,
            "{body}"
        );
    }
    std::env::remove_var("SUBTRANS_CMD");
    fs::remove_dir_all(dir).unwrap();
}
