# Helpers for the installer checks (.github/workflows/windows-installer-check.yml):
# the folders and keys the installer writes, shortcuts read back through COM,
# the user's PATH read and written with its own type, and a report that fails
# at the end. The screen helpers ($out, $cfg, $s, Shot, Open-Exe) come from
# windows-ui-check/lib.ps1, dot-sourced the way windows-defender-check does.
. $PSScriptRoot\..\windows-ui-check\lib.ps1

$app = "$env:LOCALAPPDATA\Programs\Lumen"
$exe = "$app\lumen.exe"
$record = "$env:APPDATA\lumen\install"
$startLink = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Lumen.lnk"
$deskLink = "$([Environment]::GetFolderPath('Desktop'))\Lumen.lnk"
# Where the old PowerShell script put Lumen, and what 0.31 still calls its default.
$legacy = "$env:LOCALAPPDATA\Lumen"
$hkcu = [Microsoft.Win32.Registry]::CurrentUser
$classes = 'Software\Classes'
$uninstallRoot = 'Software\Microsoft\Windows\CurrentVersion\Uninstall'
$explorerClsid = 'Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}'
$wscript = New-Object -ComObject WScript.Shell
$script:failed = 0
$script:report = "$out\results.txt"

# The results file of this script, emptied: a rerun overwrites the last one.
function Start-Report($name) {
  $script:report = "$out\$name.txt"
  Set-Content -Path $script:report -Value "# ${name}: what each case found" -Encoding utf8
}
function Note($l) { $l; $l >> $script:report }
function Check($name, $ok) {
  if (!$ok) { $script:failed++ }
  Note ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name)
}
function Finish-Report {
  if ($script:failed) { throw "$($script:failed) case(s) failed: see $script:report" }
  Note 'RESULT: every case passed'
}

# The registry, read raw: a REG_EXPAND_SZ value keeps its %VARIABLES%.
function Reg-Text($path) { Reg-Value $path '' }
function Reg-Value($path, $name) {
  $k = $hkcu.OpenSubKey($path)
  if (!$k) { return $null }
  try {
    $v = $k.GetValue($name, $null, 'DoNotExpandEnvironmentNames')
    if ($v -is [string]) { return $v }
    return $null
  } finally { $k.Close() }
}
function Reg-Has($path) { $k = $hkcu.OpenSubKey($path); if ($k) { $k.Close(); $true } else { $false } }
function Reg-Dword($path, $name) { $k = $hkcu.OpenSubKey($path); if (!$k) { return $null }; try { $k.GetValue($name, $null) } finally { $k.Close() } }
function Reg-Write($path, $name, $value) { $k = $hkcu.CreateSubKey($path); try { $k.SetValue($name, $value, 'String') } finally { $k.Close() } }
function Reg-WriteDword($path, $name, $value) { $k = $hkcu.CreateSubKey($path); try { $k.SetValue($name, $value, 'DWord') } finally { $k.Close() } }
function Reg-Remove($path) { if (Reg-Has $path) { $hkcu.DeleteSubKeyTree($path, $false) } }

# A shortcut as the installer writes it, read back.
function Link-Get($link) {
  if (!(Test-Path $link)) { return $null }
  $wscript.CreateShortcut($link)
}

# The user's PATH with the type it has, so a check can prove an expand one stays one.
function User-Path {
  $k = $hkcu.OpenSubKey('Environment')
  if (!$k) { return $null }
  try {
    if ($k.GetValueNames() -contains 'Path') { return [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
    return $null
  } finally { $k.Close() }
}
function User-PathKind {
  $k = $hkcu.OpenSubKey('Environment')
  if (!$k) { return '' }
  try { if ($k.GetValueNames() -contains 'Path') { $k.GetValueKind('Path').ToString() } else { '' } } finally { $k.Close() }
}
function Set-User-Path($text, $kind) {
  $k = $hkcu.CreateSubKey('Environment')
  try { $k.SetValue('Path', $text, $kind) } finally { $k.Close() }
}
# An entry as Windows compares it: no spaces around, no trailing slash, any case.
function Plain($entry) {
  $e = "$entry".Trim()
  while ($e -and ($e[-1] -eq '\' -or $e[-1] -eq '/')) { $e = $e.Substring(0, $e.Length - 1) }
  $e.ToLowerInvariant()
}
function Path-Count($text, $dir) {
  if ($null -eq $text) { return 0 }
  @($text -split ';').Where({ (Plain $_) -eq (Plain $dir) }).Count
}
function Path-Has($text, $dir) { (Path-Count $text $dir) -gt 0 }

# Waits for a result instead of checking once: a runner is slow, and a copy or a
# shell launch leaves its file a moment after the call that started it returns.
function Wait-Until($test, $seconds) {
  $limit = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $limit) {
    if (& $test) { return $true }
    Start-Sleep -Milliseconds 500
  }
  & $test
}

function Lumen-Installed { @(Get-Process lumen -ErrorAction Ignore).Where({ $_.Path -eq $exe }) }
function Apps-Entries {
  $k = $hkcu.OpenSubKey($uninstallRoot)
  if (!$k) { return @() }
  $names = $k.GetSubKeyNames(); $k.Close()
  $found = @()
  foreach ($n in $names) {
    $path = "$uninstallRoot\$n"
    $name = Reg-Value $path 'DisplayName'
    if ($name -and $name -like 'Lumen*') {
      $found += [pscustomobject]@{ Key = $path; Name = $name; Version = (Reg-Value $path 'DisplayVersion'); Uninstall = (Reg-Value $path 'UninstallString') }
    }
  }
  $found
}

# What the installer writes as a command: the exe in quotes, then its argument.
function Quoted($text) { '"' + $text + '"' }
function Lumen-Command($argument) { (Quoted $exe) + ' "' + $argument + '"' }

function Lumen-Version {
  if ($env:LUMEN_VERSION) { return $env:LUMEN_VERSION }
  $found = Select-String -Path (Join-Path $PSScriptRoot '..\..\Cargo.toml') -Pattern '^version = "(.+)"'
  $found.Matches[0].Groups[1].Value
}

function Setup-File {
  $file = Get-ChildItem 'C:\t\dist\lumen-v*-windows-x86_64-setup.exe' -ErrorAction Ignore | Select-Object -First 1
  if (!$file) { throw 'No setup.exe in C:\t\dist' }
  $file.FullName
}

# Silent, as a user who clicked Next through it: the log is what a failure needs.
# $dir: another folder than the usual one.
function Install-Silent($log, $dir) {
  $more = @(if ($dir) { "/DIR=`"$dir`"" })
  $p = Start-Process (Setup-File) -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$out\$log") + $more) -PassThru -Wait
  if ($p.ExitCode -ne 0) { throw "The installer exited with $($p.ExitCode): see $log" }
  Start-Sleep 2
}
function Uninstall-Silent($log) {
  $un = Get-ChildItem "$app\unins*.exe" -ErrorAction Ignore | Select-Object -First 1
  if (!$un) { throw "No uninstaller in $app" }
  $p = Start-Process $un.FullName -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$out\$log" -PassThru -Wait
  if ($p.ExitCode -ne 0) { throw "The uninstaller exited with $($p.ExitCode): see $log" }
  Start-Sleep 2
}

# The same two, for the cases where they must refuse: their exit code.
function Try-Setup($log, $more) {
  $p = Start-Process (Setup-File) -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$out\$log") + $more) -PassThru -Wait
  $p.ExitCode
}
function Try-Uninstall($log) {
  $p = Start-Process "$app\unins000.exe" -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=$out\$log" -PassThru
  if (!$p.WaitForExit(60000)) { throw "The uninstaller did not end: see $log" }
  $p.ExitCode
}

# The runner has no graphics card: Mesa's DLLs go next to the exe that runs,
# as windows-defender-check/control.ps1 does.
function Add-Mesa { Copy-Item C:\t\mesa\x\x64\*.dll $app -Force }
