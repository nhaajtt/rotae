//! On-device models (downloaded once in Settings › Add-ons): background removal, face finding (YuNet),
//! and upscaling with Real-ESRGAN. Nothing is uploaded.

use super::{addons, image::open, image::save, note, Action, Progress};
use crate::naming::{out_path, temp_file};
use anyhow::{bail, Context, Result};
use image::{imageops, DynamicImage, GenericImageView, Rgba, RgbaImage};
use ort::{session::Session, value::Tensor};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub fn handles(a: &Action) -> bool {
    matches!(a, Action::RemoveBg | Action::BlurFaces | Action::Upscale { .. })
}

pub fn run(paths: &[PathBuf], action: &Action, progress: Progress) -> Result<Vec<PathBuf>> {
    let src = &paths[0];
    match action {
        Action::RemoveBg => remove_bg(src, progress).map(|p| vec![p]),
        Action::BlurFaces => blur_faces(src).map(|p| vec![p]),
        Action::Upscale { scale } => upscale(src, *scale).map(|p| vec![p]),
        _ => bail!("not available"),
    }
}

const MISSING: &str = "the AI add-on isn't installed yet: Settings › Add-ons";

const NOT_ON_MAC: &str = "this needs the AI add-on, which Rotae for Mac does not have (it uses what macOS brings for faces and backgrounds)";

/// What is said when a file of the add-on is not there.
const fn absent() -> &'static str {
    if cfg!(target_os = "macos") {
        NOT_ON_MAC
    } else {
        MISSING
    }
}

/// Whether the model library can be opened and is new enough. `ort` ends the program when it is not, so this is asked
/// before `ort` sees the library.
fn usable(dll: &Path) -> Result<()> {
    #[repr(C)]
    struct Base {
        api: *const std::ffi::c_void,
        version: Option<unsafe extern "C" fn() -> *const std::ffi::c_char>,
    }
    let start = "the AI add-on couldn't start";
    let again = "Download it again in Settings › Add-ons";
    // SAFETY: the library is the pinned file of the add-on folder; its start code runs, as it does when ort opens it.
    // The function and its answer are the first lines of the C interface of ONNX Runtime and have never changed.
    let version = unsafe {
        let lib = libloading::Library::new(dll).map_err(|e| anyhow::anyhow!("{start}: its library could not be loaded ({e}). {again}"))?;
        let base = lib.get::<unsafe extern "C" fn() -> *const Base>(b"OrtGetApiBase\0").map(|f| f()).unwrap_or(std::ptr::null());
        let said = base.as_ref().and_then(|b| b.version).map(|f| f()).filter(|p| !p.is_null());
        said.map(|p| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    };
    let Some(version) = version else { bail!("{start}: the file {} is not the ONNX Runtime library. {again}", dll.display()) };
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    if (parts.next(), parts.next().is_some_and(|m| m >= ort::MINOR_VERSION)) != (Some(1), true) {
        bail!("{start}: its library is version {version}, and 1.{} or newer is needed. {again}", ort::MINOR_VERSION);
    }
    Ok(())
}

/// Loads onnxruntime.dll from the add-on folder once. Only success is remembered, so installing the
/// add-on after a first failed try works without restarting.
fn runtime() -> Result<()> {
    static READY: Mutex<bool> = Mutex::new(false);
    let mut ready = READY.lock().unwrap_or_else(|e| e.into_inner());
    if !*ready {
        let dll = addons::tool_path("ai").context(absent())?;
        usable(&dll)?;
        ort::init_from(dll.to_string_lossy().to_string()).commit().map_err(|e| anyhow::anyhow!("the AI add-on couldn't start: {e}"))?;
        *ready = true;
    }
    Ok(())
}

pub(crate) fn session(cache: &'static OnceLock<Mutex<Session>>, model: &str) -> Result<&'static Mutex<Session>> {
    if let Some(s) = cache.get() {
        return Ok(s);
    }
    let path = addons::tool_file("ai", model).context(absent())?;
    runtime()?;
    let s = Session::builder()?.commit_from_file(path)?;
    Ok(cache.get_or_init(|| Mutex::new(s)))
}

/// Like `session`, for a model that is part of the program itself.
pub(crate) fn session_from_memory(cache: &'static OnceLock<Mutex<Session>>, model: &[u8]) -> Result<&'static Mutex<Session>> {
    if let Some(s) = cache.get() {
        return Ok(s);
    }
    runtime()?;
    let s = Session::builder()?.commit_from_memory(model)?;
    Ok(cache.get_or_init(|| Mutex::new(s)))
}

/// NCHW float tensor from an RGB image, normalised per channel.
fn tensor(img: &image::RgbImage, mean: [f32; 3], std: [f32; 3], scale: f32) -> Result<Tensor<f32>> {
    let (w, h) = img.dimensions();
    let n = (w * h) as usize;
    let mut data = vec![0f32; 3 * n];
    for (i, p) in img.pixels().enumerate() {
        for c in 0..3 {
            data[c * n + i] = (p[c] as f32 / scale - mean[c]) / std[c];
        }
    }
    Ok(Tensor::from_array(([1usize, 3, h as usize, w as usize], data.into_boxed_slice()))?)
}

// --- Background removal (IS-Net) ------------------------------------------------------------

fn remove_bg(src: &Path, progress: Progress) -> Result<PathBuf> {
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    let session = session(&S, "isnet-general-use.onnx")?;
    let img = open(src)?;
    let (w, h) = img.dimensions();
    progress(0.2);
    let input = img.resize_exact(1024, 1024, imageops::FilterType::Triangle).to_rgb8();
    let t = tensor(&input, [0.5; 3], [1.0; 3], 255.0)?;
    let mut s = session.lock().unwrap();
    let out = s.run(ort::inputs![t])?;
    let (_, mask) = out[0].try_extract_tensor::<f32>()?;
    progress(0.8);
    let (lo, hi) = mask.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let range = (hi - lo).max(1e-6);
    let small = image::GrayImage::from_fn(1024, 1024, |x, y| image::Luma([(((mask[(y * 1024 + x) as usize] - lo) / range) * 255.0) as u8]));
    let alpha = imageops::resize(&small, w, h, imageops::FilterType::CatmullRom);
    let mut rgba = img.to_rgba8();
    for (p, a) in rgba.pixels_mut().zip(alpha.pixels()) {
        p[3] = ((p[3] as u16 * a[0] as u16) / 255) as u8;
    }
    let out = out_path(src, Some("No background"), "png");
    save(&DynamicImage::ImageRgba8(rgba), &out, "png", 100)?;
    Ok(out)
}

// --- Face finding (YuNet) ---------------------------------------------------------------------

/// YuNet (2023 March, MIT, OpenCV Zoo): the faces in a picture as boxes in fractions of its size,
/// [left, top, right, bottom], strongest first. The picture is fitted into a 640 x 640 square.
pub(crate) fn faces(img: &DynamicImage) -> Result<Vec<[f32; 4]>> {
    const SIDE: u32 = 640;
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    let session = session(&S, YUNET)?;
    let (w, h) = img.dimensions();
    let scale = SIDE as f32 / w.max(h) as f32;
    let (nw, nh) = (((w as f32 * scale).round() as u32).clamp(1, SIDE), ((h as f32 * scale).round() as u32).clamp(1, SIDE));
    let small = img.resize_exact(nw, nh, imageops::FilterType::Triangle).to_rgb8();
    // BGR, 0..255, no normalisation; the rest of the square stays black
    let n = (SIDE * SIDE) as usize;
    let mut data = vec![0f32; 3 * n];
    for (x, y, p) in small.enumerate_pixels() {
        let i = (y * SIDE + x) as usize;
        data[i] = p[2] as f32;
        data[n + i] = p[1] as f32;
        data[2 * n + i] = p[0] as f32;
    }
    let t = Tensor::from_array(([1usize, 3, SIDE as usize, SIDE as usize], data.into_boxed_slice()))?;
    let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
    let out = s.run(ort::inputs![t])?;
    let mut found: Vec<([f32; 4], f32)> = Vec::new();
    for stride in [8u32, 16, 32] {
        let get = |name: &str| -> Result<Vec<f32>> { Ok(out[format!("{name}_{stride}").as_str()].try_extract_tensor::<f32>()?.1.to_vec()) };
        let (cls, obj, bbox) = (get("cls")?, get("obj")?, get("bbox")?);
        let cols = SIDE / stride;
        for i in 0..cls.len() {
            let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
            if score < 0.6 {
                continue;
            }
            let (r, c) = ((i as u32 / cols) as f32, (i as u32 % cols) as f32);
            let st = stride as f32;
            let (cx, cy) = ((c + bbox[i * 4]) * st, (r + bbox[i * 4 + 1]) * st);
            let (bw, bh) = (bbox[i * 4 + 2].exp() * st, bbox[i * 4 + 3].exp() * st);
            let (fw, fh) = (nw as f32, nh as f32);
            let b =
                [((cx - bw / 2.0) / fw).clamp(0.0, 1.0), ((cy - bh / 2.0) / fh).clamp(0.0, 1.0), ((cx + bw / 2.0) / fw).clamp(0.0, 1.0), ((cy + bh / 2.0) / fh).clamp(0.0, 1.0)];
            if b[2] > b[0] && b[3] > b[1] {
                found.push((b, score));
            }
        }
    }
    // keep the strongest of overlapping boxes
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut keep: Vec<[f32; 4]> = Vec::new();
    for (b, _) in found {
        if keep.iter().all(|k| iou(k, &b) < 0.3) {
            keep.push(b);
        }
    }
    Ok(keep)
}

/// The face model in the AI add-on, with where it comes from (see THIRD-PARTY.md).
pub const YUNET: &str = "face_detection_yunet_2023mar.onnx";

fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let ix = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let iy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = ix * iy;
    inter / ((a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter).max(1e-6)
}

/// Pixelates every face found, generously padded.
fn blur_faces(src: &Path) -> Result<PathBuf> {
    let img = open(src)?;
    let found = faces(&img)?;
    if found.is_empty() {
        bail!("no faces found");
    }
    let (w, h) = img.dimensions();
    let mut rgba = img.to_rgba8();
    for b in &found {
        let pad = 0.15 * (b[2] - b[0]).max(b[3] - b[1]);
        let x0 = ((b[0] - pad).max(0.0) * w as f32) as u32;
        let y0 = ((b[1] - pad).max(0.0) * h as f32) as u32;
        let x1 = ((b[2] + pad).min(1.0) * w as f32) as u32;
        let y1 = ((b[3] + pad).min(1.0) * h as f32) as u32;
        pixelate(&mut rgba, x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
    }
    let fmt = super::image::keep_fmt(src);
    let out = out_path(src, Some("Faces blurred"), &fmt);
    save(&DynamicImage::ImageRgba8(rgba), &out, &fmt, 92)?;
    note(&format!("{} face{} blurred", found.len(), if found.len() == 1 { "" } else { "s" }));
    Ok(out)
}

pub(crate) fn pixelate(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32) {
    let block = (w.max(h) / 10).max(6);
    for by in (y..y + h).step_by(block as usize) {
        for bx in (x..x + w).step_by(block as usize) {
            let (ex, ey) = ((bx + block).min(x + w).min(img.width()), (by + block).min(y + h).min(img.height()));
            let mut sum = [0u64; 4];
            let mut n = 0u64;
            for yy in by..ey {
                for xx in bx..ex {
                    let p = img.get_pixel(xx, yy);
                    for c in 0..4 {
                        sum[c] += p[c] as u64;
                    }
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let avg = Rgba(sum.map(|v| (v / n) as u8));
            for yy in by..ey {
                for xx in bx..ex {
                    img.put_pixel(xx, yy, avg);
                }
            }
        }
    }
}

// --- Upscaling (Real-ESRGAN, runs on the GPU through Vulkan) ---------------------------------

fn upscale(src: &Path, scale: u32) -> Result<PathBuf> {
    let exe = addons::tool_path("upscale").context("Upscaling isn't installed yet: Settings › Add-ons")?;
    let scale = scale.clamp(2, 4);
    let img = open(src)?;
    // past ~100 megapixels the result can't be opened again (and takes many minutes of GPU time)
    if img.width() as u64 * img.height() as u64 * (scale * scale) as u64 > 100_000_000 {
        bail!("this picture is already too big to enlarge {scale}× (the result would pass 100 megapixels)");
    }
    let png = temp_file("png");
    img.save(&png)?;
    let tmp_out = temp_file("png");
    let o = super::tools::output_within(
        super::tools::quiet(&exe).current_dir(exe.parent().context("no folder")?).arg("-i").arg(&png).arg("-o").arg(&tmp_out).args([
            "-n",
            "realesrgan-x4plus",
            "-s",
            &scale.to_string(),
        ]),
        std::time::Duration::from_secs(1200),
    )?;
    let _ = std::fs::remove_file(&png);
    if !o.status.success() || !tmp_out.is_file() {
        bail!("upscaling failed (needs a graphics card with Vulkan): {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
    }
    let fmt = super::image::keep_fmt(src);
    let out = out_path(src, Some(&format!("{scale}x")), &fmt);
    save(&image::open(&tmp_out)?, &out, &fmt, 95)?;
    let _ = std::fs::remove_file(&tmp_out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No library, a file that is none, and a library that is another one: a sentence each time, and the program goes on.
    #[test]
    fn a_model_library_that_cannot_be_used_is_an_error_with_a_reason() {
        let d = crate::testdir::TestDir::new("ai-lib");
        let gone = d.join("not-here.dll");
        let said = |p: &Path| usable(p).unwrap_err().to_string();
        assert!(said(&gone).contains("could not be loaded"), "{}", said(&gone));
        let text = d.join("text.dll");
        std::fs::write(&text, "this is no library").unwrap();
        assert!(said(&text).contains("could not be loaded"), "{}", said(&text));
        let other = Path::new(if cfg!(windows) {
            "version.dll"
        } else if cfg!(target_os = "macos") {
            "/usr/lib/libSystem.B.dylib"
        } else {
            "libc.so.6"
        });
        assert!(said(other).contains("is not the ONNX Runtime library"), "{}", said(other));
    }

    /// Rotae for Mac has no model library; whoever asks for one is told so, and nothing is downloaded.
    #[cfg(target_os = "macos")]
    #[test]
    fn on_a_mac_the_models_are_refused_with_a_reason() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::new(64, 64));
        assert!(faces(&img).unwrap_err().to_string().contains("Rotae for Mac"));
        assert!(addons::install_tool("ai").unwrap_err().to_string().contains("Rotae for Mac"));
        assert!(addons::tool_path("ai").is_none());
    }
}
