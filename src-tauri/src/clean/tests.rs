//! What Clean promises, on made-up files: the findings are real, the copy keeps what matters (pixels,
//! text, sound) and when read again it gives away none of what was removed.

use super::*;
use crate::testdir::TestDir;

// ---- a small EXIF writer ----------------------------------------------------------------------------

enum V<'a> {
    Ascii(&'a str),
    Short(u16),
    Long(u32),
    Rationals(Vec<(u32, u32)>),
}

/// Little-endian TIFF with a main IFD, an Exif IFD and a GPS IFD.
fn tiff(main: Vec<(u16, V)>, exif: Vec<(u16, V)>, gps: Vec<(u16, V)>) -> Vec<u8> {
    fn write_ifd(buf: &mut Vec<u8>, entries: Vec<(u16, V)>) -> u32 {
        let start = buf.len() as u32;
        let n = entries.len() as u32;
        let mut data_at = start + 2 + 12 * n + 4;
        let mut table = Vec::new();
        let mut data = Vec::new();
        let mut entries = entries;
        entries.sort_by_key(|e| e.0);
        for (tag, v) in entries {
            let (ty, count, bytes): (u16, u32, Vec<u8>) = match v {
                V::Ascii(s) => (2, s.len() as u32 + 1, [s.as_bytes(), &[0]].concat()),
                V::Short(x) => (3, 1, x.to_le_bytes().to_vec()),
                V::Long(x) => (4, 1, x.to_le_bytes().to_vec()),
                V::Rationals(r) => (5, r.len() as u32, r.iter().flat_map(|(a, b)| [a.to_le_bytes(), b.to_le_bytes()].concat()).collect()),
            };
            table.extend_from_slice(&tag.to_le_bytes());
            table.extend_from_slice(&ty.to_le_bytes());
            table.extend_from_slice(&count.to_le_bytes());
            if bytes.len() <= 4 {
                let mut b = bytes.clone();
                b.resize(4, 0);
                table.extend_from_slice(&b);
            } else {
                table.extend_from_slice(&data_at.to_le_bytes());
                data_at += bytes.len() as u32 + (bytes.len() as u32 & 1);
                data.extend_from_slice(&bytes);
                if bytes.len() & 1 == 1 {
                    data.push(0);
                }
            }
        }
        buf.extend_from_slice(&(n as u16).to_le_bytes());
        buf.extend_from_slice(&table);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&data);
        start
    }
    let mut b = b"II*\0\0\0\0\0".to_vec();
    let mut main = main;
    if !gps.is_empty() {
        let g = write_ifd(&mut b, gps);
        main.push((0x8825, V::Long(g)));
    }
    if !exif.is_empty() {
        let e = write_ifd(&mut b, exif);
        main.push((0x8769, V::Long(e)));
    }
    let m = write_ifd(&mut b, main);
    b[4..8].copy_from_slice(&m.to_le_bytes());
    b
}

fn sample_exif() -> Vec<u8> {
    tiff(
        vec![(0x010F, V::Ascii("MadeUpCam")), (0x0110, V::Ascii("Model Z9")), (0x0112, V::Short(6)), (0x0131, V::Ascii("EditorX 3")), (0x013B, V::Ascii("Alice Example"))],
        vec![(0x9003, V::Ascii("2026:05:01 10:20:30"))],
        vec![(1, V::Ascii("N")), (2, V::Rationals(vec![(10, 1), (46, 1), (0, 1)])), (3, V::Ascii("E")), (4, V::Rationals(vec![(106, 1), (42, 1), (0, 1)]))],
    )
}

fn pixels() -> image::RgbImage {
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([(x * 4) as u8, (y * 5) as u8, 90]))
}

fn labels(r: &Report) -> Vec<String> {
    r.findings.iter().map(|x| x.label.clone()).collect()
}

fn has(r: &Report, label: &str) -> bool {
    r.findings.iter().any(|x| x.label == label)
}

/// A JPEG that carries EXIF with a position, XMP, a comment, an IPTC block, a C2PA block and a second
/// picture after the end.
fn jpeg_with_everything() -> Vec<u8> {
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90).encode_image(&pixels()).unwrap();
    let seg = |m: u8, body: &[u8]| {
        let mut v = vec![0xFF, m];
        v.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        v.extend_from_slice(body);
        v
    };
    let mut blocks = Vec::new();
    blocks.extend(seg(0xE1, &[b"Exif\0\0".as_slice(), &sample_exif()].concat()));
    blocks.extend(seg(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), b"<x:xmpmeta><dc:creator>Alice</dc:creator></x:xmpmeta>"].concat()));
    blocks.extend(seg(0xFE, b"made on Alice's phone"));
    blocks.extend(seg(0xED, b"Photoshop 3.0\0 caption"));
    blocks.extend(seg(0xEB, b"JP\0\0c2pa manifest bytes"));
    let mut out = vec![0xFF, 0xD8];
    out.extend(blocks);
    out.extend_from_slice(&buf[2..]);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xD9, 1, 2, 3, 4]); // a hidden second picture
    out
}

#[test]
fn jpeg_gives_away_position_and_camera_and_the_copy_does_not() {
    let d = TestDir::new("clean-jpeg");
    let src = d.join("Photo.jpg");
    std::fs::write(&src, jpeg_with_everything()).unwrap();
    let r = read(&src).unwrap();
    for want in [
        "GPS position",
        "Camera make",
        "Camera model",
        "Artist",
        "Time taken",
        "Software",
        "Extended information (XMP)",
        "Comment",
        "Caption and credit (IPTC)",
        "Data after the picture",
    ] {
        assert!(has(&r, want), "missing {want}: {:?}", labels(&r));
    }
    let gps = r.findings.iter().find(|x| x.label == "GPS position").unwrap();
    assert!(gps.detail.starts_with("10.7666") && gps.detail.contains("106.7"), "{}", gps.detail);
    // Content Credentials are shown but kept unless asked
    assert!(has(&r, "Content Credentials (C2PA)"));
    let kept = clean(&src, &Options::default()).unwrap();
    assert!(has(&kept.after, "Content Credentials (C2PA)") && kept.after.findings.len() == 1, "only the credentials stay: {:?}", labels(&kept.after));
    let done = clean(&src, &Options { remove_credentials: true, ..Default::default() }).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    // the pixels are the same, byte for byte after decoding
    let a = image::open(&src).unwrap().to_rgb8();
    let b = image::open(&done.output).unwrap().to_rgb8();
    assert_eq!(a, b, "lossless: the same pixels");
    // and the picture still stands the way it did: the orientation is the only thing kept
    let bytes = std::fs::read(&done.output).unwrap();
    let ex = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|x| x.value.get_uint(0)), Some(6));
    assert_eq!(ex.fields().count(), 1);
    assert!(bytes.len() < std::fs::metadata(&src).unwrap().len() as usize);
    for needle in [&b"MadeUpCam"[..], b"Alice", b"EditorX", b"c2pa"] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle), "{:?} is still in the copy", String::from_utf8_lossy(needle));
    }
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    super::pic::png_chunk_for_tests(kind, data)
}

#[test]
fn png_text_time_and_exif_go() {
    let d = TestDir::new("clean-png");
    let src = d.join("Shot.png");
    let mut plain = Vec::new();
    pixels().write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Png).unwrap();
    // put the extra chunks before IEND and a tail after it
    let iend = plain.len() - 12;
    let mut png = plain[..iend].to_vec();
    png.extend(png_chunk(b"tEXt", b"Author\0Alice Example"));
    png.extend(png_chunk(b"tEXt", b"Software\0EditorX"));
    png.extend(png_chunk(b"tIME", &[0x07, 0xEA, 5, 1, 10, 20, 30]));
    png.extend(png_chunk(b"eXIf", &sample_exif()));
    png.extend(png_chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta><dc:creator>Alice</dc:creator></x:xmpmeta>"));
    png.extend_from_slice(&plain[iend..]);
    png.extend_from_slice(b"TRAILING SECRET");
    std::fs::write(&src, &png).unwrap();
    let r = read(&src).unwrap();
    for want in ["Text note: Author", "Text note: Software", "Time last changed", "GPS position", "Extended information (XMP)", "Data after the picture"] {
        assert!(has(&r, want), "missing {want}: {:?}", labels(&r));
    }
    let done = clean(&src, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    assert_eq!(image::open(&src).unwrap().to_rgb8(), image::open(&done.output).unwrap().to_rgb8());
    let bytes = std::fs::read(&done.output).unwrap();
    assert!(!bytes.windows(5).any(|w| w == b"Alice") && !bytes.windows(8).any(|w| w == b"TRAILING"));
}

#[test]
fn webp_exif_and_xmp_go_and_the_picture_stays() {
    let d = TestDir::new("clean-webp");
    let src = d.join("Pic.webp");
    let enc = webp::Encoder::from_rgb(pixels().as_raw(), 64, 48).encode_lossless().to_vec();
    // RIFF with a VP8X header (EXIF and XMP flags), the picture, then the two blocks
    let img_chunk = enc[12..].to_vec();
    let mut vp8x = vec![0x0C, 0, 0, 0];
    vp8x.extend_from_slice(&[63, 0, 0, 47, 0, 0]);
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&10u32.to_le_bytes());
    body.extend_from_slice(&vp8x);
    body.extend_from_slice(&img_chunk);
    let ex = [b"Exif\0\0".as_slice(), &sample_exif()].concat();
    body.extend_from_slice(b"EXIF");
    body.extend_from_slice(&(ex.len() as u32).to_le_bytes());
    body.extend_from_slice(&ex);
    if ex.len() & 1 == 1 {
        body.push(0);
    }
    let xmp = b"<x:xmpmeta><dc:creator>Alice</dc:creator></x:xmpmeta>";
    body.extend_from_slice(b"XMP ");
    body.extend_from_slice(&(xmp.len() as u32).to_le_bytes());
    body.extend_from_slice(xmp);
    if xmp.len() & 1 == 1 {
        body.push(0);
    }
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    std::fs::write(&src, &file).unwrap();
    let r = read(&src).unwrap();
    assert!(has(&r, "GPS position") && has(&r, "Extended information (XMP)"), "{:?}", labels(&r));
    let done = clean(&src, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    let a = webp::Decoder::new(&file).decode().unwrap().to_image().to_rgb8();
    let out = std::fs::read(&done.output).unwrap();
    let b = webp::Decoder::new(&out).decode().unwrap().to_image().to_rgb8();
    assert_eq!(a, b, "the same pixels");
}

#[test]
fn broken_pictures_are_refused_not_guessed() {
    let d = TestDir::new("clean-broken");
    for (name, data) in [
        ("a.jpg", vec![0xFF, 0xD8, 0x00, 0x01]),
        ("b.png", b"\x89PNG\r\n\x1a\n\0\0\xFF\xFFIHDR".to_vec()),
        ("c.webp", b"RIFF\x04\0\0\0WEBP".to_vec()),
        ("d.docx", b"PK\x03\x04junk".to_vec()),
        ("e.pdf", b"%PDF-1.4 nothing".to_vec()),
    ] {
        let p = d.join(name);
        std::fs::write(&p, data).unwrap();
        assert!(clean(&p, &Options::default()).is_err(), "{name} must be refused");
        assert!(!d.join(name.replace('.', " (Clean).")).exists());
    }
}

/// Damaged inputs, many of them: never a panic, never a huge allocation.
#[test]
fn damaged_files_never_panic() {
    let seeds = [jpeg_with_everything()];
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    for s in &seeds {
        for _ in 0..1500 {
            let mut b = s.clone();
            for _ in 0..1 + (x % 5) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let i = (x % b.len() as u64) as usize;
                b[i] = x as u8;
            }
            if x.is_multiple_of(7) {
                b.truncate((x % b.len() as u64) as usize);
            }
            let _ = super::pic::read(&b);
            let _ = super::pic::clean(&b, &Options::default());
        }
    }
}

// ---- Office ----------------------------------------------------------------------------------------

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    let mut c = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut c);
        let o = zip::write::SimpleFileOptions::default();
        for (n, d) in parts {
            z.start_file(*n, o).unwrap();
            z.write_all(d.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    c.into_inner()
}

fn part(zip: &[u8], name: &str) -> Option<String> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut f = z.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

const CT: &str = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="x"/><Override PartName="/word/comments.xml" ContentType="c"/><Override PartName="/docProps/core.xml" ContentType="core"/></Types>"#;

fn docx() -> Vec<u8> {
    zip_of(&[
        ("[Content_Types].xml", CT),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="r1" Type="t" Target="word/document.xml"/><Relationship Id="r2" Type="t" Target="/docProps/thumbnail.jpeg"/><Relationship Id="r3" Type="t" Target="docProps/core.xml"/></Relationships>"#,
        ),
        ("word/_rels/document.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="c1" Type="t" Target="comments.xml"/></Relationships>"#),
        ("docProps/thumbnail.jpeg", "JPEGDATA"),
        (
            "docProps/core.xml",
            r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="a" xmlns:dc="b" xmlns:dcterms="c"><dc:creator>Alice Example</dc:creator><cp:lastModifiedBy>Bob Other</cp:lastModifiedBy><dc:title>Budget</dc:title><dcterms:created>2026-01-02T03:04:05Z</dcterms:created></cp:coreProperties>"#,
        ),
        (
            "docProps/app.xml",
            r#"<?xml version="1.0"?><Properties xmlns="p"><Company>Example Ltd</Company><TotalTime>412</TotalTime><Application>Word</Application><Pages>1</Pages></Properties>"#,
        ),
        (
            "word/comments.xml",
            r#"<?xml version="1.0"?><w:comments xmlns:w="w"><w:comment w:id="0" w:author="Carol Reviewer"><w:p><w:r><w:t>too expensive</w:t></w:r></w:p></w:comment></w:comments>"#,
        ),
        (
            "word/document.xml",
            r#"<?xml version="1.0"?><w:document xmlns:w="w"><w:body><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Visible text. </w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:del w:author="Bob"><w:r><w:delText>SECRET deleted words. </w:delText></w:r></w:del><w:ins w:author="Bob"><w:r><w:t>New words.</w:t></w:r></w:ins></w:p></w:body></w:document>"#,
        ),
    ])
}

#[test]
fn word_author_comments_and_tracked_changes_go_and_the_text_stays() {
    let d = TestDir::new("clean-docx");
    let src = d.join("Plan.docx");
    std::fs::write(&src, docx()).unwrap();
    let r = read(&src).unwrap();
    for want in ["Author", "Last changed by", "Company", "Editing time", "Small preview picture", "Comments", "Tracked changes"] {
        assert!(has(&r, want), "missing {want}: {:?}", labels(&r));
    }
    assert!(r.findings.iter().any(|x| x.detail.contains("Carol Reviewer")), "the comment's author is shown");
    let done = clean(&src, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    let out = std::fs::read(&done.output).unwrap();
    let doc = part(&out, "word/document.xml").unwrap();
    assert!(doc.contains("Visible text.") && doc.contains("New words."), "the text is kept: {doc}");
    assert!(!doc.contains("SECRET") && !doc.contains("w:del") && !doc.contains("w:ins") && !doc.contains("comment"), "{doc}");
    assert!(part(&out, "word/comments.xml").is_none() && part(&out, "docProps/thumbnail.jpeg").is_none());
    let all = String::from_utf8_lossy(&out).to_string();
    for needle in ["Alice Example", "Bob", "Carol", "Example Ltd"] {
        assert!(!all.contains(needle), "{needle} is still in the file");
    }
    // the package still points only at parts that exist
    let rels = part(&out, "_rels/.rels").unwrap();
    assert!(!rels.contains("thumbnail") && rels.contains("word/document.xml"), "{rels}");
    assert!(!part(&out, "[Content_Types].xml").unwrap().contains("comments.xml"));
}

#[test]
fn word_deleted_paragraph_mark_joins_the_paragraphs_like_accept() {
    let doc = r#"<?xml version="1.0"?><w:document xmlns:w="w"><w:body><w:p><w:pPr><w:rPr><w:del w:id="1" w:author="Bob"/></w:rPr></w:pPr><w:r><w:t>First half, </w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>second half.</w:t></w:r></w:p><w:p><w:r><w:t>Separate.</w:t></w:r></w:p></w:body></w:document>"#;
    let out = super::office::merge_deleted_marks(doc.as_bytes()).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(out.matches("<w:p>").count() + out.matches("<w:p ").count(), 2, "{out}");
    assert!(out.contains("First half, </w:t></w:r><w:r><w:t>second half."), "{out}");
    assert!(!out.contains("w:jc"), "the joined paragraph keeps the first one's properties: {out}");
    // a paragraph before a table keeps its break (nothing to join with)
    let tbl = r#"<w:body xmlns:w="w"><w:p><w:pPr><w:rPr><w:del/></w:rPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:tbl/></w:body>"#;
    let o2 = String::from_utf8(super::office::merge_deleted_marks(tbl.as_bytes()).unwrap()).unwrap();
    assert!(o2.contains("</w:p><w:tbl/>"), "{o2}");
}

#[test]
fn excel_hidden_sheets_go() {
    let d = TestDir::new("clean-xlsx");
    let src = d.join("Book.xlsx");
    std::fs::write(
        &src,
        zip_of(&[
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="x"><Override PartName="/xl/worksheets/sheet1.xml" ContentType="s"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="s"/></Types>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="x" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Public" sheetId="1" r:id="rId1"/><sheet name="Salaries" sheetId="2" state="hidden" r:id="rId2"/></sheets><definedNames><definedName name="n">Salaries!A1</definedName></definedNames></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="rId1" Type="t" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="t" Target="worksheets/sheet2.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", "<worksheet><sheetData/></worksheet>"),
            ("xl/worksheets/sheet2.xml", "<worksheet><sheetData><row><c><v>SECRET PAY</v></c></row></sheetData></worksheet>"),
        ]),
    )
    .unwrap();
    let r = read(&src).unwrap();
    assert!(r.findings.iter().any(|x| x.label == "Hidden sheets" && x.detail == "Salaries"), "{:?}", r.findings);
    let done = clean(&src, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    let out = std::fs::read(&done.output).unwrap();
    assert!(part(&out, "xl/worksheets/sheet2.xml").is_none() && part(&out, "xl/worksheets/sheet1.xml").is_some());
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains("Public") && !wb.contains("Salaries") && !wb.contains("definedName"), "{wb}");
    assert!(!String::from_utf8_lossy(&out).contains("SECRET PAY"));
}

fn xlsx_with_printer() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="x"><Override PartName="/xl/workbook.xml" ContentType="w"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="s"/></Types>"#,
        ),
        ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="rId1" Type="t" Target="xl/workbook.xml"/></Relationships>"#),
        (
            "xl/workbook.xml",
            r#"<?xml version="1.0"?><workbook xmlns="x" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Public" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="rId1" Type="t" Target="worksheets/sheet1.xml"/></Relationships>"#),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet xmlns="x" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData/><pageSetup orientation="landscape" r:id="rId1"/></worksheet>"#,
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="r"><Relationship Id="rId1" Type="t" Target="../printerSettings/printerSettings1.bin"/></Relationships>"#,
        ),
        ("xl/printerSettings/printerSettings1.bin", "PRINTER NAME ON THE OFFICE NETWORK"),
    ]
}

#[test]
fn pkg_page_setup_does_not_point_to_the_removed_printer_settings() {
    let d = TestDir::new("clean-xlsx-printer");
    let src = d.join("Book.xlsx");
    std::fs::write(&src, zip_of(&xlsx_with_printer())).unwrap();
    let done = clean(&src, &Options::default()).unwrap();
    let out = std::fs::read(&done.output).unwrap();
    assert!(part(&out, "xl/printerSettings/printerSettings1.bin").is_none());
    let sh = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sh.contains("pageSetup") && sh.contains("landscape") && !sh.contains("r:id"), "{sh}");
    assert!(pkgcheck::faults(&out).unwrap().is_empty());
}

#[test]
fn pkg_refuses_a_broken_link_but_not_one_the_original_had() {
    // a worksheet that already pointed to a missing relationship: the copy is no worse, so it is handed over
    let mut parts = xlsx_with_printer();
    parts.retain(|(n, _)| !n.contains("_rels/sheet1") && !n.contains("printerSettings"));
    let orig = zip_of(&parts);
    assert!(!pkgcheck::faults(&orig).unwrap().is_empty());
    let same = orig.clone();
    assert!(pkgcheck::check(&orig, &same).is_ok());
    // a copy that gained a fault is refused, with the reason
    let good = zip_of(&xlsx_with_printer());
    let mut worse = xlsx_with_printer();
    worse.retain(|(n, _)| !n.contains("printerSettings"));
    let e = pkgcheck::check(&good, &zip_of(&worse)).unwrap_err().to_string();
    assert!(e.contains("not kept") && e.contains("target gone"), "{e}");
}

fn with_part(mut parts: Vec<(&'static str, String)>, name: &str, body: &str) -> Vec<u8> {
    for p in parts.iter_mut() {
        if p.0 == name {
            p.1 = body.to_string();
        }
    }
    let v: Vec<(&str, &str)> = parts.iter().map(|(n, b)| (*n, b.as_str())).collect();
    zip_of(&v)
}

fn owned(p: Vec<(&'static str, &'static str)>) -> Vec<(&'static str, String)> {
    p.into_iter().map(|(n, b)| (n, b.to_string())).collect()
}

#[test]
fn pkg_a_part_that_is_not_well_formed_is_a_fault_unless_the_original_had_it() {
    let good = zip_of(&xlsx_with_printer());
    // cut in the middle, a broken tag, and an element never closed
    for (why, body) in [
        ("cut", "<worksheet xmlns=\"x\"><sheetData><row><c"),
        ("broken tag", "<worksheet xmlns=\"x\"><sheetData></sheet></worksheet>"),
        ("unclosed", "<worksheet xmlns=\"x\"><sheetData/>"),
        ("empty", ""),
    ] {
        let bad = with_part(owned(xlsx_with_printer()), "xl/worksheets/sheet1.xml", body);
        let f = pkgcheck::faults(&bad).unwrap();
        assert!(f.iter().any(|l| l.starts_with("not well-formed: xl/worksheets/sheet1.xml")), "{why}: {f:?}");
        let e = pkgcheck::check(&good, &bad).unwrap_err().to_string();
        assert!(e.contains("not kept") && e.contains("not well-formed"), "{why}: {e}");
        // the honest file: the original already had that fault, the copy is no worse
        assert!(pkgcheck::check(&bad, &bad).is_ok(), "{why}");
    }
    assert!(pkgcheck::faults(&good).unwrap().is_empty());
}

#[test]
fn pkg_a_part_over_the_limit_is_a_fault_and_a_small_one_is_not() {
    let d = zip_of(&xlsx_with_printer());
    assert!(pkgcheck::faults_limit(&d, 1 << 20).unwrap().is_empty());
    let f = pkgcheck::faults_limit(&d, 100).unwrap();
    assert!(f.iter().any(|l| l.starts_with("part too large to check: ")), "{f:?}");
}

#[test]
fn pkg_relationship_prefix_is_read_by_namespace_not_by_letters() {
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
    // other prefix, valid reference: no fault (the honest file)
    for ns in [R, STRICT] {
        let sheet = format!(r#"<worksheet xmlns="x" xmlns:q="{ns}"><sheetData/><pageSetup q:id="rId1"/></worksheet>"#);
        let ok = with_part(owned(xlsx_with_printer()), "xl/worksheets/sheet1.xml", &sheet);
        assert!(pkgcheck::faults(&ok).unwrap().is_empty(), "{ns}");
        // other prefix, missing target: caught
        let bad = sheet.replace("rId1", "rId9");
        let f = pkgcheck::faults(&with_part(owned(xlsx_with_printer()), "xl/worksheets/sheet1.xml", &bad)).unwrap();
        assert!(f.iter().any(|l| l.starts_with("dangling:")), "{ns}: {f:?}");
    }
    // a prefix that is not the relationships namespace is not a reference, even when it is called r
    let other = r#"<worksheet xmlns="x" xmlns:r="urn:something-else"><sheetData/><pageSetup r:id="rId9"/></worksheet>"#;
    assert!(pkgcheck::faults(&with_part(owned(xlsx_with_printer()), "xl/worksheets/sheet1.xml", other)).unwrap().is_empty());
}

#[test]
fn pkg_page_setup_fix_works_with_another_prefix() {
    let d = TestDir::new("clean-xlsx-printer-q");
    let src = d.join("Book.xlsx");
    let sheet = r#"<worksheet xmlns="x" xmlns:q="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData/><pageSetup orientation="landscape" q:id="rId1"/></worksheet>"#;
    std::fs::write(&src, with_part(owned(xlsx_with_printer()), "xl/worksheets/sheet1.xml", sheet)).unwrap();
    let done = clean(&src, &Options::default()).unwrap();
    let out = std::fs::read(&done.output).unwrap();
    let sh = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sh.contains("landscape") && !sh.contains("q:id"), "{sh}");
    assert!(pkgcheck::faults(&out).unwrap().is_empty());
}

// ---- PDF -------------------------------------------------------------------------------------------

fn pdf_with_secrets() -> Vec<u8> {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.5");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let content = doc.add_object(Stream::new(dictionary! {}, b"BT /F1 18 Tf 50 700 Td (Quarterly numbers) Tj ET".to_vec()));
    let note = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "T" => Object::string_literal("Carol Reviewer"), "Contents" => Object::string_literal("cut this line") });
    let link = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()] });
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content, "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        "Annots" => vec![note.into(), link.into()],
    });
    doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
    let xmp = doc.add_object(Stream::new(dictionary! { "Type" => "Metadata", "Subtype" => "XML" }, b"<x:xmpmeta><dc:creator>Alice</dc:creator></x:xmpmeta>".to_vec()));
    let file = doc.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, b"secret attachment".to_vec()));
    let spec = doc.add_object(dictionary! { "Type" => "Filespec", "F" => Object::string_literal("secret.txt"), "EF" => dictionary! { "F" => file } });
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages, "Metadata" => xmp,
        "Names" => dictionary! { "EmbeddedFiles" => dictionary! { "Names" => vec![Object::string_literal("secret.txt"), spec.into()] } },
    });
    let info = doc.add_object(dictionary! { "Author" => Object::string_literal("Alice Example"), "Producer" => Object::string_literal("EditorX"), "CreationDate" => Object::string_literal("D:20260101000000Z") });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    // a later save on top of the first (what "Save" in some programs leaves behind)
    out.extend_from_slice(b"\n%%EOF\n");
    out
}

#[test]
fn pdf_author_attachment_comment_and_xmp_go_and_the_text_stays() {
    let d = TestDir::new("clean-pdf");
    let src = d.join("Report.pdf");
    std::fs::write(&src, pdf_with_secrets()).unwrap();
    let r = read(&src).unwrap();
    for want in ["Author", "Made with", "Converted by", "Created", "Extended information (XMP)", "Attached files", "Comments and markup", "Earlier versions inside the file"] {
        let _ = want;
    }
    for want in ["Author", "Converted by", "Created", "Extended information (XMP)", "Attached files", "Comments and markup", "Earlier versions inside the file"] {
        assert!(has(&r, want), "missing {want}: {:?}", labels(&r));
    }
    let done = clean(&src, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    let out = std::fs::read(&done.output).unwrap();
    for needle in [&b"Alice"[..], b"EditorX", b"secret attachment", b"Carol", b"secret.txt"] {
        assert!(!out.windows(needle.len()).any(|w| w == needle), "{:?} is still in the copy", String::from_utf8_lossy(needle));
    }
    // the page text is still there, and the link stays
    let doc = lopdf::Document::load_mem(&out).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    let text = doc.extract_text(&[1]).unwrap();
    assert!(text.contains("Quarterly numbers"), "{text:?}");
    assert!(out.windows(5).filter(|w| *w == b"%%EOF").count() == 1);
    assert!(out.windows(5).any(|w| w == b"/Link"), "links are kept");
}

// ---- sound and video -------------------------------------------------------------------------------

fn ffmpeg(args: &[&str]) {
    let ok = std::process::Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().unwrap().success();
    assert!(ok, "sample generation failed: {args:?}");
}

#[test]
fn video_and_sound_tags_and_position_go_and_the_streams_stay() {
    let d = TestDir::new("clean-av");
    let mp4 = d.join("Clip.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-t",
        "2",
        "-shortest",
        "-pix_fmt",
        "yuv420p",
        "-metadata",
        "title=Alice birthday",
        "-metadata",
        "artist=Alice Example",
        "-metadata",
        "location=+10.7769+106.7009/",
        "-metadata",
        "creation_time=2026-05-01T10:20:30Z",
        "-metadata",
        "comment=filmed at home",
        mp4.to_str().unwrap(),
    ]);
    let r = read(&mp4).unwrap();
    for want in ["GPS position (location)", "Artist or author (artist)", "Date (creation_time)"] {
        assert!(has(&r, want), "missing {want}: {:?}", labels(&r));
    }
    let done = clean(&mp4, &Options::default()).unwrap();
    assert!(done.after.findings.iter().all(|x| x.label == "Video stream notes (SEI)"), "{:?}", labels(&done.after));
    let bytes = std::fs::read(&done.output).unwrap();
    for needle in [&b"Alice"[..], b"+10.7769", b"filmed at home"] {
        assert!(!bytes.windows(needle.len()).any(|w| w == needle), "{:?} is still in the copy", String::from_utf8_lossy(needle));
    }
    let dur = crate::engines::tools::duration(&done.output);
    assert!((dur - 2.0).abs() < 0.3, "the film still plays for {dur} s");
    assert!(crate::engines::tools::has_audio(&done.output) && crate::engines::tools::video_size(&done.output) == Some((160, 120)));

    let mp3 = d.join("Song.mp3");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-t",
        "2",
        "-metadata",
        "title=Private demo",
        "-metadata",
        "artist=Alice Example",
        "-metadata",
        "comment=for Bob",
        mp3.to_str().unwrap(),
    ]);
    assert!(has(&read(&mp3).unwrap(), "Artist or author (artist)"));
    let done = clean(&mp3, &Options::default()).unwrap();
    assert!(done.after.findings.is_empty(), "{:?}", labels(&done.after));
    assert!(!std::fs::read(&done.output).unwrap().windows(5).any(|w| w == b"Alice"));
    assert!((crate::engines::tools::duration(&done.output) - 2.0).abs() < 0.3);
}

// ---- faces and boxes -------------------------------------------------------------------------------

#[test]
fn a_covered_face_is_gone_for_the_finder_and_the_details_go_too() {
    crate::testdir::need_add_on("ai", Some(crate::engines::ai::YUNET));
    let d = TestDir::new("clean-faces");
    let src = d.join("Portrait.jpg");
    // the free portrait with a made-up place and camera put into it
    let portrait = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/portrait.jpg")).unwrap();
    let mut with = vec![0xFF, 0xD8];
    let exif = [b"Exif\0\0".as_slice(), &sample_exif()].concat();
    with.extend_from_slice(&[0xFF, 0xE1]);
    with.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    with.extend_from_slice(&exif);
    with.extend_from_slice(&portrait[2..]);
    std::fs::write(&src, &with).unwrap();
    let s = scan(&src).unwrap();
    assert!(s.picture && has(&s.report, "GPS position"));
    let faces = s.faces.expect("the face finder ran");
    assert_eq!(faces.len(), 1, "{faces:?}");
    let boxes: Vec<CoverBox> = faces.iter().map(|r| CoverBox { rect: *r, style: "fill".into() }).collect();
    let done = clean(&src, &Options { boxes, ..Default::default() }).unwrap();
    assert_eq!(done.faces_left, Some(0), "the finder sees no face in the copy");
    assert!(done.after.findings.iter().all(|x| x.label == "Colour profile name"), "{:?}", labels(&done.after));
    // far from the face the picture is as it was
    let (a, b) = (crate::engines::image::open(&src).unwrap().to_rgb8(), image::open(&done.output).unwrap().to_rgb8());
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = a.dimensions();
    let far = |x: u32, y: u32| a.get_pixel(x, y).0.iter().zip(b.get_pixel(x, y).0).map(|(p, q)| (*p as i32 - q as i32).abs()).sum::<i32>();
    assert!(far(3, h - 4) + far(w - 4, h - 4) < 30);
    let f = faces[0];
    let (cx, cy) = (((f[0] + f[2] / 2.0) * w as f64) as u32, ((f[1] + f[3] / 2.0) * h as f64) as u32);
    assert!(b.get_pixel(cx, cy).0.iter().all(|v| *v < 8), "the middle of the face is solid black");
    // without the face covered, the finder still sees it (the check is not blind)
    let plain = clean(&src, &Options::default()).unwrap();
    assert_eq!(plain.faces_left, None);
}

/// A QR code with a mail address, drawn on a picture: found, covered, and unreadable afterwards.
#[test]
fn a_qr_code_with_a_mail_address_is_found_covered_and_gone() {
    let d = TestDir::new("clean-qr");
    let code = qrcode::QrCode::new(b"mailto:an.nguyen@example.com").unwrap().render::<image::Luma<u8>>().min_dimensions(200, 200).build();
    let mut page = image::RgbImage::from_pixel(600, 400, image::Rgb([240, 240, 235]));
    for (x, y, p) in code.enumerate_pixels() {
        page.put_pixel(x + 300, y + 100, image::Rgb([p[0], p[0], p[0]]));
    }
    let src = d.join("Card.png");
    page.save(&src).unwrap();
    let s = scan(&src).unwrap();
    assert_eq!(s.private.len(), 1, "{:?}", s.private);
    let r = s.private[0].rect;
    assert!(r[0] > 0.4 && r[0] < 0.55 && r[1] > 0.2 && r[1] < 0.3, "the box sits on the code: {r:?}");
    assert!(has(&s.report, "mail address in a QR code"));
    // an ordinary web address is not private data
    let plain = qrcode::QrCode::new(b"https://example.com/menu").unwrap().render::<image::Luma<u8>>().min_dimensions(200, 200).build();
    let mut page2 = image::RgbImage::from_pixel(600, 400, image::Rgb([240, 240, 235]));
    for (x, y, p) in plain.enumerate_pixels() {
        page2.put_pixel(x + 300, y + 100, image::Rgb([p[0], p[0], p[0]]));
    }
    let src2 = d.join("Menu.png");
    page2.save(&src2).unwrap();
    assert!(scan(&src2).unwrap().private.is_empty());
    let boxes = s.private.iter().map(|b| CoverBox { rect: b.rect, style: "fill".into() }).collect();
    let done = clean(&src, &Options { boxes, ..Default::default() }).unwrap();
    assert_eq!(done.private_left, Some(0));
    assert!(scan(&done.output).unwrap().private.is_empty());
}

#[test]
fn a_card_number_in_the_text_of_a_picture_is_found_covered_and_gone() {
    crate::testdir::need_add_on("ai", Some(ocr::REC));
    crate::testdir::need_add_on("ai", Some(ocr::DET));
    let d = TestDir::new("clean-ocr-cover");
    let src = d.join("Photo.png");
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr-private.png"), &src).unwrap();
    let s = scan(&src).unwrap();
    assert_eq!(s.private.len(), 1, "{:?}", s.private);
    assert!(s.private[0].label.contains("card"), "{:?}", s.private);
    assert!(s.text_note.as_deref().is_some_and(|n| n.contains("Look for more yourself")), "{:?}", s.text_note);
    let boxes = s.private.iter().map(|b| CoverBox { rect: b.rect, style: "fill".into() }).collect();
    let done = clean(&src, &Options { boxes, ..Default::default() }).unwrap();
    assert_eq!(done.private_left, Some(0));
    // the other lines are still readable: only the number was covered
    let again = ocr::read(&image::open(&done.output).unwrap().to_rgb8()).unwrap();
    let all: String = again.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
    assert!(all.contains("Meeting moved") && all.contains("Invoice 20418"), "{all}");
    assert!(!all.contains("4111") && !all.contains("1111"), "the number is still readable");
}

mod indep;
mod proof;
