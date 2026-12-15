//! Covering areas of a PDF so that what lay under them is taken out of the file, not painted over.
//!
//! The rest of a page stays real text. A page that cannot be handled surely becomes a picture (only that page), and
//! the report says which pages and why. Nothing here ever says the file is "safe": it lists what was removed, what was
//! looked into and what was not. The words under a box are held in memory only and never go into an error or a log.

#[cfg(test)]
mod attack;
mod cff;
mod content;
#[cfg(test)]
mod drawn;
mod find;
mod flat;
mod font;
mod fontall;
mod fontcut;
mod layout;
mod lists;
mod pixels;
#[cfg(test)]
mod proof;
mod settle;
mod std14;
#[cfg(test)]
mod tests;
mod type1;
#[cfg(test)]
mod wordlike;

pub use find::elsewhere;

use anyhow::{anyhow, bail, Result};
use content::{Mat, Rect, Walker, ID};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::Serialize;
use std::path::Path;

/// Boxes on one page (0-based), each [left, top, width, height] as fractions of the page as it is shown.
#[derive(Clone, Debug)]
pub struct Request {
    pub page: usize,
    pub rects: Vec<[f64; 4]>,
    /// "Cover whole lines": every box becomes a band from 18 points inside the left edge of the page to 18 points
    /// inside the right one, so that nothing of the length of a covered word is left to measure.
    pub whole_lines: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum Kind {
    /// The page stays text; letters under the boxes were cut out of its instructions.
    Text {
        letters: usize,
        hidden_letters: usize,
        /// Lines that could not be laid out again and were covered whole, and why (one entry for each).
        lines_covered_whole: usize,
        why_whole: Vec<String>,
        /// Boxes that held no letter: drawn as asked, so their length is that of the box.
        boxes_as_drawn: usize,
        /// Pictures whose dots under a box were taken out.
        pictures_cut: usize,
    },
    /// The page was made into a picture (with the boxes burnt in), and why.
    Picture { reason: String },
}

#[derive(Serialize, Clone, Debug)]
pub struct PageOutcome {
    /// 1-based, as people count pages.
    pub page: usize,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug)]
pub struct Outcome {
    pub pdf: Vec<u8>,
    pub pages: Vec<PageOutcome>,
    /// What the copy no longer holds of the file around the pages (links, outline, structure, document information).
    pub removed: Vec<String>,
}

// Faults planted by the tests, to see that each check really goes red. Always off outside tests.
#[cfg(test)]
thread_local!(pub static FAULT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") });
#[cfg(test)]
thread_local!(pub static NO_COMPARE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
#[cfg(test)]
thread_local!(pub static NO_VERIFY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
pub(crate) fn planted(name: &str) -> bool {
    #[cfg(test)]
    {
        FAULT.with(|f| f.get() == name)
    }
    #[cfg(not(test))]
    {
        let _ = name;
        false
    }
}

/// What may stay in the catalog of the copy; everything else goes.
const CATALOG_KEEP: &[&[u8]] = &[b"Type", b"Pages", b"Version", b"PageLayout"];
/// What may stay in a page, in a group of pages, in a picture and in a form; everything else goes (a small picture of the
/// page, metadata, data of the program that made it, scripts, print settings, other versions of a picture).
const PAGE_KEEP: &[&[u8]] =
    &[b"Type", b"Parent", b"Kids", b"Count", b"MediaBox", b"CropBox", b"BleedBox", b"TrimBox", b"ArtBox", b"Rotate", b"UserUnit", b"Contents", b"Resources", b"Group"];
const PICTURE_KEEP: &[&[u8]] = &[
    b"Type",
    b"Subtype",
    b"Width",
    b"Height",
    b"ColorSpace",
    b"BitsPerComponent",
    b"Filter",
    b"DecodeParms",
    b"Decode",
    b"Interpolate",
    b"ImageMask",
    b"Mask",
    b"SMask",
    b"SMaskInData",
    b"Matte",
    b"Intent",
    b"Length",
];
const FORM_KEEP: &[&[u8]] = &[b"Type", b"Subtype", b"FormType", b"BBox", b"Matrix", b"Resources", b"Group", b"Filter", b"DecodeParms", b"Length"];

/// The file around the pages: nothing of the original stays that could say what the covered text was (a checksum of
/// the whole file, the title, the dates, a file identifier). The copy gets a new random identifier (a fixed one under
/// test, so that copies can be compared byte for byte), an information dictionary with the producer only, no
/// metadata streams, and only the catalog entries of a short list. Links, outline and structure go too: the result says so.
fn finish_file(doc: &mut Document) -> Vec<String> {
    let mut gone: Vec<String> = around(doc).into_iter().map(str::to_string).collect();
    if let Some(cat) = doc.trailer.get(b"Root").ok().and_then(|r| r.as_reference().ok()).and_then(|r| doc.get_object_mut(r).ok()).and_then(|o| o.as_dict_mut().ok()) {
        keep_only(cat, CATALOG_KEEP);
    }
    // resources written on a group of pages that none of its pages inherits any more (a page that became a picture has its
    // own): the fonts and pictures in them would stay in the file for nothing
    let root_pages = doc.catalog().ok().and_then(|c| c.get(b"Pages").ok()).and_then(|o| o.as_reference().ok());
    if let Some(r) = root_pages {
        drop_unused_resources(doc, r);
    }
    for o in doc.objects.values_mut() {
        match o {
            Object::Dictionary(d) if d.get(b"Type").is_ok_and(|t| matches!(t.as_name(), Ok(b"Page" | b"Pages"))) => keep_only(d, PAGE_KEEP),
            Object::Stream(s) => match s.dict.get(b"Subtype").and_then(|t| t.as_name()) {
                Ok(b"Image") => {
                    keep_only(&mut s.dict, PICTURE_KEEP);
                    if let Some(plain) = pixels::plain_jpeg(s) {
                        s.set_content(plain);
                    }
                }
                Ok(b"Form") => keep_only(&mut s.dict, FORM_KEEP),
                _ => {
                    s.dict.remove(b"Metadata");
                    s.dict.remove(b"PieceInfo");
                }
            },
            _ => {}
        }
    }
    let mut info = Dictionary::new();
    info.set("Producer", Object::string_literal("Rotae"));
    let info_id = doc.add_object(Object::Dictionary(info));
    #[cfg(test)]
    let id_bytes = [0x52u8; 16];
    #[cfg(not(test))]
    let id_bytes = {
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        b
    };
    let keep = [b"Root".as_slice(), b"Size"];
    let extra: Vec<Vec<u8>> = doc.trailer.iter().map(|(k, _)| k.clone()).filter(|k| !keep.contains(&k.as_slice())).collect();
    for k in extra {
        doc.trailer.remove(&k);
    }
    doc.trailer.set("Info", Object::Reference(info_id));
    doc.trailer
        .set("ID", Object::Array(vec![Object::String(id_bytes.to_vec(), lopdf::StringFormat::Hexadecimal), Object::String(id_bytes.to_vec(), lopdf::StringFormat::Hexadecimal)]));
    gone.push("the document information (title, author, dates)".to_string());
    gone
}

fn keep_only(d: &mut Dictionary, keys: &[&[u8]]) {
    let gone: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).filter(|k| !keys.contains(&k.as_slice())).collect();
    for k in gone {
        d.remove(&k);
    }
}

/// What the file holds around its pages, in words for the person: all of it goes.
fn around(doc: &Document) -> std::collections::BTreeSet<&'static str> {
    let mut gone = std::collections::BTreeSet::new();
    let Ok(cat) = doc.catalog() else { return gone };
    let sub = |d: &Dictionary, k: &[u8]| d.get(k).ok().and_then(|o| lists::dict_of(doc, o)).cloned();
    let script = |d: &Dictionary| d.get(b"S").is_ok_and(|s| s.as_name().ok() == Some(b"JavaScript"));
    for (k, v) in cat.iter() {
        match k.as_slice() {
            b"Outlines" => gone.insert("the outline (bookmarks)"),
            b"StructTreeRoot" | b"MarkInfo" => gone.insert("the structure of the document (tags)"),
            b"Dests" => gone.insert("named destinations"),
            b"Names" => {
                let names = lists::dict_of(doc, v).cloned().unwrap_or_default();
                for (key, what) in [(b"Dests".as_slice(), "named destinations"), (b"EmbeddedFiles", "the attached files"), (b"JavaScript", "scripts")] {
                    if names.has(key) {
                        gone.insert(what);
                    }
                }
                gone.insert("the lists of names")
            }
            b"Collection" | b"AF" => gone.insert("the attached files"),
            b"AcroForm" => {
                let f = lists::dict_of(doc, v).cloned().unwrap_or_default();
                if f.has(b"XFA") {
                    gone.insert("an XFA form");
                }
                if f.get(b"SigFlags").ok().and_then(content::num).is_some_and(|v| v as i64 & 1 != 0) {
                    gone.insert("the digital signature (the copy is not the signed file any more)");
                }
                gone.insert("the form fields")
            }
            b"Perms" | b"DSS" => gone.insert("the digital signature (the copy is not the signed file any more)"),
            b"Metadata" => gone.insert("the XMP metadata"),
            b"OpenAction" | b"AA" => {
                if sub(cat, k).is_some_and(|d| script(&d) || d.iter().any(|(_, o)| lists::dict_of(doc, o).is_some_and(script))) {
                    gone.insert("scripts");
                }
                gone.insert("what happens when the file is opened or closed")
            }
            b"Threads" => gone.insert("article threads"),
            b"PageLabels" => gone.insert("the names of the pages (the pages are counted from 1)"),
            b"OCProperties" => gone.insert("the list of layers"),
            _ => false,
        };
    }
    for pid in doc.get_pages().values() {
        let Ok(p) = doc.get_dictionary(*pid) else { continue };
        for (key, what) in [(b"AF".as_slice(), "the attached files"), (b"AA", "what happens when a page is opened or closed"), (b"Thumb", "small pictures of the pages")] {
            if p.has(key) {
                gone.insert(what);
            }
        }
    }
    gone
}

/// Removes `Resources` from a group of pages when every page below it has its own.
fn drop_unused_resources(doc: &mut Document, node: ObjectId) {
    let Some(kids) = doc.get_dictionary(node).ok().and_then(|d| d.get(b"Kids").ok()).and_then(|k| k.as_array().ok()).cloned() else { return };
    for k in &kids {
        if let Ok(id) = k.as_reference() {
            drop_unused_resources(doc, id);
        }
    }
    if every_page_has_own(doc, node) {
        if let Ok(dm) = doc.get_dictionary_mut(node) {
            dm.remove(b"Resources");
        }
    }
}

fn every_page_has_own(doc: &Document, node: ObjectId) -> bool {
    let Ok(d) = doc.get_dictionary(node) else { return false };
    match d.get(b"Kids").and_then(|k| k.as_array()) {
        Ok(kids) => kids.iter().all(|k| k.as_reference().is_ok_and(|id| every_page_has_own(doc, id))),
        Err(_) => d.has(b"Resources"),
    }
}

const MAX_PASSES: usize = 8;
/// Pictures of pages are drawn at this many dots per inch.
const PAGE_DPI: f32 = 200.0;

fn numbers(doc: &Document, o: &Object) -> Option<Vec<f64>> {
    let (_, o) = doc.dereference(o).ok()?;
    let a = o.as_array().ok()?;
    a.iter().map(|x| doc.dereference(x).ok().and_then(|(_, o)| content::num(o))).collect()
}

fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut id = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v);
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

/// The visible rectangle of the page in user space: the crop box cut with the media box.
fn visible_box(doc: &Document, page: ObjectId) -> Option<Rect> {
    let rect = |k: &[u8]| inherited(doc, page, k).and_then(|o| numbers(doc, o)).filter(|v| v.len() == 4).map(|v| [v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])]);
    let m = rect(b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let c = rect(b"CropBox").unwrap_or(m);
    let r = [m[0].max(c[0]), m[1].max(c[1]), m[2].min(c[2]), m[3].min(c[3])];
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

fn rotation(doc: &Document, page: ObjectId) -> Option<i64> {
    match inherited(doc, page, b"Rotate").and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
        None => Some(0),
        Some(o) => {
            let r = content::num(o)? as i64;
            (r % 90 == 0).then_some(r.rem_euclid(360))
        }
    }
}

/// A box as fractions of the page as shown (turned by /Rotate) to a rectangle of user space.
fn to_user(vis: &Rect, rot: i64, b: &[f64; 4]) -> Option<Rect> {
    if !b.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (w, h) = (vis[2] - vis[0], vis[3] - vis[1]);
    let (u0, v0, u1, v1) = (b[0].clamp(0.0, 1.0), b[1].clamp(0.0, 1.0), (b[0] + b[2]).clamp(0.0, 1.0), (b[1] + b[3]).clamp(0.0, 1.0));
    let p = |u: f64, v: f64| match rot {
        0 => (vis[0] + u * w, vis[3] - v * h),
        90 => (vis[0] + v * w, vis[1] + u * h),
        180 => (vis[2] - u * w, vis[1] + v * h),
        _ => (vis[2] - v * w, vis[3] - u * h),
    };
    let (a, c) = (p(u0, v0), p(u1, v1));
    Some([a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)])
}

fn empty() -> Dictionary {
    Dictionary::new()
}

/// A page object listed twice in the page tree would be changed in both places: every further use gets its own copy.
fn unshare_pages(doc: &mut Document) -> Result<()> {
    let root = doc.catalog().ok().and_then(|c| c.get(b"Pages").ok()).and_then(|o| o.as_reference().ok()).ok_or_else(|| anyhow!("this PDF has no readable list of pages"))?;
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![root];
    let mut repeated: Vec<(ObjectId, usize, ObjectId)> = Vec::new();
    while let Some(n) = stack.pop() {
        if !seen.insert(n) {
            bail!("this PDF lists a group of pages twice; Clean cannot cover parts of it");
        }
        let kids = match doc.get_dictionary(n).ok().and_then(|d| d.get(b"Kids").ok()).and_then(|k| k.as_array().ok()) {
            Some(k) => k.clone(),
            None => continue,
        };
        for (i, k) in kids.iter().enumerate() {
            let Ok(kid) = k.as_reference() else { bail!("this PDF has a list of pages that cannot be read") };
            if doc.get_dictionary(kid).is_ok_and(|d| d.has(b"Kids")) {
                stack.push(kid);
            } else if !seen.insert(kid) {
                repeated.push((n, i, kid));
            }
        }
    }
    for (parent, i, kid) in repeated {
        let copy = doc.get_dictionary(kid)?.clone();
        let nid = doc.add_object(copy);
        let kids = doc.get_object_mut(parent)?.as_dict_mut()?.get_mut(b"Kids")?.as_array_mut()?;
        kids[i] = Object::Reference(nid);
    }
    Ok(())
}

/// How the letters under a box run on the page as it is shown.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    /// From left to right, or no letter is there.
    Level,
    /// Up or down.
    Upright,
    /// On a slope, or in more than one way.
    Mixed,
}

/// A box as a band over its whole line: from 18 points inside one edge of the page as shown to 18 points inside the
/// other. Where the letters under it run in no single way, the band is the page. `size` is the page in points.
fn band(way: Way, size: (f64, f64), b: &[f64; 4]) -> [f64; 4] {
    let (w, h) = size;
    if !b.iter().all(|v| v.is_finite()) || w <= 36.0 || h <= 36.0 {
        return *b;
    }
    match if planted("level_bands") { Way::Level } else { way } {
        Way::Level => [18.0 / w, b[1], 1.0 - 36.0 / w, b[3]],
        Way::Upright => [b[0], 18.0 / h, b[2], 1.0 - 36.0 / h],
        Way::Mixed => [0.0, 0.0, 1.0, 1.0],
    }
}

/// The size of a page as it is shown.
fn shown_size(v: &Rect, rot: i64) -> (f64, f64) {
    let (w, h) = (v[2] - v[0], v[3] - v[1]);
    if rot % 180 == 0 {
        (w, h)
    } else {
        (h, w)
    }
}

/// How the letters under each box run, as PDFium reads them.
fn ways(d: &[u8], doc: &Document, pid: ObjectId, index: usize, rects: &[[f64; 4]]) -> Result<Vec<Way>> {
    let Some((vis, rot)) = visible_box(doc, pid).zip(rotation(doc, pid)) else { return Ok(vec![Way::Level; rects.len()]) };
    // letters that stand below each other: PDFium does not tell them from others
    let down = lists::fonts_of(doc, pid).iter().filter_map(|f| doc.get_dictionary(*f).ok()).any(|f| match f.get(b"Encoding").and_then(|o| doc.dereference(o)) {
        Ok((_, Object::Name(n))) => n.ends_with(b"-V") || n.as_slice() == b"V",
        Ok((_, Object::Stream(s))) => s.dict.get(b"WMode").ok().and_then(|o| doc.dereference(o).ok()).is_some_and(|(_, o)| o.as_i64().ok() == Some(1)),
        _ => false,
    });
    let pdf = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(d, None).map_err(|e| anyhow!("can't open PDF: {e}"))?;
    let page = pdf.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    let text = page.text().map_err(|e| anyhow!("{e}"))?;
    let mut seen = vec![[false; 3]; rects.len()];
    for c in text.chars().iter() {
        if c.unicode_char().is_none_or(|c| c.is_whitespace() || c.is_control()) {
            continue;
        }
        let Ok(l) = c.loose_bounds() else { continue };
        let at = from_user(&vis, rot, &[l.left().value as f64, l.bottom().value as f64, l.right().value as f64, l.top().value as f64]);
        let at = [at[0], at[1], at[0] + at[2], at[1] + at[3]];
        // the slope of the line the letter stands on (not of the letter: a slanted one stands on a level line)
        let turn: f64 = c.matrix().map_or(0.0, |m| (m.b() as f64).atan2(m.a() as f64).to_degrees() + rot as f64);
        let off = turn.rem_euclid(180.0);
        let way = match off {
            o if !(3.0..177.0).contains(&o) => 0,
            o if (87.0..93.0).contains(&o) => 1,
            _ => 2,
        };
        for (s, b) in seen.iter_mut().zip(rects) {
            if content::covers_enough(&at, &[b[0], b[1], b[0] + b[2], b[1] + b[3]]) {
                s[way] = true;
            }
        }
    }
    Ok(seen
        .iter()
        .map(|s| match s {
            [true, false, false] if down => Way::Mixed,
            [_, false, false] => Way::Level,
            [false, true, false] => Way::Upright,
            _ => Way::Mixed,
        })
        .collect())
}

/// What cutting a page found: letters taken out, lines covered whole, and where the lines stand.
struct Cut {
    letters: usize,
    hidden: usize,
    why_whole: Vec<String>,
    /// The fonts that a covered letter used.
    fonts: std::collections::BTreeSet<ObjectId>,
    /// The places (user space) of the lines that were laid out anew: what stands there is compared in another way.
    bands: Vec<Rect>,
    count_bands: Vec<Rect>,
    expected: usize,
    gone: usize,
    /// Something that makes the page a picture of its new self (the layout itself worked).
    soft: Option<String>,
    boxes_as_drawn: usize,
    pictures_cut: usize,
    /// Where dots of pictures were taken out.
    places: Vec<Rect>,
}

/// Rewrites the instructions of one page and draws the cover last, outside every `q`, clip and transformation of
/// the page. Err is the reason the page cannot be handled surely.
fn cut_page(doc: &mut Document, pid: ObjectId, boxes: &[Rect], page: Rect, whole_mode: bool) -> Result<Cut, String> {
    let (mut new_ops, stats, open, covers, empty_boxes, bands, fonts, soft, (pics, spots)) = {
        let mut ops = content::decode(doc, pid).map_err(|e| e.0)?;
        if planted("stop_half") {
            // a reader that stops half way and says nothing
            ops.truncate(ops.len() / 2);
        }
        if !planted("keep_marked") {
            content::drop_marks(&mut ops);
        }
        let res = match doc.get_page_resources(pid) {
            Ok((Some(r), _)) => r.clone(),
            Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()).cloned().unwrap_or_else(empty),
            Err(_) => empty(),
        };
        // a place that is set by `cm` becomes part of the numbers of what is drawn there
        if let Some(n) = (!planted("keep_moves")).then(|| flat::fold(doc, &ops, &res)).flatten() {
            ops = n;
        }
        let mut w = Walker::new(doc, boxes, true, page, whole_mode);
        let new_ops = w.run(ops, &res, ID as Mat).map_err(|e| e.0)?;
        let soft = w.soft.first().cloned();
        let covers: Vec<[(f64, f64); 4]> = w.plan.covers.iter().map(|c| c.pts).collect();
        let empty_boxes: Vec<Rect> = boxes.iter().zip(&w.plan.box_letters).filter(|(_, l)| !**l).map(|(b, _)| *b).collect();
        let mut bands: Vec<Rect> = w.plan.lines.iter().map(|l| l.band(&page)).collect();
        // a line that was covered whole has no layout, but its bar is drawn and is not compared either
        bands.extend(covers.iter().map(|c| c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)])));
        let pics = (w.pics.clone(), w.spots());
        (new_ops, w.stats, w.open_q, covers, empty_boxes, bands, w.covered_fonts.clone(), soft, pics)
    };
    // the dots of pictures under the boxes go from the pictures themselves
    let mut places = Vec::new();
    if !pics.is_empty() {
        let mut res = lists::page_lists(doc, pid);
        let mut xo = res.get(b"XObject").ok().and_then(|o| lists::dict_of(doc, o)).cloned().unwrap_or_default();
        for (k, (id, m)) in pics.iter().enumerate() {
            let new = pixels::cut(doc, *id, m, &spots)?;
            xo.set(format!("RotaePic{k}"), Object::Reference(new.as_ref().map_or(*id, |n| n.id)));
            places.extend(new.map(|n| n.place));
        }
        res.set("XObject", Object::Dictionary(xo));
        doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).map_err(|_| "the page cannot be changed".to_string())?.set("Resources", Object::Dictionary(res));
    }
    use lopdf::content::Operation as Op;
    if !planted("idle_settings") {
        // what was set for a covered text only, or set again for every piece of it, goes
        let res = lists::page_lists(doc, pid);
        new_ops = settle::settle(doc, new_ops, &res).map(content::idle_scopes).ok_or("instructions that do not go together")?;
    }
    // the page's own transformation (a `cm` before any `q`, as Chrome writes it) must not reach the covers: all of it sits in one `q`
    new_ops.insert(0, Op::new("q", vec![]));
    for _ in 0..=open {
        new_ops.push(Op::new("Q", vec![]));
    }
    if !planted("no_cover") {
        new_ops.push(Op::new("q", vec![]));
        new_ops.push(Op::new("g", vec![0.into()]));
        // a box that held no letter is drawn as asked; over a covered text the cover follows the line
        for b in &empty_boxes {
            new_ops.push(Op::new("re", vec![Object::Real(b[0]), Object::Real(b[1]), Object::Real(b[2] - b[0]), Object::Real(b[3] - b[1])]));
            new_ops.push(Op::new("f", vec![]));
        }
        for c in &covers {
            new_ops.push(Op::new("m", vec![content::on_grid(c[0].0, 1.0), content::on_grid(c[0].1, 1.0)]));
            for p in &c[1..] {
                new_ops.push(Op::new("l", vec![content::on_grid(p.0, 1.0), content::on_grid(p.1, 1.0)]));
            }
            new_ops.push(Op::new("h", vec![]));
            new_ops.push(Op::new("f", vec![]));
        }
        new_ops.push(Op::new("Q", vec![]));
    }
    let bytes = lopdf::content::Content { operations: new_ops }.encode().map_err(|_| "the new page instructions could not be written".to_string())?;
    let mut s = Stream::new(empty(), bytes);
    let _ = s.compress();
    let id = doc.add_object(Object::Stream(s));
    let page = doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).map_err(|_| "the page cannot be changed".to_string())?;
    page.set("Contents", Object::Reference(id));
    Ok(Cut {
        soft,
        fonts,
        letters: stats.glyphs,
        hidden: stats.hidden,
        why_whole: stats.whole,
        bands,
        count_bands: stats.count_bands,
        expected: stats.expected_in_bands,
        gone: stats.gone_in_bands,
        boxes_as_drawn: empty_boxes.len(),
        pictures_cut: places.len(),
        places,
    })
}

/// The page as a picture with the boxes burnt in; the page is replaced by one that holds only that picture.
fn to_picture(doc: &mut Document, pid: ObjectId, original: &[u8], index: usize, rects: &[[f64; 4]]) -> Result<()> {
    use crate::engines::pdf as eng;
    use pdfium_render::prelude::*;
    let pdfium = eng::pdfium()?;
    let src = pdfium.load_pdf_from_byte_slice(original, None).map_err(|e| anyhow!("can't open PDF: {e}"))?;
    let page = src.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    let (pw, ph) = (page.width().value as f64, page.height().value as f64);
    let bmp = page.render_with_config(&PdfRenderConfig::new().scale_page_by_factor(PAGE_DPI / 72.0).set_maximum_width(9000).set_maximum_height(9000))?;
    let mut rgb = bmp.as_image()?.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    for b in rects {
        let (x0, y0, x1, y1) = crate::engines::image::pixel_box(b, w as f64, h as f64);
        for y in y0..y1 {
            for x in x0..x1 {
                rgb.put_pixel(x, y, ::image::Rgb([0, 0, 0]));
            }
        }
    }
    let mut d = Dictionary::new();
    d.set("Type", "XObject");
    d.set("Subtype", "Image");
    d.set("Width", w as i64);
    d.set("Height", h as i64);
    d.set("ColorSpace", "DeviceRGB");
    d.set("BitsPerComponent", 8);
    let mut img = Stream::new(d, rgb.into_raw());
    img.compress().map_err(|e| anyhow!("{e}"))?;
    let img_id = doc.add_object(Object::Stream(img));
    let body = format!("q {pw:.3} 0 0 {ph:.3} 0 0 cm /Pg Do Q").into_bytes();
    let mut c = Stream::new(empty(), body);
    let _ = c.compress();
    let c_id = doc.add_object(Object::Stream(c));
    let parent = doc.get_dictionary(pid)?.get(b"Parent")?.clone();
    let mut xo = Dictionary::new();
    xo.set("Pg", Object::Reference(img_id));
    let mut res = Dictionary::new();
    res.set("XObject", Object::Dictionary(xo));
    let mut p = Dictionary::new();
    p.set("Type", "Page");
    p.set("Parent", parent);
    p.set("MediaBox", vec![Object::Integer(0), Object::Integer(0), Object::Real(pw), Object::Real(ph)]);
    p.set("Resources", Object::Dictionary(res));
    p.set("Contents", Object::Reference(c_id));
    *doc.get_object_mut(pid)? = Object::Dictionary(p);
    Ok(())
}

/// Text that PDFium still finds inside the box of a page of the copy (only whether there is any is used).
fn text_left(copy: &[u8], index: usize, boxes: &[Rect], bands: &[Rect]) -> Result<bool> {
    let doc = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(copy, None).map_err(|e| anyhow!("can't open the copy: {e}"))?;
    let page = doc.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    #[cfg(test)]
    if NO_VERIFY.with(|v| v.get()) {
        return Ok(false);
    }
    let t = page.text().map_err(|e| anyhow!("{e}"))?;
    // a letter that a box touches by less than a tenth of its width stays, so only what lies well inside is looked at;
    // what stands on a line that was laid out anew is counted in another way (the letters have moved)
    for c in t.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch.is_whitespace() || ch.is_control() {
            continue;
        }
        let Ok(r) = c.loose_bounds() else { continue };
        let (cx, cy) = (((r.left().value + r.right().value) / 2.0) as f64, ((r.bottom().value + r.top().value) / 2.0) as f64);
        if bands.iter().any(|q| cx >= q[0] && cx <= q[2] && cy >= q[1] && cy <= q[3]) {
            continue;
        }
        for b in boxes {
            let (px, py) = (1.5_f64.min((b[2] - b[0]) / 3.0), 2.5_f64.min((b[3] - b[1]) / 3.0));
            if cx >= b[0] + px && cx <= b[2] - px && cy >= b[1] + py && cy <= b[3] - py {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The pages of the copy that do not look like those of the original or do not read like those of `flat` (the original
/// with its annotations written into the pages), apart from those to pass over.
fn changed_pages(d: &[u8], flat: &[u8], copy: &[u8], pass: impl Fn(usize) -> bool) -> Result<Vec<(usize, &'static str)>> {
    let pdfium = crate::engines::pdf::pdfium()?;
    let open = |b| pdfium.load_pdf_from_byte_slice(b, None).map_err(|e| anyhow!("{e}"));
    let (a, f, b) = (open(d)?, open(flat)?, open(copy)?);
    let mut out = Vec::new();
    for (i, ((pa, pf), pb)) in a.pages().iter().zip(f.pages().iter()).zip(b.pages().iter()).enumerate() {
        if pass(i) {
            continue;
        }
        // signs that a font has no letter for may be named in another way: letters and digits are compared
        let read = |p: &pdfium_render::prelude::PdfPage| -> Result<Vec<char>> {
            Ok(p.text().map_err(|e| anyhow!("{e}"))?.chars().iter().filter_map(|c| c.unicode_char()).filter(|c| c.is_ascii_alphanumeric()).collect())
        };
        if !same_outside(&grey(&pa)?, &grey(&pb)?, &[]) {
            out.push((i, "the page did not look the same after its fonts were cut"));
        } else if read(&pf)? != read(&pb)? {
            out.push((i, "the page did not read the same after its fonts were cut"));
        }
    }
    Ok(out)
}

/// The page drawn in grey at about 100 dots per inch.
fn render_grey(bytes: &[u8], index: usize) -> Result<(u32, u32, Vec<u8>)> {
    let doc = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(bytes, None).map_err(|e| anyhow!("can't open PDF: {e}"))?;
    let page = doc.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    grey(&page)
}

fn grey(page: &pdfium_render::prelude::PdfPage) -> Result<(u32, u32, Vec<u8>)> {
    let bmp = page.render_with_config(&pdfium_render::prelude::PdfRenderConfig::new().scale_page_by_factor(100.0 / 72.0).set_maximum_width(4000).set_maximum_height(4000))?;
    let g = bmp.as_image()?.to_luma8();
    Ok((g.width(), g.height(), g.into_raw()))
}

/// Dark pixels outside the boxes (and a margin round them) must have a dark pixel near them on the other page, both
/// ways: a shift inside the margin passes, anything missing or added does not. This also catches page instructions
/// that the reader stopped on half way.
fn same_outside(a: &(u32, u32, Vec<u8>), b: &(u32, u32, Vec<u8>), rects: &[[f64; 4]]) -> bool {
    const R: i64 = 6;
    /// How much brighter or darker a piece may be, of 255.
    const PALE: i64 = 8;
    if a.0 != b.0 || a.1 != b.1 {
        return false;
    }
    let (w, h) = (a.0 as i64, a.1 as i64);
    let boxes: Vec<(i64, i64, i64, i64)> = rects
        .iter()
        .map(|r| {
            let (x0, y0, x1, y1) = crate::engines::image::pixel_box(r, w as f64, h as f64);
            (x0 as i64 - R - 1, y0 as i64 - R - 1, x1 as i64 + R + 1, y1 as i64 + R + 1)
        })
        .collect();
    let integral = |px: &[u8]| {
        let mut t = vec![0u32; ((w + 1) * (h + 1)) as usize];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += (px[(y * w + x) as usize] < 128) as u32;
                t[((y + 1) * (w + 1) + x + 1) as usize] = t[(y * (w + 1) + x + 1) as usize] + row;
            }
        }
        t
    };
    let near = |t: &[u32], x: i64, y: i64| {
        let (x0, y0, x1, y1) = ((x - R).max(0), (y - R).max(0), (x + R + 1).min(w), (y + R + 1).min(h));
        let at = |xx: i64, yy: i64| t[(yy * (w + 1) + xx) as usize] as i64;
        at(x1, y1) - at(x0, y1) - at(x1, y0) + at(x0, y0) > 0
    };
    let (ta, tb) = (integral(&a.2), integral(&b.2));
    for y in 0..h {
        for x in 0..w {
            if boxes.iter().any(|q| x >= q.0 && x < q.2 && y >= q.1 && y < q.3) {
                continue;
            }
            let i = (y * w + x) as usize;
            if (a.2[i] < 128 && !near(&tb, x, y)) || (b.2[i] < 128 && !near(&ta, x, y)) {
                return false;
            }
        }
    }
    // and no pale ground came or went: pieces of 16 dots are as bright as a piece at nearly the same place
    const PIECE: i64 = 16;
    let bright = |px: &[u8]| {
        let mut t = vec![0u64; ((w + 1) * (h + 1)) as usize];
        for y in 0..h {
            let mut row = 0;
            for x in 0..w {
                row += px[(y * w + x) as usize] as u64;
                t[((y + 1) * (w + 1) + x + 1) as usize] = t[(y * (w + 1) + x + 1) as usize] + row;
            }
        }
        t
    };
    let (ba, bb) = (bright(&a.2), bright(&b.2));
    let mean = |t: &[u64], x: i64, y: i64| {
        let at = |xx: i64, yy: i64| t[(yy * (w + 1) + xx) as usize] as i64;
        (at(x + PIECE, y + PIECE) - at(x, y + PIECE) - at(x + PIECE, y) + at(x, y)) / (PIECE * PIECE)
    };
    for y in (0..=h - PIECE).step_by(8) {
        for x in (0..=w - PIECE).step_by(8) {
            if boxes.iter().any(|q| x < q.2 && x + PIECE > q.0 && y < q.3 && y + PIECE > q.1) {
                continue;
            }
            let here = mean(&ba, x, y);
            let same = [0, -R, R].iter().any(|dy| {
                [0, -R, R].iter().any(|dx| {
                    let (xx, yy) = (x + dx, y + dy);
                    xx >= 0 && yy >= 0 && xx + PIECE <= w && yy + PIECE <= h && (mean(&bb, xx, yy) - here).abs() <= PALE
                })
            });
            if !same {
                return false;
            }
        }
    }
    true
}

/// The original without some annotations of its pages.
fn without_marks(d: &[u8], left: &std::collections::BTreeMap<u32, Vec<usize>>) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(d).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    unshare_pages(&mut doc)?;
    for (no, pid) in doc.get_pages() {
        let Some(at) = left.get(&no).filter(|v| !v.is_empty()) else { continue };
        let list = doc.get_dictionary(pid).ok().and_then(|p| p.get(b"Annots").ok()).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok()).cloned();
        let (Some(list), Ok(page)) = (list, doc.get_object_mut(pid).and_then(|p| p.as_dict_mut())) else { continue };
        page.set("Annots", list.into_iter().enumerate().filter(|(k, _)| !at.contains(k)).map(|(_, o)| o).collect::<Vec<_>>());
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| anyhow!("the original could not be drawn: {e}"))?;
    Ok(out)
}

/// What became of a copy that was written.
#[derive(Serialize, Clone, Debug)]
pub struct Written {
    /// The pages that were covered or became pictures.
    pub pages: Vec<PageOutcome>,
    /// What of the rest of the file is not in the copy.
    pub removed: Vec<String>,
}

impl Written {
    /// What the person is told, one line each.
    pub fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let list = |v: &[usize]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
        let text: Vec<usize> = self.pages.iter().filter(|p| matches!(p.kind, Kind::Text { .. })).map(|p| p.page).collect();
        if !text.is_empty() {
            out.push(format!("Covered; the rest is still text. Page(s): {}", list(&text)));
        }
        // one line for each reason, with its pages
        let mut why: Vec<(&str, Vec<usize>)> = Vec::new();
        for p in &self.pages {
            let reasons: Vec<&str> = match &p.kind {
                Kind::Picture { reason } => vec![reason],
                Kind::Text { why_whole, .. } => why_whole.iter().map(String::as_str).collect(),
            };
            for r in reasons {
                match why.iter_mut().find(|w| w.0 == r) {
                    Some(w) if w.1.contains(&p.page) => {}
                    Some(w) => w.1.push(p.page),
                    None => why.push((r, vec![p.page])),
                }
            }
        }
        for (r, pages) in why {
            let picture = self.pages.iter().any(|p| matches!(&p.kind, Kind::Picture { reason } if reason == r));
            out.push(format!("{} (page(s) {}): {r}", if picture { "Now a picture" } else { "A whole line was covered" }, list(&pages)));
        }
        if !self.removed.is_empty() {
            out.push(format!("Not in the copy: {}", self.removed.join("; ")));
        }
        out
    }
}

/// Covers the boxes of every listed page. `d` is the original file; it is only read.
#[cfg(test)]
pub fn redact(d: &[u8], req: &[Request]) -> Result<Outcome> {
    redact_as(d, req, true)
}

/// As `redact`; without `text` every page of the copy becomes a picture.
pub fn redact_as(d: &[u8], req: &[Request], text: bool) -> Result<Outcome> {
    let mut base = Document::load_mem(d).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    if base.is_encrypted() {
        bail!("this PDF is protected with a password; Clean cannot cover parts of it");
    }
    if super::pdf::unloaded_objects(d, &base) > 0 {
        bail!("this PDF has parts that Clean cannot read (its index of objects is incomplete)");
    }
    unshare_pages(&mut base)?;
    let pages = base.get_pages();
    // the line of every box, across the page as shown: what is covered with "Cover whole lines", and what is covered of a
    // page that becomes a picture
    let mut lines: std::collections::BTreeMap<usize, (Vec<Way>, Vec<[f64; 4]>)> = Default::default();
    // one request for a page
    let mut asked: Vec<Request> = Vec::new();
    for r in req {
        match asked.iter_mut().find(|a| a.page == r.page) {
            Some(a) => {
                a.rects.extend(&r.rects);
                a.whole_lines |= r.whole_lines;
            }
            None => asked.push(r.clone()),
        }
    }
    for r in &asked {
        let Some(&pid) = pages.get(&(r.page as u32 + 1)) else { continue };
        let Some((v, rot)) = visible_box(&base, pid).zip(rotation(&base, pid)) else { continue };
        let w = ways(d, &base, pid, r.page, &r.rects)?;
        let over = r.rects.iter().zip(&w).map(|(b, w)| band(*w, shown_size(&v, rot), b)).collect();
        lines.insert(r.page, (w, over));
    }
    let banded: Vec<Request> = asked
        .iter()
        .map(|r| {
            let over = lines.get(&r.page).filter(|_| r.whole_lines).map(|l| l.1.clone());
            Request { page: r.page, rects: over.unwrap_or_else(|| r.rects.clone()), whole_lines: r.whole_lines }
        })
        .collect();
    let req = &banded[..];
    let mut forced: std::collections::BTreeMap<usize, String> = Default::default();
    let mut soft_pages: std::collections::BTreeSet<usize> = Default::default();
    // pages without a box that have to become pictures too
    let mut extra: std::collections::BTreeMap<usize, String> = Default::default();
    let asked: std::collections::BTreeSet<usize> = req.iter().filter(|r| !r.rects.is_empty()).map(|r| r.page).collect();
    let mut looks: std::collections::BTreeMap<usize, (u32, u32, Vec<u8>)> = Default::default();
    // what the pages draw through annotations, forms and layers becomes part of the pages with boxes
    let layers = flat::layers(&base);
    let mut gone: std::collections::BTreeSet<&'static str> = Default::default();
    // what the copy leaves out on purpose, by page and place in the list of its annotations
    let mut left: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (no, pid) in &pages {
        let page = *no as usize - 1;
        let bands: Vec<Rect> = visible_box(&base, *pid)
            .zip(rotation(&base, *pid))
            .map(|(v, rot)| {
                let (way, rects) = (lines.get(&page).map(|l| &l.0[..]).unwrap_or_default(), req.iter().filter(|r| r.page == page).flat_map(|r| &r.rects));
                let whole = rects.zip(way).map(|(b, w)| if *w == Way::Upright { [b[0], 0.0, b[2], 1.0] } else { [0.0, b[1], 1.0, b[3]] });
                whole.filter_map(|b| to_user(&v, rot, &b)).collect()
            })
            .unwrap_or_default();
        if flat::annotations(&mut base, *pid, &bands, &layers, &mut gone, left.entry(*no).or_default()).is_none() {
            let why = "a comment or a form field whose look cannot be read".to_string();
            if asked.contains(&page) {
                forced.insert(page, why);
            } else {
                extra.insert(page, why);
            }
        }
        if (asked.contains(&page) || layers.any) && flat::forms(&mut base, *pid, &layers) == Some(true) {
            gone.insert("what stood in layers that are switched off");
        }
    }
    if !text {
        for no in pages.keys() {
            let page = *no as usize - 1;
            let why = "every page of this copy is a picture".to_string();
            if asked.contains(&page) {
                forced.insert(page, why);
            } else {
                extra.insert(page, why);
            }
        }
    }
    // every page gets lists of its own; a page that cannot be read is found again below
    lists::tidy(&mut base);
    let mut flat_bytes = Vec::new();
    base.clone().save_to(&mut flat_bytes).map_err(|e| anyhow!("the copy could not be written: {e}"))?;
    // the copy is compared with the original without the marks that are left out (they are in the list of what went)
    let shown: Option<Vec<u8>> = if left.values().any(|v| !v.is_empty()) { Some(without_marks(d, &left)?) } else { None };
    let d = shown.as_deref().unwrap_or(d);
    for _ in 0..MAX_PASSES {
        let mut doc = base.clone();
        let mut done: Vec<PageOutcome> = Vec::new();
        let mut user_boxes: Vec<Checked> = Vec::new();
        // the fonts that hold something of the covered text
        let mut touched: std::collections::BTreeSet<ObjectId> = Default::default();
        let mut redo = false;
        for r in req.iter().filter(|r| !r.rects.is_empty()) {
            let Some(&pid) = pages.get(&(r.page as u32 + 1)) else { bail!("the page {} is not in the file", r.page + 1) };
            let geo = visible_box(&doc, pid).zip(rotation(&doc, pid));
            let boxes: Option<Vec<Rect>> = geo.and_then(|(v, rot)| r.rects.iter().map(|b| to_user(&v, rot, b)).collect());
            let kind = match (&forced.get(&r.page), &boxes) {
                (Some(why), _) if !soft_pages.contains(&r.page) => Err((*why).clone()),
                (None, None) | (Some(_), None) => Err("a page size or turn that cannot be read".to_string()),
                (f, Some(bx)) => cut_page(&mut doc, pid, bx, geo.map_or([0.0; 4], |g| g.0), r.whole_lines).map(|mut c| {
                    if let Some(w) = f {
                        c.soft.get_or_insert_with(|| (*w).clone());
                    }
                    (c, bx.clone())
                }),
            };
            match kind {
                Ok((c, bx)) if c.soft.is_some() => {
                    // the layout worked, something else did not: the picture is of the NEW page, after the layout and with
                    // the letters gone, so nothing of the true width of a covered text is in it
                    let why = c.soft.clone().unwrap_or_default();
                    touched.extend(&c.fonts);
                    let mut bytes = Vec::new();
                    doc.clone().save_to(&mut bytes).map_err(|e| anyhow!("the page could not be drawn: {e}"))?;
                    // it has to pass the same checks as a page that stays text
                    let new = checked(c, r, geo, bx);
                    if let Some(wrong) = wrong_page(&bytes, d, &flat_bytes, &mut looks, &new).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))? {
                        forced.insert(r.page, format!("{why}; {wrong}"));
                        soft_pages.remove(&r.page);
                        redo = true;
                        continue;
                    }
                    to_picture(&mut doc, pid, &bytes, r.page, &[])?;
                    done.push(PageOutcome {
                        page: r.page + 1,
                        kind: Kind::Picture { reason: format!("{why}; the picture shows the page as laid out again, with the covered letters gone") },
                    });
                }
                Ok((c, bx)) => {
                    touched.extend(&c.fonts);
                    done.push(PageOutcome {
                        page: r.page + 1,
                        kind: Kind::Text {
                            letters: c.letters,
                            hidden_letters: c.hidden,
                            lines_covered_whole: c.why_whole.len(),
                            why_whole: c.why_whole.clone(),
                            boxes_as_drawn: c.boxes_as_drawn,
                            pictures_cut: c.pictures_cut,
                        },
                    });
                    user_boxes.push(checked(c, r, geo, bx));
                }
                Err(reason) => {
                    let scan = ["a picture or a form", "a picture inside", "a gradient"].iter().any(|p| reason.starts_with(p));
                    let (rects, said) = match lines.get(&r.page) {
                        Some((w, _)) if r.whole_lines && w.contains(&Way::Mixed) => (r.rects.clone(), "; letters under a box run in more than one way, so the whole page is covered"),
                        Some(_) if r.whole_lines => (r.rects.clone(), "; the lines with a covered text are covered whole"),
                        _ if scan => (r.rects.clone(), "; the box is drawn exactly as asked, so the length of what was covered can be seen (Cover whole lines hides it)"),
                        Some((w, _)) if w.contains(&Way::Mixed) => {
                            (r.rects.clone(), "; letters under a box run in more than one way: the box is drawn exactly as asked, so the length of what was covered can be seen (Cover whole lines hides it)")
                        }
                        Some((_, over)) => (over.clone(), "; the lines with a covered text are covered whole"),
                        None => (r.rects.clone(), ""),
                    };
                    touched.extend(lists::fonts_of(&base, pid));
                    // markings on the covered lines are gone from the page without its annotations; it is drawn when it
                    // looks like the original otherwise
                    let like = same_outside(&render_grey(d, r.page)?, &render_grey(&flat_bytes, r.page)?, &rects);
                    to_picture(&mut doc, pid, if like { &flat_bytes } else { d }, r.page, &rects)?;
                    done.push(PageOutcome { page: r.page + 1, kind: Kind::Picture { reason: format!("{reason}{said}") } });
                }
            }
        }
        if redo {
            continue;
        }
        for (page, why) in &extra {
            let Some(&pid) = pages.get(&(*page as u32 + 1)) else { continue };
            to_picture(&mut doc, pid, d, *page, &[])?;
            done.push(PageOutcome { page: page + 1, kind: Kind::Picture { reason: format!("{why}; there is no box on this page") } });
        }
        let mut removed: Vec<String> = gone.iter().map(|g| g.to_string()).collect();
        removed.extend(finish_file(&mut doc));
        // the fonts are cut down to what the document still shows
        let pictures = fontall::cut_all(&mut doc, &touched);
        if !pictures.is_empty() {
            for (no, why) in pictures {
                let why = format!("a font that cannot be cut down to the letters still shown ({why})");
                if asked.contains(&(no - 1)) {
                    forced.entry(no - 1).or_insert(why);
                    soft_pages.insert(no - 1);
                } else {
                    extra.entry(no - 1).or_insert(why);
                }
            }
            continue;
        }
        lists::canonical(&mut doc);
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(|e| anyhow!("the copy could not be written: {e}"))?;
        // the check that runs every time: the copy is opened again and the text under each box is read
        let mut again = false;
        for c in &user_boxes {
            if let Some(why) = wrong_page(&out, d, &flat_bytes, &mut looks, c).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))? {
                forced.insert(c.page, format!("{why}, so it is a picture"));
                again = true;
            }
        }
        #[cfg(test)]
        let compare = !NO_COMPARE.with(|v| v.get());
        #[cfg(not(test))]
        let compare = true;
        if !again && compare {
            // the pages without a box must look and read as before
            let changed = changed_pages(d, &flat_bytes, &out, |p| asked.contains(&p) || extra.contains_key(&p))
                .map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))?;
            for (page, why) in changed {
                extra.insert(page, why.into());
                again = true;
            }
        }
        if !again {
            done.sort_by_key(|p| p.page);
            return Ok(Outcome { pdf: out, pages: done, removed });
        }
    }
    bail!("the copy could not be made reliable, so none was written")
}

/// Writes the copy under a temporary name in the folder of `out` and moves it when it is whole. A file of that
/// name that belongs to somebody is never replaced, and the temporary file is removed when anything fails.
pub fn redact_to_file(src: &Path, out: &Path, req: &[Request], text: bool) -> Result<Written> {
    use std::io::Write;
    if out.exists() {
        bail!("a file with the name of the copy exists already; it was not replaced");
    }
    let d = std::fs::read(src)?;
    let o = redact_as(&d, req, text)?;
    let dir = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stem = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut tmp = None;
    for k in 0..50u32 {
        let t = dir.join(format!(".{stem}.{}-{k}.part", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&t) {
            Ok(f) => {
                tmp = Some((t, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("the copy could not be saved: {e}"),
        }
    }
    let Some((t, mut f)) = tmp else { bail!("the copy could not be saved: no free temporary name") };
    let done = f.write_all(&o.pdf).and_then(|_| f.sync_all());
    drop(f);
    let moved = done.and_then(|_| std::fs::hard_link(&t, out)).or_else(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(e);
        }
        // a disk without links (a memory card, some network folders): a new file, gone again when it is not whole
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(out)?;
        f.write_all(&o.pdf).and_then(|_| f.sync_all()).inspect_err(|_| {
            let _ = std::fs::remove_file(out);
        })
    });
    let _ = std::fs::remove_file(&t);
    if let Err(e) = moved {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            bail!("a file with the name of the copy exists already; it was not replaced");
        }
        bail!("the copy could not be saved: {e}");
    }
    Ok(Written { pages: o.pages, removed: o.removed })
}

const W_DEFAULT: f64 = 612.0;
const H_DEFAULT: f64 = 792.0;

/// What is checked on a page whose letters were cut.
fn checked(c: Cut, r: &Request, geo: Option<(Rect, i64)>, boxes: Vec<Rect>) -> Checked {
    let (vis, rot) = geo.unwrap_or(([0.0, 0.0, W_DEFAULT, H_DEFAULT], 0));
    let mut fractions = r.rects.clone();
    fractions.extend(c.bands.iter().chain(&c.places).map(|b| from_user(&vis, rot, b)));
    Checked { page: r.page, boxes, fractions, bands: c.bands, count_bands: c.count_bands, expected: c.expected, gone: c.gone }
}

/// The checks that run every time: the page of the new file is opened again and the text under each box is read, it must
/// look like the original outside the boxes and the changed lines, and what stands on these lines is compared by
/// counting its letters. The answer: what is wrong. `looks` keeps the drawn pages of the original.
fn wrong_page(new: &[u8], d: &[u8], flat: &[u8], looks: &mut std::collections::BTreeMap<usize, (u32, u32, Vec<u8>)>, c: &Checked) -> Result<Option<&'static str>> {
    if text_left(new, c.page, &c.boxes, &c.bands)? {
        return Ok(Some("a letter was still readable under a box after cutting"));
    }
    #[cfg(test)]
    if NO_COMPARE.with(|v| v.get()) {
        return Ok(None);
    }
    let before = match looks.get(&c.page) {
        Some(l) => l,
        None => looks.entry(c.page).or_insert(render_grey(d, c.page)?),
    };
    if !same_outside(before, &render_grey(new, c.page)?, &c.fractions) {
        return Ok(Some("the page did not look the same outside the boxes after cutting"));
    }
    if !c.count_bands.is_empty() && !skip_count() {
        let count = |pdf: &[u8]| band_letters(pdf, c.page, &c.count_bands);
        let now = count(new)?;
        // the same reader on the original, less the letters that went: what it reads in its own way (a letter of the next
        // column with its middle on the edge, a hyphen at the end of a line) it reads so in both
        if now != c.expected && now + c.gone != count(flat)? {
            return Ok(Some("the letters on the changed lines were not what they should be after cutting"));
        }
    }
    Ok(None)
}

/// What is kept of a page after cutting, for the check that runs every time.
struct Checked {
    page: usize,
    boxes: Vec<Rect>,
    /// The asked boxes and the places of the changed lines, as fractions of the page as shown.
    fractions: Vec<[f64; 4]>,
    bands: Vec<Rect>,
    count_bands: Vec<Rect>,
    expected: usize,
    gone: usize,
}

/// A rectangle of user space as fractions of the page as shown (the other way round of `to_user`).
fn from_user(vis: &Rect, rot: i64, r: &Rect) -> [f64; 4] {
    let (w, h) = (vis[2] - vis[0], vis[3] - vis[1]);
    let uv = |x: f64, y: f64| match rot {
        0 => ((x - vis[0]) / w, (vis[3] - y) / h),
        90 => ((y - vis[1]) / h, (x - vis[0]) / w),
        180 => ((vis[2] - x) / w, (y - vis[1]) / h),
        _ => ((vis[3] - y) / h, (vis[2] - x) / w),
    };
    let (a, b) = (uv(r[0], r[1]), uv(r[2], r[3]));
    let (u0, u1, v0, v1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    [u0, v0, u1 - u0, v1 - v0]
}

/// How many letters other than spaces PDFium finds with their middle inside one of the rectangles of a page. Letters
/// drawn invisible do not count.
fn band_letters(pdf: &[u8], index: usize, bands: &[Rect]) -> Result<usize> {
    let doc = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(pdf, None).map_err(|e| anyhow!("can't open PDF: {e}"))?;
    let page = doc.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    let t = page.text().map_err(|e| anyhow!("{e}"))?;
    let mut n = 0;
    for c in t.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch.is_whitespace() || ch.is_control() {
            continue;
        }
        let Ok(b) = c.loose_bounds() else { continue };
        let (cx, cy) = (((b.left().value + b.right().value) / 2.0) as f64, ((b.bottom().value + b.top().value) / 2.0) as f64);
        if bands.iter().any(|r| cx >= r[0] && cx <= r[2] && cy >= r[1] && cy <= r[3]) && c.render_mode().ok() != Some(pdfium_render::prelude::PdfPageTextRenderMode::Invisible) {
            n += 1;
        }
    }
    Ok(n)
}

/// The planted-fault tests that switch the reading of the copy off also switch this count off.
fn skip_count() -> bool {
    #[cfg(test)]
    {
        NO_VERIFY.with(|v| v.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}
