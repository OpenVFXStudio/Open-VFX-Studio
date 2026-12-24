//! A file's letters put together (é, 한) or taken apart (e + ´, ㅎ + ㅏ + ㄴ) on the way between a Mac and another computer.
use std::fs;
use std::path::PathBuf;

use ovs_project::{Actor, ActorKind, ApplyOpts, CreateProjectOpts, State, Store, apply_json};
use serde_json::{Value, json};

const TOGETHER: &str = "\u{d55c} \u{e9}";
const APART: &str = "\u{1112}\u{1161}\u{11ab} e\u{301}";

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ovs-names-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let f = Folder(dir);
        f.store()
            .init("Demo", CreateProjectOpts::default())
            .unwrap();
        f
    }
    fn store(&self) -> Store {
        Store::new(&self.0)
    }
    fn file(&self, rel: &str) {
        let file = self.0.join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "x").unwrap();
    }
    fn put(&self, ops: &[Value]) {
        let mut st = self.store().load().unwrap().state;
        let actor = Actor {
            kind: ActorKind::Human,
            name: "josh".into(),
        };
        let r = apply_json(&mut st, &actor, ops, ApplyOpts::default()).unwrap();
        self.store().save(&st, &r.dirty_sequences).unwrap();
    }
    fn open(&self) -> State {
        self.store().open().unwrap().state
    }
    fn found(&self, st: &State, id: &str) -> bool {
        let a = &st.project.assets[id];
        a.missing.is_none() && self.0.join(&a.path).is_file()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn add(id: &str, path: &str) -> Value {
    json!({ "op": "addAsset", "asset": { "id": id, "path": path, "kind": "video", "durationFrames": 90, "srcFps": 30,
        "width": 1280, "height": 720, "hasAudio": true, "vfr": false, "proxy": null, "meta": {} } })
}

#[test]
fn a_file_is_found_whichever_way_its_letters_are_written() {
    let f = Folder::new("both");
    f.file(&format!("media/{TOGETHER}/{TOGETHER}.mp4"));
    f.file(&format!("assets/{APART}.mp4"));
    f.put(&[
        add("a1", &format!("media/{APART}/{APART}.mp4")),
        add("a2", &format!("assets/{TOGETHER}.mp4")),
        add("a3", &format!("assets/{TOGETHER} gone.mp4")),
    ]);
    let st = f.open();
    assert!(f.found(&st, "a1"), "{:?}", st.project.assets["a1"]);
    assert!(f.found(&st, "a2"), "{:?}", st.project.assets["a2"]);
    let gone = &st.project.assets["a3"];
    assert_eq!(gone.missing, Some(true));
    assert_eq!(gone.path, format!("assets/{TOGETHER} gone.mp4"));
    // Saved as the files are named, so the next one that reads it needs no search.
    f.store().save(&st, &[]).unwrap();
    let kept: Value = serde_json::from_slice(&fs::read(f.0.join("project.json")).unwrap()).unwrap();
    for id in ["a1", "a2"] {
        let path = kept["assets"][id]["path"].as_str().unwrap();
        assert!(f.0.join(path).is_file(), "{path}");
    }
}

#[test]
fn the_file_with_the_very_name_wins_and_a_doubtful_one_is_not_taken() {
    let f = Folder::new("doubt");
    f.file(&format!("assets/{TOGETHER}.mp4"));
    f.file(&format!("assets/{APART}.mp4"));
    f.file("assets/\u{e9} e\u{301}.mp4");
    f.file("assets/e\u{301} \u{e9}.mp4");
    // A Mac's disk takes both ways of writing for one name: there is no doubt there.
    if fs::read_dir(f.0.join("assets")).unwrap().count() < 4 {
        return;
    }
    f.put(&[
        add("a1", &format!("assets/{TOGETHER}.mp4")),
        add("a2", &format!("assets/{APART}.mp4")),
        add("a3", "assets/\u{e9} \u{e9}.mp4"),
    ]);
    let st = f.open();
    let path = |id: &str| st.project.assets[id].path.clone();
    assert_eq!(path("a1"), format!("assets/{TOGETHER}.mp4"));
    assert_eq!(path("a2"), format!("assets/{APART}.mp4"));
    assert_eq!(path("a3"), "assets/\u{e9} \u{e9}.mp4");
    assert_eq!(st.project.assets["a3"].missing, Some(true));
}

#[test]
fn a_clips_colour_table_is_found_too() {
    let f = Folder::new("lut");
    f.file("assets/a.mp4");
    f.file(&format!("luts/{TOGETHER}.cube"));
    let st = f.open();
    let seq = st.project.main_sequence.clone();
    let track = st.sequences[&seq].tracks[0].id.clone();
    f.put(&[
        add("a1", "assets/a.mp4"),
        json!({ "op": "addItem", "sequence": seq, "track": track, "item": { "type": "clip", "asset": "a1", "start": 0,
            "in": 0, "out": 30, "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 },
            "color": { "lut": format!("luts/{APART}.cube") } } }),
    ]);
    let st = serde_json::to_value(&f.open().sequences[&seq]).unwrap();
    let lut = st["tracks"][0]["items"][0]["color"]["lut"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(f.0.join(&lut).is_file(), "{lut:?}");
}
