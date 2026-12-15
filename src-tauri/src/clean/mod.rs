//! Clean: shows what a file gives away and writes a copy without it. After writing, the copy is read
//! again with the same reader and the removable findings must be gone ("proof"); anything that stays is
//! listed as such. It never claims to have found everything.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod av;
mod ocr;
mod office;
mod pdf;
mod pic;
mod pkgcheck;
pub mod redact;
pub mod rules;

/// Largest file this reads into memory (pictures, documents); larger ones are refused, not guessed at.
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Finding {
    /// location, device, person, time, software, comment, revision, hidden, attachment, thumbnail, credentials, other
    pub kind: String,
    /// Plain words: "GPS position", "Author".
    pub label: String,
    /// The value, shortened.
    pub detail: String,
    /// False for what this version cannot remove (it is shown, and stays in the copy).
    pub removable: bool,
}

pub(crate) fn f(kind: &str, label: &str, detail: impl Into<String>, removable: bool) -> Finding {
    let mut d: String = detail.into();
    if d.chars().count() > 120 {
        d = d.chars().take(117).collect::<String>() + "...";
    }
    Finding { kind: kind.into(), label: label.into(), detail: d, removable }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Report {
    pub format: String,
    pub findings: Vec<Finding>,
    /// What this format is looked into for, from the code that does it.
    #[serde(default)]
    pub looked: Vec<String>,
    /// What is not looked into for this format.
    #[serde(default)]
    pub not_looked: Vec<String>,
}

pub use crate::engines::{CoverBox, CoverPage};

/// Whether this build can make clean copies (the engine of Rotae for Mac has a module of this name that cannot).
#[cfg(test)]
pub const AVAILABLE: bool = true;

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Options {
    /// Content Credentials (C2PA) are removed only when asked (and always when the picture itself is changed,
    /// because their signature would no longer fit).
    #[serde(default)]
    pub remove_credentials: bool,
    #[serde(default)]
    pub boxes: Vec<CoverBox>,
    /// PDF: keep drawings, stamps and typed notes (signatures and filled-in pages are made with them).
    #[serde(default)]
    pub keep_markup: bool,
    /// Office: also remove cell notes (Excel) and speaker notes (PowerPoint); they stay unless asked.
    #[serde(default)]
    pub remove_notes: bool,
    /// PDF: the areas to cover, by page.
    #[serde(default)]
    pub pages: Vec<CoverPage>,
    /// PDF: cover the whole line of every area.
    #[serde(default)]
    pub whole_lines: bool,
}

/// Whether covered pages of a PDF stay text. While this is false every page of a covered copy is a picture.
const COVERED_PAGES_STAY_TEXT: bool = false;

#[derive(Serialize, Clone, Debug)]
pub struct Done {
    pub output: PathBuf,
    /// What was found in the original.
    pub before: Report,
    /// What the copy still gives away when read again (never contains what was removed).
    pub after: Report,
    /// What was removed, one line each.
    pub removed: Vec<Finding>,
    /// Faces the face finder still sees in the copy (None: not checked, the add-on is missing or it is no picture).
    pub faces_left: Option<usize>,
    /// QR codes with private data the rules still find in the copy (None: no picture was changed).
    pub private_left: Option<usize>,
    /// What became of the covered pages of a PDF, and what else is not in that copy.
    pub covered: Option<redact::Written>,
}

/// What the review window shows before anything is written.
#[derive(Serialize, Clone, Debug)]
pub struct Scan {
    pub report: Report,
    /// Faces found, as cover boxes (fractions, a little wider than the face); None when this cannot be checked.
    pub faces: Option<Vec<[f64; 4]>>,
    /// Why faces were not looked for, in plain words.
    pub faces_note: Option<String>,
    /// Pictures can be covered in this window.
    pub picture: bool,
    /// Private data found in the picture by rules (QR codes of banks, mail, phones), as cover boxes.
    pub private: Vec<PrivateBox>,
    /// What the text reading did, in plain words ("2 things found; look for more yourself"); None when it was not tried.
    pub text_note: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct PrivateBox {
    pub rect: [f64; 4],
    pub label: String,
}

/// QR codes in a picture that hold a bank account, a mail address, a phone number or similar, with the area they fill
/// (a little wider than the code, so its quiet border goes too).
fn qr_boxes(img: &::image::DynamicImage) -> Vec<PrivateBox> {
    use ::image::imageops;
    let gray = img.to_luma8();
    let mut out = Vec::new();
    for scale in [1.0f32, 0.5, 0.25] {
        let g = if scale < 1.0 {
            imageops::resize(&gray, (gray.width() as f32 * scale) as u32, (gray.height() as f32 * scale) as u32, imageops::FilterType::Triangle)
        } else {
            gray.clone()
        };
        if g.width() < 21 || g.height() < 21 {
            break;
        }
        let (gw, gh) = (g.width() as f64, g.height() as f64);
        let mut prep = rqrr::PreparedImage::prepare(g);
        for grid in prep.detect_grids() {
            let Ok((_, text)) = grid.decode() else { continue };
            let Some(label) = rules::qr_kind(&text) else { continue };
            let xs = grid.bounds.map(|p| p.x as f64);
            let ys = grid.bounds.map(|p| p.y as f64);
            let (x0, x1) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
            let (y0, y1) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
            let pad = 0.08 * (x1 - x0).max(y1 - y0);
            let (l, t) = (((x0 - pad) / gw).max(0.0), ((y0 - pad) / gh).max(0.0));
            let (r, b) = (((x1 + pad) / gw).min(1.0), ((y1 + pad) / gh).min(1.0));
            out.push(PrivateBox { rect: [l, t, r - l, b - t], label: label.to_string() });
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// Whether the text reader (two models of the AI add-on) is installed.
fn reader_here() -> bool {
    crate::engines::addons::tool_path("ai").is_some() && [ocr::DET, ocr::REC].iter().all(|m| crate::engines::addons::tool_file("ai", m).is_some())
}

/// Private data in the text of a picture, found by reading the text and checking it with the rules, as the areas
/// it covers. A number the reader got slightly wrong is labelled "looks like".
fn text_boxes(img: &::image::DynamicImage) -> Result<(Vec<PrivateBox>, usize)> {
    let rgb = img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    let mut unsure = 0;
    for line in ocr::read(&rgb)? {
        unsure += usize::from(line.score < 0.8);
        let readings = std::iter::once((line.text.as_str(), false)).chain(line.alt.as_ref().map(|a| (a.0.as_str(), true)));
        for (text, alt) in readings {
            for (hit, looks) in rules::find_read(text) {
                let (from, to) = (text[..hit.range.start].chars().count(), text[..hit.range.end].chars().count());
                let label = if looks { format!("Looks like a {}", hit.kind) } else { format!("{}{}", hit.kind[..1].to_uppercase(), &hit.kind[1..]) };
                let rect = if alt { line.span_alt(from, to, 2.0, w, h) } else { line.span(from, to, 2.0, w, h) };
                // the same thing found in both readings is one box
                let overlaps = |a: &[f64; 4], b: &[f64; 4]| {
                    let (x0, y0, x1, y1) = (a[0].max(b[0]), a[1].max(b[1]), (a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
                    (x1 - x0).max(0.0) * (y1 - y0).max(0.0) >= 0.5 * (a[2] * a[3]).min(b[2] * b[3])
                };
                if !out.iter().any(|o: &PrivateBox| overlaps(&o.rect, &rect)) {
                    out.push(PrivateBox { rect, label });
                }
            }
        }
    }
    Ok((out, unsure))
}

pub fn is_picture(p: &Path) -> bool {
    matches!(ext(p).as_str(), "jpg" | "jpeg" | "png" | "webp")
}

pub fn scan(p: &Path) -> Result<Scan> {
    let mut report = read(p)?;
    let (mut faces, mut faces_note, mut private) = (None, None, Vec::new());
    let mut text_note: Option<String> = None;
    if is_picture(p) {
        if let Ok(im) = crate::engines::image::open(p) {
            private = qr_boxes(&im);
            if reader_here() {
                match text_boxes(&im) {
                    Ok((v, unsure)) => {
                        text_note = Some(format!(
                            "Text in the picture was read: {} found. Reading can miss text, and it reads English and most Latin writing well and Vietnamese less well. Look for more yourself.{}",
                            if v.is_empty() { "no private items".to_string() } else { format!("{} thing{}", v.len(), if v.len() == 1 { "" } else { "s" }) },
                            if unsure > 0 { format!(" {unsure} line{} could only be read with doubt.", if unsure == 1 { "" } else { "s" }) } else { String::new() }
                        ));
                        private.extend(v);
                    }
                    Err(e) => text_note = Some(format!("Text in the picture could not be read: {e}")),
                }
            } else {
                text_note = Some("Text in the picture is not read: the AI add-on is not installed (Settings, Add-ons).".into());
            }
            for b in &private {
                report.findings.push(f("private", &b.label, "in the picture; covered when you save", true));
            }
        }
        match crate::engines::addons::tool_file("ai", crate::engines::ai::YUNET).filter(|_| crate::engines::addons::tool_path("ai").is_some()) {
            None => faces_note = Some("Faces are not looked for: the AI add-on is not installed (Settings, Add-ons).".into()),
            Some(_) => match crate::engines::image::open(p).and_then(|i| crate::engines::ai::faces(&i)) {
                Ok(v) => faces = Some(v.iter().map(widen).collect()),
                Err(e) => faces_note = Some(format!("Faces could not be looked for: {e}")),
            },
        }
    }
    let animated = is_picture(p) && load(p).is_ok_and(|d| pic::is_animated(&d));
    if animated {
        faces = None;
        private.clear();
        text_note = None;
        faces_note = Some("This picture is animated: Clean cannot cover areas in it, only remove its details.".into());
    }
    Ok(Scan { report, faces, faces_note, picture: is_picture(p) && !animated, private, text_note })
}

/// A face box [left, top, right, bottom] as a cover box [x, y, w, h], with room around the face for hair and chin.
fn widen(b: &[f32; 4]) -> [f64; 4] {
    let (w, h) = ((b[2] - b[0]) as f64, (b[3] - b[1]) as f64);
    let (px, py) = (w * 0.2, h * 0.25);
    let x0 = (b[0] as f64 - px).max(0.0);
    let y0 = (b[1] as f64 - py).max(0.0);
    let x1 = (b[2] as f64 + px).min(1.0);
    let y1 = (b[3] as f64 + py).min(1.0);
    [x0, y0, x1 - x0, y1 - y0]
}

/// The picture with the boxes drawn on it, written to `to` in its own format.
fn cover(src: &Path, boxes: &[CoverBox], to: &Path) -> Result<()> {
    use crate::engines::image as img;
    let im = img::open(src)?;
    let (w, h) = (im.width(), im.height());
    let mut rgba = im.to_rgba8();
    for b in boxes {
        if !b.rect.iter().all(|v| v.is_finite()) {
            bail!("a box has no usable size");
        }
        let (x0, y0, x1, y1) = img::pixel_box(&b.rect, w as f64, h as f64);
        match b.style.as_str() {
            "mosaic" | "blur" => crate::engines::ai::pixelate(&mut rgba, x0, y0, x1 - x0, y1 - y0),
            _ => {
                for y in y0..y1 {
                    for x in x0..x1 {
                        rgba.put_pixel(x, y, ::image::Rgba([0, 0, 0, 255]));
                    }
                }
            }
        }
    }
    img::save(&::image::DynamicImage::ImageRgba8(rgba), to, &img::keep_fmt(src), 95)
}
fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn supported(p: &Path) -> bool {
    matches!(
        ext(p).as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "pdf" | "docx" | "xlsx" | "pptx" | "mp4" | "m4v" | "mov" | "mkv" | "webm" | "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus"
    )
}

fn load(p: &Path) -> Result<Vec<u8>> {
    let len = std::fs::metadata(p)?.len();
    if len > MAX_BYTES {
        bail!("the file is larger than {} MB, which Clean does not read", MAX_BYTES >> 20);
    }
    Ok(std::fs::read(p)?)
}

pub fn read(p: &Path) -> Result<Report> {
    let (mut r, looked, not_looked) = match ext(p).as_str() {
        "jpg" | "jpeg" | "png" | "webp" => (pic::read(&load(p)?)?, pic::LOOKED, pic::NOT_LOOKED),
        "pdf" => (pdf::read(&load(p)?)?, pdf::LOOKED, pdf::NOT_LOOKED),
        "docx" | "xlsx" | "pptx" => (office::read(&load(p)?)?, office::LOOKED, office::NOT_LOOKED),
        e if supported(p) && !e.is_empty() => (av::read(p)?, av::LOOKED, av::NOT_LOOKED),
        _ => bail!("Clean does not know this kind of file yet"),
    };
    r.looked = looked.iter().map(|s| s.to_string()).collect();
    r.not_looked = not_looked.iter().map(|s| s.to_string()).collect();
    Ok(r)
}

/// Writes a clean copy next to the original and proves it by reading the copy again.
pub fn clean(p: &Path, o: &Options) -> Result<Done> {
    let before = read(p)?;
    let out = crate::naming::out_path(p, Some("Clean"), &ext(p));
    let mut o = o.clone();
    let covered = !o.boxes.is_empty() && is_picture(p);
    if covered {
        o.remove_credentials = true;
    }
    let o = &o;
    // areas of a PDF: the copy is written and checked over there, and it is never written over a file that exists
    let on_pages = ext(p) == "pdf" && o.pages.iter().any(|g| !g.rects.is_empty());
    let req: Vec<redact::Request> =
        o.pages.iter().filter(|g| on_pages && !g.rects.is_empty()).map(|g| redact::Request { page: g.page, rects: g.rects.clone(), whole_lines: o.whole_lines }).collect();
    let pages_covered = if on_pages { Some(redact::redact_to_file(p, &out, &req, COVERED_PAGES_STAY_TEXT)?) } else { None };
    let result = (|| -> Result<()> {
        if on_pages {
            return Ok(());
        }
        match ext(p).as_str() {
            "jpg" | "jpeg" | "png" | "webp" if covered => {
                let tmp = crate::naming::temp_file(&ext(p));
                let orig = load(p)?;
                if pic::is_animated(&orig) {
                    bail!("this picture is animated; covering would keep only its first frame, so Clean does not cover animated pictures");
                }
                let r = cover(p, &o.boxes, &tmp).and_then(|_| Ok(std::fs::write(&out, pic::with_profile_of(&orig, pic::clean(&load(&tmp)?, o)?))?));
                let _ = std::fs::remove_file(&tmp);
                r?
            }
            "jpg" | "jpeg" | "png" | "webp" => std::fs::write(&out, pic::clean(&load(p)?, o)?)?,
            "pdf" => std::fs::write(&out, pdf::clean(&load(p)?, o)?)?,
            "docx" | "xlsx" | "pptx" => std::fs::write(&out, office::clean(&load(p)?, o.remove_notes)?)?,
            _ => av::clean(p, &out)?,
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&out);
        return Err(e);
    }
    let after = match read(&out) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            bail!("the clean copy could not be read again, so it was not kept: {e}");
        }
    };
    // the proof: nothing removable that the user chose to remove may still be in the copy
    let wanted =
        |x: &Finding| x.removable && (x.kind != "credentials" || o.remove_credentials) && !(o.keep_markup && x.kind == "markup") && !(x.kind == "notes" && !o.remove_notes);
    let left: Vec<_> = after.findings.iter().filter(|x| wanted(x)).collect();
    if !left.is_empty() {
        let names = left.iter().map(|x| x.label.clone()).collect::<Vec<_>>().join(", ");
        let _ = std::fs::remove_file(&out);
        bail!("the copy still held: {names}; it was not kept");
    }
    let removed = before.findings.iter().filter(|x| wanted(x)).cloned().collect();
    // faces still to be seen in a copy that was covered (only when the face model is here)
    let faces_left = if covered && crate::engines::addons::tool_file("ai", crate::engines::ai::YUNET).is_some() {
        crate::engines::image::open(&out).and_then(|i| crate::engines::ai::faces(&i)).ok().map(|v| v.len())
    } else {
        None
    };
    let private_left = if covered {
        crate::engines::image::open(&out).ok().map(|i| qr_boxes(&i).len() + if reader_here() { text_boxes(&i).map(|v| v.0.len()).unwrap_or(0) } else { 0 })
    } else {
        None
    };
    Ok(Done { output: out, before, after, removed, faces_left, private_left, covered: pages_covered })
}

/// What the review window shows: what the file gives away, and the faces found. Reads only the one file.
#[tauri::command]
pub async fn clean_scan(window: tauri::WebviewWindow, path: String) -> Result<Scan, String> {
    // an editor window may read only the file it was opened for
    let own = window.url().ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "path").map(|(_, v)| v.into_owned()));
    if own.as_deref() != Some(path.as_str()) {
        return Err("this window can only look at its own file".into());
    }
    let p = std::path::PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || scan(&p).map_err(|e| format!("{e:#}"))).await.map_err(|e| e.to_string())?
}

/// Where the words under the areas of a PDF stand besides, so that the window can offer to cover them too. What the
/// words are is not sent anywhere, not even to the window.
#[tauri::command]
pub async fn clean_elsewhere(window: tauri::WebviewWindow, path: String, pages: Vec<CoverPage>) -> Result<Vec<CoverPage>, String> {
    let own = window.url().ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "path").map(|(_, v)| v.into_owned()));
    if own.as_deref() != Some(path.as_str()) {
        return Err("this window can only look at its own file".into());
    }
    let p = std::path::PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || load(&p).and_then(|d| redact::elsewhere(&d, &pages)).map_err(|e| format!("{e:#}"))).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests;

/// The Clean action of the wheel on one file: a copy that was read again and gives away none of what it was asked to
/// remove, and a note of what went and what stays.
pub fn run_action(paths: &[PathBuf], action: &crate::engines::Action, progress: crate::engines::Progress) -> Result<Vec<PathBuf>> {
    let crate::engines::Action::Clean { remove_credentials, boxes, keep_markup, remove_notes, pages, whole_lines } = action else { bail!("not a Clean action") };
    let (remove_credentials, keep_markup, remove_notes) = (*remove_credentials, *keep_markup, *remove_notes);
    let [src] = paths else { bail!("expected one file") };
    if !supported(src) {
        // other picture formats: the picture is written again without its details
        if crate::naming::kind(src) == crate::naming::Kind::Image {
            return crate::engines::image::run(src, &crate::engines::Action::StripMetadata, progress);
        }
        bail!("Clean does not know this kind of file yet");
    }
    let done = clean(src, &Options { remove_credentials, boxes: boxes.to_vec(), keep_markup, remove_notes, pages: pages.clone(), whole_lines: *whole_lines })?;
    let n = done.removed.len();
    if n == 0 {
        crate::engines::note("Nothing to remove: the file gave nothing away that Clean can find");
    } else {
        let names: Vec<_> = done.removed.iter().take(3).map(|x| x.label.split(" (").next().unwrap_or("").to_string()).collect();
        crate::engines::note(&format!("Removed {n}: {}{}", names.join(", "), if n > 3 { ", ..." } else { "" }));
    }
    for line in done.covered.iter().flat_map(redact::Written::notes) {
        crate::engines::note(&line);
    }
    if let Some(n) = done.faces_left.filter(|n| *n > 0) {
        crate::engines::note(&format!("{n} face(s) can still be seen in the copy: look at it before sharing"));
    }
    if let Some(n) = done.private_left.filter(|n| *n > 0) {
        crate::engines::note(&format!("{n} QR code(s) with private data can still be read in the copy: look at it before sharing"));
    }
    let left = done.after.findings.iter().filter(|x| !x.removable || (x.kind == "credentials" && !remove_credentials)).count();
    if left > 0 {
        crate::engines::note(&format!("{left} thing(s) stay in the copy and are listed in Review"));
    }
    Ok(vec![done.output])
}
