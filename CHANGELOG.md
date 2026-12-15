# Changelog

## Unreleased

- Covering words in a PDF, checked on pages made by Chrome and LibreOffice with 40 names each: a covered cell of a table is covered over its column as the other rows show it, so a name as wide as the other entries and one of another width give the same copy; the gap before a cover uses the space of the font only when a space of that font stays on the page (a cut font lists only the letters it was made with); table borders that the rows above and below share stay where they are, other lines and boxes follow the cover; a drawing under a box that holds letters is no longer dropped; a cut font gets a fixed name tag instead of the "ABCDEF+" of its maker, which can be made from its letters; LibreOffice's rounding (a twentieth of a point at line ends, a few thousandths of an em between letters) no longer changes the copy.
- Covering words in a text PDF lays each touched line out anew from what stays visible and the page alone: every cover is three ems of the line long, the words behind it follow with a space of the font, and the line starts where the page says (left, right, centred, or both ends). A line or column for which none of this fits is covered whole, and the result says how many and why. Fonts that a covered letter used are cut down to the letters the document still shows; a font kind that cannot be cut makes the pages that use it pictures. Which words stand on a line shows that the covered text fitted there: on full lines, and more so on many of them with the same name, this bounds its length. A table column made to fit its longest word does too. "Cover whole lines" closes the first. Tested by redacting the same page with each of 600 words in 30 surroundings and comparing the copies byte for byte.
- The Clean window lists the areas it found (faces, text, codes) and the ones you added, each with a name that says what it looks like. You can move, resize (Alt with the arrow keys, or the corner), remove and add areas from the keyboard or the mouse, and the list is there to jump to any area when there are many. After the scan the window says what it found and asks you to look through the whole picture yourself, because it can miss things and can box things that are not private.
- Word: when a tracked change deletes a paragraph break, the clean copy now joins the two paragraphs, as accepting the change does. Checked against LibreOffice's own accept on 20 documents with tracked changes: 19 give the same text and the same number of paragraphs (before: 16).
- A number in a picture that passes the card checksum and has a word like "part", "order", "serial" or "mã hàng" in front of it (and no word that names a card) is shown as "Looks like a payment card number" instead of stating it is one.
- Clean reads the text in a picture (PNG, JPEG, WebP) with two small models of the AI add-on (PP-OCRv5, Apache-2.0, 12.9 MB together; the add-on is downloaded again to get them) and a second reader for Vietnamese that is part of the program (8 MB) and offers a cover box on every card number, IBAN, e-mail, phone number, Vietnamese ID number and key it finds. A number read with a wrong letter (O for 0, I for 1) is still found and is called "looks like". After saving, the copy is read again and the number of private items still readable is shown. The window says what was read and that reading can miss text; it does not say the picture is safe. Texts that were read are not stored or logged. Measured on 140 generated pictures (7 typefaces, none are photographs): 0.05 wrong characters in 100 in English and 4.96 in 100 in Vietnamese (the first reader alone: 0.07 and 16.2).
- Clean also finds numbers and passwords that a word next to them names ("Phone", "SSN", "CCCD", "Số tài khoản", "Mật khẩu wifi"), also when the tone marks are missing or one letter of the word is wrong, and searches both readings of every line. Measured on 1,200 generated pictures (600 with one invented private item in a natural English or Vietnamese sentence, 600 harmless look-alikes such as order numbers, dates, ISBN, hashes and part numbers): the item was covered in 300 of 300 English and 292 of 300 Vietnamese pictures; 23 of the 300 harmless English pictures were wrongly flagged (a 16-digit part number that passes the card checksum) and none of the Vietnamese ones. Names and addresses written in words are not found.
- The wheel no longer sticks. Rotae now learns what you drag from the drag itself (the wheel's window is a drop target), instead of asking Explorer afterwards, and the wheel closes by itself, whatever happens: when you let go, press Escape, leave it for a while, when no file is being dragged, after 45 seconds at most, or when the system says the button is up even though the mouse hook did not hear it. Number keys 1-8 are given back to the other programs the moment the wheel closes. The mouse hook is checked every second and installed again if Windows silently dropped it.
- A drop on the wheel never moves, copies or deletes the dragged files by itself.
- "Only Explorer" in the tray now really decides: switch it off and a Shift + drag of files from any program opens the wheel.
- Translate and Summarize are removed: they sent your text to a cloud service, which does not fit "everything runs on your PC". The saved Claude API key is deleted from the settings file (and from the desktop keyring on Linux) the first time this version starts; folder watches that ran them are dropped. Local translation is planned.
- Unpacking an archive is stopped, and what it wrote removed, when it would grow past 200 times its own size (between 1 and 64 GB) or hold more than 200,000 files.
- FFmpeg comes from a fixed release (9.1) with its SHA-256 written in the program, like the other add-ons, instead of "the latest build" with a checksum from the same place.
- Ctrl+Space (Quick look) is taken only when the file list itself has the keyboard in Explorer or on the desktop; in the rename box, the address bar, the search box or any dialog the key goes through to the program.
- Ctrl+Shift+Space in File Explorer opens the list of everything Rotae can do with the selected files, searchable, with no dragging. Every action in it can be reached with the keyboard and has a name a screen reader reads.
- The wheel is tidier: Hash and Copy path became one Copy wedge; for video, Compress, Resize and Fit size became one Make smaller wedge; Real type and Signature became one Check wedge. Flip, Base64, Colours, Contact sheet, To SVG and Strings only appear under More. What you pinned, hid and used in 1.4.1 moves to the merged wedges by itself; your recipes and commands are untouched.
- Compress for PDF now repacks the file (object streams, best compression, unused parts dropped) instead of redrawing every page as a picture: text stays text and the file is never larger. Pictures inside are not shrunk; that is not done yet. It needs the qpdf add-on.
- Shred says what it can and cannot do: on an SSD, in a synced folder (OneDrive, Dropbox) or with backups, other copies of the file may remain.
- Screens with different sizes and scales side by side: the wheel opens on the screen the pointer is on (a pointer in the gap between screens counts as the nearest one) and never hangs over onto a screen with another scale. When the picture of the screen behind the wheel comes back black (protected video, HDR), the wheel uses plain glass.
- Checks: cargo deny (licences, sources, advisories) runs in CI, front-end packages are pinned to exact versions, and a new workflow adds a software bill of materials and a build provenance statement to a release (written, not run yet).

- Clean is a new kind of wedge: it shows what a file gives away and writes a clean copy, then reads the copy again and keeps it only if none of what you asked to remove is still in it. Pictures (JPEG, PNG, WebP): position, camera, owner, times, software, previews, extended information, captions and data hidden after the picture, removed without re-encoding, so the pixels stay exactly the same (only the turning of the picture is kept). PDF: author and program, extended information, attachments, scripts, comments and markup, page previews and earlier saves kept inside the file. Word, Excel and PowerPoint: author, company, editing time, previews, custom properties, comments, tracked changes (accepted) and hidden sheets (deleted, so formulas that used them show errors). Sound and video: every tag, cover picture and chapter, streams copied without re-encoding. Content Credentials (C2PA) are shown and kept unless you ask to remove them; when the picture itself is changed they are always removed, because their signature would no longer fit. Pictures inside PDF and Office files lose their position and camera details too. Also removed: your own PDF fields, extended information and editing-program data on every object, Office hidden data blocks, printer settings, editing session marks and the list of sheet names; the text of a hidden Excel sheet goes with the sheet. PDF drawings, stamps and typed notes are counted and removed unless you tick "Keep drawings, stamps and notes". Not removed, only shown: hidden PDF layers and layer names, text under a drawn shape or drawn invisible, bookmarks, filled forms, signatures (cleaning ends their validity), links to files on a computer, embedded Office objects, hidden Word text and slides, Excel cell notes, PowerPoint speaker notes, the name of a colour profile, notes the encoder left inside video data. Each window lists what was looked into and what was not. The test suite plants a unique word in every place it knows of in each format, cleans, and searches the copy with a second reader that shares no code with Clean (it opens zip parts and every compressed stream, and reads UTF-16 and hex); a word that is still there must have been listed as staying. Covering keeps the colour profile; animated pictures cannot be covered. Clean shows what it can find and never claims to have found everything.
- The Clean window (one file): the list of what the file gives away, the faces found with a box on each, and every box can be moved, resized, removed or added by hand before saving. Faces are covered solid by default; mosaic and blur are offered for faces only, with the warning that they can sometimes be partly undone. After saving, the copy is checked again for faces. Faces are found by YuNet (2023 March, MIT licence, 232,589 bytes) in the AI add-on, which replaces UltraFace; the add-on is downloaded again to get it.
- Clean, later changes: before a cleaned Word, Excel or PowerPoint file is kept it is checked for broken inner links (a reference to a part that was removed, a missing part, a part declared but absent), and a copy that has one the original did not have is refused with the reason, because Office may call such a file damaged. This fixed a real fault: 27 of 70 cleaned spreadsheets pointed their page setup at removed printer settings; the reference is now removed with it (0 of 70 after, by a checker outside the program). PDF scripts and program launches on form fields, links, annotations and pages are removed and counted, not only those on opening. Switched-off PDF layers are named in the sentence. Excel cell notes and PowerPoint speaker notes still stay by default, but a switch (shown only when the file has some, with their number) removes them. A covered WebP keeps its colour profile like JPEG and PNG.
- Fixed: converting a picture without transparency to an icon (.ico) wrote an icon that its own decoder and some viewers refused.
- Checks: PDF Compress is tested on a real file with the qpdf add-on, the upgrade from 1.4.1 (settings with the old key, add-ons) is tested on disk, and every action the wheel offers the wheel offers is run on a made-up sample of each of 20 file types (291 runs) and must produce a file that opens again, or refuse with a reason.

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
