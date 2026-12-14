//! A check of an Office package before it is handed over: every relationship id a part uses must exist in that part's
//! relationships, every inner relationship target must exist, every declared part must exist. A copy that has a fault
//! the original did not have is refused (Excel and Word call such files damaged). This is a guard inside Clean; the
//! proof that it works is made outside the program (tools/officecheck and the Open XML SDK validator).

use anyhow::{bail, Result};
use quick_xml::{events::Event, Reader};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

/// The part size above which a part is not read; such a part is a fault of its own.
const PART_LIMIT: u64 = 256 << 20;

const REL_NS: [&str; 2] = ["http://schemas.openxmlformats.org/officeDocument/2006/relationships", "http://purl.oclc.org/ooxml/officeDocument/relationships"];
const VML_OFFICE_NS: &str = "urn:schemas-microsoft-com:office:office";

struct Package {
    parts: BTreeMap<String, Vec<u8>>,
    too_big: BTreeSet<String>,
}

fn parts(d: &[u8], limit: u64) -> Result<Package> {
    let mut z = zip::ZipArchive::new(Cursor::new(d))?;
    let mut p = Package { parts: BTreeMap::new(), too_big: BTreeSet::new() };
    for i in 0..z.len() {
        let e = z.by_index(i)?;
        if e.is_dir() {
            continue;
        }
        let n = e.name()?.into_owned();
        let mut b = Vec::new();
        e.take(limit + 1).read_to_end(&mut b)?;
        if b.len() as u64 > limit {
            p.too_big.insert(n);
        } else {
            p.parts.insert(n, b);
        }
    }
    Ok(p)
}

fn attrs(e: &quick_xml::events::BytesStart<'_>) -> Vec<(String, String)> {
    e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|s| s.into_owned()).unwrap_or_default())).collect()
}

/// The namespace declarations in force while reading an XML part: other programs choose other prefixes than `r:`.
#[derive(Default)]
pub(super) struct NsScope {
    stack: Vec<Vec<(String, String)>>,
}

impl NsScope {
    fn decls(e: &quick_xml::events::BytesStart<'_>) -> Vec<(String, String)> {
        attrs(e).into_iter().filter_map(|(k, v)| if k == "xmlns" { Some((String::new(), v)) } else { k.strip_prefix("xmlns:").map(|p| (p.to_string(), v)) }).collect()
    }
    /// Call for a start tag before using `uri_of` on its attributes; keep it until `pop`.
    pub(super) fn push(&mut self, e: &quick_xml::events::BytesStart<'_>) {
        self.stack.push(Self::decls(e));
    }
    pub(super) fn pop(&mut self) {
        self.stack.pop();
    }
    fn uri_of(&self, prefix: &str) -> Option<&str> {
        self.stack.iter().rev().flat_map(|d| d.iter().rev()).find(|(p, _)| p == prefix).map(|(_, u)| u.as_str())
    }
    /// Whether the attribute is in the relationships namespace (any prefix, either standard).
    pub(super) fn is_rel_attr(&self, key: &str) -> bool {
        key.split_once(':').is_some_and(|(p, _)| p != "xmlns" && self.uri_of(p).is_some_and(|u| REL_NS.contains(&u)))
    }
    fn is_relid(&self, key: &str) -> bool {
        key.split_once(':').is_some_and(|(p, l)| l == "relid" && self.uri_of(p) == Some(VML_OFFICE_NS))
    }
}

/// Reads every element of an XML part; a part that is not well-formed (error, unclosed element, nothing) is an Err.
fn walk(data: &[u8], mut cb: impl FnMut(&quick_xml::events::BytesStart<'_>, &NsScope)) -> std::result::Result<(), String> {
    let mut r = Reader::from_reader(data);
    let mut ns = NsScope::default();
    let mut seen_root = false;
    loop {
        match r.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => {
                seen_root = true;
                ns.push(&e);
                cb(&e, &ns);
            }
            Event::Empty(e) => {
                seen_root = true;
                ns.push(&e);
                cb(&e, &ns);
                ns.pop();
            }
            Event::End(_) => ns.pop(),
            Event::Eof => {
                if !ns.stack.is_empty() {
                    return Err("an element is not closed".into());
                }
                if !seen_root {
                    return Err("no content".into());
                }
                return Ok(());
            }
            _ => {}
        }
    }
}

fn rel_ids(rels: &[u8]) -> BTreeSet<String> {
    let mut s = BTreeSet::new();
    let _ = walk(rels, |e, _| {
        if e.local_name().as_ref() == "Relationship" {
            s.extend(attrs(e).into_iter().filter(|(k, _)| k == "Id").map(|x| x.1));
        }
    });
    s
}

/// All faults of a package, each as one line. The lines do not carry offsets, so the same fault in the original and in
/// the copy gives the same line.
pub fn faults(d: &[u8]) -> Result<BTreeSet<String>> {
    faults_limit(d, PART_LIMIT)
}

pub(super) fn faults_limit(d: &[u8], limit: u64) -> Result<BTreeSet<String>> {
    let pk = parts(d, limit)?;
    let p = &pk.parts;
    let low: BTreeSet<String> = p.keys().chain(pk.too_big.iter()).map(|n| n.to_lowercase()).collect();
    let mut out = BTreeSet::new();
    for n in &pk.too_big {
        out.insert(format!("part too large to check: {n}"));
    }
    for (n, data) in p {
        let ln = n.to_lowercase();
        let is_xml = ln.ends_with(".rels") || ln.ends_with(".xml") || ln.ends_with(".vml");
        if !is_xml {
            continue;
        }
        let ids = if ln.ends_with(".rels") { BTreeSet::new() } else { p.get(&super::office::rels_of(n)).map(|r| rel_ids(r)).unwrap_or_default() };
        let base = if ln.ends_with(".rels") { super::office::rels_owner(n).map(|x| x.0).unwrap_or_default() } else { String::new() };
        let mut found = BTreeSet::new();
        let res = walk(data, |e, ns| {
            if ln.ends_with(".rels") {
                if e.local_name().as_ref() != "Relationship" {
                    return;
                }
                let a = attrs(e);
                if a.iter().any(|(k, v)| k == "TargetMode" && v == "External") {
                    return;
                }
                if let Some((_, t)) = a.iter().find(|(k, _)| k == "Target") {
                    if !t.is_empty() && !t.starts_with('#') && !low.contains(&super::office::resolve(&base, t).to_lowercase()) {
                        found.insert(format!("target gone: {n} -> {t}"));
                    }
                }
            } else {
                for (k, v) in attrs(e) {
                    if (ns.is_rel_attr(&k) || ns.is_relid(&k)) && !v.is_empty() && !ids.contains(&v) {
                        found.insert(format!("dangling: {n} {k}={v}"));
                    }
                }
            }
        });
        out.extend(found);
        if res.is_err() {
            out.insert(format!("not well-formed: {n}"));
        }
    }
    if let Some(ct) = p.get("[Content_Types].xml") {
        let _ = walk(ct, |e, _| {
            if e.local_name().as_ref() == "Override" {
                if let Some((_, pn)) = attrs(e).into_iter().find(|(k, _)| k == "PartName") {
                    if !low.contains(&pn.trim_start_matches('/').to_lowercase()) {
                        out.insert(format!("declared but gone: {pn}"));
                    }
                }
            }
        });
    }
    Ok(out)
}

/// Refuses a copy that has a fault the original did not have.
pub fn check(original: &[u8], copy: &[u8]) -> Result<()> {
    let before = faults(original).unwrap_or_default();
    let new: Vec<String> = faults(copy)?.difference(&before).cloned().collect();
    if !new.is_empty() {
        let shown = new.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
        bail!("the copy would not open cleanly in Office ({} broken link{}: {shown}), so it was not kept", new.len(), if new.len() == 1 { "" } else { "s" });
    }
    Ok(())
}
