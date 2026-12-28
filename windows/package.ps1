# Builds dist\VocalInk-windows-x64-setup.exe and dist\VocalInk-windows-x64.zip.
# Needs Rust, Visual Studio's C++ tools, Python 3 and Inno Setup 6.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '..')

# The speech engine would otherwise be compiled for the processor of the building
# computer and crash on others.
$env:TRANSCRIBE_CMAKE_ARGS = '-DGGML_NATIVE=OFF'
cargo build --release -p vocalink -p vocalink-assistant
$target = if ($env:CARGO_TARGET_DIR) { "$env:CARGO_TARGET_DIR\release" } else { 'target\release' }
$found = Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1
$version = $found.Matches[0].Groups[1].Value

$stage = 'dist\VocalInk'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "$target\vocalink.exe", "$target\vocalink-assistant.exe", 'LICENSE', 'windows\README.txt' $stage
# Else Python reads cargo's output in the Windows code page and fails on a name.
$env:PYTHONUTF8 = '1'
python tools\third-party.py "$stage\THIRD-PARTY.txt"

# Microsoft's C++ libraries, next to the programs: not every computer has them,
# and installing them for everybody would need an administrator.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$studio = & $vswhere -latest -property installationPath
$crt = Get-ChildItem "$studio\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory |
    Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw 'the Visual C++ libraries were not found' }
Copy-Item "$($crt.FullName)\msvcp140*.dll", "$($crt.FullName)\vcruntime140*.dll" $stage

Compress-Archive -Force -Path $stage -DestinationPath 'dist\VocalInk-windows-x64.zip'

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $iscc)) { throw 'Inno Setup 6 is not installed' }
& $iscc /Qp "/DVersion=$version" windows\installer.iss
Write-Output 'Done: dist\VocalInk-windows-x64-setup.exe and .zip'
