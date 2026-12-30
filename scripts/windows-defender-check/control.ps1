# The control: an old Lumen (C:\t\control\lumen.exe) installs itself, which Defender
# flagged on a real PC as Trojan:Win32/Bearfoos.A!ml. Only if it is flagged here too
# does Defender's silence about another way of installing mean anything. Fails when
# it is not flagged.
param([double]$Minutes = 20)
. $PSScriptRoot\..\windows-ui-check\lib.ps1
. $PSScriptRoot\defender.ps1
Add-Type -Namespace U -Name B -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);'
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
  # Install is centered, somewhere under the switches.
  for ($y = 400; $y -le 600 -and !(Test-Path "$dir\lumen.exe"); $y += 12) { Click 480 $y }
  Shot c2-installed
  if (!(Test-Path "$env:APPDATA\lumen\install")) { throw 'Install was not pressed, or failed: see c2-installed.png' }
  Note "It installed itself in $dir"
  # The desktop shortcut's switch, then Modify.
  Click 462 384; Click 480 471; Shot c2-shortcut
  $link = "$([Environment]::GetFolderPath('Desktop'))\Lumen.lnk"
  if (!(Test-Path $link)) { throw 'No desktop shortcut: see c2-shortcut.png' }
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

$found = @(Watch-Defender $Minutes @($download, "$dir\lumen.exe"))
Shot c4-end
if (!(Get-LumenDetection)) {
  if ($steps) { throw "The control did not run whole: $steps" }
  Note 'RESULT: the control was NOT flagged: this runner cannot tell whether Defender accepts Lumen'
  throw 'The control was not flagged'
}
Note 'RESULT: the control was flagged, as on a real PC'
