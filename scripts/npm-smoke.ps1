#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Offline npm packaging smoke test for @bitefoundry/rtt (onboard-plan N-6 / N-T3).
.DESCRIPTION
    Stages the release rtt.exe into npm/rtt-win32-x64 (via build-npm.mjs, which verifies
    check-imports.ps1), packs both tarballs locally, performs a global install into an
    isolated scratch npm_config_prefix (never touching the user's global npm prefix or the
    npm registry), and verifies:
      1. rtt.cmd, rtt.ps1, and rtt shims invoke rtt.exe directly (no node / rtt.js).
      2. Running rtt.cmd --version outputs "rtt <version>" with exit code 0.
      3. rtt.exe runs without Node as a parent (succeeds with node stripped from PATH and
         fallback bin/rtt.js removed from the scratch install).
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$pkgJson = Get-Content -LiteralPath (Join-Path $repoRoot 'package.json') -Raw | ConvertFrom-Json
$expectedVersion = "rtt $($pkgJson.version)"

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("rtt-npm-smoke-" + $PID + "-" + [System.Guid]::NewGuid().ToString('N').Substring(0, 8))
$tarDir = Join-Path $scratch 'tarballs'
$prefixDir = Join-Path $scratch 'prefix'
$cacheDir = Join-Path $scratch 'cache'

$origPrefix = $env:npm_config_prefix
$origCache = $env:npm_config_cache

Push-Location -LiteralPath $repoRoot
try {
    New-Item -ItemType Directory -Path $tarDir, $prefixDir, $cacheDir -Force | Out-Null

    Write-Host "==> Staging release binary into npm/rtt-win32-x64 via build-npm.mjs" -ForegroundColor Cyan
    & node (Join-Path $repoRoot 'scripts\build-npm.mjs')
    if ($LASTEXITCODE -ne 0) {
        throw "build-npm.mjs failed with exit code $LASTEXITCODE"
    }

    Write-Host "==> Packing @bitefoundry/rtt-win32-x64 and @bitefoundry/rtt" -ForegroundColor Cyan
    $platPackOut = (& npm pack (Join-Path $repoRoot 'npm\rtt-win32-x64') --pack-destination $tarDir --silent) | Select-Object -Last 1
    if ($LASTEXITCODE -ne 0 -or -not $platPackOut) {
        throw "npm pack for platform package failed (exit=$LASTEXITCODE)"
    }
    $rootPackOut = (& npm pack $repoRoot --pack-destination $tarDir --silent) | Select-Object -Last 1
    if ($LASTEXITCODE -ne 0 -or -not $rootPackOut) {
        throw "npm pack for root package failed (exit=$LASTEXITCODE)"
    }

    $platTarball = Join-Path $tarDir $platPackOut.Trim()
    $rootTarball = Join-Path $tarDir $rootPackOut.Trim()
    Write-Host "  platform tarball: $(Split-Path -Leaf $platTarball) ($((Get-Item -LiteralPath $platTarball).Length) bytes)"
    Write-Host "  root tarball:     $(Split-Path -Leaf $rootTarball) ($((Get-Item -LiteralPath $rootTarball).Length) bytes)"

    Write-Host "==> Installing both tarballs offline into scratch prefix: $prefixDir" -ForegroundColor Cyan
    $env:npm_config_prefix = $prefixDir
    $env:npm_config_cache = $cacheDir

    # Passing both tarballs together with --offline --prefer-offline resolves the
    # optionalDependency @bitefoundry/rtt-win32-x64 from the local tarball without querying npmjs.org.
    & npm install -g --offline --no-audit --no-fund $platTarball $rootTarball
    if ($LASTEXITCODE -ne 0) {
        throw "offline npm install -g failed with exit code $LASTEXITCODE"
    }

    # Check 1: Shims point directly to rtt.exe (no node, no bin/rtt.js)
    $cmdShim = Join-Path $prefixDir 'rtt.cmd'
    $ps1Shim = Join-Path $prefixDir 'rtt.ps1'
    $shShim  = Join-Path $prefixDir 'rtt'
    foreach ($shimPath in @($cmdShim, $ps1Shim, $shShim)) {
        if (-not (Test-Path -LiteralPath $shimPath -PathType Leaf)) {
            throw "Missing expected shim: $shimPath"
        }
        $content = Get-Content -LiteralPath $shimPath -Raw
        if ($content -notmatch 'rtt\.exe') {
            throw "Shim $shimPath does not invoke rtt.exe directly:`n$content"
        }
        if ($content -match '(?i)\bnode(\.exe)?\b' -or $content -match '(?i)rtt\.js') {
            throw "Shim $shimPath still references node or rtt.js:`n$content"
        }
    }
    Write-Host "  [PASS 1/3] rtt.cmd, rtt.ps1, and rtt shims all point directly to rtt.exe" -ForegroundColor Green

    # Check 2: Running rtt.cmd --version outputs expected version with exit code 0
    $verOut = & cmd.exe /c "`"$cmdShim`" --version"
    if ($LASTEXITCODE -ne 0) {
        throw "rtt.cmd --version exited with code $LASTEXITCODE"
    }
    $verLine = ($verOut | Out-String).Trim()
    if ($verLine -ne $expectedVersion) {
        throw "Expected '$expectedVersion', got '$verLine'"
    }
    Write-Host "  [PASS 2/3] rtt.cmd --version => '$verLine' (exit 0)" -ForegroundColor Green

    # Check 3: Confirm rtt.exe is NOT launched via Node (strip node from PATH AND delete bin/rtt.js)
    $fallbackJs = Join-Path $prefixDir 'node_modules\@bitefoundry\rtt\bin\rtt.js'
    if (Test-Path -LiteralPath $fallbackJs) {
        Remove-Item -LiteralPath $fallbackJs -Force
    }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = 'cmd.exe'
    $psi.Arguments = "/c `"`"$cmdShim`" --version`""
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $proc = [System.Diagnostics.Process]::Start($psi)
    $noNodeOut = $proc.StandardOutput.ReadToEnd().Trim()
    $noNodeErr = $proc.StandardError.ReadToEnd().Trim()
    $proc.WaitForExit()
    if ($proc.ExitCode -ne 0 -or $noNodeOut -ne $expectedVersion) {
        throw "No-Node verification failed (exit=$($proc.ExitCode), out='$noNodeOut', err='$noNodeErr')"
    }
    Write-Host "  [PASS 3/3] rtt.cmd --version runs directly without node.exe or bin/rtt.js => '$noNodeOut'" -ForegroundColor Green

    Write-Host "NPM SMOKE TEST PASSED" -ForegroundColor Green
    exit 0
}
finally {
    if ($null -eq $origPrefix) { Remove-Item Env:npm_config_prefix -ErrorAction SilentlyContinue } else { $env:npm_config_prefix = $origPrefix }
    if ($null -eq $origCache) { Remove-Item Env:npm_config_cache -ErrorAction SilentlyContinue } else { $env:npm_config_cache = $origCache }
    Pop-Location
    if (Test-Path -LiteralPath $scratch) {
        Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}
