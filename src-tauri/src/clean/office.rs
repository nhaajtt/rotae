//! Word, Excel and PowerPoint files (zip packages of XML): who made and changed the file, comments,
//! tracked changes, hidden sheets, previews. The copy is the package written again part by part, with
//! the parts and elements that give something away left out. Cell notes in Excel and speaker notes in
//! PowerPoint are shown but not removed.

use super::{f, Finding, Report};
use anyhow::{bail, Context, Result};
use quick_xml::{events::Event, Reader, Writer};
use std::io::{Cursor, Read, Write};

/// Largest single part read into memory.
const MAX_PART: u64 = 256 * 1024 * 1024;
/// Most parts in one package.
const MAX_PARTS: usize = 20_000;

struct Pkg {
    parts: Vec<(String, Vec<u8>)>,
}

fn load(d: &[u8]) -> Result<Pkg> {
    let mut z = zip::ZipArchive::new(Cursor::new(d)).map_err(|e| anyhow::anyhow!("not an Office file: {e}"))?;
    if z.len() > MAX_PARTS {
        bail!("this Office file holds too many parts to read safely");
    }
    let mut parts = Vec::new();
    let mut total = 0u64;
    for i in 0..z.len() {
        let e = z.by_index(i)?;
        if e.is_dir() {
            continue;
        }
        let name: String = e.name()?.into_owned();
        if e.size() > MAX_PART {
            bail!("a part of this file is larger than {} MB", MAX_PART >> 20);
        }
        total += e.size();
        if total > 4 * MAX_PART {
            bail!("this Office file unpacks to more than {} MB", (4 * MAX_PART) >> 20);
        }
        let mut buf = Vec::new();
        e.take(MAX_PART + 1).read_to_end(&mut buf)?;
        parts.push((name, buf));
    }
    Ok(Pkg { parts })
}

impl Pkg {
    fn get(&self, n: &str) -> Option<&[u8]> {
        self.parts.iter().find(|(p, _)| p == n).map(|(_, d)| d.as_slice())
    }
    fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|(n, _)| n.as_str())
    }
}

/// Text of the first element called `local`, or None when missing or empty.
fn element_text(xml: &[u8], local: &str) -> Option<String> {
    let mut r = Reader::from_reader(xml);
    let mut inside = false;
    let mut buf = String::new();
    loop {
        match r.read_event().ok()? {
            Event::Start(e) if e.local_name().as_ref() == local => inside = true,
            Event::Text(t) if inside => buf.push_str(&t.xml10_content()),
            Event::End(e) if e.local_name().as_ref() == local => break,
            Event::Eof => break,
            _ => {}
        }
    }
    Some(buf.trim().to_string()).filter(|s| !s.is_empty())
}

/// How many elements with these local names the XML holds.
fn count(xml: &[u8], names: &[&str]) -> usize {
    let mut r = Reader::from_reader(xml);
    let mut n = 0;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if names.iter().any(|x| e.local_name().as_ref() == *x) {
                    n += 1;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    n
}

fn is_text_part(n: &str) -> bool {
    n.starts_with("word/")
        && n.ends_with(".xml")
        && (n.contains("document") || n.contains("header") || n.contains("footer") || n.contains("footnotes") || n.contains("endnotes"))
        && !n.contains("_rels")
}

fn comment_part(n: &str) -> bool {
    n.starts_with("word/comments")
        || n == "word/people.xml"
        || n.starts_with("ppt/comments/")
        || n == "ppt/commentAuthors.xml"
        || n.starts_with("ppt/authors")
        || n.starts_with("xl/threadedComments/")
        || n.starts_with("xl/persons/")
}

fn hidden_sheets(wb: &[u8]) -> Vec<(String, String)> {
    let mut r = Reader::from_reader(wb);
    let mut v = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "sheet" => {
                let a = |k: &str| {
                    e.attributes()
                        .flatten()
                        .find(|x| x.key.local_name().as_ref() == k)
                        .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                };
                if matches!(a("state").as_deref(), Some("hidden") | Some("veryHidden")) {
                    v.push((a("name").unwrap_or_default(), a("id").unwrap_or_default()));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    v
}

pub fn read(d: &[u8]) -> Result<Report> {
    let pkg = load(d)?;
    let mut out: Vec<Finding> = Vec::new();
    if let Some(core) = pkg.get("docProps/core.xml") {
        for (tag, kind, label) in [
            ("creator", "person", "Author"),
            ("lastModifiedBy", "person", "Last changed by"),
            ("title", "other", "Title"),
            ("subject", "other", "Subject"),
            ("keywords", "other", "Keywords"),
            ("description", "comment", "Description"),
            ("category", "other", "Category"),
            ("created", "time", "Created"),
            ("modified", "time", "Changed"),
            ("lastPrinted", "time", "Last printed"),
        ] {
            if let Some(v) = element_text(core, tag) {
                out.push(f(kind, label, v, true));
            }
        }
    }
    if let Some(app) = pkg.get("docProps/app.xml") {
        for (tag, kind, label) in [
            ("Company", "person", "Company"),
            ("Manager", "person", "Manager"),
            ("Application", "software", "Made with"),
            ("Template", "other", "Template (may hold a folder path)"),
            ("HyperlinkBase", "other", "Link base"),
        ] {
            if let Some(v) = element_text(app, tag) {
                out.push(f(kind, label, v, true));
            }
        }
        if let Some(v) = element_text(app, "TotalTime") {
            out.push(f("time", "Editing time", format!("{v} minutes"), true));
        }
    }
    if pkg.get("docProps/custom.xml").is_some_and(|c| count(c, &["property"]) > 0) {
        out.push(f("other", "Custom properties", "fields added by people or programs", true));
    }
    if pkg.names().any(|n| n.starts_with("docProps/thumbnail")) {
        out.push(f("thumbnail", "Small preview picture", "of the first page", true));
    }
    let comments: usize = pkg
        .parts
        .iter()
        .filter(|(n, _)| {
            (n.starts_with("word/comments") && !n.contains("Extended") && !n.contains("Ids")) || n.starts_with("ppt/comments/") || n.starts_with("xl/threadedComments/")
        })
        .map(|(_, d)| count(d, &["comment", "cm", "threadedComment"]))
        .sum();
    if comments > 0 {
        let who = pkg.get("word/comments.xml").and_then(|c| {
            let s = String::from_utf8_lossy(c);
            s.split("w:author=\"").nth(1).and_then(|r| r.split('"').next()).map(|a| a.to_string())
        });
        out.push(f("comment", "Comments", format!("{comments}{}", who.map(|w| format!(", the first by {w}")).unwrap_or_default()), true));
    }
    let (mut tracked, mut hidden_text) = (0, 0);
    for (n, d) in &pkg.parts {
        if is_text_part(n) {
            tracked += count(d, &["ins", "del", "moveFrom", "moveTo"]);
            hidden_text += count(d, &["vanish"]);
        }
    }
    if tracked > 0 {
        out.push(f("revision", "Tracked changes", format!("{tracked} insertions and deletions, with who made them; deleted text is still in the file"), true));
    }
    if hidden_text > 0 {
        out.push(f("hidden", "Hidden text", format!("{hidden_text} run(s) marked hidden (kept: it may be meant)"), false));
    }
    if let Some(wb) = pkg.get("xl/workbook.xml") {
        let h = hidden_sheets(wb);
        if !h.is_empty() {
            out.push(f("hidden", "Hidden sheets", h.iter().map(|x| x.0.clone()).collect::<Vec<_>>().join(", "), true));
        }
    }
    if pkg.names().any(|n| n.starts_with("xl/comments")) {
        out.push(f("comment", "Cell notes", "notes attached to cells (kept: delete them in Excel)", false));
    }
    if pkg.names().any(|n| n.starts_with("ppt/notesSlides/")) {
        out.push(f("comment", "Speaker notes", "notes under the slides (kept: they may be meant for the audience)", false));
    }
    Ok(Report { format: "Office".into(), findings: out })
}

// ---- cleaning --------------------------------------------------------------------------------------

#[derive(PartialEq)]
enum Act {
    Keep,
    Unwrap,
    Drop,
}

fn filter_xml(xml: &[u8], decide: &dyn Fn(&str) -> Act) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    // for each open element: true when its tags are written
    let mut stack: Vec<bool> = Vec::new();
    let mut skip = 0usize;
    loop {
        let ev = r.read_event().context("a part of the file is not valid XML")?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) => {
                if skip > 0 {
                    skip += 1;
                    continue;
                }
                match decide(e.local_name().as_ref()) {
                    Act::Keep => {
                        stack.push(true);
                        w.write_event(ev.clone())?;
                    }
                    Act::Unwrap => stack.push(false),
                    Act::Drop => skip = 1,
                }
            }
            Event::Empty(e) => {
                if skip == 0 && decide(e.local_name().as_ref()) == Act::Keep {
                    w.write_event(ev.clone())?;
                }
            }
            Event::End(_) => {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                if stack.pop().unwrap_or(true) {
                    w.write_event(ev.clone())?;
                }
            }
            _ => {
                if skip == 0 {
                    w.write_event(ev.clone())?;
                }
            }
        }
    }
    Ok(w.into_inner())
}

fn drop_elements(xml: &[u8], names: &[&str]) -> Result<Vec<u8>> {
    filter_xml(xml, &|n| if names.contains(&n) { Act::Drop } else { Act::Keep })
}

/// Removes relationships whose target contains one of the fragments, and content-type overrides of removed parts.
fn drop_rels(xml: &[u8], gone: &dyn Fn(&str) -> bool) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let mut skip = 0;
    loop {
        let ev = r.read_event()?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) if matches!(e.local_name().as_ref(), "Relationship" | "Override") => {
                let target = e
                    .attributes()
                    .flatten()
                    .find(|a| matches!(a.key.local_name().as_ref(), "Target" | "PartName"))
                    .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                    .unwrap_or_default();
                if gone(&target) {
                    if matches!(ev, Event::Start(_)) {
                        skip = 1;
                    }
                    continue;
                }
                w.write_event(ev.clone())?;
            }
            Event::End(_) if skip == 1 => skip = 0,
            _ if skip > 0 => {}
            _ => w.write_event(ev.clone())?,
        }
    }
    Ok(w.into_inner())
}

fn part_gone(n: &str, hidden: &[String]) -> bool {
    comment_part(n)
        || n.starts_with("docProps/thumbnail")
        || n == "docProps/custom.xml"
        || n == "xl/calcChain.xml"
        || hidden.iter().any(|h| h == n || n == format!("{}.rels", h.replacen("worksheets/", "worksheets/_rels/", 1)))
}

pub fn clean(d: &[u8]) -> Result<Vec<u8>> {
    let pkg = load(d)?;
    // hidden sheets: which parts they are
    let mut hidden_parts: Vec<String> = Vec::new();
    let mut hidden_rids: Vec<String> = Vec::new();
    if let (Some(wb), Some(rels)) = (pkg.get("xl/workbook.xml"), pkg.get("xl/_rels/workbook.xml.rels")) {
        hidden_rids = hidden_sheets(wb).into_iter().map(|x| x.1).collect();
        let mut r = Reader::from_reader(rels);
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "Relationship" => {
                    let a = |k: &str| {
                        e.attributes()
                            .flatten()
                            .find(|x| x.key.local_name().as_ref() == k)
                            .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                    };
                    if hidden_rids.contains(&a("Id").unwrap_or_default()) {
                        hidden_parts.push(format!("xl/{}", a("Target").unwrap_or_default().trim_start_matches("/xl/").trim_start_matches('/')));
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    let gone_part = |t: &str| {
        let t = t.trim_start_matches("../").trim_start_matches('/');
        pkg.names().any(|n| (n == t || n.ends_with(&format!("/{t}"))) && part_gone(n, &hidden_parts))
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in &pkg.parts {
            if part_gone(name, &hidden_parts) {
                continue;
            }
            let data: Vec<u8> = if name == "docProps/core.xml" {
                drop_elements(
                    data,
                    &["creator", "lastModifiedBy", "title", "subject", "keywords", "description", "category", "created", "modified", "lastPrinted", "revision", "contentStatus"],
                )?
            } else if name == "docProps/app.xml" {
                drop_elements(data, &["Company", "Manager", "Application", "AppVersion", "TotalTime", "Template", "HyperlinkBase", "DocSecurity"])?
            } else if is_text_part(name) {
                filter_xml(data, &|n| {
                    if matches!(
                        n,
                        "del"
                            | "moveFrom"
                            | "rPrChange"
                            | "pPrChange"
                            | "sectPrChange"
                            | "tblPrChange"
                            | "tcPrChange"
                            | "trPrChange"
                            | "numberingChange"
                            | "tblGridChange"
                            | "cellDel"
                            | "cellMerge"
                            | "commentRangeStart"
                            | "commentRangeEnd"
                            | "commentReference"
                    ) {
                        Act::Drop
                    } else if matches!(n, "ins" | "moveTo" | "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart" | "moveToRangeEnd") {
                        Act::Unwrap
                    } else {
                        Act::Keep
                    }
                })?
            } else if name == "xl/workbook.xml" && !hidden_rids.is_empty() {
                filter_workbook(data, &hidden_rids)?
            } else if name.ends_with(".rels") || name == "[Content_Types].xml" {
                drop_rels(data, &gone_part)?
            } else {
                data.clone()
            };
            z.start_file(name.as_str(), opts)?;
            z.write_all(&data)?;
        }
        z.finish()?;
    }
    Ok(cursor.into_inner())
}

/// The workbook without its hidden sheets and without names that point into the sheet list.
fn filter_workbook(xml: &[u8], hidden_rids: &[String]) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let mut skip = 0usize;
    loop {
        let ev = r.read_event().context("workbook.xml is not valid XML")?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) if skip == 0 && e.local_name().as_ref() == "sheet" => {
                let rid = e
                    .attributes()
                    .flatten()
                    .find(|x| x.key.local_name().as_ref() == "id")
                    .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                    .unwrap_or_default();
                if hidden_rids.contains(&rid) {
                    if matches!(ev, Event::Start(_)) {
                        skip = 1;
                    }
                    continue;
                }
                w.write_event(ev.clone())?;
            }
            Event::Start(e) if skip == 0 && matches!(e.local_name().as_ref(), "definedNames") => skip = 1,
            Event::Start(_) if skip > 0 => skip += 1,
            Event::End(_) if skip > 0 => skip -= 1,
            Event::Empty(_) if skip > 0 => {}
            _ if skip > 0 => {}
            Event::Empty(e) if e.local_name().as_ref() == "workbookView" => {
                let mut e2 = e.to_owned();
                e2.clear_attributes();
                for a in e.attributes().flatten() {
                    if !matches!(a.key.local_name().as_ref(), "activeTab" | "firstSheet") {
                        e2.push_attribute(a);
                    }
                }
                w.write_event(Event::Empty(e2))?;
            }
            _ => w.write_event(ev.clone())?,
        }
    }
    Ok(w.into_inner())
}
