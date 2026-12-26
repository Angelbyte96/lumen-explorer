# Drives Lumen on a Windows runner (.github/workflows/windows-ui-check.yml). Each
# screenshot is named after what it should show. When the layout or a menu
# changes, update the coordinates; for a new feature, add its own block.
. $PSScriptRoot\lib.ps1
# A: right click. 330,150 = beta.md; 250,128 = alpha.txt; 420,85 = Name header; 90,199 = Desktop (side panel).
$p = Open new "$s" ''
RClick 420 85; Shot a1-header-no-menu
Keys '{ESC}'; RClick 330 150; RClick 250 128; Shot a2-beta-then-alpha
Keys 'rename'; Keys '{ENTER}'; Shot a3-rename-acts-on-alpha
Keys '{ESC}'; RClick 330 150; RClick 640 85; Shot a4-beta-then-header
Keys '{ESC}'; RClick 330 150; RClick 80 199; Shot a5-beta-then-sidepanel
Keys '{ESC}'; RClick 330 150; Click 300 560; Shot a6-left-click-closes
Close-It $p
# B: breadcrumbs and compact paths, switched from the Options window.
$p = Open new "$s\folder\inner\deepest" ''
Keys '{BACKSPACE}'; Keys '{BACKSPACE}'; Shot b1-trail
Click 440 46; Shot b2-clicked-dimmed-deepest
Keys '{BACKSPACE}'; Keys '{BACKSPACE}'
Keys '^,'; Keys 'compact'; Shot b3-option-compact; Keys '{ENTER}'; Shot b4-option-compact-off; Keys '{ESC}'; Keys '{ESC}'; Shot b5-full-path
Keys '^,'; Keys 'breadcrumb'; Keys '{ENTER}'; Shot b6-option-breadcrumbs-off; Keys '{ESC}'; Keys '{ESC}'; Shot b7-no-trail
if ($p.HasExited) { throw "Lumen had closed or crashed: $($p.ExitCode)" }
Keys '%{F4}'; Start-Sleep 3
Copy-Item $cfg "$out\config-after.txt"
if (!$p.HasExited) { Stop-Process $p; throw 'Alt+F4 did not close Lumen' }
if ($p.ExitCode) { throw "Lumen quit with an error: $($p.ExitCode)" }
# C: memory, against the latest release. Lumen frees the search index 5 minutes
# after the path box closes, hence the long wait.
if ($env:MEMORY -eq 'false') { return }
$p = Open old "$s" ''; Start-Sleep 45; Mem $p "$env:OLD, open 50 s"; Close-It $p
$p = Open new "$s" ''; Start-Sleep 45; Mem $p 'new, open 50 s'
Keys '^l'; Keys 'deep'; Shot c1-search-early; Start-Sleep 40; Shot c2-search-40s-later; Mem $p 'new, path box open 40 s'
Keys '{ESC}'; Keys '{ESC}'; $t = Get-Date; Shot c3-closed
Start-Sleep 270; Mem $p ("new, {0:n0} s after closing" -f ((Get-Date) - $t).TotalSeconds)
Start-Sleep 50; Mem $p ("new, {0:n0} s after closing" -f ((Get-Date) - $t).TotalSeconds)
Keys '^l'; Keys 'deep'; Start-Sleep 40; Shot c4-search-again; Mem $p 'new, path box open again'
Close-It $p
