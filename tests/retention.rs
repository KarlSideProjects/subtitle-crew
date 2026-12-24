use subtitle_crew::{
    engine,
    model::{Cue, Project},
    qa::{self, Term},
};

fn cue(id: usize, text: &str) -> Cue {
    Cue {
        id,
        original: text.into(),
        ..Default::default()
    }
}

#[test]
fn identifiers_are_scoped_to_source_and_user_overrides_win() {
    let cues = vec![
        cue(1, "The black Range Rover is on the M25 near SW1A 1AA."),
        cue(2, "The Black Range Rover is parked."),
        cue(3, "Contact team@example.org about CBRN and MI5."),
        cue(4, "BANG! Hello there."),
    ];
    let terms = qa::terms::retained_terms(&cues, &[]);
    for expected in ["Range Rover", "M25", "SW1A 1AA", "team@example.org", "CBRN"] {
        assert!(
            terms.iter().any(|term| term.source == expected),
            "missing {expected}"
        );
    }
    for unwanted in ["Black Range Rover", "MI5", "BANG", "Hello"] {
        assert!(!terms.iter().any(|term| term.source == unwanted));
    }
    assert!(qa::language::validate(
        &cues[0].original,
        "黑色 Range Rover 在 M25，靠近 SW1A 1AA。",
        &terms
    )
    .is_ok());
    assert!(qa::language::validate(
        &cues[0].original,
        "黑色 Range Rover 在 M26，靠近 SW1A 1AA。",
        &terms
    )
    .is_err());
    assert!(qa::language::validate("Nothing here", "這是 M25", &terms).is_err());
    assert!(qa::language::validate("MI5 is here", "軍情五處在這裡", &terms).is_ok());
    assert!(qa::language::validate("MI5 is here", "MI5 在這裡", &terms).is_ok());
    assert!(qa::language::validate("Hello there", "Hello 你好", &terms).is_err());
    let mut translated = cues[0].clone();
    translated.translation = "黑色 Range Rover 在 M25，靠近 SW1A 1AA。".into();
    assert!(qa::guard::validate(
        &[translated.clone()],
        1,
        "黑色 Range Rover 在 M26，靠近 SW1A 1AA。",
        &terms,
        &[]
    )
    .is_err());
    assert!(qa::guard::validate(
        &[translated],
        1,
        "黑色 Range Rover 在 M25，靠近 SW1A 1AA。",
        &terms,
        &[]
    )
    .is_ok());
    let url_cue = cue(9, "Visit https://example.org/M25");
    let url_terms = qa::terms::retained_terms(std::slice::from_ref(&url_cue), &[]);
    assert!(!url_terms.iter().any(|term| term.source == "M25"));
    assert!(qa::language::validate(
        &url_cue.original,
        "請造訪 https://example.org/M25",
        &url_terms
    )
    .is_ok());
    let road = vec![Term {
        source: "M25".into(),
        preferred: "M25".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    assert!(
        qa::language::validate(&url_cue.original, "請造訪 https://example.org/M25", &road).is_ok()
    );
    let explicit = vec![Term {
        source: "MI5".into(),
        preferred: "MI5".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    assert!(qa::language::validate("MI5 is here", "MI5 在這裡", &explicit).is_ok());
    let configured = vec![Term {
        source: "M25".into(),
        preferred: "環城公路".into(),
        aliases: vec![],
        forbidden: vec![],
    }];
    let terms = qa::terms::retained_terms(&cues, &configured);
    assert_eq!(terms.iter().filter(|term| term.source == "M25").count(), 1);
    assert_eq!(
        terms
            .iter()
            .find(|term| term.source == "M25")
            .unwrap()
            .preferred,
        "環城公路"
    );
    assert_eq!(
        serde_json::to_value(&terms).unwrap(),
        serde_json::to_value(qa::terms::retained_terms(&cues, &terms)).unwrap()
    );
}

#[test]
fn versions_reject_without_changing_project_and_save_rejects_invalid() {
    let mut project = Project {
        cues: vec![Cue {
            id: 1,
            version: u64::MAX - 1,
            ..Default::default()
        }],
        ..Default::default()
    };
    let before = serde_json::to_value(&project).unwrap();
    assert!(!engine::apply_translation(
        &mut project,
        1,
        u64::MAX - 1,
        "新譯文".into()
    ));
    assert!(!engine::toggle_lock(&mut project, 1));
    assert_eq!(before, serde_json::to_value(&project).unwrap());
    project.cues[0].version = u64::MAX;
    let path = std::env::temp_dir().join(format!("subtrans-invalid-{}", std::process::id()));
    assert!(engine::save(&path, &project).is_err());
    assert!(!path.exists());
}

#[test]
fn vehicle_names_need_adjacent_context() {
    let cues = vec![
        cue(1, "Suspect vehicle approaching Cultural Centre"),
        cue(2, "The Cultural Centre is near the vehicle"),
        cue(3, "Status Blue"),
        cue(4, "Status Blue"),
        cue(5, "Black Range Rover"),
        cue(6, "black Range Rover"),
    ];
    let terms = qa::terms::retained_terms(&cues, &[]);
    assert!(terms.iter().any(|term| term.source == "Range Rover"));
    for unwanted in ["Cultural Centre", "Status Blue", "Black Range Rover"] {
        assert!(!terms.iter().any(|term| term.source == unwanted));
    }
}
