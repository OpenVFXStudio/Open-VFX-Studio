//! The try run of a model for `upscale-video` ([`super::pictures`]): OVS's own picture, drawn in the size wanted and shrunk
//! to what the model is given, so what it should have made is known. A patterned card goes over a wall that stands still.
use std::path::Path;

use ovs_media::{PicturesIn, PicturesOut, Pixels};
use serde_json::{Value, json};

use super::Models;
use super::pictures::{self, Ask, CARD, TRY_ONE, TRY_SIZE, UPSCALE, most_frames, places, wall};
use super::recipe::Recipe;
use crate::jobs::{JobCtx, JobError};
use crate::vfx::unless_cancelled;

/// The picture as it truly is: twice the size of the one given.
const FULL: (u32, u32) = (TRY_SIZE.0 * 2, TRY_SIZE.1 * 2);
/// The frames of the first try: from this one on, so many. Large pictures take a model long, and these say enough.
const FROM: usize = 8;
const FRAMES: usize = 12;
/// The last try's: a side is odd, and the size wanted no whole number of times as large.
const ODD: ((u32, u32), (u32, u32)) = ((479, 319), (718, 478));

/// Whether a point (in pixels of the picture given) is on the card, or `more` pixels beside it.
fn on_card(frame: usize, x: i32, y: i32, more: i32) -> bool {
    let ((cx, cy), _) = places(frame);
    x >= cx - more && y >= cy - more && x < cx + CARD.0 + more && y < cy + CARD.1 + more
}

/// A pixel of [`FULL`].
fn full(frame: usize, x: i32, y: i32) -> [u8; 3] {
    let ((cx, cy), _) = places(frame);
    if on_card(frame, x.div_euclid(2), y.div_euclid(2), 0) {
        let (u, v) = (x - 2 * cx, y - 2 * cy);
        return if u % 22 < 2 || v % 22 < 2 {
            [250, 240, 120]
        } else if (u / 22 + v / 22) % 2 == 0 {
            [60, 150, 245]
        } else {
            [25, 70, 190]
        };
    }
    let c = wall(x / 2, y / 2);
    // Thin lines, which a picture shrunk to half holds only as a shade.
    if x % 40 < 2 || (x + y) % 60 < 2 {
        c.map(|v| v / 2)
    } else {
        c
    }
}

fn picture((w, h): (u32, u32), of: impl Fn(i32, i32) -> [u8; 3]) -> Vec<u8> {
    (0..h as i32)
        .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
        .flat_map(|(x, y)| of(x, y))
        .collect()
}

/// What the model is given: [`FULL`] shrunk to half, and cut to `size`.
fn given(frame: usize, size: (u32, u32)) -> Vec<u8> {
    picture(size, |x, y| {
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| full(frame, 2 * x + a, 2 * y + b));
        std::array::from_fn(|c| (four.iter().map(|p| u32::from(p[c])).sum::<u32>() / 4) as u8)
    })
}

/// The shares of the pixels `0..from` that each pixel of `0..to` covers: (first, shares).
fn covers(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let by = from as f32 / to as f32;
    (0..to)
        .map(|k| {
            let (a, b) = (k as f32 * by, ((k + 1) as f32 * by).min(from as f32));
            let first = a.floor() as usize;
            let last = (b.ceil() as usize).clamp(first + 1, from as usize);
            let part = |i: usize| (b.min((i + 1) as f32) - a.max(i as f32)).max(0.0) / (b - a);
            (first, (first..last).map(part).collect())
        })
        .collect()
}

/// `rgb` in another size, every pixel the mean of what it covers.
fn resized(rgb: &[u8], from: (u32, u32), to: (u32, u32)) -> Vec<f32> {
    let (w, tw) = (from.0 as usize, to.0 as usize);
    let across = covers(from.0, to.0);
    let mut rows = vec![0f32; tw * from.1 as usize * 3];
    for (line, out) in rgb.chunks_exact(w * 3).zip(rows.chunks_exact_mut(tw * 3)) {
        for ((first, shares), p) in across.iter().zip(out.as_chunks_mut::<3>().0) {
            for (i, share) in shares.iter().enumerate() {
                for (c, v) in p.iter_mut().enumerate() {
                    *v += share * f32::from(line[(first + i) * 3 + c]);
                }
            }
        }
    }
    let mut out = vec![0f32; tw * to.1 as usize * 3];
    for ((first, shares), line) in covers(from.1, to.1)
        .iter()
        .zip(out.chunks_exact_mut(tw * 3))
    {
        for (i, share) in shares.iter().enumerate() {
            let row = &rows[(first + i) * tw * 3..][..tw * 3];
            for (v, r) in line.iter_mut().zip(row) {
                *v += share * r;
            }
        }
    }
    out
}

/// (summed difference, values).
type Sum = (f64, u64);

fn mean((sum, n): Sum) -> f64 {
    sum / n.max(1) as f64
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// How far the pictures of a model are from what they should be.
#[derive(Default)]
struct Off {
    /// Shrunk to the size given again, against what was given: on the card, and on the wall.
    card: Sum,
    wall: Sum,
    /// From one frame to the next where nothing moves.
    flicker: Sum,
    /// In the size wanted, against the true picture; and what plain stretching is off it.
    made: Sum,
    plain: Sum,
    last: Option<Vec<u8>>,
}

impl Off {
    fn add(&mut self, frame: usize, made: Vec<u8>, size: (u32, u32), wanted: (u32, u32)) {
        let was_given = given(frame, size);
        let back = resized(&made, wanted, size);
        let far = |a: f32, b: u8| f64::from((a - f32::from(b)).abs());
        let each = |(w, h): (u32, u32)| {
            (0..h as i32).flat_map(move |y| (0..w as i32).map(move |x| (x, y)))
        };
        let pixels = back.as_chunks::<3>().0.iter();
        for ((x, y), (got, right)) in each(size).zip(pixels.zip(was_given.as_chunks::<3>().0)) {
            let sum = if on_card(frame, x, y, 0) {
                &mut self.card
            } else {
                &mut self.wall
            };
            for (a, b) in got.iter().zip(right) {
                *sum = (sum.0 + far(*a, *b), sum.1 + 1);
            }
        }
        let half = |v: i32, wanted: u32, size: u32| v * size as i32 / wanted as i32;
        if let Some(last) = &self.last {
            let still = |x: i32, y: i32| {
                let (x, y) = (half(x, wanted.0, size.0), half(y, wanted.1, size.1));
                !on_card(frame, x, y, 4) && !on_card(frame - 1, x, y, 4)
            };
            let both = (made.as_chunks::<3>().0.iter()).zip(last.as_chunks::<3>().0);
            for ((x, y), (now, was)) in each(wanted).zip(both) {
                if still(x, y) {
                    let off: u32 = (now.iter().zip(was))
                        .map(|(a, b)| u32::from(a.abs_diff(*b)))
                        .sum();
                    self.flicker = (self.flicker.0 + f64::from(off), self.flicker.1 + 3);
                }
            }
        }
        if wanted == FULL {
            let right = picture(FULL, |x, y| full(frame, x, y));
            let plain = resized(&was_given, size, FULL);
            for ((right, made), plain) in right.iter().zip(&made).zip(&plain) {
                self.made = (
                    self.made.0 + f64::from(right.abs_diff(*made)),
                    self.made.1 + 1,
                );
                self.plain = (self.plain.0 + far(*plain, *right), self.plain.1 + 1);
            }
        }
        self.last = Some(made);
    }

    fn judged(&self) -> Result<Value, String> {
        let (card, wall, flicker) = (mean(self.card), mean(self.wall), mean(self.flicker));
        if wall > 12.0 || card > 40.0 {
            return Err(format!(
                "shrunk to the size it was given, OVS's test picture came back {wall:.0} of 255 off, and a card that goes over it \
                 {card:.0} off: check the colours (RGB), the order of frames, and that the picture is neither moved, cut nor \
                 turned on its way through the model"
            ));
        }
        if flicker > 6.0 {
            return Err(format!(
                "in OVS's test picture a wall that stands still flickers by {flicker:.0} of 255 from frame to frame: the frames \
                 need to be drawn alike (the same seed for every frame, or a model that looks at the frames beside it)"
            ));
        }
        let mut v = json!({ "offShrunk": tenth(wall), "flicker": tenth(flicker) });
        if self.made.1 > 0 {
            v["offTrue"] = json!(tenth(mean(self.made)));
            v["offTruePlain"] = json!(tenth(mean(self.plain)));
            v["finer"] = json!(mean(self.made) < mean(self.plain));
        }
        Ok(v)
    }
}

/// A moving picture made twice as large, then one frame, then one of an odd size. The value describes the first for the agent,
/// as `agent::judge`'s does.
pub(super) async fn try_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    dir: &Path,
) -> Result<Value, JobError> {
    let most = most_frames(r).unwrap_or(FRAMES).min(FRAMES);
    let tries = [
        ((FROM..FROM + most).collect::<Vec<_>>(), (TRY_SIZE, FULL)),
        (vec![TRY_ONE], (TRY_SIZE, FULL)),
        (vec![TRY_ONE], ODD),
    ];
    let mut told = json!(null);
    for (i, (frames, (size, wanted))) in tries.into_iter().enumerate() {
        let work = dir.join(format!("{UPSCALE}-{}", i + 1));
        std::fs::create_dir_all(&work).map_err(JobError::failed)?;
        let video = work.join("video.mkv");
        unless_cancelled(ctx, async {
            let mut to =
                PicturesOut::create(&video, size, Pixels::Rgb, 24.0).map_err(JobError::failed)?;
            for &k in &frames {
                to.write(&given(k, size)).await.map_err(JobError::failed)?;
            }
            to.finish().await.map_err(JobError::failed)
        })
        .await?;
        let ask = Ask {
            job: UPSCALE,
            video: &video,
            mask: None,
            size,
            wanted,
            frames: frames.len(),
        };
        let at = 0.98 + 0.006 * i as f64;
        let file = pictures::run(m, ctx, r, &ask, &work.join("out"), (at, at + 0.006)).await?;
        let mut from: PicturesIn = pictures::pictures_of(&file, wanted).await?;
        let off = unless_cancelled(ctx, async {
            let mut off = Off::default();
            for &k in &frames {
                let Some(made) = from.next().await.map_err(JobError::failed)? else {
                    break;
                };
                off = tokio::task::spawn_blocking(move || {
                    off.add(k, made, size, wanted);
                    off
                })
                .await
                .map_err(JobError::failed)?;
            }
            Ok(off)
        })
        .await?;
        let mut now = off.judged().map_err(JobError::failed)?;
        if i == 0 {
            now["kind"] = json!("video");
            now["frames"] = json!(frames.len());
            now["files"] = json!([{ "file": file.to_string_lossy() }]);
            told = now;
        }
    }
    Ok(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn off(size: (u32, u32), wanted: (u32, u32), of: impl Fn(usize) -> Vec<u8>) -> Off {
        let mut o = Off::default();
        for k in [11, 12] {
            o.add(k, of(k), size, wanted);
        }
        o
    }

    fn at_full(of: impl Fn(usize) -> Vec<u8>) -> Off {
        off(TRY_SIZE, FULL, of)
    }

    fn stretched(k: usize, size: (u32, u32), wanted: (u32, u32)) -> Vec<u8> {
        (resized(&given(k, size), size, wanted).iter())
            .map(|v| v.round() as u8)
            .collect()
    }

    #[test]
    fn the_try_tells_a_finer_picture_from_every_way_to_get_it_wrong() {
        let right = |k| picture(FULL, move |x, y| full(k, x, y));
        let v = at_full(right).judged().unwrap();
        assert_eq!(
            (&v["finer"], &v["offTrue"], &v["offShrunk"]),
            (&json!(true), &json!(0.0), &json!(0.0)),
            "{v}"
        );
        // Plain stretching is no failure, and nothing is finer in it.
        let v = at_full(|k| stretched(k, TRY_SIZE, FULL)).judged().unwrap();
        assert_eq!(v["finer"], false, "{v}");
        off(ODD.0, ODD.1, |k| stretched(k, ODD.0, ODD.1))
            .judged()
            .unwrap();
        let brighter = |k| -> Vec<u8> { right(k).iter().map(|v| v.saturating_add(8)).collect() };
        at_full(brighter).judged().unwrap();

        let refused = |of: &dyn Fn(usize) -> Vec<u8>| at_full(of).judged().unwrap_err();
        let swapped = |k| -> Vec<u8> {
            (right(k).as_chunks::<3>().0.iter())
                .flat_map(|[r, g, b]| [*b, *g, *r])
                .collect()
        };
        assert!(refused(&swapped).contains("colours"));
        assert!(refused(&|k| right(2 * FROM + FRAMES - 1 - k)).contains("order of frames"));
        assert!(refused(&|_| vec![0; 960 * 640 * 3]).contains("off"));
        let mirrored = |k| picture(FULL, move |x, y| full(k, 959 - x, y));
        assert!(refused(&mirrored).contains("off"));
        let light = |k: usize| if k.is_multiple_of(2) { 6 } else { 0 };
        let flickers = |k| -> Vec<u8> {
            (right(k).iter())
                .map(|v| v.saturating_add(light(k)).saturating_sub(light(k + 1)))
                .collect()
        };
        assert!(refused(&flickers).contains("flickers"));
    }
}
