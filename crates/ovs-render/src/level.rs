//! The loudness of an export: one steady gain over the whole mix, so what is soft and what is loud in it stay as they
//! were mixed, and a limiter for the peaks which that gain lifts over the ceiling. (loudnorm alone did both before: when
//! the peaks left no room for a steady gain it moved the level along with the sound, by up to 7 dB between two parts
//! that were equally soft.) A child of `render_timeline`.
use std::io::Read;

use super::*;
use ovs_media::{Loudness, READ_LOUDNESS, read_loudness};

/// No peak of the export is over it, dBTP.
const CEILING: f64 = -1.0;
/// The limiter holds the samples this much lower: the peak of the wave can lie between them.
const SPARE: f64 = 0.1;
/// The most the limiter takes off but for moments, dB. With more it is heard at work, so the gain is smaller then, and
/// the export less loud than asked.
const MOST: f64 = 6.0;
/// The moments that count for nothing: this share of the sound, and at least so many seconds of it.
const MOMENTS: (f64, f64) = (0.01, 0.25);
/// A block whose peak is looked at, seconds.
const BLOCK: f64 = 0.02;
/// The loudness is met when it is this near, LU.
const NEAR: f64 = 0.2;

/// What the loudness of an export came to.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportLoudness {
    /// The one asked for, LUFS.
    pub target: f64,
    /// The one made, LUFS: under the target when the limiter would have had to work too hard for it.
    pub lufs: f64,
    /// dBTP.
    pub true_peak: f64,
}

/// A mix (`file`, 32-bit float WAV) whose loudness is set.
pub(super) struct Mix<'a> {
    pub ffmpeg: &'a Path,
    pub file: &'a Path,
    pub sample_rate: &'a str,
    pub seconds: f64,
    pub cancel: &'a CancellationToken,
    pub progress: &'a Prog,
}

impl Mix<'_> {
    /// The filters that bring the mix to `target` LUFS, and what they make of it. None: nothing is heard in it. The
    /// audio stage goes from half to three quarters meanwhile.
    pub async fn to(&self, target: f64) -> Result<Option<(String, ExportLoudness)>, RenderError> {
        let Some(mix) = self.measure("", (0.5, 0.1)).await? else {
            return Ok(None);
        };
        let made = |m: &Loudness, gain: f64| ExportLoudness {
            target,
            lufs: m.integrated + gain,
            true_peak: m.true_peak + gain,
        };
        let wanted = target - mix.integrated;
        if mix.true_peak + wanted <= CEILING {
            return Ok(Some((volume(wanted), made(&mix, wanted))));
        }
        let file = self.file.to_path_buf();
        let loud = blocking(move || loud_but_for_moments(&file)).await??;
        let most = CEILING + MOST - loud;
        let mut gain = wanted.min(most);
        // The limiter takes some of the loudness with the peaks; what is missing then is added.
        let mut round = 0;
        loop {
            let filters = self.limited(gain);
            let at = (0.6 + 0.05 * f64::from(round), 0.05);
            let Some(got) = self.measure(&format!("{filters},"), at).await? else {
                return Ok(None);
            };
            let missing = target - got.integrated;
            if missing <= NEAR || gain >= most || round == 2 {
                return Ok(Some((filters, made(&got, 0.0))));
            }
            gain = (gain + missing).min(most);
            round += 1;
        }
    }

    /// A gain, and the peaks held under the ceiling: at four times the samples, where the peaks between them show.
    fn limited(&self, gain: f64) -> String {
        let sr = self.sample_rate;
        let over = sr.parse::<u32>().unwrap_or(48000) * 4;
        format!(
            "{},aresample={over},alimiter=level=0:limit={:.6}:attack=5:release=80:latency=1,aresample={sr}",
            volume(gain),
            10f64.powf((CEILING - SPARE) / 20.0)
        )
    }

    /// The loudness and true peak after `filters` (each with its comma). None: nothing is heard.
    async fn measure(
        &self,
        filters: &str,
        (from, share): (f64, f64),
    ) -> Result<Option<Loudness>, RenderError> {
        let read = format!("{filters}{READ_LOUDNESS}");
        let mut args: Vec<OsString> = vec![os("-hide_banner"), os("-i"), self.file.into()];
        args.extend(["-af", &read, "-f", "null", "-"].map(os));
        let p = self.progress.clone();
        let opts = RunOpts {
            on_progress: Some(Box::new(move |f: f64| {
                p.emit(from + f * share, RenderStage::Audio)
            })),
            duration_sec: Some(self.seconds),
            cancel: Some(self.cancel.clone()),
            ..Default::default()
        };
        let heard = read_loudness(&run(self.ffmpeg, &args, opts).await?.stderr);
        // Under the gate of the measurement there is nothing to hear.
        Ok(heard.filter(|l| l.integrated > -70.0))
    }
}

fn volume(gain: f64) -> String {
    format!("volume={gain:.3}dB")
}

/// The peak level (dBFS) that the sound of the float WAV `file` reaches but for [`MOMENTS`]. Blocking.
fn loud_but_for_moments(file: &Path) -> std::io::Result<f64> {
    let mut r = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(file)?);
    let bad = |what: &str| std::io::Error::other(format!("{}: {what}", file.display()));
    let mut head = [0u8; 12];
    r.read_exact(&mut head)?;
    let (mut channels, mut rate) = (0usize, 0u32);
    // The parts before the sound: its shape is in one of them.
    loop {
        let mut part = [0u8; 8];
        r.read_exact(&mut part)?;
        let size = u32::from_le_bytes([part[4], part[5], part[6], part[7]]);
        if &part[..4] == b"data" {
            break;
        }
        let mut body = vec![0u8; size.min(1 << 20).next_multiple_of(2) as usize];
        r.read_exact(&mut body)?;
        if &part[..4] == b"fmt " && body.len() >= 16 {
            channels = u16::from_le_bytes([body[2], body[3]]).into();
            rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
        }
    }
    if channels == 0 || rate == 0 {
        return Err(bad("no format"));
    }
    let block = (f64::from(rate) * BLOCK).round() as usize * channels * 4;
    let mut peaks = Vec::new();
    let mut buf = Vec::with_capacity(block);
    loop {
        buf.clear();
        (&mut r).take(block as u64).read_to_end(&mut buf)?;
        if buf.is_empty() {
            break;
        }
        let samples = buf.as_chunks::<4>().0.iter();
        peaks.push(samples.fold(0f32, |most, s| most.max(f32::from_le_bytes(*s).abs())));
    }
    if peaks.is_empty() {
        return Err(bad("no sound"));
    }
    let moments = (peaks.len() as f64 * MOMENTS.0).max(MOMENTS.1 / BLOCK) as usize;
    let nth = moments.min(peaks.len() - 1);
    let (_, peak, _) = peaks.select_nth_unstable_by(nth, |a, b| b.total_cmp(a));
    Ok(20.0 * f64::from(peak.max(1e-6)).log10())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A float WAV of one channel at 1000 Hz, with a part before its format as ffmpeg's RF64 files have.
    fn wav(samples: &[f32]) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEJUNK\x04\0\0\0\0\0\0\0fmt \x10\0\0\0".to_vec();
        w.extend([3, 0, 1, 0, 0xe8, 3, 0, 0, 0xa0, 0x0f, 0, 0, 4, 0, 32, 0]);
        w.extend(b"data\xff\xff\xff\xff");
        w.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        w
    }

    #[test]
    fn a_moment_is_not_how_loud_a_sound_is() {
        let dir = std::env::temp_dir().join(format!("ovs level {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let level = |name: &str, samples: &[f32]| {
            let f = dir.join(name);
            std::fs::write(&f, wav(samples)).unwrap();
            loud_but_for_moments(&f).unwrap()
        };
        // Four seconds at a tenth, 0.1 s of it at full.
        let mut s = vec![0.1f32; 4000];
        s[1000..1100].fill(-1.0);
        assert!((level("a.wav", &s) + 20.0).abs() < 0.01);
        // Half a second at full is no moment.
        s[1000..1500].fill(-1.0);
        assert!(level("b.wav", &s).abs() < 0.01);
        assert!((level("짧은.wav", &[0.5; 30]) + 6.02).abs() < 0.01);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
