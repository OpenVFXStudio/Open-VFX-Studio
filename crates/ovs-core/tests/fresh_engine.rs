//! A fresh engine after agent code (spec 2026-12-09-model-engine-design.md, "A fresh engine after agent code, without a
//! wait"): when a pipeline's answer says `changed`, the core restarts the engine once it is idle and sends `warm` so the
//! parts the old engine held load again into RAM; a job that needs the engine during the warm cancels it and runs at
//! once. A fake spawner plays the engine (its `pipeline`, `run`, `warm`, `status`, `cancel`); no Python or GPU is used.
use crate::common;
use crate::pipeline_bench;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::models::Models;
use ovs_core::models::engine::PipelineRun;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use ovs_core::{Job, JobError, JobSpec, JobState, Jobs};
use pipeline_bench::{NoFetch, PNG, install, model_root, say, system, versions};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

/// What the fake engine does with a `warm`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum OnWarm {
    /// Loads each part into RAM (a family whose folder is gone is skipped) and answers.
    Finish,
    /// Keeps loading a big part: a `cancel` stops it only once that part is in, which never happens on its own. A
    /// `run` or `pipeline` sent meanwhile waits for the part (here: it is in at once), the warm answers `cancelled`,
    /// then the run runs (as the real engine queues one run behind a warm).
    Hold,
    /// Exits.
    Die,
    /// Answers an error and goes on.
    Error,
}

/// Holds one engine's answer back until the test lets it go.
type Gate = Arc<Mutex<Option<(usize, Arc<tokio::sync::Notify>)>>>;

/// Plays the engine; engines are numbered from 1 in the order they start.
#[derive(Clone)]
struct Fake {
    /// (engine, request) for every line an engine got.
    got: Arc<Mutex<Vec<(usize, Value)>>>,
    spawns: Arc<AtomicUsize>,
    on_warm: Arc<Mutex<OnWarm>>,
    /// That engine says `ready` only once let go.
    ready_gate: Gate,
    /// That engine answers `status` only once let go.
    status_gate: Gate,
}

/// Waits for `gate`'s notify when it names engine `n` (or for a kill: then false).
async fn pass(gate: &Gate, n: usize, kill: &CancellationToken) -> bool {
    let held = gate
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(e, _)| *e == n)
        .map(|(_, g)| g.clone());
    let Some(g) = held else { return true };
    tokio::select! {
        () = g.notified() => true,
        () = kill.cancelled() => false,
    }
}

/// A gate on engine `n`; let it go with `notify_one`.
fn gate(g: &Gate, n: usize) -> Arc<tokio::sync::Notify> {
    let notify = Arc::new(tokio::sync::Notify::new());
    *g.lock().unwrap() = Some((n, notify.clone()));
    notify
}

impl Fake {
    fn new() -> Fake {
        Fake {
            got: Arc::new(Mutex::new(Vec::new())),
            spawns: Arc::new(AtomicUsize::new(0)),
            on_warm: Arc::new(Mutex::new(OnWarm::Finish)),
            ready_gate: Arc::new(Mutex::new(None)),
            status_gate: Arc::new(Mutex::new(None)),
        }
    }
    fn spawns(&self) -> usize {
        self.spawns.load(Ordering::SeqCst)
    }
    /// The requests `op` that engine `n` got.
    fn got(&self, n: usize, op: &str) -> Vec<Value> {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, v)| *e == n && v["op"] == op)
            .map(|(_, v)| v.clone())
            .collect()
    }
    /// Every op engine `n` got, in order.
    fn ops(&self, n: usize) -> Vec<String> {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, _)| *e == n)
            .map(|(_, v)| v["op"].as_str().unwrap_or_default().to_string())
            .collect()
    }
    fn all(&self, op: &str) -> usize {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, v)| v["op"] == op)
            .count()
    }
}

struct FakeChild {
    exit: Option<tokio::sync::oneshot::Receiver<i32>>,
    kill: CancellationToken,
}

impl ChildProc for FakeChild {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            let Some(r) = self.exit.as_mut() else {
                return Ok(Some(1));
            };
            let code = r.await.unwrap_or(1);
            self.exit = None;
            Ok(Some(code))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        self.kill.cancel();
        Ok(())
    }
}

/// The id in a family folder's `family.json` (`None`: the folder is gone).
fn family_id(dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(PathBuf::from(dir).join("family.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["id"].as_str().map(str::to_string)
}

/// Puts `part` of `family` at `place` in `loaded` (once).
fn load(loaded: &mut Vec<Value>, family: &str, part: &str, variant: &str, place: &str) {
    loaded.retain(|p| !(p["family"] == family && p["part"] == part && p["variant"] == variant));
    loaded.insert(
        0,
        json!({"family": family, "part": part, "variant": variant, "place": place, "gb": 1.0}),
    );
}

async fn play_engine(
    n: usize,
    stdin: tokio::io::DuplexStream,
    mut out: tokio::io::DuplexStream,
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    fake: Fake,
) {
    if !pass(&fake.ready_gate, n, &kill).await {
        let _ = done.send(137);
        return;
    }
    say(&mut out, json!({"ready": true})).await;
    let mut lines = BufReader::new(stdin).lines();
    let mut loaded: Vec<Value> = Vec::new();
    // A warm being held (the run slot taken).
    let mut warming: Option<Value> = None;
    let code = loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            () = kill.cancelled() => break 137,
        };
        let Ok(Some(line)) = line else { break 0 };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        fake.got.lock().unwrap().push((n, req.clone()));
        let id = req["id"].clone();
        let op = req["op"].as_str().unwrap_or_default().to_string();
        if op == "warm" && warming.is_some() {
            say(
                &mut out,
                json!({"id": id, "error": "another run is working"}),
            )
            .await;
            continue;
        }
        if ["run", "pipeline"].contains(&op.as_str())
            && let Some(w) = warming.take()
        {
            say(&mut out, json!({"id": w["id"], "error": "cancelled"})).await;
        }
        match op.as_str() {
            "run" => {
                let fid = family_id(req["family"].as_str().unwrap()).unwrap();
                for (part, c) in req["pick"].as_object().unwrap() {
                    load(
                        &mut loaded,
                        &fid,
                        part,
                        c["variant"].as_str().unwrap(),
                        "gpu",
                    );
                }
                let dir = PathBuf::from(req["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                say(
                    &mut out,
                    json!({"id": id, "result": {"kind": "image", "files": ["image.png"], "engine": versions()}}),
                )
                .await
            }
            "pipeline" => {
                let code = req["code"].as_str().unwrap().to_string();
                // `#drop:<part>`: the code got that part raw, so the engine dropped it at the end.
                let dropped: Vec<&str> = code
                    .split("#drop:")
                    .skip(1)
                    .filter_map(|s| s.split_whitespace().next())
                    .collect();
                for m in req["models"].as_object().unwrap().values() {
                    let Some(pick) = m["pick"].as_object() else {
                        continue;
                    };
                    let fid = family_id(m["family"].as_str().unwrap()).unwrap();
                    for (part, c) in pick {
                        if !dropped.contains(&part.as_str()) {
                            load(
                                &mut loaded,
                                &fid,
                                part,
                                c["variant"].as_str().unwrap(),
                                "gpu",
                            );
                        }
                    }
                }
                let changed = code.contains("#changed");
                if code.contains("#fail") {
                    say(
                        &mut out,
                        json!({"id": id, "error": "pipeline.py line 2: boom", "changed": true}),
                    )
                    .await;
                    continue;
                }
                let dir = PathBuf::from(req["out"].as_str().unwrap());
                let f = dir.join("image-1.png");
                std::fs::write(&f, PNG).unwrap();
                let mut result = json!({"outputs": [{"kind": "image", "file": f.to_string_lossy()}],
                    "steps": [], "engine": versions()});
                if changed {
                    result["changed"] = json!(true);
                }
                say(&mut out, json!({"id": id, "result": result})).await
            }
            "warm" => {
                let on = *fake.on_warm.lock().unwrap();
                match on {
                    OnWarm::Die => break 1,
                    OnWarm::Error => {
                        say(&mut out, json!({"id": id, "error": "the warm went wrong"})).await
                    }
                    OnWarm::Hold => warming = Some(req.clone()),
                    OnWarm::Finish => {
                        let (mut done_parts, mut skipped) = (vec![], vec![]);
                        for f in req["families"].as_array().unwrap() {
                            let dir = f["family"].as_str().unwrap();
                            for (part, c) in f["pick"].as_object().unwrap() {
                                match family_id(dir) {
                                    Some(fid) => {
                                        let v = c["variant"].as_str().unwrap();
                                        load(&mut loaded, &fid, part, v, "ram");
                                        done_parts.push(json!({"family": dir, "part": part, "variant": v}));
                                    }
                                    None => skipped.push(
                                        json!({"family": dir, "part": part, "why": "its files are gone"}),
                                    ),
                                }
                            }
                        }
                        say(
                            &mut out,
                            json!({"id": id, "result": {"loaded": done_parts, "skipped": skipped}}),
                        )
                        .await
                    }
                }
            }
            // A held warm is loading a part: the cancel is noted, the answer comes once a run takes its place.
            "cancel" => {}
            "status" => {
                if !pass(&fake.status_gate, n, &kill).await {
                    break 137;
                }
                say(
                    &mut out,
                    json!({"status": {"parts": loaded, "vramFreeGb": null, "ramGb": 32.0}}),
                )
                .await
            }
            "park" => {
                for p in &mut loaded {
                    p["place"] = json!("ram");
                }
                say(&mut out, json!({"parked": true})).await
            }
            "unload" => {
                loaded.clear();
                say(&mut out, json!({"unloaded": true})).await
            }
            "quit" => break 0,
            _ => {}
        }
    };
    drop(out);
    let _ = done.send(code);
}

impl Spawner for Fake {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let is_engine = spec.args.last().is_some_and(|a| a == "engine");
        let (out_w, out_r) = tokio::io::duplex(1 << 16);
        let (_err_w, err_r) = tokio::io::duplex(1 << 16);
        let (in_w, in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let kill = CancellationToken::new();
        if is_engine {
            let n = self.spawns.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(play_engine(n, in_r, out_w, tx, kill.clone(), self.clone()));
        } else {
            // nvidia-smi and the rest: nothing to say.
            drop(out_w);
            let _ = tx.send(0);
        }
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(FakeChild {
                exit: Some(rx),
                kill,
            }),
        })
    }
}

struct Bench {
    m: Arc<Models>,
    fake: Fake,
    jobs: Jobs,
    root: Tmp,
    _home: Tmp,
}

/// `fam-test` (a family model, `pipe-fam`) installed with every variant.
fn bench() -> Bench {
    let root = model_root();
    let home = Tmp::new("ovs-fresh 홈-");
    let fake = Fake::new();
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(fake.clone()),
        Arc::new(NoFetch),
        Some(system().gpu),
    ));
    m.set_system_for_tests(Some(system()));
    install(&m, "fam-test", &[]);
    Bench {
        m,
        fake,
        jobs: Jobs::new(None),
        root,
        _home: home,
    }
}

impl Bench {
    fn out(&self) -> PathBuf {
        let d = self
            .root
            .path()
            .join("out")
            .join(format!("{}", self.jobs.list().len()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Starts a pipeline job declaring `fam-test` with `code`; its id.
    fn pipeline(&self, code: &str) -> String {
        let (m, out, code) = (self.m.clone(), self.out(), code.to_string());
        self.jobs
            .add(JobSpec::new(
                "pipeline",
                "Pipeline",
                true,
                move |ctx| async move {
                    let models = vec![m.recipe("fam-test").unwrap()];
                    let (force, addons) = (BTreeMap::new(), Map::new());
                    let inputs = json!({"prompt": "a fox", "seed": 1})
                        .as_object()
                        .unwrap()
                        .clone();
                    let run = PipelineRun {
                        code: &code,
                        name: None,
                        models: &models,
                        force: &force,
                        addons: &addons,
                        inputs: &inputs,
                        out: &out,
                    };
                    let answer: ovs_core::models::engine::AnswerAsk = Box::new(|_| {
                        Box::pin(async { Err(JobError::failed("no asks in these tests")) })
                    });
                    m.engines.pipeline(&m, &ctx, run, answer).await
                },
            ))
            .id
    }

    /// Starts a plain generation of `fam-test`; its id.
    fn generate(&self) -> String {
        let (m, out) = (self.m.clone(), self.out());
        self.jobs
            .add(JobSpec::new(
                "generate",
                "Generate",
                true,
                move |ctx| async move {
                    let r = m.recipe("fam-test").unwrap();
                    let inputs = json!({"prompt": "a whale"}).as_object().unwrap().clone();
                    m.engines.run(&m, &ctx, &r, &inputs, &out).await
                },
            ))
            .id
    }

    async fn ended(&self, id: &str) -> Job {
        for _ in 0..3000 {
            if let Some(j) = self.jobs.get(id)
                && !j.state.is_live()
            {
                return j;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("job {id} did not end");
    }

    async fn done(&self, id: &str) -> Job {
        let j = self.ended(id).await;
        assert_eq!(j.state, JobState::Done, "{j:?}");
        j
    }

    /// Waits (at most a minute of the test's clock) until `f` holds.
    async fn until(&self, what: &str, f: impl Fn(&Bench) -> bool) {
        for _ in 0..6000 {
            if f(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "never: {what}; engine ops {:?}",
            self.fake.got.lock().unwrap()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_changed_pipeline_restarts_the_engine_when_idle_and_warms_its_parts() {
    let b = bench();
    // The code got the VAE raw: the engine dropped it, so only the encoder and the transformer stay loaded.
    let id = b.pipeline("def pipeline(kit, inputs): ... #changed #drop:vae");
    let job = b.done(&id).await;
    assert!(
        job.log.iter().any(|l| l.contains("fresh engine")),
        "the job says a fresh engine follows: {:?}",
        job.log
    );
    // Not while it is fresh from the pipeline: after 2 s of quiet.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(b.fake.spawns(), 1);
    assert!(!b.fake.ops(1).contains(&"quit".to_string()));
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    // The old engine said what it held and quit (no unload first: its exit frees everything).
    let ops = b.fake.ops(1);
    assert_eq!(ops[ops.len() - 2..], ["status", "quit"], "{ops:?}");
    // The fresh one got the parts the old one held, from the pipeline's request, into RAM.
    let sent = b.fake.got(1, "pipeline")[0]["models"]["fam-test"].clone();
    let warm = &b.fake.got(2, "warm")[0];
    assert!(warm["id"].is_string(), "{warm}");
    let families = warm["families"].as_array().unwrap();
    assert_eq!(families.len(), 1, "{warm}");
    let f = &families[0];
    assert_eq!(f["family"], sent["family"]);
    let mut pick = Map::new();
    let mut files = Map::new();
    for part in ["text_encoder", "transformer"] {
        pick.insert(
            part.into(),
            json!({"variant": sent["pick"][part]["variant"], "place": "ram"}),
        );
        files.insert(part.into(), sent["files"][part].clone());
    }
    files.insert("shared".into(), sent["files"]["shared"].clone());
    assert_eq!(f["pick"], Value::Object(pick), "{warm}");
    assert_eq!(f["files"], Value::Object(files), "{warm}");
    // Once warm, the fresh engine holds them in RAM; the status no longer says refreshing.
    let mut status = json!({});
    for _ in 0..200 {
        status = b.m.engines.status().await;
        if status.get("busy").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status["running"], true, "{status}");
    assert!(status.get("refreshing").is_none(), "{status}");
    let parts = status["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2, "{status}");
    assert!(parts.iter().all(|p| p["place"] == "ram"), "{status}");
    assert_eq!(b.fake.spawns(), 2);
    // A fresh engine is not changed: no more restarts.
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 2);
    // The next generation runs in it.
    b.done(&b.generate()).await;
    assert_eq!(b.fake.got(2, "run").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_plain_generate_never_restarts() {
    let b = bench();
    b.done(&b.generate()).await;
    // A pipeline whose engine says nothing changed does not either.
    b.done(&b.pipeline("def pipeline(kit, inputs): ...")).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 1);
    let ops = b.fake.ops(1);
    for op in ["unload", "quit", "warm"] {
        assert!(!ops.contains(&op.to_string()), "{ops:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_pipeline_that_changed_the_engine_restarts_it_too() {
    let b = bench();
    let j = b
        .ended(&b.pipeline("def pipeline(kit, inputs): ... #fail"))
        .await;
    assert_eq!(j.state, JobState::Failed, "{j:?}");
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_job_during_the_warm_cancels_it_and_runs() {
    let b = bench();
    *b.fake.on_warm.lock().unwrap() = OnWarm::Hold;
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    let status = b.m.engines.status().await;
    assert_eq!(status["refreshing"], true, "{status}");
    assert_eq!(status["busy"], true, "{status}");
    let warm_id = b.fake.got(2, "warm")[0]["id"].clone();
    let at = tokio::time::Instant::now();
    let j = b.done(&b.generate()).await;
    // It did not wait for the warm (which never ends on its own) nor hear "another run is working".
    assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
    assert!(
        !j.log.iter().any(|l| l.contains("another run")),
        "{:?}",
        j.log
    );
    let cancels = b.fake.got(2, "cancel");
    assert_eq!(cancels.len(), 1, "{:?}", b.fake.ops(2));
    assert_eq!(cancels[0]["id"], warm_id);
    assert_eq!(b.fake.got(2, "run").len(), 1, "{:?}", b.fake.ops(2));
    assert_eq!(b.fake.spawns(), 2);
    let status = b.m.engines.status().await;
    assert!(status.get("refreshing").is_none(), "{status}");
}

#[tokio::test(start_paused = true)]
async fn a_warm_whose_family_is_gone_skips_it_and_the_engine_stays_up() {
    let b = bench();
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    // Its files go before the engine is quiet.
    std::fs::remove_dir_all(b.root.path().join("families").join("pipe-fam")).unwrap();
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    let mut status = json!({});
    for _ in 0..200 {
        status = b.m.engines.status().await;
        if status.get("busy").is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status["running"], true, "{status}");
    assert_eq!(status["parts"], json!([]), "{status}");
    assert_eq!(b.jobs.list().len(), 1, "no job of its own");
}

#[tokio::test(start_paused = true)]
async fn pipelines_in_a_row_each_run_on_a_fresh_engine_and_one_refresh_follows_the_last() {
    let b = bench();
    for i in 0..3 {
        let job = b
            .done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
            .await;
        // Every changed pipeline says so, not only the first.
        assert!(
            job.log
                .iter()
                .any(|l| l.contains("fresh engine takes over")),
            "{:?}",
            job.log
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        // A changed engine takes no other job: each later pipeline started its own; none in the background meanwhile.
        assert_eq!(b.fake.spawns(), i + 1, "{:?}", b.fake.got);
        assert_eq!(b.fake.got(i + 1, "pipeline").len(), 1);
    }
    b.until("a fresh engine warms", |b| {
        !b.fake.got(4, "warm").is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 4);
    assert_eq!(b.fake.all("warm"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_warm_failure_is_quiet_and_the_next_run_starts_an_engine() {
    // The fresh engine dies on the warm: nothing is shown, and the next run starts a new one.
    let b = bench();
    *b.fake.on_warm.lock().unwrap() = OnWarm::Die;
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    let mut status = json!({});
    for _ in 0..500 {
        status = b.m.engines.status().await;
        if status["running"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status["running"], false, "{status}");
    assert!(status.get("refreshing").is_none(), "{status}");
    assert_eq!(b.jobs.list().len(), 1, "no job of its own");
    *b.fake.on_warm.lock().unwrap() = OnWarm::Finish;
    b.done(&b.generate()).await;
    assert_eq!(b.fake.spawns(), 3);
    assert_eq!(b.fake.got(3, "run").len(), 1);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 3);

    // A warm that answers an error leaves the fresh engine up, and the next run uses it.
    let b = bench();
    *b.fake.on_warm.lock().unwrap() = OnWarm::Error;
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(b.m.engines.status().await["running"], true);
    b.done(&b.generate()).await;
    assert_eq!(b.fake.spawns(), 2);
    assert_eq!(b.fake.got(2, "run").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_idle_timer_still_stops_a_refreshed_engine() {
    let b = bench();
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(14 * 60)).await;
    assert!(!b.fake.ops(2).contains(&"quit".to_string()));
    tokio::time::sleep(Duration::from_secs(2 * 60)).await;
    assert!(
        b.fake.ops(2).contains(&"quit".to_string()),
        "{:?}",
        b.fake.ops(2)
    );
    assert_eq!(b.m.engines.status().await["running"], false);
    assert_eq!(b.fake.spawns(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_warm_is_sent_even_with_nothing_to_load() {
    // The code got every part raw, so the old engine held nothing: the fresh one still gets a warm (it imports the
    // modules the next pipeline's fingerprint watches).
    let b = bench();
    b.done(&b.pipeline(
        "def pipeline(kit, inputs): ... #changed #drop:vae #drop:text_encoder #drop:transformer",
    ))
    .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    assert_eq!(b.fake.got(2, "warm")[0]["families"], json!([]));
}

#[tokio::test(start_paused = true)]
async fn a_warm_that_never_ends_gives_up_and_keeps_the_engine() {
    let b = bench();
    *b.fake.on_warm.lock().unwrap() = OnWarm::Hold;
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("a fresh engine warms", |b| {
        !b.fake.got(2, "warm").is_empty()
    })
    .await;
    // Past the warm's limit (2 min a part, and 2 more), before the idle timer (15 min).
    tokio::time::sleep(Duration::from_secs(10 * 60)).await;
    let status = b.m.engines.status().await;
    assert!(status.get("refreshing").is_none(), "{status}");
    assert_eq!(b.fake.got(2, "cancel").len(), 1, "{:?}", b.fake.ops(2));
    // The engine stayed: the next generation runs in it.
    b.done(&b.generate()).await;
    assert_eq!(b.fake.got(2, "run").len(), 1, "{:?}", b.fake.ops(2));
    assert_eq!(b.fake.spawns(), 2);
}

#[tokio::test(start_paused = true)]
async fn work_while_the_fresh_engine_starts_does_not_wait_for_it() {
    let b = bench();
    let _ready = gate(&b.fake.ready_gate, 2);
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("the fresh engine is starting", |b| b.fake.spawns() == 2)
        .await;
    // Other GPU work: the old engine is gone, nothing to wait for (the fresh engine's start is given up).
    tokio::time::timeout(Duration::from_secs(1), b.m.engines.make_room())
        .await
        .expect("make_room waited for the fresh engine");
    assert!(b.fake.got(2, "warm").is_empty());
    // Free GPU memory and a removal do not wait either.
    let freed = tokio::time::timeout(Duration::from_secs(1), b.m.engines.try_free())
        .await
        .expect("try_free waited for the fresh engine");
    assert!(freed);
    // The next generation starts an engine as usual.
    b.done(&b.generate()).await;
    assert_eq!(b.fake.spawns(), 3);
    assert_eq!(b.fake.got(3, "run").len(), 1);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 3, "no more restarts");
}

#[tokio::test(start_paused = true)]
async fn a_job_before_the_old_engine_stops_runs_on_a_fresh_engine() {
    let b = bench();
    let status = gate(&b.fake.status_gate, 1);
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    b.until("the refresh asks the old engine", |b| {
        !b.fake.got(1, "status").is_empty()
    })
    .await;
    let id = b.generate();
    tokio::time::sleep(Duration::from_millis(50)).await;
    *b.fake.status_gate.lock().unwrap() = None;
    status.notify_one();
    b.done(&id).await;
    assert!(b.fake.got(1, "run").is_empty(), "{:?}", b.fake.ops(1));
    assert_eq!(b.fake.got(2, "run").len(), 1, "{:?}", b.fake.ops(2));
    // That was the refresh: nothing follows.
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 2);
    assert_eq!(b.fake.all("warm"), 0);
}

#[tokio::test(start_paused = true)]
async fn a_job_in_the_quiet_window_runs_on_a_fresh_engine() {
    let b = bench();
    b.done(&b.pipeline("def pipeline(kit, inputs): ... #changed"))
        .await;
    // At once, well inside the 2 s quiet.
    let job = b.done(&b.generate()).await;
    assert!(
        b.fake.got(1, "run").is_empty(),
        "the job never reaches the changed engine: {:?}",
        b.fake.ops(1)
    );
    assert!(
        b.fake.ops(1).contains(&"quit".to_string()),
        "{:?}",
        b.fake.ops(1)
    );
    assert_eq!(b.fake.got(2, "run").len(), 1, "{:?}", b.fake.ops(2));
    assert!(
        job.log.iter().any(|l| l.contains("Restarting the engine")),
        "{:?}",
        job.log
    );
    // That was the refresh: no other restart follows, and the fresh engine got no warm (the job loaded its parts).
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(b.fake.spawns(), 2);
    assert_eq!(b.fake.all("warm"), 0);
}
