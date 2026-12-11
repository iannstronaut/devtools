$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent $PSScriptRoot
Set-Location $ProjectRoot

Write-Host "[1/2] Building Devtools release binary..." -ForegroundColor Cyan
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$isccCandidates = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
)

$iscc = $isccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) {
    $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}

if (-not $iscc) {
    Write-Error "Inno Setup 6 (ISCC.exe) tidak ditemukan. Install via: winget install JRSoftware.InnoSetup"
    exit 1
}

Write-Host "[2/2] Compiling Windows installer with Inno Setup..." -ForegroundColor Cyan
& $iscc "$ProjectRoot\installer\devtools.iss"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "`nDone! Installer generated in: $ProjectRoot\dist" -ForegroundColor Green
Get-ChildItem "$ProjectRoot\dist\*.exe" | Format-Table Name, Length, LastWriteTime
