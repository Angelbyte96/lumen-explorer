# Writes a color theme on a Windows runner (.github/workflows/windows-ui-check.yml):
# made from Options, changed by saving its file, broken, deleted and put back.
# Fails when a case does; themes.txt says what each one found.
. $PSScriptRoot\lib.ps1
$dir = Join-Path (Split-Path $cfg) 'themes'; $file = "$dir\my-theme.txt"; $script:failed = 0
Remove-Item -Recurse -Force -ErrorAction Ignore $dir
function Say($l) { $l; $l >> "$out\themes.txt" }
function Check($name, $ok) { if (!$ok) { $script:failed++ }; Say ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name) }
# The color of the empty part of the list: the theme's background.
function Back {
  $i = [Drawing.Bitmap]::new(1, 1); $g = [Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(500, 500, 0, 0, $i.Size)
  $c = $i.GetPixel(0, 0); $g.Dispose(); $i.Dispose(); '#{0:x2}{1:x2}{2:x2}' -f $c.R, $c.G, $c.B
}
# Saves the theme and gives Lumen time to see it.
function Save($bg, $text, $accent, $more = '') { Set-Content $file "name = Forest`nbackground = $bg`ntext = $text`naccent = $accent`n$more"; Start-Sleep 2 }
function Scheme-List { Keys '^,'; Keys 'color scheme'; Keys '{ENTER}' }
function Leave { Keys '{ESC}'; Keys '{ESC}' }
function Kept { @(Get-Content $cfg | Where-Object { $_ -like 'color_scheme = *' }) -join '|' }

$p = Open new "$s" ''; $plain = Back; Say "Lumen's own background: $plain"
# Lumen is the fourth line; up from the first one goes to the last, Open themes folder, over Create a theme.
Scheme-List; Shot t1-list; foreach ($n in 1..5) { Keys '{UP}' }; Shot t2-create; Keys '{ENTER}'; Start-Sleep 1; Shot t3-created
Check 'Create a theme writes a file' (Test-Path $file)
Check 'and chooses it' ((Kept) -eq 'color_scheme = My theme')
Check 'It starts from the colors in use' ((Back) -eq $plain)
Copy-Item $file "$out\my-theme.txt"

# Closing the themes tab and opening it again, new in this release too.
Keys '^w'; Shot t4-tab-closed; Keys '^+t'; Start-Sleep 1; Shot t5-tab-back

Close-It $p
Save '#101a14' '#e6f0e8' '#68c38e'
$p = Open new "$s" 'color_scheme = Forest'; Shot t6-dark; Check "A chosen theme shows at start ($(Back))" ((Back) -eq '#101a14')
Save '#fbf6ea' '#4a4038' '#0a7d5a'; Shot t7-light; Check "Saving the file changes the window ($(Back))" ((Back) -eq '#fbf6ea')
# As editors that write another file and rename it over this one.
Set-Content "$dir\other.tmp" "name = Forest`nbg = #1a1024`ntext = #eee`naccent = #b48cff"; Move-Item -Force "$dir\other.tmp" $file; Start-Sleep 2
Check "So does a file renamed over it ($(Back))" ((Back) -eq '#1a1024')
Set-Content $file "name = Forest`nbackground = #fff"; Start-Sleep 2
Check "A broken file keeps the last colors ($(Back))" ((Back) -eq '#1a1024')
Save '#101a14' '#55605a' '#ffee00' "link = blue`nfoo = 1"; Check "and a good one shows again ($(Back))" ((Back) -eq '#101a14')
Scheme-List; Shot t8-notes; Leave

Remove-Item $file; Start-Sleep 2; Check "Without its file Lumen's own colors show ($(Back))" ((Back) -eq $plain)
Scheme-List; Shot t9-missing; Leave; Check 'and the choice is kept' ((Kept) -eq 'color_scheme = Forest')
Save '#101a14' '#e6f0e8' '#68c38e'; Check "The file back, so is the theme ($(Back))" ((Back) -eq '#101a14')
# The whole folder deleted and made again: Options reads it.
Remove-Item -Recurse -Force $dir; Start-Sleep 2; Check "The folder deleted, Lumen's own colors show ($(Back))" ((Back) -eq $plain)
New-Item -ItemType Directory $dir | Out-Null; Save '#fbf6ea' '#4a4038' '#0a7d5a'; Scheme-List; Leave
Check "Made again, the theme shows ($(Back))" ((Back) -eq '#fbf6ea')
Close-It $p; Remove-Item -Recurse -Force $dir
if ($script:failed) { throw "$($script:failed) theme case(s) failed" }
