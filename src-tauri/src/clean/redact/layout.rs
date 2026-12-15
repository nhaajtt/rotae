//! A line with a covered text is laid out anew. Its new layout is a function of what stays visible and of the page
//! (margins, columns, page size, the other lines), and of nothing else: no width of a covered text, no old place that
//! follows from it, no secret number.
//!
//! What is written for such a line:
//! - Every cover on a line has the same length, three em of the covered text's size, however long the covered text
//!   was. The visible letters that follow stand behind it (with a space of the font where there was a gap).
//! - The visible letters of a line fall into groups (no covered letter and no gap of an em or more inside). A group is
//!   written word by word with the spaces of the font; the letter spacing and word spacing of the page are not kept (a
//!   letter spacing that an untouched line uses too is a style and stays). Kerns inside words stay.
//! - Where the line starts is read from the page, in this order: the first item stands where other lines start (left
//!   aligned: it stays there); the last item stands where other lines end (right aligned: the line is laid out from
//!   there leftwards); the middle of the line is the middle of the page or of other lines (centred: the new line is
//!   centred there); the first and the last item both stand at such places (justified or a full line: the groups stand
//!   from both sides and the cover fills what is between, which is the width of the line minus the visible text).
//!   "Other lines" are untouched ones and touched ones with a different covered text: the same covered text twice
//!   proves nothing, and an end is one of a full line only when no line with the same start runs on further. Columns (a gap of an em, or half an em where other lines start) go by themselves; beside a covered text the size of a gap
//!   follows from the covered text, so there a column begins only where other lines show one (a start or an end of
//!   at least two of them).
//! - A covered text that stands alone in its part of the line (a cell) is covered over its column as the other lines
//!   show it: from the first start to the last end of the lines that start where it starts, end where it ends or
//!   have their middle at its middle. In a column of entries of one width the covered entry meets both the starts and
//!   the ends of the others; an entry of another width meets only one of them; both give the same column.
//! - A line, or a column of it, that none of this fits is covered whole, from the left to the right edge of the text
//!   area of the page, and the result says how many and why.
//! - Room: to the margin of the page or the next column. Not enough for three em: the cover is shorter, down to one em;
//!   then the spaces of the line narrower, down to 0.2 em; then the line is covered whole. Every one of these choices
//!   looks only at visible widths.
//!
//! What still can be said about a covered text: which words stand on a line shows that the covered text fitted there.
//! On full lines, and more so on many of them with the same name, this bounds its length. A table column made to fit
//! its longest word shows it too. "Cover whole lines" closes the first. Where the alignment of a part of a line is
//! read from the places of its own ends, an end that by chance falls on a place two other lines share (to
//! a twentieth of a point) can choose another reading than the other widths do.

use super::content::{mul, Gl, Rect, Unsure};

fn unsure<T>(why: &str) -> Result<T, Unsure> {
    Err(Unsure(why.to_string()))
}

/// Length of every cover, in em of the covered text.
const COVER: f64 = 3.0;
/// The shortest cover that is still drawn, in em.
const COVER_MIN: f64 = 1.0;
/// The narrowest space of a line when there is no room otherwise, in em.
const SPACE_MIN: f64 = 0.2;
/// A gap inside a group smaller than this is a kern; a bigger one is a space.
const KERN: f64 = 0.15;
/// A kern smaller than this, in em, is the rounding of the program that wrote the page: it is not kept.
pub const KERN_KEEP: f64 = 0.008;
/// A gap of this size or more begins a new group (a column).
const COLUMN: f64 = 1.0;
/// The smallest gap before a letter that stands where other lines start which is the gap between two columns.
const GUTTER: f64 = 0.5;
/// Two items keep at least this much between them, in em.
const CLEAR: f64 = 0.1;
/// How much wider than the other spaces of its line a space after a full stop can be.
const STOP_STRETCH: f64 = 3.2;
/// A band of "Cover whole lines" starts this far inside the page edge.
pub const INSET: f64 = 18.0;
/// Fallback for the width of a space, in thousandths of the size.
const SPACE: f64 = 280.0;
/// How exactly places must agree to count as the same place, in points: a little more than a twentieth of a point,
/// the unit in which LibreOffice places the ends of justified lines (so one line can end a twentieth later than the
/// others).
const SAME: f64 = 0.06;
/// How far the middle of a line may lie from the middle of the page, in points.
const MIDDLE: f64 = 0.25;

/// What is written for one letter of a line that was laid out anew.
#[derive(Clone, Copy, Default)]
pub struct Out {
    pub moved: bool,
    /// Where the letter starts along its line (points of the page).
    pub x: f64,
    /// The move of the letter along its text, in text space units.
    pub shift: f64,
    /// Points of the page per text space unit.
    pub n: f64,
    /// The letter spacing that is written for it.
    pub tc: f64,
}

pub struct Cover {
    pub pts: [(f64, f64); 4],
}

/// What a path near a laid out line needs to know: where things were and where they are.
pub struct LineMap {
    pub dx: f64,
    pub dy: f64,
    /// The band across the line (across-line coordinate) in which a path counts as belonging to the line.
    pub plo: f64,
    pub phi: f64,
    pub em: f64,
    /// Old and new place along the line of the ends of groups: the start and the end of each.
    pub bounds: Vec<(f64, f64)>,
    /// The same for the ends of the words inside the groups.
    pub words: Vec<(f64, f64)>,
    /// Old start, old end, new cover start and new cover end of every covered run.
    pub runs: Vec<(f64, f64, f64, f64)>,
}

#[derive(Default)]
pub struct Plan {
    /// Which text objects are written anew.
    pub touched: Vec<bool>,
    pub out: Vec<Vec<Out>>,
    /// Letters of a line that is covered whole: they go.
    pub drop: Vec<Vec<bool>>,
    /// Spaces at the edge of a covered text that a box touched: they stay.
    pub keep: Vec<Vec<bool>>,
    pub covers: Vec<Cover>,
    pub lines: Vec<LineMap>,
    pub tc_style: Vec<f64>,
    pub tw_style: Vec<f64>,
    /// Which asked box held at least one letter.
    pub box_letters: Vec<bool>,
    /// Where the letters of the changed lines now stand, and how many letters other than spaces stay inside them.
    pub count_bands: Vec<Rect>,
    pub expected_in_bands: usize,
    /// Letters of these lines that are gone.
    pub gone_in_bands: usize,
    /// One entry for every line that was covered whole because it could not be laid out, and why.
    pub whole: Vec<String>,
}

impl Plan {
    pub fn tc_ok(&self, v: f64) -> bool {
        v == 0.0 || self.tc_style.iter().any(|s| (s - v).abs() < 1e-9)
    }

    pub fn tw_ok(&self, v: f64) -> bool {
        v == 0.0 || self.tw_style.iter().any(|s| (s - v).abs() < 1e-9)
    }
}

struct P {
    o: usize,
    k: usize,
    ang: i64,
    perp: f64,
    along: f64,
    n: f64,
    fsp: f64,
    dx: f64,
    dy: f64,
}

/// One letter of a line, read in the order along the line.
struct Gm<'a> {
    p: &'a P,
    g: &'a Gl,
    x: f64,
    /// The advance as it was drawn, with letter and word spacing.
    adv: f64,
    /// The advance without them (except a letter spacing that is a style).
    nat: f64,
    em: f64,
    cut: bool,
    tck: f64,
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Group,
    Run,
}

struct Item {
    kind: Kind,
    lo: usize,
    hi: usize,
}

/// A place on the page: direction of the line, place along it, and which line (class) it belongs to. Untouched lines
/// each have a class of their own; touched lines with the same covered text share one.
type Spot = (i64, f64, i64);

/// A place where at least two other lines (of other classes than `own`) have a start, an end or a middle.
fn anchor(list: &[Spot], ang: i64, x: f64, own: i64, tol: f64) -> Option<f64> {
    let hit: Vec<&Spot> = list.iter().filter(|a| a.0 == ang && a.2 != own && (a.1 - x).abs() <= tol).collect();
    let mut ids: Vec<i64> = hit.iter().map(|a| a.2).collect();
    ids.sort_unstable();
    ids.dedup();
    (ids.len() >= 2).then(|| hit[0].1)
}

/// A kern between two letters of a group as the copy writes it: a program rounds the place of every letter, so a kern
/// below eight thousandths of an em says where the line had run before it (on the covered text) and is no kern; the
/// others are kept to a ten-thousandth of an em.
fn kept_kern(v: f64, em: f64) -> f64 {
    if v.abs() < KERN_KEEP * em {
        0.0
    } else {
        (v / em * 1e4).round() / 1e4 * em
    }
}

/// The column of a covered text that stands alone in its part of a line, as the other lines show it: from the first
/// start to the last end of the lines that start where it starts, end where it ends or have their middle where it
/// has its middle (each counted when lines of at least two other classes do). Its own start, end and middle follow
/// from its width unless the alignment is known; so the cover must not depend on which of them met a place of the
/// page. In a column of entries of one width (numbers, codes, dates) the covered entry meets the starts and the
/// ends of the others at once; any other entry meets only one of them: both give the column.
fn column_of(ctx: &Ctx, ang: i64, s: f64, e: f64, own: i64) -> Option<(f64, f64)> {
    let mid = (s + e) / 2.0;
    let n = ctx.starts.len();
    let pick = |test: &dyn Fn(usize) -> bool| -> Vec<usize> {
        let v: Vec<usize> = (0..n).filter(|&i| ctx.starts[i].0 == ang && ctx.starts[i].2 != own && test(i)).collect();
        let mut ids: Vec<i64> = v.iter().map(|&i| ctx.starts[i].2).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() >= 2 {
            v
        } else {
            Vec::new()
        }
    };
    let mut all = pick(&|i| (ctx.starts[i].1 - s).abs() <= SAME);
    all.extend(pick(&|i| (ctx.ends[i].1 - e).abs() <= SAME));
    all.extend(pick(&|i| (ctx.mids[i].1 - mid).abs() <= MIDDLE));
    if all.is_empty() {
        return None;
    }
    let a = all.iter().map(|&i| ctx.starts[i].1).fold(f64::MAX, f64::min);
    let z = all.iter().map(|&i| ctx.ends[i].1).fold(f64::MIN, f64::max);
    Some((a, z))
}

fn space_page(g: &Gl, p: &P) -> f64 {
    let w = if g.spw > 0.0 { g.spw } else { SPACE };
    w / 1000.0 * g.st.fs.abs() * g.st.th * p.n
}

/// The extent of a rectangle along a direction.
pub fn along_range(r: &Rect, dx: f64, dy: f64) -> (f64, f64) {
    let v = [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])].map(|(x, y)| dx * x + dy * y);
    (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max))
}

pub fn frame_to_page(dx: f64, dy: f64, x: f64, p: f64) -> (f64, f64) {
    (x * dx - p * dy, x * dy + p * dx)
}

/// The gaps between the letters of a line that are not part of the advance of a letter, and which of them are the glue
/// of a justified line: a wide gap between two visible letters that another such gap of the line equals is glue (set
/// to the width of a space), no column. A gap beside a covered letter is never judged by its size: how wide it is
/// follows from the covered text. After a full stop and the like some programs (TeX) stretch a space up to three times
/// as much as the others of the line: such a gap is glue too when it is no wider than that. The tuples are place,
/// advance, size, whether the letter is covered and whether it is such a mark.
fn gaps(xs: &[(f64, f64, f64, bool, bool)]) -> (Vec<f64>, Vec<bool>) {
    let n = xs.len();
    // what the program wrote as the place of a letter is rounded: a gap of a hundred-thousandth of an em is no gap
    let e: Vec<f64> = (0..n.saturating_sub(1))
        .map(|i| {
            let v = xs[i + 1].0 - (xs[i].0 + xs[i].1);
            // and a place is known to a ten-thousandth of an em at best
            let grid = 1e-4 * xs[i].2;
            if v.abs() < 5e-5 * xs[i].2 {
                0.0
            } else {
                (v / grid).round() * grid
            }
        })
        .collect();
    let seen = |i: usize| !xs[i].3 && !xs[i + 1].3;
    let same = |i: usize| (0..e.len()).any(|j| j != i && seen(j) && (e[j] - e[i]).abs() <= 0.05_f64.max(0.003 * e[i].abs()));
    let after_stop = |i: usize| {
        let least = (0..e.len()).filter(|&j| j != i && seen(j) && !xs[j].4 && e[j] >= KERN * xs[j].2).map(|j| e[j]).fold(f64::MAX, f64::min);
        xs[i].4 && least < f64::MAX && e[i] <= STOP_STRETCH * least && !super::planted("no_stop_glue")
    };
    let glue: Vec<bool> = (0..e.len()).map(|i| seen(i) && e[i] >= COLUMN * xs[i].2 && (same(i) || after_stop(i))).collect();
    (e, glue)
}

/// Start and end of every column of a line, as the other lines see it.
fn spans_of(objs: &[Vec<Gl>], line: &[P]) -> Vec<(f64, f64)> {
    let xs: Vec<(f64, f64, f64, bool, bool)> = line
        .iter()
        .map(|p| {
            let g = &objs[p.o][p.k];
            (p.along, g.adv / 1000.0 * g.st.fs * g.st.th * p.n, p.fsp, g.hit, g.stop)
        })
        .collect();
    let (e, glue) = gaps(&xs);
    let (mut v, mut s) = (Vec::new(), 0);
    for i in 0..xs.len() {
        if i + 1 == xs.len() || (e[i] >= COLUMN * xs[i].2 && !glue[i]) {
            v.push((xs[s].0, xs[i].0 + xs[i].1));
            s = i + 1;
        }
    }
    v
}

/// Whether the small kerns between the letters of a word carry the rounding of the program: TeX and Word write whole
/// numbers that make good what was rounded before, so they follow from everything that stands before them on the line,
/// the covered text too. It is seen on the lines without a covered text: there the same two letters have different
/// kerns. Kerns with fractions, or the same ones every time, are those of the font; with nothing to see it is assumed.
fn rough_kerns(objs: &[Vec<Gl>], lines: &[Vec<P>], touched: &[bool]) -> bool {
    type Pair<'a> = (&'a [u8], &'a [u8], &'a [u8]);
    let mut pairs: std::collections::BTreeMap<Pair, Vec<f64>> = Default::default();
    for (line, _) in lines.iter().zip(touched).filter(|(_, t)| !**t) {
        for w in line.windows(2) {
            let (a, b) = (&objs[w[0].o][w[0].k], &objs[w[1].o][w[1].k]);
            if w[0].o == w[1].o && w[0].k + 1 == w[1].k && !b.fresh && !a.blank && !b.blank && b.kern.abs() < KERN * 1000.0 {
                pairs.entry((&a.st.font, &a.bytes, &b.bytes)).or_default().push(b.kern);
            }
        }
    }
    if pairs.values().any(|v| v.iter().any(|k| (k - v[0]).abs() > 0.3)) {
        return true;
    }
    !pairs.values().any(|v| v[0] != 0.0 && (v.len() > 1 || v[0].fract() != 0.0))
}

/// The kern of the font behind a rounded one, as well as it can be told: nothing below a quarter of a point (what Word
/// rounds), else the nearest fortieth of an em (the kerns of TeX's fonts are such steps).
fn smooth(e: f64, em: f64) -> f64 {
    if e.abs() < 0.24 {
        0.0
    } else {
        (e / em * 40.0).round() / 40.0 * em
    }
}

struct Ctx<'a> {
    boxes: &'a [Rect],
    page: Rect,
    whole_mode: bool,
    starts: Vec<Spot>,
    ends: Vec<Spot>,
    mids: Vec<Spot>,
    /// Start and end of every untouched line, for the margins of the text.
    plain: Vec<(i64, f64, f64)>,
    /// The small kerns of this program carry its rounding.
    rough: bool,
}

/// A cover not yet drawn: along the line, and the band across it.
struct Pending {
    ang: i64,
    dx: f64,
    dy: f64,
    l: f64,
    r: f64,
    plo: f64,
    phi: f64,
}

/// Reads all letters of the page and decides, for every line that has a covered letter, where each visible piece of
/// it starts, and what is drawn over each covered text.
pub fn plan_page(objs: &mut [Vec<Gl>], boxes: &[Rect], page: Rect, whole_mode: bool) -> Result<Plan, Unsure> {
    // the space of a font is known from the font only where a space of it stays on the page: a cut font lists the
    // letters it was made with, and when the only space of a font is in the covered text, its list says so
    if !super::planted("space_from_font") {
        let kept: Vec<(Vec<u8>, u64)> = objs.iter().flatten().filter(|g| g.blank && !g.removed()).map(|g| (g.st.font.clone(), g.spw.to_bits())).collect();
        for g in objs.iter_mut().flatten() {
            if !kept.iter().any(|(f, w)| *f == g.st.font && *w == g.spw.to_bits()) {
                g.spw = 0.0;
            }
        }
    }
    let mut plan = Plan {
        touched: vec![false; objs.len()],
        out: objs.iter().map(|g| vec![Out::default(); g.len()]).collect(),
        drop: objs.iter().map(|g| vec![false; g.len()]).collect(),
        keep: objs.iter().map(|g| vec![false; g.len()]).collect(),
        box_letters: vec![false; boxes.len()],
        ..Plan::default()
    };
    let mut v: Vec<P> = Vec::new();
    for (o, gl) in objs.iter().enumerate() {
        for (k, g) in gl.iter().enumerate() {
            if g.hidden {
                continue;
            }
            let m = mul(&g.tm, &g.ctm);
            let n = m[0].hypot(m[1]);
            if !(n.is_finite() && n > 1e-9) {
                return unsure("a text matrix that cannot be used");
            }
            let (dx, dy) = (m[0] / n, m[1] / n);
            let mut a = dy.atan2(dx);
            if a <= -std::f64::consts::PI + 1e-3 {
                a += 2.0 * std::f64::consts::PI;
            }
            v.push(P { o, k, ang: (a * 100.0).round() as i64, perp: -dy * m[4] + dx * m[5], along: dx * m[4] + dy * m[5], n, fsp: g.st.fs.abs() * n, dx, dy });
        }
    }
    v.sort_by(|a, b| (a.ang, a.perp).partial_cmp(&(b.ang, b.perp)).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines: Vec<Vec<P>> = Vec::new();
    {
        let mut it = v.into_iter().peekable();
        while let Some(first) = it.next() {
            let mut line = vec![first];
            while let Some(nx) = it.peek() {
                let last = line.last().expect("a line has a letter");
                if nx.ang == last.ang && nx.perp - last.perp <= 0.1 * nx.fsp.max(last.fsp) {
                    line.push(it.next().expect("peeked"));
                } else {
                    break;
                }
            }
            line.sort_by(|a, b| (a.along, a.o, a.k).partial_cmp(&(b.along, b.o, b.k)).unwrap_or(std::cmp::Ordering::Equal));
            lines.push(line);
        }
    }
    // A space at the edge of a covered text stays: whether a box reaches the space beside a letter depends on how the
    // two letters are kerned, so it would say something about the covered letter. Only spaces between two covered
    // letters go with them (a covered text of several words is one run).
    for line in &lines {
        let mut i = 0;
        while i < line.len() {
            if !objs[line[i].o][line[i].k].hit {
                i += 1;
                continue;
            }
            let mut j = i;
            while j + 1 < line.len() && objs[line[j + 1].o][line[j + 1].k].hit {
                j += 1;
            }
            let (mut a, mut z) = (i, j + 1);
            while a < z && objs[line[a].o][line[a].k].blank {
                a += 1;
            }
            while z > a && objs[line[z - 1].o][line[z - 1].k].blank {
                z -= 1;
            }
            for (n, p) in line.iter().enumerate().take(j + 1).skip(i) {
                if n < a || n >= z {
                    let g = &mut objs[p.o][p.k];
                    g.hit = false;
                    g.boxes.clear();
                    plan.keep[p.o][p.k] = true;
                }
            }
            i = j + 1;
        }
    }
    for (o, gl) in objs.iter().enumerate() {
        for g in gl {
            for &b in &g.boxes {
                plan.box_letters[b] = true;
            }
            if g.hit || g.hidden {
                plan.touched[o] = true;
            }
        }
    }
    let objs: &[Vec<Gl>] = objs;
    let touched_line: Vec<bool> = lines.iter().map(|l| l.iter().any(|p| objs[p.o][p.k].hit)).collect();
    // the class of a line: untouched lines each their own, touched lines by what is covered on them
    let mut texts: Vec<Vec<u16>> = Vec::new();
    let cls: Vec<i64> = lines
        .iter()
        .enumerate()
        .map(|(li, l)| {
            if !touched_line[li] || super::planted("anchor_same_text") {
                return -(li as i64) - 1;
            }
            let mut k: Vec<u16> = Vec::new();
            let mut open = false;
            for p in l {
                let g = &objs[p.o][p.k];
                if g.hit {
                    k.extend(g.bytes.iter().map(|b| *b as u16));
                    open = true;
                } else if open {
                    k.push(256);
                    open = false;
                }
            }
            match texts.iter().position(|t| *t == k) {
                Some(i) => i as i64,
                None => {
                    texts.push(k);
                    texts.len() as i64 - 1
                }
            }
        })
        .collect();
    // what the lines of the page show: styles and places that belong to the page
    let mut ctx = Ctx {
        boxes,
        page,
        whole_mode,
        starts: Vec::new(),
        ends: Vec::new(),
        mids: Vec::new(),
        plain: Vec::new(),
        rough: rough_kerns(objs, &lines, &touched_line) && !super::planted("fine_kerns"),
    };
    for (li, line) in lines.iter().enumerate() {
        if !touched_line[li] {
            for p in line {
                let g = &objs[p.o][p.k];
                plan.tc_style.push(g.st.tc);
                plan.tw_style.push(g.st.tw);
            }
        }
        for (s, e) in spans_of(objs, line) {
            ctx.starts.push((line[0].ang, s, cls[li]));
            ctx.ends.push((line[0].ang, e, cls[li]));
            ctx.mids.push((line[0].ang, (s + e) / 2.0, cls[li]));
            if !touched_line[li] {
                ctx.plain.push((line[0].ang, s, e));
            }
        }
    }
    let mut pend: Vec<Pending> = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        if !touched_line[li] {
            continue;
        }
        for p in line {
            plan.touched[p.o] = true;
        }
        lay_line(objs, line, &ctx, cls[li], &mut plan, &mut pend)?;
    }
    // the covers: height from the font, kept off the lines beside them (those stand at their new places now)
    let others: Vec<(i64, f64, f64, f64, f64)> = lines
        .iter()
        .flat_map(|l| {
            l.iter().filter(|p| !plan.drop[p.o][p.k] && !objs[p.o][p.k].hit).map(|p| {
                let g = &objs[p.o][p.k];
                let o = plan.out[p.o][p.k];
                let x0 = if o.moved { o.x } else { p.along };
                (p.ang, p.perp, x0, x0 + g.adv / 1000.0 * g.st.fs * g.st.th * p.n, p.fsp)
            })
        })
        .collect();
    for c in pend {
        if c.r <= c.l {
            continue;
        }
        let (mut plo, mut phi) = (c.plo, c.phi);
        let ctr = (plo + phi) / 2.0;
        for &(a, pq, x0, x1, fq) in &others {
            if a != c.ang || pq == ctr || x1 < c.l || x0 > c.r {
                continue;
            }
            if pq > phi - 1e-9 && pq - 0.28 * fq < phi {
                phi = (pq - 0.28 * fq).max(ctr + 0.1 * (phi - plo));
            } else if pq < plo + 1e-9 && pq + 0.78 * fq > plo && pq < ctr {
                plo = (pq + 0.78 * fq).min(ctr - 0.1 * (phi - plo));
            }
        }
        let pts = [(c.l, plo), (c.r, plo), (c.r, phi), (c.l, phi)].map(|(x, p)| frame_to_page(c.dx, c.dy, x, p));
        plan.covers.push(Cover { pts });
    }
    // what a reader must find on the changed lines: the letters that stay, counted where they now stand
    plan.count_bands = plan.lines.iter().map(|l| l.count_band(&page)).collect();
    let (mut expected, mut gone) = (0, 0);
    for line in &lines {
        for p in line {
            let g = &objs[p.o][p.k];
            if g.blank {
                continue;
            }
            if g.hit || plan.drop[p.o][p.k] {
                gone += g.letters;
                continue;
            }
            let o = plan.out[p.o][p.k];
            let x = if o.moved { o.x } else { p.along };
            let (cx, cy) = frame_to_page(p.dx, p.dy, x + g.adv / 1000.0 * g.st.fs * g.st.th * p.n / 2.0, p.perp + 0.25 * p.fsp);
            if plan.count_bands.iter().any(|b| cx >= b[0] && cx <= b[2] && cy >= b[1] && cy <= b[3]) {
                expected += g.letters;
            }
        }
    }
    plan.expected_in_bands = expected;
    plan.gone_in_bands = gone;
    Ok(plan)
}

/// How a column of a line is placed.
#[derive(Clone, Copy)]
enum Al {
    /// The first item starts here.
    Left(f64),
    /// The last item ends here.
    Right(f64),
    /// The middle of the line is here.
    Centre(f64),
    /// Both ends are here: the covers fill what is between.
    Fill(f64, f64),
    /// A covered text alone in its column, alignment unknown: the cover fills the free space between its neighbours.
    Free,
    /// Nothing fits.
    No(&'static str),
}

#[allow(clippy::too_many_lines)]
fn lay_line(objs: &[Vec<Gl>], line: &[P], ctx: &Ctx, me: i64, plan: &mut Plan, pend: &mut Vec<Pending>) -> Result<(), Unsure> {
    let exact_spaces = super::planted("exact_spaces");
    let gm: Vec<Gm> = line
        .iter()
        .map(|p| {
            let g = &objs[p.o][p.k];
            let tck = if (plan.tc_ok(g.st.tc) && g.st.tc != 0.0) || super::planted("exact_tc") { g.st.tc } else { 0.0 };
            let adv = g.adv / 1000.0 * g.st.fs * g.st.th * p.n;
            let nat = if exact_spaces { adv } else { (g.w / 1000.0 * g.st.fs + tck) * g.st.th * p.n };
            Gm { p, g, x: p.along, adv, nat, em: p.fsp, cut: g.hit, tck }
        })
        .collect();
    if gm.iter().any(|m| m.g.st.th != 1.0) {
        return unsure("text with a horizontal scale on a line with covered letters");
    }
    if gm.iter().any(|m| m.g.st.fs <= 0.0) {
        return unsure("text with a negative size on a line with covered letters");
    }
    let n = gm.len();
    let (dx, dy, ang) = (line[0].dx, line[0].dy, line[0].ang);
    let (pa, pz) = along_range(&ctx.page, dx, dy);
    // the gap after each letter that is not part of its own advance
    let (mut e, glue) = gaps(&gm.iter().map(|m| (m.x, m.adv, m.em, m.cut, m.g.stop)).collect::<Vec<_>>());
    // some programs take the letter or word spacing of the page back with a kern behind a letter (2.75 em of word
    // spacing, then 2.75 em back): only what is left of the kern counts where that spacing is not kept
    for i in 0..e.len() {
        if e[i] < -KERN * gm[i].em && gm[i].adv > gm[i].nat {
            e[i] = (e[i] + gm[i].adv - gm[i].nat).min(0.0);
        }
    }
    // a small gap beside a space is the stretch of a justified line (or a kern of the pair): how much a line was stretched
    // follows from the covered text, so the spaces are the spaces of the font
    for i in 0..e.len() {
        if (gm[i].g.blank || gm[i + 1].g.blank) && e[i].abs() < KERN * gm[i].em {
            e[i] = 0.0;
        } else if ctx.rough && e[i].abs() < KERN * gm[i].em {
            e[i] = smooth(e[i], gm[i].em);
        }
    }
    if e.iter().zip(&gm).any(|(e, m)| *e < -KERN * m.em - 0.01 - (m.tck * m.g.st.th * m.p.n).max(0.0)) {
        return unsure("letters that run backwards on a line with covered letters");
    }
    // a space at the end of a line can hang into the gap between two columns and make it look smaller than an em, or a
    // line a little too long comes near the next: where other lines start, half an em from the last letter is enough
    let gutter = |i: usize| {
        let Some(j) = (0..=i).rev().find(|j| !gm[*j].g.blank) else { return false };
        j < i
            && !gm[j].cut
            && !gm[i + 1].g.blank
            && gm[i + 1].x - gm[j].x - gm[j].nat >= GUTTER * gm[j].em
            && anchor(&ctx.starts, ang, gm[i + 1].x, me, SAME).is_some()
            && !super::planted("small_gutter")
    };
    let wide_gap = |i: usize| (e[i] >= COLUMN * gm[i].em && !glue[i]) || gutter(i);
    // the margins of the text, as the page shows them
    let lm = ctx.plain.iter().filter(|p| p.0 == ang).map(|p| p.1).fold(pa + INSET, f64::min);
    let rm = ctx.plain.iter().filter(|p| p.0 == ang).map(|p| p.2).fold(pz - INSET, f64::max);
    // the line is covered whole: every letter goes and one band is drawn from edge to edge of the text area
    let whole = |why: Option<&str>, plan: &mut Plan, pend: &mut Vec<Pending>| {
        for m in &gm {
            plan.drop[m.p.o][m.p.k] = true;
        }
        let (mut plo, mut phi) = (f64::MAX, f64::MIN);
        for m in &gm {
            let (g, p) = (m.g, m.p);
            plo = plo.min(p.perp + (g.desc / 1000.0 * g.st.fs + g.st.rise) * p.n);
            phi = phi.max(p.perp + (g.asc / 1000.0 * g.st.fs + g.st.rise) * p.n);
        }
        let (l, r) = (pa + INSET, pz - INSET);
        let em = gm.iter().map(|m| m.em).fold(0.0, f64::max);
        let (lo, hi) = (gm[0].x, gm[n - 1].x + gm[n - 1].adv);
        let mut map = LineMap { dx, dy, plo: f64::MAX, phi: f64::MIN, em, bounds: Vec::new(), words: Vec::new(), runs: vec![(lo, hi, l, r)] };
        for m in &gm {
            map.plo = map.plo.min(m.p.perp);
            map.phi = map.phi.max(m.p.perp);
        }
        map.plo -= 0.5 * em;
        map.phi += 1.3 * em;
        plan.lines.push(map);
        pend.push(Pending { ang, dx, dy, l, r, plo, phi });
        if let Some(w) = why {
            plan.whole.push(w.to_string());
        }
    };
    if ctx.whole_mode {
        whole(None, plan, pend);
        return Ok(());
    }
    // items: groups of visible letters and covered runs
    let mut items: Vec<Item> = Vec::new();
    for (i, m) in gm.iter().enumerate() {
        let kind = if m.cut { Kind::Run } else { Kind::Group };
        let fresh = match items.last() {
            None => true,
            Some(it) => it.kind != kind || (kind == Kind::Group && wide_gap(i - 1)),
        };
        if fresh {
            items.push(Item { kind, lo: i, hi: i });
        } else if let Some(it) = items.last_mut() {
            it.hi = i;
        }
    }
    let last = items.len() - 1;
    let space_glyph = |i: usize| gm[i].g.blank;
    let word_gap = |a: usize, b: usize| -> f64 {
        if e[a] >= KERN * gm[a].em && !space_glyph(a) && !space_glyph(b) {
            space_page(gm[a].g, gm[a].p)
        } else {
            0.0
        }
    };
    let old = |t: usize| (gm[items[t].lo].x, gm[items[t].hi].x + gm[items[t].hi].adv);
    // the line falls apart at its columns: a gap of an em or more between two groups, or beside a group that stands
    // at a place of the page; every other gap beside a covered text is a space
    let mut segs: Vec<(usize, usize)> = Vec::new();
    let mut a0 = 0;
    for t in 1..items.len() {
        let a = items[t - 1].hi;
        // beside a covered text the size of the gap follows from the covered text: there only places that other
        // lines show decide
        let split = match (items[t - 1].kind, items[t].kind) {
            (Kind::Run, Kind::Run) => false,
            (Kind::Run, Kind::Group) => anchor(&ctx.starts, ang, old(t).0, me, SAME).is_some(),
            (Kind::Group, Kind::Run) => anchor(&ctx.ends, ang, old(t - 1).1, me, SAME).is_some(),
            (Kind::Group, Kind::Group) => wide_gap(a),
        };
        if split {
            segs.push((a0, t - 1));
            a0 = t;
        }
    }
    segs.push((a0, last));
    // how each column is placed
    let centre = (pa + pz) / 2.0;
    let al: Vec<Al> = segs
        .iter()
        .map(|&(sa, sb)| {
            let (s_old, e_old) = (old(sa).0, old(sb).1);
            let has_run = items[sa..=sb].iter().any(|it| it.kind == Kind::Run);
            if sa == sb && items[sa].kind == Kind::Run && !super::planted("run_alone_aligned") {
                if let Some((a, z)) = column_of(ctx, ang, s_old, e_old, me) {
                    return Al::Fill(a, z);
                }
            }
            let st = anchor(&ctx.starts, ang, s_old, me, SAME);
            let en = anchor(&ctx.ends, ang, e_old, me, SAME);
            // where a line that starts at the same place runs on further, two ends at one place are chance (lines of a
            // ragged paragraph), not the edge of a column
            let edge = |a: f64, z: f64| {
                super::planted("chance_edge")
                    || !ctx.starts.iter().zip(&ctx.ends).any(|(s, e)| s.0 == ang && s.2 != me && (s.1 - a).abs() <= SAME && e.1 > z + 0.1 * gm[items[sa].lo].em)
            };
            match (st, en) {
                (Some(a), Some(z)) if has_run && edge(a, z) => Al::Fill(a, z),
                (Some(a), _) => Al::Left(a),
                (None, Some(z)) => Al::Right(z),
                (None, None) => {
                    let mid = (s_old + e_old) / 2.0;
                    if super::planted("old_start_centred") && has_run {
                        Al::Left(s_old)
                    } else if (mid - centre).abs() <= MIDDLE {
                        Al::Centre(centre)
                    } else if let Some(c) = anchor(&ctx.mids, ang, mid, me, MIDDLE) {
                        Al::Centre(c)
                    } else if sa == sb && items[sa].kind == Kind::Run {
                        Al::Free
                    } else {
                        Al::No("the alignment of a line with a covered text could not be told")
                    }
                }
            }
        })
        .collect();
    if let Some(Al::No(why)) = al.iter().find(|a| matches!(a, Al::No(_))) {
        whole(Some(why), plan, pend);
        return Ok(());
    }
    // the choices, from the most natural: the cover, then the spaces, as far as the room asks
    let space0 = space_page(gm[0].g, gm[0].p);
    let smin = (SPACE_MIN * gm[0].em / space0).min(1.0);
    let mut variants: Vec<(f64, f64)> = [COVER, 2.0, 1.5, COVER_MIN].iter().map(|c| (*c, 1.0)).collect();
    variants.extend([0.85, 0.7].iter().filter(|s| **s > smin).map(|s| (COVER_MIN, *s)));
    if smin < 1.0 {
        variants.push((COVER_MIN, smin));
    }
    // the letters of a group, one after the other with the spaces of the font
    let layout = |s: f64| -> (Vec<f64>, Vec<f64>) {
        let mut rel = vec![0.0; n];
        let mut width = vec![0.0; items.len()];
        for (t, it) in items.iter().enumerate() {
            if it.kind != Kind::Group {
                continue;
            }
            for j in it.lo..it.hi {
                let step = if exact_spaces {
                    e[j]
                } else if e[j] < KERN * gm[j].em {
                    kept_kern(e[j], gm[j].em)
                } else {
                    word_gap(j, j + 1) * s
                };
                let nat = if gm[j].g.blank && !exact_spaces { gm[j].nat * s } else { gm[j].nat };
                rel[j + 1] = rel[j] + nat + step;
            }
            let nl = if gm[it.hi].g.blank && !exact_spaces { gm[it.hi].nat * s } else { gm[it.hi].nat };
            width[t] = rel[it.hi] + nl;
        }
        (rel, width)
    };
    let gap = |t: usize, s: f64| -> f64 {
        let (a, b) = (items[t - 1].hi, items[t].lo);
        word_gap(a, b) * s
    };
    // start and end of every item for one choice; None when it does not fit
    let place = |cw: f64, s: f64| -> Option<Vec<(f64, f64)>> {
        let (_, width) = layout(s);
        let mut pos = vec![(f64::NAN, f64::NAN); items.len()];
        let mut prev_end: Option<f64> = None;
        for (k, &(sa, sb)) in segs.iter().enumerate() {
            let runs: Vec<usize> = (sa..=sb).filter(|t| items[*t].kind == Kind::Run).collect();
            let vis: f64 = (sa..=sb).filter(|t| items[*t].kind == Kind::Group).map(|t| width[t]).sum::<f64>() + (sa + 1..=sb).map(|t| gap(t, s)).sum::<f64>();
            let rw = |t: usize, fill: f64| if matches!(al[k], Al::Fill(..)) { fill } else { cw * gm[items[t].lo].em };
            let fill = match al[k] {
                Al::Fill(a, z) => (z - a - vis) / runs.len().max(1) as f64,
                _ => 0.0,
            };
            if let Al::Fill(..) = al[k] {
                if fill < COVER_MIN * gm[items[runs[0]].lo].em {
                    return None;
                }
            }
            if let Al::Free = al[k] {
                continue;
            }
            let total: f64 = vis + runs.iter().map(|t| rw(*t, fill)).sum::<f64>();
            let start = match al[k] {
                Al::Left(a) | Al::Fill(a, _) => a,
                Al::Right(z) => z - total,
                Al::Centre(c) => c - total / 2.0,
                _ => unreachable!(),
            };
            let mut x = start;
            for t in sa..=sb {
                if t > sa {
                    x += gap(t, s);
                }
                let w = if items[t].kind == Kind::Run { rw(t, fill) } else { width[t] };
                pos[t] = (x, x + w);
                x += w;
            }
            let clear = CLEAR * gm[items[sa].lo].em;
            if start < lm - 0.01 || x > rm + 0.01 || prev_end.is_some_and(|p| start < p + clear) {
                return None;
            }
            prev_end = Some(x);
        }
        Some(pos)
    };
    let Some((s, mut pos)) = variants.iter().find_map(|&(cw, s)| place(cw, s).map(|p| (s, p))) else {
        whole(Some("a line with a covered text had no room"), plan, pend);
        return Ok(());
    };
    // a covered text alone in its column, alignment unknown: the cover fills the free space between the neighbours
    for (k, &(sa, _)) in segs.iter().enumerate() {
        if !matches!(al[k], Al::Free) {
            continue;
        }
        let em = gm[items[sa].lo].em;
        let before = if k > 0 {
            if matches!(al[k - 1], Al::Free) {
                None
            } else {
                Some(pos[segs[k - 1].1].1 + CLEAR * em)
            }
        } else {
            Some(lm)
        };
        let after = if k + 1 < segs.len() {
            if matches!(al[k + 1], Al::Free) {
                None
            } else {
                Some(pos[segs[k + 1].0].0 - CLEAR * em)
            }
        } else {
            Some(rm)
        };
        match (before, after) {
            (Some(a), Some(z)) if z - a >= COVER_MIN * em => pos[sa] = (a, z),
            _ => {
                whole(Some("a covered text with no known place and no room beside it"), plan, pend);
                return Ok(());
            }
        }
    }
    // the letters of the groups
    let (rel, _) = layout(s);
    for (t, it) in items.iter().enumerate() {
        if it.kind != Kind::Group {
            continue;
        }
        for i in it.lo..=it.hi {
            let m = &gm[i];
            let x = pos[t].0 + rel[i];
            plan.out[m.p.o][m.p.k] = Out { moved: true, x, shift: (x - m.x) / m.p.n, n: m.p.n, tc: m.tck };
        }
    }
    // the covers
    let mut map = LineMap { dx, dy, plo: f64::MAX, phi: f64::MIN, em: gm.iter().map(|m| m.em).fold(0.0, f64::max), bounds: Vec::new(), words: Vec::new(), runs: Vec::new() };
    for m in &gm {
        map.plo = map.plo.min(m.p.perp);
        map.phi = map.phi.max(m.p.perp);
    }
    map.plo -= 0.5 * map.em;
    map.phi += 1.3 * map.em;
    for (t, it) in items.iter().enumerate() {
        let (so, eo) = old(t);
        match it.kind {
            Kind::Group => {
                map.bounds.push((so, pos[t].0));
                map.bounds.push((eo, pos[t].1));
                let apart = |j: usize| gm[j].g.blank || e[j] >= KERN * gm[j].em;
                for j in (it.lo..=it.hi).filter(|j| !gm[*j].g.blank) {
                    let new = pos[t].0 + rel[j];
                    if j == it.lo || apart(j - 1) {
                        map.words.push((gm[j].x, new));
                    }
                    if j == it.hi || apart(j) {
                        map.words.push((gm[j].x + gm[j].nat, new + gm[j].nat));
                    }
                }
            }
            Kind::Run => {
                let (mut l, mut r) = pos[t];
                if super::planted("cover_from_box") {
                    let (mut al_, mut ar_) = (f64::MAX, f64::MIN);
                    for m in &gm[it.lo..=it.hi] {
                        for &b in &m.g.boxes {
                            let (a, z) = along_range(&ctx.boxes[b], dx, dy);
                            al_ = al_.min(a);
                            ar_ = ar_.max(z);
                        }
                    }
                    (l, r) = (al_, ar_);
                }
                if super::planted("cover_word_width") {
                    (l, r) = (so, eo);
                }
                let (mut plo, mut phi) = (f64::MAX, f64::MIN);
                for m in &gm[it.lo..=it.hi] {
                    let (g, p) = (m.g, m.p);
                    plo = plo.min(p.perp + (g.desc / 1000.0 * g.st.fs + g.st.rise) * p.n);
                    phi = phi.max(p.perp + (g.asc / 1000.0 * g.st.fs + g.st.rise) * p.n);
                }
                map.runs.push((so, eo, l, r));
                pend.push(Pending { ang, dx, dy, l, r, plo, phi });
            }
        }
    }
    plan.lines.push(map);
    Ok(())
}

impl LineMap {
    /// The rectangle of the page (user space) that the line, with a little air above and below, can occupy.
    pub fn band(&self, page: &Rect) -> Rect {
        let (pa, pz) = along_range(page, self.dx, self.dy);
        let (lo, hi) = (self.plo - 0.3 * self.em, self.phi + 0.3 * self.em);
        let c = [(pa, lo), (pz, lo), (pz, hi), (pa, hi)].map(|(x, p)| frame_to_page(self.dx, self.dy, x, p));
        [
            c.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.0).fold(f64::MIN, f64::max),
            c.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        ]
    }
}

impl LineMap {
    /// The rectangle of the page in which the letters of the line stood.
    pub fn place(&self) -> Rect {
        let ends = self.bounds.iter().flat_map(|c| [c.0]).chain(self.runs.iter().flat_map(|r| [r.0, r.1]));
        let (a, z) = ends.fold((f64::MAX, f64::MIN), |v, e| (v.0.min(e), v.1.max(e)));
        self.part(a, z)
    }

    /// The rectangles in which the covered texts of the line stood.
    pub fn covered(&self) -> Vec<Rect> {
        self.runs.iter().map(|r| self.part(r.0, r.1)).collect()
    }

    fn part(&self, a: f64, z: f64) -> Rect {
        let (lo, hi) = (self.plo + 0.25 * self.em, self.phi - 0.4 * self.em);
        let c = [(a, lo), (z, lo), (z, hi), (a, hi)].map(|(x, p)| frame_to_page(self.dx, self.dy, x, p));
        c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)])
    }
}

impl LineMap {
    /// The narrow rectangle in which the letters of the line itself (and no letter of a neighbouring line) have their
    /// middle: from half an em below the baseline to an em above it.
    pub fn count_band(&self, page: &Rect) -> Rect {
        let (pa, pz) = along_range(page, self.dx, self.dy);
        let (lo, hi) = (self.plo + 0.05 * self.em, self.phi - 0.35 * self.em);
        let c = [(pa, lo), (pz, lo), (pz, hi), (pa, hi)].map(|(x, p)| frame_to_page(self.dx, self.dy, x, p));
        [
            c.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            c.iter().map(|p| p.0).fold(f64::MIN, f64::max),
            c.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        ]
    }
}
