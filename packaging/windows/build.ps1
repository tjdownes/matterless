# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Package the release build for Windows (spec 072 phase 1b): dist/matterless-<version>-windows-x86_64.msi, the portable .zip and SHA256SUMS-windows,
# plus dist/test/ with a copy of the msi one patch version higher (only used by test-install.ps1 to prove the major upgrade; never published).
# Run from the repository root after `cargo build --release -p matterless --locked`, with the WiX CLI (`wix`) on the PATH.
$ErrorActionPreference = 'Stop'
$root = (Get-Location).Path
$exe = Join-Path $root 'target\release\matterless.exe'
if (-not (Test-Path $exe)) { throw "no $exe: build the release first" }

# Cargo.toml's package version. An MSI version is numeric major.minor.patch (major and minor below 256), so a pre-release suffix is dropped.
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$msiVersion = ($version -split '-')[0]
if ($msiVersion -notmatch '^(\d+)\.(\d+)\.(\d+)$' -or [int]$Matches[1] -gt 255 -or [int]$Matches[2] -gt 255) { throw "version $version cannot be an MSI version" }
$newer = "$($Matches[1]).$($Matches[2]).$([int]$Matches[3] + 1)"

$name = "matterless-$version-windows-x86_64"
Remove-Item dist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory dist\test, "dist\$name" | Out-Null

foreach ($v in @(@{ Version = $msiVersion; Out = "dist\$name.msi" }, @{ Version = $newer; Out = "dist\test\matterless-newer.msi" })) {
    wix build packaging\windows\matterless.wxs -arch x64 -d "Version=$($v.Version)" -d "Root=$root" -o $v.Out
    if ($LASTEXITCODE -ne 0) { throw "wix build failed for $($v.Out)" }
}

# The portable build: the exe and the licence notices, no installer, nothing written outside its own folder
Copy-Item $exe, LICENSE, THIRD-PARTY-NOTICES.md "dist\$name"
Compress-Archive -Path "dist\$name" -DestinationPath "dist\$name.zip"
Remove-Item "dist\$name" -Recurse

# sha256sum format (hash, two spaces, name; lower case) so `sha256sum -c` works on any system
Get-ChildItem dist -File | Sort-Object Name | ForEach-Object { "$((Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower())  $($_.Name)" } |
    Set-Content dist\SHA256SUMS-windows -Encoding ascii
Get-Content dist\SHA256SUMS-windows
