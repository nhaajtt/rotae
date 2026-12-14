//! PDF: the information fields, extended information (XMP), attachments, scripts, comments and markup,
//! page previews, and earlier versions kept inside the file. The clean copy is the document written
//! out again from what is still referenced, so earlier saves are not in it. Hidden layers are reported,
//! not removed: the content under them is not told apart from the rest yet.

use super::{f, Report};
use anyhow::{bail, Result};
use lopdf::{Dictionary, Document, Object, ObjectId};

fn text(o: &Object) -> String {
    match o {
        Object::String(b, _) => {
            if b.starts_with(&[0xFE, 0xFF]) {
                let u: Vec<u16> = b[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&u)
            } else {
                String::from_utf8_lossy(b).to_string()
            }
        }
        Object::Name(n) => String::from_utf8_lossy(n).to_string(),
        _ => String::new(),
    }
}

fn open(d: &[u8]) -> Result<Document> {
    let doc = Document::load_mem(d).map_err(|e| anyhow::anyhow!("this PDF could not be read: {e}"))?;
    if doc.is_encrypted() {
        bail!("this PDF is protected with a password; remove the protection first");
    }
    Ok(doc)
}

fn dict<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    doc.dereference(o).ok().and_then(|(_, o)| o.as_dict().ok())
}

fn revisions(d: &[u8]) -> usize {
    let n = d.windows(5).filter(|w| *w == b"%%EOF").count();
    let linearized = d.iter().take(2048).collect::<Vec<_>>().windows(11).any(|w| w.iter().map(|b| **b).eq(b"/Linearized".iter().copied()));
    if linearized {
        n.saturating_sub(2)
    } else {
        n.saturating_sub(1)
    }
}

/// Page-level keys that carry previews or extra data.
const PAGE_EXTRAS: &[&[u8]] = &[b"Thumb", b"Metadata", b"PieceInfo", b"AA"];
/// Annotations that are part of how the page looks or works, not comments.
const KEEP_ANNOTS: &[&[u8]] = &[b"Link", b"Widget"];

fn annot_is_comment(doc: &Document, a: &Object) -> Option<(String, String, bool)> {
    let a = dict(doc, a)?;
    let sub = a.get(b"Subtype").ok().map(text).unwrap_or_default();
    if KEEP_ANNOTS.contains(&sub.as_bytes()) {
        return None;
    }
    let who = a.get(b"T").ok().map(text).unwrap_or_default();
    let what = a.get(b"Contents").ok().map(text).unwrap_or_default();
    Some((sub.clone(), format!("{who}{}{what}", if who.is_empty() || what.is_empty() { "" } else { ": " }), sub == "FileAttachment"))
}

pub fn read(d: &[u8]) -> Result<Report> {
    let doc = open(d)?;
    let mut out = Vec::new();
    if let Some(info) = doc.trailer.get(b"Info").ok().and_then(|i| dict(&doc, i)) {
        for (key, kind, label) in [
            (&b"Author"[..], "person", "Author"),
            (b"Creator", "software", "Made with"),
            (b"Producer", "software", "Converted by"),
            (b"Title", "other", "Title"),
            (b"Subject", "other", "Subject"),
            (b"Keywords", "other", "Keywords"),
            (b"CreationDate", "time", "Created"),
            (b"ModDate", "time", "Changed"),
        ] {
            if let Some(v) = info.get(key).ok().map(text).filter(|v| !v.trim().is_empty()) {
                out.push(f(kind, label, v, true));
            }
        }
    }
    let cat = doc.catalog().map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(Ok(len)) = cat.get(b"Metadata").ok().and_then(|m| doc.dereference(m).ok()).map(|(_, m)| m.as_stream().map(|s| s.content.len())) {
        out.push(f("other", "Extended information (XMP)", format!("{len} bytes"), true));
    }
    if cat.get(b"PieceInfo").is_ok() {
        out.push(f("software", "Editing program data", "kept by the program that made the file", true));
    }
    if let Some(names) = cat.get(b"Names").ok().and_then(|n| dict(&doc, n)) {
        if let Some(ef) = names.get(b"EmbeddedFiles").ok().and_then(|e| dict(&doc, e)) {
            let n = ef.get(b"Names").ok().and_then(|n| doc.dereference(n).ok()).and_then(|(_, n)| n.as_array().ok().map(|a| a.len() / 2)).unwrap_or(1);
            out.push(f("attachment", "Attached files", format!("{n} file(s) inside the PDF"), true));
        }
        if names.get(b"JavaScript").is_ok() {
            out.push(f("hidden", "Scripts", "JavaScript that runs when the PDF is used", true));
        }
    }
    let script_open = cat.get(b"OpenAction").ok().and_then(|o| dict(&doc, o)).is_some_and(|a| a.get(b"JS").is_ok() || a.get(b"S").ok().map(text).as_deref() == Some("JavaScript"));
    if script_open || cat.get(b"AA").is_ok() {
        out.push(f("hidden", "Actions that run on opening", "a script or action starts when the PDF opens", true));
    }
    if let Some(oc) = cat.get(b"OCProperties").ok().and_then(|o| dict(&doc, o)) {
        let off = oc
            .get(b"D")
            .ok()
            .and_then(|d| dict(&doc, d))
            .and_then(|d| d.get(b"OFF").ok())
            .and_then(|o| doc.dereference(o).ok())
            .and_then(|(_, o)| o.as_array().ok().map(|a| a.len()))
            .unwrap_or(0);
        if off > 0 {
            out.push(f("hidden", "Hidden layers", format!("{off} layer(s) switched off; their content is still in the file"), false));
        }
    }
    let (mut comments, mut thumbs, mut files) = (Vec::new(), 0, 0);
    for (_, pid) in doc.get_pages() {
        let Ok(page) = doc.get_object(pid).and_then(|p| p.as_dict()) else { continue };
        if page.has(b"Thumb") {
            thumbs += 1;
        }
        if page.has(b"PieceInfo") || page.has(b"AA") {
            thumbs += 0;
        }
        if let Some(annots) = page.get(b"Annots").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok()) {
            for a in annots {
                if let Some((sub, what, file)) = annot_is_comment(&doc, a) {
                    if file {
                        files += 1;
                    } else {
                        comments.push(if what.is_empty() { sub } else { what });
                    }
                }
            }
        }
    }
    if !comments.is_empty() {
        out.push(f("comment", "Comments and markup", format!("{}: {}", comments.len(), comments.first().cloned().unwrap_or_default()), true));
    }
    if files > 0 {
        out.push(f("attachment", "Attached files on pages", format!("{files} file(s)"), true));
    }
    if thumbs > 0 {
        out.push(f("thumbnail", "Small page previews", format!("{thumbs} page(s)"), true));
    }
    let rev = revisions(d);
    if rev > 0 {
        out.push(f("revision", "Earlier versions inside the file", format!("saved {} more time(s) on top of the first version; the old text can still be recovered", rev), true));
    }
    Ok(Report { format: "PDF".into(), findings: out })
}

fn strip_page(doc: &mut Document, pid: ObjectId) {
    let annots: Vec<Object> = {
        let Ok(page) = doc.get_object(pid).and_then(|p| p.as_dict()) else { return };
        page.get(b"Annots").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok().cloned()).unwrap_or_default()
    };
    let keep: Vec<Object> = annots.into_iter().filter(|a| annot_is_comment(doc, a).is_none()).collect();
    if let Ok(page) = doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()) {
        for k in PAGE_EXTRAS {
            page.remove(k);
        }
        if page.has(b"Annots") {
            if keep.is_empty() {
                page.remove(b"Annots");
            } else {
                page.set("Annots", Object::Array(keep));
            }
        }
    }
}

pub fn clean(d: &[u8]) -> Result<Vec<u8>> {
    let mut doc = open(d)?;
    doc.trailer.remove(b"Info");
    doc.trailer.remove(b"ID");
    doc.trailer.remove(b"Prev");
    doc.trailer.remove(b"XRefStm");
    let root = doc.trailer.get(b"Root").ok().and_then(|r| r.as_reference().ok());
    if let Some(root) = root {
        let names: Option<ObjectId> = doc.get_object(root).ok().and_then(|c| c.as_dict().ok()).and_then(|c| c.get(b"Names").ok()).and_then(|n| n.as_reference().ok());
        if let Ok(cat) = doc.get_object_mut(root).and_then(|c| c.as_dict_mut()) {
            for k in [&b"Metadata"[..], b"PieceInfo", b"AA", b"Threads", b"OpenAction"] {
                cat.remove(k);
            }
            if let Ok(Object::Dictionary(n)) = cat.get_mut(b"Names") {
                n.remove(b"EmbeddedFiles");
                n.remove(b"JavaScript");
            }
        }
        if let Some(id) = names {
            if let Ok(n) = doc.get_object_mut(id).and_then(|n| n.as_dict_mut()) {
                n.remove(b"EmbeddedFiles");
                n.remove(b"JavaScript");
            }
        }
    }
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for pid in pages {
        strip_page(&mut doc, pid);
    }
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| anyhow::anyhow!("the clean PDF could not be written: {e}"))?;
    Ok(out)
}
