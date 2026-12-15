//! Add-ons Rotae downloads on request (analysis tools, FFmpeg, AI models, Whisper): where they
//! come from, how they are checked (a known SHA-256, or the one FFmpeg's builders publish), where they are
//! kept, and the Settings › Add-ons commands. security.rs and the other engines only ask
//! `tool_path` / `tool_file` whether something is installed.

use super::security::curl;
use anyhow::{bail, Context, Result};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

// --- The table of add-ons ---------------------------------

/// tool id, address of its Windows build, exe name. Every address names one version, so nothing has to
/// be looked up: GitHub answers only 60 lookups an hour for a whole home or office.
pub const TOOLS: &[(&str, &str, &str)] = &[
    // FFmpeg is not shipped inside the app; this downloads release 9.1 of gyan.dev's Windows build
    // (GPL, "essentials", 119,467,219 bytes) from its permanent GitHub release on request
    ("ffmpeg", "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip", "ffmpeg.exe"),
    ("capa", "https://github.com/mandiant/capa/releases/download/v10.0.0/capa-v10.0.0-windows.zip", "capa.exe"),
    ("floss", "https://github.com/mandiant/flare-floss/releases/download/v3.2.0/floss-v3.2.0-windows.zip", "floss.exe"),
    ("upx", "https://github.com/upx/upx/releases/download/v5.3.1/upx-5.3.1-win64.zip", "upx.exe"),
    ("qpdf", "https://github.com/qpdf/qpdf/releases/download/v12.4.3/qpdf-12.4.3-msvc64.zip", "qpdf.exe"),
    ("yara", "https://github.com/VirusTotal/yara-x/releases/download/v1.25.0/yara-x-v1.25.0-x86_64-pc-windows-msvc.zip", "yr.exe"),
    ("whisper", "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip", "whisper-cli.exe"),
    ("upscale", "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip", "realesrgan-ncnn-vulkan.exe"),
    ("ai", "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip", "onnxruntime.dll"),
];

/// SHA-256 of whole downloads whose files aren't all in `PINNED`.
#[cfg(not(windows))]
const ARCHIVES: &[(&str, &str)] = &[
    ("capa", "96cb5115f495024a478b0e9f9f77f9027058155589235fbd4c50e7382055fcca"),
    ("floss", "c449366960b688769b6510662cd6db6a3bf9edada4e8a8878056becd324df52c"),
    ("yara", "d41f47bf8f22fd68c70ca4d72c1d26276a81b247b23afb48acc19944ac2a3cd8"),
    ("whisper", "7978ec026fa2da4c0618ef05cab45316406f93fe34aa51889a3c88e66711baa0"),
];
#[cfg(windows)]
const ARCHIVES: &[(&str, &str)] = &[
    ("capa", "8712991044321dbb2a5b0d60f7a5327a50c9c30a295e7ddb5c1088cb17fb59df"),
    ("floss", "c0c73bb99d043fedd8e913038b65d1591fd6308cd938d8a91df87b733b369af5"),
    ("upx", "9ff51d1646153b33e8c595b02a4f042fe76be6e7f0abcb752918373ac1f9af04"),
    ("qpdf", "ca71e0cf021ba87613d791ac4c5ce735c10b6e21aee3ed1dae40a87f48cb7e30"),
    ("yara", "9798c3bcb81652df005f00b9b72e92732c998e925a2973dbd2558ad6f5ccc0ea"),
    ("whisper", "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b"),
    ("ffmpeg", "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd"),
];

/// Files some tools need besides the program: (url, file name, smallest plausible size).
fn tool_extras(id: &str) -> &'static [(&'static str, &'static str, u64)] {
    match id {
        "whisper" => &[(WHISPER_MODEL, "ggml-base.bin", 10_000_000)],
        "ai" => &[
            ("https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx", "isnet-general-use.onnx", 10_000_000),
            // YuNet 2023 March, MIT licence, 232,589 bytes; OpenCV Zoo commit 48b10fa505aeb51fbd127fc60a5c660040e823b7
            (
                "https://media.githubusercontent.com/media/opencv/opencv_zoo/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_detection_yunet/face_detection_yunet_2023mar.onnx",
                "face_detection_yunet_2023mar.onnx",
                200_000,
            ),
            // PP-OCRv5 mobile text finder, Apache-2.0, 4,826,518 bytes; makers' ONNX file, PaddlePaddle/PP-OCRv5_mobile_det_onnx at e6f4fa85f00e168c862bc462aebca69eef9b3d3d
            (
                "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx",
                "ppocrv5_mobile_det.onnx",
                4_000_000,
            ),
            // PP-OCRv5 mobile Latin recogniser, Apache-2.0, 8,042,023 bytes; PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx at 89d3a50e2c27e2e7cceeab0e944c25c807d5db4f
            (
                "https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec_onnx/resolve/89d3a50e2c27e2e7cceeab0e944c25c807d5db4f/inference.onnx",
                "ppocrv5_latin_mobile_rec.onnx",
                7_000_000,
            ),
        ],
        _ => &[],
    }
}

/// Linux and Mac: add-ons that come from the system's own packages instead of a download.
#[cfg(not(windows))]
pub fn linux_hint(id: &str) -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        return Some(match id {
            "ffmpeg" => "brew install ffmpeg",
            "upx" => "brew install upx",
            "qpdf" => "brew install qpdf",
            "yara" => "brew install yara-x",
            "whisper" => "brew install whisper.cpp",
            "capa" => "pipx install flare-capa",
            "floss" => "pipx install flare-floss",
            _ => return None,
        });
    }
    Some(match id {
        "ffmpeg" => "sudo apt install ffmpeg",
        "upx" => "sudo apt install upx-ucl",
        "qpdf" => "sudo apt install qpdf",
        _ => return None,
    })
}

/// Linux builds of the add-ons that are downloaded, one named version each, as in `TOOLS`.
#[cfg(not(windows))]
fn linux_source(id: &str) -> Option<&'static str> {
    Some(match id {
        "capa" => "https://github.com/mandiant/capa/releases/download/v10.0.0/capa-v10.0.0-linux.zip",
        "floss" => "https://github.com/mandiant/flare-floss/releases/download/v3.2.0/floss-v3.2.0-linux.zip",
        "yara" => "https://github.com/VirusTotal/yara-x/releases/download/v1.25.0/yara-x-v1.25.0-x86_64-unknown-linux-gnu.tar.gz",
        // whisper.cpp publishes no Linux program; .github/workflows/whisper-linux.yml builds it
        "whisper" => "https://github.com/nhaajtt/rotae/releases/download/whisper-1.9.6/whisper-cli-linux-x64.tar.gz",
        "upscale" => "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-ubuntu.zip",
        "ai" => "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-linux-x64-1.22.0.tgz",
        _ => return None,
    })
}

/// The program (or library) file an add-on provides on this system.
fn exe_name(id: &str) -> Option<&'static str> {
    let win = TOOLS.iter().find(|t| t.0 == id)?.2;
    if cfg!(windows) {
        return Some(win);
    }
    Some(match id {
        "ai" => "libonnxruntime.so.1.22.0",
        _ => win.strip_suffix(".exe").unwrap_or(win),
    })
}

/// "X isn't installed" in the words that fit this system: on Windows the add-on download, on
/// Linux the command that installs it.
pub fn missing(id: &str, windows: &str) -> String {
    #[cfg(not(windows))]
    if let Some(hint) = linux_hint(id) {
        let name = match id {
            "ffmpeg" => "FFmpeg",
            "whisper" => "whisper.cpp",
            other => other,
        };
        return format!("{name} isn't installed: {hint}");
    }
    let _ = id;
    windows.to_string()
}

/// A file that came with a tool (model, library), once installed.
pub fn tool_file(id: &str, name: &str) -> Option<PathBuf> {
    Some(tools_dir().join(id).join(name)).filter(|p| p.is_file())
}

/// whisper.cpp model: multilingual "base" (≈150 MB) handles Vietnamese and English well enough.
const WHISPER_MODEL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin";

/// SHA-256 of the files from pinned downloads (anything else is refused and deleted).
#[cfg(not(windows))]
const PINNED: &[(&str, &str, &str)] = &[
    ("ai", "libonnxruntime.so.1.22.0", "3da6146e14e7b8aaec625dde11d6114c7457c87a5f93d744897da8781e35c673"),
    ("ai", "isnet-general-use.onnx", "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a"),
    ("ai", "face_detection_yunet_2023mar.onnx", "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4"),
    ("ai", "ppocrv5_mobile_det.onnx", "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d"),
    ("ai", "ppocrv5_latin_mobile_rec.onnx", "7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498"),
    ("upscale", "realesrgan-ncnn-vulkan", "22c2296a39b40cc43ac92615c827ab6d4b60b7142e8cee59f718e3f8e2cdbda9"),
    ("upscale", "realesrgan-x4plus.bin", "713ee713b0353afaa27976f0563a64a5043bd70b9bd8936c2e26e25ebcdbcddf"),
    ("upscale", "realesrgan-x4plus.param", "35330ececcea33b6c397a72548e788d5d53becee4734c50b7fada36e89f10a86"),
    ("whisper", "ggml-base.bin", "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
];

#[cfg(windows)]
const PINNED: &[(&str, &str, &str)] = &[
    ("ai", "onnxruntime.dll", "579b636403983254346a5c1d80bd28f1519cd1e284cd204f8d4ff41f8d711559"),
    ("ai", "isnet-general-use.onnx", "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a"),
    ("ai", "face_detection_yunet_2023mar.onnx", "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4"),
    ("ai", "ppocrv5_mobile_det.onnx", "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d"),
    ("ai", "ppocrv5_latin_mobile_rec.onnx", "7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498"),
    ("upscale", "realesrgan-ncnn-vulkan.exe", "07e49f7cbb4ede01ae4dd4c399d3a7e5846e3d2085c3128eff881e55cb7b1a0c"),
    ("upscale", "realesrgan-x4plus.bin", "713ee713b0353afaa27976f0563a64a5043bd70b9bd8936c2e26e25ebcdbcddf"),
    ("upscale", "realesrgan-x4plus.param", "35330ececcea33b6c397a72548e788d5d53becee4734c50b7fada36e89f10a86"),
    ("whisper", "ggml-base.bin", "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
];

pub fn whisper_model() -> Option<PathBuf> {
    tool_file("whisper", "ggml-base.bin")
}

pub fn tools_dir() -> PathBuf {
    crate::platform::data_dir().join("tools")
}

/// Path of an installed tool: our tools folder first, then PATH.
pub fn tool_path(id: &str) -> Option<PathBuf> {
    // the library is published for Windows and Linux here; one of those left in the folder cannot run on a Mac
    if cfg!(target_os = "macos") && id == "ai" {
        return None;
    }
    let exe = exe_name(id)?;
    let dir = tools_dir().join(id);
    if let Some(p) = find_file(&dir, exe, 3) {
        return Some(p);
    }
    // a DLL found on PATH (Windows ships an older onnxruntime.dll) would be loaded into the app itself
    if id == "ai" {
        return None;
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(exe)).find(|p| p.is_file()))
}

fn find_file(dir: &Path, file: &str, depth: u32) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() && depth > 0 {
            if let Some(f) = find_file(&p, file, depth - 1) {
                return Some(f);
            }
        } else if e.file_name().to_string_lossy().eq_ignore_ascii_case(file) {
            return Some(p);
        }
    }
    None
}

/// Downloads a tool from its makers' release into the tools folder.
pub fn install_tool(id: &str) -> Result<PathBuf> {
    // a second click while the first download runs would delete its files
    static BUSY: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if busy.iter().any(|b| b == id) {
            bail!("already downloading");
        }
        busy.push(id.to_string());
    }
    let r = install_tool_once(id);
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|b| b != id);
    r
}

fn install_tool_once(id: &str) -> Result<PathBuf> {
    #[allow(unused_variables)]
    let (_, url, _) = *TOOLS.iter().find(|t| t.0 == id).context("unknown tool")?;
    #[cfg(not(windows))]
    if let Some(hint) = linux_hint(id) {
        bail!("{}", missing(id, hint));
    }
    #[cfg(target_os = "macos")]
    if id == "ai" {
        bail!("Rotae for Mac does not have this add-on: it uses what macOS brings for faces and backgrounds");
    }
    #[cfg(not(windows))]
    let url = linux_source(id).context("unknown tool")?;
    // build the new copy next to the old one; a failed or tampered download leaves the working one alone
    let dir = tools_dir().join(id);
    let new = tools_dir().join(format!("{id}.new"));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new)?;
    let r = (|| -> Result<()> {
        let zip = new.join("download.zip");
        let digest = ARCHIVES.iter().find(|a| a.0 == id).map(|a| a.1.to_string());
        download(url, &zip, 1000)?;
        if let Some(want) = &digest {
            if &super::files::sha256(&zip)? != want {
                bail!("the download didn't match its published checksum, so it wasn't installed");
            }
        }
        super::files::untar(&zip, &new)?;
        let _ = std::fs::remove_file(&zip);
        for (url, name, min) in tool_extras(id) {
            download(url, &new.join(name), *min)?;
        }
        for (_, name, sum) in PINNED.iter().filter(|p| p.0 == id) {
            let f = find_file(&new, name, 4).with_context(|| format!("the download is missing {name}"))?;
            if super::files::sha256(&f)? != *sum {
                bail!("{name} didn't match its known checksum, so it wasn't installed");
            }
        }
        // zips don't keep the executable bit
        #[cfg(not(windows))]
        if let Some(exe) = exe_name(id).and_then(|n| find_file(&new, n, 4)) {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    // swap: the old copy moves aside first (fails cleanly while it is running), comes back if
    // the new one can't move in, and is deleted only once the new one is in place
    let old = tools_dir().join(format!("{id}.old"));
    let _ = std::fs::remove_dir_all(&old);
    let had_old = dir.exists();
    if had_old {
        if let Err(e) = std::fs::rename(&dir, &old) {
            let _ = std::fs::remove_dir_all(&new);
            return Err(anyhow::Error::from(e).context("the old version is still in use; close what is using it and try again"));
        }
    }
    if let Err(e) = std::fs::rename(&new, &dir) {
        if had_old {
            let _ = std::fs::rename(&old, &dir);
        }
        let _ = std::fs::remove_dir_all(&new);
        return Err(anyhow::Error::from(e).context("couldn't put the new version in place"));
    }
    let _ = std::fs::remove_dir_all(&old);
    tool_path(id).context("the download didn't contain the program")
}

/// The largest add-on (FFmpeg, the AI runtime) is a few hundred MB; anything far bigger is not
/// what was asked for and must not fill the disk.
const MAX_DOWNLOAD: &str = "2147483648";

/// Set while `install_all` runs in a terminal: downloads say how far they are.
static SHOW: AtomicBool = AtomicBool::new(false);

fn download(url: &str, to: &Path, min_size: u64) -> Result<()> {
    let mut child = super::tools::quiet(&curl())
        .args(["-sfL", "--proto", "=https", "--proto-redir", "=https", "--retry", "2", "--max-time", "1800", "--max-filesize", MAX_DOWNLOAD, "-o"])
        .arg(to)
        .arg(url)
        .spawn()?;
    super::tools::adopt(child.id());
    let name = url.rsplit('/').next().unwrap_or(url);
    let ok = loop {
        if !SHOW.load(Ordering::Relaxed) {
            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let mb = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0) >> 20;
        print!("\r      {name}  {mb} MB ");
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    .success();
    if !ok || std::fs::metadata(to).map(|m| m.len()).unwrap_or(0) < min_size {
        let _ = std::fs::remove_file(to);
        bail!("download failed: {name}");
    }
    Ok(())
}

/// Whether an add-on is there with every file it needs.
fn complete(id: &str) -> bool {
    tool_path(id).is_some() && tool_extras(id).iter().all(|(_, n, _)| tool_file(id, n).is_some())
}

/// What an add-on is for, in the list `install_all` prints.
fn purpose(id: &str) -> &'static str {
    match id {
        "ffmpeg" => "FFmpeg: video and sound",
        "capa" => "capa: what a program can do",
        "floss" => "FLOSS: hidden text in programs",
        "upx" => "UPX: packed programs",
        "qpdf" => "qpdf: PDF passwords",
        "yara" => "YARA-X: malware rules",
        "whisper" => "whisper.cpp and its model: speech to text",
        "upscale" => "Real-ESRGAN and its model: photos four times larger",
        "ai" => "ONNX Runtime and two models: remove backgrounds, find faces",
        _ => "",
    }
}

/// `rotae --install-addons`, which the install command runs: every add-on that isn't here yet, one
/// after the other. One that fails doesn't stop the rest; `false` when any did.
pub fn install_all() -> bool {
    SHOW.store(std::io::stdout().is_terminal(), Ordering::Relaxed);
    // over the line that says how far the download is, where there is one
    let back = if SHOW.load(Ordering::Relaxed) { "\r" } else { "" };
    let mut whole = true;
    for (n, (id, ..)) in TOOLS.iter().enumerate() {
        println!("[{}/{}] {}", n + 1, TOOLS.len(), purpose(id));
        if complete(id) {
            println!("      already here");
            continue;
        }
        #[cfg(not(windows))]
        if let Some(hint) = linux_hint(id) {
            println!("      comes from your system: {hint}");
            continue;
        }
        match install_tool(id) {
            Ok(_) => println!("{back}      installed, checksum right{:30}", ""),
            Err(e) => {
                whole = false;
                println!("{back}      not installed: {e:#}{:30}", "");
            }
        }
    }
    SHOW.store(false, Ordering::Relaxed);
    whole
}

#[derive(serde::Serialize)]
pub struct ToolInfo {
    id: &'static str,
    installed: bool,
    /// how to install it instead of a download (Linux distribution packages)
    hint: Option<&'static str>,
}

#[tauri::command]
pub async fn tools_status() -> Vec<ToolInfo> {
    TOOLS
        .iter()
        .map(|t| {
            #[cfg(not(windows))]
            let hint = linux_hint(t.0);
            #[cfg(windows)]
            let hint = None;
            // Linux whisper: the program is the user's, the model is ours; once the program is
            // there, the model is a normal download
            #[cfg(not(windows))]
            let hint = hint.filter(|_| !(t.0 == "whisper" && tool_path("whisper").is_some()));
            ToolInfo { id: t.0, installed: complete(t.0), hint }
        })
        .collect()
}

#[tauri::command]
pub async fn tools_install(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || install_tool(&id).map(|_| ()).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_download_follows_a_moving_address() {
        for (id, url, _) in TOOLS {
            assert!(!url.contains("/latest/") && !url.contains("latest"), "{id} points at a moving address: {url}");
        }
    }

    #[test]
    fn every_download_has_a_checksum() {
        for (id, url, _) in TOOLS {
            assert!(url.starts_with("https://"), "{id}");
            assert!(!purpose(id).is_empty(), "{id}");
            #[cfg(not(windows))]
            if linux_source(id).is_none() {
                continue;
            }
            assert!(ARCHIVES.iter().any(|a| a.0 == *id) || PINNED.iter().any(|p| p.0 == *id), "{id}: {url}");
        }
    }

    /// 1.4.1 unpacked FFmpeg's "latest" build in a folder named after its version; that copy keeps working
    /// after the update (it is found by file name), and nothing is deleted until a new install replaces it.
    #[test]
    fn add_ons_installed_by_1_4_1_are_still_found() {
        let d = crate::testdir::TestDir::new("addons");
        let bin = d.join("ffmpeg").join("ffmpeg-8.0-essentials_build").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ffmpeg.exe"), b"old build").unwrap();
        std::fs::create_dir_all(d.join("whisper")).unwrap();
        std::fs::write(d.join("whisper").join("ggml-base.bin"), b"model").unwrap();
        assert_eq!(find_file(&d.join("ffmpeg"), "ffmpeg.exe", 3), Some(bin.join("ffmpeg.exe")));
        assert!(d.join("whisper").join("ggml-base.bin").is_file());
    }
}
