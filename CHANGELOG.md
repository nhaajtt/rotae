# Changelog

## 1.4.1

- The add-ons (UPX, qpdf, YARA-X, capa, FLOSS) no longer fail with "no download for this system found". Rotae used to look up each one's newest version on GitHub, which answers only 60 lookups an hour for a whole home; now it knows the exact version and checksum of each.
- The install command for Windows and Linux doesn't use those lookups any more either.

## 1.4.0

- A new look for the whole app on Windows and Linux (the Mac app keeps its own). The wheel is real glass now: it bends what is on your screen behind it, and the file
  you drag stands in the middle as its own picture.
- The main window hangs on a wheel of the same glass, in front of the picture you are working on or your own desktop.
- Files are shown as their own thumbnails everywhere: activity, shelf, renaming, the progress card, PDF pages.
- The progress card is a ring around your file. Drag the finished picture from it straight into another app.
- The first start lets you try the wheel on a practice file before you use your own.
- Recipes are put together by clicking the steps; the Wheel page shows the wheel itself, and you click an action to move it.
- "Reduce transparency" swaps the glass for a plain wheel. The colour choice in the tray is gone.
- New installs start in English; Vietnamese is one click away in Settings.
- The wheel's outer ring always fits on the screen, also when you let it open at the very edge.
- PDFs show their first page as their picture.
- Fixed: making a 10-bit video (an iPhone's HDR videos) fit a size no longer fails.

## 1.3.1

- Linux: the install command now also brings speech to text, capa, FLOSS and YARA-X, so every add-on is there
  after one command.
- YAML files convert with their values as written: a postcode like `02134` stays text, a block merged with `<<` is
  merged, and a number too long for JSON no longer stops the conversion.
- Fixed: the window stayed empty for some seconds the first time it opened.
- Every library is up to date; this closes the reports against serde_json, cookie and curve25519-dalek.

## 1.3.0

- One command installs everything: the app, an icon on the desktop, the command `rotae` in new terminals, and every
  add-on (FFmpeg, speech to text, background removal, 4x enlargement, PDF passwords, program analysis), each checked.
  `rotae --install-addons` does the last part on its own. Uninstalling takes the add-ons and the PATH entry away again.
- Fixed: the YARA-X add-on downloaded a developers' package for ARM instead of the program.
- Fixed: the speech-to-text add-on could not be downloaded, because whisper.cpp's newest release has no Windows build.
- New app icon: a purple periodic-table tile, "Ro".

## 1.2.1

### Safer
- Undo only moves files a job made to the Recycle Bin; an editor window can only save its edits.
- Quick Look reads only the files it was opened on.
- Help links open only the exact pages they are meant for.
- FFmpeg reads local files only (a crafted playlist can't make it fetch URLs).
- Linux and macOS: Rotae's scratch folder is private to the user instead of a shared one in /tmp.
- Comparing two files in VS Code skips names with quotes (Linux), add-on downloads are capped at 2 GB.

### Fixed
- A recipe with a custom command no longer deletes files that only appeared in the folder meanwhile.
- An unreadable Activity list or findings file is kept as `*.broken.json` instead of being replaced.
- Watched folders never process Rotae's own results again after a long time running.
- CSV: a quote inside a value (`12" pipe`) no longer swallows the rest of the row.
- Redaction covers the last partly covered pixel column and row.
- Quick Look shows details for camera RAW, HEIC and other non-text files instead of garbage text.
- Pasting into a text box in the hub no longer also pastes files.
- An update offer hidden by a job's card comes back when the card goes.
- Failures that happen while the hub is hidden keep the Activity badge lit.
- Vietnamese: the actions search box and a few tooltips that stayed in English are translated.
- A desktop without a tray no longer stops Rotae from starting.

### Accessibility
- Screen readers get the current hub view, the action list as a list box, named icon buttons and
  announced errors.

### For developers
- `npm run check` runs every check; front-end unit and UI tests, ESLint and `cargo fmt --check` in CI.
- `ROTAE_DATA_DIR` runs a separate development copy.

## 1.2.0
- Rotae for Mac (Apple silicon, macOS 14+).

## 1.1.1
- Clearer help when Ubuntu blocks the pentest sandbox; text to PDF fixes on Linux.

## 1.1.0
- Linux version and Pentest user mode.

## 1.0.0
- First release (Windows).
