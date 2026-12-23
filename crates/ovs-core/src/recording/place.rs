//! Placing the recorded sources on the timeline: pure, it only builds the ops (applied by the caller).
use super::state::SourceKind;
use ovs_project::{Asset, ClipItem, Item, State, Track, TrackKind, Transform, new_id};
use ovs_render::js::js_round;
use serde_json::{Value, json};

/// One recorded file, imported as an asset, with the recorder-clock time its recording started.
#[derive(Debug, Clone)]
pub struct Placed {
    pub kind: SourceKind,
    pub asset: Asset,
    pub start_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaceOps {
    /// The `addTrack` and `addItem` ops, in order, for one batch.
    pub ops: Vec<Value>,
    /// The track id made for each source.
    pub tracks: Vec<(SourceKind, String)>,
    /// The item id made for each source.
    pub clips: Vec<(SourceKind, String)>,
    /// A voice: the older takes (or the parts of them) it silenced.
    pub muted: Vec<String>,
}

pub const TRACK_NAMES: [(SourceKind, &str); 4] = [
    (SourceKind::Screen, "Screen"),
    (SourceKind::SystemSound, "Screen sound"),
    (SourceKind::Webcam, "Webcam"),
    (SourceKind::Mic, "Mic"),
];

/// Margin between the webcam picture and the frame's edges, in project pixels.
const PIP_MARGIN: f64 = 24.0;

/// The webcam picture: a quarter of the frame wide, in the bottom right corner. `x`/`y` are the offset of the
/// picture's centre from the frame's centre; the layer is fitted in a `(W*scale, H*scale)` box keeping its aspect.
pub fn pip_transform(frame_w: f64, frame_h: f64, src_w: f64, src_h: f64) -> Transform {
    let aspect = if src_w > 0.0 && src_h > 0.0 {
        src_w / src_h
    } else {
        16.0 / 9.0
    };
    let w_out = frame_w / 4.0;
    let (scale, h_out) = if aspect >= frame_w / frame_h {
        (0.25, w_out / aspect)
    } else {
        let s = frame_w / (4.0 * frame_h * aspect);
        (s, frame_h * s)
    };
    Transform::plain(
        frame_w / 2.0 - PIP_MARGIN - w_out / 2.0,
        frame_h / 2.0 - PIP_MARGIN - h_out / 2.0,
        scale,
        0.0,
        1.0,
    )
}

fn track_name(kind: SourceKind) -> &'static str {
    TRACK_NAMES
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("", |(_, n)| n)
}

fn is_video(kind: SourceKind) -> bool {
    matches!(kind, SourceKind::Screen | SourceKind::Webcam)
}

/// The ops that put every source of `placed` on its own track at the end of the sequence.
pub fn place_ops(st: &State, sequence: &str, placed: &[Placed]) -> Result<PlaceOps, String> {
    let seq = st
        .sequences
        .get(sequence)
        .ok_or_else(|| format!("sequence {sequence} not found"))?;
    let fps = st.project.fps;
    // Where the sequence ends now: the end of the last item of any track.
    let at = seq
        .tracks
        .iter()
        .flat_map(|t| &t.items)
        .map(|it| {
            let len = match it {
                Item::Clip(c) => c.len(),
                Item::Sequence(s) => s.out - s.r#in,
                Item::Scene(s) => s.duration,
                Item::Caption(c) => c.duration,
                Item::Blur(b) => b.duration,
                Item::Adjustment(a) => a.duration,
            };
            it.start() + len
        })
        .max()
        .unwrap_or(0);
    let first = placed
        .iter()
        .map(|p| p.start_ms)
        .fold(f64::INFINITY, f64::min);
    // Screen and Webcam go right after the last video track (Webcam above Screen); the sound tracks go last.
    let mut video_at = seq
        .tracks
        .iter()
        .rposition(|t| t.kind == TrackKind::Video)
        .map_or(0, |i| i + 1);
    let mut len = seq.tracks.len();
    let mut out = PlaceOps {
        ops: vec![],
        tracks: vec![],
        clips: vec![],
        muted: vec![],
    };
    for (kind, _) in TRACK_NAMES
        .iter()
        .filter(|(k, _)| matches!(k, SourceKind::Screen | SourceKind::Webcam))
        .chain(TRACK_NAMES.iter().filter(|(k, _)| !is_video(*k)))
    {
        let Some(p) = placed.iter().find(|p| p.kind == *kind) else {
            continue;
        };
        let index = if is_video(*kind) {
            let i = video_at;
            video_at += 1;
            i
        } else {
            len
        };
        len += 1;
        let track = new_id("t");
        let item = new_id("i");
        let transform = if *kind == SourceKind::Webcam {
            pip_transform(
                st.frame_of(sequence).width as f64,
                st.frame_of(sequence).height as f64,
                p.asset.width.unwrap_or(0.0),
                p.asset.height.unwrap_or(0.0),
            )
        } else {
            ovs_project::DEFAULT_TRANSFORM
        };
        let start = at + js_round((p.start_ms - first) * fps / 1000.0) as i64;
        out.ops.push(json!({
            "op": "addTrack", "sequence": sequence, "id": track, "index": index,
            "kind": if is_video(*kind) { "video" } else { "audio" },
            "name": track_name(*kind),
        }));
        out.ops.push(json!({
            "op": "addItem", "sequence": sequence, "track": track,
            "item": {
                "type": "clip", "id": item, "start": start, "asset": p.asset.id,
                "in": 0, "out": p.asset.duration_frames, "volumeDb": 0,
                "transform": serde_json::to_value(transform).map_err(|e| e.to_string())?,
            },
        }));
        out.tracks.push((*kind, track));
        out.clips.push((*kind, item));
    }
    Ok(out)
}

/// Whether a clip is a voice recorded while the timeline played ([`voice_ops`]'s mark on its file).
fn is_take(st: &State, c: &ClipItem) -> bool {
    st.project
        .assets
        .get(&c.asset)
        .is_some_and(|a| a.meta.get("voice") == Some(&Value::Bool(true)))
}

/// The ops that put a voice where it began: `at` on the timeline is `before_ms` into its file. An older take that begins
/// there falls silent; one from before or after it only for the part the new one covers (it is cut at the edges).
/// Nothing is deleted. The new one goes on a track of nothing but takes with room there, else on an empty one, else on a
/// new one named Voice.
pub fn voice_ops(
    st: &State,
    sequence: &str,
    asset: &Asset,
    at: i64,
    before_ms: f64,
) -> Result<PlaceOps, String> {
    let seq = st
        .sequences
        .get(sequence)
        .ok_or_else(|| format!("sequence {sequence} not found"))?;
    let fps = st.project.fps;
    let length = asset.duration_frames.max(1);
    let from = (js_round(before_ms * fps / 1000.0) as i64).clamp(0, length - 1);
    let end = at + length - from;
    // Closer than this to an edge is the same place: no sliver of an old take stays.
    let near = (js_round(fps / 4.0) as i64).max(1);
    let mut out = PlaceOps {
        ops: vec![],
        tracks: vec![],
        clips: vec![],
        muted: vec![],
    };
    for t in &seq.tracks {
        if t.kind != TrackKind::Audio || t.locked {
            continue;
        }
        for it in &t.items {
            let Item::Clip(c) = it else { continue };
            let (start, stop) = (c.start, c.start + c.len());
            if !is_take(st, c) || c.audio == Some(false) || start >= end || stop <= at {
                continue;
            }
            let mut cut = |item: &str, frame: i64| {
                let right = new_id("i");
                out.ops.push(json!({
                    "op": "splitItem", "sequence": sequence, "item": item, "at": frame, "rightId": right,
                }));
                right
            };
            let same = (start - at).abs() <= near;
            // The part that falls silent: the whole take, or what is left of it between the two cuts.
            let covered = if start < at && !same {
                cut(&c.id, at)
            } else {
                c.id.clone()
            };
            if !same && stop - end > near {
                cut(&covered, end);
            }
            out.ops.push(json!({
                "op": "setItem", "sequence": sequence, "item": covered, "patch": { "audio": false },
            }));
            out.muted.push(covered);
        }
    }
    let free = |t: &&Track| {
        t.kind == TrackKind::Audio
            && !t.locked
            && !t.muted
            && t.items.iter().all(|i| i.end() <= at || i.start() >= end)
    };
    let takes_only = |t: &&Track| {
        !t.items.is_empty()
            && t.items
                .iter()
                .all(|i| matches!(i, Item::Clip(c) if is_take(st, c)))
    };
    let home = seq
        .tracks
        .iter()
        .filter(free)
        .find(takes_only)
        .or_else(|| seq.tracks.iter().filter(free).find(|t| t.items.is_empty()));
    let track = match home {
        Some(t) => t.id.clone(),
        None => {
            let id = new_id("t");
            out.ops.push(json!({
                "op": "addTrack", "sequence": sequence, "id": id, "index": seq.tracks.len(),
                "kind": "audio", "name": "Voice",
            }));
            id
        }
    };
    let item = new_id("i");
    out.ops.push(json!({
        "op": "addItem", "sequence": sequence, "track": track,
        "item": {
            "type": "clip", "id": item, "start": at, "asset": asset.id,
            "in": from, "out": length, "volumeDb": 0,
            "transform": serde_json::to_value(ovs_project::DEFAULT_TRANSFORM).map_err(|e| e.to_string())?,
        },
    }));
    out.tracks.push((SourceKind::Mic, track));
    out.clips.push((SourceKind::Mic, item));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_project::{
        Actor, ActorKind, ApplyOpts, CreateProjectOpts, Sequence, apply_json, create_project,
        parse_json,
    };
    use serde_json::json;

    fn state(fps: f64) -> (State, String) {
        let (p, s) = create_project(
            "t",
            CreateProjectOpts {
                fps: Some(fps),
                ..Default::default()
            },
        );
        let id = s.id.clone();
        (State::new(p, vec![s]), id)
    }

    fn asset(id: &str, kind: &str, frames: i64, size: Option<(f64, f64)>) -> Asset {
        serde_json::from_value(json!({
            "id": id, "path": format!("media/recordings/x/{id}.mkv"), "kind": kind,
            "durationFrames": frames, "srcFps": null,
            "width": size.map(|s| s.0), "height": size.map(|s| s.1),
            "hasAudio": kind == "audio", "vfr": false, "proxy": null, "meta": {},
        }))
        .unwrap()
    }

    fn placed(kind: SourceKind, start_ms: f64) -> Placed {
        let (k, size) = match kind {
            SourceKind::Screen | SourceKind::Webcam => ("video", Some((1280.0, 720.0))),
            _ => ("audio", None),
        };
        Placed {
            kind,
            asset: asset(&format!("a{}", kind as u8), k, 300, size),
            start_ms,
        }
    }

    fn all_four() -> Vec<Placed> {
        vec![
            placed(SourceKind::Screen, 1000.0),
            placed(SourceKind::SystemSound, 1040.0),
            placed(SourceKind::Webcam, 1100.0),
            placed(SourceKind::Mic, 1000.0),
        ]
    }

    fn apply(st: &mut State, ps: &[Placed], ops: &PlaceOps) {
        for p in ps {
            st.project
                .assets
                .insert(p.asset.id.clone(), p.asset.clone());
        }
        let who = Actor {
            kind: ActorKind::Human,
            name: "test".into(),
        };
        apply_json(st, &who, &ops.ops, ApplyOpts::default()).unwrap();
    }

    fn seq<'a>(st: &'a State, id: &str) -> &'a Sequence {
        &st.sequences[id]
    }

    /// Start frames in `SourceKind::ALL` order (screen, sound, webcam, mic).
    fn starts(st: &State, id: &str, ops: &PlaceOps) -> Vec<i64> {
        SourceKind::ALL
            .iter()
            .map(|k| {
                let item = &ops.clips.iter().find(|(c, _)| c == k).unwrap().1;
                seq(st, id)
                    .tracks
                    .iter()
                    .flat_map(|t| &t.items)
                    .find(|i| i.id() == item)
                    .unwrap()
                    .start()
            })
            .collect()
    }

    fn push_clip(st: &mut State, seq_id: &str, track: usize, start: i64, len: i64) {
        let item: Item = parse_json(json!({
            "type": "clip", "id": format!("i-old-{start}"), "start": start, "version": 1,
            "asset": "old", "in": 0, "out": len, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1},
        }))
        .unwrap();
        st.sequences[seq_id].tracks[track].items.push(item);
    }

    #[test]
    fn empty_sequence_places_at_zero_with_offsets() {
        let (mut st, id) = state(30.0);
        let ps = all_four();
        let ops = place_ops(&st, &id, &ps).unwrap();
        apply(&mut st, &ps, &ops);
        assert_eq!(starts(&st, &id, &ops), [0, 1, 3, 0]);
    }

    #[test]
    fn after_the_last_clip_of_any_track() {
        let (mut st, id) = state(30.0);
        push_clip(&mut st, &id, 1, 150, 300); // audio, ends at 450
        push_clip(&mut st, &id, 0, 0, 300); // video, ends at 300
        let ps = all_four();
        let ops = place_ops(&st, &id, &ps).unwrap();
        apply(&mut st, &ps, &ops);
        let s = starts(&st, &id, &ops);
        assert_eq!(s, [450, 451, 453, 450]);
    }

    #[test]
    fn track_positions() {
        let (mut st, id) = state(30.0);
        let ps = all_four();
        let ops = place_ops(&st, &id, &ps).unwrap();
        apply(&mut st, &ps, &ops);
        let names: Vec<_> = seq(&st, &id)
            .tracks
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["V1", "Screen", "Webcam", "A1", "CC", "Screen sound", "Mic"]
        );
        assert_eq!(ops.tracks.len(), 4);
        assert_eq!(ops.clips.len(), 4);

        let (mut st, id) = state(30.0);
        st.sequences[&id].tracks.remove(0);
        let ops = place_ops(&st, &id, &ps).unwrap();
        apply(&mut st, &ps, &ops);
        let names: Vec<_> = seq(&st, &id)
            .tracks
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["Screen", "Webcam", "A1", "CC", "Screen sound", "Mic"]
        );
    }

    #[test]
    fn pip_is_a_quarter_wide_bottom_right_with_24px() {
        let t = pip_transform(1920.0, 1080.0, 1280.0, 720.0);
        assert_eq!(
            (t.scale.value(), t.x.value(), t.y.value()),
            (0.25, 696.0, 381.0)
        );
        assert_eq!((t.rotation.value(), t.opacity.value()), (0.0, 1.0));
        let t = pip_transform(1920.0, 1080.0, 640.0, 480.0);
        assert!((t.scale.value() - 1.0 / 3.0).abs() < 1e-12);
        assert!((t.x.value() - 696.0).abs() < 1e-9 && (t.y.value() - 336.0).abs() < 1e-9);
        // No size known: 16:9.
        assert_eq!(pip_transform(1920.0, 1080.0, 0.0, 0.0).y.value(), 381.0);
    }

    #[test]
    fn only_the_sources_given() {
        let (mut st, id) = state(30.0);
        let ps = vec![placed(SourceKind::Mic, 5.0)];
        let ops = place_ops(&st, &id, &ps).unwrap();
        assert_eq!(ops.tracks.len(), 1);
        assert_eq!(ops.clips.len(), 1);
        assert_eq!(ops.ops.len(), 2);
        apply(&mut st, &ps, &ops);
        let names: Vec<_> = seq(&st, &id)
            .tracks
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(names, ["V1", "A1", "CC", "Mic"]);
    }

    /// A take of `frames` frames placed at `at`, its first `before` frames recorded before the timeline played.
    fn take(st: &mut State, id: &str, name: &str, at: i64, frames: i64, before: i64) -> PlaceOps {
        let mut a = asset(name, "audio", frames, None);
        a.meta.insert("voice".into(), json!(true));
        let ops = voice_ops(st, id, &a, at, before as f64 * 1000.0 / st.project.fps).unwrap();
        let p = Placed {
            kind: SourceKind::Mic,
            asset: a,
            start_ms: 0.0,
        };
        apply(st, &[p], &ops);
        ops
    }

    /// (track name, file, start, end, heard) of every clip.
    fn sounds(st: &State, id: &str) -> Vec<(String, String, i64, i64, bool)> {
        seq(st, id)
            .tracks
            .iter()
            .flat_map(|t| {
                t.items.iter().filter_map(|i| match i {
                    Item::Clip(c) => Some((
                        t.name.clone(),
                        c.asset.clone(),
                        c.start,
                        c.start + c.len(),
                        c.audio != Some(false),
                    )),
                    _ => None,
                })
            })
            .collect()
    }

    fn row(t: &str, a: &str, from: i64, to: i64, heard: bool) -> (String, String, i64, i64, bool) {
        (t.into(), a.into(), from, to, heard)
    }

    #[test]
    fn a_voice_lies_where_it_began_and_the_next_take_there_silences_it() {
        let (mut st, id) = state(30.0);
        let one = take(&mut st, &id, "one", 90, 160, 10);
        assert_eq!(sounds(&st, &id), [row("A1", "one", 90, 240, true)]);
        let Item::Clip(c) = &seq(&st, &id).tracks[1].items[0] else {
            panic!("clip")
        };
        assert_eq!((c.r#in, c.out), (10, 160));
        assert!(one.muted.is_empty());
        // Again from (nearly) the same place, shorter: all of the older one is silent, on its own track.
        let two = take(&mut st, &id, "two", 92, 60, 0);
        assert_eq!(two.muted.len(), 1);
        assert_eq!(
            sounds(&st, &id),
            [
                row("A1", "one", 90, 240, false),
                row("Voice", "two", 92, 152, true)
            ]
        );
        // One further on goes behind the first take, where there is room.
        take(&mut st, &id, "three", 300, 30, 0);
        assert_eq!(sounds(&st, &id)[1], row("A1", "three", 300, 330, true));
    }

    #[test]
    fn a_slip_said_again_silences_only_what_it_covers() {
        let (mut st, id) = state(30.0);
        take(&mut st, &id, "one", 0, 300, 0);
        let two = take(&mut st, &id, "two", 100, 50, 0);
        assert_eq!(two.muted.len(), 1);
        assert_eq!(
            sounds(&st, &id),
            [
                row("A1", "one", 0, 100, true),
                row("A1", "one", 100, 150, false),
                row("A1", "one", 150, 300, true),
                row("Voice", "two", 100, 150, true)
            ]
        );
        // One that ends just before the older one leaves no sliver of it, and one that begins inside the new one goes.
        take(&mut st, &id, "three", 140, 157, 0);
        let all = sounds(&st, &id);
        assert!(all.contains(&row("A1", "one", 150, 300, false)), "{all:?}");
        assert!(
            all.contains(&row("Voice", "two", 100, 140, true)),
            "{all:?}"
        );
        assert!(
            all.contains(&row("Voice", "two", 140, 150, false)),
            "{all:?}"
        );
        let heard: Vec<_> = all.iter().filter(|r| r.4).map(|r| (r.2, r.3)).collect();
        assert_eq!(heard, [(0, 100), (100, 140), (140, 297)]);
    }

    #[test]
    fn a_voice_keeps_off_music_and_locked_tracks() {
        let (mut st, id) = state(30.0);
        let music = placed(SourceKind::Mic, 0.0);
        let ops = json!([{ "op": "addItem", "sequence": id, "track": seq(&st, &id).tracks[1].id, "item": {
            "type": "clip", "id": "i-music", "start": 0, "asset": music.asset.id, "in": 0, "out": 50, "volumeDb": 0,
            "transform": serde_json::to_value(ovs_project::DEFAULT_TRANSFORM).unwrap() } }]);
        let ops = PlaceOps {
            ops: ops.as_array().unwrap().clone(),
            tracks: vec![],
            clips: vec![],
            muted: vec![],
        };
        apply(&mut st, &[music], &ops);
        let one = take(&mut st, &id, "one", 200, 60, 0);
        assert!(one.muted.is_empty());
        assert_eq!(sounds(&st, &id)[1], row("Voice", "one", 200, 260, true));
        let voice = one.tracks[0].1.clone();
        let who = Actor {
            kind: ActorKind::Human,
            name: "test".into(),
        };
        let lock = [
            json!({ "op": "setTrack", "sequence": id, "track": voice, "patch": { "locked": true } }),
        ];
        apply_json(&mut st, &who, &lock, ApplyOpts::default()).unwrap();
        // Locked: neither silenced nor written on.
        let two = take(&mut st, &id, "two", 200, 60, 0);
        assert!(two.muted.is_empty());
        assert_ne!(two.tracks[0].1, voice);
        assert_eq!(sounds(&st, &id)[1], row("Voice", "one", 200, 260, true));
    }

    #[test]
    fn a_voice_stopped_at_once_is_a_frame_long() {
        let (mut st, id) = state(30.0);
        take(&mut st, &id, "one", 5, 10, 40);
        assert_eq!(sounds(&st, &id), [row("A1", "one", 5, 6, true)]);
    }

    #[test]
    fn webcam_clip_carries_the_pip_transform_and_unknown_sequence_is_an_error() {
        let (mut st, id) = state(30.0);
        let ps = vec![placed(SourceKind::Webcam, 0.0)];
        let ops = place_ops(&st, &id, &ps).unwrap();
        apply(&mut st, &ps, &ops);
        let Item::Clip(c) = &seq(&st, &id).tracks[1].items[0] else {
            panic!("clip")
        };
        assert_eq!(
            (c.transform.scale.value(), c.transform.x.value()),
            (0.25, 696.0)
        );
        assert_eq!((c.r#in, c.out, c.volume_db.value()), (0, 300, 0.0));
        assert!(place_ops(&st, "nope", &ps).is_err());
    }
}
