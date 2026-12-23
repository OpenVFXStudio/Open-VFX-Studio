//! The sound tools: the master level, and the sound settings of clips.
use std::time::{Duration, Instant};

use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::answers::short_job;
use crate::session::{ToolSession, arg, arg_num, arg_str, enc, fail, frames, json_result, refusal};
use crate::timeline::{ids_of, sec, track_refs};
use crate::{ClientError, Core};

/// The settings `set_sound` takes: those of `Clip.sound`.
const SETTINGS: [&str; 8] = [
    "pan", "low", "mid", "high", "even", "clarity", "denoise", "clean",
];

/// The shortest pause `find_pauses` lists when nobody says one, in seconds, and how many it lists at a time.
const PAUSE: f64 = 0.7;
const PAUSES_TOLD: usize = 150;

impl ToolSession {
    /// `find_pauses`: where nobody speaks, and the ums. A list only: which go is the user's call.
    pub(crate) async fn find_pauses<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, _) = self.fps_info(c).await?;
        let seq = self.sequence_arg(c, a).await?;
        let min = frames(arg_num(a, "minSec").unwrap_or(PAUSE), fps).max(1);
        let mut path = format!("/api/audio/pauses?sequence={}&min={min}", enc(&seq));
        for (key, of) in [("start", "startSec"), ("end", "endSec")] {
            if let Some(s) = arg_num(a, of) {
                path += &format!("&{key}={}", frames(s, fps));
            }
        }
        if let Some(names) = a.get("tracks").and_then(Value::as_array) {
            let mut ids = vec![];
            for n in names {
                match self.track_of(c, &seq, n).await? {
                    Ok(t) => ids.push(enc(&t.id)),
                    Err(e) => return Ok(e),
                }
            }
            path += &format!("&tracks={}", ids.join(","));
        }
        for (key, of) in [("clips", "clips"), ("words", "fillerWords")] {
            let named: Vec<String> = ids_of(a, of).iter().map(|n| enc(n)).collect();
            if !named.is_empty() {
                path += &format!("&{key}={}", named.join(","));
            }
        }
        let fillers = a.get("fillers") == Some(&json!(true)) || a.contains_key("fillerWords");
        if fillers {
            path += "&fillers=1";
        }
        if let Some(l) = arg_str(a, "language") {
            path += &format!("&language={}", enc(&l));
        }
        let r = match c.request("GET", &path, None).await {
            Ok(r) => r,
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => {
                return Ok(fail(e.message));
            }
            Err(e) => return Err(e),
        };
        let heard: Vec<Value> = track_refs(&self.sequence(c, &seq).await?)
            .iter()
            .filter(|t| {
                r["tracks"]
                    .as_array()
                    .is_some_and(|l| l.contains(&json!(t.id)))
            })
            .map(|t| t.json())
            .collect();
        let at = |r: &Value, k: &str| r[k].as_i64().unwrap_or(0);
        let told = |r: &Value| {
            let (s, e) = (at(r, "start"), at(r, "end"));
            let mut out =
                json!({ "startSec": sec(s, fps), "endSec": sec(e, fps), "sec": sec(e - s, fps) });
            for k in ["text", "before", "after"] {
                if let Some(t) = r.get(k) {
                    out[k] = t.clone();
                }
            }
            out
        };
        let none = vec![];
        let all = r["pauses"].as_array().unwrap_or(&none);
        let list: Vec<Value> = all.iter().take(PAUSES_TOLD).map(told).collect();
        let total: i64 = all.iter().map(|r| at(r, "end") - at(r, "start")).sum();
        let mut out = json!({ "tracks": heard, "pauses": list, "totalSec": sec(total, fps) });
        if let Some(next) = all.get(PAUSES_TOLD) {
            out["more"] = json!({ "pauses": all.len() - PAUSES_TOLD, "startSec": sec(at(next, "start"), fps) });
        }
        // Not listened to at all, or for the words alone.
        let files: Vec<&Value> = (["unheard", "noUms"].iter())
            .filter_map(|k| r[*k].as_array())
            .flatten()
            .collect();
        let unheard = (fillers && !files.is_empty()).then_some(files);
        if fillers {
            let found = r["fillers"].as_array().unwrap_or(&none);
            out["fillers"] = found.iter().take(PAUSES_TOLD).map(told).collect();
            if let Some(next) = found.get(PAUSES_TOLD) {
                out["moreFillers"] = json!({ "fillers": found.len() - PAUSES_TOLD, "startSec": sec(at(next, "start"), fps) });
            }
            let sounds = r["sounds"].as_array().unwrap_or(&none);
            out["sounds"] = sounds.iter().take(PAUSES_TOLD).map(told).collect();
            out["language"] = r["language"].clone();
            out["lookedFor"] = r["words"].clone();
            let any = !found.is_empty();
            out["fillersNote"] = json!(if unheard.is_some() {
                "Nobody has listened to the files in unheard for ums yet: generate with a speech model (inputs: the file; wordsOf: \"ums\"), then call this again."
            } else if !any {
                "None of these words are in what the speech model wrote down. Models leave some ums out: say so to the user, and see sounds."
            } else {
                "The same sound can be a word that belongs there, and some ums can be missed: sounds are places where somebody makes a sound without a word (an um, a breath, a laugh). The user decides which go."
            });
        }
        if let Some(u) = unheard {
            out["unheard"] = json!(u);
        }
        out["note"] = json!(if heard.is_empty() {
            "No track with sound there. A track that is off is not listened to."
        } else if r["speaks"] != json!(true) {
            "Nobody speaks there."
        } else if all.is_empty() {
            "No pause that long. If music or a noise runs all the time, name the track of the voice in tracks; or take a shorter minSec."
        } else {
            "Pauses can be there on purpose (a joke, a thought, something to look at). Show the user what you found and let them say which go. Then cut_range with these seconds, all in one call, words: true and breathSec (0.3): a pause cut away whole sounds rushed."
        });
        Ok(json_result(&out))
    }

    /// `set_master`: the level of everything a sequence plays.
    pub(crate) async fn set_master<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let op = json!({"op": "setMaster", "sequence": seq, "volumeDb": arg(a, "volumeDb")});
        self.apply(c, a, vec![op]).await
    }

    /// `measure_loudness`: the loudness of the whole video, waited for.
    pub(crate) async fn measure_loudness<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let wait = arg_num(a, "waitSec").unwrap_or(120.0).clamp(0.0, 300.0);
        let until = Instant::now() + Duration::from_secs_f64(wait);
        let body = json!({ "sequence": seq });
        let mut r = match c.request("POST", "/api/audio/mix", Some(&body)).await {
            Ok(r) => r,
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => {
                return Ok(fail(e.message));
            }
            Err(e) => return Err(e),
        };
        let path = format!("/api/audio/mix?sequence={}", enc(&seq));
        while r["state"] == "making" && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(500)).await;
            r = c.request("GET", &path, None).await?;
        }
        if r["state"] == "none" {
            return Ok(fail(
                "The sound was changed while it was being measured, or it could not be measured: call it again.",
            ));
        }
        Ok(json_result(&r))
    }

    /// `set_loudness`: how loud the export is made.
    pub(crate) async fn set_loudness<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let as_mixed = a.get("asMixed") == Some(&json!(true));
        let lufs = match (a.get("lufs"), as_mixed) {
            (Some(l), false) => l.clone(),
            (None, true) => Value::Null,
            _ => return Ok(fail("Invalid: give lufs, or asMixed: true.")),
        };
        self.apply(c, a, vec![json!({"op": "setLoudness", "lufs": lufs})])
            .await
    }

    /// `mark_beats`: the beats of a clip's music, marked on it and told in seconds and as timeline frames.
    pub(crate) async fn mark_beats<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let id = arg(a, "item").as_str().unwrap_or_default().to_string();
        let on = a.get("off") != Some(&json!(true));
        let mut found = Map::new();
        if on {
            let path = format!("/api/audio/beats?sequence={}&item={}", enc(&seq), enc(&id));
            let b = match c.request("GET", &path, None).await {
                Ok(b) => b,
                Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => {
                    return Ok(fail(e.message));
                }
                Err(e) => return Err(e),
            };
            if b["frames"].as_array().is_none_or(|f| f.is_empty()) {
                return Ok(fail(format!(
                    "There is no steady beat in the sound of {id} (speech, ambience, or too short a piece of music)."
                )));
            }
            found.insert("bpm".into(), b["bpm"].clone());
            let (fps, _) = self.fps_info(c).await?;
            let beats = b["frames"].as_array().into_iter().flatten();
            let at: Vec<f64> = beats
                .filter_map(|f| f.as_i64().map(|f| sec(f, fps)))
                .collect();
            found.insert("beatsSec".into(), json!(at));
            found.insert("beats".into(), b["frames"].clone());
        }
        let version = self.expected_version(c, &seq, &id).await?;
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"beats": on}, "expect": version});
        self.apply_with(c, a, vec![op], found).await
    }

    /// `set_ducking`: a track gets quieter while others speak. What is not given stays as it is, or as it starts.
    pub(crate) async fn set_ducking<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let track = match self.track_of(c, &seq, &arg(a, "track")).await? {
            Ok(t) => t.id,
            Err(e) => return Ok(e),
        };
        let duck = if a.get("off") == Some(&json!(true)) {
            if ["by", "fade", "under"].iter().any(|k| a.contains_key(*k)) {
                return Ok(fail("Invalid: off takes no by, fade or under."));
            }
            Value::Null
        } else {
            let sq = self.sequence(c, &seq).await?;
            let mut duck = (sq["tracks"].as_array().into_iter().flatten())
                .find(|t| t["id"] == track.as_str())
                .and_then(|t| t.get("duck"))
                .cloned()
                .unwrap_or_else(|| json!({"by": 12, "fade": 0.5}));
            for k in ["by", "fade"] {
                if let Some(v) = a.get(k) {
                    duck[k] = v.clone();
                }
            }
            if let Some(names) = a.get("under") {
                let mut ids = vec![];
                for n in names.as_array().into_iter().flatten() {
                    match self.track_of(c, &seq, n).await? {
                        Ok(t) if t.id == track => {
                            return Ok(fail("Invalid: a track cannot get quieter for itself."));
                        }
                        Ok(t) => ids.push(t.id),
                        Err(e) => return Ok(e),
                    }
                }
                duck["under"] = json!(ids);
            }
            duck
        };
        let op =
            json!({"op": "setTrack", "sequence": seq, "track": track, "patch": {"duck": duck}});
        self.apply(c, a, vec![op]).await
    }

    /// `set_sound`: pan, bands and voice tools of some clips, or of every clip of a track, as one edit.
    pub(crate) async fn set_sound<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let sound: Map<String, Value> = SETTINGS
            .iter()
            .filter_map(|k| Some((k.to_string(), a.get(*k)?.clone())))
            .collect();
        if sound.is_empty() {
            return Ok(fail(format!(
                "Invalid: give what to set: {}.",
                SETTINGS.join(", ")
            )));
        }
        let seq = self.sequence_arg(c, a).await?;
        let items = match self.clips_of(c, &seq, a).await? {
            Ok(i) => i,
            Err(e) => return Ok(e),
        };
        let mut ops = vec![];
        for id in items {
            let version = self.expected_version(c, &seq, &id).await?;
            ops.push(json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"sound": sound}, "expect": version}));
        }
        self.apply(c, a, ops).await
    }

    /// `remove_noise`: a model takes the noise out of what the clips play; a job unless all of it was done before.
    pub(crate) async fn remove_noise<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(m) => return Ok(fail(m)),
        };
        let seq = self.sequence_arg(c, a).await?;
        let items = match self.clips_of(c, &seq, a).await? {
            Ok(i) => i,
            Err(e) => return Ok(e),
        };
        let mut body = json!({ "sequence": seq, "items": items, "actor": self.actor(),
            "oneVoice": a.get("keep") == Some(&json!("main voice")) });
        for k in ["amount", "again"] {
            if let Some(v) = a.get(k) {
                body[k] = v.clone();
            }
        }
        if let Some(r) = run {
            body["runId"] = json!(r);
        }
        match c.request("POST", "/api/noise", Some(&body)).await {
            Ok(v) => Ok(json_result(&short_job(v))),
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                Ok(fail(refusal(&e)))
            }
            Err(e) => Err(e),
        }
    }

    /// The clips a tool is given as `items` (their ids) or `track` (all of its clips).
    async fn clips_of<C: Core>(
        &self,
        c: &C,
        seq: &str,
        a: &Map<String, Value>,
    ) -> Result<Result<Vec<String>, CallToolResult>, ClientError> {
        let items: Vec<String> = match (a.get("items"), a.get("track")) {
            (Some(i), None) => i
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            (None, Some(t)) => {
                let track = match self.track_of(c, seq, t).await? {
                    Ok(t) => t,
                    Err(e) => return Ok(Err(e)),
                };
                let sq = self.sequence(c, seq).await?;
                (sq["tracks"].as_array().into_iter().flatten())
                    .filter(|t| t["id"] == track.id.as_str())
                    .flat_map(|t| t["items"].as_array().into_iter().flatten())
                    .filter(|i| i["type"] == "clip")
                    .filter_map(|i| i["id"].as_str().map(String::from))
                    .collect()
            }
            _ => {
                return Ok(Err(fail(
                    "Invalid: give items (clip ids) or track, one of them.",
                )));
            }
        };
        if items.is_empty() {
            return Ok(Err(fail("NotFound: there is no clip to set the sound of.")));
        }
        Ok(Ok(items))
    }
}
