//! Pictures, shapes, forms, comments and layers beside and under a covered name, and what a file holds outside its
//! pages. Two files that differ only in the name (or in the dots under the box) must give the same copy.

use super::tests::{engine, frac};
use super::*;
use lopdf::{dictionary, StringFormat};

const SIZE: f64 = 12.0;

fn width(s: &str) -> f64 {
    s.bytes().map(|c| std14::HELVETICA[c as usize - 32] as f64).sum::<f64>() * SIZE / 1000.0
}

/// What stands on the line: a word, or something drawn for the place (x, y) it has there.
enum Bit<'a> {
    Text(&'a str),
    Thing(f64, &'a dyn Fn(f64, f64) -> String),
}

/// One line with the words written one after the other, each placed by `place`.
fn line(bits: &[Bit], x0: f64, y: f64, place: &dyn Fn(&str, f64, f64) -> String) -> (String, Vec<f64>) {
    let (mut s, mut x, mut at) = (String::new(), x0, Vec::new());
    for b in bits {
        at.push(x);
        match b {
            Bit::Text(t) => {
                s += &place(t, x, y);
                x += width(t);
            }
            Bit::Thing(w, f) => {
                s += &f(x, y);
                x += w;
            }
        }
    }
    at.push(x);
    (s, at)
}

fn by_matrix(t: &str, x: f64, y: f64) -> String {
    format!("BT /F 12 Tf 1 0 0 1 {x:.3} {y:.3} Tm ({t}) Tj ET\n")
}

/// The same with a `cm` for every word, as some programs write it.
fn by_place(t: &str, x: f64, y: f64) -> String {
    format!("q 1 0 0 1 {x:.3} {y:.3} cm BT /F 12 Tf ({t}) Tj ET Q\n")
}

struct File {
    doc: Document,
    pages: ObjectId,
    kids: Vec<Object>,
    font: ObjectId,
}

impl File {
    fn new() -> File {
        engine();
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let widths = (32..127).map(|c| Object::Integer(std14::HELVETICA[c - 32] as i64)).collect::<Vec<_>>();
        let font = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding", "FirstChar" => 32, "LastChar" => 126, "Widths" => widths});
        File { doc, pages, kids: Vec::new(), font }
    }

    fn page(&mut self, content: &str, xo: &[(&str, ObjectId)], more: Dictionary) -> ObjectId {
        let c = self.doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
        let mut x = Dictionary::new();
        for (n, id) in xo {
            x.set(*n, Object::Reference(*id));
        }
        let mut res = dictionary! {"Font" => dictionary! {"F" => self.font}, "XObject" => x};
        let mut p = dictionary! {"Type" => "Page", "Parent" => self.pages, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Contents" => c};
        for (k, v) in more.iter() {
            if k.as_slice() == b"Properties" {
                res.set(k.clone(), v.clone());
            } else {
                p.set(k.clone(), v.clone());
            }
        }
        p.set("Resources", res);
        let id = self.doc.add_object(p);
        self.kids.push(Object::Reference(id));
        id
    }

    fn end(mut self, catalog: Dictionary) -> Vec<u8> {
        self.doc.objects.insert(self.pages, Object::Dictionary(dictionary! {"Type" => "Pages", "Count" => self.kids.len() as i64, "Kids" => self.kids}));
        let mut cat = dictionary! {"Type" => "Catalog", "Pages" => self.pages};
        for (k, v) in catalog.iter() {
            cat.set(k.clone(), v.clone());
        }
        let cat = self.doc.add_object(cat);
        self.doc.trailer.set("Root", cat);
        let mut v = Vec::new();
        self.doc.save_to(&mut v).unwrap();
        v
    }
}

fn over(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Request> {
    vec![Request { page: 0, rects: vec![frac(x0, y0, x1, y1)], whole_lines: false }]
}

fn go(pdf: &[u8], r: &[Request]) -> Outcome {
    redact(pdf, r).unwrap_or_else(|e| panic!("{e}"))
}

fn is_text(o: &Outcome) -> bool {
    o.pages.iter().all(|p| matches!(p.kind, Kind::Text { .. }))
}

/// Everything of a file, unpacked.
fn bytes_of(pdf: &[u8]) -> String {
    let mut all = String::from_utf8_lossy(pdf).into_owned();
    for o in Document::load_mem(pdf).unwrap().objects.values() {
        if let Object::Stream(s) = o {
            all += &String::from_utf8_lossy(&s.decompressed_content().unwrap_or_default());
        }
        all += &format!("{o:?}");
    }
    all
}

const NAMES: [&str; 5] = ["Dana", "Li", "Maximiliane", "Wolfgang", "Ann"];

/// Makes the file with a name in it, and the boxes over the name.
type Make<'a> = &'a dyn Fn(&str) -> (Vec<u8>, Vec<Request>);

/// Copies of the same file with other names: they must be equal and stay text; with the fault planted they must not be equal.
fn same(what: &str, fault: &'static str, make: Make) {
    let copies = || -> Vec<Outcome> { NAMES.iter().map(|n| make(n)).map(|(p, r)| go(&p, &r)).collect() };
    let all = copies();
    for (o, n) in all.iter().zip(NAMES) {
        assert!(is_text(o), "{what}, {n}: {:?}", o.pages);
        if o.pdf != all[0].pdf {
            let (a, b) = (page_text(&all[0].pdf), page_text(&o.pdf));
            panic!("{what}: the copy for {n} is another one than for {}\n{a}\n-----\n{b}", NAMES[0]);
        }
    }
    if !fault.is_empty() {
        FAULT.with(|f| f.set(fault));
        let bad = copies();
        FAULT.with(|f| f.set(""));
        assert!(bad.iter().any(|o| o.pdf != bad[0].pdf || !is_text(o)), "{what}: the planted fault {fault} is not seen");
    }
}

fn page_text(pdf: &[u8]) -> String {
    let d = Document::load_mem(pdf).unwrap();
    let p = d.get_pages()[&1];
    String::from_utf8_lossy(&d.get_page_content(p)).into_owned()
}

/// What draws a thing at a place.
type Draws<'a> = &'a dyn Fn(f64, f64) -> String;

/// A line "Signed by NAME and sent THING to the court" with lines around it.
fn letter(name: &str, thing: Option<(f64, Draws)>, mark: &dyn Fn(&[f64]) -> String, place: &dyn Fn(&str, f64, f64) -> String) -> (String, Vec<Request>) {
    let mut bits = vec![Bit::Text("Signed by "), Bit::Text(name), Bit::Text(" and "), Bit::Text("sent"), Bit::Text(" ")];
    if let Some((w, f)) = thing {
        bits.push(Bit::Thing(w, f));
    }
    bits.push(Bit::Text(" to the court"));
    let (s, at) = line(&bits, 72.0, 600.0, place);
    let first = line(&[Bit::Text("This line stands above and stays as it is for every name that is covered")], 72.0, 620.0, place).0;
    let last = line(&[Bit::Text("and this one stands below")], 72.0, 580.0, place).0;
    (format!("{first}{s}{}{last}", mark(&at)), over(at[1] + 0.2, 597.0, at[2] - 0.2, 610.0))
}

#[test]
fn words_that_are_each_placed_on_their_own() {
    same("a cm for every word", "keep_moves", &|n| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_place);
        let mut f = File::new();
        f.page(&c, &[], Dictionary::new());
        (f.end(Dictionary::new()), r)
    });
}

#[test]
fn a_mark_under_a_later_word_moves_with_the_word() {
    for (what, draw) in [
        ("an underline", &(|x: f64, w: f64| format!("{x:.3} 598 {w:.3} 0.6 re f\n")) as &dyn Fn(f64, f64) -> String),
        ("an underline with four sides", &|x, w| format!("{x:.3} 598 m {:.3} 598 l {:.3} 598.6 l {x:.3} 598.6 l h f\n", x + w, x + w)),
        ("an underline placed by a cm", &|x, w| format!("q 1 0 0 1 {x:.3} 598 cm 0 0 m {w:.3} 0 l S Q\n")),
        ("a wavy underline", &|x, w| format!("{x:.3} 598 m {:.3} 600 {:.3} 596 {:.3} 598 c S\n", x + w / 3.0, x + w * 2.0 / 3.0, x + w)),
    ] {
        same(what, if what.contains("wavy") { "keep_place" } else { "group_ends_only" }, &|n| {
            let (c, r) = letter(n, None, &|at| draw(at[3], at[4] - at[3]), &by_matrix);
            let mut f = File::new();
            f.page(&c, &[], Dictionary::new());
            (f.end(Dictionary::new()), r)
        });
    }
}

fn dots(doc: &mut Document, w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> ObjectId {
    let v: Vec<u8> = (0..w * h).flat_map(|i| f(i % w, i / w)).collect();
    doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8},
        v,
    ))
}

#[test]
fn a_small_picture_or_shape_in_the_line_moves_with_the_words() {
    let picture = |x: f64, y: f64| format!("q 9 0 0 9 {x:.3} {y:.3} cm /Im Do Q\n");
    let shape = |x: f64, y: f64| format!("{:.3} {y} m {:.3} {:.3} {:.3} {:.3} {x:.3} {:.3} c h f\n", x + 4.0, x + 9.0, y + 3.0, x + 7.0, y + 9.0, y + 5.0);
    let clipped = |x: f64, y: f64| format!("q {:.3} {:.3} 12 12 re W n q 9 0 0 9 {x:.3} {y:.3} cm /Im Do Q Q\n", x - 1.0, y - 1.0);
    for (what, f) in [("a picture", &picture as &dyn Fn(f64, f64) -> String), ("a shape", &shape), ("a picture in a frame that cuts nothing", &clipped)] {
        same(what, "keep_place", &|n| {
            let (c, r) = letter(n, Some((9.0, f)), &|_| String::new(), &by_matrix);
            let mut file = File::new();
            let im = dots(&mut file.doc, 9, 9, |x, y| [(x * 20) as u8, (y * 20) as u8, 90]);
            file.page(&c, &[("Im", im)], Dictionary::new());
            (file.end(Dictionary::new()), r)
        });
    }
}

fn form(doc: &mut Document, font: ObjectId, content: &str, more: Dictionary) -> ObjectId {
    let mut d = dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Resources" => dictionary! {"Font" => dictionary! {"F" => font}}};
    for (k, v) in more.iter() {
        d.set(k.clone(), v.clone());
    }
    doc.add_object(Stream::new(d, content.as_bytes().to_vec()))
}

#[test]
fn a_name_inside_a_form_is_covered_like_any_other() {
    let make = |n: &str, pages: usize| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_matrix);
        let mut f = File::new();
        let inner = form(&mut f.doc, f.font, &c, Dictionary::new());
        let outer = {
            let d = dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Matrix" => vec![1.into(), 0.into(), 0.into(), 1.into(), 0.into(), (-10).into()], "Group" => dictionary! {"S" => "Transparency", "I" => true}, "Resources" => dictionary! {"XObject" => dictionary! {"In" => inner}}};
            f.doc.add_object(Stream::new(d, b"q 1 0 0 1 0 10 cm /In Do Q".to_vec()))
        };
        for _ in 0..pages {
            f.page("/Out Do", &[("Out", outer)], Dictionary::new());
        }
        (f.end(Dictionary::new()), r)
    };
    same("a form in a form", "", &|n| make(n, 1));
    // the other page that draws the same form is not changed: it was not asked about
    let (pdf, r) = make("Wolfgang", 2);
    let o = go(&pdf, &r);
    assert!(is_text(&o) && o.pages.len() == 1, "{:?}", o.pages);
    let d = Document::load_mem(&o.pdf).unwrap();
    assert!(!page_text(&o.pdf).contains("Wolfgang") && d.get_pages().len() == 2);
    let t = pdfium_text(&o.pdf);
    assert!(!t[0].contains("Wolfgang") && t[1].contains("Wolfgang"), "{t:?}");
}

fn pdfium_text(pdf: &[u8]) -> Vec<String> {
    let d = crate::engines::pdf::pdfium().unwrap().load_pdf_from_byte_slice(pdf, None).unwrap();
    d.pages().iter().map(|p| p.text().unwrap().all()).collect()
}

#[test]
fn comments_fields_and_markings() {
    let make = |n: &str| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_matrix);
        let x0 = 72.0 + width("Signed by ");
        let x1 = x0 + width(n);
        let mut f = File::new();
        let font = f.font;
        // the highlight as readers write it: a group of its own that multiplies, as long as the name
        let gs = f.doc.add_object(dictionary! {"Type" => "ExtGState", "BM" => "Multiply"});
        let hl = f.doc.add_object(Stream::new(
            dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![Object::Real(x0 - 2.0), 597.into(), Object::Real(x1 + 2.0), 611.into()], "Group" => dictionary! {"S" => "Transparency"}, "Resources" => dictionary! {"ExtGState" => dictionary! {"G" => gs}}},
            format!("/G gs 1 1 0 rg {x0:.3} 597 m {:.3} 601 {:.3} 607 {x0:.3} 611 c {x1:.3} 611 l {:.3} 607 {:.3} 601 {x1:.3} 597 c f", x0 - 2.0, x0 - 2.0, x1 + 2.0, x1 + 2.0).into_bytes(),
        ));
        let look = |doc: &mut Document, t: &str, w: i64| {
            doc.add_object(Stream::new(
                dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), w.into(), 20.into()], "Resources" => dictionary! {"Font" => dictionary! {"F" => font}}},
                format!("/Tx BMC q 1 1 {} 18 re W n BT /F 12 Tf 2 5 Td ({t}) Tj ET Q EMC", w - 2).into_bytes(),
            ))
        };
        let field = look(&mut f.doc, &format!("Tenant {n}"), 200);
        let note = look(&mut f.doc, "see the file", 100);
        let s = |t: &str| Object::String(t.as_bytes().to_vec(), StringFormat::Literal);
        let annots = vec![
            Object::Dictionary(
                dictionary! {"Type" => "Annot", "Subtype" => "Highlight", "Rect" => vec![Object::Real(x0 - 2.0), 597.into(), Object::Real(x1 + 2.0), 611.into()], "Contents" => s(&format!("is it {n}?")), "T" => s("the author"), "AP" => dictionary! {"N" => hl}},
            ),
            Object::Dictionary(
                dictionary! {"Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => s("tenant"), "V" => s(n), "Rect" => vec![72.into(), 500.into(), 272.into(), 520.into()], "AP" => dictionary! {"N" => field}},
            ),
            Object::Dictionary(
                dictionary! {"Type" => "Annot", "Subtype" => "FreeText", "Contents" => s("see the file"), "Rect" => vec![72.into(), 450.into(), 172.into(), 470.into()], "AP" => dictionary! {"N" => note}},
            ),
            Object::Dictionary(
                dictionary! {"Type" => "Annot", "Subtype" => "Link", "Rect" => vec![72.into(), 400.into(), 172.into(), 420.into()], "A" => dictionary! {"S" => "URI", "URI" => s(&format!("https://example.org/{n}"))}},
            ),
            Object::Dictionary(
                dictionary! {"Type" => "Annot", "Subtype" => "Text", "F" => 2, "Contents" => s(&format!("hidden {n}")), "Rect" => vec![300.into(), 400.into(), 320.into(), 420.into()]},
            ),
        ];
        f.page(&c, &[], dictionary! {"Annots" => annots});
        let mut r = r;
        let a = 74.0 + width("Tenant ");
        r[0].rects.push(frac(a + 0.2, 502.0, a + width(n) - 0.2, 518.0));
        (f.end(Dictionary::new()), r)
    };
    same("comments and fields", "keep_highlight", &make);
    let (pdf, r) = make("Wolfgang");
    let o = go(&pdf, &r);
    let all = bytes_of(&o.pdf);
    assert!(!all.contains("Wolfgang") && !all.contains("author") && !all.contains("Annot"), "{:?}", o.removed);
    let t = &pdfium_text(&o.pdf)[0];
    assert!(t.contains("see the file"), "{t}\n{:?}", o.pages);
    for w in ["the links", "form fields", "comments", "a marking"] {
        assert!(o.removed.iter().any(|g| g.contains(w)), "{w}: {:?}", o.removed);
    }
}

#[test]
fn what_stands_in_a_layer_that_is_switched_off_goes() {
    let make = |n: &str| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_matrix);
        let mut f = File::new();
        let on = f.doc.add_object(dictionary! {"Type" => "OCG", "Name" => Object::string_literal("shown")});
        let off = f.doc.add_object(dictionary! {"Type" => "OCG", "Name" => Object::string_literal(format!("draft of {n}"))});
        let c = format!("/OC /L1 BDC {c}EMC /OC /L2 BDC BT /F 12 Tf 72 500 Td (first written by {n}) Tj ET EMC");
        f.page(&c, &[], dictionary! {"Properties" => dictionary! {"L1" => on, "L2" => off}});
        let p = dictionary! {"OCGs" => vec![on.into(), off.into()], "D" => dictionary! {"OFF" => vec![off.into()]}};
        (f.end(dictionary! {"OCProperties" => p}), r)
    };
    same("a layer that is off", "keep_layers", &make);
    let (pdf, r) = make("Wolfgang");
    let o = go(&pdf, &r);
    assert!(!bytes_of(&o.pdf).contains("Wolfgang") && !bytes_of(&o.pdf).contains("draft"));
    assert!(o.removed.iter().any(|g| g.contains("layers")), "{:?}", o.removed);
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pack {
    Bits,
    Grey,
    Colour,
    Photo,
    /// A photo that stores one colour for four dots.
    PhotoSmall,
}

/// A sheet of 300 x 120 dots with stripes; inside the window 100..180 x 40..72 stands something else for each `mark`.
fn sheet(doc: &mut Document, mark: u32, pack: Pack) -> ObjectId {
    let (w, h) = (300usize, 120usize);
    let at = |x: usize, y: usize| -> [u8; 3] {
        if (100..180).contains(&x) && (40..72).contains(&y) {
            let k = (x as u32 / 5 + (y as u32 / 4) * (mark + 1) + mark * 7) % 5;
            return if k < 2 { [(40 * mark) as u8, 0, 0] } else { [255, 255, (255 - 30 * mark) as u8] };
        }
        if y % 20 < 4 && x % 30 < 24 {
            [0, 0, 60]
        } else {
            [255, 250, 240]
        }
    };
    let grey = |p: [u8; 3]| ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8;
    let (space, bits, filter, data): (&str, i64, Option<&str>, Vec<u8>) = match pack {
        Pack::Bits => {
            let mut v = vec![0u8; w.div_ceil(8) * h];
            (0..w * h).filter(|i| grey(at(i % w, i / w)) > 128).for_each(|i| v[(i / w) * w.div_ceil(8) + (i % w) / 8] |= 0x80 >> (i % w % 8));
            ("DeviceGray", 1, None, v)
        }
        Pack::Grey => ("DeviceGray", 8, None, (0..w * h).map(|i| grey(at(i % w, i / w))).collect()),
        Pack::Colour => ("DeviceRGB", 8, None, (0..w * h).flat_map(|i| at(i % w, i / w)).collect()),
        Pack::Photo => {
            let mut v = Vec::new();
            let raw: Vec<u8> = (0..w * h).flat_map(|i| at(i % w, i / w)).collect();
            ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 80).encode(&raw, w as u32, h as u32, ::image::ExtendedColorType::Rgb8).unwrap();
            ("DeviceRGB", 8, Some("DCTDecode"), v)
        }
        Pack::PhotoSmall => ("DeviceRGB", 8, Some("DCTDecode"), small_jpeg(w, h, &at)),
    };
    let mut d = dictionary! {"Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => space, "BitsPerComponent" => bits};
    if let Some(f) = filter {
        d.set("Filter", f);
    }
    doc.add_object(Stream::new(d, data))
}

/// A JPEG whose colours are stored at half the size both ways (the encoder of the tests writes full size only, so the
/// file is put together from blocks of one value each: that is all the test needs).
fn small_jpeg(w: usize, h: usize, at: &dyn Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
    let mut v: Vec<u8> = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];
    v.extend([0xFF, 0xDB, 0, 67, 0]);
    v.extend([8u8; 64]);
    v.extend([0xFF, 0xC0, 0, 17, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, 3, 1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0]);
    // the first table: the number of bits of a value, each code four bits long; the second: only "end of the block"
    v.extend([0xFF, 0xC4, 0, 19 + 12, 0x00, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    v.extend(0..12u8);
    v.extend([0xFF, 0xC4, 0, 19 + 1, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    v.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
    let mean = |x0: usize, y0: usize, n: usize, f: &dyn Fn([f64; 3]) -> f64| -> i32 {
        let mut s = 0.0;
        for y in y0..y0 + n {
            for x in x0..x0 + n {
                s += f(at(x.min(w - 1), y.min(h - 1)).map(|c| c as f64));
            }
        }
        // the first value of a block is eight times its mean, divided by the table
        (s / (n * n) as f64 - 128.0).round() as i32
    };
    let (mut acc, mut n) = (0u32, 0u32);
    let mut put = |v: &mut Vec<u8>, code: u32, len: u32| {
        acc = (acc << len) | code;
        n += len;
        while n >= 8 {
            let b = (acc >> (n - 8)) as u8;
            v.push(b);
            if b == 0xFF {
                v.push(0);
            }
            n -= 8;
            acc &= (1 << n) - 1;
        }
    };
    let mut last = [0i32; 3];
    for my in (0..h).step_by(16) {
        for mx in (0..w).step_by(16) {
            let y = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            let cb = |c: [f64; 3]| 128.0 - 0.168736 * c[0] - 0.331264 * c[1] + 0.5 * c[2];
            let cr = |c: [f64; 3]| 128.0 + 0.5 * c[0] - 0.418688 * c[1] - 0.081312 * c[2];
            let blocks = [
                (0, mean(mx, my, 8, &y)),
                (0, mean(mx + 8, my, 8, &y)),
                (0, mean(mx, my + 8, 8, &y)),
                (0, mean(mx + 8, my + 8, 8, &y)),
                (1, mean(mx, my, 16, &cb)),
                (2, mean(mx, my, 16, &cr)),
            ];
            for (c, dc) in blocks {
                let d = dc - last[c];
                last[c] = dc;
                let len = 32 - d.unsigned_abs().leading_zeros();
                put(&mut v, len, 4);
                if len > 0 {
                    put(&mut v, if d > 0 { d as u32 } else { (d + (1 << len) - 1) as u32 }, len);
                }
                put(&mut v, 0, 1);
            }
        }
    }
    put(&mut v, 0x7F, 7);
    v.extend([0xFF, 0xD9]);
    v
}

/// A page that shows the sheet at 450 x 180 points, and the box over the window in it.
fn scan(mark: u32, pack: Pack, below: &str, above: &str, pages: usize) -> (Vec<u8>, Vec<Request>) {
    let mut f = File::new();
    let im = sheet(&mut f.doc, mark, pack);
    for _ in 0..pages {
        f.page(&format!("{below}q 450 0 0 180 72 500 cm /Im Do Q\n{above}"), &[("Im", im)], Dictionary::new());
    }
    // 1.5 points a dot; the window with a dot to spare
    (f.end(Dictionary::new()), over(72.0 + 98.0 * 1.5, 680.0 - 74.0 * 1.5, 72.0 + 182.0 * 1.5, 680.0 - 38.0 * 1.5))
}

#[test]
fn dots_under_a_box_go_from_the_picture() {
    for pack in [Pack::Bits, Pack::Grey, Pack::Colour, Pack::Photo, Pack::PhotoSmall] {
        let copies = || -> Vec<Outcome> { (0..4).map(|m| scan(m, pack, "", "", 1)).map(|(p, r)| go(&p, &r)).collect() };
        let all = copies();
        for (k, o) in all.iter().enumerate() {
            assert!(matches!(o.pages[0].kind, Kind::Text { pictures_cut: 1, boxes_as_drawn: 1, .. }), "{pack:?} {k}: {:?}", o.pages);
            assert!(o.pdf == all[0].pdf, "{pack:?}: the copy of sheet {k} is another one");
        }
        FAULT.with(|f| f.set("keep_dots"));
        let bad = copies();
        FAULT.with(|f| f.set(""));
        assert!(bad.iter().any(|o| o.pdf != bad[0].pdf), "{pack:?}: the planted fault is not seen");
    }
}

#[test]
fn a_picture_on_two_pages_is_changed_on_one() {
    let (pdf, r) = scan(1, Pack::Colour, "", "", 2);
    let o = go(&pdf, &r);
    let shown = |pdf: &[u8], i: usize| render_grey(pdf, i).unwrap();
    assert_eq!(shown(&pdf, 1), shown(&o.pdf, 1));
    assert_ne!(shown(&pdf, 0), shown(&o.pdf, 0));
}

#[test]
fn the_text_layer_of_a_scan_goes() {
    // drawn invisible over the picture, or drawn plainly below it; the words lie a little beside what they name
    for (below, above, fault) in
        [("", "BT 3 Tr /F 12 Tf 200 640 Td (NAME stood here) Tj ET\n", "keep_hidden"), ("BT /F 12 Tf 200 640 Td (NAME stood here) Tj ET\n", "", "keep_below")]
    {
        let make = |n: &str| {
            let (pdf, r) = scan(2, Pack::Bits, &below.replace("NAME", n), &above.replace("NAME", n), 1);
            go(&pdf, &r)
        };
        let (a, b) = (make("Dana"), make("Maximiliane"));
        assert!(is_text(&a) && a.pdf == b.pdf && !pdfium_text(&a.pdf)[0].contains("stood"), "{:?} {:?}", a.pages, pdfium_text(&a.pdf));
        FAULT.with(|f| f.set(fault));
        let (a, b) = (make("Dana"), make("Maximiliane"));
        FAULT.with(|f| f.set(""));
        assert!(a.pdf != b.pdf, "the planted fault {fault} is not seen");
    }
}

#[test]
fn the_outline_of_a_thing_in_its_mask_goes_too() {
    let make = |mark: u32| {
        let mut f = File::new();
        let im = dots(&mut f.doc, 60, 40, |x, y| if (20..40).contains(&x) && (10..30).contains(&y) { [mark as u8 * 50, 9, 9] } else { [200, 220, 240] });
        let m = f.doc.add_object(Stream::new(
            dictionary! {"Type" => "XObject", "Subtype" => "Image", "Width" => 60, "Height" => 40, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8},
            (0..2400u32).map(|i| if (20..40).contains(&(i % 60)) && (10..30).contains(&(i / 60)) && (i / 3 + mark).is_multiple_of(4) { 0 } else { 255 }).collect(),
        ));
        f.doc.get_object_mut(im).unwrap().as_stream_mut().unwrap().dict.set("SMask", m);
        f.page("q 300 0 0 200 100 400 cm /Im Do Q", &[("Im", im)], Dictionary::new());
        go(&f.end(Dictionary::new()), &over(198.0, 448.0, 302.0, 552.0))
    };
    let (a, b) = (make(1), make(2));
    assert!(is_text(&a) && a.pdf == b.pdf, "{:?}", a.pages);
}

#[test]
fn a_picture_behind_the_text_stays_when_it_shows_nothing_there() {
    let make = |n: &str, ink: bool| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_matrix);
        let mut f = File::new();
        let im = dots(&mut f.doc, 100, 100, |x, y| if y < 5 || ink && y == 24 && x < 60 { [20, 60, 20] } else { [230, 240, 230] });
        f.page(&format!("q 612 0 0 792 0 0 cm /Im Do Q {c}"), &[("Im", im)], Dictionary::new());
        (f.end(Dictionary::new()), r)
    };
    same("a coloured ground", "", &|n| make(n, false));
    let (pdf, r) = make("Dana", true);
    let o = go(&pdf, &r);
    assert!(matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains("under a covered text") && reason.contains("covered whole")), "{:?}", o.pages);
}

#[test]
fn a_gradient_behind_the_text_stays_and_one_that_ends_there_does_not() {
    let make = |n: &str, part: bool| {
        let (c, r) = letter(n, None, &|_| String::new(), &by_matrix);
        let mut f = File::new();
        let clip = if part { "90 590 80 30 re W n" } else { "40 500 532 200 re W n" };
        let id = f.page(&format!("q {clip} /Sh sh Q {c}"), &[], Dictionary::new());
        let sh = dictionary! {"ShadingType" => 2, "ColorSpace" => "DeviceRGB", "Coords" => vec![0.into(), 0.into(), 612.into(), 0.into()], "Extend" => vec![true.into(), true.into()], "Function" => dictionary! {"FunctionType" => 2, "Domain" => vec![0.into(), 1.into()], "N" => 1, "C0" => vec![1.into(), Object::Real(0.9), Object::Real(0.8)], "C1" => vec![Object::Real(0.8), Object::Real(0.9), 1.into()]}};
        f.doc.get_dictionary_mut(id).unwrap().get_mut(b"Resources").unwrap().as_dict_mut().unwrap().set("Shading", dictionary! {"Sh" => sh});
        (f.end(Dictionary::new()), r)
    };
    same("a gradient as the ground", "", &|n| make(n, false));
    // it ends where its clip ends: without it the whole page would have the ground
    FAULT.with(|f| f.set("gradient_ends"));
    let (pdf, r) = make("Dana", false);
    let o = go(&pdf, &r);
    FAULT.with(|f| f.set(""));
    assert!(matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains("did not look the same")), "{:?}", o.pages);
    let (pdf, r) = make("Dana", true);
    assert!(!is_text(&go(&pdf, &r)));
}

#[test]
fn a_drawing_wholly_under_a_box_goes() {
    // a signature in curves; the box holds no letter
    let make = |k: f64| {
        let mut f = File::new();
        let c = format!("{}2 w 110 310 m {:.2} 350 {:.2} 290 190 {:.2} c S\n", by_matrix("The signature stands below", 72.0, 400.0), 120.0 + k, 150.0 + k, 320.0 + k / 9.0);
        f.page(&c, &[], Dictionary::new());
        go(&f.end(Dictionary::new()), &over(100.0, 280.0, 210.0, 360.0))
    };
    let (a, b) = (make(3.0), make(17.0));
    assert!(is_text(&a) && a.pdf == b.pdf && !page_text(&a.pdf).contains(" c"), "{:?}\n{}", a.pages, page_text(&a.pdf));
    FAULT.with(|f| f.set("keep_drawing"));
    let (a, b) = (make(3.0), make(17.0));
    FAULT.with(|f| f.set(""));
    assert!(!is_text(&a) || a.pdf != b.pdf);
}

#[test]
fn nothing_outside_the_pages_stays() {
    let (c, r) = letter("Wolfgang", None, &|_| String::new(), &by_matrix);
    let mut f = File::new();
    let secret = || Object::string_literal("Wolfgang");
    let stream = |doc: &mut Document, d: Dictionary| doc.add_object(Stream::new(d, b"about Wolfgang".to_vec()));
    let meta = stream(&mut f.doc, dictionary! {"Type" => "Metadata", "Subtype" => "XML"});
    let thumb = stream(&mut f.doc, dictionary! {"Width" => 7, "Height" => 2, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8});
    let attached = stream(&mut f.doc, dictionary! {"Type" => "EmbeddedFile"});
    let spec = f.doc.add_object(dictionary! {"Type" => "Filespec", "F" => secret(), "EF" => dictionary! {"F" => attached}});
    let js = f.doc.add_object(dictionary! {"S" => "JavaScript", "JS" => Object::string_literal("app.alert('Wolfgang')")});
    let xfa = stream(&mut f.doc, Dictionary::new());
    let sig = f.doc.add_object(dictionary! {"Type" => "Sig", "Name" => secret(), "Contents" => secret()});
    let sig_field = f.doc.add_object(dictionary! {"FT" => "Sig", "T" => secret(), "V" => sig});
    let im = dots(&mut f.doc, 8, 8, |x, _| [x as u8, 0, 0]);
    {
        let d = &mut f.doc.get_object_mut(im).unwrap().as_stream_mut().unwrap().dict;
        d.set("Metadata", meta);
        d.set("OPI", dictionary! {"2.0" => dictionary! {"F" => Object::string_literal("Wolfgang.tif")}});
        d.set("Alternates", vec![Object::Dictionary(dictionary! {"Image" => thumb})]);
        d.set("Measure", dictionary! {"R" => Object::string_literal("Wolfgang")});
    }
    let page = f.page(&format!("{c}q 30 0 0 30 72 300 cm /Im Do Q"), &[("Im", im)], dictionary! {"Thumb" => thumb, "Metadata" => meta, "PieceInfo" => dictionary! {"App" => dictionary! {"Private" => secret()}}, "AA" => dictionary! {"O" => js}, "AF" => vec![spec.into()], "Unknown" => secret(), "TemplateInstantiated" => "Wolfgang"});
    let dest = vec![Object::Reference(page), "Fit".into()];
    let thread = f.doc.add_object(dictionary! {"Type" => "Thread", "I" => dictionary! {"Title" => secret()}});
    let item = f.doc.add_object(dictionary! {"Title" => secret(), "Dest" => dest.clone()});
    let tree = f.doc.add_object(dictionary! {"Type" => "StructElem", "ActualText" => secret()});
    let pdf = f.end(dictionary! {
        "Metadata" => meta,
        "OpenAction" => js,
        "AA" => dictionary! {"WC" => js},
        "Names" => dictionary! {"Dests" => dictionary! {"Names" => vec![secret(), Object::Array(dest)]}, "EmbeddedFiles" => dictionary! {"Names" => vec![secret(), spec.into()]}, "JavaScript" => dictionary! {"Names" => vec![secret(), js.into()]}},
        "Collection" => dictionary! {"D" => secret()},
        "AcroForm" => dictionary! {"XFA" => xfa, "Fields" => vec![sig_field.into()], "SigFlags" => 3},
        "Perms" => dictionary! {"DocMDP" => sig},
        "Threads" => vec![thread.into()],
        "Outlines" => dictionary! {"First" => item, "Last" => item},
        "StructTreeRoot" => dictionary! {"K" => tree},
        "PageLabels" => dictionary! {"Nums" => vec![0.into(), Object::Dictionary(dictionary! {"P" => secret()})]},
        "Lang" => Object::string_literal("en-Wolfgang"),
        "ViewerPreferences" => dictionary! {"DisplayDocTitle" => true}
    });
    let o = go(&pdf, &r);
    assert!(is_text(&o), "{:?}", o.pages);
    let all = bytes_of(&o.pdf);
    assert!(!all.contains("Wolfgang"), "{}", &all[all.find("Wolfgang").map_or(0, |i| i.saturating_sub(300))..].chars().take(400).collect::<String>());
    for w in ["attached", "scripts", "signature", "XFA", "destinations", "outline", "structure", "XMP", "threads", "opened"] {
        assert!(o.removed.iter().any(|g| g.contains(w)), "{w} is not listed: {:?}", o.removed);
    }
}
