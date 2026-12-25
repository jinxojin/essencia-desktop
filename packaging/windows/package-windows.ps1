# ---------------------------------------------------------------------------
# Essencia - Windows release packager (packaging/windows).
#
# Stages essencia-<version>-windows-x86_64/ with essencia.exe, LICENSE,
# THIRD_PARTY_NOTICES.md, and README-WINDOWS.txt, compresses it into
# <OutDir>/essencia-<version>-windows-x86_64.zip, and verifies every required
# entry exists inside the archive.
#
# Usage:
#   ./packaging/windows/package-windows.ps1 -Version 0.1.0 -Binary target/release/essencia.exe [-OutDir dist]
# ---------------------------------------------------------------------------
[CmdletBinding()]
param(
    [Parameter(Mandatory = $false)]
    [string]$Version = '',

    [Parameter(Mandatory = $false)]
    [string]$Binary = '',

    [Parameter(Mandatory = $false)]
    [string]$OutDir = 'dist'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$Root = (Resolve-Path (Join-Path $ScriptDir '..\..')).Path

if ([string]::IsNullOrWhiteSpace($Version)) {
    $CargoToml = Join-Path $Root 'Cargo.toml'
    $Match = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if ($null -eq $Match) {
        throw "Could not derive version from $CargoToml"
    }
    $Version = $Match.Matches[0].Groups[1].Value
}

if ($Version -notmatch '^[A-Za-z0-9._+-]+$') {
    throw "Invalid version string: $Version"
}

if ([string]::IsNullOrWhiteSpace($Binary)) {
    $Binary = Join-Path $Root 'target\release\essencia.exe'
}

if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
    throw "Binary not found: $Binary"
}

$LicensePath = Join-Path $Root 'LICENSE'
$NoticesPath = Join-Path $Root 'THIRD_PARTY_NOTICES.md'
$ReadmePath = Join-Path $ScriptDir 'README-WINDOWS.txt'

foreach ($RequiredFile in @($LicensePath, $NoticesPath, $ReadmePath)) {
    if (-not (Test-Path -LiteralPath $RequiredFile -PathType Leaf)) {
        throw "Required packaging file not found: $RequiredFile"
    }
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDirAbs = (Resolve-Path -LiteralPath $OutDir).Path

$StageName = "essencia-$Version-windows-x86_64"
$StageDir = Join-Path $OutDirAbs $StageName
if (Test-Path -LiteralPath $StageDir) {
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item -LiteralPath $Binary -Destination (Join-Path $StageDir 'essencia.exe')
Copy-Item -LiteralPath $LicensePath -Destination (Join-Path $StageDir 'LICENSE')
Copy-Item -LiteralPath $NoticesPath -Destination (Join-Path $StageDir 'THIRD_PARTY_NOTICES.md')
Copy-Item -LiteralPath $ReadmePath -Destination (Join-Path $StageDir 'README-WINDOWS.txt')

$ZipName = "$StageName.zip"
$ZipPath = Join-Path $OutDirAbs $ZipName
if (Test-Path -LiteralPath $ZipPath) {
    Remove-Item -LiteralPath $ZipPath -Force
}

Compress-Archive -Path $StageDir -DestinationPath $ZipPath -Force

if (-not (Test-Path -LiteralPath $ZipPath -PathType Leaf)) {
    throw "Archive was not created: $ZipPath"
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$Archive = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
try {
    # Normalize directory separators so checks match both Windows PowerShell 5.1 (\) and pwsh 7 (/).
    $Entries = @($Archive.Entries | ForEach-Object { $_.FullName -replace '\\', '/' })
}
finally {
    $Archive.Dispose()
}

$RequiredEntries = @(
    "$StageName/essencia.exe",
    "$StageName/LICENSE",
    "$StageName/THIRD_PARTY_NOTICES.md",
    "$StageName/README-WINDOWS.txt"
)

foreach ($Entry in $RequiredEntries) {
    if ($Entries -notcontains $Entry) {
        throw "Missing '$Entry' in $ZipName. Found: $($Entries -join ', ')"
    }
}

$SizeMB = [Math]::Round((Get-Item -LiteralPath $ZipPath).Length / 1MB, 2)
Write-Host "Wrote $ZipPath ($SizeMB MB)"
