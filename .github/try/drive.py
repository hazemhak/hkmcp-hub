import base64, json, os, subprocess, threading, time
T = os.environ["RUNNER_TEMP"]
SSH = ["ssh", "-i", T + r"\k", "-o", "StrictHostKeyChecking=no", "-o", "BatchMode=yes", os.environ["USERNAME"] + "@127.0.0.1"]
OLD = "& ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadLine()))))"
F = "-NoLogo -NoProfile -NonInteractive -InputFormat None -OutputFormat Text"
old = subprocess.check_output(["git", "show", "origin/main:src/native/worker.ps1"]).decode()
new = open("src/native/worker.ps1", encoding="ascii").read()
D = r"C:\Program Files\HKMCP Windows Manager"
os.makedirs(D, exist_ok=True)
P = D + r"\HKMCP-Windows-Manager.ps1"
open(P, "w", newline="\n").write(new)
b64 = lambda s: base64.b64encode(s.encode()).decode()

def session(cmd, first, enc, dec, asks):
    p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    k = threading.Timer(25, p.kill); k.start()
    def say(s): p.stdin.write((s + "\n").encode()); p.stdin.flush()
    def hear(kinds):
        for l in p.stdout:
            l = l.decode("utf-8", "replace")
            if "#mark " in l:
                kind, data = l.split("#mark ", 1)[1].strip().split(" ", 1)
                if kind in kinds: return kind, dec(data)
        raise EOFError
    out = []
    try:
        t = time.time(); say(first); hear("h"); out.append("started %d ms" % ((time.time() - t) * 1000))
        for a in asks:
            say(enc(a)); t = ""
            while True:
                kind, v = hear("or")
                if kind == "r": out.append((t.strip(), v)); break
                t += v["o"] + v["e"]
    except Exception as e:
        p.kill(); out.append("FAILED %r %s" % (e, p.stderr.read().decode("utf-8", "replace")[:700]))
    k.cancel(); p.kill()
    return out

def ask(code): return {"code": code, "args": {}, "dir": "", "json": False, "limit": 100000, "ms": 15000}
# Microsoft's harmless test text, which every antivirus with script scanning has to block. Proves that the protection is on.
AMSI = "'AMSI Test Sample: ' + '7e72c3ce-861b-4339-8740-0ac1484c1386'"
AMSI = AMSI.replace("' + '", "")
asks = [ask("hostname; 'h\u00e9llo \u0645\u0631\u062d\u0628\u0627'; $PSVersionTable.PSVersion.ToString()"), {"key": "a", "code": "@{ x = 1; y = 'z' }", "args": {}, "ms": 9000}, ask("(Get-Service EventLog).Status"), ask(AMSI)]
bad = False
for exe in ["powershell", "pwsh"]:
    for where in ["ssh", "local", "ssh with PowerShell as login shell"]:
        if "login" in where:
            subprocess.check_call(["reg", "add", r"HKLM\SOFTWARE\OpenSSH", "/v", "DefaultShell", "/t", "REG_SZ", "/d", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", "/f"], stdout=subprocess.DEVNULL)
        def cmd(s): return s if where == "local" else SSH + [s]
        r = session(cmd(f'{exe} {F} -Command "{OLD}"'), b64("$marker = '#mark'\n" + old), lambda q: b64(json.dumps(q)), lambda d: json.loads(base64.b64decode(d)), asks)
        print("OLD", exe, where, r, flush=True)
        r = session(cmd(f'{exe} {F} -ExecutionPolicy RemoteSigned -File "{P}"'), "#mark", lambda q: json.dumps(q, ensure_ascii=False), json.loads, asks)
        print("NEW", exe, where, r, flush=True)
        bad |= len(r) != 5
    subprocess.call(["reg", "delete", r"HKLM\SOFTWARE\OpenSSH", "/v", "DefaultShell", "/f"], stdout=subprocess.DEVNULL)

# The one-time task for updates, with a harmless stand-in for the installation itself.
src = open("src/native/windows.rs", encoding="utf-8").read()
u = src.split('const UPDATE_INSTALL: &str = r#"')[1].split('"#;')[0]
a, rest = u.split("$work = {", 1); b = rest.split("\ntry { $lines", 1)[1]
u = a + "$work = { if (-not [Security.Principal.WindowsIdentity]::GetCurrent().IsSystem) { throw (New-Object UnauthorizedAccessException 'x') }; 'ran as SYSTEM ' + $ids[0] }\ntry { $lines" + b
u = "& {" + u + "} @('11111111-2222-3333-4444-555555555555')\n(Get-ChildItem '" + D + "').Name; @(Get-ScheduledTask 'HKMCP Hub*').Count"
r = session(SSH + [f'powershell {F} -ExecutionPolicy RemoteSigned -File "{P}"'], "#mark", json.dumps, json.loads, [ask(u)])
print("TASK", r, flush=True)
bad |= "ran as SYSTEM" not in str(r)

# What the hub looks for when the script is not allowed to start.
open(D + r"\bad.ps1", "w").write(AMSI)
for name, exe in [("blocked", "powershell"), ("blocked", "pwsh")]:
    r = subprocess.run(SSH + [f'{exe} {F} -ExecutionPolicy RemoteSigned -File "{D}\\bad.ps1"'], stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=40)
    print("WHY", name, exe, r.returncode, r.stdout[-600:], r.stderr[-900:], "file still there:", os.path.exists(D + r"\bad.ps1"), flush=True)
for k, exe in [(r"HKLM\SOFTWARE\Policies\Microsoft\Windows\PowerShell", "powershell"), (r"HKLM\SOFTWARE\Policies\Microsoft\PowerShellCore", "pwsh")]:
    subprocess.check_call(["reg", "add", k, "/v", "EnableScripts", "/t", "REG_DWORD", "/d", "0", "/f"], stdout=subprocess.DEVNULL)
    r = subprocess.run(SSH + [f'{exe} {F} -ExecutionPolicy RemoteSigned -File "{P}"'], stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=40)
    print("WHY policy", exe, r.returncode, r.stdout[-600:], r.stderr[-900:], flush=True)
r = subprocess.run(["sftp"] + SSH[1:-1] + [SSH[-1] + ":/C:/Program Files/HKMCP Windows Manager/bad.ps1", T + r"\got"], stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=40)
print("WHY sftp read", r.returncode, r.stdout[-300:], r.stderr[-300:], flush=True)
for k in [r"HKLM\SOFTWARE\Policies\Microsoft\Windows\PowerShell", r"HKLM\SOFTWARE\Policies\Microsoft\PowerShellCore"]:
    subprocess.call(["reg", "delete", k, "/v", "EnableScripts", "/f"])
raise SystemExit(bad)
