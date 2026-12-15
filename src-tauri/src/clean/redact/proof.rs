//! The proof on public files: words that stand once in a document are covered, the copies are written to a folder, and
//! `scripts/redaction-proof.py` reads them with other programs. Run by hand:
//!
//! ROTAE_PROOF=<folder of PDFs> ROTAE_PROOF_OUT=<empty folder> cargo test --lib words_in_public_files -- --ignored
//!
//! ROTAE_PROOF_PART=1/4 takes every fourth file, so that four runs share the work. ROTAE_PROOF_ONLY=012,018 takes the
//! files with one of these in the name, and ROTAE_PROOF_UNCHECKED=1 writes the copies without the comparison with the
//! original: to look at what the comparison refuses.

use super::*;

/// What a page shows: letters with their boxes in the coordinates of the page.
fn letters(page: &pdfium_render::prelude::PdfPage) -> Vec<(char, Option<Rect>)> {
    let Ok(text) = page.text() else { return Vec::new() };
    text.chars()
        .iter()
        .map(|c| {
            let b = c.loose_bounds().ok().map(|b| [b.left().value as f64, b.bottom().value as f64, b.right().value as f64, b.top().value as f64]);
            (c.unicode_char().unwrap_or('\0'), b.filter(|b| b[2] > b[0] && b[3] > b[1]))
        })
        .collect()
}

fn small(c: &char) -> Option<char> {
    c.is_alphabetic().then(|| c.to_lowercase().next().unwrap_or(*c))
}

/// Words that the file format, the names of fonts and the notices inside fonts bring with them (`/ColorSpace`,
/// `/FirstChar`, `/TimesNewRoman`, "Patent and TM Office"). They stand in nearly every PDF, so finding one in the
/// objects says nothing: such a word is not chosen. The search itself leaves nothing out.
const OF_EVERY_FILE: &str = "type pages parent count resources extgstate colorspace pattern shading xobject procset mediabox cropbox rotate \
    contents length filter flatedecode dctdecode jpxdecode ccittfaxdecode runlengthdecode decodeparms predictor columns subtype image width height \
    bitspercomponent interpolate smask matte function functions domain range bounds encode size extend coords background shadingtype patterntype \
    painttype tilingtype xstep ystep matrix group transparency isolated knockout devicergb devicegray devicecmyk iccbased alternate indexed separation \
    whitepoint blackpoint gamma calrgb calgray basefont firstchar lastchar widths fontdescriptor fontname fontfamily fontstretch fontweight flags \
    italicangle ascent descent capheight xheight stemv missingwidth fontfile cidsysteminfo registry ordering supplement identity encoding differences \
    baseencoding winansiencoding macromanencoding tounicode descendantfonts cidfonttype cidtogidmap producer rotae stream endstream object startxref trailer \
    original contents for page times new roman bold italic oblique regular arial helvetica courier symbol zapfdingbats georgia verdana tahoma calibri cambria \
    garamond palatino century schoolbook bookman lucida sans serif book medium light black narrow condensed extended roman display adobe monotype corporation \
    trademark registered patent office copyright reserved rights incorporated systems typeface data version cidinit findresource begincmap endcmap \
    usecmap cmapname cmaptype begincodespacerange beginbfchar beginbfrange currentdict defineresource dict end";

/// Up to two words on each of up to three pages. A word stands once in the whole document, also when line breaks,
/// spaces and signs between the letters are left out.
fn choose(d: &[u8], seed: u64) -> Result<Vec<(usize, String, [f64; 4])>> {
    let pdfium = crate::engines::pdf::pdfium()?;
    let pdf = pdfium.load_pdf_from_byte_slice(d, None).map_err(|e| anyhow!("{e}"))?;
    let doc = Document::load_mem(d)?;
    let ids = doc.get_pages();
    let pages: Vec<Vec<(char, Option<Rect>)>> = pdf.pages().iter().map(|p| letters(&p)).collect();
    let all: String = pages.iter().flatten().filter_map(|(c, _)| small(c)).collect();
    let mut x = seed | 1;
    let mut out: Vec<(usize, String, [f64; 4])> = Vec::new();
    for at in [0, pages.len() / 2, pages.len().saturating_sub(1)].into_iter().collect::<std::collections::BTreeSet<_>>() {
        // the first page from here on that has such words
        for (no, cs) in pages.iter().enumerate().skip(at).take(5) {
            if out.iter().any(|(p, ..)| *p == no) {
                continue;
            }
            let geo = ids.get(&(no as u32 + 1)).and_then(|&pid| visible_box(&doc, pid).zip(rotation(&doc, pid)));
            let Some((vis, rot)) = geo else { continue };
            let mut words: Vec<(String, [f64; 4])> = Vec::new();
            let mut i = 0;
            while i < cs.len() {
                let n = cs[i..].iter().take_while(|(c, b)| c.is_alphabetic() && b.is_some()).count();
                if n >= 5 {
                    let boxes: Vec<Rect> = cs[i..i + n].iter().filter_map(|c| c.1).collect();
                    let r = boxes.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, b| [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])]);
                    let high = boxes.iter().map(|b| (b[3] - b[1]).max(b[2] - b[0])).fold(0.0, f64::max);
                    // a word on one line only, seen on the page
                    let flat = (r[3] - r[1] < high * 1.6) || (r[2] - r[0] < high * 1.6);
                    let seen = r[0] >= vis[0] && r[1] >= vis[1] && r[2] <= vis[2] && r[3] <= vis[3];
                    if flat && seen {
                        words.push((cs[i..i + n].iter().filter_map(|c| small(&c.0)).collect(), from_user(&vis, rot, &r)));
                    }
                }
                i += n.max(1);
            }
            words.retain(|(w, _)| all.matches(w.as_str()).count() == 1 && !OF_EVERY_FILE.contains(w.as_str()));
            let before = out.len();
            for _ in 0..2.min(words.len()) {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let (w, r) = words.swap_remove((x >> 33) as usize % words.len());
                // fractions as left, top, width, height
                out.push((no, w, r));
            }
            if out.len() > before {
                break;
            }
        }
    }
    Ok(out)
}

#[test]
#[ignore]
fn words_in_public_files_are_covered_and_the_copies_written_for_the_proof() {
    super::tests::engine();
    let (from, to) = (std::path::PathBuf::from(std::env::var("ROTAE_PROOF").unwrap()), std::path::PathBuf::from(std::env::var("ROTAE_PROOF_OUT").unwrap()));
    let part = std::env::var("ROTAE_PROOF_PART").unwrap_or("1/1".into());
    let (k, n) = part.split_once('/').map(|(k, n)| (k.parse::<usize>().unwrap(), n.parse::<usize>().unwrap())).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&from).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))).collect();
    files.sort();
    if let Ok(only) = std::env::var("ROTAE_PROOF_ONLY") {
        files.retain(|f| only.split(',').any(|o| f.file_name().is_some_and(|n| n.to_string_lossy().contains(o))));
    }
    NO_COMPARE.with(|v| v.set(std::env::var_os("ROTAE_PROOF_UNCHECKED").is_some()));
    for f in files.iter().skip(k - 1).step_by(n) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let record = to.join(format!("{name}.json"));
        if record.exists() {
            continue;
        }
        let d = std::fs::read(f).unwrap();
        let start = std::time::Instant::now();
        let seed = name.bytes().fold(7u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64));
        // written first: a file that ends the program is seen in the record
        std::fs::write(&record, serde_json::json!({"file": name, "refused": "the program ended"}).to_string()).unwrap();
        let run = std::panic::catch_unwind(|| -> Result<serde_json::Value> {
            let words = choose(&d, seed)?;
            // without such words (a scan) a place in the middle of the first page is covered
            let boxes: Vec<(usize, [f64; 4])> = if words.is_empty() { vec![(0, [0.3, 0.4, 0.2, 0.03])] } else { words.iter().map(|w| (w.0, w.2)).collect() };
            let mut req: Vec<Request> = Vec::new();
            for (page, b) in &boxes {
                match req.iter_mut().find(|r| r.page == *page) {
                    Some(r) => r.rects.push(*b),
                    None => req.push(Request { page: *page, rects: vec![*b], whole_lines: false }),
                }
            }
            let o = redact(&d, &req)?;
            std::fs::write(to.join(&name), &o.pdf)?;
            Ok(serde_json::json!({
                "file": name, "words": words, "boxes": boxes, "pages": o.pages, "removed": o.removed,
                "count": Document::load_mem(&d)?.get_pages().len(),
            }))
        });
        let mut v = match run {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => serde_json::json!({"file": name, "refused": e.to_string()}),
            Err(_) => serde_json::json!({"file": name, "refused": "a crash"}),
        };
        v["seconds"] = serde_json::json!((start.elapsed().as_secs_f64() * 10.0).round() / 10.0);
        v["part"] = serde_json::json!(part);
        std::fs::write(&record, v.to_string()).unwrap();
        eprintln!("PROOF {name} {}", v["seconds"]);
    }
}
