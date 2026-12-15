//! JPEG, PNG and WebP: reading what a picture carries besides its pixels, and writing it again without
//! re-encoding (the pixels are copied byte for byte). Only the display orientation is kept, as a tiny
//! EXIF block, because dropping it would turn the picture on its side.

use super::{f, Finding, Options, Report};
use anyhow::{bail, Result};

const EXIF_HEAD: &[u8] = b"Exif\0\0";
const XMP_HEAD: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

// ---- EXIF ------------------------------------------------------------------------------------------

/// Findings from a TIFF-structured EXIF block (without the "Exif\0\0" prefix), and its orientation.
fn exif_findings(tiff: &[u8]) -> (Vec<Finding>, u32) {
    use exif::{In, Tag, Value};
    let Ok(ex) = exif::Reader::new().read_raw(tiff.to_vec()) else {
        return (vec![f("other", "Picture details", "an EXIF block that could not be read", true)], 1);
    };
    let orientation = ex.get_field(Tag::Orientation, In::PRIMARY).and_then(|x| x.value.get_uint(0)).unwrap_or(1);
    let text = |t: Tag| -> Option<String> {
        ex.fields()
            .find(|x| x.tag == t && x.ifd_num == In::PRIMARY)
            .map(|x| x.display_value().with_unit(&ex).to_string().trim_matches('"').trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let mut out = Vec::new();
    let rat = |t: Tag| -> Option<f64> {
        match &ex.fields().find(|x| x.tag == t)?.value {
            Value::Rational(v) if v.len() >= 3 => Some(v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0),
            _ => None,
        }
    };
    let gps = ex.fields().any(|x| matches!(x.tag, Tag::GPSLatitude | Tag::GPSLongitude | Tag::GPSAltitude | Tag::GPSImgDirection | Tag::GPSDestLatitude));
    if gps {
        let sign = |t: Tag, neg: &str| ex.fields().find(|x| x.tag == t).map(|x| x.display_value().to_string().contains(neg)).unwrap_or(false);
        let detail = match (rat(Tag::GPSLatitude), rat(Tag::GPSLongitude)) {
            (Some(a), Some(b)) => format!("{:.5}, {:.5}", if sign(Tag::GPSLatitudeRef, "S") { -a } else { a }, if sign(Tag::GPSLongitudeRef, "W") { -b } else { b }),
            _ => "the place where it was taken".into(),
        };
        out.push(f("location", "GPS position", detail, true));
    }
    for (tag, kind, label) in [
        (Tag::Make, "device", "Camera make"),
        (Tag::Model, "device", "Camera model"),
        (Tag::LensModel, "device", "Lens"),
        (Tag::BodySerialNumber, "device", "Camera serial number"),
        (Tag::LensSerialNumber, "device", "Lens serial number"),
        (Tag::CameraOwnerName, "person", "Owner"),
        (Tag::Artist, "person", "Artist"),
        (Tag::Copyright, "person", "Copyright"),
        (Tag::ImageDescription, "comment", "Description"),
        (Tag::UserComment, "comment", "Comment"),
        (Tag::ImageUniqueID, "other", "Unique picture id"),
        (Tag::Software, "software", "Software"),
        (Tag::DateTimeOriginal, "time", "Time taken"),
        (Tag::DateTimeDigitized, "time", "Time digitised"),
        (Tag::DateTime, "time", "Time changed"),
    ] {
        if let Some(v) = text(tag) {
            out.push(f(kind, label, v, true));
        }
    }
    if ex.fields().any(|x| x.ifd_num == In::THUMBNAIL) {
        out.push(f("thumbnail", "Small preview picture", "a second, smaller copy of the picture", true));
    }
    let known = out.len();
    let other = ex
        .fields()
        .filter(|x| {
            x.ifd_num == In::PRIMARY
                && !matches!(
                    x.tag,
                    Tag::Orientation
                        | Tag::XResolution
                        | Tag::YResolution
                        | Tag::ResolutionUnit
                        | Tag::ColorSpace
                        | Tag::ExifVersion
                        | Tag::PixelXDimension
                        | Tag::PixelYDimension
                        | Tag::YCbCrPositioning
                        | Tag::ComponentsConfiguration
                        | Tag::FlashpixVersion
                )
        })
        .count();
    if other > 0 && known == 0 {
        out.push(f("device", "Camera settings", format!("{other} more EXIF fields (exposure, focus, ...)"), true));
    }
    (out, orientation)
}

/// A minimal big-endian EXIF block holding only the display orientation.
fn orientation_exif(o: u32) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend_from_slice(b"MM\0*\0\0\0\x08");
    t.extend_from_slice(&[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, o as u8, 0, 0, 0, 0, 0, 0]);
    t
}

fn xmp_findings(x: &[u8]) -> Finding {
    let s = String::from_utf8_lossy(x);
    let mut hints = Vec::new();
    for (tag, name) in [
        ("dc:creator", "creator"),
        ("xmp:CreatorTool", "tool"),
        ("photoshop:Credit", "credit"),
        ("Iptc4xmpCore:Location", "location"),
        ("exif:GPSLatitude", "GPS"),
        ("xmpMM:DocumentID", "document id"),
    ] {
        if s.contains(tag) {
            hints.push(name);
        }
    }
    f("other", "Extended information (XMP)", if hints.is_empty() { format!("{} bytes", x.len()) } else { format!("{} bytes, with {}", x.len(), hints.join(", ")) }, true)
}

// ---- JPEG ------------------------------------------------------------------------------------------

struct Seg {
    marker: u8,
    start: usize,
    end: usize,
}

/// The marker segments up to the end of the picture, and where the picture ends.
fn jpeg_segments(d: &[u8]) -> Result<(Vec<Seg>, usize)> {
    if d.len() < 4 || d[0] != 0xFF || d[1] != 0xD8 {
        bail!("not a JPEG picture");
    }
    let mut segs = Vec::new();
    let mut i = 2;
    while i + 2 <= d.len() {
        if d[i] != 0xFF {
            bail!("damaged JPEG picture");
        }
        let m = d[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xD9 {
            return Ok((segs, i + 2));
        }
        if m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        if i + 4 > d.len() {
            break;
        }
        let len = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        if len < 2 || i + 2 + len > d.len() {
            bail!("damaged JPEG picture");
        }
        let end = i + 2 + len;
        segs.push(Seg { marker: m, start: i, end });
        i = end;
        if m == 0xDA {
            while i + 1 < d.len() && !(d[i] == 0xFF && d[i + 1] != 0x00 && !(0xD0..=0xD7).contains(&d[i + 1])) {
                i += 1;
            }
        }
    }
    // cut short: the picture data ends where the file does
    Ok((segs, d.len()))
}

fn payload<'a>(d: &'a [u8], s: &Seg) -> &'a [u8] {
    &d[s.start + 4..s.end]
}

/// The name an ICC colour profile gives itself ("desc" tag), which can name the monitor or the program that made it.
fn icc_name(p: &[u8]) -> Option<String> {
    let n = u32::from_be_bytes(p.get(128..132)?.try_into().ok()?) as usize;
    for i in 0..n.min(200) {
        let e = p.get(132 + i * 12..144 + i * 12)?;
        if &e[0..4] != b"desc" {
            continue;
        }
        let off = u32::from_be_bytes(e[4..8].try_into().ok()?) as usize;
        let tag = p.get(off..)?;
        let s = match tag.get(0..4)? {
            b"desc" => {
                let len = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
                String::from_utf8_lossy(tag.get(12..12 + len.min(256))?).trim_end_matches('\0').to_string()
            }
            b"mluc" => {
                let len = u32::from_be_bytes(tag.get(20..24)?.try_into().ok()?) as usize;
                let o2 = u32::from_be_bytes(tag.get(24..28)?.try_into().ok()?) as usize;
                let u: Vec<u16> = tag.get(o2..o2 + len.min(512))?.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            }
            _ => return None,
        };
        return Some(s.trim().to_string()).filter(|s| !s.is_empty());
    }
    None
}

/// A colour profile finding when the profile's name is not one of the common public ones. The profile stays
/// in the copy (removing it would change the colours), so this is shown, not removed.
fn icc_finding(names: &[String]) -> Option<Finding> {
    const COMMON: &[&str] = &[
        "srgb",
        "display p3",
        "adobe rgb",
        "prophoto",
        "rec. 709",
        "rec. 2020",
        "rec.709",
        "rec.2020",
        "generic rgb",
        "generic gray",
        "gray gamma",
        "dot gain",
        "apple rgb",
        "color lcd",
    ];
    let odd: Vec<&String> = names.iter().filter(|n| !COMMON.iter().any(|c| n.to_ascii_lowercase().contains(c))).collect();
    if odd.is_empty() {
        return None;
    }
    Some(f("device", "Colour profile name", odd.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ") + " (kept: removing it would change the colours)", false))
}

/// ICC profile bytes of a JPEG: the APP2 pieces in order.
fn jpeg_icc(d: &[u8], segs: &[Seg]) -> Vec<u8> {
    let mut parts: Vec<(u8, &[u8])> =
        segs.iter().filter(|s| s.marker == 0xE2).map(|s| payload(d, s)).filter(|p| p.starts_with(b"ICC_PROFILE\0") && p.len() > 14).map(|p| (p[12], &p[14..])).collect();
    parts.sort_by_key(|x| x.0);
    parts.into_iter().flat_map(|x| x.1.iter().copied()).collect()
}

fn read_jpeg(d: &[u8]) -> Result<Report> {
    let (segs, end) = jpeg_segments(d)?;
    let mut out = Vec::new();
    let mut orientation = 1;
    for s in &segs {
        let p = payload(d, s);
        match s.marker {
            0xE0 if p.starts_with(b"JFIF\0") && p.len() > 13 && (p[12] != 0 || p[13] != 0) => out.push(f("thumbnail", "Small preview picture", "inside the JFIF header", true)),
            0xE0 if p.starts_with(b"JFXX") => out.push(f("thumbnail", "Small preview picture", "JFIF extension", true)),
            0xE1 if p.starts_with(EXIF_HEAD) => {
                let (v, o) = exif_findings(&p[EXIF_HEAD.len()..]);
                orientation = o;
                out.extend(v);
            }
            0xE1 if p.starts_with(XMP_HEAD) => out.push(xmp_findings(&p[XMP_HEAD.len()..])),
            0xE1 => out.push(f("other", "Unknown block", "APP1", true)),
            0xE2 if p.starts_with(b"ICC_PROFILE\0") => {}
            0xE2 => out.push(f("other", "Unknown block", format!("{} bytes (APP2: preview or multi-picture data)", p.len()), true)),
            0xEB if p.starts_with(b"JP") => out.push(f("credentials", "Content Credentials (C2PA)", "who made or changed the picture, signed", true)),
            0xED => out.push(f("person", "Caption and credit (IPTC)", format!("{} bytes", p.len()), true)),
            0xFE => out.push(f("comment", "Comment", String::from_utf8_lossy(p).trim().to_string(), true)),
            0xEE if p.starts_with(b"Adobe") => {}
            0xE3..=0xEF => out.push(f("other", "Unknown block", format!("APP{} {} bytes", s.marker - 0xE0, p.len()), true)),
            _ => {}
        }
    }
    let _ = orientation;
    if let Some(x) = icc_name(&jpeg_icc(d, &segs)).and_then(|n| icc_finding(&[n])) {
        out.push(x);
    }
    if d.len() > end + 2 {
        out.push(f("hidden", "Data after the picture", format!("{} bytes (phones put a second picture or a video there)", d.len() - end), true));
    }
    Ok(Report { format: "JPEG".into(), findings: out, ..Default::default() })
}

pub(super) fn clean_jpeg(d: &[u8], o: &Options) -> Result<Vec<u8>> {
    let (segs, _) = jpeg_segments(d)?;
    let mut orientation = 1;
    for s in &segs {
        let p = payload(d, s);
        if s.marker == 0xE1 && p.starts_with(EXIF_HEAD) {
            orientation = exif_findings(&p[EXIF_HEAD.len()..]).1;
        }
    }
    let mut out = vec![0xFF, 0xD8];
    let mut i;
    for s in &segs {
        let p = payload(d, s);
        let keep = match s.marker {
            0xE0 => p.starts_with(b"JFIF\0"),
            0xEB => p.starts_with(b"JP") && !o.remove_credentials,
            0xE1 | 0xE3..=0xED | 0xEF | 0xFE => false,
            0xE2 => p.starts_with(b"ICC_PROFILE\0"),
            0xEE => p.starts_with(b"Adobe"),
            _ => true,
        };
        if s.marker == 0xE0 && keep && p.len() > 13 {
            // JFIF header without its thumbnail
            let mut h = d[s.start..s.start + 4 + 14].to_vec();
            h[2] = 0;
            h[3] = 16;
            h[4 + 12] = 0;
            h[4 + 13] = 0;
            out.extend_from_slice(&h);
        } else if keep {
            out.extend_from_slice(&d[s.start..s.end]);
        }
        i = s.end;
        if s.marker == 0xDA {
            // the entropy-coded data and any restart markers up to the next real marker
            let start = i;
            while i + 1 < d.len() && !(d[i] == 0xFF && d[i + 1] != 0x00 && !(0xD0..=0xD7).contains(&d[i + 1])) {
                i += 1;
            }
            out.extend_from_slice(&d[start..i]);
        }
    }
    // the orientation block goes right after SOI/JFIF: find that spot in what was written
    if orientation > 1 && orientation <= 8 {
        let mut at = 2;
        if out.len() > 4 && out[2] == 0xFF && out[3] == 0xE0 {
            at = 4 + u16::from_be_bytes([out[4], out[5]]) as usize;
        }
        let t = orientation_exif(orientation);
        let len = (2 + EXIF_HEAD.len() + t.len()) as u16;
        let mut blk = vec![0xFF, 0xE1];
        blk.extend_from_slice(&len.to_be_bytes());
        blk.extend_from_slice(EXIF_HEAD);
        blk.extend_from_slice(&t);
        out.splice(at..at, blk);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    Ok(out)
}

// ---- PNG -------------------------------------------------------------------------------------------

const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";

struct Chunk<'a> {
    kind: [u8; 4],
    data: &'a [u8],
    raw: &'a [u8],
}

fn png_chunks(d: &[u8]) -> Result<(Vec<Chunk<'_>>, usize)> {
    if !d.starts_with(PNG_SIG) {
        bail!("not a PNG picture");
    }
    let mut i = 8;
    let mut v = Vec::new();
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        if len > 0x7FFF_FFFF || i + 12 + len > d.len() {
            bail!("damaged PNG picture");
        }
        let kind: [u8; 4] = d[i + 4..i + 8].try_into().unwrap();
        v.push(Chunk { kind, data: &d[i + 8..i + 8 + len], raw: &d[i..i + 12 + len] });
        i += 12 + len;
        if &kind == b"IEND" {
            return Ok((v, i));
        }
    }
    bail!("damaged PNG picture")
}

const PNG_KEEP: &[&[u8; 4]] =
    &[b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"sBIT", b"bKGD", b"pHYs", b"acTL", b"fcTL", b"fdAT", b"cICP", b"mDCV", b"cLLI"];

fn read_png(d: &[u8]) -> Result<Report> {
    let (chunks, end) = png_chunks(d)?;
    let mut out = Vec::new();
    for c in &chunks {
        let name = String::from_utf8_lossy(&c.kind).to_string();
        match &c.kind {
            b"tEXt" | b"zTXt" | b"iTXt" => {
                let key = c.data.split(|b| *b == 0).next().map(|k| String::from_utf8_lossy(k).to_string()).unwrap_or_default();
                if key == "XML:com.adobe.xmp" {
                    out.push(xmp_findings(c.data));
                } else if &c.kind == b"tEXt" {
                    let val = c.data.splitn(2, |b| *b == 0).nth(1).map(|v| String::from_utf8_lossy(v).to_string()).unwrap_or_default();
                    let kind = match key.as_str() {
                        "Author" | "Copyright" => "person",
                        "Software" => "software",
                        "Creation Time" => "time",
                        "Comment" | "Description" | "Title" => "comment",
                        _ => "other",
                    };
                    out.push(f(kind, &format!("Text note: {key}"), val, true));
                } else {
                    out.push(f("comment", &format!("Text note: {key}"), "packed text", true));
                }
            }
            b"iCCP" => {
                let name = c.data.split(|b| *b == 0).next().map(|k| String::from_utf8_lossy(k).to_string()).unwrap_or_default();
                let mut names = vec![name.clone()];
                if let Some(z) = c.data.get(name.len() + 2..) {
                    let mut prof = Vec::new();
                    use std::io::Read;
                    if flate2::read::ZlibDecoder::new(z).take(1 << 22).read_to_end(&mut prof).is_ok() {
                        names.extend(icc_name(&prof));
                    }
                }
                out.extend(icc_finding(&names));
            }
            b"eXIf" => out.extend(exif_findings(c.data).0),
            b"tIME" => out.push(f("time", "Time last changed", "stored in the file", true)),
            b"caBX" => out.push(f("credentials", "Content Credentials (C2PA)", "who made or changed the picture, signed", true)),
            k if PNG_KEEP.contains(&k) => {}
            _ => out.push(f("other", "Unknown block", name, true)),
        }
    }
    if d.len() > end {
        out.push(f("hidden", "Data after the picture", format!("{} bytes", d.len() - end), true));
    }
    Ok(Report { format: "PNG".into(), findings: out, ..Default::default() })
}

fn clean_png(d: &[u8], o: &Options) -> Result<Vec<u8>> {
    let (chunks, _) = png_chunks(d)?;
    let mut orientation = 1;
    for c in &chunks {
        if &c.kind == b"eXIf" {
            orientation = exif_findings(c.data).1;
        }
    }
    let mut out = PNG_SIG.to_vec();
    for c in &chunks {
        if &c.kind == b"IEND" && orientation > 1 && orientation <= 8 {
            let t = orientation_exif(orientation);
            out.extend_from_slice(&png_chunk(b"eXIf", &t));
        }
        if PNG_KEEP.contains(&&c.kind) || (&c.kind == b"caBX" && !o.remove_credentials) {
            out.extend_from_slice(c.raw);
        }
    }
    Ok(out)
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = (data.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(data);
    let mut crc = 0xFFFF_FFFFu32;
    for b in kind.iter().chain(data) {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    v.extend_from_slice(&(!crc).to_be_bytes());
    v
}

// ---- WebP ------------------------------------------------------------------------------------------

fn webp_chunks(d: &[u8]) -> Result<Vec<(&[u8], usize, usize)>> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        bail!("not a WebP picture");
    }
    let mut v = Vec::new();
    let mut i = 12;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes(d[i + 4..i + 8].try_into().unwrap()) as usize;
        let end = i + 8 + len + (len & 1);
        if end > d.len() + (len & 1) || i + 8 + len > d.len() {
            bail!("damaged WebP picture");
        }
        v.push((&d[i..i + 4], i, end.min(d.len())));
        i = end;
    }
    Ok(v)
}

fn read_webp(d: &[u8]) -> Result<Report> {
    let mut out = Vec::new();
    for (k, s, e) in webp_chunks(d)? {
        match k {
            b"EXIF" => {
                let p = &d[s + 8..e];
                let p = p.strip_prefix(EXIF_HEAD).unwrap_or(p);
                out.extend(exif_findings(p).0);
            }
            b"XMP " => out.push(xmp_findings(&d[s + 8..e])),
            b"C2PA" => out.push(f("credentials", "Content Credentials (C2PA)", "who made or changed the picture, signed", true)),
            b"ICCP" => out.extend(icc_name(&d[s + 8..e]).and_then(|n| icc_finding(&[n]))),
            b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" => {}
            other => out.push(f("other", "Unknown block", String::from_utf8_lossy(other).to_string(), true)),
        }
    }
    Ok(Report { format: "WebP".into(), findings: out, ..Default::default() })
}

fn clean_webp(d: &[u8], o: &Options) -> Result<Vec<u8>> {
    let chunks = webp_chunks(d)?;
    let mut orientation = 1;
    for (k, s, e) in &chunks {
        if *k == b"EXIF" {
            let p = &d[s + 8..*e];
            orientation = exif_findings(p.strip_prefix(EXIF_HEAD).unwrap_or(p)).1;
        }
    }
    let mut body = b"WEBP".to_vec();
    for (k, s, e) in &chunks {
        let keep = matches!(*k, b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP") || (*k == b"C2PA" && !o.remove_credentials);
        if !keep {
            continue;
        }
        let mut c = d[*s..*e].to_vec();
        if *k == b"VP8X" && c.len() >= 9 {
            c[8] &= !0x0C; // no EXIF, no XMP
            if orientation > 1 && orientation <= 8 {
                c[8] |= 0x08;
            }
        }
        body.extend_from_slice(&c);
    }
    if orientation > 1 && orientation <= 8 {
        let t = orientation_exif(orientation);
        body.extend_from_slice(b"EXIF");
        body.extend_from_slice(&(t.len() as u32).to_le_bytes());
        body.extend_from_slice(&t);
        if t.len() & 1 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn read(d: &[u8]) -> Result<Report> {
    if d.starts_with(&[0xFF, 0xD8]) {
        read_jpeg(d)
    } else if d.starts_with(PNG_SIG) {
        read_png(d)
    } else if d.len() > 12 && &d[0..4] == b"RIFF" {
        read_webp(d)
    } else {
        bail!("the file is not a JPEG, PNG or WebP picture")
    }
}

pub fn clean(d: &[u8], o: &Options) -> Result<Vec<u8>> {
    if d.starts_with(&[0xFF, 0xD8]) {
        clean_jpeg(d, o)
    } else if d.starts_with(PNG_SIG) {
        clean_png(d, o)
    } else {
        clean_webp(d, o)
    }
}

#[cfg(test)]
pub(super) fn png_chunk_for_tests(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    png_chunk(kind, data)
}

/// What is looked into in a picture file, and what is not (shown in the review window, from here).
pub const LOOKED: &[&str] = &[
    "EXIF and GPS position",
    "extended information (XMP)",
    "captions and credits (IPTC)",
    "comments and unknown blocks",
    "small previews",
    "data hidden after the picture",
    "Content Credentials (C2PA)",
    "the name of the colour profile",
    "faces and QR codes in the picture (with the AI add-on for faces)",
];
pub const NOT_LOOKED: &[&str] = &[
    "what is written or shown in the picture itself, except faces and QR codes",
    "details inside the colour profile beyond its name",
    "TIFF, HEIC and other picture formats (not supported)",
    "animated pictures (cannot be covered)",
];

/// A picture that was drawn on and written again has lost its colour profile; this puts the original's back
/// (JPEG, PNG and WebP), so covering a Display P3 photo does not change its colours.
pub fn with_profile_of(original: &[u8], cleaned: Vec<u8>) -> Vec<u8> {
    if original.starts_with(&[0xFF, 0xD8]) && cleaned.starts_with(&[0xFF, 0xD8]) {
        let (Ok((so, _)), Ok((sc, _))) = (jpeg_segments(original), jpeg_segments(&cleaned)) else { return cleaned };
        if sc.iter().any(|s| s.marker == 0xE2 && payload(&cleaned, s).starts_with(b"ICC_PROFILE\0")) {
            return cleaned;
        }
        let icc: Vec<u8> = so.iter().filter(|s| s.marker == 0xE2 && payload(original, s).starts_with(b"ICC_PROFILE\0")).flat_map(|s| original[s.start..s.end].to_vec()).collect();
        if icc.is_empty() {
            return cleaned;
        }
        let at = sc.first().filter(|s| s.marker == 0xE0).map(|s| s.end).unwrap_or(2);
        let mut out = cleaned[..at].to_vec();
        out.extend(icc);
        out.extend_from_slice(&cleaned[at..]);
        return out;
    }
    if original.starts_with(PNG_SIG) && cleaned.starts_with(PNG_SIG) {
        let (Ok((co, _)), Ok((cc, _))) = (png_chunks(original), png_chunks(&cleaned)) else { return cleaned };
        if cc.iter().any(|c| &c.kind == b"iCCP") {
            return cleaned;
        }
        let Some(icc) = co.iter().find(|c| &c.kind == b"iCCP") else { return cleaned };
        let mut out = cleaned[..33].to_vec();
        out.extend_from_slice(icc.raw);
        out.extend_from_slice(&cleaned[33..]);
        return out;
    }
    if original.len() > 12 && &original[8..12] == b"WEBP" && cleaned.len() > 12 && &cleaned[8..12] == b"WEBP" {
        return webp_with_profile(original, cleaned);
    }
    cleaned
}

/// The WebP `cleaned` with the colour profile of `original` (ICCP chunk, VP8X flag); unchanged when it cannot be done safely.
fn webp_with_profile(original: &[u8], cleaned: Vec<u8>) -> Vec<u8> {
    let (Ok(co), Ok(cc)) = (webp_chunks(original), webp_chunks(&cleaned)) else { return cleaned };
    if cc.iter().any(|c| c.0 == b"ICCP") {
        return cleaned;
    }
    let Some(icc) = co.iter().find(|c| c.0 == b"ICCP") else { return cleaned };
    let icc_bytes = &original[icc.1..icc.2];
    let mut body = b"WEBP".to_vec();
    if cc.iter().any(|c| c.0 == b"VP8X") {
        for c in &cc {
            let mut b = cleaned[c.1..c.2].to_vec();
            if c.0 == b"VP8X" && b.len() >= 9 {
                b[8] |= 0x20;
                body.extend(b);
                body.extend_from_slice(icc_bytes);
            } else {
                body.extend(b);
            }
        }
    } else {
        let Some(img) = cc.iter().find(|c| c.0 == b"VP8L" || c.0 == b"VP8 ") else { return cleaned };
        let p = &cleaned[img.1 + 8..img.2];
        let (w, h, alpha) = if img.0 == b"VP8L" && p.len() >= 5 && p[0] == 0x2f {
            let b = u32::from_le_bytes([p[1], p[2], p[3], p[4]]);
            ((b & 0x3fff) + 1, ((b >> 14) & 0x3fff) + 1, (b >> 28) & 1 == 1)
        } else if img.0 == b"VP8 " && p.len() >= 10 && p[3..6] == [0x9d, 0x01, 0x2a] {
            (u32::from(u16::from_le_bytes([p[6], p[7]]) & 0x3fff), u32::from(u16::from_le_bytes([p[8], p[9]]) & 0x3fff), false)
        } else {
            return cleaned;
        };
        if w == 0 || h == 0 {
            return cleaned;
        }
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&[0x20 | if alpha { 0x10 } else { 0 }, 0, 0, 0]);
        body.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        body.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        body.extend_from_slice(icc_bytes);
        for c in &cc {
            body.extend_from_slice(&cleaned[c.1..c.2]);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Animated WebP or PNG: only the first frame would be drawn on and kept.
pub fn is_animated(d: &[u8]) -> bool {
    let head = &d[..d.len().min(1 << 16)];
    (d.starts_with(PNG_SIG) && head.windows(4).any(|w| w == b"acTL")) || (d.len() > 12 && &d[0..4] == b"RIFF" && &d[8..12] == b"WEBP" && head.windows(4).any(|w| w == b"ANIM"))
}
