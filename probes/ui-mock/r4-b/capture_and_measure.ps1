param(
    [string]$ExePath = "$PSScriptRoot\target\release\r4-b.exe",
    [string]$OutDir = "C:\Users\user\source\evidence\rtt\ui-plan\r4\slint",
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
public static class R4Cap {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hWnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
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
[R4Cap]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Capture-R4 {
    param(
        [string]$Theme,
        [string]$Scene,
        [int]$Width,
        [int]$Height,
        [int]$HoverIndex,
        [string]$FileName,
        [string]$LogFile = ""
    )
    $outPath = Join-Path $OutDir $FileName
    $argList = @(
        "--theme", $Theme,
        "--scene", $Scene,
        "--width", "$Width",
        "--height", "$Height",
        "--rows", "10",
        "--hover-index", "$HoverIndex",
        "--exit-after-ms", "2300"
    )
    if ($LogFile -ne "") { $argList += @("--log-file", $LogFile) }
    $p = Start-Process -FilePath $ExePath -ArgumentList $argList -PassThru
    try {
        $hwnd = [IntPtr]::Zero
        for ($i = 0; $i -lt 60; $i++) {
            $hwnd = [R4Cap]::FindMainWindow([uint32]$p.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        if ($hwnd -eq [IntPtr]::Zero) { throw "Window not found for $FileName" }
        Start-Sleep -Milliseconds 550
        $rect = New-Object R4Cap+RECT
        [void][R4Cap]::GetWindowRect($hwnd, [ref]$rect)
        $rw = $rect.Right - $rect.Left
        $rh = $rect.Bottom - $rect.Top
        $ext = New-Object R4Cap+RECT
        # DWMWA_EXTENDED_FRAME_BOUNDS = 9 (excludes invisible 7px Win11 resize/shadow margin)
        $hr = [R4Cap]::DwmGetWindowAttribute($hwnd, 9, [ref]$ext, [System.Runtime.InteropServices.Marshal]::SizeOf([type][R4Cap+RECT]))
        $bmp = New-Object System.Drawing.Bitmap($rw, $rh)
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $gfx.GetHdc()
        try {
            $ok = [R4Cap]::PrintWindow($hwnd, $hdc, 2)
            if (-not $ok) { [void][R4Cap]::PrintWindow($hwnd, $hdc, 0) }
        } finally {
            $gfx.ReleaseHdc($hdc)
            $gfx.Dispose()
        }
        if ($hr -eq 0 -and ($ext.Right - $ext.Left) -gt 100 -and ($ext.Bottom - $ext.Top) -gt 100) {
            $cx = [Math]::Max(0, $ext.Left - $rect.Left)
            $cy = [Math]::Max(0, $ext.Top - $rect.Top)
            $cw = [Math]::Min($rw - $cx, $ext.Right - $ext.Left)
            $ch = [Math]::Min($rh - $cy, $ext.Bottom - $ext.Top)
            $cropRect = New-Object System.Drawing.Rectangle($cx, $cy, $cw, $ch)
            $cropped = $bmp.Clone($cropRect, $bmp.PixelFormat)
            $cropped.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
            $cropped.Dispose()
            $bmp.Dispose()
            Write-Output ("CAPTURED {0} ({1}x{2} cropped from {3}x{4})" -f $outPath, $cw, $ch, $rw, $rh)
        } else {
            $bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
            $bmp.Dispose()
            Write-Output ("CAPTURED {0} ({1}x{2})" -f $outPath, $rw, $rh)
        }
        $p.WaitForExit(5000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
    }
}

function Build-2x2Sheet {
    param([string]$OutPath)
    $ltL = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-b-light-listen.png"))
    $ltR = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-b-light-replies.png"))
    $dkL = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-b-dark-listen.png"))
    $dkR = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-b-dark-replies.png"))
    try {
        $pad = 60
        $gap = 60
        $capH = 52
        $w = $ltL.Width
        $h = $ltL.Height
        $bandH = $pad + $h + $capH + 24
        $totalW = $pad * 2 + $w * 2 + $gap
        $totalH = $bandH * 2

        $canvas = New-Object System.Drawing.Bitmap($totalW, $totalH)
        $g = [System.Drawing.Graphics]::FromImage($canvas)
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::ClearTypeGridFit

        # Top band: light (#dfe2e6 matching ui-mock-r4.html)
        $bLightBand = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(223, 226, 230))
        $bDarkBand  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(12, 13, 15))
        $g.FillRectangle($bLightBand, 0, 0, $totalW, $bandH)
        $g.FillRectangle($bDarkBand, 0, $bandH, $totalW, $bandH)

        $fCap = New-Object System.Drawing.Font("Noto Sans KR", 13, [System.Drawing.FontStyle]::Regular)
        $bCapLight = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(105, 112, 122))
        $bCapDark  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(115, 121, 129))

        $g.DrawImage($ltL, $pad, $pad, $w, $h)
        $g.DrawString("Windows 밝은 테마 · 듣는 중 (Slint)", $fCap, $bCapLight, [float]$pad, [float]($pad + $h + 18))

        $x2 = $pad + $w + $gap
        $g.DrawImage($ltR, $x2, $pad, $w, $h)
        $g.DrawString("Windows 밝은 테마 · 답변을 불렀을 때 (Slint)", $fCap, $bCapLight, [float]$x2, [float]($pad + $h + 18))

        $y2 = $bandH + $pad
        $g.DrawImage($dkL, $pad, $y2, $w, $h)
        $g.DrawString("Windows 어두운 테마 · 듣는 중 (Slint)", $fCap, $bCapDark, [float]$pad, [float]($y2 + $h + 18))

        $g.DrawImage($dkR, $x2, $y2, $w, $h)
        $g.DrawString("Windows 어두운 테마 · 답변을 불렀을 때 (Slint)", $fCap, $bCapDark, [float]$x2, [float]($y2 + $h + 18))

        $canvas.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
        Write-Output ("SHEET_SAVED {0} ({1}x{2})" -f $OutPath, $totalW, $totalH)

        $g.Dispose(); $canvas.Dispose(); $fCap.Dispose()
        $bLightBand.Dispose(); $bDarkBand.Dispose(); $bCapLight.Dispose(); $bCapDark.Dispose()
    } finally {
        $ltL.Dispose(); $ltR.Dispose(); $dkL.Dispose(); $dkR.Dispose()
    }
}

function Build-WeightZoom {
    param([string]$SrcPath, [string]$OutPath)
    $src = [System.Drawing.Image]::FromFile($SrcPath)
    try {
        # Crop 400/500/600/700 rows (Korean + English start) and scale 2.5x nearest-neighbor
        $cropX = 28
        $cropY = 124
        $cropW = [Math]::Min(520, $src.Width - $cropX - 10)
        $cropH = [Math]::Min(410, $src.Height - $cropY - 10)
        $dstW = [int]($cropW * 2.5)
        $dstH = [int]($cropH * 2.5)
        $bmp = New-Object System.Drawing.Bitmap($dstW, $dstH)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
        $dstRect = New-Object System.Drawing.Rectangle(0, 0, $dstW, $dstH)
        $srcRect = New-Object System.Drawing.Rectangle($cropX, $cropY, $cropW, $cropH)
        $g.DrawImage($src, $dstRect, $srcRect, [System.Drawing.GraphicsUnit]::Pixel)
        $bmp.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
        Write-Output ("WEIGHT_ZOOM_SAVED {0} ({1}x{2})" -f $OutPath, $dstW, $dstH)
        $g.Dispose(); $bmp.Dispose()
    } finally {
        $src.Dispose()
    }
}

function Measure-Scenario {
    param(
        [string]$Label,
        [string]$Scene,
        [int]$Rows,
        [int]$BenchHoverHz = 0,
        [int]$BenchScrollHz = 0,
        [switch]$NoFade,
        [int]$DurationSec = 15
    )
    $csv = Join-Path $OutDir ("measure-{0}.csv" -f $Label)
    $argList = @(
        "--theme", "dark",
        "--scene", $Scene,
        "--width", "440",
        "--height", "660",
        "--rows", "$Rows",
        "--exit-after-ms", "$(($DurationSec + 5) * 1000)"
    )
    if ($BenchHoverHz -gt 0) { $argList += @("--bench-hover-hz", "$BenchHoverHz") }
    if ($BenchScrollHz -gt 0) { $argList += @("--bench-scroll-hz", "$BenchScrollHz") }
    if ($NoFade) { $argList += "--no-fade" }
    $p = Start-Process -FilePath $ExePath -ArgumentList $argList -PassThru
    try {
        for ($i = 0; $i -lt 60; $i++) {
            if ([R4Cap]::FindMainWindow([uint32]$p.Id) -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        Start-Sleep -Seconds 2
        Write-Output "=== MEASURE $Label (scene=$Scene, rows=$Rows, hover_hz=$BenchHoverHz, scroll_hz=$BenchScrollHz, no_fade=$NoFade) ==="
        & $MeasureScript -TargetPid $p.Id -DurationSeconds $DurationSec -IntervalSeconds 1 -OutCsv $csv
        $p.WaitForExit(8000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
    }
}

$diagLog = Join-Path $env:TEMP "r4-b-diag.log"
if (Test-Path $diagLog) { Remove-Item -Force $diagLog }

# Check system theme detection once (read-only)
Capture-R4 -Theme "system" -Scene "listen" -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-system-check.png" -LogFile $diagLog

# Required 4 shots (Light/Dark x Listen/Replies with 2nd row hovered)
Capture-R4 -Theme "light" -Scene "listen"  -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-light-listen.png"  -LogFile $diagLog
Capture-R4 -Theme "light" -Scene "replies" -Width 440 -Height 660 -HoverIndex  1 -FileName "r4-b-light-replies.png" -LogFile $diagLog
Capture-R4 -Theme "dark"  -Scene "listen"  -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-dark-listen.png"   -LogFile $diagLog
Capture-R4 -Theme "dark"  -Scene "replies" -Width 440 -Height 660 -HoverIndex  1 -FileName "r4-b-dark-replies.png"  -LogFile $diagLog

# 2x2 sheet matching r4-b-type.png
Build-2x2Sheet -OutPath (Join-Path $OutDir "r4-b-slint-sheet.png")

# Additional required states (1 theme each)
Capture-R4 -Theme "dark"  -Scene "generating" -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-generating.png"
Capture-R4 -Theme "dark"  -Scene "alert"      -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-alert.png"
Capture-R4 -Theme "dark"  -Scene "failed"     -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-failed-row.png"
Capture-R4 -Theme "dark"  -Scene "notrans"    -Width 440 -Height 660 -HoverIndex -1 -FileName "r4-b-no-translation.png"
Capture-R4 -Theme "dark"  -Scene "replies"    -Width 360 -Height 300 -HoverIndex  1 -FileName "r4-b-minsize.png"

# Font weight probe (400/500/600/700/800/900) + zoomed crop
Capture-R4 -Theme "light" -Scene "weights"    -Width 520 -Height 460 -HoverIndex -1 -FileName "r4-b-weight-probe.png"
Build-WeightZoom -SrcPath (Join-Path $OutDir "r4-b-weight-probe.png") -OutPath (Join-Path $OutDir "r4-b-weight-zoom.png")

Write-Output "=== DIAG LOG ==="
if (Test-Path $diagLog) {
    Get-Content -LiteralPath $diagLog
    Remove-Item -Force $diagLog
}

# Measurements with scripts\measure.ps1
# 1. Idle (300 rows fade ON vs OFF, 2000 rows fade ON)
Measure-Scenario -Label "r4-b-300-idle"          -Scene "listen"  -Rows 300  -DurationSec 15
Measure-Scenario -Label "r4-b-300-idle-nofade"   -Scene "listen"  -Rows 300  -NoFade -DurationSec 15
Measure-Scenario -Label "r4-b-2000-idle"         -Scene "listen"  -Rows 2000 -DurationSec 15
# 2. Hover over reply rows (realistic 5 Hz, brisk 10 Hz fade ON vs OFF, stress 30 Hz)
Measure-Scenario -Label "r4-b-hover-5hz"         -Scene "replies" -Rows 300  -BenchHoverHz 5  -DurationSec 15
Measure-Scenario -Label "r4-b-hover-10hz"        -Scene "replies" -Rows 300  -BenchHoverHz 10 -DurationSec 15
Measure-Scenario -Label "r4-b-hover-10hz-nofade" -Scene "replies" -Rows 300  -BenchHoverHz 10 -NoFade -DurationSec 15
Measure-Scenario -Label "r4-b-hover-30hz"        -Scene "replies" -Rows 300  -BenchHoverHz 30 -DurationSec 15
# 3. Live scroll under top 22px fade (4 Hz, fade ON vs OFF)
Measure-Scenario -Label "r4-b-scroll-4hz-fade"   -Scene "listen"  -Rows 300  -BenchScrollHz 4 -DurationSec 15
Measure-Scenario -Label "r4-b-scroll-4hz-nofade" -Scene "listen"  -Rows 300  -BenchScrollHz 4 -NoFade -DurationSec 15
