//! Sharing a style as one `.ovsstyle` file: a zip of `style.ovs.json` (one version's record with `format: 1`, without
//! the project's folder, who saved it or when) and `refs/<sha256>.<ext>`. Import checks everything before anything is
//! written, starts the style at version 1 (`from.import`, `change: "Imported from <file>"`), and offers the next free
//! name when the style's is taken. A broken or hostile file changes nothing under `<home>/styles`.
//!
//! The homes are temporary; the shared files live under `내 영상 프로젝트\공유 폴더`.
use crate::common;

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use indexmap::IndexMap;
use ovs_core::styles::share;
use ovs_core::styles::store::{self, Draft, Edit};
use ovs_core::styles::{
    NeedModel, NeedWhat, NeedWhy, Needs, RefKind, RefSource, Style, StyleFrom, StyleFromImport,
    StyleFromProject,
};
use ovs_project::{Actor, ActorKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A temp folder with a home (`내 홈 폴더`) and a share folder (`내 영상 프로젝트\공유 폴더`), removed on drop.
struct Place(PathBuf);

impl Place {
    fn new() -> Place {
        let root = std::env::temp_dir().join(format!(
            "ovs share {}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(root.join("내 홈 폴더")).unwrap();
        std::fs::create_dir_all(root.join("다른 홈 폴더")).unwrap();
        std::fs::create_dir_all(root.join("내 영상 프로젝트").join("공유 폴더")).unwrap();
        Place(root)
    }
    fn home(&self) -> PathBuf {
        self.0.join("내 홈 폴더")
    }
    /// A second OVS home, as on another PC.
    fn other_home(&self) -> PathBuf {
        self.0.join("다른 홈 폴더")
    }
    fn share(&self, file: &str) -> PathBuf {
        self.0.join("내 영상 프로젝트").join("공유 폴더").join(file)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 1×1 PNG with `tag` after its end, so each picture can be told apart.
fn png(tag: &str) -> Vec<u8> {
    let mut b = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    b.extend_from_slice(tag.as_bytes());
    b
}

/// The start of a JPEG with `tag` after it.
fn jpg(tag: &str) -> Vec<u8> {
    let mut b = vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00,
    ];
    b.extend_from_slice(tag.as_bytes());
    b
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn human() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "Josh".into(),
    }
}

fn needs() -> Needs {
    Needs {
        models: vec![NeedModel {
            id: Some("z-image-turbo".into()),
            name: "Z-Image Turbo".into(),
            why: "the pictures".into(),
        }],
        looks: vec![NeedWhy {
            name: "Paper".into(),
            why: "every scene".into(),
        }],
        techniques: vec![NeedWhat {
            name: "Wobble".into(),
            what: "moves the lines".into(),
        }],
        voices: vec![NeedWhat {
            name: "Mina".into(),
            what: "the Korean voice".into(),
        }],
    }
}

/// Style `name` made from a project in a Korean folder, with words, data, needs and two pictures, then a second
/// version.
fn made(home: &Path, name: &str) -> Style {
    let mut words = IndexMap::new();
    words.insert("frame".to_string(), "flat paper doodle".to_string());
    words.insert("look".to_string(), "아이 그림 같은 선".to_string());
    let s = store::create(
        home,
        name,
        Draft {
            description: Some("종이 낙서 explainer".into()),
            doc: "# 무엇\n짧은 설명 영상.\n\n# Look\nPaper.".into(),
            words,
            data: json!({"sound": {"loudness": -14, "peak": -1.0}})
                .as_object()
                .cloned(),
            refs: vec![
                RefSource::Bytes {
                    bytes: png("look"),
                    kind: RefKind::Look,
                    label: "the look".into(),
                },
                RefSource::Bytes {
                    bytes: jpg("cast"),
                    kind: RefKind::Cast,
                    label: "미나".into(),
                },
            ],
            needs: needs(),
            change: Some("Made from project 영상 1".into()),
            from: Some(StyleFrom {
                project: Some(StyleFromProject {
                    name: "영상 1".into(),
                    dir: "C:\\Users\\someone\\내 영상 프로젝트\\영상 1".into(),
                }),
                ..Default::default()
            }),
            by: Some(human()),
        },
    )
    .unwrap();
    store::edit(
        home,
        &s.id,
        Edit {
            doc: Some(format!("{}\n\n# Rules\nNo logos.", s.doc)),
            change: "rules".into(),
            by: Some(human()),
            ..Default::default()
        },
    )
    .unwrap()
}

/// Every path under `<home>/styles` with its size: what must not change when an import is refused.
fn snapshot(home: &Path) -> Vec<(String, u64)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let m = std::fs::symlink_metadata(&p).unwrap();
            out.push((
                p.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                if m.is_dir() { 0 } else { m.len() },
            ));
            if m.is_dir() {
                walk(root, &p, out);
            }
        }
    }
    let root = store::styles_dir(home);
    let mut out = vec![];
    walk(&root, &root, &mut out);
    out.sort();
    out
}

/// The entries of zip `bytes`, by name.
fn entries(bytes: &[u8]) -> IndexMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = IndexMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        out.insert(name, b);
    }
    out
}

/// A zip of `entries`, stored.
fn zip_of(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, b) in entries {
        z.start_file(name.as_str(), o).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// A valid record naming `refs` (`(file, kind)`), as export writes one.
fn record_naming(refs: &[(String, &str)]) -> Vec<u8> {
    let refs: Vec<Value> = refs
        .iter()
        .map(|(file, kind)| {
            json!({"file": file, "sha256": file.split('.').next().unwrap(), "kind": kind, "label": ""})
        })
        .collect();
    serde_json::to_vec(&json!({
        "format": 1, "id": "hostile", "name": "Hostile", "version": 1, "doc": "# x", "refs": refs,
    }))
    .unwrap()
}

#[test]
fn exports_and_imports_back_the_same_style() {
    let place = Place::new();
    let s = made(&place.home(), "네온 Neon");
    assert_eq!(s.version, 2);
    let dest = place.share("네온 스타일.ovsstyle");
    let written = share::export(&place.home(), &s.id, None, &dest).unwrap();
    assert_eq!(written, dest);
    assert!(dest.is_file());

    let other = place.other_home();
    let got = share::import(&other, &dest, None, Some(human())).unwrap();
    assert_eq!(got.name, "네온 Neon");
    assert_eq!(got.version, 1);
    assert_eq!(got.description, s.description);
    assert_eq!(got.doc, s.doc);
    assert_eq!(got.words, s.words);
    assert_eq!(got.data, s.data);
    assert_eq!(got.refs, s.refs);
    assert_eq!(got.needs, s.needs);
    assert_eq!(
        got.change.as_deref(),
        Some("Imported from 네온 스타일.ovsstyle")
    );
    assert_eq!(
        got.from,
        Some(StyleFrom {
            import: Some(StyleFromImport {
                file: "네온 스타일.ovsstyle".into()
            }),
            ..Default::default()
        })
    );
    assert_eq!(got.by, Some(human()));
    // The pictures came across byte for byte, and the style reads back from the store.
    for r in &got.refs {
        let p = store::ref_path(&other, &got.id, &r.file).unwrap();
        assert_eq!(sha(&std::fs::read(p).unwrap()), r.sha256);
    }
    assert_eq!(store::get(&other, &got.id), Some(got.clone()));
    assert_eq!(store::versions(&other, &got.id), vec![1]);

    // An older version exports as it was.
    let v1 = place.share("네온 v1.ovsstyle");
    share::export(&place.home(), &s.id, Some(1), &v1).unwrap();
    let rec: Value =
        serde_json::from_slice(&entries(&std::fs::read(&v1).unwrap())["style.ovs.json"]).unwrap();
    assert_eq!(rec["version"], 1);
    assert!(!rec["doc"].as_str().unwrap().contains("No logos"));

    // A style or version that is not there is 404.
    let e = share::export(&place.home(), "nope", None, &place.share("x.ovsstyle")).unwrap_err();
    assert_eq!(
        (e.status, e.code.as_str()),
        (StatusCode::NOT_FOUND, "StyleNotFound")
    );
    let e = share::export(&place.home(), &s.id, Some(9), &place.share("x.ovsstyle")).unwrap_err();
    assert_eq!(e.status, StatusCode::NOT_FOUND);
    assert!(!place.share("x.ovsstyle").exists());
}

#[test]
fn export_leaves_out_the_project_folder_and_who_and_when() {
    let place = Place::new();
    let s = made(&place.home(), "Paper");
    let dest = place.share("종이.ovsstyle");
    share::export(&place.home(), &s.id, None, &dest).unwrap();
    let bytes = std::fs::read(&dest).unwrap();
    let e = entries(&bytes);
    let mut names: Vec<&str> = e.keys().map(String::as_str).collect();
    names.sort();
    let mut want = vec!["style.ovs.json".to_string()];
    want.extend(s.refs.iter().map(|r| format!("refs/{}", r.file)));
    want.sort();
    assert_eq!(names, want.iter().map(String::as_str).collect::<Vec<_>>());
    let rec: Value = serde_json::from_slice(&e["style.ovs.json"]).unwrap();
    assert_eq!(rec["format"], 1);
    assert_eq!(rec["name"], "Paper");
    assert_eq!(rec["version"], 2);
    assert!(rec.get("by").is_none(), "{rec}");
    assert!(rec.get("at").is_none(), "{rec}");
    assert_eq!(rec["from"], json!({"project": {"name": "영상 1"}}));
    for r in &s.refs {
        assert_eq!(sha(&e[&format!("refs/{}", r.file)]), r.sha256);
    }
    // Nowhere in the file: the folder the project was in.
    let text = String::from_utf8_lossy(&e["style.ovs.json"]).into_owned();
    assert!(!text.contains("someone"), "{text}");
}

#[test]
fn a_taken_name_offers_the_next_free_one() {
    let place = Place::new();
    let s = made(&place.home(), "Neon");
    let dest = place.share("Neon 스타일.ovsstyle");
    share::export(&place.home(), &s.id, None, &dest).unwrap();
    store::create(
        &place.home(),
        "neon (2)",
        Draft {
            doc: "taken".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let before = snapshot(&place.home());
    let e = share::import(&place.home(), &dest, None, None).unwrap_err();
    assert_eq!(
        (e.status, e.code.as_str()),
        (StatusCode::CONFLICT, "StyleExists")
    );
    let body = e.body();
    assert_eq!(body["error"]["next"], "Neon (3)", "{body}");
    assert_eq!(snapshot(&place.home()), before);
    // A name given that is taken (any case) is refused the same way.
    let e = share::import(&place.home(), &dest, Some(" NEON (2) ".into()), None).unwrap_err();
    assert_eq!(e.code, "StyleExists");
    assert_eq!(e.body()["error"]["next"], "NEON (2) (2)");

    let got = share::import(&place.home(), &dest, Some("Neon (3)".into()), None).unwrap();
    assert_eq!(got.name, "Neon (3)");
    assert_eq!(got.version, 1);
    assert_eq!(got.doc, s.doc);

    // The offered name stays within 80 characters.
    let long = "가".repeat(80);
    store::create(
        &place.home(),
        &long,
        Draft {
            doc: "x".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let e = share::import(&place.home(), &dest, Some(long.clone()), None).unwrap_err();
    let next = e.body()["error"]["next"].as_str().unwrap().to_string();
    assert_eq!(next, format!("{} (2)", "가".repeat(76)));
}

#[test]
fn refuses_broken_or_hostile_files_and_writes_nothing() {
    let place = Place::new();
    let s = made(&place.home(), "Kept");
    let good = place.share("good.ovsstyle");
    share::export(&place.home(), &s.id, None, &good).unwrap();
    let valid: Vec<(String, Vec<u8>)> = entries(&std::fs::read(&good).unwrap())
        .into_iter()
        .collect();
    let with = |extra: (&str, Vec<u8>)| {
        let mut v = valid.clone();
        v.push((extra.0.to_string(), extra.1));
        zip_of(&v)
    };
    let pic = png("other");
    let pic_name = format!("{}.png", sha(&pic));
    let text = b"this is text, not a picture".to_vec();
    let text_name = format!("{}.png", sha(&text));

    let mut cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("not a zip", b"hello, not a zip".to_vec(), "not a .ovsstyle"),
        ("parent", with(("../x", b"x".to_vec())), "../x"),
        ("absolute", with(("/etc/x", b"x".to_vec())), "/etc/x"),
        ("drive", with(("C:/x.png", b"x".to_vec())), "C:/x.png"),
        (
            "another folder",
            with((&format!("other/{pic_name}"), pic.clone())),
            "other/",
        ),
        (
            "a folder in refs",
            with((&format!("refs/a/{pic_name}"), pic.clone())),
            "refs/a/",
        ),
        (
            "backslash",
            with((&format!("refs\\{pic_name}"), pic.clone())),
            "refs\\\\",
        ),
        (
            "15 entries",
            {
                let mut v = vec![("style.ovs.json".to_string(), record_naming(&[]))];
                for i in 0..14 {
                    let b = png(&format!("n{i}"));
                    v.push((format!("refs/{}.png", sha(&b)), b));
                }
                zip_of(&v)
            },
            "14",
        ),
        (
            "bytes that do not match the hash",
            zip_of(&[
                (
                    "style.ovs.json".to_string(),
                    record_naming(&[(pic_name.clone(), "look")]),
                ),
                (format!("refs/{pic_name}"), png("swapped")),
            ]),
            "hash",
        ),
        (
            "a .png that is text",
            zip_of(&[
                (
                    "style.ovs.json".to_string(),
                    record_naming(&[(text_name.clone(), "look")]),
                ),
                (format!("refs/{text_name}"), text.clone()),
            ]),
            "not a png",
        ),
        (
            "a picture the record does not name",
            with((&format!("refs/{pic_name}"), pic.clone())),
            "not named",
        ),
        (
            "one picture named 13 times",
            zip_of(&[
                (
                    "style.ovs.json".to_string(),
                    record_naming(&vec![(pic_name.clone(), "look"); 13]),
                ),
                (format!("refs/{pic_name}"), pic.clone()),
            ]),
            "names 13 pictures; a style has at most 12",
        ),
        (
            // A 1 MB record can name one 8 MB picture thousands of times: refused before any is read.
            "one picture named 1000 times",
            zip_of(&[
                (
                    "style.ovs.json".to_string(),
                    record_naming(&vec![(pic_name.clone(), "look"); 1000]),
                ),
                (format!("refs/{pic_name}"), pic.clone()),
            ]),
            "names 1000 pictures; a style has at most 12",
        ),
        (
            "a picture named that is not there",
            zip_of(&[(
                "style.ovs.json".to_string(),
                record_naming(&[(pic_name.clone(), "look")]),
            )]),
            "has no",
        ),
        (
            "no record",
            zip_of(&[(format!("refs/{pic_name}"), pic.clone())]),
            "style.ovs.json",
        ),
        (
            "the same entry twice",
            {
                // The zip writer refuses a second entry of one name: write it under a placeholder, then rename.
                let mut v = valid.clone();
                v.push(("style.ovs.jsoX".into(), v[0].1.clone()));
                let mut b = zip_of(&v);
                let at: Vec<usize> = b
                    .windows(14)
                    .enumerate()
                    .filter(|(_, w)| *w == b"style.ovs.jsoX")
                    .map(|(i, _)| i)
                    .collect();
                for i in at {
                    b[i + 13] = b'n';
                }
                b
            },
            "twice",
        ),
        (
            "a newer format",
            zip_of(&[(
                "style.ovs.json".to_string(),
                serde_json::to_vec(&json!({"format": 2, "name": "Future", "doc": "x"})).unwrap(),
            )]),
            "made by a newer OVS",
        ),
        (
            // Below the first format there is none: not "made by a newer OVS".
            "format 0",
            zip_of(&[(
                "style.ovs.json".to_string(),
                serde_json::to_vec(&json!({"format": 0, "name": "Zero", "doc": "x"})).unwrap(),
            )]),
            "not a style file",
        ),
        (
            "a record that is not JSON",
            zip_of(&[("style.ovs.json".to_string(), b"{not json".to_vec())]),
            "style.ovs.json",
        ),
        (
            "a record over a limit",
            zip_of(&[(
                "style.ovs.json".to_string(),
                serde_json::to_vec(&json!({"format": 1, "name": "Big", "doc": "x".repeat(300 * 1024)}))
                    .unwrap(),
            )]),
            "doc",
        ),
        (
            "a record over 1 MB",
            zip_of(&[(
                "style.ovs.json".to_string(),
                serde_json::to_vec(&json!({"format": 1, "name": "Big", "doc": "x", "pad": "x".repeat(1024 * 1024)}))
                    .unwrap(),
            )]),
            "1 MB",
        ),
        (
            "a picture over 8 MB",
            {
                let mut big = png("big");
                big.resize(8 * 1024 * 1024 + 1, 0);
                let name = format!("{}.png", sha(&big));
                zip_of(&[
                    (
                        "style.ovs.json".to_string(),
                        record_naming(&[(name.clone(), "look")]),
                    ),
                    (format!("refs/{name}"), big),
                ])
            },
            "8 MB",
        ),
        (
            "a link",
            {
                let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
                let o = zip::write::SimpleFileOptions::default();
                z.start_file("style.ovs.json", o).unwrap();
                z.write_all(&record_naming(&[(pic_name.clone(), "look")])).unwrap();
                z.add_symlink(format!("refs/{pic_name}"), "../../secret.png", o)
                    .unwrap();
                z.finish().unwrap().into_inner()
            },
            "link",
        ),
    ];
    // A file over 120 MB is refused before it is read.
    {
        let big = place.share("큰 파일.ovsstyle");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(121 * 1024 * 1024).unwrap();
    }
    cases.push(("121 MB", vec![], "120 MB"));

    let before = snapshot(&place.home());
    assert!(!before.is_empty());
    for (what, bytes, says) in cases {
        let path = if what == "121 MB" {
            place.share("큰 파일.ovsstyle")
        } else {
            let p = place.share(&format!("{what}.ovsstyle"));
            std::fs::write(&p, &bytes).unwrap();
            p
        };
        let e = share::import(&place.home(), &path, Some(format!("Imported {what}")), None)
            .expect_err(what);
        assert_eq!(e.status, StatusCode::BAD_REQUEST, "{what}: {e}");
        assert!(
            e.message.contains(says),
            "{what}: the message should say {says:?}: {}",
            e.message
        );
        assert_eq!(snapshot(&place.home()), before, "{what} wrote something");
        assert!(!store::styles_dir(&place.home()).join(".partial").exists());
    }
    // A file that is not there, and a folder, are refused too.
    let e = share::import(
        &place.home(),
        &place.share("없는 파일.ovsstyle"),
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(e.status, StatusCode::BAD_REQUEST);
    let e = share::import(&place.home(), &place.share(""), None, None).unwrap_err();
    assert_eq!(e.status, StatusCode::BAD_REQUEST);
    assert_eq!(snapshot(&place.home()), before);
    // The good file still imports.
    share::import(&place.home(), &good, Some("Kept again".into()), None).unwrap();
}

#[test]
fn export_will_not_overwrite() {
    let place = Place::new();
    let s = made(&place.home(), "Neon");
    let dest = place.share("있는 파일.ovsstyle");
    std::fs::write(&dest, b"the user's file").unwrap();
    let e = share::export(&place.home(), &s.id, None, &dest).unwrap_err();
    assert_eq!(
        (e.status, e.code.as_str()),
        (StatusCode::CONFLICT, "Exists")
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"the user's file");
    // Nor over a folder.
    let dir = place.share("폴더.ovsstyle");
    std::fs::create_dir_all(&dir).unwrap();
    let e = share::export(&place.home(), &s.id, None, &dir).unwrap_err();
    assert_eq!(e.code, "Exists");
    // A folder that is not there: nothing is made.
    let e = share::export(
        &place.home(),
        &s.id,
        None,
        &place.share("없는 폴더").join("x.ovsstyle"),
    )
    .unwrap_err();
    assert_eq!(e.status, StatusCode::BAD_REQUEST);
    assert!(!place.share("없는 폴더").exists());
}

/// Export writes only a file whose name ends in `.ovsstyle` (any case): never `x.cmd` or a name without one.
#[test]
fn export_writes_only_a_file_ending_in_ovsstyle() {
    let place = Place::new();
    let s = made(&place.home(), "Neon");
    for bad in ["x.cmd", "네온 스타일", "네온.ovsstyle.bat", "네온.zip"] {
        let dest = place.share(bad);
        let e = share::export(&place.home(), &s.id, None, &dest).unwrap_err();
        assert_eq!(e.status, StatusCode::BAD_REQUEST, "{bad}: {e}");
        assert!(e.message.contains(".ovsstyle"), "{bad}: {}", e.message);
        assert!(!dest.exists(), "{bad} was written");
    }
    let dest = place.share("네온 X.OVSSTYLE");
    assert_eq!(
        share::export(&place.home(), &s.id, None, &dest).unwrap(),
        dest
    );
    assert!(dest.is_file());
}

mod over_http {
    use super::common::*;
    use super::{png, sha};
    use serde_json::{Value, json};

    fn error(r: &Resp) -> Value {
        r.json()["error"].clone()
    }

    /// `<tmp>/내 영상 프로젝트/공유 폴더/<file>`.
    fn shared(core: &Core, file: &str) -> std::path::PathBuf {
        let d = core.tmp.path().join("내 영상 프로젝트").join("공유 폴더");
        std::fs::create_dir_all(&d).unwrap();
        d.join(file)
    }

    #[tokio::test]
    async fn export_and_import_routes_and_the_styles_event() {
        let core = Core::boot().await;
        let pic = shared(&core, "참고 그림.png");
        std::fs::write(&pic, png("look")).unwrap();
        let r = core
            .post(
                "/api/styles",
                json!({"name": "Neon", "doc": "# Look", "refs": [{"path": pic, "kind": "look"}],
                    "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());

        let dest = shared(&core, "네온 스타일.ovsstyle");
        let r = core
            .post(
                "/api/styles/neon/export",
                json!({"path": dest, "actor": agent()}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(r.json()["path"], json!(dest));
        assert!(dest.is_file());
        // Again to the same file: refused, the file kept.
        let r = core
            .post("/api/styles/neon/export", json!({"path": dest}))
            .await;
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(error(&r)["code"], "Exists");
        // A file that does not end in .ovsstyle: refused, nothing written.
        let cmd = shared(&core, "x.cmd");
        let r = core
            .post("/api/styles/neon/export", json!({"path": cmd}))
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(
            error(&r)["message"].as_str().unwrap().contains(".ovsstyle"),
            "{}",
            r.text()
        );
        assert!(!cmd.exists());
        // A relative path, a style that is not there, a file inside the OVS home: refused.
        let r = core
            .post("/api/styles/neon/export", json!({"path": "x.ovsstyle"}))
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
        let r = core
            .post(
                "/api/styles/nope/export",
                json!({"path": shared(&core, "nope.ovsstyle")}),
            )
            .await;
        assert_eq!(r.status, 404, "{}", r.text());
        assert_eq!(error(&r)["code"], "StyleNotFound");
        let inside = core.home.path().join("내보낸.ovsstyle");
        let r = core
            .post("/api/styles/neon/export", json!({"path": inside}))
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(!inside.exists());

        let mut ev = core.events().await;
        let r = core
            .post(
                "/api/styles/import",
                json!({"path": dest, "actor": agent()}),
            )
            .await;
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(error(&r)["code"], "StyleExists");
        assert_eq!(error(&r)["next"], "Neon (2)");
        let r = core
            .post(
                "/api/styles/import",
                json!({"path": dest, "name": "Neon (2)", "actor": agent()}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let s = r.json();
        assert_eq!(s["name"], "Neon (2)");
        assert_eq!(s["version"], 1);
        assert_eq!(s["change"], "Imported from 네온 스타일.ovsstyle");
        assert_eq!(
            s["from"],
            json!({"import": {"file": "네온 스타일.ovsstyle"}})
        );
        assert_eq!(s["refs"][0]["sha256"], sha(&png("look")));
        let e = ev
            .wait_for(|v| v["type"] == "styles" && v["actor"]["kind"] == "agent")
            .await;
        assert_eq!(e["actor"], agent());

        // A bad file is 400, sends no event.
        let bad = shared(&core, "망가진.ovsstyle");
        std::fs::write(&bad, b"not a zip").unwrap();
        let r = core
            .post("/api/styles/import", json!({"path": bad, "actor": agent()}))
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(
            !ev.collect(300).await.iter().any(|v| v["type"] == "styles"),
            "a refused import sent a styles event"
        );
        let r = core
            .post("/api/styles/import", json!({"path": "x.ovsstyle"}))
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
    }

    /// `import` and `stop-using` are routes of their own: a style named so gets another id, which the routes reach.
    #[tokio::test]
    async fn a_style_named_import_gets_an_id_the_routes_reach() {
        let core = Core::boot().await;
        for name in ["Import", "Stop using"] {
            let r = core
                .post("/api/styles", json!({"name": name, "doc": "x"}))
                .await;
            assert_eq!(r.status, 200, "{}", r.text());
            let id = r.json()["id"].as_str().unwrap().to_string();
            assert!(id == "import-2" || id == "stop-using-2", "{id}");
            let r = core.get(&format!("/api/styles/{id}")).await;
            assert_eq!(r.status, 200, "{}", r.text());
            assert_eq!(r.json()["name"], name);
        }
    }
}
