<#
.SYNOPSIS
  Removes HKMCP Hub. Run it in PowerShell opened with "Run as administrator".
.EXAMPLE
  .\uninstall.ps1          # keeps the data in C:\ProgramData\HKMCP-Hub
  .\uninstall.ps1 -Purge   # deletes the data too
#>
param([switch]$Purge)
$ErrorActionPreference = 'Stop'
$folder = Join-Path $env:ProgramFiles 'HKMCP Hub'
$exe = Join-Path $folder 'hkmcp-hub.exe'
if (-not (Test-Path $exe)) { throw 'HKMCP Hub is not installed.' }
$what = @('uninstall'); if ($Purge) { $what += '--purge' }
& $exe @what
if ($LASTEXITCODE -ne 0) { throw 'The service was not removed.' }
Remove-Item -Recurse -Force $folder
$path = [Environment]::GetEnvironmentVariable('Path', 'Machine')
[Environment]::SetEnvironmentVariable('Path', (($path -split ';' | Where-Object { $_ -ne $folder }) -join ';'), 'Machine')
