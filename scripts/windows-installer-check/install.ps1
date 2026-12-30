# Installs Lumen silently on a Windows runner and checks what it wrote, runs it
# from the install, opens a folder with it, installs over itself and uninstalls
# (.github/workflows/windows-installer-check.yml). Fails when a case does;
# install.txt says what each one found, install.log what the installer did.
. $PSScriptRoot\lib.ps1
$version = Lumen-Version
Start-Report 'install'
Note "Lumen $version, from $(Setup-File)"

# A PATH of the user's, as another program leaves it: REG_EXPAND_SZ, unexpanded.
# It must come back byte for byte after the uninstall.
$seed = '%USERPROFILE%\bin;C:\Tools'
Set-User-Path $seed 'ExpandString'

# Nothing of Lumen may be here yet, or a case would pass on an older state.
foreach ($path in @($app, $legacy)) { if (Test-Path $path) { throw "$path exists before the install" } }
if (Test-Path $record) { throw "$record exists before the install" }

Install-Silent 'install.log'
Shot i1-installed

# The files.
Check 'The install folder has lumen.exe' ((Test-Path $exe) -and ((Get-Item $exe).Length -gt 0))
Check 'Nothing was left in %LOCALAPPDATA%\Lumen, as S5 asks' (-not (Test-Path $legacy))

# The shortcuts: the Start menu one, and no desktop one (its task is unchecked).
$start = Link-Get $startLink
Check 'The Start menu has Lumen.lnk' ($null -ne $start)
if ($start) {
  Check "It starts the installed exe ($($start.TargetPath))" ($start.TargetPath -eq $exe)
  Check "It works in the install folder ($($start.WorkingDirectory))" ($start.WorkingDirectory -eq $app)
  Check "It uses Lumen's icon ($($start.IconLocation))" ($start.IconLocation -eq "$exe,0")
}
Check 'The desktop shortcut is not made, as its task starts unchecked' (-not (Test-Path $deskLink))

# The PATH: ours at its end, once, and the user's own entries and type untouched.
$path = User-Path
Check "PATH keeps its type ($(User-PathKind))" ((User-PathKind) -eq 'ExpandString')
Check "PATH still holds the user's entries ($path)" ((Path-Has $path '%USERPROFILE%\bin') -and (Path-Has $path 'C:\Tools'))
Check "PATH names $app once ($(Path-Count $path $app))" ((Path-Count $path $app) -eq 1)

# The registry: the right-click entries, the folder default and Win+E, as
# src/setup/windows.rs writes them.
Check 'The right-click entry of folders is there' ((Reg-Value "$classes\Directory\shell\OpenInLumen" 'MUIVerb') -eq 'Open in Lumen')
Check 'Its icon is the installed exe' ((Reg-Value "$classes\Directory\shell\OpenInLumen" 'Icon') -eq $exe)
Check "Its command passes the folder ($(Reg-Text "$classes\Directory\shell\OpenInLumen\command"))" ((Reg-Text "$classes\Directory\shell\OpenInLumen\command") -eq (Lumen-Command '%1'))
Check 'Its command on a folder background passes the view' ((Reg-Text "$classes\Directory\Background\shell\OpenInLumen\command") -eq (Lumen-Command '%V'))
Check 'Its command on a drive passes the drive' ((Reg-Text "$classes\Drive\shell\OpenInLumen\command") -eq (Lumen-Command '%1'))
Check "A folder opens in Lumen ($(Reg-Text "$classes\Directory\shell\open\command"))" (((Reg-Text "$classes\Directory\shell") -eq 'open') -and ((Reg-Text "$classes\Directory\shell\open\command") -eq (Lumen-Command '%1')))
Check 'A drive opens in Lumen' (((Reg-Text "$classes\Drive\shell") -eq 'open') -and ((Reg-Text "$classes\Drive\shell\open\command") -eq (Lumen-Command '%1')))
Check "Win+E opens Lumen ($(Reg-Text "$explorerClsid\shell\opennewwindow\command"))" ((Reg-Text "$explorerClsid\shell\opennewwindow\command") -eq (Quoted $exe))
Check 'What the folder default had is kept, to give back' (Reg-Has 'Software\LumenSetup\Directory')

# The record Lumen Setup reads next to the settings, and the Apps & features entry.
$text = if (Test-Path $record) { Get-Content -Raw $record } else { '' }
Check "The install record names the folder and version ($($text.Trim()))" ($text.Contains("dir=$app") -and $text.Contains("version=$version"))
$apps = @(Apps-Entries)
Check "Apps & features lists Lumen once ($($apps.Count))" ($apps.Count -eq 1)
if ($apps.Count -eq 1) {
  Check "It shows version $version ($($apps[0].Version))" ($apps[0].Version -eq $version)
  Check "It can uninstall Lumen ($($apps[0].Uninstall))" ([bool]$apps[0].Uninstall)
}
# The key Lumen Setup reads to start the uninstaller (INSTALLER_KEY in src/setup/windows.rs).
Check 'Lumen Setup can find the uninstaller' ((Reg-Value "$uninstallRoot\{3C1D9E52-8A47-4E2B-9F16-5B7C2D4A8E31}_is1" 'UninstallString') -eq "`"$app\unins000.exe`"")
Check "The old script's Apps & features entry is gone" (-not (Reg-Has "$uninstallRoot\Lumen"))

# Started from the install: it opens and stays open.
Add-Mesa
$p = Open-Exe $exe $s ''
Start-Sleep 10
Shot i2-running
Check 'The installed Lumen stays open' (-not $p.HasExited)
if (!$p.HasExited) { Stop-Process $p; $p.WaitForExit() }

# A folder opened the way Explorer opens one: the default verb runs the
# installed Lumen, and no other copy of it.
Start-Process $s
$launched = Wait-Until { (Lumen-Installed).Count -gt 0 } 60
Start-Sleep 3
Shot i3-folder-open
Check 'Opening a folder launches the installed Lumen' $launched
# Until it is really gone, its DLLs cannot be deleted.
$open = @(Get-Process lumen -ErrorAction Ignore)
$open | Stop-Process
$open | ForEach-Object { $_.WaitForExit() }

# What the update button leaves: a window still open from the exe it replaced,
# an older one nobody runs and a cut download. A file of the user's stays.
$window = Open-Exe $exe $s ''
Rename-Item $exe 'lumen.exe.1.old'
Copy-Item "$app\lumen.exe.1.old" $exe
Set-Content "$exe.old" 'an older Lumen'
New-Item -ItemType Directory "$app\.lumen-update-1-0" | Out-Null
Set-Content "$app\.lumen-update-1-0\lumen.exe" 'half a download'
Set-Content "$app\lumen.exe.mine.old" 'the user''s'

# Installed again over itself: nothing doubles.
Install-Silent 'reinstall.log'
$closed = $window.WaitForExit(10000)
Check 'A second install closes a Lumen from before an update' $closed
if (!$closed) { Stop-Process $window; $window.WaitForExit() }
Check 'It removes the exes an update replaced' (-not (Test-Path "$app\lumen.exe.1.old"))
Check 'It removes a cut download' (-not (Test-Path "$app\.lumen-update-1-0"))
Check 'It leaves a file of the user' (Test-Path "$app\lumen.exe.mine.old")
Remove-Item "$app\lumen.exe.mine.old" -ErrorAction Ignore
Get-ChildItem "$app\*.dll" -ErrorAction Ignore | Remove-Item -Force
Check 'A second install leaves one exe' ((Test-Path $exe) -and -not (Test-Path "$exe.old"))
Check "A second install does not add the folder to PATH again ($(Path-Count (User-Path) $app))" ((Path-Count (User-Path) $app) -eq 1)
Check 'A second install keeps the user entries of PATH' ((Path-Has (User-Path) '%USERPROFILE%\bin') -and (Path-Has (User-Path) 'C:\Tools'))
Check 'A second install still makes no desktop shortcut' (-not (Test-Path $deskLink))
Check 'A second install leaves one Apps & features entry' ((@(Apps-Entries)).Count -eq 1)
Check 'A second install keeps the record' ((Test-Path $record) -and (Get-Content -Raw $record).Contains("dir=$app"))

# Another program takes the folder default before Lumen goes: the uninstall must
# only touch what is still Lumen's.
Reg-Write "$classes\Directory\shell\open\command" '' '"C:\Windows\notepad.exe" "%1"'
Reg-Write "$classes\Directory\shell" '' 'open'

Uninstall-Silent 'uninstall.log'
Shot i4-uninstalled

Check 'The exe is gone' (-not (Test-Path $exe))
Check 'The install folder is gone' (-not (Test-Path $app))
Check 'The Start menu shortcut is gone' (-not (Test-Path $startLink))
Check 'The right-click entries are gone' ((-not (Reg-Has "$classes\Directory\shell\OpenInLumen")) -and (-not (Reg-Has "$classes\Directory\Background\shell\OpenInLumen")) -and (-not (Reg-Has "$classes\Drive\shell\OpenInLumen")))
Check "A drive no longer opens in Lumen ($(Reg-Text "$classes\Drive\shell\open\command"))" ((Reg-Text "$classes\Drive\shell\open\command") -ne (Lumen-Command '%1'))
Check 'Win+E is not Lumen any more' (-not (Reg-Has "$explorerClsid\shell\opennewwindow\command"))
Check 'What Lumen kept of the folder default is gone' (-not (Reg-Has 'Software\LumenSetup'))
Check "The folder default of the other program survives ($(Reg-Text "$classes\Directory\shell\open\command"))" ((Reg-Text "$classes\Directory\shell\open\command") -eq '"C:\Windows\notepad.exe" "%1"')
Check "PATH comes back byte for byte ($(User-Path))" ((User-Path) -eq $seed)
Check "PATH is still REG_EXPAND_SZ ($(User-PathKind))" ((User-PathKind) -eq 'ExpandString')
Check 'The install record is gone' (-not (Test-Path $record))
Check 'Apps & features lists no Lumen' ((@(Apps-Entries)).Count -eq 0)
Check 'The settings stay' (Test-Path $cfg)

Finish-Report
