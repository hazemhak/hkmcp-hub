//! Operations on Windows computers. Each script ends with one object; the worker sends it as JSON.
use super::{Ctx, Fail, conn::Host, files, jobs, page, text};
use crate::logs::redact;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

/// Helpers every script starts with. `Fail` gives an error a code that the hub understands.
macro_rules! script {
    ($s:expr) => {
        concat!(
            "function Fail($code, $text) { throw (New-Object Management.Automation.ErrorRecord (New-Object Exception $text), ('hub:' + $code), 'NotSpecified', $null) }\n",
            "function Ms($d) { if ($d) { ([DateTimeOffset]([DateTime]$d).ToUniversalTime()).ToUnixTimeMilliseconds() } else { $null } }\n",
            "function Wql($s) { $s.Replace('\\', '\\\\').Replace(\"'\", \"\\'\") }\n",
            $s
        )
    };
}
/// Scripts with parameters get them all as one object, `$a`.
macro_rules! with {
    ($s:expr) => {
        concat!("param($a)\n", script!($s))
    };
}

pub const FILES: &str = concat!(
    "param($op, $path, $to, $name, $roots, $hidden, $offset, $limit, $replace, $backup, $recursive, $follow, $ms)\n",
    script!(
        r#"
$ErrorActionPreference = 'Stop'
$reparse = [IO.FileAttributes]::ReparsePoint
function Item($p) { try { Get-Item -LiteralPath $p -Force } catch [Management.Automation.ItemNotFoundException] { $null } }
function IsLink($i) { ($i.Attributes -band $reparse) -and ('Junction', 'SymbolicLink' -contains [string]$i.LinkType) }
function Guard($p, $last) {
    if (-not $roots) { return }
    $root = $roots | Where-Object { $p -eq $_ -or $p.StartsWith($_.TrimEnd('\') + '\', 'OrdinalIgnoreCase') } | Sort-Object Length | Select-Object -First 1
    if (-not $root) { Fail 'outside' "$p is outside the folders that are allowed on this computer." }
    $at = $root.TrimEnd('\')
    $parts = @($p.Substring($at.Length).Split('\') | Where-Object { $_ })
    for ($i = 0; $i -lt $parts.Count; $i++) {
        $at = $at + '\' + $parts[$i]
        if ($i -eq $parts.Count - 1 -and -not $last) { break }
        $x = Item $at
        if (-not $x) { break }
        if (IsLink $x) { Fail 'outside' "$at is a link to another place, and links are not followed where only some folders are allowed." }
    }
}
function One($i) {
    $dir = $i -is [IO.DirectoryInfo]
    $link = $false
    if ($i.Attributes -band $reparse) { $link = [bool](IsLink $i) }
    $o = @{ name = $i.Name; modified = Ms $i.LastWriteTimeUtc; created = Ms $i.CreationTimeUtc; hidden = [bool]($i.Attributes -band [IO.FileAttributes]::Hidden); system = [bool]($i.Attributes -band [IO.FileAttributes]::System); read_only = [bool]($i.Attributes -band [IO.FileAttributes]::ReadOnly) }
    if ($link) { $o.kind = 'link'; if ($dir) { $o.leads_to = 'folder' } else { $o.leads_to = 'file' } } elseif ($dir) { $o.kind = 'folder' } else { $o.kind = 'file' }
    if (-not $dir) { $o.size = $i.Length }
    $o
}
function Need($p) { $i = Item $p; if (-not $i) { Fail 'not_found' "$p does not exist." }; $i }
function Free($p) { if (Test-Path -LiteralPath $p) { Fail 'exists' "$p exists already." } }
switch ($op) {
    'drives' {
        $list = @([IO.DriveInfo]::GetDrives() | ForEach-Object {
            $o = @{ name = $_.Name; kind = $_.DriveType.ToString().ToLower(); ready = $_.IsReady }
            if ($_.IsReady) { $o.label = $_.VolumeLabel; $o.format = $_.DriveFormat; $o.total = $_.TotalSize; $o.free = $_.AvailableFreeSpace }
            $o
        })
        if ($roots) { $list = @($list | Where-Object { $d = $_.name; $roots | Where-Object { $_.StartsWith($d, 'OrdinalIgnoreCase') } }) }
        @{ drives = $list; allowed = @($roots) }
    }
    'list' {
        Guard $path $true
        $i = Need $path
        if ($i -isnot [IO.DirectoryInfo]) { Fail 'failed' "$path is not a folder." }
        $all = @($i.GetFileSystemInfos() | Where-Object { $hidden -or -not ($_.Attributes -band [IO.FileAttributes]::Hidden) } | Sort-Object @{ Expression = { $_ -isnot [IO.DirectoryInfo] } }, Name)
        $next = $null
        if ($offset + $limit -lt $all.Count) { $next = $offset + $limit }
        @{ path = $path; total = $all.Count; next_offset = $next; entries = @($all | Select-Object -Skip $offset -First $limit | ForEach-Object { One $_ }) }
    }
    'info' {
        Guard $path ([bool]$follow)
        $i = Need $path
        $o = One $i
        $o.path = $path
        if ($o.kind -eq 'link') { $o.link_target = [string](@($i.Target)[0]) ; if ($follow) { $o.kind = $o.leads_to } }
        try { $o.owner = (Get-Acl -LiteralPath $path).Owner } catch { }
        $o.attributes = $i.Attributes.ToString()
        $o
    }
    'target' {
        Guard $path $true
        $i = Item $path
        if ($i -is [IO.DirectoryInfo]) { Fail 'exists' "$path is a folder." }
        if (-not $i -and -not (Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($path)))) { Fail 'not_found' 'The folder does not exist.' }
        @{ exists = [bool]$i }
    }
    'swap' {
        Guard $to $true
        if ($replace) {
            if ($backup) { [IO.File]::Replace($path, $to, $backup, $true) } else { [IO.File]::Replace($path, $to, [NullString]::Value, $true) }
        } else { Free $to; [IO.File]::Move($path, $to) }
        @{ ok = $true }
    }
    'unlink' { Guard $path $true; if (Test-Path -LiteralPath $path) { [IO.File]::Delete($path) }; @{ ok = $true } }
    'mkdir' { Guard $path $true; [void][IO.Directory]::CreateDirectory($path); @{ ok = $true } }
    'move' {
        Guard $path $false; Guard $to $true
        $i = Need $path
        if ($path -ine $to) { Free $to }
        if ($i -is [IO.DirectoryInfo] -and [IO.Path]::GetPathRoot($path) -ieq [IO.Path]::GetPathRoot($to)) { [IO.Directory]::Move($path, $to) } else { Move-Item -LiteralPath $path -Destination $to }
        @{ ok = $true }
    }
    'copy' {
        Guard $path $true; Guard $to $true
        $i = Need $path
        if ($i -is [IO.DirectoryInfo]) {
            Free $to
            if ($roots) { Get-ChildItem -LiteralPath $path -Recurse -Force -Attributes ReparsePoint | ForEach-Object { if (IsLink $_) { Fail 'outside' "$($_.FullName) is a link to another place, so this folder is not copied." } } }
            Copy-Item -LiteralPath $path -Destination $to -Recurse -Force
        } else {
            if ((Test-Path -LiteralPath $to) -and -not $replace) { Fail 'exists' "$to exists already." }
            [IO.File]::Copy($path, $to, [bool]$replace)
        }
        @{ ok = $true }
    }
    'delete' {
        Guard $path $false
        $i = Need $path
        # Deleting a folder this way removes links in it without touching what they lead to.
        if ($i -is [IO.DirectoryInfo]) { [IO.Directory]::Delete($path, ([bool]$recursive -and -not (IsLink $i))) } else { [IO.File]::Delete($path) }
        @{ ok = $true }
    }
    'search' {
        Guard $path $true
        $pattern = $name.Replace('`', '``').Replace('[', '`[').Replace(']', '`]')
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $todo = New-Object 'Collections.Generic.Queue[IO.DirectoryInfo]'
        $todo.Enqueue((Need $path))
        $found = New-Object Collections.ArrayList
        $more = $false
        while ($todo.Count -and -not $more) {
            $d = $todo.Dequeue()
            try { $kids = $d.GetFileSystemInfos() } catch { continue }
            foreach ($k in $kids) {
                if ($k.Name -like $pattern) {
                    if ($found.Count -ge $limit) { $more = $true; break }
                    $o = One $k; $o.path = $k.FullName; [void]$found.Add($o)
                }
                if ($k -is [IO.DirectoryInfo] -and -not ($k.Attributes -band $reparse)) { $todo.Enqueue($k) }
            }
            if ($watch.ElapsedMilliseconds -gt $ms) { $more = $true }
        }
        @{ path = $path; entries = @($found); more = $more }
    }
}
"#
    )
);

const FACTS: &str = script!(
    r#"
$v = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$os = Get-CimInstance Win32_OperatingSystem -Property Caption, Version, OSArchitecture, ProductType
$cs = Get-CimInstance Win32_ComputerSystem -Property Name, Domain, PartOfDomain, Manufacturer, Model, TotalPhysicalMemory, NumberOfProcessors
$cpu = @(Get-CimInstance Win32_Processor -Property Name, NumberOfCores, NumberOfLogicalProcessors, MaxClockSpeed)
$wg = $null
if (Get-Command winget -ErrorAction SilentlyContinue) { $wg = 'winget' }
else {
    $x = Get-ChildItem "$env:ProgramFiles\WindowsApps\Microsoft.DesktopAppInstaller_*_8wekyb3d8bbwe\winget.exe" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
    if ($x) { $wg = $x.FullName }
}
$tasks = $false; try { $s = New-Object -ComObject Schedule.Service; $s.Connect(); $tasks = $true } catch { }
$updates = $false; try { [void](New-Object -ComObject Microsoft.Update.Session); $updates = $true } catch { }
$version = $v.DisplayVersion; if (-not $version) { $version = $v.ReleaseId }
@{
    os = $os.Caption.Trim(); edition = $v.EditionID; version = $version; build = "$($v.CurrentBuildNumber).$($v.UBR)"; architecture = $os.OSArchitecture; server = $os.ProductType -ne 1
    computer = $cs.Name; domain = $(if ($cs.PartOfDomain) { $cs.Domain } else { $null }); manufacturer = $cs.Manufacturer; model = $cs.Model; memory = $cs.TotalPhysicalMemory
    processor = ([string]$cpu[0].Name).Trim(); sockets = $cpu.Count; cores = ($cpu | Measure-Object NumberOfCores -Sum).Sum; threads = ($cpu | Measure-Object NumberOfLogicalProcessors -Sum).Sum; mhz = $cpu[0].MaxClockSpeed
    account = [Security.Principal.WindowsIdentity]::GetCurrent().Name; winget = $wg; tasks = $tasks; updates = $updates; language_mode = [string]$ExecutionContext.SessionState.LanguageMode
}
"#
);

macro_rules! pending {
    () => {
        r#"
function Pending {
    $why = @()
    if (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending') { $why += 'Windows components were installed' }
    if (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired') { $why += 'Windows updates were installed' }
    if ((Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name PendingFileRenameOperations -ErrorAction SilentlyContinue).PendingFileRenameOperations) { $why += 'Files wait to be replaced' }
    $now = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\ComputerName\ActiveComputerName').ComputerName
    if ($now -ne (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\ComputerName\ComputerName').ComputerName) { $why += 'The computer was renamed' }
    @{ pending = [bool]$why.Count; reasons = @($why) }
}
"#
    };
}

/// CPU, memory, disks and uptime in one round trip. `$a.parts` names what is wanted.
const STATUS: &str = concat!(
    "param($a)\n",
    script!(concat!(
        pending!(),
        r#"
$r = @{}
$p = $a.parts
if ($p -contains 'cpu') { $r.cpu = @{ percent = [double](Get-CimInstance -Query "SELECT PercentProcessorTime FROM Win32_PerfFormattedData_PerfOS_Processor WHERE Name='_Total'").PercentProcessorTime } }
if ($p -contains 'memory' -or $p -contains 'uptime') {
    $os = Get-CimInstance -Query 'SELECT FreePhysicalMemory,TotalVisibleMemorySize,TotalVirtualMemorySize,FreeVirtualMemory,LastBootUpTime FROM Win32_OperatingSystem'
    if ($p -contains 'memory') {
        $total = $os.TotalVisibleMemorySize * 1024; $free = $os.FreePhysicalMemory * 1024
        $r.memory = @{ total = $total; available = $free; used = $total - $free; percent = [Math]::Round(($total - $free) * 100 / $total, 1); commit_total = $os.TotalVirtualMemorySize * 1024; commit_used = ($os.TotalVirtualMemorySize - $os.FreeVirtualMemory) * 1024 }
    }
    if ($p -contains 'uptime') { $r.uptime = @{ booted_at = Ms $os.LastBootUpTime; seconds = [int64]((Get-Date) - $os.LastBootUpTime).TotalSeconds } }
}
if ($p -contains 'disk') {
    $r.disks = @([IO.DriveInfo]::GetDrives() | Where-Object { $_.IsReady -and $_.DriveType -eq 'Fixed' } | ForEach-Object {
        @{ mount = $_.Name; label = $_.VolumeLabel; format = $_.DriveFormat; total = $_.TotalSize; available = $_.AvailableFreeSpace; used = $_.TotalSize - $_.TotalFreeSpace; percent = [Math]::Round(($_.TotalSize - $_.TotalFreeSpace) * 100 / $_.TotalSize, 1) }
    })
}
if ($p -contains 'user') { $r.user = (Get-CimInstance -Query 'SELECT UserName FROM Win32_ComputerSystem').UserName }
if ($p -contains 'reboot') { $r.reboot = Pending }
$r
"#
    ))
);

const NETWORK: &str = script!(
    r#"
@{ adapters = @([Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() | Where-Object { $_.NetworkInterfaceType -ne 'Loopback' } | ForEach-Object {
    $i = $_.GetIPProperties(); $s = $null; try { $s = $_.GetIPStatistics() } catch { }
    @{ name = $_.Name; description = $_.Description; up = $_.OperationalStatus -eq 'Up'; speed = $_.Speed; mac = (($_.GetPhysicalAddress().ToString() -replace '(..)(?=.)', '$1:'))
       addresses = @($i.UnicastAddresses | ForEach-Object { "$($_.Address)/$($_.PrefixLength)" }); gateways = @($i.GatewayAddresses | ForEach-Object { $_.Address.ToString() }); dns = @($i.DnsAddresses | ForEach-Object { $_.ToString() })
       received = $s.BytesReceived; sent = $s.BytesSent }
}) }
"#
);
const GPU: &str = script!(
    r#"@{ gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object { @{ name = $_.Name; driver = $_.DriverVersion; driver_date = Ms $_.DriverDate; resolution = $(if ($_.CurrentHorizontalResolution) { "$($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" } else { $null }); status = $_.Status } }) }"#
);

const PROCESSES: &str = with!(
    r#"
$n = [Environment]::ProcessorCount
$perf = @{}
$q = 'SELECT IDProcess,PercentProcessorTime,WorkingSetPrivate FROM Win32_PerfFormattedData_PerfProc_Process'
if ($a.pid -ne $null) { $q += " WHERE IDProcess=$([int64]$a.pid)" }
try { foreach ($x in Get-CimInstance -Query $q) { if ($x.IDProcess) { $perf[[int]$x.IDProcess] = $x } } } catch { }
$owners = $a.admin
$get = @{ ErrorAction = 'SilentlyContinue' }
if ($a.pid -ne $null) { $get.Id = [int]$a.pid }
if ($owners) { $get.IncludeUserName = $true }
$all = @(try { Get-Process @get } catch { $get.Remove('IncludeUserName'); Get-Process @get })
@{ processes = @($all | Where-Object { $_.Id -ne 0 } | ForEach-Object {
    $x = $perf[$_.Id]; $t = $null; try { $t = Ms $_.StartTime } catch { }
    $o = @{ pid = $_.Id; name = $_.ProcessName; memory = $_.WorkingSet64; started_at = $t; session = $_.SessionId }
    if ($x) { $o.cpu = [Math]::Round([double]$x.PercentProcessorTime / $n, 1); $o.private_memory = $x.WorkingSetPrivate }
    if ($_.UserName) { $o.user = $_.UserName }
    if ($a.pid -ne $null) { $o.path = $_.Path; $o.threads = $_.Threads.Count; $o.handles = $_.HandleCount; $o.company = $_.Company; $o.version = $_.FileVersion; $o.title = $_.MainWindowTitle; try { $o.cpu_seconds = [Math]::Round($_.TotalProcessorTime.TotalSeconds, 1) } catch { } }
    $o
}) }
"#
);

const PROCESS_STOP: &str = with!(
    r#"
$p = Get-Process -Id $a.pid -ErrorAction SilentlyContinue
if (-not $p) { Fail 'not_found' 'No process has this id any more.' }
if ($p.ProcessName -ine ($a.name -replace '\.exe$', '')) { Fail 'changed' "Process $($a.pid) is $($p.ProcessName) now, not $($a.name)." }
if ($a.critical -contains $p.ProcessName) { Fail 'refused_critical' "$($p.ProcessName) is needed by Windows or by this connection, so the hub does not stop it." }
$up = $PID
for ($i = 0; $i -lt 6 -and $up; $i++) { if ($up -eq $a.pid) { Fail 'refused_critical' 'This process carries the connection of the hub.' }; $up = (Get-CimInstance -Query "SELECT ParentProcessId FROM Win32_Process WHERE ProcessId=$up").ParentProcessId }
$line = $null; $dir = $null; $path = $p.Path
if ($a.restart) {
    $w = Get-CimInstance -Query "SELECT CommandLine,ExecutablePath FROM Win32_Process WHERE ProcessId=$([int]$a.pid)"
    $line = $w.CommandLine; $path = $w.ExecutablePath
    if (-not $line -or -not $path) { Fail 'unsupported' 'Windows does not show how this program was started, so it cannot be started again.' }
    if ($a.allowed -and $a.allowed -notcontains $path) { Fail 'outside' "$path is not on the list of allowed applications." }
}
Stop-Process -Id $a.pid -Force
if (-not $p.WaitForExit(5000)) { Fail 'failed' 'The process did not end within 5 seconds.' }
$r = @{ stopped = $a.pid; name = $p.ProcessName }
if ($a.restart) {
    $n = Invoke-CimMethod Win32_Process -MethodName Create -Arguments @{ CommandLine = $line; CurrentDirectory = [IO.Path]::GetDirectoryName($path) }
    if ($n.ReturnValue) { Fail 'failed' "The program was stopped, but Windows did not start it again (code $($n.ReturnValue))." }
    $r.started = $n.ProcessId
}
$r
"#
);
const PROCESS_START: &str = with!(
    r#"
if (-not (Test-Path -LiteralPath $a.path -PathType Leaf)) { Fail 'not_found' "$($a.path) does not exist." }
$dir = $a.dir; if (-not $dir) { $dir = [IO.Path]::GetDirectoryName($a.path) }
$n = Invoke-CimMethod Win32_Process -MethodName Create -Arguments @{ CommandLine = $a.line; CurrentDirectory = $dir }
switch ($n.ReturnValue) { 0 { } 2 { Fail 'permission_denied' 'Windows refused to start this program.' } default { Fail 'failed' "Windows did not start the program (code $_)." } }
@{ pid = $n.ProcessId }
"#
);

const SERVICES: &str = with!(
    r#"
function Kind($s) { if ($s.StartMode -eq 'Auto') { if ($s.DelayedAutoStart) { 'automatic_delayed' } else { 'automatic' } } else { $s.StartMode.ToLower() } }
if ($a.service) {
    $s = Get-CimInstance Win32_Service -Filter "Name='$(Wql $a.service)'"
    if (-not $s) { Fail 'not_found' "There is no service named $($a.service)." }
    $c = Get-Service -Name ([Management.Automation.WildcardPattern]::Escape($s.Name))
    @{ name = $s.Name; display_name = $s.DisplayName; state = $s.State.ToLower(); startup = Kind $s; description = $s.Description; account = $s.StartName; path = $s.PathName; pid = $s.ProcessId; exit_code = $s.ExitCode
       depends_on = @($c.ServicesDependedOn | ForEach-Object { $_.Name }); needed_by = @($c.DependentServices | ForEach-Object { $_.Name }) }
} else {
    @{ services = @(Get-CimInstance -Query 'SELECT Name,DisplayName,State,StartMode,DelayedAutoStart,Description,ProcessId FROM Win32_Service' | Sort-Object DisplayName | ForEach-Object {
        @{ name = $_.Name; display_name = $_.DisplayName; state = $_.State.ToLower(); startup = Kind $_; description = $_.Description; pid = $_.ProcessId }
    }) }
}
"#
);
const SERVICE_SET: &str = with!(
    r#"
$s = Get-Service -Name ([Management.Automation.WildcardPattern]::Escape($a.service)) -ErrorAction SilentlyContinue
if (-not $s) { Fail 'not_found' "There is no service named $($a.service)." }
if ($a.action -ne 'start' -and $a.critical -contains $s.Name) { Fail 'refused_critical' "$($s.Name) is needed by Windows or by this connection, so the hub does not change it." }
if ($a.startup) {
    $out = & sc.exe config $s.Name start= $a.startup 2>&1
    if ($LASTEXITCODE -eq 5) { Fail 'permission_denied' 'Windows refused to change this service.' }
    if ($LASTEXITCODE) { Fail 'failed' (($out | Where-Object { $_ }) -join ' ') }
} else {
    try {
        switch ($a.action) {
            'start' { Start-Service -InputObject $s }
            'stop' { Stop-Service -InputObject $s }
            'restart' { Restart-Service -InputObject $s }
        }
    } catch {
        $b = $_.Exception.GetBaseException()
        if ($b -is [ComponentModel.Win32Exception] -and $b.NativeErrorCode -eq 5) { Fail 'permission_denied' 'Windows refused to change this service.' }
        Fail 'failed' "$($_.Exception.Message) $($b.Message)"
    }
}
$s.Refresh()
@{ name = $s.Name; state = $s.Status.ToString().ToLower() }
"#
);

const APPS: &str = script!(
    r#"
$keys = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
$seen = @{}
@{ applications = @(foreach ($k in $keys) {
    foreach ($x in Get-ItemProperty $k -ErrorAction SilentlyContinue) {
        if (-not $x.DisplayName -or $x.SystemComponent -eq 1 -or $x.ParentKeyName) { continue }
        $id = "$($x.DisplayName)|$($x.DisplayVersion)"
        if ($seen[$id]) { continue }
        $seen[$id] = 1
        @{ name = $x.DisplayName; version = [string]$x.DisplayVersion; publisher = $x.Publisher; installed = [string]$x.InstallDate; size = $(if ($x.EstimatedSize) { [int64]$x.EstimatedSize * 1024 } else { $null }); scope = $(if ($k -like 'HKCU*') { 'user' } else { 'computer' }) }
    }
}) }
"#
);

const UPDATES: &str = script!(
    r#"
$s = New-Object -ComObject Microsoft.Update.Session
$s.ClientApplicationID = 'HKMCP Hub'
$found = $s.CreateUpdateSearcher().Search('IsInstalled=0 and IsHidden=0')
@{ checked_at = Ms (Get-Date); updates = @($found.Updates | ForEach-Object {
    @{ id = $_.Identity.UpdateID; title = $_.Title; kb = @($_.KBArticleIDs | ForEach-Object { "KB$_" }); severity = $_.MsrcSeverity; size = [int64]$_.MaxDownloadSize; downloaded = $_.IsDownloaded; driver = $_.Type -eq 2; optional = -not $_.AutoSelectOnWebSites; reboot = $_.InstallationBehavior.RebootBehavior -ne 0; categories = @($_.Categories | ForEach-Object { $_.Name }) }
}) }
"#
);
const HISTORY: &str = with!(
    r#"
$s = (New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher()
$n = [Math]::Min([int]$a.limit, $s.GetTotalHistoryCount())
$words = @{ 1 = 'in progress'; 2 = 'installed'; 3 = 'installed with errors'; 4 = 'failed'; 5 = 'aborted' }
@{ history = @(if ($n) { $s.QueryHistory(0, $n) | Where-Object { $_.Title } | ForEach-Object { @{ title = $_.Title; date = Ms ([DateTime]::SpecifyKind($_.Date, 'Utc')); action = $(if ($_.Operation -eq 2) { 'remove' } else { 'install' }); result = $words[[int]$_.ResultCode]; error = $(if ($_.HResult) { '0x{0:X8}' -f $_.HResult } else { $null }) } } })
   installed = @(Get-CimInstance Win32_QuickFixEngineering | ForEach-Object { @{ kb = $_.HotFixID; kind = $_.Description; installed = $(try { Ms $_.InstalledOn } catch { $null }) } }) }
"#
);
const REBOOT: &str = script!(concat!(pending!(), "Pending"));

/// Runs as a job. Windows Update refuses installations from a network session, so then a task that runs once does it.
const UPDATE_INSTALL: &str = r#"param($ids)
$ErrorActionPreference = 'Stop'
$work = {
    $s = New-Object -ComObject Microsoft.Update.Session
    $s.ClientApplicationID = 'HKMCP Hub'
    $pick = New-Object -ComObject Microsoft.Update.UpdateColl
    foreach ($u in $s.CreateUpdateSearcher().Search('IsInstalled=0 and IsHidden=0').Updates) {
        if ($ids -contains $u.Identity.UpdateID -and -not $u.InstallationBehavior.CanRequestUserInput) { if (-not $u.EulaAccepted) { $u.AcceptEula() }; [void]$pick.Add($u) }
    }
    if (-not $pick.Count) { throw 'None of these updates is waiting any more, or they need someone at the computer.' }
    $d = $s.CreateUpdateDownloader(); $d.Updates = $pick; [void]$d.Download()
    $i = $s.CreateUpdateInstaller(); $i.Updates = $pick; $r = $i.Install()
    $words = @{ 0 = 'not started'; 1 = 'in progress'; 2 = 'installed'; 3 = 'installed with errors'; 4 = 'failed'; 5 = 'aborted' }
    for ($k = 0; $k -lt $pick.Count; $k++) { $words[[int]$r.GetUpdateResult($k).ResultCode] + ': ' + $pick.Item($k).Title }
    if ($r.RebootRequired) { 'Windows needs a restart to finish. The hub does not restart it by itself.' }
    if ($r.ResultCode -gt 3) { 'FAILED' }
}
try { $lines = @(& $work) } catch {
    if ($_.Exception.GetBaseException().HResult -ne -2147024891) { throw }
    'Windows Update does not install from a remote session. Using a task that runs once as SYSTEM.'
    $name = 'HKMCP Hub update ' + [Guid]::NewGuid().ToString('N')
    $key = 'HKLM:\SOFTWARE\HKMCP Hub'
    $list = ($ids | ForEach-Object { "'" + ([Guid]$_).ToString() + "'" }) -join ','
    $code = "`$ids = @($list)`ntry { `$t = @(& { $work }) -join [char]10 } catch { `$t = 'FAILED ' + `$_.Exception.Message }`n[void](New-Item '$key' -Force -ErrorAction SilentlyContinue); Set-ItemProperty '$key' '$name' `$t"
    # A readable file, in a folder that only administrators can write to.
    $dir = Join-Path $env:ProgramFiles 'HKMCP Windows Manager'
    $file = Join-Path $dir ($name + '.ps1')
    [void](New-Item -ItemType Directory -Path $dir -Force)
    try {
        Set-Content -LiteralPath $file -Value $code -Encoding UTF8
        $act = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument ('-NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "' + $file + '"')
        [void](Register-ScheduledTask -TaskName $name -Action $act -User 'SYSTEM' -RunLevel Highest)
        Start-ScheduledTask -TaskName $name
        do { Start-Sleep 3; $v = (Get-ItemProperty $key -Name $name -ErrorAction SilentlyContinue).$name } until ($v -or (Get-ScheduledTask -TaskName $name).State -ne 'Running')
        if (-not $v) { Start-Sleep 2; $v = (Get-ItemProperty $key -Name $name -ErrorAction SilentlyContinue).$name }
    } finally {
        Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $file -ErrorAction SilentlyContinue
        Remove-ItemProperty $key -Name $name -ErrorAction SilentlyContinue
    }
    if (-not $v) { throw 'The task ended without a result.' }
    $lines = $v -split "`n"
}
$lines | Where-Object { $_ -ne 'FAILED' }
if ($lines -like 'FAILED*') { throw 'Not every update was installed.' }
"#;

const EVENTS: &str = with!(
    r#"
$f = @{ LogName = @($a.logs) }
if ($a.levels) { $f.Level = @($a.levels | ForEach-Object { [int]$_ }) }
if ($a.id -ne $null) { $f.Id = [int]$a.id }
if ($a.source) { $f.ProviderName = $a.source }
$zero = [DateTimeOffset]::FromUnixTimeMilliseconds(0)
if ($a.after -ne $null) { $f.StartTime = $zero.AddMilliseconds($a.after).LocalDateTime }
if ($a.before -ne $null) { $f.EndTime = $zero.AddMilliseconds($a.before).LocalDateTime }
try { $found = @(Get-WinEvent -FilterHashtable $f -MaxEvents ([int]$a.limit + 1)) } catch {
    if ($_.FullyQualifiedErrorId -like 'NoMatchingEventsFound*') { $found = @() }
    elseif ($_.FullyQualifiedErrorId -like 'NoMatchingLogsFound*') { Fail 'not_found' 'This computer has no such event log.' }
    elseif ($_.FullyQualifiedErrorId -like '*NoMatchingProvidersFound*') { Fail 'not_found' 'This computer has no such event source.' }
    else { throw }
}
$words = @{ 0 = 'information'; 1 = 'critical'; 2 = 'error'; 3 = 'warning'; 4 = 'information'; 5 = 'verbose' }
@{ more = $found.Count -gt $a.limit; events = @($found | Select-Object -First ([int]$a.limit) | ForEach-Object {
    $m = [string]$_.Message
    if (-not $m) { $m = (@($_.Properties | ForEach-Object { [string]$_.Value }) -join ' | ') }
    if ($m.Length -gt 2000) { $m = $m.Substring(0, 2000) + '...' }
    @{ time = Ms $_.TimeCreated; log = $_.LogName; level = $words[[int]$_.Level]; id = $_.Id; source = $_.ProviderName; record = $_.RecordId; message = $m }
}) }
"#
);

const TASKS: &str = with!(
    r#"
$s = New-Object -ComObject Schedule.Service
$s.Connect()
$states = @{ 0 = 'unknown'; 1 = 'disabled'; 2 = 'queued'; 3 = 'ready'; 4 = 'running' }
function When($d) { if ($d -and ([DateTime]$d).Year -gt 2000) { Ms $d } else { $null } }
function One($t) { @{ path = $t.Path; name = $t.Name; state = $states[[int]$t.State]; enabled = $t.Enabled; last_run = When $t.LastRunTime; next_run = When $t.NextRunTime; last_result = $t.LastTaskResult; missed = $t.NumberOfMissedRuns } }
if ($a.task) {
    $cut = $a.task.LastIndexOf('\')
    $folder = $a.task.Substring(0, [Math]::Max($cut, 1))
    try { $t = $s.GetFolder($folder).GetTask($a.task.Substring($cut + 1)) } catch { Fail 'not_found' "There is no task $($a.task)." }
    switch ($a.action) { 'run' { [void]$t.Run($null) } 'enable' { $t.Enabled = $true } 'disable' { $t.Enabled = $false } }
    if ($a.action) { $t = $s.GetFolder($folder).GetTask($a.task.Substring($cut + 1)) }
    $o = One $t
    $d = $t.Definition
    $kinds = @{ 0 = 'event'; 1 = 'once'; 2 = 'daily'; 3 = 'weekly'; 4 = 'monthly'; 5 = 'monthly by weekday'; 6 = 'idle'; 7 = 'registration'; 8 = 'startup'; 9 = 'logon'; 11 = 'session change' }
    $o.description = $d.RegistrationInfo.Description; $o.author = $d.RegistrationInfo.Author; $o.account = $d.Principal.UserId; $o.highest = $d.Principal.RunLevel -eq 1
    $o.triggers = @($d.Triggers | ForEach-Object { @{ kind = $kinds[[int]$_.Type]; start = $_.StartBoundary; enabled = $_.Enabled; repeat = $_.Repetition.Interval } })
    $o.actions = @($d.Actions | ForEach-Object { if ($_.Type -eq 0) { @{ kind = 'program'; path = $_.Path; arguments = $_.Arguments; directory = $_.WorkingDirectory } } else { @{ kind = 'other' } } })
    $o
} else {
    $all = New-Object Collections.ArrayList
    $todo = New-Object Collections.Queue
    $todo.Enqueue($s.GetFolder('\'))
    while ($todo.Count) {
        $f = $todo.Dequeue()
        try { foreach ($t in $f.GetTasks(1)) { [void]$all.Add((One $t)) } } catch { }
        try { foreach ($x in $f.GetFolders(0)) { $todo.Enqueue($x) } } catch { }
    }
    @{ tasks = @($all | Sort-Object { $_.path }) }
}
"#
);

/// Looks at Remote Desktop, and turns it on without opening the firewall: the hub comes through SSH.
pub const DESKTOP: &str = with!(
    r#"
$key = 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
$rule = Get-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services' -ErrorAction SilentlyContinue
$edition = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').EditionID
# Editions for the home are called Core and Core with a few additions.
$able = $edition -notlike 'Core*'
if ($a.on) {
    if (-not $able) { Fail 'unsupported' 'Windows Home cannot be reached with Remote Desktop.' }
    if ($null -ne $rule.fDenyTSConnections -and $rule.fDenyTSConnections -ne 0) { Fail 'not_allowed' 'A policy of the organisation keeps Remote Desktop turned off on this computer.' }
    try {
        Set-ItemProperty "$key\WinStations\RDP-Tcp" UserAuthentication 1 -Type DWord -ErrorAction Stop
        Set-ItemProperty $key fDenyTSConnections 0 -Type DWord -ErrorAction Stop
        $s = Get-Service TermService
        if ($s.StartType -eq 'Disabled') { Set-Service TermService -StartupType Manual -ErrorAction Stop }
        if ($s.Status -ne 'Running') { Start-Service TermService -ErrorAction Stop }
    } catch { Fail 'permission_denied' ('Remote Desktop could not be turned on. The account of the SSH connection must be an administrator. Windows says: ' + $_.Exception.Message) }
}
$port = [int](Get-ItemProperty "$key\WinStations\RDP-Tcp").PortNumber
# After it was turned on, Windows needs a moment until it listens.
for ($i = 0; $i -lt 20; $i++) {
    $listens = @([Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners() | Where-Object { $_.Port -eq $port }).Count -gt 0
    if ($listens -or -not $a.on) { break }
    Start-Sleep -Milliseconds 250
}
$off = (Get-ItemProperty $key).fDenyTSConnections
if ($null -ne $rule.fDenyTSConnections) { $off = $rule.fDenyTSConnections }
@{ edition = $edition; supported = $able; on = ($off -eq 0); listens = $listens; port = $port }
"#
);

const POWER: &str = with!(
    r#"
if ($a.cancel) { $out = & shutdown.exe /a 2>&1 } else { $out = & shutdown.exe $(if ($a.restart) { '/r' } else { '/s' }) /t ([string][int]$a.delay) /d p:0:0 /c $a.message 2>&1 }
$code = $LASTEXITCODE
if ($code -eq 5) { Fail 'permission_denied' 'Windows refused this. The account may not shut the computer down.' }
if ($code -eq 1116) { Fail 'not_found' 'No restart or shutdown is waiting.' }
if ($code -eq 1190) { Fail 'exists' 'A restart or shutdown is waiting already.' }
if ($code) { Fail 'failed' (($out | Where-Object { $_ }) -join ' ') }
@{ ok = $true }
"#
);

const CRITICAL_PROCESSES: &[&str] = &[
    "System",
    "Registry",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "lsaiso",
    "svchost",
    "dwm",
    "fontdrvhost",
    "Memory Compression",
    "Secure System",
    "sshd",
    "sshd-session",
    "sshd-auth",
    "MsMpEng",
    "hkmcp-hub",
    "WmiPrvSE",
    "LogonUI",
];
const CRITICAL_SERVICES: &[&str] = &[
    "sshd",
    "RpcSs",
    "RpcEptMapper",
    "DcomLaunch",
    "LSM",
    "SamSs",
    "Netlogon",
    "NTDS",
    "DNS",
    "ProfSvc",
    "EventLog",
    "EventSystem",
    "PlugPlay",
    "Power",
    "Winmgmt",
    "BFE",
    "mpssvc",
    "WinDefend",
    "WdNisSvc",
    "Sense",
    "SecurityHealthService",
    "Schedule",
    "CryptSvc",
    "gpsvc",
    "Dhcp",
    "Dnscache",
    "NlaSvc",
    "nsi",
    "netprofm",
    "LanmanWorkstation",
    "UserManager",
    "BrokerInfrastructure",
    "SystemEventsBroker",
    "CoreMessagingRegistrar",
    "StateRepository",
    "TrustedInstaller",
    "KeyIso",
    "Wcmsvc",
    "WlanSvc",
    "HKMCPHub",
    "hkmcp-hub",
];

/// One argument for a Windows command line, quoted the way C programs read it.
fn win_quote(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

fn time(a: &Map<String, Value>, k: &str) -> Result<Option<i64>, Fail> {
    let Some(s) = a.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()) else { return Ok(None) };
    let t = chrono::DateTime::parse_from_rfc3339(s).map_err(|_| Fail::invalid(format!("{k} must be a time such as 2027-01-31T08:00:00Z")))?;
    Ok(Some(t.timestamp_millis()))
}

fn winget_id(s: &str) -> Result<(), Fail> {
    let ok = !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if ok { Ok(()) } else { Err(Fail::invalid("this is not a WinGet package id")) }
}

/// Reads the table WinGet prints. Its headers are translated, so only their positions count.
pub fn winget_table(text: &str) -> Vec<Value> {
    let width = |c: char| if (c as u32) >= 0x1100 && !matches!(c as u32, 0x2000..=0x2e7f) { 2 } else { 1 };
    // WinGet draws its progress on the same line and returns to its start.
    let lines: Vec<&str> = text.lines().map(|l| l.rsplit('\r').next().unwrap_or(l)).collect();
    let Some(rule) = lines.iter().position(|l| l.len() > 20 && l.chars().all(|c| c == '-')) else { return vec![] };
    let Some(head) = rule.checked_sub(1).map(|i| lines[i]) else { return vec![] };
    let mut starts = vec![];
    let (mut at, mut blank) = (0usize, 2);
    for c in head.chars() {
        if c == ' ' {
            blank += 1;
        } else {
            // Headers are single words, so any gap starts a new column.
            if blank > 0 {
                starts.push(at);
            }
            blank = 0;
        }
        at += width(c);
    }
    if starts.len() < 4 {
        return vec![];
    }
    let mut out = vec![];
    for l in &lines[rule + 1..] {
        let mut cells = vec![String::new(); starts.len()];
        let mut at = 0;
        for c in l.chars() {
            let i = starts.iter().rposition(|s| *s <= at).unwrap_or(0);
            cells[i].push(c);
            at += width(c);
        }
        let c: Vec<&str> = cells.iter().map(|s| s.trim()).collect();
        // The summary below the table has no version columns.
        if c[1].is_empty() || c[3].is_empty() || c[1].contains(' ') {
            continue;
        }
        out.push(json!({"name": c[0], "package_id": c[1], "version": c[2], "available": c[3], "complete_id": !c[1].ends_with('…')}));
    }
    out
}

/// What was learned about a computer at its first use, kept with its profile.
pub async fn facts(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    if let Some(f) = ctx.h.facts.load().as_ref() {
        return Ok(f.clone());
    }
    detect(ctx).await
}
pub async fn detect(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    let (n, h) = (ctx.n, ctx.h);
    let hello = n.ps_hello(h).await?;
    let mut f = n.ps(h, FACTS, json!({}), Duration::from_secs(60), ctx.ct).await?;
    let before = h.facts.load().as_ref().as_ref().is_some_and(|f| f["pwsh"] == true);
    // PowerShell 7 does not list itself as another program, but it is there.
    let pwsh = hello["pwsh"] == true || hello["edition"] == "Core";
    f["pwsh"] = json!(pwsh);
    f["admin"] = hello["admin"].clone();
    f["powershell"] = hello["version"].clone();
    f["sftp"] = json!(h.target.load().local || n.sftp(h).await.is_ok());
    n.keep_facts(h, &f).await;
    if pwsh != before && h.target.load().config.shell == super::Shell::Auto {
        n.ps_restart(h).await;
        if let Ok(v) = n.ps_hello(h).await {
            f["powershell"] = v["version"].clone();
            n.keep_facts(h, &f).await;
        }
    }
    Ok(f)
}

/// What does not work on this computer, in words.
pub fn limits(f: &Value) -> Vec<&'static str> {
    let mut out = vec![];
    let off = |k: &str| f[k] == false || f[k].is_null();
    if off("admin") {
        out.push(
            "The account is not an administrator, or signed in without administrator rights. Services, updates and other people's processes cannot be changed.",
        );
    }
    if off("sftp") {
        out.push("SFTP is off in the computer's SSH settings, so files cannot be read or written.");
    }
    if off("winget") {
        out.push("WinGet is not available to this account. Applications are listed, but cannot be installed or updated.");
    }
    if off("updates") {
        out.push("Windows Update cannot be asked.");
    }
    if off("tasks") {
        out.push("The task scheduler cannot be asked.");
    }
    if f["language_mode"].as_str().is_some_and(|m| m != "FullLanguage") {
        out.push("PowerShell is restricted by a policy on this computer, so some information is missing.");
    }
    out
}

/// CPU, memory, disks and more. For the hub's own computer it asks Windows directly.
pub async fn status(ctx: &Ctx<'_>, parts: &[&str]) -> Result<Value, Fail> {
    let mut parts = parts.to_vec();
    let mut v = json!({});
    if ctx.h.target.load().local {
        let (own, rest): (Vec<&str>, Vec<&str>) = parts.iter().partition(|p| matches!(**p, "cpu" | "memory" | "disk" | "uptime"));
        v = super::local::status(own).await?;
        parts = rest;
    }
    if !parts.is_empty() {
        let more = ctx.n.ps(ctx.h, STATUS, json!({"a": {"parts": parts}}), ctx.timeout, ctx.ct).await?;
        if let (Some(a), Some(b)) = (v.as_object_mut(), more.as_object()) {
            a.extend(b.clone());
        }
    }
    Ok(v)
}

pub async fn run(ctx: &Ctx<'_>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let (n, h): (&Arc<super::Native>, &Arc<Host>) = (ctx.n, ctx.h);
    let ps = async |script: &'static str, args: Value| n.ps(h, script, json!({"a": args}), ctx.timeout, ctx.ct).await;
    let plain = async |script: &'static str| n.ps(h, script, json!({}), ctx.timeout, ctx.ct).await;
    let config = h.target.load().config.clone();
    let s = |k: &str| text(a, k);
    match op {
        "computer_info" => {
            let f = detect(ctx).await?;
            Ok(json!({"computer": f, "limits": limits(&f)}))
        }
        "system_info" => {
            let mut f = facts(ctx).await?;
            f.as_object_mut().map(|m| m.remove("winget"));
            Ok(f)
        }
        "system_status" => status(ctx, &["cpu", "memory", "disk", "uptime", "user", "reboot"]).await,
        "cpu_usage" => status(ctx, &["cpu"]).await,
        "memory_usage" => status(ctx, &["memory"]).await,
        "disk_usage" => status(ctx, &["disk"]).await,
        "uptime" => status(ctx, &["uptime"]).await,
        "gpu_info" => plain(GPU).await,
        "network_info" => plain(NETWORK).await,
        "list_processes" => {
            let mut v =
                if h.target.load().local { super::local::processes().await? } else { ps(PROCESSES, json!({"admin": facts(ctx).await?["admin"]})).await? };
            let mut all = v["processes"].take().as_array_mut().map(std::mem::take).unwrap_or_default();
            super::sort_processes(&mut all, s("sort"));
            Ok(page("processes", all, a, 100))
        }
        "process_info" => {
            let v = ps(PROCESSES, json!({"admin": facts(ctx).await?["admin"], "pid": a["pid"]})).await?;
            v["processes"].get(0).cloned().ok_or_else(|| Fail::new("not_found", "No process has this id."))
        }
        "stop_process" | "restart_application" => {
            let allowed = if ctx.reach.free(&config.allowed_apps) { json!([]) } else { json!(config.allowed_apps) };
            if op == "restart_application" && config.allowed_apps.is_empty() && !ctx.reach.free(&config.allowed_apps) {
                return Err(Fail::new("outside", "No applications are allowed on this computer yet."));
            }
            ps(
                PROCESS_STOP,
                json!({"pid": a["pid"], "name": s("name"), "critical": CRITICAL_PROCESSES, "restart": op == "restart_application", "allowed": allowed}),
            )
            .await
        }
        "start_application" => {
            let path = files::parse(super::Manager::Windows, s("path"))?;
            if !path.to_lowercase().ends_with(".exe") {
                return Err(Fail::invalid("path must be an .exe file"));
            }
            ctx.listed(&config.allowed_apps, &path, "applications")?;
            let dir = if s("directory").is_empty() { String::new() } else { files::parse(super::Manager::Windows, s("directory"))? };
            let mut line = format!("\"{path}\"");
            for x in super::texts(a, "arguments") {
                line.push(' ');
                line.push_str(&win_quote(x));
            }
            let mut v = ps(PROCESS_START, json!({"path": path, "line": line, "dir": dir})).await?;
            v["note"] = json!("It runs in the background. Nobody at the computer sees a window.");
            Ok(v)
        }
        "list_services" => {
            let mut v = ps(SERVICES, json!({})).await?;
            Ok(page("services", v["services"].take().as_array_mut().map(std::mem::take).unwrap_or_default(), a, 100))
        }
        "service_info" => ps(SERVICES, json!({"service": s("service")})).await,
        "service_action" => {
            ctx.listed(&config.allowed_services, s("service"), "services")?;
            ps(SERVICE_SET, json!({"service": s("service"), "action": s("action"), "critical": CRITICAL_SERVICES})).await
        }
        "set_service_startup" => {
            ctx.listed(&config.allowed_services, s("service"), "services")?;
            let kind = match s("startup") {
                "automatic" => "auto",
                "automatic_delayed" => "delayed-auto",
                "manual" => "demand",
                _ => "disabled",
            };
            ps(SERVICE_SET, json!({"service": s("service"), "startup": kind, "critical": CRITICAL_SERVICES})).await
        }
        "list_applications" => {
            let mut v = plain(APPS).await?;
            let mut all = v["applications"].take().as_array_mut().map(std::mem::take).unwrap_or_default();
            all.sort_by_cached_key(|x| x["name"].as_str().unwrap_or("").to_lowercase());
            Ok(page("applications", all, a, 100))
        }
        "check_app_updates" => {
            let code = "param($exe) & $exe upgrade --include-unknown --source winget --accept-source-agreements --disable-interactivity";
            let o = super::powershell::collected(
                n,
                h,
                &ctx.who(),
                super::powershell::Command {
                    code,
                    args: json!({"exe": winget(ctx).await?}),
                    dir: "",
                    json: false,
                    timeout: ctx.timeout.max(Duration::from_secs(90)),
                    limit: 1 << 20,
                },
                ctx.ct,
            )
            .await?;
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            let all = winget_table(&text);
            // A code other than 0 with an empty table is an error, such as a source that cannot be reached.
            if all.is_empty() && !matches!(o.exit, Some(0 | -1978335189)) {
                let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                return Err(Fail::new("failed", format!("WinGet did not answer: {last}")));
            }
            Ok(json!({"total": all.len(), "updates": all}))
        }
        "install_application" | "update_application" | "uninstall_application" => {
            let id = s("package_id");
            winget_id(id)?;
            if op != "uninstall_application" {
                ctx.listed(&config.allowed_apps, id, "applications")?;
            }
            let version = s("version");
            if !version.is_empty() {
                winget_id(version)?;
            }
            let verb = match op {
                "install_application" => "install",
                "update_application" => "upgrade",
                _ => "uninstall",
            };
            let code = r#"param($exe, $verb, $id, $version)
$more = @(); if ($verb -ne 'uninstall') { $more += '--accept-package-agreements' }; if ($version) { $more += '--version', $version }
& $exe $verb --id $id --exact --source winget --silent --accept-source-agreements --disable-interactivity @more | Where-Object { $_ -match '\w' }"#;
            jobs::short(ctx, code, json!({"exe": winget(ctx).await?, "verb": verb, "id": id, "version": version}), &format!("winget {verb} {id}")).await
        }
        "check_updates" => {
            let v = n.ps(h, UPDATES, json!({}), Duration::from_secs(300), ctx.ct).await?;
            let mut f = facts(ctx).await?;
            f["updates_pending"] = json!(v["updates"].as_array().map_or(0, Vec::len));
            f["updates_checked_at"] = v["checked_at"].clone();
            n.keep_facts(h, &f).await;
            Ok(v)
        }
        "update_history" => ps(HISTORY, json!({"limit": a.get("limit").cloned().unwrap_or(json!(50))})).await,
        "install_updates" => {
            let ids = super::texts(a, "update_ids");
            if ids.iter().any(|i| uuid::Uuid::parse_str(i).is_err()) {
                return Err(Fail::invalid("update_ids must be ids from the check"));
            }
            jobs::short(ctx, UPDATE_INSTALL, json!({"ids": ids}), "install Windows updates").await
        }
        "pending_reboot" => plain(REBOOT).await,
        "event_logs" | "recent_errors" => {
            let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(50);
            let args = if op == "recent_errors" {
                let hours = a.get("hours").and_then(Value::as_i64).unwrap_or(24);
                json!({"logs": ["System", "Application"], "levels": [1, 2], "after": crate::settings::now_ms() - hours * 3_600_000, "limit": limit})
            } else {
                let log = if s("log").is_empty() { "System" } else { s("log") };
                let open =
                    ["Application", "System"].iter().any(|l| l.eq_ignore_ascii_case(log)) || config.event_logs.iter().any(|l| l.eq_ignore_ascii_case(log));
                if !open && !ctx.admin() {
                    return Err(Fail::new(
                        "outside",
                        format!("The event log {log} is not allowed on this computer. An administrator can add it to the computer's settings."),
                    ));
                }
                if log.contains(['*', '?', '[']) {
                    return Err(Fail::invalid("log must be the exact name of one log"));
                }
                let levels: Vec<u8> = super::texts(a, "levels")
                    .iter()
                    .map(|l| match *l {
                        "critical" => Ok(vec![1]),
                        "error" => Ok(vec![2]),
                        "warning" => Ok(vec![3]),
                        "information" => Ok(vec![4, 0]),
                        _ => Err(Fail::invalid("levels must be critical, error, warning or information")),
                    })
                    .collect::<Result<Vec<_>, _>>()?
                    .concat();
                json!({"logs": [log], "levels": levels, "id": a.get("event_id"), "source": s("source"), "after": time(a, "after")?, "before": time(a, "before")?, "limit": limit})
            };
            let mut v = ps(EVENTS, args).await?;
            for e in v["events"].as_array_mut().into_iter().flatten() {
                e["message"] = json!(redact(e["message"].as_str().unwrap_or("")));
            }
            Ok(v)
        }
        "list_tasks" => {
            let mut v = ps(TASKS, json!({})).await?;
            Ok(page("tasks", v["tasks"].take().as_array_mut().map(std::mem::take).unwrap_or_default(), a, 100))
        }
        "task_info" | "task_action" => {
            let path = if s("task").starts_with('\\') { s("task").to_string() } else { format!("\\{}", s("task")) };
            if op == "task_action" {
                ctx.listed(&config.allowed_tasks, &path, "scheduled tasks")?;
            }
            let mut v = ps(TASKS, json!({"task": path, "action": s("action")})).await?;
            for x in v["actions"].as_array_mut().into_iter().flatten() {
                if let Some(t) = x["arguments"].as_str() {
                    x["arguments"] = json!(redact(t));
                }
            }
            Ok(v)
        }
        "restart" | "shutdown" => {
            let delay = a.get("delay_seconds").and_then(Value::as_u64).unwrap_or(120).max(60);
            let message = if s("message").is_empty() {
                "HKMCP Hub: an administrator approved this. Please save your work.".to_string()
            } else {
                s("message").chars().filter(|c| !c.is_control() && *c != '"').collect()
            };
            ps(POWER, json!({"restart": op == "restart", "delay": delay, "message": message})).await?;
            Ok(json!({"in_seconds": delay, "note": "It can be cancelled until then."}))
        }
        "cancel_shutdown" => ps(POWER, json!({"cancel": true})).await,
        _ => Err(Fail::invalid("unknown operation")),
    }
}

async fn winget(ctx: &Ctx<'_>) -> Result<String, Fail> {
    let f = facts(ctx).await?;
    let none = || {
        Fail::new(
            "unsupported",
            "WinGet is not available to this account on this computer. Install \"App Installer\" from the Microsoft Store, or sign in with an account that has it.",
        )
    };
    f["winget"].as_str().map(String::from).ok_or_else(none)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows PowerShell 5.1 turns `$(if ...)` without an answer into `{}`, which the dashboard cannot show.
    #[test]
    fn every_value_has_an_answer() {
        for s in [FACTS, STATUS, NETWORK, GPU, PROCESSES, SERVICES, APPS, UPDATES, HISTORY, EVENTS, TASKS] {
            for line in s.lines() {
                for value in line.split("= $(if ").skip(1) {
                    let end = value.split(';').next().unwrap();
                    assert!(end.contains(" else "), "no else: {end}");
                }
            }
        }
    }

    #[test]
    fn arguments_survive_windows_quoting() {
        for (a, b) in [
            ("a", "a"),
            ("", "\"\""),
            ("a b", "\"a b\""),
            ("a\"b", "\"a\\\"b\""),
            ("C:\\x y\\", "\"C:\\x y\\\\\""),
            ("a\\\\\"b", "\"a\\\\\\\\\\\"b\""),
            ("C:\\x", "C:\\x"),
        ] {
            assert_eq!(win_quote(a), b, "{a}");
        }
    }

    #[test]
    fn reads_winget_tables_in_any_language() {
        let t = "   - \r   \\ \rName                      Id                 Version  Available Source\n-----------------------------------------------------------------------\n\
                 Git                       Git.Git            2.40.0   2.43.0    winget\n\
                 微软 边缘                 Microsoft.Edge     1.0      2.0       winget\n\
                 Mozilla Firefox (x64 en)  Mozilla.Firefo…    110.0    120.0     winget\n2 upgrades available.\n";
        let v = winget_table(t);
        assert_eq!(v.len(), 3, "{v:?}");
        assert_eq!((v[0]["package_id"].as_str(), v[0]["available"].as_str()), (Some("Git.Git"), Some("2.43.0")));
        assert_eq!(v[1]["package_id"], "Microsoft.Edge");
        assert_eq!((v[2]["name"].as_str(), v[2]["complete_id"].as_bool()), (Some("Mozilla Firefox (x64 en)"), Some(false)));
        assert!(winget_table("No installed package found matching input criteria.").is_empty());
        assert!(winget_id("Git.Git").is_ok() && winget_id("--source").is_err() && winget_id("a b").is_err());
    }
}
