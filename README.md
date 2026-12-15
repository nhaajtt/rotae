<div align="center">

<img src="docs/media/logo.png" width="96" alt="" />

# Rotae

**Shift + drag any file. Pick what to do with it. Done.**

A glass wheel opens around the file you are dragging, with the actions that make sense for that
kind of file: convert, compress, crop, sign, transcribe, check, share. Everything runs on your PC.

*Rotae* is Latin for wheels.

[**Download for Windows**](https://github.com/nhaajtt/rotae/releases/latest) ·
[**Install on Mac**](#mac) ·
[Website](https://rotae.nhaajt.com) ·
[Watch the 40-second film](docs/media/intro.mp4) ·
[9:16 version](docs/media/vertical.mp4)

<img src="docs/media/demo.gif" width="760" alt="Dragging a photo with Shift held opens a glass wheel; dropping it on Remove BG cuts the camera out" />

</div>

---

## How it works

1. Start dragging a file in File Explorer or on the desktop.
2. Hold **Shift**. The wheel opens around the file.
3. Drop it on an action. The result is saved next to the original, which is never changed.

Prefer the keyboard? While the wheel is open, press **1–8** to pick a wedge, **Esc** to cancel.
Everything else is one search away under **More**.

## Screenshots

| Every action, searchable | Settings and add-ons |
|---|---|
| <img src="docs/media/screens/actions.jpg" alt="The Rotae window with every action for a photo" /> | <img src="docs/media/screens/settings.jpg" alt="Settings with language, quick look and add-ons" /> |
| **First launch** | **Editors** (crop, background, redact, trim, PDF pages, signature) |
| <img src="docs/media/screens/welcome.jpg" alt="The first start: a practice file and the open glass wheel" /> | <img src="docs/media/screens/editor.jpg" alt="Crop editor with aspect presets" /> |

## What it can do

| Files | Actions |
|---|---|
| **Images** (PNG, JPG, WebP, AVIF, HEIC, RAW…) | Convert, compress, resize, rotate, crop, add a background, redact, remove metadata, copy text (OCR), read QR codes, app icons and favicons, colour palette, watermark, trace to SVG, contact sheet, slideshow video, remove background*, blur faces*, upscale 2×/4×* |
| **Video** | Convert (MP4, MOV, WebM, MKV, GIF…), compress, **fit to a size limit** (8/10/25/50 MB), resize, trim, merge, extract audio, mute, speed, flip, rotate, frames, thumbnail, fix sound, subtitles from speech* |
| **Audio** | Convert, compress, fit to size, trim, merge, speed, denoise, normalise loudness, transcribe* |
| **PDF** | To images, compress* (repacks; text stays text), split, merge, rearrange/rotate/delete pages, sign, page numbers, watermark, text (with OCR for scans), extract images, cover words in a text PDF (the covered letters and their font outlines are removed from the file and the line is laid out anew from what stays visible; which words stand on a line still shows that the covered text fitted there, on full lines and more so on many of them with the same name, and a table column made to fit its longest word does too; "cover whole lines" closes the first; a page whose covered letters use an embedded font other than TrueType (Type 1, CFF, Type 3) becomes a picture), password protect/unlock* |
| **Documents** | Word/Excel/PowerPoint to PDF, Markdown to Word (uses Microsoft Office or LibreOffice if installed) |
| **Text & data** | To PDF/HTML, JSON ⇄ YAML ⇄ TOML, XML → JSON, CSV ⇄ JSON, pretty/minify, compare two files, QR code, Base64 |
| **Programs** (.exe, .dll) | Open in x64dbg/IDA/Ghidra/Binary Ninja/DIE…, PE report with imphash and section entropy, signature check, strings, capa*, FLOSS*, UPX unpack*, Windows Sandbox |
| **Any file** | Real type check (catches `invoice.pdf.exe`), hashes, VirusTotal lookup by hash, encrypt (age), shred (overwrites in place: copies kept by an SSD, a sync service or a backup are out of its reach), who is using it, copy path as WSL/URL/Markdown, zip, send to a phone over Wi-Fi, upload to your Cloudflare R2 |

\* Add-ons, downloaded from their official releases and checked: the install command brings them all; after the .exe alone, get them in Settings › Add-ons.

### Also

- **Learns your habits.** Actions you use climb onto the wheel; the rest stay under More.
- **Recipes.** Chain actions (e.g. *Resize 50% → JPG → Remove metadata*) and use them like any other action.
- **Watched folders.** New files in a folder (Downloads, Screenshots…) get a recipe automatically.
- **Your own commands.** Run any command line on the file, with `{file}`, `{stem}`, `{ext}` filled in.
- **Shelf.** Collect files from different folders, drag them all out together.
- **Quick look.** <kbd>Ctrl</kbd>+<kbd>Space</kbd> in Explorer previews images, video, PDFs and text.
- **No dragging.** <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Space</kbd> in Explorer opens a searchable list of every action for the selected files.
- **Undo** from the notification, **drag the result** straight into a chat or email.
- **Right-click menu** entry, batch rename, paste files or screenshots with <kbd>Ctrl</kbd>+<kbd>V</kbd>.
- English and Vietnamese, light and dark.

## Privacy

Rotae works offline. Nothing is uploaded unless you choose an action that says so:

| Reaches the internet | When |
|---|---|
| GitHub / Hugging Face | Only by the install command, or when you press *Download* on an add-on |
| VirusTotal | *VirusTotal* sends the file's SHA-256, never the file |
| Your Cloudflare R2 bucket | *Upload link* |
| Devices on your Wi-Fi | *To phone* serves one file at a secret link for 10 minutes, on your local network only |

API keys are encrypted with Windows DPAPI, readable only by your Windows account.

## Install

```powershell
irm https://rotae.nhaajt.com/install.ps1 | iex
```

Paste it into PowerShell (5.1 or 7). That one command installs the app with everything its actions use (FFmpeg, speech to text, background removal and the
other add-ons, about 730 MB the first time, each checked before it is used), puts an icon on the desktop and the command
`rotae` on your PATH. Run it again to update.

No admin rights needed. The app on its own is in [Releases](https://github.com/nhaajtt/rotae/releases/latest), for machines
that can't run the command; opened from a browser, Windows asks about it first, because it has no paid signing certificate.

Requires Windows 10 or 11 (64-bit).

### Mac

Paste this into Terminal:

```sh
curl -fsSL https://rotae.nhaajt.com/install.sh | sh
```

It downloads `Rotae-mac-arm64.zip` from the latest release, checks its SHA-256 and code signature,
puts `Rotae.app` in `/Applications` (or `~/Applications`) and adds the `rotae` command in
`~/.local/bin`. Run it again to update; `curl -fsSL https://rotae.nhaajt.com/install.sh | sh -s -- --uninstall`
removes it. No "unidentified developer" prompt: macOS only checks apps that a browser downloaded.

Requires macOS 14 or later on Apple silicon. Rotae lives in the menu bar; in Finder, press on a
file, hold Shift and drag onto the wheel. The Mac version is native (Swift, with the same Rust
engine as Windows and Linux) and adds on-device AI (summaries, translation, hiding private
details), accounting and document tools, and receiving files from a phone. It does not have Clean (the window that
lists what a file gives away, covers areas and checks the copy); "Remove info" there takes out metadata only. Its
source is in `mac/`.

### Linux

```sh
curl -fsSL https://rotae.nhaajt.com/install.sh | sh
```

Picks the package that fits (`.deb` for Ubuntu, Debian and Kali, `.rpm` for Fedora, AppImage
anywhere else), checks its SHA-256 against the one GitHub publishes, and installs it with every
add-on (about 490 MB the first time). Run it again to update. Packages are
also on [Releases](https://github.com/nhaajtt/rotae/releases/latest). x86-64, X11 or Wayland.

- **Drag a file to the glowing strip** at the right edge of the screen: it opens into the wheel.
  The edge can be changed in Settings.
- **On X11**, holding Shift while dragging opens the wheel right where you are, as on Windows.
- Right-click entry for Files (Nautilus), Dolphin, Nemo and Thunar, in Settings › File manager.
- Video and audio use the system FFmpeg, text recognition uses Tesseract; the `.deb` brings them along.

#### Pentest user mode

Settings › Pentest user mode adds an **Analyze** wedge with the security tools installed on the
computer (Kali has most of them; `install.sh --pentest` adds the rest on apt systems):

| Group | Tools |
|---|---|
| File forensics | ExifTool, ClamAV, binwalk, foremost, ssdeep, rabin2/radare2, readelf, capa, FLOSS, olevba, pdfid, pdf-parser, apktool, jadx |
| Captures | capinfos, tshark (protocols, conversations, HTTP, cleartext logins, exported files), hcxtools |
| CTF | Magic decode (base64/32, hex, binary, URL, gzip/zlib, ROT13, JWT, flag finder), hashid, John, zsteg, steghide, pngcheck |
| Recon | nmap (quick, all ports, vuln scripts), subfinder, dnsx, httpx, nuclei, sslscan, engagement report |

- For authorized testing only: turning it on asks you to confirm that, and the more intrusive tools ask again.
- Every tool runs in a **bubblewrap sandbox** that sees only the dropped file and an output folder, with no network.
- **Recon** works on an engagement folder holding a `scope.txt` (hosts, `*.domains`, networks, `!exclusions`).
  Targets outside it are refused, one run covers at most a /24, and results from nmap, httpx, nuclei and
  subfinder are collected into `findings.json` and an engagement report (Markdown and HTML).
- Add your own tools as TOML files in `~/.local/share/rotae/tools.d/` (same format as
  [`src-tauri/tools/pentest.toml`](src-tauri/tools/pentest.toml)).

## Build from source

Requirements: [Rust](https://rustup.rs) (stable, MSVC), [Node.js](https://nodejs.org) 20+, Visual Studio Build Tools (C++).

```powershell
git clone https://github.com/nhaajtt/rotae
cd rotae
npm install
./scripts/fetch-pdfium.ps1      # puts pdfium.dll in src-tauri/resources/bin
npm run tauri dev               # run
npm run tauri build             # installer in src-tauri/target/release/bundle/nsis
```

### Checks and tests

`npm run check` runs everything CI runs: ESLint, the front-end unit tests, the web build, the UI
flow tests, then `cargo fmt --check`, Clippy and the engine tests (`npm run check -- --fast` skips the
Rust part). One at a time:

```sh
npm run lint          # ESLint (correctness rules)
npm test              # tests/unit: wheel menus, error help, translations (golden files)
npm run test:update   # rewrite the golden files after an intended change, then review the diff
npm run test:ui       # tests/ui: every window in headless Chrome with a fake backend
cd src-tauri && cargo test --lib   # engine tests; need ffmpeg on PATH
```

The UI tests find Chrome or Edge by themselves; set `CHROME=/path/to/chrome` to pick one.

### A second copy next to the installed one

Set `ROTAE_DATA_DIR` to an empty folder to run a development copy that keeps its settings,
history, logs, add-ons and web storage there, leaves the installed Rotae's data alone and doesn't
hand over to it:

```powershell
$env:ROTAE_DATA_DIR = "$env:TEMP\rotae-dev"; npm run tauri dev
```

On Linux (Debian, Ubuntu, Kali):

```sh
sudo apt install build-essential curl libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev   libxdo-dev libssl-dev libarchive-tools ffmpeg tesseract-ocr bubblewrap
npm install
sh scripts/fetch-pdfium.sh      # puts libpdfium.so in src-tauri/resources/bin
npm run tauri build -- --bundles deb,rpm,appimage
```

## Project layout

```
src/                 web UI: wheel (overlay), hub, toast, shelf, preview, editors
src-tauri/src/
  win.rs             mouse + keyboard hooks (Shift-drag, number keys, Ctrl+Space, Ctrl+Shift+Space)
  explorer.rs        reads the files being dragged from Explorer (COM)
  windows.rs         windows: wheel, hub, toast, shelf, preview, editors
  jobs.rs            job queue
  engines/           image, media (FFmpeg), pdf, office, text, files, security, ai, dev
  engines/addons.rs  add-ons downloaded on request (FFmpeg, analysis tools, AI models), checked by hash
  watch.rs           watched folders
  platform.rs        Linux and Windows differences (folders, autostart, display set-up)
  x11drag.rs         Linux: Shift while dragging opens the wheel (X11)
  engines/pentest.rs Pentest user mode: tool manifest, bubblewrap sandbox
  engines/recon.rs   engagement scope, findings, report
  share.rs           Wi-Fi sharing, R2 upload
tests/unit/          front-end unit tests and their golden files
tests/ui/            window flow tests (headless Chrome, fake Tauri backend in mock-tauri.js)
scripts/check.mjs    npm run check
mac/                 the Mac app (Swift Package, no Xcode project needed)
  Sources/Rotae/     menu bar app: wheel, hub, editors, jobs, phone inbox
  Sources/SDCore/    menus and actions shared by the app and the rotae command
  Sources/sd-native/ Apple frameworks for the engine: images, OCR, PDF, on-device AI
  engine/            the Rust engine for the Mac, built from src-tauri/src/engines plus Mac-only parts
  scripts/           build-app.sh, sign.sh, dmg.sh
```

To build the Mac app: Rust, Xcode 26 or later (Command Line Tools are enough for a plain build), then
`mac/scripts/fetch-pdfium.sh && mac/scripts/build-app.sh`; the app lands in `mac/build/Rotae.app`.

Built with [Tauri 2](https://tauri.app), Rust and plain JavaScript.

## License

[MIT](LICENSE). Third-party components and add-ons keep their own licenses: see [THIRD-PARTY.md](THIRD-PARTY.md).

---

<details>
<summary><b>Tiếng Việt</b></summary>

**Rotae**: bắt đầu kéo một file trong File Explorer, nhấn giữ **Shift**, một vòng tròn kính hiện quanh file
với các thao tác hợp với loại file đó (chuyển định dạng, nén, cắt, ký PDF, tạo phụ đề, kiểm tra file giả đuôi, gửi sang điện thoại…).
Thả vào ô nào là làm việc đó, file mới nằm cạnh file gốc. Mọi thứ chạy trên máy, không tải file lên đâu cả trừ khi bạn chọn.

Tải bản cài ở mục [Releases](https://github.com/nhaajtt/rotae/releases/latest). Nếu Windows cảnh báo, chọn **More info → Run anyway**.
Giao diện có tiếng Việt (Cài đặt › Ngôn ngữ).

</details>
