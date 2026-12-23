//! HDR recordings (HLG and PQ in BT.2020, what phones make) as BT.709: OVS's own curve and gamut, written from the
//! public texts (BT.2100 for the two signals, BT.2390 for the roll-off, BT.2087 for the colour spaces, BT.1886 for the
//! screen) as a table that ffmpeg's `lut3d` applies to the R'G'B' signal in 16 bits.
//!
//! What goes where: paper in the scene (203 cd/m²) lands at 230 of 255, a little under white, and up to 1000 cd/m² rolls
//! off above it; everything under about 90 cd/m² keeps its light, 203 cd/m² being the screen's white. The strongest of R, G
//! and B is rolled off and the other two follow in step, so no colour turns into another on its way to white. A colour
//! that BT.709 does not hold goes straight towards the grey of its own brightness until it is held.
use crate::Result;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// The HDR signal a file says it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdr {
    /// Hybrid log-gamma (`arib-std-b67`), which phones record.
    Hlg,
    /// The perceptual quantizer (`smpte2084`), of HDR10.
    Pq,
}

/// The light of white in the picture made, and the brightest that still differs from it (cd/m²).
const WHITE: f64 = 203.0;
const PEAK: f64 = 1000.0;

/// Points along each side of the table. With 33 vivid colours are 0.9 levels off on average in PQ, with 65 0.3. ffmpeg reads
/// the larger table in about 0.2 s, once for each input.
const POINTS: usize = 65;

type Rgb = [f64; 3];
type Matrix = [[f64; 3]; 3];

fn dot(a: &Rgb, b: &Rgb) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// PQ's constants, as the fractions BT.2100 gives.
const M1: f64 = 2610.0 / 16384.0;
const M2: f64 = 2523.0 / 4096.0 * 128.0;
const C1: f64 = 3424.0 / 4096.0;
const C2: f64 = 2413.0 / 4096.0 * 32.0;
const C3: f64 = 2392.0 / 4096.0 * 32.0;

/// PQ's signal of a light in cd/m².
fn pq(light: f64) -> f64 {
    let y = (light.max(0.0) / 10_000.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

/// The light, in cd/m², of a PQ signal.
fn pq_light(signal: f64) -> f64 {
    let p = signal.max(0.0).powf(1.0 / M2);
    10_000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// The scene's light (0..=1) of an HLG signal.
fn hlg_scene(signal: f64) -> f64 {
    const A: f64 = 0.178_832_77;
    const B: f64 = 1.0 - 4.0 * A;
    if signal <= 0.5 {
        signal * signal / 3.0
    } else {
        let c = 0.5 - A * (4.0 * A).ln();
        (((signal - c) / A).exp() + B) / 12.0
    }
}

/// A colour space's linear R, G, B to XYZ, from the chromaticities of its primaries and D65.
fn to_xyz(primaries: [[f64; 2]; 3]) -> Matrix {
    let xyz = |[x, y]: [f64; 2]| [x / y, 1.0, (1.0 - x - y) / y];
    let p = primaries.map(xyz);
    let columns: Matrix = [0, 1, 2].map(|row| [0, 1, 2].map(|c| p[c][row]));
    let white = xyz([0.3127, 0.3290]);
    let gain = inverse(&columns).map(|row| dot(&row, &white));
    columns.map(|row| [0, 1, 2].map(|c| row[c] * gain[c]))
}

fn inverse(m: &Matrix) -> Matrix {
    let minor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let whole: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| minor(c, r) / whole))
}

struct Convert {
    /// The share of each of BT.2020's and of BT.709's channels in the brightness.
    luma: Rgb,
    luma_709: Rgb,
    to_709: Matrix,
    /// White as a share of the peak, and where the roll-off starts, both in PQ.
    white: f64,
    knee: f64,
}

impl Convert {
    fn new() -> Self {
        let wide = to_xyz([[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]]);
        let narrow = to_xyz([[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]]);
        let back = inverse(&narrow);
        let column = |c: usize| [wide[0][c], wide[1][c], wide[2][c]];
        let white = pq(WHITE) / pq(PEAK);
        Convert {
            luma: wide[1],
            luma_709: narrow[1],
            to_709: back.map(|row| [0, 1, 2].map(|c| dot(&row, &column(c)))),
            white,
            knee: 1.5 * white - 0.5,
        }
    }

    /// BT.2390's roll-off: a light of 0..=[`PEAK`] into 0..=[`WHITE`], untouched under the knee.
    fn roll_off(&self, light: f64) -> f64 {
        let top = pq(PEAK);
        let e = pq(light) / top;
        if e < self.knee {
            return light;
        }
        if e >= 1.0 {
            return WHITE;
        }
        let k = self.knee;
        let t = (e - k) / (1.0 - k);
        let (t2, t3) = (t * t, t * t * t);
        let curve = (2.0 * t3 - 3.0 * t2 + 1.0) * k
            + (t3 - 2.0 * t2 + t) * (1.0 - k)
            + (3.0 * t2 - 2.0 * t3) * self.white;
        pq_light(curve * top)
    }

    /// The BT.709 picture (0..=1, for the screen's power of 2.4) of an HDR signal.
    fn sdr(&self, hdr: Hdr, signal: Rgb) -> Rgb {
        let light = match hdr {
            Hdr::Pq => signal.map(pq_light),
            // The OOTF of a 1000 cd/m² screen.
            Hdr::Hlg => {
                let scene = signal.map(hlg_scene);
                let gain = PEAK * dot(&self.luma, &scene).powf(0.2);
                scene.map(|v| v * gain)
            }
        };
        if signal[0] == signal[1] && signal[1] == signal[2] {
            // Not through the matrices: a grey is one number in all three.
            return [(self.roll_off(light[0]) / WHITE).powf(1.0 / 2.4); 3];
        }
        let mut c = self.to_709.map(|row| dot(&row, &light));
        let grey = dot(&self.luma_709, &c);
        let lowest = c[0].min(c[1]).min(c[2]);
        if lowest < 0.0 {
            let keep = grey / (grey - lowest);
            c = c.map(|v| grey + (v - grey) * keep);
        }
        let strongest = c[0].max(c[1]).max(c[2]);
        if strongest <= 0.0 {
            return [0.0; 3];
        }
        let gain = self.roll_off(strongest) / strongest / WHITE;
        c.map(|v| (v * gain).clamp(0.0, 1.0).powf(1.0 / 2.4))
    }
}

/// The table as a .cube file's text, red fastest.
fn cube(hdr: Hdr) -> String {
    use std::fmt::Write;
    let convert = Convert::new();
    let at = |i: usize| i as f64 / (POINTS - 1) as f64;
    let mut text = format!("LUT_3D_SIZE {POINTS}\n");
    text.reserve(POINTS.pow(3) * 24);
    for b in 0..POINTS {
        for g in 0..POINTS {
            for r in 0..POINTS {
                let [r, g, b] = convert.sdr(hdr, [at(r), at(g), at(b)]);
                let _ = writeln!(text, "{r:.5} {g:.5} {b:.5}");
            }
        }
    }
    text
}

/// The table's file, made when it is not there. In the system's temporary folder: it is made again in no time. Named by
/// what it holds, as a filter with another table has to be another filter (the caches of rendered pieces go by the text).
pub(crate) fn table(hdr: Hdr) -> Result<PathBuf> {
    static MADE: [OnceLock<(String, PathBuf)>; 2] = [const { OnceLock::new() }; 2];
    let mut first = false;
    let (text, file) = MADE[hdr as usize].get_or_init(|| {
        first = true;
        let text = cube(hdr);
        // FNV-1a: the same name in every version of OVS that makes the same table.
        let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        let name = format!("{}-{hash:016x}.cube", format!("{hdr:?}").to_lowercase());
        (text, std::env::temp_dir().join("ovs-hdr").join(name))
    });
    // Looked into once per run of OVS: anyone may have written to that folder.
    let there = if first {
        std::fs::read(file).is_ok_and(|b| b == text.as_bytes())
    } else {
        file.is_file()
    };
    if !there {
        put(file, text)?;
    } else if first && let Ok(f) = std::fs::OpenOptions::new().write(true).open(file) {
        // Used now, so whoever clears old temporary files leaves it.
        let _ = f.set_modified(SystemTime::now());
    }
    Ok(file.clone())
}

/// Writes the table. Several parts of a render, and two OVS at once, may want it in the same moment: on Windows a file that
/// is being read cannot be replaced, and need not be when it says the same.
fn put(file: &Path, text: &str) -> Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let there = || std::fs::read(file).is_ok_and(|b| b == text.as_bytes());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    if there() {
        return Ok(());
    }
    match ovs_disk::write_whole(file, text) {
        Err(e) if !there() => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_table_that_is_being_read_need_not_be_written_again() {
        let tmp = crate::TempDir::new_in(&std::env::temp_dir(), "hdr 표")
            .await
            .unwrap();
        let (file, text) = (tmp.path().join("pq.cube"), cube(Hdr::Pq));
        put(&file, &text).unwrap();
        // As ffmpeg has it open: others may read and write it, not replace it.
        let mut how = std::fs::OpenOptions::new();
        how.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut how, 3);
        let read = how.open(&file).unwrap();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| put(&file, &text).unwrap());
            }
        });
        drop(read);
        // Another text there is replaced.
        std::fs::write(&file, "somebody's").unwrap();
        put(&file, &text).unwrap();
        assert!(std::fs::read(&file).unwrap() == text.as_bytes());
    }

    #[test]
    fn the_matrix_is_the_one_of_bt2087() {
        // BT.2087-0, 709 to 2020, turned round; the text gives four digits.
        let there = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        let back = Convert::new().to_709;
        for (r, row) in back.iter().enumerate() {
            for c in [0, 1, 2] {
                let one = dot(row, &there.map(|t| t[c]));
                assert!(
                    (one - f64::from(u8::from(r == c))).abs() < 3e-4,
                    "{r} {c}: {one}"
                );
            }
        }
    }

    #[test]
    fn a_strong_colour_keeps_its_kind_all_the_way_up() {
        // BT.2020's own green, outside BT.709, from dim to the brightest: green stays far ahead, and it never gets darker.
        let c = Convert::new();
        for hdr in [Hdr::Hlg, Hdr::Pq] {
            let mut before = 0.0;
            for i in 1..=100 {
                let [r, g, b] = c.sdr(hdr, [0.0, f64::from(i) / 100.0, 0.0]);
                assert!(g >= before && g > r && g > b, "{hdr:?} {i}: {r} {g} {b}");
                before = g;
            }
            assert!(before > 0.99);
        }
    }
}
