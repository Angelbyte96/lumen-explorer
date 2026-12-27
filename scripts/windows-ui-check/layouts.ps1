# Saves, loads, updates and deletes layouts on a Windows runner
# (.github/workflows/windows-ui-check.yml): tabs, searches and window size.
# Fails when a case does; layouts.txt says what each one found.
. $PSScriptRoot\lib.ps1
Add-Type -Namespace U -Name L -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
[DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, int[] r);
'@
$file = Join-Path (Split-Path $cfg) 'layouts'; $script:failed = 0
Remove-Item -Force -ErrorAction Ignore $file, "$file.bak"
function Say($l) { $l; $l >> "$out\layouts.txt" }
function Check($name, $ok) { if (!$ok) { $script:failed++ }; Say ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name) }
function Size { $r = [int[]]::new(4); [U.L]::GetClientRect($h, $r) | Out-Null; '{0}x{1}{2}' -f $r[2], $r[3], ([U.L]::IsZoomed($h) ? ' maximized' : '') }
# 3 maximizes, 6 minimizes, 9 restores.
function Show($c) { [U.L]::ShowWindow($h, $c) | Out-Null; Start-Sleep 2; if ($c -ne 6) { [U.W]::SetForegroundWindow($h) | Out-Null; Start-Sleep -m 500 } }
# F10 opens the menu on Go To; Load Layout and Save Layout are the next rows.
function Load-Box { Keys '{F10}'; Keys '{DOWN}'; Keys '{ENTER}' }
function Save-As($name) { Keys '{F10}'; Keys '{DOWN}'; Keys '{DOWN}'; Keys '{ENTER}'; Keys $name; Shot "l-save-$name"; Keys '{ENTER}' }
# The lines the file keeps of a layout, without its name.
function Kept($name) {
  $in = $false; $lines = foreach ($l in @(Get-Content -Encoding utf8 -ErrorAction Ignore $file)) { if ($l -like 'layout = *') { $in = $l -eq "layout = $name" } elseif ($in) { $l } }
  $lines -join '; '
}

# Two tabs, each with its search, the second with its subfolders listed, in a small window.
$p = Open new "$s" ''; $h = $p.MainWindowHandle
[U.W]::SetWindowPos($h, 0, 0, 0, 760, 520, 0x40) | Out-Null; Start-Sleep 1; $small = Size
Keys 'alpha'; Keys '^t'; Keys 'folder'; Keys '{ENTER}'; Keys '^e'; Keys 'deep'; Shot l1-two-tabs-small
Save-As 'Work'; Shot l2-saved; $work = Kept 'Work'; Say "Work: $work"
Check 'The layout keeps size, tabs and searches' ($work -eq "window = $($small); maximized = false; active_tab = 1; tab = $s; filter = alpha; tab = $s\folder; filter = deep; flat = $s\folder")

# Maximized and with other tabs, loading it brings everything back.
Show 3; Keys '{ESC}'; Keys '{ESC}'; Keys '^w'; Keys '{ESC}'; Keys '^t'; Keys '^t'; Shot l3-maximized-other-tabs
Say "before loading: $(Size)"; Load-Box; Shot l4-load-box; Keys '{ENTER}'; Start-Sleep 3; Shot l5-loaded
Check "Loading from maximized gives the size back ($(Size), saved $small)" ((Size) -eq $small)
Save-As 'Again'; Check 'Loading gives the tabs and searches back' ((Kept 'Again') -eq $work)

# Saving with a name there is, in another case, updates that layout.
Show 3; $full = Size; Save-As 'wORK'; $w2 = Kept 'Work'; Say "Work, updated: $w2"
Check 'An existing name updates its layout' ($w2 -like '*maximized = true*' -and (@(Get-Content $file) -clike 'layout = *' -join '|') -ceq 'layout = Work|layout = Again')
Show 9; Say "restored: $(Size)"; Load-Box; Keys '{ENTER}'; Start-Sleep 3; Shot l6-loaded-maximized
Check "A maximized layout loads maximized ($(Size))" ((Size) -eq $full)

# The icons of the active layout's row: update, then delete.
Show 9; [U.W]::SetWindowPos($h, 0, 0, 0, 960, 640, 0x40) | Out-Null; Start-Sleep 1; $mid = Size
Keys '{ESC}'; Keys '^w'; Load-Box; Move-To 691 306; Start-Sleep 1; Shot l7-update-icon
Click 691 306; Shot l8-updated; $w3 = Kept 'Work'; Say "Work, by its icon: $w3"
Check 'The update icon keeps the open tabs and size' ($w3 -like "window = $mid; maximized = false; active_tab = 0; tab = *" -and ($w3 -split 'tab = ').Count -eq 3)
Load-Box; Move-To 721 306; Start-Sleep 1; Shot l9-delete-icon; Click 721 306; Shot l10-delete-question
Check 'Delete asks first' ([bool](Kept 'Work'))
Keys '{ENTER}'; Start-Sleep 1; Shot l11-deleted
Check 'Delete takes out that layout alone' (!(Kept 'Work') -and (Kept 'Again') -eq $work); Keys '{ESC}'

# The window's size goes through minimizing, closing and opening again.
[U.W]::SetWindowPos($h, 0, 0, 0, 800, 560, 0x40) | Out-Null; Start-Sleep 1; $size = Size
Show 6; Show 9; Check "Minimizing keeps the size ($(Size), was $size)" ((Size) -eq $size)
Show 6; Show 9; Keys '%{F4}'; $p.WaitForExit(5000) | Out-Null
Check 'Alt+F4 closes Lumen' $p.HasExited
if (!$p.HasExited) { Stop-Process $p; $p.WaitForExit() }
Check 'The settings keep the size' ([bool](Get-Content $cfg | Where-Object { $_ -eq "window = $size" }))
$p = Start-Process 'C:\t\new\lumen.exe' -ArgumentList '--restore' -PassThru; Start-Sleep 10; $p.Refresh(); $h = $p.MainWindowHandle; Shot l12-reopened
Check "Opening again gives the size back ($(Size), was $size)" ((Size) -eq $size)
Close-It $p
Copy-Item $file "$out\layouts-after.txt"
if ($script:failed) { throw "$($script:failed) layout case(s) failed" }
