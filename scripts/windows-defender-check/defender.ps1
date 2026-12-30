# Turns Microsoft Defender on in a GitHub runner, whose image ships with it off,
# proves that it detects, and watches what it says about Lumen.
$ErrorActionPreference = 'Stop'
$report = 'C:\t\out\defender.txt'
New-Item -Force -ItemType Directory C:\t\out | Out-Null
function Note($line) { $line = '{0:HH:mm:ss}  {1}' -f (Get-Date), $line; Write-Host $line; $line >> $report }

# Runs $do until it works: an update restarts Defender's service, and until it is
# back every question fails.
function Retry($do) {
  $limit = (Get-Date).AddMinutes(5)
  while ($true) {
    try { return & $do } catch {
      if ((Get-Date) -gt $limit) { throw }
      Start-Sleep 10; Start-Service WinDefend -ErrorAction Ignore
    }
  }
}

# A home PC's settings, with nothing excluded.
function Set-HomeSettings {
  $old = Get-MpPreference
  if ($old.ExclusionPath) { Remove-MpPreference -ExclusionPath $old.ExclusionPath }
  if ($old.ExclusionProcess) { Remove-MpPreference -ExclusionProcess $old.ExclusionProcess }
  if ($old.ExclusionExtension) { Remove-MpPreference -ExclusionExtension $old.ExclusionExtension }
  # Cloud protection on, safe samples sent by themselves, unwanted apps blocked.
  foreach ($set in @{ DisableRealtimeMonitoring = $false }, @{ DisableBehaviorMonitoring = $false },
      @{ DisableIOAVProtection = $false }, @{ DisableScriptScanning = $false }, @{ DisableArchiveScanning = $false },
      @{ DisableIntrusionPreventionSystem = $false }, @{ DisablePrivacyMode = $false }, @{ MAPSReporting = 2 },
      @{ SubmitSamplesConsent = 1 }, @{ DisableBlockAtFirstSeen = $false }, @{ PUAProtection = 1 }) {
    Set-MpPreference @set
  }
}

# The runner image's Configure-WindowsDefender.ps1, undone: the settings of a
# home PC. Throws unless Defender confirms each one.
function Enable-Defender {
  $atp = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows Advanced Threat Protection'
  if (Test-Path $atp) { Remove-ItemProperty $atp ForceDefenderPassiveMode -ErrorAction Ignore }
  Set-Service WinDefend -StartupType Automatic -ErrorAction Ignore
  Start-Service WinDefend -ErrorAction Ignore
  # The update first: it may restart the service.
  try { Retry { Update-MpSignature } } catch { Note "Signatures not updated: $_" }
  Retry { Set-HomeSettings }

  $limit = (Get-Date).AddMinutes(3)
  do {
    Start-Sleep 5; $s = Retry { Get-MpComputerStatus }; $p = Retry { Get-MpPreference }
    $wrong = @(
      foreach ($on in 'AMServiceEnabled', 'AntivirusEnabled', 'RealTimeProtectionEnabled', 'BehaviorMonitorEnabled', 'IoavProtectionEnabled', 'OnAccessProtectionEnabled') { if (!$s.$on) { "$on is off" } }
      if ($s.AMRunningMode -ne 'Normal') { "running mode is $($s.AMRunningMode)" }
      if ($p.MAPSReporting -ne 2) { "MAPSReporting is $($p.MAPSReporting)" }
      if ($p.SubmitSamplesConsent -ne 1) { "SubmitSamplesConsent is $($p.SubmitSamplesConsent)" }
      if ($p.DisableBlockAtFirstSeen) { 'block at first seen is off' }
      foreach ($e in @($p.ExclusionPath) + @($p.ExclusionProcess) + @($p.ExclusionExtension)) { if ($e) { "excluded: $e" } }
    )
  } while ($wrong -and (Get-Date) -lt $limit)
  $s | Format-List * | Out-File C:\t\out\status.txt; $p | Format-List * | Out-File C:\t\out\preferences.txt
  if ($wrong) { throw "Defender is not on as on a home PC: $($wrong -join '; ')" }
  Note "Defender is on: platform $($s.AMProductVersion), engine $($s.AMEngineVersion), signatures $($s.AntivirusSignatureVersion) of $($s.AntivirusSignatureLastUpdated)"

  $maps = & "$env:ProgramFiles\Windows Defender\MpCmdRun.exe" -ValidateMapsConnection 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0) { throw "Defender does not reach its cloud, which made the detections of Lumen: $maps" }
  Note 'Defender reaches its cloud'

  # The harmless file every antivirus detects by agreement, in halves so that this
  # script is not detected itself.
  $eicar = 'C:\t\eicar.com'
  $text = 'X5O!P%@AP[4\PZX54(P^)7CC)7}$' + 'EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*'
  try { [IO.File]::WriteAllText($eicar, $text) } catch { }
  $limit = (Get-Date).AddMinutes(2)
  while (!(Get-MpThreatDetection | Where-Object { "$($_.Resources)" -like '*eicar.com*' })) {
    if ((Get-Date) -gt $limit) { throw 'Defender says it is on, but did not detect the EICAR test file' }
    try { [IO.File]::ReadAllText($eicar) | Out-Null } catch { }
    Start-Sleep 5
  }
  Note 'Defender detects the EICAR test file'
}

# What Defender has said about Lumen, one line for each detection.
function Get-LumenDetection {
  Get-MpThreatDetection | Where-Object { "$($_.Resources) $($_.ProcessName)" -match 'lumen\.(exe|lnk)' } | ForEach-Object {
    $id = $_.ThreatID
    "$((Get-MpThreat | Where-Object ThreatID -eq $id).ThreatName) ($id) at $($_.InitialDetectionTime): $($_.Resources -join ' | ')"
  }
}

# Waits up to $minutes for a detection of Lumen, and returns those found. A file of
# $files that goes away counts too: Defender may remove it before it reports.
function Watch-Defender($minutes, $files) {
  $limit = (Get-Date).AddMinutes($minutes)
  Note "Watching for $minutes minutes"
  do {
    $found = @(Retry { Get-LumenDetection })
    $gone = @($files | Where-Object { !(Test-Path $_) })
    if ($found -or $gone) { Start-Sleep 30; $found = @(Retry { Get-LumenDetection }); break }
    Start-Sleep 15
  } while ((Get-Date) -lt $limit)
  foreach ($g in $gone) { Note "GONE: $g" }
  foreach ($f in $found) { Note "DETECTED: $f" }
  Get-WinEvent -ErrorAction Ignore -FilterHashtable @{ LogName = 'Microsoft-Windows-Windows Defender/Operational'; Id = 1006, 1007, 1008, 1015, 1116, 1117, 1118, 1119, 1121, 1122 } |
    Format-List TimeCreated, Id, Message | Out-File -Width 400 C:\t\out\events.txt
  # Still on at the end, or the silence says nothing.
  $s = Retry { Get-MpComputerStatus }
  if (!$s.RealTimeProtectionEnabled -or !$s.BehaviorMonitorEnabled) { throw 'Defender went off while watching' }
  @($found) + @($gone | ForEach-Object { "gone: $_" })
}
