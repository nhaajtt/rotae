//! Fonts after the cut. An embedded font may hold the outline of a letter that only the covered text used, and its
//! list of widths, its table to Unicode and its sets of used letters name that letter too. After the redaction every
//! font of the document is cut down to the codes that some text of it still shows.
//!
//! What can be cut: composite fonts with two-byte codes and simple fonts, both with TrueType or CFF outlines (word
//! processors, print drivers, browsers, Typst, TeX with OpenType fonts), and fonts that are not embedded (only their
//! lists are cut). A font with a Type 1 program, a Type 3 font, or a font that something other than the lists of the
//! pages uses cannot be cut: when it holds something of the covered text, every page that shows it becomes a picture.

use super::content::num;
use super::fontall::{cut_simple, name_of, Recode, Usage};
use super::lists::dict_of;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet};

fn count_refs(o: &Object, id: ObjectId) -> usize {
    match o {
        Object::Reference(r) => usize::from(*r == id),
        Object::Array(a) => a.iter().map(|x| count_refs(x, id)).sum(),
        Object::Dictionary(d) => d.iter().map(|(_, v)| count_refs(v, id)).sum(),
        Object::Stream(s) => s.dict.iter().map(|(_, v)| count_refs(v, id)).sum(),
        _ => 0,
    }
}

pub(super) fn be16(b: &[u8], at: usize) -> Option<u16> {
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
/// glyphs of `renumber` (old numbers) become 1, 2, 3 in that order and the parts of composite glyphs follow.
/// Every number that the program holds about the whole set of its glyphs is counted again over the glyphs that
/// stay. The tables that name letters (post, name, OS/2) are left out.
pub fn cut_sfnt(data: &[u8], keep: &BTreeSet<u16>, renumber: Option<&[u16]>) -> Result<Vec<u8>, String> {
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
            // a glyph that the program does not hold is an empty one
            slots.extend(order.iter().filter(|g| **g != 0).map(|g| Some(*g as usize).filter(|g| *g < glyphs)));
            let mut i = 1;
            while i < slots.len() {
                for (_, part) in slots[i].map_or(Ok(Vec::new()), parts_of)? {
                    if part < glyphs && !slots.contains(&Some(part)) {
                        slots.push(Some(part));
                    }
                }
                i += 1;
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

pub(super) fn plain(doc: &Document, id: ObjectId) -> Result<Vec<u8>, String> {
    match doc.get_object(id) {
        Ok(Object::Stream(s)) => s.decompressed_content_with_limit(64 << 20).map_err(|_| "a stream of the font that cannot be unpacked".to_string()),
        _ => Err("a stream of the font that cannot be read".into()),
    }
}

pub(super) fn put_stream(doc: &mut Document, id: ObjectId, bytes: Vec<u8>, len1: Option<usize>) -> Result<(), String> {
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

pub(super) fn reference(d: &Dictionary, k: &[u8]) -> Option<ObjectId> {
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

pub(super) fn write_to_unicode(map: &BTreeMap<u32, String>, digits: usize) -> String {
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
pub(super) fn utf16_hex(u: u32) -> Option<String> {
    let c = char::from_u32(u)?;
    let mut b = [0u16; 2];
    Some(format!("<{}>", c.encode_utf16(&mut b).iter().map(|x| format!("{x:04X}")).collect::<String>()))
}

/// The box of all glyphs of a TrueType program, in thousandths of its size.
pub(super) fn sfnt_box(data: &[u8]) -> Option<[f64; 4]> {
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
pub(super) fn set_box(doc: &mut Document, desc: ObjectId, bbox: Option<[f64; 4]>) {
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
fn cut_composite(doc: &mut Document, f: ObjectId, fd: &Dictionary, u: &Usage) -> Result<Option<Recode>, String> {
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
    // code 0 is the glyph for what a font does not hold; some old programs write it for a space. It is in every program
    // and stays number 0
    let zero = embedded && order.contains(&0);
    if zero && matches!(dd.get(b"CIDToGIDMap"), Ok(Object::Reference(_))) {
        return Err("a font that shows its glyph number 0".into());
    }
    let order: Vec<u32> = order.into_iter().filter(|c| !zero || *c != 0).collect();
    // old code -> new code
    let new_of: BTreeMap<u32, u32> =
        if embedded { order.iter().enumerate().map(|(i, c)| (*c, i as u32 + 1)).chain(zero.then_some((0, 0))).collect() } else { used.iter().map(|c| (*c, *c)).collect() };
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
                let cutd = cut_sfnt(&data, &gids.iter().copied().collect(), Some(&gids))?;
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
    Ok(embedded.then_some(Recode { two_in: true, map: new_of }))
}

/// Cuts one font that a covered letter used. Err says why this kind of font cannot be cut.
pub fn cut(doc: &mut Document, f: ObjectId, u: &Usage) -> Result<Option<Recode>, String> {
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
            if desc.as_ref().is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3")) {
                return cut_simple(doc, f, &fd, u).map(Some);
            }
            if let Some(Object::Array(w)) = fd.get(b"Widths").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
                // the list starts and ends at the first and the last letter that the document needed: it is written whole
                let first = fd.get(b"FirstChar").ok().and_then(num).unwrap_or(0.0) as u32;
                let new: Vec<Object> =
                    (0..256u32).map(|c| c.checked_sub(first).and_then(|k| w.get(k as usize)).filter(|_| used.contains(&c)).cloned().unwrap_or(Object::Integer(0))).collect();
                let ends = if super::planted("old_ends") { (first as i64, first as i64 + w.len() as i64 - 1) } else { (0, 255) };
                let new = new[ends.0.clamp(0, 255) as usize..=ends.1.clamp(0, 255) as usize].to_vec();
                let fm = doc.get_dictionary_mut(f).map_err(|_| "a font that cannot be changed".to_string())?;
                fm.set("FirstChar", ends.0);
                fm.set("LastChar", ends.1);
                fm.set("Widths", Object::Array(new));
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
    Ok(None)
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
        let cutf = cut_sfnt(&font, &keep, None).unwrap();
        assert!(has(&cutf, &outline_of(70)) && has(&cutf, &outline_of(71)));
        assert!(!has(&cutf, &outline_of(90)) && !has(&cutf, &outline_of(65)));
        assert!(cutf.len() < font.len() / 2);
    }

    #[test]
    fn a_font_of_another_kind_is_refused() {
        let mut other = synthetic(8);
        other[..4].copy_from_slice(b"OTTO");
        assert!(cut_sfnt(&other, &BTreeSet::new(), None).is_err());
    }
}
