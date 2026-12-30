# The control: an old Lumen (C:\t\control\lumen.exe) installs itself, which Defender
# flagged on a real PC as Trojan:Win32/Bearfoos.A!ml. Only if it is flagged here too
# does Defender's silence about another way of installing mean anything. Fails when
# it is not flagged.
param([double]$Minutes = 20)
. $PSScriptRoot\..\windows-ui-check\lib.ps1
. $PSScriptRoot\defender.ps1
Add-Type -Namespace U -Name B -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);'
# Lumen works on while its window waits: a step is done when it leaves its file.
function Wait-File($file, $shot) {
  $limit = (Get-Date).AddSeconds(60)
  while (!(Test-Path $file) -and (Get-Date) -lt $limit) { Start-Sleep 1 }
  Start-Sleep 3; Shot $shot
  if (!(Test-Path $file)) { throw "No $file after a minute: see $shot.png" }
}
Enable-Defender

# As a browser leaves a download. The variable is the user's "Run anyway".
$env:SEE_MASK_NOZONECHECKS = '1'
$downloads = "$env:USERPROFILE\Downloads"; $dir = "$env:LOCALAPPDATA\Lumen"
New-Item -Force -ItemType Directory $downloads | Out-Null
Copy-Item C:\t\mesa\x\x64\*.dll $downloads
$download = "$downloads\lumen.exe"
$steps = $null
try {
  Copy-Item C:\t\control\lumen.exe $download
  Set-Content $download -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://github.com/"
  $p = Open-Exe $download '--setup' ''
  Shot c1-setup
  # Install; the record is the last file it writes, before the switches.
  Click 480 466; Wait-File "$env:APPDATA\lumen\install" c2-installed
  Note "It installed itself in $dir"
  # The desktop shortcut's switch, then Modify.
  $link = "$([Environment]::GetFolderPath('Desktop'))\Lumen.lnk"
  Click 462 384; Click 480 471; Wait-File $link c2-shortcut
  Stop-Process $p; $p.WaitForExit()

  # Used as its owner did: both shortcuts, opening a folder, Win+E.
  Copy-Item C:\t\mesa\x\x64\*.dll $dir
  Start-Process "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Lumen.lnk"; Start-Sleep 5
  Start-Process $link; Start-Sleep 5
  Start-Process $s; Start-Sleep 5
  [U.B]::keybd_event(0x5B, 0, 0, 0); [U.B]::keybd_event(0x45, 0, 0, 0)
  [U.B]::keybd_event(0x45, 0, 2, 0); [U.B]::keybd_event(0x5B, 0, 2, 0); Start-Sleep 5
  Shot c3-running
  Note "Running from: $((Get-Process lumen -ErrorAction Ignore).Path -join ' | ')"
} catch { $steps = $_; Note "The steps stopped: $_" }

# A control that stopped halfway proves nothing, unless Defender is what stopped it.
if ($steps) { $Minutes = [Math]::Min($Minutes, 3) }
$found = @(Watch-Defender $Minutes @($download, "$dir\lumen.exe"))
Shot c4-end
if (!(Get-LumenDetection)) {
  if ($steps) { throw "The control did not run whole: $steps" }
  Note 'RESULT: the control was NOT flagged: this runner cannot tell whether Defender accepts Lumen'
  throw 'The control was not flagged'
}
Note 'RESULT: the control was flagged, as on a real PC'
