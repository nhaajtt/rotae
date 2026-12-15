//! Where the words under the boxes stand besides. Nothing of them leaves this file: only places are given back.

use super::*;
use crate::engines::CoverPage;

/// More places than this are not listed.
const MOST: usize = 500;

struct Letter {
    c: char,
    at: Rect,
}

/// The words of a page: letters and digits that stand next to each other, as the reader of the library gives them.
fn words(page: &pdfium_render::prelude::PdfPage) -> Result<Vec<Vec<Letter>>> {
    let text = page.text().map_err(|e| anyhow!("{e}"))?;
    let mut out: Vec<Vec<Letter>> = vec![Vec::new()];
    for c in text.chars().iter() {
        let ch = c.unicode_char().unwrap_or(' ');
        match c.loose_bounds() {
            Ok(b) if ch.is_alphanumeric() => {
                let at = [b.left().value as f64, b.bottom().value as f64, b.right().value as f64, b.top().value as f64];
                out.last_mut().unwrap().extend(ch.to_lowercase().map(|c| Letter { c, at }));
            }
            _ if out.last().is_some_and(|w| !w.is_empty()) => out.push(Vec::new()),
            _ => {}
        }
    }
    out.retain(|w| !w.is_empty());
    Ok(out)
}

/// Words under a box that are looked for one by one: those that begin with a capital letter, hold a digit, or are long.
/// Short common words stand everywhere and would only fill the list; they are looked for together with their neighbours.
fn telling(w: &str, capital: bool) -> bool {
    let n = w.chars().count();
    n >= 3 && (capital || n >= 8 || w.chars().any(|c| c.is_ascii_digit()))
}

/// The places, by page, where a word under the boxes stands again without a box over it.
pub fn elsewhere(d: &[u8], asked: &[CoverPage]) -> Result<Vec<CoverPage>> {
    let pdf = crate::engines::pdf::pdfium()?.load_pdf_from_byte_slice(d, None).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    let doc = Document::load_mem(d).map_err(|e| anyhow!("this PDF could not be read: {e}"))?;
    let ids = doc.get_pages();
    // every page: its words and where its boxes are
    let mut pages = Vec::new();
    for (no, page) in pdf.pages().iter().enumerate() {
        let Some((vis, rot)) = ids.get(&(no as u32 + 1)).and_then(|&pid| visible_box(&doc, pid).zip(rotation(&doc, pid))) else { continue };
        let boxes: Vec<Rect> = asked.iter().filter(|a| a.page == no).flat_map(|a| &a.rects).filter_map(|b| to_user(&vis, rot, b)).collect();
        pages.push((no, vis, rot, boxes, words(&page)?));
    }
    let under = |l: &Letter, boxes: &[Rect]| {
        let (x, y) = ((l.at[0] + l.at[2]) / 2.0, (l.at[1] + l.at[3]) / 2.0);
        boxes.iter().any(|b| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3])
    };
    let mut want: std::collections::BTreeSet<Vec<String>> = Default::default();
    for (no, _, _, boxes, words) in &pages {
        let Ok(page) = pdf.pages().get(*no as i32) else { continue };
        let text = page.text().map_err(|e| anyhow!("{e}"))?;
        let capitals: Vec<Rect> = text
            .chars()
            .iter()
            .filter(|c| c.unicode_char().is_some_and(char::is_uppercase))
            .filter_map(|c| c.loose_bounds().ok().map(|b| [b.left().value as f64, b.bottom().value as f64, b.right().value as f64, b.top().value as f64]))
            .collect();
        let mut row: Vec<String> = Vec::new();
        for w in words {
            let hit: String = w.iter().filter(|l| under(l, boxes)).map(|l| l.c).collect();
            if hit.is_empty() {
                if row.len() > 1 {
                    want.insert(row.clone());
                }
                row.clear();
                continue;
            }
            let first = w.iter().find(|l| under(l, boxes)).map(|l| l.at);
            if telling(&hit, first.is_some_and(|f| capitals.contains(&f))) {
                want.insert(vec![hit.clone()]);
            }
            row.push(hit);
        }
        if row.len() > 1 {
            want.insert(row);
        }
    }
    let mut out: Vec<CoverPage> = Vec::new();
    let mut found = 0;
    for (no, vis, rot, boxes, words) in &pages {
        let plain: Vec<String> = words.iter().map(|w| w.iter().map(|l| l.c).collect()).collect();
        let mut rects: Vec<[f64; 4]> = Vec::new();
        for w in &want {
            for at in plain.windows(w.len()).enumerate().filter(|(_, s)| *s == w.as_slice()).map(|(k, _)| k) {
                let letters: Vec<&Letter> = words[at..at + w.len()].iter().flatten().collect();
                if letters.iter().all(|l| under(l, boxes)) || found >= MOST {
                    continue;
                }
                // one box for each line that the words stand on
                let mut lines: Vec<Rect> = Vec::new();
                for l in letters {
                    match lines.last_mut().filter(|b| l.at[1] < b[3] && l.at[3] > b[1] && l.at[2] > b[0]) {
                        Some(b) => *b = [b[0].min(l.at[0]), b[1].min(l.at[1]), b[2].max(l.at[2]), b[3].max(l.at[3])],
                        None => lines.push(l.at),
                    }
                }
                for b in lines {
                    let r = from_user(vis, *rot, &b);
                    // a word that is found alone and as a part of several words is listed once
                    let inside = |q: &[f64; 4]| q[0] <= r[0] + 1e-6 && q[1] <= r[1] + 1e-6 && q[0] + q[2] >= r[0] + r[2] - 1e-6 && q[1] + q[3] >= r[1] + r[3] - 1e-6;
                    if !rects.iter().any(inside) {
                        rects.retain(|q| !(q[0] >= r[0] - 1e-6 && q[1] >= r[1] - 1e-6 && q[0] + q[2] <= r[0] + r[2] + 1e-6 && q[1] + q[3] <= r[1] + r[3] + 1e-6));
                        rects.push(r);
                        found += 1;
                    }
                }
            }
        }
        if !rects.is_empty() {
            out.push(CoverPage { page: *no, rects });
        }
    }
    Ok(out)
}
