//! PDF: the information fields, extended information (XMP), attachments, scripts, comments and markup,
//! page previews, and earlier versions kept inside the file. The clean copy is the document written
//! out again from what is still referenced, so earlier saves are not in it. Hidden layers are reported,
//! not removed: the content under them is not told apart from the rest yet.

use super::{f, Options, Report};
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
/// Annotations people draw, stamp and type with: how pages are signed and filled in. They are shown with a count and
/// removed unless the person keeps them.
const DRAWN_ANNOTS: &[&str] = &["Ink", "Stamp", "FreeText", "Line", "Square", "Circle", "Polygon", "PolyLine", "Caret"];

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

fn is_drawn(sub: &str) -> bool {
    DRAWN_ANNOTS.contains(&sub)
}

/// Every dictionary in the file (stream dictionaries included).
fn all_dicts(doc: &Document) -> impl Iterator<Item = (ObjectId, &Dictionary)> {
    doc.objects.iter().filter_map(|(id, o)| match o {
        Object::Dictionary(d) => Some((*id, d)),
        Object::Stream(s) => Some((*id, &s.dict)),
        _ => None,
    })
}

/// Every dictionary inside an object, however deep (actions sit inside annotations).
fn collect_dicts<'a>(o: &'a Object, out: &mut Vec<&'a Dictionary>) {
    match o {
        Object::Dictionary(d) => {
            out.push(d);
            d.iter().for_each(|(_, v)| collect_dicts(v, out));
        }
        Object::Stream(s) => {
            out.push(&s.dict);
            s.dict.iter().for_each(|(_, v)| collect_dicts(v, out));
        }
        Object::Array(a) => a.iter().for_each(|v| collect_dicts(v, out)),
        _ => {}
    }
}

/// An action that runs a script or starts a program (the action itself or one chained after it).
fn action_runs_code(doc: &Document, o: &Object, depth: usize) -> bool {
    if depth > 8 {
        return true;
    }
    let Some(a) = dict(doc, o) else { return false };
    if a.has(b"JS") || matches!(a.get(b"S").ok().map(text).as_deref(), Some("JavaScript" | "Launch")) {
        return true;
    }
    match a.get(b"Next") {
        Ok(Object::Array(v)) => v.iter().any(|n| action_runs_code(doc, n, depth + 1)),
        Ok(n) => action_runs_code(doc, n, depth + 1),
        Err(_) => false,
    }
}

/// How many scripts and program launches hang on fields, links, annotations and pages (not the catalog: those are listed on their own).
fn count_code_actions(doc: &Document) -> usize {
    fn walk(doc: &Document, o: &Object, n: &mut usize) {
        match o {
            Object::Dictionary(d) => one(doc, d, n),
            Object::Stream(s) => one(doc, &s.dict, n),
            Object::Array(a) => a.iter().for_each(|v| walk(doc, v, n)),
            _ => {}
        }
    }
    fn one(doc: &Document, d: &Dictionary, n: &mut usize) {
        if d.get(b"Type").ok().map(text).as_deref() == Some("Catalog") {
            return;
        }
        if d.get(b"A").is_ok_and(|a| action_runs_code(doc, a, 0)) {
            *n += 1;
        }
        if let Some(aa) = d.get(b"AA").ok().and_then(|a| dict(doc, a)) {
            *n += aa.iter().filter(|(_, a)| action_runs_code(doc, a, 0)).count();
        }
        d.iter().filter(|(k, _)| k.as_slice() != b"Parent" && k.as_slice() != b"P").for_each(|(_, v)| walk(doc, v, n));
    }
    let mut n = 0;
    for o in doc.objects.values() {
        walk(doc, o, &mut n);
    }
    n
}

/// Takes the scripts and program launches off fields, links, annotations and pages.
fn strip_code_actions(doc: &mut Document) {
    fn strip(doc: &Document, o: &mut Object) {
        match o {
            Object::Dictionary(d) => one(doc, d),
            Object::Stream(s) => one(doc, &mut s.dict),
            Object::Array(a) => a.iter_mut().for_each(|v| strip(doc, v)),
            _ => {}
        }
    }
    fn one(doc: &Document, d: &mut Dictionary) {
        if d.get(b"Type").ok().map(text).as_deref() != Some("Catalog") {
            d.remove(b"AA");
            if d.get(b"A").is_ok_and(|a| action_runs_code(doc, a, 0)) {
                d.remove(b"A");
            }
        }
        for (k, v) in d.iter_mut() {
            if k.as_slice() != b"Parent" && k.as_slice() != b"P" {
                strip(doc, v);
            }
        }
    }
    let ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in ids {
        if let Some(mut o) = doc.objects.remove(&id) {
            strip(doc, &mut o);
            doc.objects.insert(id, o);
        }
    }
}

fn is_dct(s: &lopdf::Stream) -> bool {
    s.dict.get(b"Subtype").ok().map(text).as_deref() == Some("Image")
        && match s.dict.get(b"Filter") {
            Ok(Object::Name(n)) => n == b"DCTDecode",
            Ok(Object::Array(a)) => a.iter().any(|x| matches!(x, Object::Name(n) if n == b"DCTDecode")),
            _ => false,
        }
}

pub(super) fn is_local_path(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    l.starts_with("file:") || l.starts_with("\\\\") || (l.len() > 2 && l.as_bytes()[1] == b':' && (l.as_bytes()[2] == b'\\' || l.as_bytes()[2] == b'/'))
}

/// Which page shows text that may be hidden: how many pages draw a filled shape after text, and how many have invisible text.
fn hidden_text_pages(doc: &Document) -> (usize, usize) {
    let (mut covered, mut invisible) = (0, 0);
    for (_, pid) in doc.get_pages() {
        let bytes = doc.get_page_content(pid);
        let Ok(c) = lopdf::content::Content::decode(&bytes) else { continue };
        let (mut shown, mut cov, mut inv, mut mode) = (false, false, false, 0i64);
        for op in &c.operations {
            match op.operator.as_str() {
                "Tr" => mode = op.operands.first().and_then(|o| o.as_i64().ok()).unwrap_or(0),
                "Tj" | "TJ" | "'" | "\"" => {
                    if mode == 3 {
                        inv = true;
                    } else {
                        shown = true;
                    }
                }
                "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" if shown => cov = true,
                _ => {}
            }
        }
        covered += cov as usize;
        invisible += inv as usize;
    }
    (covered, invisible)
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
        for (k, v) in info.iter() {
            let key = String::from_utf8_lossy(k).to_string();
            if matches!(key.as_str(), "Author" | "Creator" | "Producer" | "Title" | "Subject" | "Keywords" | "CreationDate" | "ModDate") {
                continue;
            }
            let v = text(v);
            if !v.trim().is_empty() {
                out.push(f("other", &format!("Custom field ({key})"), v, true));
            }
        }
    }
    let cat = doc.catalog().map_err(|e| anyhow::anyhow!("{e}"))?;
    let xmp = all_dicts(&doc).filter(|(_, x)| x.has(b"Metadata")).count();
    if xmp > 0 {
        let len = cat.get(b"Metadata").ok().and_then(|m| doc.dereference(m).ok()).and_then(|(_, m)| m.as_stream().ok().map(|s| s.content.len()));
        out.push(f("other", "Extended information (XMP)", format!("{xmp} place(s){}", len.map(|l| format!(", the document's own {l} bytes")).unwrap_or_default()), true));
    }
    let piece = all_dicts(&doc).filter(|(_, x)| x.has(b"PieceInfo")).count();
    if piece > 0 {
        out.push(f("software", "Editing program data", format!("{piece} place(s) kept by the program that made the file"), true));
    }
    let (mut photos, mut other_pics) = (Vec::new(), 0);
    for o in doc.objects.values() {
        if let Object::Stream(s) = o {
            if is_dct(s) {
                if let Ok(r) = super::pic::read(&s.content) {
                    photos.extend(r.findings.into_iter().filter(|x| x.kind != "credentials"));
                }
            } else if s.dict.get(b"Subtype").ok().map(text).as_deref() == Some("Image") && format!("{:?}", s.dict.get(b"Filter").ok()).contains("JPXDecode") {
                other_pics += 1;
            }
        }
    }
    for x in photos {
        out.push(f(&x.kind, &format!("Photo inside: {}", x.label), x.detail, x.removable));
    }
    if other_pics > 0 {
        out.push(f("other", "Pictures not looked into", format!("{other_pics} JPEG 2000 picture(s) inside; their details are not read or removed"), false));
    }
    let mut nested: Vec<&Dictionary> = Vec::new();
    for o in doc.objects.values() {
        collect_dicts(o, &mut nested);
    }
    let locals: Vec<String> = nested
        .iter()
        .filter_map(|x| {
            let s = x.get(b"S").ok().map(text).unwrap_or_default();
            let v = match s.as_str() {
                "URI" => x.get(b"URI").ok().map(text),
                "Launch" | "GoToR" | "GoToE" => x.get(b"F").ok().map(|o| match o {
                    Object::Dictionary(d) => d.get(b"F").ok().map(text).unwrap_or_default(),
                    o => text(o),
                }),
                _ => None,
            };
            v.filter(|p| s != "URI" || is_local_path(p))
        })
        .collect();
    if !locals.is_empty() {
        out.push(f("other", "Link to a file on a computer", format!("{}: {} (kept: it is a link, not a note)", locals.len(), locals[0]), false));
    }
    if let Some(af) = cat.get(b"AcroForm").ok().and_then(|a| dict(&doc, a)) {
        if af.has(b"XFA") {
            out.push(f("other", "Form data (XFA)", "a second copy of the form and its answers (kept)", false));
        }
    }
    let filled = all_dicts(&doc)
        .filter(|(_, x)| x.get(b"FT").ok().map(text).as_deref().is_some_and(|ft| ft != "Sig") && x.get(b"V").ok().map(text).is_some_and(|v| !v.trim().is_empty()))
        .count();
    if filled > 0 {
        out.push(f("other", "Filled form fields", format!("{filled} field(s) with answers in them (kept: they are the form)"), false));
    }
    for (_, x) in all_dicts(&doc) {
        if x.get(b"FT").ok().map(text).as_deref() == Some("Sig") {
            if let Some(v) = x.get(b"V").ok().and_then(|v| dict(&doc, v)) {
                let who = v.get(b"Name").ok().map(text).unwrap_or_default();
                out.push(f("person", "Digital signature", format!("{who} (cleaning makes this signature stop being valid)"), false));
            }
        }
    }
    if let Some(ol) = cat.get(b"Outlines").ok().and_then(|o| dict(&doc, o)) {
        if ol.has(b"First") {
            out.push(f("other", "Bookmarks", "their titles stay: they are part of the document", false));
        }
    }
    let scripts = all_dicts(&doc).filter(|(_, x)| x.get(b"S").ok().map(text).as_deref() == Some("JavaScript")).count();
    let removable_scripts = usize::from(cat.get(b"OpenAction").is_ok()) + usize::from(cat.get(b"Names").ok().and_then(|n| dict(&doc, n)).is_some_and(|n| n.has(b"JavaScript")));
    let _ = (scripts, removable_scripts);
    let code = count_code_actions(&doc);
    if code > 0 {
        out.push(f("hidden", "Scripts and program launches", format!("{code} on form fields, links, annotations or pages (JavaScript, or a program that starts)"), true));
    }
    let (covered, invisible) = hidden_text_pages(&doc);
    if covered > 0 {
        out.push(f("hidden", "Text under drawn shapes", format!("{covered} page(s) draw a filled shape after text; the text under it can still be read (kept)"), false));
    }
    if invisible > 0 {
        out.push(f("hidden", "Invisible text", format!("{invisible} page(s) hold text drawn invisible (a scan's text layer, or hidden words) (kept)"), false));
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
        let names: Vec<String> = oc
            .get(b"OCGs")
            .ok()
            .and_then(|o| doc.dereference(o).ok())
            .and_then(|(_, o)| o.as_array().ok().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|g| dict(&doc, g).and_then(|g| g.get(b"Name").ok().map(text)))
            .collect();
        if !names.is_empty() {
            out.push(f("other", "Layer names", names.join(", "), false));
        }
        if off > 0 {
            let off_names: Vec<String> = oc
                .get(b"D")
                .ok()
                .and_then(|d| dict(&doc, d))
                .and_then(|d| d.get(b"OFF").ok())
                .and_then(|o| doc.dereference(o).ok())
                .and_then(|(_, o)| o.as_array().ok().cloned())
                .unwrap_or_default()
                .iter()
                .map(|g| dict(&doc, g).and_then(|g| g.get(b"Name").ok().map(text)).filter(|n| !n.is_empty()).unwrap_or_else(|| "unnamed".into()))
                .collect();
            let words = if off == 1 { "1 layer that is not shown is".to_string() } else { format!("{off} layers that are not shown are") };
            out.push(f("hidden", "Hidden layers", format!("{words} still in it: {} (kept)", off_names.join(", ")), false));
        }
    }
    let (mut comments, mut thumbs, mut files, mut drawn) = (Vec::new(), 0, 0, 0);
    for (_, pid) in doc.get_pages() {
        let Ok(page) = doc.get_object(pid).and_then(|p| p.as_dict()) else { continue };
        if page.has(b"Thumb") {
            thumbs += 1;
        }
        if let Some(annots) = page.get(b"Annots").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok()) {
            for a in annots {
                if let Some((sub, what, file)) = annot_is_comment(&doc, a) {
                    if file {
                        files += 1;
                    } else if is_drawn(&sub) {
                        drawn += 1;
                    } else {
                        comments.push(if what.is_empty() { sub } else { what });
                    }
                }
            }
        }
    }
    if !comments.is_empty() {
        out.push(f("markup", "Comments and markup", format!("{}: {}", comments.len(), comments.first().cloned().unwrap_or_default()), true));
    }
    if drawn > 0 {
        out.push(f(
            "markup",
            "Drawings, stamps and typed notes",
            format!("{drawn} on the pages; removing them changes what the pages show (people sign and fill in PDFs this way)"),
            true,
        ));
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
    Ok(Report { format: "PDF".into(), findings: out, ..Default::default() })
}

fn strip_page(doc: &mut Document, pid: ObjectId, keep_markup: bool) {
    let annots: Vec<Object> = {
        let Ok(page) = doc.get_object(pid).and_then(|p| p.as_dict()) else { return };
        page.get(b"Annots").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_array().ok().cloned()).unwrap_or_default()
    };
    let mut scrub: Vec<ObjectId> = Vec::new();
    let keep: Vec<Object> = annots
        .into_iter()
        .filter(|a| match annot_is_comment(doc, a) {
            None => true,
            // attached files are never kept; the rest only when the person keeps drawings, stamps and notes
            Some((_, _, file)) => {
                let kept = keep_markup && !file;
                if kept {
                    if let Ok(id) = a.as_reference() {
                        scrub.push(id);
                    }
                }
                kept
            }
        })
        .collect();
    // kept markup loses who made it and when, and what it was a reply to
    for id in scrub {
        if let Ok(d) = doc.get_object_mut(id).and_then(|o| o.as_dict_mut()) {
            for k in [&b"T"[..], b"Subj", b"CreationDate", b"M", b"IRT", b"RC", b"Popup"] {
                d.remove(k);
            }
        }
    }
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

/// How many fonts, pictures, patterns and the like each page lists in its resources.
fn resource_entries(doc: &Document) -> Vec<usize> {
    let mut v = Vec::new();
    for (_, pid) in doc.get_pages() {
        let mut n = 0;
        if let Ok((res, ids)) = doc.get_page_resources(pid) {
            let mut dicts: Vec<&Dictionary> = res.into_iter().collect();
            dicts.extend(ids.into_iter().filter_map(|id| doc.get_object(id).ok().and_then(|o| o.as_dict().ok())));
            for r in dicts {
                for (_, sub) in r.iter() {
                    n += dict(doc, sub).map(|d| d.len()).unwrap_or(0);
                }
            }
        }
        v.push(n);
    }
    v
}

fn refs_in(o: &Object, out: &mut std::collections::BTreeSet<ObjectId>) {
    match o {
        Object::Reference(id) => {
            out.insert(*id);
        }
        Object::Array(a) => a.iter().for_each(|x| refs_in(x, out)),
        Object::Dictionary(d) => d.iter().for_each(|(_, x)| refs_in(x, out)),
        Object::Stream(s) => s.dict.iter().for_each(|(_, x)| refs_in(x, out)),
        _ => {}
    }
}

/// Objects the file text holds ("12 0 obj") that something points to but that did not load: the file's index lists
/// too few objects, and a copy written from what did load would lose them.
pub(super) fn unloaded_objects(d: &[u8], doc: &Document) -> usize {
    let mut wanted = std::collections::BTreeSet::new();
    doc.objects.values().for_each(|o| refs_in(o, &mut wanted));
    wanted.retain(|id| !doc.objects.contains_key(id));
    if wanted.is_empty() {
        return 0;
    }
    wanted
        .iter()
        .filter(|(n, g)| {
            let pat = format!("{n} {g} obj");
            d.windows(pat.len()).enumerate().any(|(i, w)| w == pat.as_bytes() && (i == 0 || !d[i - 1].is_ascii_digit()))
        })
        .count()
}

pub fn clean(d: &[u8], o: &Options) -> Result<Vec<u8>> {
    let mut doc = open(d)?;
    if unloaded_objects(d, &doc) > 0 {
        bail!("this PDF has parts that Clean cannot read (its index of objects is incomplete), so a copy would not be the same document; no copy was made");
    }
    let before = resource_entries(&doc);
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
    strip_code_actions(&mut doc);
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for pid in pages {
        strip_page(&mut doc, pid, o.keep_markup);
    }
    // extended information and editing-program data hang on many kinds of objects, not only the catalog
    for obj in doc.objects.values_mut() {
        let d = match obj {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &mut s.dict,
            _ => continue,
        };
        d.remove(b"Metadata");
        d.remove(b"PieceInfo");
    }
    // photos inside: their own details (position, camera) go the same way as in a loose picture
    for obj in doc.objects.values_mut() {
        if let Object::Stream(s) = obj {
            if is_dct(s) {
                if let Ok(c) = super::pic::clean(&s.content, &Options::default()) {
                    let n = c.len();
                    s.content = c;
                    s.dict.set("Length", n as i64);
                }
            }
        }
    }
    doc.prune_objects();
    // the object count in the file follows the objects that are left
    doc.renumber_objects();
    if resource_entries(&doc).iter().zip(&before).any(|(a, b)| a < b) {
        bail!("this PDF is built in a way Clean cannot rewrite without changing how its pages look, so no copy was made");
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| anyhow::anyhow!("the clean PDF could not be written: {e}"))?;
    Ok(out)
}

pub const LOOKED: &[&str] = &[
    "information fields, including your own fields",
    "extended information (XMP) and editing-program data on every object",
    "attachments, scripts and program launches (also on form fields, links and pages)",
    "comments, drawings, stamps and typed notes",
    "page previews and earlier saves kept inside the file",
    "photos inside (JPEG): position, camera, owner",
    "links to files on a computer, filled forms, signatures, bookmarks, layer names",
    "text drawn under a filled shape, invisible text",
];
pub const NOT_LOOKED: &[&str] = &[
    "the words on the pages (a name or number typed in the text stays)",
    "text hidden in ways other than under a filled shape or drawn invisible",
    "the content of hidden layers (shown, kept)",
    "pictures of other kinds (JPEG 2000, TIFF) and text inside pictures",
    "actions that send form data or open other documents (kept)",
];
