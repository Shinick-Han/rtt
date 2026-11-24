param(
    [string]$ExePath = "$PSScriptRoot\target\release\g-ui.exe",
    [string]$ScreenshotPath = "C:\Users\user\source\evidence\rtt\g-ui.png"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;

public static class Win32Capture {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [DllImport("user32.dll")]
    public static extern bool SetProcessDpiAwarenessContext(IntPtr value);

    public static void EnableDpiAwareness() {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
        SetProcessDpiAwarenessContext(new IntPtr(-4));
    }

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    public static IntPtr FindMainWindow(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            uint winPid = 0;
            GetWindowThreadProcessId(hWnd, out winPid);
            if (winPid == pid && IsWindowVisible(hWnd)) {
                RECT r;
                if (GetWindowRect(hWnd, out r) && (r.Right - r.Left) > 100 && (r.Bottom - r.Top) > 100) {
                    found = hWnd;
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@

function Capture-ProcessWindow {
    param([int]$ProcessId, [string]$OutPath)
    $hwnd = [Win32Capture]::FindMainWindow([uint32]$ProcessId)
    if ($hwnd -eq [IntPtr]::Zero) {
        throw "Could not find visible window for PID $ProcessId"
    }
    $rect = New-Object Win32Capture+RECT
    [void][Win32Capture]::GetWindowRect($hwnd, [ref]$rect)
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    $dir = Split-Path -Parent $OutPath
    if (-not (Test-Path $dir)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $gfx.GetHdc()
    try {
        # PW_RENDERFULLCONTENT = 2
        $ok = [Win32Capture]::PrintWindow($hwnd, $hdc, 2)
        if (-not $ok) {
            [void][Win32Capture]::PrintWindow($hwnd, $hdc, 0)
        }
    } finally {
        $gfx.ReleaseHdc($hdc)
        $gfx.Dispose()
    }
    $bmp.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    return "${w}x${h}"
}

function Sample-Process {
    param([int]$ProcessId)
    $p = Get-Process -Id $ProcessId -ErrorAction Stop
    $p.Refresh()
    [PSCustomObject]@{
        TimestampUtc   = [DateTime]::UtcNow
        WorkingSetMB   = [Math]::Round($p.WorkingSet64 / 1MB, 2)
        PrivateBytesMB = [Math]::Round($p.PrivateMemorySize64 / 1MB, 2)
        PeakWsMB       = [Math]::Round($p.PeakWorkingSet64 / 1MB, 2)
        CpuSec         = $p.TotalProcessorTime.TotalSeconds
    }
}

function Measure-CpuInterval {
    param([int]$ProcessId, [int]$DurationSec)
    $s0 = Sample-Process -ProcessId $ProcessId
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $DurationSec
    $sw.Stop()
    $s1 = Sample-Process -ProcessId $ProcessId
    $wallSec = $sw.Elapsed.TotalSeconds
    $dCpu = $s1.CpuSec - $s0.CpuSec
    $corePct = if ($wallSec -gt 0) { [Math]::Round(($dCpu / $wallSec) * 100.0, 3) } else { 0.0 }
    $sysPct = [Math]::Round($corePct / [Environment]::ProcessorCount, 3)
    [PSCustomObject]@{
        WallSec         = [Math]::Round($wallSec, 2)
        CpuDeltaSec     = [Math]::Round($dCpu, 4)
        SingleCorePct   = $corePct
        AllCoresPct     = $sysPct
        EndWorkingSetMB = $s1.WorkingSetMB
        EndPrivateMB    = $s1.PrivateBytesMB
    }
}

[Win32Capture]::EnableDpiAwareness()

$exeItem = Get-Item -LiteralPath $ExePath
Write-Output ("EXE_PATH={0}" -f $exeItem.FullName)
Write-Output ("EXE_BYTES={0} ({1} MiB)" -f $exeItem.Length, [Math]::Round($exeItem.Length / 1MB, 2))
Write-Output ("LOGICAL_CORES={0}" -f [Environment]::ProcessorCount)

# 1. Startup time (3 trials)
$startupResults = @()
for ($i = 1; $i -le 3; $i++) {
    $tmpLog = Join-Path $env:TEMP ("g-ui-startup-{0}-{1}.log" -f $PID, $i)
    if (Test-Path $tmpLog) { Remove-Item -Force $tmpLog }
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath $ExePath -ArgumentList @("--rows", "300", "--exit-after-ms", "800", "--log-file", $tmpLog) -PassThru
    $visibleMs = $null
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline -and -not $proc.HasExited) {
        if ($null -eq $visibleMs) {
            $hwnd = [Win32Capture]::FindMainWindow([uint32]$proc.Id)
            if ($hwnd -ne [IntPtr]::Zero) {
                $visibleMs = [Math]::Round($sw.Elapsed.TotalMilliseconds, 1)
            }
        }
        Start-Sleep -Milliseconds 10
    }
    $proc.WaitForExit(5000) | Out-Null
    $internalMs = ""
    if (Test-Path $tmpLog) {
        $lines = Get-Content -LiteralPath $tmpLog
        $match = $lines | Where-Object { $_ -like "startup_ready_ms=*" } | Select-Object -First 1
        if ($match) { $internalMs = $match.Split("=")[1] }
        Remove-Item -Force $tmpLog
    }
    $startupResults += [PSCustomObject]@{
        Trial = $i
        ExternalVisibleMs = $visibleMs
        InternalReadyMs = $internalMs
    }
    Write-Output ("STARTUP_TRIAL_{0}: external_visible_ms={1} internal_ready_ms={2}" -f $i, $visibleMs, $internalMs)
}

# 2. Full staged probe run
# Timeline:
#   0s .. 30s : 300 rows idle (measure idle CPU over 10s..30s, sample memory at 30s, capture screenshot at 30.5s)
#  31s .. 34s : scroll sweep bottom->top->bottom (sample memory at 35s)
#  36s .. 39s : auto-follow check (logged)
#  40s .. 54s : minimized (wait 2s settle, measure minimized CPU 42s..52s, restore at 54s)
#  56s        : grow to 2,000 rows (sample memory at 59s)
#  60s .. 74s : 20 Hz updates from background thread (measure CPU & memory over 61s..73s)
#  76s        : clean exit
$stageLog = Join-Path $env:TEMP ("g-ui-stage-{0}.log" -f $PID)
if (Test-Path $stageLog) { Remove-Item -Force $stageLog }

$stageArgs = @(
    "--rows", "300",
    "--scroll-sweep-at-ms", "31000",
    "--auto-follow-test-at-ms", "36000",
    "--minimize-at-ms", "40000",
    "--restore-at-ms", "54000",
    "--grow-to", "2000",
    "--grow-at-ms", "56000",
    "--update-hz", "20",
    "--update-start-ms", "60000",
    "--update-duration-ms", "14000",
    "--exit-after-ms", "76000",
    "--log-file", $stageLog
)

$proc = Start-Process -FilePath $ExePath -ArgumentList $stageArgs -PassThru
try {
    # Wait for window visible
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        if ([Win32Capture]::FindMainWindow([uint32]$proc.Id) -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 50
    }
    $tStart = [System.Diagnostics.Stopwatch]::StartNew()

    # Wait until t=10s, then measure 20s idle CPU (t=10s..30s)
    $wait1 = 10000 - [int]$tStart.ElapsedMilliseconds
    if ($wait1 -gt 0) { Start-Sleep -Milliseconds $wait1 }
    $idle = Measure-CpuInterval -ProcessId $proc.Id -DurationSec 20
    Write-Output ("STAGE_300_IDLE_30S: ws_mb={0} priv_mb={1} cpu_1core_pct={2} cpu_all_pct={3} wall_s={4} dcpu_s={5}" -f `
        $idle.EndWorkingSetMB, $idle.EndPrivateMB, $idle.SingleCorePct, $idle.AllCoresPct, $idle.WallSec, $idle.CpuDeltaSec)

    # Capture screenshot right after 30s idle (before scroll sweep)
    $shotDims = Capture-ProcessWindow -ProcessId $proc.Id -OutPath $ScreenshotPath
    Write-Output ("SCREENSHOT_SAVED={0} dims={1}" -f $ScreenshotPath, $shotDims)

    # Wait until t=35s (after scroll sweep completes ~33.5s)
    $wait2 = 35000 - [int]$tStart.ElapsedMilliseconds
    if ($wait2 -gt 0) { Start-Sleep -Milliseconds $wait2 }
    $afterScroll = Sample-Process -ProcessId $proc.Id
    Write-Output ("STAGE_300_AFTER_SCROLL: ws_mb={0} priv_mb={1} peak_ws_mb={2}" -f `
        $afterScroll.WorkingSetMB, $afterScroll.PrivateBytesMB, $afterScroll.PeakWsMB)

    # Wait until t=42s (2s after minimize at 40s), measure minimized CPU for 10s (42s..52s)
    $wait3 = 42000 - [int]$tStart.ElapsedMilliseconds
    if ($wait3 -gt 0) { Start-Sleep -Milliseconds $wait3 }
    $minCpu = Measure-CpuInterval -ProcessId $proc.Id -DurationSec 10
    Write-Output ("STAGE_MINIMIZED: ws_mb={0} priv_mb={1} cpu_1core_pct={2} cpu_all_pct={3} wall_s={4} dcpu_s={5}" -f `
        $minCpu.EndWorkingSetMB, $minCpu.EndPrivateMB, $minCpu.SingleCorePct, $minCpu.AllCoresPct, $minCpu.WallSec, $minCpu.CpuDeltaSec)

    # Wait until t=59s (3s after grow-to 2000 at 56s)
    $wait4 = 59000 - [int]$tStart.ElapsedMilliseconds
    if ($wait4 -gt 0) { Start-Sleep -Milliseconds $wait4 }
    $at2000 = Sample-Process -ProcessId $proc.Id
    Write-Output ("STAGE_2000_ROWS: ws_mb={0} priv_mb={1} peak_ws_mb={2}" -f `
        $at2000.WorkingSetMB, $at2000.PrivateBytesMB, $at2000.PeakWsMB)

    # Wait until t=61s (1s after 20Hz updates start at 60s), measure 12s (61s..73s)
    $wait5 = 61000 - [int]$tStart.ElapsedMilliseconds
    if ($wait5 -gt 0) { Start-Sleep -Milliseconds $wait5 }
    $upd20 = Measure-CpuInterval -ProcessId $proc.Id -DurationSec 12
    $afterUpd = Sample-Process -ProcessId $proc.Id
    Write-Output ("STAGE_2000_20HZ: ws_mb={0} priv_mb={1} peak_ws_mb={2} cpu_1core_pct={3} cpu_all_pct={4} wall_s={5} dcpu_s={6}" -f `
        $afterUpd.WorkingSetMB, $afterUpd.PrivateBytesMB, $afterUpd.PeakWsMB, $upd20.SingleCorePct, $upd20.AllCoresPct, $upd20.WallSec, $upd20.CpuDeltaSec)

    $proc.WaitForExit(10000) | Out-Null
} finally {
    if (-not $proc.HasExited) {
        $proc.Kill()
    }
}

Write-Output "--- PROBE LOG ---"
if (Test-Path $stageLog) {
    Get-Content -LiteralPath $stageLog
    Remove-Item -Force $stageLog
}
