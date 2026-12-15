//! What a program sets before it draws (colours, line widths, fonts, spacing, states) is set again only where something
//! that stays is drawn with it. A program that sets the colour or the font again for every piece of text leaves as many
//! of these as the covered text had pieces; a colour that only the covered text had would be there too.

use super::content::num;
use super::lists::dict_of;
use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object};
use std::collections::BTreeMap;

/// The things that are set, in the order in which they are written. What one of them is now, is a list of instructions.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Thing {
    State,
    Fill,
    Stroke,
    Width,
    Cap,
    Join,
    Miter,
    Dash,
    Intent,
    Flat,
    Font,
    Letter,
    Word,
    Scale,
    Leading,
    Mode,
    Rise,
}
use Thing::*;

const ALL: [Thing; 17] = [State, Fill, Stroke, Width, Cap, Join, Miter, Dash, Intent, Flat, Font, Letter, Word, Scale, Leading, Mode, Rise];
const FILLED: [Thing; 4] = [State, Fill, Intent, Flat];
const STROKED: [Thing; 9] = [State, Stroke, Width, Cap, Join, Miter, Dash, Intent, Flat];
const WRITTEN: [Thing; 10] = [State, Fill, Intent, Flat, Font, Letter, Word, Scale, Mode, Rise];

fn thing(op: &str) -> Option<Thing> {
    Some(match op {
        "g" | "rg" | "k" | "cs" | "sc" | "scn" => Fill,
        "G" | "RG" | "K" | "CS" | "SC" | "SCN" => Stroke,
        "w" => Width,
        "J" => Cap,
        "j" => Join,
        "M" => Miter,
        "d" => Dash,
        "ri" => Intent,
        "i" => Flat,
        "Tf" => Font,
        "Tc" => Letter,
        "Tw" => Word,
        "Tz" => Scale,
        "TL" => Leading,
        "Tr" => Mode,
        "Ts" => Rise,
        _ => return None,
    })
}

type Now = BTreeMap<Thing, Vec<Operation>>;

fn same(a: &[Operation], b: &[Operation]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.operator == b.operator && a.operands == b.operands)
}

struct Settle<'a> {
    doc: &'a Document,
    states: Option<&'a Dictionary>,
    forms: Option<&'a Dictionary>,
    out: Vec<Operation>,
    /// What the page has set, and what is written of it so far.
    want: Now,
    have: Now,
}

impl Settle<'_> {
    fn write(&mut self, which: &[Thing]) {
        for t in ALL.iter().filter(|t| which.contains(t)) {
            let Some(w) = self.want.get(t) else { continue };
            if self.have.get(t).is_some_and(|h| same(h, w)) {
                continue;
            }
            self.out.extend(w.iter().cloned());
            self.have.insert(*t, w.clone());
        }
    }

    fn keys(&self, op: &Operation) -> Option<&Dictionary> {
        self.states?.get(op.operands.first()?.as_name().ok()?).ok().and_then(|o| dict_of(self.doc, o))
    }

    fn set(&mut self, op: &Operation) {
        let Some(t) = thing(&op.operator) else { return };
        let list = self.want.entry(t).or_default();
        // a colour belongs to the space that was chosen before it
        if matches!(op.operator.as_str(), "sc" | "scn" | "SC" | "SCN") && !list.is_empty() {
            list.truncate(1);
        } else {
            list.clear();
        }
        list.push(op.clone());
    }

    fn state(&mut self, op: &Operation) {
        // a state that also sets what instructions set is written where it stands
        const MIXED: [&[u8]; 8] = [b"LW", b"LC", b"LJ", b"ML", b"D", b"RI", b"FL", b"Font"];
        let Some(new) = self.keys(op).cloned() else {
            self.write(&ALL);
            self.out.push(op.clone());
            return;
        };
        if MIXED.iter().any(|k| new.has(k)) {
            self.write(&ALL);
            self.out.push(op.clone());
            // what it set is not known here any more: the next of each is written again
            for t in [Width, Cap, Join, Miter, Dash, Intent, Flat, Font] {
                self.want.remove(&t);
                self.have.remove(&t);
            }
            self.want.entry(State).or_default().push(op.clone());
            self.have.insert(State, self.want[&State].clone());
            return;
        }
        // an earlier one of which nothing is left goes
        let old = self.want.remove(&State).unwrap_or_default();
        let mut list: Vec<Operation> = old.into_iter().filter(|o| self.keys(o).is_none_or(|d| d.iter().any(|(k, _)| k != b"Type" && !new.has(k)))).collect();
        list.push(op.clone());
        self.want.insert(State, list);
    }
}

/// None when the instructions do not go together (a `Q` without a `q`).
pub fn settle(doc: &Document, ops: Vec<Operation>, res: &Dictionary) -> Option<Vec<Operation>> {
    let list = |k: &[u8]| res.get(k).ok().and_then(|o| dict_of(doc, o));
    let mut s = Settle { doc, states: list(b"ExtGState"), forms: list(b"XObject"), out: Vec::with_capacity(ops.len()), want: Now::new(), have: Now::new() };
    let mut stack: Vec<(Now, Now)> = Vec::new();
    let mut path: Vec<Operation> = Vec::new();
    let shows = |o: &Operation| matches!(o.operator.as_str(), "Tj" | "TJ" | "'" | "\"");
    let mut i = 0;
    while i < ops.len() {
        let op = &ops[i];
        i += 1;
        match op.operator.as_str() {
            "q" => {
                stack.push((s.want.clone(), s.have.clone()));
                s.out.push(op.clone());
            }
            "Q" => {
                (s.want, s.have) = stack.pop()?;
                s.out.push(op.clone());
            }
            "gs" => s.state(op),
            "m" | "l" | "re" | "c" | "v" | "y" | "h" | "W" | "W*" => path.push(op.clone()),
            "f" | "F" | "f*" | "S" | "s" | "B" | "B*" | "b" | "b*" | "n" => {
                match op.operator.as_str() {
                    "f" | "F" | "f*" => s.write(&FILLED),
                    "S" | "s" => s.write(&STROKED),
                    "n" => {}
                    _ => {
                        s.write(&FILLED);
                        s.write(&STROKED);
                    }
                }
                s.out.append(&mut path);
                s.out.push(op.clone());
            }
            "BT" => {
                let len = ops[i..].iter().position(|o| o.operator == "ET")?;
                if ops[i..i + len].iter().any(|o| shows(o) || matches!(o.operator.as_str(), "BDC" | "BMC" | "EMC" | "q" | "Q" | "Do" | "sh" | "BI")) {
                    s.out.push(op.clone());
                } else {
                    // nothing is written in it: only what it sets stays
                    ops[i..i + len].iter().for_each(|o| if o.operator == "gs" { s.state(o) } else { s.set(o) });
                    if let Some(t) = ops[i..i + len].iter().rfind(|o| matches!(o.operator.as_str(), "TD" | "TL")).filter(|o| o.operator == "TD") {
                        s.want.insert(Leading, vec![Operation::new("TL", vec![Object::Real(-t.operands.get(1).and_then(num)?)])]);
                    }
                    i += len + 1;
                }
            }
            "Tj" | "TJ" | "'" | "\"" => {
                s.write(&WRITTEN);
                if op.operator != "Tj" && op.operator != "TJ" {
                    s.write(&[Leading]);
                }
                let mode = s.want.get(&Mode).and_then(|m| m.first()).and_then(|o| o.operands.first()).and_then(num).unwrap_or(0.0);
                if !matches!(mode as i64, 0 | 3 | 4 | 7) {
                    s.write(&STROKED);
                }
                if op.operator == "\"" && op.operands.len() == 3 {
                    for (t, k, n) in [(Word, 0, "Tw"), (Letter, 1, "Tc")] {
                        let v = vec![Operation::new(n, vec![op.operands[k].clone()])];
                        s.want.insert(t, v.clone());
                        s.have.insert(t, v);
                    }
                }
                s.out.push(op.clone());
            }
            "T*" => {
                s.write(&[Leading]);
                s.out.push(op.clone());
            }
            "TD" => {
                let v = vec![Operation::new("TL", vec![Object::Real(-op.operands.get(1).and_then(num)?)])];
                s.want.insert(Leading, v.clone());
                s.have.insert(Leading, v);
                s.out.push(op.clone());
            }
            "sh" => {
                s.write(&[State, Intent, Flat]);
                s.out.push(op.clone());
            }
            "Do" | "BI" => {
                // a picture of one bit is painted in the colour; a form begins with everything that is set
                let x = op.operands.first().and_then(|o| o.as_name().ok()).and_then(|n| s.forms?.get(n).ok()).and_then(|o| dict_of(doc, o));
                let is = |k: &[u8], v: &[u8]| x.is_some_and(|d| d.get(k).is_ok_and(|o| o.as_name().ok() == Some(v)));
                let mask = op.operator == "BI" || x.is_some_and(|d| d.get(b"ImageMask").is_ok_and(|o| o.as_bool().unwrap_or(true)));
                match is(b"Subtype", b"Image") || op.operator == "BI" {
                    true if mask => s.write(&FILLED),
                    true => s.write(&[State, Intent, Flat]),
                    false => s.write(&ALL),
                }
                s.out.push(op.clone());
            }
            o if thing(o).is_some() => s.set(op),
            _ => s.out.push(op.clone()),
        }
    }
    s.out.append(&mut path);
    Some(s.out)
}
