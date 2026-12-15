//! Pictures under a box: the dots under it are gone from the picture itself, not only covered. PDFium reads the picture
//! (whatever way it is packed), the dots are made black, and it is written anew with nothing else that the old one
//! carried (metadata, other versions of it, print settings). Only the place that was asked about gets the new picture.

use super::content::{bounds_of, meets, num, Mat, Rect};
use super::lists;
use anyhow::anyhow;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// A box that held no letter, or the place of a line that was laid out anew: there a picture may stay as long as it
/// shows nothing.
pub struct Spot {
    pub rect: Rect,
    pub over_text: bool,
    /// Where the covered texts of the line stood: a picture that lies beside all of them cannot show them.
    pub covered: Vec<Rect>,
}

/// What became of a picture.
pub struct Changed {
    pub id: ObjectId,
    /// The part of the page in which dots were changed.
    pub place: Rect,
}

fn flag(d: &Dictionary, k: &[u8]) -> bool {
    d.get(k).is_ok_and(|o| o.as_bool().unwrap_or(false))
}

fn filters(d: &Dictionary) -> Vec<Vec<u8>> {
    match d.get(b"Filter") {
        Ok(Object::Name(n)) => vec![n.clone()],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok()).map(|n| n.to_vec()).collect(),
        _ => Vec::new(),
    }
}

/// How a JPEG stores its colours.
struct Photo {
    /// The size in dots of the piece of the picture that is packed together.
    piece: (usize, usize),
    /// Three values for each dot (brightness and two of colour), when the brightness is stored for every dot: then the
    /// brightness of a block of eight by eight comes from that block alone, and only the colours spread further.
    values: Option<(usize, usize, Vec<u8>)>,
}

fn photo(d: &Dictionary, data: &[u8]) -> Option<Photo> {
    if filters(d).last().map(|f| f.as_slice()) != Some(b"DCTDecode") {
        return None;
    }
    let mut p = Photo { piece: (16, 16), values: None };
    let (mut at, mut adobe, mut parts) = (2, None, Vec::new());
    while at + 4 <= data.len() && data[at] == 0xFF {
        let (kind, len) = (data[at + 1], u16::from_be_bytes([data[at + 2], data[at + 3]]) as usize);
        let Some(seg) = data.get(at + 4..at + 2 + len.max(2)) else { return Some(p) };
        match kind {
            0xEE if seg.starts_with(b"Adobe") => adobe = seg.get(11).copied(),
            0xC0..=0xC2 => parts = seg.get(6..).unwrap_or(&[]).as_chunks::<3>().0.iter().map(|c| ((c[1] >> 4) as usize, (c[1] & 15) as usize)).collect(),
            0xDA => break,
            _ => {}
        }
        at += 2 + len;
    }
    let (h, v) = (parts.iter().map(|c| c.0).max().unwrap_or(2), parts.iter().map(|c| c.1).max().unwrap_or(2));
    p.piece = (8 * h.clamp(1, 4), 8 * v.clamp(1, 4));
    let usual = d.get(b"Filter").is_ok_and(|_| filters(d).len() == 1) && !d.has(b"DecodeParms") && !d.has(b"Decode") && adobe != Some(0) && adobe != Some(2);
    if parts.len() == 3 && parts[0] == (h, v) && usual {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::YCbCr).set_max_width(1 << 15).set_max_height(1 << 15);
        let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), o);
        if let Ok(v) = dec.decode() {
            let (w, h) = dec.info().map(|i| (i.width as usize, i.height as usize)).unwrap_or((0, 0));
            if v.len() == w * h * 3 && dec.input_colorspace() == Some(ColorSpace::YCbCr) {
                p.values = Some((w, h, v));
            }
        }
    }
    Some(p)
}

/// The dots of a picture, without its masks. `bits` reads a picture of one bit without colour as black and white.
fn dots(doc: &Document, id: ObjectId, bits: bool) -> Result<image::DynamicImage, String> {
    let bad = |_| "a picture that cannot be read".to_string();
    let Ok(Object::Stream(s)) = doc.get_object(id) else { return Err("a picture that cannot be read".into()) };
    let mut s = s.clone();
    for k in [b"SMask".as_slice(), b"Mask", b"Metadata", b"PieceInfo", b"OPI", b"Alternates", b"OC", b"StructParent", b"SMaskInData"] {
        s.dict.remove(k);
    }
    if bits {
        s.dict.remove(b"ImageMask");
        s.dict.remove(b"Decode");
        s.dict.set("ColorSpace", "DeviceGray");
        s.dict.set("BitsPerComponent", 1);
    }
    let mut small = Document::with_version("1.7");
    small.max_id = doc.max_id;
    for r in lists::reach_of(doc, &Object::Dictionary(s.dict.clone())) {
        if let Ok(o) = doc.get_object(r) {
            small.objects.insert(r, o.clone());
        }
    }
    let pic = small.add_object(Object::Stream(s));
    let c = small.add_object(Stream::new(Dictionary::new(), b"q 100 0 0 100 0 0 cm /I Do Q".to_vec()));
    let mut xo = Dictionary::new();
    xo.set("I", Object::Reference(pic));
    let mut res = Dictionary::new();
    res.set("XObject", Object::Dictionary(xo));
    let pages = small.new_object_id();
    let mut p = Dictionary::new();
    p.set("Type", "Page");
    p.set("Parent", Object::Reference(pages));
    p.set("MediaBox", vec![Object::Integer(0), Object::Integer(0), Object::Integer(100), Object::Integer(100)]);
    p.set("Contents", Object::Reference(c));
    p.set("Resources", Object::Dictionary(res));
    let page = small.add_object(Object::Dictionary(p));
    let mut t = Dictionary::new();
    t.set("Type", "Pages");
    t.set("Count", 1);
    t.set("Kids", vec![Object::Reference(page)]);
    small.objects.insert(pages, Object::Dictionary(t));
    let mut cat = Dictionary::new();
    cat.set("Type", "Catalog");
    cat.set("Pages", Object::Reference(pages));
    let cat = small.add_object(Object::Dictionary(cat));
    small.trailer.set("Root", Object::Reference(cat));
    let mut bytes = Vec::new();
    small.save_to(&mut bytes).map_err(|e| bad(anyhow!("{e}")))?;
    let read = || -> anyhow::Result<image::DynamicImage> {
        use pdfium_render::prelude::*;
        let d = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(&bytes, None)?;
        let page = d.pages().get(0)?;
        let o = page.objects().iter().next().ok_or_else(|| anyhow!("no picture"))?;
        Ok(o.as_image_object().ok_or_else(|| anyhow!("no picture"))?.get_raw_image()?)
    };
    read().map_err(bad)
}

/// Which dots lie under a box: every dot that a box touches.
fn under(w: usize, h: usize, m: &Mat, spots: &[Rect]) -> Result<(Vec<bool>, Rect), String> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return Err("a picture without a size".into());
    }
    let back = |x: f64, y: f64| {
        let (x, y) = (x - m[4], y - m[5]);
        ((x * m[3] - y * m[2]) / det, (y * m[0] - x * m[1]) / det)
    };
    let mut v = vec![false; w * h];
    for b in spots {
        let c = [back(b[0], b[1]), back(b[2], b[1]), back(b[0], b[3]), back(b[2], b[3])];
        let (x0, x1) = c.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
        let (y0, y1) = c.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        let col = |x: f64| ((x * w as f64).floor().clamp(0.0, w as f64)) as usize;
        let row = |y: f64| (((1.0 - y) * h as f64).floor().clamp(0.0, h as f64)) as usize;
        for j in row(y1)..(row(y0) + 1).min(h) {
            for i in col(x0)..(col(x1) + 1).min(w) {
                let dot = bounds_of(m, i as f64 / w as f64, 1.0 - (j + 1) as f64 / h as f64, (i + 1) as f64 / w as f64, 1.0 - j as f64 / h as f64);
                if meets(&dot, std::slice::from_ref(b)) {
                    v[j * w + i] = true;
                }
            }
        }
    }
    let place = place(&v, w, h, m);
    Ok((v, place))
}

/// The part of the page that some dots take.
fn place(v: &[bool], w: usize, h: usize, m: &Mat) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (k, _) in v.iter().enumerate().filter(|(_, u)| **u) {
        let (x, y) = (k % w, k / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
    }
    if x1 > x0 {
        bounds_of(m, x0 as f64 / w as f64, 1.0 - y1 as f64 / h as f64, x1 as f64 / w as f64, 1.0 - y0 as f64 / h as f64)
    } else {
        [0.0; 4]
    }
}

/// The same dots with the whole of every piece that holds one of them, and `more` dots around.
fn whole_pieces(v: &[bool], w: usize, h: usize, piece: (usize, usize), more: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in (0..h).step_by(piece.1) {
        for x in (0..w).step_by(piece.0) {
            let (x1, y1) = ((x + piece.0).min(w), (y + piece.1).min(h));
            if (y..y1).any(|j| v[j * w + x..j * w + x1].contains(&true)) {
                let (x0, y0, x1, y1) = (x.saturating_sub(more), y.saturating_sub(more), (x1 + more).min(w), (y1 + more).min(h));
                (y0..y1).for_each(|j| out[j * w + x0..j * w + x1].fill(true));
            }
        }
    }
    out
}

/// Whether something is to be seen among some dots: more than one in two hundred is far from the middle one.
fn ink(g: &image::GrayImage, under: &[bool]) -> bool {
    let mut v: Vec<u8> = g.as_raw().iter().zip(under).filter(|(_, u)| **u).map(|(p, _)| *p).collect();
    if v.is_empty() {
        return false;
    }
    v.sort_unstable();
    let mid = v[v.len() / 2];
    v.iter().filter(|p| p.abs_diff(mid) > 40).count() * 200 > v.len()
}

fn packed(bits: impl Iterator<Item = bool>, w: usize, h: usize) -> Vec<u8> {
    let row = w.div_ceil(8);
    let mut out = vec![0u8; row * h];
    for (k, b) in bits.enumerate() {
        if b {
            out[(k / w) * row + (k % w) / 8] |= 0x80 >> (k % w % 8);
        }
    }
    out
}

fn fresh(w: usize, h: usize, bits: i64, data: Vec<u8>) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", "XObject");
    d.set("Subtype", "Image");
    d.set("Width", w as i64);
    d.set("Height", h as i64);
    d.set("BitsPerComponent", bits);
    Stream::new(d, data)
}

/// A picture of one bit that says where to paint: the dots under the box all get the same value.
fn stencil(doc: &mut Document, id: ObjectId, m: &Mat, spots: &[Rect], painted: bool) -> Result<ObjectId, String> {
    let g = dots(doc, id, true)?.to_luma8();
    let (w, h) = (g.width() as usize, g.height() as usize);
    let Ok(Object::Stream(s)) = doc.get_object(id) else { return Err("a picture that cannot be read".into()) };
    let turned =
        s.dict.get(b"Decode").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok()).and_then(|a| a.first()).and_then(num).is_some_and(|v| v > 0.5);
    let (u, _) = under(w, h, m, spots)?;
    // written the plain way: 0 paints, 1 leaves
    let mut new = fresh(w, h, 1, packed(g.as_raw().iter().zip(&u).map(|(p, u)| if *u { !painted } else { (*p > 127) != turned }), w, h));
    new.dict.set("ImageMask", true);
    let _ = new.compress();
    Ok(doc.add_object(Object::Stream(new)))
}

/// Takes the dots under the boxes out of a picture drawn with the matrix `m`. Nothing comes back when no box needs it.
/// Under a line that was laid out anew nothing may be seen in the picture: the dots there would tell where it stood.
pub fn cut(doc: &mut Document, id: ObjectId, m: &Mat, spots: &[Spot]) -> Result<Option<Changed>, String> {
    let Ok(Object::Stream(s)) = doc.get_object(id) else { return Err("a picture that cannot be read".into()) };
    let (d, data) = (s.dict.clone(), s.content.clone());
    let whole = bounds_of(m, 0.0, 0.0, 1.0, 1.0);
    let rects: Vec<Rect> = spots.iter().filter(|s| !s.over_text && meets(&whole, std::slice::from_ref(&s.rect))).map(|s| s.rect).collect();
    let lines: Vec<Rect> = spots.iter().filter(|s| s.over_text && meets(&whole, &s.covered)).map(|s| s.rect).collect();
    if super::planted("keep_dots") {
        return Ok(None);
    }
    let clear = |g: &image::GrayImage| -> Result<(), String> {
        for l in &lines {
            if ink(g, &under(g.width() as usize, g.height() as usize, m, &[*l])?.0) {
                return Err("a picture that shows something under a covered text".into());
            }
        }
        Ok(())
    };
    let alone = if rects.is_empty() { "a picture under a covered text that cannot be read" } else { "a picture under a box that cannot be read" };
    if flag(&d, b"ImageMask") {
        let g = dots(doc, id, true).map_err(|_| alone)?.to_luma8();
        clear(&g)?;
        if rects.is_empty() {
            return Ok(None);
        }
        let place = under(g.width() as usize, g.height() as usize, m, &rects)?.1;
        return Ok(Some(Changed { id: stencil(doc, id, m, &rects, false)?, place }));
    }
    if matches!(d.get(b"Mask").ok().and_then(|o| doc.dereference(o).ok()), Some((_, Object::Array(_)))) || d.has(b"SMaskInData") {
        return Err("a picture with a colour that is see-through".into());
    }
    let kind = photo(&d, &data);
    let packed_photo = kind.is_some();
    let piece = kind.as_ref().map_or((1, 1), |p| p.piece);
    // the colours of the picture as they are stored stay what they are: the same profile goes with them
    let mut space = None;
    let (mut rgb, u, all) = match kind.and_then(|p| p.values) {
        Some((w, h, mut v)) => {
            clear(&image::GrayImage::from_raw(w as u32, h as u32, v.as_chunks::<3>().0.iter().map(|c| c[0]).collect()).ok_or(alone)?)?;
            if rects.is_empty() {
                return Ok(None);
            }
            let (u, _) = under(w, h, m, &rects)?;
            let black = whole_pieces(&u, w, h, (8, 8), 0);
            // the colours of a piece are spread a little over its edge when they are stored smaller
            let grey = if piece == (8, 8) { black.clone() } else { whole_pieces(&u, w, h, piece, 2) };
            for (k, c) in v.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                if black[k] {
                    c.copy_from_slice(&[0, 128, 128]);
                } else if grey[k] {
                    (c[1], c[2]) = (128, 128);
                }
            }
            for c in v.as_chunks_mut::<3>().0 {
                let (y, b, r) = (c[0] as f32, c[1] as f32 - 128.0, c[2] as f32 - 128.0);
                for (o, x) in c.iter_mut().zip([y + 1.402 * r, y - 0.344136 * b - 0.714136 * r, y + 1.772 * b]) {
                    *o = x.round().clamp(0.0, 255.0) as u8;
                }
            }
            space = d.get(b"ColorSpace").ok().cloned();
            (image::RgbImage::from_raw(w as u32, h as u32, v).ok_or(alone)?, black, grey)
        }
        None => {
            let img = dots(doc, id, false).map_err(|_| alone)?;
            clear(&img.to_luma8())?;
            if rects.is_empty() {
                return Ok(None);
            }
            let rgb = img.to_rgb8();
            let (w, h) = (rgb.width() as usize, rgb.height() as usize);
            let (u, _) = under(w, h, m, &rects)?;
            let u = if packed_photo { whole_pieces(&u, w, h, piece, if piece == (8, 8) { 0 } else { 2 }) } else { u };
            (rgb, u.clone(), u)
        }
    };
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let place = place(&all, w, h, m);
    for (p, _) in rgb.pixels_mut().zip(&u).filter(|(_, u)| **u) {
        p.0 = [0, 0, 0];
    }
    // the plainest way to write what is left of it
    let plain = rgb.pixels().all(|p| p.0[0] == p.0[1] && p.0[1] == p.0[2]);
    let two = plain && rgb.pixels().all(|p| p.0[0] == 0 || p.0[0] == 255);
    let mut new = if two {
        fresh(w, h, 1, packed(rgb.pixels().map(|p| p.0[0] == 255), w, h))
    } else if packed_photo {
        let mut out = Vec::new();
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
        let img = image::DynamicImage::ImageRgb8(rgb);
        let done = if plain { img.to_luma8().write_with_encoder(enc) } else { img.to_rgb8().write_with_encoder(enc) };
        done.map_err(|_| "a picture that could not be written".to_string())?;
        let mut s = fresh(w, h, 8, out);
        s.dict.set("Filter", "DCTDecode");
        s.allows_compression = false;
        s
    } else if plain {
        fresh(w, h, 8, rgb.pixels().map(|p| p.0[0]).collect())
    } else {
        fresh(w, h, 8, rgb.into_raw())
    };
    match space.filter(|_| !plain) {
        Some(s) => new.dict.set("ColorSpace", s),
        None => new.dict.set("ColorSpace", if plain { "DeviceGray" } else { "DeviceRGB" }),
    }
    if flag(&d, b"Interpolate") {
        new.dict.set("Interpolate", true);
    }
    // what is see-through in the picture may have the shape of the covered thing too
    if let Some((Some(sm), Object::Stream(s))) = d.get(b"SMask").ok().and_then(|o| doc.dereference(o).ok()) {
        if s.dict.has(b"Matte") {
            return Err("a picture mixed with its background".into());
        }
        let mut g = dots(doc, sm, false)?.to_luma8();
        let (w, h) = (g.width() as usize, g.height() as usize);
        let (u, _) = under(w, h, m, &rects)?;
        for (p, _) in g.pixels_mut().zip(&u).filter(|(_, u)| **u) {
            p.0 = [255];
        }
        let mut s = fresh(w, h, 8, g.into_raw());
        s.dict.set("ColorSpace", "DeviceGray");
        let _ = s.compress();
        let sid = doc.add_object(Object::Stream(s));
        new.dict.set("SMask", Object::Reference(sid));
    } else if let Some((Some(mid), Object::Stream(_))) = d.get(b"Mask").ok().and_then(|o| doc.dereference(o).ok()) {
        let sid = stencil(doc, mid, m, &rects, true)?;
        new.dict.set("Mask", Object::Reference(sid));
    }
    let _ = new.compress();
    Ok(Some(Changed { id: doc.add_object(Object::Stream(new)), place }))
}

/// A JPEG picture without what it carries besides the picture (the place and time of a photo, a small version of it,
/// texts). None when it is not a JPEG or cannot be read as one.
pub fn plain_jpeg(s: &Stream) -> Option<Vec<u8>> {
    (filters(&s.dict) == [b"DCTDecode".to_vec()])
        .then(|| crate::clean::pic::clean_jpeg(&s.content, &crate::clean::Options { remove_credentials: true, ..Default::default() }).ok())
        .flatten()
}
