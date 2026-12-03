<#
.SYNOPSIS
    Compares PcClean.ps1's dry run with pcclean-cli's dry run, row by row.

.DESCRIPTION
    Runs both in dry-run mode (nothing is deleted), then compares every row's mode, found size and note.
    The script's rows come from the ROW lines of its log; the CLI's from its --json output.
    Run it from an already-elevated terminal to compare the admin-only rows too (neither tool then
    relaunches itself); otherwise both run with no elevation.
    The script is no longer in the working tree: it is taken from git history (see -ScriptRef).
    Run this with pwsh; under Windows PowerShell 5.1 the CLI's stderr output stops it.

.PARAMETER Only
    Compare only these steps (e.g. -Only Temp,Dumps).

.PARAMETER ToleranceGB
    Size difference still counted as a match (temp folders and caches change between the two runs).

.PARAMETER Downloads
    The opt-in switches are passed to both tools (still a dry run: -Apply is never passed), so the
    opt-in rows, DeepClean names and totals are compared with the switches on.

.PARAMETER ServicingTimeoutSec
    Elevated runs only: how long to wait, before each tool runs, for Windows servicing (TiWorker /
    TrustedInstaller) to finish. While it runs, both tools skip the Windows Update cache, and each
    tool's own DISM analysis starts it and leaves it running for minutes, which would otherwise make
    the second tool's Windows Update row differ from the first's.

.PARAMETER ScriptRef
    Commit to take PcClean.ps1 / PcClean.cmd from. Default: the last commit that has them.
#>
param(
    [string[]]$Only = @(),
    [double]$ToleranceGB = 0.05,
    [switch]$Downloads,
    [switch]$ShaderCache,
    [switch]$RemovePreviousWindows,
    [switch]$CompactWsl,
    [switch]$DeepClean,
    [ValidateRange(1, 3650)][int]$OlderThanDays = 90,
    [ValidateRange(0, 3650)][int]$RecycleOlderThanDays = 0,
    [ValidateRange(0, 3600)][int]$ServicingTimeoutSec = 600,
    [string]$ScriptRef = ''
)
$switchMap = [ordered]@{
    Downloads = '--downloads'; ShaderCache = '--shader-cache'; RemovePreviousWindows = '--remove-previous-windows'
    CompactWsl = '--compact-wsl'; DeepClean = '--deep-clean'
}
$scriptExtra = @('-OlderThanDays', $OlderThanDays, '-RecycleOlderThanDays', $RecycleOlderThanDays)
$cliExtra = @('--older-than-days', $OlderThanDays, '--recycle-older-than-days', $RecycleOlderThanDays)
foreach ($k in $switchMap.Keys) {
    if ((Get-Variable $k -ValueOnly).IsPresent) { $scriptExtra += "-$k"; $cliExtra += $switchMap[$k] }
}
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent

# The script was retired from the working tree; take it from the last commit that still has it.
if (-not $ScriptRef) {
    $ScriptRef = git -C $repo rev-list -1 HEAD -- PcClean.ps1
    if (-not $ScriptRef) { throw 'No commit in this branch has PcClean.ps1' }
    git -C $repo cat-file -e "${ScriptRef}:PcClean.ps1" 2>$null
    if ($LASTEXITCODE -ne 0) { $ScriptRef = "$ScriptRef^" }  # that commit deleted it
}
$scriptDir = Join-Path ([IO.Path]::GetTempPath()) "pcclean-parity-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $scriptDir | Out-Null
$zip = Join-Path $scriptDir 'script.zip'
git -C $repo archive --format=zip -o $zip $ScriptRef PcClean.ps1 PcClean.cmd
if ($LASTEXITCODE -ne 0) { throw "Could not extract PcClean.ps1 from $ScriptRef" }
Expand-Archive -LiteralPath $zip -DestinationPath $scriptDir
$script = Join-Path $scriptDir 'PcClean.ps1'
Write-Host "== using PcClean.ps1 from $(git -C $repo rev-parse --short $ScriptRef)" -ForegroundColor Cyan

Write-Host '== building pcclean-cli (release)' -ForegroundColor Cyan
cargo build --release -p pcclean-cli --manifest-path (Join-Path $repo 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'build failed' }
$cli = Join-Path $repo 'target\release\pcclean-cli.exe'

$onlyText = ($Only | ForEach-Object { $_ -split ',' } | Where-Object { $_ }) -join ','
$logDir = Join-Path $env:LOCALAPPDATA 'PcClean\logs'

# Both tools check for Windows servicing only when elevated and only in the WindowsUpdate step.
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
$onlyList = @($onlyText -split ',' | Where-Object { $_ })
$checksServicing = $isAdmin -and ($onlyList.Count -eq 0 -or ($onlyList -contains 'WindowsUpdate'))

function Wait-ServicingIdle {
    if (-not $checksServicing) { return }
    $deadline = (Get-Date).AddSeconds($ServicingTimeoutSec)
    $waitStart = Get-Date
    $announced = $false
    while (Get-Process -Name 'TiWorker', 'TrustedInstaller' -ErrorAction SilentlyContinue) {
        if ((Get-Date) -gt $deadline) {
            Write-Warning "Windows servicing is still running after $ServicingTimeoutSec s; the Windows Update cache row may differ."
            return
        }
        if (-not $announced) {
            Write-Host '   waiting for Windows servicing (TiWorker / TrustedInstaller) to finish...' -ForegroundColor DarkGray
            $announced = $true
        }
        Start-Sleep -Seconds 2
    }
    if ($announced) { Write-Host ('   servicing finished after {0:0} s' -f ((Get-Date) - $waitStart).TotalSeconds) -ForegroundColor DarkGray }
}

Wait-ServicingIdle
$started = Get-Date
Write-Host '== PcClean.ps1 dry run' -ForegroundColor Cyan
$psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $script, '-NoElevate') + $scriptExtra
if ($onlyText) { $psArgs += @('-Only', $onlyText) }
& powershell.exe @psArgs | Out-Null
Remove-Item -LiteralPath $scriptDir -Recurse -Force
$scriptLog = Get-ChildItem -LiteralPath $logDir -Filter '*-dryrun.log' |
    Where-Object { $_.LastWriteTime -ge $started } | Sort-Object LastWriteTime | Select-Object -First 1
if (-not $scriptLog) { throw 'No new dry-run log from PcClean.ps1' }

$scriptRows = [ordered]@{}
foreach ($l in Get-Content -LiteralPath $scriptLog.FullName -Encoding UTF8) {
    if ($l -match '^\d\d:\d\d:\d\d ROW  (.+?) \| (default|opt-in|opt-in \(off\)|report) \| found (\S+) \| freed (\S+) \| skipped (.*?) \| (.*)$') {
        $scriptRows[$Matches[1]] = [pscustomobject]@{ Mode = $Matches[2]; Found = $Matches[3]; Note = $Matches[6] }
    } elseif ($l -match '^\d\d:\d\d:\d\d ROW  TOTAL \| found (\S+) \| freed (\S+)$') {
        $scriptRows['TOTAL'] = [pscustomobject]@{ Mode = ''; Found = $Matches[1]; Note = '' }
    }
}

Wait-ServicingIdle
Write-Host '== pcclean-cli dry run' -ForegroundColor Cyan
$cliArgs = @('--no-elevate', '--json') + $cliExtra
# The retired script's steps. It will never gain one, so a step added to the app needs no change here:
# the script has no rows to compare it with.
$scriptSteps = 'Temp,Dumps,WindowsUpdate,DeliveryOptimization,Npm,Pnpm,Pip,Yarn,Bun,Go,Conda,Cargo,NuGet,' +
    'VSCode,Ipch,Scoop,Uv,CapCut,Downloads,ShaderCache,PreviousWindows,Wsl,Dism,RecycleBin,Report'
if ($onlyText) { $cliArgs += @('--only', $onlyText) }
else { $cliArgs += @('--only', $scriptSteps) }
$json = (& $cli @cliArgs 2>$null) -join "`n" | ConvertFrom-Json
if (-not $json) { throw "pcclean-cli produced no JSON (exit $LASTEXITCODE)" }
function Format-GB($Bytes) {
    if ($null -eq $Bytes) { return 'n/a' }
    return ([double]$Bytes / 1GB).ToString('0.00', [Globalization.CultureInfo]::InvariantCulture)
}
$cliRows = [ordered]@{}
foreach ($r in $json.rows) {
    $cliRows[$r.category] = [pscustomobject]@{ Mode = $r.mode; Found = (Format-GB $r.foundBytes); Note = $r.note }
}
# Rows the CLI added to the script's steps after the port. The script has nothing to compare them with,
# so they are left out, and so is their share of the total.
$cliOnlyRows = @('VS Code old CachedData', 'VS Code crash reports', 'C++ IntelliSense browse databases (>30 days)')
$cliOnlyBytes = 0
foreach ($r in $json.rows) {
    if ($cliOnlyRows -contains $r.category -and $r.foundBytes) { $cliOnlyBytes += [double]$r.foundBytes }
}
foreach ($n in $cliOnlyRows) { $cliRows.Remove($n) }
$cliRows['TOTAL'] = [pscustomobject]@{ Mode = ''; Found = (Format-GB ($json.totals.foundBytes - $cliOnlyBytes)); Note = '' }

# The CLI names its flags in kebab-case; translate the script's flag names before comparing notes.
function ConvertTo-CliNote([string]$Note) {
    $map = @{ '-ShaderCache' = '--shader-cache'; '-Downloads' = '--downloads'; '-RemovePreviousWindows' = '--remove-previous-windows'; '-CompactWsl' = '--compact-wsl' }
    foreach ($k in $map.Keys) { $Note = $Note -replace "(?<![\w-])$([regex]::Escape($k))(?![\w-])", $map[$k] }
    return $Note
}

$names = @($scriptRows.Keys) + @($cliRows.Keys | Where-Object { -not $scriptRows.Contains($_) })
$result = foreach ($n in $names) {
    $s = $scriptRows[$n]; $c = $cliRows[$n]
    $issues = @()
    if (-not $s) { $issues += 'only in CLI' }
    elseif (-not $c) { $issues += 'only in script' }
    else {
        if ($s.Mode -ne $c.Mode) { $issues += "mode $($s.Mode) vs $($c.Mode)" }
        if ($s.Found -eq 'n/a' -or $c.Found -eq 'n/a') {
            if ($s.Found -ne $c.Found) { $issues += 'found n/a on one side' }
        } elseif ([math]::Abs([double]$s.Found - [double]$c.Found) -gt $ToleranceGB) { $issues += 'size' }
        if ((ConvertTo-CliNote $s.Note) -cne $c.Note) { $issues += 'note' }
    }
    [pscustomobject]@{
        Category  = $n
        ScriptGB  = if ($s) { $s.Found } else { '' }
        CliGB     = if ($c) { $c.Found } else { '' }
        Match     = if ($issues) { 'NO' } else { 'yes' }
        Issues    = $issues -join '; '
        ScriptNote = if ($s -and $issues -contains 'note') { $s.Note } else { '' }
        CliNote    = if ($c -and $issues -contains 'note') { $c.Note } else { '' }
    }
}
$result | Format-Table -AutoSize -Wrap | Out-String -Width 250 | Write-Host
$bad = @($result | Where-Object { $_.Match -eq 'NO' })
Write-Host ("{0} rows compared, {1} match, {2} differ (tolerance {3} GB). Script log: {4}" -f
    $result.Count, ($result.Count - $bad.Count), $bad.Count, $ToleranceGB, $scriptLog.FullName)
if ($bad.Count -gt 0) { exit 1 }
