//! How loud the whole video is: the render's mix (its slices, before the loudness pass) made without the picture and
//! measured. Kept by what the mix is made of (`cache/sound/mix-<hash>.json`), so a reading stands until the sound
//! changes. A child of `render_timeline`: the plan and the sounds are the render's own.
use ovs_media::{Loudness, TempDir, measure_joined};
use serde::{Deserialize, Serialize};

use super::*;
use crate::compose::graph::build_graph;
use crate::duck::Ducking;
use crate::tone::clip_sound_path;

/// `lufs`: integrated loudness (EBU R128), None when nothing is heard. `true_peak`: dBTP.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixLoudness {
    pub lufs: Option<f64>,
    pub true_peak: f64,
}

/// A mix to measure: its plan, and the file its reading is kept in.
pub struct MixReq {
    state: Arc<State>,
    project_dir: PathBuf,
    plan: Plan,
    sounds: Vec<SoundJob>,
    ducking: Ducking,
    file: PathBuf,
}

impl MixReq {
    /// Where the reading is (or will be).
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The reading, when this very mix was measured already.
    pub async fn known(&self) -> Option<MixLoudness> {
        serde_json::from_slice(&tokio::fs::read(&self.file).await.ok()?).ok()
    }
}

/// The mix of sequence `seq_id` as it is now.
pub async fn mix_req(
    state: Arc<State>,
    seq_id: &str,
    project_dir: &Path,
) -> Result<MixReq, RenderError> {
    let total = sequence_length(&state, seq_id);
    if total < 1 {
        return Err(RenderError::BadRequest("the timeline is empty".into()));
    }
    let plan = {
        let (s, q) = (state.clone(), seq_id.to_string());
        let d = project_dir.to_string_lossy().into_owned();
        let whole = Range {
            start: 0,
            end: total,
        };
        blocking(move || plan(&s, &q, &d, 60.0, whole)).await??
    };
    let mut sounds = sound_jobs(&plan.chunks, &state)?;
    for s in &mut sounds {
        s.req = s.req.clone().played(project_dir);
    }
    let ducking = ducking(&state, seq_id, project_dir).await?;
    let mut parts: Vec<String> = vec!["mix-1".into()];
    parts.extend(plan.chunks.iter().map(|c| c.audio_hash.clone()));
    for s in &sounds {
        parts.push(path_string(clip_sound_path(&s.req, project_dir)?));
    }
    parts.push(serde_json::to_string(&ducking).unwrap_or_default());
    let key = hash(&parts.iter().map(String::as_str).collect::<Vec<_>>());
    let file = (project_dir.join("cache").join("sound")).join(format!("mix-{key}.json"));
    Ok(MixReq {
        state,
        project_dir: project_dir.to_path_buf(),
        plan,
        sounds,
        ducking,
        file,
    })
}

/// Makes the mix and measures it. Dropping the future stops it and removes its files.
pub async fn measure_mix(
    req: &MixReq,
    progress: impl Fn(f64) + Send + Sync,
) -> Result<MixLoudness, RenderError> {
    let ffmpeg = blocking(ovs_media::ffmpeg_path).await??;
    let kept = req.file.parent().unwrap_or(&req.project_dir);
    tokio::fs::create_dir_all(kept).await?;
    let work = TempDir::new_in(kept, "mix").await?;
    let steps = (req.sounds.len() + req.plan.chunks.len() + 1) as f64;
    let mut sounds = HashMap::new();
    let mut held = MediaHold::default();
    for s in &req.sounds {
        for f in clip_sound_files(&s.req, &req.project_dir)? {
            held.hold(&f);
        }
        let file = clip_sound_run(&s.req, &req.project_dir, None).await?;
        let sound = SpeedSound {
            file: path_string(file),
            cut: s.req.cut(),
        };
        sounds.insert(s.item.clone(), sound);
        progress(sounds.len() as f64 / steps);
    }
    let p = &req.state.project;
    let mut list = String::new();
    for (i, c) in req.plan.chunks.iter().enumerate() {
        let g = build_graph(
            &c.audio,
            &GraphOptions {
                fps: p.fps,
                width: 16.0,
                height: 16.0,
                range: c.range,
                use_proxies: false,
                scene_files: HashMap::new(),
                project_width: Some(p.width as f64),
                project_height: Some(p.height as f64),
                sample_rate: None,
                font_file: None,
                only: Some(Only::Audio),
                alpha_files: Default::default(),
                speed_files: HashMap::new(),
                speed_sounds: sounds.clone(),
                effect_files: HashMap::new(),
                caption_files: Default::default(),
                ducking: req.ducking.clone(),
                lut_files: Default::default(),
                readings: Default::default(),
            },
        )?;
        let script = work.path().join(format!("filter-{i}.txt"));
        tokio::fs::write(&script, &g.filter).await?;
        let name = format!("{i}.wav");
        let mut args: Vec<OsString> = vec![os("-y"), os("-hide_banner")];
        args.extend(g.inputs.iter().flatten().map(os));
        args.extend([os("-/filter_complex"), script.into_os_string()]);
        args.extend(["-map", &g.audio_out, "-c:a", "pcm_f32le", "-ar"].map(os));
        args.push(os(p.sample_rate.to_string()));
        ffmpeg_to(&ffmpeg, &work.path().join(&name), args, RunOpts::default()).await?;
        list += &format!("file '{name}'\n");
        progress((sounds.len() + i + 1) as f64 / steps);
    }
    let joined = work.path().join("list.txt");
    tokio::fs::write(&joined, list).await?;
    let Loudness {
        integrated,
        true_peak,
    } = measure_joined(&joined).await?;
    let found = MixLoudness {
        // Under the gate of the measurement there is nothing to hear.
        lufs: (integrated > -70.0).then_some(integrated),
        true_peak: true_peak.max(-99.0),
    };
    let json = serde_json::to_vec(&found).map_err(std::io::Error::other)?;
    with_temp_output(&req.file, |tmp| async move {
        tokio::fs::write(tmp, json).await?;
        Ok::<_, RenderError>(())
    })
    .await?;
    progress(1.0);
    Ok(found)
}
