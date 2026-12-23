//! Upscale and its job `upscale-video`: a scripted model draws a clip larger, held to the contract at its try; the new file
//! takes the clip's place and is made once.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::agent_models::{approve_first, job_done};
use crate::common::*;
use crate::vfx_jobs::{Project, ffmpeg, read, setup, size_of, write};

/// How the scripted model answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Every pixel as often as it takes.
    Right,
    /// The same, this much lighter with every call.
    Lighter(u8),
    SameSize,
    Swapped,
    Backwards,
    Flickers,
    Short,
}

#[derive(Clone, Debug, PartialEq)]
struct Call {
    size: (usize, usize),
    wanted: (usize, usize),
    frames: usize,
}

type Calls = Arc<Mutex<Vec<Call>>>;

fn answer(way: Way, job: &Value, calls: &Calls) -> Value {
    let out = PathBuf::from(job["out"].as_str().unwrap());
    let i = &job["inputs"];
    let video = PathBuf::from(i["video"]["path"].as_str().unwrap());
    let side = |k: &str| i[k].as_u64().unwrap() as usize;
    let ((w, h), (tw, th)) = (size_of(&video), (side("width"), side("height")));
    let rgb = read(&video);
    let frames = rgb.len() / (w * h * 3);
    let nth = {
        let mut calls = calls.lock().unwrap();
        calls.push(Call {
            size: (w, h),
            wanted: (tw, th),
            frames,
        });
        calls.len()
    };
    let (tw, th) = if way == Way::SameSize {
        (w, h)
    } else {
        (tw, th)
    };
    let mut made = Vec::with_capacity(tw * th * 3 * frames);
    for k in 0..frames {
        let from = if way == Way::Backwards {
            frames - 1 - k
        } else {
            k
        };
        for y in 0..th {
            for x in 0..tw {
                let at = ((from * h + y * h / th) * w + x * w / tw) * 3;
                let p = &rgb[at..at + 3];
                let more = match way {
                    Way::Lighter(by) => by * (nth as u8 - 1),
                    Way::Flickers if k % 2 == 1 => 11,
                    _ => 0,
                };
                let p = [p[0], p[1], p[2]].map(|v| v.saturating_add(more));
                made.extend(if way == Way::Swapped {
                    [p[2], p[1], p[0]]
                } else {
                    p
                });
            }
        }
    }
    if way == Way::Short && frames > 1 {
        made.truncate(made.len() - tw * th * 3);
    }
    write(&out.join("made.mkv"), (tw, th), &made);
    json!({ "kind": "video", "files": ["made.mkv"] })
}

fn upscaler(id: &str, most: Option<u32>) -> Value {
    let side = |k: &str| json!({ "id": k, "type": "integer", "label": k, "required": true });
    let mut inputs = vec![
        json!({ "id": "video", "type": "asset", "label": "Video", "required": true, "accepts": ["video"] }),
        side("width"),
        side("height"),
    ];
    if let Some(m) = most {
        inputs.push(json!({ "id": "frames", "type": "integer", "label": "Frames", "required": true, "max": m }));
    }
    json!({
        "id": id, "name": format!("Larger {id}"), "kind": "video", "capabilities": ["upscale-video"],
        "summary": "Draws a video larger.", "vramGb": 2,
        "python": { "packages": [], "torch": false },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["model.safetensors"] }],
        "inputs": inputs, "output": "video",
        "guide": "A video and a size in, the video in that size out; no settings. Source: https://huggingface.co/facebook/musicgen-small"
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

async fn done(p: &Project, more: Value) -> Value {
    let r = p.asks("upscale", more).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    j["result"].clone()
}

async fn sizes(p: &Project) -> Value {
    let r = p
        .core
        .get(&format!("/api/vfx/upscale?sequence={}&item=c", p.seq))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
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

/// The lightness in the middle of every frame.
fn lights(file: &Path) -> Vec<u8> {
    let (w, h) = size_of(file);
    (read(file).chunks_exact(w * h * 3))
        .map(|f| f[(h / 2 * w + w / 2) * 3 + 1])
        .collect()
}

/// A model an agent brought before the job had rules is not passed over in silence.
#[tokio::test(flavor = "multi_thread")]
async fn an_upscaler_from_before_the_job_is_named() {
    let p = setup().await;
    let mut old = upscaler("old-one", None);
    old["capabilities"] = json!(["video-upscale", "video-to-video"]);
    old["inputs"] = json!([]);
    *p.engine.reply.lock().unwrap() = Arc::new(|_, job| {
        write(
            &PathBuf::from(job["out"].as_str().unwrap()).join("made.mkv"),
            (32, 32),
            &[90; 32 * 32 * 3],
        );
        let made = json!({ "result": { "kind": "video", "files": ["made.mkv"] } });
        (vec![made], 0)
    });
    let r = p.write(old).await;
    let j = if r.status == 200 {
        job_done(&p.core, r.json()["id"].as_str().unwrap()).await
    } else {
        approve_first(&p.core).await
    };
    assert_eq!(j["result"]["works"], true, "{j}");
    let r = p.asks("upscale", json!({})).await;
    assert_eq!(r.status, 409, "{}", r.text());
    for said in ["Installed here already: old-one, ", "under the same id"] {
        assert!(r.text().contains(said), "{}", r.text());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_drawn_larger_in_parts_and_keeps_what_it_shows() {
    let p = setup().await;
    let r = p.asks("upscale", json!({})).await;
    assert_eq!(
        (r.status, &r.json()["error"]["code"]),
        (409, &json!("NeedsModel")),
        "{}",
        r.text()
    );
    assert!(r.text().contains("upscale-video"), "{}", r.text());

    let j = brings(&p, upscaler("big", Some(50)), Way::Right).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert_eq!(
        j["result"]["output"]["finer"], false,
        "it only repeats pixels: {j}"
    );
    let list = p.core.get("/api/vfx/models").await.json();
    assert_eq!(
        list["jobs"]["upscale-video"],
        json!([{ "id": "big", "name": "Larger big" }])
    );
    // The library has one row for both: it lists this beside the models that draw a picture larger.
    for cap in ["upscale", "upscale-video"] {
        let at = format!("/api/models/store?noHf=1&capability={cap}");
        let found = p.core.get(&at).await.json();
        assert_eq!(found["cards"][0]["id"], "big", "{cap}: {found}");
    }

    // The clip stands small, turned, cropped, slowed, with a drawn mask: none of it changes.
    let looks = json!({ "transform": { "x": 40, "y": -10, "scale": { "keys": [{ "f": 0, "v": 0.25 }, { "f": 59, "v": 0.5 }] },
        "rotation": 5, "opacity": 1, "crop": { "left": 0.1, "top": 0, "right": 0, "bottom": 0.2 } } });
    patch(&p, looks).await;
    patch(
        &p,
        json!({ "speed": 0.5, "speedFrom": 30, "duration": 120 }),
    )
    .await;
    let before = clip(&p).await;
    let said = sizes(&p).await;
    // A 1920 x 1080 frame: at 50 % three source pixels wide for one.
    assert_eq!(said["from"], json!([320.0, 180.0]), "{said}");
    assert_eq!(
        said["sizes"],
        json!({ "project": [960, 540], "2x": [640, 360], "4x": [1280, 720] }),
        "{said}"
    );

    let calls = plays(&p, Way::Lighter(9));
    let result = done(&p, json!({})).await;
    assert_eq!(result["applied"], true, "{result}");
    assert_eq!(
        result["model"],
        json!({ "id": "big", "name": "Larger big" })
    );
    // 120 frames (the clip and a second each side), 50 at once, 12 shared.
    let of = |frames| Call {
        size: (320, 180),
        wanted: (960, 540),
        frames,
    };
    assert_eq!(*calls.lock().unwrap(), [of(50), of(50), of(44)]);
    let file = p.file(false).await;
    assert_eq!(size_of(&file), (960, 540));
    let light = lights(&file);
    assert_eq!(light.len(), 120);
    for (k, more) in [(0, 0), (37, 0), (49, 8), (51, 9), (80, 9), (119, 18)] {
        let want = 40 + k as i32 + more;
        assert!(
            (i32::from(light[k]) - want).abs() <= 3,
            "frame {k}: {} {want}",
            light[k]
        );
    }
    // One part goes evenly into the next.
    for k in 1..120 {
        assert!(light[k].abs_diff(light[k - 1]) <= 4, "a jump at frame {k}");
    }
    let after = clip(&p).await;
    for (k, v) in before.as_object().unwrap() {
        if k != "asset" && k != "version" {
            assert_eq!(&after[k], v, "{k}");
        }
    }
    assert_eq!(after["asset"], result["asset"]);
    // Undone in one step; its file is still in Media.
    p.undo().await;
    assert_eq!(clip(&p).await["asset"], "a");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_is_made_once() {
    let p = setup().await;
    brings(&p, upscaler("big", None), Way::Right).await;
    let calls = plays(&p, Way::Right);
    let first = done(&p, json!({ "size": "2x" })).await;
    assert_eq!(calls.lock().unwrap().len(), 1);
    p.undo().await;
    // Shorter now, and asked again: the file it has serves.
    let trim = |edge: &str, to: i64| json!([{ "op": "trimItem", "sequence": p.seq, "item": "c", "edge": edge, "to": to }]);
    edit(&p, trim("start", 20)).await;
    let r = p.asks("upscale", json!({ "size": "2x" })).await;
    let again = r.json();
    assert_eq!(
        (r.status, &again["applied"]),
        (200, &json!(true)),
        "{again}"
    );
    assert_eq!(again["asset"], first["asset"]);
    assert_eq!(again["model"]["id"], "big");
    let c = clip(&p).await;
    assert_eq!((&c["in"], &c["out"]), (&json!(50), &json!(90)));
    p.undo().await;
    // Another size, more of the source, or another model: made anew.
    done(&p, json!({ "size": "4x" })).await;
    p.undo().await;
    edit(&p, trim("end", 110)).await;
    done(&p, json!({ "size": "2x" })).await;
    p.undo().await;
    assert_eq!(calls.lock().unwrap().len(), 3);
    brings(&p, upscaler("other", None), Way::Right).await;
    let calls = plays(&p, Way::Right);
    let by = done(&p, json!({ "size": "2x" })).await;
    assert_eq!(
        (by["model"]["id"].as_str(), calls.lock().unwrap().len()),
        (Some("other"), 1)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_larger_is_said() {
    let p = setup().await;
    brings(&p, upscaler("big", None), Way::Right).await;
    // As large as it is shown.
    patch(
        &p,
        json!({ "transform": { "x": 0, "y": 0, "scale": 0.16, "rotation": 0, "opacity": 1 } }),
    )
    .await;
    assert_eq!(
        sizes(&p).await["sizes"],
        json!({ "project": null, "2x": [640, 360], "4x": [1280, 720] })
    );
    let r = p.asks("upscale", json!({})).await;
    assert!(
        r.status == 400 && r.text().contains("enough pixels"),
        "{}",
        r.text()
    );
    assert_eq!(p.asks("upscale", json!({ "size": "8x" })).await.status, 400);

    // A still, too large for four times.
    let still = |name: &str, colour: &str, alpha: bool| {
        let png = p.dir.join("media").join(name);
        let source = format!(
            "color={colour}:s=1500x900,format={}",
            if alpha { "rgba" } else { "rgb24" }
        );
        ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                &source,
                "-frames:v",
                "1",
                png.to_str().unwrap(),
            ],
            &[],
        );
        let mut a = json!({ "path": format!("media/{name}"), "kind": "image", "durationFrames": 0, "srcFps": null,
            "width": 1500, "height": 900, "hasAudio": false, "vfr": false, "proxy": null, "meta": {} });
        if alpha {
            a["alpha"] = json!(true);
        }
        a
    };
    let asset = |id: &str, mut a: Value| {
        a["id"] = json!(id);
        json!({ "op": "addAsset", "asset": a })
    };
    edit(&p, json!([asset("s", still("사진.png", "0x646464", false)), asset("t", still("logo.png", "0x646464@0.5", true)),
        { "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "asset": "s", "in": 0, "out": 60,
            "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } } }]))
    .await;
    assert_eq!(
        sizes(&p).await["sizes"],
        json!({ "project": [1800, 1080], "2x": [3000, 1800], "4x": null })
    );
    let r = p.asks("upscale", json!({ "size": "4x" })).await;
    assert!(r.status == 400 && r.text().contains("4096"), "{}", r.text());
    done(&p, json!({})).await;
    let file = p.file(false).await;
    assert_eq!(
        (file.extension().unwrap().to_str(), size_of(&file)),
        (Some("png"), (1800, 1080))
    );
    assert_eq!(lights(&file), [100]);

    patch(&p, json!({ "asset": "t", "in": 0, "out": 60 })).await;
    let said = sizes(&p).await;
    assert_eq!(
        (&said["seeThrough"], &said["sizes"]["2x"]),
        (&json!(true), &json!(null))
    );
    let r = p.asks("upscale", json!({ "size": "2x" })).await;
    assert!(
        r.status == 400 && r.text().contains("see-through"),
        "{}",
        r.text()
    );
    // It makes no media by itself.
    let g = json!({ "model": "big", "inputs": {}, "actor": human() });
    let g = p.core.post("/api/generate", g).await;
    assert!(
        g.status == 400 && g.text().contains("upscale_clip"),
        "{}",
        g.text()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upscaler_that_breaks_the_contract_is_not_taken() {
    let p = setup().await;
    let mut no_width = upscaler("bad", None);
    no_width["inputs"].as_array_mut().unwrap().remove(1);
    let mut low = upscaler("bad", None);
    low["inputs"][2]["max"] = json!(720);
    for (r, says) in [
        (no_width, "width"),
        (low, "height"),
        (upscaler("bad", Some(3)), "frames"),
    ] {
        let a = p.write(r).await;
        assert!(a.status == 400 && a.text().contains(says), "{}", a.text());
    }
    for (way, says) in [
        (Way::SameSize, "960 x 640"),
        (Way::Swapped, "colours"),
        (Way::Backwards, "order of frames"),
        (Way::Flickers, "flickers"),
        (Way::Short, "11 frames"),
    ] {
        let j = brings(&p, upscaler("bad", None), way).await;
        assert_eq!(j["result"]["works"], false, "{way:?}: {j}");
        let e = j["result"]["error"].as_str().unwrap();
        assert!(e.contains(says), "{way:?}: {e}");
    }
    assert_eq!(p.asks("upscale", json!({})).await.status, 409);
}

/// The clip shows a file with sound, half as fast and smooth, its noise removed.
async fn cleaned_and_smooth(p: &Project) -> PathBuf {
    let media = p.dir.join("media");
    let (from, to) = (media.join("밝기 light.mkv"), media.join("소리 loud.mkv"));
    let sound = "aevalsrc='0.3*sin(2*PI*220*t)*(1+sin(2*PI*1.7*t))':s=48000:d=5";
    let args = [
        "-i",
        from.to_str().unwrap(),
        "-f",
        "lavfi",
        "-i",
        sound,
        "-c:v",
        "copy",
        "-c:a",
        "pcm_s16le",
        to.to_str().unwrap(),
    ];
    ffmpeg(&args, &[]);
    edit(p, json!([
        { "op": "addAsset", "asset": { "id": "b", "path": "media/소리 loud.mkv", "kind": "video", "durationFrames": 150, "srcFps": 30,
            "width": 320, "height": 180, "hasAudio": true, "vfr": false, "proxy": null, "meta": {} } },
        { "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "asset": "b", "in": 30, "out": 90, "speed": 0.5, "speedFrom": 30, "duration": 120,
            "smooth": true, "sound": { "clean": 1 } } }
    ]))
    .await;
    to
}

/// The clip without the number that counts its changes.
async fn as_set(p: &Project) -> Value {
    let mut c = clip(p).await;
    c.as_object_mut().unwrap().remove("version");
    c
}

/// What an export of the timeline is refused for.
fn missing(p: &Project) -> Vec<String> {
    let (dir, state) = p.core.handle().service().require().unwrap();
    let found = ovs_render::preflight(&state, &p.seq, &dir.to_string_lossy());
    found.errors.iter().map(|e| format!("{e:?}")).collect()
}

/// A larger file has the same sound, so what was cleaned of it stays; the pictures in between were made of the old one and
/// go, in the same undo step. An export is not refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_cleaned_sound_stays_and_smooth_goes() {
    use ovs_render::clean;
    let p = setup().await;
    brings(&p, upscaler("big", None), Way::Right).await;
    let src = cleaned_and_smooth(&p).await;
    let raw = p.dir.join("work.raw");
    let (from, to) = clean::span(&(0..1), 5 * 48_000);
    clean::decode(&src, from, to - from, &raw).await.unwrap();
    let made: Vec<f32> = (clean::raw(&raw).unwrap().iter())
        .map(|v| v * 0.25)
        .collect();
    let dir = clean::folder(&p.dir, &src, false).unwrap().join("quiet-1");
    clean::keep(&dir, 0..1, from, &made).unwrap();
    let before = as_set(&p).await;
    let first = done(&p, json!({ "size": "2x" })).await;
    let taken_off = |r: &Value| {
        assert_eq!(
            (&r["applied"], &r["takenOff"]),
            (&json!(true), &json!(["smooth"])),
            "{r}"
        );
        let note = r["note"].as_str().unwrap();
        assert!(note.contains("smooth") && !note.contains("noise"), "{note}");
    };
    taken_off(&first);
    let after = clip(&p).await;
    assert_eq!(
        (&after["sound"], &after["smooth"]),
        (&json!({ "clean": 1 }), &Value::Null),
        "{after}"
    );
    let new = clean::folder(&p.dir, &p.file(false).await, false).unwrap();
    assert!(new.join("quiet-1").join("0.wav").is_file());
    assert_eq!(missing(&p), Vec::<String>::new());
    p.undo().await;
    assert_eq!(as_set(&p).await, before);
    // The same with the file that is there already.
    std::fs::remove_dir_all(&new).unwrap();
    let r = p.asks("upscale", json!({ "size": "2x" })).await;
    taken_off(&r.json());
    assert!(new.join("quiet-1").join("0.wav").is_file());
    assert_eq!(missing(&p), Vec::<String>::new());
}

/// Where there is nothing to keep, noise removal goes too, and one undo brings both back.
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_stay_is_taken_off_and_said() {
    let p = setup().await;
    brings(&p, upscaler("big", None), Way::Right).await;
    cleaned_and_smooth(&p).await;
    let before = as_set(&p).await;
    let r = done(&p, json!({ "size": "2x" })).await;
    assert_eq!(r["takenOff"], json!(["noise", "smooth"]), "{r}");
    let note = r["note"].as_str().unwrap();
    assert!(
        note.starts_with("Taken off") && note.contains("remove_noise"),
        "{note}"
    );
    let after = clip(&p).await;
    assert!(
        after["sound"]["clean"].is_null() && after["smooth"].is_null(),
        "{after}"
    );
    assert_eq!(missing(&p), Vec::<String>::new());
    p.undo().await;
    assert_eq!(as_set(&p).await, before);
}

/// An agent need not wait for the job before it ends its run: the larger file goes on the clip all the same, outside the
/// run; not on a clip that is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_larger_file_goes_on_its_clip_after_the_run_it_was_asked_in() {
    let p = setup().await;
    brings(&p, upscaler("big", None), Way::Right).await;
    for gone in [false, true] {
        let run = p.core.run_of(agent()).await;
        let held = p.core.hold_the_queue().await;
        let ask = json!({ "size": "2x", "actor": agent(), "runId": run });
        let r = p.asks("upscale", ask).await;
        assert_eq!(r.status, 200, "{}", r.text());
        p.core.end_run(&run).await;
        if gone {
            edit(
                &p,
                json!([{ "op": "deleteItem", "sequence": p.seq, "item": "c" }]),
            )
            .await;
        }
        held.let_go();
        let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        assert_eq!(j["result"]["applied"], json!(!gone), "{j}");
        if gone {
            assert!(j["result"]["reason"].is_string(), "{j}");
        } else {
            assert_eq!(clip(&p).await["asset"], j["result"]["asset"]);
            p.undo().await;
            assert_eq!(clip(&p).await["asset"], "a");
            // Another source range, so that it is made anew.
            edit(&p, json!([{ "op": "trimItem", "sequence": p.seq, "item": "c", "edge": "end", "to": 100 }])).await;
        }
    }
}
