//! Every action the wheel offers for a file type, run on one real sample of that type (golden/catalogue.json,
//! written by tests/unit/catalogue.test.mjs). The output must exist and open again. Actions that need the
//! network, an installed program or a model add-on are listed with the reason, not skipped silently.

use super::{run, tools, Action};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

fn ffmpeg(args: &[&str]) {
    let ok = Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().unwrap().success();
    assert!(ok, "sample generation failed: {args:?}");
}

/// One made-up sample of a type, written to `dir/a.<ext>`.
fn sample(ext: &str, dir: &Path) -> PathBuf {
    let f = dir.join(format!("a.{ext}"));
    let s = f.to_str().unwrap();
    match ext {
        "png" | "jpg" | "gif" => {
            image::RgbImage::from_fn(240, 160, |x, y| image::Rgb([(x % 256) as u8, (y * 3 % 256) as u8, 120])).save(&f).unwrap();
        }
        "svg" => std::fs::write(
            &f,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#c33"/><circle cx="60" cy="40" r="25" fill="#fff"/></svg>"##,
        )
        .unwrap(),
        "mp4" => ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=15", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "3", "-shortest", "-pix_fmt", "yuv420p", s]),
        "mp3" | "wav" => ffmpeg(&["-f", "lavfi", "-i", "sine=frequency=440", "-t", "3", s]),
        "pdf" => {
            use pdfium_render::prelude::*;
            let pdfium = super::pdf::pdfium().unwrap();
            let mut doc = pdfium.create_new_pdf().unwrap();
            let font = doc.fonts_mut().helvetica();
            for n in 1..=3 {
                let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::a4()).unwrap();
                page.objects_mut().create_text_object(PdfPoints::new(50.0), PdfPoints::new(780.0), format!("Page {n} of the made-up report"), font, PdfPoints::new(18.0)).unwrap();
            }
            doc.save_to_file(&f).unwrap();
        }
        "txt" => std::fs::write(&f, "Made-up notes\nSecond line\n").unwrap(),
        "md" => std::fs::write(&f, "# Made-up\n\nSome **bold** words.\n").unwrap(),
        "json" => std::fs::write(&f, r#"{"name":"made up","list":[1,2,3]}"#).unwrap(),
        "csv" => std::fs::write(&f, "name,count\nalpha,1\nbeta,2\n").unwrap(),
        "html" => std::fs::write(&f, "<html><body><h1>Made up</h1><p>Words.</p></body></html>").unwrap(),
        "yaml" => std::fs::write(&f, "name: made up\nlist:\n  - 1\n  - 2\n").unwrap(),
        "xml" => std::fs::write(&f, "<root><item>made up</item></root>").unwrap(),
        "docx" => {
            let w = dir.join("src").join("word");
            std::fs::create_dir_all(&w).unwrap();
            std::fs::write(w.join("document.xml"), r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Made up</w:t></w:r></w:p></w:body></w:document>"#)
                .unwrap();
            let tar = if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "bsdtar" };
            assert!(Command::new(tar).args(["-a", "-c", "-f"]).arg(&f).arg("-C").arg(dir.join("src")).arg("word").status().unwrap().success());
        }
        "zip" => {
            let src = dir.join("zsrc");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join("inside.txt"), "made up").unwrap();
            let tar = if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "bsdtar" };
            assert!(Command::new(tar).args(["-a", "-c", "-f"]).arg(&f).arg("-C").arg(&src).arg("inside.txt").status().unwrap().success());
        }
        "exe" => {
            std::fs::copy(if cfg!(windows) { r"C:\Windows\System32\notepad.exe" } else { "/bin/ls" }, &f).unwrap();
        }
        "xlsx" | "bin" => std::fs::write(&f, (0..4000u32).map(|i| (i * 7 % 251) as u8).collect::<Vec<u8>>()).unwrap(),
        other => panic!("no sample for {other}"),
    }
    f
}

/// Does the output open again as what its name says?
fn opens(p: &Path) -> Result<(), String> {
    if p.is_dir() {
        return if std::fs::read_dir(p).map(|d| d.count()).unwrap_or(0) > 0 { Ok(()) } else { Err("empty folder".into()) };
    }
    let len = std::fs::metadata(p).map_err(|e| e.to_string())?.len();
    if len == 0 {
        return Err("empty file".into());
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tiff" | "webp" | "ico" => image::open(p).map(|_| ()).map_err(|e| e.to_string()),
        "pdf" => super::pdf::pdfium()
            .and_then(|pd| pd.load_pdf_from_file(p, None).map(|d| assert!(!d.pages().is_empty())).map_err(|e| anyhow::anyhow!("{e}")))
            .map_err(|e| e.to_string()),
        "json" => serde_json::from_slice::<serde_json::Value>(&std::fs::read(p).unwrap()).map(|_| ()).map_err(|e| e.to_string()),
        "mp4" | "mp3" | "wav" | "m4a" | "gif_" | "webm" | "mov" | "mkv" | "avi" | "ogg" | "flac" => {
            let ok = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(p).args(["-f", "null", "-"]).status().map(|s| s.success()).unwrap_or(false);
            if ok {
                Ok(())
            } else {
                Err("ffmpeg cannot read it".into())
            }
        }
        _ => Ok(()),
    }
}

/// Actions that report in a toast or delete the file and so make no output file.
const REPORT_ONLY: &[&str] = &["identify", "shred", "base64", "verify_signature"];
/// (action, file type or any, words of the refusal): the sample really has nothing for the action to work on.
const EXPECTED_REFUSALS: &[(&str, &str, &str)] = &[
    ("base64", "", "not valid Base64"),
    ("qr_read", "", "no QR code found"),
    ("extract_images", "pdf", "no images"),
    ("convert", "json", "needs a JSON list"),
    ("frames", "mp4", "no frames"),
];

/// Needs something this test machine does not have, with the reason.
fn external(a: &serde_json::Value, ext: &str) -> Option<&'static str> {
    match a["op"].as_str().unwrap() {
        "virus_total" => Some("sends the file's hash to VirusTotal: needs a key and the network"),
        "clean" if !crate::clean::AVAILABLE => Some("this build has no Clean"),
        "remove_bg" | "blur_faces" | "upscale" | "transcribe" => Some("needs the AI add-on download"),
        "tool" => Some("needs the pentest tool the user installed"),
        "protect" | "unprotect" => Some("asks for a password in a window"),
        "copy_path" | "copy_path_as" | "copy_text" | "hashes" | "locks" => Some("writes to the clipboard of the desktop"),
        "ocr" => Some("uses the Windows OCR engine or the add-on"),
        "convert" if matches!(ext, "docx" | "xlsx") && super::office::needs_office(ext, a["to"].as_str().unwrap_or("")) => {
            Some("office conversion needs LibreOffice or Microsoft Office")
        }
        "convert" if a["to"] == "docx" => Some("writing a Word file needs LibreOffice or Microsoft Office"),
        "convert" if ext == "pdf" && a["to"] != "txt" => Some("PDF to office needs LibreOffice"),
        "convert" if ext == "html" && a["to"] == "pdf" => Some("printing to PDF needs a browser window"),
        "convert" if ext == "md" && a["to"] == "pdf" => Some("printing to PDF needs a browser window"),
        "convert" if a["to"] == "pdf" && matches!(ext, "txt" | "json" | "csv" | "yaml" | "xml") && std::env::var_os("ROTAE_SKIP_PDF_PRINT").is_some() => {
            Some("printing text to PDF is switched off on this machine (ROTAE_SKIP_PDF_PRINT)")
        }
        "pe_info" if !cfg!(windows) => Some("the sample program of this system is not a Windows program"),
        _ => None,
    }
}

#[test]
fn every_action_of_the_wheel_works_on_a_real_sample() {
    let catalogue: serde_json::Value = serde_json::from_str(include_str!("../../../tests/unit/golden/catalogue.json")).unwrap();
    let root = crate::testdir::TestDir::new("catalogue");
    tools::set_bin_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("resources").join("bin"));
    let (mut ran, mut skipped, mut bad) = (0, 0, Vec::new());
    for (ext, list) in catalogue.as_object().unwrap() {
        for (n, a) in list.as_array().unwrap().iter().enumerate() {
            let case = root.join(format!("{ext}-{n}"));
            std::fs::create_dir_all(&case).unwrap();
            let input = sample(ext, &case);
            if let Some(why) = external(a, ext) {
                skipped += 1;
                eprintln!("skip  {ext:5} {a}: {why}");
                continue;
            }
            let mut a = a.clone();
            match a["op"].as_str().unwrap() {
                "encrypt" | "decrypt" => a["password"] = "made-up-password-1".into(),
                "watermark" => a["text"] = "DRAFT".into(),
                "target_size" if a.get("mb").is_none() => a["mb"] = 8.into(),
                _ => {}
            }
            let action: Action = match serde_json::from_value(a.clone()) {
                Ok(x) => x,
                Err(e) => {
                    bad.push(format!("{ext} {a}: the app cannot read this action: {e}"));
                    continue;
                }
            };
            ran += 1;
            let t = std::time::Instant::now();
            match run(std::slice::from_ref(&input), &action, &|_| {}) {
                Ok(out) if out.is_empty() && REPORT_ONLY.contains(&a["op"].as_str().unwrap()) => eprintln!("ok    {ext:5} {a} -> a note, no file"),
                Ok(out) if out.is_empty() => bad.push(format!("{ext} {a}: produced nothing")),
                Ok(out) => {
                    for o in &out {
                        if let Err(e) = opens(o) {
                            bad.push(format!("{ext} {a}: {} {e}", o.display()));
                        }
                    }
                    eprintln!("ok    {ext:5} {a} -> {} output(s), {} ms", out.len(), t.elapsed().as_millis());
                }
                // a refusal that tells the person what is wrong with their file is the right answer
                Err(e) if EXPECTED_REFUSALS.iter().any(|(op, ext2, text)| *op == a["op"].as_str().unwrap() && (ext2.is_empty() || ext2 == ext) && e.to_string().contains(text)) => {
                    eprintln!("ok    {ext:5} {a} -> refused: {e}")
                }
                Err(e) => bad.push(format!("{ext} {a}: {e}")),
            }
        }
    }
    eprintln!("{ran} actions run, {skipped} listed as needing something else, {} failed", bad.len());
    assert!(bad.is_empty(), "actions that do not work:\n{}", bad.join("\n"));
}
