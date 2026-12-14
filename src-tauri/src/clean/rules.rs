//! Private data found by rules with checksums, in text: payment cards (Luhn), IBANs (mod 97), Vietnamese
//! citizen numbers, US social security numbers, phone numbers, e-mail addresses, keys and tokens, and the
//! payload of bank and mail QR codes. Rules cannot read meaning: a name or an address written in words is
//! not found, and a number that passes a checksum by chance can be flagged. Every hit is shown to the person.

use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub kind: &'static str,
    pub range: Range<usize>,
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn luhn(digits: &str) -> bool {
    let mut sum = 0;
    let mut alt = false;
    for c in digits.bytes().rev() {
        let mut d = (c - b'0') as u32;
        if alt {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
        alt = !alt;
    }
    sum % 10 == 0
}

fn card_prefix(d: &str) -> bool {
    let n2: u32 = d[..2].parse().unwrap_or(0);
    let n4: u32 = d[..4].parse().unwrap_or(0);
    let len = d.len();
    (d.starts_with('4') && matches!(len, 13 | 16 | 19))
        || ((51..=55).contains(&n2) || (2221..=2720).contains(&n4)) && len == 16
        || (matches!(n2, 34 | 37) && len == 15)
        || ((n4 == 6011 || n2 == 65 || (644..=649).contains(&(n4 / 10))) && len == 16)
        || ((3528..=3589).contains(&n4) && (16..=19).contains(&len))
        || (n2 == 62 && (16..=19).contains(&len))
}

pub fn iban_ok(s: &str) -> bool {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    let len = match &s.get(..2) {
        Some("DE") => 22,
        Some("GB") => 22,
        Some("FR") => 27,
        Some("ES") => 24,
        Some("IT") => 27,
        Some("NL") => 18,
        Some("BE") => 16,
        Some("CH") => 21,
        Some("AT") => 20,
        Some("PT") => 25,
        Some("IE") => 22,
        Some("PL") => 28,
        Some("SE") => 24,
        Some("NO") => 15,
        Some("DK") => 18,
        Some("FI") => 18,
        Some("LU") => 20,
        _ => return false,
    };
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_alphanumeric()) || !s.as_bytes()[2..4].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let mut rem = 0u32;
    for b in s[4..].bytes().chain(s[..4].bytes()) {
        let v = if b.is_ascii_digit() { (b - b'0') as u32 } else { (b - b'A') as u32 + 10 };
        rem = if v > 9 { (rem * 100 + v) % 97 } else { (rem * 10 + v) % 97 };
    }
    rem == 1
}

/// Vietnamese citizen identity number (CCCD): 12 digits, province code, century and sex digit, birth year.
fn cccd_ok(d: &str) -> bool {
    if d.len() != 12 {
        return false;
    }
    let province: u32 = d[..3].parse().unwrap_or(0);
    const PROVINCES: &[u32] = &[
        1, 2, 4, 6, 8, 10, 11, 12, 14, 15, 17, 19, 20, 22, 24, 25, 26, 27, 30, 31, 33, 34, 35, 36, 37, 38, 40, 42, 44, 45, 46, 48, 49, 51, 52, 54, 56, 58, 60, 62, 64, 66, 67, 68,
        70, 72, 74, 75, 77, 79, 80, 82, 83, 84, 86, 87, 89, 91, 92, 93, 94, 95, 96,
    ];
    let century = d.as_bytes()[3] - b'0';
    let year: u32 = d[4..6].parse().unwrap_or(99);
    PROVINCES.contains(&province) && century <= 3 && (century < 2 || year <= 26)
}

fn ssn_ok(area: u32, group: u32, serial: u32) -> bool {
    area != 0 && area != 666 && area < 900 && group != 0 && serial != 0
}

/// Runs of digits (with single spaces or dashes inside) that start and end on a digit.
fn digit_runs(t: &str) -> Vec<(Range<usize>, String)> {
    let b = t.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() && (i == 0 || !is_word_byte(b[i - 1]) || b[i - 1].is_ascii_digit() && false) {
            let start = i;
            let mut digits = String::new();
            let mut j = i;
            while j < b.len() {
                if b[j].is_ascii_digit() {
                    digits.push(b[j] as char);
                    j += 1;
                } else if (b[j] == b' ' || b[j] == b'-') && j + 1 < b.len() && b[j + 1].is_ascii_digit() && digits.len() < 25 {
                    j += 1;
                } else {
                    break;
                }
            }
            if j >= b.len() || !is_word_byte(b[j]) {
                out.push((start..j, digits));
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

fn email_hits(t: &str, out: &mut Vec<Hit>) {
    let b = t.as_bytes();
    for (at, _) in t.match_indices('@') {
        let ok_local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
        let ok_dom = |c: u8| c.is_ascii_alphanumeric() || b".-".contains(&c);
        let mut s = at;
        while s > 0 && ok_local(b[s - 1]) {
            s -= 1;
        }
        let mut e = at + 1;
        while e < b.len() && ok_dom(b[e]) {
            e += 1;
        }
        // trailing dot belongs to the sentence
        while e > at + 1 && b[e - 1] == b'.' {
            e -= 1;
        }
        let dom = &t[at + 1..e];
        let tld = dom.rsplit('.').next().unwrap_or("");
        if s < at && dom.contains('.') && tld.len() >= 2 && tld.bytes().all(|c| c.is_ascii_alphabetic()) && !dom.starts_with('.') && !dom.contains("..") {
            out.push(Hit { kind: "e-mail address", range: s..e });
        }
    }
}

fn token_hits(t: &str, out: &mut Vec<Hit>) {
    let b = t.as_bytes();
    let take = |start: usize, ok: &dyn Fn(u8) -> bool| {
        let mut e = start;
        while e < b.len() && ok(b[e]) {
            e += 1;
        }
        e
    };
    let alnum = |c: u8| c.is_ascii_alphanumeric();
    let urlsafe = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    for (prefix, min, kind, ok) in [
        ("AKIA", 20usize, "access key (AWS)", &alnum as &dyn Fn(u8) -> bool),
        ("ASIA", 20, "access key (AWS)", &alnum),
        ("ghp_", 40, "token (GitHub)", &alnum),
        ("gho_", 40, "token (GitHub)", &alnum),
        ("github_pat_", 40, "token (GitHub)", &urlsafe),
        ("AIza", 39, "key (Google)", &urlsafe),
        ("xoxb-", 20, "token (Slack)", &urlsafe),
        ("xoxp-", 20, "token (Slack)", &urlsafe),
        ("sk_live_", 20, "key (Stripe)", &alnum),
        ("eyJ", 30, "token (JWT)", &|c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'.'),
    ] {
        for (i, _) in t.match_indices(prefix) {
            if i > 0 && is_word_byte(b[i - 1]) {
                continue;
            }
            let e = take(i + prefix.len(), ok);
            let good = e - i >= min
                && (prefix != "AKIA" && prefix != "ASIA" || (e - i == 20 && b[i..e].iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())))
                && (prefix != "eyJ" || t[i..e].matches('.').count() == 2);
            if good {
                out.push(Hit { kind, range: i..e });
            }
        }
    }
    for (i, _) in t.match_indices("-----BEGIN ") {
        if let Some(end) = t[i..].find("PRIVATE KEY-----") {
            out.push(Hit { kind: "private key", range: i..i + end + 16 });
        }
    }
}

fn phone_hits(t: &str, out: &mut Vec<Hit>) {
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start_ok = (b[i] == b'+' || b[i].is_ascii_digit() || b[i] == b'(') && (i == 0 || !is_word_byte(b[i - 1]));
        if !start_ok {
            i += 1;
            continue;
        }
        let mut j = i;
        let mut digits = String::new();
        while j < b.len() && (b[j].is_ascii_digit() || b" -.()+".contains(&b[j])) && j - i < 24 {
            if b[j].is_ascii_digit() {
                digits.push(b[j] as char);
            }
            j += 1;
        }
        while j > i && !b[j - 1].is_ascii_digit() && b[j - 1] != b')' {
            j -= 1;
        }
        let text = &t[i..j];
        let vn = {
            let d = digits.strip_prefix("84").map(|r| format!("0{r}")).unwrap_or(digits.clone());
            d.len() == 10 && d.starts_with('0') && matches!(d.as_bytes()[1], b'3' | b'5' | b'7' | b'8' | b'9')
        };
        let us = {
            // only the usual written shapes: (415) 555-2671, 415-555-2671, 415.555.2671, with +1 or 1 in front
            let shape: String = text.chars().map(|c| if c.is_ascii_digit() { 'd' } else { c }).collect();
            let shape = shape.strip_prefix("+1 ").or_else(|| shape.strip_prefix("+1-")).or_else(|| shape.strip_prefix("1-")).unwrap_or(&shape);
            let d = digits.strip_prefix('1').filter(|_| digits.len() == 11).unwrap_or(&digits);
            matches!(shape, "(ddd) ddd-dddd" | "ddd-ddd-dddd" | "ddd.ddd.dddd")
                && d.len() == 10
                && (b'2'..=b'9').contains(&d.as_bytes()[0])
                && (b'2'..=b'9').contains(&d.as_bytes()[3])
        };
        let intl = text.starts_with('+') && (8..=15).contains(&digits.len());
        // only a phone number if it is not part of a longer digit string
        let followed = j < b.len() && is_word_byte(b[j]);
        if (vn || us || intl) && !followed && !digits.is_empty() {
            out.push(Hit { kind: "phone number", range: i..j });
            i = j;
        } else {
            i += 1;
        }
    }
}

// --- numbers and secrets named by the words next to them ---------------------------------------------------------

/// Lowercase, without tone marks, "đ" as "d", only letters and digits of the plain alphabet: "Mật khẩu:" becomes "matkhau".
fn fold(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).flat_map(char::to_lowercase).map(|c| if c == 'đ' { 'd' } else { c }).filter(char::is_ascii_alphanumeric).collect()
}

fn edit_distance_at_most_one(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let i = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if a.len() == b.len() {
        // one letter changed, or two neighbouring letters swapped
        let rest = a[i + 1..].iter().zip(&b[i + 1..]).all(|(x, y)| x == y);
        return i == a.len() || rest || (i + 1 < a.len() && a[i] == b[i + 1] && a[i + 1] == b[i] && a[i + 2..] == b[i + 2..]);
    }
    let (long, short) = if a.len() > b.len() { (&a, &b) } else { (&b, &a) };
    long[i + 1..] == short[i..]
}

/// A label word matches when it is the same without tone marks, or one letter off for words of four letters or more
/// (a reader that gets one letter wrong must not lose the number behind its label).
fn label_word(key: &str, label: &str) -> bool {
    key == label || (label.len() >= 4 && key.len() >= 4 && edit_distance_at_most_one(key, label))
}

struct Word {
    range: Range<usize>,
    key: String,
}

fn words(t: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in t.char_indices().chain(std::iter::once((t.len(), ' '))) {
        let cut = c.is_whitespace() || c == ':' || c == '=';
        if cut {
            if let Some(s) = start.take() {
                out.push(Word { range: s..i, key: fold(&t[s..i]) });
            }
            if c == ':' || c == '=' {
                out.push(Word { range: i..i + 1, key: String::new() });
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Value {
    Digits(usize, usize),
    Secret,
}

/// (kind, label words as phrases, what follows)
const LABELS: &[(&str, &[&[&str]], Value)] = &[
    (
        "phone number",
        &[&["phone"], &["tel"], &["telephone"], &["mobile"], &["cell"], &["fax"], &["sdt"], &["dien", "thoai"], &["dtdd"], &["hotline"], &["zalo"], &["call"], &["goi"]],
        Value::Digits(8, 12),
    ),
    ("social security number (US)", &[&["ssn"], &["social", "security"]], Value::Digits(9, 9)),
    ("citizen identity number (Vietnam)", &[&["cccd"], &["cmnd"], &["cmt"], &["can", "cuoc"], &["chung", "minh"], &["dinh", "danh"]], Value::Digits(9, 12)),
    (
        "bank account number",
        &[&["so", "tai", "khoan"], &["tai", "khoan"], &["stk"], &["account", "number"], &["account", "no"], &["acct"], &["routing", "number"], &["so", "tk"]],
        Value::Digits(6, 19),
    ),
    ("payment card number", &[&["card", "number"], &["so", "the"], &["the", "tin", "dung"], &["credit", "card"], &["debit", "card"]], Value::Digits(13, 19)),
    ("password", &[&["password"], &["passwd"], &["passcode"], &["pwd"], &["pin"], &["mat", "khau"], &["mk"]], Value::Secret),
];

const FILLER: &[&str] = &["la", "is", "no", "number", "so", "of", "cua", "wifi", "to", "the", "my", "toi", "nha"];

/// The digits that start at `from` (single spaces, dashes and dots inside), if they start a word.
fn digits_at(t: &str, from: usize) -> Option<(Range<usize>, usize)> {
    let b = t.as_bytes();
    if from >= b.len() || !b[from].is_ascii_digit() || (from > 0 && is_word_byte(b[from - 1])) {
        return None;
    }
    let (mut j, mut n) = (from, 0);
    while j < b.len() && j - from < 30 {
        if b[j].is_ascii_digit() {
            n += 1;
            j += 1;
        } else if matches!(b[j], b' ' | b'-' | b'.') && j + 1 < b.len() && b[j + 1].is_ascii_digit() {
            j += 1;
        } else {
            break;
        }
    }
    (j >= b.len() || !is_word_byte(b[j])).then_some((from..j, n))
}

/// Numbers and passwords that a nearby word names ("phone", "SSN", "Số tài khoản", "Mật khẩu wifi"), compared without
/// tone marks and with one wrong letter allowed. Only what follows the label is covered.
fn labelled_hits(t: &str, out: &mut Vec<Hit>) {
    let w = words(t);
    for i in 0..w.len() {
        for (kind, phrases, value) in LABELS {
            for phrase in phrases.iter() {
                if i + phrase.len() > w.len() || !phrase.iter().enumerate().all(|(k, p)| label_word(&w[i + k].key, p)) {
                    continue;
                }
                let (mut j, mut skipped, mut sep) = (i + phrase.len(), 0, false);
                let digits_kind = matches!(value, Value::Digits(..));
                while j < w.len() && skipped < if digits_kind { 5 } else { 3 } {
                    let k = &w[j].key;
                    if k.is_empty() {
                        sep |= matches!(&t[w[j].range.clone()], ":" | "=");
                    } else if FILLER.contains(&k.as_str()) || (digits_kind && k.bytes().all(|c| c.is_ascii_lowercase())) {
                        sep |= matches!(k.as_str(), "la" | "is");
                    } else {
                        break;
                    }
                    j += 1;
                    skipped += 1;
                }
                let Some(v) = w.get(j) else { continue };
                match *value {
                    Value::Digits(lo, hi) => {
                        if let Some((r, n)) = digits_at(t, v.range.start) {
                            if (lo..=hi).contains(&n) && (*kind != "social security number (US)" || (n == 9 && ssn_digits_ok(&t[r.clone()]))) {
                                out.push(Hit { kind, range: r });
                            }
                        }
                    }
                    Value::Secret => {
                        let raw = t[v.range.clone()].trim_end_matches(['.', ',', ';', ')', '"', '\'']).trim_start_matches(['(', '"', '\'']);
                        let start = v.range.start + (t[v.range.clone()].len() - t[v.range.clone()].trim_start_matches(['(', '"', '\'']).len());
                        let mixed = raw.chars().any(|c| c.is_ascii_digit()) || raw.chars().any(|c| c.is_ascii_punctuation());
                        if sep && raw.chars().count() >= 4 && mixed && !raw.chars().any(char::is_whitespace) {
                            out.push(Hit { kind, range: start..start + raw.len() });
                        }
                    }
                }
            }
        }
    }
}

fn ssn_digits_ok(s: &str) -> bool {
    let d: String = s.chars().filter(char::is_ascii_digit).collect();
    d.len() == 9 && ssn_ok(d[..3].parse().unwrap_or(0), d[3..5].parse().unwrap_or(0), d[5..].parse().unwrap_or(0))
}

/// Every private-data hit in a text, ordered, without overlaps (the more certain kind wins).
pub fn find(t: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    for (r, d) in digit_runs(t) {
        if (13..=19).contains(&d.len()) && luhn(&d) && card_prefix(&d) {
            hits.push(Hit { kind: "payment card number", range: r.clone() });
        } else if d.len() == 12 && r.len() == 12 && cccd_ok(&d) {
            hits.push(Hit { kind: "citizen identity number (Vietnam)", range: r.clone() });
        } else if d.len() == 9 && r.len() == 11 {
            let (a, g, s) = (d[..3].parse().unwrap_or(0), d[3..5].parse().unwrap_or(0), d[5..].parse().unwrap_or(0));
            if ssn_ok(a, g, s) && t[r.clone()].matches('-').count() == 2 {
                hits.push(Hit { kind: "social security number (US)", range: r.clone() });
            }
        }
    }
    // IBANs: two letters, two digits, then letters and digits, groups of four allowed
    let b = t.as_bytes();
    let mut i = 0;
    while i + 15 <= b.len() {
        if b[i].is_ascii_uppercase() && b[i + 1].is_ascii_uppercase() && b[i + 2].is_ascii_digit() && b[i + 3].is_ascii_digit() && (i == 0 || !is_word_byte(b[i - 1])) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || (b[j] == b' ' && j + 1 < b.len() && b[j + 1].is_ascii_alphanumeric())) && j - i < 42 {
                j += 1;
            }
            // try the longest run first, then shorter ends (the sentence may continue with a word)
            let mut e = j;
            let mut found = false;
            while e > i + 14 {
                if iban_ok(&t[i..e]) && (e >= b.len() || !is_word_byte(b[e])) {
                    hits.push(Hit { kind: "bank account (IBAN)", range: i..e });
                    i = e;
                    found = true;
                    break;
                }
                e -= 1;
            }
            if found {
                continue;
            }
        }
        i += 1;
    }
    token_hits(t, &mut hits);
    email_hits(t, &mut hits);
    phone_hits(t, &mut hits);
    labelled_hits(t, &mut hits);
    // keep the first of overlapping hits (cards and identity numbers were added before phones)
    hits.sort_by_key(|h| (h.range.start, std::cmp::Reverse(h.range.end)));
    let mut out: Vec<Hit> = Vec::new();
    for h in hits {
        if out.last().is_none_or(|l| h.range.start >= l.range.end) {
            out.push(h);
        }
    }
    out
}

/// Digits that a reader mixes up with letters.
fn confusable(c: char) -> Option<char> {
    match c {
        'O' | 'o' | 'D' | 'Q' => Some('0'),
        'I' | 'l' | '|' | 'i' => Some('1'),
        'Z' | 'z' => Some('2'),
        'S' | 's' => Some('5'),
        'G' | 'b' => Some('6'),
        'B' => Some('8'),
        'g' | 'q' => Some('9'),
        _ => None,
    }
}

/// The text with the letters a reader mixes up with digits put back, inside runs that are mostly digits (a card
/// number read as `4111 1111 1l11 1111`). Every letter is one byte before and after, so ranges stay valid.
fn digits_restored(t: &str) -> Option<String> {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let mut out = String::with_capacity(t.len());
    let mut changed = false;
    let mut i = 0;
    while i < chars.len() {
        let in_run = |c: char| c.is_ascii_digit() || c == ' ' || c == '-' || confusable(c).is_some();
        if !in_run(chars[i].1) || chars[i].1 == ' ' {
            out.push(chars[i].1);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && in_run(chars[j].1) {
            j += 1;
        }
        let run = &chars[i..j];
        let digits = run.iter().filter(|c| c.1.is_ascii_digit()).count();
        let alnum = run.iter().filter(|c| c.1.is_ascii_alphanumeric()).count();
        // the run has to be a number that is mostly right: at least nine characters, three quarters digits
        let ok = alnum >= 9 && digits * 4 >= alnum * 3 && run.iter().all(|c| c.1.is_ascii());
        for &(_, c) in run {
            match confusable(c).filter(|_| ok) {
                Some(d) => {
                    out.push(d);
                    changed = true;
                }
                None => out.push(c),
            }
        }
        i = j;
    }
    changed.then_some(out)
}

/// Like `find`, for text a reader made out of a picture: one wrong letter does not lose a number. The flag is true for
/// a hit that only appears when the letters a reader confuses with digits (O/0, I/1, S/5, B/8) are put right: the
/// window says "looks like" for those.
pub fn find_read(t: &str) -> Vec<(Hit, bool)> {
    let mut out: Vec<(Hit, bool)> = find(t).into_iter().map(|h| (h.clone(), part_number_near(t, &h))).collect();
    if let Some(fixed) = digits_restored(t) {
        for h in find(&fixed) {
            if out.iter().all(|(o, _)| h.range.start >= o.range.end || h.range.end <= o.range.start) {
                out.push((h, true));
            }
        }
    }
    out.sort_by_key(|(h, _)| h.range.start);
    out
}

/// A card-shaped or citizen-number-shaped number (found by its shape alone) with a word like "part", "order" or
/// "invoice" in front of it and no word that names a card: a part or order number is as likely as a card, so the window says "looks like" instead of stating it.
fn part_number_near(t: &str, h: &Hit) -> bool {
    if !matches!(h.kind, "payment card number" | "citizen identity number (Vietnam)") {
        return false;
    }
    let from = t[..h.range.start].char_indices().rev().nth(23).map_or(0, |(i, _)| i);
    let before = fold_marks(&t[from..h.range.start]);
    const PART: &[&str] = &["part", "order", "serial", "sku", "item", "model", "tracking", "invoice", "hoa don", "p/n", "ma hang", "ma don", "so seri", "ma san pham", "ma vach"];
    const CARD: &[&str] = &["card", "visa", "master", "amex", "credit", "debit", "the tin dung", "so the", "thanh toan", "payment"];
    PART.iter().any(|w| before.contains(w)) && !CARD.iter().any(|w| before.contains(w))
}

/// Lower case, with Vietnamese letters put to plain ASCII.
fn fold_marks(s: &str) -> String {
    s.chars()
        .map(|c| match c.to_lowercase().next().unwrap_or(c) {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ' | 'ẩ' | 'ẫ' | 'ậ' => 'a',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ' | 'ở' | 'ỡ' | 'ợ' => 'o',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
            'đ' => 'd',
            o => o,
        })
        .collect()
}

/// CRC-16/CCITT-FALSE as EMVCo QR codes use it.
fn crc16(b: &[u8]) -> u16 {
    let mut c = 0xFFFFu16;
    for x in b {
        c ^= (*x as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
        }
    }
    c
}

/// What a QR code's text gives away, if it is a bank or mail address: EMVCo payment codes (VietQR and
/// others, checked by their CRC), EPC "SEPA credit transfer" codes, mailto and tel links, e-mail.
pub fn qr_kind(payload: &str) -> Option<&'static str> {
    let p = payload.trim();
    if p.starts_with("000201") && p.len() > 8 {
        let body = &p[..p.len() - 4];
        if p[p.len() - 8..p.len() - 4].eq_ignore_ascii_case("6304") && format!("{:04X}", crc16(body.as_bytes())).eq_ignore_ascii_case(&p[p.len() - 4..]) {
            return Some("payment QR code (bank account)");
        }
    }
    if p.starts_with("BCD\n") && p.lines().count() >= 7 {
        return Some("payment QR code (bank account, SEPA)");
    }
    let l = p.to_ascii_lowercase();
    if l.starts_with("mailto:") || l.starts_with("matmsg:") {
        return Some("mail address in a QR code");
    }
    if l.starts_with("tel:") || l.starts_with("smsto:") || l.starts_with("sms:") {
        return Some("phone number in a QR code");
    }
    if l.starts_with("wifi:") && l.contains("p:") {
        return Some("Wi-Fi password in a QR code");
    }
    if l.starts_with("begin:vcard") {
        return Some("contact card in a QR code");
    }
    if find(p).iter().any(|h| matches!(h.kind, "e-mail address" | "bank account (IBAN)" | "phone number")) {
        return Some("private data in a QR code");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(t: &str) -> Vec<&'static str> {
        find(t).into_iter().map(|h| h.kind).collect()
    }

    #[test]
    fn checksums_decide() {
        // well-known test numbers, not anybody's
        assert_eq!(kinds("card 4111 1111 1111 1111 ok"), ["payment card number"]);
        assert_eq!(kinds("card 4111 1111 1111 1112 no"), Vec::<&str>::new(), "fails Luhn");
        assert_eq!(kinds("IBAN GB82 WEST 1234 5698 7654 32."), ["bank account (IBAN)"]);
        assert_eq!(kinds("IBAN GB82 WEST 1234 5698 7654 33."), Vec::<&str>::new(), "fails mod 97");
        assert_eq!(kinds("DE89370400440532013000"), ["bank account (IBAN)"]);
        assert_eq!(kinds("SSN 123-45-6789"), ["social security number (US)"]);
        assert_eq!(kinds("SSN 000-45-6789 and 666-45-6789 and 912-45-6789"), Vec::<&str>::new());
        assert_eq!(kinds("CCCD 079203001234"), ["citizen identity number (Vietnam)"]);
        assert_eq!(kinds("order 123456789012"), Vec::<&str>::new(), "123 is no province");
    }

    #[test]
    fn contact_details_and_keys() {
        assert_eq!(kinds("call 0912 345 678 now"), ["phone number"]);
        assert_eq!(kinds("call +84 912 345 678"), ["phone number"]);
        assert_eq!(kinds("call (415) 555-2671"), ["phone number"]);
        assert_eq!(kinds("call 415-555-2671"), ["phone number"]);
        assert!(kinds("ref 5698 7654 33").is_empty(), "ten digits in groups with spaces are no US phone number");
        assert_eq!(kinds("write to an.nguyen@example.com."), ["e-mail address"]);
        assert_eq!(find("write to an.nguyen@example.com.")[0].range, 9..30);
        assert_eq!(kinds("key AKIAIOSFODNN7EXAMPLE here"), ["access key (AWS)"]);
        assert_eq!(kinds(&format!("t ghp_{}", "a1B2".repeat(9))), ["token (GitHub)"]);
        assert_eq!(kinds("-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----"), ["private key"]);
        assert!(kinds("version 1.2.3, page 12, total 1,234.56, ratio 3:4").is_empty());
    }

    #[test]
    fn qr_codes_of_banks_and_mail() {
        let body = "00020101021138570010A000000727012700069704220113123456789012340208QRIBFTTA5303704540510000";
        let with = format!("{body}6304");
        let pay = format!("{with}{:04X}", crc16(with.as_bytes()));
        assert_eq!(qr_kind(&pay), Some("payment QR code (bank account)"));
        assert_eq!(qr_kind(&format!("{with}0000")), None, "a wrong CRC is no payment code");
        assert_eq!(qr_kind("BCD\n002\n1\nSCT\nBICXXXXX\nName\nDE89370400440532013000\nEUR1\n"), Some("payment QR code (bank account, SEPA)"));
        assert_eq!(qr_kind("mailto:an@example.com"), Some("mail address in a QR code"));
        assert_eq!(qr_kind("https://example.com/menu"), None);
    }

    // ---- a test set made for this: generated lines with the private data marked, and look-alikes that are not ----

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn digits(&mut self, n: usize) -> String {
            (0..n).map(|_| char::from(b'0' + self.below(10) as u8)).collect()
        }
        fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
            v[self.below(v.len() as u64) as usize]
        }
    }

    fn with_luhn(rng: &mut Rng, prefix: &str, len: usize) -> String {
        let mut d = format!("{prefix}{}", rng.digits(len - prefix.len() - 1));
        for c in 0..10 {
            let t = format!("{d}{c}");
            if luhn(&t) {
                d = t;
                break;
            }
        }
        d
    }

    fn make_iban(rng: &mut Rng, cc: &str, total: usize) -> String {
        let bban = rng.digits(total - 4);
        let moved = format!("{bban}{}00", cc.bytes().map(|b| (b - b'A' + 10).to_string()).collect::<String>());
        let rem = moved.bytes().fold(0u32, |r, b| (r * 10 + (b - b'0') as u32) % 97);
        format!("{cc}{:02}{bban}", 98 - rem)
    }

    /// (text, spans that are private data)
    fn corpus(n: usize) -> Vec<(String, Vec<(usize, usize)>)> {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let provinces = ["001", "079", "048", "031", "092", "001", "075"];
        let mut out = Vec::new();
        for i in 0..n {
            let (kind, value): (u64, String) = match i % 8 {
                0 => {
                    let p = rng_pick_card(&mut rng);
                    (0, with_luhn(&mut rng, p, 16))
                }
                1 => (1, {
                    let (cc, len) = [("DE", 22), ("GB", 22), ("FR", 27), ("NL", 18)][rng.below(4) as usize];
                    make_iban(&mut rng, cc, len)
                }),
                2 => {
                    let c = rng.below(4);
                    let yy = if c >= 2 { rng.below(27) } else { rng.below(100) };
                    (2, format!("{}{}{:02}{}", rng.pick(&provinces), c, yy, rng.digits(6)))
                }
                3 => (3, format!("09{}", rng.digits(8))),
                4 => (4, format!("({}{}) 555-{}", rng.below(8) + 2, rng.digits(2), rng.digits(4))),
                5 => {
                    (5, format!("{}{}@{}", rng.pick(&["an", "binh", "chi", "dung", "mai.tran"]), rng.digits(2), rng.pick(&["example.com", "mail.example.org", "test.example.vn"])))
                }
                6 => (6, format!("AKIA{}", (0..16).map(|_| char::from(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[rng.below(32) as usize])).collect::<String>())),
                _ => (7, format!("{} {} {} {}", &with_luhn(&mut rng, "4", 16)[..4], rng.digits(4), rng.digits(4), rng.digits(4))),
            };
            let _ = kind;
            let value = if i % 8 == 7 { with_card_spaced(&mut rng) } else { value };
            let frames = ["Please transfer to {} before Friday.", "Số của tôi là {}, cảm ơn.", "ref: {}", "Contact: {} (office)", "{}"];
            let f = frames[rng.below(frames.len() as u64) as usize];
            let at = f.find("{}").unwrap();
            let text = f.replace("{}", &value);
            out.push((text, vec![(at, at + value.len())]));
        }
        out
    }

    fn rng_pick_card<'a>(rng: &mut Rng) -> &'a str {
        ["4", "51", "55", "6011", "3530", "3540"][rng.below(6) as usize]
    }

    fn with_card_spaced(rng: &mut Rng) -> String {
        let d = with_luhn(rng, "4", 16);
        format!("{} {} {} {}", &d[..4], &d[4..8], &d[8..12], &d[12..])
    }

    fn look_alikes(n: usize) -> Vec<String> {
        let mut rng = Rng(0x0123_4567_89AB_CDEF);
        let mut out = Vec::new();
        for i in 0..n {
            let s = match i % 10 {
                0 => format!("Invoice INV-2026-{} total 1,234,567 VND", rng.digits(6)),
                1 => format!("Order {} shipped on 2026-12-{:02}", rng.digits(12), 1 + rng.below(28)),
                2 => format!("md5 {}", (0..32).map(|_| char::from(b"0123456789abcdef"[rng.below(16) as usize])).collect::<String>()),
                3 => format!("server 192.168.{}.{} port {}", rng.below(255), rng.below(255), 1024 + rng.below(60000)),
                4 => format!("version {}.{}.{} build {}", rng.below(20), rng.below(20), rng.below(20), rng.digits(5)),
                5 => {
                    // sixteen digits that fail the card checksum
                    let mut d = rng.digits(16);
                    while luhn(&d) {
                        d = rng.digits(16);
                    }
                    format!("tracking {d}")
                }
                6 => format!("Giá {} đ, số lượng {}", rng.digits(7), rng.digits(2)),
                7 => format!("Ngày 14/12/2026 lúc {:02}:{:02}", rng.below(24), rng.below(60)),
                8 => format!("pages {}-{} of {}", rng.below(90), 90 + rng.below(9), 100 + rng.below(900)),
                _ => format!("see section {}.{}.{} and table {}", rng.below(9), rng.below(9), rng.below(9), rng.below(40)),
            };
            out.push(s);
        }
        out
    }

    /// Recall and precision of the rules on the made-up set. The set is the author's idea of private data and of
    /// look-alikes, so the numbers say the rules do what they were written to do, not how they do on real documents.
    #[test]
    fn measured_on_a_set_made_for_it() {
        let pos = corpus(800);
        let neg = look_alikes(800);
        let (mut tp, mut fnn, mut fp) = (0, 0, 0);
        let names = ["card", "IBAN", "Vietnamese ID", "phone (Vietnam)", "phone (US)", "e-mail", "key (AWS)", "card with spaces"];
        let mut per = [[0usize; 2]; 8];
        for (idx, (text, spans)) in pos.iter().enumerate() {
            let hits = find(text);
            for (a, b) in spans {
                if hits.iter().any(|h| h.range.start < *b && h.range.end > *a) {
                    tp += 1;
                    per[idx % 8][0] += 1;
                } else {
                    fnn += 1;
                    per[idx % 8][1] += 1;
                    eprintln!("missed: {text:?}");
                }
            }
            fp += hits.iter().filter(|h| !spans.iter().any(|(a, b)| h.range.start < *b && h.range.end > *a)).count();
        }
        let mut fp_neg = 0;
        for t in &neg {
            let h = find(t);
            if !h.is_empty() {
                fp_neg += h.len();
                eprintln!("false alarm: {t:?} -> {:?}", h.iter().map(|x| (x.kind, &t[x.range.clone()])).collect::<Vec<_>>());
            }
        }
        for (n, p) in names.iter().zip(per) {
            eprintln!("rule {n}: hits {} of {} (missed {})", p[0], p[0] + p[1], p[1]);
        }
        let recall = tp as f64 / (tp + fnn) as f64;
        let precision = tp as f64 / (tp + fp + fp_neg) as f64;
        eprintln!(
            "rules on the made-up set: {} private items, {} look-alike lines; recall {:.3}, precision {:.3} (missed {fnn}, false alarms {})",
            pos.len(),
            neg.len(),
            recall,
            precision,
            fp + fp_neg
        );
        assert!(recall >= 0.97, "recall {recall}");
        assert!(precision >= 0.95, "precision {precision}");
    }

    #[test]
    fn numbers_and_passwords_named_by_a_word_next_to_them() {
        let one = |t: &str| {
            let h = find(t);
            assert_eq!(h.len(), 1, "{t}: {h:?}");
            (h[0].kind, t[h[0].range.clone()].to_string())
        };
        assert_eq!(one("Phone: 4155552671"), ("phone number", "4155552671".into()));
        assert_eq!(one("Số điện thoại: 38251234"), ("phone number", "38251234".into()));
        assert_eq!(one("So dien thoai ban cua co ay: 0243 825 1234").0, "phone number");
        assert_eq!(one("My social security number is 123456789."), ("social security number (US)", "123456789".into()));
        assert_eq!(one("SSN 123 45 6789").0, "social security number (US)");
        assert_eq!(one("Số CMND cũ của tôi là 012345678, cấp năm 2010.").0, "citizen identity number (Vietnam)");
        assert_eq!(one("CCCD: 999 3 11 123456").0, "citizen identity number (Vietnam)");
        assert_eq!(one("Số tài khoản: 1234567890123").0, "bank account number");
        assert_eq!(one("Mật khẩu wifi: Xk9#ab12").0, "password");
        assert_eq!(one("Wifi password: Mango42x"), ("password", "Mango42x".into()));
        // marks missing, or one letter wrong: the label still counts
        assert_eq!(one("Mat khau wifi: Xk9#ab12").0, "password");
        assert_eq!(one("Mat khdu wifi: Xk9#ab12").0, "password");
        assert_eq!(one("So tai khoan: 1234567890123").0, "bank account number");
        assert_eq!(one("So tai khoar: 1234567890123").0, "bank account number");
        assert_eq!(one("Phome: 4155552671").0, "phone number");
        // honest text stays quiet: the word without a number, or a number without the word
        for t in [
            "Please change your password every three months.",
            "Hãy đổi mật khẩu định kỳ ba tháng một lần.",
            "Call the front desk if the room is not ready.",
            "Password: reset",
            "Order 4155552671 shipped",
            "The pin is on the map at 4155552671 metres",
            "Số điện thoại và địa chỉ xin đến trực tiếp.",
            "Account number 12345",
            "SSN 000-12-3456",
            "SSN: 666451234",
        ] {
            assert!(find(t).is_empty(), "{t}: {:?}", find(t));
        }
    }

    #[test]
    fn a_part_number_that_passes_the_checksum_is_only_looks_like_and_a_card_stays_sure() {
        let looks = |t: &str| find_read(t).into_iter().map(|(h, l)| (h.kind, l)).collect::<Vec<_>>();
        for t in [
            "Part no 4111 1111 1111 1111 in stock",
            "Order 4111111111111111",
            "Serial: 4111-1111-1111-1111",
            "Ma hang 4111 1111 1111 1111",
            "Mã hàng: 4111111111111111",
            "SKU 5500 0000 0000 0004",
        ] {
            assert_eq!(looks(t), [("payment card number", true)], "{t}");
        }
        // honest cards stay sure, also when an order word is somewhere else or a card word stands next to it
        for t in [
            "card 4111 1111 1111 1111 ok",
            "Visa 4111 1111 1111 1111",
            "Order paid with card 4111 1111 1111 1111",
            "Số thẻ 4111 1111 1111 1111",
            "4111 1111 1111 1111",
            "Thanh toán đơn hàng: 4111111111111111",
        ] {
            assert_eq!(looks(t), [("payment card number", false)], "{t}");
        }
        // a twelve-digit order number that has the shape of a citizen number is not stated as one either
        assert_eq!(looks("Order 031133829555"), [("citizen identity number (Vietnam)", true)]);
        assert_eq!(looks("Invoice no 031133829555"), [("citizen identity number (Vietnam)", true)]);
        assert_eq!(looks("Tracking 031133829555"), [("citizen identity number (Vietnam)", true)]);
        assert_eq!(looks("CCCD 079203001234"), [("citizen identity number (Vietnam)", false)]);
        assert_eq!(looks("My ID is 079203001234"), [("citizen identity number (Vietnam)", false)]);
    }
    #[test]
    fn one_wrong_letter_from_the_reader_does_not_lose_a_card_number() {
        // 4111 1111 1111 1111 as a reader may write it
        for t in [
            "card 4111 1111 1l11 1111",
            "card 4111 1111 1111 111I",
            "card 4l11 1111 1111 1111",
            "card 4000 O566 5566 5556",
            "card 4000 0S66 5566 5556",
            "card 4012 B888 8888 1881",
            "card 4012 8888 8888 188I",
        ] {
            let h = find_read(t);
            assert_eq!(h.len(), 1, "{t}: {h:?}");
            assert_eq!((h[0].0.kind, h[0].1), ("payment card number", true), "{t}");
        }
        // read right: no "looks like"
        let h = find_read("card 4111 1111 1111 1111");
        assert_eq!((h.len(), h[0].1), (1, false));
        // honest text with letters and digits stays quiet
        for t in [
            "Order SB2024X7 shipped on 2024-05-06",
            "Call ISBN 978-3-16-148410-0 now",
            "Flight BA2490 gate B12, seat 31S",
            "SHA 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "Room OIL5SB8 is free",
            "Lorem ipsum 12 SOS BOSS dolor",
        ] {
            assert!(find_read(t).iter().all(|x| !x.1), "{t}: {:?}", find_read(t));
        }
    }
}
