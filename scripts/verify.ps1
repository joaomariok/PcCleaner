# Verification for PcClean: frontend type check, tests and build, then Rust formatting, lints and
# tests. Exits non-zero on the first failure. The frontend builds first: the app crate embeds
# app\dist at compile time, so cargo cannot build it without.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
Set-Location $repo

function Invoke-Check([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Name (exit $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Push-Location (Join-Path $repo 'app')
try {
    if (-not (Test-Path 'node_modules')) { Invoke-Check 'npm ci' { npm ci } }
    Invoke-Check 'svelte-check' { npm run check }
    Invoke-Check 'vitest' { npm test }
    Invoke-Check 'vite build' { npm run build }
} finally {
    Pop-Location
}
Invoke-Check 'cargo fmt --check' { cargo fmt --all -- --check }
Invoke-Check 'cargo clippy' { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Check 'cargo test' { cargo test --workspace }
Write-Host 'verify: all checks passed' -ForegroundColor Green
