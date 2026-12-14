//! A check of an Office package before it is handed over: every relationship id a part uses must exist in that part's
//! relationships, every inner relationship target must exist, every declared part must exist. A copy that has a fault
//! the original did not have is refused (Excel and Word call such files damaged). This is a guard inside Clean; the
//! proof that it works is made outside the program (tools/officecheck and the Open XML SDK validator).

use anyhow::{bail, Result};
use quick_xml::{events::Event, Reader};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

fn parts(d: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut z = zip::ZipArchive::new(Cursor::new(d))?;
    let mut m = BTreeMap::new();
    for i in 0..z.len() {
        let e = z.by_index(i)?;
        if e.is_dir() {
            continue;
        }
        let n = e.name()?.into_owned();
        let mut b = Vec::new();
        e.take(256 << 20).read_to_end(&mut b)?;
        m.insert(n, b);
    }
    Ok(m)
}

fn attrs(e: &quick_xml::events::BytesStart<'_>) -> Vec<(String, String)> {
    e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|s| s.into_owned()).unwrap_or_default())).collect()
}

fn rel_ids(rels: &[u8]) -> BTreeSet<String> {
    let mut r = Reader::from_reader(rels);
    let mut s = BTreeSet::new();
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                s.extend(attrs(&e).into_iter().filter(|(k, _)| k == "Id").map(|x| x.1));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    s
}

/// All faults of a package, each as one line.
pub fn faults(d: &[u8]) -> Result<BTreeSet<String>> {
    let p = parts(d)?;
    let low: BTreeSet<String> = p.keys().map(|n| n.to_lowercase()).collect();
    let mut out = BTreeSet::new();
    for (n, data) in &p {
        if n.ends_with(".rels") {
            let base = super::office::rels_owner(n).map(|x| x.0).unwrap_or_default();
            let mut r = Reader::from_reader(data.as_slice());
            while let Ok(ev) = r.read_event() {
                match ev {
                    Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                        let a = attrs(&e);
                        if a.iter().any(|(k, v)| k == "TargetMode" && v == "External") {
                            continue;
                        }
                        if let Some((_, t)) = a.iter().find(|(k, _)| k == "Target") {
                            if !t.is_empty() && !t.starts_with('#') && !low.contains(&super::office::resolve(&base, t).to_lowercase()) {
                                out.insert(format!("target gone: {n} -> {t}"));
                            }
                        }
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
        } else if n.ends_with(".xml") || n.ends_with(".vml") {
            let ids = p.get(&super::office::rels_of(n)).map(|r| rel_ids(r)).unwrap_or_default();
            let mut r = Reader::from_reader(data.as_slice());
            while let Ok(ev) = r.read_event() {
                match ev {
                    Event::Start(e) | Event::Empty(e) => {
                        for (k, v) in attrs(&e) {
                            if (k.starts_with("r:") || k == "o:relid") && !v.is_empty() && !ids.contains(&v) {
                                out.insert(format!("dangling: {n} {k}={v}"));
                            }
                        }
                    }
                    Event::Eof => break,
                    _ => {}
                }
            }
        }
    }
    if let Some(ct) = p.get("[Content_Types].xml") {
        let mut r = Reader::from_reader(ct.as_slice());
        while let Ok(ev) = r.read_event() {
            match ev {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Override" => {
                    if let Some((_, pn)) = attrs(&e).into_iter().find(|(k, _)| k == "PartName") {
                        if !low.contains(&pn.trim_start_matches('/').to_lowercase()) {
                            out.insert(format!("declared but gone: {pn}"));
                        }
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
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
