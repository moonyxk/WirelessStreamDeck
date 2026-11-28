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

switch ($Format) {
    "portable-zip" {
        $Staging = Join-Path $OutputDirectory "portable-windows-$PackageArchitecture"
        if (Test-Path $Staging) {
            Remove-Item -Recurse -Force $Staging
        }
        New-Item -ItemType Directory -Path $Staging | Out-Null

        Copy-Item $Binary (Join-Path $Staging "wireless-stream-deck.exe")
        Copy-Item (Join-Path $RepositoryRoot "README.md") $Staging
        Copy-Item (Join-Path $RepositoryRoot "LICENSE-MIT") $Staging
        Copy-Item (Join-Path $RepositoryRoot "LICENSE-APACHE") $Staging
        Copy-Item (Join-Path $RepositoryRoot "licenses") $Staging -Recurse

        $Archive = Join-Path $OutputDirectory "wireless-stream-deck-$Version-windows-$PackageArchitecture-portable.zip"
        if (Test-Path $Archive) {
            Remove-Item -Force $Archive
        }
        Compress-Archive -Path (Join-Path $Staging "*") -DestinationPath $Archive
        Remove-Item -Recurse -Force $Staging
        Write-Host "created $Archive"
    }
    "msi" {
        $Msi = Join-Path $OutputDirectory "wireless-stream-deck-$Version-windows-$PackageArchitecture.msi"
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
