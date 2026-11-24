#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Samples a process's working set, private bytes, and CPU time into CSV and prints a summary (T0.6).
.PARAMETER TargetPid
    PID of the process to measure. Mutually exclusive with -ProcessName.
.PARAMETER ProcessName
    Process name to measure (with or without .exe). Mutually exclusive with -TargetPid.
.PARAMETER DurationSeconds
    Total sampling duration in seconds (default: 60).
.PARAMETER IntervalSeconds
    Interval between samples in seconds (default: 1).
.PARAMETER OutCsv
    Destination CSV path. If omitted, writes to a timestamped file under $env:TEMP.
.EXAMPLE
    .\scripts\measure.ps1 -ProcessName rtt -DurationSeconds 600 -IntervalSeconds 2 -OutCsv C:\Users\user\source\evidence\rtt\m2.csv
.EXAMPLE
    .\scripts\measure.ps1 -TargetPid 12345 -DurationSeconds 10 -IntervalSeconds 0.5
#>
[CmdletBinding()]
param(
    [Alias('ProcessId')]
    [int]$TargetPid = 0,
    [string]$ProcessName = '',
    [double]$DurationSeconds = 60,
    [double]$IntervalSeconds = 1,
    [string]$OutCsv = ''
)

$ErrorActionPreference = 'Stop'

if (($TargetPid -le 0) -and [string]::IsNullOrWhiteSpace($ProcessName)) {
    Write-Error 'Specify either -TargetPid <int> or -ProcessName <string>.'
    exit 2
}
if (($TargetPid -gt 0) -and (-not [string]::IsNullOrWhiteSpace($ProcessName))) {
    Write-Error 'Specify only one of -TargetPid or -ProcessName, not both.'
    exit 2
}
if ($DurationSeconds -le 0) {
    Write-Error '-DurationSeconds must be greater than 0.'
    exit 2
}
if ($IntervalSeconds -le 0) {
    Write-Error '-IntervalSeconds must be greater than 0.'
    exit 2
}

$target = $null
if ($TargetPid -gt 0) {
    $target = Get-Process -Id $TargetPid -ErrorAction SilentlyContinue
    if ($null -eq $target) {
        Write-Error "Process with PID $TargetPid not found."
        exit 1
    }
}
else {
    $cleanName = $ProcessName -replace '\.exe$', ''
    $foundProcs = @(Get-Process -Name $cleanName -ErrorAction SilentlyContinue)
    if ($foundProcs.Count -eq 0) {
        Write-Error "No running process named '$cleanName' found."
        exit 1
    }
    if ($foundProcs.Count -gt 1) {
        Write-Warning "Multiple processes named '$cleanName' found ($($foundProcs.Count)); selecting PID $($foundProcs[0].Id). Pass -TargetPid to disambiguate."
    }
    $target = $foundProcs[0]
}

$resolvedPid = $target.Id
$resolvedName = $target.ProcessName

if ([string]::IsNullOrWhiteSpace($OutCsv)) {
    $stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
    $OutCsv = Join-Path $env:TEMP "rtt-measure-$resolvedName-$resolvedPid-$stamp.csv"
}

$outDir = Split-Path -Path $OutCsv -Parent
if (-not [string]::IsNullOrWhiteSpace($outDir) -and (-not (Test-Path -LiteralPath $outDir))) {
    New-Item -ItemType Directory -Path $outDir -Force | Out-Null
}

$samples = New-Object System.Collections.Generic.List[object]
$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
$intervalMs = [int][Math]::Max(1, [Math]::Round($IntervalSeconds * 1000.0))

$prevWall = $null
$prevCpu = $null
$firstCpu = $null
$lastCpu = $null
$exitedEarly = $false

while ($true) {
    $elapsedSec = $stopwatch.Elapsed.TotalSeconds
    $proc = Get-Process -Id $resolvedPid -ErrorAction SilentlyContinue
    if ($null -eq $proc) {
        $exitedEarly = $true
        break
    }

    $wsMb = [Math]::Round($proc.WorkingSet64 / 1MB, 3)
    $privMb = [Math]::Round($proc.PrivateMemorySize64 / 1MB, 3)
    $cpuSec = [Math]::Round($proc.TotalProcessorTime.TotalSeconds, 4)

    $cpuCorePct = 0.0
    if ($null -ne $prevWall) {
        $dWall = $elapsedSec - $prevWall
        $dCpu = $cpuSec - $prevCpu
        if ($dWall -gt 0 -and $dCpu -ge 0) {
            $cpuCorePct = [Math]::Round(($dCpu / $dWall) * 100.0, 2)
        }
    }
    else {
        $firstCpu = $cpuSec
    }

    $prevWall = $elapsedSec
    $prevCpu = $cpuSec
    $lastCpu = $cpuSec

    $samples.Add([pscustomobject]@{
            timestamp_utc    = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ss.fffZ')
            elapsed_s        = [Math]::Round($elapsedSec, 3)
            pid              = $resolvedPid
            name             = $resolvedName
            working_set_mb   = $wsMb
            private_bytes_mb = $privMb
            cpu_total_s      = $cpuSec
            cpu_core_pct     = $cpuCorePct
        })

    if ($elapsedSec -ge $DurationSeconds) {
        break
    }

    $remainingMs = [int][Math]::Ceiling(($DurationSeconds - $stopwatch.Elapsed.TotalSeconds) * 1000.0)
    if ($remainingMs -le 0) {
        break
    }
    Start-Sleep -Milliseconds ([Math]::Min($intervalMs, $remainingMs))
}

$stopwatch.Stop()

if ($samples.Count -eq 0) {
    Write-Error "No samples collected for PID $resolvedPid ($resolvedName)."
    exit 1
}

$samples | Export-Csv -LiteralPath $OutCsv -NoTypeInformation -Encoding UTF8

$wsStats = $samples | Measure-Object -Property working_set_mb -Minimum -Maximum -Average
$privStats = $samples | Measure-Object -Property private_bytes_mb -Minimum -Maximum -Average
$intervalSamples = @($samples | Select-Object -Skip 1)
$maxIntervalCpuPct = if ($intervalSamples.Count -gt 0) {
    ($intervalSamples | Measure-Object -Property cpu_core_pct -Maximum).Maximum
}
else {
    0.0
}

$firstElapsed = $samples[0].elapsed_s
$lastElapsed = $samples[$samples.Count - 1].elapsed_s
$spanSec = [Math]::Max(0.001, $lastElapsed - $firstElapsed)
$deltaCpuSec = [Math]::Max(0.0, ($lastCpu - $firstCpu))
$avgCpuCorePct = if ($samples.Count -gt 1) {
    [Math]::Round(($deltaCpuSec / $spanSec) * 100.0, 2)
}
else {
    0.0
}

Write-Host '=== RTT Process Measurement Summary ===' -ForegroundColor Cyan
Write-Host ("Target           : {0} (PID {1})" -f $resolvedName, $resolvedPid)
Write-Host ("Samples          : {0} (span {1:F2}s, exited_early={2})" -f $samples.Count, $spanSec, $exitedEarly)
Write-Host ("CSV              : {0}" -f $OutCsv)
Write-Host ("Working Set (MB) : min={0:F3}  avg={1:F3}  max={2:F3}  final={3:F3}" -f $wsStats.Minimum, $wsStats.Average, $wsStats.Maximum, $samples[$samples.Count - 1].working_set_mb)
Write-Host ("Private (MB)     : min={0:F3}  avg={1:F3}  max={2:F3}  final={3:F3}" -f $privStats.Minimum, $privStats.Average, $privStats.Maximum, $samples[$samples.Count - 1].private_bytes_mb)
Write-Host ("CPU (1-core %)   : avg={0:F2}%  max_interval={1:F2}%  delta_cpu={2:F4}s" -f $avgCpuCorePct, $maxIntervalCpuPct, $deltaCpuSec)

exit 0
