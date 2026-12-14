//! Covering areas of a PDF so that what lay under them is taken out of the file, not painted over.
//!
//! The rest of a page stays real text. A page that cannot be handled surely becomes a picture (only that page), and
//! the report says which pages and why. Nothing here ever says the file is "safe": it lists what was removed, what was
//! looked into and what was not. The words under a box are held in memory only and never go into an error or a log.

// Not reached from the window yet: the window keeps making every page a picture until this is proven.
#![allow(dead_code)]

#[cfg(test)]
mod attack;
mod content;
mod font;
mod std14;
#[cfg(test)]
mod tests;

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
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum Kind {
    /// The page stays text; letters under the boxes were cut out of its instructions.
    Text { letters: usize, hidden_letters: usize },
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
}

// Faults planted by the tests, to see that each check really goes red. Always off outside tests.
#[cfg(test)]
thread_local!(pub static FAULT: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") });
#[cfg(test)]
thread_local!(pub static NO_COMPARE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
#[cfg(test)]
thread_local!(pub static NO_VERIFY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
// Test hook of the attack: the secret shifts of the layout, as numbers between -1 and 1 (class * 3 + kind); none given means the real key.
#[cfg(test)]
thread_local!(pub static FORCE: std::cell::RefCell<Option<Vec<f64>>> = const { std::cell::RefCell::new(None) });
// How many different covered texts the last run found (each has its own shifts).
#[cfg(test)]
thread_local!(pub static CLASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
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

const MAX_PASSES: usize = 4;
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

/// Grid of the boxes, in points of the page as shown.
const BOX_GRID: f64 = 3.0;
/// Every box reaches at least this far beyond what was drawn for it.
const BOX_MARGIN: f64 = 1.5;

/// A box made by the reader or the rules hugs the word, and its numbers stand in the file (the cover). So each box
/// grows outward to a grid of the page: two words that end in the same cell get the same box.
fn snap_box(sw: f64, sh: f64, b: &[f64; 4]) -> [f64; 4] {
    if !b.iter().all(|v| v.is_finite()) || sw <= 0.0 || sh <= 0.0 || planted("exact_box") {
        return *b;
    }
    let lo = |v: f64, size: f64| (((v * size - BOX_MARGIN) / BOX_GRID).floor() * BOX_GRID).max(0.0) / size;
    let hi = |v: f64, size: f64| (((v * size + BOX_MARGIN) / BOX_GRID).ceil() * BOX_GRID).min(size) / size;
    let (x0, y0) = (lo(b[0], sw), lo(b[1], sh));
    let (x1, y1) = (hi(b[0] + b[2], sw), hi(b[1] + b[3], sh));
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// Rewrites the instructions of one page and draws the cover last, outside every `q`, clip and transformation of
/// the page. Err is the reason the page cannot be handled surely.
fn cut_page(doc: &mut Document, pid: ObjectId, boxes: &[Rect]) -> Result<(usize, usize), String> {
    annots_clear(doc, pid, boxes)?;
    let (mut new_ops, stats, open) = {
        let ops = content::decode(doc, pid).map_err(|e| e.0)?;
        let res = match doc.get_page_resources(pid) {
            Ok((Some(r), _)) => r.clone(),
            Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()).cloned().unwrap_or_else(empty),
            Err(_) => empty(),
        };
        let mut w = Walker::new(doc, boxes, true);
        let new_ops = w.run(ops, &res, ID as Mat).map_err(|e| e.0)?;
        (new_ops, w.stats, w.open_q)
    };
    use lopdf::content::Operation as Op;
    for _ in 0..open {
        new_ops.push(Op::new("Q", vec![]));
    }
    if !planted("no_cover") {
        new_ops.push(Op::new("q", vec![]));
        new_ops.push(Op::new("g", vec![0.into()]));
        for b in boxes {
            new_ops.push(Op::new("re", vec![Object::Real(b[0]), Object::Real(b[1]), Object::Real(b[2] - b[0]), Object::Real(b[3] - b[1])]));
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
    Ok((stats.glyphs, stats.hidden))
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
fn text_left(copy: &[u8], index: usize, boxes: &[Rect]) -> Result<bool> {
    use pdfium_render::prelude::*;
    let doc = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(copy, None).map_err(|e| anyhow!("can't open the copy: {e}"))?;
    let page = doc.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    #[cfg(test)]
    if NO_VERIFY.with(|v| v.get()) {
        return Ok(false);
    }
    let t = page.text().map_err(|e| anyhow!("{e}"))?;
    for b in boxes {
        let s = t.inside_rect(PdfRect::new_from_values(b[1] as f32, b[0] as f32, b[3] as f32, b[2] as f32));
        if s.chars().any(|c| !c.is_whitespace()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The page drawn in grey at about 100 dots per inch.
fn render_grey(bytes: &[u8], index: usize) -> Result<(u32, u32, Vec<u8>)> {
    use pdfium_render::prelude::*;
    let doc = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(bytes, None).map_err(|e| anyhow!("can't open PDF: {e}"))?;
    let page = doc.pages().get(index as i32).map_err(|e| anyhow!("page missing: {e}"))?;
    let bmp = page.render_with_config(&PdfRenderConfig::new().scale_page_by_factor(100.0 / 72.0).set_maximum_width(4000).set_maximum_height(4000))?;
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
    let pages = base.get_pages();
    let snapped: Vec<Request> = req
        .iter()
        .map(|r| {
            let geo = pages.get(&(r.page as u32 + 1)).and_then(|&pid| visible_box(&base, pid).zip(rotation(&base, pid)));
            let rects = match geo {
                Some((v, rot)) => {
                    let (w, h) = (v[2] - v[0], v[3] - v[1]);
                    let (sw, sh) = if rot % 180 == 0 { (w, h) } else { (h, w) };
                    r.rects.iter().map(|b| snap_box(sw, sh, b)).collect()
                }
                None => r.rects.clone(),
            };
            Request { page: r.page, rects }
        })
        .collect();
    let req = &snapped[..];
    let mut forced: std::collections::BTreeMap<usize, String> = Default::default();
    let mut looks: std::collections::BTreeMap<usize, (u32, u32, Vec<u8>)> = Default::default();
    for _ in 0..MAX_PASSES {
        let mut doc = base.clone();
        let mut done: Vec<PageOutcome> = Vec::new();
        let mut user_boxes: Vec<(usize, Vec<Rect>, Vec<[f64; 4]>)> = Vec::new();
        for r in req.iter().filter(|r| !r.rects.is_empty()) {
            let Some(&pid) = pages.get(&(r.page as u32 + 1)) else { bail!("the page {} is not in the file", r.page + 1) };
            let geo = visible_box(&doc, pid).zip(rotation(&doc, pid));
            let boxes: Option<Vec<Rect>> = geo.and_then(|(v, rot)| r.rects.iter().map(|b| to_user(&v, rot, b)).collect());
            let kind = match (&forced.get(&r.page), &boxes) {
                (Some(why), _) => Err((*why).clone()),
                (None, None) => Err("a page size or turn that cannot be read".to_string()),
                (None, Some(bx)) => cut_page(&mut doc, pid, bx).map(|(l, h)| (l, h, bx.clone())),
            };
            match kind {
                Ok((letters, hidden, bx)) => {
                    done.push(PageOutcome { page: r.page + 1, kind: Kind::Text { letters, hidden_letters: hidden } });
                    user_boxes.push((r.page, bx, r.rects.clone()));
                }
                Err(reason) => {
                    to_picture(&mut doc, pid, d, r.page, &r.rects)?;
                    done.push(PageOutcome { page: r.page + 1, kind: Kind::Picture { reason } });
                }
            }
        }
        doc.prune_objects();
        doc.renumber_objects();
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(|e| anyhow!("the copy could not be written: {e}"))?;
        // the check that runs every time: the copy is opened again and the text under each box is read
        let mut again = false;
        for (page, bx, fr) in &user_boxes {
            if text_left(&out, *page, bx).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))? {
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
            }
        }
        if !again {
            return Ok(Outcome { pdf: out, pages: done });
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
