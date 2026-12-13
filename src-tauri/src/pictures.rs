//! Small pictures of the user's own files, for the wheel, the lists and the shelf, and the desktop
//! picture the main window's dial looks through. Nothing here is written to disk or sent anywhere.
use base64::Engine;
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, Clone)]
pub struct Picture {
    /// data: URL
    src: String,
    /// the file type's icon, because the file has no picture of its own
    icon: bool,
}

/// Bigger files are not opened just to draw a small picture of them.
const LARGEST: u64 = 80 * 1024 * 1024;

fn url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// JPEG for pictures, PNG where something is see-through.
fn encode(img: image::RgbaImage) -> Option<String> {
    let mut out = std::io::Cursor::new(Vec::new());
    if img.pixels().any(|p| p[3] < 250) {
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        return Some(url("image/png", out.get_ref()));
    }
    let rgb = image::DynamicImage::ImageRgba8(img).into_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84).encode_image(&rgb).ok()?;
    Some(url("image/jpeg", out.get_ref()))
}

fn open(path: &Path, size: u32) -> Option<image::RgbaImage> {
    if std::fs::metadata(path).ok()?.len() > LARGEST {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turned = image::ImageDecoder::orientation(&mut decoder).ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?.thumbnail(size, size);
    if let Some(turned) = turned {
        img.apply_orientation(turned);
    }
    Some(img.into_rgba8())
}

/// A picture of a file: its own thumbnail (the one File Explorer shows), or its type's icon.
#[tauri::command]
pub async fn thumb(path: String, size: u32) -> Option<Picture> {
    let (path, size) = (PathBuf::from(path), size.clamp(32, 1600));
    if !path.is_absolute() || !path.exists() {
        return None;
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        let seen = shell::picture(&path, size);
        #[cfg(not(windows))]
        let seen: Option<(image::RgbaImage, bool)> = None;
        // Windows has no picture of a PDF unless a reader brings one, so its first page is drawn here
        let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if pdf && seen.as_ref().is_none_or(|(_, icon)| *icon) {
            if let Some(img) = crate::engines::pdf::cover(&path, size) {
                return encode(img).map(|src| Picture { src, icon: false });
            }
        }
        if let Some((img, icon)) = seen {
            return encode(img).map(|src| Picture { src, icon });
        }
        open(&path, size).and_then(encode).map(|src| Picture { src, icon: false })
    })
    .await
    .ok()?
}

/// The picture on the user's desktop, if there is one.
#[tauri::command]
pub async fn desktop_picture() -> Option<String> {
    #[cfg(windows)]
    return tauri::async_runtime::spawn_blocking(|| {
        // Windows keeps the picture it shows here, already turned into a JPEG or PNG
        let path = PathBuf::from(std::env::var_os("APPDATA")?).join("Microsoft/Windows/Themes/TranscodedWallpaper");
        open(&path, 1600).and_then(encode)
    })
    .await
    .ok()?;
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod shell {
    use std::{os::windows::ffi::OsStrExt, path::Path};
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::SIZE,
            Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP},
            System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY},
        },
    };

    pub fn picture(path: &Path, size: u32) -> Option<(image::RgbaImage, bool)> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let found = (|| {
                let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
                let side = |n: u32| SIZE { cx: n as i32, cy: n as i32 };
                if let Ok(bmp) = item.GetImage(side(size), SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT) {
                    return read(bmp).map(|img| (img, false));
                }
                let bmp = item.GetImage(side(size.min(256)), SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT).ok()?;
                read(bmp).map(|img| (img, true))
            })();
            if started {
                CoUninitialize();
            }
            found
        }
    }

    /// Reads the bitmap's pixels (and frees it). Windows multiplies the colours by the see-through
    /// channel; a channel of only zeroes means the picture has none.
    unsafe fn read(bmp: HBITMAP) -> Option<image::RgbaImage> {
        let mut about = BITMAP::default();
        GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut about as *mut _ as _));
        let (w, h) = (about.bmWidth, about.bmHeight.abs());
        let mut px = vec![0u8; (w.max(0) as usize) * (h as usize) * 4];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let screen = GetDC(None);
        let rows = if px.is_empty() { 0 } else { GetDIBits(screen, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS) };
        ReleaseDC(None, screen);
        let _ = DeleteObject(bmp.into());
        if rows == 0 {
            return None;
        }
        let solid = px.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
        for p in px.as_chunks_mut::<4>().0 {
            let a = if solid { 255 } else { p[3] };
            let full = |c: u8| if a == 0 { 0 } else { (c as u32 * 255 / a as u32).min(255) as u8 };
            *p = [full(p[2]), full(p[1]), full(p[0]), a];
        }
        image::RgbaImage::from_raw(w as u32, h as u32, px)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_drawn_small_and_keeps_its_shape() {
        let dir = std::env::temp_dir().join(format!("rotae-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wide.png");
        image::RgbaImage::from_pixel(800, 400, image::Rgba([200, 30, 30, 255])).save(&file).unwrap();
        let img = open(&file, 100).unwrap();
        assert_eq!(img.dimensions(), (100, 50));
        assert!(encode(img).unwrap().starts_with("data:image/jpeg;base64,"));
        assert!(encode(image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]))).unwrap().starts_with("data:image/png;base64,"));
        #[cfg(windows)]
        {
            let (img, icon) = shell::picture(&file, 96).unwrap();
            assert!(!icon && img.width() > img.height());
            let text = dir.join("notes.zzz");
            std::fs::write(&text, "x").unwrap();
            assert!(shell::picture(&text, 96).unwrap().1);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
