<#
.SYNOPSIS
  Installs HKMCP Hub as a Windows service. Run it in PowerShell opened with "Run as administrator".
.EXAMPLE
  .\install.ps1                          # uses the program next to this script
  .\install.ps1 -File C:\hub.exe         # uses another file
  .\install.ps1 -Url https://...         # downloads it and SHA256SUMS from that folder
#>
param([string]$File, [string]$Url)
$ErrorActionPreference = 'Stop'
$name = 'HKMCP-Hub-Windows-x64.exe'
$me = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Open PowerShell with "Run as administrator" and try again.' }
if (-not [Environment]::Is64BitOperatingSystem) { throw 'HKMCP Hub needs 64-bit Windows.' }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
  $sums = $null
  if ($Url) {
    if (-not $Url.StartsWith('https://')) { throw 'The address must start with https://' }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $File = Join-Path $tmp $name; $sums = Join-Path $tmp 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing "$($Url.TrimEnd('/'))/$name" -OutFile $File
    Invoke-WebRequest -UseBasicParsing "$($Url.TrimEnd('/'))/SHA256SUMS" -OutFile $sums
  } elseif (-not $File) {
    $File = Join-Path $PSScriptRoot $name
    $near = Join-Path $PSScriptRoot 'SHA256SUMS'
    if (Test-Path $near) { $sums = $near }
  }
  if (-not (Test-Path $File)) { throw "$File was not found. Put $name next to this script, or use -File or -Url." }
  if ($sums) {
    $line = Get-Content $sums | Where-Object { $_ -match "^([0-9a-f]{64}) [ *]$([regex]::Escape($name))$" }
    if (-not $line -or $line.Substring(0, 64) -ne (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()) { throw "The checksum of $name is wrong. Nothing was installed." }
    Write-Host 'Checksum is right.'
  }
  & $File install
  if ($LASTEXITCODE -ne 0) { throw 'The installation did not finish.' }
  $folder = Join-Path $env:ProgramFiles 'HKMCP Hub'
  $path = [Environment]::GetEnvironmentVariable('Path', 'Machine')
  if (($path -split ';') -notcontains $folder) { [Environment]::SetEnvironmentVariable('Path', "$path;$folder", 'Machine') }
  Write-Host 'In new terminals the command hkmcp-hub is available.'
} finally { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue }
