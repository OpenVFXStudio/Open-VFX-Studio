//! Small HDR recordings whose every patch is known in light (cd/m² and BT.709 shares), and what each must look like in
//! BT.709. All of it is worked out here from the texts (BT.2100, BT.2390, BT.2087, BT.1886), not with OVS's own code:
//! the way there goes from light to the signal, OVS goes from the signal to a picture.
#![allow(dead_code)] // Each crate that includes this file uses its own part.
use ovs_media::{RunOpts, ffmpeg_path, run};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const W: usize = 160;
pub const H: usize = 90;
const COLS: usize = 8;
const ROWS: usize = 2;

/// Name, the strongest channel's light in cd/m², the shares of R, G, B (linear, BT.709).
pub const PATCHES: [(&str, f64, [f64; 3]); COLS * ROWS] = [
    ("black", 0.0, [1.0, 1.0, 1.0]),
    ("dark grey", 2.0, [1.0, 1.0, 1.0]),
    ("middle grey", 26.0, [1.0, 1.0, 1.0]),
    ("light grey", 100.0, [1.0, 1.0, 1.0]),
    ("white paper", 203.0, [1.0, 1.0, 1.0]),
    ("bright cloud", 450.0, [1.0, 1.0, 1.0]),
    ("the brightest", 1000.0, [1.0, 1.0, 1.0]),
    ("light skin", 95.0, [1.0, 0.54, 0.39]),
    ("dark skin", 28.0, [1.0, 0.5, 0.33]),
    ("skin in the sun", 420.0, [1.0, 0.54, 0.39]),
    ("red", 90.0, [1.0, 0.03, 0.03]),
    ("green", 90.0, [0.03, 1.0, 0.03]),
    ("blue", 90.0, [0.03, 0.03, 1.0]),
    ("sky", 160.0, [0.33, 0.58, 1.0]),
    ("a red lamp", 700.0, [1.0, 0.04, 0.04]),
    ("leaves", 40.0, [0.66, 1.0, 0.33]),
];

/// BT.2087, linear BT.709 to linear BT.2020.
const TO_2020: [[f64; 3]; 3] = [
    [0.6274, 0.3293, 0.0433],
    [0.0691, 0.9195, 0.0114],
    [0.0164, 0.0880, 0.8956],
];
const LUMA_2020: [f64; 3] = [0.2627, 0.6780, 0.0593];

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// BT.2100, the inverse EOTF of PQ.
fn pq(nits: f64) -> f64 {
    let y = (nits / 10000.0).powf(0.1593017578125);
    ((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y)).powf(78.84375)
}

fn pq_nits(e: f64) -> f64 {
    let p = e.powf(1.0 / 78.84375);
    10000.0 * ((p - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * p)).powf(1.0 / 0.1593017578125)
}

/// BT.2100, the OETF of HLG.
fn hlg(scene: f64) -> f64 {
    if scene <= 1.0 / 12.0 {
        (3.0 * scene).sqrt()
    } else {
        0.17883277 * (12.0 * scene - 0.28466892).ln() + 0.55991073
    }
}

/// The R'G'B' signal of a patch.
fn signal(transfer: &str, (_, peak, share): (&str, f64, [f64; 3])) -> [f64; 3] {
    let light = TO_2020.map(|row| dot(row, share) * peak);
    if transfer == "smpte2084" {
        return light.map(pq);
    }
    // The way back through the OOTF of a 1000 cd/m² display, whose gamma is 1.2.
    let y = dot(LUMA_2020, light) / 1000.0;
    let back = if y > 0.0 { y.powf(-0.2 / 1.2) } else { 0.0 };
    light.map(|v| hlg(v / 1000.0 * back))
}

/// What a patch must be in BT.709 (0..=255): BT.2390's roll-off from 1000 cd/m² to white at 203, on its strongest channel,
/// so its colour stays what it is; then BT.1886's power for the screen.
pub fn wanted((_, peak, share): (&str, f64, [f64; 3])) -> [u8; 3] {
    let (top, white) = (pq(1000.0), pq(203.0) / pq(1000.0));
    let knee = 1.5 * white - 0.5;
    let e = pq(peak) / top;
    let rolled = if e < knee {
        peak
    } else {
        let t = (e - knee) / (1.0 - knee);
        let (t2, t3) = (t * t, t * t * t);
        let p = (2.0 * t3 - 3.0 * t2 + 1.0) * knee
            + (t3 - 2.0 * t2 + t) * (1.0 - knee)
            + (3.0 * t2 - 2.0 * t3) * white;
        pq_nits(p * top)
    };
    share.map(|s| (255.0 * (s * rolled / 203.0).powf(1.0 / 2.4)).round() as u8)
}

/// Half a second of [`PATCHES`] in 10 bits, lossless, tagged as `transfer` in BT.2020 (`None`: no tag at all).
pub async fn recording(dir: &Path, name: &str, transfer: &str, tagged: bool) -> PathBuf {
    let ten = |v: f64, scale: f64, zero: f64| ((v * scale + zero).round() as u16).to_le_bytes();
    let yuv: Vec<[[u8; 2]; 3]> = PATCHES
        .iter()
        .map(|p| {
            let s = signal(transfer, *p);
            let y = dot(LUMA_2020, s);
            [
                ten(y, 876.0, 64.0),
                ten((s[2] - y) / 1.8814, 896.0, 512.0),
                ten((s[0] - y) / 1.4746, 896.0, 512.0),
            ]
        })
        .collect();
    let mut frame = vec![];
    for (plane, half) in [(0, 1), (1, 2), (2, 2)] {
        for y in 0..H / half {
            for x in 0..W / half {
                let at = (y * half * ROWS / H) * COLS + x * half * COLS / W;
                frame.extend(yuv[at][plane]);
            }
        }
    }
    let raw = dir.join(format!("{name}.yuv"));
    std::fs::write(&raw, frame.repeat(15)).unwrap();
    let out = dir.join(format!("{name}.mkv"));
    let mut a: Vec<OsString> = "-y -v error -f rawvideo -pix_fmt yuv420p10le -s 160x90 -r 30 -i"
        .split(' ')
        .map(OsString::from)
        .collect();
    a.push(raw.into());
    let tags = if tagged {
        format!("range=tv:colorspace=bt2020nc:color_primaries=bt2020:color_trc={transfer}")
    } else {
        "range=unknown:colorspace=unknown:color_primaries=unknown:color_trc=unknown".into()
    };
    a.extend(["-vf", &format!("setparams={tags}"), "-c:v", "ffv1"].map(OsString::from));
    a.push(out.clone().into());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    out
}

/// The middle of every patch of a `W`×`H` RGB picture, the patches from last to first when `backwards` says so.
pub fn middles(rgb: &[u8]) -> Vec<[u8; 3]> {
    (0..COLS * ROWS)
        .map(|i| {
            let x = (i % COLS) * W / COLS + W / COLS / 2;
            let y = (i / COLS) * H / ROWS + H / ROWS / 2;
            let at = (y * W + x) * 3;
            [rgb[at], rgb[at + 1], rgb[at + 2]]
        })
        .collect()
}

/// Every patch of `rgb` (`W`×`H`) is what it must be, at most `limit` levels off; all that are not are named.
pub fn right(what: &str, rgb: &[u8], limit: u8) {
    let wrong: Vec<String> = middles(rgb)
        .iter()
        .zip(PATCHES)
        .filter_map(|(got, p)| {
            let want = wanted(p);
            let off = (0..3).map(|i| got[i].abs_diff(want[i])).max().unwrap();
            (off > limit).then(|| format!("{}: {got:?} for {want:?}", p.0))
        })
        .collect();
    assert!(wrong.is_empty(), "{what}: {wrong:#?}");
}
