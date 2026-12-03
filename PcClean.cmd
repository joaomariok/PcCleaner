@echo off
rem PcClean launcher: runs PcClean.ps1 without changing your execution policy.
rem Usage: PcClean.cmd [-Apply] [-Downloads] [-OlderThanDays 90] [-ShaderCache] [-RemovePreviousWindows] [-CompactWsl] [-DeepClean] [-RecycleOlderThanDays 0] [-NoElevate] [-Skip Dism,Wsl] or [-Only Npm,Cargo]
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0PcClean.ps1" %*
