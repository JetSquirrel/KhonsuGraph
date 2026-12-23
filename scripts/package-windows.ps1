# Zip the Windows release: the window that `nsh package` builds, khonsu.exe
# (the command line) beside it, and the built-in plugins, laid out the way they
# find each other (plugins\<id>\ beside the executables).
# Not code-signed; SmartScreen warns on first run.
#
# Usage: scripts/package-windows.ps1 <dir with the release khonsu and plugins> <out.zip> [version]
# Run from the repository root. Needs nsh (https://nsh.dev/docs/installation).
param([string]$Bin, [string]$Out, [string]$Version = "")
$ErrorActionPreference = "Stop"
$built = Join-Path ([System.IO.Path]::GetTempPath()) ("khonsugraph-" + [guid]::NewGuid())
$nshArgs = @("package", "--target", "windows", "-o", $built)
if ($Version) {
  # The build number is one whole number that must grow with every release: 1.2.3 is 10203.
  $number = [version]($Version -replace '[-+].*$', '')
  $build = $number.Major * 10000 + $number.Minor * 100 + [Math]::Max($number.Build, 0)
  $nshArgs += @("--app-version", $Version, "--build", $build)
}
Push-Location app
try { & nsh @nshArgs; if ($LASTEXITCODE -ne 0) { throw "nsh package failed" } } finally { Pop-Location }
# nsh writes a directory with the runner and the bundle, and a zip of it: take the directory.
$window = Get-ChildItem $built -Directory | Select-Object -First 1
if (-not $window) { throw "nsh package made no directory in $built" }

$dir = [System.IO.Path]::GetFileNameWithoutExtension($Out)
if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
Copy-Item -Recurse $window.FullName $dir
Copy-Item "$Bin/khonsu.exe", LICENSE, README.md $dir
foreach ($id in "csv") {
  $target = "$dir/plugins/$id"
  New-Item -ItemType Directory $target | Out-Null
  Copy-Item "$Bin/khonsu-plugin-$id.exe", "plugins/$id/khonsu-plugin.json" $target
  # Investigation templates a plugin ships: files that are read, never run.
  if (Test-Path "plugins/$id/templates") { Copy-Item -Recurse "plugins/$id/templates" $target }
}
if (Test-Path $Out) { Remove-Item $Out }
Compress-Archive -Path $dir -DestinationPath $Out -CompressionLevel Optimal
Remove-Item -Recurse -Force $dir, $built
