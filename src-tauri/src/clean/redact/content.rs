//! Walks the drawing instructions of a page and cuts out every letter that lies under a box.
//!
//! A letter that cannot be placed exactly is a fault (`Unsure`), never a guess: the caller then makes the whole page
//! a picture. The reasons are plain words and never contain page text.
//!
//! What a person with a hex editor and the fonts could still learn from the copy is kept small on purpose: see
//! `layout.rs`, which says what every number written for a line with a covered word follows from.

use super::font::Font;
use super::layout::{plan_page, Out, Plan};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object};
use std::collections::HashMap;

pub type Mat = [f64; 6];
pub const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// A rectangle [x0, y0, x1, y1] in the user space of the page, normalised.
pub type Rect = [f64; 4];

#[derive(Debug)]
pub struct Unsure(pub String);

fn unsure<T>(why: &str) -> Result<T, Unsure> {
    Err(Unsure(why.to_string()))
}

pub fn mul(a: &Mat, b: &Mat) -> Mat {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}

pub fn bounds_of(m: &Mat, x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let p = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let xs = p.map(|q| q.0);
    let ys = p.map(|q| q.1);
    [
        xs.iter().cloned().fold(f64::MAX, f64::min),
        ys.iter().cloned().fold(f64::MAX, f64::min),
        xs.iter().cloned().fold(f64::MIN, f64::max),
        ys.iter().cloned().fold(f64::MIN, f64::max),
    ]
}

/// Any overlap counts, also a touch: a letter is removed whole.
pub fn meets(a: &Rect, boxes: &[Rect]) -> bool {
    const E: f64 = 0.01;
    boxes.iter().any(|b| !(a[2] < b[0] - E || a[0] > b[2] + E || a[3] < b[1] - E || a[1] > b[3] + E))
}

pub fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

#[derive(Clone)]
struct Gs {
    ctm: Mat,
    font: Option<Vec<u8>>,
    fs: f64,
    tc: f64,
    tw: f64,
    th: f64,
    rise: f64,
    tr: i64,
    tl: f64,
    /// The rectangles that clip what is drawn now (numbers in the order the clips appear on the page).
    clips: Vec<usize>,
    /// Line width, in user space units.
    lw: f64,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub glyphs: usize,
    pub hidden: usize,
    pub marked: usize,
    /// What a reader must find on the changed lines: how many letters other than spaces, and where.
    pub expected_in_bands: usize,
    pub gone_in_bands: usize,
    pub count_bands: Vec<Rect>,
    /// One entry for every line that was covered whole because it could not be laid out, and why.
    pub whole: Vec<String>,
}

pub struct Walker<'a> {
    pub doc: &'a Document,
    pub boxes: &'a [Rect],
    /// The visible rectangle of the page.
    pub page: Rect,
    /// "Cover whole lines": every line with a covered letter is covered whole.
    pub whole_mode: bool,
    /// Text drawn invisible goes entirely: the hidden layer of a scan often lies a little beside the picture.
    pub hide_hidden: bool,
    pub stats: Stats,
    /// The fonts (by object) that a covered or hidden letter used, and whether one of them is not a separate object.
    pub covered_fonts: std::collections::BTreeSet<lopdf::ObjectId>,
    /// Depth of `q` left open at the end of the instructions walked last.
    pub open_q: usize,
    fonts: HashMap<String, Option<Font>>,
    /// First walk: only the letters of every text object are read. Second walk: the objects are written.
    collect: bool,
    objs: Vec<Vec<Gl>>,
    obj_no: usize,
    pub plan: Plan,
    /// Every clip of the page in the order it appears: its rectangle when it is one along the axes, whether something
    /// visible lies partly or wholly outside it, whether it goes, whether an edge lies within an em of a covered text.
    clip_rects: Vec<Option<Rect>>,
    clip_cut: Vec<bool>,
    clip_drop: Vec<bool>,
    clip_near: Vec<bool>,
    clip_no: usize,
    /// The bounds (page space) of every straight path piece that is painted, in the order they appear.
    paths: Vec<Rect>,
    path_no: usize,
    /// Things that make the page worth a picture of its new self, not a failure of the layout.
    pub soft: Vec<String>,
    /// Pictures that hide what lies below them: at which instruction each is drawn, and where.
    over: Vec<(usize, Rect)>,
    /// The instruction at which the text object that is read now begins.
    at: usize,
    /// Pictures that show something under a box or beside a covered text, with the matrix they are drawn with. They
    /// are named `RotaePic` and their place in this list, until their dots are looked at.
    pub pics: Vec<(lopdf::ObjectId, Mat)>,
}

/// Lines and rectangles keep no end within this many points of a box that holds letters.
const EDGE: f64 = 2.5;
/// Two path ends this close (points) stand at the same place.
const SHARED: f64 = 0.05;
/// A path end this close to the end of the letters it follows (in em) is the rounding of the program.
const ROUNDING: f64 = 0.05;

/// What a letter was drawn with.
#[derive(Clone)]
pub(super) struct Ts {
    pub font: Vec<u8>,
    pub fs: f64,
    pub tc: f64,
    pub tw: f64,
    pub th: f64,
    pub rise: f64,
    pub tr: i64,
}

pub(super) struct Gl {
    pub bytes: Vec<u8>,
    /// Under an asked box (more than a tenth of its width and a fifth of its height).
    pub hit: bool,
    /// Invisible text, which goes entirely.
    pub hidden: bool,
    /// The asked boxes that hit it.
    pub boxes: Vec<usize>,
    /// Width, ascent, descent and space of its font, in thousandths of the size (without letter or word spacing).
    pub w: f64,
    pub asc: f64,
    pub desc: f64,
    pub spw: f64,
    /// Advance in thousandths of the font size, with `Tc` and `Tw`.
    pub adv: f64,
    /// Text matrix at the origin of the letter.
    pub tm: Mat,
    /// Numbers of a `TJ` standing directly before the letter.
    pub kern: f64,
    /// A move of the text position came between this letter and the one before.
    pub fresh: bool,
    pub space: bool,
    /// The code is a space (in any font): it leaves no letter for a reader to count.
    pub blank: bool,
    /// How many letters a reader finds for it (two for a ligature such as "fi").
    pub letters: usize,
    /// A mark after which a program may set a wider space.
    pub stop: bool,
    pub st: Ts,
    /// The transformation of the page that stood when the letter was drawn.
    pub ctm: Mat,
    /// Where it stands on the page, and the clips that were in force.
    pub ab: Rect,
    pub clips: Vec<usize>,
}

impl Gl {
    pub(super) fn removed(&self) -> bool {
        self.hit || self.hidden
    }
}

enum Ev {
    Other(usize),
    Glyph(usize),
}

/// The text state as it was last written: font and size, Tc, Tw, Tz, rise, render mode, leading.
type Em = (Option<Vec<u8>>, f64, f64, f64, f64, f64, i64, f64);

fn trans(x: f64, y: f64) -> Mat {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

fn count<T>(a: &[T], k: usize) -> Result<(), Unsure> {
    if a.len() == k {
        Ok(())
    } else {
        unsure("an instruction with the wrong number of values")
    }
}

fn nums(op: &Operation, k: usize) -> Result<Vec<f64>, Unsure> {
    count(&op.operands, k)?;
    op.operands.iter().map(|o| num(o).filter(|v| v.is_finite()).ok_or_else(|| Unsure("an instruction with a value of the wrong kind".into()))).collect()
}

/// The grid on which the places of changed lines are written, in points of the page: a program that moves from the end
/// of one line to the next one (TeX) rounds every move, so the place of a line after the covered text still says
/// something about its width. The grid is far wider than such a rounding and far finer than an eye can see.
const GRID: f64 = 0.02;

/// A place (in units of which `scale` make a point of the page) on that grid.
pub(super) fn on_grid(v: f64, scale: f64) -> Object {
    let g = if super::planted("fine_places") { 1e-4 } else { GRID / if scale > 1e-9 { scale } else { 1.0 } };
    r4((v / g).round() * g)
}

/// A place written to a ten-thousandth of a point: the same layout always gives the same bytes.
pub(super) fn r4(v: f64) -> Object {
    Object::Real((v * 1e4).round() / 1e4)
}

fn number(v: f64) -> Object {
    if v == v.trunc() && v.abs() < 1e9 {
        Object::Integer(v as i64)
    } else {
        Object::Real(v)
    }
}

/// Inside a text object only these may stand; anything else makes the page "not sure".
/// Without the instructions that PDF does not know, and without the marks around them (`BX`, `EX`): a reader passes
/// over them, so what stands there is seen by nobody, and it can be anything, the covered text too.
pub fn known(mut ops: Vec<Operation>) -> Vec<Operation> {
    const ALL: [&str; 71] = [
        "b", "B", "b*", "B*", "BDC", "BI", "BMC", "BT", "c", "cm", "CS", "cs", "d", "d0", "d1", "Do", "DP", "EMC", "ET", "f", "F", "f*", "G", "g", "gs", "h", "i", "j", "J", "K",
        "k", "l", "m", "M", "MP", "n", "q", "Q", "re", "RG", "rg", "ri", "s", "S", "SC", "sc", "SCN", "scn", "sh", "T*", "Tc", "Td", "TD", "Tf", "Tj", "TJ", "TL", "Tm", "Tr",
        "Ts", "Tw", "Tz", "v", "w", "W", "W*", "y", "'", "\"", "ID", "EI",
    ];
    if !super::planted("unknown_instructions") {
        ops.retain(|o| ALL.contains(&o.operator.as_str()));
    }
    ops
}

fn allowed_in_text(op: &str) -> bool {
    matches!(
        op,
        "Td" | "TD"
            | "Tm"
            | "T*"
            | "Tj"
            | "TJ"
            | "'"
            | "\""
            | "Tf"
            | "Tc"
            | "Tw"
            | "Tz"
            | "TL"
            | "Ts"
            | "Tr"
            | "BDC"
            | "BMC"
            | "EMC"
            | "DP"
            | "MP"
            | "g"
            | "G"
            | "rg"
            | "RG"
            | "k"
            | "K"
            | "cs"
            | "CS"
            | "sc"
            | "scn"
            | "SC"
            | "SCN"
            | "gs"
            | "ri"
            | "w"
            | "J"
            | "j"
            | "M"
            | "d"
            | "i"
    )
}

/// The text state instructions, which may stand inside and outside a text object. True when `op` was one of them.
fn apply_state(op: &Operation, gs: &mut Gs) -> Result<bool, Unsure> {
    match op.operator.as_str() {
        "Tf" => {
            count(&op.operands, 2)?;
            let (Some(n), Some(s)) = (op.operands[0].as_name().ok(), num(&op.operands[1])) else { return unsure("a font instruction that cannot be read") };
            gs.font = Some(n.to_vec());
            gs.fs = s;
        }
        "Tc" => gs.tc = nums(op, 1)?[0],
        "Tw" => gs.tw = nums(op, 1)?[0],
        "Tz" => gs.th = nums(op, 1)?[0] / 100.0,
        "TL" => gs.tl = nums(op, 1)?[0],
        "Ts" => gs.rise = nums(op, 1)?[0],
        "Tr" => {
            let v = nums(op, 1)?[0];
            if v.fract() != 0.0 || !(0.0..=3.0).contains(&v) {
                // 4 to 7 add the letters to the clip, as invisible as 3 for 7: not sure
                return unsure("text that is also used as a clip");
            }
            gs.tr = v as i64;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

impl<'a> Walker<'a> {
    pub fn new(doc: &'a Document, boxes: &'a [Rect], hide_hidden: bool, page: Rect, whole_mode: bool) -> Self {
        Walker {
            doc,
            boxes,
            page,
            whole_mode,
            hide_hidden,
            stats: Stats::default(),
            covered_fonts: Default::default(),
            open_q: 0,
            fonts: HashMap::new(),
            collect: false,
            objs: Vec::new(),
            obj_no: 0,
            plan: Plan::default(),
            clip_rects: Vec::new(),
            clip_cut: Vec::new(),
            clip_drop: Vec::new(),
            clip_near: Vec::new(),
            clip_no: 0,
            paths: Vec::new(),
            path_no: 0,
            soft: Vec::new(),
            over: Vec::new(),
            at: 0,
            pics: Vec::new(),
        }
    }

    /// Where a picture must not show anything: under the boxes that held no letter, and under the changed lines.
    pub fn spots(&self) -> Vec<super::pixels::Spot> {
        let empty = self.boxes.iter().zip(&self.plan.box_letters).filter(|(_, l)| !**l).map(|(b, _)| super::pixels::Spot { rect: *b, over_text: false, covered: Vec::new() });
        empty.chain(self.plan.lines.iter().map(|l| super::pixels::Spot { rect: l.place(), over_text: true, covered: l.covered() })).collect()
    }

    fn dict_in<'b>(&'b self, res: &'b Dictionary, k: &[u8]) -> Option<&'b Dictionary> {
        res.get(k).ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok())
    }

    /// Fonts are kept by their object, not by their name: other resource dictionaries reuse the same names.
    fn font_key(&self, res: &Dictionary, name: &[u8]) -> String {
        match self.dict_in(res, b"Font").and_then(|fd| fd.get(name).ok()) {
            Some(Object::Reference(id)) => format!("r{}_{}", id.0, id.1),
            Some(o) => {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                format!("{o:?}").hash(&mut h);
                format!("d{:x}", h.finish())
            }
            None => String::new(),
        }
    }

    pub(super) fn font(&mut self, res: &Dictionary, name: &[u8]) -> Option<&Font> {
        let key = self.font_key(res, name);
        if key.is_empty() {
            return None;
        }
        if !self.fonts.contains_key(&key) {
            let f = self
                .dict_in(res, b"Font")
                .and_then(|fd| fd.get(name).ok())
                .and_then(|o| self.doc.dereference(o).ok())
                .and_then(|(_, o)| o.as_dict().ok())
                .and_then(|d| Font::load(self.doc, d));
            self.fonts.insert(key.clone(), f);
        }
        self.fonts.get(&key).and_then(|f| f.as_ref())
    }

    /// Takes the instructions of one page and returns the instructions without the letters under the boxes. The page
    /// is read twice: first all letters of all text objects (so that lines are found over the whole page, whatever
    /// the objects, `q` and `cm` around them), then written with what the whole page decided.
    pub fn run(&mut self, ops: Vec<Operation>, res: &Dictionary, ctm: Mat) -> Result<Vec<Operation>, Unsure> {
        self.collect = true;
        self.clip_no = 0;
        self.path_no = 0;
        self.over = if super::planted("keep_below") { Vec::new() } else { super::flat::opaque_pictures(self.doc, &ops, res) };
        self.walk(ops.clone(), res, ctm)?;
        self.plan = plan_page(&mut self.objs, self.boxes, self.page, self.whole_mode)?;
        self.decide_clips();
        self.collect = false;
        self.obj_no = 0;
        self.clip_no = 0;
        self.path_no = 0;
        self.stats = Stats {
            whole: self.plan.whole.clone(),
            expected_in_bands: self.plan.expected_in_bands,
            gone_in_bands: self.plan.gone_in_bands,
            count_bands: self.plan.count_bands.clone(),
            ..Stats::default()
        };
        self.walk(ops, res, ctm)
    }

    fn walk(&mut self, ops: Vec<Operation>, res: &Dictionary, ctm: Mat) -> Result<Vec<Operation>, Unsure> {
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        let mut gs = Gs { ctm, font: None, fs: 0.0, tc: 0.0, tw: 0.0, th: 1.0, rise: 0.0, tr: 0, tl: 0.0, clips: Vec::new(), lw: 1.0 };
        let mut stack: Vec<Gs> = Vec::new();
        let mut pend: Vec<Operation> = Vec::new();
        let mut clip = false;
        let mut i = 0;
        while i < ops.len() {
            let op = &ops[i];
            let a = &op.operands;
            if !pend.is_empty()
                && !matches!(op.operator.as_str(), "m" | "l" | "re" | "c" | "v" | "y" | "h" | "W" | "W*" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n")
            {
                return unsure("a drawing that is not finished");
            }
            if matches!(op.operator.as_str(), "Tf" | "Tc" | "Tw" | "Tz" | "TL" | "Ts" | "Tr") {
                apply_state(op, &mut gs)?;
                out.push(self.clean_state(op));
                i += 1;
                continue;
            }
            match op.operator.as_str() {
                "q" => stack.push(gs.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        gs = s
                    }
                }
                "w" => gs.lw = nums(op, 1)?[0].abs(),
                "cm" => {
                    let m = nums(op, 6)?;
                    gs.ctm = mul(&[m[0], m[1], m[2], m[3], m[4], m[5]], &gs.ctm);
                }
                "BT" => {
                    let Some(len) = ops[i + 1..].iter().position(|o| o.operator == "ET") else { return unsure("a text object that is never closed") };
                    self.at = i;
                    self.text_object(&ops[i + 1..i + 1 + len], res, &mut gs, &mut out)?;
                    i += len + 2;
                    continue;
                }
                "Td" | "TD" | "Tm" | "T*" | "Tj" | "TJ" | "'" | "\"" | "ET" => return unsure("text outside a text object"),
                "Do" => {
                    let name = a.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let x = self.dict_in(res, b"XObject").and_then(|d| d.get(name).ok()).and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_stream().ok());
                    let image = x.is_some_and(|s| s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image"));
                    if self.hook_do(&gs.ctm, x, 0)? && !image {
                        return unsure("a picture or a form under a box");
                    }
                    let b = self.do_bounds(&gs.ctm, x);
                    if self.collect {
                        self.seen(&gs.clips, &b);
                    } else {
                        let d = if super::planted("keep_place") { Some((0.0, 0.0)) } else { self.moves(&b)? };
                        let Some(d) = d.filter(|d| self.unclipped(&gs.clips, &b, d)) else {
                            return unsure("a small picture beside a covered text");
                        };
                        if d != (0.0, 0.0) && !shift_last(&mut out, &gs.ctm, d) {
                            return unsure("a small picture beside a covered text");
                        }
                        let id = self.dict_in(res, b"XObject").and_then(|l| l.get(name).ok()).and_then(|o| o.as_reference().ok());
                        let spots: Vec<Rect> = self.spots().iter().map(|s| s.rect).collect();
                        if image && meets(&b, &spots) {
                            let Some(id) = id else { return unsure("a picture that cannot be read") };
                            out.push(Operation::new("Do", vec![Object::Name(format!("RotaePic{}", self.pics.len()).into_bytes())]));
                            // where it stood: what it must not show lies under the place before the line was laid out anew
                            self.pics.push((id, gs.ctm));
                            i += 1;
                            continue;
                        }
                    }
                }
                "sh" => {
                    // a gradient fills what the clips leave open: one that reaches past a covered text on every side is the ground below it
                    let open = gs
                        .clips
                        .iter()
                        .filter_map(|c| self.clip_rects.get(*c).copied().flatten())
                        .fold(self.page, |a, b| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]);
                    if self.collect {
                        // it has no end of its own: every clip around it cuts it
                        let everywhere = if super::planted("gradient_ends") { open } else { [-1e9, -1e9, 1e9, 1e9] };
                        self.seen(&gs.clips, &everywhere);
                    } else if self.spots().iter().any(|s| meets(&open, std::slice::from_ref(&s.rect)) && !holds(&open, &s.rect, -EDGE)) {
                        return unsure("a gradient that may lie under a box");
                    }
                }
                "BI" => {
                    if meets(&bounds_of(&gs.ctm, 0.0, 0.0, 1.0, 1.0), self.boxes) {
                        return unsure("a picture inside the instructions");
                    }
                    if self.collect {
                        self.seen(&gs.clips, &bounds_of(&gs.ctm, 0.0, 0.0, 1.0, 1.0));
                    }
                }
                "m" | "l" | "re" | "c" | "v" | "y" | "h" | "W" | "W*" => {
                    clip |= op.operator.starts_with('W');
                    pend.push(op.clone());
                    i += 1;
                    continue;
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                    let p = std::mem::take(&mut pend);
                    let paints = op.operator != "n";
                    if paints && self.collect {
                        if let Some(b) = path_bounds(&p, &gs.ctm, if matches!(op.operator.as_str(), "S" | "s" | "B" | "B*" | "b" | "b*") { gs.lw } else { 0.0 }) {
                            self.seen(&gs.clips, &b);
                        }
                    }
                    let mut clip_id = None;
                    let mut p = p;
                    if clip {
                        let id = self.clip_no;
                        self.clip_no += 1;
                        let rect = clip_rect(&p, &gs.ctm);
                        if self.collect {
                            self.clip_rects.push(rect);
                            self.clip_cut.push(false);
                        } else if rect.is_none() {
                            // a shape that is not a rectangle along the axes: kept when it is nowhere near a covered text
                            if let Some(b) = path_bounds(&p, &gs.ctm, 0.0) {
                                let near: Vec<Rect> = self.boxes.iter().map(|x| [x[0] - EDGE, x[1] - EDGE, x[2] + EDGE, x[3] + EDGE]).collect();
                                if meets(&b, &near) || !self.touching(&b)?.is_empty() {
                                    self.soft.push("a clip that is not a rectangle beside a covered text".to_string());
                                }
                            }
                        } else if self.clip_near.get(id).copied().unwrap_or(false) {
                            self.soft.push("a clip with an edge within an em of a covered text".to_string());
                        }
                        clip_id = Some(id);
                        if rect.is_some() && self.clip_drop.get(id).copied().unwrap_or(false) && !super::planted("keep_clips") {
                            // it cuts nothing that is visible: it goes, and the path is painted without it
                            p.retain(|o| !o.operator.starts_with('W'));
                            if !paints {
                                p.clear();
                            }
                        }
                        clip = false;
                    }
                    let is_clip_only = clip_id.is_some() && !paints;
                    let cut = if is_clip_only { p } else { self.cut_path(p, false, &gs.ctm, &gs.clips)? };
                    out.extend(cut);
                    if let Some(id) = clip_id {
                        gs.clips.push(id);
                    }
                }
                "gs" => {
                    let name = a.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let has_font = self
                        .dict_in(res, b"ExtGState")
                        .and_then(|d| d.get(name).ok())
                        .and_then(|o| self.doc.dereference(o).ok())
                        .and_then(|(_, o)| o.as_dict().ok())
                        .map(|d| d.has(b"Font"))
                        .unwrap_or(false);
                    if has_font {
                        return unsure("a font set through a graphics state");
                    }
                }
                "d0" | "d1" => return unsure("glyph drawing instructions in a page"),
                _ => {}
            }
            self.push_plain(op, res, &mut out);
            i += 1;
        }
        let out = idle_scopes(out);
        self.open_q = stack.len();
        // a note with the text of the page that is still in the new instructions: not sure
        #[cfg(test)]
        let skip = super::NO_VERIFY.with(|v| v.get());
        #[cfg(not(test))]
        let skip = false;
        for op in out.iter().filter(|o| !skip && matches!(o.operator.as_str(), "BDC" | "DP")) {
            if self.marked_keys(op, res) {
                return unsure("a note with the text of the page was still left in the instructions");
            }
        }
        Ok(out)
    }

    /// Something visible was drawn here (page space): every clip in force that does not hold it wholly cuts something.
    fn seen(&mut self, clips: &[usize], b: &Rect) {
        for &id in clips {
            if let Some(Some(r)) = self.clip_rects.get(id) {
                if !holds(r, b, 0.0) {
                    self.clip_cut[id] = true;
                }
            }
        }
    }

    fn do_bounds(&self, ctm: &Mat, x: Option<&lopdf::Stream>) -> Rect {
        let unit = bounds_of(ctm, 0.0, 0.0, 1.0, 1.0);
        let Some(s) = x else { return unit };
        if s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) != Some(b"Form") {
            return unit;
        }
        let arr = |k: &[u8], n: usize| -> Option<Vec<f64>> {
            let v: Vec<f64> = match s.dict.get(k).ok().and_then(|o| self.doc.dereference(o).ok()).map(|(_, o)| o) {
                Some(Object::Array(v)) => v.iter().map(|o| self.doc.dereference(o).ok().and_then(|(_, o)| num(o))).collect::<Option<Vec<_>>>()?,
                _ => return None,
            };
            (v.len() == n).then_some(v)
        };
        let Some(bb) = arr(b"BBox", 4) else { return unit };
        let m = arr(b"Matrix", 6).map_or(ID, |v| [v[0], v[1], v[2], v[3], v[4], v[5]]);
        bounds_of(&mul(&m, ctm), bb[0].min(bb[2]), bb[1].min(bb[3]), bb[0].max(bb[2]), bb[1].max(bb[3]))
    }

    /// After the first walk and the plan: which clips cut nothing that stays visible (they go), and which have an
    /// edge within an em of a covered letter. Letters of lines that are laid out anew do not count: they are written
    /// anew inside their column. Only what stays visible decides, never the covered text itself.
    fn decide_clips(&mut self) {
        let n = self.clip_rects.len();
        self.clip_drop = vec![false; n];
        self.clip_near = vec![false; n];
        for id in 0..n {
            let Some(r) = self.clip_rects[id] else { continue };
            let mut cut = self.clip_cut[id];
            for (k, o) in self.objs.iter().enumerate() {
                if self.plan.touched.get(k).copied().unwrap_or(false) {
                    continue;
                }
                for g in o.iter().filter(|g| !g.blank && !g.removed() && g.clips.contains(&id)) {
                    let slack = 0.15 * (g.ab[3] - g.ab[1]);
                    if !holds(&[r[0], r[1] - slack, r[2], r[3] + slack], &g.ab, 0.5) {
                        cut = true;
                    }
                }
            }
            self.clip_drop[id] = !cut;
            let edges = [[r[0], r[1], r[0], r[3]], [r[2], r[1], r[2], r[3]], [r[0], r[1], r[2], r[1]], [r[0], r[3], r[2], r[3]]];
            self.clip_near[id] = !self.clip_drop[id]
                && self.objs.iter().flatten().filter(|g| g.hit && g.clips.contains(&id)).any(|g| {
                    let e = g.ab[3] - g.ab[1];
                    let z = [g.ab[0] - e, g.ab[1] - e, g.ab[2] + e, g.ab[3] + e];
                    let hit = edges.iter().any(|s| s[0] <= z[2] && s[2] >= z[0] && s[1] <= z[3] && s[3] >= z[1]);
                    hit
                });
        }
    }

    /// A path that is about to be painted. Straight lines and rectangles that run parallel to the page edges stay, but
    /// none keeps an end inside a box or within a step of its edge: one wholly inside goes, one with an end inside is
    /// cut back to the edge, one that reaches through on both sides stays with its ends on a grid (an underline or
    /// a frame has the width of the word it belongs to). Curves, many points and slanted lines go when they lie wholly
    /// under a box; one that crosses its edge makes the page "not sure".
    fn cut_path(&mut self, ops: Vec<Operation>, clip: bool, ctm: &Mat, clips: &[usize]) -> Result<Vec<Operation>, Unsure> {
        if ops.is_empty() || self.boxes.is_empty() || super::planted("no_cut_paths") {
            return Ok(ops);
        }
        let det = ctm[0] * ctm[3] - ctm[1] * ctm[2];
        let axis = (ctm[1].abs() < 1e-9 && ctm[2].abs() < 1e-9) || (ctm[0].abs() < 1e-9 && ctm[3].abs() < 1e-9);
        // subpaths with a kind: 0 = rectangle, 1 = one straight segment, 2 = anything else
        let mut subs: Vec<(Vec<Operation>, u8)> = Vec::new();
        for op in ops {
            match op.operator.as_str() {
                "re" => subs.push((vec![op], 0)),
                "m" => subs.push((vec![op], 1)),
                "l" => match subs.last_mut() {
                    Some(l) if l.1 == 1 && l.0.len() == 1 => l.0.push(op),
                    Some(l) => {
                        l.0.push(op);
                        l.1 = 2
                    }
                    None => return unsure("a drawing that cannot be read"),
                },
                "h" | "W" | "W*" => match subs.last_mut() {
                    Some(l) => l.0.push(op),
                    None => return unsure("a drawing that cannot be read"),
                },
                _ => match subs.last_mut() {
                    Some(l) => {
                        l.0.push(op);
                        l.1 = 2
                    }
                    None => return unsure("a drawing that cannot be read"),
                },
            }
        }
        let near: Vec<Rect> = self.boxes.iter().map(|x| [x[0] - EDGE, x[1] - EDGE, x[2] + EDGE, x[3] + EDGE]).collect();
        let mut out = Vec::new();
        let single = subs.len() == 1;
        for (sub, kind) in subs {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for o in sub.iter() {
                match o.operator.as_str() {
                    "re" | "m" | "l" if kind < 2 => {
                        let n = if o.operator == "re" { 4 } else { 2 };
                        let Ok(x) = nums(o, n) else { return unsure("a drawing instruction that cannot be read") };
                        pts.push((x[0], x[1]));
                        if n == 4 {
                            pts.push((x[0] + x[2], x[1] + x[3]));
                        }
                    }
                    _ => {
                        for c in o.operands.chunks(2) {
                            if let [x, y] = c {
                                if let (Some(x), Some(y)) = (num(x), num(y)) {
                                    pts.push((x, y));
                                }
                            }
                        }
                    }
                }
            }
            if pts.iter().any(|p| !(p.0.is_finite() && p.1.is_finite())) {
                return unsure("a drawing instruction that cannot be read");
            }
            let mut b: Option<Rect> = None;
            for &(x, y) in &pts {
                let q = bounds_of(ctm, x, y, x, y);
                b = Some(match b {
                    None => q,
                    Some(o) => [o[0].min(q[0]), o[1].min(q[1]), o[2].max(q[2]), o[3].max(q[3])],
                });
            }
            let Some(mut b) = b else {
                out.extend(sub);
                continue;
            };
            let pi = self.path_no;
            self.path_no += 1;
            if self.collect {
                self.paths.push(b);
            }
            let lines = self.touching(&b)?;
            let under = meets(&b, &near);
            if !under && lines.is_empty() {
                out.extend(sub);
                continue;
            }
            // four straight sides along the axes are a rectangle, whatever way they are written
            let (mut sub, mut kind) = (sub, kind);
            if let Some((r, rest)) = (kind == 2 && single).then(|| as_rectangle(&sub)).flatten() {
                pts = vec![(r[0], r[1]), (r[2], r[3])];
                sub = vec![Operation::new("re", vec![r4(r[0]), r4(r[1]), r4(r[2] - r[0]), r4(r[3] - r[1])])];
                sub.extend(rest);
                kind = 0;
            }
            let slanted = kind == 1 && pts.len() == 2 && {
                let (p, q) = (bounds_of(ctm, pts[0].0, pts[0].1, pts[0].0, pts[0].1), bounds_of(ctm, pts[1].0, pts[1].1, pts[1].0, pts[1].1));
                (p[0] - q[0]).abs() > 1e-6 && (p[1] - q[1]).abs() > 1e-6
            };
            if kind == 2 || slanted || !axis || det.abs() < 1e-12 {
                // what lies wholly under a box goes; anything else beside a changed line moves with the letters it stands by
                if near.iter().any(|e| b[0] >= e[0] && b[2] <= e[2] && b[1] >= e[1] && b[3] <= e[3]) && !super::planted("keep_drawing") {
                    continue;
                }
                if under {
                    return unsure("a drawing with curves, many points or slanted lines that reaches under a box");
                }
                let d = if super::planted("keep_place") { Some((0.0, 0.0)) } else { self.moves(&b)? };
                let Some(d) = d.filter(|d| self.unclipped(clips, &b, d)).and_then(|d| turn_back(ctm, d)) else {
                    return unsure("a drawing with curves or many points beside a covered text");
                };
                out.extend(sub.into_iter().map(|o| shifted(o, d)));
                continue;
            }
            if kind == 1 && sub.iter().filter(|o| o.operator == "l").count() != 1 {
                return unsure("a drawing that cannot be read");
            }
            let (mut dropped, mut changed) = (false, false);
            for (ei, e) in near.iter().enumerate() {
                if !meets(&b, std::slice::from_ref(e)) {
                    continue;
                }
                let inside = b[0] >= e[0] && b[2] <= e[2] && b[1] >= e[1] && b[3] <= e[3];
                let (tx, ty) = (b[0] <= e[0] && b[2] >= e[2], b[1] <= e[1] && b[3] >= e[3]);
                // a box over text counts only as "these letters go": what lies under it is decided by the layout
                let letters = self.plan.box_letters.get(ei).copied().unwrap_or(false);
                if inside && (!letters || super::planted("drop_under_box")) {
                    dropped = true;
                    break;
                }
                if clip && !(tx && ty) {
                    return unsure("a clip that ends under a box");
                }
                if tx || ty || letters {
                    continue;
                }
                // an end inside: cut back along the long side, then along the other if it still touches
                let long_x = b[2] - b[0] >= b[3] - b[1];
                for ax in if long_x { [0usize, 1] } else { [1, 0] } {
                    if !meets(&b, std::slice::from_ref(e)) {
                        break;
                    }
                    let (lo, hi) = (b[ax], b[ax + 2]);
                    if lo > e[ax] && lo < e[ax + 2] && hi > e[ax + 2] {
                        b[ax] = e[ax + 2] + 0.05;
                        changed = true;
                    } else if hi < e[ax + 2] && hi > e[ax] && lo < e[ax] {
                        b[ax + 2] = e[ax] - 0.05;
                        changed = true;
                    }
                }
                if meets(&b, std::slice::from_ref(e)) {
                    return unsure("a drawing that could not be cut back from a box");
                }
            }
            if dropped {
                continue;
            }
            if clip && !lines.is_empty() {
                return unsure("a clip beside a line with a covered word");
            }
            if !lines.is_empty() && !super::planted("exact_underline") {
                match self.map_ends(&mut b, &lines, pi) {
                    None => continue,
                    // a path beside a changed line is always written anew: the same layout gives the same bytes
                    Some(_) => changed = true,
                }
            }
            if !changed {
                out.extend(sub);
                continue;
            }
            // back to user space (the transformation only scales and moves, or swaps the axes)
            let inv = |x: f64, y: f64| {
                let (dx, dy) = (x - ctm[4], y - ctm[5]);
                ((dx * ctm[3] - dy * ctm[2]) / det, (dy * ctm[0] - dx * ctm[1]) / det)
            };
            let (u0, u1) = (inv(b[0], b[1]), inv(b[2], b[3]));
            let (lx, hx, ly, hy) = (u0.0.min(u1.0), u0.0.max(u1.0), u0.1.min(u1.1), u0.1.max(u1.1));
            if kind == 0 {
                out.push(Operation::new("re", vec![r4(lx), r4(ly), r4(hx - lx), r4(hy - ly)]));
            } else {
                let (p, q) = (pts[0], pts[1]);
                let (a0, a1) = if p.0 <= q.0 { (lx, hx) } else { (hx, lx) };
                let (c0, c1) = if p.1 <= q.1 { (ly, hy) } else { (hy, ly) };
                out.push(Operation::new("m", vec![r4(a0), r4(c0)]));
                out.push(Operation::new("l", vec![r4(a1), r4(c1)]));
            }
            out.extend(sub.into_iter().filter(|o| !matches!(o.operator.as_str(), "re" | "m" | "l")));
        }
        Ok(out)
    }

    /// The lines of the page that were laid out anew and lie beside a path with these bounds. A slanted line with a
    /// path beside it makes the page "not sure".
    fn touching(&self, b: &Rect) -> Result<Vec<usize>, Unsure> {
        let mut v = Vec::new();
        for (i, l) in self.plan.lines.iter().enumerate() {
            let (xa, xb) = (l.dx * b[0] + l.dy * b[1], l.dx * b[2] + l.dy * b[3]);
            let (xc, xd) = (l.dx * b[0] + l.dy * b[3], l.dx * b[2] + l.dy * b[1]);
            let (x0, x1) = (xa.min(xb).min(xc).min(xd), xa.max(xb).max(xc).max(xd));
            let (pa, pb, pc, pd) = (-l.dy * b[0] + l.dx * b[1], -l.dy * b[2] + l.dx * b[3], -l.dy * b[0] + l.dx * b[3], -l.dy * b[2] + l.dx * b[1]);
            let (p0, p1) = (pa.min(pb).min(pc).min(pd), pa.max(pb).max(pc).max(pd));
            if p1 < l.plo || p0 > l.phi {
                continue;
            }
            let ends = l.bounds.iter().flat_map(|c| [c.0, c.1]).chain(l.runs.iter().flat_map(|r| [r.0, r.1, r.2, r.3]));
            let (lo, hi) = ends.fold((f64::MAX, f64::MIN), |a, v| (a.0.min(v), a.1.max(v)));
            if x1 < lo - l.em || x0 > hi + l.em {
                continue;
            }
            if !((l.dx.abs() > 0.999 && l.dy.abs() < 1e-3) || (l.dy.abs() > 0.999 && l.dx.abs() < 1e-3)) {
                return unsure("a drawing beside slanted text with a covered word");
            }
            v.push(i);
        }
        Ok(v)
    }

    /// The ends of a path that lie within an em of the end of a group or of a covered run move with it; an end inside a
    /// covered run is cut back to the edge of the cover. An end that another path away from the line shares (the
    /// border of a table cell, which the rows above and below have at the same place) belongs to the page and stays:
    /// how near a covered text it comes follows from the covered text. A small difference between an end and the
    /// letters it follows is the rounding of the program and goes. None when nothing of the path is left.
    fn map_ends(&self, b: &mut Rect, lines: &[usize], me: usize) -> Option<bool> {
        let mut changed = false;
        for &i in lines {
            let l = &self.plan.lines[i];
            let ax = if l.dx.abs() > 0.5 { 0 } else { 1 };
            let s = if ax == 0 { l.dx } else { l.dy };
            let (a, z) = (s * b[ax], s * b[ax + 2]);
            let (lo, hi) = (a.min(z), a.max(z));
            let across = if ax == 0 { b[3] - b[1] } else { b[2] - b[0] };
            let reach = if hi - lo < 0.15 * l.em && across > 0.6 * l.em { 0.35 * l.em } else { l.em };
            let fixed = |e: f64| -> bool {
                !super::planted("no_fixed_ends")
                    && !self.among(i, e)
                    && self.paths.iter().enumerate().any(|(j, q)| {
                        let (q0, q1) = super::layout::along_range(q, l.dx, l.dy);
                        let (p0, p1) = super::layout::along_range(q, -l.dy, l.dx);
                        j != me && (p1 < l.plo || p0 > l.phi) && ((q0 - e).abs() <= SHARED || (q1 - e).abs() <= SHARED)
                    })
            };
            let f = |e: f64, other: f64| -> f64 {
                for r in &l.runs {
                    if e > r.0 + 1e-6 && e < r.1 - 1e-6 {
                        return if other <= r.0 + 1e-6 { r.2 } else { r.3 };
                    }
                }
                if fixed(e) {
                    return e;
                }
                self.anchor(i, e, reach).map_or(e, |(old, new)| {
                    let off = e - old;
                    new + if off.abs() < ROUNDING * l.em { 0.0 } else { off }
                })
            };
            let (nlo, nhi) = (f(lo, hi), f(hi, lo));
            if hi - lo > 1e-6 && nhi < nlo + 1e-6 {
                return None;
            }
            if (nlo - lo).abs() > 1e-9 || (nhi - hi).abs() > 1e-9 {
                changed = true;
                (b[ax], b[ax + 2]) = if s > 0.0 { (nlo, nhi) } else { (-nhi, -nlo) };
            }
        }
        Some(changed)
    }

    /// Whether a place along a line lies among the letters of one of its groups.
    fn among(&self, line: usize, e: f64) -> bool {
        !super::planted("group_ends_only") && self.plan.lines[line].bounds.chunks(2).any(|c| c.len() == 2 && e > c[0].0 + 1e-6 && e < c[1].0 - 1e-6)
    }

    /// The end of a word, of a group or of a covered run that a place along a line belongs to, before and after the
    /// layout: the nearest one within `reach`, or the nearest one at all among the letters of a group.
    fn anchor(&self, line: usize, e: f64, reach: f64) -> Option<(f64, f64)> {
        let l = &self.plan.lines[line];
        let reach = if self.among(line, e) { f64::MAX } else { reach };
        let words = l.words.iter().copied().filter(|_| !super::planted("group_ends_only"));
        let mut best: Option<(f64, f64)> = None;
        for c in l.bounds.iter().copied().chain(l.runs.iter().flat_map(|r| [(r.0, r.2), (r.1, r.3)])).chain(words) {
            if (e - c.0).abs() <= reach && best.is_none_or(|b| (e - c.0).abs() < (e - b.0).abs()) {
                best = Some(c);
            }
        }
        best
    }

    /// How far a picture or a shape with these bounds moves with the letters it stands by: not at all when it stands
    /// by none. None when its two ends belong to letters that moved differently, or when one lies in a covered run.
    fn moves(&self, b: &Rect) -> Result<Option<(f64, f64)>, Unsure> {
        let mut d = (0.0, 0.0);
        for i in self.touching(b)? {
            let l = &self.plan.lines[i];
            let (p0, p1) = super::layout::along_range(b, -l.dy, l.dx);
            if p1 < l.plo + 0.25 * l.em || p0 > l.phi - 0.4 * l.em {
                continue;
            }
            let (lo, hi) = super::layout::along_range(b, l.dx, l.dy);
            if l.runs.iter().any(|r| [lo, hi].iter().any(|e| *e > r.0 + 1e-6 && *e < r.1 - 1e-6)) {
                return Ok(None);
            }
            let by = |e: f64| self.anchor(i, e, l.em).map_or(0.0, |(old, new)| new - old);
            let (a, z) = (by(lo), by(hi));
            if (a - z).abs() > 0.1 * l.em {
                return Ok(None);
            }
            if a.abs() < 1e-6 {
                continue;
            }
            if d != (0.0, 0.0) {
                return Ok(None);
            }
            d = (a * l.dx, a * l.dy);
        }
        Ok(Some(d))
    }

    /// Whether no clip that stays has anything to do with a thing that moves.
    fn unclipped(&self, clips: &[usize], b: &Rect, d: &(f64, f64)) -> bool {
        let to = [b[0] + d.0, b[1] + d.1, b[2] + d.0, b[3] + d.1];
        *d == (0.0, 0.0)
            || clips
                .iter()
                .filter(|c| !self.clip_drop.get(**c).copied().unwrap_or(false))
                .all(|c| self.clip_rects.get(*c).copied().flatten().is_some_and(|r| holds(&r, b, 0.0) && holds(&r, &to, 0.0)))
    }

    /// An instruction outside the text goes through as it is (marked content loses its text entries).
    fn push_plain(&mut self, op: &Operation, res: &Dictionary, out: &mut Vec<Operation>) {
        if matches!(op.operator.as_str(), "BDC" | "DP") {
            if let Some(op2) = self.strip_marked(op, res) {
                self.stats.marked += 1;
                out.push(op2);
                return;
            }
        }
        out.push(self.clean_state(op));
    }

    /// For pictures and forms: true when the object lies under a box (or cannot be placed) and is not handled.
    fn hook_do(&self, ctm: &Mat, x: Option<&lopdf::Stream>, depth: usize) -> Result<bool, Unsure> {
        let Some(s) = x else { return Ok(true) };
        let sub = s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok());
        if sub == Some(b"Image") {
            return Ok(meets(&bounds_of(ctm, 0.0, 0.0, 1.0, 1.0), self.boxes));
        }
        if sub != Some(b"Form") {
            return unsure("a drawn object of an unknown kind");
        }
        let arr = |k: &[u8], n: usize| -> Option<Vec<f64>> {
            let v: Vec<f64> = match s.dict.get(k).ok().and_then(|o| self.doc.dereference(o).ok()).map(|(_, o)| o) {
                Some(Object::Array(v)) => v.iter().map(|o| self.doc.dereference(o).ok().and_then(|(_, o)| num(o))).collect::<Option<Vec<_>>>()?,
                _ => return None,
            };
            (v.len() == n && v.iter().all(|x| x.is_finite())).then_some(v)
        };
        let Some(bb) = arr(b"BBox", 4) else { return unsure("a form whose size cannot be read") };
        let m = if s.dict.has(b"Matrix") {
            let Some(v) = arr(b"Matrix", 6) else { return unsure("a form whose matrix cannot be read") };
            [v[0], v[1], v[2], v[3], v[4], v[5]]
        } else {
            ID
        };
        let b = bounds_of(&mul(&m, ctm), bb[0].min(bb[2]), bb[1].min(bb[3]), bb[0].max(bb[2]), bb[1].max(bb[3]));
        if meets(&b, self.boxes) {
            return Ok(true);
        }
        // text drawn invisible inside a form that does not touch a box would stay: give up on the page
        if self.form_hides_text(s, depth)? {
            return unsure("invisible text inside a form");
        }
        Ok(false)
    }

    fn form_hides_text(&self, s: &lopdf::Stream, depth: usize) -> Result<bool, Unsure> {
        if depth > 6 {
            return unsure("forms nested too deeply");
        }
        let Ok(bytes) = s.decompressed_content_with_limit(64 << 20) else { return unsure("a form that cannot be unpacked") };
        let Ok(c) = Content::decode(&bytes).map(|c| known(c.operations)) else { return unsure("a form that cannot be read") };
        let res = s.dict.get(b"Resources").ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok());
        for op in &c {
            match op.operator.as_str() {
                "Tr" => {
                    if op.operands.first().and_then(num).is_none_or(|v| !(0.0..3.0).contains(&v)) {
                        return Ok(true);
                    }
                }
                "Do" => {
                    let name = op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let x = res
                        .and_then(|r| self.dict_in(r, b"XObject"))
                        .and_then(|d| d.get(name).ok())
                        .and_then(|o| self.doc.dereference(o).ok())
                        .and_then(|(_, o)| o.as_stream().ok());
                    match x {
                        Some(f) if f.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Form") => {
                            if self.form_hides_text(f, depth + 1)? {
                                return Ok(true);
                            }
                        }
                        Some(_) => {}
                        None => return unsure("a form that draws a missing object"),
                    }
                }
                "gs" => {
                    let name = op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    if res
                        .and_then(|r| self.dict_in(r, b"ExtGState"))
                        .and_then(|d| d.get(name).ok())
                        .and_then(|o| self.doc.dereference(o).ok())
                        .and_then(|(_, o)| o.as_dict().ok())
                        .is_some_and(|d| d.has(b"Font"))
                    {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn marked_keys(&self, op: &Operation, res: &Dictionary) -> bool {
        const KEYS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];
        let props = match op.operands.get(1) {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Name(n)) => self.dict_in(res, b"Properties").and_then(|p| p.get(n).ok()).and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok()),
            _ => None,
        };
        props.is_some_and(|p| KEYS.iter().any(|k| p.has(k)))
    }

    /// `BDC` with `ActualText`, `Alt` or `E` (inline, or by name through the page's Properties) loses those entries.
    fn strip_marked(&self, op: &Operation, res: &Dictionary) -> Option<Operation> {
        const KEYS: [&[u8]; 3] = [b"ActualText", b"Alt", b"E"];
        let props = match op.operands.get(1)? {
            Object::Dictionary(d) => d.clone(),
            Object::Name(n) => self.dict_in(res, b"Properties").and_then(|p| p.get(n).ok()).and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok())?.clone(),
            _ => return None,
        };
        if super::planted("keep_marked") || !KEYS.iter().any(|k| props.has(k)) {
            return None;
        }
        let mut p = props;
        for k in KEYS {
            p.remove(k);
        }
        Some(Operation::new(&op.operator, vec![op.operands[0].clone(), Object::Dictionary(p)]))
    }

    /// The letter and word spacing of the page that a later untouched line may use stays; any other value is written as 0.
    fn clean_state(&self, op: &Operation) -> Operation {
        let mut o = op.clone();
        let fix = |v: &mut Object, tc: bool| {
            if let Some(x) = num(v) {
                let ok = if tc { self.plan.tc_ok(x) } else { self.plan.tw_ok(x) };
                if !ok {
                    *v = Object::Integer(0);
                }
            }
        };
        match op.operator.as_str() {
            "Tc" => o.operands.iter_mut().for_each(|v| fix(v, true)),
            "Tw" => o.operands.iter_mut().for_each(|v| fix(v, false)),
            "\"" if o.operands.len() == 3 => {
                fix(&mut o.operands[0], false);
                fix(&mut o.operands[1], true);
            }
            _ => {}
        }
        o
    }

    /// Reads one text object (the instructions between `BT` and `ET`), decides which letters lie under a box, and
    /// writes it again. An object that no covered or hidden letter and no covered line touches is written as it was.
    fn text_object(&mut self, obj: &[Operation], res: &Dictionary, gs: &mut Gs, out: &mut Vec<Operation>) -> Result<(), Unsure> {
        let entry = gs.clone();
        let (ev, gl) = self.simulate(obj, res, gs)?;
        if self.collect {
            self.objs.push(gl);
            return Ok(());
        }
        let k_obj = self.obj_no;
        self.obj_no += 1;
        let touched = self.plan.touched.get(k_obj).copied().unwrap_or(false);
        out.push(Operation::new("BT", vec![]));
        if !touched {
            for op in obj {
                self.push_plain(op, res, out);
            }
            out.push(Operation::new("ET", vec![]));
            return Ok(());
        }
        let outs = self.plan.out[k_obj].clone();
        let plan_drop = self.plan.drop[k_obj].clone();
        let keep_blank = self.plan.keep[k_obj].clone();
        let exact_spaces = super::planted("exact_spaces");
        let (tc_ok, tw_ok) = (self.plan.tc_ok(entry.tc), self.plan.tw_ok(entry.tw));
        let mut em: Em = (entry.font.clone(), entry.fs, if tc_ok { entry.tc } else { 0.0 }, if tw_ok { entry.tw } else { 0.0 }, entry.th, entry.rise, entry.tr, entry.tl);
        let mut arr: Vec<Object> = Vec::new();
        let mut buf: Vec<u8> = Vec::new();
        let mut last_vis: Option<usize> = None;
        fn flush(arr: &mut Vec<Object>, buf: &mut Vec<u8>, out: &mut Vec<Operation>) {
            if !buf.is_empty() {
                arr.push(Object::String(std::mem::take(buf), lopdf::StringFormat::Literal));
            }
            if !arr.is_empty() {
                out.push(Operation::new("TJ", vec![Object::Array(std::mem::take(arr))]));
            }
        }
        let state = |want: Em, em: &mut Em, out: &mut Vec<Operation>| {
            if want.0 != em.0 || want.1 != em.1 {
                if let Some(f) = &want.0 {
                    out.push(Operation::new("Tf", vec![Object::Name(f.clone()), number(want.1)]));
                }
            }
            if want.2 != em.2 {
                out.push(Operation::new("Tc", vec![number(want.2)]));
            }
            if want.3 != em.3 {
                out.push(Operation::new("Tw", vec![number(want.3)]));
            }
            if want.4 != em.4 {
                out.push(Operation::new("Tz", vec![number(want.4 * 100.0)]));
            }
            if want.5 != em.5 {
                out.push(Operation::new("Ts", vec![number(want.5)]));
            }
            if want.6 != em.6 {
                out.push(Operation::new("Tr", vec![Object::Integer(want.6)]));
            }
            if want.7 != em.7 {
                out.push(Operation::new("TL", vec![number(want.7)]));
            }
            *em = want;
        };
        // what a letter is written with: a laid out line has no word spacing and only a letter spacing that is a style
        let spacing = |g: &Gl, o: &Out| if o.moved { (o.tc, if exact_spaces { g.st.tw } else { 0.0 }) } else { (g.st.tc, g.st.tw) };
        for e in &ev {
            match e {
                Ev::Other(k) => {
                    flush(&mut arr, &mut buf, out);
                    self.push_plain(&obj[*k], res, out);
                }
                Ev::Glyph(gi) => {
                    let g = &gl[*gi];
                    if (g.removed() && !keep_blank[*gi]) || plan_drop[*gi] || super::planted("drop_visible") {
                        continue;
                    }
                    let o = outs[*gi];
                    let (tc, tw) = spacing(g, &o);
                    let want: Em = (Some(g.st.font.clone()), g.st.fs, tc, tw, g.st.th, g.st.rise, g.st.tr, em.7);
                    // does it follow the letter written before it, possibly after a small kern?
                    let mut kern: Option<f64> = None;
                    if let (Some(pj), true) = (last_vis, *gi > 0) {
                        if pj == *gi - 1 {
                            let (pg, po) = (&gl[pj], outs[pj]);
                            if !o.moved && !po.moved {
                                if !g.fresh {
                                    kern = Some(g.kern);
                                }
                            } else if o.moved && po.moved {
                                let (ptc, ptw) = spacing(pg, &po);
                                let pw = (pg.w / 1000.0 * pg.st.fs + ptc + if pg.space { ptw } else { 0.0 }) * pg.st.th * po.n;
                                let d = o.x - (po.x + pw);
                                if d.abs() < 0.15 * pg.st.fs.abs() * po.n {
                                    kern = Some(-(d / o.n) / (g.st.fs * g.st.th) * 1000.0);
                                }
                            }
                        }
                    }
                    let cont = kern.is_some();
                    let same_state = want.0 == em.0 && want.1 == em.1 && want.2 == em.2 && want.3 == em.3 && want.5 == em.5 && want.6 == em.6;
                    // a program rounds the place of every letter, so the small kerns between two kept letters depend on where the line
                    // had run before them, that is on the covered text: below eight thousandths of an em they are not kept
                    let kn = kern.map(|k| if k.abs() < super::layout::KERN_KEEP * 1000.0 { 0.0 } else { (k * 10.0).round() / 10.0 }).unwrap_or(0.0);
                    if cont && same_state {
                        if kn != 0.0 {
                            if !buf.is_empty() {
                                arr.push(Object::String(std::mem::take(&mut buf), lopdf::StringFormat::Literal));
                            }
                            arr.push(number(kn));
                        }
                    } else {
                        flush(&mut arr, &mut buf, out);
                        state(want, &mut em, out);
                        if !cont {
                            let mut m = g.tm;
                            if o.moved {
                                m[4] += o.shift * m[0];
                                m[5] += o.shift * m[1];
                            }
                            let scale = (gs.ctm[0] * gs.ctm[3] - gs.ctm[1] * gs.ctm[2]).abs().sqrt();
                            let mut place: Vec<Object> = m[..4].iter().map(|v| Object::Real(*v)).collect();
                            place.extend([on_grid(m[4], scale), on_grid(m[5], scale)]);
                            out.push(Operation::new("Tm", place));
                        } else if kn != 0.0 {
                            arr.push(number(kn));
                        }
                    }
                    buf.extend_from_slice(&g.bytes);
                    last_vis = Some(*gi);
                }
            }
        }
        flush(&mut arr, &mut buf, out);
        // what is left of the text state at the end is written too, so later text finds it as it was
        let fin: Em = (gs.font.clone(), gs.fs, if self.plan.tc_ok(gs.tc) { gs.tc } else { 0.0 }, if self.plan.tw_ok(gs.tw) { gs.tw } else { 0.0 }, gs.th, gs.rise, gs.tr, gs.tl);
        state(fin, &mut em, out);
        out.push(Operation::new("ET", vec![]));
        Ok(())
    }

    /// Reads the instructions of a text object in order: where every letter lies, and whether a box covers it.
    fn simulate(&mut self, obj: &[Operation], res: &Dictionary, gs: &mut Gs) -> Result<(Vec<Ev>, Vec<Gl>), Unsure> {
        let (mut tm, mut tlm) = (ID, ID);
        let mut fresh = true;
        let mut carry = 0.0;
        let mut ev: Vec<Ev> = Vec::new();
        let mut gl: Vec<Gl> = Vec::new();
        for (k, op) in obj.iter().enumerate() {
            let a = &op.operands;
            if apply_state(op, gs)? {
                continue;
            }
            match op.operator.as_str() {
                "Td" | "TD" => {
                    let v = nums(op, 2)?;
                    if op.operator == "TD" {
                        gs.tl = -v[1];
                    }
                    tlm = mul(&trans(v[0], v[1]), &tlm);
                    tm = tlm;
                    fresh = true;
                    carry = 0.0;
                }
                "Tm" => {
                    let m = nums(op, 6)?;
                    tlm = [m[0], m[1], m[2], m[3], m[4], m[5]];
                    tm = tlm;
                    fresh = true;
                    carry = 0.0;
                }
                "T*" => {
                    count(a, 0)?;
                    tlm = mul(&trans(0.0, -gs.tl), &tlm);
                    tm = tlm;
                    fresh = true;
                    carry = 0.0;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let list: Vec<&Object> = match op.operator.as_str() {
                        "TJ" => {
                            count(a, 1)?;
                            match &a[0] {
                                Object::Array(v) => v.iter().collect(),
                                _ => return unsure("a text instruction that cannot be read"),
                            }
                        }
                        "\"" => {
                            count(a, 3)?;
                            let (Some(w), Some(c)) = (num(&a[0]), num(&a[1])) else { return unsure("a text instruction that cannot be read") };
                            gs.tw = w;
                            gs.tc = c;
                            vec![&a[2]]
                        }
                        _ => {
                            count(a, 1)?;
                            vec![&a[0]]
                        }
                    };
                    if op.operator != "TJ" && !matches!(list[0], Object::String(..)) {
                        return unsure("a text instruction with a value of the wrong kind");
                    }
                    if op.operator == "'" || op.operator == "\"" {
                        tlm = mul(&trans(0.0, -gs.tl), &tlm);
                        tm = tlm;
                        fresh = true;
                        carry = 0.0;
                    }
                    let Some(name) = gs.font.clone() else { return unsure("text without a font") };
                    if gs.fs == 0.0 {
                        return unsure("text of size zero");
                    }
                    let (asc, desc, two, spw) = match self.font(res, &name) {
                        Some(f) => (f.ascent, f.descent, f.two_byte, f.space_width()),
                        None => return unsure("a font whose letter widths cannot be read"),
                    };
                    for o in list {
                        match o {
                            Object::String(s, _) => {
                                let step = if two { 2 } else { 1 };
                                if s.len() % step != 0 {
                                    return unsure("a text string of odd length in a two-byte font");
                                }
                                for ch in s.chunks(step) {
                                    let code = ch.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
                                    let Some(w) = self.font(res, &name).and_then(|f| f.width(code)) else { return unsure("a letter whose width is not known") };
                                    let space = !two && code == 32;
                                    let blank = self.font(res, &name).map_or(code == 32, |f| f.is_blank(code));
                                    let letters = self.font(res, &name).map_or(1, |f| f.letters(code));
                                    let stop = self.font(res, &name).is_some_and(|f| f.is_stop(code));
                                    let mut adv = w + 1000.0 * gs.tc / gs.fs;
                                    if space {
                                        adv += 1000.0 * gs.tw / gs.fs;
                                    }
                                    let m = mul(&tm, &gs.ctm);
                                    let wx = w / 1000.0 * gs.fs * gs.th;
                                    let (y0, y1) = (desc / 1000.0 * gs.fs + gs.rise, asc / 1000.0 * gs.fs + gs.rise);
                                    let ab = bounds_of(&m, 0.0, y0.min(y1), wx, y0.max(y1));
                                    // drawn invisible, or under a picture that is drawn later: the text layer of a scan
                                    let below = self.over.iter().any(|(k, r)| *k > self.at && holds(r, &ab, 0.0));
                                    let hidden = (gs.tr == 3 && !super::planted("keep_hidden") || below) && self.hide_hidden;
                                    let boxes: Vec<usize> = if super::planted("no_cut") || hidden {
                                        Vec::new()
                                    } else {
                                        (0..self.boxes.len()).filter(|&i| covers_enough(&ab, &self.boxes[i])).collect()
                                    };
                                    let hit = !boxes.is_empty();
                                    if hit || hidden {
                                        match self.dict_in(res, b"Font").and_then(|fd| fd.get(&name).ok()) {
                                            Some(Object::Reference(r)) => {
                                                self.covered_fonts.insert(*r);
                                            }
                                            _ => return unsure("a font that is not an object of its own"),
                                        }
                                    }
                                    if hit {
                                        self.stats.glyphs += 1;
                                    } else if hidden {
                                        self.stats.hidden += 1;
                                    }
                                    let st = Ts { font: name.clone(), fs: gs.fs, tc: gs.tc, tw: gs.tw, th: gs.th, rise: gs.rise, tr: gs.tr };
                                    ev.push(Ev::Glyph(gl.len()));
                                    gl.push(Gl {
                                        bytes: ch.to_vec(),
                                        hit,
                                        hidden: hidden && !hit,
                                        boxes,
                                        w,
                                        asc,
                                        desc,
                                        spw,
                                        adv,
                                        tm,
                                        kern: carry,
                                        fresh,
                                        space,
                                        blank,
                                        letters,
                                        stop,
                                        st,
                                        ctm: gs.ctm,
                                        ab,
                                        clips: gs.clips.clone(),
                                    });
                                    fresh = false;
                                    carry = 0.0;
                                    tm = mul(&trans(adv / 1000.0 * gs.fs * gs.th, 0.0), &tm);
                                }
                            }
                            o => match num(o) {
                                Some(kn) if kn.is_finite() => {
                                    carry += kn;
                                    tm = mul(&trans(-kn / 1000.0 * gs.fs * gs.th, 0.0), &tm);
                                }
                                _ => return unsure("a text instruction that cannot be read"),
                            },
                        }
                    }
                }
                o if !allowed_in_text(o) => return unsure("an instruction inside text that is not allowed there"),
                _ => ev.push(Ev::Other(k)),
            }
        }
        Ok((ev, gl))
    }
}

/// Takes out the marks that tie text to the structure of the document, which is not in the copy: they are numbered in
/// the order of the text and may hold it in words (`ActualText`). Marks of layers that can be switched stay.
pub fn drop_marks(ops: &mut Vec<Operation>) {
    let mut stack: Vec<bool> = Vec::new();
    ops.retain(|op| match op.operator.as_str() {
        "BDC" | "BMC" => {
            let layer = op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"OC");
            stack.push(layer);
            layer
        }
        "EMC" => stack.pop().unwrap_or(true),
        "MP" | "DP" => false,
        _ => true,
    });
}

/// Decodes all content streams of a page into instructions.
pub fn decode(doc: &Document, page: lopdf::ObjectId) -> Result<Vec<Operation>, Unsure> {
    let mut all = Vec::new();
    for id in doc.get_page_contents(page) {
        let Ok(Object::Stream(s)) = doc.get_object(id) else { return unsure("page instructions that cannot be read") };
        match s.decompressed_content_with_limit(256 << 20) {
            Ok(b) => {
                all.extend_from_slice(&b);
                all.push(b'\n');
            }
            Err(_) => return unsure("page instructions that cannot be unpacked"),
        }
    }
    match Content::decode(&all) {
        Ok(c) => Ok(known(c.operations)),
        Err(_) => unsure("page instructions that cannot be read"),
    }
}

/// A letter goes when the box covers more than a tenth of its width and a fifth of its height: nothing beside the
/// word is taken with it.
pub(super) fn covers_enough(a: &Rect, b: &Rect) -> bool {
    let ox = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let oy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let (wa, ha) = (a[2] - a[0], a[3] - a[1]);
    let x_ok = if wa < 1e-6 { a[0] >= b[0] && a[0] <= b[2] } else { ox > 0.1 * wa };
    x_ok && oy > 0.2 * ha.max(1e-9)
}

/// `inner` lies wholly inside `outer`, within `tol` points.
/// The other way round of a matrix.
pub fn inverse(m: &Mat) -> Option<Mat> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

/// A way on the page as a way in the numbers that are drawn under `ctm`.
fn turn_back(ctm: &Mat, d: (f64, f64)) -> Option<(f64, f64)> {
    let i = inverse(ctm)?;
    Some((d.0 * i[0] + d.1 * i[2], d.0 * i[1] + d.1 * i[3]))
}

/// Moves what is drawn next by a way on the page. The last instruction must be the `cm` that places it.
fn shift_last(out: &mut [Operation], ctm: &Mat, d: (f64, f64)) -> bool {
    let Some(last) = out.last_mut().filter(|o| o.operator == "cm") else { return false };
    let Ok(v) = nums(last, 6) else { return false };
    let Some(outer) = Mat::try_from(v.clone()).ok().and_then(|m| inverse(&m)).map(|i| mul(&i, ctm)) else { return false };
    let Some((x, y)) = turn_back(&outer, d) else { return false };
    last.operands[4] = r4(v[4] + x);
    last.operands[5] = r4(v[5] + y);
    true
}

/// A piece of a path moved by a way in its own numbers.
fn shifted(mut op: Operation, d: (f64, f64)) -> Operation {
    let n = match op.operator.as_str() {
        "re" => 2,
        "m" | "l" | "c" | "v" | "y" => op.operands.len(),
        _ => 0,
    };
    if d != (0.0, 0.0) {
        for (k, o) in op.operands.iter_mut().take(n).enumerate() {
            if let Some(v) = num(o) {
                *o = r4(v + if k % 2 == 0 { d.0 } else { d.1 });
            }
        }
    }
    op
}

/// A closed path of four sides along the axes as a rectangle (two opposite corners), and what else stood in it.
fn as_rectangle(sub: &[Operation]) -> Option<(Rect, Vec<Operation>)> {
    let closed = sub.iter().any(|o| o.operator == "h");
    let mut p: Vec<(f64, f64)> = Vec::new();
    for o in sub.iter().filter(|o| matches!(o.operator.as_str(), "m" | "l")) {
        let v = nums(o, 2).ok()?;
        p.push((v[0], v[1]));
    }
    if sub.iter().any(|o| !matches!(o.operator.as_str(), "m" | "l" | "h" | "W" | "W*")) {
        return None;
    }
    let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
    if p.len() == 5 && same(p[0].0, p[4].0) && same(p[0].1, p[4].1) {
        p.pop();
    } else if !closed {
        return None;
    }
    let [a, b, c, d] = <[(f64, f64); 4]>::try_from(p).ok()?;
    let across = same(a.1, b.1) && same(b.0, c.0) && same(c.1, d.1) && same(d.0, a.0);
    let along = same(a.0, b.0) && same(b.1, c.1) && same(c.0, d.0) && same(d.1, a.1);
    (across || along).then(|| ([a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)], sub.iter().filter(|o| o.operator.starts_with('W')).cloned().collect()))
}

pub(super) fn holds(outer: &Rect, inner: &Rect, tol: f64) -> bool {
    inner[0] >= outer[0] - tol && inner[1] >= outer[1] - tol && inner[2] <= outer[2] + tol && inner[3] <= outer[3] + tol
}

/// Takes out what does nothing: a `q` ... `Q` pair in which nothing is drawn or shown (`Q` puts back all the state it
/// set, so a place, a colour or a clip in it does nothing), a pair that holds only other pairs, and an `n` that ends
/// no path. What a covered text leaves
/// behind is such a scope: a text object that lost all its letters still stands where the covered text began (a
/// centred name), and a clip that a program wrote only because a covered word was too wide for its cell. The marks of
/// the structure inside stay. Inside a text object a scope that moves the text is kept (the text matrix is not put back).
pub fn idle_scopes(ops: Vec<Operation>) -> Vec<Operation> {
    const NEUTRAL: [&str; 5] = ["BDC", "EMC", "BMC", "DP", "MP"];
    const PATH: [&str; 9] = ["re", "m", "l", "c", "v", "y", "h", "W", "W*"];
    // what sets state only; anything else (showing text, painting, pictures, shadings, unknown operators) is busy
    const STATE: [&str; 38] = [
        "cm", "w", "J", "j", "M", "d", "ri", "i", "gs", "CS", "cs", "SC", "SCN", "sc", "scn", "G", "g", "RG", "rg", "K", "k", "Tc", "Tw", "Tz", "TL", "Tf", "Tr", "Ts", "m", "l",
        "c", "v", "y", "h", "re", "W", "W*", "n",
    ];
    const MOVE: [&str; 4] = ["Td", "TD", "Tm", "T*"];
    let mut ops: Vec<Operation> = ops;
    let mut prev: Option<String> = None;
    ops.retain(|o| {
        let keep = o.operator != "n" || prev.as_deref().is_some_and(|p| PATH.contains(&p));
        prev = Some(o.operator.clone());
        keep
    });
    let mut drop = vec![false; ops.len()];
    // for every open `q`: its index, whether something in it paints, and whether a text object was open at it
    let mut stack: Vec<(usize, bool, bool)> = Vec::new();
    let mut in_text = false;
    fn busy_all(stack: &mut [(usize, bool, bool)]) {
        stack.iter_mut().for_each(|t| t.1 = true);
    }
    for (i, o) in ops.iter().enumerate() {
        match o.operator.as_str() {
            "q" => stack.push((i, false, in_text)),
            "Q" => {
                if let Some((q, busy, text_at_q)) = stack.pop() {
                    // a scope that opens a text object and leaves it open behind it (or the other way round) is kept
                    if !busy && text_at_q == in_text {
                        for (k, d) in drop.iter_mut().enumerate().take(i + 1).skip(q) {
                            *d = !NEUTRAL.contains(&ops[k].operator.as_str());
                        }
                    }
                }
            }
            "BT" => in_text = true,
            "ET" => {
                in_text = false;
                // a text object opened outside a scope and closed inside it (or the other way round) keeps both
                if stack.last().is_some_and(|t| t.2) {
                    busy_all(&mut stack);
                }
            }
            op if NEUTRAL.contains(&op) || STATE.contains(&op) => {}
            op if MOVE.contains(&op) => {
                if stack.last().is_some_and(|t| t.2) {
                    busy_all(&mut stack);
                }
            }
            _ => busy_all(&mut stack),
        }
    }
    let mut k = 0;
    ops.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    // then a pair in which only other pairs and marks stand directly does nothing either, however the program nested
    // its pairs (LibreOffice nests the pairs of table cells differently when a name is wider than its cell)
    let mut drop = vec![false; ops.len()];
    let mut stack: Vec<(usize, bool)> = Vec::new();
    for (i, o) in ops.iter().enumerate() {
        match o.operator.as_str() {
            "q" => stack.push((i, false)),
            "Q" => {
                if let Some((q, busy)) = stack.pop() {
                    if !busy {
                        drop[q] = true;
                        drop[i] = true;
                    }
                }
            }
            op if NEUTRAL.contains(&op) => {}
            _ => {
                if let Some(t) = stack.last_mut() {
                    t.1 = true;
                }
            }
        }
    }
    let mut k = 0;
    ops.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    ops
}

/// The page space bounds of everything a path draws, with half a line width on every side when it is stroked.
fn path_bounds(ops: &[Operation], ctm: &Mat, lw: f64) -> Option<Rect> {
    let mut b: Option<Rect> = None;
    let mut add = |x: f64, y: f64| {
        let q = bounds_of(ctm, x, y, x, y);
        b = Some(match b {
            None => q,
            Some(o) => [o[0].min(q[0]), o[1].min(q[1]), o[2].max(q[2]), o[3].max(q[3])],
        });
    };
    for o in ops {
        let v: Vec<f64> = o.operands.iter().filter_map(num).collect();
        match o.operator.as_str() {
            "re" if v.len() == 4 => {
                add(v[0], v[1]);
                add(v[0] + v[2], v[1] + v[3]);
            }
            "m" | "l" | "c" | "v" | "y" => v.chunks(2).filter(|c| c.len() == 2).for_each(|c| add(c[0], c[1])),
            _ => {}
        }
    }
    let scale = (ctm[0] * ctm[3] - ctm[1] * ctm[2]).abs().sqrt();
    let pad = lw * scale / 2.0;
    b.map(|r| [r[0] - pad, r[1] - pad, r[2] + pad, r[3] + pad])
}

/// The rectangle of a clip that is one `re` and nothing else, when the page is not turned slantwise.
fn clip_rect(ops: &[Operation], ctm: &Mat) -> Option<Rect> {
    let axis = (ctm[1].abs() < 1e-9 && ctm[2].abs() < 1e-9) || (ctm[0].abs() < 1e-9 && ctm[3].abs() < 1e-9);
    let paths: Vec<&Operation> = ops.iter().filter(|o| !o.operator.starts_with('W')).collect();
    let plain = paths.first().is_some_and(|o| o.operator == "re") && paths[1..].iter().all(|o| o.operator == "h");
    (axis && (plain || as_rectangle(ops).is_some())).then(|| path_bounds(ops, ctm, 0.0)).flatten()
}
