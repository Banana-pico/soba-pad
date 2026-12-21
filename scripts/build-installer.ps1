# Build the native SobaPad release exe and package it with NSIS.
#   powershell -File scripts\build-installer.ps1          (build + package)
#   powershell -File scripts\build-installer.ps1 -SkipBuild
# Output (installer\out): SobaPad_<version>_x64-setup.exe, SobaPad_<version>_x64-portable.zip, SHA256SUMS.txt
param([switch]$SkipBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$crate = Join-Path $root "crates\sobapad-win"

# Version = win crate version (kept in sync by scripts/version.mjs)
$toml = Get-Content (Join-Path $crate "Cargo.toml") -Raw
if ($toml -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw "version not found in Cargo.toml" }
$ver = $Matches[1]

# Never replace a released version with different contents
if (git -C $root tag -l "v$ver") {
  $same = (git -C $root rev-parse "v$ver^{commit}") -eq (git -C $root rev-parse HEAD)
  if (-not $same -or (git -C $root status --porcelain --untracked-files=no)) {
    throw "v$ver is already released. Bump the version first (node scripts/version.mjs X.Y.Z)"
  }
}

if (-not $SkipBuild) {
  Push-Location $crate
  try { cargo build --release; if ($LASTEXITCODE -ne 0) { throw "cargo build failed" } } finally { Pop-Location }
}
$exe = Join-Path $crate "target\release\sobapad.exe"
if (-not (Test-Path $exe)) { throw "not found: $exe" }

# makensis: PATH first, then the standard NSIS folder, then the copy that Tauri downloads
$mk = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
if (-not $mk) { $mk = Join-Path ${env:ProgramFiles(x86)} "NSIS\makensis.exe" }
if (-not (Test-Path $mk)) { $mk = Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe" }
if (-not (Test-Path $mk)) { throw "makensis.exe not found (install NSIS: https://nsis.sourceforge.io/)" }

$out = Join-Path $root "installer\out"
New-Item -ItemType Directory -Force $out | Out-Null
$setup = Join-Path $out "SobaPad_${ver}_x64-setup.exe"
$tmpSetup = Join-Path $out (".$([IO.Path]::GetFileNameWithoutExtension($setup)).$([guid]::NewGuid().ToString('N')).tmp.exe")
try {
  & $mk /V2 "/DVERSION=$ver" "/DEXE_PATH=$exe" "/DICON_PATH=$(Join-Path $root 'crates\sobapad-win\assets\icon.ico')" "/DDOC_DIR=$root" "/DOUTFILE=$tmpSetup" (Join-Path $root "installer\sobapad.nsi")
  if ($LASTEXITCODE -ne 0) { throw "makensis failed" }
  Move-Item -LiteralPath $tmpSetup -Destination $setup -Force
} finally {
  if (Test-Path -LiteralPath $tmpSetup) { Remove-Item -LiteralPath $tmpSetup -Force }
}

# Portable zip: the same exe and license files, no installation
$zip = Join-Path $out "SobaPad_${ver}_x64-portable.zip"
$stage = Join-Path $out ".portable-$([guid]::NewGuid().ToString('N'))"
try {
  New-Item -ItemType Directory $stage | Out-Null
  Copy-Item $exe $stage
  Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE.txt")
  Copy-Item (Join-Path $root "THIRD_PARTY_LICENSES.txt") $stage
  Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -Force
} finally {
  if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
# LF line endings, so that "sha256sum -c" works too
$sums = $setup, $zip | ForEach-Object { "$((Get-FileHash $_ -Algorithm SHA256).Hash.ToLower())  $(Split-Path -Leaf $_)" }
[IO.File]::WriteAllText((Join-Path $out "SHA256SUMS.txt"), (($sums -join "`n") + "`n"))

$h = (Get-FileHash $setup -Algorithm SHA256).Hash
Write-Output "OK: $setup"
Write-Output "OK: $zip"
Write-Output ("size: {0:N1} MB" -f ((Get-Item $setup).Length / 1MB))
Write-Output "SHA-256: $h"
