# Changes the keyboard shortcuts on a Windows runner (.github/workflows/windows-ui-check.yml):
# recorded in Options, used, shown in the shell's menu, edited by hand and restored.
# Fails when a case does; shortcuts.txt says what each one found.
. $PSScriptRoot\lib.ps1
Add-Type -Namespace U -Name K -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
'@
$file = Join-Path (Split-Path $cfg) 'keymap'; $script:failed = 0
Remove-Item -Force -ErrorAction Ignore $file
function Say($l) { $l; $l >> "$out\shortcuts.txt" }
function Check($name, $ok) { if (!$ok) { $script:failed++ }; Say ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name) }
# The file's lines that give an action keys.
function Kept { @(Get-Content -ErrorAction Ignore $file | Where-Object { $_ -and $_ -notlike '#*' }) -join '; ' }
# The shortcuts page with the first action `$action` finds picked, and back to the list.
function Page($action) { Keys '^,'; Keys 'shortcut'; Keys '{ENTER}'; if ($action) { Keys $action } }
function Leave { Keys '{ESC}'; Keys '{ESC}' }

$p = Open new "$s" ''; $h = $p.MainWindowHandle
Page ''; Shot k1-page; Keys 'new tab'; Keys '{ENTER}'; Shot k2-recording
Keys '%m'; Shot k3-alt-m-taken
Check 'Alt+M is recorded and does not minimize' (![U.K]::IsIconic($h))
Keys '{ESC}'; Check 'Escape changes nothing' (!(Test-Path $file))
Keys '{ENTER}'; Keys '^j'; Check "A free key is saved ($(Kept))" ((Kept) -eq 'new_tab = Ctrl+J')
Leave; Keys '^j'; Keys '^t'; Shot k4-two-tabs

# The keys Windows hands over as copy and cut.
Page 'rename'; Keys '{ENTER}'; Keys '^c'; Shot k5-ctrl-c-taken; Keys '{ENTER}'
Check "Ctrl+C is recorded and leaves Copy ($(Kept))" ((Kept) -eq 'new_tab = Ctrl+J; rename = Ctrl+C; copy = none')
Keys '{ENTER}'; Keys '+{DEL}'; Shot k6-shift-delete-taken; Keys '{ESC}'
Keys '^r'; Check "Ctrl+R restores the action ($(Kept))" ((Kept) -eq 'new_tab = Ctrl+J; copy = none')
Leave; Page 'copy'; Keys '^r'; Check "and Copy ($(Kept))" ((Kept) -eq 'new_tab = Ctrl+J')
Leave; Page 'rename'; Keys '{ENTER}'; Keys '{F4}'; Leave

# 250,128 = alpha.txt; 330,150 = beta.md.
RClick 330 150; Shot k7-menu-rename-f4; Keys '{ESC}'
Click 250 128; Keys '{F4}'; Keys 'omega'; Shot k8-renaming; Keys '{ENTER}'; Start-Sleep 1
Check 'The new key renames' ((Test-Path "$s\omega.txt") -and !(Test-Path "$s\alpha.txt")); Move-Item "$s\omega.txt" "$s\alpha.txt"

# Edited by hand with Lumen out of the way: read when it comes back.
Set-Content -NoNewline -Path $file -Value "# mine`r`nnew_tab = Ctrl+J`r`nrename = F4 Banana`r`ntoggle_hidden = Ctrl+Y`r`nfoo = F3`r`n"
[U.K]::ShowWindow($h, 6) | Out-Null; Start-Sleep 1; [U.K]::ShowWindow($h, 9) | Out-Null; [U.W]::SetForegroundWindow($h) | Out-Null; Start-Sleep 1
Shot k9-notice; Keys '^y'; Start-Sleep 1
Check 'A key given by hand works' (@(Get-Content $cfg) -contains 'show_hidden = true')
# Up from the first line goes to the last, Open the shortcuts file; over it, Restore every shortcut.
Page ''; Keys '{UP}'; Shot k10-notes; Keys '{UP}'; Keys '{ENTER}'; Shot k11-restore-asks; Keys '{ENTER}'; Leave
Check 'Restoring everything keeps the other lines' ((Get-Content -Raw $file) -eq "# mine`r`nfoo = F3`r`n")
Keys '^t'; Shot k12-three-tabs

if ($p.HasExited) { throw "Lumen had closed or crashed: $($p.ExitCode)" }
Keys '%{F4}'; Start-Sleep 3; if (!$p.HasExited) { Stop-Process $p; throw 'Alt+F4 did not close Lumen' }
$tabs = @(Get-Content $cfg | Where-Object { $_ -like 'tab = *' }).Count
Check "Ctrl+J and at the end Ctrl+T opened a tab, Ctrl+T in between did not ($tabs)" ($tabs -eq 3)
Remove-Item -Force $file
if ($script:failed) { throw "$($script:failed) shortcut case(s) failed" }
