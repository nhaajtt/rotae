//! Fonts after the cut. An embedded font may hold the outline of a letter that only the covered text used, and its
//! list of widths, its table to Unicode and its sets of used letters name that letter too. After the redaction every
//! font that a covered letter used is cut down to the codes that some text of the document still shows.
//!
//! What can be cut: a TrueType font in a composite font with two-byte codes (the kind word processors and print
//! drivers write), and fonts that are not embedded (only their lists are cut). Everything else that a covered letter
//! used (Type 1, CFF, OpenType, simple fonts with a program, Type 3, fonts that something other than the pages' own
//! resources uses) cannot be cut: the pages that used it become pictures.

use super::content::{decode, num};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet};

/// What the text of a document still shows.
#[derive(Default)]
pub struct Usage {
    /// The codes shown with each font object, over every page, form and annotation appearance.
    pub codes: BTreeMap<ObjectId, BTreeSet<u32>>,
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
                    let set = self.codes.entry(f).or_default();
                    for s in strings {
                        if two {
                            set.extend(s.chunks(2).map(|c| c.iter().fold(0u32, |a, b| (a << 8) | *b as u32)));
                        } else {
                            set.extend(s.iter().map(|b| *b as u32));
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

/// A TrueType font cut down to the glyphs in `keep` (and what they are made of): the other outlines and advances
/// are empty, the glyph numbers stay. The tables that name letters (cmap, post, name) are left out.
pub fn cut_sfnt(data: &[u8], keep: &BTreeSet<u16>) -> Result<Vec<u8>, String> {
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
    // the glyphs to keep, with the parts that composite glyphs are made of
    let mut all: BTreeSet<usize> = keep.iter().map(|g| *g as usize).filter(|g| *g < glyphs).collect();
    all.insert(0);
    let mut todo: Vec<usize> = all.iter().copied().collect();
    while let Some(g) = todo.pop() {
        let (a, b) = (off(g).ok_or_else(bad)?, off(g + 1).ok_or_else(bad)?);
        if b <= a {
            continue;
        }
        let d = glyf.get(a..b).ok_or_else(bad)?;
        if (be16(d, 0).ok_or_else(bad)? as i16) < 0 {
            let mut p = 10;
            loop {
                let (flags, part) = (be16(d, p).ok_or_else(bad)?, be16(d, p + 2).ok_or_else(bad)? as usize);
                if part < glyphs && all.insert(part) {
                    todo.push(part);
                }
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
                    break;
                }
            }
        }
    }
    let mut new_glyf: Vec<u8> = Vec::new();
    let mut new_loca: Vec<u8> = Vec::new();
    for g in 0..glyphs {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        if all.contains(&g) {
            let (a, b) = (off(g).ok_or_else(bad)?, off(g + 1).ok_or_else(bad)?);
            if b > a {
                new_glyf.extend_from_slice(glyf.get(a..b).ok_or_else(bad)?);
                while !new_glyf.len().is_multiple_of(4) {
                    new_glyf.push(0);
                }
            }
        }
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());
    let metrics = be16(hhea, 34).ok_or_else(bad)? as usize;
    let mut new_hmtx = Vec::with_capacity(hmtx.len());
    for g in 0..glyphs {
        let keep_it = all.contains(&g);
        if g < metrics {
            let (adv, lsb) = (be16(hmtx, g * 4).ok_or_else(bad)?, be16(hmtx, g * 4 + 2).ok_or_else(bad)?);
            new_hmtx.extend(if keep_it { adv } else { 0 }.to_be_bytes());
            new_hmtx.extend(if keep_it { lsb } else { 0 }.to_be_bytes());
        } else {
            let lsb = be16(hmtx, metrics * 4 + (g - metrics) * 2).ok_or_else(bad)?;
            new_hmtx.extend(if keep_it { lsb } else { 0 }.to_be_bytes());
        }
    }
    let mut new_head = head.to_vec();
    new_head.get_mut(50..52).ok_or_else(bad)?.copy_from_slice(&1u16.to_be_bytes());
    new_head.get_mut(8..12).ok_or_else(bad)?.copy_from_slice(&0u32.to_be_bytes());
    let mut out_tables: Vec<([u8; 4], Vec<u8>)> =
        vec![(*b"glyf", new_glyf), (*b"head", new_head), (*b"hhea", hhea.to_vec()), (*b"hmtx", new_hmtx), (*b"loca", new_loca), (*b"maxp", maxp.to_vec())];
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
fn cut_to_unicode(text: &str, used: &BTreeSet<u32>) -> Result<String, String> {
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
    let mut out = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    out += &format!("1 begincodespacerange\n<{}> <{}>\nendcodespacerange\n", "0".repeat(digits), "F".repeat(digits));
    let kept: Vec<(&u32, &String)> = map.iter().filter(|(c, _)| used.contains(c)).collect();
    for chunk in kept.chunks(100) {
        out += &format!("{} beginbfchar\n", chunk.len());
        for (c, d) in chunk {
            out += &format!("<{:0w$X}> {}\n", c, d, w = digits);
        }
        out += "endbfchar\n";
    }
    out += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
    Ok(out)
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
        b"Type0" => {
            if fd.get(b"Encoding").ok().map(name_of) != Some(b"Identity-H") {
                return Err("a composite font with codes other than Identity-H".into());
            }
            let Some(Object::Array(a)) = fd.get(b"DescendantFonts").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else {
                return Err("a composite font without its descendant".into());
            };
            let Some(Object::Reference(d_id)) = a.first() else { return Err("a composite font whose descendant is not a separate object".into()) };
            let d_id = *d_id;
            let dd = doc.get_dictionary(d_id).map_err(|_| "a font that cannot be read".to_string())?.clone();
            if dd.get(b"Subtype").ok().map(name_of) != Some(b"CIDFontType2") {
                return Err("a composite font with outlines of another kind than TrueType".into());
            }
            let desc = dd.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)).cloned();
            let mut file2 = None;
            if let Some(d) = &desc {
                if d.has(b"FontFile") || d.has(b"FontFile3") {
                    return Err("an embedded font with outlines of another kind than TrueType".into());
                }
                file2 = reference(d, b"FontFile2");
            }
            // which glyphs: the codes are character ids, and the map says which glyph each has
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
            if let Some(id) = file2 {
                let keep: BTreeSet<u16> = used.iter().filter_map(|c| gid(*c)).collect();
                let data = plain(doc, id)?;
                let cutd = cut_sfnt(&data, &keep)?;
                let n = cutd.len();
                put_stream(doc, id, cutd, Some(n))?;
            }
            if let (Some(r), Some(m)) = (dd.get(b"CIDToGIDMap").ok().and_then(|o| if let Object::Reference(r) = o { Some(*r) } else { None }), &map) {
                let mut m2 = m.clone();
                for cid in 0..m2.len() / 2 {
                    if !used.contains(&(cid as u32)) {
                        m2[cid * 2] = 0;
                        m2[cid * 2 + 1] = 0;
                    }
                }
                put_stream(doc, r, m2, None)?;
            }
            // widths of the codes that are still shown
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
            let mut new_w: Vec<Object> = Vec::new();
            let mut run: Vec<u32> = Vec::new();
            let flush = |run: &mut Vec<u32>, new_w: &mut Vec<Object>, widths: &BTreeMap<u32, f64>| {
                if let Some(first) = run.first() {
                    new_w.push(Object::Integer(*first as i64));
                    new_w.push(Object::Array(run.iter().map(|c| Object::Real(widths[c])).collect()));
                }
                run.clear();
            };
            for c in used.iter().filter(|c| widths.contains_key(c)) {
                if run.last().is_some_and(|l| *l + 1 != *c) {
                    flush(&mut run, &mut new_w, &widths);
                }
                run.push(*c);
            }
            flush(&mut run, &mut new_w, &widths);
            let dm = doc.get_dictionary_mut(d_id).map_err(|_| "a font that cannot be changed".to_string())?;
            if dd.has(b"W") {
                dm.set("W", Object::Array(new_w));
            }
            if let Some(Object::Reference(cs)) = desc.as_ref().and_then(|d| d.get(b"CIDSet").ok()).cloned() {
                let mut bits = plain(doc, cs)?;
                for (i, b) in bits.iter_mut().enumerate() {
                    let mut keep = 0u8;
                    for k in 0..8 {
                        if used.contains(&((i * 8 + k) as u32)) {
                            keep |= 0x80 >> k;
                        }
                    }
                    *b &= keep;
                }
                put_stream(doc, cs, bits, None)?;
            }
        }
        b"Type1" | b"TrueType" | b"MMType1" => {
            let desc = fd.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)).cloned();
            if desc.as_ref().is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3")) {
                return Err("an embedded font that is not a composite TrueType font".into());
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
        let cutf = cut_sfnt(&font, &keep).unwrap();
        assert!(has(&cutf, &outline_of(70)) && has(&cutf, &outline_of(71)));
        assert!(!has(&cutf, &outline_of(90)) && !has(&cutf, &outline_of(65)));
        assert!(cutf.len() < font.len() / 2);
    }

    #[test]
    fn a_font_of_another_kind_is_refused() {
        let mut other = synthetic(8);
        other[..4].copy_from_slice(b"OTTO");
        assert!(cut_sfnt(&other, &BTreeSet::new()).is_err());
    }
}
