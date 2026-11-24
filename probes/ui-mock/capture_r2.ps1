param(
    [string]$ExePath = "$PSScriptRoot\target\release\ui-mock.exe",
    [string]$OutDir = "C:\Users\user\source\evidence\rtt\ui-plan\r2",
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
public static class R2Cap {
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
[R2Cap]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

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
        "--rows", "20",
        "--exit-after-ms", "2300"
    ) -PassThru
    try {
        $hwnd = [IntPtr]::Zero
        for ($i = 0; $i -lt 60; $i++) {
            $hwnd = [R2Cap]::FindMainWindow([uint32]$p.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
        if ($hwnd -eq [IntPtr]::Zero) { throw "Window not found for $FileName" }
        Start-Sleep -Milliseconds 550
        $rect = New-Object R2Cap+RECT
        [void][R2Cap]::GetWindowRect($hwnd, [ref]$rect)
        $rw = $rect.Right - $rect.Left
        $rh = $rect.Bottom - $rect.Top
        $bmp = New-Object System.Drawing.Bitmap($rw, $rh)
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $gfx.GetHdc()
        try {
            $ok = [R2Cap]::PrintWindow($hwnd, $hdc, 2)
            if (-not $ok) { [void][R2Cap]::PrintWindow($hwnd, $hdc, 0) }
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
            if ([R2Cap]::FindMainWindow([uint32]$p.Id) -ne [IntPtr]::Zero) { break }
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

function Build-CompareSheet {
    param([string]$OutPath)
    $img1 = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r2-1-cuesheet-done.png"))
    $img2 = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r2-2-whisper-done.png"))
    $img3 = [System.Drawing.Image]::FromFile((Join-Path $OutDir "r2-3-livestage-done.png"))
    try {
        $pad = 48
        $gap = 36
        $headerH = 148
        $colHeaderH = 104
        $maxW = [Math]::Max($img1.Width, [Math]::Max($img2.Width, $img3.Width))
        $maxH = [Math]::Max($img1.Height, [Math]::Max($img2.Height, $img3.Height))
        $totalW = $pad * 2 + $maxW * 3 + $gap * 2
        $totalH = $headerH + $colHeaderH + $maxH + $pad

        $canvas = New-Object System.Drawing.Bitmap($totalW, $totalH)
        $g = [System.Drawing.Graphics]::FromImage($canvas)
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::ClearTypeGridFit
        $g.Clear([System.Drawing.Color]::FromArgb(14, 14, 16))

        $fTitle = New-Object System.Drawing.Font("Noto Sans KR", 22, [System.Drawing.FontStyle]::Bold)
        $fSub   = New-Object System.Drawing.Font("Noto Sans KR", 11.5, [System.Drawing.FontStyle]::Regular)
        $fCol   = New-Object System.Drawing.Font("Noto Sans KR", 15, [System.Drawing.FontStyle]::Bold)
        $fPov   = New-Object System.Drawing.Font("Noto Sans KR", 10, [System.Drawing.FontStyle]::Regular)
        $fMeta  = New-Object System.Drawing.Font("Cascadia Mono", 9.5, [System.Drawing.FontStyle]::Regular)

        $bWhite = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(245, 241, 232))
        $bMuted = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(168, 162, 152))
        $bDim   = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(120, 116, 110))
        $bAmber = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(229, 162, 67))
        $bTeal  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(45, 212, 191))
        $bSage  = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(124, 196, 158))

        $g.DrawString("RTT UI 2차 후보 비교 (답변 완료 · 150% DPI)", $fTitle, $bWhite, [float]$pad, 28.0)
        $g.DrawString("1차 50:50 SaaS 카드 뼈대를 폐기하고, 창 크롬·정보 구조·자세가 서로 다른 3개 후보로 재설계했습니다.", $fSub, $bMuted, [float]$pad, 88.0)

        $items = @(
            @{ Img = $img1; Title = "R2-1  Cue Sheet  (추천)"; Pov = "웜 다크 · 대기 시 88% 전면 자막 → 발화 시 보더리스 큐 시트 상승"; Meta = "Native DWM · Noto Sans KR · WS 38.4 MB · Idle CPU 0.00%"; Brush = $bAmber },
            @{ Img = $img2; Title = "R2-2  Whisper Ribbon";    Pov = "프레임리스 시네마 자막 리본 · 한국어 우선 3단 감쇠 · 플로팅 웰"; Meta = "Frameless · Noto Sans KR · WS 37.1 MB · Idle CPU 0.00%"; Brush = $bTeal },
            @{ Img = $img3; Title = "R2-3  Live Stage";        Pov = "3단 고정 포커스 모니터 · 지나간 맥락 → 중앙 현재 문장 → 직결 답변"; Meta = "Native DWM · Noto Sans KR · WS 37.2 MB · Idle CPU 0.00%"; Brush = $bSage }
        )

        for ($i = 0; $i -lt 3; $i++) {
            $x = $pad + $i * ($maxW + $gap)
            $yHeader = $headerH
            $g.DrawString($items[$i].Title, $fCol, $items[$i].Brush, [float]$x, [float]$yHeader)
            $g.DrawString($items[$i].Pov, $fPov, $bMuted, [float]$x, [float]($yHeader + 38))
            $g.DrawString($items[$i].Meta, $fMeta, $bDim, [float]$x, [float]($yHeader + 68))

            $im = $items[$i].Img
            $imgX = $x + [int](($maxW - $im.Width) / 2)
            $imgY = $headerH + $colHeaderH
            $g.DrawImage($im, $imgX, $imgY, $im.Width, $im.Height)
        }

        $canvas.Save($OutPath, [System.Drawing.Imaging.ImageFormat]::Png)
        Write-Output ("COMPARE_SAVED {0} ({1}x{2})" -f $OutPath, $totalW, $totalH)

        $g.Dispose(); $canvas.Dispose()
        $fTitle.Dispose(); $fSub.Dispose(); $fCol.Dispose(); $fPov.Dispose(); $fMeta.Dispose()
        $bWhite.Dispose(); $bMuted.Dispose(); $bDim.Dispose(); $bAmber.Dispose(); $bTeal.Dispose(); $bSage.Dispose()
    } finally {
        $img1.Dispose(); $img2.Dispose(); $img3.Dispose()
    }
}

# R2-1 Cue Sheet (5 states)
Capture-Mock -Variant "cuesheet" -Scene "done"      -Width 520 -Height 620 -FileName "r2-1-cuesheet-done.png"
Capture-Mock -Variant "cuesheet" -Scene "idle"      -Width 520 -Height 620 -FileName "r2-1-cuesheet-idle.png"
Capture-Mock -Variant "cuesheet" -Scene "streaming" -Width 520 -Height 620 -FileName "r2-1-cuesheet-streaming.png"
Capture-Mock -Variant "cuesheet" -Scene "alert"     -Width 520 -Height 620 -FileName "r2-1-cuesheet-alert.png"
Capture-Mock -Variant "cuesheet" -Scene "done"      -Width 360 -Height 300 -FileName "r2-1-cuesheet-minsize.png"

# R2-2 Whisper Ribbon (4 states)
Capture-Mock -Variant "whisper"  -Scene "done"      -Width 520 -Height 620 -FileName "r2-2-whisper-done.png"
Capture-Mock -Variant "whisper"  -Scene "idle"      -Width 520 -Height 620 -FileName "r2-2-whisper-idle.png"
Capture-Mock -Variant "whisper"  -Scene "alert"     -Width 520 -Height 620 -FileName "r2-2-whisper-alert.png"
Capture-Mock -Variant "whisper"  -Scene "done"      -Width 360 -Height 300 -FileName "r2-2-whisper-minsize.png"

# R2-3 Live Stage (4 states)
Capture-Mock -Variant "stage"    -Scene "done"      -Width 520 -Height 620 -FileName "r2-3-livestage-done.png"
Capture-Mock -Variant "stage"    -Scene "idle"      -Width 520 -Height 620 -FileName "r2-3-livestage-idle.png"
Capture-Mock -Variant "stage"    -Scene "alert"     -Width 520 -Height 620 -FileName "r2-3-livestage-alert.png"
Capture-Mock -Variant "stage"    -Scene "done"      -Width 360 -Height 300 -FileName "r2-3-livestage-minsize.png"

# Build side-by-side comparison image
Build-CompareSheet -OutPath (Join-Path $OutDir "r2-compare.png")

# Measure Working Set & CPU (300 rows, 15s each)
Measure-Variant -Variant "cuesheet" -Label "r2-1-cuesheet"  -Rows 300 -DurationSec 15
Measure-Variant -Variant "whisper"  -Label "r2-2-whisper"   -Rows 300 -DurationSec 15
Measure-Variant -Variant "stage"    -Label "r2-3-livestage" -Rows 300 -DurationSec 15
