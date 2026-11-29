#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Runs RTT workspace quality gates (C-QA): rustfmt, clippy (-D warnings), and cargo test.
.DESCRIPTION
    Exits with a non-zero exit code if any step fails.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $repoRoot
try {
    $steps = @(
        @{ Name = 'cargo fmt --check'; Cmd = 'cargo'; Args = @('fmt', '--check') },
        @{ Name = 'cargo clippy --workspace --all-targets -- -D warnings'; Cmd = 'cargo'; Args = @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings') },
        @{ Name = 'cargo test --workspace'; Cmd = 'cargo'; Args = @('test', '--workspace') },
        @{ Name = 'node scripts/sync-version.mjs --check'; Cmd = 'node'; Args = @('scripts/sync-version.mjs', '--check') },
        @{ Name = 'node scripts/check-hangul.mjs'; Cmd = 'node'; Args = @('scripts/check-hangul.mjs') },
        @{ Name = 'node scripts/check-deps.mjs'; Cmd = 'node'; Args = @('scripts/check-deps.mjs') }
    )

    foreach ($step in $steps) {
        Write-Host "==> $($step.Name)" -ForegroundColor Cyan
        & $step.Cmd @($step.Args)
        if ($LASTEXITCODE -ne 0) {
            Write-Error "FAILED ($LASTEXITCODE): $($step.Name)"
            exit $LASTEXITCODE
        }
    }

    Write-Host 'ALL CHECKS PASSED' -ForegroundColor Green
    exit 0
}
finally {
    Pop-Location
}
