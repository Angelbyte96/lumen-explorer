# Upgrades a script-style install, the one the PowerShell script of ADR 0003
# made (src/setup/windows.rs), to the installer's (%LOCALAPPDATA%\Programs\Lumen):
# one install is left, the settings and the user's own files stay, and a switch
# the old install had off stays off (.github/workflows/windows-installer-check.yml).
# Fails when a case does; upgrade.txt says what each one found.
. $PSScriptRoot\lib.ps1
$version = Lumen-Version
$oldVersion = '0.7.0'
Start-Report 'upgrade'
Note "Lumen $version over an old $oldVersion install in $legacy"

$oldExe = "$legacy\lumen.exe"
$seed = '%USERPROFILE%\bin;C:\Tools'
$command = (Quoted $oldExe) + ' "%1"'

# Nothing of this must be here yet.
foreach ($path in @($app, $legacy)) { if (Test-Path $path) { throw "$path exists before the upgrade" } }
if (Test-Path $record) { throw "$record exists before the upgrade" }

# The old install, as the script writes it: its exe in %LOCALAPPDATA%\Lumen, its
# Start menu shortcut, its Apps & features entry, PATH line, folder default,
# right-click entries and record. The desktop shortcut stays off on purpose.
New-Item -Force -ItemType Directory $legacy | Out-Null
Copy-Item C:\t\new\lumen.exe $oldExe
New-Item -Force -ItemType Directory (Split-Path $startLink) | Out-Null
$link = $wscript.CreateShortcut($startLink)
$link.TargetPath = $oldExe; $link.WorkingDirectory = $legacy; $link.IconLocation = "$oldExe,0"; $link.Description = 'Lumen'; $link.Save()
$entry = "$uninstallRoot\Lumen"
Reg-Write $entry 'DisplayName' 'Lumen'
Reg-Write $entry 'DisplayVersion' $oldVersion
Reg-Write $entry 'Publisher' 'Lumen'
Reg-Write $entry 'DisplayIcon' $oldExe
Reg-Write $entry 'InstallLocation' $legacy
Reg-Write $entry 'UninstallString' "`"$oldExe`" --setup"
Reg-WriteDword $entry 'NoModify' 1
Reg-WriteDword $entry 'NoRepair' 1
Reg-WriteDword $entry 'EstimatedSize' 4096
Set-User-Path "$seed;$legacy" 'ExpandString'
# What the user made of that shortcut: a taskbar pin and a copy in a folder of the
# desktop, one with its own arguments and icon, and one of another program's.
$pins = "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
$copies = "$([Environment]::GetFolderPath('Desktop'))\Programas\Más"
New-Item -Force -ItemType Directory $pins, $copies | Out-Null
$pin = "$pins\Lumen.lnk"; $copy = "$copies\Lumen ñ.lnk"; $own = "$copies\Mine.lnk"; $foreign = "$copies\Other.lnk"
function Link-Make($file, $target, $arguments, $icon) {
  # Made with a plain name and then renamed: WScript.Shell cannot save every name.
  $made = "$env:TEMP\made.lnk"
  $l = $wscript.CreateShortcut($made)
  $l.TargetPath = $target; $l.WorkingDirectory = Split-Path $target; $l.Arguments = $arguments; $l.IconLocation = $icon; $l.Save()
  Move-Item -Force $made $file
}
Link-Make $pin $oldExe '' "$oldExe,0"
Link-Make $copy $oldExe '' "$oldExe,0"
Link-Make $own $oldExe '"C:\Windows"' 'C:\Windows\System32\shell32.dll,4'
Link-Make $foreign 'C:\Windows\notepad.exe' '' 'C:\Windows\notepad.exe,0'
$foreignHash = (Get-FileHash $foreign).Hash
# One deep in the desktop, a read-only one, and one Windows does not let change.
$deep = "$copies\1\2\3"; New-Item -Force -ItemType Directory $deep | Out-Null
Link-Make "$deep\Lumen.lnk" $oldExe '' "$oldExe,0"
$stuck = "$copies\Stuck.lnk"
Link-Make $stuck $oldExe '' "$oldExe,0"
icacls $stuck /deny "${env:USERNAME}:(WD,AD)" | Out-Null
# Neither does it this one, of a portable Lumen: not one to tell of.
$portable = "$copies\Lumen portable.lnk"
Link-Make $portable 'C:\t\new\lumen.exe' '' 'C:\t\new\lumen.exe,0'
icacls $portable /deny "${env:USERNAME}:(WD,AD)" | Out-Null
# Nor can this one be read: its name is enough.
$unread = "$copies\Lumen unread.lnk"
Link-Make $unread $oldExe '' "$oldExe,0"
icacls $unread /deny "${env:USERNAME}:(R,W)" | Out-Null
$readOnly = "$copies\ReadOnly.lnk"
Link-Make $readOnly $oldExe '' "$oldExe,0"
Set-ItemProperty $readOnly IsReadOnly $true
# A junction, which a folder of OneDrive looks like.
New-Item -Force -ItemType Directory C:\t\linked | Out-Null
New-Item -ItemType Junction -Path "$(Split-Path $copies)\Linked" -Target C:\t\linked | Out-Null
$linked = 'C:\t\linked\Lumen.lnk'
Link-Make $linked $oldExe '' "$oldExe,0"
$other = '"C:\Windows\notepad.exe" "%1"'
foreach ($kind in @('Directory', 'Drive')) {
  Reg-Write "$classes\$kind\shell" '' 'open'
  Reg-Write "$classes\$kind\shell\open\command" '' $command
  # What the script kept of the program that opened folders before Lumen.
  Reg-Write "Software\LumenSetup\$kind" '' 'open'
  Reg-Write "Software\LumenSetup\$kind\open\command" '' $other
}
Reg-Write "$classes\Directory\shell\OpenInLumen" 'MUIVerb' 'Open in Lumen'
Reg-Write "$classes\Directory\shell\OpenInLumen" 'Icon' $oldExe
Reg-Write "$classes\Directory\shell\OpenInLumen\command" '' $command
Reg-Write "$classes\Drive\shell\OpenInLumen" 'MUIVerb' 'Open in Lumen'
Reg-Write "$classes\Drive\shell\OpenInLumen\command" '' $command
Reg-Write "$explorerClsid\shell\opennewwindow\command" '' (Quoted $oldExe)
New-Item -Force -ItemType Directory (Split-Path $record) | Out-Null
Set-Content -Path $record -Value "dir=$legacy`r`nversion=$oldVersion"
# A file of the user's own in the old folder, and their settings.
Set-Content -Path "$legacy\mine.txt" -Value 'keep me'
New-Item -Force -ItemType Directory (Split-Path $cfg) | Out-Null
# The old Lumen is open while the installer runs, as it often will be.
Copy-Item C:\t\mesa\x\x64\*.dll $legacy
$running = Open-Exe $oldExe $s "language = spanish`nshow_file_extension = false"
Shot u1-old-install

Install-Silent 'upgrade-install.log'
Shot u2-upgraded
Check 'The old Lumen that was open was closed' $running.HasExited
if (!$running.HasExited) { Stop-Process $running; $running.WaitForExit() }
Get-ChildItem "$legacy\*.dll" | Remove-Item -Force

# One install: the new exe, and no copy of the old one anywhere.
Check "The install folder has the new exe" ((Test-Path $exe) -and ((Get-Item $exe).Length -gt 0))
Check 'The old exe is gone' (-not (Test-Path $oldExe))
Check 'The old folder stays for the file of the user in it' ((Test-Path $legacy) -and (((Get-ChildItem $legacy).Name -join ';') -eq 'mine.txt'))
Check "The user's file is untouched ($(Get-Content -Raw "$legacy\mine.txt"))" ((Get-Content -Raw "$legacy\mine.txt").Trim() -eq 'keep me')

# The shortcuts and the verbs point at the new exe, not the old one.
$start = Link-Get $startLink
Check "The Start menu shortcut starts the new exe ($($start.TargetPath))" ($start -and $start.TargetPath -eq $exe)
Check 'The desktop shortcut stays off, as the old install had it' (-not (Test-Path $deskLink))
foreach ($link in @($pin, $copy, $linked, "$deep\Lumen.lnk", $readOnly)) {
  $l = Link-Get $link
  Check "$link starts the new exe ($($l.TargetPath))" ($l.TargetPath -eq $exe)
  Check "It works in the new folder and has the new icon ($($l.WorkingDirectory) $($l.IconLocation))" (($l.WorkingDirectory -eq $app) -and ($l.IconLocation -eq "$exe,0"))
}
$l = Link-Get $own
Check "A shortcut of the user's keeps its arguments and icon ($($l.TargetPath) $($l.Arguments) $($l.IconLocation))" (($l.TargetPath -eq $exe) -and ($l.Arguments -eq '"C:\Windows"') -and ($l.IconLocation -like '*shell32.dll,4'))
Check 'The read-only one still is' (Get-ItemProperty $readOnly).IsReadOnly
$told = (Get-Content -Raw "$out\upgrade-install.log") -match '(?s)These shortcuts could not be changed.*?Deinitializing'
Check 'The user is told of the two that could not be changed, and only of them' ($told -and $Matches[0].Contains($stuck) -and $Matches[0].Contains($unread) -and -not $Matches[0].Contains('Lumen ñ.lnk') -and -not $Matches[0].Contains('Other.lnk') -and -not $Matches[0].Contains($portable))
Check "Another program's shortcut is untouched" ((Get-FileHash $foreign).Hash -eq $foreignHash)
Check "The right-click entry starts the new exe ($(Reg-Text "$classes\Drive\shell\OpenInLumen\command"))" ((Reg-Text "$classes\Drive\shell\OpenInLumen\command") -eq (Lumen-Command '%1'))
Check 'Folders open in the new exe' ((Reg-Text "$classes\Directory\shell\open\command") -eq (Lumen-Command '%1'))
Check 'Drives open in the new exe' ((Reg-Text "$classes\Drive\shell\open\command") -eq (Lumen-Command '%1'))
Check 'Win+E opens the new exe' ((Reg-Text "$explorerClsid\shell\opennewwindow\command") -eq (Quoted $exe))

# The PATH: the old folder's line goes, the new one comes in its place, once.
$path = User-Path
Check "PATH keeps its type ($(User-PathKind))" ((User-PathKind) -eq 'ExpandString')
Check "PATH has no line for the old folder ($path)" (-not (Path-Has $path $legacy))
Check "PATH names the new folder once ($(Path-Count $path $app))" ((Path-Count $path $app) -eq 1)
Check "PATH keeps the user's entries" ((Path-Has $path '%USERPROFILE%\bin') -and (Path-Has $path 'C:\Tools'))

# One Apps & features entry, the new one, and the record naming the new folder.
$entries = @(Apps-Entries)
Check "Apps & features lists Lumen once ($($entries.Count))" ($entries.Count -eq 1)
if ($entries.Count -eq 1) {
  Check "It shows version $version ($($entries[0].Version))" ($entries[0].Version -eq $version)
  Check "It no longer says $oldVersion" (($entries[0].Version) -ne $oldVersion)
}
Check "The old script's Apps & features entry is gone" (-not (Reg-Has "$uninstallRoot\Lumen"))
$text = if (Test-Path $record) { Get-Content -Raw $record } else { '' }
Check "The record names the new folder and version ($($text.Trim()))" ($text.Contains("dir=$app") -and $text.Contains("version=$version"))
Check 'The record no longer names the old folder' (-not $text.Contains($legacy))

# The old Lumen may save its session as it closes, so not byte for byte here.
$kept = @(Get-Content -ErrorAction Ignore $cfg)
Check "The settings are kept ($($kept -join ' | '))" (($kept -contains 'language = spanish') -and ($kept -contains 'show_file_extension = false'))

# Everything off, in folders with accents: silence must turn nothing on, and
# Lumen reads the record as UTF-8.
Uninstall-Silent 'upgrade-uninstall.log'
foreach ($kind in @('Directory', 'Drive')) {
  Check "$kind goes back to the program from before Lumen ($(Reg-Text "$classes\$kind\shell\open\command"))" (((Reg-Text "$classes\$kind\shell") -eq 'open') -and ((Reg-Text "$classes\$kind\shell\open\command") -eq $other))
}
Set-User-Path $seed 'ExpandString'
$from = "$env:USERPROFILE\Año\Lumen"; $to = "$env:USERPROFILE\Canción\Lumen"
New-Item -Force -ItemType Directory $from | Out-Null
Copy-Item C:\t\new\lumen.exe "$from\lumen.exe"
[IO.File]::WriteAllText($record, "dir=$from`nversion=$oldVersion`n")
# With no Lumen open to save them, the settings must not change by a byte.
[IO.File]::WriteAllText($cfg, "language = spanish`ntab = $s`n# mine`n")
$settings = (Get-FileHash $cfg).Hash
Install-Silent 'accents.log' $to
Check 'The settings are untouched' ((Get-FileHash $cfg).Hash -eq $settings)
Check 'The exe goes to the folder with accents' (Test-Path -LiteralPath "$to\lumen.exe")
Check 'The old folder with accents is gone' (-not (Test-Path -LiteralPath $from))
$text = [IO.File]::ReadAllText($record)
Check "The record is UTF-8 ($($text.Trim()))" ($text.Contains("dir=$to"))
Check "PATH stays off ($(User-Path))" ((User-Path) -eq $seed)
Check 'The right-click entries stay off' (-not (Reg-Has "$classes\Directory\shell\OpenInLumen"))
Check 'The folder default stays off' ((Reg-Text "$classes\Directory\shell\open\command") -ne "`"$to\lumen.exe`" `"%1`"")
Check 'Win+E stays off' (-not (Reg-Has "$explorerClsid\shell\opennewwindow\command"))

Finish-Report
