import base64, json, os, queue, re, subprocess, threading, time
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
worker = open(root + "/src/native/worker.ps1", encoding="utf8").read()
boot = re.search(r'const BOOT: &str = "(.*)";', open(root + "/src/native/powershell.rs", encoding="utf8").read()).group(1)
FLAGS = "-NoLogo -NoProfile -NonInteractive -InputFormat None -OutputFormat Text".split()
TR = os.environ["RUNNER_TEMP"] + "\\trace.txt"
b64 = lambda s: base64.b64encode(s.encode()).decode()

def sub(s, a, b):
    assert s.count(a) == 1, (s.count(a), a)
    return s.replace(a, b)

def traced(s):
    s = "function T($x) { [IO.File]::AppendAllText('%s', [DateTime]::Now.ToString('ss.fff') + ' ' + $x + \"`n\") }\n" % TR + s
    s = sub(s, "    $text = $line.Result\n", "    T 'waiting'\n    $text = $line.Result\n    T 'got a line'\n")
    s = sub(s, "    if ($text -eq '') {", "    T 'next read started'\n    if ($text -eq '') {")
    s = sub(s, "        $run = $p.BeginInvoke($none, $got)\n", "        T 'begin'\n        $run = $p.BeginInvoke($none, $got)\n        T 'begun'\n")
    s = sub(s, "        if ($why) {\n", "        T \"loop over $why\"\n        if ($why) {\n")
    s = sub(s, "        $failed = $null\n", "        T 'ending'\n        $failed = $null\n")
    s = sub(s, "            $p.Dispose()\n", "            T 'dispose shell'\n            $p.Dispose()\n            T 'dispose runspace'\n")
    s = sub(s, "                [Environment]::CurrentDirectory = $start\n                Env0\n", "                T 'env'\n                [Environment]::CurrentDirectory = $start\n                Env0\n                T 'clean'\n")
    return s

NUL = r"""
$w0 = [Diagnostics.Stopwatch]::StartNew()
$api = Add-Type -PassThru -Namespace Hub -Name Std -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool SetStdHandle(int which, IntPtr handle);'
$none0 = New-Object IO.Pipes.AnonymousPipeServerStream ([IO.Pipes.PipeDirection]::In), ([IO.HandleInheritability]::Inheritable)
$none0.DisposeLocalCopyOfClientHandle()
[void]$api::SetStdHandle(-10, $none0.SafePipeHandle.DangerousGetHandle())
T "input replaced in $($w0.ElapsedMilliseconds) ms"
"""
def nul(s):
    return sub(s, "[Console]::SetOut([IO.TextWriter]::Null)\n", "[Console]::SetOut([IO.TextWriter]::Null)\n" + NUL)

class W:
    def __init__(self, how, exe, code):
        cmd = f'{exe} {" ".join(FLAGS)} -Command "{boot}"'
        if how == "ssh":
            cmd = ["ssh", "-T", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=NUL", "-i", os.environ["RUNNER_TEMP"] + "\\test-key", os.environ["USERNAME"] + "@127.0.0.1", cmd]
        open(TR, "w").close()
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.q = queue.Queue()
        self.err = []
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=lambda: [self.err.append(l) for l in self.p.stderr], daemon=True).start()
        t = time.time()
        self.send(b64("$marker = '#m'\n" + code))
        self.hello = self.until("h", 40)
        self.start = (time.time() - t) * 1000
    def read(self):
        for l in self.p.stdout:
            l = l.decode("utf8", "replace").strip()
            if l.startswith("#m "):
                _, k, d = l.split(" ", 2)
                self.q.put((k, json.loads(base64.b64decode(d))))
        self.q.put(("end", None))
    def send(self, s):
        self.p.stdin.write(s.encode() + b"\n"); self.p.stdin.flush()
    def until(self, kind, wait):
        out = ""
        end = time.time() + wait
        while True:
            try: k, v = self.q.get(timeout=max(0.01, end - time.time()))
            except queue.Empty: return "NO ANSWER " + out
            if k == "o": out += v["o"] + v["e"]
            elif k == kind: return f"{out!r} {json.dumps(v)[:200]}"
            elif k == "end": return "ENDED " + out
    def run(self, code, wait=8):
        t = time.time()
        self.send(b64(json.dumps({"code": code, "args": {}, "dir": "", "json": False, "limit": 100000, "ms": 4000})))
        r = self.until("r", wait)
        return (time.time() - t) * 1000, r
    def close(self):
        self.p.kill()

plain = traced(worker)
status = sub(plain, "    $text = $line.Result\n", "    foreach ($i in 1..12) { if ($line.Wait(500)) { break }; T \"status $($line.Status)\" }\n    $text = $line.Result\n")
PUMP = r"""
$lines = New-Object 'Collections.Concurrent.BlockingCollection[string]'
$pump = [Management.Automation.PowerShell]::Create()
[void]$pump.AddScript('param($in, $lines) try { while ($null -ne ($l = $in.ReadLine())) { $lines.Add($l) } } finally { $lines.CompleteAdding() }').AddArgument($in).AddArgument($lines)
[void]$pump.BeginInvoke()
"""
def pumped(s):
    s = sub(s, "[Console]::SetOut([IO.TextWriter]::Null)\n", "[Console]::SetOut([IO.TextWriter]::Null)\n" + PUMP)
    s = sub(s, "$line = $in.ReadLineAsync()\n$quit", "$quit")
    s = sub(s, "    if (-not $spare -and -not $line.Wait(20)) { $spare = Fresh }\n", "    $text = $null\n    if (-not $spare -and -not $lines.TryTake([ref]$text, 20)) { $spare = Fresh }\n")
    s = sub(s, "    $text = $line.Result\n", "    if ($null -eq $text) { [void]$lines.TryTake([ref]$text, -1) }\n")
    s = sub(s, "    $line = $in.ReadLineAsync()\n", "")
    s = sub(s, "if ($line.IsCompleted)", "if ($lines.Count -or $lines.IsAddingCompleted)")
    return s
HAND = r"""
$api = Add-Type -PassThru -Namespace Hub -Name Std -MemberDefinition '[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int which); [DllImport("kernel32.dll")] public static extern int GetFileType(IntPtr h);'
$h = $api::GetStdHandle(-10)
T "type $($api::GetFileType($h))"
foreach ($m in $true, $false) { try { $fs = New-Object IO.FileStream (New-Object Microsoft.Win32.SafeHandles.SafeFileHandle $h, $false), ([IO.FileAccess]::Read), 65536, $m; T "stream async $m"; $in = New-Object IO.StreamReader $fs, $utf8, $false, 65536; break } catch { T "async $m refused: $_" } }
"""
def hand(s):
    return sub(s, "[Console]::SetOut([IO.TextWriter]::Null)\n", "[Console]::SetOut([IO.TextWriter]::Null)\n" + HAND)
nospare = sub(plain, "{ $spare = Fresh }\n", "{ }\n")
HEAD = r"""
function T($x) { [IO.File]::AppendAllText('%s', [DateTime]::Now.ToString('ss.fff') + ' ' + $x + "`n") }
$in = New-Object IO.StreamReader ([Console]::OpenStandardInput()), ([Text.Encoding]::UTF8), $false, 65536
function Say($k) { [Console]::Out.WriteLine('#m ' + $k + ' MQ=='); [Console]::Out.Flush() }
Say 'h'
""" % TR
mini = {
    "tiny, async read": HEAD + "while ($true) { $l = $in.ReadLineAsync(); $x = $l.Result; if ($null -eq $x) { break }; T $x.Length; Say 'r' }",
    "tiny, plain read": HEAD + "while ($null -ne ($x = $in.ReadLine())) { T $x.Length; Say 'r' }",
    "tiny, console reader": HEAD + "while ($null -ne ($x = [Console]::In.ReadLine())) { T $x.Length; Say 'r' }",
}
tests = {"status": status, "no spare": nospare, "pump": pumped(plain), "own handle": hand(plain), "own handle and pump": pumped(hand(plain)), **mini}
for how, exe in (("ssh", "powershell"), ("local", "powershell"), ("ssh", "pwsh")):
    for name, code in tests.items():
        if how != "ssh" and name in ("status", "no spare"): continue
        w = W(how, exe, code)
        print(f"== {how} {exe} [{name}] start {w.start:.0f} ms", w.hello[:120])
        for c in ["hostname", "$PID", "hostname", "cmd /c echo hi", "$PID"]:
            ms, r = w.run(c)
            print(f"   {ms:7.1f} ms  {c}: {r}")
            if "NO ANSWER" in r or "ENDED" in r:
                print("   err:", w.err[-5:])
                break
            time.sleep(0.05)
        print("   trace:", " | ".join(open(TR, encoding="utf8").read().split("\n")[-26:]))
        w.close()
        time.sleep(1.5)
        n = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Process | ? { $_.Name -match '^(powershell|pwsh)' -and $_.CommandLine -match 'FromBase64String' } | measure).Count"], capture_output=True, text=True).stdout.strip()
        print("   left over since the start:", n)
