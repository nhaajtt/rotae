//! Sound and video: the tags (title, artist, comments, encoder, creation time, GPS position), cover pictures
//! and chapters. The copy is the streams copied without re-encoding, with every tag left out.

use super::{f, Finding, Report};
use crate::engines::tools;
use anyhow::{bail, Result};
use std::path::Path;

/// Tags that describe the media itself, not who made it or where.
const TECHNICAL: &[&str] = &[
    "major_brand",
    "minor_version",
    "compatible_brands",
    "duration",
    "language",
    "handler_name",
    "vendor_id",
    "encoder_options",
    "number_of_frames",
    "number_of_bytes",
    "_statistics_tags",
    "_statistics_writing_app",
    "_statistics_writing_date_utc",
    "bps",
    "timecode",
    "default",
    "forced",
    "title_sort",
];

fn classify(key: &str) -> (&'static str, &'static str) {
    let k = key.to_ascii_lowercase();
    if k.contains("location") || k.contains("gps") || k == "©xyz" || k == "xyz" {
        ("location", "GPS position")
    } else if k.contains("creation_time") || k == "date" || k == "year" || k.contains("date") {
        ("time", "Date")
    } else if k.contains("make") || k.contains("model") || k.contains("device") {
        ("device", "Device")
    } else if k.contains("artist")
        || k.contains("author")
        || k.contains("composer")
        || k.contains("album_artist")
        || k == "performer"
        || k.contains("copyright")
        || k.contains("publisher")
    {
        ("person", "Artist or author")
    } else if k.contains("encoder") || k.contains("software") || k.contains("writing") {
        ("software", "Made with")
    } else if k.contains("comment") || k.contains("description") || k.contains("synopsis") || k == "lyrics" {
        ("comment", "Comment")
    } else if k == "title" || k == "album" || k == "genre" || k == "track" {
        ("other", "Title and album")
    } else {
        ("other", "Tag")
    }
}

fn tags(out: &mut Vec<Finding>, t: &serde_json::Value, scope: &str) {
    for (k, val) in t.as_object().into_iter().flatten() {
        if TECHNICAL.contains(&k.to_ascii_lowercase().as_str()) {
            continue;
        }
        let val = val.as_str().unwrap_or("").trim();
        if val.is_empty() {
            continue;
        }
        let (kind, label) = classify(k);
        out.push(f(kind, &format!("{label} ({k}{scope})"), val, true));
    }
}

pub fn read(p: &Path) -> Result<Report> {
    let json = tools::probe(&["-show_format", "-show_streams", "-show_chapters", "-of", "json"], p)?;
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|_| anyhow::anyhow!("FFmpeg could not read this file"))?;
    if v["format"].is_null() {
        bail!("FFmpeg could not read this file");
    }
    let mut out: Vec<Finding> = Vec::new();
    tags(&mut out, &v["format"]["tags"], "");
    for (i, s) in v["streams"].as_array().into_iter().flatten().enumerate() {
        if s["disposition"]["attached_pic"].as_i64() == Some(1) {
            out.push(f("thumbnail", "Cover picture", format!("stream {i}"), true));
            continue;
        }
        tags(&mut out, &s["tags"], &format!(", stream {i}"));
    }
    if v["chapters"].as_array().is_some_and(|c| !c.is_empty()) {
        out.push(f("comment", "Chapters", format!("{} chapter marks", v["chapters"].as_array().map(|c| c.len()).unwrap_or(0)), true));
    }
    // the muxer's own mark is not a finding of the file's maker: the proof must not fail on it
    out.retain(|x| !(x.kind == "software" && x.detail.starts_with("Lavf")));
    Ok(Report { format: "Media".into(), findings: out })
}

pub fn clean(src: &Path, out: &Path) -> Result<()> {
    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut a: Vec<String> = ["-i"].iter().map(|s| s.to_string()).collect();
    a.push(src.to_string_lossy().into_owned());
    // pictures, sound and subtitles only (not cover pictures, data tracks or chapters), no tags anywhere
    for x in [
        "-map",
        "0:V?",
        "-map",
        "0:a?",
        "-map",
        "0:s?",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-c",
        "copy",
        "-fflags",
        "+bitexact",
        "-flags:v",
        "+bitexact",
        "-flags:a",
        "+bitexact",
    ] {
        a.push(x.into());
    }
    for s in ["v", "a", "s"] {
        a.push(format!("-map_metadata:s:{s}"));
        a.push("-1".into());
    }
    if ext == "mp3" {
        a.extend(["-write_id3v2", "0", "-write_xing", "0"].map(String::from));
    }
    a.push(out.to_string_lossy().into_owned());
    tools::ffmpeg(&a, 0.0, &|_| {})
}
