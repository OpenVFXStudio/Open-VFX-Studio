#![allow(dead_code)]
use ovs_project::{
    Asset, AssetKind, ClipItem, CreateProjectOpts, DEFAULT_TRANSFORM, Item, Keyed, Project,
    Sequence, State, Track, TrackKind, create_project,
};
use serde_json::Map;

pub fn clip(id: &str, start: i64, len: i64, asset: &str) -> Item {
    Item::Clip(ClipItem {
        id: id.into(),
        start,
        version: 1,
        asset: asset.into(),
        r#in: 0,
        out: len,
        volume_db: Keyed::Num(0.0),
        transform: DEFAULT_TRANSFORM,
        color: None,
        effects: None,
        mask: None,
        chroma: None,
        steady: None,
        shapes: None,
        audio: None,
        linked_to: None,
        link: None,
        speed: None,
        speed_from: None,
        sound: None,
        beats: None,
        speed_cut: None,
        smooth: None,
        duration: None,
        transition: None,
        fade_in: None,
        fade_out: None,
        sound_fade_in: None,
        sound_fade_out: None,
    })
}

pub fn asset(id: &str, path: &str, kind: AssetKind, has_audio: bool, proxy: Option<&str>) -> Asset {
    Asset {
        id: id.into(),
        path: path.into(),
        kind,
        duration_frames: 300,
        src_fps: if kind == AssetKind::Audio {
            None
        } else {
            Some(30.0)
        },
        width: if kind == AssetKind::Audio {
            None
        } else {
            Some(1920.0)
        },
        height: if kind == AssetKind::Audio {
            None
        } else {
            Some(1080.0)
        },
        has_audio,
        vfr: false,
        proxy: proxy.map(String::from),
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: None,
        marks: None,
    }
}

pub fn track(id: &str, kind: TrackKind, name: &str, muted: bool, items: Vec<Item>) -> Track {
    Track {
        id: id.into(),
        kind,
        name: name.into(),
        muted,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items,
    }
}

pub fn empty_seq(id: &str, items: Vec<Item>) -> Sequence {
    Sequence {
        id: id.into(),
        name: "n".into(),
        tracks: vec![track(
            &format!("t_{id}"),
            TrackKind::Video,
            "V",
            false,
            items,
        )],
        markers: vec![],
        comments: vec![],
        master_db: None,
        size: None,
    }
}

/// A 30 fps project with one sequence and assets a1 (video, relative path, proxy) and m1 (audio, absolute path).
pub fn setup() -> (State, String) {
    let (mut project, sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            ..Default::default()
        },
    );
    project.assets.insert(
        "a1".into(),
        asset(
            "a1",
            "media/a.mp4",
            AssetKind::Video,
            false,
            Some("proxy/a.mp4"),
        ),
    );
    project.assets.insert(
        "m1".into(),
        asset("m1", "C:/abs/m.wav", AssetKind::Audio, true, None),
    );
    let id = sequence.id.clone();
    (State::new(project, vec![sequence]), id)
}

pub fn project_of(s: &State) -> &Project {
    &s.project
}
