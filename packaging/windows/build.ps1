# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Package the release build for Windows (spec 072 phase 1b): dist/matterless-<version>-windows-x86_64.msi, the portable .zip and SHA256SUMS-windows,
# plus dist/test/ with two copies of the msi one patch version higher, one of which always fails (only used by test-install.ps1 to prove the
# major upgrade and its rollback; never published).
# Run from the repository root after `cargo build --release -p matterless -p latex-helper --locked`, with the WiX CLI (`wix`) on the PATH.
$ErrorActionPreference = 'Stop'
$root = (Get-Location).Path
$exe = Join-Path $root 'target\release\matterless.exe'
$latex = Join-Path $root 'target\release\matterless-latex.exe' # draws formulas; the app looks for it next to itself
foreach ($f in $exe, $latex) { if (-not (Test-Path $f)) { throw "no ${f}: build the release first" } }

# Cargo.toml's [package] version (the first `version =` after the [package] line). An MSI version is numeric major.minor.patch (major and
# minor below 256, patch below 65535 so the test msi can add one), so a pre-release suffix is dropped.
$pkg = ((Get-Content Cargo.toml -Raw) -split '(?m)^\[package\]\s*$')[1]
$version = [regex]::Match($pkg, '(?m)^version = "([^"]+)"').Groups[1].Value
$msiVersion = ($version -split '-')[0]
if ($msiVersion -notmatch '^(\d+)\.(\d+)\.(\d+)$' -or [int]$Matches[1] -gt 255 -or [int]$Matches[2] -gt 255 -or [int]$Matches[3] -ge 65535) { throw "version '$version' cannot be an MSI version" }
$newer = "$($Matches[1]).$($Matches[2]).$([int]$Matches[3] + 1)"

$name = "matterless-$version-windows-x86_64"
Remove-Item dist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory dist\test, "dist\$name" | Out-Null

foreach ($v in @(
        @{ Version = $msiVersion; Out = "dist\$name.msi"; More = @() }
        @{ Version = $newer; Out = "dist\test\matterless-newer.msi"; More = @() }
        @{ Version = $newer; Out = "dist\test\matterless-failing.msi"; More = @('-d', 'FailForTest=1') })) {
    $more = $v.More
    wix build packaging\windows\matterless.wxs -arch x64 -d "Version=$($v.Version)" -d "Root=$root" @more -o $v.Out
    if ($LASTEXITCODE -ne 0) { throw "wix build failed for $($v.Out)" }
}

# The portable build: the two programs and the licence notices, no installer, nothing written outside its own folder
Copy-Item $exe, $latex, LICENSE, THIRD-PARTY-NOTICES.md "dist\$name"
Compress-Archive -Path "dist\$name" -DestinationPath "dist\$name.zip"
Remove-Item "dist\$name" -Recurse

# sha256sum format (lower case hash, two spaces, name, LF line ends, no BOM) so `sha256sum -c` works on Linux; Set-Content would write CRLF
$lines = Get-ChildItem dist -File | Where-Object { $_.Extension -in '.msi', '.zip' } | Sort-Object Name | ForEach-Object { "$((Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower())  $($_.Name)" }
$sums = (($lines -join "`n") + "`n")
[IO.File]::WriteAllText((Join-Path $root 'dist\SHA256SUMS-windows'), $sums, [Text.UTF8Encoding]::new($false))
Write-Host $sums
