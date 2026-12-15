"""Reads the copies that the proof on public files wrote (src-tauri/src/clean/redact/proof.rs) with programs that Rotae
does not use, and counts what they find.

    python -I scripts/redaction-proof.py <originals> <copies> <folder of poppler programs> <qpdf program> [--originals]

For every copy:
- qpdf unpacks all objects; no covered word may stand in them, as plain text, as UTF-16 or written as hex;
- pdftotext reads all pages; no covered word may be in the text, also not over a line break;
- pdftoppm draws every page of the original and of the copy; outside the lines with a box both must show the same.

With --originals the originals are read in place of the copies: then every word must be found. This shows that the
search sees what it looks for.

The set: https://digitalcorpora.s3.amazonaws.com/corpora/files/govdocs1/zipfiles/000.zip (200 PDFs of public offices,
SHA-256 7fb4673ac1905a3ed16a9c5780a70c729c3abc575b06c155b7042b91fa5946aa).
"""
import collections, concurrent.futures, json, os, re, subprocess, sys, tempfile

DPI = 60
NEAR = 4  # dots: how far a dark dot may lie from its partner
DARK, PAPER = 110, 225  # a dot darker than the first must have one that is not paper near it in the other picture


def run(args, limit=300):
    try:
        return subprocess.run(args, capture_output=True, timeout=limit)
    except subprocess.TimeoutExpired:
        return None


def letters(text):
    return "".join(c for c in text.lower() if c.isalpha())


def pgm(path):
    with open(path, "rb") as f:
        data = f.read()
    m = re.match(rb"P5\s+(\d+)\s+(\d+)\s+(\d+)\s", data)
    w, h = int(m[1]), int(m[2])
    return w, h, data[m.end():m.end() + w * h]


def rows(picture, dark):
    """The dark dots of every row as the bits of a number."""
    w, h, dots = picture
    table = bytes(49 if v < dark else 48 for v in range(256))
    return [int(dots[y * w:(y + 1) * w].translate(table)[::-1] or b"0", 2) for y in range(h)]


def grown(lines):
    wide = []
    for v in lines:
        for k in range(NEAR):
            v |= v << 1 | v >> 1
        wide.append(v)
    out = []
    for y in range(len(wide)):
        v = 0
        for r in wide[max(0, y - NEAR):y + NEAR + 1]:
            v |= r
        out.append(v)
    return out


def different(a, b, boxes):
    """Dark dots of one picture that have only paper near them in the other, outside the lines with a box."""
    if abs(a[0] - b[0]) > 1 or abs(a[1] - b[1]) > 1:
        return -1
    # half a dot of a page is rounded up or down
    w, h = min(a[0], b[0]), min(a[1], b[1])
    a, b = ((w, h, b"".join(p[2][y * p[0]:y * p[0] + w] for y in range(h))) for p in (a, b))
    out_rows, out_cols = set(), 0
    for x, y, bw, bh in boxes:
        if bw * w >= bh * h:
            pad = bh * h * 0.6 + NEAR + 2
            out_rows.update(range(max(0, int(y * h - pad)), min(h, int((y + bh) * h + pad) + 1)))
        else:
            pad = bw * w * 0.6 + NEAR + 2
            for c in range(max(0, int(x * w - pad)), min(w, int((x + bw) * w + pad) + 1)):
                out_cols |= 1 << c
    da, db = rows(a, DARK), rows(b, DARK)
    na, nb = grown(rows(a, PAPER)), grown(rows(b, PAPER))
    n = 0
    for y in range(h):
        if y not in out_rows:
            n += bin((da[y] & ~nb[y] | db[y] & ~na[y]) & ~out_cols).count("1")
    return n


def one(job):
    record, source, copies, poppler, qpdf, originals = job
    r = json.load(open(record, encoding="utf8"))
    if "refused" in r:
        return r
    old = os.path.join(source, r["file"])
    new = old if originals else os.path.join(copies, r["file"])
    words = [w[1] for w in r["words"]]
    with tempfile.TemporaryDirectory() as t:
        flat = os.path.join(t, "flat.pdf")
        p = run([qpdf, "--qdf", "--object-streams=disable", "--decode-level=all", "--stream-data=uncompress", new, flat])
        r["unpacked"] = p is not None and p.returncode in (0, 3) and os.path.exists(flat)
        r["warned"] = p is None or p.returncode != 0
        data = open(flat, "rb").read().lower() if r["unpacked"] else b""
        r["in_objects"] = []
        for w in words:
            forms = [w.encode("utf8"), w.encode("utf-16-be")]
            if any(f in data or f.hex().encode() in data for f in forms):
                r["in_objects"].append(w)

        def text(pdf):
            p = run([os.path.join(poppler, "pdftotext"), "-enc", "UTF-8", pdf, "-"])
            return letters(p.stdout.decode("utf8", "replace")) if p else None

        before, after = text(old), text(new)
        r["read_before"] = [w for w in words if before and w in before]
        r["read_after"] = [w for w in words if after and w in after]
        # pdftotext orders the letters of a page in its own way, so a word can stand there at another place too
        r["read_twice"] = {w: [before.count(w), after.count(w)] for w in r["read_after"] if before and before.count(w) > 1}
        r["no_text"] = after is None
        # every page drawn
        boxes = collections.defaultdict(list)
        for page, b in r["boxes"]:
            boxes[page + 1].append(b)
        r["drawn"], r["differ"] = 0, []
        if not originals:
            for name, pdf in (("a", old), ("b", new)):
                run([os.path.join(poppler, "pdftoppm"), "-r", str(DPI), "-gray", "-cropbox", pdf, os.path.join(t, name)], 900)
            pictures = {n: {int(re.search(r"-(\d+)\.pgm$", f)[1]): os.path.join(t, f) for f in os.listdir(t) if f.startswith(n + "-")} for n in "ab"}
            for page in range(1, r["count"] + 1):
                if page not in pictures["a"] or page not in pictures["b"]:
                    r["differ"].append([page, "not drawn"])
                    continue
                r["drawn"] += 1
                n = different(pgm(pictures["a"][page]), pgm(pictures["b"][page]), boxes.get(page, []))
                if n:
                    r["differ"].append([page, n])
    return r


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    source, copies, poppler, qpdf = args
    originals = "--originals" in sys.argv
    records = sorted(os.path.join(copies, f) for f in os.listdir(copies) if f.endswith(".pdf.json"))
    with concurrent.futures.ProcessPoolExecutor(4) as pool:
        all_ = list(pool.map(one, [(r, source, copies, poppler, qpdf, originals) for r in records], chunksize=1))
    json.dump(all_, open(os.path.join(copies, "originals.out" if originals else "proof.out"), "w", encoding="utf8"), ensure_ascii=False, indent=0)
    ok = [r for r in all_ if "refused" not in r]
    why = collections.Counter(re.sub(r"\d+", "N", r["refused"])[:120] for r in all_ if "refused" in r)
    print(f"files {len(all_)}, copies {len(ok)}, refused {sum(why.values())}")
    for k, n in why.most_common():
        print(f"  refused {n}: {k}")
    asked = {(r["file"], p + 1) for r in ok for p, _ in r["boxes"]}
    kinds, reasons = collections.Counter(), collections.Counter()
    whole = 0
    for r in ok:
        for p in r["pages"]:
            boxed = (r["file"], p["page"]) in asked
            kinds["with a box" if boxed else "without a box", p["kind"]] += 1
            whole += p.get("lines_covered_whole", 0)
            if p["kind"] != "Text":
                reasons["with a box" if boxed else "without a box", re.sub(r"\d+", "N", p["reason"])[:150]] += 1
    words = sum(len(r["words"]) for r in ok)
    print(f"pages with a box {len(asked)}: stayed text {kinds['with a box', 'Text']}, picture {kinds['with a box', 'Picture']}; lines covered whole {whole}")
    print(f"pages without a box {sum(r['count'] for r in ok) - len(asked)}: picture {kinds['without a box', 'Picture']}")
    for (k, why_), n in reasons.most_common():
        print(f"  picture {n} ({k}): {why_}")
    print(f"words covered {words}: read in the original by pdftotext {sum(len(r['read_before']) for r in ok)}, in what was looked at {sum(len(r['read_after']) for r in ok)}")
    for r in ok:
        for w, (a, b) in r["read_twice"].items():
            print(f"  {r['file']}: a word that pdftotext reads {a} times in the original, {b} times in what was looked at")
    print(f"words in the unpacked objects {sum(len(r['in_objects']) for r in ok)}; files that qpdf could not unpack {sum(not r['unpacked'] for r in ok)}, unpacked with a warning {sum(r['warned'] for r in ok)}; files without text from pdftotext {sum(r['no_text'] for r in ok)}")
    print(f"pages drawn twice {sum(r['drawn'] for r in ok)}: different outside the lines with a box {sum(len(r['differ']) for r in ok)} in {sum(bool(r['differ']) for r in ok)} files")
    for r in ok:
        if r["read_after"] or r["in_objects"] or r["differ"]:
            print(f"  {r['file']}: read {len(r['read_after'])}, objects {len(r['in_objects'])}, pages {r['differ'][:4]}")


if __name__ == "__main__":
    main()
