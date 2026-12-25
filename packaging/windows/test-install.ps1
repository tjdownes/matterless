# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 TJ Downes
#
# Install, upgrade and uninstall the msi silently, for the current user, and check what it leaves (spec 072 phase 1b). Runs on a CI runner or
# a test machine, never on a machine you care about. Usage: test-install.ps1 -Msi <msi> -NewerMsi <msi with a higher version>
# -FailingMsi <the same, built to fail at its last step>
param([Parameter(Mandatory)][string]$Msi, [Parameter(Mandatory)][string]$NewerMsi, [Parameter(Mandatory)][string]$FailingMsi)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\matterless'
$link = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\matterless.lnk'
$logs = New-Item -ItemType Directory -Force (Join-Path (Split-Path $Msi) 'logs')

function Invoke-Msi($flag, $file, $log, $extra = @(), $expect = 0) {
    $p = Start-Process msiexec.exe -ArgumentList (@($flag, "`"$((Resolve-Path $file).Path)`"", '/qn', '/l*v', "`"$(Join-Path $logs $log)`"") + $extra) -Wait -PassThru
    if ($p.ExitCode -ne $expect) { throw "msiexec $flag $file exited with $($p.ExitCode), not $expect (see logs/$log)" }
}
# Every Add/Remove Programs entry of ours: per-user (HKCU) and, in case the package went per machine by mistake, HKLM (both views)
$arpRoots = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
function Uninstall-Entries { foreach ($root in $arpRoots) { Get-ChildItem $root -ErrorAction SilentlyContinue | ForEach-Object {
    $p = Get-ItemProperty $_.PSPath; if ($p.DisplayName -eq 'matterless') { $p | Add-Member -NotePropertyName Root -NotePropertyValue $root -PassThru } } } }
function Show-Entries($entries) { foreach ($e in $entries) { "  entry: $($e.Root)\$($e.PSChildName) DisplayName=$($e.DisplayName) DisplayVersion=$($e.DisplayVersion)" } }
function Assert($ok, $what) { if (-not $ok) { throw "FAILED: $what" } ; "ok: $what" }
# Windows reports every start of matterless.exe, also of one that ends at once (a runner has no real screen); needs an administrator. The msi
# log cannot tell: for an action that is not waited for it says "Return value 0" (seen on 2026-12-25), its word for "not executed".
Register-CimIndicationEvent -Query "SELECT * FROM Win32_ProcessStartTrace WHERE ProcessName LIKE 'matterless.%'" -SourceIdentifier app
function App-Started($seconds) {
    $e = Wait-Event -SourceIdentifier app -Timeout $seconds
    Get-Event -SourceIdentifier app -ErrorAction SilentlyContinue | Remove-Event
    $null -ne $e
}

Invoke-Msi '/i' $Msi 'install.log'
Assert (Test-Path "$dir\matterless.exe") 'matterless.exe is in %LOCALAPPDATA%\Programs\matterless'
Assert ((Test-Path "$dir\LICENSE") -and (Test-Path "$dir\THIRD-PARTY-NOTICES.md")) 'LICENSE and THIRD-PARTY-NOTICES.md are next to the exe'
Assert (Test-Path "$dir\matterless-latex.exe") 'the formula helper is next to the exe'
Assert (-not (Test-Path "$dir\video-helper.exe")) 'no video helper'
Assert (Test-Path $link) 'Start-menu shortcut'
Assert ((Get-ItemProperty 'HKCU:\Software\Classes\mattermost\shell\open\command').'(default)' -eq "`"$dir\matterless.exe`" `"%1`"") 'mattermost:// is registered for this user'
Assert ($null -ne (Get-ItemProperty 'HKCU:\Software\Classes\mattermost').'URL Protocol') 'mattermost:// has the URL Protocol value'
Assert (-not (App-Started 10)) 'an install by hand does not start the app'
$p = Start-Process "$dir\matterless.exe" '--self-check' -Wait -PassThru
Assert ($p.ExitCode -eq 0) 'the installed app runs (--self-check)'
Assert (App-Started 30) 'and its start is noticed, so the checks around this one mean something'
$old = @(Uninstall-Entries)
Show-Entries $old
Assert ($old.Count -eq 1) 'one uninstall entry'
# On an elevated CI runner Windows Installer registers the Add/Remove Programs entry under HKLM even for a per-user package; for a normal (non-admin) user it is HKCU. Either is fine here: what matters is one entry, and none after uninstall.
"  (the entry is under $($old[0].Root))"

# An update that fails after the old version was removed and the new files were copied: everything of the old version is back
$exe = (Get-FileHash "$dir\matterless.exe").Hash
Invoke-Msi '/i' $FailingMsi 'failed-upgrade.log' 'MATTERLESS_START=1' 1603
$log = Join-Path $logs 'failed-upgrade.log'
Assert (Select-String -Path $log -Pattern 'CustomAction FailForTest returned actual error code 1' -Quiet) 'the update got as far as its last step, which failed'
Assert (-not (App-Started 10)) 'a failed update starts nothing'
Assert ((Test-Path "$dir\matterless.exe") -and (Get-FileHash "$dir\matterless.exe").Hash -eq $exe) 'matterless.exe is still there after a failed update'
Assert (Test-Path "$dir\matterless-latex.exe") 'and the formula helper'
Assert ((Test-Path $link) -and (Test-Path 'HKCU:\Software\Classes\mattermost\shell\open\command')) 'and the shortcut and the mattermost:// registration'
$kept = @(Uninstall-Entries)
Show-Entries $kept
Assert ($kept.Count -eq 1 -and $kept[0].PSChildName -eq $old[0].PSChildName) 'the old version is the one installed'

# As the app's updater does it (msi_args in src/update_install.rs, with /qb): the new version is started
Invoke-Msi '/i' $NewerMsi 'upgrade.log' 'MATTERLESS_START=1'
Assert (App-Started 60) 'an update starts the app'
Get-Process matterless -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill(); [void]$_.WaitForExit(30000) } # it may have ended by itself: a runner has no real screen
$new = @(Uninstall-Entries)
Show-Entries $new
Assert ($new.Count -eq 1) 'the newer msi replaced the older one (one uninstall entry)'
Assert ([version]$new[0].DisplayVersion -gt [version]$old[0].DisplayVersion) "version went from $($old[0].DisplayVersion) to $($new[0].DisplayVersion)"
Assert ((Test-Path "$dir\matterless.exe") -and (Test-Path "$dir\matterless-latex.exe")) 'both programs still installed after the upgrade'
Assert (Test-Path 'HKCU:\Software\Classes\mattermost\shell\open\command') 'mattermost:// still registered after the upgrade'

Invoke-Msi '/x' $NewerMsi 'uninstall.log'
Assert (-not (Test-Path $dir)) 'install folder removed'
Assert (-not (Test-Path $link)) 'Start-menu shortcut removed'
Assert (-not (Test-Path 'HKCU:\Software\matterless')) 'HKCU\Software\matterless removed'
Assert (-not (Test-Path 'HKCU:\Software\Classes\mattermost')) 'mattermost:// registration removed'
Assert (@(Uninstall-Entries).Count -eq 0) 'no uninstall entry left'
