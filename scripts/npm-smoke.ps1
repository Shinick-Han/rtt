#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Smoke test for the 0.3.1 single-package @bitefoundry/rtt distribution (onboard-plan S-5 / S-T2).
.DESCRIPTION
    Stages target/release/rtt.exe into bin/rtt.exe (via build-npm.mjs, which verifies
    check-imports.ps1), packs the single root tarball locally, and verifies S-5 checks 1..5
    using isolated scratch npm_config_prefix and npm_config_cache directories (never touching
    the user's global npm folder or PATH):
      1. Offline global install of the single root tarball into scratch prefix 1.
      2. rtt.cmd, rtt.ps1, and rtt shims call bin\rtt.exe (bin/rtt.exe) directly with no node/rtt.js.
      3. rtt.cmd --version and rtt.ps1 --version both output "rtt <version>" (exit 0),
         including with Node stripped from PATH.
      4. package.json inside the packed tarball has no install scripts (preinstall/install/postinstall/prepare)
         and no optionalDependencies.
      5. Upgrade test in scratch prefix 2: installs @bitefoundry/rtt@0.3.0 from registry with
         --allow-scripts=@bitefoundry/rtt, upgrades to the local 0.3.1 tarball, and verifies
         direct exe shims, "rtt 0.3.1", and removal of @bitefoundry/rtt-win32-x64.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$pkgJson = Get-Content -LiteralPath (Join-Path $repoRoot 'package.json') -Raw | ConvertFrom-Json
$expectedVersion = "rtt $($pkgJson.version)"
function Invoke-Ps1NoNodeCheck([string]$ps1Shim, [string]$expected) {
    $savedPath = $env:PATH
    try {
        # Strip Node from PATH completely while invoking the .ps1 shim directly.
        $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
        $out = (& $ps1Shim --version | Out-String).Trim()
        if ($LASTEXITCODE -ne 0 -or $out -ne $expected) {
            throw "No-Node .ps1 invocation failed ($ps1Shim --version): exit=$LASTEXITCODE, out='$out'"
        }
        return $out
    }
    finally {
        $env:PATH = $savedPath
    }
}

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("rtt-npm-smoke-" + $PID + "-" + [System.Guid]::NewGuid().ToString('N').Substring(0, 8))
$tarDir = Join-Path $scratch 'tarballs'
$prefixFresh = Join-Path $scratch 'prefix-fresh'
$cacheFresh = Join-Path $scratch 'cache-fresh'
$prefixUpgrade = Join-Path $scratch 'prefix-upgrade'
$cacheUpgrade = Join-Path $scratch 'cache-upgrade'

$origPrefix = $env:npm_config_prefix
$origCache = $env:npm_config_cache

function Assert-DirectExeShims([string]$prefixDir) {
    $cmdShim = Join-Path $prefixDir 'rtt.cmd'
    $ps1Shim = Join-Path $prefixDir 'rtt.ps1'
    $shShim  = Join-Path $prefixDir 'rtt'
    foreach ($shimPath in @($cmdShim, $ps1Shim, $shShim)) {
        if (-not (Test-Path -LiteralPath $shimPath -PathType Leaf)) {
            throw "Missing expected shim: $shimPath"
        }
        $content = Get-Content -LiteralPath $shimPath -Raw
        if ($content -notmatch '(?i)bin[\\/]rtt\.exe') {
            throw "Shim $shimPath does not invoke bin/rtt.exe directly:`n$content"
        }
        # Ignore comment lines (npm's cmd-shim template includes a `# ... Node` comment in .ps1).
        $nonCommentLines = ($content -split "\r?\n") | Where-Object { $_ -notmatch '^\s*(#|REM\b|::)' }
        $execBody = $nonCommentLines -join "`n"
        if ($execBody -match '(?i)\bnode(\.exe)?\b' -or $content -match '(?i)rtt\.js') {
            throw "Shim $shimPath still references node or rtt.js:`n$content"
        }
    }
}

function Invoke-NoNodeCheck([string]$fileName, [string]$arguments, [string]$expected) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $fileName
    $psi.Arguments = $arguments
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    # Strip Node from PATH completely.
    $psi.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
    $proc = [System.Diagnostics.Process]::Start($psi)
    $proc.StandardInput.Close()
    $outTask = $proc.StandardOutput.ReadToEndAsync()
    $errTask = $proc.StandardError.ReadToEndAsync()
    if (-not $proc.WaitForExit(30000)) {
        try { $proc.Kill($true) } catch {}
        throw "No-Node invocation timed out after 30s: $fileName $arguments"
    }
    $stdout = $outTask.GetAwaiter().GetResult().Trim()
    $stderr = $errTask.GetAwaiter().GetResult().Trim()
    if ($proc.ExitCode -ne 0 -or $stdout -ne $expected) {
        throw "No-Node invocation failed ($fileName $arguments): exit=$($proc.ExitCode), out='$stdout', err='$stderr'"
    }
    return $stdout
}

Push-Location -LiteralPath $repoRoot
try {
    New-Item -ItemType Directory -Path $tarDir, $prefixFresh, $cacheFresh, $prefixUpgrade, $cacheUpgrade -Force | Out-Null

    Write-Host "==> Staging release binary into bin/rtt.exe via build-npm.mjs" -ForegroundColor Cyan
    & node (Join-Path $repoRoot 'scripts\build-npm.mjs')
    if ($LASTEXITCODE -ne 0) {
        throw "build-npm.mjs failed with exit code $LASTEXITCODE"
    }

    # Check 1: Pack single root tarball and install offline into scratch prefix 1
    Write-Host "==> [S-5 1/5] Packing @bitefoundry/rtt and installing offline into scratch prefix" -ForegroundColor Cyan
    $rootPackOut = (& npm pack $repoRoot --pack-destination $tarDir --silent) | Select-Object -Last 1
    if ($LASTEXITCODE -ne 0 -or -not $rootPackOut) {
        throw "npm pack for root package failed (exit=$LASTEXITCODE)"
    }
    $rootTarball = Join-Path $tarDir $rootPackOut.Trim()
    Write-Host "  tarball: $(Split-Path -Leaf $rootTarball) ($((Get-Item -LiteralPath $rootTarball).Length) bytes)"

    $env:npm_config_prefix = $prefixFresh
    $env:npm_config_cache = $cacheFresh
    & npm install -g --offline --no-audit --no-fund $rootTarball
    if ($LASTEXITCODE -ne 0) {
        throw "offline npm install -g failed with exit code $LASTEXITCODE"
    }
    Write-Host "  [PASS 1/5] Single tarball packed and installed offline into scratch prefix" -ForegroundColor Green

    # Check 2: Shims call bin\rtt.exe directly without node or rtt.js
    Assert-DirectExeShims $prefixFresh
    Write-Host "  [PASS 2/5] rtt.cmd, rtt.ps1, and rtt shims invoke bin/rtt.exe directly (no node/rtt.js)" -ForegroundColor Green

    # Check 3: rtt.cmd --version and rtt.ps1 --version both return expected version, including without Node on PATH
    $cmdShim = Join-Path $prefixFresh 'rtt.cmd'
    $ps1Shim = Join-Path $prefixFresh 'rtt.ps1'

    $cmdOut = (& cmd.exe /c "`"$cmdShim`" --version" | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $cmdOut -ne $expectedVersion) {
        throw "rtt.cmd --version failed: exit=$LASTEXITCODE out='$cmdOut'"
    }
    $ps1Out = (& $ps1Shim --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $ps1Out -ne $expectedVersion) {
        throw "rtt.ps1 --version failed: exit=$LASTEXITCODE out='$ps1Out'"
    }
    $cmdNoNode = Invoke-NoNodeCheck 'cmd.exe' "/c `"`"$cmdShim`" --version`"" $expectedVersion
    $ps1NoNode = Invoke-Ps1NoNodeCheck $ps1Shim $expectedVersion
    Write-Host "  [PASS 3/5] rtt.cmd & rtt.ps1 --version => '$cmdNoNode' / '$ps1NoNode' (with and without Node on PATH)" -ForegroundColor Green

    # Check 4: Tarball package.json has no install scripts and no optionalDependencies
    $windowsTar = Join-Path $env:SystemRoot 'System32\tar.exe'
    if (-not (Test-Path -LiteralPath $windowsTar -PathType Leaf)) {
        throw "Windows bsdtar not found at '$windowsTar'; cannot inspect packed tarball."
    }
    $tarPkgRaw = (& $windowsTar -xzOf $rootTarball package/package.json | Out-String)
    if ($LASTEXITCODE -ne 0 -or -not $tarPkgRaw) {
        throw "Failed to read package/package.json from tarball using '$windowsTar' (exit=$LASTEXITCODE)"
    }
    $tarPkg = $tarPkgRaw | ConvertFrom-Json
    if ($null -ne $tarPkg.optionalDependencies) {
        throw "Tarball package.json must not contain optionalDependencies"
    }
    if ($null -ne $tarPkg.scripts) {
        foreach ($forbidden in @('preinstall', 'install', 'postinstall', 'prepare')) {
            if ($tarPkg.scripts.PSObject.Properties.Name -contains $forbidden) {
                throw "Tarball package.json must not define install script '$forbidden'"
            }
        }
    }
    Write-Host "  [PASS 4/5] Tarball package.json has no install scripts and no optionalDependencies" -ForegroundColor Green

    # Check 5: Upgrade from registry @bitefoundry/rtt@0.3.0 (with --allow-scripts=@bitefoundry/rtt) to 0.3.1 tarball
    Write-Host "==> [S-5 5/5] Testing upgrade 0.3.0 (registry) -> $($pkgJson.version) (local tarball) in scratch prefix 2" -ForegroundColor Cyan
    $env:npm_config_prefix = $prefixUpgrade
    $env:npm_config_cache = $cacheUpgrade

    & npm install -g --no-audit --no-fund --allow-scripts=@bitefoundry/rtt '@bitefoundry/rtt@0.3.0'
    if ($LASTEXITCODE -ne 0) {
        throw "Registry install of @bitefoundry/rtt@0.3.0 failed with exit code $LASTEXITCODE"
    }
    $upCmd = Join-Path $prefixUpgrade 'rtt.cmd'
    $upPs1 = Join-Path $prefixUpgrade 'rtt.ps1'
    $oldVer = (& cmd.exe /c "`"$upCmd`" --version" | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $oldVer -ne 'rtt 0.3.0') {
        throw "Expected 0.3.0 baseline before upgrade, got exit=$LASTEXITCODE out='$oldVer'"
    }
    $oldPlatDirs = @(Get-ChildItem -LiteralPath (Join-Path $prefixUpgrade 'node_modules') -Recurse -Directory -Filter 'rtt-win32-x64' -ErrorAction SilentlyContinue)
    if ($oldPlatDirs.Count -eq 0) {
        throw "Expected @bitefoundry/rtt-win32-x64 to be present after 0.3.0 install"
    }
    Write-Host "  0.3.0 installed (version='$oldVer', platform-pkg-count=$($oldPlatDirs.Count))"

    & npm install -g --offline --no-audit --no-fund $rootTarball
    if ($LASTEXITCODE -ne 0) {
        throw "Upgrade install of $($pkgJson.version) tarball failed with exit code $LASTEXITCODE"
    }

    Assert-DirectExeShims $prefixUpgrade
    $upCmdOut = Invoke-NoNodeCheck 'cmd.exe' "/c `"`"$upCmd`" --version`"" $expectedVersion
    $upPs1Out = Invoke-Ps1NoNodeCheck $upPs1 $expectedVersion
    $remainingPlatDirs = @(Get-ChildItem -LiteralPath (Join-Path $prefixUpgrade 'node_modules') -Recurse -Directory -Filter 'rtt-win32-x64' -ErrorAction SilentlyContinue)
    if ($remainingPlatDirs.Count -gt 0) {
        throw "Stale platform package still present after upgrade: $($remainingPlatDirs.FullName -join ', ')"
    }
    Write-Host "  [PASS 5/5] Upgrade 0.3.0 -> $upCmdOut / $upPs1Out succeeded; direct exe shims verified; @bitefoundry/rtt-win32-x64 removed" -ForegroundColor Green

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
