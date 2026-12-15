//! What a page lists (fonts, pictures, states, colours) and the numbers of the objects. Programs name and number these
//! in the order in which they came up while the file was written, so a font that only the covered text used shifts
//! every later name and number. Every page therefore gets lists of its own that hold only what it still uses, under new
//! names in the order of use, and the objects of the copy are numbered in the order in which they are reached.

use super::content::decode;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// The lists and the first letter of the new names in each.
pub const LISTS: [(&[u8], &str); 7] = [(b"Font", "F"), (b"ExtGState", "G"), (b"XObject", "X"), (b"ColorSpace", "C"), (b"Pattern", "P"), (b"Shading", "S"), (b"Properties", "M")];

/// Something with instructions and lists of its own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Holder {
    Page(ObjectId),
    /// A form, a tiling pattern or the look of an annotation.
    Stream(ObjectId),
}

pub fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match doc.dereference(o).ok()?.1 {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

fn empty() -> Dictionary {
    Dictionary::new()
}

/// The list, and the place of the name among the operands, that an instruction refers to.
pub fn slot(op: &Operation) -> Option<(usize, usize)> {
    let (list, at) = match op.operator.as_str() {
        "Tf" => (0, 0),
        "gs" => (1, 0),
        "Do" => (2, 0),
        "cs" | "CS" => (3, 0),
        "scn" | "SCN" => (4, op.operands.len().checked_sub(1)?),
        "sh" => (5, 0),
        "BDC" | "DP" => (6, 1),
        _ => return None,
    };
    matches!(op.operands.get(at), Some(Object::Name(_))).then_some((list, at))
}

/// New lists for some instructions, which are changed to the new names.
fn new_lists(doc: &mut Document, ops: &mut [Operation], res: &Dictionary) -> Dictionary {
    let old: Vec<Dictionary> = LISTS.iter().map(|(k, _)| res.get(k).ok().and_then(|o| dict_of(doc, o)).cloned().unwrap_or_default()).collect();
    let mut names: BTreeMap<(usize, Vec<u8>), Vec<u8>> = BTreeMap::new();
    let mut new: Vec<Dictionary> = LISTS.iter().map(|_| empty()).collect();
    // colours that stand for the plain ones of the device count without being named
    for k in [b"DefaultGray".as_slice(), b"DefaultRGB", b"DefaultCMYK"] {
        if let Ok(v) = old[3].get(k) {
            new[3].set(k.to_vec(), v.clone());
        }
    }
    let mut rename = |doc: &mut Document, list: usize, n: &mut Vec<u8>| {
        let Ok(v) = old[list].get(n) else { return };
        let count = names.keys().filter(|k| k.0 == list).count();
        let to = names.entry((list, n.clone())).or_insert_with(|| {
            let to = if super::planted("old_names") { n.clone() } else { format!("{}{}", LISTS[list].1, count + 1).into_bytes() };
            // a font written into the list itself becomes an object, so that it can be cut like the others
            let v = match v {
                Object::Dictionary(_) if list == 0 && !super::planted("fonts_in_lists") => Object::Reference(doc.add_object(v.clone())),
                v => v.clone(),
            };
            new[list].set(to.clone(), v);
            to
        });
        *n = to.clone();
    };
    for op in ops.iter_mut() {
        if let Some((list, at)) = slot(op) {
            if let Object::Name(n) = &mut op.operands[at] {
                rename(doc, list, n);
            }
        } else if op.operator == "BI" {
            if let Some(Object::Stream(s)) = op.operands.first_mut() {
                for k in [b"CS".as_slice(), b"ColorSpace"] {
                    if let Ok(Object::Name(n)) = s.dict.get_mut(k) {
                        rename(doc, 3, n);
                    }
                }
            }
        }
    }
    let mut out = empty();
    for ((k, _), d) in LISTS.iter().zip(new) {
        if !d.is_empty() {
            out.set(k.to_vec(), Object::Dictionary(d));
        }
    }
    out
}

/// The lists of a page, its own or those of the group of pages above it.
pub fn page_lists(doc: &Document, pid: ObjectId) -> Dictionary {
    match doc.get_page_resources(pid) {
        Ok((Some(r), _)) => r.clone(),
        Ok((None, ids)) => ids.first().and_then(|i| doc.get_dictionary(*i).ok()).cloned().unwrap_or_default(),
        Err(_) => empty(),
    }
}

/// The instructions and the lists of a page or a form.
pub fn read(doc: &Document, h: Holder) -> Option<(Vec<Operation>, Dictionary)> {
    match h {
        Holder::Page(pid) => Some((decode(doc, pid).ok()?, page_lists(doc, pid))),
        Holder::Stream(id) => {
            let Ok(Object::Stream(s)) = doc.get_object(id) else { return None };
            let bytes = s.decompressed_content_with_limit(64 << 20).ok()?;
            let res = s.dict.get(b"Resources").ok().and_then(|o| dict_of(doc, o)).cloned().unwrap_or_default();
            Some((super::content::known(Content::decode(&bytes).ok()?.operations), res))
        }
    }
}

/// Writes instructions (and lists) back.
pub fn write(doc: &mut Document, h: Holder, ops: Vec<Operation>, res: Option<Dictionary>) -> Option<()> {
    let bytes = Content { operations: ops }.encode().ok()?;
    match h {
        Holder::Page(pid) => {
            let mut st = lopdf::Stream::new(empty(), bytes);
            let _ = st.compress();
            let id = doc.add_object(Object::Stream(st));
            let p = doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()).ok()?;
            p.set("Contents", Object::Reference(id));
            if let Some(r) = res {
                p.set("Resources", Object::Dictionary(r));
            }
        }
        Holder::Stream(id) => {
            let Ok(Object::Stream(s)) = doc.get_object_mut(id) else { return None };
            s.dict.remove(b"Filter");
            s.dict.remove(b"DecodeParms");
            s.set_plain_content(bytes);
            let _ = s.compress();
            if let Some(r) = res {
                s.dict.set("Resources", Object::Dictionary(r));
            }
        }
    }
    Some(())
}

/// The streams with instructions that a set of lists leads to: forms, tiling patterns, the groups of soft masks.
fn inner(doc: &Document, res: &Dictionary) -> Vec<ObjectId> {
    let list = |k: &[u8]| res.get(k).ok().and_then(|o| dict_of(doc, o)).map(|d| d.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>()).unwrap_or_default();
    let mut out = Vec::new();
    for o in list(b"XObject") {
        if let Object::Reference(r) = o {
            if doc.get_object(r).ok().and_then(|o| o.as_stream().ok()).is_some_and(|s| s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Form")) {
                out.push(r);
            }
        }
    }
    for o in list(b"Pattern") {
        if let Object::Reference(r) = o {
            if matches!(doc.get_object(r), Ok(Object::Stream(_))) {
                out.push(r);
            }
        }
    }
    for o in list(b"ExtGState") {
        if let Some(r) = dict_of(doc, &o).and_then(|d| d.get(b"SMask").ok()).and_then(|o| dict_of(doc, o)).and_then(|d| d.get(b"G").ok()).and_then(|o| o.as_reference().ok()) {
            out.push(r);
        }
    }
    out
}

/// The streams that draw the annotations of a page.
fn looks(doc: &Document, pid: ObjectId) -> Vec<ObjectId> {
    let mut out = Vec::new();
    let annots = doc.get_dictionary(pid).ok().and_then(|p| p.get(b"Annots").ok()).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
    for a in annots.into_iter().flatten() {
        let Some(ap) = dict_of(doc, a).and_then(|d| d.get(b"AP").ok()).and_then(|o| dict_of(doc, o)) else { continue };
        for (_, v) in ap.iter() {
            match doc.dereference(v) {
                Ok((_, Object::Dictionary(d))) => out.extend(d.iter().filter_map(|(_, v)| v.as_reference().ok())),
                Ok((Some(id), Object::Stream(_))) => out.push(id),
                _ => {}
            }
        }
    }
    out
}

/// Gives every page and everything it draws lists of its own, in the order of use, without what is not used. The
/// answer: the pages (counted from 1) with something that could not be read, which were left as they are.
pub fn tidy(doc: &mut Document) -> BTreeSet<usize> {
    let mut dark: BTreeSet<usize> = BTreeSet::new();
    // a form done before, and the lists it borrowed when it had none of its own
    let mut seen: HashMap<ObjectId, Option<Dictionary>> = HashMap::new();
    for (no, pid) in doc.get_pages() {
        let no = no as usize;
        let mut todo: VecDeque<(ObjectId, Dictionary, usize)> = VecDeque::new();
        let Some((mut ops, res)) = read(doc, Holder::Page(pid)) else {
            dark.insert(no);
            // what it inherits is written into it, so that everything it may show is found from it
            let own = page_lists(doc, pid);
            if let Ok(p) = doc.get_object_mut(pid).and_then(|p| p.as_dict_mut()) {
                p.set("Resources", Object::Dictionary(own));
            }
            continue;
        };
        let lists = new_lists(doc, &mut ops, &res);
        for id in inner(doc, &lists) {
            todo.push_back((id, res.clone(), 1));
        }
        for id in looks(doc, pid) {
            todo.push_back((id, empty(), 1));
        }
        if write(doc, Holder::Page(pid), ops, Some(lists)).is_none() {
            dark.insert(no);
        }
        while let Some((id, parent, depth)) = todo.pop_front() {
            if let Some(borrowed) = seen.get(&id) {
                if borrowed.as_ref().is_some_and(|b| *b != parent) {
                    dark.insert(no);
                }
                continue;
            }
            let own = matches!(doc.get_object(id), Ok(Object::Stream(s)) if s.dict.has(b"Resources"));
            let Some((mut ops, res)) = read(doc, Holder::Stream(id)).filter(|_| depth < 12) else {
                dark.insert(no);
                continue;
            };
            let res = if own { res } else { parent.clone() };
            seen.insert(id, (!own).then_some(parent));
            let lists = new_lists(doc, &mut ops, &res);
            for i in inner(doc, &lists) {
                todo.push_back((i, res.clone(), depth + 1));
            }
            if write(doc, Holder::Stream(id), ops, Some(lists)).is_none() {
                dark.insert(no);
            }
        }
    }
    dark
}

/// Every page, then what it draws, in order; each once. The lists must be tidy.
pub fn holders(doc: &Document, dark: &BTreeSet<usize>) -> Vec<Holder> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<ObjectId> = BTreeSet::new();
    for (no, pid) in doc.get_pages() {
        if dark.contains(&(no as usize)) {
            continue;
        }
        out.push(Holder::Page(pid));
        let mut todo: VecDeque<ObjectId> = inner(doc, &page_lists(doc, pid)).into();
        todo.extend(looks(doc, pid));
        while let Some(id) = todo.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            out.push(Holder::Stream(id));
            if let Ok(Object::Stream(s)) = doc.get_object(id) {
                if let Some(r) = s.dict.get(b"Resources").ok().and_then(|o| dict_of(doc, o)) {
                    todo.extend(inner(doc, r));
                }
            }
        }
    }
    out
}

fn refs(o: &Object, skip: &[&[u8]], out: &mut Vec<ObjectId>) {
    match o {
        Object::Reference(r) => out.push(*r),
        Object::Array(a) => a.iter().for_each(|x| refs(x, skip, out)),
        Object::Dictionary(d) => d.iter().filter(|(k, _)| !skip.contains(&k.as_slice())).for_each(|(_, v)| refs(v, skip, out)),
        Object::Stream(s) => s.dict.iter().filter(|(k, _)| !skip.contains(&k.as_slice())).for_each(|(_, v)| refs(v, skip, out)),
        _ => {}
    }
}

/// Every object that one object leads to, itself included, without the ways that lead to other pages.
pub fn reach_of(doc: &Document, from: &Object) -> BTreeSet<ObjectId> {
    let mut r = Vec::new();
    refs(from, &[], &mut r);
    r.into_iter().flat_map(|id| reach(doc, id)).collect()
}

/// Every object that an object leads to, itself included, apart from what belongs to other places.
pub fn reach(doc: &Document, from: ObjectId) -> BTreeSet<ObjectId> {
    const ELSEWHERE: [&[u8]; 11] = [b"Parent", b"P", b"Popup", b"IRT", b"Dest", b"A", b"AA", b"B", b"StructParent", b"StructParents", b"Page"];
    let mut seen = BTreeSet::from([from]);
    let mut todo = vec![from];
    while let Some(id) = todo.pop() {
        if let Ok(o) = doc.get_object(id) {
            let mut r = Vec::new();
            refs(o, &ELSEWHERE, &mut r);
            todo.extend(r.into_iter().filter(|r| seen.insert(*r)));
        }
    }
    seen
}

/// The fonts that a page leads to.
pub fn fonts_of(doc: &Document, pid: ObjectId) -> BTreeSet<ObjectId> {
    let font = |d: &Dictionary| d.get(b"Type").is_ok_and(|o| o.as_name().ok() == Some(b"Font")) || d.has(b"BaseFont") || d.has(b"CharProcs");
    reach(doc, pid).into_iter().filter(|id| doc.get_dictionary(*id).is_ok_and(font)).collect()
}

/// Numbers the objects in the order in which they are reached from the catalog; what nothing leads to is left out.
pub fn canonical(doc: &mut Document) {
    if super::planted("old_numbers") {
        doc.prune_objects();
        doc.renumber_objects();
        return;
    }
    let mut number: HashMap<ObjectId, u32> = HashMap::new();
    let mut order: Vec<ObjectId> = Vec::new();
    let mut todo: VecDeque<ObjectId> = VecDeque::new();
    let reached = |o: &Object, number: &mut HashMap<ObjectId, u32>, order: &mut Vec<ObjectId>, todo: &mut VecDeque<ObjectId>| {
        let mut r = Vec::new();
        refs(o, &[], &mut r);
        for id in r {
            if doc.objects.contains_key(&id) && !number.contains_key(&id) {
                order.push(id);
                number.insert(id, order.len() as u32);
                todo.push_back(id);
            }
        }
    };
    for k in [b"Root".as_slice(), b"Info"] {
        if let Ok(o) = doc.trailer.get(k) {
            reached(o, &mut number, &mut order, &mut todo);
            while let Some(id) = todo.pop_front() {
                if let Some(o) = doc.objects.get(&id) {
                    reached(o, &mut number, &mut order, &mut todo);
                }
            }
        }
    }
    fn change(o: &mut Object, number: &HashMap<ObjectId, u32>) {
        match o {
            Object::Reference(r) => match number.get(r) {
                Some(n) => *r = (*n, 0),
                None => *o = Object::Null,
            },
            Object::Array(a) => a.iter_mut().for_each(|x| change(x, number)),
            Object::Dictionary(d) => d.iter_mut().for_each(|(_, v)| change(v, number)),
            Object::Stream(s) => s.dict.iter_mut().for_each(|(_, v)| change(v, number)),
            _ => {}
        }
    }
    let mut new = BTreeMap::new();
    for (i, id) in order.iter().enumerate() {
        if let Some(mut o) = doc.objects.remove(id) {
            change(&mut o, &number);
            new.insert((i as u32 + 1, 0), o);
        }
    }
    doc.objects = new;
    doc.trailer.iter_mut().for_each(|(_, v)| change(v, &number));
    doc.max_id = order.len() as u32;
}
