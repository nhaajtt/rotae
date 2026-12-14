//! Tests of the redaction: what was covered must be gone for two text readers and in every unpacked object, what was
//! not covered must stay real text, and each check is seen red on a planted fault.

use super::NO_VERIFY;
use super::*;
use crate::testdir::TestDir;
use lopdf::dictionary;

const W: f64 = 612.0;
const H: f64 = 792.0;

/// Width of a text in Helvetica at `size`.
fn hw(s: &str, size: f64) -> f64 {
    s.bytes().map(|b| std14::HELVETICA[(b - 32) as usize] as f64).sum::<f64>() / 1000.0 * size
}

struct Page {
    content: String,
    font: &'static str,
    widths: bool,
    rotate: Option<i64>,
    crop: Option<[i64; 4]>,
}

fn page(content: &str) -> Page {
    Page { content: content.into(), font: "Helvetica", widths: false, rotate: None, crop: None }
}

fn engine() {
    crate::engines::tools::set_bin_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join("bin"));
}

fn build(p: &Page) -> Vec<u8> {
    engine();
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut f = dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => p.font};
    if p.widths {
        f.set("FirstChar", 32);
        f.set("LastChar", 126);
        f.set("Widths", (32..127).map(|c| Object::Integer(std14::HELVETICA[c - 32] as i64)).collect::<Vec<_>>());
    }
    let font = doc.add_object(f);
    let c = doc.add_object(Stream::new(empty(), p.content.clone().into_bytes()));
    let mut pd = dictionary! {
        "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => c, "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}},
    };
    if let Some(r) = p.rotate {
        pd.set("Rotate", r);
    }
    if let Some(c) = p.crop {
        pd.set("CropBox", c.iter().map(|v| Object::Integer(*v)).collect::<Vec<_>>());
    }
    let pid = doc.add_object(pd);
    doc.objects.insert(pages, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![pid.into()], "Count" => 1}));
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    doc.trailer.set("Root", cat);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// A user-space rectangle (unrotated page) as the request's fractions of the page as shown.
fn frac(x0: f64, y0: f64, x1: f64, y1: f64) -> [f64; 4] {
    [x0 / W, (H - y1) / H, (x1 - x0) / W, (y1 - y0) / H]
}

fn req(rects: Vec<[f64; 4]>) -> Vec<Request> {
    vec![Request { page: 0, rects }]
}

fn unpack(pdf: &[u8]) -> Vec<u8> {
    let mut all = pdf.to_vec();
    if let Ok(doc) = Document::load_mem(pdf) {
        for o in doc.objects.values() {
            if let Object::Stream(s) = o {
                if let Ok(b) = s.decompressed_content() {
                    all.extend_from_slice(&b);
                }
            }
        }
    }
    all
}

fn dump(pdf: &[u8]) -> String {
    let d = Document::load_mem(pdf).unwrap();
    let id = *d.get_pages().values().next().unwrap();
    String::from_utf8_lossy(&d.get_page_content(id)).chars().take(400).collect()
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The word in a raw object: as written, as hex, and as UTF-16BE (plain and hex).
fn raw_has(pdf: &[u8], word: &str) -> bool {
    let all = unpack(pdf);
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let u16: Vec<u8> = word.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
    has(&all, word.as_bytes())
        || has(&all, hex(word.as_bytes()).as_bytes())
        || has(&all, &u16)
        || has(&all, hex(&u16).as_bytes())
        || has(&all.to_ascii_uppercase(), hex(word.as_bytes()).to_ascii_uppercase().as_bytes())
}

fn pdfium_text(pdf: &[u8]) -> String {
    engine();
    let doc = crate::engines::pdf::pdfium().unwrap().load_pdf_from_byte_slice(pdf, None).unwrap();
    doc.pages().iter().map(|p| p.text().map(|t| t.chars().iter().filter_map(|c| c.unicode_char()).collect::<String>()).unwrap_or_default()).collect::<Vec<_>>().join("\n")
}

/// The second text reader, poppler's pdftotext, when this PC has it.
fn poppler_text(pdf: &[u8]) -> Option<String> {
    let d = TestDir::new(&format!("redact-pt-{}", pdf.len()));
    let f = d.join("a.pdf");
    std::fs::write(&f, pdf).ok()?;
    let o = std::process::Command::new("pdftotext").arg(&f).arg("-").output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Which of the checks still find the word in the copy (empty when it is gone for all of them).
fn found_by(pdf: &[u8], word: &str) -> Vec<&'static str> {
    let mut v = vec![];
    if pdfium_text(pdf).contains(word) {
        v.push("pdfium");
    }
    if poppler_text(pdf).is_some_and(|t| t.contains(word)) {
        v.push("pdftotext");
    }
    if raw_has(pdf, word) {
        v.push("objects");
    }
    v
}

const LINE: &str = "BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET";

fn secret_box() -> [f64; 4] {
    let x0 = 72.0 + hw("Alpha ", 12.0);
    frac(x0 + 0.5, 695.0, x0 + hw("SECRET", 12.0) - 0.5, 712.0)
}

fn run_one(p: &Page, rects: Vec<[f64; 4]>) -> Outcome {
    redact(&build(p), &req(rects)).unwrap()
}

#[test]
fn a_covered_word_is_gone_and_the_rest_stays_text() {
    let o = run_one(&page(LINE), vec![secret_box()]);
    assert!(matches!(o.pages[0].kind, Kind::Text { letters, .. } if letters >= 6), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new());
    let t = pdfium_text(&o.pdf);
    assert!(t.contains("Alpha") && t.contains("Omega"), "the rest of the line is real text: {t:?}");
    if let Some(p) = poppler_text(&o.pdf) {
        assert!(p.contains("Alpha") && p.contains("Omega"));
    }
}

#[test]
fn letters_outside_the_box_are_not_touched() {
    let o = run_one(&page(LINE), vec![frac(500.0, 100.0, 560.0, 120.0)]);
    // a box over nothing: the instructions keep the same text, and nothing was cut
    assert!(matches!(o.pages[0].kind, Kind::Text { letters: 0, .. }));
    assert!(pdfium_text(&o.pdf).contains("Alpha SECRET Omega"));
}

#[test]
fn the_width_of_a_removed_letter_does_not_stay_behind() {
    // two different words of nearly the same length under the box give the same bytes in the copy
    let words = ["MARTIN", "SOLTAN", "NGUYEN", "JOHNSON", "KOWALS", "DAVIES", "MILLER", "WONG", "LEWIS", "SMITH", "TRAN", "GARCIA", "PATEL", "BROWN", "ROSSI"];
    let grid = |w: &str| (hw(w, 1000.0) / 100.0).round();
    let exact = |w: &str| hw(w, 1000.0);
    let mut pair = None;
    'a: for a in words {
        for b in words {
            if a < b && grid(a) == grid(b) && (exact(a) - exact(b)).abs() > 15.0 {
                pair = Some((a, b));
                break 'a;
            }
        }
    }
    let (a, b) = pair.expect("two words of different exact width in the same cell");
    let make = |w: &str| {
        let p = page(&format!("BT /F1 12 Tf 72 700 Td ({w} end) Tj ET"));
        let x0 = 72.0;
        let bx = frac(x0 - 1.0, 690.0, x0 + hw(w, 12.0) - 0.5, 715.0);
        run_one(&p, vec![bx])
    };
    let (oa, ob) = (make(a), make(b));
    let ca = unpack(&oa.pdf);
    let cb = unpack(&ob.pdf);
    let inner = |v: &[u8]| String::from_utf8_lossy(v).split("TJ").next().unwrap_or("").to_string();
    assert!(!ca.is_empty() && !cb.is_empty());
    assert_eq!(dump(&oa.pdf), dump(&ob.pdf), "{a} and {b} left different bytes");
    let _ = inner;
}

#[test]
fn kerning_and_spacing_inside_a_run_vanish() {
    let p = page("BT /F1 12 Tf 72 700 Td [(SEC) -37 (RET) 12 (WORD)] TJ ET");
    let bx = frac(71.0, 690.0, 72.0 + hw("SECRETWORD", 12.0) + 3.0, 715.0);
    let o = run_one(&p, vec![bx]);
    let c = String::from_utf8_lossy(&unpack(&o.pdf)).into_owned();
    assert!(!c.contains("-37") && !c.contains(" 12 (") && !c.contains("SEC"), "{c}");
}

#[test]
fn per_glyph_numbers_are_seen_red() {
    // planted fault: every removed letter leaves its own exact advance; the width test must catch it
    FAULT.with(|f| f.set("per_glyph"));
    let p = page(LINE);
    let o = run_one(&p, vec![secret_box()]);
    FAULT.with(|f| f.set(""));
    let good = run_one(&p, vec![secret_box()]);
    assert_ne!(o.pdf, good.pdf, "the planted fault changes the bytes");
    let c = String::from_utf8_lossy(&unpack(&o.pdf)).into_owned();
    assert!(c.matches('.').count() > String::from_utf8_lossy(&unpack(&good.pdf)).matches('.').count(), "single advances are visible in the fault");
}

#[test]
fn hidden_text_of_a_page_with_a_box_goes_entirely() {
    let p = page("BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET BT 3 Tr /F1 12 Tf 300 400 Td (HIDDENWORDS) Tj ET");
    let o = run_one(&p, vec![secret_box()]);
    assert!(matches!(o.pages[0].kind, Kind::Text { hidden_letters, .. } if hidden_letters == 11), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "HIDDENWORDS"), Vec::<&str>::new());
    FAULT.with(|f| f.set("keep_hidden"));
    let bad = run_one(&p, vec![secret_box()]);
    FAULT.with(|f| f.set(""));
    assert!(raw_has(&bad.pdf, "HIDDENWORDS"), "planted fault: hidden layer kept is seen");
}

#[test]
fn actual_text_in_the_instructions_goes() {
    let p = page("/Span <</ActualText (SECRETALT) /Alt (SECRETALT)>> BDC BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET EMC");
    let o = run_one(&p, vec![secret_box()]);
    assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "{:?}", o.pages);
    assert!(!raw_has(&o.pdf, "SECRETALT"));
    // kept ActualText is caught by the check on the copy (the page becomes a picture); with that check off it leaks
    FAULT.with(|f| f.set("keep_marked"));
    let caught = run_one(&p, vec![secret_box()]);
    assert!(matches!(caught.pages[0].kind, Kind::Picture { .. }));
    NO_VERIFY.with(|v| v.set(true));
    let bad = run_one(&p, vec![secret_box()]);
    NO_VERIFY.with(|v| v.set(false));
    FAULT.with(|f| f.set(""));
    assert!(raw_has(&bad.pdf, "SECRETALT"), "{:?} {}", bad.pages, dump(&bad.pdf));
}

#[test]
fn a_letter_left_behind_is_seen_every_run_and_the_page_becomes_a_picture() {
    // planted fault in the cutting: nothing is cut. The check on the copy must notice and make the page a picture.
    FAULT.with(|f| f.set("no_cut"));
    let o = run_one(&page(LINE), vec![secret_box()]);
    assert!(matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains("still readable")), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new());
    // with the check on the copy also broken the letters would stay: the check is what protects here
    FAULT.with(|f| f.set("no_cut"));
    let leaked = std::panic::catch_unwind(|| {
        // both faults at once need one name; the second is set through the verification switch below
        super::NO_VERIFY.with(|v| v.set(true));
        let o = run_one(&page(LINE), vec![secret_box()]);
        super::NO_VERIFY.with(|v| v.set(false));
        o
    });
    FAULT.with(|f| f.set(""));
    let o = leaked.unwrap();
    assert!(found_by(&o.pdf, "SECRET").contains(&"pdfium"), "without the check the planted fault leaks");
}

#[test]
fn a_font_without_widths_makes_the_page_a_picture() {
    let mut p = page(LINE);
    p.font = "Frutiger-Light";
    let o = run_one(&p, vec![secret_box()]);
    assert!(matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains("widths")), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "Alpha"), Vec::<&str>::new(), "a picture page holds no text");
}

#[test]
fn rotated_and_cropped_pages_are_placed_right() {
    // the box is given as fractions of the page as shown; with the page turned the same words must go
    for rot in [90, 180, 270] {
        let mut p = page(LINE);
        p.rotate = Some(rot);
        let (u, v) = (secret_box(), 0.0);
        let _ = v;
        // shown-space box for the SECRET word on the turned page
        let x0 = 72.0 + hw("Alpha ", 12.0);
        let (x0, x1, y0, y1) = (x0 + 0.5, x0 + hw("SECRET", 12.0) - 0.5, 695.0, 712.0);
        let (fx0, fx1, fy0, fy1) = (x0 / W, x1 / W, y0 / H, y1 / H); // user-space fractions, y from the bottom
        let b = match rot {
            90 => [fy0, fx0, fy1 - fy0, fx1 - fx0],
            180 => [1.0 - fx1, fy0, fx1 - fx0, fy1 - fy0],
            _ => [1.0 - fy1, 1.0 - fx1, fy1 - fy0, fx1 - fx0],
        };
        let _ = u;
        let o = run_one(&p, vec![b]);
        assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "rotate {rot}: {:?}", o.pages);
        assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new(), "rotate {rot}");
        let t = pdfium_text(&o.pdf);
        assert!(t.contains("Alpha"), "rotate {rot}: the rest stays text: {t:?} {:?}\n{}", o.pages, dump(&o.pdf));
    }
    let mut p = page(LINE);
    p.crop = Some([36, 36, 576, 756]);
    let (vw, vh) = (540.0, 720.0);
    let x0 = 72.0 + hw("Alpha ", 12.0) + 0.5;
    let b = [(x0 - 36.0) / vw, (756.0 - 712.0) / vh, (hw("SECRET", 12.0) - 1.0) / vw, 17.0 / vh];
    let o = run_one(&p, vec![b]);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new(), "crop box offset");
    assert!(pdfium_text(&o.pdf).contains("Omega"));
}

#[test]
fn the_original_is_only_read() {
    let d = TestDir::new("redact-orig");
    let src = d.join("a.pdf");
    let bytes = build(&page(LINE));
    std::fs::write(&src, &bytes).unwrap();
    let out = d.join("a-clean.pdf");
    redact_to_file(&src, &out, &req(vec![secret_box()])).unwrap();
    assert_eq!(std::fs::read(&src).unwrap(), bytes);
    assert!(out.exists() && !d.join("a-clean.part").exists());
}
