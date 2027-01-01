# What the installer must refuse, the uninstaller that waits for Lumen to close,
# and the two languages (.github/workflows/windows-installer-check.yml). Fails
# when a case does; guards.txt says what each one found.
. $PSScriptRoot\lib.ps1
Start-Report 'guards'
$seed = '%USERPROFILE%\bin;C:\Tools'
Get-Process lumen -ErrorAction Ignore | Stop-Process -Force
# The upgrade check ends with Lumen installed, in a folder of its own.
foreach ($left in @(Apps-Entries)) {
  Start-Process $left.Uninstall.Trim('"') -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait
  Start-Sleep 2
}
if ((@(Apps-Entries)).Count -or (Test-Path $record)) { throw 'A Lumen is still installed' }
Set-User-Path $seed 'ExpandString'

# Nothing of a refused install may be left behind.
function Nothing-Written($what) {
  Check "$what writes no record" (-not (Test-Path $record))
  Check "$what leaves PATH alone ($(User-Path))" ((User-Path) -eq $seed)
  Check "$what makes no Start menu shortcut" (-not (Test-Path $startLink))
  Check "$what lists nothing in Apps & features" ((@(Apps-Entries)).Count -eq 0)
}

# A ; in the folder would cut its PATH entry in two.
$split = 'C:\t\a;b\Lumen'
$code = Try-Setup 'guards-semicolon.log' @("/DIR=`"$split`"")
Check "A folder with a ; is refused (exit code $code)" ($code -ne 0)
Check 'It is not created' (-not (Test-Path -LiteralPath "$split\lumen.exe"))
Nothing-Written 'A folder with a ;'

# A lumen.exe that no Lumen install put there.
$theirs = 'C:\t\theirs'
New-Item -Force -ItemType Directory $theirs | Out-Null
Set-Content "$theirs\lumen.exe" 'another program'
$hash = (Get-FileHash "$theirs\lumen.exe").Hash
$code = Try-Setup 'guards-foreign.log' @("/DIR=$theirs")
Check "A folder with another program's lumen.exe is refused (exit code $code)" ($code -ne 0)
Check 'That file is untouched, and alone' (((Get-FileHash "$theirs\lumen.exe").Hash -eq $hash) -and ((Get-ChildItem $theirs).Count -eq 1))
Nothing-Written "Another program's lumen.exe"

# Two folders whose letters this PC's code page lacks are still two folders.
$theirs = 'C:\t\漢'
New-Item -Force -ItemType Directory $theirs, (Split-Path $record) | Out-Null
Set-Content "$theirs\lumen.exe" 'another program'
[IO.File]::WriteAllText($record, "dir=C:\t\字`nversion=0.7.0`n")
$code = Try-Setup 'guards-letters.log' @("/DIR=$theirs")
Check "A folder that only looks like Lumen's is refused (exit code $code)" (($code -ne 0) -and ((Get-FileHash "$theirs\lumen.exe").Hash -eq $hash))
Remove-Item -Force $record

# The first window: the language, English on this English Windows.
function Title-Of($more, $shot) {
  Start-Process (Setup-File) -ArgumentList $more
  $script:title = ''
  $null = Wait-Until {
    $script:title = (Get-Process 'lumen-v*-setup*' -ErrorAction Ignore | Where-Object MainWindowTitle | Select-Object -First 1).MainWindowTitle
    [bool]$script:title
  } 30
  Start-Sleep 2
  Shot $shot
  Get-Process 'lumen-v*-setup*' -ErrorAction Ignore | Stop-Process -Force
  Start-Sleep 1
  $script:title
}
$title = Title-Of @('/NORESTART') 'g1-language'
Check "The first window asks for the language ($title)" ($title -eq 'Select Setup Language')
$title = Title-Of @('/NORESTART', '/LANG=en') 'g2-english'
Check "The English wizard ($title)" ($title -like 'Setup - Lumen*')
$title = Title-Of @('/NORESTART', '/LANG=es') 'g3-spanish'
Check "The Spanish wizard ($title)" ($title -like 'Instalar - Lumen*')

# A Lumen.lnk of the user's own on the desktop, for a portable copy.
$l = $wscript.CreateShortcut($deskLink); $l.TargetPath = 'C:\t\new\lumen.exe'; $l.Save()
$hash = (Get-FileHash $deskLink).Hash

# Installed into the same folder a second time: Lumen's own exe is no other
# program's, wherever it is and however its letters are written.
$chosen = 'C:\t\Canción\Lumen'
Check 'It installs in a folder the user chose' ((Try-Setup 'guards-chosen.log' @("/DIR=$chosen")) -eq 0)
Remove-Item -Force $record
Check 'It installs over itself there, even with its record lost' ((Try-Setup 'guards-chosen-again.log' @('/DIR=C:\t\CANCIÓN\Lumen')) -eq 0)
$p = Start-Process "$chosen\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru -Wait
Start-Sleep 2
Check 'That one uninstalls whole' (-not (Test-Path $chosen))
Check "The user's own Lumen.lnk is untouched" ((Test-Path $deskLink) -and ((Get-FileHash $deskLink).Hash -eq $hash))
Remove-Item -Force $deskLink
Set-User-Path $seed 'ExpandString'

# Two Lumens open, as when Uninstall is pressed in one: nothing may go while any runs.
if ((Try-Setup 'guards-install.log' @('/LANG=es')) -ne 0) { throw 'The Spanish install failed: see guards-install.log' }

# Already installed, the folder page is skipped: the last check must refuse.
$path = User-Path
$code = Try-Setup 'guards-semicolon-again.log' @("/DIR=`"$split`"")
Check "A folder with a ; is refused over an install too (exit code $code)" (($code -ne 0) -and -not (Test-Path -LiteralPath "$split\lumen.exe"))
Check 'And that install stays' ((Test-Path $exe) -and (Get-Content -Raw $record).Contains("dir=$app") -and ((User-Path) -eq $path))

Add-Mesa
$first = Open-Exe $exe $s ''
$second = Start-Process $exe -ArgumentList $s -PassThru
Start-Sleep 5
$before = User-Path
$files = (Get-ChildItem $app).Name -join ';'
$code = Try-Uninstall 'guards-open.log'
Start-Sleep 2
Shot g4-still-open
Check 'Both Lumens were open and still are' ((-not $first.HasExited) -and (-not $second.HasExited))
Check "Uninstalling is refused while Lumen is open (exit code $code)" ($code -ne 0)
Check "Every file stays ($((Get-ChildItem $app).Name -join ';'))" (((Get-ChildItem $app).Name -join ';') -eq $files)
Check 'The record stays' (Test-Path $record)
Check 'PATH stays' (((User-Path) -eq $before) -and (Path-Has $before $app))
Check 'The Start menu shortcut stays' (Test-Path $startLink)
Check 'Folders still open in Lumen' ((Reg-Text "$classes\Directory\shell\open\command") -eq (Lumen-Command '%1'))
Check 'Apps & features still lists it' ((@(Apps-Entries)).Count -eq 1)

# The question itself, in the language of the install.
$asking = Start-Process "$app\unins000.exe" -ArgumentList '/VERYSILENT', '/NORESTART' -PassThru
Start-Sleep 8
Shot g5-close-lumen
Check 'It waits for an answer' (-not $asking.HasExited)
Keys '{ESC}'
Check 'Cancel ends it' ($asking.WaitForExit(10000))
Get-Process unins000, _unins* -ErrorAction Ignore | Stop-Process -Force
Check 'After Cancel everything stays' (((Get-ChildItem $app).Name -join ';') -eq $files -and (Test-Path $record) -and (Test-Path $startLink) -and ((User-Path) -eq $before) -and ((@(Apps-Entries)).Count -eq 1))

# A window from before an update runs from the exe the update button renamed:
# it counts as open too. An older one nobody runs, and a cut download, just go.
Stop-Process $second; $second.WaitForExit()
Rename-Item $exe 'lumen.exe.1.old'
Copy-Item "$app\lumen.exe.1.old" $exe
Set-Content "$app\lumen.exe.old" 'an older Lumen'
New-Item -ItemType Directory "$app\.lumen-update-1-0" | Out-Null
Set-Content "$app\.lumen-update-1-0\lumen.exe" 'half a download'
$code = Try-Uninstall 'guards-old-window.log'
Check "Uninstalling is refused while a Lumen from before an update is open (exit code $code)" (($code -ne 0) -and (Test-Path $exe) -and (Test-Path $record) -and -not $first.HasExited)

# One Lumen that closes a moment later, as the one that starts the uninstaller does.
$p = Start-Process "$app\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$out\guards-closing.log" -PassThru
Start-Sleep 1
Stop-Process $first; $first.WaitForExit()
$ended = $p.WaitForExit(60000)
Start-Sleep 2
Get-ChildItem "$app\*.dll" -ErrorAction Ignore | Remove-Item -Force
Check "It waits for a Lumen that is closing, then uninstalls (exit code $($p.ExitCode))" ($ended -and ($p.ExitCode -eq 0))
Check "Lumen is gone ($((Get-ChildItem $app -ErrorAction Ignore).Name -join ';'))" ((-not (Test-Path $exe)) -and (-not (Test-Path "$app\unins000.exe")))
Check 'So are the exes an update replaced and its cut download' (-not (Get-ChildItem $app -Force -ErrorAction Ignore))
Check 'So are its record and its entry' ((-not (Test-Path $record)) -and ((@(Apps-Entries)).Count -eq 0))
Check "PATH comes back ($(User-Path))" ((User-Path) -eq $seed)

# A file of the user's in use, named almost like a replaced exe, is not a Lumen
# that is open. Taken for one, the uninstaller would wait, ask, and with the
# question suppressed cancel: a failing exit code and everything still there.
Install-Silent 'guards-mine-install.log'
$mine = "$app\lumen.exe.mine.old"
Set-Content $mine 'the user''s'
$held = [IO.File]::Open($mine, 'Open', 'Read', 'None')
try {
  $code = Try-Uninstall 'guards-mine.log'
  Start-Sleep 2
} finally { $held.Close() }
Check "A user's own file in use does not stop the uninstall (exit code $code)" (($code -eq 0) -and -not (Test-Path $exe))
Check 'That file stays' (Test-Path $mine)
Remove-Item -Recurse -Force $app -ErrorAction Ignore

Finish-Report
