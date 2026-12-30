# Compiles Lumen's Windows installer (packaging/windows/installer.iss) from
# target\release\lumen.exe into a folder, and checks that it says what it
# installs. Run it from the repository after `cargo build --release`:
#   scripts\build-windows-installer.ps1 dist
# Used by the Release and "Windows installer check" workflows.
param([Parameter(Mandatory)][string]$OutputDir)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$exe = "$root\target\release\lumen.exe"
if (!(Test-Path $exe)) { throw "No ${exe}: build it first" }
$OutputDir = (New-Item -Force -ItemType Directory $OutputDir).FullName

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (!(Test-Path $iscc)) { throw "No ${iscc}: install Inno Setup 6 (GitHub's Windows runner has it)" }
# Full paths: a [Files] Source and the setup icon are read from the script's own
# folder, not from where ISCC runs.
& $iscc "/DAppVersion=$version" "/DSourceExe=$exe" "/DOutputDir=$OutputDir" "/DIconFile=$root\assets\lumen.ico" "$root\packaging\windows\installer.iss"
if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }

$file = "$OutputDir\lumen-v$version-windows-x86_64-setup.exe"
if (!(Test-Path $file)) { throw "No $file" }
$info = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
# Inno fills both with spaces.
if ($info.ProductName.Trim() -ne 'Lumen') { throw "The setup.exe says '$($info.ProductName)', not Lumen" }
if ($info.ProductVersion.Trim() -ne $version) { throw "The setup.exe says '$($info.ProductVersion)', not $version" }
