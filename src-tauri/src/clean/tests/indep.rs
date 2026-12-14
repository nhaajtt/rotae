//! A second reader for the proof that shares nothing with `clean/`: it unpacks everything it can find
//! (zip parts, every zlib stream anywhere in the bytes, again and again) and looks for a token in the raw
//! bytes, as UTF-16 (both orders) and as hex text of those.

use std::collections::HashSet;
use std::io::Read;

const MAX_DEPTH: usize = 6;
const MAX_OUT: usize = 16 << 20;

fn variants(token: &str) -> Vec<Vec<u8>> {
    let raw = token.as_bytes().to_vec();
    let le: Vec<u8> = token.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let be: Vec<u8> = token.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    let mut v = vec![raw.clone(), le.clone(), be.clone()];
    for b in [raw, le, be] {
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        v.push(hex.to_uppercase().into_bytes());
        v.push(hex.into_bytes());
    }
    v
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

fn inflate(d: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut r = flate2::read::ZlibDecoder::new(d).take(MAX_OUT as u64);
    match r.read_to_end(&mut out) {
        Ok(n) if n > 0 => Some(out),
        _ => (!out.is_empty()).then_some(out),
    }
}

/// Every byte string reachable from `d`: itself, the parts of zip packages, every zlib stream found anywhere.
fn layers(d: &[u8], depth: usize, out: &mut Vec<Vec<u8>>, seen: &mut HashSet<u64>) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    d.hash(&mut h);
    if !seen.insert(h.finish()) || out.len() > 4000 {
        return;
    }
    out.push(d.to_vec());
    if depth >= MAX_DEPTH {
        return;
    }
    if let Ok(mut z) = zip::ZipArchive::new(std::io::Cursor::new(d)) {
        for i in 0..z.len() {
            if let Ok(mut e) = z.by_index(i) {
                // the part's name counts too
                out.push(e.name().map(|n| n.as_bytes().to_vec()).unwrap_or_default());
                let mut b = Vec::new();
                if (&mut e).take(MAX_OUT as u64).read_to_end(&mut b).is_ok() {
                    layers(&b, depth + 1, out, seen);
                }
            }
        }
    }
    for i in 0..d.len().saturating_sub(2) {
        if d[i] == 0x78 && matches!(d[i + 1], 0x01 | 0x5e | 0x9c | 0xda) {
            if let Some(x) = inflate(&d[i..]) {
                layers(&x, depth + 1, out, seen);
            }
        }
    }
}

/// True when the token can be read anywhere in `d`.
pub fn contains(d: &[u8], token: &str) -> bool {
    let (mut all, mut seen) = (Vec::new(), HashSet::new());
    layers(d, 0, &mut all, &mut seen);
    let vs = variants(token);
    all.iter().any(|l| vs.iter().any(|v| has(l, v)))
}
