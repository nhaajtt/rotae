//! Covering areas of a PDF so that what lay under them is taken out of the file, not painted over.
//!
//! The rest of a page stays real text. A page that cannot be handled surely becomes a picture (only that page), and
//! the report says which pages and why. Nothing here ever says the file is "safe": it lists what was removed, what was
//! looked into and what was not. The words under a box are held in memory only and never go into an error or a log.

// Not reached from the window yet: the window keeps making every page a picture until this is proven.
#![allow(dead_code)]

#[cfg(test)]
mod attack;
mod cff;
mod content;
mod font;
mod fontall;
mod fontcut;
mod layout;
mod lists;
mod settle;
mod std14;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wordlike;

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
/// What goes from every page.
const PAGE_DROP: &[&[u8]] = &[b"Thumb", b"Metadata", b"PieceInfo", b"AA", b"LastModified", b"StructParents", b"B", b"PresSteps", b"SeparationInfo", b"VP", b"ID"];

/// The file around the pages: nothing of the original stays that could say what the covered text was (a checksum of
/// the whole file, the title, the dates, a file identifier). The copy gets a new random identifier (a fixed one under
/// test, so that copies can be compared byte for byte), an information dictionary with the producer only, no
/// metadata streams, and only the catalog entries of a short list. Links, outline and structure go too: the result says so.
fn finish_file(doc: &mut Document) -> Vec<String> {
    let mut gone: Vec<String> = Vec::new();
    let root = doc.trailer.get(b"Root").ok().and_then(|r| r.as_reference().ok());
    if let Some(cat) = root.and_then(|r| doc.get_object_mut(r).ok()).and_then(|o| o.as_dict_mut().ok()) {
        let keys: Vec<Vec<u8>> = cat.iter().map(|(k, _)| k.clone()).filter(|k| !CATALOG_KEEP.contains(&k.as_slice())).collect();
        for k in keys {
            let name = String::from_utf8_lossy(&k).into_owned();
            let what = match name.as_str() {
                "Outlines" => Some("the outline (bookmarks)"),
                "StructTreeRoot" | "MarkInfo" => Some("the structure of the document (tags)"),
                "Names" | "Dests" => Some("named destinations"),
                "AcroForm" => Some("the form fields"),
                "Metadata" => Some("the XMP metadata"),
                _ => None,
            };
            if let Some(w) = what {
                if !gone.iter().any(|g| g == w) {
                    gone.push(w.to_string());
                }
            }
            cat.remove(&k);
        }
    }
    // links lie on the page like any annotation: they go, with the addresses they hold
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    let mut links = false;
    for pid in &pages {
        let annots: Vec<Object> = match doc.get_object(*pid).ok().and_then(|o| o.as_dict().ok()).and_then(|d| d.get(b"Annots").ok()) {
            Some(Object::Array(a)) => a.clone(),
            Some(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok()).cloned().unwrap_or_default(),
            _ => continue,
        };
        let keep: Vec<Object> = annots
            .into_iter()
            .filter(|a| {
                let is_link = doc.dereference(a).ok().and_then(|(_, o)| o.as_dict().ok()).and_then(|d| d.get(b"Subtype").ok()).and_then(|s| s.as_name().ok()) == Some(b"Link");
                links |= is_link;
                !is_link
            })
            .collect();
        if let Ok(d) = doc.get_object_mut(*pid).and_then(|o| o.as_dict_mut()) {
            if keep.is_empty() {
                d.remove(b"Annots");
            } else {
                d.set("Annots", Object::Array(keep));
            }
        }
    }
    if links {
        gone.push("the links".to_string());
    }
    for pid in &pages {
        if let Ok(d) = doc.get_object_mut(*pid).and_then(|o| o.as_dict_mut()) {
            for k in PAGE_DROP {
                d.remove(k);
            }
        }
    }
    // resources written on a group of pages that none of its pages inherits any more (a page that became a picture has its
    // own): the fonts and pictures in them would stay in the file for nothing
    let root_pages = doc.catalog().ok().and_then(|c| c.get(b"Pages").ok()).and_then(|o| o.as_reference().ok());
    if let Some(r) = root_pages {
        drop_unused_resources(doc, r);
    }
    // metadata streams of images and forms are not shown by any reader
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if let Some(d) = doc.objects.get_mut(&id).and_then(|o| match o {
            Object::Dictionary(d) => Some(d),
            Object::Stream(s) => Some(&mut s.dict),
            _ => None,
        }) {
            d.remove(b"Metadata");
            d.remove(b"PieceInfo");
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

/// An annotation (a note, a link, a field) that lies under a box is not handled yet: the page is "not sure".
fn annots_clear(doc: &Document, pid: ObjectId, boxes: &[Rect]) -> Result<(), String> {
    let Ok(page) = doc.get_dictionary(pid) else { return Err("the page cannot be read".into()) };
    let Some(list) = page.get(b"Annots").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else { return Ok(()) };
    let Ok(list) = list.as_array() else { return Err("annotations that cannot be read".into()) };
    for a in list {
        let Some(d) = doc.dereference(a).ok().and_then(|(_, o)| o.as_dict().ok()) else { return Err("an annotation that cannot be read".into()) };
        let Some(r) = d.get(b"Rect").ok().and_then(|o| numbers(doc, o)).filter(|v| v.len() == 4 && v.iter().all(|x| x.is_finite())) else {
            return Err("an annotation whose place cannot be read".into());
        };
        if content::meets(&[r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])], boxes) {
            return Err("an annotation under a box".into());
        }
    }
    Ok(())
}

/// A box as a band across the page as shown: from 18 points inside the left edge to 18 points inside the right edge.
fn band(sw: f64, b: &[f64; 4]) -> [f64; 4] {
    if !b.iter().all(|v| v.is_finite()) || sw <= 36.0 {
        return *b;
    }
    [18.0 / sw, b[1], 1.0 - 36.0 / sw, b[3]]
}

/// Rewrites the instructions of one page and draws the cover last, outside every `q`, clip and transformation of
/// the page. Err is the reason the page cannot be handled surely.
/// What cutting a page found: letters taken out, lines covered whole, and where the lines stand.
struct Cut {
    letters: usize,
    hidden: usize,
    why_whole: Vec<String>,
    /// The fonts that a covered letter used, and whether one of them has no object of its own.
    fonts: std::collections::BTreeSet<ObjectId>,
    fonts_inline: bool,
    /// The places (user space) of the lines that were laid out anew: what stands there is compared in another way.
    bands: Vec<Rect>,
    count_bands: Vec<Rect>,
    expected: usize,
    /// Something that makes the page a picture of its new self (the layout itself worked).
    soft: Option<String>,
}

fn cut_page(doc: &mut Document, pid: ObjectId, boxes: &[Rect], page: Rect, whole_mode: bool) -> Result<Cut, String> {
    annots_clear(doc, pid, boxes)?;
    let (mut new_ops, stats, open, covers, empty_boxes, bands, fonts, fonts_inline, soft) = {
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
        let mut w = Walker::new(doc, boxes, true, page, whole_mode);
        let new_ops = w.run(ops, &res, ID as Mat).map_err(|e| e.0)?;
        let soft = w.soft.first().cloned();
        let covers: Vec<[(f64, f64); 4]> = w.plan.covers.iter().map(|c| c.pts).collect();
        let empty_boxes: Vec<Rect> = boxes.iter().zip(&w.plan.box_letters).filter(|(_, l)| !**l).map(|(b, _)| *b).collect();
        let mut bands: Vec<Rect> = w.plan.lines.iter().map(|l| l.band(&page)).collect();
        // a line that was covered whole has no layout, but its bar is drawn and is not compared either
        bands.extend(covers.iter().map(|c| c.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)])));
        (new_ops, w.stats, w.open_q, covers, empty_boxes, bands, w.covered_fonts.clone(), w.covered_inline, soft)
    };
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
        fonts_inline,
        letters: stats.glyphs,
        hidden: stats.hidden,
        why_whole: stats.whole,
        bands,
        count_bands: stats.count_bands,
        expected: stats.expected_in_bands,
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

/// The pages of the copy that do not look or read like those of the original, apart from those to pass over.
fn changed_pages(d: &[u8], copy: &[u8], pass: impl Fn(usize) -> bool) -> Result<Vec<(usize, &'static str)>> {
    let pdfium = crate::engines::pdf::pdfium()?;
    let (a, b) = (pdfium.load_pdf_from_byte_slice(d, None).map_err(|e| anyhow!("{e}"))?, pdfium.load_pdf_from_byte_slice(copy, None).map_err(|e| anyhow!("{e}"))?);
    let mut out = Vec::new();
    for (i, (pa, pb)) in a.pages().iter().zip(b.pages().iter()).enumerate() {
        if pass(i) {
            continue;
        }
        // signs that a font has no letter for may be named in another way: letters and digits are compared
        let read = |p: &pdfium_render::prelude::PdfPage| -> Result<Vec<char>> {
            Ok(p.text().map_err(|e| anyhow!("{e}"))?.chars().iter().filter_map(|c| c.unicode_char()).filter(|c| c.is_ascii_alphanumeric()).collect())
        };
        if !same_outside(&grey(&pa)?, &grey(&pb)?, &[]) {
            out.push((i, "the page did not look the same after its fonts were cut"));
        } else if read(&pa)? != read(&pb)? {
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
    true
}

/// Covers the boxes of every listed page. `d` is the original file; it is only read.
pub fn redact(d: &[u8], req: &[Request]) -> Result<Outcome> {
    let mut base = Document::load_mem(d).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    if base.is_encrypted() {
        bail!("this PDF is protected with a password; Clean cannot cover parts of it");
    }
    if super::pdf::unloaded_objects(d, &base) > 0 {
        bail!("this PDF has parts that Clean cannot read (its index of objects is incomplete)");
    }
    unshare_pages(&mut base)?;
    // every page gets lists of its own; a page that cannot be read is found again below
    lists::tidy(&mut base);
    let pages = base.get_pages();
    let banded: Vec<Request> = req
        .iter()
        .map(|r| {
            let geo = pages.get(&(r.page as u32 + 1)).and_then(|&pid| visible_box(&base, pid).zip(rotation(&base, pid)));
            let rects = match (geo, r.whole_lines) {
                (Some((v, rot)), true) => {
                    let sw = if rot % 180 == 0 { v[2] - v[0] } else { v[3] - v[1] };
                    r.rects.iter().map(|b| band(sw, b)).collect()
                }
                _ => r.rects.clone(),
            };
            Request { page: r.page, rects, whole_lines: r.whole_lines }
        })
        .collect();
    let req = &banded[..];
    let mut forced: std::collections::BTreeMap<usize, String> = Default::default();
    let mut soft_pages: std::collections::BTreeSet<usize> = Default::default();
    // pages without a box that have to become pictures too
    let mut extra: std::collections::BTreeMap<usize, String> = Default::default();
    let asked: std::collections::BTreeSet<usize> = req.iter().filter(|r| !r.rects.is_empty()).map(|r| r.page).collect();
    let mut looks: std::collections::BTreeMap<usize, (u32, u32, Vec<u8>)> = Default::default();
    for _ in 0..MAX_PASSES {
        let mut doc = base.clone();
        let mut done: Vec<PageOutcome> = Vec::new();
        let mut user_boxes: Vec<Checked> = Vec::new();
        // the fonts that hold something of the covered text
        let mut touched: std::collections::BTreeSet<ObjectId> = Default::default();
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
                Ok((c, _)) if c.soft.is_some() => {
                    // the layout worked, something else did not: the picture is of the NEW page, after the layout and with
                    // the letters gone, so nothing of the true width of a covered text is in it
                    let why = c.soft.clone().unwrap_or_default();
                    touched.extend(&c.fonts);
                    let mut bytes = Vec::new();
                    doc.clone().save_to(&mut bytes).map_err(|e| anyhow!("the page could not be drawn: {e}"))?;
                    to_picture(&mut doc, pid, &bytes, r.page, &[])?;
                    done.push(PageOutcome {
                        page: r.page + 1,
                        kind: Kind::Picture { reason: format!("{why}; the picture shows the page as laid out again, with the covered letters gone") },
                    });
                }
                Ok((c, bx)) => {
                    let (vis, rot) = geo.unwrap_or(([0.0, 0.0, W_DEFAULT, H_DEFAULT], 0));
                    let mut fr = r.rects.clone();
                    fr.extend(c.bands.iter().map(|b| from_user(&vis, rot, b)));
                    touched.extend(&c.fonts);
                    done.push(PageOutcome {
                        page: r.page + 1,
                        kind: Kind::Text { letters: c.letters, hidden_letters: c.hidden, lines_covered_whole: c.why_whole.len(), why_whole: c.why_whole },
                    });
                    user_boxes.push(Checked { page: r.page, boxes: bx, fractions: fr, bands: c.bands, count_bands: c.count_bands, expected: c.expected });
                }
                Err(reason) => {
                    let scan = ["a picture or a form", "a picture inside", "a gradient"].iter().any(|p| reason.starts_with(p));
                    let (rects, said) = match geo {
                        _ if scan => (r.rects.clone(), "; the box is drawn exactly as asked, so the length of what was covered can be seen (Cover whole lines hides it)"),
                        Some((v, rot)) => {
                            let sw = if rot % 180 == 0 { v[2] - v[0] } else { v[3] - v[1] };
                            (r.rects.iter().map(|b| band(sw, b)).collect(), "; the lines with a covered text are covered whole")
                        }
                        None => (r.rects.clone(), ""),
                    };
                    touched.extend(lists::fonts_of(&base, pid));
                    to_picture(&mut doc, pid, d, r.page, &rects)?;
                    done.push(PageOutcome { page: r.page + 1, kind: Kind::Picture { reason: format!("{reason}{said}") } });
                }
            }
        }
        for (page, why) in &extra {
            let Some(&pid) = pages.get(&(*page as u32 + 1)) else { continue };
            to_picture(&mut doc, pid, d, *page, &[])?;
            done.push(PageOutcome { page: page + 1, kind: Kind::Picture { reason: format!("{why}; there is no box on this page") } });
        }
        let removed = finish_file(&mut doc);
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
        for Checked { page, boxes: bx, fractions: fr, bands, count_bands, expected } in &user_boxes {
            if text_left(&out, *page, bx, bands).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))? {
                forced.insert(*page, "a letter was still readable under a box after cutting, so the page is a picture".into());
                again = true;
                continue;
            }
            #[cfg(test)]
            if NO_COMPARE.with(|v| v.get()) {
                continue;
            }
            let before = match looks.get(page) {
                Some(l) => l,
                None => looks.entry(*page).or_insert(render_grey(d, *page).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))?),
            };
            let after = render_grey(&out, *page).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))?;
            if !same_outside(before, &after, fr) {
                forced.insert(*page, "the page did not look the same outside the boxes after cutting, so it is a picture".into());
                again = true;
            } else if !count_bands.is_empty() && !skip_count() {
                // what stands on the lines that were laid out anew is compared by counting its letters
                let now = band_letters(&out, *page, count_bands).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))?;
                if now != *expected {
                    forced.insert(*page, "the letters on the changed lines were not what they should be after cutting, so it is a picture".into());
                    again = true;
                }
            }
        }
        #[cfg(test)]
        let compare = !NO_COMPARE.with(|v| v.get());
        #[cfg(not(test))]
        let compare = true;
        if !again && compare {
            // the pages without a box must look and read as before
            let changed =
                changed_pages(d, &out, |p| asked.contains(&p) || extra.contains_key(&p)).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))?;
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
pub fn redact_to_file(src: &Path, out: &Path, req: &[Request]) -> Result<Vec<PageOutcome>> {
    use std::io::Write;
    if out.exists() {
        bail!("a file with the name of the copy exists already; it was not replaced");
    }
    let d = std::fs::read(src)?;
    let o = redact(&d, req)?;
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
    let moved = done.and_then(|_| std::fs::hard_link(&t, out));
    let _ = std::fs::remove_file(&t);
    if let Err(e) = moved {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            bail!("a file with the name of the copy exists already; it was not replaced");
        }
        bail!("the copy could not be saved: {e}");
    }
    Ok(o.pages)
}

const W_DEFAULT: f64 = 612.0;
const H_DEFAULT: f64 = 792.0;

/// What is kept of a page after cutting, for the check that runs every time.
struct Checked {
    page: usize,
    boxes: Vec<Rect>,
    /// The asked boxes and the places of the changed lines, as fractions of the page as shown.
    fractions: Vec<[f64; 4]>,
    bands: Vec<Rect>,
    count_bands: Vec<Rect>,
    expected: usize,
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

/// How many letters other than spaces PDFium finds with their middle inside one of the rectangles of a page.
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
        if bands.iter().any(|r| cx >= r[0] && cx <= r[2] && cy >= r[1] && cy <= r[3]) {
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
