//! The style tools against a fake core: what each call sends (a style named by its id or its name), what it answers
//! (`list_styles` with a style: the record and each reference picture made small), and what a refusal tells the agent
//! to do next. Paths and names carry spaces and Korean.
use std::sync::{Arc, Mutex};

use base64::Engine;
use ovs_tools::{CallToolResult, ClientError, Core, CoreError, ToolSession};
use serde_json::{Map, Value, json};

type Sent = (String, String, Option<Value>);

#[derive(Clone, Default)]
struct FakeCore {
    sent: Arc<Mutex<Vec<Sent>>>,
    /// Answer this path with this error.
    fail: Arc<Mutex<Option<(String, CoreError)>>>,
    /// The pin `GET /api/styles` answers (a deleted style's by default).
    pin: Arc<Mutex<Option<Value>>>,
}

fn core_error(status: u16, code: &str, message: &str) -> CoreError {
    CoreError {
        status,
        code: code.into(),
        message: message.into(),
        item: None,
        link: None,
    }
}

impl FakeCore {
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
    fn fail_on(&self, path: &str, e: CoreError) {
        *self.fail.lock().unwrap() = Some((path.into(), e));
    }
    /// The body of the request to `path` (the last one).
    fn body(&self, path: &str) -> Value {
        self.sent()
            .into_iter()
            .rev()
            .find(|(_, p, _)| p == path)
            .and_then(|(_, _, b)| b)
            .unwrap_or_else(|| panic!("nothing sent to {path}: {:?}", self.sent()))
    }
    fn paths(&self) -> Vec<String> {
        self.sent().into_iter().map(|(_, p, _)| p).collect()
    }
}

fn record(id: &str, name: &str, version: u64) -> Value {
    json!({
        "id": id, "name": name, "version": version, "description": "bright city nights",
        "doc": "# Look\nNeon lights.", "words": {"look": "neon, wet streets"}, "data": {"loudness": -14},
        "refs": [
            {"file": "aa.png", "sha256": "aa", "kind": "look", "label": "the look"},
            {"file": "bb.jpg", "sha256": "bb", "kind": "cast", "label": "민지"}
        ],
        "needs": {"models": [{"id": "flux-dev", "name": "FLUX", "why": "pictures"}], "looks": [],
            "techniques": [], "voices": []},
        "change": "brighter", "at": "2026-12-11T00:00:00Z", "by": {"kind": "user", "name": "user"}
    })
}

impl Core for FakeCore {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        self.sent
            .lock()
            .unwrap()
            .push((method.into(), path.into(), body.cloned()));
        if let Some((p, e)) = self.fail.lock().unwrap().clone()
            && p == path
        {
            return Err(ClientError::Core(e));
        }
        let name = body
            .and_then(|b| b["name"].as_str())
            .unwrap_or("")
            .to_string();
        Ok(match path {
            "/api/control/claim" => json!({}),
            "/api/project" => json!({
                "dir": "C:\\Users\\me\\내 영상 프로젝트",
                "project": {"name": "영상 Test", "fps": 30, "mainSequence": "s1", "assets": {}}
            }),
            "/api/styles" if method == "GET" => json!({
                "styles": [
                    {"id": "neon", "name": "Neon 네온", "version": 3, "description": "bright city nights",
                     "look": "aa.png", "change": "brighter", "at": "2026-12-11T00:00:00Z"},
                    {"id": "plain-explainer", "name": "Plain explainer", "version": 1, "description": null,
                     "look": null, "change": null, "at": "2026-12-10T00:00:00Z"}
                ],
                "pin": self.pin.lock().unwrap().clone().unwrap_or_else(|| json!(
                    {"id": "old", "name": "Old style", "version": 2, "updateAvailable": false, "deleted": true}))
            }),
            "/api/styles" => json!({"id": "my-style", "name": name, "version": 1}),
            "/api/styles/sources" => {
                json!({"project": {"name": "영상 Test"}, "made": {}, "style": null})
            }
            "/api/styles/stop-using" => json!({"pin": null}),
            "/api/styles/import" => json!({"id": "shared", "name": "Shared 스타일", "version": 1}),
            p if p.starts_with("/api/styles/neon?") || p == "/api/styles/neon" => {
                let mut r = record("neon", "Neon 네온", 2);
                r["versions"] = json!([
                    {"version": 1, "change": "first", "at": "x", "by": null},
                    {"version": 2, "change": "brighter", "at": "y", "by": null}
                ]);
                r["have"] = json!({"models": [{"name": "FLUX", "installed": false}], "looks": [],
                    "techniques": []});
                r
            }
            "/api/styles/neon/edit" => {
                json!({"id": "neon", "name": "Neon 네온", "version": 4, "change": body.unwrap()["change"]})
            }
            "/api/styles/neon/copy" => json!({"id": "neon-2", "name": name, "version": 1}),
            "/api/styles/neon/rename" => json!({"id": "neon", "name": name, "version": 3}),
            "/api/styles/neon/use" => json!({"pin": {"id": "neon", "name": "Neon 네온",
                "version": body.and_then(|b| b["version"].as_u64()).unwrap_or(3),
                "updateAvailable": false, "deleted": false}}),
            "/api/styles/neon/export" => json!({"path": body.unwrap()["path"]}),
            other => panic!("unexpected {method} {other}"),
        })
    }

    async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        self.sent
            .lock()
            .unwrap()
            .push(("GET".into(), path.into(), None));
        match path {
            "/api/styles/neon/ref/aa.png?max=512" => Ok(b"small aa".to_vec()),
            "/api/styles/neon/ref/bb.jpg?max=512" => Err(ClientError::Core(core_error(
                500,
                "Internal",
                "ffmpeg is not installed",
            ))),
            other => panic!("unexpected bytes {other}"),
        }
    }

    async fn frame(
        &self,
        _sequence: Option<&str>,
        _at: i64,
        _width: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        Ok(vec![])
    }

    fn control_owner(&self) -> Option<String> {
        None
    }

    fn set_control_owner(&self, _owner: Option<String>) {}
}

fn args(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn text_of(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn ok(r: &CallToolResult) -> Value {
    assert_ne!(r.is_error, Some(true), "{}", text_of(r));
    serde_json::from_str(&r.content[0].as_text().unwrap().text).unwrap()
}

fn session() -> ToolSession {
    let s = ToolSession::new("external");
    s.set_actor(json!({"kind": "agent", "name": "Claude"}));
    s
}

fn agent() -> Value {
    json!({"kind": "agent", "name": "Claude"})
}

#[tokio::test]
async fn list_styles_lists_them_with_the_pin() {
    let core = FakeCore::default();
    let r = session().call(&core, "list_styles", args(json!({}))).await;
    let v = ok(&r);
    assert_eq!(v["styles"].as_array().unwrap().len(), 2);
    assert_eq!(v["styles"][0]["name"], "Neon 네온");
    assert_eq!(v["pin"]["id"], "old");
    // The pinned style was deleted: what to do is said.
    assert!(v["next"].as_str().unwrap().contains("use_style"), "{v}");
    // A read: no control is claimed.
    assert_eq!(core.paths(), vec!["/api/styles"]);
}

/// With a style (its name, in any case): the record, what this PC has of its needs, and each reference picture made
/// at most 512 px (asked of the core with `?max=512`), each after a line naming it; one that cannot be made says why.
#[tokio::test]
async fn list_styles_with_a_style_shows_its_pictures_small() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "list_styles",
            args(json!({"style": "  neon 네온 ", "version": 2})),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["id"], "neon");
    assert_eq!(v["doc"], "# Look\nNeon lights.");
    assert_eq!(v["words"]["look"], "neon, wet streets");
    assert_eq!(v["have"]["models"][0]["installed"], false);
    assert_eq!(v["versions"].as_array().unwrap().len(), 2);
    assert!(
        v["next"].as_str().unwrap().contains("FLUX"),
        "the missing model is said: {v}"
    );
    let paths = core.paths();
    assert!(
        paths.contains(&"/api/styles/neon?version=2".to_string()),
        "{paths:?}"
    );
    assert!(paths.contains(&"/api/styles/neon/ref/aa.png?max=512".to_string()));
    let images: Vec<_> = r.content.iter().filter_map(|c| c.as_image()).collect();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].mime_type, "image/png");
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(&images[0].data)
            .unwrap(),
        b"small aa"
    );
    let all = text_of(&r);
    assert!(all.contains("refs[0]") && all.contains("the look"), "{all}");
    assert!(
        all.contains("refs[1]") && all.contains("ffmpeg is not installed"),
        "{all}"
    );
}

#[tokio::test]
async fn list_styles_names_an_unknown_style_and_where_to_look() {
    let core = FakeCore::default();
    core.fail_on(
        "/api/styles/nope",
        core_error(404, "StyleNotFound", "there is no style nope."),
    );
    let r = session()
        .call(&core, "list_styles", args(json!({"style": "nope"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(
        t.contains("there is no style nope.") && t.contains("list_styles"),
        "{t}"
    );
}

#[tokio::test]
async fn create_style_sends_the_draft_and_from_project() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "create_style",
            args(json!({
                "name": "My style 스타일", "description": "d", "doc": "# How\nOne sentence, one scene.",
                "words": {"look": "paper doodle"}, "data": {"fps": 30},
                "refs": [
                    {"path": "C:\\참고 그림\\cast 1.png", "kind": "cast", "label": "민지"},
                    {"asset": "a1", "kind": "look"},
                    {"styleRef": {"style": "Neon 네온", "file": "aa.png"}}
                ],
                "needs": {"models": [{"name": "FLUX", "why": "pictures"}]},
                "change": "first", "fromProject": true
            })),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["id"], "my-style");
    assert!(v["next"].as_str().unwrap().contains("use_style"), "{v}");
    let b = core.body("/api/styles");
    assert_eq!(b["actor"], agent());
    assert_eq!(b["name"], "My style 스타일");
    assert_eq!(b["doc"], "# How\nOne sentence, one scene.");
    assert_eq!(b["words"], json!({"look": "paper doodle"}));
    assert_eq!(b["data"], json!({"fps": 30}));
    assert_eq!(b["needs"]["models"][0]["name"], "FLUX");
    assert_eq!(b["change"], "first");
    // Another style's picture is named by its id, whichever the agent gave.
    assert_eq!(
        b["refs"][2],
        json!({"styleRef": {"style": "neon", "file": "aa.png"}})
    );
    assert_eq!(b["refs"][0]["path"], "C:\\참고 그림\\cast 1.png");
    assert_eq!(
        b["from"],
        json!({"project": {"name": "영상 Test", "dir": "C:\\Users\\me\\내 영상 프로젝트"}})
    );
    assert!(b.get("fromProject").is_none(), "{b}");
}

#[tokio::test]
async fn create_style_without_from_project_sends_no_from() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "create_style",
            args(json!({"name": "Plain", "doc": "x"})),
        )
        .await;
    ok(&r);
    let b = core.body("/api/styles");
    assert!(b.get("from").is_none(), "{b}");
    assert!(!core.paths().contains(&"/api/project".to_string()));
}

#[tokio::test]
async fn a_taken_name_says_to_ask_for_another_or_edit_that_style() {
    let core = FakeCore::default();
    core.fail_on(
        "/api/styles",
        core_error(
            409,
            "StyleExists",
            "A style named Neon 네온 is there already: choose another name.",
        ),
    );
    let r = session()
        .call(
            &core,
            "create_style",
            args(json!({"name": "neon 네온", "doc": "x"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(
        t.starts_with("A style named Neon 네온 is there already"),
        "{t}"
    );
    assert!(
        t.contains("edit_style") && t.contains("ask the user"),
        "{t}"
    );
}

#[tokio::test]
async fn after_stop_a_style_write_says_so_plainly() {
    let core = FakeCore::default();
    let stop = "The user pressed Stop in OVS. Stop editing.";
    for (tool, path, a) in [
        (
            "create_style",
            "/api/styles",
            json!({"name": "x", "doc": "x"}),
        ),
        (
            "edit_style",
            "/api/styles/neon/edit",
            json!({"style": "neon", "doc": "y", "change": "c"}),
        ),
        (
            "use_style",
            "/api/styles/neon/use",
            json!({"style": "neon"}),
        ),
        (
            "import_style",
            "/api/styles/import",
            json!({"path": "C:\\공유\\a.ovsstyle"}),
        ),
    ] {
        core.fail_on(path, core_error(409, "Stopped", stop));
        let r = session().call(&core, tool, args(a)).await;
        assert_eq!(r.is_error, Some(true), "{tool}");
        assert_eq!(text_of(&r), stop, "{tool}");
    }
}

#[tokio::test]
async fn edit_style_resolves_the_name_and_sends_the_change() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "edit_style",
            args(json!({
                "style": "NEON 네온", "doc": "# Look\nBrighter.",
                "refs": [{"file": "aa.png", "kind": "look"}, {"path": "D:\\새 그림.webp"}],
                "change": "brighter look"
            })),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["version"], 4);
    assert!(v["next"].as_str().unwrap().contains("use_style"), "{v}");
    let b = core.body("/api/styles/neon/edit");
    assert_eq!(b["change"], "brighter look");
    assert_eq!(b["doc"], "# Look\nBrighter.");
    assert_eq!(b["refs"][0], json!({"file": "aa.png", "kind": "look"}));
    assert_eq!(b["actor"], agent());
    assert!(b.get("style").is_none(), "{b}");
    // change is required.
    let r = session()
        .call(
            &core,
            "edit_style",
            args(json!({"style": "neon", "doc": "z"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(
        text_of(&r).contains("Required at change"),
        "{}",
        text_of(&r)
    );
}

#[tokio::test]
async fn save_style_as_copies_a_version_under_a_new_name() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "save_style_as",
            args(json!({"style": "Neon 네온", "name": "Neon night", "version": 1, "words": {"look": "night"}})),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["id"], "neon-2");
    let b = core.body("/api/styles/neon/copy");
    assert_eq!(b["name"], "Neon night");
    assert_eq!(b["version"], 1);
    assert_eq!(b["words"], json!({"look": "night"}));
    assert_eq!(b["actor"], agent());
}

#[tokio::test]
async fn use_style_pins_and_null_stops_using() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "use_style",
            args(json!({"style": "Neon 네온", "version": 2})),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["pin"]["version"], 2);
    assert_eq!(
        core.body("/api/styles/neon/use"),
        json!({"version": 2, "actor": agent()})
    );
    let r = session()
        .call(&core, "use_style", args(json!({"style": null})))
        .await;
    let v = ok(&r);
    assert_eq!(v["pin"], Value::Null);
    assert_eq!(
        core.body("/api/styles/stop-using"),
        json!({"actor": agent()})
    );
    // A version goes with a style.
    let r = session()
        .call(
            &core,
            "use_style",
            args(json!({"style": null, "version": 2})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    // Neither a name nor null.
    let r = session()
        .call(&core, "use_style", args(json!({"style": 5})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let r = session().call(&core, "use_style", args(json!({}))).await;
    assert_eq!(r.is_error, Some(true));
}

/// The deleted style this project still uses is named by its last name; using it again says how to go on.
#[tokio::test]
async fn use_style_on_a_deleted_style_says_to_stop_using_it() {
    let core = FakeCore::default();
    core.fail_on(
        "/api/styles/old/use",
        core_error(
            404,
            "StyleDeleted",
            "the style Old style this project uses was deleted: stop using it, or choose another style or save a \
             new one.",
        ),
    );
    let r = session()
        .call(&core, "use_style", args(json!({"style": "old style"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(
        t.contains("was deleted") && t.contains("\"style\": null"),
        "{t}"
    );
}

/// Reading the deleted style this project uses: the core answers `StyleDeleted`; the next step is to stop using it.
#[tokio::test]
async fn list_styles_on_the_deleted_pinned_style_says_to_stop_using_it() {
    let core = FakeCore::default();
    core.fail_on(
        "/api/styles/old?version=2",
        core_error(
            404,
            "StyleDeleted",
            "the style Old style this project uses was deleted: stop using it, or choose another style or save a \
             new one.",
        ),
    );
    let r = session()
        .call(&core, "list_styles", args(json!({"style": "Old style"})))
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(t.starts_with("the style Old style"), "{t}");
    assert!(
        t.contains("Stop using it: use_style({\"style\": null})"),
        "{t}"
    );
}

#[tokio::test]
async fn rename_style_keeps_the_id() {
    let core = FakeCore::default();
    let r = session()
        .call(
            &core,
            "rename_style",
            args(json!({"style": "neon 네온", "name": "Neon city"})),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["id"], "neon");
    assert!(v["next"].as_str().unwrap().contains("neon"), "{v}");
    assert_eq!(
        core.body("/api/styles/neon/rename"),
        json!({"name": "Neon city", "actor": agent()})
    );
    core.fail_on(
        "/api/styles/neon/rename",
        core_error(
            409,
            "StyleExists",
            "A style named Plain explainer is there already: choose another name.",
        ),
    );
    let r = session()
        .call(
            &core,
            "rename_style",
            args(json!({"style": "neon", "name": "plain explainer"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("ask the user"), "{}", text_of(&r));
}

#[tokio::test]
async fn export_style_writes_a_file_and_a_taken_path_says_so() {
    let core = FakeCore::default();
    let path = "C:\\Users\\me\\공유 폴더\\Neon 네온.ovsstyle";
    let r = session()
        .call(
            &core,
            "export_style",
            args(json!({"style": "Neon 네온", "path": path, "version": 2})),
        )
        .await;
    let v = ok(&r);
    assert_eq!(v["path"], path);
    assert!(v["next"].as_str().unwrap().contains("import_style"), "{v}");
    assert_eq!(
        core.body("/api/styles/neon/export"),
        json!({"path": path, "version": 2, "actor": agent()})
    );
    // A read of the store: no control is claimed.
    assert!(!core.paths().contains(&"/api/control/claim".to_string()));
    core.fail_on(
        "/api/styles/neon/export",
        core_error(409, "Exists", "there is a file at that path already."),
    );
    let r = session()
        .call(
            &core,
            "export_style",
            args(json!({"style": "neon", "path": path})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    assert!(text_of(&r).contains("another path"), "{}", text_of(&r));
}

#[tokio::test]
async fn import_style_brings_one_in_and_a_taken_name_offers_the_next() {
    let core = FakeCore::default();
    let path = "C:\\Users\\me\\받은 파일\\Shared 스타일.ovsstyle";
    let v = ok(&session()
        .call(&core, "import_style", args(json!({"path": path})))
        .await);
    assert_eq!(v["id"], "shared");
    assert_eq!(
        core.body("/api/styles/import"),
        json!({"path": path, "actor": agent()})
    );
    core.fail_on(
        "/api/styles/import",
        core_error(
            409,
            "StyleExists",
            "A style named Shared 스타일 is there already: import it under another name, such as Shared 스타일 (2).",
        ),
    );
    let r = session()
        .call(
            &core,
            "import_style",
            args(json!({"path": path, "name": "Shared 스타일"})),
        )
        .await;
    assert_eq!(r.is_error, Some(true));
    let t = text_of(&r);
    assert!(t.contains("Shared 스타일 (2)") && t.contains("name"), "{t}");
}

#[tokio::test]
async fn get_style_sources_reads_what_the_project_offers() {
    let core = FakeCore::default();
    let v = ok(&session()
        .call(&core, "get_style_sources", args(json!({})))
        .await);
    assert_eq!(v["project"]["name"], "영상 Test");
    assert_eq!(core.paths(), vec!["/api/styles/sources"]);
}

/// Strict keys, as the look and technique tools: an unknown key (top level, in a picture, in needs) is refused
/// before anything is sent. The reads are reads.
#[test]
fn style_tools_refuse_unknown_keys_and_reads_are_reads() {
    use ovs_tools::{READ_TOOLS, check_args};
    let bad = |name: &str, v: Value| check_args(name, &args(v)).is_some();
    assert!(bad("list_styles", json!({"id": "neon"})));
    assert!(bad(
        "create_style",
        json!({"name": "a", "doc": "x", "overwrite": true})
    ));
    assert!(bad(
        "create_style",
        json!({"name": "a", "doc": "x", "refs": [{"path": "C:\\a.png", "weight": 1}]})
    ));
    // A new style keeps no pictures yet: {file} is for edit_style and save_style_as.
    assert!(bad(
        "create_style",
        json!({"name": "a", "doc": "x", "refs": [{"file": "aa.png"}]})
    ));
    assert!(bad(
        "create_style",
        json!({"name": "a", "doc": "x", "needs": {"model": []}})
    ));
    assert!(bad(
        "create_style",
        json!({"name": "a", "doc": "x", "refs": [{"path": "C:\\a.png", "kind": "hero"}]})
    ));
    assert!(!bad(
        "edit_style",
        json!({"style": "neon", "refs": [{"file": "aa.png"}], "change": "c"})
    ));
    assert!(bad(
        "edit_style",
        json!({"style": "neon", "name": "b", "change": "c"})
    ));
    assert!(bad(
        "save_style_as",
        json!({"style": "neon", "name": "b", "from": {}})
    ));
    assert!(bad("use_style", json!({"style": "neon", "pin": true})));
    assert!(bad(
        "rename_style",
        json!({"style": "neon", "name": "b", "x": 1})
    ));
    assert!(bad(
        "export_style",
        json!({"style": "neon", "path": "C:\\a", "overwrite": true})
    ));
    assert!(bad(
        "import_style",
        json!({"path": "C:\\a", "replace": true})
    ));
    assert!(bad("get_style_sources", json!({"project": "x"})));
    assert!(bad("list_styles", json!({"style": "neon", "version": 0})));
    for t in ["list_styles", "get_style_sources", "export_style"] {
        assert!(READ_TOOLS.contains(&t), "{t}");
    }
    for t in [
        "create_style",
        "edit_style",
        "save_style_as",
        "use_style",
        "rename_style",
        "import_style",
    ] {
        assert!(!READ_TOOLS.contains(&t), "{t}");
    }
}

/// When this project uses the style, list_styles shows the version it uses (not the newest) unless asked for
/// another, and says a newer one exists (offered, never moved by itself).
#[tokio::test]
async fn list_styles_shows_the_version_this_project_uses() {
    let core = FakeCore::default();
    *core.pin.lock().unwrap() = Some(json!({"id": "neon", "name": "Neon 네온", "version": 2,
        "updateAvailable": true, "deleted": false}));
    let v = ok(&session().call(&core, "list_styles", args(json!({}))).await);
    let next = v["next"].as_str().unwrap();
    assert!(
        next.contains("version 2") && next.contains("newer"),
        "{next}"
    );
    let r = session()
        .call(&core, "list_styles", args(json!({"style": "neon"})))
        .await;
    let v = ok(&r);
    assert!(
        core.paths()
            .contains(&"/api/styles/neon?version=2".to_string()),
        "{:?}",
        core.paths()
    );
    let next = v["next"].as_str().unwrap();
    assert!(
        next.contains("uses version 2") && next.contains("newest is 3"),
        "{next}"
    );
    // Its pictures come without their hashes (the file names them).
    assert!(v["refs"][0].get("sha256").is_none(), "{v}");
    // Another version, asked for.
    session()
        .call(
            &core,
            "list_styles",
            args(json!({"style": "neon", "version": 1})),
        )
        .await;
    assert!(
        core.paths()
            .contains(&"/api/styles/neon?version=1".to_string())
    );
}

/// `get_guide` names the `styles` topic, so an agent knows to read it before making, following or sharing a style.
#[test]
fn get_guide_names_the_styles_topic() {
    let guide = ovs_tools::TOOLS_JSON
        .iter()
        .find(|t| t["name"] == "get_guide")
        .expect("get_guide");
    let d = guide["description"].as_str().unwrap();
    assert!(d.contains("styles ("), "{d}");
}

/// Fix round 1: an edit builds on the newest version and a given field replaces that field whole (the store's
/// `edit` and `copy`); save-as starts from the newest unless `version` names the project's; `get_status` names the
/// style the project uses.
#[test]
fn descriptions_say_what_an_edit_replaces_and_where_the_pin_is() {
    let desc = |name: &str| {
        ovs_tools::TOOLS_JSON
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{name}"))["description"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let edit = desc("edit_style");
    for want in [
        "a field you give replaces it whole",
        "doc is the whole document, words every key",
        "a picture it keeps given as {file}",
        "builds on the newest version",
    ] {
        assert!(edit.contains(want), "{want} in {edit}");
    }
    let save_as = desc("save_style_as");
    for want in ["replaces that field whole", "pass it as version"] {
        assert!(save_as.contains(want), "{want} in {save_as}");
    }
    let status = desc("get_status");
    assert!(
        status.contains("style (the style this project uses"),
        "{status}"
    );
    // The conversations get_style_sources answers are cut, the newest kept.
    let sources = desc("get_style_sources");
    assert!(sources.contains("cut to the newest 200 KB"), "{sources}");
}
