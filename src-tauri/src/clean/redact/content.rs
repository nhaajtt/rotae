//! Walks the drawing instructions of a page and cuts out every letter that lies under a box.
//!
//! A letter that cannot be placed exactly is a fault (`Unsure`), never a guess: the caller then makes the whole page
//! a picture. The reasons are plain words and never contain page text.
//!
//! What a person with a hex editor and the fonts could still learn from the copy is kept small on purpose: no
//! position, no spacing and no width of a covered letter is written. The text after a covered run starts at a
//! distance from what lay before it that is rounded to a grid (a tenth of the font size), so only the rough length of
//! the covered run shows.

use super::font::Font;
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
    /// Where in the new instructions the operand that set `Tw` / `Tc` was written (to round it afterwards).
    tw_src: Option<(usize, usize)>,
    tc_src: Option<(usize, usize)>,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub glyphs: usize,
    pub hidden: usize,
    pub marked: usize,
}

pub struct Walker<'a> {
    pub doc: &'a Document,
    pub boxes: &'a [Rect],
    /// Text drawn invisible goes entirely: the hidden layer of a scan often lies a little beside the picture.
    pub hide_hidden: bool,
    pub stats: Stats,
    /// Depth of `q` left open at the end of the instructions walked last.
    pub open_q: usize,
    fonts: HashMap<String, Option<Font>>,
    patched: HashMap<(usize, usize), f64>,
}

/// The grid for a covered run: a tenth of the font size, in thousandths.
const GRID: f64 = 100.0;

/// What a letter was drawn with.
#[derive(Clone)]
struct Ts {
    font: Vec<u8>,
    fs: f64,
    tc: f64,
    tw: f64,
    th: f64,
    rise: f64,
    tr: i64,
}

struct Gl {
    bytes: Vec<u8>,
    removed: bool,
    /// Advance in thousandths of the font size, with `Tc` and `Tw`.
    adv: f64,
    /// Text matrix at the origin of the letter.
    tm: Mat,
    /// Numbers of a `TJ` standing directly before the letter.
    kern: f64,
    /// A move of the text position came between this letter and the one before.
    fresh: bool,
    space: bool,
    st: Ts,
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

fn wq(x: f64, q: f64) -> f64 {
    if x == 0.0 || q <= 0.0 {
        x
    } else {
        (x / q).round() * q
    }
}

fn number(v: f64) -> Object {
    if v == v.trunc() && v.abs() < 1e9 {
        Object::Integer(v as i64)
    } else {
        Object::Real(v)
    }
}

/// Inside a text object only these may stand; anything else makes the page "not sure".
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

#[derive(Default)]
struct PathAcc {
    free: usize,
    curve: bool,
    b: Option<Rect>,
}

impl PathAcc {
    fn add(&mut self, ctm: &Mat, x: f64, y: f64) {
        let p = bounds_of(ctm, x, y, x, y);
        self.b = Some(match self.b {
            None => p,
            Some(b) => [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[2]), b[3].max(p[3])],
        });
    }
}

impl<'a> Walker<'a> {
    pub fn new(doc: &'a Document, boxes: &'a [Rect], hide_hidden: bool) -> Self {
        Walker { doc, boxes, hide_hidden, stats: Stats::default(), open_q: 0, fonts: HashMap::new(), patched: HashMap::new() }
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

    /// Takes the instructions of one page (or form) and returns the instructions without the letters under the boxes.
    pub fn walk(&mut self, ops: Vec<Operation>, res: &Dictionary, ctm: Mat) -> Result<Vec<Operation>, Unsure> {
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        let mut gs = Gs { ctm, font: None, fs: 0.0, tc: 0.0, tw: 0.0, th: 1.0, rise: 0.0, tr: 0, tl: 0.0, tw_src: None, tc_src: None };
        let mut stack: Vec<Gs> = Vec::new();
        let mut path = PathAcc::default();
        let mut i = 0;
        while i < ops.len() {
            let op = &ops[i];
            let a = &op.operands;
            if matches!(op.operator.as_str(), "Tf" | "Tc" | "Tw" | "Tz" | "TL" | "Ts" | "Tr") {
                apply_state(op, &mut gs)?;
                match op.operator.as_str() {
                    "Tw" => gs.tw_src = Some((out.len(), 0)),
                    "Tc" => gs.tc_src = Some((out.len(), 0)),
                    _ => {}
                }
                out.push(op.clone());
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
                "cm" => {
                    let m = nums(op, 6)?;
                    gs.ctm = mul(&[m[0], m[1], m[2], m[3], m[4], m[5]], &gs.ctm);
                }
                "BT" => {
                    let Some(len) = ops[i + 1..].iter().position(|o| o.operator == "ET") else { return unsure("a text object that is never closed") };
                    self.text_object(&ops[i + 1..i + 1 + len], res, &mut gs, &mut out)?;
                    i += len + 2;
                    continue;
                }
                "Td" | "TD" | "Tm" | "T*" | "Tj" | "TJ" | "'" | "\"" | "ET" => return unsure("text outside a text object"),
                "Do" => {
                    let name = a.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let x = self.dict_in(res, b"XObject").and_then(|d| d.get(name).ok()).and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_stream().ok());
                    if self.hook_do(&gs.ctm, x, 0)? {
                        return unsure("a picture or a form under a box");
                    }
                }
                "sh" => return unsure("a gradient that may lie under a box"),
                "BI" => {
                    if meets(&bounds_of(&gs.ctm, 0.0, 0.0, 1.0, 1.0), self.boxes) {
                        return unsure("a picture inside the instructions");
                    }
                }
                "m" | "l" | "re" | "c" | "v" | "y" => {
                    let need = match op.operator.as_str() {
                        "m" | "l" => 2,
                        "re" => 4,
                        "c" => 6,
                        _ => 4,
                    };
                    let v = nums(op, need).map_err(|_| Unsure("a drawing instruction that cannot be read".into()))?;
                    if op.operator == "re" {
                        path.add(&gs.ctm, v[0], v[1]);
                        path.add(&gs.ctm, v[0] + v[2], v[1] + v[3]);
                    } else {
                        if matches!(op.operator.as_str(), "c" | "v" | "y") {
                            path.curve = true;
                        }
                        path.free += 1;
                        for k in (0..v.len()).step_by(2) {
                            path.add(&gs.ctm, v[k], v[k + 1]);
                        }
                    }
                }
                "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "n" => {
                    // straight lines and rectangles may stay under the cover; curves and many points are drawings
                    let p = std::mem::take(&mut path);
                    if let Some(b) = p.b {
                        if (p.curve || p.free > 4) && meets(&b, self.boxes) {
                            return unsure("a drawing with curves or many points under a box");
                        }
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

    /// An instruction outside the text goes through as it is (marked content loses its text entries).
    fn push_plain(&mut self, op: &Operation, res: &Dictionary, out: &mut Vec<Operation>) {
        if matches!(op.operator.as_str(), "BDC" | "DP") {
            if let Some(op2) = self.strip_marked(op, res) {
                self.stats.marked += 1;
                out.push(op2);
                return;
            }
        }
        out.push(op.clone());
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
        let Ok(c) = Content::decode(&bytes) else { return unsure("a form that cannot be read") };
        let res = s.dict.get(b"Resources").ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok());
        for op in &c.operations {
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

    /// Reads one text object (the instructions between `BT` and `ET`), decides which letters lie under a box, and
    /// writes it again. An object without removed letters is written as it was.
    fn text_object(&mut self, obj: &[Operation], res: &Dictionary, gs: &mut Gs, out: &mut Vec<Operation>) -> Result<(), Unsure> {
        let entry = gs.clone();
        let (ev, gl) = self.simulate(obj, res, gs)?;
        let touched = gl.iter().any(|g| g.removed);
        out.push(Operation::new("BT", vec![]));
        if !touched {
            for op in obj {
                match op.operator.as_str() {
                    "Tw" => gs.tw_src = Some((out.len(), 0)),
                    "Tc" => gs.tc_src = Some((out.len(), 0)),
                    "\"" => {
                        gs.tw_src = Some((out.len(), 0));
                        gs.tc_src = Some((out.len(), 1));
                    }
                    _ => {}
                }
                self.push_plain(op, res, out);
            }
            out.push(Operation::new("ET", vec![]));
            return Ok(());
        }
        if gl.iter().any(|g| g.st.th != 1.0) {
            return unsure("text with a horizontal scale on a line with covered letters");
        }
        // lines, and where the letters after a covered run now start
        let (lines, mut qw, mut qc) = plan_lines(&gl)?;
        // round the spacing that was written before this object, so the exact value stands nowhere in the file
        for (src, v, q) in [(entry.tw_src, entry.tw, &mut qw), (entry.tc_src, entry.tc, &mut qc)] {
            if let Some((idx, k)) = src {
                let qe = q.max(self.patched.get(&(idx, k)).copied().unwrap_or(0.0));
                if qe > 0.0 {
                    self.patched.insert((idx, k), qe);
                    if let Some(slot) = out.get_mut(idx).and_then(|o| o.operands.get_mut(k)) {
                        *slot = Object::Real(wq(v, qe));
                    }
                }
                *q = qe;
            }
        }
        let (qw, qc) = (qw, qc);
        let shift = plan_shift(&gl, &lines, qw, qc);
        let mut em: Em = (entry.font.clone(), entry.fs, wq(entry.tc, qc), wq(entry.tw, qw), entry.th, entry.rise, entry.tr, entry.tl);
        let mut tw_src = entry.tw_src;
        let mut tc_src = entry.tc_src;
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
        let mut state = |want: Em, em: &mut Em, out: &mut Vec<Operation>| {
            if want.0 != em.0 || want.1 != em.1 {
                if let Some(f) = &want.0 {
                    out.push(Operation::new("Tf", vec![Object::Name(f.clone()), number(want.1)]));
                }
            }
            if want.2 != em.2 {
                tc_src = Some((out.len(), 0));
                out.push(Operation::new("Tc", vec![Object::Real(want.2)]));
            }
            if want.3 != em.3 {
                tw_src = Some((out.len(), 0));
                out.push(Operation::new("Tw", vec![Object::Real(want.3)]));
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
        for e in &ev {
            match e {
                Ev::Other(k) => {
                    flush(&mut arr, &mut buf, out);
                    self.push_plain(&obj[*k], res, out);
                }
                Ev::Glyph(gi) => {
                    let g = &gl[*gi];
                    if g.removed || super::planted("drop_visible") {
                        continue;
                    }
                    let want: Em = (Some(g.st.font.clone()), g.st.fs, wq(g.st.tc, qc), wq(g.st.tw, qw), g.st.th, g.st.rise, g.st.tr, em.7);
                    let cont = *gi > 0 && last_vis == Some(*gi - 1) && !g.fresh;
                    let same_state = want.0 == em.0 && want.1 == em.1 && want.2 == em.2 && want.3 == em.3 && want.5 == em.5 && want.6 == em.6;
                    if cont && same_state {
                        if g.kern != 0.0 {
                            if !buf.is_empty() {
                                arr.push(Object::String(std::mem::take(&mut buf), lopdf::StringFormat::Literal));
                            }
                            arr.push(number(g.kern));
                        }
                    } else {
                        flush(&mut arr, &mut buf, out);
                        state(want, &mut em, out);
                        if !cont {
                            let mut m = g.tm;
                            m[4] += shift[*gi] * m[0];
                            m[5] += shift[*gi] * m[1];
                            out.push(Operation::new("Tm", m.iter().map(|v| Object::Real(*v)).collect()));
                        } else if g.kern != 0.0 {
                            arr.push(number(g.kern));
                        }
                    }
                    buf.extend_from_slice(&g.bytes);
                    last_vis = Some(*gi);
                }
            }
        }
        flush(&mut arr, &mut buf, out);
        // what is left of the text state at the end is written too, so later text finds it as it was (rounded)
        let fin: Em = (gs.font.clone(), gs.fs, wq(gs.tc, qc), wq(gs.tw, qw), gs.th, gs.rise, gs.tr, gs.tl);
        state(fin, &mut em, out);
        out.push(Operation::new("ET", vec![]));
        gs.tw_src = tw_src;
        gs.tc_src = tc_src;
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
                    let (asc, desc, two) = match self.font(res, &name) {
                        Some(f) => (f.ascent, f.descent, f.two_byte),
                        None => return unsure("a font whose letter widths cannot be read"),
                    };
                    let hidden = gs.tr == 3 && self.hide_hidden && !super::planted("keep_hidden");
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
                                    let mut adv = w + 1000.0 * gs.tc / gs.fs;
                                    if space {
                                        adv += 1000.0 * gs.tw / gs.fs;
                                    }
                                    let m = mul(&tm, &gs.ctm);
                                    let wx = w / 1000.0 * gs.fs * gs.th;
                                    let (y0, y1) = (desc / 1000.0 * gs.fs + gs.rise, asc / 1000.0 * gs.fs + gs.rise);
                                    let hit = !super::planted("no_cut") && meets(&bounds_of(&m, 0.0, y0.min(y1), wx, y0.max(y1)), self.boxes);
                                    if hit {
                                        self.stats.glyphs += 1;
                                    } else if hidden {
                                        self.stats.hidden += 1;
                                    }
                                    let st = Ts { font: name.clone(), fs: gs.fs, tc: gs.tc, tw: gs.tw, th: gs.th, rise: gs.rise, tr: gs.tr };
                                    ev.push(Ev::Glyph(gl.len()));
                                    gl.push(Gl { bytes: ch.to_vec(), removed: hit || hidden, adv, tm, kern: carry, fresh, space, st });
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

/// Splits the letters of a text object into lines (ranges of letters on one baseline with the same text matrix) and
/// gives the roundings for `Tw` and `Tc` of the lines with covered letters: the sum over such a line is then
/// uncertain by at least the grid, so a justified line gives no exact width back.
type Lines = Vec<(usize, usize)>;

fn plan_lines(gl: &[Gl]) -> Result<(Lines, f64, f64), Unsure> {
    let mut lines = Vec::new();
    let (mut qw, mut qc): (f64, f64) = (0.0, 0.0);
    let mut start = 0;
    while start < gl.len() {
        let g0 = &gl[start];
        let (da, db) = (g0.tm[0], g0.tm[1]);
        let dn = da * da + db * db;
        if !(dn.is_finite() && dn > 1e-12) {
            return unsure("a text matrix that cannot be used");
        }
        let mut end = start + 1;
        while end < gl.len() {
            let (p, c) = (&gl[end - 1], &gl[end]);
            let lin = (0..4).all(|k| (p.tm[k] - c.tm[k]).abs() <= 1e-6 * (1.0 + p.tm[k].abs()));
            let (dx, dy) = (c.tm[4] - p.tm[4], c.tm[5] - p.tm[5]);
            let off = (dx * -db + dy * da) / dn;
            if !lin || off.abs() > 0.05 * c.st.fs.abs() {
                break;
            }
            end += 1;
        }
        let line = &gl[start..end];
        if line.iter().any(|g| g.removed) {
            let fs = line.iter().map(|g| g.st.fs.abs()).fold(0.0, f64::max);
            let grid = GRID / 1000.0 * fs;
            let n_sp = line.iter().filter(|g| g.space && g.st.tw != 0.0).count();
            let n_c = line.iter().filter(|g| g.st.tc != 0.0).count();
            if n_sp > 0 {
                qw = qw.max(grid / n_sp as f64);
            }
            if n_c > 0 {
                qc = qc.max(grid / n_c as f64);
            }
        }
        lines.push((start, end));
        start = end;
    }
    if super::planted("exact_spacing") {
        (qw, qc) = (0.0, 0.0);
    }
    Ok((lines, qw, qc))
}

/// For every letter, how far it moves along its line: a letter that follows a covered run starts at a distance from
/// the end of what lay before the run (as it is written, with the rounded spacing) that is the true distance rounded
/// to the grid, and the letters after it move with it.
fn plan_shift(gl: &[Gl], lines: &[(usize, usize)], qw: f64, qc: f64) -> Vec<f64> {
    let mut shift = vec![0.0; gl.len()];
    if super::planted("exact_places") {
        return shift;
    }
    for &(start, end) in lines {
        let g0 = &gl[start];
        let (da, db) = (g0.tm[0], g0.tm[1]);
        let dn = da * da + db * db;
        let s_of = |g: &Gl| ((g.tm[4] - g0.tm[4]) * da + (g.tm[5] - g0.tm[5]) * db) / dn;
        // the advance as it will be written, in text units
        let adv_w = |g: &Gl| {
            let mut a = g.adv + 1000.0 * (wq(g.st.tc, qc) - g.st.tc) / g.st.fs;
            if g.space {
                a += 1000.0 * (wq(g.st.tw, qw) - g.st.tw) / g.st.fs;
            }
            a / 1000.0 * g.st.fs * g.st.th
        };
        let (mut anchor, mut anchor_w, mut delta, mut run): (Option<f64>, f64, f64, Option<f64>) = (None, 0.0, 0.0, None);
        let mut prev_vis: Option<(usize, f64)> = None; // (index, where it starts as written)
        for k in start..end {
            let g = &gl[k];
            let s = s_of(g);
            if g.removed {
                run.get_or_insert(s);
                continue;
            }
            let written = if let Some(rs) = run.take() {
                let grid = GRID / 1000.0 * g.st.fs.abs();
                let (a, aw) = (anchor.unwrap_or(rs), if anchor.is_some() { anchor_w } else { rs });
                aw + ((s - a) / grid).round() * grid
            } else if let (Some((pi, ps)), false) = (prev_vis, g.fresh) {
                // continues the letter before it: the number between them is the same as in the original
                if pi + 1 == k {
                    ps + adv_w(&gl[pi]) - g.kern / 1000.0 * g.st.fs * g.st.th
                } else {
                    s + delta
                }
            } else {
                s + delta
            };
            delta = written - s;
            shift[k] = delta;
            anchor = Some(s + g.adv / 1000.0 * g.st.fs * g.st.th);
            anchor_w = written + adv_w(g);
            prev_vis = Some((k, written));
        }
    }
    shift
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
        Ok(c) => Ok(c.operations),
        Err(_) => unsure("page instructions that cannot be read"),
    }
}
