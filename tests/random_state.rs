use proptest::prelude::*;
use subtitle_crew::{
    engine,
    model::{Cue, Edit, Project},
};

#[derive(Clone, Debug)]
enum Action {
    Request(usize),
    Reply(usize),
    Edit(&'static str),
    ToggleLock,
    Reload,
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        3 => (0..2usize).prop_map(Action::Request),
        4 => (0..2usize).prop_map(Action::Reply),
        2 => Just(Action::Edit("手改")),
        1 => Just(Action::Edit("")),
        2 => Just(Action::ToggleLock),
        1 => Just(Action::Reload),
    ]
}

proptest! {
    #[test]
    fn edits_survive_delayed_replies_and_reload(
        steps in prop::collection::vec((0..2usize, action()), 1..=96)
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project.json");
        let mut project = Project {
            cues: vec![Cue { id: 7, ..Default::default() }, Cue { id: 3, ..Default::default() }],
            ..Default::default()
        };
        let mut expected = project.cues.clone();
        let mut history = Vec::new();
        // 每句保留兩份請求，讓回覆可以亂序抵達或重送。
        let mut requests = [[None; 2]; 2];
        for (i, step) in steps {
            let cue = &mut expected[i];
            let id = cue.id;
            let write = match step {
                Action::Request(slot) => {
                    requests[i][slot] = Some(cue.version);
                    None
                }
                Action::Reply(slot) => requests[i][slot].map(|v| (v, "機翻")),
                Action::Edit(text) => Some((cue.version, text)),
                Action::ToggleLock => {
                    prop_assert!(engine::toggle_lock(&mut project, id));
                    cue.locked = !cue.locked;
                    cue.version += 1;
                    None
                }
                Action::Reload => {
                    engine::save(&path, &project).unwrap();
                    project = engine::load(&path).unwrap();
                    None
                }
            };
            if let Some((version, text)) = write {
                let accept = !cue.locked && cue.version == version;
                prop_assert_eq!(engine::apply_translation(&mut project, id, version, text.into()), accept);
                if accept {
                    history.push(Edit {
                        cue_id: id,
                        previous: cue.translation.clone(),
                        replacement: text.into(),
                        version,
                    });
                    cue.translation = text.into();
                    cue.version += 1;
                }
            }
            prop_assert_eq!(&project.cues, &expected);
            prop_assert_eq!(project.history.len(), history.len());
        }
        prop_assert_eq!(serde_json::to_value(&project.history).unwrap(), serde_json::to_value(history).unwrap());
    }
}
