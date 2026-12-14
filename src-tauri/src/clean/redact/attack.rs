//! An attacker of its own. It knows how the tool works, the widths of the font and a list of 600 words, but not the
//! key, and it reads only the copy (the instructions and the cover drawn last). For every word of the list it
//! makes the page the way the original would look with that word under the box, lets the tool cover it with all
//! secret shifts set to numbers of the attacker's choice, and keeps the word when some choice inside the allowed
//! range makes its copy equal to the copy it holds (equal numbers for equal covered text, because the tool draws
//! one set of shifts for one covered text). A word that cannot be told apart from the true one stays on the list.

use super::std14;
use super::tests::{engine, frac, hw, words, H, W};
use super::{redact, Kind, Request, CLASSES, FAULT, FORCE, NO_COMPARE, NO_VERIFY};
use lopdf::content::Content;
use lopdf::{dictionary, Dictionary, Document, Object, Stream};

/// The size of the type in all surroundings but the ones that say otherwise.
pub(super) const FS: f64 = 12.0;

/// The original page(s) with the word under the boxes (user space: x0, y0, x1, y1).
pub(super) struct Spec {
    pub pages: Vec<(String, Vec<[f64; 4]>)>,
    pub rotate: Option<i64>,
    pub two_byte: bool,
}

pub(super) struct Surr {
    pub name: &'static str,
    /// Type size of the covered word in points: "near" is within a quarter of it.
    pub size: f64,
    pub spec: fn(&str) -> Spec,
    /// Width of the covered word in points.
    pub width: fn(&str) -> f64,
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
    let (mut cx, mut at) = (x, vec![]);
    for (t, wd) in toks.iter().zip(&ws) {
        if *t == "@" {
            at.push((cx, cx + hw(wd, FS)));
        }
        cx += hw(wd, FS) + sp() + tw;
    }
    Ln { c: format!("BT /F1 {FS} Tf {x} {y} Td {tw:.4} Tw ({joined}) Tj ET\n"), at, y }
}

/// Every word has its own `Tm`, the line is justified.
fn wbw(toks: &[&str], w: &str, x: f64, y: f64, width: f64) -> Ln {
    let ws = put(toks, w);
    let tot: f64 = ws.iter().map(|t| hw(t, FS)).sum();
    let glue = (width - tot) / (ws.len() - 1) as f64;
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
    Spec { pages: vec![(c, bx)], rotate: None, two_byte: false }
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
    one(l, fills(4, 540.0), "")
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

fn s_tw(w: &str) -> Spec {
    one(vec![twj(&TJ_TOKS, w, 72.0, 700.0, 468.0)], fills(2, 0.0), "")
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
    let mut s = Spec { pages: vec![], rotate: None, two_byte: false };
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
    Spec { pages: a.pages.into_iter().chain(b.pages).collect(), rotate: None, two_byte: false }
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
    Spec { pages: vec![(c + "Q\n", bx)], rotate: None, two_byte: false }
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

fn width12(w: &str) -> f64 {
    hw(w, FS)
}

pub(super) fn surroundings() -> Vec<Surr> {
    let t = |name, spec: fn(&str) -> Spec| Surr { name, size: FS, spec, width: width12 };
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

fn same_shape(a: &[Tok], b: &[Tok]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| matches!((x, y), (Tok::Num(_), Tok::Num(_))) || x == y)
}

fn nums(t: &[Tok]) -> Vec<f64> {
    t.iter().filter_map(|x| if let Tok::Num(v) = x { Some(*v) } else { None }).collect()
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
    s.pages.iter().enumerate().map(|(i, (_, bx))| Request { page: i, rects: bx.iter().map(|b| shown(s.rotate, b)).collect() }).collect()
}

fn build_spec(s: &Spec) -> Vec<u8> {
    engine();
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let font = if s.two_byte {
        let widths: Vec<Object> = (32..127).map(|c| Object::Integer(std14::HELVETICA[c - 32] as i64)).collect();
        let cf = dictionary! {"Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Foo", "DW" => 1000, "W" => vec![Object::Integer(32), Object::Array(widths)]};
        dictionary! {"Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Foo", "Encoding" => "Identity-H", "DescendantFonts" => vec![Object::Dictionary(cf)]}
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

/// The copy of a page with the shifts forced (none: the real key). None when a page became a picture.
fn run(spec: &Spec, force: Option<Vec<f64>>) -> Option<(Vec<Tok>, usize)> {
    FORCE.with(|f| *f.borrow_mut() = force);
    let o = redact(&build_spec(spec), &requests(spec));
    FORCE.with(|f| *f.borrow_mut() = None);
    let o = o.unwrap_or_else(|e| panic!("{e}"));
    if o.pages.iter().any(|p| matches!(p.kind, Kind::Picture { .. })) {
        return None;
    }
    Some((toks(&o.pdf), CLASSES.with(|c| c.get())))
}

const TOL: f64 = 0.03;

fn max_abs(v: &[f64]) -> f64 {
    v.iter().fold(0.0, |a, b| a.max(b.abs()))
}

/// Least squares with every number kept between -1 and 1 (coordinate by coordinate).
fn solve(cols: &[Vec<f64>], d: &[f64]) -> Vec<f64> {
    let mut p = vec![0.0; cols.len()];
    for _ in 0..400 {
        for j in 0..cols.len() {
            let (mut num, mut den) = (0.0, 0.0);
            for i in 0..d.len() {
                let rest: f64 = cols.iter().zip(&p).map(|(c, pk)| c[i] * pk).sum::<f64>() - cols[j][i] * p[j];
                num += cols[j][i] * (d[i] - rest);
                den += cols[j][i] * cols[j][i];
            }
            if den > 1e-12 {
                p[j] = (num / den).clamp(-1.0, 1.0);
            }
        }
    }
    p
}

/// Can some choice of the shifts, inside their range, turn the page made with `c` into the copy the attacker holds?
fn fits(s: &Surr, obs: &[Tok], c: &str) -> bool {
    let spec = (s.spec)(c);
    let Some((p0, k)) = run(&spec, Some(vec![])) else { return false };
    if !same_shape(obs, &p0) {
        return false;
    }
    let (o, q) = (nums(obs), nums(&p0));
    let d: Vec<f64> = o.iter().zip(&q).map(|(a, b)| a - b).collect();
    let m = 3 * k;
    if max_abs(&d) <= TOL {
        return true;
    }
    if m == 0 || max_abs(&d) > 3.0 * s.size * k as f64 {
        return false;
    }
    let cols: Vec<Vec<f64>> = (0..m)
        .map(|j| {
            let mut f = vec![0.0; m];
            f[j] = 1.0;
            let (pj, _) = run(&spec, Some(f)).expect("a page that stays text");
            nums(&pj).iter().zip(&q).map(|(a, b)| a - b).collect()
        })
        .collect();
    let mut p = solve(&cols, &d);
    for _ in 0..4 {
        let Some((pr, _)) = run(&spec, Some(p.clone())) else { return false };
        if !same_shape(obs, &pr) {
            return false;
        }
        let r: Vec<f64> = o.iter().zip(nums(&pr)).map(|(a, b)| a - b).collect();
        if max_abs(&r) <= TOL {
            return true;
        }
        let dp = solve(&cols, &r);
        for (a, b) in p.iter_mut().zip(dp) {
            *a = (*a + b).clamp(-1.0, 1.0);
        }
    }
    false
}

pub(super) struct Row {
    pub name: &'static str,
    pub fit: usize,
    pub near: usize,
    pub true_in: bool,
    pub picture: bool,
}

pub(super) fn attack(s: &Surr, list: &[String], truth: &str) -> Row {
    NO_VERIFY.with(|v| v.set(true));
    NO_COMPARE.with(|v| v.set(true));
    let obs = run(&(s.spec)(truth), None);
    let row = match obs {
        None => Row { name: s.name, fit: list.len(), near: list.len(), true_in: true, picture: true },
        Some((obs, _)) => {
            let t = (s.width)(truth);
            let near = list.iter().filter(|c| ((s.width)(c) - t).abs() <= 0.25 * s.size).count();
            let fit = list.iter().filter(|c| fits(s, &obs, c)).count();
            Row { name: s.name, fit, near, true_in: fits(s, &obs, truth), picture: false }
        }
    };
    NO_VERIFY.with(|v| v.set(false));
    NO_COMPARE.with(|v| v.set(false));
    row
}

pub(super) fn line(r: &Row, n: usize) -> String {
    let tag = FAULT.with(|f| f.get());
    format!(
        "{}\t{}\t{}\t{}\t{}{}",
        r.name,
        r.fit,
        r.near,
        if r.true_in { "yes" } else { "NO" },
        if r.picture { "picture" } else { "text" },
        if tag.is_empty() { String::new() } else { format!("\t(fault {tag}, of {n})") }
    )
}

fn record(r: &Row, n: usize) {
    let l = line(r, n);
    println!("{l}");
    if let Ok(dir) = std::env::var("ATTACK_OUT") {
        use std::io::Write;
        let tag = std::env::var("ATTACK_TAG").unwrap_or_else(|_| "run".into());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(format!("{dir}/attack-{tag}.tsv")) {
            let _ = writeln!(f, "{l}");
        }
    }
}

/// The aim: the copy is no more telling than a window of a quarter of an em round the true width, and the true
/// word is always on the list.
const AIM: bool = false;

fn check(name: &str) {
    let s = surroundings().into_iter().find(|s| s.name == name).unwrap();
    let all = words();
    let r = attack(&s, &all, &all[17]);
    record(&r, all.len());
    assert!(r.true_in, "{}: the attack lost the true word, so it is broken", r.name);
    if AIM && !r.picture {
        assert!(r.fit * 10 >= r.near * 8, "{}: only {} words fit, {} lie within a quarter of an em of the true width", r.name, r.fit, r.near);
    }
}

macro_rules! attack_tests {
    ($($f:ident: $n:expr),* $(,)?) => { $( #[test] fn $f() { check($n); } )* };
}

attack_tests! {
    t_plain: "plain, spaces between words",
    t_centred: "centred",
    t_run_first: "covered run first",
    t_run_last_centred: "covered run last, centred",
    t_two_runs: "two covered runs",
    t_cm_two: "inside q cm with a scale of two",
    t_table_right: "table cell right-aligned",
    t_kerned: "kerned TJ",
    t_sizes_in_line: "a line with two sizes",
    t_letter_by_letter: "letter by letter (Tm each)",
    t_tex_justified: "TeX-justified",
    t_tw_justified: "Tw-justified",
    t_word_by_word: "word by word",
    t_twenty_lines: "same word in twenty lines",
    t_twice: "same word twice in one line",
    t_thrice: "same word three times in one line",
    t_twenty_justified: "twenty lines justified",
    t_underlined: "underlined",
    t_framed: "framed",
    t_table_column: "table column",
    t_two_pages: "two pages",
    t_two_sizes: "two sizes",
    t_rotated: "rotated page",
    t_turned: "turned cm",
    t_two_byte: "two-byte codes",
}
