# Watches every color scheme's moving scene on a Windows runner
# (.github/workflows/windows-ui-check.yml): that it moves, that it holds still when
# it should, and that the Options window switches it. Fails when a case does;
# backdrop.txt says what each one found, with the CPU each motion takes. The
# runner draws in software, so there the whole process costs far more than with
# a graphics card.
. $PSScriptRoot\lib.ps1
$script:failed = 0
function Say($l) { $l; $l >> "$out\backdrop.txt" }
function Check($name, $ok) { if (!$ok) { $script:failed++ }; Say ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name) }
# A hash of the empty part of the list: nothing but the scene changes there.
function Look {
  $i = [Drawing.Bitmap]::new(700, 300); $g = [Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(230, 250, 0, 0, $i.Size)
  $m = [IO.MemoryStream]::new(); $i.Save($m, [Drawing.Imaging.ImageFormat]::Bmp); $g.Dispose(); $i.Dispose()
  [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($m.ToArray()))
}
# Whether any of five looks half a second apart differs from the first.
function Moves { $first = Look; foreach ($n in 1..5) { Start-Sleep -m 500; if ((Look) -ne $first) { return $true } }; $false }
function Scene($scheme, $motion = 'fluid') { "color_scheme = $scheme`nanimated_backdrop = true`nbackdrop_motion = $motion" }
# CPU of the whole process over 10 s, in % of one core, once it has settled.
function Cpu($p, $n) {
  Start-Sleep 5; $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 10
  $p.Refresh(); Say ('cpu  - {0,-18} {1,6:n1} %' -f $n, (($p.TotalProcessorTime.TotalMilliseconds - $a) / 100))
}

foreach ($scheme in 'Aurora', 'Gentleman', 'Dracula', 'Space', 'Pollux', 'Eridanus', 'Regulus', 'Sirius', 'Altair') {
  $p = Open new "$s" (Scene $scheme); Shot "s-$scheme"
  Check "$scheme moves" (Moves)
  Close-It $p
}
$p = Open new "$s" (Scene 'Lumen'); Shot s-Lumen-none; Check 'Lumen has no scene' (!(Moves)); Close-It $p
$p = Open new "$s" ((Scene 'Aurora') + "`nanimations = false"); Check 'Animations off holds it still' (!(Moves)); Close-It $p

# From the Options window: off, on, and from Smooth down to Still.
$p = Open new "$s" 'color_scheme = Aurora'; Shot o1-off
Check 'Off, nothing moves' (!(Moves))
Keys '^,'; Keys 'backdrop'; Shot o2-one-row; Keys '{ENTER}'; Shot o3-on-two-rows; Keys '{ESC}'; Keys '{ESC}'
Check 'The switch turns it on' (Moves)
Keys '^,'; Keys 'backdrop'; Keys '{DOWN}'; Keys '{ENTER}'; Shot o4-motions
Keys '{DOWN}'; Keys '{DOWN}'; Keys '{ENTER}'; Keys '{ESC}'; Keys '{ESC}'; Keys '{ESC}'; Shot o5-still
Check 'Still holds it still, on view' (!(Moves))
$kept = @(Get-Content $cfg) -join '; '; Say "settings: $kept"
Check 'The settings keep both' ($kept -like '*animated_backdrop = true*' -and $kept -like '*backdrop_motion = still*')
Close-It $p

foreach ($motion in 'fluid', 'smooth', 'calm', 'still') {
  $p = Open new "$s" (Scene 'Aurora' $motion); $moves = Moves
  Check "At $motion it $($motion -eq 'still' ? 'holds still' : 'moves')" ($moves -eq ($motion -ne 'still')); Cpu $p $motion; Close-It $p
}
# What Lumen takes without a scene, now and in the latest release.
$p = Open new "$s" ''; Cpu $p 'no scene'; Close-It $p
$p = Open old "$s" ''; Cpu $p "$env:OLD"; Close-It $p

# A click on the empty left end of the taskbar takes the focus away and covers nothing.
$p = Open new "$s" (Scene 'Aurora'); $h = $p.MainWindowHandle
function Focused { [U.W]::GetForegroundWindow() -eq $h }
Click 60 745; Shot f1-unfocused
Check 'The taskbar has the focus' (!(Focused)); Check 'Without the focus it stops' (!(Moves)); Cpu $p 'unfocused'
Click 500 620; Shot f2-focused; Check 'With the focus back it goes on' ((Focused) -and (Moves))
Start-Sleep 122; Shot f3-resting; Check 'After two minutes without input it rests' ((Focused) -and !(Moves)); Cpu $p 'resting'
Move-To 520 400; Move-To 540 420; Check 'The pointer wakes it' (Moves)
Close-It $p
if ($script:failed) { throw "$($script:failed) backdrop case(s) failed" }
