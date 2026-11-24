param(
    [string]$ExePath = "$PSScriptRoot\target\release\ui-mock.exe",
    [string]$OutDir = "C:\Users\user\source\evidence\rtt\ui-plan",
    [string]$MeasureScript = "C:\Users\user\source\RTT\.worktrees\w5\scripts\measure.ps1"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class MockCap {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
    public static IntPtr FindMainWindow(uint pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            uint winPid = 0; GetWindowThreadProcessId(hWnd, out winPid);
            if (winPid == pid && IsWindowVisible(hWnd)) {
                RECT r;
                if (GetWindowRect(hWnd, out r) && (r.Right - r.Left) > 100 && (r.Bottom - r.Top) > 100) {
                    found = hWnd; return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@
[MockCap]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Capture-Mock {
    param(
        [string]$Variant,
        [string]$Scene,
        [int]$Width,
        [int]$Height,
        [string]$FileName
    )
    $outPath = Join-Path $OutDir $FileName
    $p = Start-Process -FilePath $ExePath -ArgumentList @(
        "--variant", $Variant,
        "--scene", $Scene,
        "--width", "$Width",
        "--height", "$Height",
        "--rows", "24",
        "--exit-after-ms", "2400"
    ) -PassThru
    try {
        $hwnd = [IntPtr]::Zero
        for ($i = 0; $i -lt 60; $i++) {
            $hwnd = [MockCap]::FindMainWindow([uint32]$p.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        if ($hwnd -eq [IntPtr]::Zero) {
            throw "Window not found for $FileName"
        }
        Start-Sleep -Milliseconds 550
        $rect = New-Object MockCap+RECT
        [void][MockCap]::GetWindowRect($hwnd, [ref]$rect)
        $rw = $rect.Right - $rect.Left
        $rh = $rect.Bottom - $rect.Top
        $bmp = New-Object System.Drawing.Bitmap($rw, $rh)
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $gfx.GetHdc()
        try {
            $ok = [MockCap]::PrintWindow($hwnd, $hdc, 2)
            if (-not $ok) { [void][MockCap]::PrintWindow($hwnd, $hdc, 0) }
        } finally {
            $gfx.ReleaseHdc($hdc)
            $gfx.Dispose()
        }
        $bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
        Write-Output ("CAPTURED {0} ({1}x{2})" -f $outPath, $rw, $rh)
        $p.WaitForExit(5000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
    }
}

function Measure-Variant {
    param(
        [string]$Variant,
        [string]$Label,
        [int]$Rows = 300,
        [int]$DurationSec = 15
    )
    $csv = Join-Path $OutDir ("measure-{0}.csv" -f $Label)
    $p = Start-Process -FilePath $ExePath -ArgumentList @(
        "--variant", $Variant,
        "--scene", "done",
        "--width", "520",
        "--height", "620",
        "--rows", "$Rows",
        "--exit-after-ms", "$(($DurationSec + 4) * 1000)"
    ) -PassThru
    try {
        for ($i = 0; $i -lt 60; $i++) {
            if ([MockCap]::FindMainWindow([uint32]$p.Id) -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        Start-Sleep -Seconds 2
        Write-Output "=== MEASURE $Label (variant=$Variant, rows=$Rows) ==="
        & $MeasureScript -TargetPid $p.Id -DurationSeconds $DurationSec -IntervalSeconds 1 -OutCsv $csv
        $p.WaitForExit(8000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
    }
}

# Capture all mockups
Capture-Mock -Variant "a" -Scene "done"      -Width 520 -Height 620 -FileName "mock-a-done.png"
Capture-Mock -Variant "a" -Scene "idle"      -Width 520 -Height 620 -FileName "mock-a-idle.png"
Capture-Mock -Variant "a" -Scene "streaming" -Width 520 -Height 620 -FileName "mock-a-streaming.png"
Capture-Mock -Variant "a" -Scene "alert"     -Width 520 -Height 620 -FileName "mock-a-alert.png"
Capture-Mock -Variant "a" -Scene "done"      -Width 360 -Height 300 -FileName "mock-a-minsize.png"
Capture-Mock -Variant "b" -Scene "done"      -Width 520 -Height 620 -FileName "mock-b-hud.png"
Capture-Mock -Variant "c" -Scene "done"      -Width 520 -Height 620 -FileName "mock-c-warm.png"

# Measure Working Set & CPU with scripts\measure.ps1 (300 rows loaded, matching G-UI baseline)
Measure-Variant -Variant "a" -Label "dir-a-studio-cue" -Rows 300 -DurationSec 15
Measure-Variant -Variant "b" -Label "dir-b-compact-hud" -Rows 300 -DurationSec 15
Measure-Variant -Variant "c" -Label "dir-c-warm-reader" -Rows 300 -DurationSec 15
