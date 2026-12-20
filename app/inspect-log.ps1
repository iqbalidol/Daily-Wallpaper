$base = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC"
Write-Output "exists: $(Test-Path $base)"
if (Test-Path $base) { Get-ChildItem $base | ForEach-Object { $_.Name } }
$vswhere = "C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe"
Write-Output "vswhere: $(Test-Path $vswhere)"
if (Test-Path $vswhere) {
  & $vswhere -latest -products * -property installationPath
}
