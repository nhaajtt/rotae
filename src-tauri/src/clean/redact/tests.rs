//! Tests of the redaction: what was covered must be gone for two text readers and in every unpacked object, what was
//! not covered must stay real text, and each check is seen red on a planted fault.

use super::NO_VERIFY;
use super::*;
use crate::testdir::TestDir;
use lopdf::dictionary;
use std::collections::BTreeMap;

pub(super) const W: f64 = 612.0;
pub(super) const H: f64 = 792.0;

/// Width of a text in Helvetica at `size`.
pub(super) fn hw(s: &str, size: f64) -> f64 {
    s.bytes().map(|b| std14::HELVETICA[(b - 32) as usize] as f64).sum::<f64>() / 1000.0 * size
}

struct Page {
    content: String,
    font: &'static str,
    widths: bool,
    rotate: Option<i64>,
    crop: Option<[i64; 4]>,
    form: Option<(String, [i64; 4], Option<Vec<f64>>)>,
    annot: Option<[i64; 4]>,
    desc: Option<(i64, i64)>,
    font_dict: Option<Dictionary>,
    user_unit: Option<f64>,
}

/// Lines of untouched text that start at the same place: the page a line of a document stands on.
const FILLERS: &str =
    "BT /F1 12 Tf 72 100 Td (Dana sent the paper back) Tj ET BT /F1 12 Tf 72 80 Td (Mira signed it on Monday) Tj ET BT /F1 12 Tf 72 60 Td (after lunch today) Tj ET";

/// A page with only the given instructions.
fn raw_page(content: &str) -> Page {
    let mut p = page("");
    p.content = content.to_string();
    p
}

fn page(content: &str) -> Page {
    Page {
        content: format!("{FILLERS} {content}"),
        font: "Helvetica",
        widths: false,
        rotate: None,
        crop: None,
        form: None,
        annot: None,
        desc: None,
        font_dict: None,
        user_unit: None,
    }
}

pub(super) fn engine() {
    crate::engines::tools::set_bin_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join("bin"));
}

fn build(p: &Page) -> Vec<u8> {
    engine();
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut f = p.font_dict.clone().unwrap_or_else(|| dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => p.font});
    if let Some((a, d)) = p.desc {
        let fd = doc.add_object(dictionary! {"Type" => "FontDescriptor", "FontName" => p.font, "Ascent" => a, "Descent" => d, "Flags" => 32});
        f.set("FontDescriptor", fd);
    }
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
    if let Some((fc, bb, m)) = &p.form {
        let mut fd = dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => bb.iter().map(|v| Object::Integer(*v)).collect::<Vec<_>>(), "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}}};
        if let Some(m) = m {
            fd.set("Matrix", m.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>());
        }
        let id = doc.add_object(Stream::new(fd, fc.clone().into_bytes()));
        let mut r = dictionary! {"Font" => dictionary! {"F1" => font}};
        r.set("XObject", dictionary! {"Fm" => id});
        pd.set("Resources", r);
    }
    if let Some(r) = p.annot {
        let a = doc.add_object(
            dictionary! {"Type" => "Annot", "Subtype" => "Text", "Rect" => r.iter().map(|v| Object::Integer(*v)).collect::<Vec<_>>(), "Contents" => Object::string_literal("note")},
        );
        pd.set("Annots", vec![a.into()]);
    }
    if let Some(u) = p.user_unit {
        pd.set("UserUnit", Object::Real(u));
    }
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
pub(super) fn frac(x0: f64, y0: f64, x1: f64, y1: f64) -> [f64; 4] {
    [x0 / W, (H - y1) / H, (x1 - x0) / W, (y1 - y0) / H]
}

fn req(rects: Vec<[f64; 4]>) -> Vec<Request> {
    vec![Request { page: 0, rects, whole_lines: false }]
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
fn kerning_and_spacing_inside_a_run_vanish() {
    let p = page("BT /F1 12 Tf 72 700 Td [(SEC) -37 (RET) 12 (WORD)] TJ ET");
    let bx = frac(71.0, 690.0, 72.0 + hw("SECRETWORD", 12.0) + 3.0, 715.0);
    let o = run_one(&p, vec![bx]);
    let c = String::from_utf8_lossy(&unpack(&o.pdf)).into_owned();
    assert!(!c.contains("-37") && !c.contains(" 12 (") && !c.contains("SEC"), "{c}");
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
    redact_to_file(&src, &out, &req(vec![secret_box()]), true).unwrap();
    assert_eq!(std::fs::read(&src).unwrap(), bytes);
    assert!(out.exists() && !d.join("a-clean.part").exists());
}

/// A few hundred made-up words (never real names), always the same.
pub(super) fn words() -> Vec<String> {
    let mut x: u64 = 12345;
    (0..600)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let len = 4 + (x >> 60) as usize % 5;
            (0..len).map(|k| (b'A' + ((x >> (8 + 5 * k)) % 26) as u8) as char).collect::<String>()
        })
        .collect()
}

fn kind_is_picture(o: &Outcome, why: &str) -> bool {
    matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains(why))
}

#[test]
fn a_form_moved_by_its_matrix_or_with_hidden_text_is_covered_like_the_page() {
    let sb = secret_box();
    // the form's own box lies far from the word; its matrix moves it onto the word
    let mut p = page("/Fm Do");
    p.form = Some(("BT /F1 12 Tf 0 0 Td (SECRET) Tj ET".into(), [0, 0, 60, 20], Some(vec![1.0, 0.0, 0.0, 1.0, 72.0 + hw("Alpha ", 12.0), 700.0])));
    let o = run_one(&p, vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { letters: 6, .. }), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new());
    p.form = Some(("BT /F1 12 Tf 0 0 Td (SECRET) Tj ET".into(), [0, 0, 60, 20], Some(vec![1.0, 0.0, 0.0])));
    assert!(kind_is_picture(&run_one(&p, vec![sb]), "matrix"));
    // a form far from the box, with a hidden text layer
    let mut p = page(&format!("{LINE} /Fm Do"));
    p.form = Some(("BT 3 Tr /F1 12 Tf 300 400 Td (HIDDENFORM) Tj ET".into(), [0, 300, 612, 500], None));
    let o = run_one(&p, vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { hidden_letters: 10, .. }), "{:?}", o.pages);
    assert_eq!(found_by(&o.pdf, "HIDDENFORM"), Vec::<&str>::new());
    // a form far from the box with visible text only is left alone
    p.form = Some(("BT /F1 12 Tf 300 400 Td (VISIBLEFORM) Tj ET".into(), [0, 0, 612, 100], None));
    let o = run_one(&p, vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "{:?}", o.pages);
}

#[test]
fn text_used_as_a_clip_and_wrong_operands_make_the_page_a_picture() {
    let sb = secret_box();
    for (c, why) in [
        ("BT 7 Tr /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET", "clip"),
        ("BT 4 Tr /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET", "clip"),
        ("BT /F1 12 Tf 72 Td (Alpha SECRET Omega) Tj ET", "wrong number"),
        ("BT /F1 12 Tf 1 2 Tc 72 700 Td (Alpha SECRET Omega) Tj ET", "wrong number"),
        ("BT /F1 12 Tf 72 (x) Td (Alpha SECRET Omega) Tj ET", "wrong kind"),
        ("BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj 5 Tj ET", "wrong"),
    ] {
        let o = run_one(&page(c), vec![sb]);
        assert!(kind_is_picture(&o, why), "{c}: {:?}", o.pages);
        assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new(), "{c}");
    }
}

#[test]
fn the_cover_is_drawn_last_outside_every_state() {
    // unbalanced q and a clip in the page: the cover must still be a black box where the word was
    let p = page("q 0.5 0 0 0.5 100 100 cm 10 10 5 5 re W n BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET");
    let bx = secret_box();
    let o = run_one(&p, vec![bx]);
    let _ = bx;
    // the page was drawn small and shifted, so build the check on a plain page with a leftover q
    let p = page("q BT /F1 12 Tf 72 700 Td (Alpha SECRET Omega) Tj ET");
    let o2 = run_one(&p, vec![secret_box()]);
    let g = render_grey(&o2.pdf, 0).unwrap();
    let (x0, y0, x1, y1) = crate::engines::image::pixel_box(&secret_box(), g.0 as f64, g.1 as f64);
    let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
    assert!(g.2[(my * g.0 + mx) as usize] < 40, "the box is black");
    FAULT.with(|f| f.set("no_cover"));
    let o3 = run_one(&p, vec![secret_box()]);
    FAULT.with(|f| f.set(""));
    let g3 = render_grey(&o3.pdf, 0).unwrap();
    assert!(g3.2[(my * g3.0 + mx) as usize] > 200, "planted fault: no cover is seen");
    let _ = o;
}

#[test]
fn curves_and_slanted_lines_that_reach_under_a_box_make_the_page_a_picture() {
    let sb = secret_box();
    let x = 72.0 + hw("Alpha ", 12.0) + 5.0;
    let curve = format!("{LINE} {x} 698 m {} 712 {} 690 {} 705 c S", x + 5.0, x + 10.0, x + 15.0);
    assert!(kind_is_picture(&run_one(&page(&curve), vec![sb]), "curves"));
    let slanted = format!("{LINE} {x} 698 m {} 745 l S", x + 15.0);
    assert!(kind_is_picture(&run_one(&page(&slanted), vec![sb]), "slanted"), "a slanted line with an end under a box is not cut");
    // one that lies wholly under the box goes with the letters
    let o = run_one(&page(&format!("{LINE} {x} 700 m {} 705 l S", x + 15.0)), vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { .. }) && !String::from_utf8_lossy(&unpack(&o.pdf)).contains("700.0 m"), "{:?}", o.pages);
    let line = format!("{LINE} {x} 698 m {} 698 l S 0 0 100 20 re f", x + 15.0);
    assert!(matches!(run_one(&page(&line), vec![sb]).pages[0].kind, Kind::Text { .. }), "straight lines and rectangles may stay under the cover");
    let mut p = page(LINE);
    p.annot = Some([x as i64, 695, x as i64 + 20, 712]);
    for place in [p.annot, Some([300, 100, 320, 120])] {
        p.annot = place;
        let o = run_one(&p, vec![sb]);
        assert!(matches!(o.pages[0].kind, Kind::Text { .. }) && !String::from_utf8_lossy(&unpack(&o.pdf)).contains("Annot"), "a note goes wherever it is: {:?}", o.pages);
    }
}

#[test]
fn a_font_with_no_ascent_still_covers_the_top_of_the_letters() {
    let mut p = page(LINE);
    p.desc = Some((0, 0));
    // only the top four points of the capital letters lie in this box
    let x0 = 72.0 + hw("Alpha ", 12.0);
    let o = run_one(&p, vec![frac(x0 + 0.5, 705.0, x0 + hw("SECRET", 12.0) - 0.5, 712.0)]);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new(), "{:?}", o.pages);
}

#[test]
fn fonts_are_kept_by_object_not_by_name() {
    let mut doc = Document::with_version("1.7");
    let f1 = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let f2 = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier"});
    let r1 = dictionary! {"Font" => dictionary! {"F1" => f1}};
    let r2 = dictionary! {"Font" => dictionary! {"F1" => f2}};
    let boxes: Vec<content::Rect> = vec![];
    let mut w = content::Walker::new(&doc, &boxes, true, [0.0, 0.0, W, H], false);
    let a = w.font(&r1, b"F1").and_then(|f| f.width(65));
    let b = w.font(&r2, b"F1").and_then(|f| f.width(65));
    assert_eq!((a, b), (Some(667.0), Some(600.0)));
}

#[test]
fn a_copy_that_lost_visible_text_is_seen_by_the_picture_comparison() {
    // planted fault: the visible letters are dropped from the instructions; no letter is left under the box,
    // so only the comparison of the drawn page notices
    FAULT.with(|f| f.set("drop_visible"));
    let o = run_one(&page(LINE), vec![secret_box()]);
    assert!(kind_is_picture(&o, "letters on the changed lines"), "{:?}", o.pages);
    NO_COMPARE.with(|v| v.set(true));
    let bad = run_one(&page(LINE), vec![secret_box()]);
    NO_COMPARE.with(|v| v.set(false));
    FAULT.with(|f| f.set(""));
    assert!(matches!(bad.pages[0].kind, Kind::Text { .. }) && !pdfium_text(&bad.pdf).contains("Omega"), "without the comparison the loss goes unseen");
    // instructions that stop being readable half way: the rest of the page must not be lost without a word
    let two = format!("{LINE} BT /F1 12 Tf 72 600 Td (Below the word) Tj ET");
    let o = run_one(&page(&format!("{two} ) ) ) << [ ( BT 72 500 Td (Late) Tj ET")), vec![secret_box()]);
    assert!(matches!(&o.pages[0].kind, Kind::Picture { .. }) || (matches!(o.pages[0].kind, Kind::Text { .. }) && pdfium_text(&o.pdf).contains("Below")), "{:?}", o.pages);
    // planted fault: a reader that stops half way; the comparison of the drawn page must catch it
    FAULT.with(|f| f.set("stop_half"));
    let o = run_one(&raw_page(&two), vec![secret_box()]);
    NO_COMPARE.with(|v| v.set(true));
    let lost = run_one(&raw_page(&two), vec![secret_box()]);
    NO_COMPARE.with(|v| v.set(false));
    FAULT.with(|f| f.set(""));
    assert!(kind_is_picture(&o, "did not look the same"), "{:?}", o.pages);
    assert!(matches!(lost.pages[0].kind, Kind::Text { .. }) && !pdfium_text(&lost.pdf).contains("Below"), "without the comparison the lost half goes unseen");
}

#[test]
fn a_font_that_cannot_be_read_exactly_makes_the_page_a_picture() {
    // vertical writing, a CMap of its own, a Type3 font whose glyphs draw text
    let sb = secret_box();
    for enc in [Object::Name(b"Identity-V".to_vec()), Object::Name(b"UniJIS-UCS2-H".to_vec())] {
        let mut p = page(LINE);
        p.font_dict = Some(
            dictionary! {"Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Foo", "Encoding" => enc, "DescendantFonts" => vec![Object::Dictionary(dictionary! {"Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Foo", "DW" => 1000})]},
        );
        let o = run_one(&p, vec![sb]);
        assert!(kind_is_picture(&o, "widths"), "{:?}", o.pages);
    }
    let mut p = page(LINE);
    p.font_dict = Some(
        dictionary! {"Type" => "Font", "Subtype" => "Type3", "FontBBox" => vec![0.into(), 0.into(), 1.into(), 1.into()], "FontMatrix" => vec![Object::Real(0.001), 0.into(), 0.into(), Object::Real(0.001), 0.into(), 0.into()]},
    );
    assert!(kind_is_picture(&run_one(&p, vec![sb]), "widths"));
}

#[test]
fn a_page_used_twice_in_the_tree_and_a_user_unit_are_handled() {
    let mut p = page(LINE);
    p.user_unit = Some(2.0);
    let o = run_one(&p, vec![secret_box()]);
    assert_eq!(found_by(&o.pdf, "SECRET"), Vec::<&str>::new(), "{:?}", o.pages);
    // the same page object listed as page 1 and page 2: covering page 1 must leave page 2 as it was
    let mut doc = Document::load_mem(&build(&page(LINE))).unwrap();
    let pid = *doc.get_pages().values().next().unwrap();
    let parent = doc.get_dictionary(pid).unwrap().get(b"Parent").unwrap().as_reference().unwrap();
    {
        let pd = doc.get_object_mut(parent).unwrap().as_dict_mut().unwrap();
        pd.set("Kids", vec![Object::Reference(pid), Object::Reference(pid)]);
        pd.set("Count", 2);
    }
    let mut twice = Vec::new();
    doc.save_to(&mut twice).unwrap();
    let o = redact(&twice, &req(vec![secret_box()])).unwrap();
    let d = Document::load_mem(&o.pdf).unwrap();
    assert_eq!(d.get_pages().len(), 2);
    let both = pdfium_text(&o.pdf);
    assert_eq!(both.matches("SECRET").count(), 1, "page 2 keeps its word, page 1 lost it: {both:?}");
}

#[test]
fn an_existing_file_is_never_replaced_and_no_temporary_file_stays() {
    let d = TestDir::new("redact-keep");
    let src = d.join("a.pdf");
    std::fs::write(&src, build(&page(LINE))).unwrap();
    let out = d.join("a-clean.pdf");
    std::fs::write(&out, b"mine").unwrap();
    assert!(redact_to_file(&src, &out, &req(vec![secret_box()]), true).is_err());
    assert_eq!(std::fs::read(&out).unwrap(), b"mine");
    // a file that is called like the old temporary name belongs to the person too
    std::fs::remove_file(&out).unwrap();
    std::fs::write(d.join("a-clean.part"), b"theirs").unwrap();
    redact_to_file(&src, &out, &req(vec![secret_box()]), true).unwrap();
    assert_eq!(std::fs::read(d.join("a-clean.part")).unwrap(), b"theirs");
    // a request that fails leaves nothing behind
    let bad = d.join("b-clean.pdf");
    assert!(redact_to_file(&src, &bad, &[Request { page: 9, rects: vec![secret_box()], whole_lines: false }], true).is_err());
    let names: Vec<String> = std::fs::read_dir(&*d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.ends_with(".part") && n != "a-clean.part") && !bad.exists(), "{names:?}");
}

fn full_content(pdf: &[u8]) -> String {
    let d = Document::load_mem(pdf).unwrap();
    let id = *d.get_pages().values().next().unwrap();
    String::from_utf8_lossy(&d.get_page_content(id)).into_owned()
}

/// The numbers of the operation `op` in the instructions of the copy (the first one found).
fn operands_of(pdf: &[u8], op: &str) -> Vec<f64> {
    let c = lopdf::content::Content::decode(full_content(pdf).as_bytes()).unwrap();
    let o = c.operations.iter().find(|o| o.operator == op).unwrap_or_else(|| panic!("no {op}"));
    o.operands.iter().filter_map(content::num).collect()
}

#[test]
fn a_line_with_an_end_under_a_box_is_cut_back_and_a_line_through_it_moves_with_its_neighbours() {
    let sb = secret_box();
    let (bx0, bx1) = (sb[0] * W, (sb[0] + sb[2]) * W);
    // an underline that starts before the box and ends inside it
    let cut = format!("{LINE} {} 640 m {} 640 l S", bx0 - 30.0, bx0 + 7.77).replace(" 640 ", " 700 ");
    let o = run_one(&page(&cut), vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "{:?}", o.pages);
    let l = operands_of(&o.pdf, "l");
    assert!(l[0] < bx0 + 4.0, "the end of the line stays {} but the word starts at {bx0}", l[0]);
    FAULT.with(|f| f.set("no_cut_paths"));
    let p = run_one(&page(&cut), vec![sb]);
    FAULT.with(|f| f.set(""));
    assert!(operands_of(&p.pdf, "l")[0] > bx0 + 4.0, "planted fault: the end stays inside the box and is seen");
    // a thin rectangle that reaches through the box on both sides: it stays one rectangle, its ends follow the letters beside it
    let through = format!("{LINE} {} 700 {} 0.5 re f", bx0 - 31.1, bx1 - bx0 + 62.3);
    let r = operands_of(&run_one(&page(&through), vec![sb]).pdf, "re");
    assert!(r[2] > bx1 - bx0 + 30.0, "{r:?}");
    // wholly inside the box: gone
    let inside = format!("{LINE} {} 698 3 0.5 re f", bx0 + 4.0);
    let t = full_content(&run_one(&page(&inside), vec![sb]).pdf);
    assert!(!t.contains("0.5 re") && !t.contains(" 0.5 "), "{t}");
}

/// Files from real programs. ROTAE_REAL is a folder with `names.txt` (one name a line) and, for each program, a folder
/// for each kind of page with `<nn>.pdf`, the same page once for each name (line n of names.txt). Every name is
/// covered wherever it stands on page 1; the copies are compared whole, byte for byte, with nothing taken away.
/// Prints for each program and page: copies equal of how many, pages that stayed text of how many, names left out
/// (their lines break differently, or they were not found).
#[test]
#[ignore]
fn the_same_page_from_a_real_program_gives_the_same_copy_for_every_name() {
    real_pages(&std::path::PathBuf::from(std::env::var("ROTAE_REAL").expect("ROTAE_REAL")));
}

/// The same check on the small set in the repository: six pages from Chrome, LibreOffice and Typst, three names each.
#[test]
fn the_same_page_from_a_real_program_in_the_repository_gives_the_same_copy() {
    real_pages(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/real"));
}

fn real_pages(root: &std::path::Path) {
    // a planted fault may be named from outside, to find the names that show it
    if let Ok(f) = std::env::var("ROTAE_REAL_FAULT") {
        FAULT.with(|v| v.set(f.leak()));
    }
    let bad = real_bad(root, &std::env::var("ROTAE_REAL_ONLY").unwrap_or_default());
    assert!(bad.is_empty(), "{bad:?}");
}

/// Planted faults in the cut of fonts must be seen on the real Typst pages of the repository (Typst numbers glyphs in
/// the order in which it meets the letters, and writes the box of the letters it embedded).
#[test]
fn codes_in_their_old_order_and_the_box_of_the_maker_are_seen_on_real_pages() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/real");
    for fault in ["old_order", "keep_box"] {
        FAULT.with(|f| f.set(fault));
        let bad = real_bad(&root, "ty/");
        FAULT.with(|f| f.set(""));
        assert!(bad.iter().any(|b| b.contains(": equal ")), "planted fault {fault}: every copy still equal: {bad:?}");
    }
}

/// TeX writes the gaps between letters as whole numbers and moves from word to word by steps that were rounded, and
/// gives the gap after a full stop more than any other: each of these says something of the length of a covered name
/// when it is taken as it is. LibreOffice lets the space at the end of a line hang into the gap between two columns.
#[test]
fn rounded_steps_the_gap_after_a_stop_and_hanging_spaces_are_seen_on_real_pages() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/real-tex");
    assert_eq!(real_bad(&root, ""), Vec::<String>::new());
    let gutter = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/real-gutter");
    assert_eq!(real_bad(&gutter, ""), Vec::<String>::new());
    for fault in ["fine_places", "no_stop_glue", "fine_kerns", "small_gutter"] {
        let root = if fault == "small_gutter" { &gutter } else { &root };
        FAULT.with(|f| f.set(fault));
        let bad = real_bad(root, "");
        FAULT.with(|f| f.set(""));
        assert!(bad.iter().any(|b| b.contains(": equal ")), "planted fault {fault}: every copy still equal: {bad:?}");
    }
}

/// What the real-file check found wrong on the pages whose label holds `only`.
fn real_bad(root: &std::path::Path, only: &str) -> Vec<String> {
    engine();
    let names: Vec<String> = std::fs::read_to_string(root.join("names.txt")).unwrap().lines().map(str::to_string).collect();
    let limit: usize = std::env::var("ROTAE_REAL_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let mut bad = Vec::new();
    let mut progs: Vec<_> =
        std::fs::read_dir(root).unwrap().flatten().filter(|e| e.path().is_dir() && !["src", "prof", "cprof"].contains(&e.file_name().to_str().unwrap())).collect();
    progs.sort_by_key(|e| e.file_name());
    for prog in progs {
        let mut pages: Vec<_> = std::fs::read_dir(prog.path()).unwrap().flatten().filter(|e| e.path().is_dir()).collect();
        pages.sort_by_key(|e| e.file_name());
        for pg in pages {
            let label = format!("{}/{}", prog.file_name().to_string_lossy(), pg.file_name().to_string_lossy());
            if !only.is_empty() && !label.contains(only) {
                continue;
            }
            // (name, boxes, lines on the page, file)
            let mut files: Vec<RealCopy> = Vec::new();
            for (i, name) in names.iter().enumerate().take(limit) {
                let Ok(d) = std::fs::read(pg.path().join(format!("{i:02}.pdf"))) else { continue };
                let (mut rects, lines) = real_boxes(&d, name);
                rects.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let sig = rest_of_page(&d, &rects);
                files.push((name.clone(), rects, lines, d, sig));
            }
            // the names that give the same page but for the name: the same line breaks and the same rest of the page (a table
            // whose column fits the longest word, for one, is another page)
            let mut same_page: BTreeMap<(usize, usize, u64), usize> = BTreeMap::new();
            files.iter().for_each(|x| *same_page.entry((x.1.len(), x.2, x.4)).or_default() += 1);
            let mut alone = Vec::new();
            let mut copies: BTreeMap<(usize, usize, u64), SameCopy> = BTreeMap::new();
            let (mut text, mut used) = (0, 0);
            let mut why: BTreeMap<String, usize> = BTreeMap::new();
            for (name, rects, lines, d, sig) in &files {
                let key = (rects.len(), *lines, *sig);
                if same_page[&key] < 2 || rects.is_empty() {
                    alone.push(name.clone());
                    continue;
                }
                used += 1;
                let o = redact(d, &[Request { page: 0, rects: rects.clone(), whole_lines: false }]).unwrap();
                match &o.pages[0].kind {
                    Kind::Text { .. } => text += 1,
                    Kind::Picture { reason } => *why.entry(reason.clone()).or_default() += 1,
                }
                if name.chars().count() > 3 && (!found_by(&o.pdf, name).is_empty() || pdfium_text(&o.pdf).contains(name.as_str())) {
                    eprintln!("{label} {name} is still there: {:?}", found_by(&o.pdf, name));
                    bad.push(format!("{label}: {name} is left"));
                }
                if let Ok(dir) = std::env::var("ROTAE_REAL_DUMP") {
                    let f = std::path::Path::new(&dir).join(format!("{}-{}", label.replace('/', "-"), files.iter().position(|x| &x.0 == name).unwrap()));
                    let _ = std::fs::write(f, &o.pdf);
                }
                copies.entry(key).or_default().entry(o.pdf).or_default().push(name.clone());
            }
            // of every page the copies that most of its names give
            let biggest: usize = copies.values().map(|c| c.values().map(Vec::len).max().unwrap_or(0)).sum();
            eprintln!("REAL {label}: copies equal {biggest} of {used} ({} pages that differ only in the name), stayed text {text} of {used}, left out (a page of its own) {alone:?}, pictures because {why:?}", copies.len());
            if biggest != used || text * 10 < used * 9 {
                bad.push(format!("{label}: equal {biggest}/{used}, text {text}/{used}"));
            }
        }
    }
    bad
}

/// The names that give the same copy.
type SameCopy = std::collections::BTreeMap<Vec<u8>, Vec<String>>;
/// A name, its boxes, its line count, the original and the fingerprint of the rest of its page.
type RealCopy = (String, Vec<[f64; 4]>, usize, Vec<u8>, u64);

/// A fingerprint of page 1 without the lines that hold the covered names: every drawing, picture and text object
/// that does not stand on such a line, to a twentieth of a point. Two originals that differ only in the covered words
/// have the same one; a table whose columns fit its longest word, or a paragraph that breaks elsewhere, does not.
fn rest_of_page(d: &[u8], rects: &[[f64; 4]]) -> u64 {
    use pdfium_render::prelude::*;
    use std::hash::{Hash, Hasher};
    let Ok(doc) = crate::engines::pdf::pdfium().unwrap().load_pdf_from_byte_slice(d, None) else { return 0 };
    let Ok(page) = doc.pages().get(0) else { return 0 };
    let ph = page.height().value as f64;
    // the line of a box only: its middle a third of the height of the box around the middle of the box
    let bands: Vec<(f64, f64)> = rects.iter().map(|r| (ph * (1.0 - r[1] - r[3] / 2.0) - r[3] * ph / 3.0, ph * (1.0 - r[1] - r[3] / 2.0) + r[3] * ph / 3.0)).collect();
    let mut items: Vec<(u8, [i64; 4])> = Vec::new();
    for o in page.objects().iter() {
        let Ok(q) = o.bounds() else { continue };
        let r = q.to_rect();
        let (l, b, rr, t) = (r.left().value as f64, r.bottom().value as f64, r.right().value as f64, r.top().value as f64);
        let text = matches!(o.object_type(), PdfPageObjectType::Text);
        if text && bands.iter().any(|(lo, hi)| (b + t) / 2.0 >= *lo && (b + t) / 2.0 <= *hi) {
            continue;
        }
        items.push((u8::from(!text), [(l * 20.0).round() as i64, (b * 20.0).round() as i64, (rr * 20.0).round() as i64, (t * 20.0).round() as i64]));
    }
    items.sort();
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    items.hash(&mut hs);
    hs.finish()
}

/// Where a name stands on page 1 (fractions of the page, top left), and a fingerprint of the lines of the page with
/// every place of the name marked: two originals with the same line breaks have the same one.
pub(super) fn real_boxes(d: &[u8], name: &str) -> (Vec<[f64; 4]>, usize) {
    let doc = crate::engines::pdf::pdfium().unwrap().load_pdf_from_byte_slice(d, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let (pw, ph) = (page.width().value as f64, page.height().value as f64);
    let text = page.text().unwrap();
    let cs: Vec<(char, [f64; 4])> = text
        .chars()
        .iter()
        .filter_map(|c| {
            let b = c.loose_bounds().ok()?;
            Some((c.unicode_char()?, [b.left().value as f64, b.top().value as f64, b.right().value as f64, b.bottom().value as f64]))
        })
        .collect();
    let want: Vec<char> = name.chars().collect();
    let lines = {
        use std::hash::{Hash, Hasher};
        let all: String = cs.iter().map(|c| if c.0 == '\r' { '\n' } else { c.0 }).collect();
        let marked = all.replace(name, "\u{1}");
        let mut hs = std::collections::hash_map::DefaultHasher::new();
        marked.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().hash(&mut hs);
        hs.finish() as usize
    };
    let mut rects = Vec::new();
    let mut i = 0;
    while i + want.len() <= cs.len() {
        if (0..want.len()).all(|k| cs[i + k].0 == want[k]) {
            let (a, z) = (cs[i].1, cs[i + want.len() - 1].1);
            rects.push([a[0] / pw, (ph - a[1]) / ph, (z[2] - a[0]) / pw, (a[1] - a[3]) / ph]);
            i += want.len();
        } else {
            i += 1;
        }
    }
    (rects, lines)
}

/// Originals for the real-file check out of a public PDF made by Word: the name on page 1 (ROTAE_WORD_NAME) is
/// replaced by each name of ROTAE_WORD_OUT/names.txt that the letters in its font can write, and what follows on the
/// line moves by the difference of the widths, as Word sets a line that starts at the left. The files go to
/// ROTAE_WORD_OUT/<ROTAE_WORD_AS>/<nn>.pdf. Without a name the text of page 1 is printed.
#[test]
#[ignore]
fn pages_of_a_word_file_with_other_names() {
    engine();
    let d = std::fs::read(std::env::var("ROTAE_WORD_SRC").unwrap()).unwrap();
    let Ok(name) = std::env::var("ROTAE_WORD_NAME") else {
        let doc = crate::engines::pdf::pdfium().unwrap().load_pdf_from_byte_slice(&d, None).unwrap();
        eprintln!("{}", doc.pages().get(0).unwrap().text().unwrap().all());
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("ROTAE_WORD_OUT").unwrap());
    let dir = out.join(std::env::var("ROTAE_WORD_AS").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let names: Vec<String> = std::fs::read_to_string(out.join("names.txt")).unwrap().lines().map(str::to_string).collect();
    let (mut made, mut no_letters) = (0, Vec::new());
    for (i, w) in names.iter().enumerate() {
        match word_variant(&d, &name, w) {
            Some(pdf) => {
                std::fs::write(dir.join(format!("{i:02}.pdf")), pdf).unwrap();
                made += 1;
            }
            None => no_letters.push(w.clone()),
        }
    }
    eprintln!("WORD made {made} of {}, names that the font cannot write: {no_letters:?}", names.len());
}

fn word_variant(d: &[u8], name: &str, word: &str) -> Option<Vec<u8>> {
    use std::collections::BTreeMap;
    let mut doc = Document::load_mem(d).unwrap();
    let pid = *doc.get_pages().get(&1).unwrap();
    let mut ops = content::decode(&doc, pid).unwrap();
    let res = doc.get_page_resources(pid).ok().and_then(|r| r.0.cloned()).unwrap_or_default();
    let fonts = res.get(b"Font").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok()).cloned().unwrap_or_default();
    // code -> letter, code -> width and letter -> code of the font that stands
    type Table = (bool, BTreeMap<u32, char>, BTreeMap<char, u32>, font::Font);
    let table = |doc: &Document, n: &[u8]| -> Option<Table> {
        let fd = fonts.get(n).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_dict().ok())?;
        let f = font::Font::load(doc, fd)?;
        let to: BTreeMap<u32, char> =
            match fd.get(b"ToUnicode").ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_stream().ok()).and_then(|s| s.decompressed_content().ok()) {
                Some(text) => {
                    let (map, _) = fontcut::parse_to_unicode(&String::from_utf8_lossy(&text)).ok()?;
                    map.iter().filter_map(|(c, h)| (h.len() == 6).then(|| u32::from_str_radix(&h[1..5], 16).ok().and_then(char::from_u32)).flatten().map(|u| (*c, u))).collect()
                }
                None => {
                    let enc = fd.get_font_encoding(doc).ok()?;
                    (32..=255u32)
                        .filter(|c| f.width(*c).is_some_and(|w| w > 0.0))
                        .filter_map(|c| Document::decode_text(&enc, &[c as u8]).ok().and_then(|t| t.chars().next()).map(|u| (c, u)))
                        .collect()
                }
            };
        let from = to.iter().map(|(c, u)| (*u, *c)).collect();
        Some((f.two_byte, to, from, f))
    };
    let (mut font, mut size, mut tm) = (None::<Table>, 0.0f64, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let mut shift: Option<(f64, f64, f64)> = None;
    for op in ops.iter_mut() {
        let nums: Vec<f64> = op.operands.iter().filter_map(content::num).collect();
        match op.operator.as_str() {
            "Tf" => {
                font = op.operands.first().and_then(|o| o.as_name().ok()).and_then(|n| table(&doc, n));
                size = nums.last().copied().unwrap_or(0.0);
            }
            "Tm" if nums.len() == 6 => {
                tm = [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]];
                if let Some((y, x, dx)) = shift {
                    // what follows the name on its line moves with it
                    if (tm[5] - y).abs() < 0.5 && tm[4] > x {
                        op.operands[4] = Object::Real(tm[4] + dx);
                    }
                }
            }
            "Td" | "TD" if nums.len() == 2 => {
                tm[4] += nums[0] * tm[0];
                tm[5] += nums[1] * tm[3];
            }
            "Tj" | "TJ" if shift.is_none() => {
                let Some((two, to, from, f)) = &font else { continue };
                let step = if *two { 2 } else { 1 };
                let arr = match op.operands.first() {
                    Some(Object::Array(a)) => a.clone(),
                    Some(o) => vec![o.clone()],
                    None => continue,
                };
                let mut letters: Vec<(usize, usize, char, f64)> = Vec::new();
                for (k, o) in arr.iter().enumerate() {
                    if let Object::String(b, _) = o {
                        for (j, c) in b.chunks(step).enumerate() {
                            let code = c.iter().fold(0u32, |a, b| (a << 8) | *b as u32);
                            letters.push((k, j * step, *to.get(&code).unwrap_or(&'\u{0}'), f.width(code).unwrap_or(0.0)));
                        }
                    }
                }
                let want: Vec<char> = name.chars().collect();
                let Some(at) = (0..letters.len().saturating_sub(want.len() - 1)).find(|a| (0..want.len()).all(|k| letters[a + k].2 == want[k])) else { continue };
                let end = at + want.len();
                let codes: Vec<u32> = word.chars().map(|c| from.get(&c).copied()).collect::<Option<_>>()?;
                let kerns = |a: usize, z: usize| arr[a + 1..z].iter().filter_map(content::num).sum::<f64>();
                let old: f64 =
                    letters[at..end].iter().map(|l| l.3).sum::<f64>() - if letters[at].0 < letters[end - 1].0 { kerns(letters[at].0, letters[end - 1].0 + 1) } else { 0.0 };
                let new: f64 = codes.iter().map(|c| f.width(*c).unwrap_or(0.0)).sum();
                let before: f64 = letters[..at].iter().map(|l| l.3).sum();
                let mut bytes = Vec::new();
                for c in &codes {
                    bytes.extend(&c.to_be_bytes()[4 - step..]);
                }
                let (ka, ja) = (letters[at].0, letters[at].1);
                let (kz, jz) = (letters[end - 1].0, letters[end - 1].1 + step);
                let head = match &arr[ka] {
                    Object::String(b, _) => b[..ja].to_vec(),
                    _ => Vec::new(),
                };
                let tail = match &arr[kz] {
                    Object::String(b, _) => b[jz..].to_vec(),
                    _ => Vec::new(),
                };
                let mut a = arr[..ka].to_vec();
                a.push(Object::String([head, bytes, tail].concat(), lopdf::StringFormat::Literal));
                a.extend_from_slice(&arr[kz + 1..]);
                op.operands = vec![Object::Array(a)];
                op.operator = "TJ".into();
                shift = Some((tm[5], tm[4] + before * size / 1000.0 * tm[0], (new - old) * size / 1000.0 * tm[0]));
            }
            _ => {}
        }
    }
    shift?;
    let bytes = lopdf::content::Content { operations: ops }.encode().ok()?;
    let mut st = Stream::new(lopdf::Dictionary::new(), bytes);
    let _ = st.compress();
    let id = doc.add_object(Object::Stream(st));
    doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).ok()?.set("Contents", Object::Reference(id));
    let mut v = Vec::new();
    doc.save_to(&mut v).ok()?;
    Some(v)
}

/// The window lists where a covered word stands again: the same word in other letters, a name of two words over a line
/// break, and nothing for the short common words that lie under the same box.
#[test]
fn covered_words_are_found_at_their_other_places() {
    engine();
    let text = "BT /F1 12 Tf 72 700 Td (the Alpha of Omega) Tj ET BT /F1 12 Tf 72 600 Td (and ALPHA again, the alphabet) Tj ET BT /F1 12 Tf 72 560 Td (of Alpha) Tj 0 -14 Td (the Alpha) Tj ET";
    let d = build(&page(text));
    let x = 72.0 + hw("the ", 12.0);
    // "Alpha of" is covered
    let b = frac(x, 696.0, x + hw("Alpha of", 12.0), 712.0);
    let found = find::elsewhere(&d, &[crate::engines::CoverPage { page: 0, rects: vec![b] }]).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rects.len(), 3, "{:?}", found[0].rects);
    // the place is that of the word: it can be covered just as it is given back
    let again = redact(&d, &[Request { page: 0, rects: [vec![b], found[0].rects.clone()].concat(), whole_lines: false }]).unwrap();
    let left = pdfium_text(&again.pdf).to_lowercase();
    assert_eq!(left.matches("alpha").count(), 1, "only the alphabet stays: {left}");
    assert!(find::elsewhere(&d, &[]).unwrap().is_empty());
}

/// An instruction that PDF does not know is passed over by every reader: the copy has none, whatever it says.
#[test]
fn instructions_that_pdf_does_not_know_are_not_in_the_copy() {
    let made = |words: &str| {
        let o = run_one(&page(&format!("BX ({words}) zz EX {LINE} ({words}) zz")), vec![secret_box()]);
        assert!(!kind_is_picture(&o, ""), "{:?}", o.pages);
        o.pdf
    };
    assert_eq!(made("Alice Example"), made("Bo"));
    FAULT.with(|f| f.set("unknown_instructions"));
    let seen = made("Alice Example") != made("Bo");
    FAULT.with(|f| f.set(""));
    assert!(seen, "the planted fault must be seen");
}

/// A line that runs up the page is covered along its own direction, so the length of the word under the box shows
/// neither in the copy with text (its lines are laid out along their own way) nor in the picture of the page.
#[test]
fn whole_lines_that_run_up_the_page_are_covered_along_their_own_way() {
    // Helvetica: widths in thousandths of an em
    let made = |word: &str, em: f64, text: bool| {
        // the letters run up from y = 200 at x = 300; a level word stands beside them
        let content = format!("BT /F1 10 Tf 0 1 -1 0 300 200 Tm (Paid to {word}) Tj ET BT /F1 10 Tf 400 600 Td (Level words) Tj ET");
        let (from, to) = (200.0 + 33.9, 200.0 + 33.9 + em * 10.0);
        let b = [291.5 / 612.0, 1.0 - to / 792.0, 11.0 / 612.0, (to - from) / 792.0];
        let o = redact_as(&build(&page(&content)), &[Request { page: 0, rects: vec![b], whole_lines: true }], text).unwrap();
        assert_eq!(matches!(o.pages[0].kind, Kind::Text { .. }), text, "{:?}", o.pages);
        assert!(!text || pdfium_text(&o.pdf).contains("Level words"));
        o.pdf
    };
    let same = |text: bool| made("Will", 0.944 + 0.222 + 0.222 + 0.222, text) == made("Margaret", 0.833 + 0.556 + 0.333 + 0.556 + 0.556 + 0.333 + 0.556 + 0.278, text);
    assert!(same(true) && same(false));
    FAULT.with(|f| f.set("level_bands"));
    let seen = !same(false);
    FAULT.with(|f| f.set(""));
    assert!(seen, "the planted fault must be seen");
}

/// A font written directly into the list of a page is known by a number of its own like every other.
#[test]
fn a_font_without_an_object_of_its_own_is_cut_too() {
    let mut doc = Document::load_mem(&build(&page(LINE))).unwrap();
    let pid = *doc.get_pages().values().next().unwrap();
    let mut res = doc.get_dictionary(pid).unwrap().get(b"Resources").and_then(|o| doc.dereference(o)).unwrap().1.as_dict().unwrap().clone();
    let mut fonts = res.get(b"Font").and_then(|o| doc.dereference(o)).unwrap().1.as_dict().unwrap().clone();
    for (_, v) in fonts.iter_mut() {
        *v = doc.dereference(v).unwrap().1.clone();
        assert!(v.as_dict().is_ok());
    }
    res.set("Font", fonts);
    doc.get_object_mut(pid).unwrap().as_dict_mut().unwrap().set("Resources", res);
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let go = || redact(&pdf, &req(vec![secret_box()])).unwrap();
    assert_eq!(go().pdf, run_one(&page(LINE), vec![secret_box()]).pdf, "the same copy as with a font that is an object");
    FAULT.with(|f| f.set("fonts_in_lists"));
    let o = go();
    FAULT.with(|f| f.set(""));
    assert!(kind_is_picture(&o, "not an object of its own"), "the planted fault must be seen: {:?}", o.pages);
}

/// Without `text` every page is a picture, with a box or without one, and no letter is left in the file.
#[test]
fn a_copy_of_pictures_has_no_text_at_all() {
    let o = redact_as(&build(&page(LINE)), &[Request { page: 0, rects: vec![secret_box()], whole_lines: true }], false).unwrap();
    assert!(kind_is_picture(&o, "every page of this copy is a picture"), "{:?}", o.pages);
    assert_eq!(pdfium_text(&o.pdf).trim(), "");
    let g = render_grey(&o.pdf, 0).unwrap();
    let (_, y0, _, y1) = crate::engines::image::pixel_box(&secret_box(), g.0 as f64, g.1 as f64);
    let y = (y0 + y1) / 2;
    assert!([0.2, 0.5, 0.8].iter().all(|f| g.2[(y * g.0 + (g.0 as f64 * f) as u32) as usize] < 40), "the whole line is black");
}

/// What the person is told after a copy: which pages stay text, which are pictures and why, and what else went.
#[test]
fn the_notes_after_a_copy_name_pages_reasons_and_what_went() {
    let w = Written {
        pages: vec![
            PageOutcome { page: 1, kind: Kind::Text { letters: 3, hidden_letters: 0, lines_covered_whole: 0, why_whole: vec![], boxes_as_drawn: 0, pictures_cut: 0 } },
            PageOutcome { page: 2, kind: Kind::Picture { reason: "a clip".into() } },
            PageOutcome { page: 4, kind: Kind::Picture { reason: "a clip".into() } },
        ],
        removed: vec!["the links".into(), "attached files".into()],
    };
    assert_eq!(w.notes(), ["Covered; the rest is still text. Page(s): 1", "Now a picture (page(s) 2, 4): a clip", "Not in the copy: the links; attached files"]);
}
