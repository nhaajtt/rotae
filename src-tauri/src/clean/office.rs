//! Word, Excel and PowerPoint files (zip packages of XML): who made and changed the file, comments,
//! tracked changes, hidden sheets, previews. The copy is the package written again part by part, with
//! the parts and elements that give something away left out. Cell notes in Excel and speaker notes in
//! PowerPoint are shown but not removed.

use super::{f, Finding, Report};
use anyhow::{bail, Context, Result};
use quick_xml::{events::Event, Reader, Writer};
use std::collections::BTreeSet;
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
        out.push(f("revision", "Tracked changes", format!("{tracked} insertions and deletions, with who made them; deleted text is still in the file. The copy holds the accepted state: inserted text kept, deleted text gone"), true));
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
    let cell_notes: usize = pkg.parts.iter().filter(|(n, _)| n.starts_with("xl/comments") && n.ends_with(".xml")).map(|(_, d)| count(d, &["comment"])).sum();
    if cell_notes > 0 || pkg.names().any(|n| n.starts_with("xl/comments")) {
        out.push(f("notes", "Cell notes", format!("{cell_notes} note(s) attached to cells; they stay unless you choose to remove them"), true));
    }
    let slides_with_notes = pkg.names().filter(|n| n.starts_with("ppt/notesSlides/") && n.ends_with(".xml")).count();
    if slides_with_notes > 0 {
        out.push(f("notes", "Speaker notes", format!("{slides_with_notes} slide(s) have notes; they stay unless you choose to remove them"), true));
    }
    if pkg.get("docProps/app.xml").is_some_and(|a| count(a, &["TitlesOfParts", "HeadingPairs"]) > 0) {
        out.push(f("other", "List of sheet, slide and heading names", "in the file's properties (it names hidden sheets too)", true));
    }
    if pkg.names().any(|n| n.starts_with("customXml/")) {
        out.push(f("other", "Hidden data blocks (customXml)", "added by programs or document systems", true));
    }
    if pkg.names().any(|n| n.contains("printerSettings/")) {
        out.push(f("device", "Printer settings", "can name the printer and the user", true));
    }
    if pkg.names().any(|n| n == "ppt/revisionInfo.xml") {
        out.push(f("person", "Revision information", "who edited the presentation last", true));
    }
    let rsid: usize = pkg.parts.iter().filter(|(n, _)| is_text_part(n)).map(|(_, d)| count_rsid(d)).sum();
    if rsid > 0 || pkg.get("word/settings.xml").is_some_and(|s| count(s, &["rsids"]) > 0) {
        out.push(f("other", "Editing session marks (rsid)", "numbers that tie text to editing sessions", true));
    }
    let embedded: Vec<&str> = pkg.names().filter(|n| n.contains("/embeddings/") || n.starts_with("embeddings/")).collect();
    if !embedded.is_empty() {
        out.push(f("attachment", "Embedded objects", format!("{} file(s) inside the document (kept: their content is not looked into)", embedded.len()), false));
    }
    if pkg.names().any(|n| n.starts_with("xl/externalLinks/")) {
        out.push(f("other", "Links to other workbooks", "with values copied from them (kept)", false));
    }
    let locals: Vec<String> = pkg.parts.iter().filter(|(n, _)| n.ends_with(".rels")).flat_map(|(_, d)| external_targets(d)).filter(|t| super::pdf::is_local_path(t)).collect();
    if !locals.is_empty() {
        out.push(f("other", "Link to a file on a computer", format!("{}: {} (kept: it is a link in the text)", locals.len(), locals[0]), false));
    }
    let hidden_slides =
        pkg.parts.iter().filter(|(n, _)| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).filter(|(_, d)| root_attr(d, "show").as_deref() == Some("0")).count();
    if hidden_slides > 0 {
        out.push(f("hidden", "Hidden slides", format!("{hidden_slides} slide(s) not shown in the slide show (kept: they may be meant)"), false));
    }
    let (mut photos, mut other) = (Vec::new(), 0);
    for (n, d) in &pkg.parts {
        if is_media(n) {
            match super::pic::read(d) {
                Ok(r) => photos.extend(r.findings.into_iter().filter(|x| x.kind != "credentials")),
                Err(_) => other += 1,
            }
        }
    }
    for x in photos {
        out.push(f(&x.kind, &format!("Photo inside: {}", x.label), x.detail, x.removable));
    }
    if other > 0 {
        out.push(f("other", "Pictures not looked into", format!("{other} picture(s) of a kind whose details are not read or removed (TIFF, HEIC, EMF, WMF and others)"), false));
    }
    Ok(Report { format: "Office".into(), findings: out, ..Default::default() })
}

fn is_media(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    (l.contains("/media/") || l.starts_with("media/"))
        && !l.ends_with(".mp4")
        && !l.ends_with(".mp3")
        && !l.ends_with(".wav")
        && !l.ends_with(".m4a")
        && !l.ends_with(".mov")
        && !l.ends_with(".wmv")
        && !l.ends_with(".avi")
        && !l.ends_with(".svg")
}

fn count_rsid(xml: &[u8]) -> usize {
    let mut r = Reader::from_reader(xml);
    let mut n = 0;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => n += e.attributes().flatten().filter(|a| a.key.local_name().as_ref().starts_with("rsid")).count(),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    n
}

/// A named attribute of the first element.
fn root_attr(xml: &[u8], name: &str) -> Option<String> {
    let mut r = Reader::from_reader(xml);
    loop {
        match r.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) => {
                return e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.local_name().as_ref() == name)
                    .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// Targets of relationships that point outside the package.
fn external_targets(rels: &[u8]) -> Vec<String> {
    let mut r = Reader::from_reader(rels);
    let mut v = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "Relationship" => {
                let a = |k: &str| {
                    e.attributes()
                        .flatten()
                        .find(|x| x.key.local_name().as_ref() == k)
                        .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                };
                if a("TargetMode").as_deref() == Some("External") {
                    if let Some(t) = a("Target") {
                        v.push(t);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    v
}

// ---- cleaning --------------------------------------------------------------------------------------

#[derive(PartialEq)]
enum Act {
    Keep,
    Unwrap,
    Drop,
}

/// The element without its editing-session attributes (rsidR and the like).
fn strip_rsid(e: &quick_xml::events::BytesStart<'_>) -> quick_xml::events::BytesStart<'static> {
    let mut o = e.to_owned();
    o.clear_attributes();
    for a in e.attributes().flatten() {
        if !a.key.local_name().as_ref().starts_with("rsid") {
            o.push_attribute(a);
        }
    }
    o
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
                        w.write_event(Event::Start(strip_rsid(e)))?;
                    }
                    Act::Unwrap => stack.push(false),
                    Act::Drop => skip = 1,
                }
            }
            Event::Empty(e) => {
                if skip == 0 && decide(e.local_name().as_ref()) == Act::Keep {
                    w.write_event(Event::Empty(strip_rsid(e)))?;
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

/// A tracked deletion of a paragraph mark joins the paragraph with the next one when the change is accepted, and
/// the joined paragraph keeps the properties of the first one. Only direct siblings are joined (a table in between
/// keeps the break).
pub(super) fn merge_deleted_marks(xml: &[u8]) -> Result<Vec<u8>> {
    if !xml.windows(3).any(|w| w == b"del") {
        return Ok(xml.to_vec());
    }
    let mut r = Reader::from_reader(xml);
    let mut evs: Vec<Event<'static>> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut open_p: Vec<usize> = Vec::new();
    let mut end_of: std::collections::HashMap<usize, usize> = Default::default();
    let mut marked: Vec<usize> = Vec::new();
    loop {
        let ev = r.read_event().context("a part of the file is not valid XML")?;
        if matches!(ev, Event::Eof) {
            break;
        }
        let idx = evs.len();
        match &ev {
            Event::Start(e) => {
                let n = e.local_name().as_ref().to_string();
                if n == "del" && in_mark(&names) {
                    marked.extend(open_p.last());
                }
                if n == "p" {
                    open_p.push(idx);
                }
                names.push(n);
            }
            Event::Empty(e) => {
                if e.local_name().as_ref() == "del" && in_mark(&names) {
                    marked.extend(open_p.last());
                }
            }
            Event::End(_) => {
                if names.pop().as_deref() == Some("p") {
                    if let Some(s) = open_p.pop() {
                        end_of.insert(s, idx);
                    }
                }
            }
            _ => {}
        }
        evs.push(ev.into_owned());
    }
    let blank = |e: &Event| matches!(e, Event::Text(t) if t.xml10_content().trim().is_empty());
    let is_start = |e: &Event, n: &str| matches!(e, Event::Start(b) if b.local_name().as_ref() == n);
    let mut gone = vec![false; evs.len()];
    for s in marked {
        let Some(&e) = end_of.get(&s) else { continue };
        let mut i = e + 1;
        while i < evs.len() && blank(&evs[i]) {
            i += 1;
        }
        if i >= evs.len() || !is_start(&evs[i], "p") {
            continue;
        }
        // the end of the first paragraph and the start and properties of the next one go: the first keeps its own
        gone[e] = true;
        gone[i] = true;
        let close = end_of.get(&i).copied().unwrap_or(evs.len());
        let mut j = i + 1;
        while j < close && blank(&evs[j]) {
            j += 1;
        }
        if j < close && is_start(&evs[j], "pPr") {
            let mut depth = 0usize;
            for (k, ev) in evs.iter().enumerate().take(close).skip(j) {
                gone[k] = true;
                match ev {
                    Event::Start(_) => depth += 1,
                    Event::End(_) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        } else if j < close && matches!(&evs[j], Event::Empty(b) if b.local_name().as_ref() == "pPr") {
            gone[j] = true;
        }
    }
    let mut w = Writer::new(Vec::new());
    for (k, ev) in evs.iter().enumerate() {
        if !gone[k] {
            w.write_event(ev.clone())?;
        }
    }
    Ok(w.into_inner())
}

/// True when the open elements end in paragraph, paragraph properties, run properties.
fn in_mark(names: &[String]) -> bool {
    let n = names.len();
    n >= 3 && names[n - 3] == "p" && names[n - 2] == "pPr" && names[n - 1] == "rPr"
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

fn part_gone(n: &str, hidden: &[String], notes: bool) -> bool {
    comment_part(n)
        || (notes && (n.starts_with("xl/comments") || n.starts_with("ppt/notesSlides/")))
        || n.starts_with("docProps/thumbnail")
        || n == "docProps/custom.xml"
        || n == "xl/calcChain.xml"
        || n.starts_with("customXml/")
        || n.contains("printerSettings/")
        || n == "ppt/revisionInfo.xml"
        || hidden.iter().any(|h| h == n || n == format!("{}.rels", h.replacen("worksheets/", "worksheets/_rels/", 1)))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// The part a relationship target names, as a package path.
pub(super) fn resolve(base: &str, target: &str) -> String {
    let t = percent_decode(target);
    let joined = if let Some(abs) = t.strip_prefix('/') {
        abs.to_string()
    } else if base.is_empty() {
        t
    } else {
        format!("{base}/{t}")
    };
    let mut seg: Vec<&str> = Vec::new();
    for s in joined.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                seg.pop();
            }
            x => seg.push(x),
        }
    }
    seg.join("/")
}

/// "a/b/_rels/c.xml.rels" -> ("a/b", "a/b/c.xml"); "_rels/.rels" -> ("", "").
pub(super) fn rels_owner(rels: &str) -> Option<(String, String)> {
    let (dir, file) = rels.rsplit_once('/').map(|(d, f)| (d.to_string(), f.to_string())).unwrap_or((String::new(), rels.to_string()));
    let base = dir.strip_suffix("_rels").map(|b| b.trim_end_matches('/').to_string())?;
    let owner = file.strip_suffix(".rels")?;
    Some((
        base.clone(),
        if owner.is_empty() {
            String::new()
        } else if base.is_empty() {
            owner.to_string()
        } else {
            format!("{base}/{owner}")
        },
    ))
}

pub(super) fn rels_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((d, f)) => format!("{d}/_rels/{f}.rels"),
        None if part.is_empty() => "_rels/.rels".into(),
        None => format!("_rels/{part}.rels"),
    }
}

fn internal_targets(rels: &[u8]) -> Vec<String> {
    let mut r = Reader::from_reader(rels);
    let mut v = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().as_ref() == "Relationship" => {
                let a = |k: &str| {
                    e.attributes()
                        .flatten()
                        .find(|x| x.key.local_name().as_ref() == k)
                        .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                };
                if a("TargetMode").as_deref() != Some("External") {
                    if let Some(t) = a("Target") {
                        v.push(t);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    v
}

fn sst_used(xml: &[u8]) -> BTreeSet<usize> {
    let mut r = Reader::from_reader(xml);
    let (mut s_cell, mut in_v) = (false, false);
    let mut used = BTreeSet::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "c" => s_cell = e.attributes().flatten().any(|a| a.key.local_name().as_ref() == "t" && a.value.as_ref() == "s"),
            Ok(Event::Start(e)) if s_cell && e.local_name().as_ref() == "v" => in_v = true,
            Ok(Event::Text(x)) if in_v => {
                if let Ok(n) = x.xml10_content().trim().parse::<usize>() {
                    used.insert(n);
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "v" => in_v = false,
            Ok(Event::End(e)) if e.local_name().as_ref() == "c" => s_cell = false,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    used
}

fn remap_sheet(xml: &[u8], map: &std::collections::HashMap<usize, usize>) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let (mut s_cell, mut in_v) = (false, false);
    loop {
        let ev = r.read_event().context("a sheet is not valid XML")?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) if e.local_name().as_ref() == "c" => s_cell = e.attributes().flatten().any(|a| a.key.local_name().as_ref() == "t" && a.value.as_ref() == "s"),
            Event::Start(e) if s_cell && e.local_name().as_ref() == "v" => in_v = true,
            Event::End(e) if e.local_name().as_ref() == "v" => in_v = false,
            Event::End(e) if e.local_name().as_ref() == "c" => s_cell = false,
            Event::Text(x) if in_v => {
                let old = x.xml10_content().trim().parse::<usize>().ok();
                let new = old.and_then(|o| map.get(&o)).copied().unwrap_or(0);
                w.write_event(Event::Text(quick_xml::events::BytesText::new(&new.to_string())))?;
                continue;
            }
            _ => {}
        }
        w.write_event(ev.clone())?;
    }
    Ok(w.into_inner())
}

fn compact_sst(xml: &[u8], keep: &BTreeSet<usize>) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let (mut depth, mut idx, mut skip) = (0usize, 0usize, 0usize);
    loop {
        let ev = r.read_event().context("sharedStrings.xml is not valid XML")?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) => {
                if skip > 0 {
                    skip += 1;
                } else if depth == 1 && e.local_name().as_ref() == "si" {
                    let k = keep.contains(&idx);
                    idx += 1;
                    if !k {
                        skip = 1;
                    } else {
                        depth += 1;
                        w.write_event(ev.clone())?;
                    }
                } else {
                    if depth == 0 {
                        let mut o = e.to_owned();
                        o.clear_attributes();
                        for a in e.attributes().flatten() {
                            if !matches!(a.key.local_name().as_ref(), "count" | "uniqueCount") {
                                o.push_attribute(a);
                            }
                        }
                        w.write_event(Event::Start(o))?;
                    } else {
                        w.write_event(ev.clone())?;
                    }
                    depth += 1;
                }
            }
            Event::Empty(e) if skip == 0 && depth == 1 && e.local_name().as_ref() == "si" => {
                let k = keep.contains(&idx);
                idx += 1;
                if k {
                    w.write_event(ev.clone())?;
                }
            }
            Event::End(_) => {
                if skip > 0 {
                    skip -= 1;
                } else {
                    depth = depth.saturating_sub(1);
                    w.write_event(ev.clone())?;
                }
            }
            _ if skip > 0 => {}
            _ => w.write_event(ev.clone())?,
        }
    }
    Ok(w.into_inner())
}

pub fn clean(d: &[u8], remove_notes: bool) -> Result<Vec<u8>> {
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
                        hidden_parts.push(resolve("xl", &a("Target").unwrap_or_default()));
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    // parts that go: named ones, then everything no relationship reaches any more (a hidden sheet's drawings, notes and tables)
    let names: BTreeSet<String> = pkg.names().map(|n| n.to_string()).collect();
    let explicit: BTreeSet<String> = names.iter().filter(|n| part_gone(n, &hidden_parts, remove_notes)).cloned().collect();
    let mut reach: BTreeSet<String> = BTreeSet::new();
    let mut queue = vec![String::new()];
    let mut seen_src: BTreeSet<String> = BTreeSet::new();
    while let Some(src) = queue.pop() {
        if !seen_src.insert(src.clone()) {
            continue;
        }
        let rname = rels_of(&src);
        let Some(rd) = pkg.get(&rname) else { continue };
        let base = rels_owner(&rname).map(|x| x.0).unwrap_or_default();
        for t in internal_targets(rd) {
            let target = resolve(&base, &t);
            if names.contains(&target) && !explicit.contains(&target) {
                reach.insert(target.clone());
                queue.push(target);
            }
        }
    }
    let reach_ok = pkg.get("_rels/.rels").is_some() && !reach.is_empty();
    let kept = |n: &str| -> bool {
        if explicit.contains(n) {
            return false;
        }
        if !reach_ok || n == "[Content_Types].xml" || reach.contains(n) {
            return true;
        }
        // a relationships file stays with the part it belongs to
        rels_owner(n).is_some_and(|(_, owner)| owner.is_empty() || reach.contains(&owner))
    };
    let dropped: BTreeSet<String> = names.iter().filter(|n| !kept(n)).cloned().collect();
    // shared strings used only by hidden sheets go with them
    let sheets_kept: Vec<&(String, Vec<u8>)> = pkg.parts.iter().filter(|(n, _)| kept(n) && n.starts_with("xl/worksheets/") && n.ends_with(".xml")).collect();
    let used: BTreeSet<usize> = sheets_kept.iter().flat_map(|(_, d)| sst_used(d)).collect();
    let remap: std::collections::HashMap<usize, usize> = used.iter().enumerate().map(|(i, o)| (*o, i)).collect();
    let compact = !hidden_parts.is_empty() && pkg.get("xl/sharedStrings.xml").is_some();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in &pkg.parts {
            if dropped.contains(name) {
                continue;
            }
            let data: Vec<u8> = if name == "docProps/core.xml" {
                drop_elements(
                    data,
                    &["creator", "lastModifiedBy", "title", "subject", "keywords", "description", "category", "created", "modified", "lastPrinted", "revision", "contentStatus"],
                )?
            } else if name == "docProps/app.xml" {
                drop_elements(data, &["Company", "Manager", "Application", "AppVersion", "TotalTime", "Template", "HyperlinkBase", "DocSecurity", "TitlesOfParts", "HeadingPairs"])?
            } else if name == "word/settings.xml" {
                drop_elements(data, &["rsids"])?
            } else if is_text_part(name) {
                let merged = if name.starts_with("word/") { merge_deleted_marks(data)? } else { data.clone() };
                filter_xml(&merged, &|n| {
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
            } else if name == "xl/workbook.xml" {
                let wb = if hidden_rids.is_empty() { data.clone() } else { filter_workbook(data, &hidden_rids)? };
                drop_elements(&wb, &["fileSharing"])?
            } else if compact && name == "xl/sharedStrings.xml" {
                compact_sst(data, &used)?
            } else if compact && sheets_kept.iter().any(|(n, _)| n == name) {
                remap_sheet(data, &remap)?
            } else if name.starts_with("xl/worksheets/") && name.ends_with(".xml") && pkg.get(&rels_of(name)).is_some() {
                let gone_ids = dropped_rel_ids(pkg.get(&rels_of(name)).unwrap_or_default(), &dropped);
                let d2 = if compact && sheets_kept.iter().any(|(n, _)| n == name) { remap_sheet(data, &remap)? } else { data.clone() };
                if gone_ids.is_empty() {
                    d2
                } else {
                    drop_dangling_ref(&d2, &gone_ids)?
                }
            } else if name.ends_with(".rels") || name == "[Content_Types].xml" {
                let base = rels_owner(name).map(|x| x.0).unwrap_or_default();
                let is_ct = name == "[Content_Types].xml";
                drop_rels(data, &|t: &str| {
                    let r = if is_ct { t.trim_start_matches('/').to_string() } else { resolve(&base, t) };
                    dropped.contains(&r)
                })?
            } else if is_media(name) {
                match super::pic::read(data) {
                    Ok(_) => super::pic::clean(data, &super::Options { remove_credentials: false, ..Default::default() }).unwrap_or_else(|_| data.clone()),
                    Err(_) => data.clone(),
                }
            } else {
                data.clone()
            };
            z.start_file(name.as_str(), opts)?;
            z.write_all(&data)?;
        }
        z.finish()?;
    }
    let out = cursor.into_inner();
    super::pkgcheck::check(d, &out)?;
    Ok(out)
}

/// Ids of the relationships (in the relationships file `rels` of `owner`) whose targets are removed.
fn dropped_rel_ids(rels: &[u8], dropped: &BTreeSet<String>) -> BTreeSet<String> {
    let base = "xl/worksheets";
    let mut r = Reader::from_reader(rels);
    let mut ids = BTreeSet::new();
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                let a = |k: &str| {
                    e.attributes()
                        .flatten()
                        .find(|x| x.key.local_name().as_ref() == k)
                        .and_then(|x| x.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|s| s.into_owned()))
                };
                if a("TargetMode").as_deref() != Some("External") && dropped.contains(&resolve(base, &a("Target").unwrap_or_default())) {
                    ids.insert(a("Id").unwrap_or_default());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    ids
}

/// The sheet without the printer-settings reference of its page setup when that part is gone (the attribute is optional).
fn drop_dangling_ref(xml: &[u8], gone: &BTreeSet<String>) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer::new(Vec::new());
    let mut ns = super::pkgcheck::NsScope::default();
    loop {
        let ev = r.read_event().context("a sheet is not valid XML")?;
        match &ev {
            Event::Eof => break,
            Event::Start(e) | Event::Empty(e) => {
                ns.push(e);
                let is_start = matches!(ev, Event::Start(_));
                if e.local_name().as_ref() == "pageSetup" {
                    let mut o = e.to_owned();
                    o.clear_attributes();
                    for a in e.attributes().flatten() {
                        let key = a.key.as_ref().to_string();
                        let is_ref =
                            key.ends_with(":id") && ns.is_rel_attr(&key) && a.normalized_value(quick_xml::XmlVersion::Implicit1_0).is_ok_and(|v| gone.contains(v.as_ref()));
                        if !is_ref {
                            o.push_attribute(a);
                        }
                    }
                    w.write_event(if is_start { Event::Start(o) } else { Event::Empty(o) })?;
                } else {
                    w.write_event(ev.clone())?;
                }
                if !is_start {
                    ns.pop();
                }
            }
            Event::End(_) => {
                ns.pop();
                w.write_event(ev.clone())?;
            }
            _ => w.write_event(ev.clone())?,
        }
    }
    Ok(w.into_inner())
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

pub const LOOKED: &[&str] = &[
    "author, company, editing time, template path, custom properties, previews",
    "comments, tracked changes (the copy holds them accepted), hidden sheets and the text only they used",
    "list of sheet and heading names, editing session marks, hidden data blocks, printer settings",
    "photos inside (JPEG, PNG, WebP): position, camera, owner",
    "links to files on a computer, embedded objects, hidden slides, cell notes and speaker notes (kept unless you choose to remove them)",
    "parts that nothing in the file points to any more",
];
pub const NOT_LOOKED: &[&str] = &[
    "the words in the document, cells and slides (a name typed in the text stays)",
    "hidden text (shown, kept)",
    "the content of embedded objects and of charts' cached values",
    "pictures of other kinds (TIFF, EMF, WMF, HEIC)",
    "macros (not supported: docx, xlsx and pptx files do not hold any)",
];
