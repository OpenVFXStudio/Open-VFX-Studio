//! The preview and the render sound the same: `conformance/sound/levels.json` says how loud the preview plays each
//! tone on each side at a frame (worked out by the studio's own code); here the same projects are rendered in chunks
//! and measured. Needs ffmpeg (OVS_FFMPEG or PATH).
use std::path::{Path, PathBuf};

use ovs_project::State;
use serde_json::Value;

use crate::render_timeline::{Built, TempDir, amplitude, ffmpeg_make, prerequisites, render};

fn corpus() -> Vec<Value> {
    let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/sound/levels.json");
    serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap()
}

/// The file of an asset: ten seconds of its tones, one in each channel, over a grey picture for a video.
async fn make_source(file: &Path, tones: &[Value], picture: bool) {
    let expr: Vec<String> = tones
        .iter()
        .map(|t| format!("{}*sin(2*PI*{}*t)", t["amp"], t["hz"]))
        .collect();
    let layout = if tones.len() == 1 { "mono" } else { "stereo" };
    let sound = format!("aevalsrc='{}':s=48000:c={layout}:d=10", expr.join("|"));
    let mut args = vec![];
    if picture {
        args.extend(["-f", "lavfi", "-i", "color=gray:s=320x180:r=30:d=10"]);
    }
    args.extend(["-f", "lavfi", "-i", &sound]);
    if picture {
        args.extend(["-c:v", "ffv1"]);
    }
    args.extend(["-c:a", "pcm_s16le"]);
    ffmpeg_make(&args, file).await;
}

/// A case's project on disk, with the sound of its assets.
async fn project_of(c: &Value) -> Built {
    let tmp = TempDir::new();
    let project_dir = tmp.0.join("소리 levels");
    std::fs::create_dir_all(project_dir.join("media")).unwrap();
    let state: State = State::new(
        serde_json::from_value(c["project"].clone()).unwrap(),
        serde_json::from_value(c["sequences"].clone()).unwrap(),
    );
    for a in state.project.assets.values() {
        let tones = c["sources"][&a.id].as_array().unwrap();
        make_source(
            &project_dir.join(&a.path),
            tones,
            a.kind == ovs_project::AssetKind::Video,
        )
        .await;
    }
    Built {
        tmp,
        project_dir,
        state,
        seq_id: c["sequence"].as_str().unwrap().into(),
    }
}

/// Both sides of a sound file at 48 kHz.
pub(crate) fn both_sides(file: &Path) -> [Vec<f32>; 2] {
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-ac", "2", "-ar", "48000", "-f", "f32le", "-"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let side = |at: usize| {
        r.stdout
            .as_chunks::<8>()
            .0
            .iter()
            .map(|s| f32::from_le_bytes(s[at..at + 4].try_into().unwrap()))
            .collect()
    };
    [side(0), side(4)]
}

/// What the render mixes, before its loudness pass and AAC.
async fn mix_of(b: &Built, chunk_sec: f64) -> [Vec<f32>; 2] {
    let out: PathBuf = b.project_dir.join("결과 out.mp4");
    render(b, &out, chunk_sec).await.unwrap();
    both_sides(&b.render_dir().join("audio-joined.wav"))
}

/// Whether two levels are the same within `tol` decibels; under -60 dB (what a stretched sound leaves at its edges) both are silence.
fn same_level(got: f64, want: f64, tol: f64) -> bool {
    if want < 1e-4 {
        return got < 1e-3;
    }
    (20.0 * (got / want).log10()).abs() <= tol
}

/// What the ducked tracks of a case do is found in the sound files, not given: the line the preview is measured by.
#[tokio::test(flavor = "multi_thread")]
async fn a_ducked_track_steps_back_where_the_others_are_heard() {
    prerequisites().await;
    let mut seen = 0;
    for c in corpus().iter().filter(|c| c.get("ducking").is_some()) {
        let b = project_of(c).await;
        let got = ovs_render::duck::ducking(&b.state, &b.seq_id, &b.project_dir)
            .await
            .unwrap();
        let want: ovs_render::duck::Ducking = serde_json::from_value(c["ducking"].clone()).unwrap();
        assert_eq!(got, want, "{}", c["name"]);
        seen += 1;
    }
    assert_eq!(seen, 4);
}

/// The export's loudness: YouTube's as before, another one, or the mix's own; and the reading of the mix is what the
/// render mixes.
#[tokio::test(flavor = "multi_thread")]
async fn the_export_is_as_loud_as_asked() {
    prerequisites().await;
    let cases = corpus();
    let c = cases
        .iter()
        .find(|c| c["name"] == "level, pan and master together")
        .unwrap();
    let mut b = project_of(c).await;
    let req = ovs_render::mix_sound::mix_req(
        std::sync::Arc::new(b.state.clone()),
        &b.seq_id,
        &b.project_dir,
    )
    .await
    .unwrap();
    assert_eq!(req.known().await, None);
    let mix = ovs_render::mix_sound::measure_mix(&req, |_| {})
        .await
        .unwrap();
    assert_eq!(req.known().await, Some(mix));
    let own = mix.lufs.unwrap();
    for (lufs, as_mixed) in [(-14.0, None), (-23.0, None), (-14.0, Some(true))] {
        b.state.project.settings = ovs_project::Settings {
            loudness_lufs: lufs,
            as_mixed,
        };
        let out = b.project_dir.join("결과 out.mp4");
        let r = render(&b, &out, 1.0).await.unwrap();
        let got = ovs_media::measure_loudness(&r.out_file)
            .await
            .unwrap()
            .integrated;
        let want = if as_mixed.is_some() { own } else { lufs };
        assert!(
            (got - want).abs() < 0.6,
            "{lufs} {as_mixed:?}: {got}, want {want}"
        );
        let joined = ovs_media::measure_loudness(&b.render_dir().join("audio-joined.wav"))
            .await
            .unwrap();
        assert!(
            (joined.integrated - own).abs() < 0.11,
            "{joined:?}, read {own}"
        );
        assert!(
            (joined.true_peak - mix.true_peak).abs() < 0.11,
            "{joined:?}, read {mix:?}"
        );
    }
}

/// However the sound is cut into chunks, the samples are the same. (Not for a sound read out of a .mkv: its times are in
/// whole milliseconds, so ffmpeg finds the start of a chunk up to half of one off.)
#[tokio::test(flavor = "multi_thread")]
async fn a_chunk_border_leaves_no_mark() {
    prerequisites().await;
    let mut wrong = vec![];
    for c in &corpus() {
        let b = project_of(c).await;
        let whole = mix_of(&b, 60.0).await;
        let cut = mix_of(&b, 1.0).await;
        for side in 0..2 {
            let (at, off) = whole[side]
                .iter()
                .zip(&cut[side])
                .map(|(a, b)| (a - b).abs())
                .enumerate()
                .fold((0, 0f32), |m, (i, d)| if d > m.1 { (i, d) } else { m });
            if off > 1e-3 {
                let n = (whole[side].iter().zip(&cut[side]))
                    .filter(|(a, b)| (*a - *b).abs() > 1e-3)
                    .count();
                wrong.push(format!(
                    "{}, side {side}: {off} at sample {at} ({}), {n} samples",
                    c["name"],
                    at as f64 / 1600.0
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_render_is_as_loud_as_the_preview_on_each_side() {
    prerequisites().await;
    let cases = corpus();
    assert!(cases.len() >= 8);
    let mut wrong = vec![];
    for c in &cases {
        let b = project_of(c).await;
        let mix = mix_of(&b, c["chunkSec"].as_f64().unwrap()).await;
        for l in c["expect"]["levels"].as_array().unwrap() {
            let at = l["frame"].as_u64().unwrap() as usize * 1600;
            let hz = l["hz"].as_f64().unwrap();
            for (side, name) in ["left", "right"].into_iter().enumerate() {
                let got = amplitude(&mix[side][at..at + 480], hz);
                let want = l[name].as_f64().unwrap();
                if !same_level(got, want, c["tolerance"].as_f64().unwrap()) {
                    wrong.push(format!(
                        "{}: frame {}, {hz} Hz, {name}: {got:.6}, want {want:.6}",
                        c["name"], l["frame"]
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
