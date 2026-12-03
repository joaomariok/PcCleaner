# Verification for PcClean: formatting, lints and tests. Exits non-zero on the first failure.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

function Invoke-Check([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Name (exit $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Invoke-Check 'cargo fmt --check' { cargo fmt --all -- --check }
Invoke-Check 'cargo clippy' { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Check 'cargo test' { cargo test --workspace }
Write-Host 'verify: all checks passed' -ForegroundColor Green
