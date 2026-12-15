//! Type 1 font programs, as TeX and older programs embed them. The outlines of all glyphs are read and written as a CFF
//! program, which is then cut like any other. Nothing else of the old program goes along: not its shared pieces (which
//! are there for the letters that the maker needed), its hints, its names or its notes.

use std::collections::BTreeMap;

const BAD: &str = "a Type 1 font program that cannot be read";

/// A program read: the outlines as CFF, the name of every glyph, and the glyphs of the codes inside the program.
pub struct Read {
    pub cff: Vec<u8>,
    pub names: Vec<String>,
    pub codes: BTreeMap<u8, u16>,
}

fn decrypt(d: &[u8], mut r: u16, skip: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len());
    for &c in d {
        out.push(c ^ (r >> 8) as u8);
        r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
    }
    out.drain(..skip.min(out.len()));
    out
}

fn find(d: &[u8], what: &[u8], from: usize) -> Option<usize> {
    d.get(from..)?.windows(what.len()).position(|w| w == what).map(|p| p + from)
}

/// The headers of the pieces of a PFB file are taken out.
fn joined(d: &[u8]) -> Vec<u8> {
    let (mut out, mut at) = (Vec::new(), 0);
    while d.len() > at + 6 && d[at] == 0x80 && matches!(d[at + 1], 1 | 2) {
        let n = u32::from_le_bytes([d[at + 2], d[at + 3], d[at + 4], d[at + 5]]) as usize;
        let Some(p) = d.get(at + 6..at + 6 + n) else { break };
        out.extend_from_slice(p);
        at += 6 + n;
    }
    if at == 0 {
        d.to_vec()
    } else {
        out
    }
}

/// Words of PostScript one after the other, with the place after each.
struct Words<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Words<'a> {
    fn next(&mut self) -> Option<&'a [u8]> {
        let space = |c: u8| matches!(c, b' ' | b'\n' | b'\r' | b'\t' | 0 | 12);
        let own = |c: u8| matches!(c, b'[' | b']' | b'{' | b'}');
        loop {
            while self.d.get(self.at).is_some_and(|c| space(*c)) {
                self.at += 1;
            }
            if self.d.get(self.at) != Some(&b'%') {
                break;
            }
            while self.d.get(self.at).is_some_and(|c| !matches!(c, b'\n' | b'\r')) {
                self.at += 1;
            }
        }
        let a = self.at;
        let first = *self.d.get(a)?;
        self.at += 1;
        if !own(first) {
            while self.d.get(self.at).is_some_and(|c| !space(*c) && !own(*c) && *c != b'/' && *c != b'%') {
                self.at += 1;
            }
        }
        Some(&self.d[a..self.at])
    }

    fn number(&mut self) -> Option<f64> {
        std::str::from_utf8(self.next()?).ok()?.parse().ok()
    }

    /// The bytes that follow "length RD ": one space stands between the word and the bytes.
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.number().filter(|n| (0.0..=65535.0).contains(n))? as usize;
        self.next()?;
        let a = self.at + 1;
        self.at = a + n;
        self.d.get(a..a + n)
    }
}

pub type Point = (f64, f64);

/// One glyph as straight and curved pieces.
#[derive(Default)]
pub struct Outline {
    pub width: f64,
    side: f64,
    /// Moves, lines and curves with their points (one, one, three).
    pub pieces: Vec<Vec<Point>>,
    pub moves: Vec<bool>,
}

struct Reader<'a> {
    subrs: &'a [Vec<u8>],
    glyphs: &'a BTreeMap<String, Vec<u8>>,
    out: Outline,
    stack: Vec<f64>,
    post: Vec<f64>,
    now: Point,
    flex: Option<Vec<Point>>,
    steps: usize,
}

impl Reader<'_> {
    fn piece(&mut self, p: Vec<Point>, moves: bool) {
        self.now = *p.last().unwrap_or(&self.now);
        self.out.pieces.push(p);
        self.out.moves.push(moves);
    }

    fn step(&mut self, dx: f64, dy: f64) {
        let p = (self.now.0 + dx, self.now.1 + dy);
        match &mut self.flex {
            Some(f) => {
                f.push(p);
                self.now = p;
            }
            None => self.piece(vec![p], true),
        }
    }

    fn line(&mut self, dx: f64, dy: f64) {
        self.piece(vec![(self.now.0 + dx, self.now.1 + dy)], false);
    }

    fn curve(&mut self, d: [f64; 6]) {
        let a = (self.now.0 + d[0], self.now.1 + d[1]);
        let b = (a.0 + d[2], a.1 + d[3]);
        self.piece(vec![a, b, (b.0 + d[4], b.1 + d[5])], false);
    }

    /// Runs instructions; true when the glyph is at its end.
    fn run(&mut self, code: &[u8], depth: usize) -> Option<bool> {
        if depth > 12 {
            return None;
        }
        let mut i = 0;
        while i < code.len() {
            self.steps += 1;
            if self.steps > 200_000 || self.stack.len() > 256 {
                return None;
            }
            let b = code[i];
            i += 1;
            match b {
                32..=246 => self.stack.push(b as f64 - 139.0),
                247..=250 => {
                    self.stack.push((b as f64 - 247.0) * 256.0 + *code.get(i)? as f64 + 108.0);
                    i += 1;
                }
                251..=254 => {
                    self.stack.push(-(b as f64 - 251.0) * 256.0 - *code.get(i)? as f64 - 108.0);
                    i += 1;
                }
                255 => {
                    self.stack.push(i32::from_be_bytes(code.get(i..i + 4)?.try_into().ok()?) as f64);
                    i += 4;
                }
                10 => {
                    let k = self.stack.pop()?;
                    let s = self.subrs.get(k as usize)?.clone();
                    if self.run(&s, depth + 1)? {
                        return Some(true);
                    }
                }
                11 => return Some(false),
                14 => return Some(true),
                12 => {
                    let c = *code.get(i)?;
                    i += 1;
                    match c {
                        12 => {
                            let (b, a) = (self.stack.pop()?, self.stack.pop()?);
                            self.stack.push(a / b);
                        }
                        16 => self.other()?,
                        17 => self.stack.push(self.post.pop()?),
                        33 => self.stack.clear(),
                        6 => {
                            let [asb, adx, ady, base, accent] = self.args::<5>()?;
                            return self.composed(asb, adx, ady, base as u8, accent as u8, depth).map(|_| true);
                        }
                        7 => {
                            let [sx, sy, wx, _] = self.args::<4>()?;
                            (self.out.side, self.out.width, self.now) = (sx, wx, (sx, sy));
                        }
                        0..=2 => self.stack.clear(),
                        _ => return None,
                    }
                }
                13 => {
                    let [s, w] = self.args::<2>()?;
                    (self.out.side, self.out.width, self.now) = (s, w, (s, 0.0));
                }
                1 | 3 => self.stack.clear(),
                4 => self.args::<1>().map(|[y]| self.step(0.0, y))?,
                5 => self.args::<2>().map(|[x, y]| self.line(x, y))?,
                6 => self.args::<1>().map(|[x]| self.line(x, 0.0))?,
                7 => self.args::<1>().map(|[y]| self.line(0.0, y))?,
                8 => self.args::<6>().map(|d| self.curve(d))?,
                // the next piece always begins with a move, which closes the piece before it
                9 => self.stack.clear(),
                21 => self.args::<2>().map(|[x, y]| self.step(x, y))?,
                22 => self.args::<1>().map(|[x]| self.step(x, 0.0))?,
                30 => self.args::<4>().map(|[a, b, c, d]| self.curve([0.0, a, b, c, d, 0.0]))?,
                31 => self.args::<4>().map(|[a, b, c, d]| self.curve([a, 0.0, b, c, 0.0, d]))?,
                _ => return None,
            }
        }
        Some(false)
    }

    /// The last numbers on the stack, which is empty after it.
    fn args<const N: usize>(&mut self) -> Option<[f64; N]> {
        let a = self.stack.len().checked_sub(N)?;
        let v = self.stack[a..].try_into().ok();
        self.stack.clear();
        v
    }

    /// The shared pieces that PostScript does: a flat curve in seven moves, and the change of hints.
    fn other(&mut self) -> Option<()> {
        let (what, n) = (self.stack.pop()?, self.stack.pop()? as usize);
        let a = self.stack.len().checked_sub(n)?;
        let args = self.stack.split_off(a);
        match what as i64 {
            1 => self.flex = Some(Vec::new()),
            2 => {}
            0 => {
                let p = <[Point; 7]>::try_from(self.flex.take()?).ok()?;
                self.piece(vec![p[1], p[2], p[3]], false);
                self.piece(vec![p[4], p[5], p[6]], false);
                self.post = vec![p[6].1, p[6].0];
            }
            3 => self.post = args,
            _ => return None,
        }
        Some(())
    }

    /// A letter with its accent, both by their place in the standard encoding.
    fn composed(&mut self, asb: f64, adx: f64, ady: f64, base: u8, accent: u8, depth: usize) -> Option<()> {
        let name = |c: u8| -> Option<String> {
            Some(match c {
                b'A'..=b'Z' | b'a'..=b'z' => (c as char).to_string(),
                193..=200 | 202 | 203 | 205..=207 => {
                    ["grave", "acute", "circumflex", "tilde", "macron", "breve", "dotaccent", "dieresis", "", "ring", "cedilla", "", "hungarumlaut", "ogonek", "caron"]
                        [c as usize - 193]
                        .into()
                }
                245 => "dotlessi".into(),
                _ => return None,
            })
        };
        let (side, width) = (self.out.side, self.out.width);
        for (c, at) in [(base, (0.0, 0.0)), (accent, (side - asb + adx, ady))] {
            let code = self.glyphs.get(&name(c)?)?.clone();
            let from = self.out.pieces.len();
            self.stack.clear();
            self.run(&code, depth + 1)?;
            for p in self.out.pieces[from..].iter_mut().flatten() {
                *p = (p.0 + at.0, p.1 + at.1);
            }
        }
        (self.out.side, self.out.width) = (side, width);
        Some(())
    }
}

fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut at = 1u32;
    out.extend(at.to_be_bytes());
    for i in items {
        at += i.len() as u32;
        out.extend(at.to_be_bytes());
    }
    items.iter().for_each(|i| out.extend(i));
    out
}

/// A number of a glyph: whole ones in three bytes, others in sixteen bits before and after the point.
fn number(out: &mut Vec<u8>, v: f64) {
    if v.fract() == 0.0 {
        out.push(28);
        out.extend((v as i16).to_be_bytes());
    } else {
        out.push(255);
        out.extend(((v * 65536.0).round() as i32).to_be_bytes());
    }
}

/// A glyph as the instructions of a CFF program, its points multiplied by `m`.
pub fn glyph(o: &Outline, m: &[f64; 4]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    number(&mut out, o.width * m[0]);
    let grid = |v: f64| if (v - v.round()).abs() < 1e-6 { v.round() } else { (v * 64.0).round() / 64.0 };
    let mut now = (0.0, 0.0);
    let mut open = false;
    for (p, moves) in o.pieces.iter().zip(&o.moves) {
        if !moves && !open {
            // a piece that begins without a move begins where the glyph does
            out.extend([139, 22]);
        }
        open = true;
        for q in p {
            let to = (grid(q.0 * m[0] + q.1 * m[2]), grid(q.0 * m[1] + q.1 * m[3]));
            let d = (to.0 - now.0, to.1 - now.1);
            if d.0.abs() > 16000.0 || d.1.abs() > 16000.0 || !d.0.is_finite() || !d.1.is_finite() {
                return None;
            }
            number(&mut out, d.0);
            number(&mut out, d.1);
            now = to;
        }
        out.push(match (moves, p.len()) {
            (true, _) => 21,
            (false, 1) => 5,
            _ => 8,
        });
    }
    out.push(14);
    Some(out)
}

/// Reads a program and writes its glyphs as CFF: the empty glyph first, the others in the order of their names.
pub fn read(data: &[u8]) -> Result<Read, String> {
    read_it(data).ok_or_else(|| BAD.to_string())
}

fn read_it(data: &[u8]) -> Option<Read> {
    let d = joined(data);
    let e = find(&d, b"eexec", 0)? + 5;
    let clear = &d[..e];
    let mut a = e;
    while d.get(a).is_some_and(|c| matches!(c, b' ' | b'\n' | b'\r' | b'\t')) {
        a += 1;
    }
    let hidden = &d[a..];
    let hex = hidden.len() > 8 && hidden[..8].iter().all(|c| c.is_ascii_hexdigit());
    let private = if hex {
        let v: Vec<u8> = hidden.iter().filter_map(|c| (*c as char).to_digit(16)).map(|v| v as u8).collect();
        decrypt(&v.as_chunks::<2>().0.iter().map(|c| c[0] << 4 | c[1]).collect::<Vec<u8>>(), 55665, 4)
    } else {
        decrypt(hidden, 55665, 4)
    };
    // the scale, and the slant that some programs add
    let mut w = Words { d: clear, at: find(clear, b"/FontMatrix", 0)? + 11 };
    w.next()?;
    let mut m = [0.0; 6];
    for v in m.iter_mut() {
        *v = w.number()?;
    }
    if m[4] != 0.0 || m[5] != 0.0 {
        return None;
    }
    let m = [m[0] * 1000.0, m[1] * 1000.0, m[2] * 1000.0, m[3] * 1000.0].map(|v| if (v - v.round()).abs() < 1e-9 { v.round() } else { v });
    let skip = find(&private, b"/lenIV", 0).and_then(|p| Words { d: &private, at: p + 6 }.number()).unwrap_or(4.0);
    let plain = |b: &[u8]| if skip < 0.0 { b.to_vec() } else { decrypt(b, 4330, skip as usize) };
    let chars = find(&private, b"/CharStrings", 0)?;
    let mut subrs: Vec<Vec<u8>> = Vec::new();
    if let Some(p) = find(&private, b"/Subrs", 0).filter(|p| *p < chars) {
        let mut w = Words { d: &private, at: p + 6 };
        let n = w.number().filter(|n| (0.0..=65535.0).contains(n))? as usize;
        subrs = vec![Vec::new(); n];
        w.next()?;
        while let Some(t) = w.next() {
            if t == b"dup" {
                let k = w.number()? as usize;
                let b = plain(w.bytes()?);
                *subrs.get_mut(k)? = b;
            } else if t.starts_with(b"/") || w.at > chars {
                break;
            }
        }
    }
    let mut glyphs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut w = Words { d: &private, at: chars + 12 };
    while let Some(t) = w.next() {
        if let Some(n) = t.strip_prefix(b"/") {
            let n = std::str::from_utf8(n).ok()?.to_string();
            let b = plain(w.bytes()?);
            glyphs.insert(n, b);
        } else if t == b"end" && !glyphs.is_empty() {
            break;
        }
    }
    if glyphs.is_empty() || glyphs.len() > 65000 {
        return None;
    }
    let mut names = vec![".notdef".to_string()];
    names.extend(glyphs.keys().filter(|n| *n != ".notdef").cloned());
    let mut codes_of_glyphs = Vec::new();
    for n in &names {
        let mut r = Reader { subrs: &subrs, glyphs: &glyphs, out: Outline::default(), stack: Vec::new(), post: Vec::new(), now: (0.0, 0.0), flex: None, steps: 0 };
        if let Some(code) = glyphs.get(n) {
            r.run(code, 0)?;
        }
        codes_of_glyphs.push(glyph(&r.out, &m)?);
    }
    let codes = codes(clear, &names);
    Some(Read { cff: cff(&codes_of_glyphs)?, names, codes })
}

/// The encoding inside the program: `dup 65 /A put`. The standard one is only named there; its letters are found by name.
fn codes(clear: &[u8], names: &[String]) -> BTreeMap<u8, u16> {
    let mut out = BTreeMap::new();
    let Some(p) = find(clear, b"/Encoding", 0) else { return out };
    let mut w = Words { d: clear, at: p + 9 };
    let at: BTreeMap<&str, u16> = names.iter().enumerate().map(|(k, n)| (n.as_str(), k as u16)).collect();
    if w.next() == Some(b"StandardEncoding") {
        for c in (b'A'..=b'Z').chain(b'a'..=b'z') {
            if let Some(g) = at.get((c as char).to_string().as_str()) {
                out.insert(c, *g);
            }
        }
        return out;
    }
    while let Some(t) = w.next() {
        match t {
            b"dup" => {
                if let (Some(c), Some(n)) = (w.number(), w.next()) {
                    let g = n.strip_prefix(b"/").and_then(|n| std::str::from_utf8(n).ok()).and_then(|n| at.get(n));
                    if let Some(g) = g.filter(|_| (0.0..256.0).contains(&c)) {
                        out.insert(c as u8, *g);
                    }
                }
            }
            b"def" | b"readonly" | b"eexec" => break,
            _ => {}
        }
    }
    out
}

/// The glyphs as a program that the cut of CFF programs reads. The names in it are numbers.
pub fn cff(glyphs: &[Vec<u8>]) -> Option<Vec<u8>> {
    let n = u16::try_from(glyphs.len()).ok()?;
    let five = |v: usize| -> Vec<u8> {
        let mut b = vec![29];
        b.extend((v as i32).to_be_bytes());
        b
    };
    let top = |charset: usize, chars: usize, private: usize| -> Vec<u8> {
        let mut t = Vec::new();
        for (v, op) in [(charset, &[15u8][..]), (chars, &[17])] {
            t.extend(five(v));
            t.extend(op);
        }
        t.extend(five(0));
        t.extend(five(private));
        t.push(18);
        t
    };
    let mut out = vec![1, 0, 4, 4];
    out.extend(index(&[b"Font".to_vec()]));
    let names: Vec<Vec<u8>> = (1..n).map(|k| format!("g{k}").into_bytes()).collect();
    let after = [index(&names), index(&[])].concat();
    let charset = out.len() + index(&[top(0, 0, 0)]).len() + after.len();
    let mut set = Vec::new();
    if n > 1 {
        set.push(2);
        set.extend(391u16.to_be_bytes());
        set.extend((n - 2).to_be_bytes());
    } else {
        set.push(0);
    }
    let chars = index(glyphs);
    let at = charset + set.len();
    out.extend(index(&[top(charset, at, at + chars.len())]));
    out.extend(after);
    out.extend(set);
    out.extend(chars);
    Some(out)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn encrypt(d: &[u8], mut r: u16) -> Vec<u8> {
        [0u8; 4]
            .iter()
            .chain(d)
            .map(|p| {
                let c = p ^ (r >> 8) as u8;
                r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
                c
            })
            .collect()
    }

    fn called(c: u8) -> String {
        if c == b' ' {
            "space".into()
        } else {
            (c as char).to_string()
        }
    }

    /// A program with one glyph for each letter: a triangle whose size follows from the letter, drawn by a piece of
    /// its own that only this glyph uses, as the programs that TeX embeds have them.
    pub fn sample(letters: &[u8]) -> Vec<u8> {
        let num = |v: i32| -> Vec<u8> { [vec![255], v.to_be_bytes().to_vec()].concat() };
        let mut p =
            format!("dup /Private 8 dict dup begin /RD {{string currentfile exch readstring pop}} executeonly def /lenIV 4 def /Subrs {} array\n", letters.len()).into_bytes();
        for (k, c) in letters.iter().enumerate() {
            let code = [num(100), num(*c as i32), vec![21], num(300), vec![6], num(-150), num(400 + *c as i32), vec![5, 9, 11]].concat();
            let code = encrypt(&code, 4330);
            p.extend(format!("dup {k} {} RD ", code.len()).into_bytes());
            p.extend(code);
            p.extend(b" NP\n");
        }
        p.extend(format!("ND\n2 index /CharStrings {} dict dup begin\n", letters.len() + 1).into_bytes());
        let mut one = |n: &str, code: Vec<u8>| {
            let code = encrypt(&code, 4330);
            p.extend(format!("/{n} {} RD ", code.len()).into_bytes());
            p.extend(code);
            p.extend(b" ND\n");
        };
        one(".notdef", [num(0), num(600), vec![13, 14]].concat());
        for (k, c) in letters.iter().enumerate() {
            one(&called(*c), [num(0), num(600), vec![13], num(k as i32), vec![10, 14]].concat());
        }
        p.extend(b"end end readonly put mark currentfile closefile\n");
        let mut d = b"%!PS-AdobeFont-1.0: Sample\n/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n/Encoding 256 array 0 1 255 {1 index exch /.notdef put} for\n".to_vec();
        for c in letters {
            d.extend(format!("dup {} /{} put\n", c, called(*c)).into_bytes());
        }
        d.extend(b"readonly def\ncurrentfile eexec\n");
        d.extend(encrypt(&p, 55665));
        d.extend([b'0'; 512]);
        d
    }

    #[test]
    fn the_glyphs_of_a_type_1_program_are_read_and_cut() {
        let r = read(&sample(b"ABxyz")).unwrap();
        assert_eq!(r.names, [".notdef", "A", "B", "x", "y", "z"]);
        assert_eq!(r.codes.get(&b'x'), Some(&3));
        let (cut, b) = super::super::cff::cut(&r.cff, &[3, 1]).unwrap();
        let t = super::super::cff::Glyphs::new(&cut).unwrap();
        assert_eq!(t.count(), 3);
        for (g, c) in [(1, b'x'), (2, b'A')] {
            assert_eq!(t.bounds(g), Some(Some([100.0, c as f64, 400.0, 400.0 + 2.0 * c as f64])));
        }
        assert_eq!(b, [100.0, 65.0, 400.0, 640.0]);
    }

    #[test]
    fn a_broken_type_1_program_is_an_error_not_a_crash() {
        let d = sample(b"AB");
        for cut in [0, 10, 60, d.len() / 2, d.len() - 560] {
            let _ = read(&d[..cut]);
        }
        for at in (0..d.len()).step_by(7) {
            let mut e = d.clone();
            e[at] ^= 0x55;
            let _ = read(&e);
        }
    }
}
