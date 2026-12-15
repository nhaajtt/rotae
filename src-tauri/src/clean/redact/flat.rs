//! What a page draws through other objects is written into the page itself: the looks of annotations (comments, form
//! fields, stamps), forms, and pictures inside the instructions. Text in them is then covered like any other text, a
//! form that several pages draw is changed only where it was asked, and nothing that an annotation carries besides its
//! look (the text of a comment, the value of a field, the name of its author, an address) is in the copy.

use super::content::{bounds_of, inverse, meets, mul, num, Mat, Rect, ID};
use super::lists::{self, dict_of, Holder, LISTS};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet};

/// No page grows beyond this many instructions when the forms are written into it.
const MOST: usize = 400_000;

fn numbers(doc: &Document, d: &Dictionary, k: &[u8]) -> Option<Vec<f64>> {
    let a = d.get(k).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok())?;
    a.iter().map(|o| doc.dereference(o).ok().and_then(|(_, o)| num(o)).filter(|v| v.is_finite())).collect()
}

fn matrix(doc: &Document, d: &Dictionary) -> Option<Mat> {
    if !d.has(b"Matrix") {
        return Some(ID);
    }
    numbers(doc, d, b"Matrix").and_then(|v| v.try_into().ok())
}

fn name<'a>(doc: &'a Document, d: &'a Dictionary, k: &[u8]) -> &'a [u8] {
    d.get(k).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_name().ok()).unwrap_or(b"")
}

/// The layers of a document that are switched off: what is in them is not seen, so it goes.
#[derive(Default)]
pub struct Layers {
    off: BTreeSet<ObjectId>,
    pub any: bool,
}

pub fn layers(doc: &Document) -> Layers {
    let refs = |d: &Dictionary, k: &[u8]| -> Vec<ObjectId> {
        let a = d.get(k).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
        a.map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect()).unwrap_or_default()
    };
    let Some(p) = doc.catalog().ok().and_then(|c| c.get(b"OCProperties").ok()).and_then(|o| dict_of(doc, o)) else { return Layers::default() };
    let mut off: BTreeSet<ObjectId> = BTreeSet::new();
    if let Some(d) = p.get(b"D").ok().and_then(|o| dict_of(doc, o)) {
        if name(doc, d, b"BaseState") == b"OFF" {
            off.extend(refs(p, b"OCGs"));
            refs(d, b"ON").iter().for_each(|o| {
                off.remove(o);
            });
        }
        off.extend(refs(d, b"OFF"));
    }
    Layers { off, any: true }
}

impl Layers {
    /// Whether something that belongs to a layer (or to a choice of layers) is seen.
    fn shows(&self, doc: &Document, o: &Object) -> bool {
        let Some(d) = dict_of(doc, o) else { return true };
        if name(doc, d, b"Type") != b"OCMD" {
            return !o.as_reference().is_ok_and(|r| self.off.contains(&r));
        }
        let of: Vec<ObjectId> = match d.get(b"OCGs") {
            Ok(Object::Reference(r)) if !matches!(doc.get_object(*r), Ok(Object::Array(_))) => vec![*r],
            Ok(o) => doc.dereference(o).ok().and_then(|(_, o)| o.as_array().ok()).map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect()).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        if of.is_empty() {
            return true;
        }
        let on = |r: &ObjectId| !self.off.contains(r);
        match name(doc, d, b"P") {
            b"AllOn" => of.iter().all(on),
            b"AnyOff" => !of.iter().all(on),
            b"AllOff" => !of.iter().any(on),
            _ => of.iter().any(on),
        }
    }
}

fn cm(m: &Mat) -> Operation {
    Operation::new("cm", m.iter().map(|v| Object::Real(*v)).collect())
}

/// Writes the looks of the annotations of a page into the page and removes the annotations, whatever happens. A
/// highlight or an underline that meets one of the bands (the boxes over the whole width of the page) is left out: it is
/// as long as the covered text, or stands where a word stood before the line was laid out anew. `gone` lists what went.
pub fn annotations(doc: &mut Document, pid: ObjectId, bands: &[Rect], layers: &Layers, gone: &mut BTreeSet<&'static str>, left: &mut Vec<usize>) -> Option<()> {
    let list = doc.get_dictionary(pid).ok().and_then(|d| d.get(b"Annots").ok()).and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o.clone());
    let Some(list) = list else { return Some(()) };
    doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).ok()?.remove(b"Annots");
    let Object::Array(list) = list else { return None };
    let mut sure = true;
    let mut draw: Vec<(Mat, ObjectId)> = Vec::new();
    for (at, a) in list.iter().enumerate() {
        let Some(d) = dict_of(doc, a) else { continue };
        let kind = name(doc, d, b"Subtype");
        let flags = d.get(b"F").ok().and_then(num).unwrap_or(0.0) as i64;
        let what = match kind {
            b"Link" => "the links",
            b"Widget" => "the form fields (what they show is part of the page now)",
            b"FileAttachment" => "files attached to a page",
            b"Sound" | b"Movie" | b"Screen" | b"RichMedia" | b"3D" => "sounds, films and other media",
            b"Popup" => "",
            _ => "the comments and markings (what is seen of them is part of the page now)",
        };
        if !what.is_empty() {
            gone.insert(what);
        }
        // links and the windows of comments show nothing; hidden ones are not seen
        if kind == b"Link" || kind == b"Popup" || flags & (2 | 32) != 0 || d.get(b"OC").is_ok_and(|o| !layers.shows(doc, o)) {
            continue;
        }
        let look = d.get(b"AP").ok().and_then(|o| dict_of(doc, o)).and_then(|ap| ap.get(b"N").ok()).and_then(|n| match doc.dereference(n) {
            Ok((Some(id), Object::Stream(_))) => Some(id),
            Ok((_, Object::Dictionary(states))) => states.get(name(doc, d, b"AS")).ok().and_then(|o| o.as_reference().ok()),
            _ => None,
        });
        let Some((id, s)) = look.and_then(|id| Some((id, doc.get_object(id).ok()?.as_stream().ok()?))) else {
            if kind == b"Text" {
                gone.insert("the small signs of notes");
                left.push(at);
            }
            continue;
        };
        let (Some(r), Some(b), Some(m)) = (numbers(doc, d, b"Rect").filter(|v| v.len() == 4), numbers(doc, &s.dict, b"BBox").filter(|v| v.len() == 4), matrix(doc, &s.dict)) else {
            sure = false;
            continue;
        };
        let rect = [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])];
        if matches!(kind, b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly") && meets(&rect, bands) && !super::planted("keep_highlight") {
            gone.insert("a marking (highlight, underline) on a line with a covered text");
            left.push(at);
            continue;
        }
        // the box of the look, turned by its matrix, is fitted into the rectangle of the annotation
        let t = bounds_of(&m, b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3]));
        let scale = |a: f64, b: f64, c: f64, d: f64| if (b - a).abs() > 1e-9 { (d - c) / (b - a) } else { 1.0 };
        let (sx, sy) = (scale(t[0], t[2], rect[0], rect[2]), scale(t[1], t[3], rect[1], rect[3]));
        draw.push(([sx, 0.0, 0.0, sy, rect[0] - t[0] * sx, rect[1] - t[1] * sy], id));
    }
    if !draw.is_empty() {
        let (mut ops, mut res) = lists::read(doc, Holder::Page(pid))?;
        let open = balance(&ops)?;
        ops.insert(0, Operation::new("q", vec![]));
        ops.extend((0..=open).map(|_| Operation::new("Q", vec![])));
        let mut xo = res.get(b"XObject").ok().and_then(|o| dict_of(doc, o)).cloned().unwrap_or_default();
        for (k, (m, id)) in draw.into_iter().enumerate() {
            let n = format!("RotaeLook{k}").into_bytes();
            xo.set(n.clone(), Object::Reference(id));
            ops.extend([Operation::new("q", vec![]), cm(&m), Operation::new("Do", vec![Object::Name(n)]), Operation::new("Q", vec![])]);
        }
        res.set("XObject", Object::Dictionary(xo));
        lists::write(doc, Holder::Page(pid), ops, Some(res))?;
    }
    sure.then_some(())
}

/// How many `q` stay open at the end; nothing when a `Q` has no `q`.
fn balance(ops: &[Operation]) -> Option<usize> {
    ops.iter().try_fold(0usize, |n, op| match op.operator.as_str() {
        "q" => Some(n + 1),
        "Q" => n.checked_sub(1),
        _ => Some(n),
    })
}

/// What of the state decides whether a group can be drawn piece by piece.
#[derive(Clone, Copy)]
struct Paint {
    plain: bool,
}

struct Flat<'a> {
    doc: &'a mut Document,
    layers: &'a Layers,
    /// Something in a layer that is switched off was left out.
    unseen: bool,
    out: Vec<Operation>,
    new: Vec<Dictionary>,
}

impl Flat<'_> {
    fn state(&self, res: &Dictionary, n: &[u8], now: Paint) -> Paint {
        let Some(g) = res.get(b"ExtGState").ok().and_then(|o| dict_of(self.doc, o)).and_then(|d| d.get(n).ok()).and_then(|o| dict_of(self.doc, o)) else { return now };
        let mut plain = now.plain;
        let mut any = false;
        let mut ok = true;
        for k in [b"ca".as_slice(), b"CA"] {
            if let Some(v) = g.get(k).ok().and_then(num) {
                any = true;
                ok &= v >= 1.0;
            }
        }
        if g.has(b"BM") {
            any = true;
            ok &= matches!(name(self.doc, g, b"BM"), b"Normal" | b"Compatible");
        }
        if g.has(b"SMask") {
            any = true;
            ok &= name(self.doc, g, b"SMask") == b"None";
        }
        // a state that sets some of them back may leave another one set: only a wholly plain one after nothing else counts
        if any {
            plain = plain && ok;
        }
        Paint { plain }
    }

    /// Whether a form can be written out where it is drawn.
    fn opens(&self, s: &Stream, at: Paint) -> Option<(Mat, [f64; 4])> {
        let d = &s.dict;
        if d.has(b"Ref") || d.has(b"PS") {
            return None;
        }
        if let Some(g) = d.get(b"Group").ok().and_then(|o| dict_of(self.doc, o)) {
            let flag = |k: &[u8]| g.get(k).ok().and_then(|o| self.doc.dereference(o).ok()).and_then(|(_, o)| o.as_bool().ok()).unwrap_or(false);
            if !at.plain || flag(b"K") {
                return None;
            }
            // a group of its own with mixed colours looks different when it is drawn straight onto the page
            if flag(b"I") && self.mixes(s, 0) {
                return None;
            }
        }
        let b = numbers(self.doc, d, b"BBox").filter(|v| v.len() == 4)?;
        Some((matrix(self.doc, d)?, [b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3])]))
    }

    fn mixes(&self, s: &Stream, depth: usize) -> bool {
        let Some(res) = s.dict.get(b"Resources").ok().and_then(|o| dict_of(self.doc, o)) else { return false };
        let states = res.get(b"ExtGState").ok().and_then(|o| dict_of(self.doc, o)).into_iter().flat_map(|d| d.iter()).filter_map(|(_, o)| dict_of(self.doc, o));
        if states.into_iter().any(|g| g.has(b"BM") && !matches!(name(self.doc, g, b"BM"), b"Normal" | b"Compatible")) {
            return true;
        }
        let inner = res
            .get(b"XObject")
            .ok()
            .and_then(|o| dict_of(self.doc, o))
            .into_iter()
            .flat_map(|d| d.iter())
            .filter_map(|(_, o)| self.doc.dereference(o).ok().and_then(|(_, o)| o.as_stream().ok()));
        depth > 8 || inner.into_iter().any(|x| x.dict.has(b"BBox") && self.mixes(x, depth + 1))
    }

    /// Copies instructions, with the names of their lists brought into the lists of the page.
    fn take(&mut self, ops: Vec<Operation>, res: &Dictionary, mut paint: Paint, depth: usize) -> Option<()> {
        // the marks that are open: whether one names a layer, and whether that layer is switched off
        let mut marks: Vec<(bool, bool)> = Vec::new();
        let old: Vec<Dictionary> = LISTS.iter().map(|(k, _)| res.get(k).ok().and_then(|o| dict_of(self.doc, o)).cloned().unwrap_or_default()).collect();
        let mut names: BTreeMap<(usize, Vec<u8>), Vec<u8>> = BTreeMap::new();
        let mut stack: Vec<Paint> = Vec::new();
        for mut op in ops {
            if self.out.len() > MOST {
                return None;
            }
            match op.operator.as_str() {
                "BDC" | "BMC" => {
                    let layer = op.operands.first().and_then(|o| o.as_name().ok()) == Some(b"OC");
                    let props = op.operands.get(1).and_then(|o| o.as_name().ok()).and_then(|n| old[6].get(n).ok());
                    marks.push((layer, layer && props.is_some_and(|p| !self.layers.shows(self.doc, p))));
                    if layer {
                        continue;
                    }
                }
                "EMC" if marks.pop().is_some_and(|m| m.0) => continue,
                _ => {}
            }
            if marks.iter().any(|m| m.1) && !super::planted("keep_layers") {
                // not seen: what it paints goes, what it sets stays
                let was = op.operator.clone();
                match was.as_str() {
                    "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "S" | "s" => op = Operation::new("n", vec![]),
                    "Do" | "sh" | "BI" | "Tj" | "TJ" => {
                        self.unseen = true;
                        continue;
                    }
                    "'" => op = Operation::new("T*", vec![]),
                    "\"" if op.operands.len() == 3 => {
                        self.out.extend([Operation::new("Tw", vec![op.operands[0].clone()]), Operation::new("Tc", vec![op.operands[1].clone()])]);
                        op = Operation::new("T*", vec![]);
                    }
                    _ => {}
                }
                self.unseen |= op.operator != was;
            }
            match op.operator.as_str() {
                "q" => stack.push(paint),
                "Q" => paint = stack.pop()?,
                "gs" => paint = self.state(res, op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b""), paint),
                "Do" if depth < 10 => {
                    let id = op.operands.first().and_then(|o| o.as_name().ok()).and_then(|n| old[2].get(n).ok()).and_then(|o| o.as_reference().ok());
                    let hidden = id
                        .and_then(|id| self.doc.get_object(id).ok())
                        .and_then(|o| o.as_stream().ok())
                        .and_then(|s| s.dict.get(b"OC").ok())
                        .is_some_and(|o| !self.layers.shows(self.doc, o));
                    if hidden && !super::planted("keep_layers") {
                        self.unseen = true;
                        continue;
                    }
                    let form = id.and_then(|id| self.doc.get_object(id).ok()).and_then(|o| o.as_stream().ok()).filter(|s| name(self.doc, &s.dict, b"Subtype") == b"Form");
                    if let Some((s, (m, b))) = form.and_then(|s| Some((s, self.opens(s, paint)?))) {
                        let own = s.dict.get(b"Resources").ok().and_then(|o| dict_of(self.doc, o)).cloned();
                        let inner = s.decompressed_content_with_limit(64 << 20).ok().and_then(|b| Content::decode(&b).ok()).map(|c| super::content::known(c.operations));
                        let inner = inner.and_then(|i| balance(&i).map(|n| (i, n)));
                        // colours of the device that mean something else inside the form
                        let defaults = own
                            .as_ref()
                            .and_then(|r| r.get(b"ColorSpace").ok())
                            .and_then(|o| dict_of(self.doc, o))
                            .is_some_and(|d| d.iter().any(|(k, _)| k.starts_with(b"Default")));
                        if let Some((inner, open)) = inner.filter(|_| !defaults) {
                            self.out.push(Operation::new("q", vec![]));
                            if m != ID {
                                self.out.push(cm(&m));
                            }
                            let re = [b[0], b[1], b[2] - b[0], b[3] - b[1]].iter().map(|v| Object::Real(*v)).collect();
                            self.out.extend([Operation::new("re", re), Operation::new("W", vec![]), Operation::new("n", vec![])]);
                            self.take(inner, own.as_ref().unwrap_or(res), paint, depth + 1)?;
                            self.out.extend((0..=open).map(|_| Operation::new("Q", vec![])));
                            continue;
                        }
                    }
                }
                _ => {}
            }
            if op.operator == "BI" {
                if let Some(Object::Stream(s)) = op.operands.first() {
                    let x = outside(self.doc, s, &old[3]);
                    let id = self.doc.add_object(Object::Stream(x));
                    let n = format!("X{}", self.new[2].len()).into_bytes();
                    self.new[2].set(n.clone(), Object::Reference(id));
                    op = Operation::new("Do", vec![Object::Name(n)]);
                }
            } else if let Some((list, at)) = lists::slot(&op) {
                if let Object::Name(n) = &mut op.operands[at] {
                    if let Ok(v) = old[list].get(n) {
                        let count = self.new[list].len();
                        let to = names.entry((list, n.clone())).or_insert_with(|| format!("{}{count}", LISTS[list].1).into_bytes()).clone();
                        self.new[list].set(to.clone(), v.clone());
                        *n = to;
                    }
                }
            }
            self.out.push(op);
        }
        Some(())
    }
}

/// A picture that stands in the instructions as an object of its own.
fn outside(doc: &Document, s: &Stream, colours: &Dictionary) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", "XObject");
    d.set("Subtype", "Image");
    let long = |n: &[u8]| -> Vec<u8> {
        match n {
            b"G" => b"DeviceGray".to_vec(),
            b"RGB" => b"DeviceRGB".to_vec(),
            b"CMYK" => b"DeviceCMYK".to_vec(),
            b"I" => b"Indexed".to_vec(),
            b"AHx" => b"ASCIIHexDecode".to_vec(),
            b"A85" => b"ASCII85Decode".to_vec(),
            b"LZW" => b"LZWDecode".to_vec(),
            b"Fl" => b"FlateDecode".to_vec(),
            b"RL" => b"RunLengthDecode".to_vec(),
            b"CCF" => b"CCITTFaxDecode".to_vec(),
            b"DCT" => b"DCTDecode".to_vec(),
            n => n.to_vec(),
        }
    };
    let change = |o: &Object| match o {
        Object::Name(n) => Object::Name(long(n)),
        Object::Array(a) => Object::Array(a.iter().map(|o| if let Object::Name(n) = o { Object::Name(long(n)) } else { o.clone() }).collect()),
        o => o.clone(),
    };
    for (k, v) in s.dict.iter() {
        let key: &[u8] = match k.as_slice() {
            b"W" => b"Width",
            b"H" => b"Height",
            b"BPC" => b"BitsPerComponent",
            b"CS" => b"ColorSpace",
            b"F" => b"Filter",
            b"DP" => b"DecodeParms",
            b"IM" => b"ImageMask",
            b"D" => b"Decode",
            b"I" => b"Interpolate",
            b"L" | b"Length" => continue,
            k => k,
        };
        let v = match v {
            Object::Name(n) if key == b"ColorSpace" && colours.has(n) => {
                colours.get(n).ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o.clone()).unwrap_or_else(|| v.clone())
            }
            v => change(v),
        };
        d.set(key.to_vec(), v);
    }
    Stream::new(d, s.content.clone())
}

/// Writes the forms that a page draws into the page. Forms that would look different that way stay forms. What stands
/// in a layer that is switched off goes; the answer says whether there was any.
pub fn forms(doc: &mut Document, pid: ObjectId, layers: &Layers) -> Option<bool> {
    let (ops, res) = lists::read(doc, Holder::Page(pid))?;
    balance(&ops)?;
    if !ops.iter().any(|o| matches!(o.operator.as_str(), "Do" | "BI" | "BDC")) {
        return Some(false);
    }
    let mut f = Flat { doc, layers, unseen: false, out: Vec::with_capacity(ops.len()), new: LISTS.iter().map(|_| Dictionary::new()).collect() };
    for k in [b"DefaultGray".as_slice(), b"DefaultRGB", b"DefaultCMYK"] {
        if let Some(v) = res.get(b"ColorSpace").ok().and_then(|o| dict_of(f.doc, o)).and_then(|d| d.get(k).ok()).cloned() {
            f.new[3].set(k.to_vec(), v);
        }
    }
    f.take(ops, &res, Paint { plain: true }, 0)?;
    let (out, new, unseen) = (f.out, f.new, f.unseen);
    let mut lists = Dictionary::new();
    for ((k, _), d) in LISTS.iter().zip(new) {
        if !d.is_empty() {
            lists.set(k.to_vec(), Object::Dictionary(d));
        }
    }
    lists::write(doc, Holder::Page(pid), out, Some(lists)).map(|_| unseen)
}

/// The pictures of a page that hide everything below them: at which instruction each is drawn, and where.
pub fn opaque_pictures(doc: &Document, ops: &[Operation], res: &Dictionary) -> Vec<(usize, Rect)> {
    let xo = res.get(b"XObject").ok().and_then(|o| dict_of(doc, o));
    let gs = res.get(b"ExtGState").ok().and_then(|o| dict_of(doc, o));
    let (mut m, mut solid) = (ID, true);
    let mut stack = Vec::new();
    let mut out = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let arg = || op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
        match op.operator.as_str() {
            "q" => stack.push((m, solid)),
            "Q" => (m, solid) = stack.pop().unwrap_or((m, solid)),
            "cm" => {
                if let Some(v) = op.operands.iter().map(num).collect::<Option<Vec<f64>>>().and_then(|v| Mat::try_from(v).ok()) {
                    m = mul(&v, &m);
                }
            }
            // a clip may leave only a part of the picture
            "W" | "W*" => solid = false,
            "gs" => {
                if let Some(g) = gs.and_then(|d| d.get(arg()).ok()).and_then(|o| dict_of(doc, o)) {
                    solid &= !(g.get(b"ca").ok().and_then(num).is_some_and(|v| v < 1.0)
                        || g.has(b"SMask") && name(doc, g, b"SMask") != b"None"
                        || g.has(b"BM") && name(doc, g, b"BM") != b"Normal");
                }
            }
            "Do" if solid => {
                let x = xo.and_then(|d| d.get(arg()).ok()).and_then(|o| dict_of(doc, o));
                let whole = |d: &Dictionary| {
                    name(doc, d, b"Subtype") == b"Image" && !d.has(b"SMask") && !d.has(b"Mask") && !d.get(b"ImageMask").is_ok_and(|o| o.as_bool().unwrap_or(false))
                };
                // only an upright picture fills its bounds
                let upright = (m[1].abs() < 1e-6 && m[2].abs() < 1e-6) || (m[0].abs() < 1e-6 && m[3].abs() < 1e-6);
                if x.is_some_and(whole) && upright {
                    out.push((i, bounds_of(&m, 0.0, 0.0, 1.0, 1.0)));
                }
            }
            _ => {}
        }
    }
    out
}

/// Programs place a word, a picture or a shape by a `cm` of its own. Such a place is written into the numbers of what is
/// drawn there (only turning and size stay in a `cm`), so that nothing is left of where it stood when it is moved or
/// goes. None when the instructions cannot be changed that way.
pub fn fold(doc: &Document, ops: &[Operation], res: &Dictionary) -> Option<Vec<Operation>> {
    let six = |v: f64| Object::Real((v * 1e6).round() / 1e6);
    let states = res.get(b"ExtGState").ok().and_then(|o| dict_of(doc, o));
    let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
    let mut stack: Vec<(f64, f64)> = Vec::new();
    // how far everything that follows is moved, in the numbers of the place
    let mut t = (0.0f64, 0.0f64);
    let mut fresh = false;
    for op in ops {
        let v: Option<Vec<f64>> = op.operands.iter().map(num).collect();
        let go = |x: f64, y: f64| Operation::new("Td", vec![six(x), six(y)]);
        match op.operator.as_str() {
            "q" => stack.push(t),
            "Q" => t = stack.pop()?,
            "cm" => {
                let m = Mat::try_from(v?).ok()?;
                let i = inverse(&[m[0], m[1], m[2], m[3], 0.0, 0.0])?;
                let (x, y) = (m[4] + t.0, m[5] + t.1);
                t = (x * i[0] + y * i[2], x * i[1] + y * i[3]);
                if m[..4] != ID[..4] {
                    out.push(cm(&[m[0], m[1], m[2], m[3], 0.0, 0.0]));
                }
                continue;
            }
            "BT" => fresh = true,
            "Tm" => {
                let m = v.filter(|v| v.len() == 6)?;
                out.push(Operation::new("Tm", vec![six(m[0]), six(m[1]), six(m[2]), six(m[3]), six(m[4] + t.0), six(m[5] + t.1)]));
                fresh = false;
                continue;
            }
            "Td" | "TD" if fresh => {
                let m = v.filter(|v| v.len() == 2)?;
                if op.operator == "TD" {
                    out.push(Operation::new("TL", vec![six(-m[1])]));
                }
                out.push(go(m[0] + t.0, m[1] + t.1));
                fresh = false;
                continue;
            }
            "T*" | "Tj" | "TJ" | "'" | "\"" if fresh => {
                if t != (0.0, 0.0) {
                    out.push(go(t.0, t.1));
                }
                fresh = false;
            }
            "re" | "m" | "l" | "c" | "v" | "y" if t != (0.0, 0.0) => {
                let n = if op.operator == "re" { 2 } else { op.operands.len() };
                let v = v?;
                out.push(Operation::new(&op.operator, v.iter().enumerate().map(|(k, x)| if k >= n { six(*x) } else { six(x + if k % 2 == 0 { t.0 } else { t.1 }) }).collect()));
                continue;
            }
            "Do" | "sh" | "BI" | "gs" if t != (0.0, 0.0) => {
                // these take their place from the `cm` (a state does so for a mask in it)
                let name = op.operands.first().and_then(|o| o.as_name().ok()).unwrap_or(b"");
                let mask = states.and_then(|d| d.get(name).ok()).and_then(|o| dict_of(doc, o)).is_some_and(|g| g.has(b"SMask"));
                if op.operator != "gs" || mask {
                    let m = match out.last().filter(|o| o.operator == "cm") {
                        Some(o) => Mat::try_from(o.operands.iter().map(num).collect::<Option<Vec<f64>>>()?).ok()?,
                        None => ID,
                    };
                    if out.last().is_some_and(|o| o.operator == "cm") {
                        out.pop();
                    }
                    let to = mul(&[1.0, 0.0, 0.0, 1.0, t.0, t.1], &m);
                    out.push(Operation::new("cm", to.iter().map(|v| six(*v)).collect()));
                    t = (0.0, 0.0);
                }
            }
            _ => {}
        }
        out.push(op.clone());
    }
    Some(out)
}
