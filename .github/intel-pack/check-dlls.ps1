<#
.SYNOPSIS
  Fails when a DLL that the pack's programs load at start-up is in neither
  the pack nor Windows itself.

.DESCRIPTION
  Walks the import tables (dumpbin /dependents, so run it in a Visual Studio
  developer shell) from each start file through every DLL found in the pack.
  DLLs that load later by name (the Level Zero adapters, the graphics driver)
  do not show up here; the helper run on the build machine covers those.
#>
param(
  [Parameter(Mandatory = $true)][string]$PackDir,
  [string[]]$Start = @('llama-helper.exe'),
  # DLLs the Intel graphics driver installs in System32 (ze_loader.dll);
  # expected to be absent on a build machine without that driver.
  [string[]]$FromDriver = @()
)

$ErrorActionPreference = 'Stop'
$system = Join-Path $env:SystemRoot 'System32'

function Get-Dependents([string]$path) {
  $lines = & dumpbin /nologo /dependents $path
  if ($LASTEXITCODE -ne 0) { throw "dumpbin failed on $path" }
  # Only the names listed under "Image has the following dependencies"
  # (the header line "Dump of file <path>.dll" also ends in .dll).
  $inList = $false
  foreach ($line in $lines) {
    $text = $line.Trim()
    if ($text -like 'Image has the following delay load dependencies*') { $inList = $false; continue }
    if ($text -like 'Image has the following*dependencies*') { $inList = $true; continue }
    if ($text -eq 'Summary') { $inList = $false; continue }
    if ($inList -and $text -match '^[^\s\\/:]+\.dll$') { $text }
  }
}

$seen = @{}
$queue = [System.Collections.Generic.Queue[string]]::new()
foreach ($name in $Start) { $queue.Enqueue($name) }
$missing = @()

while ($queue.Count -gt 0) {
  $name = $queue.Dequeue()
  $key = $name.ToLowerInvariant()
  if ($seen.ContainsKey($key)) { continue }
  $seen[$key] = $true

  $inPack = Join-Path $PackDir $name
  if (Test-Path $inPack) {
    foreach ($dep in Get-Dependents $inPack) { $queue.Enqueue($dep) }
    continue
  }
  # Windows' own DLLs and the API sets of the Universal C Runtime.
  if ($name -like 'api-ms-win-*' -or $name -like 'ext-ms-*' -or (Test-Path (Join-Path $system $name))) { continue }
  if ($FromDriver -contains $name) { Write-Host "$name comes with the Intel graphics driver."; continue }
  $missing += $name
}

Write-Host "Checked $($seen.Count) files reachable from $($Start -join ', ')."
if ($missing.Count -gt 0) {
  Write-Error ("Missing from the pack and from Windows: " + ($missing -join ', '))
  exit 1
}
Write-Host "Every DLL loaded at start-up is in the pack or in Windows."
