//! CFF font programs (what Typst, TeX through dvipdfmx, LuaTeX and InDesign embed) cut down to the glyphs that some
//! text still shows. The subsetter writes a CID-keyed program without subroutines (a subroutine could hold a piece of
//! a covered letter), with the glyphs in the order it is given. Here, after it: the six capitals that makers put before
//! a font name ("ABCDEF+") become fixed, and the box of the font is that of the glyphs that stay, so that neither says
//! which letters the covered text had.

use std::ops::Range;

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// The CFF program of an embedded font: bare, or the table of an OpenType program.
pub fn program_of(data: &[u8]) -> Result<Vec<u8>, String> {
    match data.get(..4) {
        Some(b"OTTO") | Some([0, 1, 0, 0]) => {
            super::fontcut::sfnt_table(data, b"CFF ").map(<[u8]>::to_vec).ok_or_else(|| "an OpenType font program without CFF outlines".to_string())
        }
        Some([1, _, _, _]) => Ok(data.to_vec()),
        _ => Err("a CFF font program that cannot be read".into()),
    }
}

/// A bare CFF program as an OpenType font with that one table: what the subsetter reads.
fn wrap(cff: &[u8]) -> Vec<u8> {
    let mut out = b"OTTO".to_vec();
    for v in [1u16, 16, 0, 0] {
        out.extend(v.to_be_bytes());
    }
    out.extend(b"CFF ");
    for v in [0u32, 28, cff.len() as u32] {
        out.extend(v.to_be_bytes());
    }
    out.extend(cff);
    out
}

/// An INDEX at `p`: the byte ranges of its entries, and where it ends.
fn index(d: &[u8], p: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let n = be16(d, p)? as usize;
    if n == 0 {
        return Some((Vec::new(), p + 2));
    }
    let os = *d.get(p + 2)? as usize;
    if !(1..=4).contains(&os) {
        return None;
    }
    let off = |i: usize| -> Option<usize> {
        let s = p + 3 + i * os;
        Some(d.get(s..s + os)?.iter().fold(0usize, |a, b| (a << 8) | *b as usize))
    };
    let base = p + 3 + (n + 1) * os - 1;
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (base + off(i)?, base + off(i + 1)?);
        if b < a || b > d.len() {
            return None;
        }
        v.push(a..b);
    }
    Some((v, base + off(n)?))
}

/// An INDEX of one entry.
fn index_of_one(data: &[u8]) -> Vec<u8> {
    let end = data.len() + 1;
    let os = (1..=4).find(|k| end < 1usize << (8 * k)).unwrap_or(4);
    let mut out = vec![0, 1, os as u8];
    for v in [1usize, end] {
        out.extend(&v.to_be_bytes()[std::mem::size_of::<usize>() - os..]);
    }
    out.extend(data);
    out
}

/// The entries of a DICT: the byte ranges of the operands of each, and its operator (two-byte ones as 1200 + the second).
type Entries = Vec<(Vec<Range<usize>>, u16)>;

fn dict(d: &[u8]) -> Option<Entries> {
    let mut out = Vec::new();
    let mut args = Vec::new();
    let mut p = 0;
    while p < d.len() {
        let start = p;
        match d[p] {
            12 => {
                out.push((std::mem::take(&mut args), 1200 + *d.get(p + 1)? as u16));
                p += 2;
                continue;
            }
            b @ 0..=21 => {
                out.push((std::mem::take(&mut args), b as u16));
                p += 1;
                continue;
            }
            28 => p += 3,
            29 => p += 5,
            30 => {
                p += 1;
                loop {
                    let x = *d.get(p)?;
                    p += 1;
                    if x & 0x0f == 0x0f || x >> 4 == 0x0f {
                        break;
                    }
                }
            }
            32..=246 => p += 1,
            247..=254 => p += 2,
            _ => return None,
        }
        if p > d.len() {
            return None;
        }
        args.push(start..p);
    }
    args.is_empty().then_some(out)
}

fn int(b: &[u8]) -> Option<i64> {
    Some(match *b.first()? {
        v @ 32..=246 => v as i64 - 139,
        v @ 247..=250 => (v as i64 - 247) * 256 + *b.get(1)? as i64 + 108,
        v @ 251..=254 => -(v as i64 - 251) * 256 - *b.get(1)? as i64 - 108,
        28 => i16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as i64,
        29 => i32::from_be_bytes(b.get(1..5)?.try_into().ok()?) as i64,
        _ => return None,
    })
}

fn real(b: &[u8]) -> Option<f64> {
    if *b.first()? != 30 {
        return int(b).map(|v| v as f64);
    }
    let mut s = String::new();
    for x in &b[1..] {
        for n in [x >> 4, x & 0x0f] {
            match n {
                0..=9 => s.push((b'0' + n) as char),
                0xa => s.push('.'),
                0xb => s.push('E'),
                0xc => s.push_str("E-"),
                0xe => s.push('-'),
                0xf => return s.parse().ok(),
                _ => return None,
            }
        }
    }
    None
}

fn int5(v: i64) -> Option<[u8; 5]> {
    let b = i32::try_from(v).ok()?.to_be_bytes();
    Some([29, b[0], b[1], b[2], b[3]])
}

/// The tag of six capitals before a name ("ABCDEF+Name") becomes "AAAAAA", in place.
fn fix_tags(d: &mut [u8], entries: &[Range<usize>]) {
    for r in entries {
        let e = &mut d[r.clone()];
        if e.len() > 7 && e[6] == b'+' && e[..6].iter().all(u8::is_ascii_uppercase) {
            e[..6].copy_from_slice(b"AAAAAA");
        }
    }
}

/// The program with a new FontBBox. The Top DICT grows or shrinks, so every offset from the start of the program
/// that points behind it is moved: those in the Top DICT, and the Private dicts of the font dicts (which must be
/// written in five bytes, as the subsetter does, to be moved in place).
fn with_box(cff: &[u8], bbox: [i64; 4]) -> Option<Vec<u8>> {
    let (_, after_names) = index(cff, *cff.get(2)? as usize)?;
    let (tops, after_top) = index(cff, after_names)?;
    if tops.len() != 1 {
        return None;
    }
    let top = &cff[tops[0].clone()];
    let entries = dict(top)?;
    let build = |delta: i64| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for (args, op) in &entries {
            match op {
                5 => {
                    for v in bbox {
                        out.extend(int5(v)?);
                    }
                }
                15..=17 | 1236 | 1237 => {
                    let [a] = args.as_slice() else { return None };
                    let v = int(&top[a.clone()])?;
                    // charset and encoding 0, 1 and 2 are names of predefined tables, not offsets
                    let v = if (*op == 15 || *op == 16) && v <= 2 { v } else { v + delta };
                    out.extend(int5(v)?);
                }
                18 => {
                    let [s, o] = args.as_slice() else { return None };
                    out.extend(int5(int(&top[s.clone()])?)?);
                    out.extend(int5(int(&top[o.clone()])? + delta)?);
                }
                _ => args.iter().for_each(|a| out.extend(&top[a.clone()])),
            }
            if *op >= 1200 {
                out.extend([12, (op - 1200) as u8]);
            } else {
                out.push(*op as u8);
            }
        }
        Some(out)
    };
    let delta = index_of_one(&build(0)?).len() as i64 - (after_top - after_names) as i64;
    let mut out = cff[..after_names].to_vec();
    out.extend(index_of_one(&build(delta)?));
    out.extend(&cff[after_top..]);
    let fd_array = entries.iter().find(|e| e.1 == 1236).and_then(|(a, _)| a.first()).and_then(|a| int(&top[a.clone()]));
    if let Some(at) = fd_array {
        let (fds, _) = index(&out, usize::try_from(at + delta).ok()?)?;
        for r in fds {
            let fd = out[r.clone()].to_vec();
            for (args, op) in dict(&fd)? {
                if op != 18 {
                    continue;
                }
                let [_, o] = args.as_slice() else { return None };
                if o.len() != 5 || fd[o.start] != 29 {
                    return None;
                }
                let v = int5(int(&fd[o.clone()])? + delta)?;
                out[r.start + o.start..r.start + o.end].copy_from_slice(&v);
            }
        }
    }
    Some(out)
}

struct Nop;
impl ttf_parser::OutlineBuilder for Nop {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// The glyph number of every character id of a CID-keyed program (for one that is not, a character id is the glyph
/// number), and how many glyphs it has.
pub fn glyphs_of_cids(cff: &[u8]) -> Result<(std::collections::BTreeMap<u32, u16>, u16), String> {
    let t = ttf_parser::cff::Table::parse(cff).ok_or("a CFF font program that cannot be read")?;
    let n = t.number_of_glyphs();
    let mut m = std::collections::BTreeMap::new();
    for g in 0..n {
        let cid = t.glyph_cid(ttf_parser::GlyphId(g)).unwrap_or(g);
        if m.insert(cid as u32, g).is_some() {
            return Err("a CFF font program that names one character twice".into());
        }
    }
    Ok((m, n))
}

/// A program cut down to the glyphs `gids` (old numbers, none of them 0, each once): glyph k of the new program is
/// `gids[k - 1]`, glyph 0 is the empty one. Also returns the box of the glyphs that stay, in thousandths of the size.
pub fn cut(cff: &[u8], gids: &[u16]) -> Result<(Vec<u8>, [f64; 4]), String> {
    let bad = || "a CFF font program that cannot be cut".to_string();
    let mut remap = subsetter::GlyphRemapper::new();
    for (k, g) in gids.iter().enumerate() {
        if *g == 0 || remap.remap(*g) as usize != k + 1 {
            return Err(bad());
        }
    }
    let out = subsetter::subset(&wrap(cff), 0, &remap).map_err(|_| bad())?;
    let mut new = super::fontcut::sfnt_table(&out, b"CFF ").ok_or_else(bad)?.to_vec();
    // the names (Name INDEX and String INDEX) without the tag of the maker
    let (names, after_names) = index(&new, *new.get(2).ok_or_else(bad)? as usize).ok_or_else(bad)?;
    let (tops, after_top) = index(&new, after_names).ok_or_else(bad)?;
    let (strings, _) = index(&new, after_top).ok_or_else(bad)?;
    fix_tags(&mut new, &names);
    fix_tags(&mut new, &strings);
    // the scale of the glyphs: one matrix for all, without turn or shift
    let t = ttf_parser::cff::Table::parse(&new).ok_or_else(bad)?;
    let m = t.matrix();
    if m.ky != 0.0 || m.kx != 0.0 || m.tx != 0.0 || m.ty != 0.0 || m.sx <= 0.0 || m.sy <= 0.0 {
        return Err("a CFF font program with a turned or shifted matrix".into());
    }
    let top = &new[tops.first().ok_or_else(bad)?.clone()];
    let entries = dict(top).ok_or_else(bad)?;
    if let Some(at) = entries.iter().find(|e| e.1 == 1236).and_then(|(a, _)| a.first()).and_then(|a| int(&top[a.clone()])) {
        let (fds, _) = index(&new, at as usize).ok_or_else(bad)?;
        for r in fds {
            let fd = &new[r];
            for (args, op) in dict(fd).ok_or_else(bad)? {
                let v: Vec<f64> = args.iter().map(|a| real(&fd[a.clone()])).collect::<Option<_>>().ok_or_else(bad)?;
                if op == 1207 && v != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
                    return Err("a CFF font program with a matrix of its own for some glyphs".into());
                }
            }
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for g in 1..=gids.len() as u16 {
        match t.outline(ttf_parser::GlyphId(g), &mut Nop) {
            Ok(r) => {
                x0 = x0.min(r.x_min as i64);
                y0 = y0.min(r.y_min as i64);
                x1 = x1.max(r.x_max as i64);
                y1 = y1.max(r.y_max as i64);
            }
            Err(e) if format!("{e:?}") == "ZeroBBox" => {}
            Err(_) => return Err(bad()),
        }
    }
    let bbox = if x0 > x1 { [0, 0, 0, 0] } else { [x0, y0, x1, y1] };
    let (sx, sy) = (m.sx as f64 * 1000.0, m.sy as f64 * 1000.0);
    let new = with_box(&new, bbox).ok_or_else(bad)?;
    Ok((new, [bbox[0] as f64 * sx, bbox[1] as f64 * sy, bbox[2] as f64 * sx, bbox[3] as f64 * sy].map(|v| (v * 1000.0).round() / 1000.0)))
}
