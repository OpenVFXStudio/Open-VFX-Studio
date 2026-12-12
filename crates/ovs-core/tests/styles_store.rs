//! Styles on disk: `<home>/styles/<id>/style.json` (the newest version), older versions in `versions/<n>.json`, and
//! reference pictures stored once by content in `refs/<sha256>.<ext>`, shared by every version. Ids are slugs of the
//! name, never reused once removed; names are unique however they are cased or spaced. The home carries spaces and
//! Korean; nothing touches the real home.
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use ovs_core::styles::store::{self, Draft, Edit};
use ovs_core::styles::{
    NeedModel, NeedWhat, NeedWhy, Needs, RefKind, RefSource, StyleFrom, StyleFromProject,
};
use ovs_project::{Actor, ActorKind};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// A temp home under a folder named `내 홈 폴더`, removed on drop.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        let root = std::env::temp_dir().join(format!(
            "ovs styles {}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        let home = root.join("내 홈 폴더");
        std::fs::create_dir_all(&home).unwrap();
        Home(home)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Some(root) = self.0.parent() {
            let _ = std::fs::remove_dir_all(root);
        }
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

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn look(bytes: Vec<u8>, label: &str) -> RefSource {
    RefSource::Bytes {
        bytes,
        kind: RefKind::Look,
        label: label.into(),
    }
}

fn words() -> IndexMap<String, String> {
    let mut w = IndexMap::new();
    w.insert("frame".into(), "flat paper doodle, white margins".into());
    w.insert("look".into(), "아이 그림 같은 선".into());
    w
}

fn data() -> Map<String, Value> {
    json!({"sound": {"loudness": -14, "peak": -1.0}})
        .as_object()
        .unwrap()
        .clone()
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

fn human() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "Josh".into(),
    }
}

/// A draft with `doc` and nothing else.
fn draft(doc: &str) -> Draft {
    Draft {
        doc: doc.into(),
        ..Default::default()
    }
}

fn edit(change: &str) -> Edit {
    Edit {
        change: change.into(),
        ..Default::default()
    }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn refs_dir(home: &Path, id: &str) -> PathBuf {
    store::styles_dir(home).join(id).join("refs")
}

#[test]
fn creates_a_style_with_doc_words_data_refs_and_needs() {
    let home = Home::new();
    let pic = png("a");
    let s = store::create(
        home.path(),
        "  종이 낙서 Paper  ",
        Draft {
            description: Some("Paper doodles for explainers".into()),
            doc: "# What it is for\n\nShort explainers.".into(),
            words: words(),
            data: Some(data()),
            refs: vec![look(pic.clone(), "the girl")],
            needs: needs(),
            change: None,
            from: Some(StyleFrom {
                project: Some(StyleFromProject {
                    name: "내 프로젝트".into(),
                    dir: "C:/내 프로젝트".into(),
                }),
                import: None,
                explainer_style: Some("paper-doodle".into()),
            }),
            by: Some(human()),
        },
    )
    .unwrap();
    assert_eq!(s.id, "paper");
    assert_eq!(s.name, "종이 낙서 Paper");
    assert_eq!(s.version, 1);
    assert_eq!(s.words, words());
    assert_eq!(s.data, Some(data()));
    assert_eq!(s.needs, needs());
    assert_eq!(s.by, Some(human()));
    assert!(!s.at.is_empty());
    assert_eq!(s.refs.len(), 1);
    let h = sha(&pic);
    assert_eq!(s.refs[0].sha256, h);
    assert_eq!(s.refs[0].file, format!("{h}.png"));
    assert_eq!(s.refs[0].kind, RefKind::Look);
    assert_eq!(s.refs[0].label, "the girl");

    assert_eq!(store::get(home.path(), "paper"), Some(s.clone()));
    assert_eq!(store::list(home.path()), vec![s.clone()]);
    assert_eq!(store::versions(home.path(), "paper"), vec![1]);
    assert_eq!(
        files_in(&refs_dir(home.path(), "paper")),
        vec![format!("{h}.png")]
    );
    let p = store::ref_path(home.path(), "paper", &s.refs[0].file).unwrap();
    assert_eq!(std::fs::read(p).unwrap(), pic);
    assert_eq!(store::ref_path(home.path(), "paper", "../style.json"), None);

    // The record is camelCase on disk.
    let raw: Value = serde_json::from_slice(
        &std::fs::read(store::styles_dir(home.path()).join("paper/style.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(raw["from"]["explainerStyle"], "paper-doodle");
    assert_eq!(raw["by"]["kind"], "human");
}

#[test]
fn edit_makes_version_2_keeps_version_1_and_requires_a_change() {
    let home = Home::new();
    let s = store::create(home.path(), "Neon", draft("old doc")).unwrap();
    let e = store::edit(
        home.path(),
        &s.id,
        Edit {
            doc: Some("new doc".into()),
            ..edit("  ")
        },
    )
    .unwrap_err();
    assert_eq!(e.code, "Invalid");
    assert_eq!(store::versions(home.path(), &s.id), vec![1]);

    let s2 = store::edit(
        home.path(),
        &s.id,
        Edit {
            doc: Some("new doc".into()),
            by: Some(human()),
            ..edit("A brighter doc")
        },
    )
    .unwrap();
    assert_eq!(s2.version, 2);
    assert_eq!(s2.doc, "new doc");
    assert_eq!(s2.change.as_deref(), Some("A brighter doc"));
    assert_eq!(s2.by, Some(human()));
    assert_eq!(store::get(home.path(), &s.id), Some(s2.clone()));
    let v1 = store::get_version(home.path(), &s.id, 1).unwrap();
    assert_eq!(v1.doc, "old doc");
    assert_eq!(v1, s);
    assert_eq!(store::versions(home.path(), &s.id), vec![1, 2]);
    assert_eq!(store::get_version(home.path(), &s.id, 3), None);

    // Unchanged fields come from the newest version.
    let s3 = store::edit(
        home.path(),
        &s.id,
        Edit {
            description: Some("bright".into()),
            ..edit("A description")
        },
    )
    .unwrap();
    assert_eq!(s3.version, 3);
    assert_eq!(s3.doc, "new doc");
    assert_eq!(s3.description.as_deref(), Some("bright"));
    assert_eq!(store::versions(home.path(), &s.id), vec![1, 2, 3]);

    assert_eq!(
        store::edit(home.path(), "no-such", edit("x"))
            .unwrap_err()
            .status
            .as_u16(),
        404
    );
}

#[test]
fn versions_share_a_picture_stored_once() {
    let home = Home::new();
    let pic = png("shared");
    let s = store::create(
        home.path(),
        "Neon",
        Draft {
            refs: vec![look(pic.clone(), "one")],
            ..draft("v1")
        },
    )
    .unwrap();
    // The same bytes again, and the kept file by name.
    let s2 = store::edit(
        home.path(),
        &s.id,
        Edit {
            refs: Some(vec![
                look(pic.clone(), "again"),
                RefSource::Kept {
                    file: s.refs[0].file.clone(),
                    kind: RefKind::Cast,
                    label: "kept".into(),
                },
            ]),
            ..edit("Two of the same")
        },
    )
    .unwrap();
    assert_eq!(s2.refs.len(), 2);
    assert_eq!(s2.refs[1].kind, RefKind::Cast);
    let s3 = store::edit(
        home.path(),
        &s.id,
        Edit {
            doc: Some("v3".into()),
            ..edit("Doc only")
        },
    )
    .unwrap();
    assert_eq!(s3.refs, s2.refs);
    assert_eq!(
        files_in(&refs_dir(home.path(), &s.id)),
        vec![format!("{}.png", sha(&pic))]
    );
    // A kept picture this style does not have is refused.
    let e = store::edit(
        home.path(),
        &s.id,
        Edit {
            refs: Some(vec![RefSource::Kept {
                file: format!("{}.png", sha(b"nothing")),
                kind: RefKind::Look,
                label: String::new(),
            }]),
            ..edit("Missing")
        },
    )
    .unwrap_err();
    assert_eq!(e.code, "Invalid");
    assert!(e.message.starts_with("refs[0]: "), "{}", e.message);
}

#[test]
fn copy_makes_a_new_style_at_version_1_from_any_version() {
    let home = Home::new();
    let pic = png("copy");
    let s = store::create(
        home.path(),
        "Neon",
        Draft {
            refs: vec![look(pic.clone(), "one")],
            words: words(),
            ..draft("first doc")
        },
    )
    .unwrap();
    store::edit(
        home.path(),
        &s.id,
        Edit {
            doc: Some("second doc".into()),
            refs: Some(vec![]),
            ..edit("No pictures")
        },
    )
    .unwrap();

    let c = store::copy(home.path(), &s.id, Some(1), "Neon Copy", Edit::default()).unwrap();
    assert_eq!(c.id, "neon-copy");
    assert_eq!(c.version, 1);
    assert_eq!(c.doc, "first doc");
    assert_eq!(c.words, words());
    assert_eq!(c.change.as_deref(), Some("Saved from Neon version 1"));
    assert_eq!(c.refs.len(), 1);
    assert_eq!(
        files_in(&refs_dir(home.path(), "neon-copy")),
        vec![format!("{}.png", sha(&pic))]
    );
    assert_eq!(store::versions(home.path(), "neon-copy"), vec![1]);

    // The newest by default, with fields changed at once.
    let c2 = store::copy(
        home.path(),
        &s.id,
        None,
        "Neon Two",
        Edit {
            description: Some("changed".into()),
            ..edit("My own words")
        },
    )
    .unwrap();
    assert_eq!(c2.doc, "second doc");
    assert_eq!(c2.description.as_deref(), Some("changed"));
    assert_eq!(c2.change.as_deref(), Some("My own words"));
    assert!(c2.refs.is_empty());

    assert_eq!(
        store::copy(home.path(), &s.id, Some(9), "Nine", Edit::default())
            .unwrap_err()
            .status
            .as_u16(),
        404
    );
}

#[test]
fn names_differing_only_in_case_or_spaces_are_taken() {
    let home = Home::new();
    let s = store::create(home.path(), " Neon ", draft("d")).unwrap();
    assert_eq!(s.name, "Neon");
    let e = store::create(home.path(), "neon", draft("d")).unwrap_err();
    assert_eq!(e.status.as_u16(), 409);
    assert_eq!(e.code, "StyleExists");
    let e = store::copy(home.path(), &s.id, None, "NEON  ", Edit::default()).unwrap_err();
    assert_eq!(e.code, "StyleExists");
    let o = store::create(home.path(), "Other", draft("d")).unwrap();
    let e = store::rename(home.path(), &o.id, " neon").unwrap_err();
    assert_eq!(e.code, "StyleExists");
    // A style may take its own name in another case.
    assert_eq!(
        store::rename(home.path(), &s.id, "NEON").unwrap().name,
        "NEON"
    );
    assert_eq!(store::list(home.path()).len(), 2);
}

#[test]
fn a_korean_only_name_gets_an_id_and_a_second_gets_another() {
    let home = Home::new();
    assert_eq!(
        store::create(home.path(), "내 스타일", draft("d"))
            .unwrap()
            .id,
        "style"
    );
    assert_eq!(
        store::create(home.path(), "다른 스타일", draft("d"))
            .unwrap()
            .id,
        "style-2"
    );
}

#[test]
fn rename_changes_every_version_keeps_id_and_files() {
    let home = Home::new();
    let pic = png("r");
    let s = store::create(
        home.path(),
        "Neon",
        Draft {
            refs: vec![look(pic.clone(), "one")],
            ..draft("v1")
        },
    )
    .unwrap();
    store::edit(
        home.path(),
        &s.id,
        Edit {
            doc: Some("v2".into()),
            ..edit("Second")
        },
    )
    .unwrap();
    let r = store::rename(home.path(), &s.id, "  Glow  ").unwrap();
    assert_eq!(r.id, "neon");
    assert_eq!(r.name, "Glow");
    assert_eq!(r.version, 2);
    assert_eq!(
        store::get_version(home.path(), "neon", 1).unwrap().name,
        "Glow"
    );
    assert_eq!(
        store::get_version(home.path(), "neon", 1).unwrap().doc,
        "v1"
    );
    assert_eq!(store::get(home.path(), "neon").unwrap().name, "Glow");
    assert_eq!(store::versions(home.path(), "neon"), vec![1, 2]);
    assert!(store::ref_path(home.path(), "neon", &s.refs[0].file).is_some());
    assert_eq!(
        store::rename(home.path(), "nope", "X")
            .unwrap_err()
            .status
            .as_u16(),
        404
    );
}

#[test]
fn remove_retires_the_id_and_a_new_style_never_reuses_it() {
    let home = Home::new();
    let s = store::create(home.path(), "Neon", draft("d")).unwrap();
    store::remove(home.path(), &s.id).unwrap();
    assert_eq!(store::get(home.path(), "neon"), None);
    assert!(store::list(home.path()).is_empty());
    assert_eq!(store::versions(home.path(), "neon"), Vec::<u32>::new());
    assert_eq!(
        store::retired_name(home.path(), "neon").as_deref(),
        Some("Neon")
    );
    let again = store::create(home.path(), "Neon", draft("d")).unwrap();
    assert_eq!(again.id, "neon-2");
    assert_eq!(
        store::remove(home.path(), "neon")
            .unwrap_err()
            .status
            .as_u16(),
        404
    );
    assert_eq!(
        store::remove(home.path(), "../x")
            .unwrap_err()
            .status
            .as_u16(),
        400
    );
    assert!(!store::styles_dir(home.path()).join(".partial").exists());
}

#[test]
fn refuses_a_bad_ref_and_saves_nothing() {
    let home = Home::new();
    let e = store::create(
        home.path(),
        "Bad",
        Draft {
            refs: vec![look(b"just some text, named picture.png".to_vec(), "x")],
            ..draft("d")
        },
    )
    .unwrap_err();
    assert_eq!(e.code, "Invalid");
    assert_eq!(e.message, "refs[0]: not a PNG, JPEG or WebP picture");

    let mut big = png("big");
    big.resize(8 * 1024 * 1024 + 1, 0);
    let e = store::create(
        home.path(),
        "Bad",
        Draft {
            refs: vec![look(big, "x")],
            ..draft("d")
        },
    )
    .unwrap_err();
    assert_eq!(e.code, "Invalid");
    assert!(e.message.starts_with("refs[0]: "), "{}", e.message);

    // JPEG and WebP are pictures too; the second ref is the bad one.
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];
    let mut webp = b"RIFF\x10\x00\x00\x00WEBPVP8 ".to_vec();
    webp.extend_from_slice(&[0; 8]);
    let e = store::create(
        home.path(),
        "Bad",
        Draft {
            refs: vec![look(jpeg.clone(), "j"), look(b"GIF89a".to_vec(), "g")],
            ..draft("d")
        },
    )
    .unwrap_err();
    assert!(e.message.starts_with("refs[1]: "), "{}", e.message);
    assert!(store::list(home.path()).is_empty());

    let ok = store::create(
        home.path(),
        "Good",
        Draft {
            refs: vec![look(jpeg.clone(), "j"), look(webp.clone(), "w")],
            ..draft("d")
        },
    )
    .unwrap();
    assert_eq!(ok.refs[0].file, format!("{}.jpg", sha(&jpeg)));
    assert_eq!(ok.refs[1].file, format!("{}.webp", sha(&webp)));
}

#[test]
fn limits() {
    let home = Home::new();
    let h = home.path();
    let invalid = |r: ovs_core::ApiResult<ovs_core::styles::Style>| {
        let e = r.unwrap_err();
        assert_eq!(e.code, "Invalid", "{e:?}");
        e.message
    };
    invalid(store::create(h, &"가".repeat(81), draft("d")));
    invalid(store::create(h, "   ", draft("d")));
    assert!(store::create(h, &"가".repeat(80), draft("d")).is_ok());
    invalid(store::create(h, "Doc", draft(&"a".repeat(200 * 1024 + 1))));
    invalid(store::create(
        h,
        "Description",
        Draft {
            description: Some("a".repeat(1001)),
            ..draft("d")
        },
    ));
    let many: IndexMap<String, String> = (0..25).map(|i| (format!("k{i}"), "w".into())).collect();
    invalid(store::create(
        h,
        "Words",
        Draft {
            words: many,
            ..draft("d")
        },
    ));
    let mut long = IndexMap::new();
    long.insert("frame".to_string(), "w".repeat(2001));
    invalid(store::create(
        h,
        "Long word",
        Draft {
            words: long,
            ..draft("d")
        },
    ));
    let refs: Vec<RefSource> = (0..13).map(|i| look(png(&i.to_string()), "r")).collect();
    let m = invalid(store::create(h, "Refs", Draft { refs, ..draft("d") }));
    assert!(m.contains("12"), "{m}");
    let mut big = Map::new();
    big.insert("x".into(), json!("a".repeat(64 * 1024)));
    invalid(store::create(
        h,
        "Data",
        Draft {
            data: Some(big),
            ..draft("d")
        },
    ));
    // An edit is held to the same limits.
    let s = store::list(h).into_iter().next().unwrap();
    invalid(store::edit(
        h,
        &s.id,
        Edit {
            doc: Some("a".repeat(200 * 1024 + 1)),
            ..edit("big")
        },
    ));
    assert_eq!(store::list(h).len(), 1);
}
