//! Files built the way Word builds them: fonts and states are named by the number of their object, objects are made
//! when they are first needed, marks are numbered through the page, and two fonts share one program. A covered name
//! with a letter that the plain font cannot show brings one more font, so every later name and number is another one.

use super::tests::{engine, frac};
use super::*;
use lopdf::dictionary;

/// The synthetic font with a table of codes: every letter is the glyph of its own number.
fn program() -> Vec<u8> {
    let d = fontcut::synthetic(128);
    let n = u16::from_be_bytes([d[4], d[5]]) as usize;
    let mut tabs: Vec<([u8; 4], Vec<u8>)> = (0..n)
        .map(|i| {
            let r = &d[12 + i * 16..28 + i * 16];
            let (off, len) = (u32::from_be_bytes(r[8..12].try_into().unwrap()) as usize, u32::from_be_bytes(r[12..16].try_into().unwrap()) as usize);
            (r[..4].try_into().unwrap(), d[off..off + len].to_vec())
        })
        .collect();
    let mut cmap: Vec<u8> = Vec::new();
    for v in [0u16, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 126, 0xFFFF, 0, 32, 0xFFFF, 0, 1, 0, 0] {
        cmap.extend(v.to_be_bytes());
    }
    tabs.push((*b"cmap", cmap));
    tabs.sort_by_key(|t| t.0);
    let mut out = vec![0u8, 1, 0, 0, 0, tabs.len() as u8, 0, 0, 0, 0, 0, 0];
    let mut at = 12 + tabs.len() * 16;
    let mut body = Vec::new();
    for (t, d) in &tabs {
        out.extend(t);
        out.extend([0u8; 4]);
        out.extend((at as u32).to_be_bytes());
        out.extend((d.len() as u32).to_be_bytes());
        body.extend(d);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        at = 12 + tabs.len() * 16 + body.len();
    }
    out.extend(body);
    out
}

/// What a file is made with.
#[derive(Default, Clone, Copy)]
struct Kind2 {
    /// The second font (two-byte codes) cannot be cut.
    odd: bool,
    /// Page 2 shows a letter with the second font.
    again: bool,
    /// The program is of a kind that cannot be cut.
    type1: bool,
    /// The program is a Type 1 program that holds the letters of the document and no other, as TeX embeds them.
    tex: bool,
    /// The fonts are not in the file, and all letters are in the plain one.
    outside: bool,
    /// The font is chosen before the text object, without a `q` around it.
    loose: bool,
}

const SIZE: f64 = 12.0;

fn width(s: &str) -> f64 {
    s.len() as f64 * 0.6 * SIZE
}

struct Maker {
    doc: Document,
    res: [Dictionary; 2],
    page: usize,
    plain: Option<(ObjectId, Vec<u8>)>,
    second: Option<(ObjectId, Vec<u8>)>,
    italic: Option<(ObjectId, Vec<u8>)>,
    file: Option<ObjectId>,
    state: Option<(ObjectId, Vec<u8>)>,
    fonts: usize,
    marks: usize,
    used: std::collections::BTreeSet<u8>,
    letters: Vec<u8>,
    kind: Kind2,
}

impl Maker {
    fn desc(&mut self, name: &str) -> ObjectId {
        let ff = match self.file {
            Some(f) => f,
            None => {
                let p = if self.kind.tex { type1::tests::sample(&self.letters) } else { program() };
                let mut s = Stream::new(Dictionary::new(), p.clone());
                s.dict.set("Length1", p.len() as i64);
                let f = self.doc.add_object(s);
                self.file = Some(f);
                f
            }
        };
        if self.kind.outside {
            return self.doc.add_object(dictionary! {"Type" => "FontDescriptor", "FontName" => name, "Flags" => 32, "Ascent" => 800, "Descent" => -200});
        }
        let key = if self.kind.type1 || self.kind.tex { "FontFile" } else { "FontFile2" };
        self.doc.add_object(dictionary! {"Type" => "FontDescriptor", "FontName" => name, "Flags" => 32, "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()], "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "AvgWidth" => 440, "StemV" => 80, key => ff})
    }

    fn name(&mut self) -> Vec<u8> {
        self.fonts += 1;
        format!("F{}", self.fonts).into_bytes()
    }

    fn simple(&mut self, name: &str) -> (ObjectId, Vec<u8>) {
        let d = self.desc(name);
        // the list of widths is set when the file is closed, like the last letter
        let f = self.doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "TrueType", "BaseFont" => name, "Encoding" => "WinAnsiEncoding", "FontDescriptor" => d});
        (f, self.name())
    }

    fn composite(&mut self) -> (ObjectId, Vec<u8>) {
        let d = self.desc("ABCDEE+Foo");
        let cid = self
            .doc
            .add_object(dictionary! {"Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "ABCDEE+Foo", "CIDToGIDMap" => "Identity", "FontDescriptor" => d, "DW" => 600});
        let tu = self.doc.add_object(Stream::new(Dictionary::new(), b"begincmap\n1 beginbfrange\n<0020> <007E> <0020>\nendbfrange\nendcmap\n".to_vec()));
        let enc = if self.kind.odd { "Identity-V" } else { "Identity-H" };
        let f = self.doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type0", "BaseFont" => "ABCDEE+Foo", "Encoding" => enc, "DescendantFonts" => vec![Object::Reference(cid)], "ToUnicode" => tu});
        (f, self.name())
    }

    /// One run of text in one font (0 plain, 1 second, 2 italic) with its mark.
    fn run(&mut self, out: &mut String, font: usize, text: &str, x: f64, y: f64) {
        if self.state.is_none() {
            let id = self.doc.add_object(dictionary! {"Type" => "ExtGState", "ca" => 1});
            self.state = Some((id, format!("GS{}", id.0).into_bytes()));
        }
        let have = [&self.plain, &self.second, &self.italic][font].clone();
        let (id, name) = match have {
            Some(h) => h,
            None => {
                let h = match font {
                    0 => self.simple("ABCDEE+Foo"),
                    1 => self.composite(),
                    _ => self.simple("ABCDEE+Foo,Italic"),
                };
                *[&mut self.plain, &mut self.second, &mut self.italic][font] = Some(h.clone());
                h
            }
        };
        self.used.extend(text.bytes());
        let (gid, gname) = self.state.clone().unwrap();
        for (k, n, v) in [("Font", &name, id), ("ExtGState", &gname, gid)] {
            if !self.res[self.page].has(k.as_bytes()) {
                self.res[self.page].set(k, Dictionary::new());
            }
            self.res[self.page].get_mut(k.as_bytes()).unwrap().as_dict_mut().unwrap().set(n.clone(), Object::Reference(v));
        }
        let t = if font == 1 { format!("<{}>", text.bytes().map(|b| format!("{:04X}", b)).collect::<String>()) } else { format!("({text})") };
        let n = |v: &Vec<u8>| String::from_utf8(v.clone()).unwrap();
        let k = self.marks;
        self.marks += 1;
        let (name, gname) = (n(&name), n(&gname));
        let new = if self.kind.loose {
            format!("/{name} {SIZE} Tf\n/{gname} gs\nBT\n1 0 0 1 {x:.2} {y:.2} Tm\n[{t}] TJ\nET\n")
        } else {
            format!("/P <</MCID {k}/Lang (en)>> BDC q\n0 0 612 792 re\nW* n\nBT\n/{name} {SIZE} Tf\n1 0 0 1 {x:.2} {y:.2} Tm\n/{gname} gs\n0 g\n[{t}] TJ\nET\nQ\nEMC\n")
        };
        *out += &new;
    }
}

/// The file with a name in it: capital letters of the name come out in the second font. The box over the name.
fn file(name: &str, kind: Kind2) -> (Vec<u8>, Vec<[f64; 4]>) {
    let mut m = Maker {
        doc: Document::with_version("1.5"),
        res: [Dictionary::new(), Dictionary::new()],
        page: 0,
        plain: None,
        second: None,
        italic: None,
        file: None,
        state: None,
        fonts: 0,
        marks: 0,
        used: Default::default(),
        letters: format!("{name} thereportofthisyearisreadythetenantsignsitandsendsitherenotethatstandsbelowsecondsheethasnonameonitonly")
            .bytes()
            .collect::<std::collections::BTreeSet<u8>>()
            .into_iter()
            .collect(),
        kind,
    };
    let pages = m.doc.new_object_id();
    let mut c = [String::new(), String::new()];
    let mut p1 = String::new();
    m.run(&mut p1, 0, "the report of this year is ready", 72.0, 700.0);
    m.run(&mut p1, 0, "the tenant ", 72.0, 684.0);
    let x0 = 72.0 + width("the tenant ");
    let mut x = x0;
    for ch in name.chars() {
        let t = ch.to_string();
        m.run(&mut p1, if ch.is_ascii_uppercase() && !kind.outside && !kind.tex { 1 } else { 0 }, &t, x, 684.0);
        x += width(&t);
    }
    m.run(&mut p1, 0, " signs it and sends it here", x, 684.0);
    m.run(&mut p1, 2, "a note that stands below", 72.0, 668.0);
    c[0] = p1;
    m.page = 1;
    m.marks = 0;
    let mut p2 = String::new();
    m.run(&mut p2, 0, "the second sheet has no name on it", 72.0, 700.0);
    m.run(&mut p2, 2, "only a note", 72.0, 684.0);
    if kind.again {
        m.run(&mut p2, 1, "B", 72.0, 668.0);
    }
    c[1] = p2;
    // the ends of the widths are those of the letters that the document needed
    let (lo, hi) = (*m.used.first().unwrap() as i64, *m.used.last().unwrap() as i64);
    for f in [m.plain.clone(), m.italic.clone()].into_iter().flatten() {
        let d = m.doc.get_dictionary_mut(f.0).unwrap();
        d.set("FirstChar", lo);
        d.set("LastChar", hi);
        d.set("Widths", (lo..=hi).map(|_| Object::Integer(600)).collect::<Vec<_>>());
    }
    let mut kids = Vec::new();
    for (i, c) in c.into_iter().enumerate() {
        let id = m.doc.add_object(Stream::new(Dictionary::new(), c.into_bytes()));
        kids.push(Object::Reference(m.doc.add_object(
            dictionary! {"Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Contents" => id, "Resources" => m.res[i].clone()},
        )));
    }
    m.doc.objects.insert(pages, Object::Dictionary(dictionary! {"Type" => "Pages", "Count" => 2, "Kids" => kids}));
    let cat = m.doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    m.doc.trailer.set("Root", cat);
    let mut v = Vec::new();
    m.doc.save_to(&mut v).unwrap();
    (v, vec![[x0 + 0.1, 680.0, x - 0.1, 694.0]])
}

fn copy(name: &str, kind: Kind2) -> Outcome {
    engine();
    let (pdf, bx) = file(name, kind);
    redact(&pdf, &[Request { page: 0, rects: bx.iter().map(|b| frac(b[0], b[1], b[2], b[3])).collect(), whole_lines: false }]).unwrap_or_else(|e| panic!("{name}: {e}"))
}

const NAMES: [&str; 6] = ["dana", "Dana", "QX", "zed", "maximiliane", "ZoE"];

fn equal(kind: Kind2) -> Vec<String> {
    let first = copy(NAMES[0], kind);
    NAMES[1..].iter().filter(|n| copy(n, kind).pdf != first.pdf).map(|n| n.to_string()).collect()
}

#[test]
fn a_font_that_only_the_covered_name_needed_leaves_no_trace() {
    for kind in [Kind2::default(), Kind2 { again: true, ..Default::default() }, Kind2 { loose: true, ..Default::default() }, Kind2 { outside: true, ..Default::default() }] {
        let o = copy("Dana", kind);
        assert_eq!(o.pages.len(), 1, "{:?}", o.pages);
        assert!(matches!(o.pages[0].kind, super::Kind::Text { .. }), "{:?}", o.pages);
        assert_eq!(equal(kind), Vec::<String>::new(), "copies that differ from the one of {}", NAMES[0]);
    }
    for fault in ["old_names", "old_numbers", "keep_marked", "old_ends", "idle_settings"] {
        FAULT.with(|f| f.set(fault));
        // the order of the objects changes when a later page needs the font of the name too
        let bad = equal(Kind2 { again: fault == "old_numbers", loose: fault == "idle_settings", outside: fault == "old_ends", ..Default::default() });
        FAULT.with(|f| f.set(""));
        assert!(!bad.is_empty(), "the planted fault {fault} is not seen");
    }
}

#[test]
fn a_type_1_program_keeps_nothing_that_only_the_name_needed() {
    let kind = Kind2 { tex: true, ..Default::default() };
    let o = copy("Dana", kind);
    assert!(matches!(&o.pages[..], [PageOutcome { page: 1, kind: super::Kind::Text { .. } }]), "{:?}", o.pages);
    assert_eq!(equal(kind), Vec::<String>::new(), "copies that differ from the one of {}", NAMES[0]);
    FAULT.with(|f| f.set("whole_program"));
    let bad = equal(kind);
    FAULT.with(|f| f.set(""));
    assert!(!bad.is_empty(), "the planted fault is not seen");
}

/// Whether the outline of a letter stands in some font program of a file.
fn holds_outline(pdf: &[u8], c: u8) -> bool {
    let n = fontcut::outline_of(c as usize);
    Document::load_mem(pdf)
        .unwrap()
        .objects
        .values()
        .any(|o| matches!(o, Object::Stream(s) if s.decompressed_content().is_ok_and(|b| b.windows(n.len()).any(|w| w == n.as_slice()))))
}

#[test]
fn a_font_that_shares_its_program_with_a_covered_one_keeps_nothing_of_the_name() {
    // page 2 shows the second font, page 1 covers letters of the plain one, and both have one program
    let kind = Kind2 { again: true, ..Default::default() };
    let o = copy("qz", kind);
    assert!(holds_outline(&file("qz", kind).0, b'q'));
    assert!(!holds_outline(&o.pdf, b'q') && !holds_outline(&o.pdf, b'z') && holds_outline(&o.pdf, b'B'), "{:?}", o.pages);
    // when that second font cannot be cut, the page that shows it becomes a picture, though it has no box
    let odd = Kind2 { again: true, odd: true, ..Default::default() };
    let o = copy("qz", odd);
    assert!(!holds_outline(&o.pdf, b'q'), "{:?}", o.pages);
    assert!(
        matches!(&o.pages[..], [PageOutcome { page: 1, kind: super::Kind::Text { .. } }, PageOutcome { page: 2, kind: super::Kind::Picture { reason } }] if reason.contains("no box")),
        "{:?}",
        o.pages
    );
    FAULT.with(|f| f.set("no_kin"));
    let bad = copy("qz", odd);
    FAULT.with(|f| f.set(""));
    assert!(holds_outline(&bad.pdf, b'q'), "the planted fault is not seen: {:?}", bad.pages);
}

#[test]
fn a_font_that_cannot_be_cut_goes_from_every_page_that_shows_it() {
    let o = copy("qz", Kind2 { type1: true, ..Default::default() });
    assert!(o.pages.len() == 2 && o.pages.iter().all(|p| matches!(&p.kind, super::Kind::Picture { reason } if reason.contains("Type 1"))), "{:?}", o.pages);
    assert!(!holds_outline(&o.pdf, b'q') && !holds_outline(&o.pdf, b't'));
}
