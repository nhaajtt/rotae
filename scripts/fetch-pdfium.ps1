# Downloads pdfium.dll (Windows x64) from bblanchon/pdfium-binaries into src-tauri/resources/bin.
# The release is pinned; the archive and the library must both match their SHA-256.
$ErrorActionPreference = 'Stop'
$tag = 'chromium/8125'
$archiveSha = '9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b'
$libSha = '4b0dec92555d69437bef0df37be630181ab3e83a6823ca264ede355a4f2ef994'
function Get-Sha($f) {
    $s = [IO.File]::OpenRead($f)
    try { ([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($s)) -replace '-', '').ToLower() } finally { $s.Dispose() }
}
$dest = Join-Path (Join-Path (Join-Path $PSScriptRoot '..') 'src-tauri') 'resources'
$dest = Join-Path $dest 'bin'
New-Item -ItemType Directory -Force $dest | Out-Null
$dest = (Resolve-Path $dest).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ("pdfium-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $work | Out-Null
try {
    $url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$tag/pdfium-win-x64.tgz"
    Write-Host "Downloading $url"
    $tgz = Join-Path $work 'pdfium.tgz'
    Invoke-WebRequest $url -OutFile $tgz
    $got = Get-Sha $tgz
    if ($got -ne $archiveSha) { throw "pdfium archive hash differs: $got" }
    $out = Join-Path $work 'unpacked'
    New-Item -ItemType Directory $out | Out-Null
    # the tar that ships with Windows (another tar on the path may not read drive letters)
    $tar = Join-Path (Join-Path $env:SystemRoot 'System32') 'tar.exe'
    if (-not (Test-Path $tar)) { $tar = 'tar' }
    & $tar -xzf $tgz -C $out
    if ($LASTEXITCODE -ne 0) { throw 'tar failed' }
    $dll = Join-Path (Join-Path $out 'bin') 'pdfium.dll'
    $got = Get-Sha $dll
    if ($got -ne $libSha) { throw "pdfium.dll hash differs: $got" }
    Copy-Item $dll $dest -Force
    Write-Host "pdfium.dll -> $dest"
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
