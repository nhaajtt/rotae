//! Widths and code sizes of the fonts a page uses. A font that cannot be read exactly is `None`: the caller
//! then makes the page a picture, because a glyph whose place is guessed may stay behind a box.

use super::std14;
use lopdf::{Dictionary, Document, Object};
use std::collections::BTreeMap;

pub struct Font {
    /// Bytes per character code: 1 for simple fonts, 2 for Identity-H composite fonts.
    pub two_byte: bool,
    widths: BTreeMap<u32, f64>,
    default_width: f64,
    std: Option<&'static [u16; 95]>,
    courier: bool,
    /// Only codes 32..=126 are known for a standard font without a width list.
    std_only: bool,
    /// A standard font with an encoding: the widths of all letters that the encoding names are in `widths`.
    named: bool,
    /// Per 1000 units of the font size.
    pub ascent: f64,
    pub descent: f64,
    /// Type3: glyph space to text space (the first number of the font matrix, times 1000).
    scale: f64,
    /// Codes that the table to Unicode maps to a space: they leave no letter for a reader to count.
    blank: std::collections::BTreeSet<u32>,
    /// Codes that the table to Unicode maps to U+0020: the space of the font.
    spaces: std::collections::BTreeSet<u32>,
    /// The font has a table to Unicode: it, not the code 32, says which codes are spaces.
    has_unicode: bool,
    /// Codes that the table to Unicode maps to more than one letter (a ligature such as "fi"), and how many.
    many: BTreeMap<u32, usize>,
    /// The codes of the marks after which a program may set a wider space (a full stop, a comma, a closing quote).
    stops: Codes,
}

fn num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

fn get<'a>(doc: &'a Document, d: &'a Dictionary, k: &[u8]) -> Option<&'a Object> {
    d.get(k).ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o)
}

fn std_name(base: &str) -> Option<(Option<&'static [u16; 95]>, bool)> {
    let b = base.split('+').next_back().unwrap_or(base).replace([' ', ','], "-").to_ascii_lowercase();
    let bold = b.contains("bold");
    let ital = b.contains("italic") || b.contains("oblique");
    if b.starts_with("courier") {
        return Some((None, true));
    }
    if b.starts_with("helvetica") || b == "arial" || b.starts_with("arial-") || b == "arialmt" || b.starts_with("arial,") {
        return Some((Some(if bold { &std14::HELVETICA_BOLD } else { &std14::HELVETICA }), false));
    }
    if b.starts_with("times") {
        let t = match (bold, ital) {
            (true, true) => &std14::TIMES_BOLDITALIC,
            (true, false) => &std14::TIMES_BOLD,
            (false, true) => &std14::TIMES_ITALIC,
            _ => &std14::TIMES_ROMAN,
        };
        return Some((Some(t), false));
    }
    None
}

fn desc_of<'a>(doc: &'a Document, d: &'a Dictionary) -> Option<&'a Dictionary> {
    get(doc, d, b"FontDescriptor").and_then(|o| o.as_dict().ok())
}

fn procs_draw_text(doc: &Document, f: &Dictionary) -> bool {
    let Some(Object::Dictionary(cp)) = get(doc, f, b"CharProcs") else { return true };
    cp.iter().any(|(_, v)| match doc.dereference(v) {
        Ok((_, Object::Stream(s))) => match s.decompressed_content_with_limit(1 << 20) {
            Ok(b) => b.windows(2).any(|w| w == b"Tj" || w == b"TJ") || b.windows(2).any(|w| w == b"BT"),
            Err(_) => true,
        },
        _ => true,
    })
}

impl Font {
    pub fn load(doc: &Document, f: &Dictionary) -> Option<Font> {
        let mut font = Self::load_widths(doc, f)?;
        font.has_unicode = matches!(get(doc, f, b"ToUnicode"), Some(Object::Stream(_)));
        (font.blank, font.spaces, font.many, font.stops) = blank_codes(doc, f);
        Some(font)
    }

    /// How many letters a reader finds for one code (a ligature gives two or three).
    pub fn letters(&self, code: u32) -> usize {
        self.many.get(&code).copied().unwrap_or(1)
    }

    /// Whether the code is a mark that ends a sentence or a part of it, or closes after one.
    pub fn is_stop(&self, code: u32) -> bool {
        if self.has_unicode {
            self.stops.contains(&code)
        } else {
            !self.two_byte && is_stop(code)
        }
    }

    pub fn is_blank(&self, code: u32) -> bool {
        if self.has_unicode {
            self.blank.contains(&code)
        } else {
            code == 32
        }
    }

    fn load_widths(doc: &Document, f: &Dictionary) -> Option<Font> {
        let sub = get(doc, f, b"Subtype").and_then(|o| o.as_name().ok()).unwrap_or(b"");
        let mut font = Font {
            two_byte: false,
            widths: BTreeMap::new(),
            default_width: 0.0,
            std: None,
            courier: false,
            std_only: false,
            named: false,
            ascent: 800.0,
            descent: -250.0,
            scale: 1.0,
            blank: Default::default(),
            spaces: Default::default(),
            has_unicode: false,
            many: BTreeMap::new(),
            stops: Codes::new(),
        };
        let set_asc = |font: &mut Font, d: Option<&Dictionary>| {
            if let Some(d) = d {
                if let Some(a) = get(doc, d, b"Ascent").and_then(num) {
                    font.ascent = a.clamp(750.0, 1000.0);
                }
                if let Some(a) = get(doc, d, b"Descent").and_then(num) {
                    font.descent = a.clamp(-500.0, -250.0);
                }
            }
        };
        match sub {
            b"Type0" => {
                match get(doc, f, b"Encoding") {
                    Some(Object::Name(n)) if n == b"Identity-H" => {}
                    _ => return None,
                }
                let Some(Object::Array(a)) = get(doc, f, b"DescendantFonts") else { return None };
                let Some(Object::Dictionary(cf)) = a.first().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) else { return None };
                font.two_byte = true;
                font.default_width = get(doc, cf, b"DW").and_then(num).unwrap_or(1000.0);
                set_asc(&mut font, desc_of(doc, cf));
                if let Some(Object::Array(w)) = get(doc, cf, b"W") {
                    let mut i = 0;
                    while i < w.len() {
                        let c = doc.dereference(&w[i]).ok().and_then(|(_, o)| num(o))?;
                        match w.get(i + 1).and_then(|o| doc.dereference(o).ok()).map(|(_, o)| o) {
                            Some(Object::Array(list)) => {
                                for (k, x) in list.iter().enumerate() {
                                    font.widths.insert(c as u32 + k as u32, doc.dereference(x).ok().and_then(|(_, o)| num(o))?);
                                }
                                i += 2;
                            }
                            Some(o2) => {
                                let last = num(o2)?;
                                let wd = w.get(i + 2).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| num(o))?;
                                if last < c || last - c > 70000.0 {
                                    return None;
                                }
                                for k in c as u32..=last as u32 {
                                    font.widths.insert(k, wd);
                                }
                                i += 3;
                            }
                            None => return None,
                        }
                    }
                }
                Some(font)
            }
            b"Type1" | b"TrueType" | b"MMType1" | b"Type3" => {
                let d = desc_of(doc, f);
                set_asc(&mut font, d);
                font.default_width = d.and_then(|d| get(doc, d, b"MissingWidth")).and_then(num).unwrap_or(0.0);
                if sub == b"Type3" {
                    if procs_draw_text(doc, f) {
                        return None;
                    }
                    let Some(Object::Array(m)) = get(doc, f, b"FontMatrix") else { return None };
                    font.scale = m.first().and_then(num)? * 1000.0;
                    font.default_width = 0.0;
                    font.ascent = 950.0;
                    font.descent = -300.0;
                }
                if let (Some(Object::Array(w)), Some(first)) = (get(doc, f, b"Widths"), get(doc, f, b"FirstChar").and_then(num)) {
                    for (k, x) in w.iter().enumerate() {
                        font.widths.insert(first as u32 + k as u32, doc.dereference(x).ok().and_then(|(_, o)| num(o))? * font.scale);
                    }
                    font.default_width *= font.scale;
                    return Some(font);
                }
                if sub == b"Type3" {
                    return None;
                }
                let base = get(doc, f, b"BaseFont").and_then(|o| o.as_name().ok()).map(|n| String::from_utf8_lossy(n).into_owned())?;
                let (t, courier) = std_name(&base)?;
                font.std = t;
                font.courier = courier;
                font.std_only = true;
                if get(doc, f, b"Encoding").is_some() {
                    // the encoding says which letter each code is; a code that it does not name has no known width
                    font.named = true;
                    let column = [&std14::HELVETICA, &std14::HELVETICA_BOLD, &std14::TIMES_ROMAN, &std14::TIMES_BOLD, &std14::TIMES_ITALIC, &std14::TIMES_BOLDITALIC];
                    let column = t.and_then(|t| column.iter().position(|c| std::ptr::eq(*c, t)));
                    for (code, c) in super::fontall::letters_by_encoding(doc, f) {
                        let wide = || std14::WIDE.binary_search_by_key(&c, |w| w.0).ok().map(|k| std14::WIDE[k].1);
                        let w = match (t, c) {
                            (None, _) if courier => Some(600),
                            (Some(t), ' '..='~') => Some(t[c as usize - 32]),
                            _ => column.and_then(|k| wide().map(|w| w[k])),
                        };
                        if let Some(w) = w {
                            font.widths.insert(code, w as f64);
                        }
                    }
                }
                Some(font)
            }
            _ => None,
        }
    }

    /// The width of the space of the font in thousandths (0 when it has none or the codes are not letters). With a
    /// table to Unicode the space is the code it maps to U+0020: in a font whose codes are numbered in the order the
    /// letters first appear, code 32 is some letter, and which one depends on the text before it.
    pub fn space_width(&self) -> f64 {
        if self.has_unicode {
            self.spaces.iter().find_map(|c| self.width(*c)).unwrap_or(0.0)
        } else if self.two_byte {
            0.0
        } else {
            self.width(32).unwrap_or(0.0)
        }
    }

    /// The advance of a code in thousandths of the font size, or None when it is not known exactly.
    pub fn width(&self, code: u32) -> Option<f64> {
        if let Some(w) = self.widths.get(&code) {
            return Some(*w);
        }
        if self.named {
            return None;
        }
        if self.std_only {
            // quote marks differ between encodings; anything beyond ASCII is not known here
            if !(32..=126).contains(&code) || code == 39 || code == 96 {
                return None;
            }
            return Some(if self.courier { 600.0 } else { self.std?[(code - 32) as usize] as f64 });
        }
        Some(self.default_width)
    }
}

type Codes = std::collections::BTreeSet<u32>;

/// The codes that the table to Unicode of a font maps to a space, those of them that map to U+0020, and those that
/// it maps to more than one letter (with how many letters other than spaces).
fn blank_codes(doc: &Document, f: &Dictionary) -> (Codes, Codes, BTreeMap<u32, usize>, Codes) {
    let (mut out, mut sp, mut many, mut stops) = (Codes::new(), Codes::new(), BTreeMap::new(), Codes::new());
    let Some(Object::Stream(st)) = get(doc, f, b"ToUnicode") else { return (out, sp, many, stops) };
    let Ok(bytes) = st.decompressed_content_with_limit(4 << 20) else { return (out, sp, many, stops) };
    let text = String::from_utf8_lossy(&bytes);
    let hex = |t: &str| t.strip_prefix('<').and_then(|t| t.strip_suffix('>')).and_then(|h| u32::from_str_radix(h, 16).ok());
    let toks: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            "beginbfchar" => {
                i += 1;
                while i + 1 < toks.len() && toks[i] != "endbfchar" {
                    if let Some(c) = hex(toks[i]) {
                        if let Some(n) = letters_of(toks[i + 1]).filter(|n| *n != 1) {
                            many.insert(c, n);
                        }
                    }
                    if let (Some(c), Some(u)) = (hex(toks[i]), hex(toks[i + 1])) {
                        if u == 0x20 || u == 0xA0 {
                            out.insert(c);
                        }
                        if u == 0x20 {
                            sp.insert(c);
                        }
                        if is_stop(u) {
                            stops.insert(c);
                        }
                    }
                    i += 2;
                }
            }
            "beginbfrange" => {
                i += 1;
                while i + 2 < toks.len() && toks[i] != "endbfrange" {
                    if let (Some(lo), Some(hi), Some(u)) = (hex(toks[i]), hex(toks[i + 1]), hex(toks[i + 2])) {
                        if hi >= lo && hi - lo < 70000 {
                            for k in 0..=(hi - lo) {
                                if u + k == 0x20 || u + k == 0xA0 {
                                    out.insert(lo + k);
                                }
                                if u + k == 0x20 {
                                    sp.insert(lo + k);
                                }
                                if is_stop(u + k) {
                                    stops.insert(lo + k);
                                }
                            }
                        }
                    }
                    i += 3;
                }
            }
            _ => i += 1,
        }
    }
    (out, sp, many, stops)
}

fn is_stop(u: u32) -> bool {
    char::from_u32(u).is_some_and(|c| ".,:;!?)]'\"\u{2019}\u{201D}\u{2026}".contains(c))
}

/// The letters other than spaces in a destination of a table to Unicode (`<00660069>` is two), when it is longer than
/// one letter.
fn letters_of(t: &str) -> Option<usize> {
    let h = t.strip_prefix('<')?.strip_suffix('>')?;
    if h.len() <= 4 || h.len() % 4 != 0 {
        return None;
    }
    let units: Vec<u16> = (0..h.len() / 4).map(|k| u16::from_str_radix(&h[k * 4..k * 4 + 4], 16).ok()).collect::<Option<_>>()?;
    Some(char::decode_utf16(units).filter_map(Result::ok).filter(|c| !c.is_whitespace() && !c.is_control()).count())
}
