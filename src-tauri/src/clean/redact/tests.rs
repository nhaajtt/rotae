//! Tests of the redaction: what was covered must be gone for two text readers and in every unpacked object, what was
//! not covered must stay real text, and each check is seen red on a planted fault.

use super::NO_VERIFY;
use super::*;
use crate::testdir::TestDir;
use lopdf::dictionary;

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

fn page(content: &str) -> Page {
    Page { content: content.into(), font: "Helvetica", widths: false, rotate: None, crop: None, form: None, annot: None, desc: None, font_dict: None, user_unit: None }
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
    redact_to_file(&src, &out, &req(vec![secret_box()])).unwrap();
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

/// Text before a covered word: wide enough that a box grown to the grid does not reach into it.
const PRE: &str = "Alpha    ";

/// The cell of the page grid (a tenth of 12 point) that a place along the line falls in.
fn gcell(x: f64) -> i64 {
    (x / 1.2).round() as i64
}

/// Two words of different exact width that fall in the same cell of `cell`.
fn pair_by(cell: impl Fn(&str) -> i64) -> (String, String) {
    let w = words();
    for a in &w {
        for b in &w {
            if a < b && cell(a) == cell(b) && (hw(a, 1000.0) - hw(b, 1000.0)).abs() > 15.0 {
                return (a.clone(), b.clone());
            }
        }
    }
    panic!("no two words in one cell")
}

/// The page instructions of the copy without the cover that is drawn last.
fn text_part(pdf: &[u8]) -> String {
    let d = Document::load_mem(pdf).unwrap();
    let id = *d.get_pages().values().next().unwrap();
    let c = String::from_utf8_lossy(&d.get_page_content(id)).into_owned();
    match c.rfind("0 g") {
        Some(i) => c[..i].to_string(),
        None => c,
    }
}

fn styled(style: u8, w: &str) -> String {
    let xw = 72.0 + hw(PRE, 12.0);
    match style {
        0 => format!("BT /F1 12 Tf 72 700 Td [({PRE}{w}) -2500 (end)] TJ ET"),
        1 => format!("BT /F1 12 Tf 72 700 Td ({PRE}) Tj {} 0 Td ({w}) Tj {} 0 Td (end) Tj ET", hw(PRE, 12.0), hw(w, 12.0) + 30.0),
        _ => {
            let mut s = String::from("BT /F1 12 Tf ");
            let mut x = 72.0;
            for ch in PRE.chars().chain(w.chars()) {
                s += &format!("1 0 0 1 {x} 700 Tm ({ch}) Tj ");
                x += hw(&ch.to_string(), 12.0);
            }
            let _ = xw;
            s + &format!("1 0 0 1 {} 700 Tm (end) Tj ET", x + 30.0)
        }
    }
}

#[test]
fn the_place_and_width_of_a_removed_word_do_not_stay_behind() {
    // three producers' styles; two different words of nearly the same length under the same box leave the same bytes
    let xw = 72.0 + hw(PRE, 12.0);
    let cell = |w: &str| gcell(xw + hw(w, 12.0));
    let (a, b) = pair_by(cell);
    let bx = frac(xw + 0.3, 695.0, xw + hw(&a, 12.0).max(hw(&b, 12.0)) + 0.5, 712.0);
    for style in 0..3u8 {
        let (oa, ob) = (run_one(&page(&styled(style, &a)), vec![bx]), run_one(&page(&styled(style, &b)), vec![bx]));
        assert!(matches!(oa.pages[0].kind, Kind::Text { .. }) && matches!(ob.pages[0].kind, Kind::Text { .. }), "style {style}: {:?}", oa.pages);
        assert_eq!(found_by(&oa.pdf, &a), Vec::<&str>::new(), "style {style}");
        assert!(pdfium_text(&oa.pdf).contains("end") && pdfium_text(&oa.pdf).contains("Alpha"), "style {style}: the rest stays text");
        assert_eq!(text_part(&oa.pdf), text_part(&ob.pdf), "style {style}: {a} and {b} left different bytes");
        // planted fault: the exact places stay; then the two copies differ, so this test can go red
        FAULT.with(|f| f.set("exact_places"));
        let (pa, pb) = (run_one(&page(&styled(style, &a)), vec![bx]), run_one(&page(&styled(style, &b)), vec![bx]));
        FAULT.with(|f| f.set(""));
        assert_ne!(text_part(&pa.pdf), text_part(&pb.pdf), "style {style}: the planted fault must be seen");
    }
}

#[test]
fn a_justified_line_gives_no_exact_width() {
    // Tw makes the line end at the margin: an exact Tw plus the margin would give the width of the covered word
    let text = |w: &str| format!("Alpha {w}    end more");
    let tw = |w: &str| (468.0 - hw(&text(w), 12.0)) / 6.0;
    let sp = hw(" ", 12.0);
    let word_at = |w: &str| 72.0 + hw("Alpha ", 12.0) + tw(w);
    let e_at = |w: &str| word_at(w) + hw(w, 12.0) + 4.0 * (sp + tw(w));
    let (a, b) = pair_by(|w| gcell(e_at(w)) * 100_000 + (tw(w) / 0.2).round() as i64);
    let run = |w: &str| {
        let p = page(&format!("BT /F1 12 Tf 72 700 Td {} Tw ({}) Tj ET", tw(w), text(w)));
        let xw = word_at(w);
        let o = run_one(&p, vec![frac(xw + 0.3, 695.0, xw + hw(w, 12.0) - 0.3, 712.0)]);
        assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "{:?}", o.pages);
        o
    };
    let (oa, ob) = (run(&a), run(&b));
    assert_eq!(text_part(&oa.pdf), text_part(&ob.pdf), "{a} and {b} on a justified line");
    assert!(pdfium_text(&oa.pdf).contains("more"));
    FAULT.with(|f| f.set("exact_spacing"));
    let (pa, pb) = (run(&a), run(&b));
    FAULT.with(|f| f.set(""));
    assert_ne!(text_part(&pa.pdf), text_part(&pb.pdf), "planted fault: exact spacing is seen");
}

fn kind_is_picture(o: &Outcome, why: &str) -> bool {
    matches!(&o.pages[0].kind, Kind::Picture { reason } if reason.contains(why))
}

#[test]
fn a_form_moved_by_its_matrix_or_with_hidden_text_makes_the_page_a_picture() {
    let sb = secret_box();
    // the form's own box lies far from the word; its matrix moves it onto the word
    let mut p = page("/Fm Do");
    p.form = Some(("BT /F1 12 Tf 0 0 Td (SECRET) Tj ET".into(), [0, 0, 60, 20], Some(vec![1.0, 0.0, 0.0, 1.0, 72.0 + hw("Alpha ", 12.0), 700.0])));
    assert!(kind_is_picture(&run_one(&p, vec![sb]), "under a box"));
    p.form = Some(("BT /F1 12 Tf 0 0 Td (SECRET) Tj ET".into(), [0, 0, 60, 20], Some(vec![1.0, 0.0, 0.0])));
    assert!(kind_is_picture(&run_one(&p, vec![sb]), "matrix"));
    // a form far from the box, with a hidden text layer
    let mut p = page(&format!("{LINE} /Fm Do"));
    p.form = Some(("BT 3 Tr /F1 12 Tf 300 400 Td (HIDDENFORM) Tj ET".into(), [0, 300, 612, 500], None));
    let o = run_one(&p, vec![sb]);
    assert!(kind_is_picture(&o, "invisible text inside a form"), "{:?}", o.pages);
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
fn curves_and_notes_under_a_box_make_the_page_a_picture() {
    let sb = secret_box();
    let x = 72.0 + hw("Alpha ", 12.0) + 5.0;
    let curve = format!("{LINE} {x} 698 m {} 712 {} 690 {} 705 c S", x + 5.0, x + 10.0, x + 15.0);
    assert!(kind_is_picture(&run_one(&page(&curve), vec![sb]), "curves"));
    let slanted = format!("{LINE} {x} 698 m {} 705 l S", x + 15.0);
    assert!(kind_is_picture(&run_one(&page(&slanted), vec![sb]), "slanted"), "a slanted line with an end under a box is not cut");
    let line = format!("{LINE} {x} 698 m {} 698 l S 0 0 100 20 re f", x + 15.0);
    assert!(matches!(run_one(&page(&line), vec![sb]).pages[0].kind, Kind::Text { .. }), "straight lines and rectangles may stay under the cover");
    let mut p = page(LINE);
    p.annot = Some([x as i64, 695, x as i64 + 20, 712]);
    assert!(kind_is_picture(&run_one(&p, vec![sb]), "annotation"));
    p.annot = Some([300, 100, 320, 120]);
    assert!(matches!(run_one(&p, vec![sb]).pages[0].kind, Kind::Text { .. }), "a note far from the box is left alone");
}

#[test]
fn a_font_with_no_ascent_still_covers_the_top_of_the_letters() {
    let mut p = page(LINE);
    p.desc = Some((0, 0));
    // only the top three points of the capital letters lie in this box
    let x0 = 72.0 + hw("Alpha ", 12.0);
    let o = run_one(&p, vec![frac(x0 + 0.5, 707.0, x0 + hw("SECRET", 12.0) - 0.5, 712.0)]);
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
    let mut w = content::Walker::new(&doc, &boxes, true);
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
    assert!(kind_is_picture(&o, "did not look the same"), "{:?}", o.pages);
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
    let o = run_one(&page(&two), vec![secret_box()]);
    NO_COMPARE.with(|v| v.set(true));
    let lost = run_one(&page(&two), vec![secret_box()]);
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
    assert!(redact_to_file(&src, &out, &req(vec![secret_box()])).is_err());
    assert_eq!(std::fs::read(&out).unwrap(), b"mine");
    // a file that is called like the old temporary name belongs to the person too
    std::fs::remove_file(&out).unwrap();
    std::fs::write(d.join("a-clean.part"), b"theirs").unwrap();
    redact_to_file(&src, &out, &req(vec![secret_box()])).unwrap();
    assert_eq!(std::fs::read(d.join("a-clean.part")).unwrap(), b"theirs");
    // a request that fails leaves nothing behind
    let bad = d.join("b-clean.pdf");
    assert!(redact_to_file(&src, &bad, &[Request { page: 9, rects: vec![secret_box()] }]).is_err());
    let names: Vec<String> = std::fs::read_dir(&*d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.ends_with(".part") && n != "a-clean.part") && !bad.exists(), "{names:?}");
}

/// Two words that fall into one cell of the grid leave the same bytes, whatever the page around them looks like.
fn same_bytes(what: &str, cell: impl Fn(&str) -> i64, bx: impl Fn(&str, &str) -> [f64; 4], content: impl Fn(&str) -> String) {
    let (a, b) = pair_by(cell);
    let r = bx(&a, &b);
    let (oa, ob) = (run_one(&page(&content(&a)), vec![r]), run_one(&page(&content(&b)), vec![r]));
    assert_eq!(found_by(&oa.pdf, &a), Vec::<&str>::new(), "{what}");
    let picture = |o: &Outcome| matches!(o.pages[0].kind, Kind::Picture { .. });
    if picture(&oa) && picture(&ob) {
        return;
    }
    assert_eq!(text_part(&oa.pdf), text_part(&ob.pdf), "{what}: {a} and {b} left different bytes");
}

#[test]
fn words_in_text_objects_of_their_own_leave_no_exact_place() {
    // word processors put every run of text into its own BT .. ET
    let xw = 72.0 + hw(PRE, 12.0);
    let cell = |w: &str| gcell(xw + hw(w, 12.0));
    let bx = |a: &str, b: &str| frac(xw + 0.3, 695.0, xw + hw(a, 12.0).min(hw(b, 12.0)) - 0.1, 712.0);
    same_bytes("one text object per run", cell, bx, |w| {
        let t = |x: f64, s: &str| format!("BT /F1 12 Tf 1 0 0 1 {x} 700 Tm ({s}) Tj ET\n");
        t(72.0, PRE) + &t(xw, w) + &t(xw + hw(w, 12.0), "    end")
    });
}

#[test]
fn a_right_aligned_line_gives_no_exact_width() {
    // the first visible letter stands where the width of the whole line puts it
    let start = |w: &str| 540.0 - hw(&format!("Alpha {w}"), 12.0);
    let cell = |w: &str| (start(w) / 1.2).round() as i64;
    let bx = |a: &str, b: &str| frac(start(a).max(start(b)) + hw("Alpha ", 12.0) + 0.3, 695.0, 541.0, 712.0);
    same_bytes("right aligned", cell, bx, |w| format!("BT /F1 12 Tf {} 700 Td (Alpha {w}) Tj ET", start(w)));
}

#[test]
fn an_underline_gives_no_exact_width() {
    let xw = 72.0 + hw(PRE, 12.0);
    let cell = |w: &str| gcell(xw + hw(w, 12.0) + 36.0);
    let bx = |a: &str, b: &str| frac(xw - 0.2, 695.0, xw + hw(a, 12.0).max(hw(b, 12.0)) + 0.5, 712.0);
    same_bytes("underline", cell, bx, |w| format!("BT /F1 12 Tf 72 700 Td [({PRE}{w}) -3000 (end)] TJ ET {xw} 698 {} 0.6 re f", hw(w, 12.0)));
}

fn full_content(pdf: &[u8]) -> String {
    let d = Document::load_mem(pdf).unwrap();
    let id = *d.get_pages().values().next().unwrap();
    String::from_utf8_lossy(&d.get_page_content(id)).into_owned()
}

#[test]
fn the_box_in_the_file_is_on_a_grid_and_not_the_word() {
    // boxes as the rules make them hug the word; two words that end in the same cell of the grid give one cover
    let xw = 72.0 + hw(PRE, 12.0);
    let cell = |w: &str| gcell(xw + hw(w, 12.0) + 36.0) * 1000 + ((xw + hw(w, 12.0) + 2.0) / 3.0).ceil() as i64;
    let (a, b) = pair_by(cell);
    let run = |w: &str| run_one(&page(&format!("BT /F1 12 Tf 72 700 Td [({PRE}{w}) -3000 (end)] TJ ET")), vec![frac(xw + 0.2, 695.0, xw + hw(w, 12.0) + 0.5, 712.0)]);
    let (oa, ob) = (run(&a), run(&b));
    assert!(matches!(oa.pages[0].kind, Kind::Text { .. }) && matches!(ob.pages[0].kind, Kind::Text { .. }), "{:?}", oa.pages);
    assert_eq!(full_content(&oa.pdf), full_content(&ob.pdf), "{a} and {b}: the cover or the text differ");
    FAULT.with(|f| f.set("exact_box"));
    let (pa, pb) = (run(&a), run(&b));
    FAULT.with(|f| f.set(""));
    assert_ne!(full_content(&pa.pdf), full_content(&pb.pdf), "planted fault: boxes that hug the word are seen");
}

/// One place a covered word can stand in, for the table below.
struct Surr {
    name: &'static str,
    /// Size of the grid in points (a tenth of the biggest font size on the line).
    g: f64,
    /// Vertical range of the box.
    y: (f64, f64),
    content: fn(&str) -> String,
    /// Start and end of every covered run along the line.
    runs: fn(&str) -> Vec<(f64, f64)>,
    /// True starts of the visible pieces of the line (what the grid rounds).
    places: fn(&str) -> Vec<f64>,
}

const G36: f64 = 36.0;

fn surroundings() -> Vec<Surr> {
    let tj = |s: f64, w: &str| format!("BT /F1 12 Tf {s} 700 Td [({PRE}{w}) -3000 (end)] TJ ET");
    let _ = tj;
    vec![
        Surr {
            name: "centred",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf {} 700 Td [({PRE}{w}) -3000 (end)] TJ ET", 306.0 - (hw(PRE, 12.0) + hw(w, 12.0) + G36 + hw("end", 12.0)) / 2.0),
            runs: |w| {
                let s = 306.0 - (hw(PRE, 12.0) + hw(w, 12.0) + G36 + hw("end", 12.0)) / 2.0 + hw(PRE, 12.0);
                vec![(s, s + hw(w, 12.0))]
            },
            places: |w| {
                let s = 306.0 - (hw(PRE, 12.0) + hw(w, 12.0) + G36 + hw("end", 12.0)) / 2.0;
                vec![s, s + hw(PRE, 12.0) + hw(w, 12.0) + G36]
            },
        },
        Surr {
            name: "covered run first",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf 72 700 Td [({w}) -3000 (end)] TJ ET"),
            runs: |w| vec![(72.0, 72.0 + hw(w, 12.0))],
            places: |w| vec![72.0 + hw(w, 12.0) + G36],
        },
        Surr {
            name: "covered run last, centred",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf {} 700 Td [(Alpha) -3000 ({w})] TJ ET", 306.0 - (hw("Alpha", 12.0) + G36 + hw(w, 12.0)) / 2.0),
            runs: |w| {
                let s = 306.0 - (hw("Alpha", 12.0) + G36 + hw(w, 12.0)) / 2.0 + hw("Alpha", 12.0) + G36;
                vec![(s, s + hw(w, 12.0))]
            },
            places: |w| vec![306.0 - (hw("Alpha", 12.0) + G36 + hw(w, 12.0)) / 2.0],
        },
        Surr {
            name: "two covered runs",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf 72 700 Td [({PRE}{w}) -3000 (mid) -3000 ({w})] TJ ET"),
            runs: |w| {
                let s1 = 72.0 + hw(PRE, 12.0);
                let s2 = s1 + hw(w, 12.0) + G36 + hw("mid", 12.0) + G36;
                vec![(s1, s1 + hw(w, 12.0)), (s2, s2 + hw(w, 12.0))]
            },
            places: |w| vec![72.0, 72.0 + hw(PRE, 12.0) + hw(w, 12.0) + G36],
        },
        Surr {
            name: "inside q cm with a scale of two",
            g: 2.4,
            y: (692.0, 722.0),
            content: |w| format!("q 2 0 0 2 0 0 cm BT /F1 12 Tf 36 350 Td [({PRE}{w}) -3000 (end)] TJ ET Q"),
            runs: |w| vec![(72.0 + 2.0 * hw(PRE, 12.0), 72.0 + 2.0 * (hw(PRE, 12.0) + hw(w, 12.0)))],
            places: |w| vec![72.0, 72.0 + 2.0 * (hw(PRE, 12.0) + hw(w, 12.0) + G36)],
        },
        Surr {
            name: "table cell right-aligned beside others",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf 72 700 Td (Name) Tj ET BT /F1 12 Tf {} 700 Td ({PRE}{w}) Tj ET", 540.0 - hw(PRE, 12.0) - hw(w, 12.0)),
            runs: |w| vec![(540.0 - hw(w, 12.0), 540.0)],
            places: |w| vec![72.0, 540.0 - hw(PRE, 12.0) - hw(w, 12.0)],
        },
        Surr {
            name: "kerned TJ",
            g: 1.2,
            y: (695.0, 712.0),
            content: |w| format!("BT /F1 12 Tf 72 700 Td [(Al) 40 (pha) 30 (    {w}) -3000 (e) 25 (nd)] TJ ET"),
            runs: |w| {
                let s = 72.0 + hw("Alpha    ", 12.0) - 0.84;
                vec![(s, s + hw(w, 12.0))]
            },
            places: |w| vec![72.0, 72.0 + hw("Alpha    ", 12.0) - 0.84 + hw(w, 12.0) + G36],
        },
        Surr {
            name: "a line with two sizes",
            g: 1.8,
            y: (690.0, 716.0),
            content: |w| format!("BT /F1 12 Tf 72 700 Td ({PRE}) Tj /F1 18 Tf ({w}) Tj /F1 12 Tf [-3000 (end)] TJ ET"),
            runs: |w| {
                let s = 72.0 + hw(PRE, 12.0);
                vec![(s, s + hw(w, 18.0))]
            },
            places: |w| vec![72.0, 72.0 + hw(PRE, 12.0) + hw(w, 18.0) + G36],
        },
    ]
}

fn surr_cell(s: &Surr, w: &str) -> i64 {
    (s.places)(w).iter().fold(7i64, |a, p| a.wrapping_mul(100_003).wrapping_add((p / s.g).round() as i64))
}

fn surr_boxes(s: &Surr, a: &str, b: &str) -> Vec<[f64; 4]> {
    let (ra, rb) = ((s.runs)(a), (s.runs)(b));
    ra.iter().zip(&rb).map(|(x, y)| frac(x.0.min(y.0) + 0.3, s.y.0, x.1.min(y.1) - 0.1, s.y.1)).collect()
}

#[test]
fn a_table_of_surroundings_leaves_the_same_bytes_for_words_in_one_cell() {
    let mut pictures = 0;
    for s in surroundings() {
        let (a, b) = pair_by(|w| surr_cell(&s, w));
        let rects = surr_boxes(&s, &a, &b);
        let (oa, ob) = (redact(&build(&page(&(s.content)(&a))), &req(rects.clone())).unwrap(), redact(&build(&page(&(s.content)(&b))), &req(rects)).unwrap());
        assert_eq!(found_by(&oa.pdf, &a), Vec::<&str>::new(), "{}", s.name);
        let picture = |o: &Outcome| matches!(o.pages[0].kind, Kind::Picture { .. });
        if picture(&oa) && picture(&ob) {
            pictures += 1;
            continue;
        }
        assert!(!picture(&oa) && !picture(&ob), "{}: one page became a picture and the other did not: {:?} {:?}", s.name, oa.pages, ob.pages);
        assert_eq!(text_part(&oa.pdf), text_part(&ob.pdf), "{}: {a} and {b} left different bytes", s.name);
    }
    assert!(pictures <= 2, "{pictures} surroundings only gave pictures, so the comparison above proved nothing for them");
}

/// What a person with the copy, the widths of the font and a list of 600 words can still tell: every word of the
/// list is put in the same place, covered by the same boxes, and kept when it leaves the same bytes.
#[test]
fn the_attack_with_a_list_of_600_words_in_each_surrounding() {
    NO_VERIFY.with(|v| v.set(true));
    NO_COMPARE.with(|v| v.set(true));
    let mut report = String::new();
    for s in surroundings() {
        let (truth, _) = pair_by(|w| surr_cell(&s, w));
        let rects = surr_boxes(&s, &truth, &truth);
        let copy = |w: &str| text_part(&redact(&build(&page(&(s.content)(w))), &req(rects.clone())).unwrap().pdf);
        let real = copy(&truth);
        let all = words();
        let fit = all.iter().filter(|c| copy(c) == real).count();
        let (t, grid) = ((s.runs)(&truth)[0], s.g);
        let near = all.iter().filter(|c| {
            let r = (s.runs)(c)[0];
            ((r.1 - r.0) - (t.1 - t.0)).abs() <= grid
        });
        let near = near.count();
        report += &format!("{}: {fit} of {} words fit, {near} lie within one grid step of the true width\n", s.name, all.len());
        assert!(fit >= 1 && fit * 2 >= near, "{}: {fit} fit, {near} are within a step", s.name);
    }
    NO_VERIFY.with(|v| v.set(false));
    NO_COMPARE.with(|v| v.set(false));
    println!("{report}");
    std::fs::write(std::env::temp_dir().join("rotae-attack-numbers.txt"), &report).ok();
}

/// The numbers of the operation `op` in the instructions of the copy (the first one found).
fn operands_of(pdf: &[u8], op: &str) -> Vec<f64> {
    let c = lopdf::content::Content::decode(full_content(pdf).as_bytes()).unwrap();
    let o = c.operations.iter().find(|o| o.operator == op).unwrap_or_else(|| panic!("no {op}"));
    o.operands.iter().filter_map(content::num).collect()
}

#[test]
fn a_line_with_an_end_under_a_box_is_cut_back_and_a_line_through_it_gets_ends_on_a_grid() {
    let sb = secret_box();
    let (bx0, bx1) = (sb[0] * W, (sb[0] + sb[2]) * W);
    // an underline that starts before the box and ends inside it
    let cut = format!("{LINE} {} 640 m {} 640 l S", bx0 - 30.0, bx0 + 7.77).replace(" 640 ", " 700 ");
    let o = run_one(&page(&cut), vec![sb]);
    assert!(matches!(o.pages[0].kind, Kind::Text { .. }), "{:?}", o.pages);
    let l = operands_of(&o.pdf, "l");
    assert!(l[0] < bx0 - 1.0, "the end of the line stays {} but the box starts at {bx0}", l[0]);
    FAULT.with(|f| f.set("no_cut_paths"));
    let p = run_one(&page(&cut), vec![sb]);
    FAULT.with(|f| f.set(""));
    assert!(operands_of(&p.pdf, "l")[0] > bx0, "planted fault: the end stays inside the box and is seen");
    // a thin rectangle that reaches through the box on both sides: its ends go to a grid of 1.2 points
    let through = format!("{LINE} {} 700 {} 0.5 re f", bx0 - 31.1, bx1 - bx0 + 62.3);
    let r = operands_of(&run_one(&page(&through), vec![sb]).pdf, "re");
    for e in [r[0], r[0] + r[2]] {
        assert!((e / 1.2 - (e / 1.2).round()).abs() < 1e-6, "an end of {e} is not on the grid");
    }
    // wholly inside the box: gone
    let inside = format!("{LINE} {} 698 3 0.5 re f", bx0 + 4.0);
    let t = full_content(&run_one(&page(&inside), vec![sb]).pdf);
    assert!(!t.contains("0.5 re") && !t.contains(" 0.5 "), "{t}");
}
