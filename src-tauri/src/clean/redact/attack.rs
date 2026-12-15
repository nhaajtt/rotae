//! The attacker of a method without a secret. It knows how the tool works, the widths of the font and a list of 600
//! words. For every surrounding it makes the original with each word (the same line breaks; justified lines with
//! their own stretch, as TeX does), redacts it and compares the copies, byte for byte, the whole file and not only the
//! instructions. All copies of the words that fit must be equal. Where an original cannot exist because the word does
//! not fit the line, the word is left out, counted and printed.
//!
//! A second attacker reads only the instructions of the copy it holds, and asks of every word on the list whether the
//! copy made with it is the one it holds: the answer must be "every word that fits".

use super::std14;
use super::tests::{engine, frac, hw, words, H, W};
use super::{redact, Kind, Request, FAULT, NO_COMPARE, NO_VERIFY};
use lopdf::content::Content;
use lopdf::{dictionary, Dictionary, Document, Object, Stream};

/// The size of the type in all surroundings but the ones that say otherwise.
pub(super) const FS: f64 = 12.0;

thread_local!(static BAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// An original line must stand between the margins of the page (72 and 540 points).
fn inside(a: f64, b: f64) {
    if a < 71.99 || b > 540.01 {
        BAD.with(|v| v.set(true));
    }
}

/// Glue of a justified line must not be tighter than four fifths of a space.
fn glue_ok(g: f64) {
    if g < 0.8 * hw(" ", FS) {
        BAD.with(|v| v.set(true));
    }
}

/// The original page(s) with the word under the boxes (user space: x0, y0, x1, y1).
pub(super) struct Spec {
    pub pages: Vec<(String, Vec<[f64; 4]>)>,
    pub rotate: Option<i64>,
    pub two_byte: bool,
    /// The widths of the font list only the letters that the pages use (the others are 0), like a cut font.
    pub widths_used: bool,
}

pub(super) struct Surr {
    pub name: &'static str,
    pub spec: fn(&str) -> Spec,
}

#[derive(Clone, Copy)]
struct Enc(bool);

impl Enc {
    fn s(self, t: &str) -> String {
        if self.0 {
            format!("<{}>", t.bytes().map(|b| format!("{b:04x}")).collect::<String>())
        } else {
            format!("({t})")
        }
    }
}

/// One line of a page: its instructions, where the covered words stand and its baseline.
struct Ln {
    c: String,
    at: Vec<(f64, f64)>,
    y: f64,
}

fn put(toks: &[&str], w: &str) -> Vec<String> {
    toks.iter().map(|t| if *t == "@" { w.to_string() } else { t.to_string() }).collect()
}

fn sp() -> f64 {
    hw(" ", FS)
}

/// Natural spaces, one string.
fn left(e: Enc, toks: &[&str], w: &str, x: f64, y: f64, size: f64) -> Ln {
    let ws = put(toks, w);
    let (mut cx, mut at) = (x, vec![]);
    for (t, wd) in toks.iter().zip(&ws) {
        if *t == "@" {
            at.push((cx, cx + hw(wd, size)));
        }
        cx += hw(wd, size) + hw(" ", size);
    }
    inside(x, cx - hw(" ", size));
    Ln { c: format!("BT /F1 {size} Tf {x} {y} Td {} Tj ET\n", e.s(&ws.join(" "))), at, y }
}

/// Right aligned: the line ends at `xr`.
fn right(toks: &[&str], w: &str, xr: f64, y: f64) -> Ln {
    let ws = put(toks, w);
    let x = xr - hw(&ws.join(" "), FS);
    left(Enc(false), toks, w, x, y, FS)
}

fn centred(toks: &[&str], w: &str, xc: f64, y: f64) -> Ln {
    let ws = put(toks, w);
    left(Enc(false), toks, w, xc - hw(&ws.join(" "), FS) / 2.0, y, FS)
}

/// Justified like TeX: the spaces are numbers in the array of one `TJ`.
fn tex(toks: &[&str], w: &str, x: f64, y: f64, width: f64) -> Ln {
    let ws = put(toks, w);
    let tot: f64 = ws.iter().map(|t| hw(t, FS)).sum();
    let glue = (width - tot) / (ws.len() - 1) as f64;
    glue_ok(glue);
    let k = glue / FS * 1000.0;
    let (mut cx, mut at, mut arr) = (x, vec![], String::new());
    for (i, (t, wd)) in toks.iter().zip(&ws).enumerate() {
        if *t == "@" {
            at.push((cx, cx + hw(wd, FS)));
        }
        arr += &format!("({wd})");
        if i + 1 < ws.len() {
            arr += &format!(" -{k:.3} ");
        }
        cx += hw(wd, FS) + glue;
    }
    Ln { c: format!("BT /F1 {FS} Tf {x} {y} Td [{arr}] TJ ET\n"), at, y }
}

/// Justified with `Tw`: real spaces, widened.
fn twj(toks: &[&str], w: &str, x: f64, y: f64, width: f64) -> Ln {
    let ws = put(toks, w);
    let joined = ws.join(" ");
    let tw = (width - hw(&joined, FS)) / (ws.len() - 1) as f64;
    glue_ok(sp() + tw);
    let (mut cx, mut at) = (x, vec![]);
    for (t, wd) in toks.iter().zip(&ws) {
        if *t == "@" {
            at.push((cx, cx + hw(wd, FS)));
        }
        cx += hw(wd, FS) + sp() + tw;
    }
    Ln { c: format!("BT /F1 {FS} Tf {x} {y} Td {tw:.4} Tw ({joined}) Tj 0 Tw ET\n"), at, y }
}

/// Justified with the letter spacing `Tc`.
fn tcj(toks: &[&str], w: &str, x: f64, y: f64, width: f64) -> Ln {
    let ws = put(toks, w);
    let joined = ws.join(" ");
    let n = joined.chars().count();
    let tc = (width - hw(&joined, FS)) / (n - 1) as f64;
    if tc < -0.02 * FS {
        BAD.with(|v| v.set(true));
    }
    let (mut cx, mut at) = (x, vec![]);
    for (t, wd) in toks.iter().zip(&ws) {
        let k = wd.chars().count() as f64;
        if *t == "@" {
            at.push((cx, cx + hw(wd, FS) + (k - 1.0) * tc));
        }
        cx += hw(wd, FS) + k * tc + sp() + tc;
    }
    Ln { c: format!("BT /F1 {FS} Tf {x} {y} Td {tc:.4} Tc ({joined}) Tj 0 Tc ET\n"), at, y }
}

/// Every word has its own `Tm`, the line is justified.
fn wbw(toks: &[&str], w: &str, x: f64, y: f64, width: f64) -> Ln {
    let ws = put(toks, w);
    let tot: f64 = ws.iter().map(|t| hw(t, FS)).sum();
    let glue = (width - tot) / (ws.len() - 1) as f64;
    glue_ok(glue);
    let (mut cx, mut at, mut c) = (x, vec![], String::new());
    for (t, wd) in toks.iter().zip(&ws) {
        if *t == "@" {
            at.push((cx, cx + hw(wd, FS)));
        }
        c += &format!("BT /F1 {FS} Tf 1 0 0 1 {cx:.4} {y} Tm ({wd}) Tj ET\n");
        cx += hw(wd, FS) + glue;
    }
    Ln { c, at, y }
}

/// Every letter has its own `Tm`.
fn letters(toks: &[&str], w: &str, x: f64, y: f64) -> Ln {
    let ws = put(toks, w);
    let (mut cx, mut at, mut c) = (x, vec![], String::from("BT "));
    for (t, wd) in toks.iter().zip(&ws) {
        let s0 = cx;
        for ch in wd.chars() {
            c += &format!("/F1 {FS} Tf 1 0 0 1 {cx:.4} {y} Tm ({ch}) Tj ");
            cx += hw(&ch.to_string(), FS);
        }
        if *t == "@" {
            at.push((s0, cx));
        }
        cx += sp();
    }
    Ln { c: c + "ET\n", at, y }
}

const POOL: [&str; 24] = [
    "signed", "the", "paper", "on", "Monday", "morning", "before", "noon", "with", "Dana", "and", "Mira", "who", "sent", "back", "every", "page", "after", "lunch", "today",
    "about", "a", "new", "plan",
];

fn filler_toks(i: usize) -> Vec<&'static str> {
    (0..6 + i % 3).map(|k| POOL[(i * 5 + k * 3) % 24]).collect()
}

fn fills(kind: u8, xr: f64) -> Vec<Ln> {
    (0..3)
        .map(|i| {
            let (t, y) = (filler_toks(i), 140.0 - 20.0 * i as f64);
            match kind {
                0 => left(Enc(false), &t, "", 72.0, y, FS),
                1 => tex(&t, "", 72.0, y, 468.0),
                2 => twj(&t, "", 72.0, y, 468.0),
                3 => wbw(&t, "", 72.0, y, 468.0),
                _ => right(&t, "", xr, y),
            }
        })
        .collect()
}

fn one(lines: Vec<Ln>, fl: Vec<Ln>, extra: &str) -> Spec {
    let (mut c, mut bx) = (String::new(), vec![]);
    for l in &lines {
        c += &l.c;
        for &(a, b) in &l.at {
            bx.push([a + 0.3, l.y - 5.0, b - 0.1, l.y + 12.0]);
        }
    }
    for l in &fl {
        c += &l.c;
    }
    c += extra;
    Spec { pages: vec![(c, bx)], rotate: None, two_byte: false, widths_used: false }
}

const PRE: &str = "Alpha    ";

fn raw_pre(w: &str, x: f64, tail: &str) -> (String, f64) {
    (format!("BT /F1 12 Tf {x} 700 Td [({PRE}{w}) -3000 {tail}] TJ ET\n"), x + hw(PRE, FS))
}

fn box_at(x: f64, w: f64, y: f64) -> [f64; 4] {
    [x + 0.3, y - 5.0, x + w - 0.1, y + 12.0]
}

fn s_plain(w: &str) -> Spec {
    one(vec![left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS)], fills(0, 0.0), "")
}

fn s_centred(w: &str) -> Spec {
    let x = 306.0 - (hw(PRE, FS) + hw(w, FS) + 36.0 + hw("end", FS)) / 2.0;
    inside(x, 540.0);
    let (c, xw) = raw_pre(w, x, "(end)");
    let mut s = one(vec![], fills(4, 540.0), &c);
    s.pages[0].1.push(box_at(xw, hw(w, FS), 700.0));
    s
}

fn s_first(w: &str) -> Spec {
    let c = format!("BT /F1 12 Tf 72 700 Td [({w}) -3000 (end)] TJ ET\n");
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.push(box_at(72.0, hw(w, FS), 700.0));
    s
}

fn s_last_centred(w: &str) -> Spec {
    let x = 306.0 - (hw("Alpha", FS) + 36.0 + hw(w, FS)) / 2.0;
    inside(x, 540.0);
    let c = format!("BT /F1 12 Tf {x} 700 Td [(Alpha) -3000 ({w})] TJ ET\n");
    let mut s = one(vec![], fills(4, 540.0), &c);
    s.pages[0].1.push(box_at(x + hw("Alpha", FS) + 36.0, hw(w, FS), 700.0));
    s
}

fn s_two_runs(w: &str) -> Spec {
    let c = format!("BT /F1 12 Tf 72 700 Td [({PRE}{w}) -3000 (mid) -3000 ({w})] TJ ET\n");
    let s1 = 72.0 + hw(PRE, FS);
    let s2 = s1 + hw(w, FS) + 36.0 + hw("mid", FS) + 36.0;
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.extend([box_at(s1, hw(w, FS), 700.0), box_at(s2, hw(w, FS), 700.0)]);
    s
}

fn s_cm2(w: &str) -> Spec {
    let c = format!("q 2 0 0 2 0 0 cm BT /F1 12 Tf 36 350 Td [({PRE}{w}) -3000 (end)] TJ ET Q\n");
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.push([72.0 + 2.0 * hw(PRE, FS) + 0.3, 692.0, 72.0 + 2.0 * (hw(PRE, FS) + hw(w, FS)) - 0.1, 722.0]);
    s
}

fn s_table_right(w: &str) -> Spec {
    let mut l = vec![left(Enc(false), &["Name"], "", 72.0, 700.0, FS)];
    l.push(right(&["Alpha", "@"], w, 540.0, 700.0));
    let rows: Vec<Ln> = (0..3)
        .flat_map(|i| {
            let y = 140.0 - 20.0 * i as f64;
            [left(Enc(false), &["Dana"], "", 72.0, y, FS), right(&["Alpha", "88"], "", 540.0, y)]
        })
        .collect();
    one(l, rows, "")
}

fn s_kerned(w: &str) -> Spec {
    let c = format!("BT /F1 12 Tf 72 700 Td [(Al) 40 (pha) 30 (    {w}) -3000 (e) 25 (nd)] TJ ET\n");
    let x = 72.0 + hw("Alpha    ", FS) - 0.84;
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.push(box_at(x, hw(w, FS), 700.0));
    s
}

fn s_sizes_line(w: &str) -> Spec {
    let c = format!("BT /F1 12 Tf 72 700 Td ({PRE}) Tj /F1 18 Tf ({w}) Tj /F1 12 Tf [-3000 (end)] TJ ET\n");
    let x = 72.0 + hw(PRE, FS);
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.push([x + 0.3, 690.0, x + hw(w, 18.0) - 0.1, 716.0]);
    s
}

fn s_letters(w: &str) -> Spec {
    one(vec![letters(&["Alpha", "@", "end"], w, 72.0, 700.0)], fills(0, 0.0), "")
}

const TJ_TOKS: [&str; 8] = ["Alpha", "bravo", "@", "signed", "the", "paper", "on", "Monday"];

fn s_tex(w: &str) -> Spec {
    one(vec![tex(&TJ_TOKS, w, 72.0, 700.0, 468.0)], fills(1, 0.0), "")
}

fn s_tc(w: &str) -> Spec {
    one(vec![tcj(&TJ_TOKS, w, 72.0, 700.0, 468.0)], fills(0, 0.0), "")
}

fn s_tw(w: &str) -> Spec {
    one(vec![twj(&TJ_TOKS, w, 72.0, 700.0, 468.0)], fills(2, 0.0), "")
}

/// A ragged paragraph in which two other lines by chance end where the line with one of the words ends.
fn s_chance_end(w: &str) -> Spec {
    let end = 72.0 + hw("Alpha ", FS) + hw(&words40()[20], FS) + hw(" end", FS);
    let c: String = [("Mira", 500.0), ("Dana", 480.0)].iter().map(|(t, y)| format!("BT /F1 12 Tf {:.3} {y} Td ({t}) Tj ET\n", end - hw(t, FS))).collect();
    one(vec![left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS)], fills(0, 0.0), &c)
}

/// A wide word spacing that a kern behind every space takes back.
fn s_tw_back(w: &str) -> Spec {
    let c = format!("BT /F1 12 Tf 33 Tw 72 700 Td [(Paid )2750(to )2750({w} )2750(today)] TJ ET BT 0 Tw ET\n");
    let mut s = one(vec![], fills(2, 0.0), &c);
    s.pages[0].1.push(box_at(72.0 + hw("Paid to ", FS), hw(w, FS), 700.0));
    s
}

fn s_wbw(w: &str) -> Spec {
    one(vec![wbw(&TJ_TOKS, w, 72.0, 700.0, 468.0)], fills(3, 0.0), "")
}

fn s_twenty_places(w: &str) -> Spec {
    let (mut c, mut bx) = (String::new(), vec![]);
    for i in 0..20 {
        let (p, y) = (format!("{}    ", &"Alphabet soup is served"[..3 + i]), 780.0 - 30.0 * i as f64);
        c += &format!("BT /F1 12 Tf 72 {y} Td [({p}{w}) -3000 (end)] TJ ET\n");
        bx.push(box_at(72.0 + hw(&p, FS), hw(w, FS), y));
    }
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.extend(bx);
    s
}

fn s_twice(w: &str) -> Spec {
    one(vec![tex(&["Alpha", "@", "mid", "@", "end", "text", "signed"], w, 72.0, 700.0, 468.0)], fills(1, 0.0), "")
}

fn s_thrice(w: &str) -> Spec {
    one(vec![tex(&["Alpha", "@", "mid", "@", "some", "@", "end", "signed"], w, 72.0, 700.0, 468.0)], fills(1, 0.0), "")
}

fn s_twenty_tex(w: &str) -> Spec {
    let ls: Vec<Ln> = (0..20)
        .map(|i| {
            let mut t = filler_toks(i + 3);
            t.truncate(5 + i % 4);
            t.insert(1 + i % 3, "@");
            tex(&t, w, 72.0, 760.0 - 25.0 * i as f64, 468.0)
        })
        .collect();
    one(ls, fills(1, 0.0), "")
}

fn s_underlined(w: &str) -> Spec {
    let l = left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS);
    let len = hw(&format!("Alpha {w} end"), FS);
    one(vec![l], fills(0, 0.0), &format!("72 697 {len} 0.6 re f\n"))
}

fn s_framed(w: &str) -> Spec {
    let l = left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS);
    let (a, b) = l.at[0];
    one(vec![l], fills(0, 0.0), &format!("{} 696 {} 16 re S\n", a - 2.0, b - a + 4.0))
}

fn s_table_col(w: &str) -> Spec {
    let mut c = String::new();
    let rows = [("Name", "Amount"), ("@", "120"), ("Dana", "88"), ("Mira", "17")];
    let mut s = Spec { pages: vec![], rotate: None, two_byte: false, widths_used: false };
    let mut bx = vec![];
    for (i, (a, b)) in rows.iter().enumerate() {
        let y = 720.0 - 22.0 * i as f64;
        let name = if *a == "@" { w } else { a };
        c += &format!("BT /F1 12 Tf 80 {y} Td ({name}) Tj ET\nBT /F1 12 Tf 320 {y} Td ({b}) Tj ET\n72 {} m 540 {} l S\n", y - 6.0, y - 6.0);
        if *a == "@" {
            bx.push(box_at(80.0, hw(w, FS), y));
        }
    }
    c += "300 698 m 300 746 l S\n72 698 m 72 746 l S\n";
    for l in fills(0, 0.0) {
        c += &l.c;
    }
    s.pages.push((c, bx));
    s
}

fn s_two_pages(w: &str) -> Spec {
    let a = one(vec![left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS)], fills(0, 0.0), "");
    let b = one(vec![tex(&TJ_TOKS, w, 72.0, 600.0, 468.0)], fills(1, 0.0), "");
    Spec { pages: a.pages.into_iter().chain(b.pages).collect(), rotate: None, two_byte: false, widths_used: false }
}

fn s_two_sizes(w: &str) -> Spec {
    let l1 = left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS);
    let l2 = left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 660.0, 18.0);
    let mut s = one(vec![l1], fills(0, 0.0), &l2.c);
    s.pages[0].1.push([l2.at[0].0 + 0.3, 650.0, l2.at[0].1 - 0.1, 680.0]);
    s
}

fn s_rotated(w: &str) -> Spec {
    let mut s = s_plain(w);
    s.rotate = Some(90);
    s
}

fn s_turned(w: &str) -> Spec {
    let mut ls = vec![left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 500.0, FS)];
    for i in 0..3 {
        ls.push(left(Enc(false), &filler_toks(i), "", 72.0, 440.0 - 20.0 * i as f64, FS));
    }
    let mut c = String::from("q 0 1 -1 0 700 0 cm\n");
    let mut bx = vec![];
    for l in &ls {
        c += &l.c;
        for &(a, b) in &l.at {
            // text space (x, y) lies at user space (700 - y, x)
            bx.push([700.0 - (l.y + 12.0), a + 0.3, 700.0 - (l.y - 5.0), b - 0.1]);
        }
    }
    Spec { pages: vec![(c + "Q\n", bx)], rotate: None, two_byte: false, widths_used: false }
}

fn s_two_byte(w: &str) -> Spec {
    let mut s = one(
        vec![left(Enc(true), &["Alpha", "@", "end"], w, 72.0, 700.0, FS)],
        vec![left(Enc(true), &["signed", "the", "paper"], "", 72.0, 640.0, FS), left(Enc(true), &["Dana", "sent"], "", 72.0, 620.0, FS)],
        "",
    );
    s.two_byte = true;
    s
}

fn s_two_centred_same(w: &str) -> Spec {
    let ls = vec![centred(&["Alpha", "@", "end"], w, 306.0, 700.0), centred(&["Alpha", "@", "end"], w, 306.0, 676.0), centred(&["Alpha", "@", "end"], w, 306.0, 652.0)];
    one(ls, fills(4, 540.0), "")
}

/// A covered word alone on its line at a place that nothing else on the page shares.
fn s_alone(w: &str) -> Spec {
    one(vec![left(Enc(false), &["@"], w, 213.0, 700.0, FS)], fills(0, 0.0), "")
}

/// A line whose alignment cannot be told: it starts and ends where nothing else does, and is not centred.
fn s_unknown(w: &str) -> Spec {
    one(vec![left(Enc(false), &["Alpha", "@", "end"], w, 213.0, 700.0, FS)], fills(0, 0.0), "")
}

/// A line that is not at the start of any other line, in a column that others share: the covered text is the middle one.
fn s_columns_three(w: &str) -> Spec {
    let mut c = String::new();
    let mut bx = vec![];
    let rows = [("Name", "City", "Sum"), ("@", "Rome", "120"), ("Dana", "Oslo", "88"), ("Mira", "Bern", "17")];
    for (i, (a, b, d)) in rows.iter().enumerate() {
        let y = 720.0 - 22.0 * i as f64;
        let name = if *a == "@" { w } else { a };
        c += &format!("BT /F1 12 Tf 80 {y} Td ({name}) Tj ET\nBT /F1 12 Tf 240 {y} Td ({b}) Tj ET\nBT /F1 12 Tf 400 {y} Td ({d}) Tj ET\n");
        if *a == "@" {
            bx.push(box_at(80.0, hw(w, FS), y));
        }
    }
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.extend(bx);
    s
}

/// A table whose every cell has its own four border lines, as word processors write them. The first column is narrow,
/// so long words end close to its right border.
fn s_ruled_cells(w: &str) -> Spec {
    let mut c = String::from("0.5 w\n");
    let mut bx = vec![];
    let cols = [72.0, 142.0, 300.0, 400.0];
    let rows = [("Name", "City", "Sum"), ("@", "Rome", "120"), ("Dana", "Oslo", "88"), ("Mira", "Bern", "17")];
    for (i, (a, b, d)) in rows.iter().enumerate() {
        let y = 720.0 - 22.0 * i as f64;
        let name = if *a == "@" { w } else { a };
        for (k, t) in [name, b, d].iter().enumerate() {
            let (x0, x1) = (cols[k], cols[k + 1]);
            c += &format!("BT /F1 12 Tf {} {y} Td ({t}) Tj ET\n", x0 + 4.0);
            let (lo, hi) = (y - 6.0, y + 16.0);
            c += &format!("{x0} {lo} m {x1} {lo} l S\n{x0} {hi} m {x1} {hi} l S\n{x0} {lo} m {x0} {hi} l S\n{x1} {lo} m {x1} {hi} l S\n");
        }
        if *a == "@" {
            if 76.0 + hw(w, FS) > 140.0 {
                BAD.with(|v| v.set(true));
            }
            bx.push(box_at(76.0, hw(w, FS), y));
        }
    }
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.extend(bx);
    s
}

/// A column of entries of one width (numbers, codes) aligned to the right, with a column after it: the covered entry
/// is as wide as the others or not.
fn s_one_width(w: &str) -> Spec {
    let r = words40()[20].clone();
    let mut c = String::new();
    let mut bx = vec![];
    for (i, b) in ["@", r.as_str(), r.as_str(), r.as_str()].iter().enumerate() {
        let y = 720.0 - 22.0 * i as f64;
        let t = if *b == "@" { w } else { b };
        let x = 300.0 - hw(t, FS);
        if x < 160.0 {
            BAD.with(|v| v.set(true));
        }
        c += &format!("BT /F1 12 Tf {x} {y} Td ({t}) Tj ET\nBT /F1 12 Tf 400 {y} Td ({}) Tj ET\n", 17 + i);
        if *b == "@" {
            bx.push(box_at(x, hw(w, FS), y));
        }
    }
    let mut s = one(vec![], fills(0, 0.0), &c);
    s.pages[0].1.extend(bx);
    s
}

/// A table whose cells are written one by one in a font that lists only the letters it uses: the only space of the
/// font is the one in the covered name, when the name has one.
fn s_lone_space(w: &str) -> Spec {
    let t = if w.len() % 2 == 1 && w.len() > 2 { format!("{} {}", &w[..1], &w[1..]) } else { w.to_string() };
    let c = format!(
        "BT /F1 12 Tf 72 700 Td (Name) Tj ET\nBT /F1 12 Tf 160 700 Td ({t}) Tj ET\nBT /F1 12 Tf 72 676 Td (Rent) Tj ET\nBT /F1 12 Tf 330 676 Td (Paid) Tj ET\nBT /F1 12 Tf 72 652 Td (Heat) Tj ET\nBT /F1 12 Tf 330 652 Td (Due) Tj ET\n"
    );
    Spec { pages: vec![(c, vec![box_at(160.0, hw(&t, FS), 700.0)])], rotate: None, two_byte: false, widths_used: true }
}

/// A marker behind the covered word only, as wide as the word.
fn s_highlighted(w: &str) -> Spec {
    let l = left(Enc(false), &["Alpha", "@", "end"], w, 72.0, 700.0, FS);
    let (a, b) = l.at[0];
    one(vec![l], fills(0, 0.0), &format!("1 1 0 rg {a} 697 {} 13 re f 0 g\n", b - a))
}

pub(super) fn surroundings() -> Vec<Surr> {
    let t = |name, spec: fn(&str) -> Spec| Surr { name, spec };
    vec![
        t("plain, spaces between words", s_plain),
        t("centred", s_centred),
        t("covered run first", s_first),
        t("covered run last, centred", s_last_centred),
        t("two covered runs", s_two_runs),
        t("inside q cm with a scale of two", s_cm2),
        t("table cell right-aligned", s_table_right),
        t("kerned TJ", s_kerned),
        t("a line with two sizes", s_sizes_line),
        t("letter by letter (Tm each)", s_letters),
        t("TeX-justified", s_tex),
        t("Tw-justified", s_tw),
        t("Tc-justified", s_tc),
        t("word spacing taken back by a kern", s_tw_back),
        t("two other lines end there by chance", s_chance_end),
        t("word by word", s_wbw),
        t("same word in twenty lines", s_twenty_places),
        t("same word twice in one line", s_twice),
        t("same word three times in one line", s_thrice),
        t("twenty lines justified", s_twenty_tex),
        t("underlined", s_underlined),
        t("framed", s_framed),
        t("table column", s_table_col),
        t("two pages", s_two_pages),
        t("two sizes", s_two_sizes),
        t("rotated page", s_rotated),
        t("turned cm", s_turned),
        t("two-byte codes", s_two_byte),
        t("the same word on three centred lines", s_two_centred_same),
        t("a covered word alone, place nothing else shares", s_alone),
        t("alignment that cannot be told", s_unknown),
        t("table with three columns", s_columns_three),
        t("table with ruled cells", s_ruled_cells),
        t("highlighted", s_highlighted),
        t("a column of numbers of one width", s_one_width),
        t("a cell with the only space of its font", s_lone_space),
    ]
}

// ---- reading the copy ----

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Tok {
    Op(String),
    Num(f64),
    Bytes(Vec<u8>),
    Open,
    Close,
}

fn flat(o: &Object, out: &mut Vec<Tok>) {
    match o {
        Object::Integer(i) => out.push(Tok::Num(*i as f64)),
        Object::Real(r) => out.push(Tok::Num(*r)),
        Object::String(s, _) => out.push(Tok::Bytes(s.clone())),
        Object::Name(n) => out.push(Tok::Bytes(n.clone())),
        Object::Array(a) => {
            out.push(Tok::Open);
            a.iter().for_each(|x| flat(x, out));
            out.push(Tok::Close);
        }
        _ => out.push(Tok::Bytes(vec![])),
    }
}

/// Every instruction of every page of the copy, flattened.
pub(super) fn toks(pdf: &[u8]) -> Vec<Tok> {
    let d = Document::load_mem(pdf).unwrap();
    let mut out = vec![];
    for id in d.get_pages().values() {
        let c = Content::decode(&d.get_page_content(*id)).unwrap();
        for op in c.operations {
            op.operands.iter().for_each(|o| flat(o, &mut out));
            out.push(Tok::Op(op.operator));
        }
        out.push(Tok::Op("%page".into()));
    }
    out
}

fn shown(rot: Option<i64>, b: &[f64; 4]) -> [f64; 4] {
    let (x0, y0, x1, y1) = (b[0], b[1], b[2], b[3]);
    match rot {
        None | Some(0) => frac(x0, y0, x1, y1),
        Some(r) => {
            let (fx0, fx1, fy0, fy1) = (x0 / W, x1 / W, y0 / H, y1 / H);
            match r {
                90 => [fy0, fx0, fy1 - fy0, fx1 - fx0],
                180 => [1.0 - fx1, fy0, fx1 - fx0, fy1 - fy0],
                _ => [1.0 - fy1, 1.0 - fx1, fy1 - fy0, fx1 - fx0],
            }
        }
    }
}

fn requests(s: &Spec) -> Vec<Request> {
    s.pages.iter().enumerate().map(|(i, (_, bx))| Request { page: i, rects: bx.iter().map(|b| shown(s.rotate, b)).collect(), whole_lines: WHOLE.with(|w| w.get()) }).collect()
}

fn build_spec(s: &Spec) -> Vec<u8> {
    engine();
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let font = if s.two_byte {
        // like makers that name a cut font after the letters it holds ("ABCDEF+Foo")
        let mut h: u32 = 7;
        for b in s.pages.iter().flat_map(|p| p.0.bytes()) {
            h = h.wrapping_mul(31).wrapping_add(b as u32);
        }
        let name: String = (0..6).map(|k| (b'A' + ((h >> (k * 5)) % 26) as u8) as char).collect::<String>() + "+Foo";
        let name = name.as_str();
        let widths: Vec<Object> = (32..127).map(|c| Object::Integer(std14::HELVETICA[c - 32] as i64)).collect();
        let ff = doc.add_object(Stream::new(Dictionary::new(), super::fontcut::synthetic(128)));
        let fdesc = doc.add_object(dictionary! {"Type" => "FontDescriptor", "FontName" => name, "Flags" => 4, "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()], "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80, "FontFile2" => ff});
        let cf = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => name, "CIDToGIDMap" => "Identity", "FontDescriptor" => fdesc, "DW" => 1000, "W" => vec![Object::Integer(32), Object::Array(widths)]});
        // the table to Unicode that makers write with such a font: here each code is its letter
        let tu = doc.add_object(Stream::new(
            Dictionary::new(),
            b"begincmap\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n1 beginbfrange\n<0020> <007E> <0020>\nendbfrange\nendcmap\n".to_vec(),
        ));
        dictionary! {"Type" => "Font", "Subtype" => "Type0", "BaseFont" => name, "Encoding" => "Identity-H", "DescendantFonts" => vec![Object::Reference(cf)], "ToUnicode" => tu}
    } else if s.widths_used {
        let mut used = [false; 128];
        for p in &s.pages {
            let mut inside = false;
            for b in p.0.bytes() {
                match b {
                    b'(' => inside = true,
                    b')' => inside = false,
                    b if inside && (32..127).contains(&b) => used[b as usize] = true,
                    _ => {}
                }
            }
        }
        let widths: Vec<Object> = (32..127).map(|c| Object::Integer(if used[c] { std14::HELVETICA[c - 32] as i64 } else { 0 })).collect();
        dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "ABCDEF+Sans", "FirstChar" => 32, "LastChar" => 126, "Widths" => widths}
    } else {
        dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"}
    };
    let font = doc.add_object(font);
    let mut kids: Vec<Object> = vec![];
    for (c, _) in &s.pages {
        let cid = doc.add_object(Stream::new(Dictionary::new(), c.clone().into_bytes()));
        let mut pd = dictionary! {
            "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => cid, "Resources" => dictionary! {"Font" => dictionary! {"F1" => font}},
        };
        if let Some(r) = s.rotate {
            pd.set("Rotate", r);
        }
        kids.push(doc.add_object(pd).into());
    }
    doc.objects.insert(pages, Object::Dictionary(dictionary! {"Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids}));
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
    doc.trailer.set("Root", cat);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// The copy of a page, as the instructions of every page. None when a page became a picture.
fn run(spec: &Spec) -> Option<Vec<Tok>> {
    let o = redact(&build_spec(spec), &requests(spec)).unwrap_or_else(|e| panic!("{e}"));
    if o.pages.iter().any(|p| matches!(p.kind, Kind::Picture { .. })) {
        return None;
    }
    Some(toks(&o.pdf))
}

fn spec_if_fits(s: &Surr, w: &str) -> Option<Spec> {
    BAD.with(|v| v.set(false));
    let spec = (s.spec)(w);
    (!BAD.with(|v| v.get())).then_some(spec)
}

pub(super) struct Row {
    pub name: &'static str,
    /// Words whose original exists.
    pub cands: usize,
    /// Of those, the words whose copy is the one the attacker holds.
    pub fit: usize,
    pub true_in: bool,
    pub picture: bool,
}

/// The attacker that reads only the copy of the word `truth`, and asks which words of the list could be under it.
pub(super) fn attack(s: &Surr, list: &[String], truth: &str) -> Row {
    NO_VERIFY.with(|v| v.set(true));
    NO_COMPARE.with(|v| v.set(true));
    let row = match spec_if_fits(s, truth).and_then(|sp| run(&sp)) {
        None => Row { name: s.name, cands: list.len(), fit: list.len(), true_in: true, picture: true },
        Some(obs) => {
            let cands: Vec<&String> = list.iter().filter(|c| spec_if_fits(s, c).is_some()).collect();
            let fit = cands.iter().filter(|c| run(&(s.spec)(c)).as_ref() == Some(&obs)).count();
            Row { name: s.name, cands: cands.len(), fit, true_in: run(&(s.spec)(truth)).as_ref() == Some(&obs), picture: false }
        }
    };
    NO_VERIFY.with(|v| v.set(false));
    NO_COMPARE.with(|v| v.set(false));
    row
}

fn record_to(file: &str, l: &str) {
    println!("{l}");
    if let Ok(dir) = std::env::var("ATTACK_OUT") {
        use std::io::Write;
        let tag = std::env::var("ATTACK_TAG").unwrap_or_else(|_| "run".into());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{dir}/{file}-{tag}.tsv")) {
            let _ = writeln!(f, "{l}");
        }
    }
}

// ---- the equality test: the strongest attacker there is for a method without a secret ----

pub(super) struct Eq {
    pub name: &'static str,
    /// Originals that could be made (the word fits the line).
    pub fit: usize,
    /// Words left out because no original exists with them.
    pub left_out: usize,
    /// Copies equal to the first copy, byte for byte (the first counts).
    pub equal: usize,
    pub pictures: usize,
    /// Lines that were covered whole, over all copies.
    pub whole: usize,
}

/// Makes the original of the surrounding with each word, redacts it and compares the whole files byte for byte.
pub(super) fn equality(s: &Surr, list: &[String]) -> Eq {
    NO_VERIFY.with(|v| v.set(true));
    NO_COMPARE.with(|v| v.set(true));
    let mut e = Eq { name: s.name, fit: 0, left_out: 0, equal: 0, pictures: 0, whole: 0 };
    let mut first: Option<Vec<u8>> = None;
    for w in list {
        let Some(spec) = spec_if_fits(s, w) else {
            e.left_out += 1;
            continue;
        };
        e.fit += 1;
        let o = redact(&build_spec(&spec), &requests(&spec)).unwrap_or_else(|er| panic!("{er}"));
        for p in &o.pages {
            match &p.kind {
                Kind::Picture { .. } => e.pictures += 1,
                Kind::Text { lines_covered_whole, .. } => e.whole += lines_covered_whole,
            }
        }
        match &first {
            None => {
                first = Some(o.pdf);
                e.equal = 1;
            }
            Some(f) => {
                e.equal += usize::from(*f == o.pdf);
                if *f != o.pdf && std::env::var("ATTACK_DEBUG").is_ok() {
                    println!("  differs: {w} ({:.2} pt wide)", hw(w, FS));
                    let show = |p: &[u8]| {
                        let d = Document::load_mem(p).unwrap();
                        let id = *d.get_pages().values().next().unwrap();
                        String::from_utf8_lossy(&d.get_page_content(id)).replace("\n", " ")
                    };
                    println!("    first: {}\n    this:  {}", show(f), show(&o.pdf));
                }
            }
        }
    }
    NO_VERIFY.with(|v| v.set(false));
    NO_COMPARE.with(|v| v.set(false));
    e
}

pub(super) fn eq_line(e: &Eq) -> String {
    let tag = FAULT.with(|f| f.get());
    format!(
        "{}\t{} of {} equal\t{} left out\t{} pictures\t{} lines covered whole{}",
        e.name,
        e.equal,
        e.fit,
        e.left_out,
        e.pictures,
        e.whole,
        if tag.is_empty() { String::new() } else { format!("\t(fault {tag})") }
    )
}

/// Forty words that span the widths: the ordinary test. The 600 are `#[ignore]` and run in the gate and in CI.
fn words40() -> Vec<String> {
    let mut v = words();
    v.sort_by(|a, b| hw(a, FS).partial_cmp(&hw(b, FS)).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    (0..40).map(|i| v[i * (n - 1) / 39].clone()).collect()
}

/// How many lines a surrounding is meant to cover whole for each word (the alignment of that line is unknowable).
fn meant_whole(name: &str) -> usize {
    usize::from(name == "alignment that cannot be told")
}

fn all_equal(list: &[String]) {
    let mut bad = Vec::new();
    for s in surroundings() {
        let e = equality(&s, list);
        record_to("equal", &eq_line(&e));
        if e.equal != e.fit || e.pictures != 0 || e.whole != meant_whole(s.name) * e.fit || e.fit == 0 {
            bad.push(eq_line(&e));
        }
    }
    assert!(bad.is_empty(), "copies differ or pages changed kind:\n{}", bad.join("\n"));
}

#[test]
fn copies_are_equal_byte_for_byte_with_forty_words() {
    all_equal(&words40());
}

#[test]
#[ignore]
fn copies_are_equal_byte_for_byte_with_600_words() {
    all_equal(&words());
}

/// A box drawn by hand is wider or narrower than the word under it; over text it counts only as "these letters go".
/// The same word under boxes of other sizes must give the same copy, byte for byte. The tables and the drawings
/// beside a word get boxes that reach out to their lines; every other surrounding small ones.
#[test]
fn boxes_of_other_sizes_over_the_same_word_give_the_same_copy() {
    let bad = other_boxes();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_drawing_dropped_because_it_lies_under_a_box_is_seen() {
    FAULT.with(|f| f.set("drop_under_box"));
    let bad = other_boxes();
    FAULT.with(|f| f.set(""));
    assert!(bad.iter().any(|l| l.starts_with("table with ruled cells")), "planted fault drop_under_box: {bad:?}");
}

#[test]
fn a_cell_border_that_follows_the_covered_word_is_seen() {
    seen("table with ruled cells", "no_fixed_ends");
}

#[test]
fn a_covered_cell_aligned_by_its_own_ends_is_seen() {
    seen("a column of numbers of one width", "run_alone_aligned");
}

fn other_boxes() -> Vec<String> {
    // growth of the box to the left, below, to the right and above, in points (less than a space beside the word)
    let tables = ["table cell right-aligned", "table column", "table with three columns", "table with ruled cells"];
    let drawn = ["highlighted", "underlined", "framed"];
    let small: [[f64; 4]; 3] = [[1.0, 1.0, 1.0, 1.0], [0.0, -2.0, 0.8, -2.0], [-0.2, 0.0, 1.2, 3.0]];
    let big: [[f64; 4]; 3] = [[3.2, 4.0, 3.2, 2.0], [0.0, 1.0, 6.0, 0.0], [2.0, -3.0, 0.0, -3.0]];
    let mid: [[f64; 4]; 2] = [[3.0, 4.0, 3.0, 2.0], [0.0, 3.0, 3.0, -3.0]];
    let list: Vec<String> = words40().into_iter().step_by(5).collect();
    let mut bad = Vec::new();
    NO_VERIFY.with(|v| v.set(true));
    NO_COMPARE.with(|v| v.set(true));
    for s in surroundings() {
        let mut grow: Vec<[f64; 4]> = small.to_vec();
        if tables.contains(&s.name) {
            grow.extend(big);
        } else if drawn.contains(&s.name) {
            grow.extend(mid);
        }
        let (mut same, mut all) = (0, 0);
        for w in &list {
            let Some(spec) = spec_if_fits(&s, w) else { continue };
            let first = redact(&build_spec(&spec), &requests(&spec)).unwrap_or_else(|e| panic!("{e}")).pdf;
            for g in &grow {
                let mut sp = (s.spec)(w);
                for (_, bx) in sp.pages.iter_mut() {
                    for b in bx.iter_mut() {
                        *b = [b[0] - g[0], b[1] - g[1], b[2] + g[2], b[3] + g[3]];
                    }
                }
                all += 1;
                let o = redact(&build_spec(&sp), &requests(&sp)).unwrap_or_else(|e| panic!("{e}"));
                same += usize::from(o.pdf == first);
            }
        }
        let l = format!("{}\t{} of {} copies with other boxes equal", s.name, same, all);
        record_to("boxes", &l);
        if same != all || all == 0 {
            bad.push(l);
        }
    }
    NO_VERIFY.with(|v| v.set(false));
    NO_COMPARE.with(|v| v.set(false));
    bad
}

fn find(name: &str) -> Surr {
    surroundings().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no surrounding {name}"))
}

#[test]
fn the_attack_that_reads_only_the_copy_finds_every_word_that_fits() {
    let all = words40();
    let mut bad = Vec::new();
    for s in surroundings() {
        let r = attack(&s, &all, &all[17]);
        let l = format!("{}\t{} of {} words fit\t{}", r.name, r.fit, r.cands, if r.picture { "picture" } else { "text" });
        record_to("attack", &l);
        if !r.true_in || r.fit != r.cands || r.picture {
            bad.push(l);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A planted fault in the code must be seen by the equality test: some copies are no longer equal to the first.
fn seen(name: &str, fault: &'static str) {
    FAULT.with(|f| f.set(fault));
    let e = equality(&find(name), &words40());
    let line = eq_line(&e);
    FAULT.with(|f| f.set(""));
    record_to("planted", &line);
    assert!(e.equal < e.fit, "planted fault {fault} in {name}: still {} of {} copies equal", e.equal, e.fit);
}

#[test]
fn an_end_shared_by_chance_is_seen() {
    seen("two other lines end there by chance", "chance_edge");
}

#[test]
fn a_space_known_only_from_the_covered_name_is_seen() {
    seen("a cell with the only space of its font", "space_from_font");
}

#[test]
fn a_font_tag_made_from_the_letters_is_seen() {
    seen("two-byte codes", "keep_font_tag");
}

#[test]
fn a_cover_as_long_as_the_word_is_seen() {
    seen("plain, spaces between words", "cover_word_width");
}

#[test]
fn a_cover_drawn_from_the_asked_box_is_seen() {
    seen("plain, spaces between words", "cover_from_box");
}

#[test]
fn the_old_start_kept_on_a_centred_line_is_seen() {
    seen("centred", "old_start_centred");
}

#[test]
fn the_old_spaces_are_seen() {
    seen("TeX-justified", "exact_spaces");
    seen("Tw-justified", "exact_spaces");
}

#[test]
fn the_old_letter_spacing_is_seen() {
    seen("Tc-justified", "exact_tc");
}

#[test]
fn the_old_end_of_an_underline_is_seen() {
    seen("underlined", "exact_underline");
}

#[test]
fn an_alignment_taken_from_a_line_with_the_same_covered_word_is_seen() {
    seen("the same word on three centred lines", "anchor_same_text");
}

#[test]
fn whole_lines_leave_nothing_to_measure() {
    WHOLE.with(|w| w.set(true));
    let all = words40();
    for name in ["plain, spaces between words", "centred", "TeX-justified", "table cell right-aligned", "Tc-justified", "same word twice in one line"] {
        let e = equality(&find(name), &all);
        record_to("equal", &format!("whole lines: {}", eq_line(&e)));
        assert!(e.equal == e.fit && e.pictures == 0, "{name}: {} of {} copies equal", e.equal, e.fit);
    }
    WHOLE.with(|w| w.set(false));
}

thread_local!(static WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

#[test]
fn a_composite_font_whose_letters_cannot_be_named_makes_a_picture_of_the_new_page() {
    // without a table to Unicode a reader guesses each letter from its code; the cut gives new codes and the program
    // has no table of codes to name them by, so the page does not stay text with the old codes
    let spec = s_two_byte("QXZJ");
    let mut doc = Document::load_mem(&build_spec(&spec)).unwrap();
    for o in doc.objects.values_mut() {
        if let Object::Dictionary(d) = o {
            d.remove(b"ToUnicode");
        }
    }
    let mut pdf = Vec::new();
    doc.save_to(&mut pdf).unwrap();
    let o = redact(&pdf, &requests(&spec)).unwrap_or_else(|e| panic!("{e}"));
    assert!(o.pages.iter().all(|p| matches!(&p.kind, Kind::Picture { reason } if reason.contains("table to Unicode") && reason.contains("as laid out again"))), "{:?}", o.pages);
}

#[test]
fn a_font_that_holds_only_the_letters_of_the_page() {
    // the covered letters stand nowhere else in the document: after the cut their outlines are gone from the file,
    // the outlines of the letters that stay are still there
    let word = "QXZJ";
    let spec = s_two_byte(word);
    let o = redact(&build_spec(&spec), &requests(&spec)).unwrap_or_else(|e| panic!("{e}"));
    assert!(o.pages.iter().all(|p| matches!(p.kind, Kind::Text { .. })), "{:?}", o.pages);
    let doc = Document::load_mem(&o.pdf).unwrap();
    let mut found = false;
    for obj in doc.objects.values() {
        let Object::Stream(s) = obj else { continue };
        if !s.dict.has(b"Length1") {
            continue;
        }
        found = true;
        let bytes = s.decompressed_content().unwrap();
        let has = |g: usize| {
            let n = super::fontcut::outline_of(g);
            bytes.windows(n.len()).any(|w| w == n.as_slice())
        };
        for c in word.bytes() {
            assert!(!has(c as usize), "the outline of {} is still in the font", c as char);
        }
        for c in "Alpha end signed the paper Dana sent".bytes().filter(|c| *c != b' ') {
            assert!(has(c as usize), "the outline of {} is gone", c as char);
        }
    }
    assert!(found, "the font program is not in the copy");
    assert!(!String::from_utf8_lossy(&o.pdf).contains("QXZJ"));
}

#[test]
fn a_font_kind_that_cannot_be_cut_makes_the_page_a_picture() {
    let spec = s_two_byte("QXZJ");
    let doc = Document::load_mem(&build_spec(&spec)).unwrap();
    let ids: Vec<_> = doc.objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(|d| d.has(b"FontFile2"))).map(|(i, _)| *i).collect();
    assert_eq!(ids.len(), 1);
    for kind in [b"FontFile".as_slice(), b"FontFile3".as_slice()] {
        let mut d2 = doc.clone();
        let d = d2.get_dictionary_mut(ids[0]).unwrap();
        let v = d.get(b"FontFile2").unwrap().clone();
        d.remove(b"FontFile2");
        d.set(kind.to_vec(), v);
        let mut bytes = Vec::new();
        d2.save_to(&mut bytes).unwrap();
        let o = redact(&bytes, &requests(&spec)).unwrap_or_else(|e| panic!("{e}"));
        assert!(o.pages.iter().all(|p| matches!(&p.kind, Kind::Picture { reason } if reason.contains("cannot be cut"))), "{:?}", o.pages);
    }
}

/// Two sheets of twelve pages, the originals and the copies, for looking at. Run with `SHEETS_DIR` set:
/// `cargo test --lib sheets -- --ignored`.
#[test]
#[ignore]
fn sheets_of_twelve_pages() {
    let Ok(dir) = std::env::var("SHEETS_DIR") else { return };
    type Make = fn(&str) -> Spec;
    let kinds: [(&str, Make, &str); 12] = [
        ("word-like", s_plain, "WILHELM"),
        ("word-like", s_plain, "ABI"),
        ("tex-like", s_tex, "HOFFMANN"),
        ("tex-like twenty lines", s_twenty_tex, "NGUYEN"),
        ("table", s_table_col, "KOWALSKI"),
        ("table right", s_table_right, "FERNANDEZ"),
        ("letter", s_twice, "MUELLER"),
        ("letter", s_thrice, "SCHMIDT"),
        ("centred title", s_centred, "ANDERSEN"),
        ("centred title", s_two_centred_same, "LI"),
        ("form", s_columns_three, "BERGSTROM"),
        ("form", s_twenty_places, "OKAFOR"),
    ];
    let mut whole = 0;
    let mut pairs = Vec::new();
    for (name, f, w) in kinds.iter() {
        let spec = f(w);
        let before = build_spec(&spec);
        let o = redact(&before, &requests(&spec)).unwrap_or_else(|e| panic!("{e}"));
        for p in &o.pages {
            match &p.kind {
                Kind::Text { lines_covered_whole, .. } => whole += lines_covered_whole,
                Kind::Picture { reason } => println!("{name}: picture: {reason}"),
            }
        }
        pairs.push((before, o.pdf));
    }
    println!("lines covered whole over the twelve pages: {whole}");
    save_sheets(&pairs, std::path::Path::new(&dir), "");
}

/// The twelve pages from real programs in the repository (Chrome and LibreOffice, the first name of each), the
/// originals and the copies: `real-before.png` and `real-after.png` in `SHEETS_DIR`.
#[test]
#[ignore]
fn sheets_of_the_real_pages() {
    let Ok(dir) = std::env::var("SHEETS_DIR") else { return };
    engine();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/real");
    let name = std::fs::read_to_string(root.join("names.txt")).unwrap().lines().next().unwrap().to_string();
    let mut pairs = Vec::new();
    for prog in ["cr", "lo"] {
        for page in ["certificate", "columns", "form", "justified", "letter", "table"] {
            let before = std::fs::read(root.join(prog).join(page).join("00.pdf")).unwrap();
            let (rects, _) = super::tests::real_boxes(&before, &name);
            let o = redact(&before, &[Request { page: 0, rects, whole_lines: false }]).unwrap_or_else(|e| panic!("{e}"));
            if let Kind::Picture { reason } = &o.pages[0].kind {
                println!("{prog}/{page}: picture: {reason}");
            }
            pairs.push((before, o.pdf));
        }
    }
    save_sheets(&pairs, std::path::Path::new(&dir), "real-");
}

/// Up to twelve pages side by side, four in a row: the originals on one sheet, the copies on the other.
fn save_sheets(pairs: &[(Vec<u8>, Vec<u8>)], dir: &std::path::Path, prefix: &str) {
    use pdfium_render::prelude::*;
    let (cw, ch) = (306u32, 396u32);
    let mut sheet = [::image::RgbImage::from_pixel(cw * 4, ch * 3, ::image::Rgb([200, 200, 200])), ::image::RgbImage::from_pixel(cw * 4, ch * 3, ::image::Rgb([200, 200, 200]))];
    for (i, (before, after)) in pairs.iter().enumerate().take(12) {
        for (k, bytes) in [before, after].into_iter().enumerate() {
            let pdfium = crate::engines::pdf::pdfium().unwrap();
            let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
            let page = d.pages().get(0).unwrap();
            let bmp = page.render_with_config(&PdfRenderConfig::new().set_target_width(cw as i32).set_maximum_height(ch as i32)).unwrap();
            let img = bmp.as_image().unwrap().to_rgb8();
            let (x, y) = ((i as u32 % 4) * cw, (i as u32 / 4) * ch);
            for (px, py, c) in img.enumerate_pixels() {
                if x + px < cw * 4 && y + py < ch * 3 {
                    sheet[k].put_pixel(x + px, y + py, *c);
                }
            }
        }
    }
    std::fs::create_dir_all(dir).unwrap();
    sheet[0].save(dir.join(format!("{prefix}before.png"))).unwrap();
    sheet[1].save(dir.join(format!("{prefix}after.png"))).unwrap();
}

/// With the checks of the tool on (the copy is drawn and compared with the original, the letters on the changed
/// lines are counted), no page of any surrounding may turn into a picture: that would be a layout that the tool
/// itself finds wrong.
#[test]
fn with_the_checks_on_no_page_becomes_a_picture() {
    let list: Vec<String> = words40().into_iter().step_by(5).collect();
    let mut bad = Vec::new();
    for s in surroundings() {
        for w in &list {
            let Some(spec) = spec_if_fits(&s, w) else { continue };
            let o = redact(&build_spec(&spec), &requests(&spec)).unwrap_or_else(|e| panic!("{e}"));
            for p in &o.pages {
                if let Kind::Picture { reason } = &p.kind {
                    bad.push(format!("{} / {w}: {reason}", s.name));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} pages became pictures:\n{}", bad.len(), bad.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}
