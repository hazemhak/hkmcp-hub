//! What an installer asks, answered before it starts: Autoinstall, Preseed, Kickstart and Autounattend.
use super::super::Fail;
use super::images::Family;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write;

/// How the new system is set up. Everything in here was checked, so that it cannot break out of the answer files.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Setup {
    pub hostname: String,
    pub username: String,
    pub ssh_keys: Vec<String>,
    /// Address with its prefix. DHCP when missing.
    pub ip: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub timezone: String,
    pub keyboard: String,
    pub packages: Vec<String>,
    /// From a saved profile, which only administrators write.
    pub script: String,
    pub product_key: String,
    pub edition: i64,
    /// Let the hub manage it afterwards. On Windows this needs the SSH server.
    pub register: bool,
}

impl Setup {
    pub fn check(&self, family: Option<Family>) -> Result<(), Fail> {
        let bad = |m: String| Err(Fail::invalid(m));
        let windows = family == Some(Family::Windows);
        let h = &self.hostname;
        let most = if windows { 15 } else { 63 };
        if h.is_empty()
            || h.len() > most
            || h.starts_with('-')
            || h.ends_with('-')
            || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || h.chars().all(|c| c.is_ascii_digit())
        {
            return bad(format!("The host name needs 1 to {most} letters, digits and hyphens: {h}"));
        }
        let u = &self.username;
        let fine = u.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && u.len() <= 20
            && u.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            && (windows || !u.chars().any(|c| c.is_ascii_uppercase()));
        if !fine || ["root", "daemon", "bin", "sys", "guest", "nobody", "system", "admin", "administrator"].contains(&u.to_lowercase().as_str()) {
            return bad(format!("The account name needs up to 20 small letters, digits, _ and -, and must not be one the system uses itself: {u}"));
        }
        for k in &self.ssh_keys {
            russh::keys::parse_public_key_base64(k.split_whitespace().nth(1).unwrap_or(""))
                .map_err(|_| Fail::invalid("An SSH key is not a public key in the form ssh-ed25519 AAAA..."))?;
            if k.len() > 2000 || k.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '$' | '`' | '<' | '>' | '&')) {
                return bad("An SSH key has characters that do not belong there".into());
            }
        }
        match (&self.ip, &self.gateway) {
            (None, None) => {}
            (Some(ip), g) => {
                let (net, a) = self.address()?;
                let g = match g {
                    Some(g) => g.parse::<std::net::Ipv4Addr>().map_err(|_| Fail::invalid(format!("The gateway is not an address: {g}")))?,
                    None => return bad("A fixed address needs a gateway".into()),
                };
                if !net.contains(&g) || g == a || a == net.network() || a == net.broadcast() {
                    return bad(format!("The gateway {g} does not fit the address {ip}"));
                }
            }
            (None, Some(_)) => return bad("A gateway needs a fixed address".into()),
        }
        if self.dns.iter().any(|d| d.parse::<std::net::IpAddr>().is_err()) {
            return bad("Name servers are written as addresses".into());
        }
        if self.timezone.is_empty()
            || self.timezone.len() > 60
            || self.timezone.contains("..")
            || !self.timezone.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-'))
        {
            return bad("The time zone looks like Europe/Berlin".into());
        }
        if self.keyboard.is_empty() || !self.keyboard.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return bad("The keyboard layout looks like us or de".into());
        }
        let package = |p: &String| {
            p.len() <= 80
                && p.starts_with(|c: char| c.is_ascii_alphanumeric())
                && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
        };
        if let Some(p) = self.packages.iter().find(|p| !package(p)) {
            return bad(format!("This is not the name of a package: {p}"));
        }
        if windows && !self.packages.is_empty() {
            return bad("Packages can only be installed on Linux. Use the Windows Manager afterwards.".into());
        }
        if !self.product_key.is_empty() && !self.product_key.split('-').all(|p| p.len() == 5 && p.chars().all(|c| c.is_ascii_alphanumeric())) {
            return bad("The product key looks like XXXXX-XXXXX-XXXXX-XXXXX-XXXXX".into());
        }
        Ok(())
    }
    fn address(&self) -> Result<(ipnet::Ipv4Net, std::net::Ipv4Addr), Fail> {
        let ip = self.ip.as_deref().unwrap_or("");
        let n: ipnet::Ipv4Net = ip.parse().map_err(|_| Fail::invalid(format!("Write a fixed address with its prefix, such as 192.168.1.25/24: {ip}")))?;
        Ok((n, n.addr()))
    }
    /// The address alone, when it is known before the installation.
    pub fn fixed(&self) -> Option<String> {
        self.address().ok().map(|a| a.1.to_string())
    }
    fn docker(&self) -> bool {
        self.packages.iter().any(|p| p == "docker" || p == "docker-compose")
    }
    /// Names as the system's own repositories know them.
    fn packages_for(&self, family: Family) -> Vec<String> {
        let mut out: Vec<String> = vec!["open-vm-tools".into(), "openssh-server".into(), "curl".into()];
        for p in &self.packages {
            match (p.as_str(), family) {
                ("docker" | "docker-compose", Family::Ubuntu) => out.extend(["docker.io".into(), "docker-compose-v2".into()]),
                ("docker" | "docker-compose", Family::Debian) => out.extend(["docker.io".into(), "docker-compose".into()]),
                // Comes from Docker's own repository, which the last step adds.
                ("docker" | "docker-compose", _) => {}
                (p, _) => out.push(p.into()),
            }
        }
        out.dedup();
        out
    }
    /// The last step inside a new Linux system, as root.
    fn last_step(&self, family: Family) -> String {
        let mut s = String::from("#!/bin/bash\nset -u\n");
        if self.docker() {
            if family == Family::RedHat {
                s.push_str("dnf -y install dnf-plugins-core && dnf config-manager --add-repo https://download.docker.com/linux/rhel/docker-ce.repo && dnf -y install docker-ce docker-ce-cli containerd.io docker-compose-plugin\n");
                // Small discs of version 10 have no iptables, and a kernel module that Docker's network needs is in a package of its own.
                s.push_str(concat!(
                    "if [ \"$(rpm -E %rhel)\" -ge 10 ]; then\n",
                    "  dnf -y install iptables-nft\n",
                    "  k=$(rpm -q --qf '%{VERSION}-%{RELEASE}.%{ARCH}\\n' kernel-core | tail -1)\n",
                    "  dnf -y install \"kernel-modules-extra-$k\" || dnf -y install kernel kernel-modules-extra\n",
                    "  printf 'xt_addrtype\\nbr_netfilter\\n' > /etc/modules-load.d/docker.conf\n",
                    "fi\n"
                ));
            }
            let _ = writeln!(s, "systemctl enable docker\nid {0} > /dev/null 2>&1 && usermod -aG docker {0}", self.username);
        }
        if !self.script.is_empty() {
            let _ = writeln!(
                s,
                "echo {} | base64 -d > /root/hkmcp-setup.sh\nchmod 700 /root/hkmcp-setup.sh\n/bin/bash /root/hkmcp-setup.sh < /dev/null > /var/log/hkmcp-setup.log 2>&1 || echo failed >> /var/log/hkmcp-setup.log",
                B64.encode(&self.script)
            );
        }
        s
    }
}

/// A password as Linux keeps it.
pub fn hashed(password: &str) -> Result<String, Fail> {
    let mut r = [0u8; 16];
    getrandom::fill(&mut r).map_err(Fail::internal)?;
    let salt: String = r.iter().map(|b| b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"[(b & 63) as usize] as char).collect();
    let h = sha_crypt::sha512_crypt(password.as_bytes(), salt.as_bytes(), sha_crypt::Params::new(100_000).map_err(Fail::internal)?);
    Ok(format!("$6$rounds=100000${salt}${}", crypt64(&h)))
}
/// The order and alphabet that `crypt` has for SHA-512.
fn crypt64(h: &[u8; 64]) -> String {
    const A: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut out = String::with_capacity(86);
    let mut put = |v: u32, n: usize| (0..n).for_each(|i| out.push(A[(v >> (6 * i) & 63) as usize] as char));
    let (mut a, mut b, mut c) = (0, 21, 42);
    for _ in 0..21 {
        put(u32::from(h[a]) << 16 | u32::from(h[b]) << 8 | u32::from(h[c]), 4);
        (a, b, c) = (b + 1, c + 1, a + 1);
    }
    put(u32::from(h[63]), 2);
    out
}

fn network(s: &Setup) -> Value {
    let mut lan = json!({"match": {"name": "e*"}, "dhcp4": s.ip.is_none()});
    if let Some(ip) = &s.ip {
        lan["addresses"] = json!([ip]);
        lan["routes"] = json!([{"to": "default", "via": s.gateway}]);
    }
    if !s.dns.is_empty() {
        lan["nameservers"] = json!({"addresses": s.dns});
    }
    json!({"version": 2, "ethernets": {"lan": lan}})
}

/// Files for the disc that Ubuntu's installer reads. JSON is also YAML, and needs no quoting of its own.
pub fn autoinstall(s: &Setup, hash: &str) -> Vec<(&'static str, Vec<u8>)> {
    let step = B64.encode(s.last_step(Family::Ubuntu));
    let mut user = json!({"autoinstall": {
        "version": 1,
        "locale": "en_US.UTF-8",
        "keyboard": {"layout": s.keyboard},
        "timezone": s.timezone,
        "identity": {"hostname": s.hostname, "username": s.username, "password": hash},
        "ssh": {"install-server": true, "allow-pw": true, "authorized-keys": s.ssh_keys},
        "network": network(s),
        "storage": {"layout": {"name": "lvm", "sizing-policy": "all"}},
        "packages": s.packages_for(Family::Ubuntu),
        "late-commands": [
            format!("echo {step} | base64 -d > /target/root/hkmcp-last.sh"),
            "curtin in-target --target=/target -- bash /root/hkmcp-last.sh",
            "rm -f /target/root/hkmcp-last.sh",
        ],
        // Off means finished. The hub waits for that.
        "shutdown": "poweroff",
    }});
    if s.docker() {
        // Ubuntu Server makes the account only when the new system starts for the first time.
        user["autoinstall"]["user-data"] = json!({"runcmd": [["usermod", "-aG", "docker", s.username]]});
    }
    vec![("user-data", format!("#cloud-config\n{user:#}\n").into_bytes()), ("meta-data", format!("instance-id: {}\n", s.hostname).into_bytes())]
}

/// For prepared cloud images, which set themselves up at their first start.
pub fn cloud(s: &Setup, hash: &str, instance: &str) -> Vec<(&'static str, Vec<u8>)> {
    let user = json!({
        "hostname": s.hostname, "timezone": s.timezone, "keyboard": {"layout": s.keyboard}, "ssh_pwauth": true,
        "users": [{"name": s.username, "groups": "sudo,wheel,adm", "shell": "/bin/bash", "lock_passwd": false, "passwd": hash, "sudo": "ALL=(ALL) ALL", "ssh_authorized_keys": s.ssh_keys}],
        "package_update": true,
        "packages": s.packages_for(Family::Ubuntu).iter().filter(|p| *p != "openssh-server").collect::<Vec<_>>(),
        "write_files": [{"path": "/root/hkmcp-last.sh", "permissions": "0700", "encoding": "b64", "content": B64.encode(s.last_step(Family::Ubuntu))}],
        "runcmd": [["bash", "/root/hkmcp-last.sh"], ["rm", "-f", "/root/hkmcp-last.sh"]],
    });
    vec![
        ("user-data", format!("#cloud-config\n{user:#}\n").into_bytes()),
        ("meta-data", json!({"instance-id": instance, "local-hostname": s.hostname}).to_string().into_bytes()),
        ("network-config", network(s).to_string().into_bytes()),
    ]
}

pub fn preseed(s: &Setup, hash: &str) -> Vec<u8> {
    let mut o = String::new();
    let mut d = |k: &str, t: &str, v: &str| {
        let _ = writeln!(o, "d-i {k} {t} {v}");
    };
    d("debian-installer/locale", "string", "en_US.UTF-8");
    d("keyboard-configuration/xkb-keymap", "select", &s.keyboard);
    d("netcfg/choose_interface", "select", "auto");
    if let Ok((net, a)) = s.address() {
        d("netcfg/disable_autoconfig", "boolean", "true");
        d("netcfg/get_ipaddress", "string", &a.to_string());
        d("netcfg/get_netmask", "string", &net.netmask().to_string());
        d("netcfg/get_gateway", "string", s.gateway.as_deref().unwrap_or(""));
        d("netcfg/get_nameservers", "string", &if s.dns.is_empty() { s.gateway.clone().unwrap_or_default() } else { s.dns.join(" ") });
        d("netcfg/confirm_static", "boolean", "true");
    }
    d("netcfg/get_hostname", "string", &s.hostname);
    d("netcfg/get_domain", "string", "");
    d("netcfg/hostname", "string", &s.hostname);
    d("hw-detect/load_firmware", "boolean", "false");
    d("mirror/country", "string", "manual");
    d("mirror/http/hostname", "string", "deb.debian.org");
    d("mirror/http/directory", "string", "/debian");
    d("mirror/http/proxy", "string", "");
    d("passwd/root-login", "boolean", "false");
    d("passwd/user-fullname", "string", &s.username);
    d("passwd/username", "string", &s.username);
    d("passwd/user-password-crypted", "password", hash);
    d("clock-setup/utc", "boolean", "true");
    d("time/zone", "string", &s.timezone);
    d("clock-setup/ntp", "boolean", "true");
    d("partman-auto/method", "string", "lvm");
    d("partman-auto-lvm/guided_size", "string", "max");
    d("partman-auto/choose_recipe", "select", "atomic");
    d("partman-lvm/device_remove_lvm", "boolean", "true");
    d("partman-lvm/confirm", "boolean", "true");
    d("partman-lvm/confirm_nooverwrite", "boolean", "true");
    d("partman-partitioning/confirm_write_new_label", "boolean", "true");
    d("partman/choose_partition", "select", "finish");
    d("partman/confirm", "boolean", "true");
    d("partman/confirm_nooverwrite", "boolean", "true");
    d("partman-efi/non_efi_system", "boolean", "true");
    d("apt-setup/cdrom/set-first", "boolean", "false");
    d("apt-setup/cdrom/set-next", "boolean", "false");
    d("apt-setup/cdrom/set-failed", "boolean", "false");
    d("pkgsel/include", "string", &[s.packages_for(Family::Debian).join(" "), "sudo".into()].join(" "));
    d("pkgsel/upgrade", "select", "safe-upgrade");
    d("grub-installer/only_debian", "boolean", "true");
    d("grub-installer/with_other_os", "boolean", "true");
    d("grub-installer/bootdev", "string", "default");
    d("finish-install/reboot_in_progress", "note", "");
    d("cdrom-detect/eject", "boolean", "true");
    d("debian-installer/exit/poweroff", "boolean", "true");
    o.push_str("tasksel tasksel/first multiselect standard, ssh-server\npopularity-contest popularity-contest/participate boolean false\n");
    let mut last = s.last_step(Family::Debian);
    if !s.ssh_keys.is_empty() {
        let _ = writeln!(
            last,
            "install -d -m 700 -o {0} -g {0} /home/{0}/.ssh\necho {1} | base64 -d > /home/{0}/.ssh/authorized_keys\nchown {0}:{0} /home/{0}/.ssh/authorized_keys\nchmod 600 /home/{0}/.ssh/authorized_keys",
            s.username,
            B64.encode(s.ssh_keys.join("\n") + "\n")
        );
    }
    // in-target talks with the installer through its own input, so nothing else may be sent there.
    let _ = writeln!(
        o,
        "d-i preseed/late_command string in-target sh -c 'echo {} | base64 -d > /root/hkmcp-last.sh'; in-target bash /root/hkmcp-last.sh; in-target rm -f /root/hkmcp-last.sh",
        B64.encode(last)
    );
    o.into_bytes()
}

pub fn kickstart(s: &Setup, hash: &str) -> Vec<u8> {
    // The installer of version 10 sometimes waits forever while it looks for its own disc, because it prepares the hard disk at the same moment.
    // Its start has already found that disc, so it is told where.
    let mut o = String::from(concat!(
        "text\n%include /tmp/hkmcp-source.ks\n",
        "%pre\nrepo=/run/install/repo\n",
        "if grep -Eq '^version *= *[1-9][0-9]' $repo/.treeinfo 2> /dev/null; then echo \"url --url=file://$repo\"; else echo cdrom; fi > /tmp/hkmcp-source.ks\n",
        "%end\n"
    ));
    let net = match s.address() {
        Ok((net, a)) => format!(
            "--bootproto=static --ip={a} --netmask={} --gateway={}{}",
            net.netmask(),
            s.gateway.as_deref().unwrap_or(""),
            if s.dns.is_empty() { String::new() } else { format!(" --nameserver={}", s.dns.join(",")) }
        ),
        Err(_) => "--bootproto=dhcp".into(),
    };
    let _ = write!(
        o,
        "lang en_US.UTF-8\nkeyboard --xlayouts='{}'\ntimezone {} --utc\nnetwork {net} --device=link --activate --onboot=yes --hostname={}\nrootpw --lock\nuser --name={} --groups=wheel --iscrypted --password={hash}\n",
        s.keyboard, s.timezone, s.hostname, s.username
    );
    for k in &s.ssh_keys {
        let _ = writeln!(o, "sshkey --username={} \"{k}\"", s.username);
    }
    o.push_str("firewall --enabled --ssh\nselinux --enforcing\nservices --enabled=sshd\nignoredisk --only-use=sda\nclearpart --all --initlabel --drives=sda\nautopart --type=lvm --nohome\nfirstboot --disable\neula --agreed\npoweroff\n\n%packages --ignoremissing\n@^minimal-environment\n");
    // What the disc has. The small discs have no open-vm-tools, so the last step gets it over the network, with the rest.
    o.push_str("open-vm-tools\nopenssh-server\n%end\n\n%post --nochroot\n[ -s /mnt/sysimage/etc/resolv.conf ] || cp /etc/resolv.conf /mnt/sysimage/etc/resolv.conf\n%end\n\n%post --log=/root/hkmcp-post.log\n");
    let more: Vec<String> = s.packages_for(Family::RedHat).into_iter().filter(|p| p != "openssh-server").collect();
    let _ = writeln!(
        o,
        "for p in {}; do dnf -y install $p; done\nsystemctl enable vmtoolsd\necho {} | base64 -d > /root/hkmcp-last.sh\nbash /root/hkmcp-last.sh\nrm -f /root/hkmcp-last.sh\n%end",
        more.join(" "),
        B64.encode(s.last_step(Family::RedHat))
    );
    o.into_bytes()
}

/// Windows time zones have names of their own. These are the usual ones; anything else starts in UTC.
fn windows_zone(z: &str) -> &'static str {
    match z {
        "Europe/London" | "Europe/Dublin" | "Europe/Lisbon" => "GMT Standard Time",
        "Europe/Berlin" | "Europe/Amsterdam" | "Europe/Vienna" | "Europe/Zurich" | "Europe/Rome" | "Europe/Stockholm" | "Europe/Oslo" => {
            "W. Europe Standard Time"
        }
        "Europe/Paris" | "Europe/Madrid" | "Europe/Brussels" | "Europe/Copenhagen" => "Romance Standard Time",
        "Europe/Warsaw" | "Europe/Prague" | "Europe/Budapest" => "Central European Standard Time",
        "Europe/Istanbul" => "Turkey Standard Time",
        "Europe/Athens" | "Europe/Bucharest" => "GTB Standard Time",
        "Europe/Kyiv" | "Europe/Kiev" | "Europe/Helsinki" => "FLE Standard Time",
        "Europe/Moscow" => "Russian Standard Time",
        "Africa/Cairo" => "Egypt Standard Time",
        "Asia/Riyadh" | "Asia/Kuwait" | "Asia/Qatar" => "Arab Standard Time",
        "Asia/Dubai" => "Arabian Standard Time",
        "Asia/Amman" => "Jordan Standard Time",
        "Asia/Beirut" => "Middle East Standard Time",
        "Asia/Kolkata" => "India Standard Time",
        "Asia/Shanghai" => "China Standard Time",
        "Asia/Singapore" => "Singapore Standard Time",
        "Asia/Tokyo" => "Tokyo Standard Time",
        "Australia/Sydney" => "AUS Eastern Standard Time",
        "America/New_York" | "America/Toronto" => "Eastern Standard Time",
        "America/Chicago" => "Central Standard Time",
        "America/Denver" => "Mountain Standard Time",
        "America/Los_Angeles" => "Pacific Standard Time",
        "America/Sao_Paulo" => "E. South America Standard Time",
        _ => "UTC",
    }
}
fn windows_keyboard(k: &str) -> &'static str {
    match k {
        "de" => "0407:00000407",
        "fr" => "040c:0000040c",
        "gb" | "uk" => "0809:00000809",
        "es" => "0c0a:0000040a",
        "it" => "0410:00000410",
        "ara" | "ar" => "0401:00000401",
        _ => "0409:00000409",
    }
}

pub fn autounattend(s: &Setup, password: &str) -> Vec<(&'static str, Vec<u8>)> {
    let x = |t: &str| quick_xml::escape::escape(t).into_owned();
    // Setup reads passwords in this form, which only keeps them from being seen in passing. The disc is deleted afterwards.
    let hidden = |t: &str| B64.encode(format!("{password}{t}").encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    let comp = |name: &str| {
        format!(
            "<component name=\"{name}\" processorArchitecture=\"amd64\" publicKeyToken=\"31bf3856ad364e35\" language=\"neutral\" versionScope=\"nonSxS\" xmlns:wcm=\"http://schemas.microsoft.com/WMIConfig/2002/State\">"
        )
    };
    let (kb, user) = (windows_keyboard(&s.keyboard), x(&s.username));
    let intl = |name: &str, more: &str| {
        format!(
            "{}{more}<InputLocale>{kb}</InputLocale><SystemLocale>en-US</SystemLocale><UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale></component>",
            comp(name)
        )
    };
    let key = if s.product_key.is_empty() {
        "<ProductKey><WillShowUI>OnError</WillShowUI></ProductKey>".into()
    } else {
        format!("<ProductKey><Key>{}</Key><WillShowUI>OnError</WillShowUI></ProductKey>", s.product_key)
    };
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<unattend xmlns=\"urn:schemas-microsoft-com:unattend\">\n<settings pass=\"windowsPE\">{}{}\
<DiskConfiguration><Disk wcm:action=\"add\"><DiskID>0</DiskID><WillWipeDisk>true</WillWipeDisk><CreatePartitions>\
<CreatePartition wcm:action=\"add\"><Order>1</Order><Type>Primary</Type><Size>500</Size></CreatePartition>\
<CreatePartition wcm:action=\"add\"><Order>2</Order><Type>Primary</Type><Extend>true</Extend></CreatePartition></CreatePartitions>\
<ModifyPartitions><ModifyPartition wcm:action=\"add\"><Order>1</Order><PartitionID>1</PartitionID><Format>NTFS</Format><Label>System</Label><Active>true</Active></ModifyPartition>\
<ModifyPartition wcm:action=\"add\"><Order>2</Order><PartitionID>2</PartitionID><Format>NTFS</Format><Label>Windows</Label><Letter>C</Letter></ModifyPartition></ModifyPartitions></Disk></DiskConfiguration>\
<ImageInstall><OSImage><InstallFrom><MetaData wcm:action=\"add\"><Key>/IMAGE/INDEX</Key><Value>{}</Value></MetaData></InstallFrom><InstallTo><DiskID>0</DiskID><PartitionID>2</PartitionID></InstallTo></OSImage></ImageInstall>\
<UserData>{key}<AcceptEula>true</AcceptEula></UserData></component></settings>\n\
<settings pass=\"specialize\">{}<ComputerName>{}</ComputerName><TimeZone>{}</TimeZone></component></settings>\n\
<settings pass=\"oobeSystem\">{}{}<OOBE><HideEULAPage>true</HideEULAPage><HideOnlineAccountScreens>true</HideOnlineAccountScreens><HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE><ProtectYourPC>3</ProtectYourPC></OOBE>\
<UserAccounts><AdministratorPassword><Value>{}</Value><PlainText>false</PlainText></AdministratorPassword><LocalAccounts><LocalAccount wcm:action=\"add\"><Name>{user}</Name><Group>Administrators</Group><Password><Value>{}</Value><PlainText>false</PlainText></Password></LocalAccount></LocalAccounts></UserAccounts>\
<AutoLogon><Enabled>true</Enabled><LogonCount>1</LogonCount><Username>{user}</Username><Password><Value>{}</Value><PlainText>false</PlainText></Password></AutoLogon>\
<FirstLogonCommands><SynchronousCommand wcm:action=\"add\"><Order>1</Order><CommandLine>powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \"Get-Volume | Where-Object FileSystemLabel -eq 'OEMSETUP' | ForEach-Object {{ &amp; ($_.DriveLetter + ':\\setup.ps1') }}\"</CommandLine><RequiresUserInput>false</RequiresUserInput></SynchronousCommand></FirstLogonCommands></component></settings>\n</unattend>\n",
        intl("Microsoft-Windows-International-Core-WinPE", "<SetupUILanguage><UILanguage>en-US</UILanguage></SetupUILanguage>"),
        comp("Microsoft-Windows-Setup"),
        s.edition.max(1),
        comp("Microsoft-Windows-Shell-Setup"),
        x(&s.hostname),
        windows_zone(&s.timezone),
        intl("Microsoft-Windows-International-Core", ""),
        comp("Microsoft-Windows-Shell-Setup"),
        hidden("AdministratorPassword"),
        hidden("Password"),
        hidden("Password"),
    );
    let q = |t: &str| t.replace('\'', "''");
    let mut ps = String::from("$ErrorActionPreference = 'Continue'\nStart-Transcript -Path C:\\Windows\\Temp\\hkmcp-setup.log\n");
    if let Ok((net, a)) = s.address() {
        let _ = writeln!(
            ps,
            "$nic = Get-NetAdapter -Physical | Sort-Object ifIndex | Select-Object -First 1\nSet-NetIPInterface -InterfaceIndex $nic.ifIndex -Dhcp Disabled\nNew-NetIPAddress -InterfaceIndex $nic.ifIndex -IPAddress {a} -PrefixLength {} -DefaultGateway {}",
            net.prefix_len(),
            s.gateway.as_deref().unwrap_or("")
        );
        let dns = if s.dns.is_empty() { s.gateway.iter().cloned().collect() } else { s.dns.clone() };
        let _ = writeln!(
            ps,
            "Set-DnsClientServerAddress -InterfaceIndex $nic.ifIndex -ServerAddresses {}\nStart-Sleep 10",
            dns.iter().map(|d| format!("'{d}'")).collect::<Vec<_>>().join(",")
        );
    }
    ps.push_str("Get-Volume | Where-Object DriveLetter | ForEach-Object { $t = $_.DriveLetter + ':\\setup64.exe'; if ((Test-Path $t) -and (Test-Path ($_.DriveLetter + ':\\manifest.txt'))) { Start-Process $t -ArgumentList '/S /v\"/qn REBOOT=R\"' -Wait } }\n");
    if s.register {
        ps.push_str("Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0\nSet-Service sshd -StartupType Automatic\nStart-Service sshd\nif (-not (Get-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -ErrorAction SilentlyContinue)) { New-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -DisplayName 'OpenSSH Server' -Direction Inbound -Protocol TCP -LocalPort 22 -Action Allow }\n");
        if !s.ssh_keys.is_empty() {
            let _ = writeln!(
                ps,
                "$keys = 'C:\\ProgramData\\ssh\\administrators_authorized_keys'\nSet-Content $keys @({}) -Encoding ascii\nicacls $keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F'",
                s.ssh_keys.iter().map(|k| format!("'{}'", q(k))).collect::<Vec<_>>().join(",")
            );
        }
    }
    if !s.script.is_empty() {
        let _ = writeln!(
            ps,
            "[IO.File]::WriteAllBytes('C:\\Windows\\Temp\\hkmcp-profile.ps1', [Convert]::FromBase64String('{}'))\n& C:\\Windows\\Temp\\hkmcp-profile.ps1\nRemove-Item C:\\Windows\\Temp\\hkmcp-profile.ps1",
            B64.encode([b"\xef\xbb\xbf", s.script.as_bytes()].concat())
        );
    }
    // Setup leaves a copy of the answers behind. Off means finished.
    ps.push_str("Remove-Item C:\\Windows\\Panther\\unattend.xml, C:\\Windows\\Panther\\Unattend\\unattend.xml, C:\\Windows\\System32\\Sysprep\\unattend.xml -ErrorAction SilentlyContinue\nStop-Transcript\nshutdown.exe /s /t 5 /f\n");
    vec![("Autounattend.xml", xml.into_bytes()), ("setup.ps1", ps.replace('\n', "\r\n").into_bytes())]
}

/// The label and the files of the second disc. Debian has none; its answers go into the image.
pub fn disc(family: Family, s: &Setup, hash: &str, password: &str) -> (&'static str, Vec<(&'static str, Vec<u8>)>) {
    match family {
        Family::Ubuntu => ("CIDATA", autoinstall(s, hash)),
        Family::RedHat => ("OEMDRV", vec![("ks.cfg", kickstart(s, hash))]),
        Family::Windows => ("OEMSETUP", autounattend(s, password)),
        Family::Debian => ("", vec![]),
    }
}

/// Writes what the hub would give to a new machine into a folder: for tests/installations.sh, which installs for real.
#[cfg(feature = "test-tools")]
pub async fn media(system: &str, image: Option<&std::path::Path>, to: &std::path::Path, setup: Value, password: &str) -> Result<String, Fail> {
    use super::images;
    let sys = images::system(system).ok_or_else(|| Fail::invalid("the hub does not know this system"))?;
    let Some(image) = image else {
        let c = reqwest::Client::new();
        let (url, _, sum) = images::official(&c, sys).await?;
        return Ok(format!("{url} {sum}"));
    };
    let s: Setup = serde_json::from_value(setup).map_err(Fail::internal)?;
    s.check(Some(sys.family))?;
    let hash = hashed(password)?;
    let preseed = (sys.family == Family::Debian).then(|| preseed(&s, &hash));
    let patches = images::start_alone(image, sys.family, preseed.as_deref())?;
    let n = patches.len();
    let mut f = std::fs::OpenOptions::new().write(true).open(image).map_err(Fail::internal)?;
    for (at, data) in patches {
        use std::io::{Seek, SeekFrom, Write as _};
        f.seek(SeekFrom::Start(at)).and_then(|_| f.write_all(&data)).map_err(Fail::internal)?;
    }
    let (label, files) = disc(sys.family, &s, &hash, password);
    if !files.is_empty() {
        let f: Vec<(&str, &[u8])> = files.iter().map(|f| (f.0, f.1.as_slice())).collect();
        std::fs::write(to.join("answers.iso"), super::iso::write(label, &f)).map_err(Fail::internal)?;
    }
    Ok(format!("{n} places changed in the image"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        Setup {
            hostname: "hermes-02".into(),
            username: "hazem".into(),
            ssh_keys: vec!["ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEZYLNCLQ3n1hMvM2F8wxPMBUxsXEwVFWsOXXO1EOrzq me@home".into()],
            ip: Some("192.168.1.25/24".into()),
            gateway: Some("192.168.1.1".into()),
            dns: vec!["1.1.1.1".into()],
            timezone: "Europe/Berlin".into(),
            keyboard: "us".into(),
            packages: vec!["docker".into(), "htop".into()],
            script: "echo 'hi'".into(),
            edition: 2,
            ..Default::default()
        }
    }

    #[test]
    fn nothing_breaks_out_of_the_answers() {
        setup().check(Some(Family::Ubuntu)).unwrap();
        let bad = |f: &dyn Fn(&mut Setup)| {
            let mut s = setup();
            f(&mut s);
            assert!(s.check(Some(Family::Ubuntu)).is_err(), "{s:?}");
        };
        for h in ["", "a b", "a\nb", "-a", "123", "a;b", &"x".repeat(64)] {
            bad(&|s| s.hostname = h.into());
        }
        for u in ["root", "", "a b", "Hazem", "x;y", "9a", "administrator"] {
            bad(&|s| s.username = u.into());
        }
        for p in ["a b", "-y", "x;reboot", "$(id)", ""] {
            bad(&|s| s.packages = vec![p.into()]);
        }
        for (ip, g) in [
            ("192.168.1.25", Some("192.168.1.1")),
            ("192.168.1.25/24", None),
            ("192.168.1.25/24", Some("10.0.0.1")),
            ("192.168.1.0/24", Some("192.168.1.1")),
            ("192.168.1.1/24", Some("192.168.1.1")),
        ] {
            bad(&|s| (s.ip, s.gateway) = (Some(ip.into()), g.map(Into::into)));
        }
        bad(&|s| s.ssh_keys = vec!["ssh-ed25519 nonsense".into()]);
        bad(&|s| s.ssh_keys[0].push_str("\nroot"));
        bad(&|s| s.dns = vec!["x".into()]);
        bad(&|s| s.timezone = "../etc".into());
        bad(&|s| s.keyboard = "us' ".into());
        assert!(Setup { packages: vec![], hostname: "x".repeat(16), ..setup() }.check(Some(Family::Windows)).is_err());
    }

    #[test]
    fn answers_say_what_was_asked() {
        let s = setup();
        let f = autoinstall(&s, "$6$hash");
        let t = String::from_utf8(f[0].1.clone()).unwrap();
        let v: Value = serde_yaml_ng::from_str(&t).unwrap();
        let a = &v["autoinstall"];
        assert!(t.starts_with("#cloud-config\n"));
        assert_eq!(
            (a["identity"]["hostname"].as_str(), a["network"]["ethernets"]["lan"]["addresses"][0].as_str(), a["shutdown"].as_str()),
            (Some("hermes-02"), Some("192.168.1.25/24"), Some("poweroff"))
        );
        assert!(a["packages"].as_array().unwrap().contains(&json!("docker-compose-v2")));
        assert_eq!(a["user-data"]["runcmd"], json!([["usermod", "-aG", "docker", "hazem"]]));
        let p = String::from_utf8(preseed(&s, "$6$hash")).unwrap();
        assert!(
            p.contains("d-i netcfg/get_netmask string 255.255.255.0\n") && p.contains("docker.io") && p.contains("user-password-crypted password $6$hash\n")
        );
        let k = String::from_utf8(kickstart(&s, "$6$hash")).unwrap();
        assert!(k.contains("--ip=192.168.1.25 --netmask=255.255.255.0 --gateway=192.168.1.1 --nameserver=1.1.1.1") && k.contains("\npoweroff\n"));
        // The installer's own input has to stay free, and a missing package may not stop it with a question.
        assert!(p.contains("late_command string in-target sh -c 'echo ") && !p.contains("| in-target"));
        assert!(k.contains("%packages --ignoremissing\n") && k.contains("for p in open-vm-tools curl htop;"));
        let w = autounattend(&Setup { register: true, packages: vec![], ..s }, "p<w>\"");
        let x = super::super::xml::parse(&w[0].1).unwrap();
        assert_eq!(x.all("settings").count(), 3);
        let text = String::from_utf8(w[0].1.clone()).unwrap();
        assert!(!text.contains("p<w>") && text.contains("<Value>2</Value>") && text.contains("W. Europe Standard Time"));
        assert!(String::from_utf8(w[1].1.clone()).unwrap().contains("OpenSSH.Server"));
    }

    #[test]
    fn password_hashes_are_the_ones_linux_knows() {
        // From the specification of SHA-crypt.
        let h = sha_crypt::sha512_crypt(b"Hello world!", b"saltstringsaltst", sha_crypt::Params::new(10_000).unwrap());
        assert_eq!(crypt64(&h), "OW1/O6BYHV6BcXZu8QVeXbDWra3Oeqh0sbHbbMCVNSnCM/UrjmM0Dp8vOuZeHBy/YTBmSK6H9qs/y3RnOaw5v.");
        assert!(hashed("x").unwrap().starts_with("$6$rounds=100000$"));
    }
}
