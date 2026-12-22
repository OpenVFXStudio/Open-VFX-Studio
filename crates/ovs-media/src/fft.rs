//! A small Fourier transform, for what OVS measures in sound itself (a noise profile, beats).
use std::f32::consts::PI;

/// The transform of one length (a power of two), its tables worked out once.
pub struct Fft {
    n: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
    window: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        assert!(
            n.is_power_of_two() && n >= 2,
            "a transform length is a power of two"
        );
        let angle = |k: usize| 2.0 * PI * k as f32 / n as f32;
        Fft {
            n,
            cos: (0..n / 2).map(|k| angle(k).cos()).collect(),
            sin: (0..n / 2).map(|k| -angle(k).sin()).collect(),
            window: (0..n).map(|k| 0.5 - 0.5 * angle(k).cos()).collect(),
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }

    /// The power of bins `0..=n/2` of `x` (up to `n` samples) under a Hann window, scaled so that white noise of RMS
    /// `a` has `a²` in every bin on average.
    pub fn power(&mut self, x: &[f32], out: &mut Vec<f32>) {
        let n = self.n;
        for k in 0..n {
            self.re[k] = x.get(k).copied().unwrap_or(0.0) * self.window[k];
            self.im[k] = 0.0;
        }
        self.run();
        // The window's own power: the sum of its squares, 3n/8.
        let scale = 1.0 / (0.375 * n as f32);
        out.clear();
        out.extend(
            (0..=n / 2).map(|k| (self.re[k] * self.re[k] + self.im[k] * self.im[k]) * scale),
        );
    }

    fn run(&mut self) {
        let n = self.n;
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                self.re.swap(i, j);
                self.im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let (half, step) = (len / 2, n / len);
            for start in (0..n).step_by(len) {
                for k in 0..half {
                    let (c, s) = (self.cos[k * step], self.sin[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let x = self.re[b] * c - self.im[b] * s;
                    let y = self.re[b] * s + self.im[b] * c;
                    self.re[b] = self.re[a] - x;
                    self.im[b] = self.im[a] - y;
                    self.re[a] += x;
                    self.im[a] += y;
                }
            }
            len <<= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_in_its_bin_and_noise_in_all_of_them() {
        let n = 1024;
        let mut f = Fft::new(n);
        let mut p = vec![];
        let tone: Vec<f32> = (0..n)
            .map(|i| (2.0 * PI * 100.0 * i as f32 / n as f32).sin())
            .collect();
        f.power(&tone, &mut p);
        let top = (0..p.len()).max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap();
        assert_eq!(top, 100);
        assert!(p[110] < p[100] * 1e-6, "{} {}", p[110], p[100]);
        // White noise of RMS 0.1: 0.01 a bin on average.
        let mut rng = fastrand::Rng::with_seed(7);
        let mut sum = 0.0;
        for _ in 0..200 {
            let x: Vec<f32> = (0..n)
                .map(|_| (rng.f32() * 2.0 - 1.0) * 0.1 * 3f32.sqrt())
                .collect();
            f.power(&x, &mut p);
            sum += p[1..n / 2].iter().sum::<f32>() / (n / 2 - 1) as f32;
        }
        assert!((sum / 200.0 / 0.01 - 1.0).abs() < 0.03, "{}", sum / 200.0);
    }
}
