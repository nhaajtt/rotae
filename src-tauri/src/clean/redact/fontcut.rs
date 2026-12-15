//! Fonts after the cut. An embedded font may hold the outline of a letter that only the covered text used, and its
//! list of widths, its table to Unicode and its sets of used letters name that letter too. After the redaction every
//! font that a covered letter used is cut down to the codes that some text of the document still shows.
//!
//! What can be cut: a composite font with two-byte codes and TrueType or CFF outlines (word processors, print
//! drivers, Typst, LuaTeX), a simple TrueType font whose codes are glyph numbers (LibreOffice), and fonts that are not
//! embedded (only their lists are cut). Everything else that a covered letter used (Type 1, simple fonts with a CFF
//! program or an encoding of their own, Type 3, fonts that something other than the pages' own resources uses, fonts
//! shown inside a form) cannot be cut: the pages that used it become pictures.

use super::content::{decode, num};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet};

/// What the text of a document still shows.
#[derive(Default)]
pub struct Usage {
    /// The codes shown with each font object, over every page, form and annotation appearance.
    pub codes: BTreeMap<ObjectId, BTreeSet<u32>>,
    /// The codes of each font in the order in which they first appear (pages in order, text in order).
    pub order: BTreeMap<ObjectId, Vec<u32>>,
    /// Fonts that text inside a form or an annotation appearance uses.
    pub in_form: BTreeSet<ObjectId>,
    /// In how many different lists of fonts (of pages and forms that were read) each font object stands.
    homes: BTreeMap<ObjectId, usize>,
    seen: BTreeSet<usize>,
    forms: BTreeSet<ObjectId>,
    /// Something could not be read: no font can be cut.
    pub unknown: bool,
}

fn name_of(o: &Object) -> &[u8] {
    o.as_name().unwrap_or(b"")
}

fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    doc.dereference(o).ok().and_then(|(_, o)| o.as_dict().ok())
}

impl Usage {
    fn font_list(&mut self, doc: &Document, res: Option<&Dictionary>) {
        let Some(fd) = res.and_then(|r| r.get(b"Font").ok()).and_then(|o| dict_of(doc, o)) else { return };
        if !self.seen.insert(fd as *const Dictionary as usize) {
            return;
        }
        for (_, v) in fd.iter() {
            if let Object::Reference(id) = v {
                *self.homes.entry(*id).or_insert(0) += 1;
            }
        }
    }

    fn ops(&mut self, doc: &Document, ops: &[Operation], res: Option<&Dictionary>, depth: usize) {
        self.font_list(doc, res);
        let mut stack: Vec<Option<ObjectId>> = vec![None];
        for op in ops {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap_or(&None)),
                "Q" => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                "Tf" => {
                    let id = op.operands.first().and_then(|n| res.and_then(|r| r.get(b"Font").ok()).and_then(|o| dict_of(doc, o)).and_then(|fd| fd.get(name_of(n)).ok()));
                    if let Some(s) = stack.last_mut() {
                        *s = match id {
                            Some(Object::Reference(r)) => Some(*r),
                            _ => None,
                        };
                    }
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let Some(Some(f)) = stack.last().copied() else { continue };
                    let two = doc.get_dictionary(f).ok().and_then(|d| d.get(b"Subtype").ok()).map(|o| name_of(o) == b"Type0").unwrap_or(false);
                    let mut strings: Vec<&[u8]> = Vec::new();
                    for o in &op.operands {
                        match o {
                            Object::String(s, _) => strings.push(s),
                            Object::Array(a) => strings.extend(a.iter().filter_map(|x| if let Object::String(s, _) = x { Some(s.as_slice()) } else { None })),
                            _ => {}
                        }
                    }
                    if depth > 0 {
                        self.in_form.insert(f);
                    }
                    let set = self.codes.entry(f).or_default();
                    let order = self.order.entry(f).or_default();
                    for s in strings {
                        let list: Vec<u32> =
                            if two { s.chunks(2).map(|c| c.iter().fold(0u32, |a, b| (a << 8) | *b as u32)).collect() } else { s.iter().map(|b| *b as u32).collect() };
                        for c in list {
                            if set.insert(c) {
                                order.push(c);
                            }
                        }
                    }
                }
                "Do" => {
                    let x = op.operands.first().and_then(|n| res.and_then(|r| r.get(b"XObject").ok()).and_then(|o| dict_of(doc, o)).and_then(|d| d.get(name_of(n)).ok()));
                    if let Some(o) = x {
                        let id = if let Object::Reference(r) = o { Some(*r) } else { None };
                        if let Ok((_, Object::Stream(s))) = doc.dereference(o) {
                            self.form(doc, s, id, res, depth);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn form(&mut self, doc: &Document, s: &Stream, id: Option<ObjectId>, parent: Option<&Dictionary>, depth: usize) {
        if s.dict.get(b"Subtype").ok().map(name_of) != Some(b"Form") {
            return;
        }
        if depth > 8 || id.is_some_and(|i| !self.forms.insert(i)) {
            if depth > 8 {
                self.unknown = true;
            }
            return;
        }
        let Ok(bytes) = s.decompressed_content_with_limit(64 << 20) else {
            self.unknown = true;
            return;
        };
        let Ok(c) = Content::decode(&bytes) else {
            self.unknown = true;
            return;
        };
        let res = s.dict.get(b"Resources").ok().and_then(|o| dict_of(doc, o)).or(parent);
        self.ops(doc, &c.operations, res, depth + 1);
    }
}

/// Reads every page, form and annotation appearance of the document.
pub fn usage(doc: &Document) -> Usage {
    let mut u = Usage::default();
    for (_, pid) in doc.get_pages() {
        let ops = match decode(doc, pid) {
            Ok(o) => o,
            Err(_) => {
                u.unknown = true;
                continue;
            }
        };
        let res = match doc.get_page_resources(pid) {
            Ok((Some(r), _)) => Some(r),
            Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()),
            Err(_) => None,
        };
        u.ops(doc, &ops, res, 0);
        let annots = doc.get_dictionary(pid).ok().and_then(|p| p.get(b"Annots").ok()).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
        for a in annots.into_iter().flatten() {
            let Some(ad) = dict_of(doc, a) else { continue };
            let Some(n) = ad.get(b"AP").ok().and_then(|o| dict_of(doc, o)).and_then(|ap| ap.get(b"N").ok()) else { continue };
            let list: Vec<&Object> = match doc.dereference(n) {
                Ok((_, Object::Dictionary(d))) => d.iter().map(|(_, v)| v).collect(),
                _ => vec![n],
            };
            for o in list {
                let id = if let Object::Reference(r) = o { Some(*r) } else { None };
                if let Ok((_, Object::Stream(s))) = doc.dereference(o) {
                    u.form(doc, s, id, None, 0);
                }
            }
        }
    }
    u
}

fn count_refs(o: &Object, id: ObjectId) -> usize {
    match o {
        Object::Reference(r) => usize::from(*r == id),
        Object::Array(a) => a.iter().map(|x| count_refs(x, id)).sum(),
        Object::Dictionary(d) => d.iter().map(|(_, v)| count_refs(v, id)).sum(),
        Object::Stream(s) => s.dict.iter().map(|(_, v)| count_refs(v, id)).sum(),
        _ => 0,
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn sum32(b: &[u8]) -> u32 {
    b.chunks(4).fold(0u32, |a, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        a.wrapping_add(u32::from_be_bytes(w))
    })
}

/// The glyph numbers that a composite glyph is made of, with the place in its data where each number stands.
fn components(d: &[u8]) -> Option<Vec<(usize, usize)>> {
    if (be16(d, 0)? as i16) >= 0 {
        return Some(Vec::new());
    }
    let mut v = Vec::new();
    let mut p = 10;
    loop {
        let (flags, part) = (be16(d, p)?, be16(d, p + 2)? as usize);
        v.push((p + 2, part));
        p += 4 + if flags & 1 != 0 { 4 } else { 2 };
        p += if flags & 0x8 != 0 {
            2
        } else if flags & 0x40 != 0 {
            4
        } else if flags & 0x80 != 0 {
            8
        } else {
            0
        };
        if flags & 0x20 == 0 {
            return Some(v);
        }
    }
}

/// A table of a font program.
pub(super) fn sfnt_table<'a>(data: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let n = be16(data, 4)? as usize;
    for i in 0..n {
        let r = 12 + i * 16;
        if data.get(r..r + 4)? == tag {
            let (off, len) = (be32(data, r + 8)? as usize, be32(data, r + 12)? as usize);
            return data.get(off..off.checked_add(len)?);
        }
    }
    None
}

/// A TrueType font cut down to the glyphs in `keep` (and what they are made of): the other outlines and advances
/// are empty. Without `renumber` the glyph numbers stay and the font ends at the last glyph that stays; with it the
/// glyphs of `renumber` (old numbers) become 1, 2, 3 in that order and the parts of composite glyphs follow; for a
/// `simple` font a table maps every code to the glyph of the same number (its codes are glyph numbers).
/// Every number that the program holds about the whole set of its glyphs is counted again over the glyphs that
/// stay. The tables that name letters (post, name, OS/2) are left out.
pub fn cut_sfnt(data: &[u8], keep: &BTreeSet<u16>, renumber: Option<&[u16]>, simple: bool) -> Result<Vec<u8>, String> {
    let bad = || "a font program that cannot be read".to_string();
    match data.get(..4) {
        Some([0, 1, 0, 0]) | Some(b"true") => {}
        _ => return Err("an embedded font that is not plain TrueType".into()),
    }
    let n = be16(data, 4).ok_or_else(bad)? as usize;
    let mut tables: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
    for i in 0..n {
        let r = 12 + i * 16;
        let tag: [u8; 4] = data.get(r..r + 4).ok_or_else(bad)?.try_into().map_err(|_| bad())?;
        let (off, len) = (be32(data, r + 8).ok_or_else(bad)? as usize, be32(data, r + 12).ok_or_else(bad)? as usize);
        tables.insert(tag, data.get(off..off.checked_add(len).ok_or_else(bad)?).ok_or_else(bad)?);
    }
    if tables.contains_key(b"CFF ") || tables.contains_key(b"CFF2") {
        return Err("an embedded font with outlines of another kind than TrueType".into());
    }
    let get = |t: &[u8; 4]| tables.get(t).copied().ok_or_else(bad);
    let (head, maxp, hhea, hmtx, loca, glyf) = (get(b"head")?, get(b"maxp")?, get(b"hhea")?, get(b"hmtx")?, get(b"loca")?, get(b"glyf")?);
    let glyphs = be16(maxp, 4).ok_or_else(bad)? as usize;
    let long = be16(head, 50).ok_or_else(bad)? == 1;
    let off = |g: usize| -> Option<usize> {
        if long {
            be32(loca, g * 4).map(|v| v as usize)
        } else {
            be16(loca, g * 2).map(|v| v as usize * 2)
        }
    };
    let offs = |g: usize| -> Option<(usize, usize)> { Some((off(g)?, off(g + 1)?)) };
    let parts_of = |g: usize| -> Result<Vec<(usize, usize)>, String> {
        let (a, b) = offs(g).ok_or_else(bad)?;
        if b <= a {
            return Ok(Vec::new());
        }
        components(glyf.get(a..b).ok_or_else(bad)?).ok_or_else(bad)
    };
    // the glyph at each new number, counting the glyphs that stay and the parts that composite glyphs are made of
    let mut slots: Vec<Option<usize>> = Vec::new();
    match renumber {
        None => {
            let mut all: BTreeSet<usize> = keep.iter().map(|g| *g as usize).filter(|g| *g < glyphs).collect();
            all.insert(0);
            let mut todo: Vec<usize> = all.iter().copied().collect();
            while let Some(g) = todo.pop() {
                for (_, part) in parts_of(g)? {
                    if part < glyphs && all.insert(part) {
                        todo.push(part);
                    }
                }
            }
            let g_end = all.iter().next_back().copied().unwrap_or(0) + 1;
            slots = (0..g_end).map(|g| all.contains(&g).then_some(g)).collect();
        }
        Some(order) => {
            slots.push(Some(0));
            slots.extend(order.iter().map(|g| Some(*g as usize)).filter(|g| g.is_some_and(|g| g < glyphs && g != 0)));
            let mut i = 1;
            while i < slots.len() {
                for (_, part) in parts_of(slots[i].unwrap_or(0))? {
                    if part < glyphs && !slots.contains(&Some(part)) {
                        slots.push(Some(part));
                    }
                }
                i += 1;
            }
            if simple && slots.len() > 256 {
                return Err("more letters than a simple font can number".into());
            }
        }
    }
    let new_of: BTreeMap<usize, usize> = slots.iter().enumerate().filter_map(|(n, o)| o.map(|g| (g, n))).collect();
    let g_end = slots.len();
    let metrics = be16(hhea, 34).ok_or_else(bad)? as usize;
    let metric = |g: usize| -> Option<(u16, i16)> {
        if g < metrics {
            Some((be16(hmtx, g * 4)?, be16(hmtx, g * 4 + 2)? as i16))
        } else {
            Some((be16(hmtx, metrics.checked_sub(1)? * 4)?, be16(hmtx, metrics * 4 + (g - metrics) * 2)? as i16))
        }
    };
    // points, contours, components and depth of a glyph, and the length of its instructions
    fn stat(glyf: &[u8], offs: &dyn Fn(usize) -> Option<(usize, usize)>, g: usize, depth: usize) -> Option<(usize, usize, usize, usize, usize)> {
        if depth > 8 {
            return None;
        }
        let (a, b) = offs(g)?;
        if b <= a {
            return Some((0, 0, 0, 0, 0));
        }
        let d = glyf.get(a..b)?;
        let nc = be16(d, 0)? as i16;
        if nc >= 0 {
            let nc = nc as usize;
            let pts = if nc == 0 { 0 } else { be16(d, 10 + 2 * (nc - 1))? as usize + 1 };
            let ins = be16(d, 10 + 2 * nc)? as usize;
            return Some((pts, nc, 0, 0, ins));
        }
        let (mut pts, mut cons, mut dep, mut ins) = (0, 0, 0, 0);
        let parts = components(d)?;
        for (_, part) in &parts {
            let (pp, pc, _, pd, _) = stat(glyf, offs, *part, depth + 1)?;
            pts += pp;
            cons += pc;
            dep = dep.max(pd + 1);
        }
        // flags of the last component tell whether instructions follow
        let mut p = 10;
        loop {
            let flags = be16(d, p)?;
            p += 4 + if flags & 1 != 0 { 4 } else { 2 };
            p += if flags & 0x8 != 0 {
                2
            } else if flags & 0x40 != 0 {
                4
            } else if flags & 0x80 != 0 {
                8
            } else {
                0
            };
            if flags & 0x20 == 0 {
                if flags & 0x100 != 0 {
                    ins = be16(d, p).unwrap_or(0) as usize;
                }
                break;
            }
        }
        Some((pts, cons, parts.len(), dep, ins))
    }
    let mut new_glyf: Vec<u8> = Vec::new();
    let mut new_loca: Vec<u8> = Vec::new();
    let mut new_hmtx: Vec<u8> = Vec::new();
    // maxPoints, maxContours, maxCompositePoints, maxCompositeContours, maxSizeOfInstructions, maxComponentElements, maxComponentDepth
    let mut mx = [0usize; 7];
    // box of the glyphs, widest advance, smallest left and right bearings, widest extent
    let (mut bx0, mut by0, mut bx1, mut by1) = (i16::MAX, i16::MAX, i16::MIN, i16::MIN);
    let (mut adv_max, mut lsb_min, mut rsb_min, mut ext_max) = (0u16, i16::MAX, i16::MAX, i16::MIN);
    for slot in &slots {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let Some(g) = *slot else {
            new_hmtx.extend([0, 0, 0, 0]);
            continue;
        };
        let (adv, lsb) = metric(g).ok_or_else(bad)?;
        new_hmtx.extend(adv.to_be_bytes());
        new_hmtx.extend(lsb.to_be_bytes());
        adv_max = adv_max.max(adv);
        lsb_min = lsb_min.min(lsb);
        let (a, b) = (off(g).ok_or_else(bad)?, off(g + 1).ok_or_else(bad)?);
        let mut width = 0i32;
        if b > a {
            let mut d = glyf.get(a..b).ok_or_else(bad)?.to_vec();
            let h: Vec<i16> = (1..5).map(|k| be16(&d, k * 2).map(|v| v as i16)).collect::<Option<_>>().ok_or_else(bad)?;
            bx0 = bx0.min(h[0]);
            by0 = by0.min(h[1]);
            bx1 = bx1.max(h[2]);
            by1 = by1.max(h[3]);
            width = h[2] as i32 - h[0] as i32;
            let (pts, cons, comps, dep, ins) = stat(glyf, &offs, g, 0).ok_or_else(bad)?;
            if (be16(&d, 0).ok_or_else(bad)? as i16) < 0 {
                mx[2] = mx[2].max(pts);
                mx[3] = mx[3].max(cons);
                mx[5] = mx[5].max(comps);
                mx[6] = mx[6].max(dep);
                for (at, part) in components(&d).ok_or_else(bad)? {
                    let np = *new_of.get(&part).ok_or_else(bad)?;
                    d[at..at + 2].copy_from_slice(&(np as u16).to_be_bytes());
                }
            } else {
                mx[0] = mx[0].max(pts);
                mx[1] = mx[1].max(cons);
            }
            mx[4] = mx[4].max(ins);
            new_glyf.extend_from_slice(&d);
            while !new_glyf.len().is_multiple_of(4) {
                new_glyf.push(0);
            }
        }
        let extent = lsb as i32 + width;
        ext_max = ext_max.max(extent.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
        rsb_min = rsb_min.min((adv as i32 - extent).clamp(i16::MIN as i32, i16::MAX as i32) as i16);
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());
    let none = bx0 > bx1;
    let mut new_head = head.to_vec();
    new_head.get_mut(50..52).ok_or_else(bad)?.copy_from_slice(&1u16.to_be_bytes());
    new_head.get_mut(8..12).ok_or_else(bad)?.copy_from_slice(&0u32.to_be_bytes());
    for (k, v) in [bx0, by0, bx1, by1].iter().enumerate() {
        new_head.get_mut(36 + k * 2..38 + k * 2).ok_or_else(bad)?.copy_from_slice(&(if none { 0 } else { *v }).to_be_bytes());
    }
    let mut new_hhea = hhea.to_vec();
    let hh = [adv_max as i32, if none { 0 } else { lsb_min as i32 }, if none { 0 } else { rsb_min as i32 }, if none { 0 } else { ext_max as i32 }];
    for (k, v) in hh.iter().enumerate() {
        new_hhea.get_mut(10 + k * 2..12 + k * 2).ok_or_else(bad)?.copy_from_slice(&(*v as i16).to_be_bytes());
    }
    new_hhea.get_mut(34..36).ok_or_else(bad)?.copy_from_slice(&(g_end as u16).to_be_bytes());
    let mut new_maxp = maxp.to_vec();
    new_maxp.get_mut(4..6).ok_or_else(bad)?.copy_from_slice(&(g_end as u16).to_be_bytes());
    if new_maxp.len() >= 32 {
        for (k, at) in [6usize, 8, 10, 12, 26, 28, 30].iter().enumerate() {
            new_maxp[*at..*at + 2].copy_from_slice(&(mx[k].min(65535) as u16).to_be_bytes());
        }
    }
    let mut out_tables: Vec<([u8; 4], Vec<u8>)> =
        vec![(*b"glyf", new_glyf), (*b"head", new_head), (*b"hhea", new_hhea), (*b"hmtx", new_hmtx), (*b"loca", new_loca), (*b"maxp", new_maxp)];
    if simple && renumber.is_some() {
        // codes are glyph numbers: the table of the font maps each code of the simple font to the glyph of that number
        let mut cmap = vec![0u8, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 12, 0, 0, 1, 6, 0, 0];
        cmap.extend((0..256usize).map(|c| if c < g_end { c as u8 } else { 0 }));
        out_tables.push((*b"cmap", cmap));
    }
    for t in [b"cvt ", b"fpgm", b"prep"] {
        if let Some(d) = tables.get(t) {
            out_tables.push((*t, d.to_vec()));
        }
    }
    out_tables.sort_by_key(|t| t.0);
    let cnt = out_tables.len();
    let sel = (usize::BITS - 1 - cnt.leading_zeros()) as usize;
    let range = 16usize << sel;
    let mut out = vec![0, 1, 0, 0];
    out.extend((cnt as u16).to_be_bytes());
    out.extend((range as u16).to_be_bytes());
    out.extend((sel as u16).to_be_bytes());
    out.extend(((cnt * 16 - range) as u16).to_be_bytes());
    let mut at = 12 + cnt * 16;
    let mut body: Vec<u8> = Vec::new();
    let mut head_at = 0;
    for (tag, d) in &out_tables {
        out.extend(tag);
        out.extend(sum32(d).to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((d.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_at = at;
        }
        body.extend(d);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
        at = 12 + cnt * 16 + body.len();
    }
    out.extend(body);
    let adj = 0xB1B0AFBAu32.wrapping_sub(sum32(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adj.to_be_bytes());
    Ok(out)
}

fn plain(doc: &Document, id: ObjectId) -> Result<Vec<u8>, String> {
    match doc.get_object(id) {
        Ok(Object::Stream(s)) => s.decompressed_content_with_limit(64 << 20).map_err(|_| "a stream of the font that cannot be unpacked".to_string()),
        _ => Err("a stream of the font that cannot be read".into()),
    }
}

fn put_stream(doc: &mut Document, id: ObjectId, bytes: Vec<u8>, len1: Option<usize>) -> Result<(), String> {
    let Ok(Object::Stream(s)) = doc.get_object_mut(id) else { return Err("a stream of the font that cannot be changed".into()) };
    s.dict.remove(b"Filter");
    s.dict.remove(b"DecodeParms");
    if let Some(l) = len1 {
        s.dict.set("Length1", l as i64);
    }
    s.set_plain_content(bytes);
    let _ = s.compress();
    Ok(())
}

fn reference(d: &Dictionary, k: &[u8]) -> Option<ObjectId> {
    match d.get(k).ok() {
        Some(Object::Reference(r)) => Some(*r),
        _ => None,
    }
}

/// The table to Unicode, with only the codes that are still shown.
pub(super) fn parse_to_unicode(text: &str) -> Result<(BTreeMap<u32, String>, usize), String> {
    let bad = || "a table to Unicode that cannot be read".to_string();
    let mut map: BTreeMap<u32, String> = BTreeMap::new();
    let mut digits = 4usize;
    let hex = |t: &str| -> Option<(u32, usize)> { t.strip_prefix('<').and_then(|t| t.strip_suffix('>')).and_then(|h| u32::from_str_radix(h, 16).ok().map(|v| (v, h.len()))) };
    let toks: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            "beginbfchar" => {
                i += 1;
                while i + 1 < toks.len() && toks[i] != "endbfchar" {
                    let (c, d) = hex(toks[i]).ok_or_else(bad)?;
                    digits = d;
                    map.insert(c, toks[i + 1].to_string());
                    i += 2;
                }
            }
            "beginbfrange" => {
                i += 1;
                while i + 2 < toks.len() && toks[i] != "endbfrange" {
                    let ((lo, d), (hi, _)) = (hex(toks[i]).ok_or_else(bad)?, hex(toks[i + 1]).ok_or_else(bad)?);
                    digits = d;
                    if toks[i + 2].starts_with('[') || hi < lo || hi - lo > 70000 {
                        return Err(bad());
                    }
                    let (base, dd) = hex(toks[i + 2]).ok_or_else(bad)?;
                    for k in 0..=(hi - lo) {
                        map.insert(lo + k, format!("<{:0w$X}>", base + k, w = dd));
                    }
                    i += 3;
                }
            }
            _ => i += 1,
        }
    }
    Ok((map, digits))
}

fn write_to_unicode(map: &BTreeMap<u32, String>, digits: usize) -> String {
    let mut out = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    out += &format!("1 begincodespacerange\n<{}> <{}>\nendcodespacerange\n", "0".repeat(digits), "F".repeat(digits));
    let kept: Vec<(&u32, &String)> = map.iter().collect();
    for chunk in kept.chunks(100) {
        out += &format!("{} beginbfchar\n", chunk.len());
        for (c, d) in chunk {
            out += &format!("<{:0w$X}> {}\n", c, d, w = digits);
        }
        out += "endbfchar\n";
    }
    out += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
    out
}

fn cut_to_unicode(text: &str, used: &BTreeSet<u32>) -> Result<String, String> {
    let (map, digits) = parse_to_unicode(text)?;
    let kept: BTreeMap<u32, String> = map.into_iter().filter(|(c, _)| used.contains(c)).collect();
    Ok(write_to_unicode(&kept, digits))
}

/// A simple TrueType font whose codes are numbered by the glyphs (what LibreOffice writes: code 1 is the first letter
/// that appears in the document, and so on). The numbers would tell how many letters the covered text brought and where
/// a letter came back: every code is given anew in the order of what is still visible in the whole document, with
/// new widths, table to Unicode and font program.
fn cut_numbered(doc: &mut Document, f: ObjectId, fd: &Dictionary, desc: Option<&Dictionary>, u: &Usage) -> Result<(), String> {
    if u.in_form.contains(&f) {
        return Err("a font with codes in order of use, shown inside a form".into());
    }
    if fd.has(b"Encoding") {
        return Err("a simple embedded font with an encoding of its own".into());
    }
    let ff = desc.and_then(|d| reference(d, b"FontFile2")).ok_or("a font program that is not a separate object")?;
    let data = plain(doc, ff)?;
    let order: Vec<u32> = u.order.get(&f).cloned().unwrap_or_default();
    // the table of the font must map every code to the glyph of the same number
    let cmap = sfnt_table(&data, b"cmap").ok_or("a font program without its table of codes")?;
    let sub = (0..be16(cmap, 2).unwrap_or(0) as usize)
        .find_map(|i| (be16(cmap, 4 + i * 8)? == 1 && be16(cmap, 6 + i * 8)? == 0).then(|| be32(cmap, 8 + i * 8)).flatten())
        .ok_or("a font program whose codes are not glyph numbers")? as usize;
    if be16(cmap, sub) != Some(0) {
        return Err("a font program whose codes are not glyph numbers".into());
    }
    let gid = |c: u32| -> Option<u16> { cmap.get(sub + 6 + c as usize).map(|b| *b as u16) };
    if order.iter().any(|c| *c > 255 || gid(*c) != Some(*c as u16)) {
        return Err("a font program whose codes are not glyph numbers".into());
    }
    if order.contains(&0) {
        return Err("a font that shows its glyph number 0".into());
    }
    // old code -> new code
    let new_of: BTreeMap<u32, u32> = order.iter().enumerate().map(|(i, c)| (*c, i as u32 + 1)).collect();
    // widths
    let first = fd.get(b"FirstChar").ok().and_then(num).unwrap_or(0.0) as u32;
    let widths: Vec<Object> = match fd.get(b"Widths").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
        Some(Object::Array(w)) => w.clone(),
        _ => return Err("a list of widths that cannot be read".into()),
    };
    let old_w = |c: u32| -> Option<Object> { c.checked_sub(first).and_then(|k| widths.get(k as usize)).and_then(|o| doc.dereference(o).ok().map(|(_, o)| o.clone())) };
    let mut new_w = vec![old_w(0).unwrap_or(Object::Integer(0))];
    for c in &order {
        new_w.push(old_w(*c).ok_or("a letter whose width is not known")?);
    }
    // table to Unicode
    let tu = reference(fd, b"ToUnicode");
    let new_tu = match tu {
        Some(t) => {
            let text = String::from_utf8(plain(doc, t)?).map_err(|_| "a table to Unicode that cannot be read".to_string())?;
            let (map, digits) = parse_to_unicode(&text)?;
            let renumbered: BTreeMap<u32, String> = map.into_iter().filter_map(|(c, v)| new_of.get(&c).map(|n| (*n, v))).collect();
            Some((t, write_to_unicode(&renumbered, digits)))
        }
        None => None,
    };
    let keep: BTreeSet<u16> = order.iter().map(|c| *c as u16).collect();
    let order16: Vec<u16> = order.iter().map(|c| *c as u16).collect();
    let cutd = cut_sfnt(&data, &keep, Some(&order16), true)?;
    let bbox = sfnt_box(&cutd);
    let n = cutd.len();
    put_stream(doc, ff, cutd, Some(n))?;
    if let Some((t, text)) = new_tu {
        put_stream(doc, t, text.into_bytes(), None)?;
    }
    let fm = doc.get_dictionary_mut(f).map_err(|_| "a font that cannot be changed".to_string())?;
    fm.set("FirstChar", Object::Integer(0));
    fm.set("LastChar", Object::Integer(order.len() as i64));
    fm.set("Widths", Object::Array(new_w));
    if let Some(r) = fd.get(b"FontDescriptor").ok().and_then(|o| o.as_reference().ok()) {
        set_box(doc, r, bbox);
    }
    recode(doc, f, &new_of, false)
}

/// Writes every string that a page shows with font `f` with new codes (of two bytes when `two`).
fn recode(doc: &mut Document, f: ObjectId, map: &BTreeMap<u32, u32>, two: bool) -> Result<(), String> {
    for (_, pid) in doc.get_pages() {
        let ops = decode(doc, pid).map_err(|_| "a page whose text cannot be read".to_string())?;
        let res = match doc.get_page_resources(pid) {
            Ok((Some(r), _)) => Some(r.clone()),
            Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()).cloned(),
            Err(_) => None,
        };
        let mut stack: Vec<bool> = vec![false];
        let mut changed = false;
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        for mut op in ops {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap_or(&false)),
                "Q" => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                "Tf" => {
                    let id = op.operands.first().and_then(|n| res.as_ref().and_then(|r| r.get(b"Font").ok()).and_then(|o| dict_of(doc, o)).and_then(|fd| fd.get(name_of(n)).ok()));
                    if let Some(s) = stack.last_mut() {
                        *s = matches!(id, Some(Object::Reference(r)) if *r == f);
                    }
                }
                "Tj" | "TJ" | "'" | "\"" if stack.last().copied().unwrap_or(false) => {
                    let mut fix = |o: &mut Object| -> Result<(), String> {
                        if let Object::String(b, _) = o {
                            if two {
                                if b.len() % 2 != 0 {
                                    return Err("a string of a composite font with half a code".into());
                                }
                                for c in b.chunks_mut(2) {
                                    let n = *map.get(&(((c[0] as u32) << 8) | c[1] as u32)).ok_or("a letter that no text shows")?;
                                    c.copy_from_slice(&(n as u16).to_be_bytes());
                                }
                            } else {
                                for c in b.iter_mut() {
                                    *c = *map.get(&(*c as u32)).ok_or("a letter that no text shows")? as u8;
                                }
                            }
                        }
                        Ok(())
                    };
                    for o in op.operands.iter_mut() {
                        match o {
                            Object::Array(a) => a.iter_mut().try_for_each(&mut fix)?,
                            o => fix(o)?,
                        }
                    }
                    changed = true;
                }
                _ => {}
            }
            out.push(op);
        }
        if changed {
            let bytes = lopdf::content::Content { operations: out }.encode().map_err(|_| "the page text could not be written".to_string())?;
            let mut st = Stream::new(Dictionary::new(), bytes);
            let _ = st.compress();
            let id = doc.add_object(Object::Stream(st));
            doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).map_err(|_| "the page cannot be changed".to_string())?.set("Contents", Object::Reference(id));
        }
    }
    Ok(())
}

/// The letter of each glyph, read backwards from the Unicode table of codes of a TrueType or OpenType program
/// (formats 4 and 12; the smallest letter when a glyph has several).
fn letters_of_glyphs(data: &[u8]) -> Option<BTreeMap<u16, u32>> {
    let cmap = sfnt_table(data, b"cmap")?;
    let n = be16(cmap, 2)? as usize;
    let mut best: Option<(u16, usize)> = None;
    for i in 0..n {
        let (pl, enc, off) = (be16(cmap, 4 + i * 8)?, be16(cmap, 6 + i * 8)?, be32(cmap, 8 + i * 8)? as usize);
        let fmt = be16(cmap, off)?;
        let unicode = (pl == 3 && (enc == 1 || enc == 10)) || pl == 0;
        if unicode && (fmt == 4 || fmt == 12) && best.is_none_or(|(f, _)| f < fmt) {
            best = Some((fmt, off));
        }
    }
    let (fmt, off) = best?;
    let t = cmap.get(off..)?;
    let mut out: BTreeMap<u16, u32> = BTreeMap::new();
    let mut put = |g: u16, u: u32| {
        if g != 0 {
            let e = out.entry(g).or_insert(u);
            *e = (*e).min(u);
        }
    };
    if fmt == 4 {
        let segs = be16(t, 6)? as usize / 2;
        for s in 0..segs {
            let end = be16(t, 14 + s * 2)? as u32;
            let start = be16(t, 16 + segs * 2 + s * 2)? as u32;
            let delta = be16(t, 16 + segs * 4 + s * 2)?;
            let ro_at = 16 + segs * 6 + s * 2;
            let ro = be16(t, ro_at)? as usize;
            if start > end || end - start > 0x10000 {
                return None;
            }
            for c in start..=end.min(0xFFFE) {
                let g = if ro == 0 {
                    (c as u16).wrapping_add(delta)
                } else {
                    let raw = be16(t, ro_at + ro + (c - start) as usize * 2)?;
                    if raw == 0 {
                        0
                    } else {
                        raw.wrapping_add(delta)
                    }
                };
                put(g, c);
            }
        }
    } else {
        let groups = be32(t, 12)? as usize;
        for k in 0..groups.min(1 << 16) {
            let (a, z, g0) = (be32(t, 16 + k * 12)?, be32(t, 20 + k * 12)?, be32(t, 24 + k * 12)?);
            if z < a || z - a > 0x10000 || a > 0x10FFFF {
                return None;
            }
            for c in a..=z.min(0x10FFFF) {
                put(u16::try_from(g0 + (c - a)).ok()?, c);
            }
        }
    }
    Some(out)
}

/// A letter as a destination of a table to Unicode (two units for one outside the first plane).
fn utf16_hex(u: u32) -> Option<String> {
    let c = char::from_u32(u)?;
    let mut b = [0u16; 2];
    Some(format!("<{}>", c.encode_utf16(&mut b).iter().map(|x| format!("{x:04X}")).collect::<String>()))
}

/// The box of all glyphs of a TrueType program, in thousandths of its size.
fn sfnt_box(data: &[u8]) -> Option<[f64; 4]> {
    let head = sfnt_table(data, b"head")?;
    let upem = be16(head, 18)? as f64;
    if upem <= 0.0 {
        return None;
    }
    let v: Vec<f64> = (0..4).map(|k| be16(head, 36 + k * 2).map(|x| (x as i16) as f64 * 1000.0 / upem)).collect::<Option<_>>()?;
    Some([v[0], v[1], v[2], v[3]].map(|x| (x * 1000.0).round() / 1000.0))
}

/// The description of a cut font: its box is that of the glyphs that stay (makers often write the box of the letters
/// they embedded), and the widest and average width, which can be counted the same way, go.
fn set_box(doc: &mut Document, desc: ObjectId, bbox: Option<[f64; 4]>) {
    if let Ok(d) = doc.get_dictionary_mut(desc) {
        if let Some(b) = bbox.filter(|_| !super::planted("keep_box")) {
            d.set("FontBBox", Object::Array(b.iter().map(|v| Object::Real(*v)).collect()));
        }
        d.remove(b"AvgWidth");
        d.remove(b"MaxWidth");
        d.remove(b"CharSet");
    }
}

/// A composite font with two-byte codes (Identity-H), with TrueType outlines (what word processors and print drivers
/// write) or CFF ones (Typst, LuaTeX, InDesign). Its codes are often glyph numbers in the order in which the maker
/// met the letters, so the numbers that are left would say how many new letters the covered text brought, and where
/// one came back. When its program is embedded every code is given anew, in the order of what is still visible in the
/// whole document, and the glyphs are numbered the same; a font that is not embedded keeps its codes (they name
/// glyphs of a font everybody has) and only its lists are cut.
fn cut_composite(doc: &mut Document, f: ObjectId, fd: &Dictionary, u: &Usage) -> Result<(), String> {
    if fd.get(b"Encoding").ok().map(name_of) != Some(b"Identity-H") {
        return Err("a composite font with codes other than Identity-H".into());
    }
    let Some(Object::Array(a)) = fd.get(b"DescendantFonts").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else {
        return Err("a composite font without its descendant".into());
    };
    let Some(Object::Reference(d_id)) = a.first() else { return Err("a composite font whose descendant is not a separate object".into()) };
    let d_id = *d_id;
    let dd = doc.get_dictionary(d_id).map_err(|_| "a font that cannot be read".to_string())?.clone();
    let desc_id = reference(&dd, b"FontDescriptor");
    let desc = dd.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)).cloned();
    let used = u.codes.get(&f).cloned().unwrap_or_default();
    let order: Vec<u32> = if super::planted("old_order") { used.iter().copied().collect() } else { u.order.get(&f).cloned().unwrap_or_default() };
    let kind = dd.get(b"Subtype").ok().map(name_of).unwrap_or(b"").to_vec();
    let file = |k: &[u8]| desc.as_ref().and_then(|d| reference(d, k));
    let (f2, f3) = (file(b"FontFile2"), file(b"FontFile3"));
    if desc.as_ref().is_some_and(|d| d.has(b"FontFile")) || (kind == b"CIDFontType2" && f3.is_some()) || (kind == b"CIDFontType0" && f2.is_some()) {
        return Err("a composite font whose program does not match its kind".into());
    }
    let embedded = f2.is_some() || f3.is_some();
    if embedded && u.in_form.contains(&f) {
        return Err("a composite font shown inside a form".into());
    }
    if embedded && order.contains(&0) {
        return Err("a font that shows its glyph number 0".into());
    }
    // old code -> new code
    let new_of: BTreeMap<u32, u32> = if embedded { order.iter().enumerate().map(|(i, c)| (*c, i as u32 + 1)).collect() } else { used.iter().map(|c| (*c, *c)).collect() };
    let mut bbox = None;
    // without a table to Unicode a reader guesses the letters from the codes, which change here: one is written from
    // the program's own table of codes (the glyph of each new code, and its letter)
    let has_tu = reference(fd, b"ToUnicode").is_some();
    let mut named: Option<(Vec<u16>, BTreeMap<u16, u32>)> = None;
    match kind.as_slice() {
        b"CIDFontType2" => {
            let map: Option<Vec<u8>> = match dd.get(b"CIDToGIDMap").ok() {
                None => None,
                Some(Object::Name(n)) if n == b"Identity" => None,
                Some(Object::Reference(r)) => Some(plain(doc, *r)?),
                _ => return Err("a composite font with a map of glyphs that cannot be read".into()),
            };
            let gid = |cid: u32| -> Option<u16> {
                match &map {
                    None => u16::try_from(cid).ok(),
                    Some(m) => m.get(cid as usize * 2..cid as usize * 2 + 2).map(|b| u16::from_be_bytes([b[0], b[1]])),
                }
            };
            if let Some(id) = f2 {
                let gids: Vec<u16> = order.iter().map(|c| gid(*c).filter(|g| *g != 0)).collect::<Option<_>>().ok_or("a letter that the font program does not hold")?;
                if gids.iter().collect::<BTreeSet<_>>().len() != gids.len() {
                    return Err("a font that shows one glyph with two codes".into());
                }
                let data = plain(doc, id)?;
                if !has_tu {
                    named = letters_of_glyphs(&data).map(|l| (gids.clone(), l));
                }
                let cutd = cut_sfnt(&data, &gids.iter().copied().collect(), Some(&gids), false)?;
                bbox = sfnt_box(&cutd);
                let n = cutd.len();
                put_stream(doc, id, cutd, Some(n))?;
                // the codes are the glyph numbers now
                doc.get_dictionary_mut(d_id).map_err(|_| "a font that cannot be changed".to_string())?.set("CIDToGIDMap", Object::Name(b"Identity".to_vec()));
            } else if let (Some(Object::Reference(r)), Some(m)) = (dd.get(b"CIDToGIDMap").ok(), &map) {
                let mut m2 = m.clone();
                for cid in 0..m2.len() / 2 {
                    if !used.contains(&(cid as u32)) {
                        m2[cid * 2] = 0;
                        m2[cid * 2 + 1] = 0;
                    }
                }
                put_stream(doc, *r, m2, None)?;
            }
        }
        b"CIDFontType0" => {
            if let Some(id) = f3 {
                let raw = plain(doc, id)?;
                let program = super::cff::program_of(&raw)?;
                let (cids, _) = super::cff::glyphs_of_cids(&program)?;
                let gids: Vec<u16> = order.iter().map(|c| cids.get(c).copied().filter(|g| *g != 0)).collect::<Option<_>>().ok_or("a letter that the font program does not hold")?;
                if gids.iter().collect::<BTreeSet<_>>().len() != gids.len() {
                    return Err("a font that shows one glyph with two codes".into());
                }
                if !has_tu {
                    named = letters_of_glyphs(&raw).map(|l| (gids.clone(), l));
                }
                let (cutd, b) = super::cff::cut(&program, &gids)?;
                bbox = Some(b);
                put_stream(doc, id, cutd, None)?;
                if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
                    s.dict.set("Subtype", Object::Name(b"CIDFontType0C".to_vec()));
                }
            }
        }
        _ => return Err("a composite font of a kind that cannot be cut".into()),
    }
    // widths of the codes that are still shown, under their new codes
    let mut widths: BTreeMap<u32, f64> = BTreeMap::new();
    if let Some(Object::Array(w)) = dd.get(b"W").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
        let mut i = 0;
        while i < w.len() {
            let c = doc.dereference(&w[i]).ok().and_then(|(_, o)| num(o)).ok_or("a list of widths that cannot be read")? as u32;
            match w.get(i + 1).and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
                Some(Object::Array(l)) => {
                    for (k, x) in l.iter().enumerate() {
                        widths.insert(c + k as u32, doc.dereference(x).ok().and_then(|(_, o)| num(o)).ok_or("a list of widths that cannot be read")?);
                    }
                    i += 2;
                }
                Some(o2) => {
                    let last = num(o2).ok_or("a list of widths that cannot be read")? as u32;
                    let wd = w.get(i + 2).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| num(o)).ok_or("a list of widths that cannot be read")?;
                    if last < c || last - c > 70000 {
                        return Err("a list of widths that cannot be read".into());
                    }
                    for k in c..=last {
                        widths.insert(k, wd);
                    }
                    i += 3;
                }
                None => return Err("a list of widths that cannot be read".into()),
            }
        }
    }
    // the default width of the font program may say which letters its subset held: every shown code gets its own entry
    let dw = dd.get(b"DW").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| num(o)).unwrap_or(1000.0);
    let new_widths: BTreeMap<u32, f64> = new_of.iter().map(|(old, new)| (*new, widths.get(old).copied().unwrap_or(dw))).collect();
    let mut new_w: Vec<Object> = Vec::new();
    let mut run: Vec<u32> = Vec::new();
    let flush = |run: &mut Vec<u32>, new_w: &mut Vec<Object>| {
        if let Some(first) = run.first() {
            new_w.push(Object::Integer(*first as i64));
            new_w.push(Object::Array(run.iter().map(|c| Object::Real(new_widths[c])).collect()));
        }
        run.clear();
    };
    for c in new_widths.keys() {
        if run.last().is_some_and(|l| *l + 1 != *c) {
            flush(&mut run, &mut new_w);
        }
        run.push(*c);
    }
    flush(&mut run, &mut new_w);
    let dm = doc.get_dictionary_mut(d_id).map_err(|_| "a font that cannot be changed".to_string())?;
    dm.set("W", Object::Array(new_w));
    dm.remove(b"DW");
    // the set of character ids that the program holds: the codes that are still shown, and 0
    if let Some(Object::Reference(cs)) = desc.as_ref().and_then(|d| d.get(b"CIDSet").ok()).cloned() {
        let last = new_of.values().copied().max().unwrap_or(0) as usize;
        let mut bits = vec![0u8; last / 8 + 1];
        for c in std::iter::once(0).chain(new_of.values().map(|c| *c as usize)) {
            bits[c / 8] |= 0x80 >> (c % 8);
        }
        put_stream(doc, cs, bits, None)?;
    }
    if let Some(t) = reference(fd, b"ToUnicode") {
        let text = String::from_utf8(plain(doc, t)?).map_err(|_| "a table to Unicode that cannot be read".to_string())?;
        let (map, digits) = parse_to_unicode(&text)?;
        let renumbered: BTreeMap<u32, String> = map.into_iter().filter_map(|(c, v)| new_of.get(&c).map(|n| (*n, v))).collect();
        put_stream(doc, t, write_to_unicode(&renumbered, digits).into_bytes(), None)?;
    }
    if embedded && !has_tu {
        let (gids, letters) = named.ok_or("a composite font without a table to Unicode, whose letters could not be named after their codes change")?;
        let map: BTreeMap<u32, String> = gids
            .iter()
            .enumerate()
            .map(|(k, g)| letters.get(g).and_then(|u| utf16_hex(*u)).map(|h| (k as u32 + 1, h)))
            .collect::<Option<_>>()
            .ok_or("a letter whose meaning the font does not say")?;
        let mut st = Stream::new(Dictionary::new(), write_to_unicode(&map, 4).into_bytes());
        let _ = st.compress();
        let t = doc.add_object(Object::Stream(st));
        doc.get_dictionary_mut(f).map_err(|_| "a font that cannot be changed".to_string())?.set("ToUnicode", Object::Reference(t));
    }
    if let Some(r) = desc_id {
        set_box(doc, r, bbox);
    }
    if embedded {
        recode(doc, f, &new_of, true)?;
    }
    Ok(())
}

/// Cuts one font that a covered letter used. Err says why this kind of font cannot be cut.
pub fn cut(doc: &mut Document, f: ObjectId, u: &Usage) -> Result<(), String> {
    if u.unknown {
        return Err("text that could not be read, so what a font still shows is not known".into());
    }
    let total: usize = doc.objects.values().map(|o| count_refs(o, f)).sum();
    if u.homes.get(&f).copied().unwrap_or(0) != total {
        return Err("a font that something other than the lists of fonts of the pages uses".into());
    }
    let used = u.codes.get(&f).cloned().unwrap_or_default();
    let fd = doc.get_dictionary(f).map_err(|_| "a font that cannot be read".to_string())?.clone();
    let sub = fd.get(b"Subtype").ok().map(name_of).unwrap_or(b"").to_vec();
    let to_unicode = reference(&fd, b"ToUnicode");
    match sub.as_slice() {
        b"Type0" => return cut_composite(doc, f, &fd, u),
        b"Type1" | b"TrueType" | b"MMType1" => {
            let desc = fd.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)).cloned();
            if desc.as_ref().is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile3")) {
                return Err("an embedded font that is not a TrueType font".into());
            }
            if desc.as_ref().is_some_and(|d| d.has(b"FontFile2")) {
                return cut_numbered(doc, f, &fd, desc.as_ref(), u);
            }
            if let Some(Object::Array(w)) = fd.get(b"Widths").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
                let first = fd.get(b"FirstChar").ok().and_then(num).unwrap_or(0.0) as u32;
                let new: Vec<Object> = w.iter().enumerate().map(|(k, x)| if used.contains(&(first + k as u32)) { x.clone() } else { Object::Integer(0) }).collect();
                doc.get_dictionary_mut(f).map_err(|_| "a font that cannot be changed".to_string())?.set("Widths", Object::Array(new));
            }
            if let Some(Object::Dictionary(e)) = fd.get(b"Encoding").ok().cloned() {
                if let Ok(Object::Array(dif)) = e.get(b"Differences") {
                    let mut out: Vec<Object> = Vec::new();
                    let mut code = 0u32;
                    for o in dif {
                        match o {
                            Object::Name(_) => {
                                if used.contains(&code) {
                                    out.push(Object::Integer(code as i64));
                                    out.push(o.clone());
                                }
                                code += 1;
                            }
                            o => code = num(o).ok_or("a list of letter names that cannot be read")? as u32,
                        }
                    }
                    let mut e2 = e.clone();
                    e2.set("Differences", Object::Array(out));
                    doc.get_dictionary_mut(f).map_err(|_| "a font that cannot be changed".to_string())?.set("Encoding", Object::Dictionary(e2));
                }
            }
            if let Ok(Object::Reference(d)) = fd.get(b"FontDescriptor") {
                if let Ok(dm) = doc.get_dictionary_mut(*d) {
                    dm.remove(b"CharSet");
                }
            }
        }
        _ => return Err("a font of a kind that cannot be cut (Type 3 or another)".into()),
    }
    if let Some(t) = to_unicode {
        let text = String::from_utf8(plain(doc, t)?).map_err(|_| "a table to Unicode that cannot be read".to_string())?;
        let new = cut_to_unicode(&text, &used)?;
        put_stream(doc, t, new.into_bytes(), None)?;
    }
    Ok(())
}

/// The tag of six capitals that makers put before the name of a cut font ("ABCDEF+Arial") is often made from the
/// letters that the font holds: a font cut here gets a tag of its own place among the fonts cut in the file instead.
pub fn fixed_tag(doc: &mut Document, f: ObjectId, n: usize) {
    if super::planted("keep_font_tag") {
        return;
    }
    let mut tag = *b"AAAAAA";
    let mut k = n;
    for c in tag.iter_mut().rev() {
        *c = b'A' + (k % 26) as u8;
        k /= 26;
    }
    fn retag(d: &mut Dictionary, tag: &[u8; 6]) {
        for key in [b"BaseFont".as_slice(), b"FontName"] {
            if let Ok(Object::Name(v)) = d.get_mut(key) {
                if v.len() > 7 && v[6] == b'+' && v[..6].iter().all(u8::is_ascii_uppercase) {
                    v[..6].copy_from_slice(tag);
                }
            }
        }
        if let Ok(Object::Dictionary(fd)) = d.get_mut(b"FontDescriptor") {
            retag(fd, tag);
        }
    }
    let mut ids = vec![f];
    if let Ok(fd) = doc.get_dictionary(f) {
        if let Some(Object::Array(a)) = fd.get(b"DescendantFonts").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
            ids.extend(a.iter().filter_map(|o| o.as_reference().ok()));
        }
    }
    for id in ids.clone() {
        if let Some(r) = doc.get_dictionary(id).ok().and_then(|d| d.get(b"FontDescriptor").ok()).and_then(|o| o.as_reference().ok()) {
            ids.push(r);
        }
    }
    for id in ids {
        if let Ok(d) = doc.get_dictionary_mut(id) {
            retag(d, &tag);
        }
    }
}

/// A small TrueType font for the tests: glyph `g` is a triangle whose points depend on `g`, so that the outline of
/// each letter can be found in the file.
#[cfg(test)]
pub(super) fn synthetic(glyphs: usize) -> Vec<u8> {
    let mut glyf: Vec<u8> = Vec::new();
    let mut loca: Vec<u8> = Vec::new();
    let mut hmtx: Vec<u8> = Vec::new();
    for g in 0..glyphs {
        loca.extend((glyf.len() as u32).to_be_bytes());
        let x = 100 + (g as i16) * 7;
        let pts = [(x, 0i16), (x + 300, 0), (x, 500 + g as i16)];
        glyf.extend(1i16.to_be_bytes());
        for v in [x, 0, x + 300, 500 + g as i16] {
            glyf.extend(v.to_be_bytes());
        }
        glyf.extend(2u16.to_be_bytes());
        glyf.extend(0u16.to_be_bytes());
        glyf.extend([1, 1, 1]);
        for p in pts {
            glyf.extend(p.0.to_be_bytes());
        }
        for p in pts {
            glyf.extend(p.1.to_be_bytes());
        }
        while !glyf.len().is_multiple_of(4) {
            glyf.push(0);
        }
        hmtx.extend(600u16.to_be_bytes());
        hmtx.extend(x.to_be_bytes());
    }
    loca.extend((glyf.len() as u32).to_be_bytes());
    let mut head = vec![0u8; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&0x5F0F3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut maxp = vec![0u8; 6];
    maxp[..4].copy_from_slice(&[0, 1, 0, 0]);
    maxp[4..6].copy_from_slice(&(glyphs as u16).to_be_bytes());
    let mut hhea = vec![0u8; 36];
    hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[34..36].copy_from_slice(&(glyphs as u16).to_be_bytes());
    let mut tabs: Vec<([u8; 4], Vec<u8>)> = vec![(*b"glyf", glyf), (*b"head", head), (*b"hhea", hhea), (*b"hmtx", hmtx), (*b"loca", loca), (*b"maxp", maxp)];
    tabs.sort_by_key(|t| t.0);
    let cnt = tabs.len();
    let mut out = vec![0, 1, 0, 0];
    out.extend((cnt as u16).to_be_bytes());
    out.extend([0u8; 6]);
    let mut at = 12 + cnt * 16;
    let mut body = Vec::new();
    for (t, d) in &tabs {
        out.extend(t);
        out.extend(sum32(d).to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((d.len() as u32).to_be_bytes());
        body.extend(d);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
        at = 12 + cnt * 16 + body.len();
    }
    out.extend(body);
    out
}

/// The bytes that glyph `g` of a synthetic font is made of.
#[cfg(test)]
pub(super) fn outline_of(g: usize) -> Vec<u8> {
    let x = 100 + (g as i16) * 7;
    let mut v = Vec::new();
    for p in [x, x + 300, x] {
        v.extend(p.to_be_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn a_cut_font_holds_only_the_outlines_that_are_kept() {
        let font = synthetic(128);
        for g in [70usize, 71, 90] {
            assert!(has(&font, &outline_of(g)));
        }
        let keep: BTreeSet<u16> = [70u16, 71].into_iter().collect();
        let cutf = cut_sfnt(&font, &keep, None, false).unwrap();
        assert!(has(&cutf, &outline_of(70)) && has(&cutf, &outline_of(71)));
        assert!(!has(&cutf, &outline_of(90)) && !has(&cutf, &outline_of(65)));
        assert!(cutf.len() < font.len() / 2);
    }

    #[test]
    fn a_font_of_another_kind_is_refused() {
        let mut other = synthetic(8);
        other[..4].copy_from_slice(b"OTTO");
        assert!(cut_sfnt(&other, &BTreeSet::new(), None, false).is_err());
    }
}
