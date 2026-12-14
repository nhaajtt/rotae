//! Covering areas of a PDF so that what lay under them is taken out of the file, not painted over.
//!
//! The rest of a page stays real text. A page that cannot be handled surely becomes a picture (only that page), and
//! the report says which pages and why. Nothing here ever says the file is "safe": it lists what was removed, what was
//! looked into and what was not. The words under a box are held in memory only and never go into an error or a log.

// Not reached from the window yet: the window keeps making every page a picture until this is proven.
#![allow(dead_code)]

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

/// Rewrites the instructions of one page. Err is the reason the page cannot be handled surely.
fn cut_page(doc: &mut Document, pid: ObjectId, boxes: &[Rect]) -> Result<(usize, usize), String> {
    let (ops, new_ops, stats) = {
        let ops = content::decode(doc, pid).map_err(|e| e.0)?;
        let res = match doc.get_page_resources(pid) {
            Ok((Some(r), _)) => r.clone(),
            Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()).cloned().unwrap_or_else(empty),
            Err(_) => empty(),
        };
        let mut w = Walker::new(doc, boxes, true);
        let new_ops = w.walk(ops.clone(), &res, ID as Mat).map_err(|e| e.0)?;
        (ops, new_ops, w.stats)
    };
    let _ = ops;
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
    let t = page.text().map_err(|e| anyhow!("{e}"))?;
    #[cfg(test)]
    if NO_VERIFY.with(|v| v.get()) {
        return Ok(false);
    }
    for b in boxes {
        let s = t.inside_rect(PdfRect::new_from_values(b[1] as f32, b[0] as f32, b[3] as f32, b[2] as f32));
        if s.chars().any(|c| !c.is_whitespace()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Covers the boxes of every listed page. `d` is the original file; it is only read.
pub fn redact(d: &[u8], req: &[Request]) -> Result<Outcome> {
    let base = Document::load_mem(d).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    if base.is_encrypted() {
        bail!("this PDF is protected with a password; Clean cannot cover parts of it");
    }
    if super::pdf::unloaded_objects(d, &base) > 0 {
        bail!("this PDF has parts that Clean cannot read (its index of objects is incomplete)");
    }
    let pages = base.get_pages();
    let mut forced: std::collections::BTreeMap<usize, String> = Default::default();
    for _ in 0..MAX_PASSES {
        let mut doc = base.clone();
        let mut done: Vec<PageOutcome> = Vec::new();
        let mut user_boxes: Vec<(usize, Vec<Rect>)> = Vec::new();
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
                    user_boxes.push((r.page, bx));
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
        for (page, bx) in &user_boxes {
            if text_left(&out, *page, bx).map_err(|e| anyhow!("the copy could not be checked, so none was written: {e}"))? {
                forced.insert(*page, "a letter was still readable under a box after cutting, so the page is a picture".into());
                again = true;
            }
        }
        if !again {
            return Ok(Outcome { pdf: out, pages: done });
        }
    }
    bail!("the copy could not be made reliable, so none was written")
}

/// Writes the copy under a temporary name in the folder of `out` and moves it when it is whole.
pub fn redact_to_file(src: &Path, out: &Path, req: &[Request]) -> Result<Vec<PageOutcome>> {
    let d = std::fs::read(src)?;
    let o = redact(&d, req)?;
    let tmp = out.with_extension("part");
    std::fs::write(&tmp, &o.pdf)?;
    if let Err(e) = std::fs::rename(&tmp, out) {
        let _ = std::fs::remove_file(&tmp);
        bail!("the copy could not be saved: {e}");
    }
    Ok(o.pages)
}
