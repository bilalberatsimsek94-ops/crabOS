#Requires -Version 5.1
<#
.SYNOPSIS
    Build and run the crabOS x86_64 kernel under QEMU (Windows / PowerShell).

.DESCRIPTION
    Modes:
      (no args) or -Test ....... build + headless CI run. Kernel boots with cmdline "ci",
                                 runs self-tests, exits via isa-debug-exit (port 0x500).
                                 PASS = QEMU exit code 33  OR  'TUM TESTLER GECTI'
                                 found in qemu_ser.txt.
      -Run or -Interactive ..... build + interactive QEMU: VGA window + PS/2 keyboard,
                                 serial mirrored to this terminal (-serial mon:stdio).
      -BuildOnly ............... cargo build --release, then stop.

    Exit codes (this script):   0 = build OK / CI PASS, 1 = failure, 2 = TIMEOUT.
    QEMU exit codes (kernel):   33 = all tests passed ((0x10<<1)|1), 35 = test failure.

.NOTES
    Execution policy, if script execution is blocked:
        powershell -ExecutionPolicy Bypass -File .\run.ps1 -Test
    or for the current session only:
        Set-ExecutionPolicy -Scope Process Bypass

    QEMU is NOT on PATH; -Qemu overrides the hard-coded default location.
    Never add -no-shutdown: it swallows isa-debug-exit and CI hangs until timeout.
#>
[CmdletBinding()]
param(
    [switch]$Test,
    [switch]$Run,
    [switch]$Interactive,
    [switch]$BuildOnly,
    # Default QEMU binary location (not on PATH). Override with -Qemu.
    [string]$Qemu = 'E:\armOS-build\qemu\qemu-system-x86_64w.exe',
    # Interactive mode only. 'auto' = do not pass -display at all (QEMU picks its
    # best available backend, e.g. sdl/windows). Examples: -Display sdl, -Display windows.
    [string]$Display = 'auto',
    # -Test mode watchdog in seconds.
    [int]$TimeoutSec = 90
)

$ErrorActionPreference = 'Continue'
# PS 7.2+ would turn cargo's stderr progress into a NativeCommandError under EAP=Stop.
# Success is decided ONLY via $LASTEXITCODE / exit codes, never by grepping "error".
$PSNativeCommandUseErrorActionPreference = $false

$root = if ($PSScriptRoot) { $PSScriptRoot } else { (Get-Location).Path }
# ELF binary for x86_64-unknown-none -> NO .exe suffix, even on a Windows host.
$kernel = Join-Path $root 'target\x86_64-unknown-none\release\crabos'
$serLog = Join-Path $root 'qemu_ser.txt'
$successPattern = 'TUM TESTLER GECTI'   # src/shell.rs autotest_task final banner
$passExitCode   = 33                    # isa-debug-exit: (0x10 << 1) | 1

function Write-SerialTail([int]$lines) {
    Write-Host ''
    if (Test-Path $serLog) {
        Write-Host "--- last $lines line(s) of $serLog ---" -ForegroundColor DarkGray
        Get-Content $serLog -Tail $lines | ForEach-Object { Write-Host $_ }
        Write-Host '--- end of serial tail ---' -ForegroundColor DarkGray
    }
    else {
        Write-Host "(no serial log at $serLog)" -ForegroundColor DarkGray
    }
}

function Invoke-Build {
    Write-Host '==> cargo build --release' -ForegroundColor Cyan
    cargo build --release
    if ($LASTEXITCODE -ne 0) {
        Write-Host "BUILD FAILED (cargo exit code $LASTEXITCODE)" -ForegroundColor Red
        exit 1
    }
    Write-Host "build OK -> $kernel" -ForegroundColor Green
}

function Start-Qemu([string]$arguments, [bool]$hidden) {
    # ProcessStartInfo + UseShellExecute=false: `& exe` returns immediately for the
    # GUI-subsystem *w.exe build and Start-Process -PassThru .ExitCode is sometimes
    # empty; direct Process control gives a reliable handle + ExitCode + WaitForExit(ms).
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Qemu
    $psi.Arguments = $arguments
    $psi.WorkingDirectory = $root
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $hidden
    return [System.Diagnostics.Process]::Start($psi)
}

function Invoke-Test {
    if (-not (Test-Path $kernel)) {
        Write-Host "kernel image not found: $kernel" -ForegroundColor Red
        exit 1
    }
    Remove-Item $serLog -Force -ErrorAction SilentlyContinue

    # Known-good CI invocation. -cpu max is REQUIRED (kernel may use SSE/POPCNT...).
    # NOTE: parentheses REQUIRED: -f binds tighter than + in PowerShell.
    $qargs = ('-kernel "{0}" -append ci -m 256 -display none -serial "file:{1}" ' +
              '-device isa-debug-exit,iobase=0x500,iosize=0x04 -no-reboot -cpu max') -f $kernel, $serLog

    Write-Host ''
    Write-Host "==> CI run (timeout ${TimeoutSec}s)" -ForegroundColor Cyan
    Write-Host "    `"$Qemu`" $qargs" -ForegroundColor DarkGray
    $proc = Start-Qemu $qargs $true

    $exited = $proc.WaitForExit($TimeoutSec * 1000)
    $code = $null
    if ($exited) {
        # Quirk: ExitCode can still come back empty/$null for the GUI-subsystem exe;
        # in that case the serial-log success string below is the tie-breaker.
        try { $code = $proc.ExitCode } catch { $code = $null }
    }
    else {
        try { $proc.Kill() } catch { }
        try { $null = $proc.WaitForExit(5000) } catch { }
    }

    $logHit = $false
    if (Test-Path $serLog) {
        $logHit = [bool](Select-String -Path $serLog -Pattern $successPattern -SimpleMatch -Quiet)
    }

    Write-Host ''
    if (-not $exited) {
        Write-Host "RESULT: TIMEOUT - QEMU still alive after ${TimeoutSec}s, killed it" -ForegroundColor Red
        Write-SerialTail 30
        exit 2
    }
    if ($code -eq $passExitCode) {
        Write-Host "RESULT: PASS (QEMU exit code $code = isa-debug-exit success)" -ForegroundColor Green
        Write-SerialTail 30
        exit 0
    }
    if ($logHit) {
        $cs = if ($null -eq $code) { 'unavailable' } else { $code }
        Write-Host "RESULT: PASS (serial log contains '$successPattern'; QEMU exit code was $cs)" -ForegroundColor Green
        Write-SerialTail 30
        exit 0
    }
    $cs = if ($null -eq $code) { '?' } else { $code }
    Write-Host "RESULT: FAIL (QEMU exit $cs, '$successPattern' not in serial log)" -ForegroundColor Red
    Write-SerialTail 30
    exit 1
}

function Invoke-Interactive {
    if (-not (Test-Path $kernel)) {
        Write-Host "kernel image not found: $kernel" -ForegroundColor Red
        exit 1
    }
    $qargs = ('-kernel "{0}" -m 256 -serial mon:stdio ' +
              '-device isa-debug-exit,iobase=0x500,iosize=0x04 -no-reboot -cpu max') -f $kernel
    if ($Display -and $Display -ne 'auto') { $qargs += " -display $Display" }

    Write-Host ''
    Write-Host '==> Interactive run (Ctrl-C here does NOT reliably stop QEMU; close its' -ForegroundColor Cyan
    Write-Host "    window or: Stop-Process -Name 'qemu-system-x86_64w' -Force)" -ForegroundColor Cyan
    Write-Host "    `"$Qemu`" $qargs" -ForegroundColor DarkGray
    Write-Host "    Kernel I/O (shell, keyboard) is in the QEMU VGA window; this terminal" -ForegroundColor DarkGray
    Write-Host "    mirrors the serial console (Ctrl-A x quits QEMU). Try 'help' at the prompt." -ForegroundColor DarkGray

    $proc = Start-Qemu $qargs $false
    $proc.WaitForExit()
    $code = try { $proc.ExitCode } catch { 0 }
    Write-Host "QEMU exited with code $code" -ForegroundColor Cyan
    exit $code
}

# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------
Invoke-Build
if ($BuildOnly) { exit 0 }

if (-not (Test-Path $Qemu)) {
    Write-Host "QEMU not found: '$Qemu'" -ForegroundColor Red
    Write-Host 'Pass the path explicitly, e.g.:  .\run.ps1 -Test -Qemu "D:\qemu\qemu-system-x86_64w.exe"' -ForegroundColor Red
    exit 1
}

if ($Run -or $Interactive) { Invoke-Interactive } else { Invoke-Test }
