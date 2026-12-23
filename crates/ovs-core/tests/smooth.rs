//! Smooth and its job `frames-between`: a scripted model makes the pictures between two of a slowed clip's, held to the
//! contract at its try; what the file has itself is used first, and what was made is made once.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ovs_core::models::between::tried;
use serde_json::{Value, json};

use crate::agent_models::{approve_first, job_done};
use crate::common::*;
use crate::vfx_jobs::{Project, ffmpeg, read, setup, size_of, write};

const SIZE: (usize, usize) = (320, 180);
const BAR: usize = 20;

/// Picture `k` (its fraction with it) of the clip's file: a white bar goes right 4 pixels a frame, stands from 50 to 60,
/// and from there on it is another shot, in which it goes back.
fn bar(k: f64) -> (f64, bool) {
    if k < 60.0 {
        (4.0 * k.min(50.0), false)
    } else {
        (280.0 - 4.0 * (k - 60.0), true)
    }
}

fn drawn(left: f64, other: bool) -> Vec<u8> {
    let left = left.round() as i64;
    let ground = if other { [210, 90, 20] } else { [20, 40, 90] };
    let on = |x: usize| (left..left + BAR as i64).contains(&(x as i64));
    (0..SIZE.0 * SIZE.1)
        .flat_map(|i| if on(i % SIZE.0) { [255; 3] } else { ground })
        .collect()
}

/// Where the bar begins on every picture, and whether it is the other shot.
fn bars(rgb: &[u8]) -> Vec<(f64, bool)> {
    let row = SIZE.1 / 2 * SIZE.0 * 3;
    (rgb.as_chunks::<{ SIZE.0 * SIZE.1 * 3 }>().0.iter())
        .map(|p| {
            let line = &p[row..row + SIZE.0 * 3];
            // What it covers, in pixels, so that a soft edge counts for a part.
            let on = |x: usize| (f64::from(line[x * 3 + 2]) - 100.0).max(0.0) / 155.0;
            let (sum, at) =
                (0..SIZE.0).fold((0.0, 0.0), |(s, a), x| (s + on(x), a + on(x) * x as f64));
            (
                at / f64::max(sum, 1e-6) - (BAR as f64 - 1.0) / 2.0,
                p[1] > 65,
            )
        })
        .collect()
}

/// How the scripted model answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Right,
    Copies,
    LaidOver,
    Backwards,
    Short,
}

/// What it was given: how many pictures, and how many it was asked for.
type Calls = Arc<Mutex<Vec<(usize, usize)>>>;

fn answer(way: Way, job: &Value, calls: &Calls) -> Value {
    let out = PathBuf::from(job["out"].as_str().unwrap());
    let i = &job["inputs"];
    let video = PathBuf::from(i["video"]["path"].as_str().unwrap());
    let asked: Vec<(usize, f64)> = serde_json::from_str(i["between"].as_str().unwrap()).unwrap();
    let (w, h) = size_of(&video);
    let rgb = read(&video);
    let one = w * h * 3;
    if i.get("frames").is_some() {
        assert_eq!(i["frames"], rgb.len() / one);
    }
    calls.lock().unwrap().push((rgb.len() / one, asked.len()));
    let at = |k: usize| &rgb[k * one..(k + 1) * one];
    let seen = if (w, h) == SIZE { bars(&rgb) } else { vec![] };
    let mut made = vec![];
    for (a, t) in &asked {
        assert!(*t > 0.0 && *t < 1.0 && a + 1 < rgb.len() / one, "{asked:?}");
        made.extend(match way {
            Way::Copies => at(*a).to_vec(),
            Way::LaidOver => (at(*a).iter().zip(at(a + 1)))
                .map(|(a, b)| (f64::from(*a) * (1.0 - t) + f64::from(*b) * t) as u8)
                .collect(),
            _ if seen.is_empty() => tried(4 * *a as i32 + (4.0 * t) as i32, (w as u32, h as u32)),
            _ => {
                let ((p, s), (q, r)) = (seen[*a], seen[a + 1]);
                assert!(
                    s == r && (p - q).abs() > 0.5,
                    "nothing to make between {a} and the next"
                );
                drawn(p + (q - p) * t, s)
            }
        });
    }
    match way {
        Way::Backwards => made = made.chunks(one).rev().flatten().copied().collect(),
        Way::Short => made.truncate(made.len() - if made.len() > one { one } else { 0 }),
        _ => {}
    }
    write(&out.join("made.mkv"), (w, h), &made);
    json!({ "kind": "video", "files": ["made.mkv"] })
}

fn recipe(id: &str, most: Option<u32>) -> Value {
    let mut inputs = vec![
        json!({ "id": "video", "type": "asset", "label": "Video", "required": true, "accepts": ["video"] }),
        json!({ "id": "between", "type": "text", "label": "Pictures wanted", "required": true }),
    ];
    if let Some(m) = most {
        inputs.push(json!({ "id": "frames", "type": "integer", "label": "Frames", "required": true, "max": m }));
    }
    json!({
        "id": id, "name": format!("Smooth {id}"), "kind": "video", "capabilities": ["frames-between"],
        "summary": "Makes pictures between two.", "vramGb": 2,
        "python": { "packages": [], "torch": false },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["model.safetensors"] }],
        "inputs": inputs, "output": "video",
        "guide": "A video and the places in, a picture for each out; no settings. Source: https://huggingface.co/facebook/musicgen-small"
    })
}

fn plays(p: &Project, way: Way) -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    *p.engine.reply.lock().unwrap() =
        Arc::new(move |_, job| (vec![json!({ "result": answer(way, job, &kept) })], 0));
    calls
}

async fn brings(p: &Project, recipe: Value, way: Way) -> Value {
    plays(p, way);
    let r = p.write(recipe).await;
    if r.status == 200 {
        return job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    }
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    approve_first(&p.core).await
}

/// The clip `c` shows source frames 30 to 90 of the bar's file (at `rate` pictures a second), as fast as it was filmed.
async fn with_bar(rate: usize) -> Project {
    let p = setup().await;
    let rgb: Vec<u8> = (0..120 * rate / 30)
        .flat_map(|k| {
            let (left, other) = bar(k as f64 * 30.0 / rate as f64);
            drawn(left, other)
        })
        .collect();
    let file = p.dir.join("media").join("막대 bar.mkv");
    let plain = file.with_file_name("plain.mkv");
    write(&plain, SIZE, &rgb);
    let (from, to, fps) = (
        plain.to_str().unwrap(),
        file.to_str().unwrap(),
        rate.to_string(),
    );
    let args = [
        "-r", &fps, "-i", from, "-c:v", "ffv1", "-pix_fmt", "bgr0", to,
    ];
    ffmpeg(&args, &[]);
    edit(&p, json!([
        { "op": "addAsset", "asset": { "id": "b", "path": "media/막대 bar.mkv", "kind": "video", "durationFrames": 120, "srcFps": rate,
            "width": 320, "height": 180, "hasAudio": false, "vfr": false, "proxy": null, "meta": {} } },
        { "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "asset": "b", "in": 30, "out": 90 } }
    ]))
    .await;
    p
}

async fn edit(p: &Project, ops: Value) {
    let r = p
        .core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

async fn patch(p: &Project, patch: Value) {
    edit(
        p,
        json!([{ "op": "setItem", "sequence": p.seq, "item": "c", "patch": patch }]),
    )
    .await;
}

async fn clip(p: &Project) -> Value {
    let sq = p.core.get(&format!("/api/sequence/{}", p.seq)).await.json();
    (sq["tracks"].as_array().unwrap().iter())
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .find(|i| i["id"] == "c")
        .unwrap()
}

async fn asks(p: &Project, more: Value) -> Resp {
    let mut body = json!({ "items": ["c"], "sequence": p.seq, "actor": human() });
    for (k, v) in more.as_object().unwrap() {
        body[k] = v.clone();
    }
    p.core.post("/api/smooth", body).await
}

async fn done(p: &Project, more: Value) -> Value {
    let r = asks(p, more).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(
        &p.core,
        r.json()["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{}", r.text())),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    j["result"].clone()
}

async fn status(p: &Project) -> Value {
    let r = p
        .core
        .get(&format!("/api/smooth?sequence={}&item=c", p.seq))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// What the preview is told for the clip as it stands.
async fn preview(p: &Project) -> Value {
    let c = clip(p).await;
    let n = |k: &str| c[k].as_i64().unwrap_or(0);
    let r = p
        .core
        .get(&format!(
            "/api/speed/smooth?asset=b&speed={}&from={}&cut={}&start=0&end={}",
            c["speed"],
            n("speedFrom"),
            n("speedCut"),
            n("duration"),
        ))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

/// The smooth files there are, without the ones the preview plays.
fn made(p: &Project) -> Vec<PathBuf> {
    fn inside(d: &Path) -> Vec<PathBuf> {
        let all = std::fs::read_dir(d).into_iter().flatten().flatten();
        all.flat_map(|e| {
            if e.path().is_dir() {
                inside(&e.path())
            } else {
                vec![e.path()]
            }
        })
        .collect()
    }
    let mut all = inside(&p.dir.join("media").join("smooth"));
    all.retain(|f| f.extension().is_some_and(|e| e == "mkv"));
    all.sort();
    all
}

/// Every frame of a smooth file shows the bar where it was at that moment, `place(speed frame)` of the source, whose
/// pictures are 1 apart.
fn holds(file: &Path, from: i64, place: impl Fn(i64) -> f64) {
    holds_apart(1.0, file, from, place);
}

/// The same for a source whose pictures are `gap` apart.
fn holds_apart(gap: f64, file: &Path, from: i64, place: impl Fn(i64) -> f64) {
    let (last, half) = (60.0 - gap, 60.0 - gap / 2.0);
    let all = bars(&read(file));
    for (j, (left, other)) in all.iter().enumerate() {
        let k = place(from + j as i64);
        // Halfway, which is nearer is a rounding of the file's times.
        if (k - half).abs() < 0.01 {
            continue;
        }
        // Between two shots the nearer one, and the later one from the middle on.
        let k = if k > last && k < 60.0 {
            if k < half { last } else { 60.0 }
        } else {
            k
        };
        let (want, shot) = bar(k);
        assert!(
            (left - want).abs() < 1.1 && *other == shot,
            "frame {j} (source {k}): {left} {want}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slowed_clip_gets_the_frames_in_between() {
    let p = with_bar(30).await;
    assert_eq!(status(&p).await["useful"], false);
    let r = asks(&p, json!({})).await;
    assert!(
        r.status == 400 && r.text().contains("slower than 100"),
        "{}",
        r.text()
    );

    patch(
        &p,
        json!({ "speed": 0.5, "speedFrom": 30, "duration": 120 }),
    )
    .await;
    let said = status(&p).await;
    assert_eq!(
        said,
        json!({ "useful": true, "needsModel": true, "model": null, "ready": false, "seconds": null })
    );
    let r = asks(&p, json!({})).await;
    assert_eq!(
        (r.status, &r.json()["error"]["code"]),
        (409, &json!("NeedsModel")),
        "{}",
        r.text()
    );
    assert!(r.text().contains("frames-between"), "{}", r.text());
    assert_eq!(preview(&p).await["state"], "unavailable");

    let j = brings(&p, recipe("rife", Some(24)), Way::Right).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert_eq!(j["result"]["output"]["offPx"], 0.0, "{j}");
    let calls = plays(&p, Way::Right);
    let result = done(&p, json!({})).await;
    assert_eq!(result, json!({ "applied": ["c"], "model": "rife" }));
    assert_eq!(clip(&p).await["smooth"], true);
    // 90 source frames, a second of the timeline on both sides, at most 24 at once: none of those that stand, none over
    // the cut.
    let all = calls.lock().unwrap().clone();
    assert!(
        all.len() >= 4 && all.iter().all(|(frames, _)| (2..=24).contains(frames)),
        "{all:?}"
    );
    assert_eq!(all.iter().map(|c| c.1).sum::<usize>(), 80, "{all:?}");

    let said = preview(&p).await;
    assert_eq!(
        (&said["state"], &said["from"]),
        (&json!("ready"), &json!(-30)),
        "{said}"
    );
    let files = made(&p);
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("-30_150.mkv"), "{files:?}");
    assert_eq!(read(&files[0]).len(), 180 * 320 * 180 * 3);
    holds(&files[0], -30, |m| 30.0 + m as f64 / 2.0);
    holds(&p.dir.join(said["path"].as_str().unwrap()), -30, |m| {
        30.0 + m as f64 / 2.0
    });
    // What a frame of the timeline shows.
    let png = p
        .core
        .get(&format!("/api/frame?sequence={}&at=21", p.seq))
        .await;
    assert_eq!(png.status, 200, "{}", png.text());
    let rgb = ffmpeg(
        &[
            "-i",
            "-",
            "-vf",
            "scale=320:180",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ],
        &png.body,
    );
    let left = bars(&rgb)[0].0;
    assert!((left - 162.0).abs() < 1.5, "{left}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_made_is_made_once() {
    let p = with_bar(30).await;
    brings(&p, recipe("rife", None), Way::Right).await;
    patch(
        &p,
        json!({ "speed": 0.5, "speedFrom": 30, "duration": 120 }),
    )
    .await;
    let calls = plays(&p, Way::Right);
    done(&p, json!({})).await;
    let once = calls.lock().unwrap().len();
    assert!(status(&p).await["ready"] == true && once > 0);

    // Off and on again, or trimmed: there at once.
    let r = asks(&p, json!({ "on": false })).await;
    assert_eq!((r.status, r.json()), (200, json!({ "applied": ["c"] })));
    assert_eq!(clip(&p).await["smooth"], Value::Null);
    assert_eq!(status(&p).await["ready"], true);
    let r = asks(&p, json!({})).await;
    assert_eq!((r.status, r.json()), (200, json!({ "applied": ["c"] })));
    let trim = |edge: &str, to: i64| json!({ "op": "trimItem", "sequence": p.seq, "item": "c", "edge": edge, "to": to });
    edit(&p, json!([trim("start", 20), trim("end", 80)])).await;
    assert_eq!(preview(&p).await["state"], "ready");
    let r = asks(&p, json!({})).await;
    assert_eq!(r.json(), json!({ "applied": ["c"] }), "{}", r.text());
    assert_eq!(calls.lock().unwrap().len(), once);

    // Another speed: not there, and made next to the first, which an undo finds again.
    p.undo().await;
    patch(
        &p,
        json!({ "speed": 0.25, "speedFrom": 30, "duration": 240 }),
    )
    .await;
    assert_eq!(status(&p).await["ready"], false);
    assert_eq!(preview(&p).await["state"], "unavailable");
    done(&p, json!({})).await;
    assert_eq!(made(&p).len(), 2);
    p.undo().await;
    assert_eq!(preview(&p).await["state"], "ready");
    // Asked for again, it is made again.
    let before = calls.lock().unwrap().len();
    done(&p, json!({ "again": true })).await;
    assert!(calls.lock().unwrap().len() > before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reversed_clip_goes_back_smoothly() {
    let p = with_bar(30).await;
    brings(&p, recipe("rife", Some(16)), Way::Right).await;
    patch(
        &p,
        json!({ "speed": -0.5, "speedFrom": 90, "duration": 120 }),
    )
    .await;
    done(&p, json!({})).await;
    let from = preview(&p).await["from"].as_i64().unwrap();
    holds(&made(&p)[0], from, |m| 89.0 - m as f64 / 2.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fast_recording_needs_no_model() {
    let p = with_bar(120).await;
    patch(
        &p,
        json!({ "speed": 0.25, "speedFrom": 30, "duration": 240 }),
    )
    .await;
    let said = status(&p).await;
    assert_eq!(
        (&said["useful"], &said["needsModel"]),
        (&json!(true), &json!(false)),
        "{said}"
    );
    let result = done(&p, json!({})).await;
    assert_eq!(result, json!({ "applied": ["c"], "model": null }));
    let from = preview(&p).await["from"].as_i64().unwrap();
    holds_apart(0.25, &made(&p)[0], from, |m| 30.0 + m as f64 / 4.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_breaks_the_contract_is_not_taken() {
    let p = setup().await;
    let mut no_places = recipe("bad", None);
    no_places["inputs"].as_array_mut().unwrap().pop();
    let few = recipe("bad", Some(1));
    let mut more = recipe("bad", Some(9));
    more["inputs"][2] =
        json!({ "id": "style", "type": "text", "label": "Style", "required": true });
    for (r, says) in [(no_places, "between"), (few, "frames"), (more, "style")] {
        let a = p.write(r).await;
        assert!(a.status == 400 && a.text().contains(says), "{}", a.text());
    }
    for (way, says) in [
        (Way::Copies, "true place"),
        (Way::LaidOver, "true place"),
        (Way::Backwards, "true place"),
        (Way::Short, "frames"),
    ] {
        let j = brings(&p, recipe("bad", None), way).await;
        assert_eq!(j["result"]["works"], false, "{way:?}: {j}");
        let e = j["result"]["error"].as_str().unwrap();
        assert!(e.contains(says), "{way:?}: {e}");
    }
}

/// An agent need not wait for the job before it ends its run: what was asked is done all the same, outside the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_smooth_after_the_run_it_was_asked_in() {
    let p = with_bar(120).await;
    patch(
        &p,
        json!({ "speed": 0.5, "speedFrom": 30, "duration": 120 }),
    )
    .await;
    let run = p.core.run_of(agent()).await;
    let held = p.core.hold_the_queue().await;
    let r = asks(&p, json!({ "actor": agent(), "runId": run })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    p.core.end_run(&run).await;
    held.let_go();
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(clip(&p).await["smooth"], json!(true));
}
