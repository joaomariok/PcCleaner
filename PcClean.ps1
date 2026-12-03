<#
.SYNOPSIS
    PcClean - targeted, safe disk cleanup for Windows (only the things that actually free space).

.DESCRIPTION
    Runs as a DRY RUN by default: it measures every category and prints what it WOULD free.
    Nothing is deleted unless you pass -Apply.

    Default categories (cleaned on -Apply):
      1  User and Windows temp files older than 2 days (locked files are skipped and counted)
      2  Crash dumps, Windows Error Reporting reports, minidumps, MEMORY.DMP
      3  Windows Update download cache (skipped when a reboot is pending or an update is installing)
      4  Delivery Optimization cache
      5  npm / pnpm / pip / yarn / bun / Go build / NuGet (http-cache + temp only) / conda caches,
         via each tool's own command (skipped when the tool cannot report its cache folder);
         Cargo registry src (-DeepClean adds registry cache)
      6  VS Code CachedExtensionVSIXs
      7  C/C++ IntelliSense precompiled headers (*.ipch) older than 14 days
      8  scoop old app versions + outdated download cache (scoop cleanup --all --cache)
      9  uv cache (uv cache prune; -DeepClean uses uv cache clean)
     10  CapCut old app versions (strict guards, skipped if anything looks unusual)
     11  Component store: DISM /StartComponentCleanup, only when DISM recommends it
     12  Recycle Bin on every fixed drive (current user), run last; -RecycleOlderThanDays limits it by age.
         Items sent to the bin during this run (e.g. by -Downloads) are always kept until the next run.

    Opt-in categories: -Downloads, -ShaderCache, -RemovePreviousWindows, -CompactWsl, -DeepClean.
    Report-only items (never deleted) are listed at the end with where to manage them.

    The script asks for administrator rights (UAC). If you decline, admin-only categories are skipped.
    Every deleted path is written to %LOCALAPPDATA%\PcClean\logs (the last 20 logs are kept).

.PARAMETER Apply
    Actually delete. Without it the script only measures and reports (dry run).

.PARAMETER Downloads
    Opt-in: move files in your Downloads folder older than -OlderThanDays to the Recycle Bin.
    The Recycle Bin step keeps files moved there during this run, so they stay recoverable until the next run.
    Age = the newer of the file's creation and last-modified time.

.PARAMETER OlderThanDays
    Age threshold for -Downloads, in days. Default 90.

.PARAMETER ShaderCache
    Opt-in: clear NVIDIA, AMD and Intel shader caches and the DirectX shader cache (games stutter once while rebuilding).

.PARAMETER RemovePreviousWindows
    Opt-in: remove Windows.old / $Windows.~BT / $Windows.~WS through Disk Cleanup (cleanmgr).
    This removes the option to roll back to the previous Windows version.

.PARAMETER CompactWsl
    Opt-in: shut down WSL (wsl --shutdown) and compact every WSL virtual disk (.vhdx) with diskpart.
    Stops Rancher Desktop and all WSL distros. Asks for confirmation first.

.PARAMETER DeepClean
    Use full wipes where a lighter option is the default: uv cache clean instead of uv cache prune,
    and the Cargo registry cache (.crate downloads) on top of the unpacked sources.

.PARAMETER RecycleOlderThanDays
    Recycle Bin: remove only items deleted more than this many days ago. Default 0 = empty the whole bin
    (except items sent there during this run).

.PARAMETER NoElevate
    Do not ask for administrator rights; admin-only categories are skipped.

.PARAMETER Skip
    Steps not to run, comma-separated (e.g. -Skip Dism,Wsl). Cannot be combined with -Only.
    Names: Temp, Dumps, WindowsUpdate, DeliveryOptimization, Npm, Pnpm, Pip, Yarn, Bun, Go, Conda, Cargo,
    NuGet, VSCode, Ipch, Scoop, Uv, CapCut, Downloads, ShaderCache, PreviousWindows, Wsl, Dism, RecycleBin, Report.

.PARAMETER Only
    Run only these steps, comma-separated (e.g. -Only Npm,Cargo). Same names as -Skip.
    Opt-in steps still need their own switch to clean (-Only Downloads measures; add -Downloads to move files).

.EXAMPLE
    .\PcClean.cmd
    Dry run: measure everything, delete nothing.

.EXAMPLE
    .\PcClean.cmd -Apply
    Clean all default categories.

.EXAMPLE
    .\PcClean.cmd -Apply -Downloads -OlderThanDays 120 -CompactWsl
    Default clean, plus old downloads to the Recycle Bin, plus WSL disk compaction.

.EXAMPLE
    .\PcClean.cmd -Skip Dism,Wsl
    Quick dry run without the slow DISM analysis and the WSL disk check.
#>
[CmdletBinding()]
param(
    [switch]$Apply,
    [switch]$Downloads,
    [ValidateRange(1, 3650)][int]$OlderThanDays = 90,
    [switch]$ShaderCache,
    [switch]$RemovePreviousWindows,
    [switch]$CompactWsl,
    [switch]$DeepClean,
    [ValidateRange(0, 3650)][int]$RecycleOlderThanDays = 0,
    [switch]$NoElevate,
    [string[]]$Skip = @(),
    [string[]]$Only = @(),
    [Parameter(DontShow)][switch]$ElevatedChild,
    [Parameter(DontShow)][string]$OriginalUserSid = ''
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Continue'
$Inv = [Globalization.CultureInfo]::InvariantCulture
[Threading.Thread]::CurrentThread.CurrentCulture = $Inv
$ScriptStart = Get-Date
$SysDrive = $env:SystemDrive   # e.g. 'C:'

# ---------------------------------------------------------------------------
# Step selection (-Skip / -Only). Checked before elevation so typos fail in the original window.
# Names arrive as "Dism,Wsl" text when passed through PcClean.cmd or the elevated hand-off, so split on commas here.
# ---------------------------------------------------------------------------
$StepNames = @('Temp', 'Dumps', 'WindowsUpdate', 'DeliveryOptimization', 'Npm', 'Pnpm', 'Pip', 'Yarn', 'Bun', 'Go',
               'Conda', 'Cargo', 'NuGet', 'VSCode', 'Ipch', 'Scoop', 'Uv', 'CapCut', 'Downloads', 'ShaderCache',
               'PreviousWindows', 'Wsl', 'Dism', 'RecycleBin', 'Report')
function ConvertTo-StepList([string[]]$Values, [string]$ParamName) {
    $out = New-Object System.Collections.Generic.List[string]
    foreach ($v in $Values) {
        foreach ($part in ($v -split ',')) {
            $n = $part.Trim()
            if (-not $n) { continue }
            $match = $StepNames | Where-Object { $_ -eq $n } | Select-Object -First 1   # -eq is case-insensitive
            if (-not $match) {
                Write-Host ("Unknown step '{0}' in -{1}. Valid: {2}" -f $n, $ParamName, ($StepNames -join ', ')) -ForegroundColor Red
                exit 2
            }
            if (-not $out.Contains($match)) { $out.Add($match) }
        }
    }
    return , $out.ToArray()
}
$SkipSteps = ConvertTo-StepList $Skip 'Skip'
$OnlySteps = ConvertTo-StepList $Only 'Only'
if ($SkipSteps.Count -gt 0 -and $OnlySteps.Count -gt 0) {
    Write-Host 'Use either -Skip or -Only, not both.' -ForegroundColor Red
    exit 2
}
$NotRun = @(if ($OnlySteps.Count -gt 0) { $StepNames | Where-Object { $OnlySteps -notcontains $_ } } else { $SkipSteps })
function Test-Step([string]$Name) { return ($NotRun -notcontains $Name) }

# ---------------------------------------------------------------------------
# Elevation
# ---------------------------------------------------------------------------
$CurrentSid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$IsAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $IsAdmin -and -not $NoElevate -and -not $ElevatedChild) {
    $fwd = New-Object System.Collections.Generic.List[string]
    foreach ($k in $PSBoundParameters.Keys) {
        $v = $PSBoundParameters[$k]
        if ($v -is [System.Management.Automation.SwitchParameter]) { if ($v.IsPresent) { $fwd.Add("-$k") } }
        elseif ($v -is [array]) { if (@($v).Count -gt 0) { $fwd.Add("-$k"); $fwd.Add((@($v) -join ',')) } }   # -Skip / -Only
        else { $fwd.Add("-$k"); $fwd.Add([string]$v) }
    }
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"") + $fwd.ToArray() +
               @('-ElevatedChild', '-OriginalUserSid', $CurrentSid)
    try {
        Start-Process -FilePath 'powershell.exe' -ArgumentList $argList -Verb RunAs -ErrorAction Stop | Out-Null
        Write-Host 'Continuing in the elevated (administrator) window.'
        exit 0
    } catch {
        Write-Warning 'Administrator rights were declined. Admin-only categories will be skipped.'
    }
}

if ($ElevatedChild -and $OriginalUserSid -and ($OriginalUserSid -ne $CurrentSid)) {
    Write-Warning ('The elevated window runs as a different account than the one that started the script. ' +
        'Per-user folders would point at the wrong profile, so nothing will be done. ' +
        'Run from an account that is itself an administrator, or use -NoElevate.')
    Read-Host 'Press Enter to close' | Out-Null
    exit 1
}

# ---------------------------------------------------------------------------
# Single instance (taken after the elevation hand-off, so only the window that does the work holds it)
# ---------------------------------------------------------------------------
$gotLock = $false
try {
    $script:Mutex = New-Object System.Threading.Mutex($false, 'Global\PcClean')
    try { $gotLock = $script:Mutex.WaitOne(0) }
    catch {
        # A run that crashed while holding the lock leaves it "abandoned": it is free to take over.
        $gotLock = ($_.Exception.InnerException -is [System.Threading.AbandonedMutexException])
    }
} catch {
    # The lock exists but belongs to an elevated run this (non-admin) window cannot open: another run is active.
    $gotLock = $false
}
if (-not $gotLock) {
    Write-Warning 'PcClean is already running in another window. Nothing was done.'
    if ($ElevatedChild) { Read-Host 'Press Enter to close' | Out-Null }
    exit 1
}

# ---------------------------------------------------------------------------
# Logging
# ---------------------------------------------------------------------------
$LogDir = Join-Path $env:LOCALAPPDATA 'PcClean\logs'
New-Item -ItemType Directory -Path $LogDir -Force | Out-Null
$LogPath = Join-Path $LogDir ('{0}{1}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss'), $(if ($Apply) { '-apply' } else { '-dryrun' }))
$script:Log = New-Object System.IO.StreamWriter($LogPath, $true, [Text.Encoding]::UTF8)
$script:Log.AutoFlush = $true
function Write-Log([string]$Text) { $script:Log.WriteLine(('{0} {1}' -f (Get-Date -Format 'HH:mm:ss'), $Text)) }

Get-ChildItem -LiteralPath $LogDir -Filter '*.log' -File -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending | Select-Object -Skip 20 |
    ForEach-Object { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue }

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------
function Format-GB($Bytes) {
    if ($null -eq $Bytes) { return 'n/a' }
    return ([double]$Bytes / 1GB).ToString('0.00', $Inv)
}

function Get-FileAge([System.IO.FileInfo]$File) {
    # Newer of creation and last-write time: extracted files often keep an old LastWriteTime.
    if ($File.CreationTime -gt $File.LastWriteTime) { return $File.CreationTime } else { return $File.LastWriteTime }
}

$script:ReparseSkipped = 0
function Get-FileList {
    # Recursive file listing that never follows junctions/symlinks.
    # Reparse-point entries (links, OneDrive cloud files/folders) are skipped and counted in $script:ReparseSkipped.
    param([string[]]$Path, [int]$OlderThanDays = 0, [string]$Filter = '*')
    $script:ReparseSkipped = 0
    $result = New-Object 'System.Collections.Generic.List[System.IO.FileInfo]'
    $cutoff = if ($OlderThanDays -gt 0) { (Get-Date).AddDays(-$OlderThanDays) } else { [datetime]::MaxValue }
    foreach ($p in $Path) {
        if (-not $p -or -not (Test-Path -LiteralPath $p)) { continue }
        $root = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
        if ($null -eq $root) { continue }
        if ($root -is [System.IO.FileInfo]) {
            if ((Get-FileAge $root) -lt $cutoff -and $root.Name -like $Filter) { $result.Add($root) }
            continue
        }
        $stack = New-Object 'System.Collections.Generic.Stack[System.IO.DirectoryInfo]'
        $stack.Push($root)
        while ($stack.Count -gt 0) {
            $d = $stack.Pop()
            try { $entries = $d.GetFileSystemInfos() } catch { Write-Log "NOACCESS $($d.FullName)"; continue }
            foreach ($e in $entries) {
                if ($e.Attributes -band [IO.FileAttributes]::ReparsePoint) { $script:ReparseSkipped++; continue }
                if ($e -is [System.IO.DirectoryInfo]) { $stack.Push($e) }
                elseif ((Get-FileAge $e) -lt $cutoff -and $e.Name -like $Filter) { $result.Add($e) }
            }
        }
    }
    return , $result
}

function Get-Bytes($Files) {
    [int64]$sum = 0
    foreach ($f in $Files) { $sum += $f.Length }
    return $sum
}

function Get-PathBytes([string[]]$Path) { return Get-Bytes (Get-FileList -Path $Path) }

function New-Result([int64]$Freed = 0, [int]$Skipped = 0, [string]$Note = '') {
    return [pscustomobject]@{ Freed = $Freed; Skipped = $Skipped; Note = $Note }
}

function Remove-FileList($Files, [string]$Category) {
    [int64]$freed = 0; $skipped = 0
    foreach ($f in $Files) {
        try {
            $len = $f.Length
            if ($f.Attributes -band [IO.FileAttributes]::ReadOnly) {
                $f.Attributes = $f.Attributes -band (-bnot [IO.FileAttributes]::ReadOnly)
            }
            $f.Delete()
            $freed += $len
            Write-Log "DEL  [$Category] $($f.FullName)"
        } catch {
            $skipped++
            Write-Log "SKIP [$Category] $($f.FullName) : $($_.Exception.Message)"
        }
    }
    return New-Result -Freed $freed -Skipped $skipped
}

function Remove-EmptyDirs([string]$Root, [int]$OlderThanDays = 0) {
    # Bottom-up removal of empty subfolders (the root itself is kept).
    if (-not (Test-Path -LiteralPath $Root)) { return }
    $cutoff = if ($OlderThanDays -gt 0) { (Get-Date).AddDays(-$OlderThanDays) } else { [datetime]::MaxValue }
    $dirs = @(Get-ChildItem -LiteralPath $Root -Directory -Recurse -Force -ErrorAction SilentlyContinue |
        Where-Object { -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) } |
        Sort-Object { $_.FullName.Length } -Descending)
    foreach ($d in $dirs) {
        try {
            if ($d.LastWriteTime -lt $cutoff -and @($d.GetFileSystemInfos()).Count -eq 0) { $d.Delete() }
        } catch { }
    }
}

function Remove-DirectoryTree([string]$Path, [string]$Category) {
    $before = Get-PathBytes $Path
    # Remove-TreeSafe, not Remove-Item -Recurse: Windows PowerShell 5.1 can follow links inside the tree.
    try { Remove-TreeSafe $Path; Write-Log "DELDIR [$Category] $Path" }
    catch { Write-Log "PARTIAL [$Category] $Path : $($_.Exception.Message)" }
    $after = if (Test-Path -LiteralPath $Path) { Get-PathBytes $Path } else { 0 }
    return [int64]($before - $after)
}

function Find-Tool([string[]]$Names) {
    foreach ($n in $Names) {
        $c = Get-Command $n -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($c) { return $c.Source }
    }
    return $null
}

function Invoke-External([string]$Exe, [string[]]$Arguments, [string]$Category) {
    Write-Log "RUN  [$Category] $Exe $($Arguments -join ' ')"
    $ErrorActionPreference = 'Continue'
    $out = @(& $Exe @Arguments 2>&1 | ForEach-Object { "$_" })
    $code = $LASTEXITCODE
    foreach ($l in $out) { Write-Log "     $l" }
    Write-Log "     exit code $code"
    return [pscustomobject]@{ ExitCode = $code; Output = $out }
}

function Get-ToolPath([string]$Exe, [string[]]$Arguments, [string]$Category) {
    # Runs a "print the cache directory" command and returns the last line that is an existing path.
    $r = Invoke-External $Exe $Arguments $Category
    foreach ($line in ($r.Output | Select-Object -Last 3)) {
        $t = ($line -replace '^[\w-]+:\s+', '').Trim().Trim('"')
        if ($t -and (Test-Path -LiteralPath $t)) { return $t }
    }
    return $null
}

function Get-SystemFree { return ([System.IO.DriveInfo]::new($SysDrive)).AvailableFreeSpace }

function Get-DriveFree {
    # Free space of every connected local drive (hard disks and USB drives), keyed by 'C:'.
    $h = [ordered]@{}
    foreach ($d in [System.IO.DriveInfo]::GetDrives()) {
        if (($d.DriveType -eq 'Fixed' -or $d.DriveType -eq 'Removable') -and $d.IsReady) {
            $h[$d.Name.Substring(0, 2)] = $d.AvailableFreeSpace
        }
    }
    return $h
}

function Test-PendingReboot {
    return (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired') -or
           (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending')
}

function Test-ProcessRunning([string[]]$NamePatterns) {
    foreach ($p in $NamePatterns) { if (Get-Process -Name $p -ErrorAction SilentlyContinue) { return $true } }
    return $false
}

function Test-ServicingBusy {
    # True while Windows Update / the servicing stack is installing something.
    return (Test-ProcessRunning @('TiWorker', 'TrustedInstaller'))
}

function New-DiskpartScript([string]$VhdPath, [switch]$DetachOnly) {
    $lines = @("select vdisk file=`"$VhdPath`"")
    if (-not $DetachOnly) { $lines += 'attach vdisk readonly'; $lines += 'compact vdisk' }
    $lines += 'detach vdisk'
    $lines += 'exit'
    return $lines
}

function Invoke-Diskpart([string[]]$Lines, [string]$Category) {
    $dp = Join-Path $env:TEMP ('pcclean-diskpart-{0}.txt' -f [guid]::NewGuid())
    Set-Content -LiteralPath $dp -Encoding ASCII -Value $Lines
    try { return Invoke-External 'diskpart.exe' @('/s', $dp) $Category }
    finally { Remove-Item -LiteralPath $dp -Force -ErrorAction SilentlyContinue }
}

function Invoke-WslCompact($Disk) {
    # diskpart /s stops at the first failing command, so a failed compact would leave the vdisk attached
    # (and the distro unable to start). On failure, run a separate detach-only pass.
    $before = (Get-Item -LiteralPath $Disk.Path -Force).Length
    $r = Invoke-Diskpart (New-DiskpartScript $Disk.Path) "WSL $($Disk.Name)"
    $ok = ($r.ExitCode -eq 0)
    if (-not $ok) { Invoke-Diskpart (New-DiskpartScript $Disk.Path -DetachOnly) "WSL $($Disk.Name) detach" | Out-Null }
    return [pscustomobject]@{ Ok = $ok; Freed = [int64]($before - (Get-Item -LiteralPath $Disk.Path -Force).Length) }
}

function Send-ToRecycleBin([string]$Path) {
    # Moves one file to the Recycle Bin through the shell, with no progress, confirmation or error dialogs,
    # so an unattended run never stops waiting for a click. Returns 0 on success, else an error code.
    # FOF_WANTNUKEWARNING is kept on purpose: if a file is too big for the bin, Windows asks instead of
    # silently deleting it for good.
    if (-not ('PcCleanRecycle' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PcCleanRecycle {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct SHFILEOPSTRUCT {
        public IntPtr hwnd;
        public uint wFunc;
        public string pFrom;
        public string pTo;
        public ushort fFlags;
        public bool fAnyOperationsAborted;
        public IntPtr hNameMappings;
        public string lpszProgressTitle;
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHFileOperation(ref SHFILEOPSTRUCT op);
    private const uint FO_DELETE = 3;
    private const ushort FOF_SILENT = 0x0004, FOF_NOCONFIRMATION = 0x0010, FOF_ALLOWUNDO = 0x0040,
                         FOF_NOERRORUI = 0x0400, FOF_WANTNUKEWARNING = 0x4000;
    public static int Send(string path) {
        SHFILEOPSTRUCT op = new SHFILEOPSTRUCT();
        op.wFunc = FO_DELETE;
        op.pFrom = path + "\0";   // list must end with two nulls; marshalling adds the second
        op.fFlags = (ushort)(FOF_SILENT | FOF_NOCONFIRMATION | FOF_ALLOWUNDO | FOF_NOERRORUI | FOF_WANTNUKEWARNING);
        int rc = SHFileOperation(ref op);
        if (rc == 0 && op.fAnyOperationsAborted) { rc = -1; }
        return rc;
    }
}
'@
    }
    return [PcCleanRecycle]::Send($Path)
}

function Get-RecycleDeletionTime([string]$Path) {
    # $I metadata file, v1 (Vista - 8.1) and v2 (Windows 10+):
    # int64 version, int64 original size, int64 FILETIME of deletion.
    try {
        $b = [IO.File]::ReadAllBytes($Path)
        if ($b.Length -lt 24) { return $null }
        $ver = [BitConverter]::ToInt64($b, 0)
        if ($ver -ne 1 -and $ver -ne 2) { return $null }
        return [datetime]::FromFileTime([BitConverter]::ToInt64($b, 16))
    } catch { return $null }
}

function Get-RecycleBinItems([System.IO.DriveInfo[]]$Drives, [string]$Sid, [datetime]$DeletedBefore) {
    # Pairs each $I metadata file with its $R content item; returns items deleted before the cutoff.
    $items = New-Object System.Collections.Generic.List[object]
    foreach ($d in $Drives) {
        # NTFS keeps a per-user folder; FAT/exFAT drives keep $I/$R files directly in $Recycle.Bin.
        $bin = Join-Path $d.RootDirectory.FullName ('$Recycle.Bin\' + $Sid)
        if (-not (Test-Path -LiteralPath $bin)) { $bin = Join-Path $d.RootDirectory.FullName '$Recycle.Bin' }
        if (-not (Test-Path -LiteralPath $bin)) { continue }
        foreach ($i in Get-ChildItem -LiteralPath $bin -Filter '$I*' -File -Force -ErrorAction SilentlyContinue) {
            $deleted = Get-RecycleDeletionTime $i.FullName
            if ($null -eq $deleted -or $deleted -ge $DeletedBefore) { continue }
            $r = Join-Path $bin ('$R' + $i.Name.Substring(2))
            $bytes = if (Test-Path -LiteralPath $r) { Get-PathBytes $r } else { [int64]0 }
            $items.Add([pscustomobject]@{ Info = $i.FullName; Data = $r; Deleted = $deleted; Bytes = [int64]$bytes })
        }
    }
    return , $items
}

function Remove-FsItemSafe([System.IO.FileSystemInfo]$Item) {
    # Depth-first delete. A junction/symlink is removed as a link and never entered, so its target is untouched.
    # (.NET Framework's recursive Directory.Delete fails on junctions, so it is not used.)
    if ($Item.Attributes -band [IO.FileAttributes]::ReadOnly) {
        $Item.Attributes = $Item.Attributes -band (-bnot [IO.FileAttributes]::ReadOnly)
    }
    if ($Item -is [System.IO.FileInfo]) { $Item.Delete(); return }
    if (-not ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        foreach ($c in $Item.GetFileSystemInfos()) { Remove-FsItemSafe $c }
    }
    $Item.Delete()
}

function Remove-TreeSafe([string]$Path) {
    Remove-FsItemSafe (Get-Item -LiteralPath $Path -Force -ErrorAction Stop)
}

# ---------------------------------------------------------------------------
# Results table
# ---------------------------------------------------------------------------
$Rows = New-Object System.Collections.Generic.List[object]
function Add-Row([string]$Name, [string]$Mode, $Found, $Freed, $Skipped, [string]$Note, [switch]$NoTotal) {
    # -NoTotal: Found is not space a clean would free (e.g. a disk's file size, or files moved to the Recycle Bin),
    # so it is left out of the TOTAL row. Freed still counts.
    $Rows.Add([pscustomobject]@{
        Category = $Name; Mode = $Mode
        FoundGB  = Format-GB $Found
        FreedGB  = $(if ($Apply -and $null -ne $Freed) { Format-GB $Freed } else { '-' })
        Skipped  = $(if ($Skipped) { $Skipped } else { '' })
        Note     = $Note
        FoundBytes = $(if ($NoTotal) { $null } else { $Found })
        FreedBytes = $(if ($Apply) { $Freed } else { $null })
        InTotal    = ($Mode -notin @('report', 'opt-in (off)'))
    })
    Write-Log ("ROW  {0} | {1} | found {2} | freed {3} | skipped {4} | {5}" -f $Name, $Mode, (Format-GB $Found), (Format-GB $Freed), $Skipped, $Note)
}

function Get-Totals($AllRows) {
    [int64]$found = 0; [int64]$freed = 0
    foreach ($r in $AllRows) {
        if (-not $r.InTotal) { continue }
        if ($null -ne $r.FoundBytes) { $found += [int64]$r.FoundBytes }
        if ($null -ne $r.FreedBytes) { $freed += [int64]$r.FreedBytes }
    }
    return [pscustomobject]@{ Found = $found; Freed = $freed }
}

function Write-Step([string]$Text) { Write-Host ('  - ' + $Text) -ForegroundColor DarkGray }

# Generic "file category" runner: measure, then (on -Apply) delete files.
function Invoke-FileCategory {
    param([string]$Name, [string]$Mode, [string[]]$Paths, [int]$Days = 0, [string]$Filter = '*',
          [bool]$Enabled = $true, [string]$Note = '', [string[]]$EmptyDirRoots = @())
    Write-Step $Name
    $files = Get-FileList -Path $Paths -OlderThanDays $Days -Filter $Filter
    $found = Get-Bytes $files
    if ($Apply -and $Enabled) {
        $r = Remove-FileList $files $Name
        foreach ($root in $EmptyDirRoots) { Remove-EmptyDirs $root $Days }
        Add-Row $Name $Mode $found $r.Freed $r.Skipped $Note
    } else {
        Add-Row $Name $Mode $found $null $null $Note
    }
}

# ---------------------------------------------------------------------------
# Start
# ---------------------------------------------------------------------------
$modeText = if ($Apply) { 'APPLY (files will be deleted)' } else { 'DRY RUN (nothing will be deleted)' }
Write-Host ''
Write-Host "PcClean - $modeText" -ForegroundColor Cyan
Write-Host ("Administrator: {0}   Log: {1}" -f $IsAdmin, $LogPath)
Write-Host ''
Write-Log "START mode=$modeText admin=$IsAdmin args=$($PSBoundParameters.Keys -join ',')"
if ($NotRun.Count -gt 0) { Write-Log "STEPS not run: $($NotRun -join ', ')" }
$FreeBefore = Get-DriveFree
$AdminNote = 'needs admin'
# Used after the steps (summary / report rows), so defined here in case their step is skipped.
$DownloadList = @()
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }

if (Test-Step 'Temp') {
    # 1. Temp files
    Invoke-FileCategory -Name 'User temp (>2 days)' -Mode 'default' -Paths @($env:TEMP) -Days 2 -EmptyDirRoots @($env:TEMP)
    if ($IsAdmin) {
        $winTemp = Join-Path $env:windir 'Temp'
        Invoke-FileCategory -Name 'Windows temp (>2 days)' -Mode 'default' -Paths @($winTemp) -Days 2 -EmptyDirRoots @($winTemp)
    } else { Add-Row 'Windows temp (>2 days)' 'default' $null $null $null $AdminNote }
}

if (Test-Step 'Dumps') {
    # 2. Crash dumps and error reports
    $dumpUser = @((Join-Path $env:LOCALAPPDATA 'CrashDumps'), (Join-Path $env:LOCALAPPDATA 'Microsoft\Windows\WER'))
    $dumpSys = @((Join-Path $env:ProgramData 'Microsoft\Windows\WER\ReportArchive'),
                 (Join-Path $env:ProgramData 'Microsoft\Windows\WER\ReportQueue'),
                 (Join-Path $env:ProgramData 'Microsoft\Windows\WER\Temp'),
                 (Join-Path $env:windir 'Minidump'),
                 (Join-Path $env:windir 'MEMORY.DMP'))
    $dumpPaths = if ($IsAdmin) { $dumpUser + $dumpSys } else { $dumpUser }
    Invoke-FileCategory -Name 'Crash dumps / error reports' -Mode 'default' -Paths $dumpPaths `
        -Note $(if ($IsAdmin) { '' } else { 'user part only (no admin)' })
}

if (Test-Step 'WindowsUpdate') {
    # 3. Windows Update download cache
    Write-Step 'Windows Update download cache'
    $wuPath = Join-Path $env:windir 'SoftwareDistribution\Download'
    if (-not $IsAdmin) { Add-Row 'Windows Update cache' 'default' $null $null $null $AdminNote }
    elseif (Test-PendingReboot) { Add-Row 'Windows Update cache' 'default' (Get-PathBytes $wuPath) $null $null 'skipped: reboot pending' }
    elseif (Test-ServicingBusy) { Add-Row 'Windows Update cache' 'default' (Get-PathBytes $wuPath) $(if ($Apply) { 0 } else { $null }) $null 'skipped: Windows Update is installing' }
    else {
        $files = Get-FileList -Path $wuPath
        $found = Get-Bytes $files
        if ($Apply -and $found -gt 0) {
            $stopped = @(); $note = ''
            try {
                foreach ($svc in 'wuauserv', 'bits') {
                    $s = Get-Service -Name $svc -ErrorAction SilentlyContinue
                    if ($s -and $s.Status -eq 'Running') { Stop-Service -Name $svc -Force -ErrorAction Stop; $stopped += $svc }
                }
                $r = Remove-FileList $files 'Windows Update cache'
                Remove-EmptyDirs $wuPath
                Add-Row 'Windows Update cache' 'default' $found $r.Freed $r.Skipped ''
            } catch {
                Add-Row 'Windows Update cache' 'default' $found 0 $null "skipped: could not stop service ($($_.Exception.Message))"
            } finally {
                foreach ($svc in $stopped) { Start-Service -Name $svc -ErrorAction SilentlyContinue }
            }
        } else { Add-Row 'Windows Update cache' 'default' $found $(if ($Apply) { 0 } else { $null }) $null '' }
    }
}

if (Test-Step 'DeliveryOptimization') {
    # 4. Delivery Optimization cache
    Write-Step 'Delivery Optimization cache'
    $doPath = Join-Path $env:windir 'ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache'
    if (-not $IsAdmin) { Add-Row 'Delivery Optimization cache' 'default' $null $null $null $AdminNote }
    else {
        $found = Get-PathBytes $doPath
        if ($Apply) {
            if (Get-Command Delete-DeliveryOptimizationCache -ErrorAction SilentlyContinue) {
                try { Delete-DeliveryOptimizationCache -Force -ErrorAction Stop | Out-Null; Write-Log 'RUN  Delete-DeliveryOptimizationCache' }
                catch { Write-Log "FAIL Delete-DeliveryOptimizationCache : $($_.Exception.Message)" }
                Add-Row 'Delivery Optimization cache' 'default' $found ($found - (Get-PathBytes $doPath)) $null ''
            } else { Add-Row 'Delivery Optimization cache' 'default' $found 0 $null 'cmdlet not available' }
        } else { Add-Row 'Delivery Optimization cache' 'default' $found $null $null '' }
    }
}

# 5. Package-manager caches (each through its own command)
function Invoke-ToolCache {
    param([string]$Name, [string[]]$ExeNames, [string[]]$DirArgs, [string[][]]$CleanArgs, [string]$Note = '',
          [string]$MeasureSubdir = '')
    Write-Step $Name
    $exe = Find-Tool $ExeNames
    if (-not $exe) { Add-Row $Name 'default' $null $null $null 'tool not installed'; return }
    $dir = Get-ToolPath $exe $DirArgs $Name
    # If the tool cannot say where its cache is, do not run its clean command blind.
    if (-not $dir) { Add-Row $Name 'default' $null $(if ($Apply) { 0 } else { $null }) $null 'cache folder not found, skipped'; return }
    # Measure only the part the clean command removes (e.g. npm's _cacache, not _logs/_npx).
    if ($dir -and $MeasureSubdir) { $dir = Join-Path $dir $MeasureSubdir }
    $found = if ($dir) { Get-PathBytes $dir } else { $null }
    if ($Apply) {
        $fail = $false
        foreach ($a in $CleanArgs) { if ((Invoke-External $exe $a $Name).ExitCode -ne 0) { $fail = $true } }
        $freed = if ($dir) { $found - (Get-PathBytes $dir) } else { $null }
        Add-Row $Name 'default' $found $freed $null $(if ($fail) { 'tool reported an error, see log' } else { $Note })
    } else { Add-Row $Name 'default' $found $null $null $Note }
}

if (Test-Step 'Npm') {
    Invoke-ToolCache -Name 'npm cache'  -ExeNames @('npm.cmd', 'npm.exe')  -DirArgs @('config', 'get', 'cache') -CleanArgs @(, @('cache', 'clean', '--force')) `
        -MeasureSubdir '_cacache'
}
if (Test-Step 'Pnpm') {
    Invoke-ToolCache -Name 'pnpm store' -ExeNames @('pnpm.cmd', 'pnpm.exe') -DirArgs @('store', 'path') -CleanArgs @(, @('store', 'prune')) `
        -Note 'prune removes only unreferenced packages'
}
if (Test-Step 'Pip') {
    Invoke-ToolCache -Name 'pip cache'  -ExeNames @('pip.exe', 'pip3.exe') -DirArgs @('cache', 'dir') -CleanArgs @(, @('cache', 'purge'))
}
if (Test-Step 'Yarn') {
    Invoke-ToolCache -Name 'yarn cache' -ExeNames @('yarn.cmd', 'yarn.exe') -DirArgs @('cache', 'dir') -CleanArgs @(, @('cache', 'clean')) `
        -Note 'yarn 1; yarn 2+ caches per project'
}
if (Test-Step 'Bun') {
    Invoke-ToolCache -Name 'bun cache'  -ExeNames @('bun.exe') -DirArgs @('pm', 'cache') -CleanArgs @(, @('pm', 'cache', 'rm'))
}
if (Test-Step 'Go') {
    Invoke-ToolCache -Name 'Go build cache' -ExeNames @('go.exe') -DirArgs @('env', 'GOCACHE') -CleanArgs @(, @('clean', '-cache')) `
        -Note 'module cache kept'
}

if (Test-Step 'Conda') {
    # conda (Miniforge / Mambaforge / Miniconda / Anaconda), often not on PATH
    Write-Step 'conda packages'
    function Find-Conda {
        $c = Find-Tool @('conda.exe', 'conda.bat')
        if ($c) { return $c }
        $candidates = @()
        if ($env:CONDA_EXE) { $candidates += $env:CONDA_EXE }
        foreach ($b in 'miniforge3', 'mambaforge', 'miniconda3', 'anaconda3') { $candidates += Join-Path $HOME "$b\Scripts\conda.exe" }
        foreach ($p in $candidates) { if ($p -and (Test-Path -LiteralPath $p)) { return $p } }
        return $null
    }
    function Get-CondaReclaimable([string]$CondaExe) {
        # Exact size from conda's own dry run; $null if its JSON cannot be read.
        $r = Invoke-External $CondaExe @('clean', '--all', '--dry-run', '--json') 'conda'
        $text = ($r.Output -join "`n")
        $start = $text.IndexOf('{')
        if ($r.ExitCode -ne 0 -or $start -lt 0) { return $null }
        try { $j = $text.Substring($start) | ConvertFrom-Json } catch { return $null }
        [int64]$sum = 0
        foreach ($p in $j.PSObject.Properties) {
            $v = $p.Value
            if ($v -isnot [System.Management.Automation.PSCustomObject]) { continue }
            if ($v.PSObject.Properties.Name -contains 'total_size') { $sum += [int64]$v.total_size }
            elseif ($v.PSObject.Properties.Name -contains 'files') { $sum += Get-PathBytes @($v.files) }
        }
        return $sum
    }
    $condaExe = Find-Conda
    if (-not $condaExe) { Add-Row 'conda packages' 'default' $null $null $null 'tool not installed' }
    else {
        $condaPkgs = Join-Path (Split-Path (Split-Path $condaExe -Parent) -Parent) 'pkgs'
        $found = Get-CondaReclaimable $condaExe
        $condaNote = 'unused packages, archives, index cache; environments kept'
        if ($null -eq $found) { $found = Get-PathBytes $condaPkgs; $condaNote = 'found = whole pkgs folder (conda dry run unreadable)' }
        if ($Apply) {
            $before = Get-PathBytes $condaPkgs
            $r = Invoke-External $condaExe @('clean', '--all', '--yes') 'conda'
            Add-Row 'conda packages' 'default' $found ($before - (Get-PathBytes $condaPkgs)) $null $(if ($r.ExitCode -ne 0) { 'conda reported an error, see log' } else { $condaNote })
        } else { Add-Row 'conda packages' 'default' $found $null $null $condaNote }
    }
}

if (Test-Step 'Cargo') {
    # Cargo registry: unpacked crate sources (rebuilt from registry\cache without a download); -DeepClean adds the .crate downloads
    $cargoName = if ($DeepClean) { 'Cargo registry src + cache' } else { 'Cargo registry src' }
    Write-Step $cargoName
    $cargoDirs = @(Join-Path $cargoHome 'registry\src')
    if ($DeepClean) { $cargoDirs += Join-Path $cargoHome 'registry\cache' }
    $cargoNote = if ($DeepClean) { 'crates re-downloaded on next build' } else { 'unpacked again from registry\cache on next build' }
    if (-not (Test-Path -LiteralPath (Join-Path $cargoHome 'registry'))) { Add-Row $cargoName 'default' $null $null $null 'not installed' }
    else {
        $found = Get-PathBytes $cargoDirs
        if (-not $Apply) { Add-Row $cargoName 'default' $found $null $null $cargoNote }
        elseif (Test-ProcessRunning @('cargo', 'rustc')) { Add-Row $cargoName 'default' $found 0 $null 'skipped: cargo/rustc is running' }
        else {
            $skipped = 0
            foreach ($d in $cargoDirs) {
                if (-not (Test-Path -LiteralPath $d)) { continue }
                foreach ($child in Get-ChildItem -LiteralPath $d -Force -ErrorAction SilentlyContinue) {
                    try { Remove-TreeSafe $child.FullName; Write-Log "DELDIR [Cargo] $($child.FullName)" }
                    catch { $skipped++; Write-Log "SKIP [Cargo] $($child.FullName) : $($_.Exception.Message)" }
                }
            }
            Add-Row $cargoName 'default' $found ($found - (Get-PathBytes $cargoDirs)) $skipped $cargoNote
        }
    }
}

if (Test-Step 'NuGet') {
    # NuGet: http-cache and temp only (global-packages deliberately untouched)
    Write-Step 'NuGet http-cache + temp'
    $dotnet = Find-Tool @('dotnet.exe')
    if (-not $dotnet) { Add-Row 'NuGet http-cache + temp' 'default' $null $null $null 'dotnet not installed' }
    else {
        $nugetDirs = @()
        foreach ($loc in 'http-cache', 'temp') {
            $d = Get-ToolPath $dotnet @('nuget', 'locals', $loc, '--list') 'NuGet'
            if ($d) { $nugetDirs += $d }
        }
        $found = Get-PathBytes $nugetDirs
        if ($Apply) {
            foreach ($loc in 'http-cache', 'temp') { Invoke-External $dotnet @('nuget', 'locals', $loc, '--clear') 'NuGet' | Out-Null }
            Add-Row 'NuGet http-cache + temp' 'default' $found ($found - (Get-PathBytes $nugetDirs)) $null 'global-packages kept'
        } else { Add-Row 'NuGet http-cache + temp' 'default' $found $null $null 'global-packages kept' }
    }
}

if (Test-Step 'VSCode') {
    # 6. VS Code cached extension installers
    Invoke-FileCategory -Name 'VS Code CachedExtensionVSIXs' -Mode 'default' -Paths @((Join-Path $env:APPDATA 'Code\CachedExtensionVSIXs'))
}

if (Test-Step 'Ipch') {
    # 7. C/C++ IntelliSense precompiled headers
    Invoke-FileCategory -Name 'C++ IntelliSense ipch (>14 days)' -Mode 'default' `
        -Paths @((Join-Path $env:LOCALAPPDATA 'Microsoft\vscode-cpptools\ipch')) -Days 14 -Filter '*.ipch'
}

if (Test-Step 'Scoop') {
    # 8. scoop
    Write-Step 'scoop old versions + cache'
    $scoopExe = Find-Tool @('scoop.cmd')
    $scoopRoot = if ($env:SCOOP) { $env:SCOOP } else { Join-Path $HOME 'scoop' }
    function Get-ScoopReclaimable([string]$Root) {
        # Size of the download cache plus every app version folder that 'current' does not point to.
        [int64]$sum = Get-PathBytes (Join-Path $Root 'cache')
        $apps = Join-Path $Root 'apps'
        if (-not (Test-Path -LiteralPath $apps)) { return $sum }
        foreach ($app in Get-ChildItem -LiteralPath $apps -Directory -Force -ErrorAction SilentlyContinue) {
            $cur = Get-Item -LiteralPath (Join-Path $app.FullName 'current') -Force -ErrorAction SilentlyContinue
            if ($null -eq $cur -or -not ($cur.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
            $target = @($cur.Target)[0]
            if (-not $target) { continue }
            $leaf = Split-Path $target -Leaf
            foreach ($v in Get-ChildItem -LiteralPath $app.FullName -Directory -Force -ErrorAction SilentlyContinue) {
                if ($v.Name -ne 'current' -and $v.Name -ne $leaf) { $sum += Get-PathBytes $v.FullName }
            }
        }
        return $sum
    }
    if (-not $scoopExe) { Add-Row 'scoop old versions + cache' 'default' $null $null $null 'scoop not installed' }
    else {
        $found = Get-ScoopReclaimable $scoopRoot
        $note = 'found = whole cache + old versions; only outdated downloads are removed'
        if ($Apply) {
            $r = Invoke-External $scoopExe @('cleanup', '--all', '--cache') 'scoop'
            $freed = $found - (Get-ScoopReclaimable $scoopRoot)
            Add-Row 'scoop old versions + cache' 'default' $found $freed $null $(if ($r.ExitCode -ne 0) { 'scoop reported an error, see log' } else { $note })
        } else { Add-Row 'scoop old versions + cache' 'default' $found $null $null $note }
    }
}

if (Test-Step 'Uv') {
    # 9. uv
    $uvClean = if ($DeepClean) { @('cache', 'clean') } else { @('cache', 'prune') }
    Invoke-ToolCache -Name $(if ($DeepClean) { 'uv cache (clean)' } else { 'uv cache (prune)' }) -ExeNames @('uv.exe') `
        -DirArgs @('cache', 'dir') -CleanArgs @(, $uvClean) -Note $(if ($DeepClean) { '' } else { 'prune keeps entries still in use' })
}

if (Test-Step 'CapCut') {
    # 10. CapCut old app versions
    Write-Step 'CapCut old app versions'
    $capRoot = Join-Path $env:LOCALAPPDATA 'CapCut\Apps'
    function Get-CapCutPlan {
        $plan = [pscustomobject]@{ Ok = $false; Reason = ''; Current = ''; Old = @() }
        if (-not (Test-Path -LiteralPath $capRoot)) { $plan.Reason = 'not installed'; return $plan }
        $xmlPath = Join-Path $capRoot 'ProductInfo.xml'
        if (-not (Test-Path -LiteralPath $xmlPath)) { $plan.Reason = 'skipped: ProductInfo.xml missing'; return $plan }
        try { [xml]$xml = Get-Content -LiteralPath $xmlPath -Raw -ErrorAction Stop; $text = $xml.OuterXml }
        catch { $plan.Reason = 'skipped: ProductInfo.xml unreadable'; return $plan }
        $verDirs = @(Get-ChildItem -LiteralPath $capRoot -Directory -Force -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^\d+(\.\d+){1,3}$' })
        if ($verDirs.Count -lt 2) { $plan.Reason = 'nothing to remove'; return $plan }
        $named = @($verDirs | Where-Object { $text -match ('(?<![\d.])' + [regex]::Escape($_.Name) + '(?![\d.])') })
        if ($named.Count -ne 1) { $plan.Reason = "skipped: ProductInfo.xml names $($named.Count) installed versions (expected 1)"; return $plan }
        $highest = $verDirs | Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
        if ($highest.Name -ne $named[0].Name) { $plan.Reason = 'skipped: current version is not the newest folder'; return $plan }
        $plan.Ok = $true
        $plan.Current = $named[0].Name
        $plan.Old = @($verDirs | Where-Object { $_.Name -ne $plan.Current })
        return $plan
    }
    $cap = Get-CapCutPlan
    if (-not $cap.Ok) { Add-Row 'CapCut old versions' 'default' $null $null $null $cap.Reason }
    else {
        [int64]$found = 0
        foreach ($o in $cap.Old) { $found += Get-PathBytes $o.FullName }
        $note = "keeps $($cap.Current); removes $($cap.Old.Count) old"
        if ($Apply) {
            if (Test-ProcessRunning @('CapCut*')) { Add-Row 'CapCut old versions' 'default' $found 0 $null 'skipped: CapCut is running' }
            else {
                [int64]$freed = 0
                foreach ($o in $cap.Old) { $freed += Remove-DirectoryTree $o.FullName 'CapCut' }
                Add-Row 'CapCut old versions' 'default' $found $freed $null $note
            }
        } else { Add-Row 'CapCut old versions' 'default' $found $null $null $note }
    }
}

if (Test-Step 'Downloads') {
    # Opt-in: Downloads -> Recycle Bin (the Recycle Bin step at the end keeps items moved there during this run)
    Write-Step 'Downloads'
    $DownloadList = @()
    try { $dlPath = (New-Object -ComObject Shell.Application).Namespace('shell:Downloads').Self.Path } catch { $dlPath = $null }
    if (-not $dlPath) { $dlPath = Join-Path $env:USERPROFILE 'Downloads' }
    $dlFiles = Get-FileList -Path $dlPath -OlderThanDays $OlderThanDays
    $dlCloudNote = if ($script:ReparseSkipped -gt 0) { "; $($script:ReparseSkipped) cloud/link items skipped" } else { '' }
    $found = Get-Bytes $dlFiles
    $DownloadList = @($dlFiles | Sort-Object Length -Descending)
    if ($Apply -and $Downloads) {
        [int64]$moved = 0; $skipped = 0
        foreach ($f in $dlFiles) {
            try {
                $rc = Send-ToRecycleBin $f.FullName
                if ($rc -eq 0 -and -not (Test-Path -LiteralPath $f.FullName)) {
                    $moved += $f.Length; Write-Log "RECYCLE [Downloads] $($f.FullName)"
                } else { $skipped++; Write-Log ("SKIP [Downloads] {0} : shell error 0x{1:X}" -f $f.FullName, $rc) }
            } catch { $skipped++; Write-Log "SKIP [Downloads] $($f.FullName) : $($_.Exception.Message)" }
        }
        # Moving to the Recycle Bin frees nothing yet, so Freed stays empty and the row is left out of the total.
        Add-Row "Downloads (>$OlderThanDays days)" 'opt-in' $found $null $skipped ("moved {0} GB to Recycle Bin (recoverable){1}" -f (Format-GB $moved), $dlCloudNote) -NoTotal
    } else {
        Add-Row "Downloads (>$OlderThanDays days)" $(if ($Downloads) { 'opt-in' } else { 'opt-in (off)' }) $found $null $null ('-Downloads' + $dlCloudNote) -NoTotal
    }
}

if (Test-Step 'ShaderCache') {
    # Opt-in: shader caches
    Invoke-FileCategory -Name 'GPU shader caches' -Mode $(if ($ShaderCache) { 'opt-in' } else { 'opt-in (off)' }) -Enabled $ShaderCache.IsPresent `
        -Paths @((Join-Path $env:LOCALAPPDATA 'NVIDIA\DXCache'), (Join-Path $env:LOCALAPPDATA 'NVIDIA\GLCache'), (Join-Path $env:LOCALAPPDATA 'D3DSCache'),
                 (Join-Path $env:LOCALAPPDATA 'AMD\DxCache'), (Join-Path $env:LOCALAPPDATA 'AMD\DxcCache'),
                 (Join-Path $env:LOCALAPPDATA 'AMD\VkCache'), (Join-Path $env:LOCALAPPDATA 'AMD\GLCache'),
                 (Join-Path $env:LOCALAPPDATA 'Intel\ShaderCache'), (Join-Path $env:USERPROFILE 'AppData\LocalLow\Intel\ShaderCache')) `
        -Note '-ShaderCache'
}

if (Test-Step 'PreviousWindows') {
    # Opt-in: previous Windows installations (through Disk Cleanup)
    Write-Step 'Previous Windows installations'
    $prevPaths = @('Windows.old', '$Windows.~BT', '$Windows.~WS') | ForEach-Object { Join-Path "$SysDrive\" $_ }
    $prevMode = if ($RemovePreviousWindows) { 'opt-in' } else { 'opt-in (off)' }
    $existing = @($prevPaths | Where-Object { Test-Path -LiteralPath $_ })
    if ($existing.Count -eq 0) { Add-Row 'Previous Windows install' $prevMode 0 $(if ($Apply) { 0 } else { $null }) $null 'none present' }
    elseif (-not $IsAdmin) { Add-Row 'Previous Windows install' $prevMode $null $null $null $AdminNote }
    else {
        $found = Get-PathBytes $existing
        if ($Apply -and $RemovePreviousWindows) {
            $vc = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches'
            $handlers = @('Previous Installations', 'Temporary Setup Files')
            foreach ($h in $handlers) { if (Test-Path "$vc\$h") { New-ItemProperty -Path "$vc\$h" -Name 'StateFlags0042' -Value 2 -PropertyType DWord -Force | Out-Null } }
            Write-Log 'RUN  cleanmgr.exe /sagerun:42'
            Start-Process -FilePath 'cleanmgr.exe' -ArgumentList '/sagerun:42' -Wait
            foreach ($h in $handlers) { Remove-ItemProperty -Path "$vc\$h" -Name 'StateFlags0042' -ErrorAction SilentlyContinue }
            $left = @($prevPaths | Where-Object { Test-Path -LiteralPath $_ })
            $after = if ($left.Count) { Get-PathBytes $left } else { 0 }
            Add-Row 'Previous Windows install' $prevMode $found ($found - $after) $null $(if ($left.Count) { "still present: $($left -join ', ')" } else { '' })
        } else { Add-Row 'Previous Windows install' $prevMode $found $null $null '-RemovePreviousWindows' }
    }
}

if (Test-Step 'Wsl') {
    # Opt-in: WSL virtual disk compaction
    Write-Step 'WSL virtual disks'
    function Get-WslDisks {
        $list = @()
        $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss'
        if (-not (Test-Path $key)) { return $list }
        foreach ($k in Get-ChildItem $key -ErrorAction SilentlyContinue) {
            $p = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue
            if (-not $p -or -not ($p.PSObject.Properties.Name -contains 'BasePath') -or -not $p.BasePath) { continue }
            $vhdName = if ($p.PSObject.Properties.Name -contains 'VhdFileName' -and $p.VhdFileName) { $p.VhdFileName } else { 'ext4.vhdx' }
            $base = ([string]$p.BasePath) -replace '^\\\\\?\\', ''
            $vhd = Join-Path $base $vhdName
            $name = if ($p.PSObject.Properties.Name -contains 'DistributionName') { $p.DistributionName } else { $k.PSChildName }
            if (Test-Path -LiteralPath $vhd) { $list += [pscustomobject]@{ Name = $name; Path = $vhd } }
        }
        return $list
    }
    $wslDisks = @(Get-WslDisks)
    [int64]$wslSize = 0
    foreach ($w in $wslDisks) { $wslSize += (Get-Item -LiteralPath $w.Path -Force).Length }
    $wslMode = if ($CompactWsl) { 'opt-in' } else { 'opt-in (off)' }
    if ($wslDisks.Count -eq 0) { Add-Row 'WSL disk compaction' $wslMode $null $null $null 'no WSL disks found' }
    elseif (-not ($Apply -and $CompactWsl)) {
        Add-Row 'WSL disk compaction' $wslMode $wslSize $null $null "$($wslDisks.Count) disks; found = file size, not reclaimable; -CompactWsl" -NoTotal
    }
    elseif (-not $IsAdmin) { Add-Row 'WSL disk compaction' $wslMode $wslSize $null $null $AdminNote -NoTotal }
    elseif (Test-ProcessRunning @('Rancher Desktop', 'Docker Desktop')) { Add-Row 'WSL disk compaction' $wslMode $wslSize 0 $null 'skipped: quit Rancher Desktop / Docker Desktop first' -NoTotal }
    else {
        Write-Host ''
        Write-Host 'WSL compaction will run "wsl --shutdown": every WSL distro and Rancher Desktop container stops.' -ForegroundColor Yellow
        foreach ($w in $wslDisks) { Write-Host ("    {0}  ({1} GB)  {2}" -f $w.Name, (Format-GB (Get-Item -LiteralPath $w.Path -Force).Length), $w.Path) }
        $answer = Read-Host 'Type YES to continue'
        if ($answer -cne 'YES') { Add-Row 'WSL disk compaction' $wslMode $wslSize 0 $null 'cancelled by user' -NoTotal }
        else {
            Invoke-External 'wsl.exe' @('--shutdown') 'WSL' | Out-Null
            Start-Sleep -Seconds 8
            [int64]$freed = 0; $failed = 0
            foreach ($w in $wslDisks) {
                $c = Invoke-WslCompact $w
                if (-not $c.Ok) { $failed++ }
                $freed += $c.Freed
            }
            Add-Row 'WSL disk compaction' $wslMode $wslSize $freed $failed $(if ($failed) { "$failed disk(s) failed (detached), see log" } else { "$($wslDisks.Count) disks compacted" }) -NoTotal
        }
    }
}

if (Test-Step 'Dism') {
    # 11. Component store (DISM) - near the end, it is the slowest
    Write-Step 'Component store (DISM analysis, can take several minutes)'
    if (-not $IsAdmin) { Add-Row 'Component store (DISM)' 'default' $null $null $null $AdminNote }
    else {
        $a = Invoke-External 'dism.exe' @('/Online', '/English', '/Cleanup-Image', '/AnalyzeComponentStore') 'DISM'
        $info = @{}
        foreach ($l in $a.Output) { if ($l -match '^\s*(.+?)\s*:\s*(.+?)\s*$') { $info[$Matches[1]] = $Matches[2] } }
        $rec = $info['Component Store Cleanup Recommended']
        $pkgs = $info['Number of Reclaimable Packages']
        $bak = $info['Backups and Disabled Features']
        $summary = "recommended: $rec; reclaimable packages: $pkgs; backups: $bak"
        if ($a.ExitCode -ne 0 -or -not $rec) { Add-Row 'Component store (DISM)' 'default' $null $null $null 'analysis failed, see log' }
        elseif ($Apply -and $rec -eq 'Yes') {
            Write-Host '  DISM cleanup is running; this can take 10-30 minutes...' -ForegroundColor Yellow
            $freeA = Get-SystemFree
            $c = Invoke-External 'dism.exe' @('/Online', '/English', '/Cleanup-Image', '/StartComponentCleanup') 'DISM'
            $delta = [math]::Max([int64]0, [int64]((Get-SystemFree) - $freeA))
            Add-Row 'Component store (DISM)' 'default' $null $delta $null $(if ($c.ExitCode -ne 0) { "DISM exit code $($c.ExitCode), see log" } else { "freed is approximate ($SysDrive free-space change); $summary" })
        } else {
            Add-Row 'Component store (DISM)' 'default' $null $(if ($Apply) { 0 } else { $null }) $null $summary
        }
    }
}

if (Test-Step 'RecycleBin') {
    # 12. Recycle Bin (all fixed drives, current user) - after every step that sends files to it.
    # Items deleted after this script started (e.g. by -Downloads) are always kept until the next run.
    Write-Step 'Recycle Bin'
    $fixed = @([System.IO.DriveInfo]::GetDrives() | Where-Object { $_.DriveType -eq 'Fixed' -and $_.IsReady })
    $binCutoff = if ($RecycleOlderThanDays -gt 0) { (Get-Date).AddDays(-$RecycleOlderThanDays) } else { $ScriptStart }
    $binName = if ($RecycleOlderThanDays -gt 0) { "Recycle Bin (>$RecycleOlderThanDays days)" } else { 'Recycle Bin (all drives)' }
    $binItems = Get-RecycleBinItems $fixed $CurrentSid $binCutoff
    [int64]$found = 0
    foreach ($it in $binItems) { $found += $it.Bytes }
    $binNote = "$($binItems.Count) items; items moved there by this run are kept"
    if ($Apply) {
        [int64]$freed = 0; $skipped = 0
        foreach ($it in $binItems) {
            try {
                if (Test-Path -LiteralPath $it.Data) { Remove-TreeSafe $it.Data }
                [IO.File]::Delete($it.Info)
                $freed += $it.Bytes
                Write-Log "DEL  [Recycle Bin] $($it.Data) (deleted $($it.Deleted.ToString('yyyy-MM-dd HH:mm')))"
            } catch {
                $skipped++
                Write-Log "SKIP [Recycle Bin] $($it.Data) : $($_.Exception.Message)"
            }
        }
        Add-Row $binName 'default' $found $freed $skipped $binNote
    } else { Add-Row $binName 'default' $found $null $null $binNote }
}

# ---------------------------------------------------------------------------
# Report-only items (never deleted)
# ---------------------------------------------------------------------------
if (Test-Step 'Report') {
    Write-Step 'Report-only items'
    $chrome = Join-Path $env:LOCALAPPDATA 'Google\Chrome\User Data'
    $spotify = @(Get-ChildItem -LiteralPath (Join-Path $env:LOCALAPPDATA 'Packages') -Directory -Filter 'SpotifyAB.SpotifyMusic_*' -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'LocalCache' })
    $reportItems = @(
        @{ N = 'Claude-Data (desktop app VM)';  P = @((Join-Path $env:LOCALAPPDATA 'Claude-Data'));                         H = 'Claude > Settings > This computer > System > Storage' },
        @{ N = 'Chrome on-device AI model';     P = @((Join-Path $chrome 'OptGuideOnDeviceModel'));                          H = "Chrome's on-device AI setting" },
        @{ N = 'Chrome site storage';           P = @((Join-Path $chrome 'Default\Service Worker'), (Join-Path $chrome 'Default\File System')); H = 'Chrome > Settings > Privacy > Site settings' },
        @{ N = 'Spotify cache';                 P = $spotify;                                                                H = 'Spotify > Settings > Storage' },
        @{ N = 'Playwright browsers';           P = @((Join-Path $env:LOCALAPPDATA 'ms-playwright'));                        H = 'npx playwright uninstall' },
        @{ N = 'Puppeteer browsers';            P = @((Join-Path $HOME '.cache\puppeteer'));                                 H = 'remove unused versions by hand' },
        @{ N = 'Codex runtimes';                P = @((Join-Path $HOME '.cache\codex-runtimes'));                            H = 'managed by Codex' },
        @{ N = 'Gradle';                        P = @((Join-Path $HOME '.gradle'));                                          H = 'by hand when retiring projects' },
        @{ N = 'Cargo home (all)';              P = @($cargoHome);                                                           H = 'registry src cleaned above; rest by hand' },
        @{ N = 'rustup toolchains';             P = @((Join-Path $HOME '.rustup'));                                          H = 'rustup toolchain list / uninstall' },
        @{ N = 'Hugging Face cache';            P = @((Join-Path $HOME '.cache\huggingface'));                               H = 'hf cache scan / delete' },
        @{ N = 'Ollama models';                 P = @((Join-Path $HOME '.ollama\models'));                                   H = 'ollama rm <model>' },
        @{ N = 'LM Studio models';              P = @((Join-Path $HOME '.lmstudio'), (Join-Path $HOME '.cache\lm-studio'));  H = 'LM Studio > My Models' }
    )
    foreach ($it in $reportItems) {
        $present = @($it.P | Where-Object { $_ -and (Test-Path -LiteralPath $_) })
        if ($present.Count -eq 0) { continue }
        Add-Row $it.N 'report' (Get-PathBytes $present) $null $null $it.H
    }

    # Docker build cache: lives inside the WSL disk, so pruning frees nothing on Windows until -CompactWsl.
    # Shown only when the Docker engine is running.
    function ConvertFrom-DockerSize([string]$Text) {
        if ($Text -notmatch '^\s*([\d.]+)\s*([kKMGT]?B)') { return $null }
        $mult = @{ 'B' = 1; 'kB' = 1e3; 'MB' = 1e6; 'GB' = 1e9; 'TB' = 1e12 }[$Matches[2]]   # keys match case-insensitively
        return [int64]([double]::Parse($Matches[1], $Inv) * $mult)
    }
    $dockerExe = Find-Tool @('docker.exe')
    if ($dockerExe) {
        $r = Invoke-External $dockerExe @('system', 'df', '--format', '{{.Type}}|{{.Reclaimable}}') 'Docker'
        $line = @($r.Output | Where-Object { $_ -like 'Build Cache|*' }) | Select-Object -First 1
        if ($r.ExitCode -eq 0 -and $line) {
            Add-Row 'Docker build cache' 'report' (ConvertFrom-DockerSize ($line -split '\|', 2)[1]) $null $null 'docker builder prune, then -CompactWsl'
        }
    }
}

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
$FreeAfter = Get-DriveFree
$tot = Get-Totals $Rows
$Rows.Add([pscustomobject]@{
    Category = 'TOTAL'; Mode = ''
    FoundGB  = Format-GB $tot.Found
    FreedGB  = $(if ($Apply) { Format-GB $tot.Freed } else { '-' })
    Skipped  = ''
    Note     = 'Found is an upper bound; excludes report-only, opt-ins that are off, Downloads and WSL file sizes'
})
Write-Log ("ROW  TOTAL | found {0} | freed {1}" -f (Format-GB $tot.Found), $(if ($Apply) { Format-GB $tot.Freed } else { '-' }))
Write-Host ''
if ($NotRun.Count -gt 0) {
    $how = if ($OnlySteps.Count -gt 0) { "-Only $($OnlySteps -join ',')" } else { '-Skip' }
    Write-Host ("Skipped ({0}): {1}" -f $how, ($NotRun -join ', ')) -ForegroundColor DarkGray
}
$Rows | Format-Table -AutoSize -Wrap Category, Mode, FoundGB, FreedGB, Skipped, Note | Out-String -Width 220 | Write-Host

if ($Downloads -and -not $Apply -and $DownloadList.Count -gt 0) {
    Write-Host ("Downloads older than {0} days ({1} files, {2} GB):" -f $OlderThanDays, $DownloadList.Count, (Format-GB (Get-Bytes $DownloadList)))
    foreach ($f in $DownloadList) { Write-Host ("  {0,8} MB  {1:yyyy-MM-dd}  {2}" -f ([double]$f.Length / 1MB).ToString('0.0', $Inv), (Get-FileAge $f), $f.FullName) }
    Write-Host ''
}

$freeParts = foreach ($drv in $FreeAfter.Keys) {
    if (-not $FreeBefore.Contains($drv)) { continue }   # drive connected during the run
    $chg = [int64]$FreeAfter[$drv] - [int64]$FreeBefore[$drv]
    '{0} {1} -> {2} ({3}{4})' -f $drv, (Format-GB $FreeBefore[$drv]), (Format-GB $FreeAfter[$drv]), $(if ([math]::Round($chg / 1GB, 2) -gt 0) { '+' } else { '' }), (Format-GB $chg)
}
$freeLine = 'Free space (GB):  ' + (@($freeParts) -join '   ')
Write-Host $freeLine
if (-not $Apply) { Write-Host 'Dry run: nothing was deleted. Re-run with -Apply to clean.' -ForegroundColor Cyan }
Write-Host "Log: $LogPath"
Write-Log "END $freeLine"
$script:Log.Close()
try { $script:Mutex.ReleaseMutex() } catch { }   # release before waiting for Enter

if ($ElevatedChild) { Read-Host 'Press Enter to close' | Out-Null }
