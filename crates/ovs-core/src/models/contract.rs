//! Jobs OVS asks a model for by what it does. OVS brings no model for them: a tool names a capability, and whichever
//! installed recipe has it does the work (the user's agent makes one with `write_model`). What such a model is given and
//! what it must give back is fixed here, checked when the recipe comes in, at its try run and at every run after.
//!
//! [`CLEAN_SOUND`] (Remove noise in the Sound tab, `crate::noise`) is here, `track-points` (Follow object) in
//! [`super::points`], `remove-object`, `cut-out` and `upscale-video` (the VFX tools) in [`super::pictures`], `frames-between`
//! (Smooth in the Speed tab) in [`super::between`]. The words an agent reads are in `playbooks/guide/models.md`, "A model for one of OVS's tools": keep the two alike.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use axum::http::StatusCode;
use ovs_render::clean as sound;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::install::Runs;
use super::recipe::{Input, Recipe, check_inputs};
use super::{Models, between, install, pictures, points};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobCtx, JobError};

/// Sound in; the same sound without its noise out, as long to the sample and with every sample in its place.
pub const CLEAN_SOUND: &str = "clean-sound";
/// The sound a model gets: a WAV of 48 000 Hz, two channels, 32-bit float.
const AUDIO: &str = "audio";
/// Who stays in the sound: everyone who speaks, or only the main voice.
const KEEP: &str = "keep";
const KEEPS: [&str; 2] = ["everyone", "main voice"];
/// How far a sample may be from its place (1 ms at 48 000 Hz): more is heard when it is mixed with what was recorded.
const NEAR: i64 = 48;
/// How far off its place the sound is looked for (0.2 s).
const FAR: i64 = 9_600;
/// The lengths of the two try runs, in samples: about one second and about ten. Uneven, as a clip is; and two of them, as
/// their difference tells the time a second of sound takes from the time the model takes to load.
const TRIES: [i64; 2] = [61_337, 481_003];

fn input<'a>(r: &'a Recipe, id: &str, kind: &str) -> Option<&'a Input> {
    r.inputs.iter().find(|i| i.id == id && i.kind == kind)
}

/// Whether `r` says it does `capability`.
pub fn does(r: &Recipe, capability: &str) -> bool {
    r.capabilities.iter().any(|c| c == capability)
}

/// Whether `r` does one of these jobs, so that its try run is OVS's own.
pub fn is_ours(r: &Recipe) -> bool {
    does(r, CLEAN_SOUND)
        || does(r, points::TRACK_POINTS)
        || does(r, between::BETWEEN)
        || pictures::job_of(r).is_some()
}

/// Checks the form of a recipe that names one of these capabilities.
pub fn check(r: &Recipe) -> Result<(), String> {
    points::check(r)?;
    pictures::check(r)?;
    between::check(r)?;
    if !does(r, CLEAN_SOUND) {
        return Ok(());
    }
    let must = |what: &str| {
        Err(format!(
            "a {CLEAN_SOUND} recipe {what} (get_guide(\"models\"), \"A model for one of OVS's tools\")"
        ))
    };
    if r.output != "audio" {
        return must("has output \"audio\"");
    }
    if input(r, AUDIO, "asset")
        .is_none_or(|i| !i.accepts.is_empty() && !i.accepts.iter().any(|a| a == "audio"))
    {
        return must("has an input {id: \"audio\", type: \"asset\"}: the sound to clean");
    }
    if input(r, KEEP, "choice").is_none_or(|i| !i.options.iter().any(|o| o == KEEPS[0])) {
        return must(
            "has an input {id: \"keep\", type: \"choice\"} with the options \"everyone\" and, when the model can, \"main voice\"",
        );
    }
    if let Some(i) = r
        .inputs
        .iter()
        .find(|i| i.required && i.default.is_none() && ![AUDIO, KEEP].contains(&i.id.as_str()))
    {
        return must(&format!(
            "needs no other input that has no default, as OVS runs it by itself: {:?}",
            i.id
        ));
    }
    Ok(())
}

/// The example of a recipe whose try run is OVS's own: what the agent gave, with what OVS makes for it named.
pub fn example(recipe: &Value, given: &Map<String, Value>) -> Map<String, Value> {
    let e = pictures::example(recipe, &points::example(recipe, given));
    let mut e = between::example(recipe, &e);
    let ours = recipe["capabilities"]
        .as_array()
        .is_some_and(|c| c.iter().any(|c| c == CLEAN_SOUND));
    if ours {
        e.insert(AUDIO.into(), json!("made by OVS"));
        e.entry(KEEP).or_insert(json!(KEEPS[0]));
    }
    e
}

/// Whether `r` can keep the main voice alone.
pub fn keeps_one(r: &Recipe) -> bool {
    input(r, KEEP, "choice").is_some_and(|i| i.options.iter().any(|o| o == KEEPS[1]))
}

/// The installed model that does `capability` and `fits`: of several the one installed last.
pub fn newest(m: &Models, capability: &str, fits: impl Fn(&Recipe) -> bool) -> Option<Recipe> {
    m.recipes()
        .into_iter()
        .filter(|r| does(r, capability) && r.family.is_none() && fits(r) && m.installed(&r.id))
        .max_by_key(|r| {
            std::fs::metadata(m.paths.marker(&r.id))
                .and_then(|f| f.modified())
                .ok()
        })
}

/// [`newest`] that keeps the form of its job. Without one, 409 `NeedsModel`.
pub fn pick(m: &Models, capability: &str) -> ApiResult<Recipe> {
    newest(m, capability, |r| check(r).is_ok()).ok_or_else(|| none_for(m, capability))
}

/// The installed models that do this kind of work under another name: an agent brought them before `capability` had rules,
/// so OVS cannot call them for it. The words are the studio's too (`needs/state.ts`).
fn older(m: &Models, capability: &str) -> Vec<String> {
    let alike: &[&str] = match capability {
        pictures::UPSCALE => &["upscal", "superres", "super-res"],
        between::BETWEEN => &["interpol"],
        _ => return Vec::new(),
    };
    m.recipes()
        .into_iter()
        .filter(|r| {
            let named = |c: &String| alike.iter().any(|a| c.to_lowercase().contains(a));
            r.output == "video"
                && !does(r, capability)
                && r.capabilities.iter().any(named)
                && m.installed(&r.id)
        })
        .map(|r| r.id)
        .collect()
}

/// 409 `NeedsModel`: nothing here does `capability`, and OVS has none to offer by name. A model that was connected before
/// the job had rules is named, or the agent would bring another one beside it.
pub fn none_for(m: &Models, capability: &str) -> ApiError {
    let older = older(m, capability);
    let first = if older.is_empty() {
        String::new()
    } else {
        format!(
            " Installed here already: {}, connected before this job had rules, so OVS cannot call it for this. If one suits \
             this PC, write its connection anew for {capability} with write_model, under the same id, instead of bringing \
             another model.",
            older.join(", ")
        )
    };
    ApiError::new(
        StatusCode::CONFLICT,
        "NeedsModel",
        format!(
            "No installed model can do this job ({capability}).{first} OVS brings none: find one that fits this PC and the user's \
             work, write it with write_model and let the user allow it. What it gets and must give back: \
             get_guide(\"models\"), \"A model for one of OVS's tools\"."
        ),
    )
}

/// A model and its version, as a folder's name: another adapter or other weights make another sound.
pub fn version(r: &Recipe) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(std::fs::read(r.dir.join("adapter.py")).unwrap_or_default());
    for f in &r.files {
        h.update(format!(
            "|{}@{}",
            f.repo,
            f.revision.as_deref().unwrap_or("")
        ));
    }
    for f in &r.releases {
        h.update(format!("|{}", f.sha256));
    }
    let d: String = h.finalize()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{}-{d}", r.id)
}

/// Runs a [`CLEAN_SOUND`] model on `given` (left and right in turn): what it gave back, fitting the contract, and the
/// seconds it took. `work` is an empty folder of the caller's.
pub(crate) async fn clean(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    given: Vec<f32>,
    one_voice: bool,
    work: &Path,
    span: (f64, f64),
) -> Result<(Vec<f32>, f64), JobError> {
    let (file, out) = (work.join("audio.wav"), work.join("out"));
    std::fs::create_dir_all(&out).map_err(JobError::failed)?;
    let keep = KEEPS[usize::from(one_voice)];
    let mut inputs = check_inputs(
        r,
        &Map::from_iter([(AUDIO.into(), json!("sound")), (KEEP.into(), json!(keep))]),
    )
    .map_err(JobError::failed)?;
    // As every asset input reaches an adapter.
    inputs[AUDIO] = json!({ "asset": "", "path": file.to_string_lossy() });
    let frames = given.len() as i64 / 2;
    let to = file.clone();
    let given = tokio::task::spawn_blocking(move || {
        // Not flushed: a work file, thrown away when the job ends.
        std::fs::write(&to, sound::wav(&given)?)?;
        Ok::<_, std::io::Error>(given)
    })
    .await
    .map_err(JobError::failed)?
    .map_err(JobError::failed)?;
    if !m
        .engines
        .make_room_for(&ctx.cancel_token(), |t| ctx.log(t.to_string()))
        .await
    {
        return Err(JobError::Cancelled);
    }
    let runs = Runs::Model(super::checked::before_run(m, r, None).await?);
    let began = Instant::now();
    let result = install::run_step(
        m,
        ctx,
        install::engine_spec_with(m, &install::python_for(m, r), "generate", runs),
        Some(super::generate::engine_job(r, &inputs, &out).to_string()),
        span,
    )
    .await?
    .ok_or_else(|| JobError::failed(format!("{} finished without a result", r.name)))?;
    let secs = began.elapsed().as_secs_f64();
    let unfit = |what: String| {
        JobError::failed(format!(
            "What {} made does not fit the job {CLEAN_SOUND}: {what}.",
            r.name
        ))
    };
    let made = one_sound(&result, &out).map_err(unfit)?;
    let made = sound::read_back(&made, frames, work).await.map_err(unfit)?;
    let (given, made, late) = tokio::task::spawn_blocking(move || {
        let late = sound::late(&given, &made, FAR);
        (given, made, late)
    })
    .await
    .map_err(JobError::failed)?;
    drop(given);
    if let Some(k) = late.filter(|k| k.abs() > NEAR) {
        return Err(unfit(format!(
            "its sound is {} samples ({:.0} ms) {} than what it was given; every sample must be in its place (cut the model's own \
             delay off its start, and give it that much silence at the end)",
            k.abs(),
            k.abs() as f64 / f64::from(sound::RATE) * 1000.0,
            if k > 0 { "later" } else { "earlier" }
        )));
    }
    Ok((made, secs))
}

/// The one file `result` names, in `out`.
fn one_sound(result: &Value, out: &Path) -> Result<PathBuf, String> {
    let files: Vec<&str> = (result["files"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let [name] = files[..] else {
        return Err(format!("it gave {} files; it must give one", files.len()));
    };
    let p = out.join(name);
    if result["kind"] != "audio" || !p.is_file() || !super::inside(out, &p) {
        return Err(format!(
            "it must write a sound file into out and return {{\"kind\": \"audio\", \"files\": [its name]}}, and gave {name:?}"
        ));
    }
    Ok(p)
}

/// Something like a voice (a gliding tone with the resonances of vowels, in syllables) over a hiss: what a model is tried
/// with. Every run makes the same.
fn made_voice(frames: i64) -> Vec<f32> {
    use std::f64::consts::TAU;
    let mut rng = fastrand::Rng::with_seed(7);
    let mut phase = 0.0;
    let mut out = Vec::with_capacity(frames as usize * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(sound::RATE);
        let pitch = 135.0 + 30.0 * (TAU * 0.37 * t).sin() + 12.0 * (TAU * 1.9 * t).sin();
        phase += TAU * pitch / f64::from(sound::RATE);
        let vowel = 0.5 + 0.5 * (TAU * 0.83 * t).sin();
        let (f1, f2) = (420.0 + 330.0 * vowel, 2100.0 - 900.0 * vowel);
        let near = |f: f64, at: f64, wide: f64| (-((f - at) / wide).powi(2)).exp();
        let voice: f64 = (1..=20)
            .map(|k| {
                let f = pitch * f64::from(k);
                let loud =
                    near(f, f1, 180.0) + 0.5 * near(f, f2, 260.0) + 0.2 * near(f, 2900.0, 400.0);
                loud * (f64::from(k) * phase).sin()
            })
            .sum();
        let syllable = (TAU * 1.6 * t).sin().max(0.0).powf(0.6);
        for side in [1.0, 0.8] {
            let hiss = (rng.f64() - 0.5) * 0.02;
            out.push((0.12 * syllable * voice * side + hiss) as f32);
        }
    }
    out
}

/// The try run of a new model that does one of these jobs ([`is_ours`]).
pub(crate) async fn try_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    dir: &Path,
) -> Result<Value, JobError> {
    if does(r, points::TRACK_POINTS) {
        points::try_out(m, ctx, r, dir).await
    } else if does(r, between::BETWEEN) {
        between::try_out(m, ctx, r, dir).await
    } else if pictures::job_of(r).is_some() {
        let mut told = json!(null);
        for job in pictures::JOBS.into_iter().filter(|j| does(r, j)) {
            told = pictures::try_out(m, ctx, r, job, dir).await?;
        }
        Ok(told)
    } else {
        try_sound(m, ctx, r, dir).await
    }
}

/// The try run of a new [`CLEAN_SOUND`] model: OVS's own sound, short and long, checked like every run after it. How fast
/// it was is kept. The value describes it for the agent, as `agent::judge`'s does.
async fn try_sound(m: &Models, ctx: &JobCtx, r: &Recipe, dir: &Path) -> Result<Value, JobError> {
    let mut took = Vec::new();
    let mut last = json!(null);
    for (i, frames) in TRIES.into_iter().enumerate() {
        let work = dir.join(format!("{}", i + 1));
        std::fs::create_dir_all(&work).map_err(JobError::failed)?;
        let at = 0.98 + 0.01 * i as f64;
        let (made, secs) =
            clean(m, ctx, r, made_voice(frames), false, &work, (at, at + 0.01)).await?;
        took.push(secs);
        let peak = made.iter().fold(0f32, |p, v| p.max(v.abs()));
        let seconds = frames as f64 / f64::from(sound::RATE);
        last = json!({
            "kind": "audio",
            "files": [{ "file": work.join("audio.wav").to_string_lossy() }],
            "seconds": (seconds * 100.0).round() / 100.0,
            "maxVolumeDb": (20.0 * f64::from(peak).max(1e-6).log10()).round(),
        });
        let name = std::fs::read_dir(work.join("out"))
            .ok()
            .and_then(|mut d| d.find_map(|e| Some(e.ok()?.path())));
        if let Some(f) = name {
            last["files"] = json!([{ "file": f.to_string_lossy() }]);
        }
        if peak < 0.001 {
            last["note"] = json!(
                "It gave back silence: OVS's made voice is no real one, and the model may have taken it for noise. Listen to a real clip before you trust it."
            );
        }
    }
    let speed = Speed::of_tries(&took);
    speed.save(&m.paths.models(), &r.id);
    last["secondsPerMinuteOfSound"] = json!((speed.of_sound(60.0) * 10.0).round() / 10.0);
    Ok(last)
}

/// How fast a model did its job here: measured, never guessed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speed {
    /// Seconds before it begins (the model being loaded).
    pub start: f64,
    /// Seconds for a second of sound.
    pub per: f64,
}

impl Speed {
    fn of_tries(took: &[f64]) -> Speed {
        let [short, long] = TRIES.map(|n| n as f64 / f64::from(sound::RATE));
        let (a, b) = (took[0], took[took.len() - 1]);
        let per = ((b - a) / (long - short)).max(0.001);
        Speed {
            start: (a - per * short).max(0.0),
            per,
        }
    }

    fn file(models: &Path) -> PathBuf {
        models.join("sound-speed.json")
    }

    fn all(models: &Path) -> BTreeMap<String, Speed> {
        std::fs::read(Speed::file(models))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// What was measured of `model` here.
    pub fn known(models: &Path, model: &str) -> Option<Speed> {
        Speed::all(models).remove(model)
    }

    /// Kept beside the models; a failed write only loses a time that is shown.
    fn save(self, models: &Path, model: &str) {
        let mut all = Speed::all(models);
        all.insert(model.to_string(), self);
        if let Ok(text) = serde_json::to_vec_pretty(&all) {
            let _ = ovs_disk::write_whole(&Speed::file(models), text);
        }
    }

    /// A real run of `sound` seconds took `secs`: it says more than a try, once it is long enough to.
    pub fn measured(models: &Path, model: &str, sound: f64, secs: f64) {
        if sound < 8.0 {
            return;
        }
        let start = Speed::known(models, model).map_or(0.0, |s| s.start.min(secs * 0.9));
        Speed {
            start,
            per: (secs - start) / sound,
        }
        .save(models, model);
    }

    /// Seconds one run on `sound` seconds takes.
    pub fn of_sound(self, sound: f64) -> f64 {
        self.start + self.per * sound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_sound_is_found_and_one_in_its_place_is_not() {
        let own = made_voice(61_337);
        let shifted = |k: usize, loud: f32| -> Vec<f32> {
            let mut v = vec![0.0; k * 2];
            v.extend(own.iter().map(|x| x * loud));
            v.truncate(own.len());
            v
        };
        assert_eq!(sound::late(&own, &shifted(0, 0.4), FAR), Some(0));
        for k in [480usize, 1200, 4800] {
            assert_eq!(
                sound::late(&own, &shifted(k, 0.7), FAR),
                Some(k as i64),
                "{k}"
            );
            assert_eq!(
                sound::late(&shifted(k, 0.7), &own, FAR),
                Some(-(k as i64)),
                "{k}"
            );
        }
        assert_eq!(
            sound::late(&own, &vec![0.0; own.len()], FAR),
            None,
            "silence says nothing"
        );
    }

    #[test]
    fn the_speed_of_two_tries_tells_loading_from_working() {
        let s = Speed::of_tries(&[
            6.0 + 0.2 * 61_337.0 / 48_000.0,
            6.0 + 0.2 * 481_003.0 / 48_000.0,
        ]);
        assert!(
            (s.start - 6.0).abs() < 1e-6 && (s.per - 0.2).abs() < 1e-6,
            "{s:?}"
        );
        assert!((s.of_sound(60.0) - 18.0).abs() < 1e-6);
        // A long one no slower than the short one: no time below nothing.
        assert!(Speed::of_tries(&[3.0, 2.0]).of_sound(1.0) > 0.0);
    }
}
