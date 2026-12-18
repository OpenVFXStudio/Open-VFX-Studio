//! Runs every case of conformance/effects/picture.json (see conformance/README.md): where a clip's picture lies in the
//! frame its effect pages draw (`ovs_picture`). The render's `picture_rect` gives each case's rect, and so does ffmpeg
//! itself with the pump's own `scale`/`pad` on a picture of that size (the bounding box of what it covers); the
//! preview's host runs the same cases through `pictureRect` (packages/scene/test/effect-picture.test.ts), so the render
//! and the preview hand pages the same numbers.
use std::path::PathBuf;

use ovs_render::effects::picture_rect;
use serde_json::Value;

fn corpus() -> Vec<Value> {
    let p =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/effects/picture.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn pair(v: &Value) -> (u32, u32) {
    (v[0].as_u64().unwrap() as u32, v[1].as_u64().unwrap() as u32)
}

fn rect(v: &Value) -> [u32; 4] {
    let a: Vec<u32> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap() as u32)
        .collect();
    [a[0], a[1], a[2], a[3]]
}

#[test]
fn picture_rects_match_the_corpus() {
    let cases = corpus();
    assert_eq!(cases.len(), 9, "corpus size changed");
    let mut failures = vec![];
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let (fw, fh) = pair(&c["frame"]);
        let got = picture_rect(pair(&c["picture"]), fw, fh);
        if got != rect(&c["rect"]) {
            failures.push(format!("{name}: {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The pump fits a picture with `scale=…:force_original_aspect_ratio=decrease,pad=…`, after the decode's own
/// filters, into RGBA: what ffmpeg covers is each case's rect, to the pixel (an `yuv420p` picture, as most sources).
#[test]
fn ffmpeg_fits_each_picture_where_the_corpus_says() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (OVS_FFMPEG)");
    let mut failures = vec![];
    for c in &corpus() {
        let name = c["name"].as_str().unwrap();
        let (pw, ph) = pair(&c["picture"]);
        let (w, h) = pair(&c["frame"]);
        let out = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("color=c=white:s={pw}x{ph}:r=1,format=yuv420p"))
            .args(["-frames:v", "1", "-vf"])
            .arg(format!(
                "scale=w={w}:h={h}:force_original_aspect_ratio=decrease,\
                 pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black@0,format=rgba"
            ))
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let px = out.stdout;
        assert_eq!(px.len(), (w * h * 4) as usize, "{name}");
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..h {
            for x in 0..w {
                if px[((y * w + x) * 4 + 3) as usize] > 0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
        let covered = [x0, y0, x1 - x0, y1 - y0];
        if covered != rect(&c["rect"]) {
            failures.push(format!("{name}: ffmpeg covers {covered:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
