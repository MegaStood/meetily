<#
.SYNOPSIS
  Copies the oneAPI runtime files the SYCL build of llama-helper needs into
  the pack folder, so the person never installs oneAPI.

.DESCRIPTION
  The list follows llama.cpp's own Windows SYCL release (release.yml, job
  windows-sycl). A name is a wildcard so that a oneAPI update that bumps a
  DLL's number (mkl_core.2 -> mkl_core.3, sycl8 -> sycl9) still matches.
  check-dlls.ps1 then proves that nothing the helper loads at start-up is
  missing. Intel's runtime libraries may be redistributed with an app
  (Intel Simplified Software License).
#>
param(
  [Parameter(Mandatory = $true)][string]$OneApiRoot,
  [Parameter(Mandatory = $true)][string]$PackDir,
  # Folder of the Level Zero SDK; its ze_loader.dll is shipped like
  # llama.cpp's release does, when oneAPI has none.
  [string]$LevelZeroSdk = ''
)

$ErrorActionPreference = 'Stop'

# Folder under the oneAPI root => file name patterns.
$wanted = [ordered]@{
  'compiler/latest/bin' = @(
    'sycl?.dll', 'ur_loader*.dll', 'ur_adapter_level_zero*.dll', 'ur_win_proxy_loader.dll',
    'svml_dispmd.dll', 'libmmd.dll', 'libiomp5md.dll', 'sycl-ls.exe'
  )
  'mkl/latest/bin' = @(
    'mkl_sycl_blas.*.dll', 'mkl_core.*.dll', 'mkl_def.*.dll', 'mkl_avx2.*.dll',
    'mkl_tbb_thread.*.dll', 'mkl_intel_thread.*.dll', 'libimalloc.dll'
  )
  'dnnl/latest/bin' = @('dnnl.dll')
  'tbb/latest/bin'  = @('tbb12.dll')
  'tcm/latest/bin'  = @('tcm.dll', 'libhwloc-*.dll')
  'umf/latest/bin'  = @('umf.dll')
}

New-Item -ItemType Directory -Force -Path $PackDir | Out-Null
$missing = @()
foreach ($folder in $wanted.Keys) {
  $dir = Join-Path $OneApiRoot $folder
  foreach ($pattern in $wanted[$folder]) {
    $files = @(Get-ChildItem -Path $dir -Filter $pattern -File -ErrorAction SilentlyContinue)
    if ($files.Count -eq 0) { $missing += "$folder/$pattern"; continue }
    foreach ($file in $files) {
      Copy-Item $file.FullName -Destination $PackDir -Force
      Write-Host ("  {0,-34} {1,8:N1} MB" -f $file.Name, ($file.Length / 1MB))
    }
  }
}

$zeLoader = @($OneApiRoot, $LevelZeroSdk) | Where-Object { $_ -and (Test-Path $_) } |
  ForEach-Object { Get-ChildItem -Path $_ -Recurse -Filter 'ze_loader.dll' -File -ErrorAction SilentlyContinue } |
  Select-Object -First 1
if ($zeLoader) {
  Copy-Item $zeLoader.FullName -Destination $PackDir -Force
  Write-Host "  ze_loader.dll from $($zeLoader.DirectoryName)"
} else {
  Write-Host "  ze_loader.dll not found; the Intel graphics driver brings its own"
}

if ($missing.Count -gt 0) {
  # Not fatal by itself: check-dlls.ps1 decides whether a missing file matters.
  Write-Warning ("Not found in oneAPI: " + ($missing -join ', '))
}
