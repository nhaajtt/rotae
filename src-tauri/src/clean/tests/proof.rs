//! The independent proof: a unique token is planted in every place of each format that this tool knows of,
//! the file is cleaned, and the copy is searched by `indep` (which shares no code with `clean/`).
//! A token that is still in the copy must have been reported in the copy's report as staying (a finding
//! whose label contains the expected words), else the test fails.

use super::indep;
use super::*;

struct Place {
    name: &'static str,
    token: String,
    /// Words the label of a finding must contain when the token stays in the copy.
    stays: &'static str,
}

fn p(name: &'static str, stays: &'static str) -> Place {
    Place { name, token: format!("ZQX{}Q", name.replace(['-', ' '], "")), stays }
}

struct Tally {
    planted: usize,
    removed: usize,
    reported: usize,
    missed: Vec<String>,
}

fn judge(format: &str, src: &[u8], out: &[u8], after: &Report, places: &[Place]) -> Tally {
    let mut t = Tally { planted: 0, removed: 0, reported: 0, missed: vec![] };
    let absent: Vec<&str> = places.iter().filter(|x| !indep::contains(src, &x.token)).map(|x| x.name).collect();
    assert!(absent.is_empty(), "{format}: tokens not in the planted file (broken test): {absent:?}");
    for pl in places {
        assert!(indep::contains(src, &pl.token), "{format}: the token for {} is not even in the planted file (broken test)", pl.name);
        if pl.name.starts_with("keep-") {
            assert!(indep::contains(out, &pl.token), "{format}: the document text {} was lost", pl.name);
            continue;
        }
        t.planted += 1;
        if !indep::contains(out, &pl.token) {
            t.removed += 1;
        } else if !pl.stays.is_empty() && after.findings.iter().any(|x| x.label.contains(pl.stays) && (!x.removable || x.kind == "notes")) {
            t.reported += 1;
        } else {
            t.missed.push(format!("{} (needs a staying finding with '{}')", pl.name, pl.stays));
        }
    }
    let line = format!("PROOF {format}: planted {} removed {} reported-as-staying {} missed {}", t.planted, t.removed, t.reported, t.missed.len());
    println!("{line}");
    if let Ok(path) = std::env::var("ROTAE_PROOF_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
            for m in &t.missed {
                let _ = writeln!(f, "   MISSED {m}");
            }
        }
    }
    if let Ok(dir) = std::env::var("ROTAE_PROOF_COPIES") {
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("{dir}/{}", format.replace('/', "_"));
        let _ = std::fs::write(&name, out);
        let _ = std::fs::write(format!("{name}.original"), src);
    }
    t
}

fn run(format: &str, file: &str, bytes: &[u8], places: &[Place], o: &Options) {
    // two tests of one format run side by side: each gets a folder of its own
    let who: String = std::thread::current().name().unwrap_or("t").chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let d = TestDir::new(&format!("proof-{format}-{who}"));
    let src = d.join(file);
    std::fs::write(&src, bytes).unwrap();
    let done = clean(&src, o).unwrap_or_else(|e| panic!("{format}: clean failed: {e:#}"));
    let out = std::fs::read(&done.output).unwrap();
    let t = judge(format, bytes, &out, &done.after, places);
    assert!(t.missed.is_empty(), "{format}: still in the copy and not reported as staying: {:?}", t.missed);
}

// ---- pictures --------------------------------------------------------------------------------------

fn seg(m: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, m];
    v.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(body);
    v
}

/// A minimal ICC profile whose description is `name`.
fn icc(name: &str) -> Vec<u8> {
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend_from_slice(&((name.len() + 1) as u32).to_be_bytes());
    desc.extend_from_slice(name.as_bytes());
    desc.push(0);
    while !desc.len().is_multiple_of(4) {
        desc.push(0);
    }
    let mut p = vec![0u8; 128];
    p[8] = 2;
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(b"RGB ");
    p[20..24].copy_from_slice(b"XYZ ");
    p[36..40].copy_from_slice(b"acsp");
    p.extend_from_slice(&1u32.to_be_bytes());
    p.extend_from_slice(b"desc");
    p.extend_from_slice(&144u32.to_be_bytes());
    p.extend_from_slice(&(desc.len() as u32).to_be_bytes());
    p.extend_from_slice(&desc);
    let n = p.len() as u32;
    p[0..4].copy_from_slice(&n.to_be_bytes());
    p
}

fn jpeg_planted(pl: &[Place]) -> Vec<u8> {
    let t = |n: &str| pl.iter().find(|x| x.name == n).unwrap().token.clone();
    let (desc, artist, copy, gps) = (t("exif-desc"), t("exif-artist"), t("exif-copyright"), t("gps-method"));
    let ex = tiff(
        vec![(0x010E, V::Ascii(&desc)), (0x0112, V::Short(6)), (0x013B, V::Ascii(&artist)), (0x8298, V::Ascii(&copy))],
        vec![(0x9003, V::Ascii("2026:05:01 10:20:30"))],
        vec![(1, V::Ascii("N")), (2, V::Rationals(vec![(10, 1), (46, 1), (0, 1)])), (3, V::Ascii("E")), (4, V::Rationals(vec![(106, 1), (42, 1), (0, 1)])), (0x1B, V::Ascii(&gps))],
    );
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90).encode_image(&pixels()).unwrap();
    let mut out = vec![0xFF, 0xD8];
    out.extend(seg(0xE1, &[b"Exif\0\0".as_slice(), &ex].concat()));
    out.extend(seg(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0".as_slice(), format!("<x:xmpmeta><dc:creator>{}</dc:creator></x:xmpmeta>", t("xmp")).as_bytes()].concat()));
    out.extend(seg(0xE1, format!("OtherNs\0{}", t("app1-other")).as_bytes()));
    out.extend(seg(0xFE, t("comment").as_bytes()));
    out.extend(seg(0xED, format!("Photoshop 3.0\0{}", t("iptc")).as_bytes()));
    out.extend(seg(0xE4, t("app4").as_bytes()));
    out.extend(seg(0xE2, &[b"ICC_PROFILE\0\x01\x01".as_slice(), &icc(&t("icc-name"))].concat()));
    out.extend(seg(0xE0, &[b"JFXX\0\x10".as_slice(), t("jfxx").as_bytes()].concat()));
    out.extend_from_slice(&buf[2..]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out.extend_from_slice(t("trailing").as_bytes());
    out
}

fn jpeg_places() -> Vec<Place> {
    vec![
        p("exif-desc", ""),
        p("exif-artist", ""),
        p("exif-copyright", ""),
        p("gps-method", ""),
        p("xmp", ""),
        p("app1-other", ""),
        p("comment", ""),
        p("iptc", ""),
        p("app4", ""),
        p("icc-name", "Colour profile"),
        p("jfxx", ""),
        p("trailing", ""),
    ]
}

#[test]
fn proof_jpeg() {
    let pl = jpeg_places();
    run("jpeg", "Pic.jpg", &jpeg_planted(&pl), &pl, &Options::default());
}

fn png_planted(pl: &[Place]) -> Vec<u8> {
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;
    let t = |n: &str| pl.iter().find(|x| x.name == n).unwrap().token.clone();
    let mut base = Vec::new();
    image::DynamicImage::ImageRgb8(pixels()).write_to(&mut std::io::Cursor::new(&mut base), image::ImageFormat::Png).unwrap();
    let z = |b: &[u8]| {
        let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    };
    // after IHDR (8 + 25 bytes)
    let mut extra = Vec::new();
    extra.extend(png_chunk(b"tEXt", format!("Author\0{}", t("text-author")).as_bytes()));
    extra.extend(png_chunk(b"zTXt", &[b"Comment\0\0".as_slice(), &z(t("ztxt").as_bytes())].concat()));
    extra.extend(png_chunk(b"iTXt", &[b"Description\0\x01\0\0\0".as_slice(), &z(t("itxt").as_bytes())].concat()));
    extra.extend(png_chunk(b"iTXt", &[b"XML:com.adobe.xmp\0\0\0\0\0".as_slice(), t("xmp").as_bytes()].concat()));
    extra.extend(png_chunk(b"eXIf", &tiff(vec![(0x013B, V::Ascii(&t("exif-artist")))], vec![], vec![(1, V::Ascii("N")), (0x1B, V::Ascii(&t("gps-method")))])));
    extra.extend(png_chunk(b"prVt", t("private-chunk").as_bytes()));
    extra.extend(png_chunk(b"iCCP", &[format!("{}\0\0", t("icc-name")).as_bytes(), &z(&icc(&t("icc-desc")))].concat()));
    let mut out = base[..33].to_vec();
    out.extend(extra);
    out.extend_from_slice(&base[33..]);
    out.extend_from_slice(t("trailing").as_bytes());
    out
}

#[test]
fn proof_png() {
    let pl = vec![
        p("text-author", ""),
        p("ztxt", ""),
        p("itxt", ""),
        p("xmp", ""),
        p("exif-artist", ""),
        p("gps-method", ""),
        p("private-chunk", ""),
        p("icc-name", "Colour profile"),
        p("icc-desc", "Colour profile"),
        p("trailing", ""),
    ];
    run("png", "Pic.png", &png_planted(&pl), &pl, &Options::default());
}

fn webp_planted(pl: &[Place]) -> Vec<u8> {
    let t = |n: &str| pl.iter().find(|x| x.name == n).unwrap().token.clone();
    let enc = webp::Encoder::from_rgb(pixels().as_raw(), 64, 48).encode_lossless().to_vec();
    let mut vp8x = vec![0x2C, 0, 0, 0];
    vp8x.extend_from_slice(&[63, 0, 0, 47, 0, 0]);
    let mut body = b"WEBP".to_vec();
    let mut add = |k: &[u8; 4], d: &[u8]| {
        body.extend_from_slice(k);
        body.extend_from_slice(&(d.len() as u32).to_le_bytes());
        body.extend_from_slice(d);
        if d.len() & 1 == 1 {
            body.push(0);
        }
    };
    add(b"VP8X", &vp8x);
    add(b"ICCP", &icc(&t("icc-name")));
    // the picture
    let img = enc[12..].to_vec();
    drop(add);
    body.extend_from_slice(&img);
    let mut add = |k: &[u8; 4], d: &[u8]| {
        body.extend_from_slice(k);
        body.extend_from_slice(&(d.len() as u32).to_le_bytes());
        body.extend_from_slice(d);
        if d.len() & 1 == 1 {
            body.push(0);
        }
    };
    add(b"EXIF", &[b"Exif\0\0".as_slice(), &tiff(vec![(0x013B, V::Ascii(&t("exif-artist")))], vec![], vec![(1, V::Ascii("N")), (0x1B, V::Ascii(&t("gps-method")))])].concat());
    add(b"XMP ", t("xmp").as_bytes());
    add(b"PRVT", t("private-chunk").as_bytes());
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    file
}

#[test]
fn proof_webp() {
    let pl = vec![p("exif-artist", ""), p("gps-method", ""), p("xmp", ""), p("private-chunk", ""), p("icc-name", "Colour profile")];
    run("webp", "Pic.webp", &webp_planted(&pl), &pl, &Options::default());
}

// ---- Office ----------------------------------------------------------------------------------------

fn zip_bytes(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    use std::io::Write;
    let mut c = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut c);
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (n, d) in parts {
            z.start_file(n.as_str(), o).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
    }
    c.into_inner()
}

fn tk(pl: &[Place], n: &str) -> String {
    pl.iter().find(|x| x.name == n).unwrap_or_else(|| panic!("no place {n}")).token.clone()
}

fn jpeg_with_position(pl: &[Place], key: &str) -> Vec<u8> {
    let ex = tiff(vec![(0x013B, V::Ascii(&tk(pl, key)))], vec![], vec![(1, V::Ascii("N")), (0x1B, V::Ascii(&tk(pl, key)))]);
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90).encode_image(&pixels()).unwrap();
    let mut out = vec![0xFF, 0xD8];
    out.extend(seg(0xE1, &[b"Exif\0\0".as_slice(), &ex].concat()));
    out.extend_from_slice(&buf[2..]);
    out
}

fn rels(items: &[(&str, &str, bool)]) -> String {
    let mut s = String::from(r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    for (i, (ty, target, ext)) in items.iter().enumerate() {
        s += &format!(r#"<Relationship Id="rId{}" Type="http://x/{ty}" Target="{target}"{}/>"#, i + 1, if *ext { r#" TargetMode="External""# } else { "" });
    }
    s + "</Relationships>"
}

fn s(x: &str) -> Vec<u8> {
    x.as_bytes().to_vec()
}

fn office_common(pl: &[Place], main: &str, ct_extra: &str) -> Vec<(String, Vec<u8>)> {
    let t = |n: &str| tk(pl, n);
    vec![
        (
            "[Content_Types].xml".into(),
            s(&format!(
                r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="jpeg" ContentType="image/jpeg"/><Default Extension="bin" ContentType="application/octet-stream"/><Override PartName="/{main}" ContentType="m"/>{ct_extra}</Types>"#
            )),
        ),
        (
            "docProps/core.xml".into(),
            s(&format!(
                r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="a" xmlns:dc="b" xmlns:dcterms="c"><dc:creator>{}</dc:creator><cp:lastModifiedBy>{}</cp:lastModifiedBy><dc:title>{}</dc:title><dc:description>{}</dc:description><cp:keywords>{}</cp:keywords></cp:coreProperties>"#,
                t("core-creator"),
                t("core-lastmodby"),
                t("core-title"),
                t("core-desc"),
                t("core-keywords")
            )),
        ),
        (
            "docProps/app.xml".into(),
            s(&format!(
                r#"<?xml version="1.0"?><Properties xmlns="p"><Company>{}</Company><Manager>{}</Manager><Template>{}</Template><HyperlinkBase>{}</HyperlinkBase><TitlesOfParts><vt:vector xmlns:vt="v"><vt:lpstr>{}</vt:lpstr></vt:vector></TitlesOfParts></Properties>"#,
                t("app-company"),
                t("app-manager"),
                t("app-template"),
                t("app-linkbase"),
                t("app-titles")
            )),
        ),
        (
            "docProps/custom.xml".into(),
            s(&format!(r#"<?xml version="1.0"?><Properties xmlns="p"><property name="{}"><lpwstr>{}</lpwstr></property></Properties>"#, t("custom-name"), t("custom-value"))),
        ),
        ("docProps/thumbnail.jpeg".into(), jpeg_with_position(pl, "thumbnail")),
        ("customXml/item1.xml".into(), s(&format!("<x>{}</x>", t("customxml")))),
        ("customXml/_rels/item1.xml.rels".into(), s(&rels(&[]))),
        ("embeddings/oleObject1.bin".into(), s(&t("embedding"))),
        ("printerSettings/printerSettings1.bin".into(), s(&t("printer"))),
    ]
}

fn root_rels(main: &str) -> (String, Vec<u8>) {
    (
        "_rels/.rels".into(),
        s(&rels(&[
            ("officeDocument", main, false),
            ("core-properties", "docProps/core.xml", false),
            ("extended-properties", "docProps/app.xml", false),
            ("custom-properties", "docProps/custom.xml", false),
            ("thumbnail", "docProps/thumbnail.jpeg", false),
            ("customXml", "customXml/item1.xml", false),
        ])),
    )
}

fn docx_places() -> Vec<Place> {
    vec![
        p("core-creator", ""),
        p("core-lastmodby", ""),
        p("core-title", ""),
        p("core-desc", ""),
        p("core-keywords", ""),
        p("app-company", ""),
        p("app-manager", ""),
        p("app-template", ""),
        p("app-linkbase", ""),
        p("app-titles", ""),
        p("custom-name", ""),
        p("custom-value", ""),
        p("thumbnail", ""),
        p("customxml", ""),
        p("embedding", "Embedded"),
        p("printer", ""),
        p("comment-author", ""),
        p("comment-text", ""),
        p("people", ""),
        p("deleted-text", ""),
        p("ins-author", ""),
        p("rsid", ""),
        p("link-path", "Link to a file"),
        p("media-exif", "Photo inside"),
        p("header-author", ""),
    ]
}

fn docx_planted(pl: &[Place]) -> Vec<u8> {
    let t = |n: &str| tk(pl, n);
    let mut parts = office_common(pl, "word/document.xml", r#"<Override PartName="/word/comments.xml" ContentType="c"/>"#);
    parts.push(root_rels("word/document.xml"));
    parts.push((
        "word/_rels/document.xml.rels".into(),
        s(&rels(&[
            ("comments", "comments.xml", false),
            ("people", "people.xml", false),
            ("hyperlink", &format!("file:///C:/Users/{}/Desktop/plan.docx", t("link-path")), true),
            ("image", "media/image1.jpeg", false),
            ("oleObject", "../embeddings/oleObject1.bin", false),
            ("printerSettings", "../printerSettings/printerSettings1.bin", false),
            ("header", "header1.xml", false),
        ])),
    ));
    parts.push(("word/media/image1.jpeg".into(), jpeg_with_position(pl, "media-exif")));
    parts.push((
        "word/comments.xml".into(),
        s(&format!(
            r#"<?xml version="1.0"?><w:comments xmlns:w="w"><w:comment w:id="0" w:author="{}"><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:comment></w:comments>"#,
            t("comment-author"),
            t("comment-text")
        )),
    ));
    parts.push(("word/people.xml".into(), s(&format!(r#"<?xml version="1.0"?><w15:people xmlns:w15="w"><w15:person w15:author="{}"/></w15:people>"#, t("people")))));
    parts.push((
        "word/header1.xml".into(),
        s(&format!(r#"<?xml version="1.0"?><w:hdr xmlns:w="w"><w:p><w:ins w:author="{}"><w:r><w:t>Header</w:t></w:r></w:ins></w:p></w:hdr>"#, t("header-author"))),
    ));
    parts.push((
        "word/document.xml".into(),
        s(&format!(
            r#"<?xml version="1.0"?><w:document xmlns:w="w"><w:body><w:p w:rsidR="{}"><w:commentRangeStart w:id="0"/><w:r><w:t>Visible text.</w:t></w:r><w:commentRangeEnd w:id="0"/><w:del w:author="Bob"><w:r><w:delText>{}</w:delText></w:r></w:del><w:ins w:author="{}"><w:r><w:t>New words.</w:t></w:r></w:ins></w:p></w:body></w:document>"#,
            t("rsid"), t("deleted-text"), t("ins-author")
        )),
    ));
    zip_bytes(&parts)
}

#[test]
fn proof_docx() {
    let pl = docx_places();
    run("docx", "Plan.docx", &docx_planted(&pl), &pl, &Options::default());
}

fn xlsx_places() -> Vec<Place> {
    let mut v: Vec<Place> = docx_places()
        .into_iter()
        .filter(|x| {
            matches!(
                x.name,
                "core-creator"
                    | "core-lastmodby"
                    | "core-title"
                    | "core-desc"
                    | "core-keywords"
                    | "app-company"
                    | "app-manager"
                    | "app-template"
                    | "app-linkbase"
                    | "app-titles"
                    | "custom-name"
                    | "custom-value"
                    | "thumbnail"
                    | "customxml"
                    | "embedding"
                    | "printer"
            )
        })
        .collect();
    v.extend([
        p("keep-visible-cell", ""),
        p("hidden-sheet-name", ""),
        p("hidden-cell", ""),
        p("hidden-sheet-drawing", ""),
        p("hidden-comment", ""),
        p("cell-note", "Cell notes"),
        p("link-path", "Link to a file"),
        p("media-exif", "Photo inside"),
    ]);
    v
}

fn xlsx_planted(pl: &[Place]) -> Vec<u8> {
    let t = |n: &str| tk(pl, n);
    let mut parts =
        office_common(pl, "xl/workbook.xml", r#"<Override PartName="/xl/worksheets/sheet1.xml" ContentType="s"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="s"/>"#);
    parts.push(root_rels("xl/workbook.xml"));
    parts.push(("xl/workbook.xml".into(), s(&format!(r#"<?xml version="1.0"?><workbook xmlns="x" xmlns:r="r"><sheets><sheet name="Public" sheetId="1" r:id="rId1"/><sheet name="{}" sheetId="2" state="hidden" r:id="rId2"/></sheets></workbook>"#, t("hidden-sheet-name")))));
    parts.push((
        "xl/_rels/workbook.xml.rels".into(),
        s(&rels(&[
            ("worksheet", "worksheets/sheet1.xml", false),
            ("worksheet", "worksheets/sheet2.xml", false),
            ("sharedStrings", "sharedStrings.xml", false),
            ("printerSettings", "../printerSettings/printerSettings1.bin", false),
            ("oleObject", "../embeddings/oleObject1.bin", false),
        ])),
    ));
    parts.push((
        "xl/sharedStrings.xml".into(),
        s(&format!(r#"<?xml version="1.0"?><sst xmlns="x"><si><t>{}</t></si><si><t>{}</t></si></sst>"#, t("keep-visible-cell"), t("hidden-cell"))),
    ));
    parts.push((
        "xl/worksheets/sheet1.xml".into(),
        s(r#"<?xml version="1.0"?><worksheet xmlns="x"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row></sheetData><legacyDrawing r:id="rId1" xmlns:r="r"/></worksheet>"#),
    ));
    parts.push((
        "xl/worksheets/_rels/sheet1.xml.rels".into(),
        s(&rels(&[
            ("vmlDrawing", "../drawings/vmlDrawing1.vml", false),
            ("comments", "../comments1.xml", false),
            ("hyperlink", &format!("file:///C:/Users/{}/Desktop/x.xlsx", t("link-path")), true),
            ("drawing", "../drawings/drawing1.xml", false),
        ])),
    ));
    parts.push(("xl/comments1.xml".into(), s(&format!(r#"<?xml version="1.0"?><comments xmlns="x"><authors><author>{}</author></authors></comments>"#, t("cell-note")))));
    parts.push(("xl/drawings/drawing1.xml".into(), s("<d/>")));
    parts.push(("xl/drawings/_rels/drawing1.xml.rels".into(), s(&rels(&[("image", "../media/image1.jpeg", false)]))));
    parts.push(("xl/media/image1.jpeg".into(), jpeg_with_position(pl, "media-exif")));
    parts.push(("xl/drawings/vmlDrawing1.vml".into(), s("<xml/>")));
    parts.push((
        "xl/worksheets/sheet2.xml".into(),
        s(r#"<?xml version="1.0"?><worksheet xmlns="x"><sheetData><row r="1"><c r="A1" t="s"><v>1</v></c></row></sheetData></worksheet>"#),
    ));
    parts.push(("xl/worksheets/_rels/sheet2.xml.rels".into(), s(&rels(&[("drawing", "../drawings/drawing2.xml", false), ("comments", "../comments2.xml", false)]))));
    parts.push(("xl/drawings/drawing2.xml".into(), s(&format!("<d>{}</d>", t("hidden-sheet-drawing")))));
    parts.push(("xl/comments2.xml".into(), s(&format!("<comments>{}</comments>", t("hidden-comment")))));
    zip_bytes(&parts)
}

#[test]
fn proof_xlsx() {
    let pl = xlsx_places();
    run("xlsx", "Book.xlsx", &xlsx_planted(&pl), &pl, &Options::default());
}

fn pptx_places() -> Vec<Place> {
    let mut v: Vec<Place> = docx_places()
        .into_iter()
        .filter(|x| {
            matches!(
                x.name,
                "core-creator"
                    | "core-lastmodby"
                    | "core-title"
                    | "core-desc"
                    | "core-keywords"
                    | "app-company"
                    | "app-manager"
                    | "app-template"
                    | "app-linkbase"
                    | "app-titles"
                    | "custom-name"
                    | "custom-value"
                    | "thumbnail"
                    | "customxml"
                    | "embedding"
                    | "printer"
                    | "link-path"
                    | "media-exif"
            )
        })
        .collect();
    v.extend([p("comment-author", ""), p("comment-text", ""), p("speaker-notes", "Speaker notes"), p("hidden-slide", "Hidden slides"), p("revision-info", "")]);
    v
}

fn pptx_planted(pl: &[Place]) -> Vec<u8> {
    let t = |n: &str| tk(pl, n);
    let mut parts = office_common(pl, "ppt/presentation.xml", r#"<Override PartName="/ppt/slides/slide1.xml" ContentType="s"/>"#);
    parts.push(root_rels("ppt/presentation.xml"));
    parts.push(("ppt/presentation.xml".into(), s(r#"<?xml version="1.0"?><p:presentation xmlns:p="p"/>"#)));
    parts.push((
        "ppt/_rels/presentation.xml.rels".into(),
        s(&rels(&[
            ("slide", "slides/slide1.xml", false),
            ("slide", "slides/slide2.xml", false),
            ("commentAuthors", "commentAuthors.xml", false),
            ("revisionInfo", "revisionInfo.xml", false),
            ("printerSettings", "../printerSettings/printerSettings1.bin", false),
            ("oleObject", "../embeddings/oleObject1.bin", false),
        ])),
    ));
    parts.push(("ppt/slides/slide1.xml".into(), s(r#"<?xml version="1.0"?><p:sld xmlns:p="p"><p:cSld/></p:sld>"#)));
    parts.push(("ppt/slides/slide2.xml".into(), s(&format!(r#"<?xml version="1.0"?><p:sld xmlns:p="p" show="0"><p:cSld><t>{}</t></p:cSld></p:sld>"#, t("hidden-slide")))));
    parts.push((
        "ppt/slides/_rels/slide1.xml.rels".into(),
        s(&rels(&[
            ("comments", "../comments/comment1.xml", false),
            ("notesSlide", "../notesSlides/notesSlide1.xml", false),
            ("hyperlink", &format!("file:///C:/Users/{}/Desktop/x.pptx", t("link-path")), true),
            ("image", "../media/image1.jpeg", false),
        ])),
    ));
    parts.push(("ppt/media/image1.jpeg".into(), jpeg_with_position(pl, "media-exif")));
    parts.push(("ppt/comments/comment1.xml".into(), s(&format!("<p:cmLst xmlns:p=\"p\"><p:cm authorId=\"0\"><p:text>{}</p:text></p:cm></p:cmLst>", t("comment-text")))));
    parts.push(("ppt/commentAuthors.xml".into(), s(&format!("<p:cmAuthorLst xmlns:p=\"p\"><p:cmAuthor name=\"{}\"/></p:cmAuthorLst>", t("comment-author")))));
    parts.push(("ppt/notesSlides/notesSlide1.xml".into(), s(&format!("<n>{}</n>", t("speaker-notes")))));
    parts.push(("ppt/revisionInfo.xml".into(), s(&format!("<r:revInfo xmlns:r=\"r\" lastEditor=\"{}\"/>", t("revision-info")))));
    zip_bytes(&parts)
}

#[test]
fn proof_pptx() {
    let pl = pptx_places();
    run("pptx", "Deck.pptx", &pptx_planted(&pl), &pl, &Options::default());
}

// ---- PDF -------------------------------------------------------------------------------------------

fn pdf_places() -> Vec<Place> {
    vec![
        p("info-author", ""),
        p("info-custom", ""),
        p("info-keywords", ""),
        p("xmp-catalog", ""),
        p("xmp-page", ""),
        p("xmp-form", ""),
        p("xmp-image", ""),
        p("pieceinfo-catalog", ""),
        p("pieceinfo-page", ""),
        p("pieceinfo-form", ""),
        p("aa-page", ""),
        p("thumb", ""),
        p("annot-text", ""),
        p("annot-file", ""),
        p("attachment", ""),
        p("javascript", ""),
        p("openaction", ""),
        p("js-field", "Scripts and program"),
        p("js-link", "Scripts and program"),
        p("launch-link", "Scripts and program"),
        p("js-annot-aa", "Scripts and program"),
        p("image-exif", "Photo inside"),
        p("outline-title", "Bookmarks"),
        p("link-file", "Link to a file"),
        p("form-value", "Filled form"),
        p("xfa", "Form data (XFA)"),
        p("signature-name", "Digital signature"),
        p("text-under-box", "Text under"),
        p("invisible-text", "Invisible text"),
        p("hidden-layer-text", "Hidden layers"),
        p("layer-name", "Layer names"),
        p("orphan-object", ""),
    ]
}

fn pdf_planted(pl: &[Place]) -> Vec<u8> {
    use lopdf::{dictionary, Document, Object, Stream};
    let t = |n: &str| tk(pl, n);
    let st = |x: String| Object::string_literal(x);
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let xmp = |doc: &mut Document, n: &str| {
        doc.add_object(Stream::new(dictionary! { "Type" => "Metadata", "Subtype" => "XML" }, format!("<x:xmpmeta><dc:creator>{}</dc:creator></x:xmpmeta>", tk(pl, n)).into_bytes()))
    };
    let mut jpg = jpeg_with_position(pl, "image-exif");
    let xmp_image = xmp(&mut doc, "xmp-image");
    let xmp_form = xmp(&mut doc, "xmp-form");
    let xmp_page = xmp(&mut doc, "xmp-page");
    let xmp_catalog = xmp(&mut doc, "xmp-catalog");
    let image = {
        let mut s = Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 64, "Height" => 48, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode", "Metadata" => xmp_image },
            std::mem::take(&mut jpg),
        );
        s.allows_compression = false;
        doc.add_object(s)
    };
    let form = doc.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()], "Metadata" => xmp_form, "PieceInfo" => dictionary! { "App" => dictionary! { "Data" => st(t("pieceinfo-form")) } } },
        b"0 0 m".to_vec(),
    ));
    let ocg = doc.add_object(dictionary! { "Type" => "OCG", "Name" => st(t("layer-name")) });
    let content = format!(
        "BT /F1 12 Tf 50 700 Td (Visible report text) Tj ET BT /F1 12 Tf 50 600 Td ({}) Tj ET 0 0 0 rg 40 590 300 30 re f BT 3 Tr /F1 12 Tf 50 500 Td ({}) Tj ET /OC /oc1 BDC BT /F1 12 Tf 50 400 Td ({}) Tj ET EMC /Im1 Do /Fm1 Do",
        t("text-under-box"),
        t("invisible-text"),
        t("hidden-layer-text")
    );
    let mut cs = Stream::new(dictionary! {}, content.into_bytes());
    cs.compress().unwrap();
    let content = doc.add_object(cs);
    let thumb = doc.add_object(Stream::new(dictionary! { "Width" => 1, "Height" => 1, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8 }, t("thumb").into_bytes()));
    let note = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Text", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "T" => st(t("annot-text")), "Contents" => st("note".into()) });
    let afile = doc.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, t("annot-file").into_bytes()));
    let aspec = doc.add_object(dictionary! { "Type" => "Filespec", "F" => st("a.txt".into()), "EF" => dictionary! { "F" => afile } });
    let fatt = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "FileAttachment", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "FS" => aspec });
    let link = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "A" => dictionary! { "S" => "URI", "URI" => st(format!("file:///C:/Users/{}/Desktop/a.pdf", t("link-file"))) } });
    let field = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => st("f1".into()), "V" => st(t("form-value")), "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "AA" => dictionary! { "K" => dictionary! { "S" => "JavaScript", "JS" => st(t("js-field")) } } });
    let jslink = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "A" => dictionary! { "S" => "JavaScript", "JS" => st(t("js-link")) } });
    let launch = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "A" => dictionary! { "S" => "Launch", "F" => st(format!("C:\\Users\\{}\\run.exe", t("launch-link"))) } });
    let aa_annot = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Square", "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()], "AA" => dictionary! { "E" => dictionary! { "S" => "JavaScript", "JS" => st(t("js-annot-aa")) } } });
    let sig = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => st("s1".into()), "Rect" => vec![0.into(), 0.into(), 0.into(), 0.into()], "V" => dictionary! { "Type" => "Sig", "Filter" => "Adobe.PPKLite", "Name" => st(t("signature-name")) } });
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content, "Thumb" => thumb, "Metadata" => xmp_page,
        "PieceInfo" => dictionary! { "App" => dictionary! { "Data" => st(t("pieceinfo-page")) } },
        "AA" => dictionary! { "O" => dictionary! { "S" => "JavaScript", "JS" => st(t("aa-page")) } },
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font }, "XObject" => dictionary! { "Im1" => image, "Fm1" => form }, "Properties" => dictionary! { "oc1" => ocg } },
        "Annots" => vec![note.into(), fatt.into(), link.into(), field.into(), sig.into(), jslink.into(), launch.into(), aa_annot.into()],
    });
    doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
    let efile = doc.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, t("attachment").into_bytes()));
    let spec = doc.add_object(dictionary! { "Type" => "Filespec", "F" => st("secret.txt".into()), "EF" => dictionary! { "F" => efile } });
    let xfa = doc.add_object(Stream::new(dictionary! {}, format!("<xdp>{}</xdp>", t("xfa")).into_bytes()));
    let outline_item = doc.new_object_id();
    let outlines = doc.add_object(dictionary! { "Type" => "Outlines", "First" => outline_item, "Last" => outline_item, "Count" => 1 });
    doc.objects.insert(outline_item, Object::Dictionary(dictionary! { "Title" => st(t("outline-title")), "Parent" => outlines }));
    doc.add_object(Stream::new(dictionary! {}, t("orphan-object").into_bytes()));
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages, "Metadata" => xmp_catalog, "Outlines" => outlines,
        "PieceInfo" => dictionary! { "App" => dictionary! { "Data" => st(t("pieceinfo-catalog")) } },
        "OpenAction" => dictionary! { "S" => "JavaScript", "JS" => st(t("openaction")) },
        "AcroForm" => dictionary! { "Fields" => vec![field.into(), sig.into()], "XFA" => xfa },
        "OCProperties" => dictionary! { "OCGs" => vec![ocg.into()], "D" => dictionary! { "OFF" => vec![ocg.into()] } },
        "Names" => dictionary! {
            "EmbeddedFiles" => dictionary! { "Names" => vec![st("secret.txt".into()), spec.into()] },
            "JavaScript" => dictionary! { "Names" => vec![st("js".into()), dictionary! { "S" => "JavaScript", "JS" => st(t("javascript")) }.into()] },
        },
    });
    let info = doc.add_object(
        dictionary! { "Author" => st(t("info-author")), "Keywords" => st(t("info-keywords")), "ProjectCode" => st(t("info-custom")), "Producer" => st("EditorX".into()) },
    );
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    let mut out = Vec::new();
    doc.save_modern(&mut out).unwrap();
    out
}

#[test]
fn proof_pdf() {
    let pl = pdf_places();
    run("pdf", "Report.pdf", &pdf_planted(&pl), &pl, &Options::default());
}

#[test]
fn proof_office_notes_go_when_asked() {
    let (xp, pp) = (xlsx_places(), pptx_places());
    for (fmt, file, bytes, pl, token) in [("xlsx", "Book.xlsx", xlsx_planted(&xp), &xp, "cell-note"), ("pptx", "Deck.pptx", pptx_planted(&pp), &pp, "speaker-notes")] {
        let t = pl.iter().find(|x| x.name == token).unwrap().token.clone();
        let d = TestDir::new(&format!("proof-notes-{fmt}"));
        let src = d.join(file);
        std::fs::write(&src, &bytes).unwrap();
        let kept = std::fs::read(&clean(&src, &Options::default()).unwrap().output).unwrap();
        assert!(indep::contains(&kept, &t), "{fmt}: notes stay by default");
        let gone = clean(&src, &Options { remove_notes: true, ..Default::default() }).unwrap();
        assert!(!indep::contains(&std::fs::read(&gone.output).unwrap(), &t), "{fmt}: notes go when asked");
        assert!(gone.removed.iter().any(|x| x.kind == "notes"), "{fmt}: the removal is listed");
    }
}

#[test]
fn proof_pdf_keeping_markup() {
    let pl = pdf_places();
    run("pdf", "Report.pdf", &pdf_planted(&pl), &pl, &Options { keep_markup: true, ..Default::default() });
}

// ---- sound and video -------------------------------------------------------------------------------

fn media_places() -> Vec<Place> {
    vec![
        p("title", ""),
        p("artist", ""),
        p("comment", ""),
        p("location", ""),
        p("creation", ""),
        p("stream-handler", ""),
        p("stream-tag", ""),
        p("chapter", ""),
        p("cover", ""),
        p("attachment", ""),
        p("sei-user-data", "Video stream notes"),
        p("data-track", "Data track"),
    ]
}

#[test]
fn proof_media() {
    let pl = media_places();
    let t = |n: &str| tk(&pl, n);
    let d = TestDir::new("proof-media-src");
    let meta = d.join("meta.txt");
    std::fs::write(&meta, format!(";FFMETADATA1\ntitle={}\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle={}\n", t("title"), t("chapter"))).unwrap();
    let cover = d.join("cover.jpg");
    std::fs::write(&cover, jpeg_with_position(&pl, "cover")).unwrap();
    let att = d.join("att.txt");
    std::fs::write(&att, t("attachment")).unwrap();
    let gps = d.join("gps.bin");
    std::fs::write(&gps, t("data-track")).unwrap();
    // mp4: tags, handler names, a cover picture, a user-data note in the video stream
    let mp4 = d.join("Clip.mp4");
    let sei = format!("h264_metadata=sei_user_data=086f3693-b7b3-4f2c-9653-21492feee5b8+{}", t("sei-user-data"));
    ffm(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-i",
        meta.to_str().unwrap(),
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map_metadata",
        "2",
        "-map_chapters",
        "2",
        "-t",
        "1",
        "-shortest",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+use_metadata_tags",
        "-c:v:0",
        "libx264",
        "-bsf:v:0",
        &sei,
        "-metadata",
        &format!("artist={}", t("artist")),
        "-metadata",
        &format!("comment={}", t("comment")),
        "-metadata",
        &format!("location=+10.7769+106.7009/{}", t("location")),
        "-metadata",
        &format!("creation_time=2026-05-01T10:20:30Z{}", ""),
        "-metadata:s:v:0",
        &format!("handler_name={}", t("stream-handler")),
        mp4.to_str().unwrap(),
    ]);
    let bytes = std::fs::read(&mp4).unwrap();
    let mut places: Vec<Place> = ["title", "artist", "comment", "location", "stream-handler", "chapter", "sei-user-data"]
        .iter()
        .map(|n| pl.iter().find(|x| x.name == *n).unwrap())
        .map(|x| Place { name: x.name, token: x.token.clone(), stays: x.stays })
        .collect();
    run("mp4", "Clip.mp4", &bytes, &places, &Options::default());
    // mp3 with a cover picture that has its own details
    let mp3 = d.join("Song.mp3");
    ffm(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-i",
        cover.to_str().unwrap(),
        "-map",
        "0:a",
        "-map",
        "1:v",
        "-t",
        "1",
        "-c:v",
        "copy",
        "-id3v2_version",
        "3",
        "-metadata",
        &format!("artist={}", t("artist")),
        mp3.to_str().unwrap(),
    ]);
    let places3: Vec<Place> =
        ["artist", "cover"].iter().map(|n| pl.iter().find(|x| x.name == *n).unwrap()).map(|x| Place { name: x.name, token: x.token.clone(), stays: x.stays }).collect();
    run("mp3", "Song.mp3", &std::fs::read(&mp3).unwrap(), &places3, &Options::default());
    // matroska: attachment, a chapter, a tag, a data-like track
    let mkv = d.join("Clip.mkv");
    ffm(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440",
        "-i",
        meta.to_str().unwrap(),
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-map_metadata",
        "2",
        "-map_chapters",
        "2",
        "-metadata:s:a:0",
        &format!("comment={}", t("stream-tag")),
        "-attach",
        att.to_str().unwrap(),
        "-metadata:s:t",
        "mimetype=text/plain",
        "-t",
        "1",
        "-shortest",
        "-pix_fmt",
        "yuv420p",
        "-metadata",
        &format!("artist={}", t("artist")),
        mkv.to_str().unwrap(),
    ]);
    places = ["title", "artist", "chapter", "attachment", "stream-tag"]
        .iter()
        .map(|n| pl.iter().find(|x| x.name == *n).unwrap())
        .map(|x| Place { name: x.name, token: x.token.clone(), stays: x.stays })
        .collect();
    run("mkv", "Clip.mkv", &std::fs::read(&mkv).unwrap(), &places, &Options::default());
    let _ = (gps, creation_unused());
}

fn creation_unused() {}

fn ffm(args: &[&str]) {
    let o = std::process::Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).output().unwrap();
    assert!(o.status.success(), "sample generation failed: {}", String::from_utf8_lossy(&o.stderr));
}

// ---- choices and limits ----------------------------------------------------------------------------

fn pdf_with_markup() -> Vec<u8> {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let content = doc.add_object(Stream::new(dictionary! {}, b"0 0 m".to_vec()));
    let r = || vec![0.into(), 0.into(), 10.into(), 10.into()];
    let ink = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Ink", "Rect" => r(), "T" => Object::string_literal("ZQXinkauthorQ"), "InkList" => vec![Object::Array(vec![1.into(), 1.into(), 5.into(), 5.into()])] });
    let note = doc.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Text", "Rect" => r(), "T" => Object::string_literal("ZQXnoteauthorQ"), "Contents" => Object::string_literal("ZQXnotetextQ") });
    let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => r(), "Contents" => content, "Annots" => vec![ink.into(), note.into()] });
    doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn drawings_and_stamps_are_counted_and_kept_only_when_asked() {
    let d = TestDir::new("clean-markup");
    let src = d.join("Signed.pdf");
    std::fs::write(&src, pdf_with_markup()).unwrap();
    let r = read(&src).unwrap();
    assert!(r.findings.iter().any(|x| x.label == "Drawings, stamps and typed notes" && x.detail.starts_with("1 ")), "{:?}", r.findings);
    let gone = clean(&src, &Options::default()).unwrap();
    let out = std::fs::read(&gone.output).unwrap();
    assert!(!indep::contains(&out, "/Ink") && !indep::contains(&out, "ZQXnotetextQ"), "markup is removed by default");
    let kept = clean(&src, &Options { keep_markup: true, ..Default::default() }).unwrap();
    let out = std::fs::read(&kept.output).unwrap();
    assert!(indep::contains(&out, "/Ink"), "the drawing is kept");
    assert!(!indep::contains(&out, "ZQXinkauthorQ") && !indep::contains(&out, "ZQXnoteauthorQ"), "but not who made it");
}

#[test]
fn covering_a_picture_keeps_its_colour_profile_and_refuses_animated_ones() {
    let d = TestDir::new("clean-cover-profile");
    let pl = vec![p("icc-name", "Colour profile")];
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 90).encode_image(&pixels()).unwrap();
    let mut jpg = vec![0xFF, 0xD8];
    jpg.extend(seg(0xE2, &[b"ICC_PROFILE\0\x01\x01".as_slice(), &icc("Display P3 test profile")].concat()));
    jpg.extend_from_slice(&buf[2..]);
    let src = d.join("P3.jpg");
    std::fs::write(&src, &jpg).unwrap();
    let o = Options { boxes: vec![CoverBox { rect: [0.1, 0.1, 0.3, 0.3], style: "fill".into() }], ..Default::default() };
    let done = clean(&src, &o).unwrap();
    let out = std::fs::read(&done.output).unwrap();
    assert!(indep::contains(&out, "Display P3 test profile"), "the profile is still there, so the colours are the same");
    let _ = pl;
    // a WebP with a profile: covering writes it as a plain lossless WebP, so the extended header is built around it again
    let enc = webp::Encoder::from_rgb(pixels().as_raw(), 64, 48).encode_lossless().to_vec();
    let with_icc = || {
        let mut body = b"WEBP".to_vec();
        let ic = icc("Display P3 webp profile");
        body.extend_from_slice(b"VP8X\x0a\0\0\0\x20\0\0\0\x3f\0\0\x2f\0\0");
        body.extend_from_slice(b"ICCP");
        body.extend_from_slice(&(ic.len() as u32).to_le_bytes());
        body.extend_from_slice(&ic);
        if ic.len() & 1 == 1 {
            body.push(0);
        }
        body.extend_from_slice(&enc[12..]);
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&(body.len() as u32).to_le_bytes());
        file.extend_from_slice(&body);
        file
    };
    let src = d.join("P3.webp");
    std::fs::write(&src, with_icc()).unwrap();
    let out = std::fs::read(&clean(&src, &o).unwrap().output).unwrap();
    assert!(indep::contains(&out, "Display P3 webp profile"), "a covered WebP keeps its colour profile");
    let dec = webp::Decoder::new(&out).decode().expect("the covered WebP opens again");
    assert_eq!((dec.width(), dec.height()), (64, 48));
    // animated WebP
    let enc = webp::Encoder::from_rgb(pixels().as_raw(), 64, 48).encode_lossless().to_vec();
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(b"VP8X\x0a\0\0\0\x12\0\0\0\x3f\0\0\x2f\0\0");
    body.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
    body.extend_from_slice(&enc[12..]);
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    let src = d.join("Anim.webp");
    std::fs::write(&src, &file).unwrap();
    let e = clean(&src, &o).unwrap_err().to_string();
    assert!(e.contains("animated"), "{e}");
}

/// Cleans every file of a folder (for the render comparison outside the repo): ROTAE_CLEAN_IN and ROTAE_CLEAN_OUT name the folders.
#[test]
#[ignore]
fn clean_a_folder_for_the_render_comparison() {
    let (Ok(inp), Ok(out)) = (std::env::var("ROTAE_CLEAN_IN"), std::env::var("ROTAE_CLEAN_OUT")) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let d = TestDir::new("clean-folder");
    let mut log = String::new();
    let mut names: Vec<_> = std::fs::read_dir(&inp).unwrap().flatten().map(|e| e.path()).collect();
    names.sort();
    for p in names {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let src = d.join(&name);
        std::fs::copy(&p, &src).unwrap();
        // drawings and stamps are kept here: removing them changes the page on purpose
        match clean(&src, &Options { keep_markup: true, ..Default::default() }) {
            Ok(done) => {
                std::fs::copy(&done.output, format!("{out}/{name}")).unwrap();
                log += &format!("OK {name} removed={} stays={}\n", done.removed.len(), done.after.findings.len());
            }
            Err(e) => log += &format!("ERR {name} {e:#}\n"),
        }
    }
    std::fs::write(format!("{out}/_log.txt"), log).unwrap();
}
