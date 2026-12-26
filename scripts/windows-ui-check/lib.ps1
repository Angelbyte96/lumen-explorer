# Helpers for drive.ps1: open Lumen, move the mouse, type, take screenshots and
# measure memory. Coordinates are pixels of the screen, with Lumen's window at 0,0.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace U -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
'@
[U.W]::SetProcessDPIAware() | Out-Null
$out = 'C:\t\out'; $cfg = "$env:APPDATA\lumen\config"; $s = "$env:USERPROFILE\samples"
function Shot($n) {
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $i = [Drawing.Bitmap]::new($b.Width, $b.Height); $g = [Drawing.Graphics]::FromImage($i)
  $g.CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save("$out\$n.png"); $g.Dispose(); $i.Dispose()
}
function Move-To($x, $y) { [U.W]::SetCursorPos($x, $y) | Out-Null; [U.W]::mouse_event(1, 1, 0, 0, 0); Start-Sleep -m 250 }
function Click($x, $y) { Move-To $x $y; [U.W]::mouse_event(2,0,0,0,0); Start-Sleep -m 60; [U.W]::mouse_event(4,0,0,0,0); Start-Sleep -m 900 }
function RClick($x, $y) { Move-To $x $y; [U.W]::mouse_event(8,0,0,0,0); Start-Sleep -m 60; [U.W]::mouse_event(16,0,0,0,0); Start-Sleep -m 1800 }
function Keys($k) { [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -m 900 }
function Mem($p, $n) {
  $p.Refresh()
  $ws = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($p.Id)").WorkingSetPrivate
  $l = '{0,-34} private commit {1,6:n1} MB   private working set {2,6:n1} MB' -f $n, ($p.PrivateMemorySize64/1MB), ($ws/1MB)
  $l; $l >> "$out\memory.txt"
}
# Opens C:\t\<build>\lumen.exe on a folder, always at the same place and size and
# in English. The settings are written first: without them Lumen Setup opens.
function Open($build, $folder, $config) {
  New-Item -Force -ItemType Directory (Split-Path $cfg) | Out-Null
  Set-Content $cfg ("window = 960x640`nlanguage = en`n" + $config)
  $p = Start-Process "C:\t\$build\lumen.exe" -ArgumentList "`"$folder`"" -PassThru
  Start-Sleep 6; $p.Refresh()
  if ($p.HasExited) { throw "Lumen exited: $($p.ExitCode)" }
  [U.W]::SetWindowPos($p.MainWindowHandle, 0, 0, 0, 960, 640, 0x40) | Out-Null
  [U.W]::SetForegroundWindow($p.MainWindowHandle) | Out-Null
  Start-Sleep 1; $p
}
# Fails when Lumen closed by itself.
function Close-It($p) { if ($p.HasExited) { throw "Lumen had closed or crashed: $($p.ExitCode)" }; Stop-Process $p; $p.WaitForExit() }
New-Item -Force -ItemType Directory "$s\folder\inner\deepest" | Out-Null
'hello' > "$s\note.txt"; 'a' > "$s\alpha.txt"; 'b' > "$s\beta.md"; 'x' > "$s\folder\inner\deep.txt"
