# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Install, upgrade and uninstall the msi silently, for the current user, and check what it leaves (spec 072 phase 1b). Runs on a CI runner or
# a test machine, never on a machine you care about. Usage: test-install.ps1 -Msi <msi> -NewerMsi <msi with a higher version>
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$NewerMsi)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\matterless'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\matterless.lnk'
$scheme = 'HKCU:\Software\Classes\mattermost'
$logs = New-Item -ItemType Directory -Force (Join-Path (Split-Path $Msi) 'logs')

function Invoke-Msi($flag, $file, $log) {
    $p = Start-Process msiexec.exe -ArgumentList $flag, "`"$((Resolve-Path $file).Path)`"", '/qn', '/l*v', "`"$(Join-Path $logs $log)`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "msiexec $flag $file exited with $($p.ExitCode) (see logs/$log)" }
}
function Uninstall-Entries { Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
    Where-Object { (Get-ItemProperty $_.PSPath).DisplayName -eq 'matterless' } | ForEach-Object { Get-ItemProperty $_.PSPath } }
function Assert($ok, $what) { if (-not $ok) { throw "FAILED: $what" } ; "ok: $what" }

Invoke-Msi '/i' $Msi 'install.log'
Assert (Test-Path "$dir\matterless.exe") 'matterless.exe is in %LOCALAPPDATA%\Programs\matterless'
Assert ((Test-Path "$dir\LICENSE") -and (Test-Path "$dir\THIRD-PARTY-NOTICES.md")) 'LICENSE and THIRD-PARTY-NOTICES.md are next to the exe'
Assert (-not (Test-Path "$dir\video-helper.exe")) 'no video helper'
Assert (Test-Path $link) 'Start-menu shortcut'
Assert ((Get-ItemProperty "$scheme\shell\open\command").'(default)' -eq "`"$dir\matterless.exe`" `"%1`"") 'mattermost:// opens matterless.exe "%1"'
Assert ($null -ne (Get-ItemProperty $scheme).'URL Protocol') 'URL Protocol value is set'
$old = @(Uninstall-Entries)
Assert ($old.Count -eq 1) 'one uninstall entry (HKCU, no admin)'

Invoke-Msi '/i' $NewerMsi 'upgrade.log'
$new = @(Uninstall-Entries)
Assert ($new.Count -eq 1) 'the newer msi replaced the older one (one uninstall entry)'
Assert ([version]$new[0].DisplayVersion -gt [version]$old[0].DisplayVersion) "version went from $($old[0].DisplayVersion) to $($new[0].DisplayVersion)"
Assert (Test-Path "$dir\matterless.exe") 'exe still installed after the upgrade'

Invoke-Msi '/x' $NewerMsi 'uninstall.log'
Assert (-not (Test-Path $dir)) 'install folder removed'
Assert (-not (Test-Path $link)) 'Start-menu shortcut removed'
Assert (-not (Test-Path $scheme)) 'mattermost:// registry key removed'
Assert (@(Uninstall-Entries).Count -eq 0) 'no uninstall entry left'
