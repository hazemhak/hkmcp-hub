//! Operations on Linux and other Unix systems.
//!
//! The hub's own scripts go to `/bin/sh` over its input and only use what they find on the server. Values are quoted
//! into variables and never become part of the script.
use super::{
    Ctx, Elevation, Fail, Native,
    conn::{self, Collect, Host, Output, Run},
    files, jobs, page, text, texts,
};
use crate::{crypto, logs::redact};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A command ready to send.
pub struct Ready {
    pub command: String,
    pub gate: Option<(Vec<u8>, String)>,
    pub stdin: Vec<u8>,
    pub hold: bool,
}

const HEAD: &str =
    "unset LC_ALL; LC_MESSAGES=C; LC_NUMERIC=C; export LC_MESSAGES LC_NUMERIC; PATH=$PATH:/usr/local/sbin:/usr/local/bin:/usr/sbin:/sbin; export PATH\n";

fn body(script: &str, vars: &[(&str, &str)]) -> String {
    let mut s = String::from(HEAD);
    for (k, v) in vars {
        s.push_str(&format!("{k}={}\n", quote(v)));
    }
    // A function, so that nothing in it can read the rest of the script as its input.
    s + "main() {\n" + script + "\n}\nmain </dev/null\nexit $?\n"
}

/// Runs a command that stops when the hub closes its input. OpenSSH itself lets commands run on after their connection is
/// gone, and refuses to pass signals to them when root is signed in. `timeout` reaches the command's children too.
fn guarded(code: &str, shell: &str, timeout: Duration) -> String {
    format!(
        "{{ exec 3<&0\nC={}\nif command -v timeout >/dev/null 2>&1; then timeout -k 5 {} {shell} -c \"$C\" </dev/null 3<&- & else {shell} -c \"$C\" </dev/null 3<&- & fi\np=$!\n\
         ( read x <&3; kill -TERM $p ) >/dev/null 2>&1 & w=$!\nexec 3<&-\nwait $p; r=$?\nkill $w 2>/dev/null\nexit $r; }}\n",
        quote(code),
        // The hub ends it first. This is for a hub that cannot.
        timeout.as_secs() + 10
    )
}

impl Native {
    /// A command as root, if the server is set up for it.
    pub async fn elevated(&self, h: &Host, code: &str, timeout: Duration) -> Result<Ready, Fail> {
        let t = h.target.load_full();
        let inner = guarded(code, "/bin/sh", timeout);
        Ok(match t.config.elevation {
            Elevation::None => Ready { command: "/bin/sh -s".into(), gate: None, stdin: inner.into_bytes(), hold: true },
            Elevation::Sudo => Ready { command: "sudo -n /bin/sh -s".into(), gate: None, stdin: inner.into_bytes(), hold: true },
            Elevation::SudoPassword => {
                let secret = self.secret(&t).await.map_err(|e| Fail::new("credential", e.to_string()))?;
                let pw = secret.password.ok_or_else(|| {
                    Fail::new(
                        "sudo_failed",
                        "sudo needs the account's password, but this server signs in with a key. Choose sudo without a password, and allow that on the server.",
                    )
                })?;
                if pw.contains(['\n', '\r']) {
                    return Err(Fail::new("sudo_failed", "the password has a line break"));
                }
                // Prints a mark once it runs as root. Until then only the password was sent, so the script can never be
                // taken for a second password, nor the password for a command.
                let mark = format!("hub-{}", crypto::random_token());
                Ready {
                    command: format!("sudo -k -S -p '' /bin/sh -c 'echo {mark}; while IFS= read -r l; do [ \"$l\" = {mark} ] && break; done; exec /bin/sh -s'"),
                    gate: Some((format!("{pw}\n").into_bytes(), mark.clone())),
                    stdin: format!("{mark}\n{inner}").into_bytes(),
                    hold: true,
                }
            }
        })
    }

    pub async fn go(self: &Arc<Self>, h: &Arc<Host>, r: Ready, timeout: Duration, limit: usize, ct: &CancellationToken) -> Result<Output, Fail> {
        let c = self.channel(h).await?;
        let mut all = Collect::new(limit);
        let o = conn::run(c, Run { command: r.command, gate: r.gate, stdin: r.stdin, hold_stdin: r.hold, timeout, ct }, |e, d| all.push(e, d)).await?;
        Ok(Output { stdout: all.o.stdout, stderr: all.o.stderr, truncated: all.o.truncated, ..o })
    }

    /// Runs one of the hub's own scripts as the signed-in account.
    pub async fn sh(self: &Arc<Self>, h: &Arc<Host>, script: &str, vars: &[(&str, &str)], timeout: Duration, ct: &CancellationToken) -> Result<Output, Fail> {
        let r = Ready { command: "/bin/sh -s".into(), gate: None, stdin: body(script, vars).into_bytes(), hold: false };
        self.go(h, r, timeout, 8 << 20, ct).await
    }
}

/// Turns the result of a script into its output, or into an error with what the server said.
fn checked(o: Output, what: &str) -> Result<String, Fail> {
    if o.timed_out {
        return Err(Fail::new("timeout", format!("The server did not finish to {what} in time.")));
    }
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    if o.exit == Some(0) {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    let line = err.lines().chain(out.lines()).map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    if let Some(m) = line.strip_prefix("hub:")
        && let Some((code, m)) = m.split_once(' ')
    {
        let code = ["not_found", "refused_critical", "unsupported", "changed"].into_iter().find(|c| *c == code).unwrap_or("failed");
        return Err(Fail::new(code, m));
    }
    let low = err.to_lowercase();
    let denied = [
        "permission denied",
        "not permitted",
        "access denied",
        "must be root",
        "are you root",
        "superuser",
        "interactive authentication required",
        "a password is required",
        "not in the sudoers",
        "authentication is required",
    ];
    if denied.iter().any(|d| low.contains(d)) {
        return Err(Fail::new(
            "permission_denied",
            format!("The account may not {what}: {line} Allow sudo in the server's settings, or sign in with an account that has the right."),
        ));
    }
    Err(Fail::new(
        "failed",
        if line.is_empty() {
            format!("The server could not {what} (exit code {}).", o.exit.unwrap_or(-1))
        } else {
            format!("The server could not {what}: {line}")
        },
    ))
}

const DETECT: &str = r#"
k=$(uname -s); echo "kernel=$k"; echo "release=$(uname -r)"; echo "architecture=$(uname -m)"
echo "hostname=$(hostname 2>/dev/null || uname -n)"; echo "account=$(id -un)"; echo "uid=$(id -u)"
if [ -r /etc.defaults/VERSION ]; then sed 's/^/dsm./' /etc.defaults/VERSION; elif [ -r /etc/os-release ]; then sed 's/^/os./' /etc/os-release
elif [ "$k" = Darwin ]; then echo "os.ID=macos"; echo "os.PRETTY_NAME=macOS $(sw_vers -productVersion)"; fi
[ -r /proc/device-tree/model ] && echo "model=$(tr -d '\000' </proc/device-tree/model)"
[ -r /sys/class/dmi/id/product_name ] && echo "model=$(cat /sys/class/dmi/id/product_name)"
c=$(sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo 2>/dev/null | head -n 1); [ -n "$c" ] || c=$(sysctl -n machdep.cpu.brand_string 2>/dev/null); echo "processor=$c"
echo "threads=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || grep -c '^processor' /proc/cpuinfo 2>/dev/null)"
[ -d /run/systemd/system ] && echo has.systemd=1
for c in systemctl journalctl rc-service service logread apt-get dnf yum zypper pacman apk opkg synopkg brew sudo timeout shutdown reboot find; do command -v $c >/dev/null 2>&1 && echo "has.$c=1"; done
:
"#;

const STATUS: &str = r#"
s() { echo "@$1"; }
case " $PARTS " in *" cpu "*)
  s stat; head -n 1 /proc/stat 2>/dev/null
  if [ "$TWICE" = 1 ]; then sleep 0.2 2>/dev/null || sleep 1; s stat2; head -n 1 /proc/stat 2>/dev/null; fi
  s load; cat /proc/loadavg 2>/dev/null || uptime | sed 's/.*averages*: *//' | tr -d ,
  s cores; nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null ;; esac
case " $PARTS " in *" memory "*) s mem; cat /proc/meminfo 2>/dev/null || { echo "MemTotal: $(($(sysctl -n hw.memsize 2>/dev/null || sysctl -n hw.physmem) / 1024)) kB"; } ;; esac
case " $PARTS " in *" uptime "*) s uptime; cat /proc/uptime 2>/dev/null || { b=$(sysctl -n kern.boottime | sed 's/.*sec = \([0-9]*\).*/\1/'); echo "$(($(date +%s) - b))"; } ;; esac
case " $PARTS " in *" disk "*) s df; df -kPl 2>/dev/null || df -kP ;; esac
case " $PARTS " in *" network "*) s net; cat /proc/net/dev 2>/dev/null; s addr; ip -o addr 2>/dev/null || ifconfig -a 2>/dev/null; s mac; for i in /sys/class/net/*; do [ -r "$i/address" ] && read -r m < "$i/address" && echo "${i##*/} $m"; done 2>/dev/null; s route; ip route 2>/dev/null || netstat -rn 2>/dev/null; s dns; sed -n 's/^nameserver *//p' /etc/resolv.conf ;; esac
case " $PARTS " in *" reboot "*) s reboot; [ -e /run/reboot-required ] && echo 1 ;; esac
:
"#;

const PROCESSES: &str = r#"
ps -eo pid=,ppid=,pcpu=,rss=,etimes=,user:32=,comm:32=,args= 2>/dev/null && exit 0
echo @plain
ps -A -o pid= -o ppid= -o pcpu= -o rss= -o etime= -o user= -o comm= 2>/dev/null && exit 0
echo @busybox
ps -o pid,ppid,rss,etime,user,comm,args 2>/dev/null || ps
"#;

/// The current process and its parents carry the connection.
const SIGNAL: &str = r#"
n=$(ps -p "$P" -o comm= 2>/dev/null); [ -n "$n" ] || n=$(cat "/proc/$P/comm" 2>/dev/null)
[ -n "$n" ] || { echo "hub:not_found No process has this id any more." >&2; exit 1; }
n=${n##*/}
[ "$n" = "$N" ] || { echo "hub:changed Process $P is $n now, not $N." >&2; exit 1; }
case "$n" in sshd|sshd-*|systemd|systemd-*|init|dbus-daemon|dbus-broker*|launchd|kthreadd) echo "hub:refused_critical $n is needed by the system or by this connection, so the hub does not stop it." >&2; exit 1;; esac
q=$$; i=0
while [ "$i" -lt 12 ] && [ "${q:-0}" -gt 1 ]; do
  [ "$q" = "$P" ] && { echo "hub:refused_critical This process carries the connection of the hub." >&2; exit 1; }
  q=$(sed -n 's/^PPid:[^0-9]*//p' "/proc/$q/status" 2>/dev/null || ps -p "$q" -o ppid= | tr -d ' '); i=$((i+1))
done
kill -"$S" "$P" || exit 1
"#;

const SERVICES: &str = r#"
if [ -d /run/systemd/system ]; then
  echo @systemd; systemctl list-units --type=service --all --plain --no-legend --no-pager
  echo @files; systemctl list-unit-files --type=service --no-legend --no-pager
elif command -v rc-status >/dev/null 2>&1; then echo @openrc; rc-status -a -f ini
elif command -v service >/dev/null 2>&1; then echo @sysv; service --status-all 2>/dev/null
else echo "hub:unsupported This system has no service manager that the hub knows." >&2; exit 1; fi
"#;
const SERVICE: &str = r#"
if [ -d /run/systemd/system ]; then systemctl show --no-pager -p Id,Description,LoadState,ActiveState,SubState,UnitFileState,MainPID,MemoryCurrent,ActiveEnterTimestamp,ExecMainStatus,Restart -- "$S"
elif command -v rc-service >/dev/null 2>&1; then rc-service -e "$S" || { echo "LoadState=not-found"; exit 0; }; echo "Id=$S"; rc-service "$S" status >/dev/null 2>&1 && echo ActiveState=active || echo ActiveState=inactive
elif [ -x "/etc/init.d/$S" ]; then echo "Id=$S"; service "$S" status >/dev/null 2>&1 && echo ActiveState=active || echo ActiveState=inactive
elif command -v service >/dev/null 2>&1; then echo "LoadState=not-found"
else echo "hub:unsupported This system has no service manager that the hub knows." >&2; exit 1; fi
"#;
const SERVICE_ACTION: &str = r#"
if [ -d /run/systemd/system ]; then
  [ "$(systemctl show -p LoadState --value -- "$S")" = loaded ] || { echo "hub:not_found There is no service named $S." >&2; exit 1; }
  systemctl --no-ask-password "$A" -- "$S"
elif command -v rc-service >/dev/null 2>&1; then rc-service "$S" "$A"
elif [ -x "/etc/init.d/$S" ]; then "/etc/init.d/$S" "$A"
else echo "hub:not_found There is no service named $S that the hub can manage." >&2; exit 1; fi
"#;

const LOGS: &str = r#"
f() { if [ -n "$F" ]; then grep -iF -- "$F"; else cat; fi; }
if command -v journalctl >/dev/null 2>&1; then
  set -- --no-pager -q -o short-iso
  [ -n "$U" ] && set -- "$@" -u "$U"
  [ -n "$V" ] && set -- "$@" -p "$V"
  [ -n "$M" ] && set -- "$@" --since "-${M}min"
  # Without a filter journald can stop early by itself.
  [ -n "$F" ] || set -- "$@" -n "$L"
  journalctl "$@" | f | tail -n "$L"
else
  [ -n "$V$M" ] && echo "hub:unsupported Level and time need journald, which this server does not have. Use filter instead." >&2 && exit 1
  if command -v logread >/dev/null 2>&1; then logread; else
    for x in /var/log/syslog /var/log/messages /var/log/system.log; do [ -r "$x" ] && { cat "$x"; break; }; done
  fi | { if [ -n "$U" ]; then grep -iF -- "$U"; else cat; fi; } | f | tail -n "$L"
fi
"#;

const UPDATES: &str = r#"
[ -e /run/reboot-required ] && echo @reboot
if command -v synopkg >/dev/null 2>&1; then echo @synology; synopkg checkupdateall
elif command -v apt-get >/dev/null 2>&1; then echo @apt; apt list --upgradable 2>/dev/null
elif command -v dnf >/dev/null 2>&1; then echo @rpm; dnf -q -C check-update; [ $? -le 100 ]
elif command -v yum >/dev/null 2>&1; then echo @rpm; yum -q -C check-update; [ $? -le 100 ]
elif command -v pacman >/dev/null 2>&1; then echo @pacman; pacman -Qu; :
elif command -v apk >/dev/null 2>&1; then echo @apk; apk version -l '<'
elif command -v opkg >/dev/null 2>&1; then echo @opkg; opkg list-upgradable
elif command -v zypper >/dev/null 2>&1; then echo @zypper; zypper -q --no-refresh lu
else echo "hub:unsupported This system has no package manager that the hub knows." >&2; exit 1; fi
"#;
const PACKAGES: &str = r#"
if command -v synopkg >/dev/null 2>&1; then echo @synology; synopkg list
elif command -v dpkg-query >/dev/null 2>&1; then echo @tab; dpkg-query -W -f '${db:Status-Abbrev}\t${binary:Package}\t${Version}\n' | sed -n 's/^i[^	]*	//p'
elif command -v rpm >/dev/null 2>&1; then echo @tab; rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\n'
elif command -v pacman >/dev/null 2>&1; then echo @space; pacman -Q
elif command -v apk >/dev/null 2>&1; then echo @apk; apk info -v 2>/dev/null
elif command -v opkg >/dev/null 2>&1; then echo @dash; opkg list-installed
else echo "hub:unsupported This system has no package manager that the hub knows." >&2; exit 1; fi
"#;
/// `$A` is the action, the packages are the script's arguments.
const PACKAGE: &str = r#"
if command -v synopkg >/dev/null 2>&1; then echo "Packages of Synology DSM are managed in its Package Center." >&2; exit 1
elif command -v apt-get >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive; o="-y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold -o DPkg::Lock::Timeout=60"
  case $A in refresh) apt-get update;; install) apt-get $o install -- "$@";; remove) apt-get $o remove -- "$@";; upgrade) apt-get $o install --only-upgrade -- "$@";; upgrade_all) apt-get $o upgrade;; esac
elif command -v dnf >/dev/null 2>&1 || command -v yum >/dev/null 2>&1; then
  y=$(command -v dnf || command -v yum)
  case $A in refresh) $y -y makecache;; install) $y -y install -- "$@";; remove) $y -y remove -- "$@";; upgrade) $y -y upgrade -- "$@";; upgrade_all) $y -y upgrade;; esac
elif command -v pacman >/dev/null 2>&1; then
  case $A in refresh) pacman -Sy --noconfirm;; install) pacman -S --noconfirm --needed -- "$@";; remove) pacman -R --noconfirm -- "$@";; upgrade) echo "This system only supports updating everything at once." >&2; exit 1;; upgrade_all) pacman -Su --noconfirm;; esac
elif command -v apk >/dev/null 2>&1; then
  case $A in refresh) apk update;; install) apk add -- "$@";; remove) apk del -- "$@";; upgrade) apk add -u -- "$@";; upgrade_all) apk upgrade;; esac
elif command -v opkg >/dev/null 2>&1; then
  case $A in refresh) opkg update;; install) opkg install "$@";; remove) opkg remove "$@";; upgrade) opkg upgrade "$@";; upgrade_all) echo "This system updates packages one by one. Name them." >&2; exit 1;; esac
elif command -v zypper >/dev/null 2>&1; then
  case $A in refresh) zypper -n refresh;; install) zypper -n install -- "$@";; remove) zypper -n remove -- "$@";; upgrade) zypper -n update -- "$@";; upgrade_all) zypper -n update;; esac
else echo "This system has no package manager that the hub knows." >&2; exit 1; fi
"#;

const POWER: &str = r#"
if command -v shutdown >/dev/null 2>&1; then shutdown "$F" "+$M" "HKMCP Hub: approved by an administrator" && exit 0; fi
command -v "$C" >/dev/null 2>&1 || { echo "hub:unsupported This system has no command to do this." >&2; exit 1; }
( sleep $((M * 60)); "$C" ) >/dev/null 2>&1 &
"#;

const CRITICAL_SERVICES: &[&str] = &[
    "ssh",
    "sshd",
    "dbus",
    "dbus-broker",
    "networking",
    "network",
    "NetworkManager",
    "wpa_supplicant",
    "iwd",
    "systemd-networkd",
    "systemd-resolved",
    "systemd-logind",
    "systemd-journald",
    "systemd-udevd",
    "netifd",
    "dropbear",
];

fn service_name(s: &str) -> Result<&str, Fail> {
    let ok = !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | ':' | '-' | '\\'));
    if ok && !s.is_empty() { Ok(s) } else { Err(Fail::invalid("this is not a service name")) }
}
fn package_name(s: &str) -> Result<(), Fail> {
    let ok = s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '_' | ':' | '~' | '@' | '-' | '='));
    if ok { Ok(()) } else { Err(Fail::invalid(format!("\"{s}\" is not a package name"))) }
}

fn sections(out: &str) -> HashMap<&str, Vec<&str>> {
    let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut at = "";
    for l in out.lines() {
        match l.strip_prefix('@') {
            Some(n) if !n.contains(' ') => {
                at = n;
                m.entry(at).or_default();
            }
            _ => m.entry(at).or_default().push(l),
        }
    }
    m
}

fn percent(a: &[u64], b: &[u64]) -> Option<f64> {
    let d: Vec<u64> = b.iter().zip(a).map(|(b, a)| b.saturating_sub(*a)).collect();
    let total: u64 = d.iter().take(8).sum();
    // Idle and waiting for disks.
    let idle = d.get(3)? + d.get(4).unwrap_or(&0);
    (total > 0).then(|| ((total.saturating_sub(idle)) as f64 * 1000.0 / total as f64).round() / 10.0)
}
fn stat_line(l: Option<&Vec<&str>>) -> Option<Vec<u64>> {
    let l = l?.first()?.strip_prefix("cpu")?;
    Some(l.split_whitespace().filter_map(|n| n.parse().ok()).collect())
}

fn memory(lines: &[&str]) -> Value {
    let get = |k: &str| lines.iter().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok()).map(|n| n * 1024);
    let Some(total) = get("MemTotal") else { return Value::Null };
    // Kernels before 3.14 have no MemAvailable.
    let available = get("MemAvailable").or_else(|| Some(get("MemFree")? + get("Buffers").unwrap_or(0) + get("Cached").unwrap_or(0)));
    let used = available.map(|a| total.saturating_sub(a));
    let (st, sf) = (get("SwapTotal"), get("SwapFree"));
    json!({"total": total, "available": available, "used": used, "percent": used.map(|u| (u as f64 * 1000.0 / total as f64).round() / 10.0),
        "swap_total": st, "swap_used": st.zip(sf).map(|(t, f)| t.saturating_sub(f))})
}

fn disks(lines: &[&str]) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for l in lines.iter().skip(1) {
        // The mount point is last and may have spaces.
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 6 {
            continue;
        }
        let mount = f[5..].join(" ");
        let pseudo = ["tmpfs", "devtmpfs", "udev", "none", "overlay", "shm", "squashfs", "efivarfs", "devfs", "map", "run", "dev"].contains(&f[0])
            || f[0].starts_with("/dev/loop");
        let (Ok(total), Ok(used), Ok(free)) = (f[1].parse::<u64>(), f[2].parse::<u64>(), f[3].parse::<u64>()) else { continue };
        if (pseudo && mount != "/") || total == 0 || !seen.insert(f[0].to_string()) {
            continue;
        }
        out.push(json!({"mount": mount, "device": f[0], "total": total * 1024, "used": used * 1024, "available": free * 1024, "percent": (used as f64 * 1000.0 / (used + free).max(1) as f64).round() / 10.0}));
    }
    out
}

pub async fn status(ctx: &Ctx<'_>, parts: &[&str]) -> Result<Value, Fail> {
    let h = ctx.h;
    let before = h.cpu.lock().unwrap().clone().filter(|(t, _)| t.elapsed() < Duration::from_secs(120) && t.elapsed() > Duration::from_millis(500));
    let twice = if before.is_none() { "1" } else { "0" };
    let out = checked(ctx.n.sh(h, STATUS, &[("PARTS", &parts.join(" ")), ("TWICE", twice)], ctx.timeout, ctx.ct).await?, "report its state")?;
    let s = sections(&out);
    let mut v = json!({});
    if parts.contains(&"cpu") {
        let (one, two) = (stat_line(s.get("stat")), stat_line(s.get("stat2")));
        let last = two.clone().or(one.clone());
        let p = match (&before, &one, &two) {
            (Some((_, b)), Some(n), _) => percent(b, n),
            (_, Some(a), Some(b)) => percent(a, b),
            _ => None,
        };
        if let Some(l) = last {
            *h.cpu.lock().unwrap() = Some((Instant::now(), l));
        }
        let load: Vec<f64> =
            s.get("load").and_then(|l| l.first()).map(|l| l.split_whitespace().take(3).filter_map(|n| n.parse().ok()).collect()).unwrap_or_default();
        v["cpu"] = json!({"percent": p, "load": load, "threads": s.get("cores").and_then(|c| c.first()?.trim().parse::<u32>().ok())});
    }
    if parts.contains(&"memory") {
        v["memory"] = memory(s.get("mem").map_or(&[], Vec::as_slice));
    }
    if parts.contains(&"uptime")
        && let Some(up) = s.get("uptime").and_then(|u| u.first()?.split_whitespace().next()?.parse::<f64>().ok())
    {
        v["uptime"] = json!({"seconds": up as i64, "booted_at": crate::settings::now_ms() - (up * 1000.0) as i64});
    }
    if parts.contains(&"disk") {
        v["disks"] = json!(disks(s.get("df").map_or(&[], Vec::as_slice)));
    }
    if parts.contains(&"reboot") {
        v["reboot"] = json!({"pending": s.get("reboot").is_some_and(|r| !r.is_empty())});
    }
    if parts.contains(&"network") {
        v["interfaces"] = json!(interfaces(&s));
        v["dns"] = json!(s.get("dns"));
        v["gateways"] = json!(
            s.get("route")
                .into_iter()
                .flatten()
                .filter_map(|l| l.strip_prefix("default "))
                .filter_map(|l| l.split_whitespace().find(|w| w.parse::<std::net::IpAddr>().is_ok()))
                .collect::<Vec<_>>()
        );
    }
    Ok(v)
}

fn interfaces(s: &HashMap<&str, Vec<&str>>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for l in s.get("net").into_iter().flatten() {
        let Some((name, rest)) = l.split_once(':') else { continue };
        let n: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if n.len() >= 16 {
            out.push(json!({"name": name.trim(), "addresses": [], "received": n[0], "receive_errors": n[2], "sent": n[8], "send_errors": n[10]}));
        }
    }
    // ip prints one line per address: "2: eth0    inet 10.0.0.5/24 ...". ifconfig prints blocks.
    let mut block = String::new();
    for l in s.get("addr").into_iter().flatten() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let (name, addr) = if l.starts_with(|c: char| c.is_ascii_digit()) {
            (
                w.get(1).map(|n| n.trim_end_matches(':').split('@').next().unwrap_or("").to_string()),
                w.iter().position(|x| x.starts_with("inet")).and_then(|i| w.get(i + 1)),
            )
        } else {
            if !l.starts_with([' ', '\t']) {
                block = w.first().map(|n| n.trim_end_matches(':').to_string()).unwrap_or_default();
            }
            (Some(block.clone()), w.iter().position(|x| x.starts_with("inet")).and_then(|i| w.get(i + 1)))
        };
        let (Some(name), Some(addr)) = (name, addr) else { continue };
        if !out.iter().any(|i| i["name"] == name.as_str()) {
            out.push(json!({"name": name, "addresses": []}));
        }
        if let Some(a) = out.iter_mut().find(|i| i["name"] == name.as_str()).and_then(|i| i["addresses"].as_array_mut()) {
            a.push(json!(addr.trim_start_matches("addr:")));
        }
    }
    for (name, mac) in s.get("mac").into_iter().flatten().filter_map(|l| l.split_once(' ')) {
        if let Some(i) = out.iter_mut().find(|i| i["name"] == name) {
            i["mac"] = json!(mac);
        }
    }
    out.retain(|i| i["name"] != "lo" && i["name"] != "lo0");
    out
}

/// `2-03:04:05`, `03:04:05` or `04:05` as seconds.
fn elapsed(s: &str) -> Option<i64> {
    let (days, rest) = s.split_once('-').map_or((0, s), |(d, r)| (d.parse().unwrap_or(0), r));
    let mut t = 0;
    for p in rest.split(':') {
        t = t * 60 + p.parse::<i64>().ok()?;
    }
    Some(days * 86400 + t)
}

fn processes(out: &str) -> Vec<Value> {
    let now = crate::settings::now_ms();
    let mut how = "";
    let mut all = vec![];
    for l in out.lines() {
        if let Some(h) = l.strip_prefix('@') {
            how = if h == "plain" { "plain" } else { "busybox" };
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|x| x.parse::<f64>().ok());
        let Some(pid) = num(0) else { continue };
        let line = |i: usize| f.get(i..).filter(|r| !r.is_empty()).map(|r| redact(&r.join(" ")));
        let v = match how {
            "" => {
                json!({"pid": pid as i64, "parent": num(1), "cpu": num(2), "memory": num(3).map(|r| (r * 1024.0) as u64), "started_at": num(4).map(|t| now - (t * 1000.0) as i64), "user": f.get(5), "name": f.get(6), "command": line(7)})
            }
            "plain" => {
                json!({"pid": pid as i64, "parent": num(1), "cpu": num(2), "memory": num(3).map(|r| (r * 1024.0) as u64), "started_at": f.get(4).and_then(|e| elapsed(e)).map(|t| now - t * 1000), "user": f.get(5), "name": f.get(6..).map(|n| n.join(" ")).map(|n| n.rsplit('/').next().unwrap_or("").to_string())})
            }
            _ => {
                let kb = f.get(2).and_then(|m| {
                    m.trim_end_matches(['m', 'k', 'g']).parse::<u64>().ok().map(|n| {
                        if m.ends_with('g') {
                            n << 20
                        } else if m.ends_with('m') {
                            n << 10
                        } else {
                            n
                        }
                    })
                });
                json!({"pid": pid as i64, "parent": num(1), "memory": kb.map(|k| k * 1024), "user": f.get(4), "name": f.get(5), "command": line(6)})
            }
        };
        if v["name"].as_str().is_some_and(|n| !n.is_empty()) {
            all.push(v);
        }
    }
    all
}

fn services(out: &str) -> Vec<Value> {
    let s = sections(out);
    if let Some(units) = s.get("systemd") {
        let files: HashMap<&str, &str> = s
            .get("files")
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                Some((w.next()?, w.next()?))
            })
            .collect();
        let mut all: Vec<Value> = units
            .iter()
            .filter_map(|l| {
                let f: Vec<&str> = l.trim_start_matches(['●', '*', ' ']).split_whitespace().collect();
                (f.len() >= 4 && f[1] != "not-found").then(|| {
                    json!({"name": f[0].trim_end_matches(".service"), "state": f[2], "detail": f[3], "startup": files.get(f[0]), "description": f[4..].join(" ")})
                })
            })
            .collect();
        // Installed but never started since boot.
        let known: std::collections::HashSet<String> = all.iter().filter_map(|v| v["name"].as_str().map(String::from)).collect();
        all.extend(
            files
                .iter()
                .map(|(n, st)| (n.trim_end_matches(".service"), st))
                .filter(|(n, _)| !known.contains(*n) && !n.ends_with('@'))
                .map(|(n, st)| json!({"name": n, "state": "inactive", "startup": st, "description": ""})),
        );
        all.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        return all;
    }
    if let Some(l) = s.get("openrc") {
        return l
            .iter()
            .filter_map(|l| l.split_once('='))
            .map(|(n, st)| json!({"name": n.trim(), "state": if st.trim() == "started" { "active" } else { "inactive" }, "detail": st.trim()}))
            .collect();
    }
    // " [ + ]  cron"
    s.get("sysv")
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let (m, n) = l.split_once(']')?;
            Some(json!({"name": n.trim(), "state": if m.contains('+') { "active" } else if m.contains('-') { "inactive" } else { "unknown" }}))
        })
        .collect()
}

fn updates(out: &str) -> Vec<Value> {
    let mut how = "";
    let mut all = vec![];
    for l in out.lines() {
        if let Some(h) = l.strip_prefix('@') {
            how = match h {
                "apt" => "apt",
                "rpm" => "rpm",
                "pacman" => "pacman",
                "apk" => "apk",
                "opkg" => "opkg",
                "zypper" => "zypper",
                "synology" => "synology",
                _ => how,
            };
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        let v = match how {
            // name/suite version arch [upgradable from: old]
            "apt" if f.len() >= 6 && f[0].contains('/') => {
                json!({"name": f[0].split('/').next(), "available": f[1], "version": f[5].trim_end_matches(']'), "source": f[0].split('/').nth(1)})
            }
            "rpm" if f.len() == 3 && f[0].contains('.') => json!({"name": f[0].rsplit_once('.').map(|x| x.0), "available": f[1], "source": f[2]}),
            "rpm" if l.starts_with("Obsoleting") => break,
            "pacman" if f.len() >= 4 => json!({"name": f[0], "version": f[1], "available": f[3]}),
            "apk" if f.len() == 3 && f[1] == "<" => {
                let Some((n, v)) = apk_name(f[0]) else { continue };
                json!({"name": n, "version": v, "available": f[2]})
            }
            "opkg" if f.len() >= 5 => json!({"name": f[0], "version": f[2], "available": f[4]}),
            "zypper" if l.contains('|') && !l.starts_with("S ") => {
                let c: Vec<&str> = l.split('|').map(str::trim).collect();
                if c.len() < 5 {
                    continue;
                }
                json!({"name": c[2], "version": c[3], "available": c[4]})
            }
            _ => continue,
        };
        all.push(v);
    }
    if how == "synology" {
        // Prints JSON.
        let text: String = out.lines().filter(|l| !l.starts_with('@')).collect();
        if let Ok(Value::Array(a)) = serde_json::from_str(&text) {
            all = a.iter().map(|p| json!({"name": p["name"].as_str().or(p["id"].as_str()), "available": p["version"]})).collect();
        }
    }
    all
}

/// `name-1.2.3-r0` as name and version.
fn apk_name(s: &str) -> Option<(String, String)> {
    let mut p = s.rsplitn(3, '-');
    let (r, v, n) = (p.next()?, p.next()?, p.next()?);
    Some((n.into(), format!("{v}-{r}")))
}

fn packages(out: &str) -> Vec<Value> {
    let mut how = "";
    out.lines()
        .filter_map(|l| {
            if let Some(h) = l.strip_prefix('@') {
                how = match h {
                    "tab" => "\t",
                    "space" => " ",
                    "dash" => " - ",
                    "synology" => ": ",
                    _ => "apk",
                };
                return None;
            }
            let (n, v) = match how {
                // name-1.2.3-r0
                "apk" => apk_name(l)?,
                // Name-1.2.3-0001: description
                ": " => apk_name(l.split(": ").next()?)?,
                s => l.split_once(s).map(|(a, b)| (a.to_string(), b.trim().to_string()))?,
            };
            Some(json!({"name": n, "version": v}))
        })
        .collect()
}

pub async fn facts(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    if let Some(f) = ctx.h.facts.load().as_ref() {
        return Ok(f.clone());
    }
    detect(ctx).await
}
pub async fn detect(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    let out = checked(ctx.n.sh(ctx.h, DETECT, &[], ctx.timeout, ctx.ct).await?, "describe itself")?;
    let kv: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k, v.trim().trim_matches('"'))).collect();
    let g = |k: &str| kv.get(k).copied().filter(|v| !v.is_empty());
    if g("kernel").is_none() {
        return Err(Fail::new("unsupported", "This does not look like a Unix system. Add Windows computers in the Windows Manager."));
    }
    let (os, name) = match g("dsm.productversion") {
        Some(v) => ("synology".to_string(), format!("Synology DSM {v}")),
        None => (g("os.ID").unwrap_or("").to_lowercase(), g("os.PRETTY_NAME").or(g("kernel")).unwrap_or("").to_string()),
    };
    let os = if g("model").is_some_and(|m| m.starts_with("Raspberry Pi")) && os == "debian" { "raspberrypi".into() } else { os };
    let mut can: Vec<&str> = kv.keys().filter_map(|k| k.strip_prefix("has.")).collect();
    can.sort_unstable();
    let f = json!({
        "os_id": os, "os": name, "kernel": format!("{} {}", g("kernel").unwrap_or(""), g("release").unwrap_or("")).trim(), "architecture": g("architecture"),
        "computer": g("hostname"), "account": g("account"), "root": g("uid") == Some("0"), "model": g("model"), "processor": g("processor"), "threads": g("threads").and_then(|t| t.parse::<u32>().ok()),
        "tools": can, "sftp": ctx.n.sftp(ctx.h).await.is_ok(),
    });
    ctx.n.keep_facts(ctx.h, &f).await;
    Ok(f)
}

/// What does not work on this server, in words.
pub fn limits(f: &Value) -> Vec<&'static str> {
    let has = |t: &str| f["tools"].as_array().is_some_and(|a| a.iter().any(|x| x == t));
    let mut out = vec![];
    if f["sftp"] == false {
        out.push("SFTP is off, so files cannot be managed. On Synology it is a separate switch under File Services.");
    }
    if !["systemd", "rc-service", "service"].iter().any(|t| has(t)) {
        out.push("No known service manager was found, so services cannot be managed.");
    }
    if !["apt-get", "dnf", "yum", "zypper", "pacman", "apk", "opkg", "synopkg"].iter().any(|t| has(t)) {
        out.push("No known package manager was found, so packages and updates are not shown.");
    }
    if f["root"] == false && !has("sudo") {
        out.push("The account is not root and there is no sudo, so nothing can be changed that needs administrator rights.");
    }
    out
}

/// Runs a client's command. The caller has already checked permission and approval.
pub async fn command(ctx: &Ctx<'_>, code: &str, dir: &str, sudo: bool, vars: &[(String, String)]) -> Result<Ready, Fail> {
    let sets: String = vars.iter().map(|(k, v)| format!("{k}={}\n", quote(v))).collect();
    let dir = if dir.is_empty() { ctx.h.target.load().config.default_dir.clone() } else { dir.to_string() };
    let full = format!("{sets}{}{code}", files::cd(&dir)?);
    if !sudo {
        let stdin = guarded(&full, "\"${SHELL:-/bin/sh}\"", ctx.timeout).into_bytes();
        return Ok(Ready { command: "/bin/sh -s".into(), gate: None, stdin, hold: true });
    }
    let config = ctx.h.target.load().config.clone();
    // An account that is root already needs no sudo.
    let root = config.full_control && ctx.h.facts.load().as_ref().as_ref().is_some_and(|f| f["root"] == true);
    if config.elevation == Elevation::None && !root {
        return Err(Fail::new("not_allowed", "sudo is not allowed on this server. An administrator can allow it in the server's settings."));
    }
    ctx.n.elevated(ctx.h, &full, ctx.timeout).await
}

pub async fn run(ctx: &Ctx<'_>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let s = |k: &str| text(a, k);
    let config = ctx.h.target.load().config.clone();
    let sh = async |script: &str, vars: &[(&str, &str)]| ctx.n.sh(ctx.h, script, vars, ctx.timeout, ctx.ct).await;
    let root = async |script: &str, vars: &[(&str, &str)]| {
        let r = ctx.n.elevated(ctx.h, &body(script, vars), ctx.timeout).await?;
        ctx.n.go(ctx.h, r, ctx.timeout + Duration::from_secs(10), 1 << 20, ctx.ct).await
    };
    match op {
        "server_info" => {
            let f = detect(ctx).await?;
            Ok(json!({"server": f, "limits": limits(&f)}))
        }
        "system_status" => status(ctx, &["cpu", "memory", "disk", "uptime", "reboot"]).await,
        "cpu_usage" => status(ctx, &["cpu"]).await,
        "memory_usage" => status(ctx, &["memory"]).await,
        "disk_usage" => status(ctx, &["disk"]).await,
        "network_status" => status(ctx, &["network"]).await,
        "list_processes" => {
            let mut all = processes(&checked(sh(PROCESSES, &[]).await?, "list its processes")?);
            super::sort_processes(&mut all, s("sort"));
            Ok(page("processes", all, a, 100))
        }
        "process_action" => {
            let (signal, pid) = (
                match s("action") {
                    "kill" => "KILL",
                    "reload" => "HUP",
                    _ => "TERM",
                },
                a["pid"].to_string(),
            );
            checked(root(SIGNAL, &[("P", &pid), ("N", s("name")), ("S", signal)]).await?, "signal the process")?;
            Ok(json!({"pid": a["pid"], "sent": signal}))
        }
        "list_services" => Ok(page("services", services(&checked(sh(SERVICES, &[]).await?, "list its services")?), a, 100)),
        "service_status" => {
            let name = service_name(s("service"))?;
            let out = checked(sh(SERVICE, &[("S", name)]).await?, "show the service")?;
            let kv: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
            let g = |k: &str| kv.get(k).copied().filter(|v| !v.is_empty() && *v != "[not set]");
            if g("LoadState") == Some("not-found") {
                return Err(Fail::new("not_found", format!("There is no service named {name}.")));
            }
            Ok(
                json!({"name": name, "description": g("Description"), "state": g("ActiveState"), "detail": g("SubState"), "startup": g("UnitFileState"), "since": g("ActiveEnterTimestamp"),
                "pid": g("MainPID").and_then(|p| p.parse::<i64>().ok()).filter(|p| *p > 0), "memory": g("MemoryCurrent").and_then(|m| m.parse::<u64>().ok()), "exit_code": g("ExecMainStatus").and_then(|p| p.parse::<i64>().ok())}),
            )
        }
        "service_action" => {
            let name = service_name(s("service"))?;
            ctx.listed(&config.allowed_services, name.trim_end_matches(".service"), "services")?;
            let action = s("action");
            if action != "start" && CRITICAL_SERVICES.contains(&name.trim_end_matches(".service")) {
                return Err(Fail::new("refused_critical", format!("{name} is needed by the system or by this connection, so the hub does not {action} it.")));
            }
            checked(root(SERVICE_ACTION, &[("S", name), ("A", action)]).await?, &format!("{action} the service"))?;
            Ok(json!({"service": name, "action": action}))
        }
        "get_logs" => {
            let unit = if s("unit").is_empty() { "" } else { service_name(s("unit"))? };
            let level = match s("level") {
                "error" => "err",
                "warning" => "warning",
                "info" => "info",
                _ => "",
            };
            let n = |k: &str| a.get(k).and_then(Value::as_i64).map(|n| n.to_string()).unwrap_or_default();
            let limit = if n("limit").is_empty() { "200".into() } else { n("limit") };
            let out = checked(sh(LOGS, &[("U", unit), ("V", level), ("M", &n("since_minutes")), ("F", s("filter")), ("L", &limit)]).await?, "read the log")?;
            let out = redact(&out);
            Ok(json!({"lines": out.lines().collect::<Vec<_>>()}))
        }
        "check_updates" => {
            let out = checked(sh(UPDATES, &[]).await?, "list updates")?;
            let all = updates(&out);
            Ok(json!({"total": all.len(), "updates": all, "restart_needed": out.starts_with("@reboot")}))
        }
        "list_packages" => Ok(page("packages", packages(&checked(sh(PACKAGES, &[]).await?, "list its packages")?), a, 200)),
        "package_action" => {
            let (action, names) = (s("action"), texts(a, "packages"));
            for p in &names {
                package_name(p)?;
            }
            let needs = matches!(action, "install" | "remove" | "upgrade");
            if needs == names.is_empty() {
                return Err(Fail::invalid(if needs { "packages is missing" } else { "packages does not fit this action" }));
            }
            let list: Vec<String> = names.iter().map(|p| quote(p)).collect();
            let code = format!("{HEAD}A={}\nset -- {}\n{PACKAGE}", quote(action), list.join(" "));
            let timeout = Duration::from_secs(3600);
            let ready = ctx.n.elevated(ctx.h, &code, timeout).await?;
            jobs::short_posix(ctx, ready, timeout, &format!("{action} {}", names.join(" "))).await
        }
        "reboot" | "shutdown" => {
            let m = a.get("delay_minutes").and_then(Value::as_u64).unwrap_or(1).max(1).to_string();
            let (flag, cmd) = if op == "reboot" { ("-r", "reboot") } else { ("-h", "poweroff") };
            checked(root(POWER, &[("F", flag), ("M", &m), ("C", cmd)]).await?, &format!("{op} the server"))?;
            Ok(json!({"in_minutes": m.parse::<u64>().unwrap_or(1)}))
        }
        _ => Err(Fail::invalid("unknown operation")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_cannot_be_left() {
        let evil = "a'; touch /tmp/hub-pwned; echo 'b$(id)`id`\n\"\\";
        let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", quote(evil))).output();
        if let Ok(o) = out {
            assert_eq!(String::from_utf8_lossy(&o.stdout), evil);
        }
        assert!(service_name("nginx.service").is_ok() && service_name("-x").is_err() && service_name("a b").is_err() && service_name("a;b").is_err());
        assert!(package_name("libc6:amd64").is_ok() && package_name("--allow-x").is_err() && package_name("a b").is_err());
    }

    #[test]
    fn reads_what_systems_print() {
        assert_eq!(percent(&[10, 0, 10, 80, 0], &[20, 0, 20, 160, 0]), Some(20.0));
        let m = memory(&["MemTotal:       1000 kB", "MemFree: 100 kB", "MemAvailable:    250 kB", "SwapTotal: 0 kB", "SwapFree: 0 kB"]);
        assert_eq!((m["total"].as_u64(), m["percent"].as_f64()), (Some(1_024_000), Some(75.0)));
        let d = disks(&[
            "Filesystem 1024-blocks Used Available Capacity Mounted on",
            "/dev/sda1 100 50 50 50% /",
            "tmpfs 5 0 5 0% /run",
            "/dev/sda1 100 50 50 50% /same",
            "//nas/x 10 5 5 50% /mnt/my files",
        ]);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1]["mount"], "/mnt/my files");
        assert_eq!((elapsed("1-01:00:01"), elapsed("02:03"), elapsed("x")), (Some(90_001), Some(123), None));
        let p = processes(
            "    1     0  0.5  1200  500 root    systemd   /sbin/init splash\n@plain\n 7 1 1.0 10 01:00 bob /usr/bin/my app\n@busybox\nPID PPID RSS ELAPSED USER COMMAND\n 9 1 2m 3h root httpd httpd -f",
        );
        assert_eq!(p.len(), 3, "{p:?}");
        assert_eq!((p[0]["command"].as_str(), p[1]["name"].as_str(), p[2]["memory"].as_u64()), (Some("/sbin/init splash"), Some("my app"), Some(2 << 20)));
        let u = updates("@apt\nListing...\ncurl/noble-updates 8.5.0-2ubuntu10.6 amd64 [upgradable from: 8.5.0-2ubuntu10.4]\n");
        assert_eq!((u[0]["name"].as_str(), u[0]["version"].as_str()), (Some("curl"), Some("8.5.0-2ubuntu10.4")));
        let u = updates("@reboot\n@apk\nInstalled:   Available:\nbusybox-1.36.1-r2  < 1.36.1-r5\n");
        assert_eq!(
            (u[0]["name"].as_str(), u[0]["version"].as_str(), u[0]["available"].as_str()),
            (Some("busybox"), Some("1.36.1-r2"), Some("1.36.1-r5")),
            "{u:?}"
        );
        let s = services(
            "@systemd\ncron.service loaded active running Regular background jobs\n● bad.service loaded failed failed Bad one\nghost.service not-found inactive dead ghost.service\n@files\ncron.service enabled enabled\nspare.service disabled enabled\nt@.service static -\n",
        );
        assert_eq!(s.iter().map(|v| v["name"].as_str().unwrap()).collect::<Vec<_>>(), ["bad", "cron", "spare"]);
        assert_eq!(s[1]["startup"], "enabled");
        let k = packages("@apk\nmusl-1.2.4-r2\n@tab\nvim\t9.1\n");
        assert_eq!((k[0]["name"].as_str(), k[1]["version"].as_str()), (Some("musl"), Some("9.1")));
        let text = "@net\n eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n lo: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n@addr\n1: lo    inet 127.0.0.1/8 scope host lo\n2: eth0    inet 10.0.0.5/24 brd x\n2: eth0    inet6 fe80::1/64 scope link\n@mac\neth0 02:00:00:00:00:01";
        let i = interfaces(&sections(text));
        assert_eq!(
            i,
            [
                json!({"name": "eth0", "mac": "02:00:00:00:00:01", "addresses": ["10.0.0.5/24", "fe80::1/64"], "received": 1, "receive_errors": 3, "sent": 9, "send_errors": 11})
            ]
        );
    }
}
