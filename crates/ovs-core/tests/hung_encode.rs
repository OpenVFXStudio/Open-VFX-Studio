//! An ffmpeg a job waits for never holds its lane: Cancel ends one that hangs, and an encode never shares the core's
//! stdin (the cause of the hang seen on 2026-12-22).
//!
//! No libtest harness (`harness = false`): the core takes its ffmpeg from `OVS_FFMPEG`, and `set_var` is unsafe
//! (forbidden here), so each case runs in a child copy of this program; the copy is also the stand-in encoder, which
//! must take ffmpeg's arguments. Needs ffmpeg (`OVS_FFMPEG`) for the stdin case.
mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use ovs_core::jobs::{JobSpec, JobState};
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Which case a child copy runs.
const CASE: &str = "OVS_HUNG_ENCODE_CASE";
/// Where the stand-in encoder writes its process id.
const PID_FILE: &str = "OVS_HUNG_ENCODE_PID";
/// The real ffmpeg, for the frames the fake engine writes.
const REAL_FFMPEG: &str = "OVS_HUNG_ENCODE_FFMPEG";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Ok(case) = std::env::var(CASE) else {
        if args.iter().any(|a| a == "--list") {
            return;
        }
        let mut failed = false;
        for case in ["generate", "mask", "waveform", "failed", "stdin"] {
            let r = run_case(case);
            println!(
                "hung_encode {case} ... {}",
                r.as_ref().map_or_else(|e| e.as_str(), |()| "ok")
            );
            failed |= r.is_err();
        }
        std::process::exit(failed.into());
    };
    if args.iter().any(|a| a == "-framerate" || a == "s16le") {
        stand_in_encoder(&args);
    }
    if !args.is_empty() {
        // The core asking which encoders there are: this ffmpeg has none.
        std::process::exit(1);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    match case.as_str() {
        "generate" => rt.block_on(cancel_ends_a_hung_encoder(
            "/api/generate",
            json!({"model": "birefnet", "inputs": {"source": "a1"}, "actor": human()}),
        )),
        "mask" => rt.block_on(cancel_ends_a_hung_encoder(
            "/api/vfx/mask",
            json!({"item": "c1", "target": {"points": [{"x": 0.5, "y": 0.5, "keep": true}]}, "method": "select",
                "atSec": 1.0, "actor": human()}),
        )),
        "waveform" => {
            let wav = PathBuf::from(std::env::var_os(PID_FILE).unwrap()).with_file_name("tone.wav");
            real_ffmpeg(&["-i", "sine=d=1"], &wav);
            rt.block_on(cancel_ends_a_hung_encoder(
                "/api/import",
                json!({"paths": [wav], "actor": human()}),
            ))
        }
        "failed" => rt.block_on(a_failed_encode_leaves_nothing()),
        "stdin" => rt.block_on(an_encode_does_not_wait_on_the_cores_stdin()),
        other => panic!("no case {other}"),
    }
}

/// An encoder that began its file and then does nothing, for ever (the case `failed`: ends with an error).
fn stand_in_encoder(args: &[String]) -> ! {
    std::fs::write(args.last().unwrap(), b"partial").unwrap();
    if std::env::var(CASE).as_deref() == Ok("failed") {
        std::process::exit(1);
    }
    std::fs::write(
        std::env::var_os(PID_FILE).unwrap(),
        std::process::id().to_string(),
    )
    .unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Runs `case` in a child copy with its stdin a pipe held open, as the desktop app starts the core.
fn run_case(case: &str) -> Result<(), String> {
    let me = std::env::current_exe().unwrap();
    let real = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let tmp = Tmp::new("ovs-hung-encode-");
    let pid_file = tmp.path().join("pid");
    let mut child = Command::new(&me)
        .env(CASE, case)
        .env(PID_FILE, &pid_file)
        .env(REAL_FFMPEG, &real)
        .env("OVS_FFMPEG", if case == "stdin" { &real } else { &me })
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let _held = child.stdin.take();
    let began = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if began.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // A failed case leaves its stand-in behind: end it (only the process this test started).
    if let Some(pid) = read_pid(&pid_file) {
        let sys = processes(pid);
        if let Some(p) = sys.process(pid)
            && p.exe() == Some(me.as_path())
        {
            p.kill();
        }
    }
    match status {
        Some(s) if s.success() => Ok(()),
        Some(s) => Err(format!("FAILED ({s})")),
        None => Err("FAILED (did not end within 120 s)".into()),
    }
}

fn read_pid(file: &Path) -> Option<sysinfo::Pid> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

fn processes(pid: sysinfo::Pid) -> sysinfo::System {
    let mut s = sysinfo::System::new().unwrap();
    s.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    s
}

/// Waits up to `limit` for `f`.
async fn within(limit: Duration, what: &str, mut f: impl FnMut() -> bool) {
    let began = Instant::now();
    while !f() {
        assert!(began.elapsed() < limit, "not within {limit:?}: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn cancel_ends_a_hung_encoder(path: &str, body: Value) {
    let (core, dir) = setup().await;
    let jobs = core.handle().service().jobs().clone();
    let r = core.post(path, body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // An import answers with its assets: its job is the waveform.
    let job = match r.json()["id"].as_str() {
        Some(id) => jobs.get(id).unwrap(),
        None => jobs.list().pop().unwrap(),
    };
    let id = job.id;
    // The GPU lane runs one job at a time: the next one waits for the hung one.
    let after = job.gpu.then(|| {
        jobs.add(JobSpec::new("after", "After", true, |_| async {
            Ok(json!("ran"))
        }))
    });
    let pid_file = PathBuf::from(std::env::var_os(PID_FILE).unwrap());
    within(Duration::from_secs(60), "the encoder starts", || {
        let j = jobs.get(&id).unwrap();
        assert!(j.state.is_live(), "{j:?}");
        read_pid(&pid_file).is_some()
    })
    .await;
    let pid = read_pid(&pid_file).unwrap();
    assert!(processes(pid).process(pid).is_some(), "the encoder runs");
    if let Some(after) = &after {
        assert_eq!(jobs.get(&after.id).unwrap().state, JobState::Queued);
    }

    let r = core
        .api("POST", &format!("/api/jobs/{id}/cancel"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let few = Duration::from_secs(5);
    within(few, "the job ends", || {
        !jobs.get(&id).unwrap().state.is_live()
    })
    .await;
    let j = jobs.get(&id).unwrap();
    assert_eq!((j.state, j.error), (JobState::Cancelled, None));
    if let Some(after) = after {
        within(few, "the lane is free", || {
            jobs.get(&after.id).unwrap().state == JobState::Done
        })
        .await;
    }
    within(few, "the encoder is gone", || {
        processes(pid).process(pid).is_none()
    })
    .await;
    within(few, "the partial file is gone", || made_in(&dir).is_empty()).await;
    within(few, "nothing is left of the job", || job_folders(&dir) == 0).await;
}

/// A failed encode: the job says why, and its frames and folder go.
async fn a_failed_encode_leaves_nothing() {
    let (core, dir) = setup().await;
    let jobs = core.handle().service().jobs().clone();
    let r = core
        .post(
            "/api/generate",
            json!({"model": "birefnet", "inputs": {"source": "a1"}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    within(Duration::from_secs(60), "the job ends", || {
        !jobs.get(&id).unwrap().state.is_live()
    })
    .await;
    let j = jobs.get(&id).unwrap();
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    let why = j.error.unwrap();
    assert!(why.contains("encoding failed"), "{why}");
    within(Duration::from_secs(5), "nothing is left of the job", || {
        job_folders(&dir) == 0
    })
    .await;
}

/// How many `generated/<job>` folders the project has (the jobs' records beside them are files).
fn job_folders(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("generated"))
        .map_or(0, |d| d.flatten().filter(|e| e.path().is_dir()).count())
}

/// The core reads its own stdin all its life (`--exit-on-stdin-eof`). On Windows, ffmpeg given that same pipe blocks in
/// its keyboard check until the read ends: every encode longer than its first check (0.5 s) hung.
async fn an_encode_does_not_wait_on_the_cores_stdin() {
    std::thread::spawn(|| std::io::stdin().lock().read(&mut [0u8; 1]));
    let (core, dir) = setup().await;
    let jobs = core.handle().service().jobs().clone();
    let r = core
        .post(
            "/api/generate",
            json!({"model": "birefnet", "inputs": {"source": "a1"}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    within(Duration::from_secs(60), "the encode ends", || {
        !jobs.get(&id).unwrap().state.is_live()
    })
    .await;
    let j = jobs.get(&id).unwrap();
    assert_eq!(j.state, JobState::Done, "{j:?}");
    assert_eq!(made_in(&dir.join("generated")).len(), 1);
    let out = dir.join("generated").join(&id);
    assert_eq!(std::fs::read_dir(out).unwrap().count(), 1, "no frames left");
}

/// Every file under `dir` of a kind the cases' ffmpeg writes.
fn made_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            found.extend(made_in(&p));
        } else if p
            .extension()
            .is_some_and(|x| x == "webm" || x == "mkv" || x == "raw")
        {
            found.push(p);
        }
    }
    found
}

/// A core with BiRefNet and SAM 2.1 "installed", and a project with the video `a1` and its clip `c1`.
async fn setup() -> (Core, PathBuf) {
    let rec = Tmp::new("ovs-recipes-");
    let home = Tmp::new("ovs-home-");
    for id in ["birefnet", "sam2-hiera-large"] {
        std::fs::create_dir_all(rec.path().join(id)).unwrap();
        std::fs::copy(
            repo_root().join("recipes").join(id).join("recipe.json"),
            rec.path().join(id).join("recipe.json"),
        )
        .unwrap();
    }
    let models = Arc::new(Models::new(
        rec.path().to_path_buf(),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(FakeEngine),
        Arc::new(NoFetch),
        None,
    ));
    let py = models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    for id in ["birefnet", "sam2-hiera-large"] {
        let m = models.paths.marker(id);
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        std::fs::write(&m, "{}").unwrap();
    }
    // The recipes live as long as this process.
    std::mem::forget(rec);
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models),
        ..Default::default()
    })
    .await;
    let (dir, seq, v1) = core.with_project().await;
    let r = core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": {"id": "a1", "path": "media/clip.mp4", "kind": "video", "durationFrames": 300,
                    "srcFps": 30, "width": 640, "height": 360, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}},
                {"op": "addItem", "sequence": seq, "track": v1, "item": {"id": "c1", "type": "clip", "asset": "a1",
                    "start": 0, "in": 30, "out": 120, "volumeDb": 0, "transform": transform()}}
            ]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    (core, dir)
}

struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

/// Plays the one-shot engine: BiRefNet's transparent frames, SAM's mask frames.
struct FakeEngine;

struct Exited(i32);
impl ChildProc for Exited {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move { Ok(Some(self.0)) })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Spawner for FakeEngine {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let generate = spec.args.iter().any(|a| a == "generate");
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (_, err_r) = tokio::io::duplex(16);
        if generate {
            tokio::spawn(async move {
                let mut stdin = String::new();
                let _ = in_r.read_to_string(&mut stdin).await;
                let job: Value = serde_json::from_str(&stdin).unwrap();
                let out = PathBuf::from(job["out"].as_str().unwrap());
                let result = if job["runner"] == "matte" {
                    frames(&out.join("frames"));
                    json!({"kind": "video", "frames": "frames/%05d.png", "fps": 24.0, "alpha": true})
                } else {
                    frames(&out.join("mask"));
                    json!({"kind": "mask", "frames": "mask/%05d.png", "fps": 30.0, "fromSec": 0.0, "toSec": 5.0})
                };
                let line = format!("{}\n", json!({ "result": result }));
                let _ = out_w.write_all(line.as_bytes()).await;
            });
        }
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(Exited(if generate { 0 } else { 1 })),
        })
    }
}

/// 72 transparent frames, enough that their VP9 encode outlasts ffmpeg's first keyboard check.
fn frames(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let src = "testsrc2=s=960x540:r=24,format=rgba,colorchannelmixer=aa=0.7";
    real_ffmpeg(&["-i", src, "-frames:v", "72"], &dir.join("%05d.png"));
}

/// Makes `out` from a generated source.
fn real_ffmpeg(args: &[&str], out: &Path) {
    let made = Command::new(std::env::var_os(REAL_FFMPEG).unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi"])
        .args(args)
        .arg(out.file_name().unwrap())
        .current_dir(out.parent().unwrap())
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(made.success());
}
