# Rotae installer for Windows 10 and 11 (x64).
#
#   irm https://rotae.nhaajt.com/install.ps1 | iex
#
# What it does: reads the checksum list of the newest Rotae release on GitHub, downloads the installer
# that list names, checks its SHA-256 against it, then installs it quietly for your user only
# (no admin), with an icon on the desktop and the command rotae in new terminals.
# Then Rotae itself downloads what its actions use and isn't here yet: FFmpeg, qpdf, speech to text,
# background removal, 4x enlargement and the program-analysis tools, each from its makers' release and
# checked before it is used (about 730 MB, the first time). Run it again to update.

& {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue'
  $repo = 'nhaajtt/rotae'
  $file = $null

  try {
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Rotae needs 64-bit Windows.' }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    Write-Host 'Rotae: looking up the newest release...'
    # a plain file of the release, not GitHub's API, which answers only 60 times an hour per address
    $sums = Invoke-WebRequest -Uri "https://github.com/$repo/releases/latest/download/SHA256SUMS" -UseBasicParsing
    $text = if ($sums.Content -is [byte[]]) { [Text.Encoding]::UTF8.GetString($sums.Content) } else { [string]$sums.Content }
    if ($text -notmatch '(?m)^([0-9a-fA-F]{64}) [ *](Rotae_(\d+\.\d+\.\d+)_x64-setup\.exe)\s*$') { throw 'The newest release has no Windows installer with a checksum.' }
    $expected = $Matches[1].ToLower()
    $name = $Matches[2]
    $version = $Matches[3]

    $file = Join-Path ([IO.Path]::GetTempPath()) $name
    Write-Host "Rotae: downloading $version..."
    Invoke-WebRequest -Uri "https://github.com/$repo/releases/download/v$version/$name" -OutFile $file -UseBasicParsing

    # not Get-FileHash: Windows PowerShell opened from PowerShell 7 doesn't find it
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($file)
    try { $actual = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLower() }
    finally { $stream.Dispose(); $sha.Dispose() }
    if ($actual -ne $expected) { throw "SHA-256 does not match. Expected $expected, got $actual. Nothing was installed." }
    Write-Host 'Rotae: SHA-256 matches.'

    Write-Host 'Rotae: installing...'
    $setup = Start-Process -FilePath $file -ArgumentList '/S' -Wait -PassThru
    if ($setup.ExitCode -ne 0) { throw "The installer stopped with code $($setup.ExitCode)." }

    $where = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Rotae' -ErrorAction SilentlyContinue).InstallLocation
    if (-not $where) { $where = Join-Path $env:LOCALAPPDATA 'Rotae' }
    $app = Join-Path ([string]$where).Trim('"') 'Rotae.exe'
    if (-not (Test-Path $app)) { throw "The installer finished but $app isn't there." }
    # new terminals know the command already; tell this one too
    $folder = Split-Path $app
    if (($env:PATH -split ';') -notcontains $folder) { $env:PATH += ";$folder" }

    Write-Host 'Rotae: getting everything its actions use (about 730 MB the first time)...'
    $extras = Start-Process -FilePath $app -ArgumentList '--install-addons' -NoNewWindow -Wait -PassThru
    Start-Process -FilePath $app
    Write-Host "Rotae $version is installed. It lives in the tray by the clock: drag a file and hold Shift." -ForegroundColor Green
    Write-Host 'Open it from the desktop or the Start menu, or type rotae in a terminal.'
    if ($extras.ExitCode -ne 0) {
      Write-Host 'Some of the extras above did not arrive. Run the same command again to get them, or use Settings > Add-ons.' -ForegroundColor Yellow
    }
  }
  catch {
    Write-Host "Rotae was not installed: $($_.Exception.Message)" -ForegroundColor Red
  }
  finally {
    if ($file -and (Test-Path $file)) { Remove-Item $file -Force -ErrorAction SilentlyContinue }
  }
}
