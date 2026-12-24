use std::collections::{HashSet, VecDeque};
use subtitle_crew::{
    engine,
    model::{Cue, Edit, Project},
};

#[derive(Clone)]
struct State {
    project: Project,
    snapshots: [Option<u64>; 2],
    path: Vec<String>,
}

fn checked_apply(state: &mut State, i: usize, id: usize, version: u64, text: &str) -> String {
    let expected_endpoint = state.project.settings.endpoint.clone();
    let mut expected = state.project.clone();
    let cue = &mut expected.cues[i];
    let accept = id != 99 && !cue.locked && cue.version == version && cue.version < u64::MAX - 1;
    if accept {
        expected.history.push(Edit {
            cue_id: id,
            previous: cue.translation.clone(),
            replacement: text.into(),
            version: cue.version,
        });
        cue.translation = text.into();
        cue.version += 1;
    }
    let result = engine::apply_translation(&mut state.project, id, version, text.into());
    let label = format!("apply id={id} version={version} text={text:?}");
    let mut path = state.path.clone();
    path.push(label.clone());
    assert_eq!(result, accept, "shortest path {path:?}: acceptance differs");
    assert_eq!(
        serde_json::to_value(&state.project).unwrap(),
        serde_json::to_value(expected).unwrap(),
        "shortest path {path:?}: project differs"
    );
    assert_eq!(
        state.project.settings.endpoint, expected_endpoint,
        "shortest path {path:?}: endpoint differs"
    );
    label
}

#[test]
fn bounded() {
    let mut initial = State {
        project: Project {
            cues: vec![
                Cue {
                    id: 1,
                    version: 1,
                    ..Default::default()
                },
                Cue {
                    id: 2,
                    version: 3,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        snapshots: [None, None],
        path: vec![],
    };
    initial.project.settings.endpoint = "synthetic endpoint".into();
    let mut queue = VecDeque::from([initial]);
    let mut seen = HashSet::new();
    let mut transitions = 0;
    while let Some(state) = queue.pop_front() {
        let key = format!(
            "{}:{:?}",
            serde_json::to_string(&state.project).unwrap(),
            state.snapshots
        );
        if !seen.insert(key) || state.path.len() == 5 {
            continue;
        }
        for action in 0..11 {
            let mut next = state.clone();
            let label = match action {
                0..=1 => {
                    next.snapshots[action] = Some(next.project.cues[action].version);
                    format!("snapshot {}", action + 1)
                }
                2..=3 => {
                    let i = action - 2;
                    let version = next.project.cues[i].version;
                    checked_apply(&mut next, i, i + 1, version, "manual");
                    format!("manual {}", i + 1)
                }
                4..=5 => {
                    let i = action - 4;
                    let version = next.project.cues[i].version;
                    checked_apply(&mut next, i, i + 1, version, "");
                    format!("manual restore {}", i + 1)
                }
                6..=7 => {
                    let i = action - 6;
                    let cue = &mut next.project.cues[i];
                    let expected = cue.version < u64::MAX - 1;
                    if expected {
                        cue.locked = !cue.locked;
                        cue.version += 1;
                    }
                    let mut actual = state.project.clone();
                    assert_eq!(engine::toggle_lock(&mut actual, i + 1), expected);
                    assert_eq!(
                        serde_json::to_value(actual).unwrap(),
                        serde_json::to_value(&next.project).unwrap()
                    );
                    format!("toggle lock {}", i + 1)
                }
                _ => {
                    let i = if action == 9 { 1 } else { 0 };
                    let id = if action == 10 { 99 } else { i + 1 };
                    let version = next.snapshots[i].unwrap_or(0);
                    checked_apply(&mut next, i, id, version, "translated")
                }
            };
            assert_eq!(
                next.project.settings.endpoint, state.project.settings.endpoint,
                "path {:?}, action {label}: endpoint differs",
                state.path
            );
            transitions += 1;
            next.path.push(label);
            queue.push_back(next);
        }
    }
    println!("depth=5 states={} transitions={transitions}", seen.len());
}

#[test]
fn boundary_reload() {
    let mut project = Project {
        cues: vec![Cue {
            id: 1,
            version: u64::MAX - 1,
            ..Default::default()
        }],
        ..Default::default()
    };
    let path = std::env::current_dir().unwrap().join("boundary.json");
    engine::save(&path, &project).unwrap();
    project = engine::load(&path).expect("initial project must load");
    project.settings.endpoint = "synthetic endpoint".into();
    let endpoint = project.settings.endpoint.clone();
    let before = serde_json::to_value(&project).unwrap();
    assert!(!engine::apply_translation(
        &mut project,
        1,
        u64::MAX - 1,
        "translated".into()
    ));
    assert!(!engine::toggle_lock(&mut project, 1));
    assert_eq!(serde_json::to_value(&project).unwrap(), before);
    assert_eq!(project.settings.endpoint, endpoint);
    engine::save(&path, &project).unwrap();
    let loaded = engine::load(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(
        loaded.is_ok(),
        "MAX-1 -> apply -> save -> load failed: {:?}",
        loaded.as_ref().err()
    );
    assert_eq!(
        serde_json::to_value(loaded.unwrap()).unwrap(),
        serde_json::to_value(project).unwrap()
    );
}

#[test]
fn penultimate_reload() {
    let mut project = Project {
        cues: vec![Cue {
            id: 1,
            version: u64::MAX - 2,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(engine::apply_translation(
        &mut project,
        1,
        u64::MAX - 2,
        "translated".into()
    ));
    assert_eq!(project.cues[0].version, u64::MAX - 1);
    let path = std::env::current_dir().unwrap().join("penultimate.json");
    engine::save(&path, &project).unwrap();
    assert_eq!(
        serde_json::to_value(engine::load(&path).unwrap()).unwrap(),
        serde_json::to_value(project).unwrap()
    );
    std::fs::remove_file(&path).unwrap();
    let mut project = Project {
        cues: vec![Cue {
            id: 1,
            version: u64::MAX - 2,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(engine::toggle_lock(&mut project, 1));
    assert_eq!(project.cues[0].version, u64::MAX - 1);
    engine::save(&path, &project).unwrap();
    assert_eq!(
        serde_json::to_value(engine::load(&path).unwrap()).unwrap(),
        serde_json::to_value(project).unwrap()
    );
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn normal_reload() {
    let mut project = Project {
        cues: vec![Cue {
            id: 1,
            version: 1,
            ..Default::default()
        }],
        ..Default::default()
    };
    let path = std::env::current_dir().unwrap().join("normal.json");
    engine::save(&path, &project).unwrap();
    project = engine::load(&path).unwrap();
    assert!(engine::apply_translation(
        &mut project,
        1,
        1,
        "translated".into()
    ));
    engine::save(&path, &project).unwrap();
    let loaded = engine::load(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(loaded.is_ok(), "normal writeback must reload");
    assert_eq!(
        serde_json::to_value(loaded.unwrap()).unwrap(),
        serde_json::to_value(project).unwrap()
    );
}
