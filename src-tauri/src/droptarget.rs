//! Windows: the wheel's window as an OLE drop target of its own.
//!
//! While a file is dragged (from Explorer or any other app), the system asks the window under the pointer
//! whether it accepts the drop, and tells it what the drag carries. That is how the wheel learns the
//! files, the pointer, the leave and the drop without asking Explorer anything. The web view's own target
//! (and the stock one of the Tauri window) are replaced because
//! - the stock one is registered once, when the window is built, and the web view creates the windows it
//!   lives in later (this window is built hidden), so it never hears the drag, and
//! - the stock one leaves the drop's effect as the system offered it, which for a Shift-drag is "move",
//!   and a source told "moved" may delete the files it handed over. This one always answers "nothing":
//!   a drop on the wheel never moves, copies or deletes anything by itself; the wheel does what the
//!   person chose, from the paths.

use crate::win::{self, HookEvent, Ole};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::atomic::{AtomicI32, Ordering},
};
use windows::{
    core::{implement, Ref, BOOL},
    Win32::{
        Foundation::{DRAGDROP_E_INVALIDHWND, HWND, LPARAM, POINTL},
        System::{
            Com::{CoTaskMemFree, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL, TYMED_ISTREAM},
            Ole::{IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE},
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Shell::{DragQueryFileW, IShellItemArray, SHCreateShellItemArrayFromDataObject, HDROP, SIGDN_FILESYSPATH},
            WindowsAndMessaging::EnumChildWindows,
        },
    },
};

/// Top-left of the wheel's window on screen (physical), to turn the pointer into the wheel's own coordinates.
static LEFT: AtomicI32 = AtomicI32::new(0);
static TOP: AtomicI32 = AtomicI32::new(0);

/// Called whenever the wheel's window is placed.
pub fn placed(left: i32, top: i32) {
    LEFT.store(left, Ordering::Relaxed);
    TOP.store(top, Ordering::Relaxed);
}

/// The most files taken from one drag (a whole folder tree may be selected).
const MAX_FILES: usize = 500;

#[implement(IDropTarget)]
struct Target;

/// Virtual files (a mail attachment, a file inside a zip that Explorer shows, a browser download) have no
/// path: the source hands over their bytes. They are written to a folder of ours, within these limits.
const MAX_VIRTUAL_FILES: usize = 50;
const MAX_VIRTUAL_BYTES: u64 = 256 << 20;

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    unsafe { windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(w.as_ptr()) }
}

/// The file names of a FILEGROUPDESCRIPTORW block: (name, is a folder). Names are cut to their last part, so
/// a source cannot place a file outside our folder.
pub(crate) fn descriptor_names(b: &[u8]) -> Vec<(String, bool)> {
    const SIZE: usize = 592;
    let Some(n) = b.get(0..4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize) else { return vec![] };
    let mut out = Vec::new();
    for i in 0..n.min(MAX_VIRTUAL_FILES) {
        let Some(d) = b.get(4 + i * SIZE..4 + (i + 1) * SIZE) else { break };
        let attrs = u32::from_le_bytes([d[36], d[37], d[38], d[39]]);
        let units: Vec<u16> = d[72..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&u| u != 0).collect();
        let full = String::from_utf16_lossy(&units);
        let last = full.rsplit(['\\', '/']).next().unwrap_or("").trim().trim_matches('.').to_string();
        let clean: String = last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
        out.push((if clean.is_empty() { format!("file {}", i + 1) } else { clean }, attrs & 0x10 != 0));
    }
    out
}

/// Writes what the source offers as virtual files into a new folder and returns their paths.
fn virtual_files(data: &IDataObject) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let group =
            FORMATETC { cfFormat: format("FileGroupDescriptorW") as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut medium) = data.GetData(&group) else { return out };
        let h = medium.u.hGlobal.0;
        let bytes = {
            use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
            let p = GlobalLock(h) as *const u8;
            let v = if p.is_null() { vec![] } else { std::slice::from_raw_parts(p, GlobalSize(h).min(4 + MAX_VIRTUAL_FILES * 592)).to_vec() };
            GlobalUnlock(h);
            v
        };
        ReleaseStgMedium(&mut medium);
        let names = descriptor_names(&bytes);
        if names.is_empty() {
            return out;
        }
        let dir = std::env::temp_dir().join("rotae-dropped").join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
        ));
        if std::fs::create_dir_all(&dir).is_err() {
            return out;
        }
        let contents = format("FileContents") as u16;
        let mut total = 0u64;
        for (i, (name, folder)) in names.iter().enumerate() {
            if *folder {
                continue;
            }
            let f = FORMATETC { cfFormat: contents, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: i as i32, tymed: (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0) as u32 };
            let Ok(mut m) = data.GetData(&f) else { continue };
            let mut bytes: Vec<u8> = Vec::new();
            if m.tymed == TYMED_ISTREAM.0 as u32 {
                if let Some(stream) = (*m.u.pstm).as_ref() {
                    let mut buf = vec![0u8; 1 << 16];
                    loop {
                        let mut got = 0u32;
                        let hr = stream.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut got));
                        if hr.is_err() || got == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&buf[..got as usize]);
                        if total + bytes.len() as u64 > MAX_VIRTUAL_BYTES {
                            break;
                        }
                    }
                }
            } else if m.tymed == TYMED_HGLOBAL.0 as u32 {
                use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
                let g = m.u.hGlobal.0;
                let p = GlobalLock(g) as *const u8;
                if !p.is_null() {
                    bytes = std::slice::from_raw_parts(p, GlobalSize(g).min(MAX_VIRTUAL_BYTES as usize)).to_vec();
                }
                GlobalUnlock(g);
            }
            ReleaseStgMedium(&mut m);
            total += bytes.len() as u64;
            if total > MAX_VIRTUAL_BYTES {
                crate::log("drop target: virtual files are larger than 256 MB together; the rest was left out");
                break;
            }
            let path = crate::naming::unique(
                &dir,
                std::path::Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("file"),
                std::path::Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or(""),
            );
            if std::fs::write(&path, &bytes).is_ok() {
                out.push(path);
            }
        }
    }
    out
}

/// Folders of dropped virtual files left by an earlier run are removed when the program starts.
pub fn sweep_virtual() {
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("rotae-dropped"));
}

/// What the drag carries as file-system paths (empty for text, pictures).
fn paths_of(data: Option<&IDataObject>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(data) = data else { return out };
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        if let Ok(mut medium) = data.GetData(&fmt) {
            let hdrop = HDROP(medium.u.hGlobal.0 as _);
            let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None) as usize;
            for i in 0..n.min(MAX_FILES) {
                let len = DragQueryFileW(hdrop, i as u32, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i as u32, Some(&mut buf));
                out.push(OsString::from_wide(&buf[..len]).into());
            }
            ReleaseStgMedium(&mut medium);
            return out;
        }
        // Explorer can't build CF_HDROP when a path is longer than MAX_PATH; the shell item array has no such limit
        if let Ok(items) = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data) {
            for i in 0..items.GetCount().unwrap_or(0).min(MAX_FILES as u32) {
                let Ok(item) = items.GetItemAt(i) else { continue };
                let Ok(name) = item.GetDisplayName(SIGDN_FILESYSPATH) else { continue };
                out.push(OsString::from_wide(name.as_wide()).into());
                CoTaskMemFree(Some(name.0 as _));
            }
        }
        if out.is_empty() {
            out = virtual_files(data);
        }
    }
    out
}

fn inside(pt: &POINTL) -> (i32, i32) {
    (pt.x - LEFT.load(Ordering::Relaxed), pt.y - TOP.load(Ordering::Relaxed))
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let paths = paths_of(data.as_ref());
        let any = !paths.is_empty();
        crate::log(&format!("drop target: enter with {} path(s)", paths.len()));
        unsafe { *effect = if any { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        win::send(HookEvent::Ole(Ole::Enter(paths)));
        let (x, y) = inside(pt);
        win::send(HookEvent::Ole(Ole::Over(x, y)));
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { *effect = DROPEFFECT_COPY };
        let (x, y) = inside(pt);
        win::send(HookEvent::Ole(Ole::Over(x, y)));
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        win::send(HookEvent::Ole(Ole::Leave));
        Ok(())
    }

    fn Drop(&self, data: Ref<'_, IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        // nothing was done with the files here: the source must not move, copy or delete them
        unsafe { *effect = DROPEFFECT_NONE };
        let paths = paths_of(data.as_ref());
        let (x, y) = inside(pt);
        // the paths again, in case the first look was missed
        win::send(HookEvent::Ole(Ole::Enter(paths)));
        win::send(HookEvent::Ole(Ole::Drop(x, y)));
        Ok(())
    }
}

/// Makes this the drop target of the window and every window inside it. Must run on the thread that
/// runs the window (the main thread). Run it each time the wheel opens: the web view may have made
/// new windows, or taken its own target back.
pub fn register(top: HWND) {
    unsafe extern "system" fn each(h: HWND, _l: LPARAM) -> BOOL {
        put(h);
        true.into()
    }
    put(top);
    let _ = unsafe { EnumChildWindows(Some(top), Some(each), LPARAM(0)) };
}

fn put(h: HWND) {
    let t: IDropTarget = Target.into();
    unsafe {
        // not ours to revoke when it is not registered (the web view's own windows in its process)
        if RevokeDragDrop(h) != Err(DRAGDROP_E_INVALIDHWND.into()) {
            let _ = RegisterDragDrop(h, &t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::descriptor_names;

    fn block(entries: &[(&str, u32)]) -> Vec<u8> {
        let mut b = (entries.len() as u32).to_le_bytes().to_vec();
        for (name, attrs) in entries {
            let mut d = vec![0u8; 592];
            d[36..40].copy_from_slice(&attrs.to_le_bytes());
            for (i, u) in name.encode_utf16().take(259).enumerate() {
                d[72 + i * 2..74 + i * 2].copy_from_slice(&u.to_le_bytes());
            }
            b.extend(d);
        }
        b
    }

    #[test]
    fn names_are_read_and_cannot_climb_out_of_the_folder() {
        let n = descriptor_names(&block(&[("invoice.pdf", 0x80), ("..\\..\\evil.exe", 0x80), ("C:/x/y.txt", 0x80), ("sub", 0x10), ("a<b>.txt", 0)]));
        assert_eq!(n[0], ("invoice.pdf".to_string(), false));
        assert_eq!(n[1].0, "evil.exe");
        assert_eq!(n[2].0, "y.txt");
        assert!(n[3].1, "a folder is marked as one");
        assert_eq!(n[4].0, "a_b_.txt");
    }

    #[test]
    fn a_short_or_lying_block_never_panics() {
        assert!(descriptor_names(&[]).is_empty());
        assert!(descriptor_names(&[5, 0, 0, 0]).is_empty());
        let mut b = block(&[("x.txt", 0)]);
        b[0] = 0xff;
        assert_eq!(descriptor_names(&b).len(), 1, "a count larger than the data stops at the data");
        for cut in 0..b.len().min(700) {
            let _ = descriptor_names(&b[..cut]);
        }
    }
}
