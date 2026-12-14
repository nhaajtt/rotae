#!/usr/bin/env sh
# Downloads libpdfium.so (Linux x64) from bblanchon/pdfium-binaries into src-tauri/resources/bin.
# The release is pinned; the archive and the library must both match their SHA-256.
set -eu
TAG="chromium/8125"
ARCHIVE_SHA="e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659"
LIB_SHA="1c251efce460d67437a4c76d4be9033ae2f17bf5603f5bff1af10209b94ca723"
here="$(cd "$(dirname "$0")" && pwd)"
dest="$here/../src-tauri/resources/bin"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/bblanchon/pdfium-binaries/releases/download/$TAG/pdfium-linux-x64.tgz"
echo "Downloading $url"
curl -fsSL --proto '=https' --proto-redir '=https' --retry 5 "$url" -o "$tmp/pdfium.tgz"
got="$(sha256sum "$tmp/pdfium.tgz" | cut -d' ' -f1)"
[ "$got" = "$ARCHIVE_SHA" ] || { echo "pdfium archive hash differs: $got" >&2; exit 1; }
mkdir "$tmp/out"
tar -xzf "$tmp/pdfium.tgz" -C "$tmp/out"
got="$(sha256sum "$tmp/out/lib/libpdfium.so" | cut -d' ' -f1)"
[ "$got" = "$LIB_SHA" ] || { echo "libpdfium.so hash differs: $got" >&2; exit 1; }
mkdir -p "$dest"
cp "$tmp/out/lib/libpdfium.so" "$dest/"
echo "libpdfium.so -> $dest"
