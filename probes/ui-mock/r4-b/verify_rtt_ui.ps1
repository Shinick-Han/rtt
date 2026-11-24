param(
    [string]$DemoExe = "C:\Users\user\source\RTT\.worktrees\w5\target\release\examples\demo.exe",
    [string]$OutDir = "C:\Users\user\source\evidence\rtt\ui-r4",
    [string]$R4PrevDir = "C:\Users\user\source\evidence\rtt\ui-plan\r4\slint",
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
public static class RttUiVerify {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hWnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr hWnd, int nIndex);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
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
[RttUiVerify]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Capture-Demo {
    param(
        [string]$Scene,
        [string]$Theme,
        [string]$FileName,
        [int]$Rows = 10,
        [int]$HoverIndex = -1,
        [int]$CopiedIndex = -1,
        [string]$WindowStateJson = ""
    )
    $outPath = Join-Path $OutDir $FileName
    $tmpWinState = Join-Path $env:TEMP ("rtt-ui-winstate-{0}.json" -f ([Guid]::NewGuid().ToString("N")))
    if ($WindowStateJson -ne "") {
        Set-Content -LiteralPath $tmpWinState -Value $WindowStateJson -Encoding UTF8
    }

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $DemoExe
    $psi.UseShellExecute = $false
    $argParts = @("--scene", $Scene, "--rows", "$Rows", "--no-hotkey", "--exit-after-ms", "2600", "--window-state", $tmpWinState)
    $psi.Arguments = ($argParts | ForEach-Object { if ($_ -match '\s') { '"{0}"' -f $_ } else { $_ } }) -join ' '
    $psi.Environment["RTT_UI_THEME"] = $Theme
    if ($HoverIndex -ge 0) { $psi.Environment["RTT_UI_HOVER_INDEX"] = "$HoverIndex" }
    if ($CopiedIndex -ge 0) { $psi.Environment["RTT_UI_COPIED_INDEX"] = "$CopiedIndex" }

    $p = [System.Diagnostics.Process]::Start($psi)
    try {
        $hwnd = [IntPtr]::Zero
        for ($i = 0; $i -lt 60; $i++) {
            $hwnd = [RttUiVerify]::FindMainWindow([uint32]$p.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        if ($hwnd -eq [IntPtr]::Zero) { throw "Window not found for $FileName" }
        Start-Sleep -Milliseconds 650
        $rect = New-Object RttUiVerify+RECT
        [void][RttUiVerify]::GetWindowRect($hwnd, [ref]$rect)
        $rw = $rect.Right - $rect.Left
        $rh = $rect.Bottom - $rect.Top
        $ext = New-Object RttUiVerify+RECT
        $hr = [RttUiVerify]::DwmGetWindowAttribute($hwnd, 9, [ref]$ext, [System.Runtime.InteropServices.Marshal]::SizeOf([type][RttUiVerify+RECT]))
        $bmp = New-Object System.Drawing.Bitmap($rw, $rh)
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $gfx.GetHdc()
        try {
            $ok = [RttUiVerify]::PrintWindow($hwnd, $hdc, 2)
            if (-not $ok) { [void][RttUiVerify]::PrintWindow($hwnd, $hdc, 0) }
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
            Write-Output ("CAPTURED {0} ({1}x{2})" -f $outPath, $cw, $ch)
        } else {
            $bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
            $bmp.Dispose()
            Write-Output ("CAPTURED {0} ({1}x{2})" -f $outPath, $rw, $rh)
        }
        $p.WaitForExit(6000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
        Remove-Item -LiteralPath $tmpWinState -Force -ErrorAction SilentlyContinue
    }
}

function Build-BeforeAfter {
    param([string]$OutPath)
    $beforeL = [System.Drawing.Image]::FromFile((Join-Path $R4PrevDir "r4-b-light-replies.png"))
    $afterL  = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-light-replies.png"))
    $beforeD = [System.Drawing.Image]::FromFile((Join-Path $R4PrevDir "r4-b-dark-replies.png"))
    $afterD  = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r4-dark-replies.png"))
    try {
        $pad = 48
        $gap = 48
        $capH = 44
        $w = [Math]::Max($beforeL.Width, $afterL.Width)
        $h = [Math]::Max($beforeL.Height, $afterL.Height)
        $bandH = $pad + $h + $capH + 20
        $totalW = $pad * 2 + $w * 2 + $gap
        $totalH = $bandH * 2

        $canvas = New-Object System.Drawing.Bitmap($totalW, $totalH)
        $g = [System.Drawing.Graphics]::FromImage($canvas)
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::ClearTypeGridFit

        $bLightBand = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(223, 226, 230))
        $bDarkBand  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(12, 13, 15))
        $g.FillRectangle($bLightBand, 0, 0, $totalW, $bandH)
        $g.FillRectangle($bDarkBand, 0, $bandH, $totalW, $bandH)

        $fCap = New-Object System.Drawing.Font("Noto Sans KR", 13, [System.Drawing.FontStyle]::Regular)
        $bCapLight = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(65, 72, 82))
        $bCapDark  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(155, 160, 170))

        $x2 = $pad + $w + $gap
        $g.DrawImage($beforeL, $pad, $pad, $beforeL.Width, $beforeL.Height)
        $g.DrawString("Before (4차 r4-b) · 영어 줄 잘림 + 기본 아이콘", $fCap, $bCapLight, [float]$pad, [float]($pad + $h + 14))
        $g.DrawImage($afterL, $x2, $pad, $afterL.Width, $afterL.Height)
        $g.DrawString("After (5차 rtt-ui) · 영어 줄 표시 + 아이콘 숨김 + 호버 스크롤바", $fCap, $bCapLight, [float]$x2, [float]($pad + $h + 14))

        $y2 = $bandH + $pad
        $g.DrawImage($beforeD, $pad, $y2, $beforeD.Width, $beforeD.Height)
        $g.DrawString("Before (4차 r4-b) · 영어 줄 잘림 + 기본 아이콘", $fCap, $bCapDark, [float]$pad, [float]($y2 + $h + 14))
        $g.DrawImage($afterD, $x2, $y2, $afterD.Width, $afterD.Height)
        $g.DrawString("After (5차 rtt-ui) · 영어 줄 표시 + 아이콘 숨김 + 호버 스크롤바", $fCap, $bCapDark, [float]$x2, [float]($y2 + $h + 14))

        $canvas.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
        Write-Output ("BEFORE_AFTER_SAVED {0} ({1}x{2})" -f $OutPath, $totalW, $totalH)
        $g.Dispose(); $canvas.Dispose(); $fCap.Dispose()
        $bLightBand.Dispose(); $bDarkBand.Dispose(); $bCapLight.Dispose(); $bCapDark.Dispose()
    } finally {
        $beforeL.Dispose(); $afterL.Dispose(); $beforeD.Dispose(); $afterD.Dispose()
    }
}

function Verify-WindowControls {
    Write-Output "=== VERIFY WINDOW CONTROLS (hidden titlebar icon) ==="
    $tmpWinState = Join-Path $env:TEMP ("rtt-ui-ctl-{0}.json" -f ([Guid]::NewGuid().ToString("N")))
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $DemoExe
    $psi.UseShellExecute = $false
    $psi.Arguments = "--scene done --no-hotkey --window-state `"$tmpWinState`""
    $psi.Environment["RTT_UI_THEME"] = "dark"
    $p = [System.Diagnostics.Process]::Start($psi)
    try {
        $hwnd = [IntPtr]::Zero
        for ($i = 0; $i -lt 60; $i++) {
            $hwnd = [RttUiVerify]::FindMainWindow([uint32]$p.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        if ($hwnd -eq [IntPtr]::Zero) { throw "Window not found for control verification" }
        Start-Sleep -Milliseconds 350

        $GWL_STYLE = -16
        $GWL_EXSTYLE = -20
        $style = [int64][RttUiVerify]::GetWindowLongPtr($hwnd, $GWL_STYLE)
        $exStyle = [int64][RttUiVerify]::GetWindowLongPtr($hwnd, $GWL_EXSTYLE)
        $hasThickFrame = ($style -band 0x00040000) -ne 0
        $hasMinBox     = ($style -band 0x00020000) -ne 0
        $hasMaxBox     = ($style -band 0x00010000) -ne 0
        $hasTopMost    = ($exStyle -band 0x00000008) -ne 0
        $isToolWindow  = ($exStyle -band 0x00000080) -ne 0
        $WM_GETICON = 0x007F
        $iconSmall = [RttUiVerify]::SendMessageW($hwnd, $WM_GETICON, [IntPtr]0, [IntPtr]0).ToInt64()
        $iconBig   = [RttUiVerify]::SendMessageW($hwnd, $WM_GETICON, [IntPtr]1, [IntPtr]0).ToInt64()

        $r0 = New-Object RttUiVerify+RECT
        [void][RttUiVerify]::GetWindowRect($hwnd, [ref]$r0)
        $w0 = $r0.Right - $r0.Left
        $h0 = $r0.Bottom - $r0.Top

        # 1. Resize test
        $SWP_NOMOVE = 0x0002; $SWP_NOZORDER = 0x0004
        [void][RttUiVerify]::SetWindowPos($hwnd, [IntPtr]::Zero, 0, 0, $w0 + 80, $h0 - 60, $SWP_NOMOVE -bor $SWP_NOZORDER)
        Start-Sleep -Milliseconds 150
        $r1 = New-Object RttUiVerify+RECT
        [void][RttUiVerify]::GetWindowRect($hwnd, [ref]$r1)
        $resizeOk = (($r1.Right - $r1.Left) -ne $w0) -and (($r1.Bottom - $r1.Top) -ne $h0)

        # 2. Minimize and restore test
        [void][RttUiVerify]::ShowWindow($hwnd, 6) # SW_MINIMIZE
        Start-Sleep -Milliseconds 200
        $isMinimized = [RttUiVerify]::IsIconic($hwnd)
        [void][RttUiVerify]::ShowWindow($hwnd, 9) # SW_RESTORE
        Start-Sleep -Milliseconds 200
        $isRestored = -not [RttUiVerify]::IsIconic($hwnd)

        # 3. Close test via WM_CLOSE
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        [void][RttUiVerify]::PostMessageW($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        $closedOk = $p.WaitForExit(3000)
        $sw.Stop()

        Write-Output ("CTL_STYLES thickFrame={0} minBox={1} maxBox={2} topMost={3} toolWindow={4}" -f $hasThickFrame, $hasMinBox, $hasMaxBox, $hasTopMost, $isToolWindow)
        Write-Output ("CTL_OPS resize={0} ({1}x{2}->{3}x{4}) minimize={5} restore={6} close={7} closeMs={8} exitCode={9}" -f $resizeOk, $w0, $h0, ($r1.Right - $r1.Left), ($r1.Bottom - $r1.Top), $isMinimized, $isRestored, $closedOk, $sw.ElapsedMilliseconds, $(if ($closedOk) { $p.ExitCode } else { -1 }))
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
        Remove-Item -LiteralPath $tmpWinState -Force -ErrorAction SilentlyContinue
    }
}

function Measure-Demo {
    param(
        [string]$Label,
        [string]$Scene,
        [int]$Rows,
        [int]$HoverHz = 0,
        [int]$DurationSec = 15
    )
    $csv = Join-Path $OutDir ("measure-{0}.csv" -f $Label)
    $tmpWinState = Join-Path $env:TEMP ("rtt-ui-bench-{0}.json" -f ([Guid]::NewGuid().ToString("N")))
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $DemoExe
    $psi.UseShellExecute = $false
    $psi.Arguments = "--scene $Scene --rows $Rows --no-hotkey --exit-after-ms $(($DurationSec + 6) * 1000) --window-state `"$tmpWinState`""
    $psi.Environment["RTT_UI_THEME"] = "dark"
    if ($HoverHz -gt 0) { $psi.Environment["RTT_UI_BENCH_HOVER_HZ"] = "$HoverHz" }

    $p = [System.Diagnostics.Process]::Start($psi)
    try {
        for ($i = 0; $i -lt 60; $i++) {
            if ([RttUiVerify]::FindMainWindow([uint32]$p.Id) -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        Start-Sleep -Seconds 2
        Write-Output "=== MEASURE $Label (scene=$Scene, rows=$Rows, hover_hz=$HoverHz) ==="
        & $MeasureScript -TargetPid $p.Id -DurationSeconds $DurationSec -IntervalSeconds 1 -OutCsv $csv
        $p.WaitForExit(8000) | Out-Null
    } finally {
        if (-not $p.HasExited) { $p.Kill() }
        Remove-Item -LiteralPath $tmpWinState -Force -ErrorAction SilentlyContinue
    }
}

# 1. Required captures
Capture-Demo -Scene "idle"       -Theme "light" -FileName "r4-light-listen.png"
Capture-Demo -Scene "done"       -Theme "light" -HoverIndex 1 -FileName "r4-light-replies.png"
Capture-Demo -Scene "idle"       -Theme "dark"  -FileName "r4-dark-listen.png"
Capture-Demo -Scene "done"       -Theme "dark"  -HoverIndex 1 -FileName "r4-dark-replies.png"
Capture-Demo -Scene "streaming"  -Theme "dark"  -FileName "r4-generating.png"
Capture-Demo -Scene "failed"     -Theme "dark"  -FileName "r4-reply-failed.png"
Capture-Demo -Scene "alert"      -Theme "dark"  -FileName "r4-alert.png"
Capture-Demo -Scene "failed-row" -Theme "dark"  -FileName "r4-failed-row.png"
Capture-Demo -Scene "notrans"    -Theme "dark"  -FileName "r4-no-translation.png"
Capture-Demo -Scene "raw"        -Theme "dark"  -FileName "r4-done-raw.png"
Capture-Demo -Scene "done"       -Theme "dark"  -HoverIndex 1 -WindowStateJson '{"x":null,"y":null,"width":360.0,"height":300.0,"split_ratio":0.56}' -FileName "r4-minsize.png"
Capture-Demo -Scene "done"       -Theme "dark"  -HoverIndex 1 -CopiedIndex 1 -FileName "r4-copied.png"

# 2. Before/After comparison image for the English-line cutoff fix
Build-BeforeAfter -OutPath (Join-Path $OutDir "r4-before-after-replies.png")

# 3. Verify Win32 window controls with hidden titlebar icon
Verify-WindowControls

# 4. Resource measurements with scripts\measure.ps1
Measure-Demo -Label "demo-300-idle"   -Scene "idle" -Rows 300  -HoverHz 0  -DurationSec 15
Measure-Demo -Label "demo-2000-idle"  -Scene "idle" -Rows 2000 -HoverHz 0  -DurationSec 15
Measure-Demo -Label "demo-hover-10hz" -Scene "done" -Rows 300  -HoverHz 10 -DurationSec 15
Measure-Demo -Label "demo-hover-30hz" -Scene "done" -Rows 300  -HoverHz 30 -DurationSec 15
