//! Reading the text in a picture, on this PC: PP-OCRv5 mobile text finding (Apache-2.0) and its Latin recogniser
//! (Apache-2.0), both from the makers (PaddlePaddle), run with the ONNX runtime of the AI add-on. The steps are the
//! makers' own: scale to a multiple of 32, probability map, threshold 0.3, a box of every blob, box score at least
//! 0.6, boxes grown by 1.5 times area over perimeter, each line cut out, read with a CTC decoder.
//! The Latin recogniser has no output for most Vietnamese letters with a tone mark (see `LATIN_LACKS_VIETNAMESE`).

use crate::engines::ai::session;
use anyhow::Result;
use image::RgbImage;
use ort::{session::Session, value::Tensor};
use std::sync::{Mutex, OnceLock};

pub const DET: &str = "ppocrv5_mobile_det.onnx";
pub const REC: &str = "ppocrv5_latin_mobile_rec.onnx";
const DICT: &str = include_str!("../../resources/ocr/latin-dict.json");
/// The second reader, which can write every Vietnamese letter: EasyOCR `latin_g2` (Apache-2.0), exported to ONNX and
/// reduced to 8-bit weights; its character list is the one in EasyOCR's own configuration.
static REC_G2: &[u8] = include_bytes!("../../resources/ocr/latin-g2-rec-int8.onnx");
const DICT_G2: &str = include_str!("../../resources/ocr/latin-g2-chars.json");

/// One line of text found in a picture.
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    /// Corners in pixels of the picture: top left, top right, bottom right, bottom left.
    pub quad: [[f32; 2]; 4],
    /// Mean probability of the characters read, 0 to 1.
    pub score: f32,
    /// Where each character stands along the line, as a fraction of its length (0 to 1); empty when the line was read turned.
    pub xs: Vec<f32>,
    /// How much of the line one step of the reader covers (a fraction of its length).
    pub step: f32,
    /// The line as the other reader wrote it (text, positions, step): both readings are searched, so a letter one of them gets
    /// wrong in a number does not lose the number.
    pub alt: Option<(String, Vec<f32>, f32)>,
}

impl Line {
    /// The box round characters `from..to` of the line (as character numbers), with `margin` steps of the reader (a third
    /// of a letter each) on both sides, as fractions of the picture: [left, top, width, height]. A line that was read
    /// turned, or a range outside it, gives the whole line.
    pub fn span(&self, from: usize, to: usize, margin: f32, w: u32, h: u32) -> [f64; 4] {
        self.span_in(&self.xs, self.step, from, to, margin, w, h)
    }

    /// Like `span`, for the characters of the other reading (`alt`).
    pub fn span_alt(&self, from: usize, to: usize, margin: f32, w: u32, h: u32) -> [f64; 4] {
        match &self.alt {
            Some((_, xs, step)) => self.span_in(xs, *step, from, to, margin, w, h),
            None => self.rect(w, h),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn span_in(&self, xs: &[f32], step: f32, from: usize, to: usize, margin: f32, w: u32, h: u32) -> [f64; 4] {
        if xs.is_empty() || from >= to || to > xs.len() {
            return self.rect(w, h);
        }
        let a = (xs[from] - step * (margin + 1.0)).clamp(0.0, 1.0);
        let b = (xs[to - 1] + step * (margin + 2.0)).clamp(0.0, 1.0);
        let at = |t: f32| {
            let top = [self.quad[0][0] + (self.quad[1][0] - self.quad[0][0]) * t, self.quad[0][1] + (self.quad[1][1] - self.quad[0][1]) * t];
            let bot = [self.quad[3][0] + (self.quad[2][0] - self.quad[3][0]) * t, self.quad[3][1] + (self.quad[2][1] - self.quad[3][1]) * t];
            [top, bot]
        };
        let pts: Vec<[f32; 2]> = at(a).into_iter().chain(at(b)).collect();
        let (x0, x1) = (pts.iter().map(|p| p[0]).fold(f32::MAX, f32::min), pts.iter().map(|p| p[0]).fold(f32::MIN, f32::max));
        let (y0, y1) = (pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min), pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max));
        [x0 as f64 / w as f64, y0 as f64 / h as f64, (x1 - x0) as f64 / w as f64, (y1 - y0) as f64 / h as f64]
    }

    /// The box around the line as fractions of the picture: [left, top, width, height].
    pub fn rect(&self, w: u32, h: u32) -> [f64; 4] {
        let xs = self.quad.iter().map(|p| p[0]);
        let ys = self.quad.iter().map(|p| p[1]);
        let (x0, x1) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max));
        let (y0, y1) = (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max));
        [x0 as f64 / w as f64, y0 as f64 / h as f64, (x1 - x0) as f64 / w as f64, (y1 - y0) as f64 / h as f64]
    }
}

/// Letters with a tone mark that the Latin recogniser cannot write at all (it has no output for them), out of the
/// 134 Vietnamese letters; measured against its character list. Text in Vietnamese comes out with such letters missing or wrong.
#[cfg(test)]
pub const LATIN_LACKS_VIETNAMESE: usize = 90;

fn dict_g2() -> &'static Vec<String> {
    static D: OnceLock<Vec<String>> = OnceLock::new();
    D.get_or_init(|| {
        let mut v: Vec<String> = serde_json::from_str(DICT_G2).unwrap_or_default();
        v.insert(0, String::new()); // the blank of the CTC decoder
        v
    })
}

/// Whether the text holds a letter that the Latin reader has no output for: only the second reader can have written it.
fn has_letter_only_g2_writes(t: &str) -> bool {
    static L: OnceLock<std::collections::HashSet<char>> = OnceLock::new();
    let l = L.get_or_init(|| dict().iter().flat_map(|s| s.chars()).collect());
    t.chars().any(|c| c.is_alphabetic() && !l.contains(&c))
}

fn dict() -> &'static Vec<String> {
    static D: OnceLock<Vec<String>> = OnceLock::new();
    D.get_or_init(|| {
        let mut v: Vec<String> = serde_json::from_str(DICT).unwrap_or_default();
        v.insert(0, String::new()); // the blank of the CTC decoder
        v.push(" ".into());
        v
    })
}

/// Bilinear scaling with the pixel centres aligned, as OpenCV's default does (no smoothing when shrinking).
fn resize_bilinear(src: &[f32], w: usize, h: usize, ch: usize, nw: usize, nh: usize) -> Vec<f32> {
    let mut out = vec![0f32; nw * nh * ch];
    let (sx, sy) = (w as f32 / nw as f32, h as f32 / nh as f32);
    for y in 0..nh {
        let fy = ((y as f32 + 0.5) * sy - 0.5).max(0.0);
        let y0 = (fy.floor() as usize).min(h - 1);
        let y1 = (y0 + 1).min(h - 1);
        let ty = fy - y0 as f32;
        for x in 0..nw {
            let fx = ((x as f32 + 0.5) * sx - 0.5).max(0.0);
            let x0 = (fx.floor() as usize).min(w - 1);
            let x1 = (x0 + 1).min(w - 1);
            let tx = fx - x0 as f32;
            for c in 0..ch {
                let p = |yy: usize, xx: usize| src[(yy * w + xx) * ch + c];
                let top = p(y0, x0) * (1.0 - tx) + p(y0, x1) * tx;
                let bot = p(y1, x0) * (1.0 - tx) + p(y1, x1) * tx;
                out[(y * nw + x) * ch + c] = top * (1.0 - ty) + bot * ty;
            }
        }
    }
    out
}

/// Rounds floats between 0 and 1 to the 8-bit steps a picture has, as OpenCV does after scaling.
fn to_u8_steps(mut v: Vec<f32>) -> Vec<f32> {
    v.iter_mut().for_each(|x| *x = (*x * 255.0).round().clamp(0.0, 255.0) / 255.0);
    v
}

/// The picture as floats in blue, green, red order (the makers' reader gives BGR), 0 to 1.
fn bgr_floats(img: &RgbImage) -> Vec<f32> {
    img.pixels().flat_map(|p| [p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0]).collect()
}

type P = [f32; 2];

fn hull(mut pts: Vec<P>) -> Vec<P> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: P, a: P, b: P| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut h: Vec<P> = Vec::new();
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &P>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in it {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 0.0 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
    }
    h
}

/// The smallest rectangle round the points: (centre, width, height, unit direction of the width side).
fn min_area_rect(hull: &[P]) -> Option<(P, f32, f32, P)> {
    if hull.len() < 2 {
        return None;
    }
    let mut best: Option<(f32, P, f32, f32, P)> = None;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = dx.hypot(dy);
        if l < 1e-6 {
            continue;
        }
        let (u, v) = ([dx / l, dy / l], [-dy / l, dx / l]);
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in hull {
            let (pu, pv) = (p[0] * u[0] + p[1] * u[1], p[0] * v[0] + p[1] * v[1]);
            u0 = u0.min(pu);
            u1 = u1.max(pu);
            v0 = v0.min(pv);
            v1 = v1.max(pv);
        }
        let area = (u1 - u0) * (v1 - v0);
        if best.as_ref().is_none_or(|b| area < b.0) {
            let (cu, cv) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            best = Some((area, [cu * u[0] + cv * v[0], cu * u[1] + cv * v[1]], u1 - u0, v1 - v0, u));
        }
    }
    best.map(|(_, c, w, h, u)| (c, w, h, u))
}

fn corners(c: P, w: f32, h: f32, u: P) -> [P; 4] {
    let v = [-u[1], u[0]];
    let q = |a: f32, b: f32| [c[0] + u[0] * a + v[0] * b, c[1] + u[1] * a + v[1] * b];
    [q(-w / 2.0, -h / 2.0), q(w / 2.0, -h / 2.0), q(w / 2.0, h / 2.0), q(-w / 2.0, h / 2.0)]
}

/// Top left, top right, bottom right, bottom left, in the order the makers' code gives.
fn order(b: [P; 4]) -> [P; 4] {
    let mut s = b;
    s.sort_by(|a, c| a[0].total_cmp(&c[0]));
    let (mut l, mut r) = ([s[0], s[1]], [s[2], s[3]]);
    l.sort_by(|a, c| a[1].total_cmp(&c[1]));
    r.sort_by(|a, c| a[1].total_cmp(&c[1]));
    [l[0], r[0], r[1], l[1]]
}

fn inside(poly: &[P; 4], x: f32, y: f32) -> bool {
    let mut neg = false;
    let mut pos = false;
    for i in 0..4 {
        let (a, b) = (poly[i], poly[(i + 1) % 4]);
        let c = (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
        neg |= c < -1e-3;
        pos |= c > 1e-3;
    }
    !(neg && pos)
}

/// Finds the text lines: boxes in pixels of the picture, in reading order.
fn find_boxes(img: &RgbImage) -> Result<Vec<[P; 4]>> {
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    let session = session(&S, DET)?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut s = 1.0f32;
    if w.min(h) < 64 {
        s = 64.0 / w.min(h) as f32;
    }
    let (mut nh, mut nw) = ((h as f32 * s) as usize, (w as f32 * s) as usize);
    if nh.max(nw) > 4000 {
        let s2 = 4000.0 / nh.max(nw) as f32;
        nh = (nh as f32 * s2) as usize;
        nw = (nw as f32 * s2) as usize;
    }
    let snap = |v: usize| ((v as f32 / 32.0).round_ties_even() as usize * 32).max(32);
    let (nh, nw) = (snap(nh), snap(nw));
    let small = to_u8_steps(resize_bilinear(&bgr_floats(img), w, h, 3, nw, nh));
    let (mean, std) = ([0.485f32, 0.456, 0.406], [0.229f32, 0.224, 0.225]);
    let mut data = vec![0f32; 3 * nw * nh];
    for i in 0..nw * nh {
        for c in 0..3 {
            data[c * nw * nh + i] = (small[i * 3 + c] - mean[c]) / std[c];
        }
    }
    let t = Tensor::from_array(([1usize, 3, nh, nw], data.into_boxed_slice()))?;
    let prob: Vec<f32> = {
        let mut g = session.lock().unwrap_or_else(|e| e.into_inner());
        let out = g.run(ort::inputs![t])?;
        out[0].try_extract_tensor::<f32>()?.1.to_vec()
    };
    if prob.len() < nw * nh {
        anyhow::bail!("the text finder returned a map of the wrong size");
    }
    // blobs of connected pixels above 0.3 (eight neighbours)
    let mut seen = vec![false; nw * nh];
    let mut boxes: Vec<[P; 4]> = Vec::new();
    for start in 0..nw * nh {
        if seen[start] || prob[start] <= 0.3 {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut pts: Vec<P> = Vec::new();
        while let Some(i) = stack.pop() {
            let (x, y) = (i % nw, i / nw);
            pts.push([x as f32, y as f32]);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                    if xx < 0 || yy < 0 || xx >= nw as i32 || yy >= nh as i32 {
                        continue;
                    }
                    let j = yy as usize * nw + xx as usize;
                    if !seen[j] && prob[j] > 0.3 {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if pts.len() < 4 {
            continue;
        }
        let Some((c, bw, bh, u)) = min_area_rect(&hull(pts)) else { continue };
        if bw.min(bh) < 3.0 {
            continue;
        }
        let q = corners(c, bw, bh, u);
        // score: mean probability inside the box
        let (x0, x1) = (q.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor().max(0.0) as usize, (q.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as usize).min(nw - 1));
        let (y0, y1) = (q.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor().max(0.0) as usize, (q.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as usize).min(nh - 1));
        let (mut sum, mut n) = (0f32, 0f32);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if inside(&q, x as f32, y as f32) {
                    sum += prob[y * nw + x];
                    n += 1.0;
                }
            }
        }
        if n == 0.0 || sum / n < 0.6 {
            continue;
        }
        // grown by area * 1.5 / perimeter on every side
        let d = (bw * bh) * 1.5 / (2.0 * (bw + bh));
        let g = corners(c, bw + 2.0 * d, bh + 2.0 * d, u);
        if (bw + 2.0 * d).min(bh + 2.0 * d) < 5.0 {
            continue;
        }
        let sc = |p: P| [(p[0] / nw as f32 * w as f32).clamp(0.0, w as f32), (p[1] / nh as f32 * h as f32).clamp(0.0, h as f32)];
        boxes.push(order([sc(g[0]), sc(g[1]), sc(g[2]), sc(g[3])]));
    }
    boxes.sort_by(|a, b| a[0][1].total_cmp(&b[0][1]).then(a[0][0].total_cmp(&b[0][0])));
    for k in 0..boxes.len().saturating_sub(1) {
        for j in (0..=k).rev() {
            if (boxes[j + 1][0][1] - boxes[j][0][1]).abs() < 10.0 && boxes[j + 1][0][0] < boxes[j][0][0] {
                boxes.swap(j, j + 1);
            } else {
                break;
            }
        }
    }
    Ok(boxes)
}

/// The four weights of the cubic kernel (a = -0.75, as OpenCV) for the pixels at -1, 0, 1, 2 round a point `t` past pixel 0.
fn cubic(t: f32) -> [f32; 4] {
    let a = -0.75f32;
    let k = |d: f32| {
        let d = d.abs();
        if d <= 1.0 {
            ((a + 2.0) * d - (a + 3.0)) * d * d + 1.0
        } else if d < 2.0 {
            ((a * d - 5.0 * a) * d + 8.0 * a) * d - 4.0 * a
        } else {
            0.0
        }
    };
    [k(1.0 + t), k(t), k(1.0 - t), k(2.0 - t)]
}

/// The line cut out of the picture (the quadrilateral straightened), blue, green, red floats and its size.
fn cut_out(img: &RgbImage, b: &[P; 4]) -> Option<(Vec<f32>, usize, usize)> {
    let d = |a: P, c: P| (a[0] - c[0]).hypot(a[1] - c[1]);
    let w = d(b[0], b[1]).max(d(b[2], b[3])) as usize;
    let h = d(b[0], b[3]).max(d(b[1], b[2])) as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    let px = |x: i64, y: i64, c: usize| img.get_pixel(x.clamp(0, iw - 1) as u32, y.clamp(0, ih - 1) as u32)[2 - c] as f32;
    let mut out = vec![0f32; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            // as OpenCV's perspective warp: the corners of the box are the corners of the straightened line
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let top = [b[0][0] + (b[1][0] - b[0][0]) * fx, b[0][1] + (b[1][1] - b[0][1]) * fx];
            let bot = [b[3][0] + (b[2][0] - b[3][0]) * fx, b[3][1] + (b[2][1] - b[3][1]) * fx];
            let (sx, sy) = (top[0] + (bot[0] - top[0]) * fy, top[1] + (bot[1] - top[1]) * fy);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (wx, wy) = (cubic(sx - x0), cubic(sy - y0));
            for c in 0..3 {
                let mut acc = 0f32;
                for (j, wj) in wy.iter().enumerate() {
                    let mut row = 0f32;
                    for (i, wi) in wx.iter().enumerate() {
                        row += wi * px(x0 as i64 + i as i64 - 1, y0 as i64 + j as i64 - 1, c);
                    }
                    acc += wj * row;
                }
                out[(y * w + x) * 3 + c] = acc.round().clamp(0.0, 255.0) / 255.0;
            }
        }
    }
    if h as f32 / w as f32 >= 1.5 {
        // turned text: read it sideways
        let mut r = vec![0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = (y, w - 1 - x);
                for c in 0..3 {
                    r[(ny * h + nx) * 3 + c] = out[(y * w + x) * 3 + c];
                }
            }
        }
        return Some((r, h, w));
    }
    Some((out, w, h))
}

fn recognise(crop: &(Vec<f32>, usize, usize)) -> Result<(String, f32, Vec<f32>, f32)> {
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    let session = session(&S, REC)?;
    let (px, w, h) = (&crop.0, crop.1, crop.2);
    let ratio = w as f32 / h as f32;
    let full = (48.0 * ratio.max(320.0 / 48.0)) as usize;
    let rw = ((48.0 * ratio).ceil() as usize).min(full).max(1);
    let small = to_u8_steps(resize_bilinear(px, w, h, 3, rw, 48));
    let mut data = vec![0f32; 3 * 48 * full];
    for y in 0..48 {
        for x in 0..rw {
            for c in 0..3 {
                data[c * 48 * full + y * full + x] = (small[(y * rw + x) * 3 + c] - 0.5) / 0.5;
            }
        }
    }
    let t = Tensor::from_array(([1usize, 3, 48, full], data.into_boxed_slice()))?;
    let mut g = session.lock().unwrap_or_else(|e| e.into_inner());
    let out = g.run(ort::inputs![t])?;
    let (shape, v) = out[0].try_extract_tensor::<f32>()?;
    let classes = *shape.last().unwrap_or(&0) as usize;
    let d = dict();
    if classes != d.len() {
        anyhow::bail!("the recogniser and its character list do not belong together ({classes} against {})", d.len());
    }
    let (mut text, mut sum, mut n, mut last) = (String::new(), 0f32, 0f32, 0usize);
    let mut xs = Vec::new();
    let steps = v.len() / classes;
    // the steps that hold the picture of the line; the rest is the padding on the right
    let used = (steps as f32 * rw as f32 / full as f32).max(1.0);
    for (k, step) in v.chunks(classes).enumerate() {
        let (idx, p) = step.iter().enumerate().fold((0, f32::MIN), |a, (i, &p)| if p > a.1 { (i, p) } else { a });
        if idx != 0 && idx != last {
            text.push_str(&d[idx]);
            xs.push(((k as f32 + 0.5) / used).min(1.0));
            sum += p;
            n += 1.0;
        }
        last = idx;
    }
    Ok((text, if n > 0.0 { sum / n } else { 0.0 }, xs, 1.0 / used))
}

/// OpenCV's bicubic scaling of one gray plane (replicate border), rounded to 8 bits.
fn resize_cubic_gray(src: &[u8], w: usize, h: usize, nw: usize, nh: usize) -> Vec<u8> {
    let mut out = vec![0u8; nw * nh];
    let (sx, sy) = (w as f32 / nw as f32, h as f32 / nh as f32);
    let at = |x: i64, y: i64| src[(y.clamp(0, h as i64 - 1) as usize) * w + x.clamp(0, w as i64 - 1) as usize] as f32;
    for y in 0..nh {
        let fy = (y as f32 + 0.5) * sy - 0.5;
        let (y0, wy) = (fy.floor(), cubic(fy - fy.floor()));
        for x in 0..nw {
            let fx = (x as f32 + 0.5) * sx - 0.5;
            let (x0, wx) = (fx.floor(), cubic(fx - fx.floor()));
            let mut acc = 0f32;
            for (j, wj) in wy.iter().enumerate() {
                for (i, wi) in wx.iter().enumerate() {
                    acc += wj * wi * at(x0 as i64 + i as i64 - 1, y0 as i64 + j as i64 - 1);
                }
            }
            out[y * nw + x] = acc.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// The line read by the second reader (gray, 64 high, as EasyOCR feeds it).
fn recognise_g2(crop: &(Vec<f32>, usize, usize)) -> Result<(String, f32, Vec<f32>, f32)> {
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    let session = crate::engines::ai::session_from_memory(&S, REC_G2)?;
    let (px, w, h) = (&crop.0, crop.1, crop.2);
    let gray: Vec<u8> = px
        .chunks(3)
        .map(|p| {
            let (b, g, r) = ((p[0] * 255.0).round() as u32, (p[1] * 255.0).round() as u32, (p[2] * 255.0).round() as u32);
            ((r * 4899 + g * 9617 + b * 1868 + 8192) >> 14) as u8
        })
        .collect();
    let nw = ((64.0 * w as f32 / h as f32).ceil() as usize).clamp(16, 20000);
    let small = resize_cubic_gray(&gray, w, h, nw, 64);
    let data: Vec<f32> = small.iter().map(|&v| (v as f32 / 255.0 - 0.5) / 0.5).collect();
    let t = Tensor::from_array(([1usize, 1, 64, nw], data.into_boxed_slice()))?;
    let mut g = session.lock().unwrap_or_else(|e| e.into_inner());
    let out = g.run(ort::inputs![t])?;
    let (shape, v) = out[0].try_extract_tensor::<f32>()?;
    let classes = *shape.last().unwrap_or(&0) as usize;
    let d = dict_g2();
    if classes != d.len() {
        anyhow::bail!("the second reader and its character list do not belong together ({classes} against {})", d.len());
    }
    let steps = (v.len() / classes).max(1) as f32;
    let (mut text, mut sum, mut n, mut last) = (String::new(), 0f32, 0f32, 0usize);
    let mut xs = Vec::new();
    for (k, step) in v.chunks(classes).enumerate() {
        let (idx, p) = step.iter().enumerate().fold((0, f32::MIN), |a, (i, &p)| if p > a.1 { (i, p) } else { a });
        if idx != 0 && idx != last {
            text.push_str(&d[idx]);
            xs.push(((k as f32 + 0.5) / steps).min(1.0));
            sum += p.exp();
            n += 1.0;
        }
        last = idx;
    }
    Ok((text, if n > 0.0 { sum / n } else { 0.0 }, xs, 1.0 / steps))
}

/// Every line of readable text in the picture. Nothing read here is logged or stored.
pub fn read(img: &RgbImage) -> Result<Vec<Line>> {
    let mut out = Vec::new();
    for b in find_boxes(img)? {
        let Some(crop) = cut_out(img, &b) else { continue };
        let latin = recognise(&crop)?;
        // the Latin reader cannot write most Vietnamese letters: where the second reader wrote one, its line is the one shown,
        // and the other reading is kept to search as well
        let (got, other) = match recognise_g2(&crop) {
            Ok(g2) if has_letter_only_g2_writes(&g2.0) => (g2, Some(latin)),
            Ok(g2) => (latin, Some(g2)),
            Err(_) => (latin, None),
        };
        let (text, score, xs, step) = got;
        // a line read turned has its characters along the other side: give its whole box
        let turned = {
            let d = |a: P, c: P| (a[0] - c[0]).hypot(a[1] - c[1]);
            d(b[0], b[3]) / d(b[0], b[1]).max(1.0) >= 1.5
        };
        let alt = other.map(|(t, _, x, st)| (t, if turned { Vec::new() } else { x }, st));
        out.push(Line { text, quad: b, score, xs: if turned { Vec::new() } else { xs }, step, alt });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need() {
        // the tests run side by side; one of them installs the add-on
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        crate::testdir::need_add_on("ai", Some(REC));
        crate::testdir::need_add_on("ai", Some(DET));
    }

    #[test]
    fn the_character_list_fits_the_recogniser() {
        // 836 characters, the blank in front and the space behind: 838 outputs
        assert_eq!(dict().len(), 838);
        assert_eq!(dict()[0], "");
        assert_eq!(dict()[837], " ");
    }

    #[test]
    fn the_latin_list_lacks_the_vietnamese_letters_it_is_said_to_lack() {
        let vi = "àáảãạăằắẳẵặâầấẩẫậèéẻẽẹêềếểễệìíỉĩịòóỏõọôồốổỗộơờớởỡợùúủũụưừứửữựỳýỷỹỵđ";
        let all: Vec<char> = vi.chars().chain(vi.to_uppercase().chars()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let missing = all.iter().filter(|c| !dict().iter().any(|d| d.chars().eq([**c]))).count();
        assert_eq!(all.len(), 134);
        assert_eq!(missing, LATIN_LACKS_VIETNAMESE);
    }

    #[test]
    fn a_printed_line_is_read() {
        need();
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr-line.png");
        let img = image::open(p).unwrap().to_rgb8();
        let lines = read(&img).unwrap();
        let all: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        assert!(all.contains("Invoice 20418 is due in thirty days"), "{all}");
        let r = lines[0].rect(img.width(), img.height());
        assert!(r[0] >= 0.0 && r[2] > 0.3 && r[1] + r[3] <= 1.0, "{r:?}");
    }

    #[test]
    fn vietnamese_letters_with_tone_marks_are_read() {
        need();
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr-vi.png");
        let lines = read(&image::open(p).unwrap().to_rgb8()).unwrap();
        let all: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        assert!(all.contains("Nguyễn Văn") && all.contains("phường Tân Định"), "{all}");
        assert!(all.contains("Hóa đơn số 20418") && all.contains("ba mươi ngày"), "{all}");
    }

    #[test]
    fn the_second_reader_runs_and_writes_the_marks() {
        need();
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr-vi.png");
        let img = image::open(p).unwrap().to_rgb8();
        let boxes = find_boxes(&img).unwrap();
        assert_eq!(boxes.len(), 2);
        let crop = cut_out(&img, &boxes[0]).unwrap();
        let (text, score, xs, _) = recognise_g2(&crop).unwrap();
        assert!(text.contains("Nguyễn") && text.contains("Tân Định"), "{text}");
        assert!(score > 0.5 && xs.len() == text.chars().count());
    }

    #[test]
    fn the_second_reader_list_fits_its_model() {
        // 351 characters and the blank in front
        assert_eq!(dict_g2().len(), 352);
        assert!(has_letter_only_g2_writes("Nguyễn") && !has_letter_only_g2_writes("Nguyen Van, 2024"));
    }

    #[test]
    fn a_blank_picture_has_no_lines_and_a_tiny_one_does_not_panic() {
        need();
        assert!(read(&RgbImage::from_pixel(300, 200, image::Rgb([255, 255, 255]))).unwrap().is_empty());
        let _ = read(&RgbImage::from_pixel(1, 1, image::Rgb([0, 0, 0]))).unwrap();
        let _ = read(&RgbImage::from_pixel(9, 700, image::Rgb([0, 0, 0]))).unwrap();
    }

    /// Writes what this reader makes of every picture in a folder, to compare with the makers' recipe run in Python.
    /// ROTAE_OCR_IN: folder with .png files; ROTAE_OCR_OUT: the json to write.
    #[test]
    #[ignore]
    fn dump_for_parity() {
        need();
        let (inp, outp) = (std::env::var("ROTAE_OCR_IN").unwrap(), std::env::var("ROTAE_OCR_OUT").unwrap());
        let mut names: Vec<_> = std::fs::read_dir(inp.as_str()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
        names.sort();
        let mut res = serde_json::Map::new();
        for p in names {
            let img = image::open(&p).unwrap().to_rgb8();
            let lines: Vec<_> = read(&img).unwrap().into_iter().map(|l| serde_json::json!({"box": l.quad, "text": l.text, "score": l.score})).collect();
            res.insert(p.file_name().unwrap().to_string_lossy().into_owned(), lines.into());
        }
        std::fs::write(outp, serde_json::to_string(&res).unwrap()).unwrap();
    }

    /// Reads every picture of a folder (truth.json lists the secret in each) and writes one line per picture: the file,
    /// then every kind of hit with "covers" when it lies on the secret and "elsewhere" when not. For the report on hits and
    /// false alarms per rule. ROTAE_RULES_PICS: the folder; ROTAE_RULES_OUT: the file to write.
    #[test]
    #[ignore]
    fn rules_on_pictures() {
        need();
        let (dir, outp) = (std::env::var("ROTAE_RULES_PICS").unwrap(), std::env::var("ROTAE_RULES_OUT").unwrap());
        let truth: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(format!("{dir}/truth.json")).unwrap()).unwrap();
        let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
        let close = |a: &str, b: &str| {
            let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            if a.len().abs_diff(b.len()) > 2 {
                return false;
            }
            let mut p: Vec<usize> = (0..=b.len()).collect();
            for (i, x) in a.iter().enumerate() {
                let mut c = vec![i + 1];
                for (j, y) in b.iter().enumerate() {
                    c.push((p[j + 1] + 1).min(c[j] + 1).min(p[j] + usize::from(x != y)));
                }
                p = c;
            }
            p[b.len()] <= 2
        };
        let mut out = String::new();
        for t in truth {
            let file = t["file"].as_str().unwrap();
            let secret = key(t["secret"].as_str().unwrap());
            let img = image::open(format!("{dir}/{file}")).unwrap().to_rgb8();
            let mut found = Vec::new();
            for line in read(&img).unwrap() {
                for text in std::iter::once(line.text.as_str()).chain(line.alt.as_ref().map(|a| a.0.as_str())) {
                    for (hit, looks) in crate::clean::rules::find_read(text) {
                        let h = key(&text[hit.range.clone()]);
                        let covers = !secret.is_empty() && (h.contains(&secret) || close(&h, &secret));
                        found.push(format!("{}{}:{}", hit.kind, if looks { " (looks like)" } else { "" }, if covers { "covers" } else { "elsewhere" }));
                    }
                }
            }
            out.push_str(&format!("{file}\t{}\n", found.join(";")));
        }
        std::fs::write(outp, out).unwrap();
    }
}
