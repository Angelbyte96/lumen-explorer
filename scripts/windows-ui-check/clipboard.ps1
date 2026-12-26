# Copies, cuts and pastes files between Lumen and File Explorer, with the keyboard
# and both ways, on a Windows runner (.github/workflows/windows-ui-check.yml).
# Fails when a case does; clipboard.txt says what each one found.
. $PSScriptRoot\lib.ps1
Add-Type -Namespace U -Name K -MemberDefinition @'
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
'@
$ErrorActionPreference = 'Stop'
$root = 'C:\t\clip'; $shell = New-Object -ComObject Shell.Application; $script:failed = 0
function Say($l) { $l; $l >> "$out\clipboard.txt" }
function Check($name, $ok) { if (!$ok) { $script:failed++ }; Say ('{0} - {1}' -f ($ok ? 'ok  ' : 'FAIL'), $name); Shot ('clip-' + ($name -replace '[^\w]+', '-')) }
# Waits up to 8 s for the condition; whether it came true.
function Wait-For([scriptblock]$c) { foreach ($i in 1..40) { if (& $c) { return $true }; Start-Sleep -m 200 }; $false }
# A new folder of this case with these files, each holding its own name.
function New-Dir($name, $files = @()) { $d = "$root\$name"; New-Item -Force -ItemType Directory $d | Out-Null; foreach ($f in $files) { [IO.File]::WriteAllText("$d\$f", $f) }; $d }
function Names($d) { (Get-ChildItem -LiteralPath $d | Sort-Object Name | ForEach-Object Name) -join '|' }
function Key($vk, $up = $false) { [U.K]::keybd_event($vk, 0, ($up ? 2 : 0), 0) }
function Front($h) {
  foreach ($i in 1..50) {
    if ([U.W]::GetForegroundWindow() -eq $h) { Start-Sleep -m 500; return }
    # Windows lets a process that sent the last input change the front window: a key with no meaning.
    Key 0xE8; Key 0xE8 $true; [U.W]::SetForegroundWindow($h) | Out-Null; Start-Sleep -m 200
  }
  throw "window $h did not come to the front"
}
# A File Explorer window on $dir, in front.
function Explorer($dir) {
  $url = ([Uri]$dir).AbsoluteUri; Start-Process explorer.exe "`"$dir`""
  foreach ($i in 1..75) {
    $w = @($shell.Windows() | Where-Object { $_.LocationURL -eq $url })[0]
    if ($w -and !$w.Busy) { Start-Sleep 1; Front $w.HWND; return $w }
    Start-Sleep -m 200
  }
  throw "File Explorer did not open $dir"
}
# Selects every file of an Explorer window, its list with the keyboard.
function Select-All($w) { $first = $true; foreach ($i in @($w.Document.Folder.Items())) { $w.Document.SelectItem($i, ($first ? 29 : 1)); $first = $false }; Start-Sleep -m 400 }
function Clip-State {
  $d = [Windows.Forms.Clipboard]::GetDataObject()
  if (!$d -or !$d.GetFormats().Count) { return 'empty' }
  if (!$d.GetDataPresent('FileDrop')) { return 'no files: ' + ($d.GetFormats() -join ', ') }
  $e = $d.GetData('Preferred DropEffect'); $v = $e ? $e.ReadByte() : 'none'
  "effect $v, files " + (($d.GetData('FileDrop') | ForEach-Object { Split-Path $_ -Leaf }) -join '|')
}
$two = 'año ñandú 1.txt', 'b c.txt'; $both = ($two | Sort-Object) -join '|'

$from = New-Dir 'exp-copy' $two; $to = New-Dir 'exp-copy-to'
$w = Explorer $from; Select-All $w; Keys '^c'; Say "Explorer copied: $(Clip-State)"
$p = Open new $to ''; Keys '^v'
Check 'Explorer copy pastes in Lumen and stays' ((Wait-For { (Names $to) -eq $both }) -and (Names $from) -eq $both)
Close-It $p; $w.Quit()

$from = New-Dir 'exp-cut' $two; $to = New-Dir 'exp-cut-to'
$w = Explorer $from; Select-All $w; Keys '^x'; Say "Explorer cut: $(Clip-State)"
$p = Open new $to ''; Keys '{ESC}'; Say "after Esc in Lumen: $(Clip-State)"; Keys '^v'
Check 'Explorer cut moves to Lumen, Esc before it changes nothing' ((Wait-For { (Names $to) -eq $both }) -and (Wait-For { !(Names $from) }))
Start-Sleep 1; $c = Clip-State; Say "after Lumen pasted it: $c"
Check 'Explorer cut leaves the clipboard once pasted' ($c -eq 'empty')
Close-It $p; $w.Quit()

$from = New-Dir 'lum-copy' $two; $to = New-Dir 'lum-copy-to'; $to2 = New-Dir 'lum-copy-closed'
$p = Open new $from ''; Keys '^a'; Keys '^c'; Say "Lumen copied: $(Clip-State)"
$w = Explorer $to; Select-All $w; Keys '^v'
Check 'Lumen copy pastes in Explorer and stays' ((Wait-For { (Names $to) -eq $both }) -and (Names $from) -eq $both)
$w.Quit(); Front $p.MainWindowHandle; Keys '^a'; Keys '^c'; Keys '%{F4}'; $p.WaitForExit(5000) | Out-Null
$w = Explorer $to2; Keys '^v'
Check 'Lumen copy still pastes after Lumen closed' ($p.HasExited -and (Wait-For { (Names $to2) -eq $both }))
$w.Quit()

$from = New-Dir 'lum-cut' ($two + 'stays.md'); $to = New-Dir 'lum-cut-to'; Remove-Item "$from\stays.md"
$p = Open new $from ''; Keys '^a'; Keys '^x'; Say "Lumen cut: $(Clip-State)"; Shot clip-lumen-cut-greyed
$w = Explorer $to; Keys '^v'
Check 'Lumen cut moves to Explorer' ((Wait-For { (Names $to) -eq $both }) -and (Wait-For { !(Names $from) }))
Start-Sleep 1; Say "after Explorer pasted it: $(Clip-State)"
foreach ($f in $two) { [IO.File]::WriteAllText("$from\$f", 'a new file of the same name') }
Front $p.MainWindowHandle; Start-Sleep 1; Shot clip-lumen-after-explorer-moved-its-cut
$c = Clip-State; Say "after Lumen saw its cut was gone: $c"
Close-It $p; $p = Open new (New-Dir 'lum-cut-again') ''; Keys '^v'; Start-Sleep 2
Check 'Lumen cut that Explorer moved is over, new files of its names stay' ($c -eq 'empty' -and (Names $from) -eq $both -and !(Names "$root\lum-cut-again"))
Close-It $p; $w.Quit()

$from = New-Dir 'text' $two; $to = New-Dir 'text-to'
$p = Open new $from ''; Keys '^a'; Keys '^c'; [Windows.Forms.Clipboard]::SetText('words'); Close-It $p
$p = Open new $to ''; Keys '^v'; Start-Sleep 2
Check 'Text copied after the files pastes nothing' (!(Names $to))
Close-It $p

# The first Esc drops the selection of several, the second the cut.
$from = New-Dir 'esc' $two
$p = Open new $from ''; Keys '^a'; Keys '^x'; Keys '{ESC}'; Keys '{ESC}'; $c = Clip-State; Say "after Esc on Lumen's cut: $c"
Check 'Esc takes a cut of Lumen off the clipboard' ($c -eq 'empty')
Close-It $p

$from = New-Dir 'held' @('one.txt')
$p = Open new $from ''; Keys '^a'; Keys '^c'
Key 0x11; foreach ($i in 1..40) { Key 0x56; Start-Sleep -m 50 }; Key 0x56 $true; Key 0x11 $true; Start-Sleep 2
Check "Ctrl+V held for 2 s pastes once" ((Get-ChildItem $from).Count -eq 2)
Key 0x11; Key 0x56; Key 0x11 $true; Start-Sleep -m 100; Key 0x56 $true; Start-Sleep 2
Check 'Ctrl let go before V still pastes, once' ((Get-ChildItem $from).Count -eq 3)
Close-It $p
if ($script:failed) { throw "$($script:failed) clipboard case(s) failed" }
