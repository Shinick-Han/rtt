#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Inspects a Windows PE executable's import table and fails if dynamic VC++ CRT DLLs are imported.
.DESCRIPTION
    Reads the PE32/PE32+ import directory (and delay-load import directory, if present),
    prints all imported DLL names, and exits with code 1 if any forbidden dynamic CRT DLL
    (VCRUNTIME140.dll, VCRUNTIME140_1.dll, MSVCP140.dll, api-ms-win-crt-*) is present.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$ExePath
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    Write-Error "File not found: $ExePath"
    exit 1
}

$resolved = (Resolve-Path -LiteralPath $ExePath).Path
$bytes = [System.IO.File]::ReadAllBytes($resolved)

if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
    Write-Error "Not a valid DOS/PE executable (missing MZ header): $resolved"
    exit 1
}

function Read-UInt16([byte[]]$buf, [int]$off) {
    return [System.BitConverter]::ToUInt16($buf, $off)
}

function Read-UInt32([byte[]]$buf, [int]$off) {
    return [System.BitConverter]::ToUInt32($buf, $off)
}

function Read-AsciiZ([byte[]]$buf, [int]$off) {
    $end = $off
    while ($end -lt $buf.Length -and $buf[$end] -ne 0) {
        $end++
    }
    return [System.Text.Encoding]::ASCII.GetString($buf, $off, $end - $off)
}

$peOffset = [int](Read-UInt32 $bytes 0x3C)
if ($peOffset -lt 0 -or ($peOffset + 24) -gt $bytes.Length) {
    Write-Error "Invalid PE header offset: $peOffset"
    exit 1
}
if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or
    $bytes[$peOffset + 2] -ne 0x00 -or $bytes[$peOffset + 3] -ne 0x00) {
    Write-Error "Missing PE signature at offset $peOffset"
    exit 1
}

$coffOffset = $peOffset + 4
$numSections = [int](Read-UInt16 $bytes ($coffOffset + 2))
$sizeOfOptHeader = [int](Read-UInt16 $bytes ($coffOffset + 16))
$optOffset = $coffOffset + 20

if (($optOffset + 2) -gt $bytes.Length) {
    Write-Error "Truncated PE optional header"
    exit 1
}

$magic = Read-UInt16 $bytes $optOffset
if ($magic -eq 0x10B) {
    # PE32
    $numRvaOffset = $optOffset + 92
    $dataDirOffset = $optOffset + 96
} elseif ($magic -eq 0x20B) {
    # PE32+
    $numRvaOffset = $optOffset + 108
    $dataDirOffset = $optOffset + 112
} else {
    Write-Error ("Unsupported PE optional header magic: 0x{0:X}" -f $magic)
    exit 1
}

$numDataDirs = [int](Read-UInt32 $bytes $numRvaOffset)

$sectionsOffset = $optOffset + $sizeOfOptHeader
$sections = @()
for ($i = 0; $i -lt $numSections; $i++) {
    $secOff = $sectionsOffset + ($i * 40)
    $vSize = [uint64](Read-UInt32 $bytes ($secOff + 8))
    $vAddr = [uint64](Read-UInt32 $bytes ($secOff + 12))
    $rawSize = [uint64](Read-UInt32 $bytes ($secOff + 16))
    $rawPtr = [uint64](Read-UInt32 $bytes ($secOff + 20))
    $span = if ($vSize -gt $rawSize) { $vSize } else { $rawSize }
    $sections += [PSCustomObject]@{
        VirtualAddress = $vAddr
        Span           = $span
        RawPtr         = $rawPtr
    }
}

function Convert-RvaToOffset([uint64]$rva) {
    foreach ($sec in $sections) {
        if ($rva -ge $sec.VirtualAddress -and $rva -lt ($sec.VirtualAddress + $sec.Span)) {
            $off = $sec.RawPtr + ($rva - $sec.VirtualAddress)
            if ($off -lt [uint64]$bytes.Length) {
                return [int]$off
            }
        }
    }
    return -1
}

$imports = New-Object System.Collections.Generic.List[string]

# Data Directory 1: Import Table (IMAGE_IMPORT_DESCRIPTOR = 20 bytes)
if ($numDataDirs -gt 1) {
    $impRva = [uint64](Read-UInt32 $bytes ($dataDirOffset + 8))
    $impSize = [uint64](Read-UInt32 $bytes ($dataDirOffset + 12))
    if ($impRva -ne 0 -and $impSize -ne 0) {
        $off = Convert-RvaToOffset $impRva
        if ($off -lt 0) {
            Write-Error ("Failed to map Import Table RVA 0x{0:X} to file offset" -f $impRva)
            exit 1
        }
        while (($off + 20) -le $bytes.Length) {
            $origFirstThunk = Read-UInt32 $bytes $off
            $timeDateStamp = Read-UInt32 $bytes ($off + 4)
            $forwarderChain = Read-UInt32 $bytes ($off + 8)
            $nameRva = [uint64](Read-UInt32 $bytes ($off + 12))
            $firstThunk = Read-UInt32 $bytes ($off + 16)
            if ($origFirstThunk -eq 0 -and $timeDateStamp -eq 0 -and $forwarderChain -eq 0 -and $nameRva -eq 0 -and $firstThunk -eq 0) {
                break
            }
            if ($nameRva -ne 0) {
                $nameOff = Convert-RvaToOffset $nameRva
                if ($nameOff -ge 0) {
                    $dll = Read-AsciiZ $bytes $nameOff
                    if ($dll) {
                        $imports.Add($dll)
                    }
                }
            }
            $off += 20
        }
    }
}

# Data Directory 13: Delay-Load Import Table (IMAGE_DELAYLOAD_DESCRIPTOR = 32 bytes)
if ($numDataDirs -gt 13) {
    $delayRva = [uint64](Read-UInt32 $bytes ($dataDirOffset + (13 * 8)))
    $delaySize = [uint64](Read-UInt32 $bytes ($dataDirOffset + (13 * 8) + 4))
    if ($delayRva -ne 0 -and $delaySize -ne 0) {
        $off = Convert-RvaToOffset $delayRva
        if ($off -ge 0) {
            while (($off + 32) -le $bytes.Length) {
                $attrs = Read-UInt32 $bytes $off
                $dllNameRva = [uint64](Read-UInt32 $bytes ($off + 4))
                $modHandleRva = Read-UInt32 $bytes ($off + 8)
                $iatRva = Read-UInt32 $bytes ($off + 12)
                if ($attrs -eq 0 -and $dllNameRva -eq 0 -and $modHandleRva -eq 0 -and $iatRva -eq 0) {
                    break
                }
                if ($dllNameRva -ne 0) {
                    $nameOff = Convert-RvaToOffset $dllNameRva
                    if ($nameOff -ge 0) {
                        $dll = Read-AsciiZ $bytes $nameOff
                        if ($dll) {
                            $imports.Add($dll)
                        }
                    }
                }
                $off += 32
            }
        }
    }
}

$uniqueImports = $imports | Sort-Object -Unique
foreach ($dll in $uniqueImports) {
    Write-Output $dll
}

$forbidden = @()
foreach ($dll in $uniqueImports) {
    $lower = $dll.ToLowerInvariant()
    if ($lower -eq 'vcruntime140.dll' -or
        $lower -eq 'vcruntime140_1.dll' -or
        $lower -eq 'msvcp140.dll' -or
        $lower -like 'api-ms-win-crt-*') {
        $forbidden += $dll
    }
}

if ($forbidden.Count -gt 0) {
    Write-Error ("Forbidden dynamic CRT import(s) found: " + ($forbidden -join ', '))
    exit 1
}

exit 0
