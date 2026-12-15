//! The fonts of the whole document: what is still shown with each, new codes for the letters in the order of what is
//! still visible, and which pages have to become pictures because a font cannot be cut.

use super::content::num;
use super::fontcut::{cut, cut_sfnt, fixed_tag, parse_to_unicode, plain, put_stream, reference, set_box, sfnt_box, sfnt_table, utf16_hex, write_to_unicode};
use super::lists::{self, dict_of, Holder};
use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use read_fonts::{
    tables::cmap::{Cmap, CmapSubtable},
    FontRead,
};
use std::collections::{BTreeMap, BTreeSet};

/// What the document shows with each font.
#[derive(Default)]
pub struct Usage {
    /// The codes shown with each font object, over every page, form and annotation appearance.
    pub codes: BTreeMap<ObjectId, BTreeSet<u32>>,
    /// The codes of each font in the order in which they first appear (pages in order, text in order).
    pub order: BTreeMap<ObjectId, Vec<u32>>,
    /// The fonts in the order in which they first appear.
    pub first: Vec<ObjectId>,
    /// In how many lists of fonts each font object stands.
    pub homes: BTreeMap<ObjectId, usize>,
}

/// New codes for a font: every old code and the new one, which always has two bytes.
pub struct Recode {
    pub two_in: bool,
    pub map: BTreeMap<u32, u32>,
}

pub fn name_of(o: &Object) -> &[u8] {
    o.as_name().unwrap_or(b"")
}

/// The font object that a name stands for.
fn font_of(doc: &Document, res: &Dictionary, n: &[u8]) -> Option<ObjectId> {
    res.get(b"Font").ok().and_then(|o| dict_of(doc, o)).and_then(|fd| fd.get(n).ok()).and_then(|o| o.as_reference().ok())
}

/// Reads everything that shows text. The lists must be tidy.
fn usage(doc: &Document, holders: &[Holder]) -> Usage {
    let mut u = Usage::default();
    for h in holders {
        let Some((ops, res)) = lists::read(doc, *h) else { continue };
        for (_, v) in res.get(b"Font").ok().and_then(|o| dict_of(doc, o)).into_iter().flat_map(|d| d.iter()) {
            if let Object::Reference(id) = v {
                *u.homes.entry(*id).or_insert(0) += 1;
            }
        }
        let mut stack: Vec<Option<ObjectId>> = vec![None];
        for op in &ops {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap_or(&None)),
                "Q" if stack.len() > 1 => {
                    stack.pop();
                }
                "Tf" => {
                    if let Some(s) = stack.last_mut() {
                        *s = op.operands.first().and_then(|n| font_of(doc, &res, name_of(n)));
                    }
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let Some(Some(f)) = stack.last().copied() else { continue };
                    let step = if doc.get_dictionary(f).ok().and_then(|d| d.get(b"Subtype").ok()).is_some_and(|o| name_of(o) == b"Type0") { 2 } else { 1 };
                    if !u.codes.contains_key(&f) {
                        u.first.push(f);
                    }
                    let set = u.codes.entry(f).or_default();
                    let order = u.order.entry(f).or_default();
                    let mut take = |s: &[u8]| {
                        for c in s.chunks(step) {
                            let c = c.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
                            if set.insert(c) {
                                order.push(c);
                            }
                        }
                    };
                    for o in &op.operands {
                        match o {
                            Object::String(s, _) => take(s),
                            Object::Array(a) => a.iter().for_each(|x| {
                                if let Object::String(s, _) = x {
                                    take(s)
                                }
                            }),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    u
}

/// A dictionary of a simple font with nothing but an encoding, to ask what its codes mean.
fn decoded(doc: &Document, enc: Object, codes: &[u8]) -> Vec<Option<char>> {
    let mut d = Dictionary::new();
    d.set("Type", "Font");
    d.set("Subtype", "Type1");
    d.set("Encoding", enc);
    let Ok(e) = d.get_font_encoding(doc) else { return vec![None; codes.len()] };
    codes.iter().map(|c| Document::decode_text(&e, &[*c]).ok().and_then(|t| t.chars().next()).filter(|u| *u as u32 > 31 && *u != '\u{FFFD}')).collect()
}

/// The glyph names that an encoding gives to single codes.
fn named_codes(doc: &Document, fd: &Dictionary) -> BTreeMap<u32, Vec<u8>> {
    let mut out = BTreeMap::new();
    let list = fd.get(b"Encoding").ok().and_then(|o| dict_of(doc, o)).and_then(|e| e.get(b"Differences").ok()).and_then(|o| doc.dereference(o).ok());
    let Some((_, Object::Array(a))) = list else { return out };
    let mut code = 0u32;
    for o in a {
        match doc.dereference(o).map(|(_, o)| o) {
            Ok(Object::Name(n)) => {
                out.insert(code, n.clone());
                code += 1;
            }
            Ok(o) => code = num(o).unwrap_or(0.0) as u32,
            Err(_) => {}
        }
    }
    out
}

/// Whether the codes of a font that no name is given to are those inside its program.
fn codes_inside(fd: &Dictionary) -> bool {
    match fd.get(b"Encoding") {
        Err(_) => true,
        Ok(Object::Dictionary(d)) => !d.has(b"BaseEncoding"),
        Ok(_) => false,
    }
}

/// The letter that each code of a simple font stands for, as the encoding of the font says.
pub(super) fn letters_by_encoding(doc: &Document, fd: &Dictionary) -> BTreeMap<u32, char> {
    let Ok(enc) = fd.get(b"Encoding") else { return BTreeMap::new() };
    let (inside, named) = (codes_inside(fd), named_codes(doc, fd));
    let all: Vec<u8> = (0..=255).collect();
    let mut out: BTreeMap<u32, char> =
        decoded(doc, enc.clone(), &all).into_iter().enumerate().filter_map(|(c, u)| u.map(|u| (c as u32, u))).filter(|(c, _)| !inside || named.contains_key(c)).collect();
    for (c, n) in &named {
        if let Some(u) = letter_of_name(doc, n) {
            out.insert(*c, u);
        }
    }
    out
}

/// The letter that a glyph name stands for.
fn letter_of_name(doc: &Document, name: &[u8]) -> Option<char> {
    let text = std::str::from_utf8(name).ok()?;
    let hex = text.strip_prefix("uni").filter(|h| h.len() == 4).or_else(|| text.strip_prefix('u').filter(|h| (4..=6).contains(&h.len())));
    if let Some(c) = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
        return Some(c);
    }
    let mut e = Dictionary::new();
    e.set("Differences", Object::Array(vec![Object::Integer(1), Object::Name(name.to_vec())]));
    decoded(doc, Object::Dictionary(e), &[1])[0]
}

/// The glyph of every shown code of a simple TrueType font, found as readers find it.
fn glyphs_by_code(doc: &Document, data: &[u8], order: &[u32], letters: &BTreeMap<u32, char>) -> Result<Vec<u16>, String> {
    let cmap = sfnt_table(data, b"cmap").ok_or("a font program without its table of codes")?;
    let data = read_fonts::FontData::new(cmap);
    let subs: Vec<(u16, u16, CmapSubtable)> =
        Cmap::read(data).map(|t| t.encoding_records().iter().filter_map(|r| Some((r.platform_id() as u16, r.encoding_id(), r.subtable(data).ok()?))).collect()).unwrap_or_default();
    let find = |p: u16, e: &[u16]| subs.iter().find(|s| s.0 == p && e.contains(&s.1)).map(|s| &s.2);
    let unicode = find(3, &[10]).or_else(|| find(3, &[1])).or_else(|| find(0, &[0, 1, 2, 3, 4, 6]));
    let (symbol, mac) = (find(3, &[0]), find(1, &[0]));
    let all: Vec<u8> = (0..=255).collect();
    let mac_codes: BTreeMap<char, u32> =
        decoded(doc, Object::Name(b"MacRomanEncoding".to_vec()), &all).into_iter().enumerate().filter_map(|(c, u)| u.map(|u| (u, c as u32))).collect();
    let g = |t: Option<&CmapSubtable>, c: u32| t.and_then(|t| t.map_codepoint(c)).and_then(|g| u16::try_from(g.to_u32()).ok()).filter(|g| *g != 0);
    let by_symbol = |c: u32| [0xF000, 0, 0xF100, 0xF200].iter().find_map(|p| g(symbol, p + c));
    order
        .iter()
        .map(|c| match letters.get(c) {
            Some(u) => g(unicode, *u as u32)
                // a space without break and a soft hyphen share the glyph of the plain one
                .or_else(|| Some(like(*u)).filter(|l| l != u).and_then(|l| g(unicode, l as u32)))
                .or_else(|| by_symbol(*c))
                .or_else(|| mac_codes.get(u).and_then(|m| g(mac, *m))),
            None => by_symbol(*c).or_else(|| g(mac, *c)).or_else(|| g(unicode, *c)),
        })
        // makers leave the space out of the program: nothing is drawn for it
        .zip(order)
        .map(|(g, c)| g.or_else(|| letters.get(c).is_some_and(|l| like(*l) == ' ').then_some(super::cff::EMPTY)))
        .collect::<Option<_>>()
        .ok_or_else(|| "a letter that the font program does not hold".to_string())
}

fn like(u: char) -> char {
    match u {
        '\u{A0}' => ' ',
        '\u{AD}' => '-',
        u => u,
    }
}

/// The names of the glyphs of a program, by number, and the glyphs of the codes that it has itself.
struct Named {
    names: Vec<String>,
    codes: BTreeMap<u8, u16>,
}

fn named_of_cff(cff: &[u8]) -> Result<Named, String> {
    let t = super::cff::Glyphs::new(cff).ok_or("a font program that cannot be read")?;
    Ok(Named { names: (0..t.count()).map(|g| t.name(g).unwrap_or_default()).collect(), codes: (0..=255u8).filter_map(|c| t.code(c).map(|g| (c, g))).collect() })
}

/// The glyph of every shown code of a simple font whose glyphs have names, and the letters that the names say.
fn glyphs_by_name(doc: &Document, fd: &Dictionary, t: &Named, order: &[u32], letters: &mut BTreeMap<u32, char>) -> Result<Vec<u16>, String> {
    let names = named_codes(doc, fd);
    let inside = codes_inside(fd);
    let letter = |g: u16| t.names.get(g as usize).filter(|n| !n.is_empty()).and_then(|n| letter_of_name(doc, n.as_bytes()));
    let mut by_letter: BTreeMap<char, u16> = BTreeMap::new();
    if !inside {
        for g in 1..t.names.len() as u16 {
            if let Some(l) = letter(g) {
                by_letter.entry(l).or_insert(g);
            }
        }
    }
    let mut out = Vec::new();
    for c in order {
        let named = names.get(c).and_then(|n| std::str::from_utf8(n).ok()).filter(|n| !n.is_empty()).and_then(|n| t.names.iter().position(|m| m == n)).map(|g| g as u16);
        let lettered = || letters.get(c).and_then(|l| by_letter.get(l).or_else(|| by_letter.get(&like(*l)))).copied();
        let built_in = || if inside && !names.contains_key(c) { t.codes.get(&(*c as u8)).copied() } else { None };
        // makers leave the space out of the program: nothing is drawn for it
        let space = || (letters.get(c).is_some_and(|l| like(*l) == ' ') || names.get(c).is_some_and(|n| n == b"space")).then_some(super::cff::EMPTY);
        let g = named.or_else(lettered).or_else(built_in).filter(|g| *g != 0).or_else(space).ok_or("a letter that the font program does not hold")?;
        if !letters.contains_key(c) {
            if let Some(l) = letter(g) {
                letters.insert(*c, l);
            }
        }
        out.push(g);
    }
    Ok(out)
}

/// A simple font with its program inside becomes a composite one, whose codes are its glyph numbers: both count the
/// letters in the order of what is still visible in the whole document. The codes of the maker may count the covered
/// letters (LibreOffice), and its program, its widths and the ends of its lists hold what the covered text needed.
pub fn cut_simple(doc: &mut Document, f: ObjectId, fd: &Dictionary, u: &Usage) -> Result<Recode, String> {
    let desc_id = reference(fd, b"FontDescriptor").ok_or("a font without a description")?;
    let desc = doc.get_dictionary(desc_id).map_err(|_| "a font that cannot be read".to_string())?.clone();
    let order: Vec<u32> = if super::planted("old_order") { u.codes.get(&f).into_iter().flatten().copied().collect() } else { u.order.get(&f).cloned().unwrap_or_default() };
    let mut letters = letters_by_encoding(doc, fd);
    // the glyphs of the codes
    let (ff2, ff3) = (reference(&desc, b"FontFile2"), reference(&desc, b"FontFile3"));
    let ff1 = reference(&desc, b"FontFile");
    let (program, gids) = if let Some(id) = ff2 {
        let data = plain(doc, id)?;
        let g = glyphs_by_code(doc, &data, &order, &letters)?;
        (data, g)
    } else if let Some(id) = ff3 {
        let cff = super::cff::program_of(&plain(doc, id)?)?;
        let g = glyphs_by_name(doc, fd, &named_of_cff(&cff)?, &order, &mut letters)?;
        (cff, g)
    } else {
        let t = super::type1::read(&plain(doc, reference(&desc, b"FontFile").ok_or("a font without a program")?)?)?;
        let g = glyphs_by_name(doc, fd, &Named { names: t.names, codes: t.codes }, &order, &mut letters)?;
        (t.cff, g)
    };
    // what they mean
    let said: BTreeMap<u32, String> = match reference(fd, b"ToUnicode") {
        Some(t) => parse_to_unicode(&String::from_utf8(plain(doc, t)?).map_err(|_| "a table to Unicode that cannot be read".to_string())?)?.0,
        None => BTreeMap::new(),
    };
    let meaning = |c: u32| -> Option<String> {
        // without any word about the letter readers take the code itself
        let plain_code = (0x20..0x7F).contains(&c) || (0xA0..=0xFF).contains(&c);
        said.get(&c).cloned().or_else(|| utf16_hex(letters.get(&c).map(|u| *u as u32).unwrap_or(if plain_code { c } else { 0xF000 + c })))
    };
    // their widths
    let first = fd.get(b"FirstChar").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| num(o)).unwrap_or(0.0) as u32;
    let list: Vec<f64> = match fd.get(b"Widths").ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
        Some(Object::Array(w)) => w.iter().map(|o| doc.dereference(o).ok().and_then(|(_, o)| num(o)).unwrap_or(0.0)).collect(),
        _ => return Err("a list of widths that cannot be read".into()),
    };
    let missing = desc.get(b"MissingWidth").ok().and_then(num).unwrap_or(0.0);
    let width = |c: u32| c.checked_sub(first).and_then(|k| list.get(k as usize)).copied().unwrap_or(missing);
    // codes with one glyph, one width and one letter become one code
    let mut slots: Vec<(u16, f64, String)> = Vec::new();
    let mut map: BTreeMap<u32, u32> = BTreeMap::new();
    for (c, g) in order.iter().zip(&gids) {
        let says = meaning(*c).ok_or("a letter whose meaning the font does not say")?;
        let says = match says.as_str() {
            "<00A0>" => "<0020>".to_string(),
            "<00AD>" => "<002D>".to_string(),
            _ => says,
        };
        let slot = (*g, width(*c), says);
        let at = match slots.iter().position(|s| *s == slot) {
            Some(i) => i,
            None => {
                slots.push(slot);
                slots.len() - 1
            }
        };
        map.insert(*c, at as u32 + 1);
    }
    let gids: Vec<u16> = slots.iter().map(|s| s.0).collect();
    let (kind, bbox) = match (ff2, ff3.or(ff1)) {
        (Some(id), _) => {
            let cutd = cut_sfnt(&program, &gids.iter().copied().collect(), Some(&gids))?;
            let (b, n) = (sfnt_box(&cutd), cutd.len());
            put_stream(doc, id, cutd, Some(n))?;
            ("CIDFontType2", b)
        }
        (None, Some(id)) => {
            #[cfg(test)]
            let gids = {
                // planted fault: the letters that nothing shows any more stay in the program, behind the others
                let all = super::cff::Glyphs::new(&program).map_or(0, |t| t.count());
                let idle: Vec<u16> = (1..all).filter(|g| super::planted("whole_program") && !gids.contains(g)).collect();
                [gids, idle].concat()
            };
            let (cutd, b) = super::cff::cut(&program, &gids)?;
            put_stream(doc, id, cutd, None)?;
            if let Ok(Object::Stream(s)) = doc.get_object_mut(id) {
                s.dict.set("Subtype", "CIDFontType0C");
                for k in [b"Length1".as_slice(), b"Length2", b"Length3"] {
                    s.dict.remove(k);
                }
            }
            if let Ok(d) = doc.get_dictionary_mut(desc_id) {
                d.remove(b"FontFile");
                d.set("FontFile3", Object::Reference(id));
            }
            ("CIDFontType0", Some(b))
        }
        _ => return Err("a font without a program".into()),
    };
    set_box(doc, desc_id, bbox);
    if let Ok(d) = doc.get_dictionary_mut(desc_id) {
        d.remove(b"MissingWidth");
        d.set("Flags", 4);
    }
    let base = fd.get(b"BaseFont").ok().cloned().unwrap_or(Object::Name(b"Font".to_vec()));
    let mut info = Dictionary::new();
    info.set("Registry", Object::string_literal("Adobe"));
    info.set("Ordering", Object::string_literal("Identity"));
    info.set("Supplement", 0);
    let mut cid = Dictionary::new();
    cid.set("Type", "Font");
    cid.set("Subtype", kind);
    cid.set("BaseFont", base.clone());
    cid.set("CIDSystemInfo", Object::Dictionary(info));
    cid.set("FontDescriptor", Object::Reference(desc_id));
    if ff2.is_some() {
        cid.set("CIDToGIDMap", "Identity");
    }
    cid.set("W", Object::Array(vec![Object::Integer(1), Object::Array(slots.iter().map(|s| Object::Real(s.1)).collect())]));
    let cid = doc.add_object(Object::Dictionary(cid));
    let table: BTreeMap<u32, String> = slots.into_iter().enumerate().map(|(i, s)| (i as u32 + 1, s.2)).collect();
    let mut st = Stream::new(Dictionary::new(), write_to_unicode(&table, 4).into_bytes());
    let _ = st.compress();
    let tu = doc.add_object(Object::Stream(st));
    let mut new = Dictionary::new();
    new.set("Type", "Font");
    new.set("Subtype", "Type0");
    new.set("BaseFont", base);
    new.set("Encoding", "Identity-H");
    new.set("DescendantFonts", Object::Array(vec![Object::Reference(cid)]));
    new.set("ToUnicode", Object::Reference(tu));
    *doc.get_object_mut(f).map_err(|_| "a font that cannot be changed".to_string())? = Object::Dictionary(new);
    Ok(Recode { two_in: false, map })
}

/// Writes every string that is shown with one of the fonts with its new codes. A word spacing (`Tw`) belongs to the
/// code 32 of one byte, which is no more: it is written as a kern behind the space.
fn recode(doc: &mut Document, holders: &[Holder], fonts: &BTreeMap<ObjectId, Recode>) -> Result<(), String> {
    for h in holders {
        let Some((ops, res)) = lists::read(doc, *h) else { continue };
        // the font, its size and the word spacing
        let mut stack: Vec<(Option<ObjectId>, f64, f64)> = vec![(None, 0.0, 0.0)];
        let mut changed = false;
        let mut out: Vec<Operation> = Vec::with_capacity(ops.len());
        for mut op in ops {
            let Some(now) = stack.last().copied() else { break };
            match op.operator.as_str() {
                "q" => stack.push(now),
                "Q" if stack.len() > 1 => {
                    stack.pop();
                }
                "Tf" => {
                    let f = op.operands.first().and_then(|n| font_of(doc, &res, name_of(n)));
                    let size = op.operands.get(1).and_then(num).unwrap_or(0.0);
                    if let Some(s) = stack.last_mut() {
                        (s.0, s.1) = (f, size);
                    }
                }
                "Tw" => {
                    if let Some(s) = stack.last_mut() {
                        s.2 = op.operands.first().and_then(num).unwrap_or(0.0);
                    }
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    if let Some(r) = now.0.and_then(|f| fonts.get(&f)) {
                        let mut tw = now.2;
                        // the two instructions that do several things at once are written as what they do
                        if op.operator == "\"" && op.operands.len() == 3 {
                            let s = op.operands.remove(2);
                            let c = op.operands.remove(1);
                            let w = op.operands.remove(0);
                            tw = num(&w).unwrap_or(0.0);
                            if let Some(s) = stack.last_mut() {
                                s.2 = tw;
                            }
                            out.push(Operation::new("Tw", vec![w]));
                            out.push(Operation::new("Tc", vec![c]));
                            op = Operation::new("'", vec![s]);
                        }
                        if op.operator == "'" {
                            out.push(Operation::new("T*", vec![]));
                        }
                        let kern = if tw != 0.0 && now.1 != 0.0 && !r.two_in { -tw * 1000.0 / now.1 } else { 0.0 };
                        let parts = match op.operands.pop() {
                            Some(Object::Array(a)) => a,
                            Some(o) => vec![o],
                            None => Vec::new(),
                        };
                        op = Operation::new("TJ", vec![Object::Array(new_codes(parts, r, kern)?)]);
                        changed = true;
                    }
                }
                _ => {}
            }
            out.push(op);
        }
        if changed {
            lists::write(doc, *h, out, None).ok_or("the page text could not be written")?;
        }
    }
    Ok(())
}

fn new_codes(parts: Vec<Object>, r: &Recode, kern: f64) -> Result<Vec<Object>, String> {
    let mut new: Vec<Object> = Vec::with_capacity(parts.len());
    for o in parts {
        let Object::String(b, _) = o else {
            new.push(o);
            continue;
        };
        if r.two_in && b.len() % 2 != 0 {
            return Err("a string of a composite font with half a code".into());
        }
        let mut t: Vec<u8> = Vec::with_capacity(b.len() * 2);
        for c in b.chunks(if r.two_in { 2 } else { 1 }) {
            let old = c.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
            let n = *r.map.get(&old).ok_or("a letter that no text shows")?;
            t.extend_from_slice(&(n as u16).to_be_bytes());
            if old == 32 && kern != 0.0 {
                new.push(Object::String(std::mem::take(&mut t), lopdf::StringFormat::Literal));
                new.push(Object::Real(kern));
            }
        }
        if !t.is_empty() {
            new.push(Object::String(t, lopdf::StringFormat::Literal));
        }
    }
    Ok(new)
}

/// The fonts that hold something of the covered text: those that a covered letter used, and every font that shares an
/// object (the program, the table to Unicode) or its whole name, tag and all, with one of them.
fn kin(doc: &Document, fonts: &BTreeSet<ObjectId>, touched: BTreeSet<ObjectId>) -> BTreeSet<ObjectId> {
    let name = |f: ObjectId| doc.get_dictionary(f).ok().and_then(|d| d.get(b"BaseFont").ok()).map(|o| name_of(o).to_vec()).filter(|n| !n.is_empty());
    let all: Vec<(ObjectId, BTreeSet<ObjectId>, Option<Vec<u8>>)> = fonts.union(&touched).map(|f| (*f, lists::reach(doc, *f), name(*f))).collect();
    let mut out = touched;
    if super::planted("no_kin") {
        return out;
    }
    loop {
        let n = out.len();
        let parts: BTreeSet<ObjectId> = all.iter().filter(|a| out.contains(&a.0)).flat_map(|a| a.1.iter().copied()).collect();
        let names: BTreeSet<&Vec<u8>> = all.iter().filter(|a| out.contains(&a.0)).filter_map(|a| a.2.as_ref()).collect();
        out.extend(all.iter().filter(|a| a.1.iter().any(|p| parts.contains(p)) || a.2.as_ref().is_some_and(|x| names.contains(x))).map(|a| a.0));
        if out.len() == n {
            return out;
        }
    }
}

fn own_stream(doc: &mut Document, d: &mut Dictionary, k: &[u8], made: &mut Vec<ObjectId>) {
    if let Some(o @ Object::Stream(_)) = reference(d, k).and_then(|r| doc.get_object(r).ok()).cloned() {
        let id = doc.add_object(o);
        made.push(id);
        d.set(k.to_vec(), Object::Reference(id));
    }
}

fn own_description(doc: &mut Document, d: &mut Dictionary, made: &mut Vec<ObjectId>) {
    if let Some(mut x) = d.get(b"FontDescriptor").ok().and_then(|o| dict_of(doc, o)).cloned() {
        for k in [b"FontFile".as_slice(), b"FontFile2", b"FontFile3", b"CIDSet"] {
            own_stream(doc, &mut x, k, made);
        }
        let id = doc.add_object(Object::Dictionary(x));
        made.push(id);
        d.set("FontDescriptor", Object::Reference(id));
    }
}

/// A value that stands in an object of its own is written into the dictionary itself (streams stay where they are).
fn own_value(doc: &Document, d: &mut Dictionary, k: &[u8]) {
    if let Some(o) = reference(d, k).and_then(|r| doc.get_object(r).ok()).filter(|o| !matches!(o, Object::Stream(_))) {
        d.set(k.to_vec(), o.clone());
    }
}

/// Gives a font copies of its own of everything it is made of, so that it can be changed without another one. The
/// answer is the list of the new objects.
fn own_parts(doc: &mut Document, f: ObjectId) -> Vec<ObjectId> {
    let mut made = Vec::new();
    let Ok(mut fd) = doc.get_dictionary(f).cloned() else { return made };
    own_stream(doc, &mut fd, b"ToUnicode", &mut made);
    for k in [b"Encoding".as_slice(), b"Widths", b"DescendantFonts", b"CharProcs"] {
        own_value(doc, &mut fd, k);
    }
    if let Some(mut d) = fd.get(b"DescendantFonts").ok().and_then(|o| o.as_array().ok()).and_then(|a| a.first()).and_then(|o| dict_of(doc, o)).cloned() {
        own_description(doc, &mut d, &mut made);
        own_stream(doc, &mut d, b"CIDToGIDMap", &mut made);
        for k in [b"W".as_slice(), b"CIDSystemInfo"] {
            own_value(doc, &mut d, k);
        }
        let id = doc.add_object(Object::Dictionary(d));
        made.push(id);
        fd.set("DescendantFonts", Object::Array(vec![Object::Reference(id)]));
    } else {
        own_description(doc, &mut fd, &mut made);
    }
    if let Ok(o) = doc.get_object_mut(f) {
        *o = Object::Dictionary(fd);
    }
    made
}

/// Cuts every font of the document down to what is still shown and gives its letters new codes. All fonts, not only
/// those that the covered letters used: which ones these were would be seen from which ones were cut. The answer:
/// the pages (counted from 1) that have to become pictures because a font that holds something of the covered text
/// cannot be cut, and why. When there are any, the document is not finished.
pub fn cut_all(doc: &mut Document, touched: &BTreeSet<ObjectId>) -> BTreeMap<usize, String> {
    let dark = lists::tidy(doc);
    doc.prune_objects();
    let pages: BTreeMap<usize, ObjectId> = doc.get_pages().into_iter().map(|(n, p)| (n as usize, p)).collect();
    let holders = lists::holders(doc, &dark);
    let u = usage(doc, &holders);
    // a page that could not be read may show any font it leads to
    let unread: BTreeMap<usize, BTreeSet<ObjectId>> = dark.iter().filter_map(|n| Some((*n, lists::reach(doc, *pages.get(n)?)))).collect();
    let loose: BTreeSet<ObjectId> = unread.keys().filter_map(|n| pages.get(n)).flat_map(|p| lists::fonts_of(doc, *p)).collect();
    let fonts: BTreeSet<ObjectId> = u.first.iter().chain(&loose).copied().collect();
    let kin = kin(doc, &fonts, touched.iter().filter(|t| doc.objects.contains_key(t)).copied().collect());
    let mut out: BTreeMap<usize, String> = BTreeMap::new();
    for (n, r) in &unread {
        if r.iter().any(|f| kin.contains(f)) {
            out.insert(*n, "a page that could not be read and may show a font of the covered text".into());
        }
    }
    if !out.is_empty() {
        return out;
    }
    let mut new: BTreeMap<ObjectId, Recode> = BTreeMap::new();
    for (n, f) in u.first.iter().enumerate() {
        let before = doc.get_object(*f).ok().cloned();
        let made = own_parts(doc, *f);
        let done = if loose.contains(f) { Err("a font of a page that could not be read".to_string()) } else { cut(doc, *f, &u) };
        match done {
            Ok(r) => {
                fixed_tag(doc, *f, n);
                new.extend(r.map(|r| (*f, r)));
            }
            Err(why) => {
                // as it was
                if let (Some(b), Ok(o)) = (before, doc.get_object_mut(*f)) {
                    *o = b;
                }
                for id in made {
                    doc.objects.remove(&id);
                }
                if kin.contains(f) {
                    for (no, pid) in &pages {
                        if lists::reach(doc, *pid).contains(f) {
                            out.entry(*no).or_insert_with(|| why.clone());
                        }
                    }
                }
            }
        }
    }
    if out.is_empty() {
        if let Err(why) = recode(doc, &holders, &new) {
            out.extend(pages.keys().map(|n| (*n, why.clone())));
        }
    }
    out
}
