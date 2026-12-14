//! Walks the drawing instructions of a page and cuts out every letter that lies under a box.
//!
//! A letter that cannot be placed exactly is a fault (`Unsure`), never a guess: the caller then makes the whole page
//! a picture. The reasons are plain words and never contain page text.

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
    fonts: HashMap<Vec<u8>, Option<Font>>,
}

enum Item {
    Glyph { bytes: Vec<u8>, removed: bool, adv: f64 },
    Num(f64),
}

/// The grid for a covered run: a tenth of the font size, in thousandths.
const GRID: f64 = 100.0;

impl<'a> Walker<'a> {
    pub fn new(doc: &'a Document, boxes: &'a [Rect], hide_hidden: bool) -> Self {
        Walker { doc, boxes, hide_hidden, stats: Stats::default(), fonts: HashMap::new() }
    }

    fn dict_in<'b>(&'b self, res: &'b Dictionary, k: &[u8]) -> Option<&'b Dictionary> {
        res.get(k).ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok())
    }

    fn font(&mut self, res: &Dictionary, name: &[u8]) -> Option<&Font> {
        if !self.fonts.contains_key(name) {
            let f = self
                .dict_in(res, b"Font")
                .and_then(|fd| fd.get(name).ok())
                .and_then(|o| self.doc.dereference(o).ok())
                .and_then(|(_, o)| o.as_dict().ok())
                .and_then(|d| Font::load(self.doc, d));
            self.fonts.insert(name.to_vec(), f);
        }
        self.fonts.get(name).and_then(|f| f.as_ref())
    }

    /// Takes the instructions of one page (or form) and returns the instructions without the letters under the boxes.
    pub fn walk(&mut self, ops: Vec<Operation>, res: &Dictionary, ctm: Mat) -> Result<Vec<Operation>, Unsure> {
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        let mut gs = Gs { ctm, font: None, fs: 0.0, tc: 0.0, tw: 0.0, th: 1.0, rise: 0.0, tr: 0 };
        let mut stack: Vec<Gs> = Vec::new();
        let (mut tm, mut tlm, mut tl) = (ID, ID, 0.0);
        for op in ops {
            let a = &op.operands;
            let n = |i: usize| a.get(i).and_then(num);
            match op.operator.as_str() {
                "q" => stack.push(gs.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        gs = s
                    }
                }
                "cm" => {
                    let m: Vec<f64> = a.iter().filter_map(num).collect();
                    if m.len() != 6 {
                        return unsure("a transformation that cannot be read");
                    }
                    gs.ctm = mul(&[m[0], m[1], m[2], m[3], m[4], m[5]], &gs.ctm);
                }
                "BT" => {
                    tm = ID;
                    tlm = ID;
                }
                "Tf" => {
                    gs.font = a.first().and_then(|o| o.as_name().ok()).map(|x| x.to_vec());
                    gs.fs = n(1).unwrap_or(0.0);
                }
                "Tc" => gs.tc = n(0).unwrap_or(0.0),
                "Tw" => gs.tw = n(0).unwrap_or(0.0),
                "Tz" => gs.th = n(0).unwrap_or(100.0) / 100.0,
                "TL" => tl = n(0).unwrap_or(0.0),
                "Ts" => gs.rise = n(0).unwrap_or(0.0),
                "Tr" => gs.tr = n(0).unwrap_or(0.0) as i64,
                "Td" | "TD" => {
                    let (x, y) = (n(0).unwrap_or(0.0), n(1).unwrap_or(0.0));
                    if op.operator == "TD" {
                        tl = -y;
                    }
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, x, y], &tlm);
                    tm = tlm;
                }
                "Tm" => {
                    let m: Vec<f64> = a.iter().filter_map(num).collect();
                    if m.len() != 6 {
                        return unsure("a text position that cannot be read");
                    }
                    tlm = [m[0], m[1], m[2], m[3], m[4], m[5]];
                    tm = tlm;
                }
                "T*" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -tl], &tlm);
                    tm = tlm;
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    if op.operator == "'" || op.operator == "\"" {
                        if op.operator == "\"" {
                            gs.tw = n(0).unwrap_or(0.0);
                            gs.tc = n(1).unwrap_or(0.0);
                        }
                        tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -tl], &tlm);
                        tm = tlm;
                    }
                    let list: Vec<&Object> = match op.operator.as_str() {
                        "TJ" => match a.first() {
                            Some(Object::Array(v)) => v.iter().collect(),
                            _ => return unsure("a text instruction that cannot be read"),
                        },
                        "\"" => a.get(2).into_iter().collect(),
                        _ => a.first().into_iter().collect(),
                    };
                    let (new, changed) = self.show(&list, res, &gs, &mut tm)?;
                    if !changed {
                        out.push(op);
                        continue;
                    }
                    // a changed `'` or `"` is written as the plain moves and a TJ, so nothing else in the state differs
                    if op.operator == "\"" {
                        out.push(Operation::new("Tw", vec![a[0].clone()]));
                        out.push(Operation::new("Tc", vec![a[1].clone()]));
                    }
                    if op.operator == "'" || op.operator == "\"" {
                        out.push(Operation::new("T*", vec![]));
                    }
                    if !new.is_empty() {
                        out.push(Operation::new("TJ", vec![Object::Array(new)]));
                    }
                    continue;
                }
                "Do" => {
                    let name = a.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                    let x = self.dict_in(res, b"XObject").and_then(|d| d.get(name).ok()).and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_stream().ok());
                    match x.and_then(|s| s.dict.get(b"Subtype").ok()).and_then(|o| o.as_name().ok()) {
                        Some(b"Image") | Some(b"Form") | None => {
                            // pictures and forms are handled by the caller's hooks; here only what cannot be hit is allowed
                            if self.hook_do(&gs.ctm, x)? {
                                return unsure("a picture or a form under a box");
                            }
                        }
                        _ => return unsure("a drawn object of an unknown kind"),
                    }
                }
                "sh" => return unsure("a gradient that may lie under a box"),
                "BI" => {
                    if self.hook_inline(&gs.ctm)? {
                        return unsure("a picture inside the instructions");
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
                "BDC" | "DP" => {
                    if let Some(op2) = self.strip_marked(&op, res) {
                        self.stats.marked += 1;
                        out.push(op2);
                        continue;
                    }
                }
                "d0" | "d1" => return unsure("glyph drawing instructions in a page"),
                _ => {}
            }
            out.push(op);
        }
        Ok(out)
    }

    /// For pictures and forms (next step): true when the object lies under a box and is not handled.
    fn hook_do(&self, ctm: &Mat, x: Option<&lopdf::Stream>) -> Result<bool, Unsure> {
        let Some(s) = x else { return Ok(true) };
        let bb: Vec<f64> = match s.dict.get(b"BBox").ok().and_then(|o| self.doc.dereference(o).ok()).map(|(_, o)| o) {
            Some(Object::Array(v)) => v.iter().filter_map(num).collect(),
            _ => vec![0.0, 0.0, 1.0, 1.0],
        };
        if bb.len() != 4 {
            return Ok(true);
        }
        let b = if s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image") {
            bounds_of(ctm, 0.0, 0.0, 1.0, 1.0)
        } else {
            bounds_of(ctm, bb[0], bb[1], bb[2], bb[3])
        };
        Ok(meets(&b, self.boxes))
    }

    fn hook_inline(&self, _ctm: &Mat) -> Result<bool, Unsure> {
        Ok(true)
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

    /// One text show: returns the new TJ array and whether anything changed. Moves `tm` as the original text does.
    fn show(&mut self, list: &[&Object], res: &Dictionary, gs: &Gs, tm: &mut Mat) -> Result<(Vec<Object>, bool), Unsure> {
        let Some(name) = gs.font.clone() else { return unsure("text without a font") };
        if gs.fs == 0.0 {
            return unsure("text of size zero");
        }
        let (asc, desc, two) = match self.font(res, &name) {
            Some(f) => (f.ascent, f.descent, f.two_byte),
            None => return unsure("a font whose letter widths cannot be read"),
        };
        let hidden = gs.tr == 3 && self.hide_hidden && !super::planted("keep_hidden");
        let mut items: Vec<Item> = Vec::new();
        for o in list {
            match o {
                Object::String(s, _) => {
                    let step = if two { 2 } else { 1 };
                    if s.len() % step != 0 {
                        return unsure("a text string of odd length in a two-byte font");
                    }
                    for ch in s.chunks(step) {
                        let code = ch.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
                        let w = match self.font(res, &name).and_then(|f| f.width(code)) {
                            Some(w) => w,
                            None => return unsure("a letter whose width is not known"),
                        };
                        let mut adv = w + 1000.0 * gs.tc / gs.fs;
                        if !two && code == 32 {
                            adv += 1000.0 * gs.tw / gs.fs;
                        }
                        let m = mul(tm, &gs.ctm);
                        let wx = w / 1000.0 * gs.fs * gs.th;
                        let (y0, y1) = (desc / 1000.0 * gs.fs + gs.rise, asc / 1000.0 * gs.fs + gs.rise);
                        let hit = !super::planted("no_cut") && meets(&bounds_of(&m, 0.0, y0.min(y1), wx, y0.max(y1)), self.boxes);
                        let removed = hit || hidden;
                        if removed {
                            if hit {
                                self.stats.glyphs += 1;
                            } else {
                                self.stats.hidden += 1;
                            }
                        }
                        items.push(Item::Glyph { bytes: ch.to_vec(), removed, adv });
                        let tx = adv / 1000.0 * gs.fs * gs.th;
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                    }
                }
                o => match num(o) {
                    Some(k) => {
                        items.push(Item::Num(k));
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, -k / 1000.0 * gs.fs * gs.th, 0.0], tm);
                    }
                    None => return unsure("a text instruction that cannot be read"),
                },
            }
        }
        let any = items.iter().any(|i| matches!(i, Item::Glyph { removed: true, .. }));
        if !any {
            return Ok((Vec::new(), false));
        }
        // a number next to a removed letter belongs to the removed run
        let glyph_removed = |i: usize, dir: i64| -> bool {
            let mut k = i as i64 + dir;
            while k >= 0 && (k as usize) < items.len() {
                if let Item::Glyph { removed, .. } = &items[k as usize] {
                    return *removed;
                }
                k += dir;
            }
            false
        };
        let mut out: Vec<Object> = Vec::new();
        let mut buf: Vec<u8> = Vec::new();
        let mut run: Option<f64> = None;
        let flush = |buf: &mut Vec<u8>, out: &mut Vec<Object>| {
            if !buf.is_empty() {
                out.push(Object::String(std::mem::take(buf), lopdf::StringFormat::Literal));
            }
        };
        let close = |run: &mut Option<f64>, out: &mut Vec<Object>| {
            if let Some(s) = run.take() {
                let n = (s / GRID).round() * GRID;
                if n != 0.0 {
                    out.push(Object::Integer(-(n as i64)));
                }
            }
        };
        for (i, it) in items.iter().enumerate() {
            match it {
                Item::Glyph { removed: true, adv, .. } => {
                    flush(&mut buf, &mut out);
                    if super::planted("per_glyph") {
                        out.push(Object::Real(-*adv));
                    } else {
                        *run.get_or_insert(0.0) += adv;
                    }
                }
                Item::Glyph { bytes, adv: _, removed: false } => {
                    close(&mut run, &mut out);
                    buf.extend_from_slice(bytes);
                }
                Item::Num(k) => {
                    if glyph_removed(i, -1) || glyph_removed(i, 1) {
                        flush(&mut buf, &mut out);
                        // the run is open or opens next; a number moves left when positive
                        *run.get_or_insert(0.0) -= k;
                    } else {
                        flush(&mut buf, &mut out);
                        close(&mut run, &mut out);
                        out.push(Object::Real(*k));
                    }
                }
            }
        }
        flush(&mut buf, &mut out);
        close(&mut run, &mut out);
        Ok((out, true))
    }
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
