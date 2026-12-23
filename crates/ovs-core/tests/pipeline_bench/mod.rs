//! The bench the pipeline and technique tests share: a fake spawner that plays the engine (the `pipeline` op, asks
//! and answers) and the one-shot runner processes, a model root (`fam-test`, a family model; `depth-test` and
//! `pose-test`, one-shot models; `off-test`, never installed) and a project holding the picture `ref`. No Python or
//! GPU is used.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::*;
use ovs_core::models::Models;
use ovs_core::models::recipe_card::family_version;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

/// A 1×1 PNG.
pub const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

pub const BASE: &str = "acme/base-model";
pub const SHA_WEIGHT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
pub const ADDON_REV: &str = "f332072aa78be7aecdf3ee76d5c247082da564a6";
pub const RUNNER_REV: &str = "0123456789abcdef0123456789abcdef01234567";

/// The code of a plain pipeline: the fake engine saves one picture for it.
pub const CODE: &str = "def pipeline(kit, inputs):\n    r = kit.run('fam-test', {'prompt': inputs['prompt']})\n    kit.save_image(r.image())\n";

pub fn versions() -> Value {
    json!({"python": "3.12.4", "torch": "2.7.0+cu128", "diffusers": "0.36.0", "transformers": "5.0.0", "cuda": "12.8"})
}

/// Plays the engine and the one-shot runners; keeps every request it got.
///
/// The fake engine reads markers in a pipeline's code:
/// - `#two`: it saves two pictures;
/// - `#ask:<model>`: it first asks for `<model>` (the inputs: `{"image": <a file in the ask's out>}`, plus `fail` or
///   `hold` when the code says `#fail` or `#hold`), then saves a picture when the answer is a result, or ends with the
///   answer's error worded as the agent's code line;
/// - `#stuck`: it never answers, not even a cancel;
/// - `#outside`: its output is the project's `media/ref.png` (outside the run's folder); `#escape`: `../escape.png`;
///   `#dup`: the same picture twice (once by its path, once by its name);
/// - with an ask: it reports progress 0.5 first; `#waitgo` waits for a file `go` in the run's folder before asking;
///   `#askout:self|up|sibling|rel` gives the ask the run's folder itself, `_work/..`, a folder beside it, or a
///   relative path as its folder.
///
/// - `#asks:<ask>,<ask>…`: these one after the other, each a model (`voice-test`, with `!<how>` as its input `how`) or
///   `release`; an ask answered with an error is passed over (as code that catches it), and a picture is saved at the
///   end (`#then-stuck`: it says nothing more, but ends when cancelled).
///
/// A model kept loaded (`voice-test`: its recipe says `keepLoaded`) runs as `keep`: what it was sent is kept as op
/// `keep` with the process's number (`pid`), and its end as op `gone` (`how`: `eof` or `kill`). Its input `how`:
/// `bad` answers an error; `memory` and `crash` run out of memory or exit, when it was called before (`crash-first`:
/// always); `last` answers and exits; `edit` changes its adapter.py, then answers; `hold` waits until it is killed.
///
/// A run (`op: run`) answers one picture, as the 3a fake does. A one-shot runner reports progress 0.9, then writes
/// `map.png`; `fail` makes it fail, `hold` makes it wait until it is killed.
#[derive(Clone)]
pub struct Fake {
    pub got: Arc<Mutex<Vec<Value>>>,
}

/// The next of a pipeline's `#asks` as the engine writes it; none when all were asked.
fn next_ask(req: &Value, n: usize) -> Option<Value> {
    let code = req["code"].as_str().unwrap();
    let list = code.split("#asks:").nth(1)?.split_whitespace().next()?;
    let ask = list.split(',').nth(n)?;
    if ask == "release" {
        return Some(json!({"id": req["id"], "ask": n + 1, "release": true}));
    }
    let (model, how) = ask.split_once('!').unwrap_or((ask, ""));
    let out = PathBuf::from(req["out"].as_str().unwrap())
        .join("_work")
        .join(format!("ask-{}", n + 1));
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("given.txt"), "given").unwrap();
    Some(
        json!({"id": req["id"], "ask": n + 1, "model": model, "out": out.to_string_lossy(),
        "inputs": {"image": "x.png", "how": how, "seed": n}}),
    )
}

/// A one-shot model kept loaded: a job per line until its stdin ends.
async fn play_kept(
    stdin: tokio::io::DuplexStream,
    (mut out, mut err): (tokio::io::DuplexStream, tokio::io::DuplexStream),
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    fake: Fake,
    pid: usize,
) {
    let mut lines = BufReader::new(stdin).lines();
    let mut before = 0;
    let gone = |how: &str| {
        let line = json!({"op": "gone", "pid": pid, "how": how});
        fake.got.lock().unwrap().push(line)
    };
    let code = loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            () = kill.cancelled() => { gone("kill"); break 137 }
        };
        let Ok(Some(line)) = line else {
            gone("eof");
            break 0;
        };
        let mut job: Value = serde_json::from_str(&line).unwrap();
        let call = job["call"].clone();
        let dir = PathBuf::from(job["out"].as_str().unwrap());
        job["op"] = json!("keep");
        job["pid"] = json!(pid);
        job["found"] = json!(std::fs::read_dir(&dir).unwrap().count());
        fake.got.lock().unwrap().push(job.clone());
        let how = job["inputs"]["how"].as_str().unwrap_or_default();
        let seed = &job["inputs"]["seed"];
        let kept = before > 0;
        before += 1;
        say(&mut out, json!({"message": format!("speaking {seed}")})).await;
        say(&mut out, json!({"progress": 0.9})).await;
        // The model's own print of something like an answer is none.
        say(&mut out, json!({"result": "printed", "error": "printed"})).await;
        match how {
            "hold" => {
                kill.cancelled().await;
                gone("kill");
                break 137;
            }
            "crash-first" => {
                let _ = err.write_all(b"the driver went away\n").await;
                break 3;
            }
            "crash" if kept => {
                std::fs::write(dir.join("half.wav"), "half").unwrap();
                let _ = err.write_all(b"the driver went away\n").await;
                break 3;
            }
            "bad" => {
                say(&mut out, json!({"error": "no such voice", "call": call})).await;
                break 1;
            }
            "memory" if kept => {
                let e = "The GPU ran out of memory. Close other GPU apps.";
                say(&mut out, json!({"error": e, "call": call})).await;
                break 1;
            }
            "edit" => {
                let recipe = PathBuf::from(job["recipe"].as_str().unwrap());
                std::fs::write(recipe.join("adapter.py"), "# another version\n").unwrap();
            }
            _ => {}
        }
        std::fs::write(dir.join("line.wav"), format!("seed {seed}")).unwrap();
        let result = json!({"kind": "audio", "files": ["line.wav"]});
        say(&mut out, json!({"result": result, "call": call})).await;
        if how == "last" {
            break 0;
        }
    };
    drop((out, err));
    let _ = done.send(code);
}

pub struct FakeChild {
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

pub async fn say(out: &mut tokio::io::DuplexStream, v: Value) {
    let _ = out.write_all(format!("{v}\n").as_bytes()).await;
}

/// The variants each family model of a pipeline request was told to load, as steps.
pub fn steps_of(req: &Value) -> Vec<Value> {
    req["models"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, m)| match m["pick"].as_object() {
            Some(pick) => {
                let v: serde_json::Map<String, Value> = pick
                    .iter()
                    .map(|(p, c)| (p.clone(), c["variant"].clone()))
                    .collect();
                json!({"model": id, "variants": v})
            }
            None => json!({"model": id}),
        })
        .collect()
}

/// Saves the pictures a pipeline makes into its `out` and answers its result.
pub fn pipeline_result(req: &Value) -> Value {
    let out = PathBuf::from(req["out"].as_str().unwrap());
    let code = req["code"].as_str().unwrap();
    if code.contains("#outside") {
        let f = out
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("media")
            .join("ref.png");
        return json!({"outputs": [{"kind": "image", "file": f.to_string_lossy()}], "steps": steps_of(req),
            "engine": versions()});
    }
    if code.contains("#escape") {
        std::fs::write(out.parent().unwrap().join("escape.png"), PNG).unwrap();
        return json!({"outputs": [{"kind": "image", "file": "../escape.png"}], "steps": steps_of(req),
            "engine": versions()});
    }
    if code.contains("#dup") {
        let f = out.join("image-1.png");
        std::fs::write(&f, PNG).unwrap();
        return json!({"outputs": [{"kind": "image", "file": f.to_string_lossy()}, {"kind": "image", "file": "image-1.png"}],
            "steps": steps_of(req), "engine": versions()});
    }
    let n = if code.contains("#two") { 2 } else { 1 };
    let outputs: Vec<Value> = (0..n)
        .map(|i| {
            let f = out.join(format!("image-{}.png", i + 1));
            std::fs::write(&f, PNG).unwrap();
            json!({"kind": "image", "file": f.to_string_lossy()})
        })
        .collect();
    // `#skip:<model>`: the code did not run that declared model (a branch it did not take).
    let skipped: Vec<&str> = code
        .split("#skip:")
        .skip(1)
        .filter_map(|s| s.split_whitespace().next())
        .collect();
    let steps: Vec<Value> = steps_of(req)
        .into_iter()
        .filter(|s| !skipped.contains(&s["model"].as_str().unwrap_or_default()))
        .collect();
    json!({"outputs": outputs, "steps": steps, "engine": versions()})
}

/// `#ask:<model>` in `code`: the model asked for.
pub fn asked_model(code: &str) -> Option<String> {
    let at = code.find("#ask:")?;
    Some(
        code[at + 5..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect(),
    )
}

pub async fn play_engine(
    stdin: tokio::io::DuplexStream,
    mut out: tokio::io::DuplexStream,
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    fake: Fake,
) {
    say(&mut out, json!({"ready": true})).await;
    let mut lines = BufReader::new(stdin).lines();
    // The pipeline waiting for an answer.
    let mut waiting: Option<Value> = None;
    // How many of its `#asks` were answered.
    let mut answered = 0;
    let code = loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            () = kill.cancelled() => break 137,
        };
        let Ok(Some(line)) = line else {
            break 0;
        };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        fake.got.lock().unwrap().push(req.clone());
        let id = req["id"].clone();
        match req["op"].as_str().unwrap_or_default() {
            "run" => {
                let dir = PathBuf::from(req["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                let variants: serde_json::Map<String, Value> = req["pick"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(part, c)| (part.clone(), c["variant"].clone()))
                    .collect();
                let seed = req["inputs"]["seed"].as_i64().unwrap_or(1);
                say(
                    &mut out,
                    json!({"id": id, "result": {"kind": "image", "files": ["image.png"], "seed": seed,
                        "variants": variants, "engine": versions()}}),
                )
                .await
            }
            "pipeline" => {
                let code = req["code"].as_str().unwrap().to_string();
                if code.contains("#stuck") {
                    continue;
                }
                if let Some(ask) = next_ask(&req, 0) {
                    answered = 0;
                    waiting = Some(req.clone());
                    say(&mut out, json!({"id": id, "progress": 0.5})).await;
                    say(&mut out, ask).await;
                    continue;
                }
                if let Some(model) = asked_model(&code) {
                    let run_out = PathBuf::from(req["out"].as_str().unwrap());
                    say(&mut out, json!({"id": id, "progress": 0.5})).await;
                    if code.contains("#waitgo") {
                        for _ in 0..1000 {
                            if run_out.join("go").is_file() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }
                    let ask_out = run_out.join("_work").join("ask-1");
                    std::fs::create_dir_all(&ask_out).unwrap();
                    let pic = ask_out.join("in.png");
                    std::fs::write(&pic, PNG).unwrap();
                    let mut inputs = json!({"image": pic.to_string_lossy()});
                    if code.contains("#fail") {
                        inputs["fail"] = json!(true);
                    }
                    if code.contains("#hold") {
                        inputs["hold"] = json!(true);
                    }
                    let given = if code.contains("#askout:self") {
                        run_out.to_string_lossy().to_string()
                    } else if code.contains("#askout:up") {
                        run_out
                            .join("_work")
                            .join("..")
                            .to_string_lossy()
                            .to_string()
                    } else if code.contains("#askout:sibling") {
                        let s = run_out.parent().unwrap().join("beside");
                        std::fs::create_dir_all(&s).unwrap();
                        s.to_string_lossy().to_string()
                    } else if code.contains("#askout:rel") {
                        "_work/ask-1".to_string()
                    } else {
                        ask_out.to_string_lossy().to_string()
                    };
                    say(
                        &mut out,
                        json!({"id": id, "ask": 1, "model": model, "inputs": inputs, "out": given}),
                    )
                    .await;
                    waiting = Some(req.clone());
                    continue;
                }
                say(&mut out, json!({"id": id, "result": pipeline_result(&req)})).await
            }
            "answer" => {
                let Some(p) = waiting.take() else { continue };
                let pid = p["id"].clone();
                let code = p["code"].as_str().unwrap();
                if code.contains("#asks:") {
                    answered += 1;
                    if let Some(ask) = next_ask(&p, answered) {
                        waiting = Some(p);
                        say(&mut out, ask).await;
                    } else if code.contains("#then-stuck") {
                        waiting = Some(p);
                    } else {
                        say(&mut out, json!({"id": pid, "result": pipeline_result(&p)})).await;
                    }
                    continue;
                }
                if let Some(e) = req["error"].as_str() {
                    say(
                        &mut out,
                        json!({"id": pid, "error": format!("pipeline.py line 3: {e}")}),
                    )
                    .await;
                } else {
                    let mut r = pipeline_result(&p);
                    r["asked"] = req["result"].clone();
                    say(&mut out, json!({"id": pid, "result": r})).await;
                }
            }
            "cancel" => {
                // A stuck pipeline never answers; one waiting on an ask ends cancelled.
                if let Some(p) = waiting.take() {
                    say(&mut out, json!({"id": p["id"], "error": "cancelled"})).await;
                }
            }
            "status" => {
                say(
                    &mut out,
                    json!({"status": {"parts": [], "vramFreeGb": null, "ramGb": 16.0}}),
                )
                .await
            }
            "park" => say(&mut out, json!({"parked": true})).await,
            "unload" => say(&mut out, json!({"unloaded": true})).await,
            "quit" => break 0,
            _ => {}
        }
    };
    drop(out);
    let _ = done.send(code);
}

impl Spawner for Fake {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let is_engine = args.last().is_some_and(|a| a == "engine");
        let is_runner = args.iter().any(|a| a == "generate");
        let offline = spec
            .env
            .iter()
            .any(|(k, v)| k == "HF_HUB_OFFLINE" && v == "1");
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (err_w, err_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let kill = CancellationToken::new();
        if is_engine {
            tokio::spawn(play_engine(in_r, out_w, tx, kill.clone(), self.clone()));
        } else if args.last().is_some_and(|a| a == "keep") {
            let pid = {
                let mut got = self.got.lock().unwrap();
                got.push(json!({"op": "kept", "envOffline": offline}));
                got.iter().filter(|v| v["op"] == "kept").count()
            };
            let (kill, fake) = (kill.clone(), self.clone());
            tokio::spawn(play_kept(in_r, (out_w, err_w), tx, kill, fake, pid));
        } else if args.last().is_some_and(|a| a == "imports") {
            // The engine's Python, asked what the code imports: it lacks what a line `#lacks: <module>` names.
            let fake = self.clone();
            tokio::spawn(async move {
                let mut stdin = String::new();
                let _ = in_r.read_to_string(&mut stdin).await;
                let mut job: Value = serde_json::from_str(&stdin).unwrap();
                let missing: Vec<Value> = job["code"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .enumerate()
                    .filter_map(|(i, l)| Some((i, l.strip_prefix("#lacks: ")?)))
                    .map(|(i, m)| json!({"module": m, "line": i + 1}))
                    .collect();
                job["op"] = json!("imports");
                fake.got.lock().unwrap().push(job);
                let line = json!({"result": {"missing": missing, "there": ["numpy"]}});
                let _ = out_w.write_all(format!("{line}\n").as_bytes()).await;
                drop(out_w);
                let _ = tx.send(0);
            });
        } else if is_runner {
            // A one-shot model's own process: the job on stdin (kept as op "generate").
            let fake = self.clone();
            let kill = kill.clone();
            tokio::spawn(async move {
                let mut stdin = String::new();
                let _ = in_r.read_to_string(&mut stdin).await;
                let mut job: Value = serde_json::from_str(&stdin).unwrap();
                job["op"] = json!("generate");
                job["envOffline"] = json!(offline);
                fake.got.lock().unwrap().push(job.clone());
                let _ = out_w.write_all(b"{\"progress\": 0.9}\n").await;
                if job["inputs"]["hold"] == true {
                    kill.cancelled().await;
                    drop(out_w);
                    let _ = tx.send(137);
                    return;
                }
                let line = if job["inputs"]["fail"] == true {
                    json!({"error": "the depth model found no picture"})
                } else {
                    let dir = PathBuf::from(job["out"].as_str().unwrap());
                    std::fs::write(dir.join("map.png"), PNG).unwrap();
                    json!({"result": {"kind": "image", "files": ["map.png"], "engine": versions()}})
                };
                let failed = line.get("error").is_some();
                let _ = out_w.write_all(format!("{line}\n").as_bytes()).await;
                drop(out_w);
                let _ = tx.send(if failed { 1 } else { 0 });
            });
        } else {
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

pub struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

pub fn system() -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "NVIDIA Test GPU".into(),
            vram_gb: 32.0,
        },
        ram_gb: 64.0,
        free_disk_gb: 300.0,
    }
}

/// A one-shot (runner) recipe.
pub fn runner(id: &str, name: &str, licence: &str, commercial: bool) -> Value {
    json!({
        "id": id, "name": name, "kind": "image", "output": "image", "python": {"packages": []},
        "capabilities": ["depth"], "summary": "x", "license": licence, "commercial": commercial, "reviewed": true,
        "vramGb": 1, "diskGb": 1, "runner": "depth", "repo": format!("acme/{id}"), "revision": RUNNER_REV,
        "inputs": [{"id": "image", "type": "text", "label": "Image", "required": true}]
    })
}

/// `fam-test` (a family model, z-image's parts, taking every kind of add-on), the one-shot models `depth-test`
/// (non-commercial, credit) and `pose-test`, and `off-test` (never installed), in a folder named with a space and
/// Korean.
pub fn model_root() -> Tmp {
    let root = Tmp::new("ovs-pipe 파이프-");
    let z = include_str!("../../../../recipes/z-image-turbo/recipe.json");
    let zf = include_str!("../../../../families/z-image-turbo/family.json");
    let fd = root.path().join("families").join("pipe-fam");
    std::fs::create_dir_all(&fd).unwrap();
    let mut f: Value = serde_json::from_str(zf).unwrap();
    f["id"] = json!("pipe-fam");
    f["addons"] = json!({"base": [BASE], "lora": true, "controlnet": true, "ipadapter": true});
    f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
    std::fs::write(fd.join("family.json"), f.to_string()).unwrap();
    std::fs::write(fd.join("family.py"), "# the pipeline test family\n").unwrap();
    let mut r: Value = serde_json::from_str(z).unwrap();
    r["id"] = json!("fam-test");
    r["name"] = json!("Fam Test");
    r["family"] = json!("pipe-fam");
    r["repo"] = json!(BASE);
    r["license"] = json!("apache-2.0");
    r["commercial"] = json!(true);
    let write = |id: &str, v: &Value| {
        let rd = root.path().join("recipes").join(id);
        std::fs::create_dir_all(&rd).unwrap();
        std::fs::write(rd.join("recipe.json"), v.to_string()).unwrap();
    };
    write("fam-test", &r);
    write(
        "depth-test",
        &runner("depth-test", "Depth Test", "cc-by-nc-4.0", false),
    );
    write("pose-test", &runner("pose-test", "Pose Test", "mit", true));
    write("off-test", &runner("off-test", "Off Test", "mit", true));
    // A one-shot model with an adapter that may stay loaded between a pipeline's calls.
    let mut voice = runner("voice-test", "Voice Test", "mit", true);
    voice.as_object_mut().unwrap().remove("runner");
    voice["keepLoaded"] = json!(true);
    write("voice-test", &voice);
    let voice = root.path().join("recipes").join("voice-test");
    std::fs::write(voice.join("adapter.py"), "# one version\n").unwrap();
    root
}

/// Every variant of every part installed but those `without` names (part, variant).
pub fn install(m: &Models, id: &str, without: &[(&str, &str)]) {
    let marker = m.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let mut variants = json!({"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]});
    for (part, v) in without {
        variants[*part].as_array_mut().unwrap().retain(|x| x != *v);
    }
    let packages = json!([
        "diffusers>=0.43",
        "transformers>=5",
        "accelerate>=1.16",
        "sentencepiece",
        "pillow",
        "gguf",
        "peft>=0.17"
    ]);
    std::fs::write(
        &marker,
        json!({"id": id, "packages": packages, "files": [], "variants": variants, "at": 1})
            .to_string(),
    )
    .unwrap();
    let py = m.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
}

pub fn put_addon(m: &Models, id: &str, kind: &str, extra: Value) {
    let mut v = json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [BASE], "source": "huggingface",
        "repo": "org/name", "revision": ADDON_REV,
        "files": [{"path": "a.safetensors", "sha256": SHA_WEIGHT, "bytes": 1000}],
        "weight": "a.safetensors", "licence": "apache-2.0", "adult": false, "trigger": [], "installedAt": 1
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    let dir = m.paths.addons().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("addon.json"), v.to_string()).unwrap();
}

pub struct Bench {
    pub core: Core,
    pub m: Arc<Models>,
    pub fake: Fake,
    pub proj: PathBuf,
    pub _root: Tmp,
}

/// The models installed (all but `off-test`), a project (in a folder named with a space and Korean) holding the
/// picture `ref`; the add-ons `style` (a LoRA for the model) and `elsewhere` (a LoRA made for another model).
pub async fn bench() -> Bench {
    let root = model_root();
    let home = Tmp::new("ovs-home 홈-");
    let fake = Fake {
        got: Arc::new(Mutex::new(Vec::new())),
    };
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(fake.clone()),
        Arc::new(NoFetch),
        Some(system().gpu),
    ));
    m.set_system_for_tests(Some(system()));
    for id in ["fam-test", "depth-test", "pose-test", "voice-test"] {
        install(&m, id, &[]);
    }
    put_addon(&m, "style", "lora", json!({}));
    put_addon(&m, "elsewhere", "lora", json!({"base": ["other/model"]}));
    let uv = m.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(m.clone()),
        ..Default::default()
    })
    .await;
    let proj = core.tmp.path().join("내 프로젝트");
    let r = core
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": proj.to_string_lossy(), "name": "P"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::create_dir_all(proj.join("media")).unwrap();
    std::fs::write(proj.join("media").join("ref.png"), PNG).unwrap();
    let b = Bench {
        core,
        m,
        fake,
        proj,
        _root: root,
    };
    b.put("ref", json!({})).await;
    b
}

impl Bench {
    pub async fn put(&self, id: &str, meta: Value) {
        let asset = json!({
            "id": id, "path": "media/ref.png", "kind": "image", "durationFrames": 1, "srcFps": 30,
            "width": 1, "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta
        });
        let r = self
            .core
            .api(
                "POST",
                "/api/ops",
                Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset}]})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    pub async fn put_card(&self, id: &str, card: Value) {
        let made = json!({"model": card["model"], "modelName": card["modelName"], "licence": "apache-2.0",
            "addons": [], "guides": [], "status": {"use": "commercial", "credit": false}});
        self.put(id, json!({"made": made, "recipe": card})).await;
    }

    pub async fn run(&self, body: Value) -> Resp {
        self.core
            .api("POST", "/api/pipelines/run", Some(body))
            .await
    }

    /// The job a pipeline request started (it must be accepted).
    pub async fn started(&self, body: Value) -> Value {
        let r = self.run(body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    pub async fn again(&self, body: Value) -> Resp {
        self.core
            .api("POST", "/api/recipes/again", Some(body))
            .await
    }

    pub async fn end(&self, id: &str) -> Value {
        for _ in 0..2000 {
            let j = self
                .core
                .api("GET", &format!("/api/jobs/{id}"), None)
                .await
                .json();
            if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
                return j;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} did not end");
    }

    /// The assets the job made (it must be done).
    pub async fn made(&self, job: &Value) -> Vec<Value> {
        let j = self.end(job["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        let mut out = vec![];
        for a in j["result"]["assets"].as_array().unwrap() {
            out.push(self.asset(a.as_str().unwrap()).await);
        }
        out
    }

    pub async fn asset(&self, id: &str) -> Value {
        let p = self.core.get("/api/project").await.json();
        p["project"]["assets"][id].clone()
    }

    pub fn got(&self, op: &str) -> Vec<Value> {
        self.fake
            .got
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["op"] == op)
            .cloned()
            .collect()
    }

    pub fn engine_spawns(&self) -> usize {
        self.got("pipeline").len() + self.got("run").len()
    }

    /// A pipeline card as this PC writes it: the family version and engine versions match; the step's variants
    /// `transformer q4, text_encoder fp8, vae bf16` (not what this PC would pick: bf16 everywhere), seed 4242.
    pub fn pipeline_card(&self, code: &str, inputs: Value) -> Value {
        let fam = self.m.family("pipe-fam").unwrap();
        let mut engine = versions();
        engine["ovs"] = json!(ovs_core::VERSION);
        json!({
            "v": 1, "model": "fam-test", "modelName": "Two step", "quality": "balanced", "addons": [],
            "inputs": inputs, "seed": 4242, "size": {"width": 1, "height": 1}, "engine": engine,
            "gpu": "NVIDIA Test GPU", "at": 1,
            "pipeline": {
                "code": code, "sha256": sha(code), "name": "Two step", "models": ["fam-test"],
                "addons": [{"id": "style", "kind": "lora", "revision": ADDON_REV, "sha256": SHA_WEIGHT}],
                "steps": [{"model": "fam-test", "familyVersion": family_version(&fam, &self.m.engine_src),
                    "variants": {"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"}}]
            }
        })
    }
}

pub fn sha(code: &str) -> String {
    Sha256::digest(code.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn error(r: &Resp) -> Value {
    r.json()["error"].clone()
}

/// `part -> variant` of a pipeline request's model.
pub fn picked(req: &Value, model: &str) -> Value {
    let m: serde_json::Map<String, Value> = req["models"][model]["pick"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(p, c)| (p.clone(), c["variant"].clone()))
        .collect();
    Value::Object(m)
}
