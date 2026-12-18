//! How much work each part of a timeline render is, so the render's progress (and the job's time estimate) follows
//! the time it takes rather than fixed shares per stage. A scene-heavy render spends most of its time drawing scenes in
//! the browser; a render without scenes spends it encoding video.
//!
//! The costs are seconds on the PC they were measured on (16 threads, 1080p, ARCHITECTURE.md (Open-VFX-Studio-dev) "Render progress");
//! only their ratios matter, since the estimate scales them by the rate the render actually goes.
use crate::render_timeline::{Progress, RenderStage};

/// Each scene of the plan, bundled and checked against the scene cache before any is drawn.
pub const SCENE_BUNDLE_SEC: f64 = 0.03;
/// Each scene to draw: opening its pages and loading it, before its first frame.
pub const SCENE_START_SEC: f64 = 1.5;
/// Each frame of a scene drawn in the browser and encoded to ProRes.
pub const SCENE_FRAME_SEC: f64 = 0.034;
/// Each frame of a reversed intermediate (clip speed): its one-second pieces read, reversed and encoded (NVENC, 1080p:
/// 0.011 s a frame, about four times a plain encode).
pub const SPEED_FRAME_SEC: f64 = 0.011;
/// Each timeline frame of a speed sound (a clip with speed's sound, made through its time map, in a release build: 60 s
/// of timeline). A constant speed, forward or back, is decoded and streamed through one ffmpeg pass (0.00012 s a
/// frame); a ramp is stretched in pieces and joined (0.00086 s a frame, 1x to 0.5x and 2x to 0.25x alike).
pub const SPEED_SOUND_FRAME_SEC: f64 = 0.00012;
pub const SPEED_RAMP_SOUND_FRAME_SEC: f64 = 0.00086;
/// Each span of a clip with page effects (stage 3) that is not in the effect cache: its decoder and encoder starting,
/// and its pages loading when its chain has none open yet.
pub const EFFECT_START_SEC: f64 = 0.5;
/// Each frame through one effect page at 1080p (Task 7's measured rate: 13.0 frames a second, identity shader, one page
/// in one browser on the GPU, release). [`effect_frame_sec`] scales it by the pages and the frame size.
pub const EFFECT_FRAME_SEC: f64 = 1.0 / 13.0;
/// Frames a second through effect pages (pages, rate), measured at 1080p and at 4K (Task 7; `effect_pages_for`).
const EFFECT_FPS_1080: [(f64, f64); 4] = [(1.0, 13.0), (2.0, 25.0), (4.0, 39.2), (6.0, 44.0)];
const EFFECT_FPS_4K: [(f64, f64); 4] = [(1.0, 3.6), (2.0, 6.6), (4.0, 9.4), (6.0, 10.8)];
/// Each frame of a video chunk (compose + H.264).
pub const VIDEO_FRAME_SEC: f64 = 0.003;
/// More for each frame of a chunk that composes a scene (decoding its ProRes 4444).
pub const VIDEO_SCENE_FRAME_SEC: f64 = 0.002;
/// The audio stage: slices, join and the two loudness passes, over the whole sequence.
pub const AUDIO_START_SEC: f64 = 0.5;
pub const AUDIO_FRAME_SEC: f64 = 0.0015;
/// Concat + mux.
pub const MUX_SEC: f64 = 0.2;

/// The rate at `pages` pages (1 to 6, linear between the measured counts) in one of the tables above.
fn rate_at(table: &[(f64, f64); 4], pages: f64) -> f64 {
    let p = pages.clamp(1.0, 6.0);
    for w in table.windows(2) {
        let ((p0, r0), (p1, r1)) = (w[0], w[1]);
        if p <= p1 {
            return r0 + (r1 - r0) * (p - p0) / (p1 - p0);
        }
    }
    table[3].1
}

/// Seconds a frame of a render's effect spans takes with `pages` pages drawing `w`×`h` frames: the measured 1080p rate
/// (as [`EFFECT_FRAME_SEC`] for one page), towards the 4K one with the pixels (4K is four times 1080p), and in
/// proportion below 1080p (never under a quarter of it).
pub fn effect_frame_sec(pages: u32, w: u32, h: u32) -> f64 {
    let pages = f64::from(pages.max(1));
    let at_1080 = 1.0 / rate_at(&EFFECT_FPS_1080, pages);
    let at_4k = 1.0 / rate_at(&EFFECT_FPS_4K, pages);
    let r = f64::from(w.max(1)) * f64::from(h.max(1)) / (1920.0 * 1080.0);
    if r <= 1.0 {
        at_1080 * r.max(0.25)
    } else {
        at_1080 + (at_4k - at_1080) * (r - 1.0) / 3.0
    }
}

/// One speed sound: its clip's timeline frames, and whether its speed is keyed (made in pieces, not one pass).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SoundWork {
    pub frames: u64,
    pub ramp: bool,
}

/// One video chunk: its frames, and how many frames of scene layers it composes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChunkWork {
    pub frames: u64,
    pub scene_frames: u64,
}

/// The work of one render, as counted from its plan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderWork {
    /// Frames of each scene of the plan, in order. A scene the cache holds is taken out with [`Meter::skip_scene`]
    /// once it is known.
    pub scene_frames: Vec<u64>,
    /// Frames of each reversed intermediate the render makes (speed media), in order; one in the cache is taken out
    /// with [`Meter::skip_speed`].
    pub speed_frames: Vec<u64>,
    /// Each speed sound the render makes, in order; in the speed stage they come after the reversed intermediates
    /// (sound `j` is speed media `speed_frames.len() + j` of [`Meter::speed`] and [`Meter::skip_speed`]).
    pub sounds: Vec<SoundWork>,
    /// Frames of each span of a clip with page effects the render asks for (stage 3), in order; one in the effect cache
    /// is taken out with [`Meter::skip_effect`].
    pub effect_frames: Vec<u64>,
    /// The effect pages the render draws with at once, and the frame they draw (the project size): how long a frame
    /// takes ([`effect_frame_sec`]).
    pub effect_pages: u32,
    pub effect_size: (u32, u32),
    pub chunks: Vec<ChunkWork>,
    /// The sequence's length (the audio covers all of it).
    pub total_frames: u64,
}

fn scene_cost(frames: u64) -> f64 {
    SCENE_START_SEC + SCENE_FRAME_SEC * frames as f64
}

fn chunk_cost(c: ChunkWork) -> f64 {
    VIDEO_FRAME_SEC * c.frames as f64 + VIDEO_SCENE_FRAME_SEC * c.scene_frames as f64
}

impl RenderWork {
    /// The expected seconds of each stage (scenes, speed media, effects, video, audio, mux), with every scene still to
    /// draw.
    pub fn stage_secs(&self) -> [f64; 6] {
        Meter::new(self.clone()).stage_secs()
    }

    /// Each stage's share of the whole render (sums to 1).
    pub fn shares(&self) -> [f64; 6] {
        let s = self.stage_secs();
        let total: f64 = s.iter().sum();
        s.map(|x| x / total)
    }
}

/// Turns stage progress into the whole render's progress, by work. A scene the cache holds
/// ([`Meter::skip_scene`]) or a chunk finished by an earlier render ([`Meter::skip_chunk`]) leaves the whole, so
/// progress only ever goes forward.
#[derive(Debug, Clone)]
pub struct Meter {
    work: RenderWork,
    scene_skipped: Vec<bool>,
    speed_skipped: Vec<bool>,
    effect_skipped: Vec<bool>,
    /// Each effect span's done fraction, as last reported.
    effect_done: Vec<f64>,
    chunk_skipped: Vec<bool>,
}

impl Meter {
    pub fn new(work: RenderWork) -> Self {
        Meter {
            scene_skipped: vec![false; work.scene_frames.len()],
            speed_skipped: vec![false; work.speed_frames.len() + work.sounds.len()],
            effect_skipped: vec![false; work.effect_frames.len()],
            effect_done: vec![0.0; work.effect_frames.len()],
            chunk_skipped: vec![false; work.chunks.len()],
            work,
        }
    }

    fn scene_at(&self, k: usize) -> f64 {
        match (self.work.scene_frames.get(k), self.scene_skipped.get(k)) {
            (Some(&f), Some(false)) => scene_cost(f),
            _ => 0.0,
        }
    }

    fn speed_at(&self, k: usize) -> f64 {
        if self.speed_skipped.get(k) != Some(&false) {
            return 0.0;
        }
        let n = self.work.speed_frames.len();
        match self.work.speed_frames.get(k) {
            Some(&f) => SPEED_FRAME_SEC * f as f64,
            None => self.work.sounds.get(k - n).map_or(0.0, |s| {
                let per = if s.ramp {
                    SPEED_RAMP_SOUND_FRAME_SEC
                } else {
                    SPEED_SOUND_FRAME_SEC
                };
                per * s.frames as f64
            }),
        }
    }

    fn effect_at(&self, k: usize) -> f64 {
        match (self.work.effect_frames.get(k), self.effect_skipped.get(k)) {
            (Some(&f), Some(false)) => {
                let (w, h) = self.work.effect_size;
                EFFECT_START_SEC + effect_frame_sec(self.work.effect_pages, w, h) * f as f64
            }
            _ => 0.0,
        }
    }

    fn chunk_at(&self, i: usize) -> f64 {
        match (self.work.chunks.get(i), self.chunk_skipped.get(i)) {
            (Some(&c), Some(false)) => chunk_cost(c),
            _ => 0.0,
        }
    }

    fn bundles(&self) -> f64 {
        SCENE_BUNDLE_SEC * self.work.scene_frames.len() as f64
    }

    /// The expected seconds of each stage still counted: scenes (bundling + drawing), speed media, effects, video,
    /// audio, mux.
    pub fn stage_secs(&self) -> [f64; 6] {
        [
            self.bundles()
                + (0..self.work.scene_frames.len())
                    .map(|k| self.scene_at(k))
                    .sum::<f64>(),
            (0..self.speed_skipped.len())
                .map(|k| self.speed_at(k))
                .sum(),
            (0..self.effect_skipped.len())
                .map(|k| self.effect_at(k))
                .sum(),
            (0..self.work.chunks.len()).map(|i| self.chunk_at(i)).sum(),
            AUDIO_START_SEC + AUDIO_FRAME_SEC * self.work.total_frames as f64,
            MUX_SEC,
        ]
    }

    /// `done` seconds of work as (the stage's fraction, the whole render's fraction); `stage_before` is the work of
    /// the stages before `stage`.
    fn at(&self, stage: usize, stage_before: f64, done: f64) -> (f64, f64) {
        let s = self.stage_secs();
        let total: f64 = s.iter().sum();
        let frac = if s[stage] > 0.0 {
            ((done - stage_before) / s[stage]).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let overall = if total > 0.0 {
            (done / total).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (frac, overall)
    }

    /// `n` scenes bundled.
    pub fn bundled(&self, n: usize) -> Progress {
        let (frac, overall) = self.at(0, 0.0, SCENE_BUNDLE_SEC * n as f64);
        Progress {
            stage: RenderStage::Scenes,
            frac,
            overall,
        }
    }

    /// Scene `k` (of [`RenderWork::scene_frames`]) at `frac` of its frames.
    pub fn scene(&self, k: usize, frac: f64) -> Progress {
        let before = self.bundles() + (0..k).map(|j| self.scene_at(j)).sum::<f64>();
        // Its pages are open and loaded by the time its first frame is in.
        let now = match (self.work.scene_frames.get(k), self.scene_skipped.get(k)) {
            (Some(&f), Some(false)) if frac > 0.0 => {
                SCENE_START_SEC + SCENE_FRAME_SEC * f as f64 * frac.min(1.0)
            }
            _ => 0.0,
        };
        let (frac, overall) = self.at(0, 0.0, before + now);
        Progress {
            stage: RenderStage::Scenes,
            frac,
            overall,
        }
    }

    /// Speed media `k` (a reversed intermediate of [`RenderWork::speed_frames`], then a sound of
    /// [`RenderWork::sounds`]) at `frac` of its work.
    pub fn speed(&self, k: usize, frac: f64) -> Progress {
        let before_stage = self.stage_secs()[0];
        let before = before_stage + (0..k).map(|j| self.speed_at(j)).sum::<f64>();
        let (frac, overall) = self.at(
            1,
            before_stage,
            before + self.speed_at(k) * frac.clamp(0.0, 1.0),
        );
        Progress {
            stage: RenderStage::Speed,
            frac,
            overall,
        }
    }

    /// Effect span `k` (of [`RenderWork::effect_frames`]) at `frac` of its frames.
    ///
    /// Spans draw several at once and finish in any order: each one's done fraction is kept, and the stage's progress
    /// is the work of every span times its fraction, so the bar never goes back when another span reports.
    pub fn effect(&mut self, k: usize, frac: f64) -> Progress {
        if let Some(d) = self.effect_done.get_mut(k) {
            *d = d.max(frac.clamp(0.0, 1.0));
        }
        let s = self.stage_secs();
        let before_stage = s[0] + s[1];
        let done: f64 = (0..self.effect_done.len())
            .map(|j| self.effect_at(j) * self.effect_done[j])
            .sum();
        let (frac, overall) = self.at(2, before_stage, before_stage + done);
        Progress {
            stage: RenderStage::Effects,
            frac,
            overall,
        }
    }

    /// The start (`frac` 0) or end (1) of a stage, or a point inside one measured as a whole (audio).
    pub fn stage(&self, stage: RenderStage, frac: f64) -> Progress {
        let s = self.stage_secs();
        let i = match stage {
            RenderStage::Scenes => 0,
            RenderStage::Speed => 1,
            RenderStage::Effects => 2,
            RenderStage::Video => 3,
            RenderStage::Audio => 4,
            RenderStage::Mux => 5,
        };
        let before: f64 = s[..i].iter().sum();
        let (_, overall) = self.at(i, before, before + s[i] * frac.clamp(0.0, 1.0));
        Progress {
            stage,
            frac,
            overall,
        }
    }

    /// Chunk `i` at `frac`; `stage_frac` is the video stage's own fraction (what the render reported before).
    pub fn chunk(&self, i: usize, frac: f64, stage_frac: f64) -> Progress {
        let s = self.stage_secs();
        let before_stage = s[0] + s[1] + s[2];
        let before = before_stage + (0..i).map(|j| self.chunk_at(j)).sum::<f64>();
        let (_, overall) = self.at(
            3,
            before_stage,
            before + self.chunk_at(i) * frac.clamp(0.0, 1.0),
        );
        Progress {
            stage: RenderStage::Video,
            frac: stage_frac,
            overall,
        }
    }

    /// Scene `k` is in the cache: drawing it is no work.
    pub fn skip_scene(&mut self, k: usize) {
        if let Some(s) = self.scene_skipped.get_mut(k) {
            *s = true;
        }
    }

    /// Speed media `k` (as [`Meter::speed`]) is in the cache: making it is no work.
    pub fn skip_speed(&mut self, k: usize) {
        if let Some(s) = self.speed_skipped.get_mut(k) {
            *s = true;
        }
    }

    /// Effect span `k` is in the effect cache: drawing it is no work.
    pub fn skip_effect(&mut self, k: usize) {
        if let Some(s) = self.effect_skipped.get_mut(k) {
            *s = true;
        }
    }

    /// Chunk `i` was already rendered: it no longer counts.
    pub fn skip_chunk(&mut self, i: usize) {
        if let Some(s) = self.chunk_skipped.get_mut(i) {
            *s = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The "Meme Rush MV" render that said 15 minutes and took under 2: 21 scenes (1664 frames) over 1906 frames.
    fn scene_heavy() -> RenderWork {
        let mut scene_frames = vec![
            360, 43, 39, 38, 40, 25, 137, 40, 38, 42, 44, 59, 147, 54, 73, 31, 31, 25, 96,
        ];
        scene_frames.extend([146, 156]);
        RenderWork {
            scene_frames,
            speed_frames: vec![],
            sounds: vec![],
            chunks: vec![
                ChunkWork {
                    frames: 1800,
                    scene_frames: 1560,
                },
                ChunkWork {
                    frames: 106,
                    scene_frames: 104,
                },
            ],
            total_frames: 1906,
            ..Default::default()
        }
    }

    #[test]
    fn a_scene_heavy_render_gives_the_scenes_most_of_the_bar() {
        let sh = scene_heavy().shares();
        // Measured: scenes 89.5 s of 101 s.
        assert!(sh[0] > 0.8, "scenes share {}", sh[0]);
        assert!((sh.iter().sum::<f64>() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_render_without_scenes_gives_the_video_most_of_the_bar() {
        let w = RenderWork {
            scene_frames: vec![],
            speed_frames: vec![],
            sounds: vec![],
            chunks: vec![ChunkWork {
                frames: 1862,
                scene_frames: 0,
            }],
            total_frames: 1862,
            ..Default::default()
        };
        let sh = w.shares();
        assert_eq!((sh[0], sh[1], sh[2]), (0.0, 0.0, 0.0));
        // Measured: video 5.2 s, audio 2.9 s, mux 0.2 s.
        assert!(sh[3] > 0.5 && sh[4] > 0.25 && sh[5] < 0.05, "{sh:?}");
    }

    #[test]
    fn progress_follows_the_work_and_only_goes_forward() {
        let mut m = Meter::new(scene_heavy());
        let mut seen = vec![m.stage(RenderStage::Scenes, 0.0)];
        for k in 0..21 {
            seen.extend([m.scene(k, 0.0), m.scene(k, 0.5), m.scene(k, 1.0)]);
        }
        seen.push(m.stage(RenderStage::Scenes, 1.0));
        let after_scenes = seen.last().unwrap().overall;
        seen.extend([
            m.stage(RenderStage::Video, 0.0),
            m.chunk(0, 0.5, 0.25),
            m.chunk(0, 1.0, 0.5),
        ]);
        m.skip_chunk(1);
        seen.extend([
            m.chunk(1, 1.0, 1.0),
            m.stage(RenderStage::Audio, 0.0),
            m.stage(RenderStage::Audio, 1.0),
            m.stage(RenderStage::Mux, 0.0),
            m.stage(RenderStage::Mux, 1.0),
        ]);
        for w in seen.windows(2) {
            assert!(
                w[1].overall + 1e-12 >= w[0].overall,
                "{:?} after {:?}",
                w[1],
                w[0]
            );
        }
        assert!((after_scenes - scene_heavy().shares()[0]).abs() < 1e-9);
        assert!((seen.last().unwrap().overall - 1.0).abs() < 1e-9);
        // The first scene (360 frames of 1664, plus its start) is about an eighth of the render.
        let first = seen[3].overall;
        assert!(first > 0.12 && first < 0.16, "{first}");
    }

    #[test]
    fn bundling_moves_the_bar_and_cached_scenes_leave_the_whole() {
        let mut m = Meter::new(scene_heavy());
        let mut seen: Vec<Progress> = (0..=21).map(|n| m.bundled(n)).collect();
        assert!(seen[21].overall > seen[0].overall, "bundling moves the bar");
        // Every scene but the first is in the cache.
        for k in 1..21 {
            m.skip_scene(k);
        }
        seen.extend([m.bundled(21), m.scene(0, 0.5), m.scene(0, 1.0)]);
        let first_done = m.scene(0, 1.0).overall;
        for k in 1..21 {
            seen.push(m.scene(k, 1.0));
        }
        seen.push(m.stage(RenderStage::Scenes, 1.0));
        for w in seen.windows(2) {
            assert!(
                w[1].overall + 1e-12 >= w[0].overall,
                "{:?} after {:?}",
                w[1],
                w[0]
            );
        }
        // The cached scenes are no work: the stage ends where the one drawn scene ends.
        assert!((seen.last().unwrap().overall - first_done).abs() < 1e-12);
        assert_eq!(seen.last().unwrap().frac, 1.0);
        // One 360-frame scene against the video and audio of 1906 frames: still most of the render.
        assert!(first_done > 0.5, "{first_done}");
    }

    #[test]
    fn reversing_moves_the_bar_between_the_scenes_and_the_video() {
        let mut m = Meter::new(RenderWork {
            scene_frames: vec![30],
            // A 60-second reversed clip and its mask, and one already in the cache.
            speed_frames: vec![1800, 1800, 900],
            sounds: vec![],
            chunks: vec![ChunkWork {
                frames: 1800,
                scene_frames: 0,
            }],
            total_frames: 1800,
            ..Default::default()
        });
        m.skip_speed(2);
        let mut seen = vec![
            m.stage(RenderStage::Scenes, 1.0),
            m.stage(RenderStage::Speed, 0.0),
        ];
        for k in 0..3 {
            seen.extend((0..=4).map(|q| m.speed(k, q as f64 / 4.0)));
        }
        seen.extend([
            m.stage(RenderStage::Speed, 1.0),
            m.stage(RenderStage::Video, 0.0),
            m.chunk(0, 0.5, 0.5),
        ]);
        for w in seen.windows(2) {
            assert!(
                w[1].overall + 1e-12 >= w[0].overall,
                "{:?} after {:?}",
                w[1],
                w[0]
            );
        }
        // Each quarter of a reverse moves the bar, and the stage's own fraction with it.
        let (a, b) = (m.speed(0, 0.25), m.speed(0, 0.5));
        assert!(b.overall > a.overall && b.frac > a.frac, "{a:?} {b:?}");
        assert_eq!(a.stage, RenderStage::Speed);
        // The cached one is no work; the two reverses are most of this render (about 40 s against 5 s of video).
        assert_eq!(m.speed(2, 0.0).overall, m.speed(2, 1.0).overall);
        assert!(m.stage(RenderStage::Speed, 1.0).overall > 0.7);
        assert!((m.speed(1, 1.0).overall - m.stage(RenderStage::Speed, 1.0).overall).abs() < 1e-12);
    }

    #[test]
    fn a_render_with_nothing_left_to_do_is_whole() {
        let mut m = Meter::new(RenderWork {
            scene_frames: vec![],
            speed_frames: vec![],
            sounds: vec![],
            chunks: vec![ChunkWork {
                frames: 30,
                scene_frames: 0,
            }],
            total_frames: 30,
            ..Default::default()
        });
        m.skip_chunk(0);
        m.skip_chunk(0);
        assert_eq!(m.stage(RenderStage::Mux, 1.0).overall, 1.0);
        // The finished chunk left the whole: only the audio and the mux are left.
        assert_eq!(m.chunk(0, 1.0, 1.0).overall, 0.0);
        assert_eq!(m.stage(RenderStage::Audio, 0.0).overall, 0.0);
    }

    #[test]
    fn speed_sounds_are_work_on_the_speed_stage_after_the_reverses() {
        let mut m = Meter::new(RenderWork {
            scene_frames: vec![],
            // One reversed clip, then the sounds of a 60-second ramp and of a clip already in the cache.
            speed_frames: vec![900],
            sounds: vec![
                SoundWork {
                    frames: 1800,
                    ramp: true,
                },
                SoundWork {
                    frames: 300,
                    ramp: false,
                },
            ],
            chunks: vec![ChunkWork {
                frames: 1800,
                scene_frames: 0,
            }],
            total_frames: 1800,
            ..Default::default()
        });
        m.skip_speed(2);
        let at = |m: &Meter, k: usize, f: f64| m.speed(k, f);
        // Sound k = 1 comes after reverse 0, and moves the bar while it is made.
        let (r, s0, s1) = (at(&m, 0, 1.0), at(&m, 1, 0.0), at(&m, 1, 1.0));
        assert_eq!(s0.overall, r.overall);
        assert!(
            s1.overall > s0.overall && s1.stage == RenderStage::Speed,
            "{s1:?}"
        );
        // The cached sound is no work: the stage ends with the ramp's sound.
        assert_eq!(at(&m, 2, 0.0).overall, at(&m, 2, 1.0).overall);
        assert!((s1.overall - m.stage(RenderStage::Speed, 1.0).overall).abs() < 1e-12);
        // A frame of sound is less work than a frame reversed.
        let reverse = r.overall - at(&m, 0, 0.0).overall;
        assert!((s1.overall - s0.overall) / 1800.0 < reverse / 900.0);
    }

    #[test]
    fn effect_frames_follow_the_measured_rates() {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(near(effect_frame_sec(1, 1920, 1080), EFFECT_FRAME_SEC));
        assert!(near(effect_frame_sec(6, 1920, 1080), 1.0 / 44.0));
        assert!(near(effect_frame_sec(4, 3840, 2160), 1.0 / 9.4));
        assert!(near(
            effect_frame_sec(3, 1920, 1080),
            1.0 / ((25.0 + 39.2) / 2.0)
        ));
        // More pages than measured: the six-page rate; a small frame is quicker, never below a quarter.
        assert!(near(effect_frame_sec(16, 1920, 1080), 1.0 / 44.0));
        assert!(near(effect_frame_sec(1, 960, 540), EFFECT_FRAME_SEC / 4.0));
        assert!(near(effect_frame_sec(1, 320, 180), EFFECT_FRAME_SEC / 4.0));
    }

    #[test]
    fn effect_spans_move_the_bar_between_the_speed_media_and_the_video() {
        let mut m = Meter::new(RenderWork {
            // Two spans of 300 frames at 1080p, one already in the cache.
            effect_frames: vec![300, 300],
            effect_pages: 6,
            effect_size: (1920, 1080),
            chunks: vec![ChunkWork {
                frames: 600,
                scene_frames: 0,
            }],
            total_frames: 600,
            ..Default::default()
        });
        m.skip_effect(1);
        let mut seen = vec![
            m.stage(RenderStage::Speed, 1.0),
            m.stage(RenderStage::Effects, 0.0),
        ];
        for k in 0..2 {
            seen.extend((0..=4).map(|q| m.effect(k, q as f64 / 4.0)));
        }
        seen.extend([
            m.stage(RenderStage::Effects, 1.0),
            m.stage(RenderStage::Video, 0.0),
            m.chunk(0, 0.5, 0.5),
        ]);
        for w in seen.windows(2) {
            assert!(
                w[1].overall + 1e-12 >= w[0].overall,
                "{:?} after {:?}",
                w[1],
                w[0]
            );
        }
        // The cached span is no work; the drawn one (about 7 s) is most of this render.
        assert_eq!(m.effect(1, 0.0).overall, m.effect(1, 1.0).overall);
        assert!(
            (m.effect(0, 1.0).overall - m.stage(RenderStage::Effects, 1.0).overall).abs() < 1e-12
        );
        assert!(m.stage(RenderStage::Effects, 1.0).overall > 0.5);
        let mut fresh = Meter::new(m.work.clone());
        let (a, b) = (fresh.effect(0, 0.25), fresh.effect(0, 0.5));
        assert!(b.overall > a.overall && b.frac > a.frac, "{a:?} {b:?}");
        assert_eq!(a.stage, RenderStage::Effects);
    }

    #[test]
    fn spans_drawn_at_once_never_move_the_bar_back() {
        let mut m = Meter::new(RenderWork {
            effect_frames: vec![300, 600, 300],
            effect_pages: 6,
            effect_size: (1920, 1080),
            chunks: vec![ChunkWork {
                frames: 1200,
                scene_frames: 0,
            }],
            total_frames: 1200,
            ..Default::default()
        });
        // Two spans report in turns, the second further on than the first; then a third starts as the first ends.
        let mut seen = vec![m.stage(RenderStage::Effects, 0.0)];
        for q in 1..=8 {
            let f = q as f64 / 8.0;
            seen.push(m.effect(1, (f * 1.5).min(1.0)));
            seen.push(m.effect(0, f));
        }
        seen.extend([m.effect(2, 0.5), m.effect(0, 0.9), m.effect(2, 1.0)]);
        seen.push(m.stage(RenderStage::Effects, 1.0));
        for w in seen.windows(2) {
            assert!(
                w[1].overall + 1e-12 >= w[0].overall && w[1].frac + 1e-12 >= w[0].frac,
                "{:?} after {:?}",
                w[1],
                w[0]
            );
        }
        // Every span done is the whole stage.
        assert!((seen[seen.len() - 2].overall - seen[seen.len() - 1].overall).abs() < 1e-12);
        assert!((seen[seen.len() - 2].frac - 1.0).abs() < 1e-12);
    }
}
