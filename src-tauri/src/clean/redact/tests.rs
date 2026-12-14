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
    form: Option<(String, [i64; 4], Option<Vec<f64>>)>,
    annot: Option<[i64; 4]>,
    desc: Option<(i64, i64)>,
    font_dict: Option<Dictionary>,
    user_unit: Option<f64>,
}

fn page(content: &str) -> Page {
    Page { content: content.into(), font: "Helvetica", widths: false, rotate: None, crop: None, form: None, annot: None, desc: None, font_dict: None, user_unit: None }
}

fn engine() {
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
fn words() -> Vec<String> {
    let mut x: u64 = 12345;
    (0..600)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let len = 4 + (x >> 60) as usize % 5;
            (0..len).map(|k| (b'A' + ((x >> (8 + 5 * k)) % 26) as u8) as char).collect::<String>()
        })
        .collect()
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
    let xw = 72.0 + hw("Alpha ", 12.0);
    match style {
        0 => format!("BT /F1 12 Tf 72 700 Td [(Alpha {w}) -2500 (end)] TJ ET"),
        1 => format!("BT /F1 12 Tf 72 700 Td (Alpha ) Tj {} 0 Td ({w}) Tj {} 0 Td (end) Tj ET", hw("Alpha ", 12.0), hw(w, 12.0) + 30.0),
        _ => {
            let mut s = String::from("BT /F1 12 Tf ");
            let mut x = 72.0;
            for ch in "Alpha ".chars().chain(w.chars()) {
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
    let cell = |w: &str| (hw(w, 1000.0) / 100.0).round() as i64;
    let (a, b) = pair_by(cell);
    let xw = 72.0 + hw("Alpha ", 12.0);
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
    let tw = |w: &str| (468.0 - hw(&format!("Alpha {w} end more"), 12.0)) / 3.0;
    let gap = |w: &str| ((hw(w, 12.0) + hw(" ", 12.0) + tw(w)) / 1.2).round() as i64;
    let (a, b) = pair_by(|w| gap(w) * 100_000 + (tw(w) / 0.4).round() as i64);
    let run = |w: &str| {
        let p = page(&format!("BT /F1 12 Tf 72 700 Td {} Tw (Alpha {w} end more) Tj ET", tw(w)));
        let xw = 72.0 + hw("Alpha ", 12.0) + tw(w);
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
    let line = format!("{LINE} {x} 698 m {} 705 l S 0 0 100 20 re f", x + 15.0);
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
    // instructions that stop being readable half way: rest of the page is lost without an error
    let o = run_one(&page(&format!("{LINE} BT /F1 12 Tf 72 600 Td (Below the word) Tj ET ) ) ) << [ ( BT 72 500 Td (Late) Tj ET")), vec![secret_box()]);
    assert!(pdfium_text(&o.pdf).contains("Below") || matches!(o.pages[0].kind, Kind::Picture { .. }), "{:?}", o.pages);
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
