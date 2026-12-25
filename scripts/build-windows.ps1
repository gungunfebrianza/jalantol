# Helper for building Jalantol on Windows with the default `drive` feature.
# Prepends Strawberry Perl when installed and fails fast before `openssl-sys`
# runs if only Git's MSYS Perl is on PATH.
#
#   .\scripts\build-windows.ps1 --release --locked --features tray
#   .\scripts\build-windows.ps1 --no-default-features --features keystore
[CmdletBinding()]
param([Parameter(ValueFromRemainingArguments)][string[]]$CargoArgs)
$ErrorActionPreference = 'Stop'

$noDefault = $CargoArgs -contains '--no-default-features'
if (-not $noDefault) {
    if (Test-Path 'C:\Strawberry\perl\bin\perl.exe') {
        $env:PATH = "C:\Strawberry\perl\bin;$env:PATH"
    }
    $ok = $false
    try {
        & perl -e 'use Locale::Maketext::Simple;' 2>$null
        $ok = ($LASTEXITCODE -eq 0)
    } catch {
        $ok = $false
    }
    if (-not $ok) {
        Write-Error (
            "Building Jalantol with Google Drive (`drive` feature) on Windows requires Strawberry Perl " +
            "earlier on PATH than Git's Perl (current perl lacks Locale::Maketext::Simple).`n" +
            "Install it with: winget install StrawberryPerl.StrawberryPerl`n" +
            "Or build without Google Drive: cargo build --no-default-features --features keystore"
        )
        exit 1
    }
}

& cargo build @CargoArgs
exit $LASTEXITCODE
