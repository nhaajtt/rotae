use super::{image as img, note, pdfwrite, tools, Action, Progress};
use crate::naming::{kind, out_dir, out_path, stem, unique, Kind};
use anyhow::{anyhow, bail, Result};
use image::{DynamicImage, Rgba};
use pdfium_render::prelude::*;
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

static PDFIUM: OnceLock<Pdfium> = OnceLock::new();

pub fn pdfium() -> Result<&'static Pdfium> {
    if let Some(p) = PDFIUM.get() {
        return Ok(p);
    }
    // the library can be started only once: of two threads that ask first at the same time, one waits
    static START: Mutex<()> = Mutex::new(());
    let _one = START.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = PDFIUM.get() {
        return Ok(p);
    }
    let dir = tools::bin_dir().ok_or_else(|| anyhow!("PDF engine not found"))?;
    let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(dir))
        .or_else(|e| if cfg!(target_os = "macos") { Err(e) } else { Pdfium::bind_to_system_library() })
        .map_err(|e| anyhow!("PDF engine (pdfium) missing: {e}"))?;
    Ok(PDFIUM.get_or_init(|| Pdfium::new(bindings)))
}

pub fn load(path: &Path) -> Result<PdfDocument<'static>> {
    pdfium()?.load_pdf_from_file(path, None).map_err(|e| anyhow!("can't open PDF: {e}"))
}

/// Writes `src` to `to` with every picture that has more than 1.3 times the pixels `dpi` needs for the
/// size it is shown at reduced to that. Text, vectors and page structure are not touched. Returns how many
/// pictures were reduced.
fn downsample(src: &Path, to: &Path, dpi: f32, progress: Progress) -> Result<usize> {
    let doc = load(src)?;
    let n = doc.pages().len();
    let mut changed = 0;
    for (i, mut page) in doc.pages().iter().enumerate() {
        let count = page.objects().len();
        let mut touched = false;
        for k in 0..count {
            let Ok(mut obj) = page.objects().get(k) else { continue };
            let Ok(b) = obj.bounds() else { continue };
            let Some(img) = obj.as_image_object_mut() else { continue };
            let Ok(raw) = img.get_raw_image() else { continue };
            let want_w = (b.width().value / 72.0 * dpi).ceil().max(1.0) as u32;
            if raw.width() as f32 <= want_w as f32 * 1.3 || want_w < 8 {
                continue;
            }
            let want_h = ((raw.height() as f64 * want_w as f64 / raw.width() as f64).ceil() as u32).max(1);
            let small = raw.resize_exact(want_w, want_h, image::imageops::FilterType::Lanczos3);
            if img.set_image(&small).is_ok() {
                changed += 1;
                touched = true;
            }
        }
        if touched {
            let _ = page.regenerate_content();
        }
        progress((i + 1) as f32 / n as f32 * 0.5);
    }
    if changed > 0 {
        doc.save_to_file(to).map_err(|e| anyhow!("{e}"))?;
    }
    Ok(changed)
}

/// Renders every page at `dpi`, calling `each(index, image, page size in points)`.
fn render_pages(doc: &PdfDocument, dpi: f32, progress: Progress, mut each: impl FnMut(usize, DynamicImage, (f64, f64)) -> Result<()>) -> Result<()> {
    let n = doc.pages().len() as usize;
    for (i, page) in doc.pages().iter().enumerate() {
        let size = (page.width().value as f64, page.height().value as f64);
        // a poster-sized or broken page box must not ask for gigabytes of pixels
        let bmp = page.render_with_config(&PdfRenderConfig::new().scale_page_by_factor(dpi / 72.0).set_maximum_width(10000).set_maximum_height(10000))?;
        each(i, bmp.as_image()?, size)?;
        progress((i + 1) as f32 / n as f32);
    }
    Ok(())
}

pub fn run(src: &Path, action: &Action, progress: Progress) -> Result<Vec<PathBuf>> {
    let doc = load(src)?;
    let n = doc.pages().len() as usize;
    if n == 0 {
        bail!("this PDF has no pages");
    }
    match action {
        Action::Convert { to } if matches!(to.as_str(), "jpg" | "png" | "webp") => {
            let mut outs = Vec::new();
            let dir = if n > 1 { Some(out_dir(src, "pages")?) } else { None };
            render_pages(&doc, 150.0, progress, |i, im, _| {
                let out = match &dir {
                    Some(d) => unique(d, &format!("{} {:02}", stem(src), i + 1), to),
                    None => out_path(src, None, to),
                };
                img::save(&im, &out, to, 90)?;
                outs.push(out);
                Ok(())
            })?;
            Ok(outs)
        }
        Action::Compress { .. } => {
            // Structural: the same pages, text and pictures, packed tighter (object streams,
            // best Flate, unused resources dropped). It is never larger and text stays text.
            // Pictures are not down-sampled.
            let qpdf = super::addons::tool_path("qpdf").ok_or_else(|| anyhow!(super::addons::missing("qpdf", "Compressing a PDF needs the qpdf add-on: Settings › Add-ons")))?;
            let out = out_path(src, Some("Compressed"), "pdf");
            let pack = |from: &Path, to: &Path| -> Result<()> {
                let mut cmd = std::process::Command::new(&qpdf);
                cmd.args(["--object-streams=generate", "--compress-streams=y", "--recompress-flate", "--compression-level=9", "--remove-unreferenced-resources=yes", "--"])
                    .arg(from)
                    .arg(to);
                let o = tools::output_within(&mut cmd, std::time::Duration::from_secs(300))?;
                // 3 means "done, with warnings"
                if !matches!(o.status.code(), Some(0 | 3)) {
                    let _ = std::fs::remove_file(to);
                    bail!("couldn't compress this PDF: {}", String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("qpdf failed"));
                }
                Ok(())
            };
            pack(src, &out)?;
            // pictures far sharper than a page can show are brought down to 150 dpi; the result only stays if smaller
            let mid = out.with_extension("sampled.pdf");
            let tight = out.with_extension("tight.pdf");
            let resampled = downsample(src, &mid, 150.0, progress).unwrap_or(0);
            if resampled > 0 && pack(&mid, &tight).is_ok() && std::fs::metadata(&tight).map(|m| m.len()).unwrap_or(u64::MAX) < std::fs::metadata(&out)?.len() {
                std::fs::rename(&tight, &out)?;
            }
            let _ = std::fs::remove_file(&mid);
            let _ = std::fs::remove_file(&tight);
            let (before, after) = (std::fs::metadata(src)?.len(), std::fs::metadata(&out)?.len());
            if after >= before {
                let _ = std::fs::remove_file(&out);
                bail!("this PDF is already as small as it gets");
            }
            note(&format!("Text kept as text; {:.0}% smaller", 100.0 * (before - after) as f64 / before as f64));
            Ok(vec![out])
        }
        Action::Split => {
            if n < 2 {
                bail!("this PDF has only one page");
            }
            let dir = out_dir(src, "pages")?;
            let mut outs = Vec::new();
            for i in 0..n {
                let mut one = pdfium()?.create_new_pdf()?;
                one.pages_mut().copy_page_from_document(&doc, i as _, 0)?;
                let out = unique(&dir, &format!("{} p{:02}", stem(src), i + 1), "pdf");
                one.save_to_file(&out)?;
                outs.push(out);
                progress((i + 1) as f32 / n as f32);
            }
            Ok(outs)
        }
        Action::Redact { boxes } => {
            // boxes apply to the first page; every page is flattened so hidden text is gone
            let mut pages = Vec::new();
            render_pages(&doc, 150.0, progress, |i, im, pt| {
                let mut im = im.to_rgba8();
                if i == 0 {
                    let (w, h) = (im.width() as f64, im.height() as f64);
                    for b in boxes {
                        let (x0, y0, x1, y1) = super::image::pixel_box(b, w, h);
                        for y in y0..y1 {
                            for x in x0..x1 {
                                im.put_pixel(x, y, Rgba([0, 0, 0, 255]));
                            }
                        }
                    }
                }
                let im = DynamicImage::ImageRgba8(im);
                pages.push(pdfwrite::Page { px: (im.width(), im.height()), jpeg: img::jpeg_bytes(&im, 85)?, pt });
                Ok(())
            })?;
            let out = out_path(src, Some("Redacted"), "pdf");
            pdfwrite::write(&out, &pages)?;
            Ok(vec![out])
        }
        _ => bail!("not available for PDFs"),
    }
}

/// Merges PDFs and images (in the given order) into one PDF.
pub fn merge(paths: &[PathBuf], progress: Progress) -> Result<Vec<PathBuf>> {
    let out = out_path(&paths[0], Some("Merged"), "pdf");
    if paths.iter().all(|p| kind(p) == Kind::Image) {
        let mut pages = Vec::new();
        for (i, p) in paths.iter().enumerate() {
            pages.push(pdfwrite::Page::from_image(&img::open(p)?, 90)?);
            progress((i + 1) as f32 / paths.len() as f32);
        }
        pdfwrite::write(&out, &pages)?;
        return Ok(vec![out]);
    }
    let mut doc = pdfium()?.create_new_pdf()?;
    for (i, p) in paths.iter().enumerate() {
        if kind(p) == Kind::Pdf {
            doc.pages_mut().append(&load(p)?)?;
        } else {
            // images go through a one-page temp PDF so they keep their place in the order
            let tmp = crate::naming::temp_file("pdf");
            pdfwrite::write(&tmp, &[pdfwrite::Page::from_image(&img::open(p)?, 90)?])?;
            doc.pages_mut().append(&load(&tmp)?)?;
            let _ = std::fs::remove_file(tmp);
        }
        progress((i + 1) as f32 / paths.len() as f32);
    }
    doc.save_to_file(&out)?;
    Ok(vec![out])
}

/// The first page as a small picture, for showing the file itself.
pub fn cover(path: &Path, size: u32) -> Option<image::RgbaImage> {
    let doc = load(path).ok()?;
    let page = doc.pages().iter().next()?;
    let im = page.render_with_config(&PdfRenderConfig::new().set_target_width(size as _).set_maximum_height(size as _)).ok()?.as_image().ok()?;
    Some(im.into_rgba8())
}

/// Small page previews (JPEG data URLs) for the page and signature editors.
#[tauri::command]
/// `only`: one entry per page, but only that page is drawn (the others are empty), for editors
/// that show a single page large.
pub async fn pdf_thumbs(path: String, width: u32, limit: Option<u32>, only: Option<u32>) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<String>> {
        use base64::Engine;
        let doc = load(Path::new(&path))?;
        let n = doc.pages().len() as u32;
        let count = limit.map_or(n, |l| l.min(n));
        // every page is still sent for long documents, just smaller, so the answer stays a sane size
        let mut w = width.clamp(32, 800);
        if count > 60 && only.is_none() {
            w = (w * 60 / count).max(w.min(48));
        }
        let mut out = Vec::new();
        for (i, page) in doc.pages().iter().take(count as usize).enumerate() {
            if only.is_some_and(|o| o as usize != i) {
                out.push(String::new());
                continue;
            }
            let im = page.render_with_config(&PdfRenderConfig::new().set_target_width(w as _).set_maximum_height((w * 2) as _))?.as_image()?;
            out.push(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(img::jpeg_bytes(&im, 80)?)));
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
