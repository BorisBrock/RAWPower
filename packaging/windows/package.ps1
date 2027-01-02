# Packs the app into .build\windows\packages\, after windows_build.cmd has built it:
#   RawPower-<version>-windows-x64.zip   portable folder
#   RawPower-<version>-windows-x64.msi   installer
# Needs the .NET SDK, for WiX, which makes the installer.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location "$PSScriptRoot\..\.."

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$name = "RawPower-$version-windows-x64"
$build = "$PWD\.build\windows"
$out = "$build\packages"
$app = "$out\$name"
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item $app -ItemType Directory | Out-Null

Copy-Item "$build\release\raw-power.exe" $app
Copy-Item "$build\release\onnxruntime.dll", "$build\release\dxcompiler.dll" $app
# The C++ runtime, which is not part of Windows.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$runtime = & $vswhere -latest -products * -find 'VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT\msvcp140.dll' |
    Sort-Object { (Get-Item $_).VersionInfo.FileVersionRaw } | Select-Object -Last 1
if (-not $runtime) { throw 'The C++ runtime of Visual Studio was not found' }
Copy-Item "$(Split-Path $runtime)\*.dll" $app
Copy-Item LICENSE "$app\LICENSE.txt"
Copy-Item README.md $app
Copy-Item licenses $app -Recurse
Compress-Archive $app "$app.zip"

# The installer shows the license, but only as RTF.
$text = (Get-Content LICENSE) -replace '([\\{}])', '\$1' -join "\par`r`n"
Set-Content "$out\license.rtf" "{\rtf1\ansi{\fonttbl{\f0 Segoe UI;}}\f0\fs18 $text}" -Encoding ascii

# Newer versions of WiX are not free for everyone.
$wix = "$build\tools\wix.exe"
if (-not (Test-Path $wix)) {
    dotnet tool install wix --version 5.0.2 --tool-path "$build\tools"
}
& $wix extension add --global WixToolset.UI.wixext/5.0.2
# Versions of installers are only numbers, without "-rc1".
& $wix build packaging\windows\installer.wxs -arch x64 -ext WixToolset.UI.wixext `
    -d "Version=$($version -replace '-.*')" -d "License=$out\license.rtf" `
    -d "App=$app" -d "Assets=$PWD\assets" -d "Images=$PSScriptRoot" `
    -pdbtype none -o "$app.msi"
Remove-Item "$out\license.rtf"
Remove-Item $app -Recurse

Get-ChildItem $out
