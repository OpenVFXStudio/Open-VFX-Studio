//! A layer's drawn masks (rectangle, ellipse, pen) as grey pictures for the render: white is kept. One picture when the
//! shapes stand still over a chunk, one a frame when they move. The preview draws the same shapes with an SVG mask
//! (`apps/studio/src/preview/shapes.tsx`): polygons with the exact share of every pixel they cover, a feather as the
//! Gaussian blur SVG makes of it, each shape laid over the ones before it.
//!
//! The pictures are PNG, written here with a deflate that knows runs only: a mask is flat nearly everywhere, and the
//! file is read once and removed.
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ovs_project::{Keyed, ShapeKind, ShapePoint};

use super::resolve::Layer;
use super::values::layer_key_time;

/// One shape at one frame, in project pixels from the middle of the frame (`w`, `h` whole sides), turned clockwise.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeAt {
    pub kind: ShapeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Degrees.
    pub rotation: f64,
    pub feather: f64,
    pub invert: bool,
    /// A pen shape's points, in shares of its box from its middle.
    pub points: Vec<ShapePoint>,
}

/// The layer's drawn masks at timeline `frame`, their keys read as `values_at` reads the others. TS `layerShapesAt`.
pub fn shapes_at(layer: &Layer, frame: f64) -> Vec<ShapeAt> {
    let k = layer_key_time(layer, frame);
    let or0 = |v: &Option<Keyed>| v.as_ref().map_or(0.0, |v| v.at(k));
    layer
        .shapes
        .iter()
        .map(|s| ShapeAt {
            kind: s.kind,
            x: s.x.at(k),
            y: s.y.at(k),
            w: s.w.at(k).max(0.0),
            h: s.h.at(k).max(0.0),
            rotation: or0(&s.rotation),
            feather: or0(&s.feather).max(0.0),
            invert: s.invert,
            points: s.points.clone().unwrap_or_default(),
        })
        .collect()
}

/// A mask picture file a graph reads, to be written before ffmpeg starts ([`MaskFile::write`]).
#[derive(Debug, Clone, PartialEq)]
pub struct MaskFile {
    pub path: PathBuf,
    pub w: usize,
    pub h: usize,
    /// Output pixels per project pixel, across and down.
    pub k: (f64, f64),
    /// The shapes of every frame; one entry when they stand still.
    pub frames: Vec<Vec<ShapeAt>>,
}

/// The files of a graph on the disk; they go when this is dropped.
#[derive(Debug, Default)]
pub struct MaskFiles(Vec<PathBuf>);

impl Drop for MaskFiles {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Writes the mask pictures of a graph (blocking: call it off the async threads).
pub fn write_all(files: &[Arc<MaskFile>]) -> io::Result<MaskFiles> {
    write_all_with(files, |_| Ok(()))
}

/// [`write_all`], asking `go` before each picture with how far it is (0 to 1): its error stops it, and what was written
/// goes. A long moving mask takes minutes.
pub fn write_all_with(
    files: &[Arc<MaskFile>],
    mut go: impl FnMut(f64) -> io::Result<()>,
) -> io::Result<MaskFiles> {
    let all: usize = files.iter().map(|f| f.frames.len()).sum();
    let (mut n, mut made) = (0, MaskFiles::default());
    for f in files {
        made.0.push(f.path.clone());
        f.write(|| {
            n += 1;
            go((n - 1) as f64 / all as f64)
        })?;
    }
    Ok(made)
}

impl MaskFile {
    /// The masks of `frames`, under a name of its own among the temporary files; nothing is written yet.
    pub fn new(mut frames: Vec<Vec<ShapeAt>>, w: usize, h: usize, k: (f64, f64)) -> MaskFile {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if frames.iter().all(|f| *f == frames[0]) {
            frames.truncate(1);
        }
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ovs-shapes-{}-{n}.png", std::process::id());
        MaskFile {
            path: std::env::temp_dir().join(name),
            w,
            h,
            k,
            frames,
        }
    }

    /// How ffmpeg reads it: `dur` seconds of its one picture, or its pictures in a row.
    pub fn input(&self, fps: &str, dur: &str) -> Vec<String> {
        let file = self.path.to_string_lossy();
        if self.frames.len() == 1 {
            ["-loop", "1", "-framerate", fps, "-t", dur, "-i", &file]
                .map(String::from)
                .to_vec()
        } else {
            ["-f", "png_pipe", "-framerate", fps, "-i", &file]
                .map(String::from)
                .to_vec()
        }
    }

    fn write(&self, mut before_each: impl FnMut() -> io::Result<()>) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = io::BufWriter::new(std::fs::File::create(&self.path)?);
        for f in &self.frames {
            before_each()?;
            let grey = draw(f, self.w, self.h, self.k);
            write_png(&mut out, &grey, self.w, self.h)?;
        }
        out.flush()
    }
}

/// The mask of `shapes` on a `w`×`h` picture, a byte a pixel. Kept is what lies in any shape that is not inverted (all
/// of the frame when there is none), less what lies in an inverted one.
pub fn draw(shapes: &[ShapeAt], w: usize, h: usize, k: (f64, f64)) -> Vec<u8> {
    let all = shapes.iter().all(|s| s.invert);
    let mut kept = vec![if all { 1.0f32 } else { 0.0 }; w * h];
    // White shapes first, then the holes, as the preview lays them.
    for s in shapes
        .iter()
        .filter(|s| !s.invert)
        .chain(shapes.iter().filter(|s| s.invert))
    {
        let Some(c) = cover(s, w, h, k) else { continue };
        for y in 0..c.h {
            let py = c.y + y as i64;
            if py < 0 || py >= h as i64 {
                continue;
            }
            for x in 0..c.w {
                let px = c.x + x as i64;
                if px < 0 || px >= w as i64 {
                    continue;
                }
                let a = c.a[y * c.w + x];
                let to = &mut kept[py as usize * w + px as usize];
                *to = if s.invert {
                    *to * (1.0 - a)
                } else {
                    *to + (1.0 - *to) * a
                };
            }
        }
    }
    kept.iter()
        .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect()
}

/// How far a shape covers the pixels of a box of the picture.
struct Cover {
    x: i64,
    y: i64,
    w: usize,
    h: usize,
    a: Vec<f32>,
}

fn cover(s: &ShapeAt, w: usize, h: usize, k: (f64, f64)) -> Option<Cover> {
    let outline = outline(s, w, h, k);
    // SVG's blur: its deviation is half the feather, so the edge goes from kept to gone over about twice the feather.
    let sigma = (
        s.feather.max(0.0) / 2.0 * k.0,
        s.feather.max(0.0) / 2.0 * k.1,
    );
    let pad = (sigma.0.max(sigma.1) * 3.0).ceil() as i64 + 1;
    let (mut x0, mut y0) = (f64::MAX, f64::MAX);
    let (mut x1, mut y1) = (f64::MIN, f64::MIN);
    for &(x, y) in &outline {
        (x0, y0) = (x0.min(x), y0.min(y));
        (x1, y1) = (x1.max(x), y1.max(y));
    }
    // The picture and what a blur can bring into it from outside.
    let bx0 = (x0.floor().max(-1e7) as i64 - pad).max(-pad);
    let by0 = (y0.floor().max(-1e7) as i64 - pad).max(-pad);
    let bx1 = (x1.ceil().min(1e7) as i64 + pad).min(w as i64 + pad);
    let by1 = (y1.ceil().min(1e7) as i64 + pad).min(h as i64 + pad);
    if bx1 <= bx0 || by1 <= by0 || outline.len() < 3 {
        return None;
    }
    let (bw, bh) = ((bx1 - bx0) as usize, (by1 - by0) as usize);
    let mut a = fill(&outline, bx0 as f64, by0 as f64, bw, bh);
    if sigma.0 > 0.0 {
        blur(&mut a, bw, bh, sigma);
    }
    Some(Cover {
        x: bx0,
        y: by0,
        w: bw,
        h: bh,
        a,
    })
}

/// The shape's outline in picture pixels, closed.
fn outline(s: &ShapeAt, w: usize, h: usize, k: (f64, f64)) -> Vec<(f64, f64)> {
    let (c, sn) = (s.rotation.to_radians().cos(), s.rotation.to_radians().sin());
    let place = |(u, v): (f64, f64)| {
        let (x, y) = (u * s.w, v * s.h);
        (
            w as f64 / 2.0 + k.0 * (s.x + x * c - y * sn),
            h as f64 / 2.0 + k.1 * (s.y + x * sn + y * c),
        )
    };
    let unit: Vec<(f64, f64)> = match s.kind {
        ShapeKind::Rect => vec![(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)],
        ShapeKind::Ellipse => {
            // Enough sides that none is further than a hundredth of a pixel from the curve.
            let r = (s.w * k.0).max(s.h * k.1).max(1.0) / 2.0;
            let n = (std::f64::consts::PI * (r / 0.02).sqrt())
                .ceil()
                .clamp(16.0, 2048.0) as usize;
            (0..n)
                .map(|i| {
                    let t = std::f64::consts::TAU * i as f64 / n as f64;
                    (0.5 * t.cos(), 0.5 * t.sin())
                })
                .collect()
        }
        ShapeKind::Pen => {
            const STEPS: usize = 32;
            let n = s.points.len();
            let mut out = Vec::with_capacity(n);
            for (i, p) in s.points.iter().enumerate() {
                let q = &s.points[(i + 1) % n];
                out.push((p.x, p.y));
                let (Some(a), Some(b)) = (p.out.or(p_none(q.r#in)), q.r#in.or(p_none(p.out)))
                else {
                    continue;
                };
                let (c1, c2) = ((p.x + a.x, p.y + a.y), (q.x + b.x, q.y + b.y));
                for j in 1..STEPS {
                    let t = j as f64 / STEPS as f64;
                    let m = 1.0 - t;
                    let at = |p0: f64, p1: f64, p2: f64, p3: f64| {
                        m * m * m * p0
                            + 3.0 * m * m * t * p1
                            + 3.0 * m * t * t * p2
                            + t * t * t * p3
                    };
                    out.push((at(p.x, c1.0, c2.0, q.x), at(p.y, c1.1, c2.1, q.y)));
                }
            }
            out
        }
    };
    unit.into_iter().map(place).collect()
}

/// A handle of no length, for a side that has none beside one that has.
fn p_none(other: Option<ovs_project::Vec2>) -> Option<ovs_project::Vec2> {
    other.map(|_| ovs_project::Vec2 { x: 0.0, y: 0.0 })
}

/// The exact share of every pixel the outline covers (nonzero winding), over a `w`×`h` box at `x0`, `y0`: each side
/// adds the area to its right, row by row, and a running sum gives the cover.
fn fill(p: &[(f64, f64)], x0: f64, y0: f64, w: usize, h: usize) -> Vec<f32> {
    let row = w + 2;
    let mut acc = vec![0.0f64; row * h];
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        if a.1 == b.1 {
            continue;
        }
        let (dir, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let (top, bottom) = ((a.1 - y0).max(0.0), (b.1 - y0).min(h as f64));
        if bottom <= top {
            continue;
        }
        let x_at = |y: f64| (a.0 - x0 + (y + y0 - a.1) * slope).clamp(0.0, w as f64);
        for y in top.floor() as usize..(bottom.ceil() as usize).min(h) {
            let (ya, yb) = (top.max(y as f64), bottom.min(y as f64 + 1.0));
            let dy = yb - ya;
            if dy <= 0.0 {
                continue;
            }
            let d = dir * dy;
            let line = &mut acc[y * row..(y + 1) * row];
            let (mut l, mut r) = (x_at(ya), x_at(yb));
            if l > r {
                std::mem::swap(&mut l, &mut r);
            }
            let (li, ri) = (l.floor() as usize, r.ceil() as usize);
            if ri <= li + 1 {
                // Within one pixel: the share to the right of the side's middle.
                let mid = (l + r) / 2.0 - li as f64;
                line[li] += d * (1.0 - mid);
                line[li + 1] += d * mid;
            } else {
                // Across several: the area to the right of the side grows from pixel to pixel.
                let per = 1.0 / (r - l);
                let first = 1.0 - (l - li as f64);
                let mut before = 0.5 * per * first * first;
                line[li] += d * before;
                let mut sum = before;
                for (x, cell) in line.iter_mut().enumerate().take(ri).skip(li + 1) {
                    // The cover of pixel x, less the one before it.
                    let (from, to) = (x as f64, (x as f64 + 1.0).min(r));
                    let lin = |v: f64| (v - l) * per;
                    let c = (lin(from) + lin(to)) / 2.0 * (to - from) + (x as f64 + 1.0 - to);
                    *cell += d * (c - before);
                    sum += c - before;
                    before = c;
                }
                line[ri] += d * (1.0 - sum);
            }
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let mut s = 0.0;
        for x in 0..w {
            s += acc[y * row + x];
            out[y * w + x] = s.abs().min(1.0) as f32;
        }
    }
    out
}

/// A Gaussian blur as SVG's `feGaussianBlur` allows it: three box blurs along each axis.
fn blur(a: &mut Vec<f32>, w: usize, h: usize, sigma: (f64, f64)) {
    let mut t = vec![0.0f32; a.len()];
    for b in boxes(sigma.0) {
        for y in 0..h {
            box_line(&a[y * w..(y + 1) * w], &mut t[y * w..(y + 1) * w], b);
        }
        std::mem::swap(a, &mut t);
    }
    // Down: turned over, so a pass reads along the memory too.
    let mut v = vec![0.0f32; a.len()];
    turn(a, &mut v, w, h);
    for b in boxes(sigma.1) {
        for x in 0..w {
            box_line(&v[x * h..(x + 1) * h], &mut t[x * h..(x + 1) * h], b);
        }
        std::mem::swap(&mut v, &mut t);
    }
    turn(&v, a, h, w);
}

fn turn(from: &[f32], to: &mut [f32], w: usize, h: usize) {
    for y in 0..h {
        for x in 0..w {
            to[x * h + y] = from[y * w + x];
        }
    }
}

/// The three boxes of a deviation, each as (pixels before, pixels after) the one it is worked out for.
fn boxes(sigma: f64) -> [(usize, usize); 3] {
    let d = (sigma * 3.0 * std::f64::consts::TAU.sqrt() / 4.0 + 0.5).floor() as usize;
    if d < 2 {
        [(0, 0); 3]
    } else if d % 2 == 1 {
        [(d / 2, d / 2); 3]
    } else {
        // An even box lies half a pixel to one side, the next to the other; the last is one wider.
        [(d / 2, d / 2 - 1), (d / 2 - 1, d / 2), (d / 2, d / 2)]
    }
}

/// The mean over each pixel's box, nothing beyond the ends.
fn box_line(from: &[f32], to: &mut [f32], (before, after): (usize, usize)) {
    let n = from.len();
    let size = (before + after + 1) as f64;
    let mut sum: f64 = from.iter().take(after).map(|&v| v as f64).sum();
    for x in 0..n {
        if x + after < n {
            sum += from[x + after] as f64;
        }
        if x > before {
            sum -= from[x - before - 1] as f64;
        }
        to[x] = (sum / size) as f32;
    }
}

// --- PNG ---------------------------------------------------------------------------------------------------------

fn write_png(out: &mut impl Write, grey: &[u8], w: usize, h: usize) -> io::Result<()> {
    out.write_all(b"\x89PNG\r\n\x1a\n")?;
    let mut head = Vec::with_capacity(13);
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 0, 0, 0, 0]);
    chunk(out, b"IHDR", &head)?;
    // Each row less the one above it (filter 2): a mask is flat, so nearly all of it is zeros.
    let mut raw = Vec::with_capacity((w + 1) * h);
    for y in 0..h {
        raw.push(2);
        let row = &grey[y * w..(y + 1) * w];
        if y == 0 {
            raw.extend_from_slice(row);
        } else {
            let above = &grey[(y - 1) * w..y * w];
            raw.extend(row.iter().zip(above).map(|(a, b)| a.wrapping_sub(*b)));
        }
    }
    chunk(out, b"IDAT", &zlib(&raw))?;
    chunk(out, b"IEND", &[])
}

fn chunk(out: &mut impl Write, kind: &[u8; 4], data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u32).to_be_bytes())?;
    out.write_all(kind)?;
    out.write_all(data)?;
    let mut c = Crc::new();
    c.add(kind);
    c.add(data);
    out.write_all(&c.end().to_be_bytes())
}

struct Crc([u32; 256], u32);
impl Crc {
    fn new() -> Crc {
        let mut t = [0u32; 256];
        for (n, e) in t.iter_mut().enumerate() {
            *e = (0..8).fold(n as u32, |c, _| {
                if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                }
            });
        }
        Crc(t, u32::MAX)
    }
    fn add(&mut self, data: &[u8]) {
        for &b in data {
            self.1 = self.0[((self.1 ^ b as u32) & 0xff) as usize] ^ (self.1 >> 8);
        }
    }
    fn end(self) -> u32 {
        !self.1
    }
}

/// `data` as a zlib stream of one block with the fixed codes (RFC 1951): bytes as they are, and runs of the byte before.
fn zlib(data: &[u8]) -> Vec<u8> {
    let mut b = Bits {
        out: vec![0x78, 0x01],
        acc: 0,
        n: 0,
    };
    b.put(0b011, 3); // the last block, fixed codes
    let mut i = 0;
    while i < data.len() {
        if i > 0 && data[i] == data[i - 1] {
            let run = data[i..]
                .iter()
                .take(258)
                .take_while(|&&v| v == data[i])
                .count();
            if run >= 3 {
                b.length(run);
                b.code(0, 5); // from one byte back
                i += run;
                continue;
            }
        }
        b.literal(data[i] as u32);
        i += 1;
    }
    b.literal(256);
    if b.n > 0 {
        b.put(0, 8 - b.n % 8);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for part in data.chunks(5552) {
        for &v in part {
            s1 += v as u32;
            s2 += s1;
        }
        s1 %= 65521;
        s2 %= 65521;
    }
    b.out.extend((s2 << 16 | s1).to_be_bytes());
    b.out
}

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}
impl Bits {
    fn put(&mut self, v: u32, len: u32) {
        self.acc |= v << self.n;
        self.n += len;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    /// A Huffman code goes in from its highest bit.
    fn code(&mut self, v: u32, len: u32) {
        self.put(v.reverse_bits() >> (32 - len), len);
    }
    fn literal(&mut self, v: u32) {
        match v {
            0..=143 => self.code(0x30 + v, 8),
            144..=255 => self.code(0x190 + v - 144, 9),
            256..=279 => self.code(v - 256, 7),
            _ => self.code(0xc0 + v - 280, 8),
        }
    }
    fn length(&mut self, run: usize) {
        const BASE: [usize; 29] = [
            3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
            115, 131, 163, 195, 227, 258,
        ];
        const EXTRA: [u32; 29] = [
            0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
        ];
        let i = BASE.iter().rposition(|&b| b <= run).unwrap_or(0);
        self.literal(257 + i as u32);
        self.put((run - BASE[i]) as u32, EXTRA[i]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> ShapeAt {
        ShapeAt {
            kind: ShapeKind::Rect,
            x,
            y,
            w,
            h,
            rotation: 0.0,
            feather: 0.0,
            invert: false,
            points: vec![],
        }
    }
    fn sum(p: &[u8]) -> f64 {
        p.iter().map(|&v| v as f64 / 255.0).sum()
    }

    #[test]
    fn a_rectangle_covers_its_part_of_each_pixel() {
        // 4 x 2 about the middle of a 10 x 10 picture, a quarter pixel to the right.
        let m = draw(&[rect(0.25, 0.0, 4.0, 2.0)], 10, 10, (1.0, 1.0));
        assert_eq!(&m[40..50], &[0, 0, 0, 191, 255, 255, 255, 64, 0, 0]);
        assert_eq!(&m[30..40], &[0; 10]);
        // Twice as large on a picture of twice the pixels.
        assert_eq!(
            sum(&draw(&[rect(0.0, 0.0, 4.0, 2.0)], 20, 20, (2.0, 2.0))),
            32.0
        );
    }

    #[test]
    fn turned_and_curved_shapes_keep_their_area() {
        let mut r = rect(1.3, -2.1, 30.0, 12.0);
        r.rotation = 33.0;
        assert!((sum(&draw(&[r], 80, 80, (1.0, 1.0))) - 360.0).abs() < 1.5);
        let mut e = rect(0.0, 0.0, 40.0, 20.0);
        e.kind = ShapeKind::Ellipse;
        let area = std::f64::consts::PI * 200.0;
        assert!((sum(&draw(&[e.clone()], 80, 80, (1.0, 1.0))) - area).abs() < 1.5);
        // The same ellipse as four curves of the pen.
        e.kind = ShapeKind::Pen;
        let v = |x: f64, y: f64| Some(ovs_project::Vec2 { x, y });
        let c = 0.5 * 0.552_284_75;
        e.points = [
            (0.5, 0.0, v(0.0, -c), v(0.0, c)),
            (0.0, 0.5, v(c, 0.0), v(-c, 0.0)),
            (-0.5, 0.0, v(0.0, c), v(0.0, -c)),
            (0.0, -0.5, v(-c, 0.0), v(c, 0.0)),
        ]
        .map(|(x, y, i, o)| ShapePoint {
            x,
            y,
            r#in: i,
            out: o,
        })
        .to_vec();
        assert!((sum(&draw(&[e], 80, 80, (1.0, 1.0))) - area).abs() < 3.0);
    }

    #[test]
    fn a_feather_spreads_the_edge_and_an_inverted_shape_is_a_hole() {
        let mut r = rect(0.0, 0.0, 40.0, 40.0);
        r.feather = 8.0;
        let m = draw(&[r.clone()], 80, 80, (1.0, 1.0));
        let row = &m[40 * 80..41 * 80];
        assert_eq!((row[0], row[40]), (0, 255));
        assert!(
            (110..=145).contains(&row[20]) && row[14] > 0 && row[26] < 255,
            "{row:?}"
        );
        r.invert = true;
        let hole = draw(&[r.clone()], 80, 80, (1.0, 1.0));
        assert!(
            m.iter()
                .zip(&hole)
                .all(|(a, b)| (*a as i32 + *b as i32 - 255).abs() <= 1)
        );
        // A hole in a shape: what is kept is the shape less the hole.
        let ring = draw(&[r, rect(0.0, 0.0, 60.0, 60.0)], 80, 80, (1.0, 1.0));
        assert_eq!((ring[40 * 80 + 40], ring[40 * 80 + 2]), (0, 0));
        // Two pixels inside the outer edge, where the hole's soft one has all but ended.
        assert!(ring[40 * 80 + 12] > 240, "{}", ring[40 * 80 + 12]);
    }

    #[test]
    fn shapes_far_outside_the_picture_cost_nothing_and_draw_nothing() {
        let m = draw(&[rect(1e9, 0.0, 10.0, 10.0)], 20, 20, (1.0, 1.0));
        assert_eq!(sum(&m), 0.0);
        let m = draw(&[rect(0.0, 0.0, 1e9, 1e9)], 20, 20, (1.0, 1.0));
        assert_eq!(sum(&m), 400.0);
    }
}
