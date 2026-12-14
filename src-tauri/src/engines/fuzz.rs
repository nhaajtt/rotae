//! Parsers of files that come from somewhere else must never panic, loop or ask for more memory
//! than the input is worth. These run each one on thousands of damaged inputs: real-looking
//! files with bytes flipped, cut, repeated and spliced, from a fixed seed so a failure repeats.

use super::{files, image, recon, security, text};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// `seed` damaged in one of several ways.
fn damage(r: &mut Rng, seed: &[u8]) -> Vec<u8> {
    let mut d = seed.to_vec();
    match r.below(6) {
        0 => {
            for _ in 0..1 + r.below(8) {
                let i = r.below(d.len());
                d[i] = r.next() as u8;
            }
        }
        1 => d.truncate(r.below(d.len() + 1)),
        2 => {
            let (a, b) = (r.below(d.len()), r.below(d.len()));
            let part = d[a.min(b)..a.max(b)].to_vec();
            let at = r.below(d.len() + 1);
            d.splice(at..at, part);
        }
        3 => {
            // every size field set to something huge
            for i in 0..d.len().saturating_sub(4) {
                if r.below(16) == 0 {
                    d[i..i + 4].copy_from_slice(&[0xff, 0xff, 0xff, 0x7f]);
                }
            }
        }
        4 => d = (0..r.below(4096)).map(|_| r.next() as u8).collect(),
        _ => d.extend((0..r.below(512)).map(|_| r.next() as u8)),
    }
    d
}

/// A tiny but valid PE: DOS header, "PE\0\0", COFF header, optional header, one section.
fn tiny_pe() -> Vec<u8> {
    let mut d = vec![0u8; 0x400];
    d[0..2].copy_from_slice(b"MZ");
    d[0x3c] = 0x80;
    d[0x80..0x84].copy_from_slice(b"PE\0\0");
    d[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    d[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
    d[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes());
    d[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
    d
}

const ROUNDS: usize = 4000;

#[test]
fn executable_headers_never_panic() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let seed = tiny_pe();
    assert!(files::parse_pe(&seed).is_some(), "the seed itself must parse");
    for _ in 0..ROUNDS {
        let d = damage(&mut r, &seed);
        let _ = files::parse_pe(&d);
        let _ = security::sniff_bytes(&d);
    }
}

#[test]
fn file_type_sniffing_survives_any_start_of_file() {
    let mut r = Rng(0xD1B5_4A32_D192_ED03);
    for seed in [&b"MZ\x90\0"[..], b"%PDF-1.7\n", b"\x89PNG\r\n\x1a\n", b"PK\x03\x04", b"\xff\xd8\xff\xe0", b"GIF89a", b"7z\xbc\xaf\x27\x1c", b"Rar!\x1a\x07\0"] {
        for _ in 0..ROUNDS / 4 {
            let _ = security::sniff_bytes(&damage(&mut r, seed));
        }
    }
}

#[test]
fn table_and_colour_text_never_panic() {
    let mut r = Rng(0x2545_F491_4F6C_DD1D);
    let csv = b"name,size\n\"a,b\",3\n\"unclosed,4\n\n,,,\n";
    for _ in 0..ROUNDS {
        let d = damage(&mut r, csv);
        let s = String::from_utf8_lossy(&d);
        for sep in [',', ';', '\t'] {
            let rows = text::parse_csv(&s, sep);
            assert!(rows.len() <= s.lines().count() + 1, "more rows than lines");
        }
        let _ = image::parse_hex(&s);
    }
}

#[test]
fn scanner_output_never_panics() {
    let mut r = Rng(0x1405_7B7E_F767_814F);
    let nmap = br#"<nmaprun><host><address addr="10.0.0.1"/><ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host></nmaprun>"#;
    let jsonl = br#"{"url":"http://a.test","status_code":200,"title":"x"}
{"template-id":"t","info":{"severity":"low","name":"n"},"host":"h"}
"#;
    for _ in 0..ROUNDS {
        let a = String::from_utf8_lossy(&damage(&mut r, nmap)).into_owned();
        let b = String::from_utf8_lossy(&damage(&mut r, jsonl)).into_owned();
        let _ = recon::parse_nmap(&a);
        let _ = recon::parse_httpx(&b);
        let _ = recon::parse_nuclei(&b);
        let scope = recon::Scope::parse(&b);
        let _ = recon::parse_lines(&a, "host", "test", &scope);
    }
}

#[test]
fn unpack_limits_are_what_the_changelog_says() {
    const GIB: u64 = 1 << 30;
    assert_eq!(files::unpack_cap(0), GIB, "never below 1 GiB");
    assert_eq!(files::unpack_cap(1 << 20), GIB);
    assert_eq!(files::unpack_cap(GIB), 64 * GIB, "a 1 GiB archive may not pass 64 GiB");
    assert_eq!(files::unpack_cap(u64::MAX), 64 * GIB, "no overflow");
    assert_eq!(files::unpack_cap(100 << 20), 200 * (100 << 20));
    let mut last = 0;
    for n in (0..40).map(|i| 1u64 << i) {
        let c = files::unpack_cap(n);
        assert!(c >= last, "the limit never shrinks for a bigger archive");
        last = c;
    }
}

#[test]
fn unpacking_stops_when_a_folder_grows_past_the_limits() {
    let dir = std::env::temp_dir().join(format!("rotae-unpack-limit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for i in 0..5 {
        std::fs::write(dir.join("sub").join(format!("f{i}")), vec![1u8; 100]).unwrap();
    }
    assert!(files::unpack_overrun(&dir, 10_000, 100).is_none(), "5 small files are fine");
    assert!(files::unpack_overrun(&dir, 499, 100).unwrap().contains("unpacks to more than"), "500 bytes pass a 499 byte limit");
    assert!(files::unpack_overrun(&dir, 10_000, 4).unwrap().contains("holds more than 4 files"));
    let _ = std::fs::remove_dir_all(&dir);
}
