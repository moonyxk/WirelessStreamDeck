[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet("msi", "portable-zip")]
    [string]$Format,
    [Parameter(Mandatory)]
    [ValidateSet("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")]
    [string]$Target,
    [string]$OutputDirectory = "dist"
)

$ErrorActionPreference = "Stop"

$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$Version = (Get-Content (Join-Path $RepositoryRoot "version.txt") -Raw).Trim()
$Binary = Join-Path $RepositoryRoot "target\$Target\release\wireless-stream-deck.exe"
$OutputDirectory = Join-Path $RepositoryRoot $OutputDirectory
$HostTarget = (& rustc -vV | Select-String "^host: ").Line.Substring(6)

if (-not (Test-Path -PathType Leaf $Binary) -and $Target -eq $HostTarget) {
    $Binary = Join-Path $RepositoryRoot "target\release\wireless-stream-deck.exe"
}
if (-not (Test-Path -PathType Leaf $Binary)) {
    throw "Release binary not found: $Binary"
}

New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null

if ($Target -eq "x86_64-pc-windows-msvc") {
    $PackageArchitecture = "x64"
    $WixArchitecture = "x64"
}
else {
    $PackageArchitecture = "arm64"
    $WixArchitecture = "arm64"
}
$Stem = "wireless-stream-deck-v$Version-$Target"

switch ($Format) {
    "portable-zip" {
        $Staging = Join-Path $OutputDirectory "portable-windows-$PackageArchitecture"
        $PackageDirectory = Join-Path $Staging $Stem
        if (Test-Path $Staging) {
            Remove-Item -Recurse -Force $Staging
        }
        New-Item -ItemType Directory -Path $PackageDirectory | Out-Null

        Copy-Item $Binary (Join-Path $PackageDirectory "wireless-stream-deck.exe")
        Set-Content -NoNewline -Path (Join-Path $PackageDirectory "wireless-stream-deck-portable.txt") -Value "wireless-stream-deck-portable-v1"
        Copy-Item (Join-Path $RepositoryRoot "README.md") $PackageDirectory
        Copy-Item (Join-Path $RepositoryRoot "LICENSE-MIT") $PackageDirectory
        Copy-Item (Join-Path $RepositoryRoot "LICENSE-APACHE") $PackageDirectory
        Copy-Item (Join-Path $RepositoryRoot "licenses") $PackageDirectory -Recurse

        $Archive = Join-Path $OutputDirectory "$Stem.zip"
        if (Test-Path $Archive) {
            Remove-Item -Force $Archive
        }
        Compress-Archive -Path $PackageDirectory -DestinationPath $Archive
        Remove-Item -Recurse -Force $Staging
        Write-Host "created $Archive"
    }
    "msi" {
        $Msi = Join-Path $OutputDirectory "$Stem.msi"
        & wix build `
            -arch $WixArchitecture `
            -d "BinaryPath=$Binary" `
            -d "RootPath=$RepositoryRoot" `
            -pdbtype none `
            -o $Msi `
            (Join-Path $PSScriptRoot "main.wxs")
        if ($LASTEXITCODE -ne 0) {
            throw "WiX failed with exit code $LASTEXITCODE"
        }
        Write-Host "created $Msi"
    }
}
