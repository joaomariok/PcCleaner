# Release build for PcClean: builds the window (pcclean.exe) and the console (pcclean-cli.exe) in
# release mode and copies them with the README into dist\PcClean, ready to copy to another PC.
# The window must be built through `npm run tauri build`: a plain cargo build of the app crate makes
# an exe that loads the dev server instead of the bundled page. Exits non-zero on the first failure.
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
Set-Location $repo

function Invoke-Step([string]$Name, [scriptblock]$Command) {
    Write-Host "== $Name" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Name (exit $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Push-Location (Join-Path $repo 'app')
try {
    if (-not (Test-Path 'node_modules')) { Invoke-Step 'npm ci' { npm ci } }
    Invoke-Step 'pcclean.exe (npm run tauri build)' { npm run tauri build }
} finally {
    Pop-Location
}
Invoke-Step 'pcclean-cli.exe (cargo build --release)' { cargo build --release -p pcclean-cli }

$out = Join-Path $repo 'dist\PcClean'
if (Test-Path $out) { Remove-Item -LiteralPath $out -Recurse -Force }
New-Item -ItemType Directory -Path $out | Out-Null
$files = @(
    (Join-Path $repo 'target\release\pcclean.exe'),
    (Join-Path $repo 'target\release\pcclean-cli.exe'),
    (Join-Path $repo 'README.md')
)
foreach ($f in $files) {
    if (-not (Test-Path -LiteralPath $f)) { throw "missing build output: $f" }
    Copy-Item -LiteralPath $f -Destination $out
}

Write-Host "== $out" -ForegroundColor Cyan
Get-ChildItem -LiteralPath $out | ForEach-Object {
    '{0,-16} {1,8:N2} MB' -f $_.Name, ($_.Length / 1MB)
}
Write-Host 'release: done' -ForegroundColor Green
