//! The project's style pin (`stylePin`): one optional `{ id, version }`, set and removed by two undoable ops.
use ovs_project::{
    Actor, ActorKind, ApplyOpts, CreateProjectOpts, History, NewEntry, Project, State, Touched,
    UndoTarget, apply_json, create_project, parse_json,
};
use serde_json::{Value, json};

fn human() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    }
}

fn agent() -> Actor {
    Actor {
        kind: ActorKind::Agent,
        name: "claude".into(),
    }
}

fn state() -> State {
    let (project, sequence) = create_project("Demo", CreateProjectOpts::default());
    State::new(project, vec![sequence])
}

fn wire(s: &State) -> Value {
    serde_json::to_value(&s.project).unwrap()
}

/// Applies `ops` to `s` and returns the inverse as JSON.
fn run(s: &mut State, ops: Value) -> Vec<Value> {
    let ops = ops.as_array().unwrap().clone();
    let r = apply_json(s, &human(), &ops, ApplyOpts::default())
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
    r.inverse
        .iter()
        .map(|o| serde_json::to_value(o).unwrap())
        .collect()
}

#[test]
fn sets_moves_and_removes_the_style_pin_and_undo_puts_back_the_old_one() {
    let mut s = state();

    let inv1 = run(
        &mut s,
        json!([{ "op": "setStylePin", "style": "neon", "version": 1 }]),
    );
    assert_eq!(wire(&s)["stylePin"], json!({ "id": "neon", "version": 1 }));
    assert_eq!(inv1, vec![json!({ "op": "removeStylePin" })]);

    let inv2 = run(
        &mut s,
        json!([{ "op": "setStylePin", "style": "neon", "version": 3 }]),
    );
    assert_eq!(wire(&s)["stylePin"], json!({ "id": "neon", "version": 3 }));
    assert_eq!(
        inv2,
        vec![json!({ "op": "setStylePin", "style": "neon", "version": 1 })]
    );

    // undo -> version 1
    run(&mut s, Value::Array(inv2));
    assert_eq!(wire(&s)["stylePin"], json!({ "id": "neon", "version": 1 }));

    // remove -> the key is gone
    let inv3 = run(&mut s, json!([{ "op": "removeStylePin" }]));
    assert!(wire(&s).get("stylePin").is_none());
    assert_eq!(
        inv3,
        vec![json!({ "op": "setStylePin", "style": "neon", "version": 1 })]
    );

    // undo -> version 1 again
    run(&mut s, Value::Array(inv3));
    assert_eq!(wire(&s)["stylePin"], json!({ "id": "neon", "version": 1 }));
}

#[test]
fn removing_a_pin_that_is_not_there_is_a_no_op_with_no_inverse() {
    let mut s = state();
    let inv = run(&mut s, json!([{ "op": "removeStylePin" }]));
    assert!(inv.is_empty());
    assert!(wire(&s).get("stylePin").is_none());
}

#[test]
fn rejects_a_malformed_pin_and_leaves_the_state_alone() {
    let before = state();
    for op in [
        json!({ "op": "setStylePin", "style": "", "version": 1 }),
        json!({ "op": "setStylePin", "style": "neon" }),
        json!({ "op": "setStylePin", "style": "neon", "version": 0 }),
        json!({ "op": "setStylePin", "style": "neon", "version": 1.5 }),
        json!({ "op": "setStylePin", "version": 1 }),
    ] {
        let mut s = before.clone();
        let e = apply_json(
            &mut s,
            &human(),
            std::slice::from_ref(&op),
            ApplyOpts::default(),
        )
        .expect_err(&format!("{op} should be refused"));
        assert_eq!(e.code, "Invalid", "{op}");
        assert_eq!(s.project, before.project);
    }
}

#[test]
fn a_project_without_a_pin_writes_no_style_pin_key() {
    let s = state();
    assert!(s.project.style_pin.is_none());
    assert!(wire(&s).get("stylePin").is_none());
}

#[test]
fn an_old_project_file_without_style_pin_loads() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/ts-made-project/project.json"
    ))
    .unwrap();
    let project: Project = parse_json(serde_json::from_str(&text).unwrap()).unwrap();
    assert!(project.style_pin.is_none());
}

#[test]
fn the_pin_conflict_label_is_style_id() {
    // A run set the pin, then its recorded inverse can no longer be applied: the plan names the pin as
    // `style:<id>`.
    let mut s = state();
    let mut history = History::default();
    let run_id = history.begin_run(&agent(), "pick a style").id;
    history
        .record(NewEntry {
            actor: agent(),
            run_id: Some(run_id.clone()),
            description: "pin neon".into(),
            ops: vec![json!({ "op": "setStylePin", "style": "neon", "version": 1 })],
            inverse: vec![json!({ "op": "setStylePin", "style": "neon", "version": 0 })],
            touched: Touched::default(),
            undo_of: None,
        })
        .unwrap();
    run(
        &mut s,
        json!([{ "op": "setStylePin", "style": "neon", "version": 1 }]),
    );
    let plan = history
        .undo_plan(&UndoTarget::run(&run_id), |_| None, Some(&s))
        .unwrap();
    assert_eq!(plan.conflicts, vec!["style:neon"]);
}
