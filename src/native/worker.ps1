# HKMCP Hub, Windows Manager: https://github.com/hazemhak/hkmcp-hub
#
# The hub puts this file here and runs it when you connect this computer to its Windows Manager. It carries out what the hub
# asks: reading the state of the computer, and commands that you or an app you allowed send. It works only while the hub is
# connected, opens no port, and starts nothing by itself. To remove it, remove the computer from the hub and delete the folder.
#
# Works on Windows PowerShell 5.1 and PowerShell 7. The first line that comes in is the session's marker. Then every line is
# one request as JSON, and every answer is a line that starts with the marker.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$utf8 = New-Object Text.UTF8Encoding $false
try { [Console]::OutputEncoding = $utf8 } catch { }
$OutputEncoding = $utf8
$in = [Console]::OpenStandardInput()
if ($PSVersionTable.PSEdition -ne 'Core') {
    # Windows' SSH server hands over an asynchronous pipe. The console stream of .NET Framework gets one line out of it and
    # then waits forever, so the same handle is read the asynchronous way.
    try {
        $handle = $in.GetType().GetField('_handle', [Reflection.BindingFlags]'NonPublic, Instance').GetValue($in)
        # A handle object of its own: for an ordinary pipe the next line fails, and what it leaves behind closes its handle later.
        $handle = New-Object Microsoft.Win32.SafeHandles.SafeFileHandle $handle.DangerousGetHandle(), $false
        $in = New-Object IO.FileStream $handle, ([IO.FileAccess]::Read), 65536, $true
    } catch { }
}
$in = New-Object IO.StreamReader $in, $utf8, $false, 65536
$out = New-Object IO.StreamWriter ([Console]::OpenStandardOutput()), $utf8, 65536
[Console]::SetOut([IO.TextWriter]::Null)
function Say($kind, $value) {
    $json = ConvertTo-Json -InputObject $value -Compress -Depth 8
    $out.WriteLine($marker + ' ' + $kind + ' ' + $json)
    $out.Flush()
}
function Fresh {
    $state = [Management.Automation.Runspaces.InitialSessionState]::CreateDefault()
    $r = [Management.Automation.Runspaces.RunspaceFactory]::CreateRunspace($state)
    $r.ThreadOptions = 'ReuseThread'
    $r.Open()
    $r.SessionStateProxy.SetVariable('ProgressPreference', 'SilentlyContinue')
    $r.SessionStateProxy.SetVariable('OutputEncoding', $utf8)
    $r
}
function Env0 {
    $now = [Environment]::GetEnvironmentVariables()
    foreach ($k in @($now.Keys)) { if (-not $envs.Contains($k)) { [Environment]::SetEnvironmentVariable($k, $null) } }
    foreach ($k in $envs.Keys) { if ($now[$k] -cne $envs[$k]) { [Environment]::SetEnvironmentVariable($k, $envs[$k]) } }
}
$marker = $in.ReadLineAsync().Result
if (-not $marker) { [Environment]::Exit(0) }
$envs = [Environment]::GetEnvironmentVariables()
$start = [Environment]::CurrentDirectory
$scripts = @{}
$system = Fresh
$spare = $null
$admin = $false
try { $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) } catch { }
Say 'h' @{ version = $PSVersionTable.PSVersion.ToString(); edition = [string]$PSVersionTable.PSEdition; admin = $admin; pwsh = [bool](Get-Command pwsh -CommandType Application -ErrorAction SilentlyContinue) }
$line = $in.ReadLineAsync()
$quit = $false
while (-not $quit) {
    if (-not $spare -and -not $line.Wait(20)) { $spare = Fresh }
    $text = $line.Result
    if ($null -eq $text) { break }
    $line = $in.ReadLineAsync()
    if ($text -eq '') { Say 'p' 1; continue }
    if ($text -eq 'stop') { continue }
    $q = ConvertFrom-Json $text
    $p = [Management.Automation.PowerShell]::Create()
    $user = $null -eq $q.key
    try {
        if ($user) {
            if ($spare) { $p.Runspace = $spare; $spare = $null } else { $p.Runspace = Fresh }
            $dir = $q.dir
            if (-not $dir) { $dir = $start }
            [void]$p.Runspace.SessionStateProxy.Path.SetLocation([Management.Automation.WildcardPattern]::Escape($dir))
            [Environment]::CurrentDirectory = $p.Runspace.SessionStateProxy.Path.CurrentFileSystemLocation.ProviderPath
            [void]$p.AddScript($q.code)
        } else {
            if ($q.code) { $scripts[$q.key] = [string]$q.code }
            $p.Runspace = $system
            [void]$p.AddScript($scripts[$q.key], $true)
        }
        $bound = @{}
        if ($q.args) { foreach ($a in $q.args.PSObject.Properties) { $bound[$a.Name] = $a.Value } }
        if ($bound.Count) { [void]$p.AddParameters($bound) }
        if ($user) {
            if ($q.json) { [void]$p.AddCommand('ConvertTo-Json').AddParameter('Compress', $true).AddParameter('Depth', 5) }
            else { [void]$p.AddCommand('Out-String').AddParameter('Stream', $true).AddParameter('Width', 400) }
        }
        $none = New-Object 'Management.Automation.PSDataCollection[psobject]'
        $none.Complete()
        $got = New-Object 'Management.Automation.PSDataCollection[psobject]'
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $run = $p.BeginInvoke($none, $got)
        $why = $null
        $left = [int64]$q.limit
        $cut = $false
        $wait = 5
        do {
            $ended = $run.AsyncWaitHandle.WaitOne($wait)
            if ($wait -lt 100) { $wait += 5 }
            if ($user) {
                $o = New-Object Text.StringBuilder
                $e = New-Object Text.StringBuilder
                foreach ($x in $p.Streams.Information.ReadAll()) { [void]$o.Append([string]$x.MessageData).Append("`n") }
                foreach ($x in $got.ReadAll()) { [void]$o.Append([string]$x).Append("`n") }
                foreach ($x in $p.Streams.Warning.ReadAll()) { [void]$e.Append('WARNING: ').Append([string]$x.Message).Append("`n") }
                foreach ($x in $p.Streams.Error.ReadAll()) {
                    $m = [string]$x
                    if ($x.FullyQualifiedErrorId -notlike 'NativeCommandError*' -and $x.InvocationInfo.PositionMessage) { $m += "`n" + $x.InvocationInfo.PositionMessage }
                    [void]$e.Append($m).Append("`n")
                }
                if ($o.Length -or $e.Length) {
                    if ($left -le 0) { $cut = $true }
                    else {
                        if ($o.Length -gt $left) { $o.Length = [int]$left; $cut = $true }
                        $left -= $o.Length
                        if ($e.Length -gt $left) { $e.Length = [int]$left; $cut = $true }
                        $left -= $e.Length
                        Say 'o' @{ o = $o.ToString(); e = $e.ToString() }
                    }
                }
            }
            if (-not $ended) {
                if ($line.IsCompleted) { $why = 'cancelled' }
                elseif ($watch.ElapsedMilliseconds -gt $q.ms) { $why = 'timeout' }
            }
        } until ($ended -or $why)
        if ($why) {
            # The session ends with the command it had to stop, so nothing of it can linger.
            $stop = $p.BeginStop($null, $null)
            [void]$stop.AsyncWaitHandle.WaitOne(2000)
            Say 'r' @{ stopped = $why; cut = $cut }
            $quit = $true
            break
        }
        $failed = $null
        try { [void]$p.EndInvoke($run) } catch {
            $x = $_.Exception
            # The outer one only says that EndInvoke failed.
            if ($x.InnerException) { $x = $x.InnerException }
            while ($x.InnerException -and $x -isnot [Management.Automation.RuntimeException]) { $x = $x.InnerException }
            if ($x.GetBaseException()) { $id = $x.GetBaseException().HResult } else { $id = $x.HResult }
            $failed = @{ message = [string]$x.Message; hresult = $id; type = $x.GetBaseException().GetType().Name }
            if ($x.ErrorRecord) { $failed.id = [string]$x.ErrorRecord.FullyQualifiedErrorId; $failed.category = [string]$x.ErrorRecord.CategoryInfo.Category }
        }
        if ($user) {
            $code = $p.Runspace.SessionStateProxy.GetVariable('LASTEXITCODE')
            if ($null -eq $code) { if ($failed -or $p.HadErrors) { $code = 1 } else { $code = 0 } }
            elseif ($failed -and $code -eq 0) { $code = 1 }
            Say 'r' @{ exit = $code; failed = $failed; cut = $cut }
        } elseif ($failed) { Say 'r' @{ failed = $failed } }
        else {
            $all = @($got.ReadAll())
            if ($all.Count) { Say 'r' @{ value = $all[$all.Count - 1] } } else { Say 'r' @{ value = $null } }
        }
    } catch {
        Say 'r' @{ exit = 1; failed = @{ message = [string]$_.Exception.Message; hresult = $_.Exception.HResult; type = $_.Exception.GetType().Name; category = [string]$_.CategoryInfo.Category } }
    } finally {
        if (-not $quit) {
            $rs = $p.Runspace
            $p.Dispose()
            if ($user) {
                if ($rs) { $rs.Dispose() }
                [Environment]::CurrentDirectory = $start
                Env0
            } else { $system.ResetRunspaceState() }
        }
    }
}
[Environment]::Exit(0)
