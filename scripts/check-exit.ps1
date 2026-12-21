# Start the app with throw-away data, close it, and make sure it ends normally (exit code 0).
#   powershell -File scripts\check-exit.ps1 [-Exe <path>]
# Default: the release exe. The window opens minimized for a few seconds.
param([string]$Exe = (Join-Path (Split-Path -Parent $PSScriptRoot) "crates\sobapad-win\target\release\sobapad.exe"))
$ErrorActionPreference = "Stop"
$data = Join-Path ([IO.Path]::GetTempPath()) "sobapad-exit-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $data | Out-Null
$old = $env:SOBAPAD_DATA_DIR
$env:SOBAPAD_DATA_DIR = $data
$p = $null
try {
  $p = Start-Process $Exe -PassThru -WindowStyle Minimized
  $null = $p.Handle  # keep the handle so that ExitCode can be read later
  for ($i = 0; $i -lt 40 -and -not $p.HasExited -and $p.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 250; $p.Refresh() }
  if ($p.HasExited) { throw "exited before the window opened (code $($p.ExitCode))" }
  Start-Sleep 2
  if (-not $p.CloseMainWindow()) { throw "could not send the close message" }
  if (-not $p.WaitForExit(15000)) { throw "did not exit within 15 seconds" }
  if ($p.ExitCode -ne 0) { throw "abnormal exit (code $($p.ExitCode))" }
  if (-not (Test-Path (Join-Path $data "session\session.json"))) { throw "the session was not saved" }
  Write-Output "OK: normal exit"
} finally {
  if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -Confirm:$false }
  $env:SOBAPAD_DATA_DIR = $old
  Remove-Item -LiteralPath $data -Recurse -Force -ErrorAction SilentlyContinue
}
