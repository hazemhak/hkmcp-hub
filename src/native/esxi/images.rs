//! The hub's library of installation images: official ones that it downloads and checks, and ones people add.
use super::super::{
    Caller, Fail, Native,
    tasks::{Plan, Progress},
    transfer::{Source, of_response},
};
use super::iso::{self, Image};
use crate::{net::ssrf, settings::now_ms};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Ubuntu,
    Debian,
    RedHat,
    Windows,
}

/// A system the hub knows how to install.
pub struct System {
    pub id: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// VMware's names for it, best first. The host says which of them it knows.
    pub guests: &'static [&'static str],
    /// Folder with the official image and the list of checksums in it.
    source: Option<(&'static str, &'static str, &'static str)>,
    /// What the image's own label says.
    label: &'static [&'static str],
    pub min_memory_mb: i64,
    pub min_disk_gb: i64,
}
const LINUX: &[&str] = &["other6xLinux64Guest", "other5xLinux64Guest", "other4xLinux64Guest", "other3xLinux64Guest", "otherLinux64Guest"];

#[rustfmt::skip]
pub const SYSTEMS: &[System] = &[
    System { id: "ubuntu-26.04", name: "Ubuntu Server 26.04 LTS", family: Family::Ubuntu, guests: &["ubuntu64Guest"], source: Some(("https://releases.ubuntu.com/26.04/", "SHA256SUMS", r"^ubuntu-26\.04[0-9.]*-live-server-amd64\.iso$")), label: &["Ubuntu-Server 26.04"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "ubuntu-24.04", name: "Ubuntu Server 24.04 LTS", family: Family::Ubuntu, guests: &["ubuntu64Guest"], source: Some(("https://releases.ubuntu.com/24.04/", "SHA256SUMS", r"^ubuntu-24\.04[0-9.]*-live-server-amd64\.iso$")), label: &["Ubuntu-Server 24.04"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "ubuntu-22.04", name: "Ubuntu Server 22.04 LTS", family: Family::Ubuntu, guests: &["ubuntu64Guest"], source: Some(("https://releases.ubuntu.com/22.04/", "SHA256SUMS", r"^ubuntu-22\.04[0-9.]*-live-server-amd64\.iso$")), label: &["Ubuntu-Server 22.04"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "ubuntu-desktop-24.04", name: "Ubuntu Desktop 24.04 LTS", family: Family::Ubuntu, guests: &["ubuntu64Guest"], source: Some(("https://releases.ubuntu.com/24.04/", "SHA256SUMS", r"^ubuntu-24\.04[0-9.]*-desktop-amd64\.iso$")), label: &["Ubuntu 24.04"], min_memory_mb: 4096, min_disk_gb: 25 },
    System { id: "debian-13", name: "Debian 13", family: Family::Debian, guests: &["debian13_64Guest", "debian12_64Guest", "debian11_64Guest", "debian10_64Guest"], source: Some(("https://cdimage.debian.org/debian-cd/current/amd64/iso-cd/", "SHA256SUMS", r"^debian-13[0-9.]*-amd64-netinst\.iso$")), label: &["Debian 13"], min_memory_mb: 1024, min_disk_gb: 8 },
    System { id: "debian-12", name: "Debian 12", family: Family::Debian, guests: &["debian12_64Guest", "debian11_64Guest", "debian10_64Guest"], source: Some(("https://cdimage.debian.org/cdimage/archive/latest-oldstable/amd64/iso-cd/", "SHA256SUMS", r"^debian-12[0-9.]*-amd64-netinst\.iso$")), label: &["Debian 12"], min_memory_mb: 1024, min_disk_gb: 8 },
    System { id: "rocky-10", name: "Rocky Linux 10", family: Family::RedHat, guests: &["rockylinux_64Guest", "rhel10_64Guest", "rhel9_64Guest"], source: Some(("https://download.rockylinux.org/pub/rocky/10/isos/x86_64/", "CHECKSUM", r"^Rocky-10\.[0-9]+-x86_64-minimal\.iso$")), label: &["Rocky-10"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "rocky-9", name: "Rocky Linux 9", family: Family::RedHat, guests: &["rockylinux_64Guest", "rhel9_64Guest", "centos9_64Guest", "rhel8_64Guest"], source: Some(("https://download.rockylinux.org/pub/rocky/9/isos/x86_64/", "CHECKSUM", r"^Rocky-9\.[0-9]+-x86_64-minimal\.iso$")), label: &["Rocky-9"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "rocky-8", name: "Rocky Linux 8", family: Family::RedHat, guests: &["rockylinux_64Guest", "rhel8_64Guest", "centos8_64Guest"], source: Some(("https://download.rockylinux.org/pub/rocky/8/isos/x86_64/", "CHECKSUM", r"^Rocky-8\.[0-9]+-x86_64-minimal\.iso$")), label: &["Rocky-8"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "almalinux-10", name: "AlmaLinux 10", family: Family::RedHat, guests: &["almalinux_64Guest", "rhel10_64Guest", "rhel9_64Guest"], source: Some(("https://repo.almalinux.org/almalinux/10/isos/x86_64/", "CHECKSUM", r"^AlmaLinux-10\.[0-9]+-x86_64-minimal\.iso$")), label: &["AlmaLinux-10"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "almalinux-9", name: "AlmaLinux 9", family: Family::RedHat, guests: &["almalinux_64Guest", "rhel9_64Guest", "centos9_64Guest", "rhel8_64Guest"], source: Some(("https://repo.almalinux.org/almalinux/9/isos/x86_64/", "CHECKSUM", r"^AlmaLinux-9\.[0-9]+-x86_64-minimal\.iso$")), label: &["AlmaLinux-9"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "almalinux-8", name: "AlmaLinux 8", family: Family::RedHat, guests: &["almalinux_64Guest", "rhel8_64Guest", "centos8_64Guest"], source: Some(("https://repo.almalinux.org/almalinux/8/isos/x86_64/", "CHECKSUM", r"^AlmaLinux-8\.[0-9]+-x86_64-minimal\.iso$")), label: &["AlmaLinux-8"], min_memory_mb: 2048, min_disk_gb: 10 },
    System { id: "windows-server-2025", name: "Windows Server 2025", family: Family::Windows, guests: &["windows2022srvNext_64Guest", "windows2019srvNext_64Guest", "windows2019srv_64Guest", "windows9Server64Guest"], source: None, label: &[], min_memory_mb: 2048, min_disk_gb: 40 },
    System { id: "windows-server-2022", name: "Windows Server 2022", family: Family::Windows, guests: &["windows2019srvNext_64Guest", "windows2019srv_64Guest", "windows9Server64Guest"], source: None, label: &[], min_memory_mb: 2048, min_disk_gb: 40 },
    System { id: "windows-server-2019", name: "Windows Server 2019", family: Family::Windows, guests: &["windows2019srv_64Guest", "windows9Server64Guest"], source: None, label: &[], min_memory_mb: 2048, min_disk_gb: 40 },
    System { id: "windows-server-2016", name: "Windows Server 2016", family: Family::Windows, guests: &["windows9Server64Guest"], source: None, label: &[], min_memory_mb: 2048, min_disk_gb: 40 },
    System { id: "windows-10", name: "Windows 10", family: Family::Windows, guests: &["windows9_64Guest"], source: None, label: &[], min_memory_mb: 4096, min_disk_gb: 40 },
];
pub fn system(id: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.id.eq_ignore_ascii_case(id))
}
impl System {
    /// What the host calls this system, and whether that is only a near name.
    pub fn guest(&self, known: &[String]) -> Option<(String, bool)> {
        let all = self.guests.iter().chain(if self.family == Family::Windows { &[][..] } else { LINUX });
        // Without an answer of the host, VMware's own name for the system is the best guess.
        if known.is_empty() {
            return self.guests.first().map(|g| (g.to_string(), false));
        }
        all.enumerate().find(|(_, g)| known.iter().any(|k| k.eq_ignore_ascii_case(g))).map(|(i, g)| (g.to_string(), i > 0))
    }
}

/// An image in the library. Kept as a small file next to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// One of `SYSTEMS`, where it is known.
    pub system: Option<String>,
    pub size: u64,
    pub sha256: String,
    /// Where it came from: an address, a device, or the name of who uploaded it.
    pub source: String,
    /// The checksum is the one that the maker published.
    pub verified: bool,
    pub added_at: i64,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && !id.starts_with(['.', '-']) && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
pub fn id_for(name: &str) -> String {
    let n = name.strip_suffix(".iso").or(name.strip_suffix(".ISO")).unwrap_or(name);
    let s: String = n.chars().take(90).map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.trim_matches(['.', '-']).to_string();
    if s.is_empty() { "image".into() } else { s }
}

impl Native {
    fn image_file(&self, id: &str, ext: &str) -> Result<PathBuf, Fail> {
        if !valid_id(id) {
            return Err(Fail::new("not_found", format!("There is no image \"{id}\" in the library.")));
        }
        Ok(self.images.join(format!("{id}.{ext}")))
    }
    pub fn image_path(&self, id: &str) -> Result<PathBuf, Fail> {
        self.image_file(id, "iso")
    }
    pub async fn library(&self) -> Result<Vec<Entry>, Fail> {
        let mut out: Vec<Entry> = vec![];
        let Ok(mut d) = tokio::fs::read_dir(&self.images).await else { return Ok(out) };
        while let Some(f) = d.next_entry().await.map_err(Fail::internal)? {
            if f.path().extension().is_some_and(|e| e == "json")
                && let Ok(data) = tokio::fs::read(f.path()).await
                && let Ok(e) = serde_json::from_slice::<Entry>(&data)
                && tokio::fs::metadata(self.image_path(&e.id)?).await.is_ok_and(|m| m.len() == e.size)
            {
                out.push(e);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
    /// An image by its id, or the newest one of a system.
    pub async fn image(&self, asked: &str) -> Result<Option<Entry>, Fail> {
        let all = self.library().await?;
        if let Some(e) = all.iter().find(|e| e.id.eq_ignore_ascii_case(asked)) {
            return Ok(Some(e.clone()));
        }
        Ok(all.into_iter().filter(|e| e.system.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(asked))).max_by_key(|e| e.added_at))
    }
    pub async fn delete_image(&self, id: &str) -> Result<(), Fail> {
        tokio::fs::remove_file(self.image_file(id, "json")?).await.map_err(|_| Fail::new("not_found", "There is no such image."))?;
        tokio::fs::remove_file(self.image_path(id)?).await.map_err(Fail::internal)
    }

    /// Writes an image into the library. It only appears there when all of it arrived and the checksum is right.
    pub async fn add_image(&self, id: &str, name: &str, source: &str, sha256: Option<&str>, s: Source) -> Result<Entry, Fail> {
        let (path, meta) = (self.image_path(id)?, self.image_file(id, "json")?);
        let part = self.images.join(format!("{id}.{}.part", crate::crypto::new_id()));
        tokio::fs::create_dir_all(&self.images).await.map_err(Fail::internal)?;
        room(&self.images, s.size)?;
        let r = async {
            let (s, meter) = s.watched(self.stop.child_token());
            let size = s.size;
            let mut f = tokio::fs::File::create(&part).await.map_err(Fail::internal)?;
            let mut stream = s.stream;
            while let Some(b) = stream.next().await {
                let b = b.map_err(|e| Fail::new("closed", format!("The transfer stopped: {e}")))?;
                f.write_all(&b).await.map_err(|e| Fail::new("no_space", format!("The image could not be written: {e}")))?;
            }
            f.flush().await.map_err(Fail::internal)?;
            f.sync_all().await.map_err(Fail::internal)?;
            drop(f);
            let sum = meter.sha256().ok_or_else(|| Fail::invalid("the image is empty"))?;
            if sha256.is_some_and(|w| !w.eq_ignore_ascii_case(&sum)) {
                return Err(Fail::new("bad_image", "The checksum is wrong, so the image was thrown away. Try again."));
            }
            let p = part.clone();
            let label = tokio::task::spawn_blocking(move || Ok::<_, Fail>(Image::open(std::fs::File::open(p).map_err(Fail::internal)?)?.label))
                .await
                .map_err(Fail::internal)??;
            let system = recognize(&label).map(|s| s.id.to_string());
            let e =
                Entry { id: id.into(), name: name.into(), system, size, sha256: sum, source: source.into(), verified: sha256.is_some(), added_at: now_ms() };
            tokio::fs::rename(&part, &path).await.map_err(Fail::internal)?;
            tokio::fs::write(&meta, serde_json::to_vec_pretty(&e).map_err(Fail::internal)?).await.map_err(Fail::internal)?;
            Ok(e)
        }
        .await;
        if r.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        r
    }

    /// Downloads the newest official image of a system, unless it is there already.
    pub async fn fetch_image(&self, s: &System, p: &Progress, from: i64, to: i64) -> Result<Entry, Fail> {
        let c = ssrf::client(ssrf::Policy::default(), ssrf::Redirects::Any, Duration::from_secs(20)).map_err(Fail::internal)?;
        let (url, file, sum) = official(&c, s).await?;
        let id = id_for(&file);
        if let Some(e) = self.image(&id).await?.filter(|e| e.sha256.eq_ignore_ascii_case(&sum)) {
            return Ok(e);
        }
        p.step(&format!("Downloading {file}"), from).await?;
        // Official sites send people to mirrors. What a mirror sends counts only with the checksum from the site itself.
        let r = c.get(&url).send().await.and_then(reqwest::Response::error_for_status).map_err(lost)?;
        let size = r.content_length().ok_or_else(|| Fail::new("download", "The site did not say how large the image is."))?;
        let (src, meter) = Source { size, stream: of_response(r).boxed() }.watched(p.task.ct.clone());
        let _shown = p.follow(meter, size, from, to);
        let mut e = self.add_image(&id, &file, &url, Some(&sum), src).await?;
        if e.system.is_none() {
            e.system = Some(s.id.into());
            tokio::fs::write(self.image_file(&id, "json")?, serde_json::to_vec_pretty(&e).map_err(Fail::internal)?).await.map_err(Fail::internal)?;
        }
        Ok(e)
    }
    pub async fn start_image_download(self: &Arc<Self>, who: &Caller, id: &str) -> Result<Value, Fail> {
        let s = system(id).ok_or_else(|| Fail::new("not_found", format!("The hub does not know the system {id}. Ask for the library list first.")))?;
        if s.source.is_none() {
            return Err(Fail::new(
                "no_image",
                format!("{} has no official image that may be downloaded without an agreement. Add your own image in the dashboard.", s.name),
            ));
        }
        let plan = Plan { kind: "esxi_image", title: format!("Download {}", s.name), hosts: &[], input: json!({"image": s.id}) };
        self.begin(who, plan, move |p| async move {
            let e = p.n.fetch_image(s, &p, 1, 99).await?;
            Ok(json!(e))
        })
        .await
    }
    /// The newest official image, or nothing to do when an image of the system is there.
    pub async fn library_view(&self) -> Result<Value, Fail> {
        let have = self.library().await?;
        let systems: Vec<Value> = SYSTEMS
            .iter()
            .map(|s| json!({"id": s.id, "name": s.name, "family": s.family, "can_download": s.source.is_some(), "min_memory_mb": s.min_memory_mb, "min_disk_gb": s.min_disk_gb, "images": have.iter().filter(|e| e.system.as_deref() == Some(s.id)).map(|e| &e.id).collect::<Vec<_>>()}))
            .collect();
        Ok(json!({"systems": systems, "images": have}))
    }
}

fn lost(e: reqwest::Error) -> Fail {
    Fail::new("download", format!("The image could not be downloaded: {}", e.without_url()))
}
/// Address, file name and checksum of the newest official image of a system, from the maker's own list.
pub async fn official(c: &reqwest::Client, s: &System) -> Result<(String, String, String), Fail> {
    let Some((base, sums, pattern)) = s.source else {
        return Err(Fail::new(
            "no_image",
            format!("{} has no official image that may be downloaded without an agreement. Add your own image to the library first.", s.name),
        ));
    };
    let list = c.get(format!("{base}{sums}")).timeout(Duration::from_secs(60)).send().await.and_then(reqwest::Response::error_for_status).map_err(lost)?;
    let list = list.text().await.map_err(lost)?;
    let (file, sum) = newest(&list, pattern).ok_or_else(|| Fail::new("download", format!("The list of official images has none for {}.", s.name)))?;
    Ok((format!("{base}{file}"), file, sum))
}

fn room(dir: &std::path::Path, need: u64) -> Result<(), Fail> {
    // A disk that cannot be asked is no reason to refuse.
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return Ok(()) };
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.into());
    let free = disks.iter().filter(|d| dir.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map(sysinfo::Disk::available_space);
    match free {
        // A little stays for the database.
        Some(f) if f < need + (1 << 30) => {
            Err(Fail::new("no_space", format!("The hub's disk has {} GB free, and the image needs {} GB.", f >> 30, (need >> 30) + 1)))
        }
        _ => Ok(()),
    }
}

/// The newest file of a list of checksums, in the style of `sha256sum` or of BSD.
fn newest(list: &str, pattern: &str) -> Option<(String, String)> {
    static BSD: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^SHA256 \(([^)]+)\) = ([0-9a-fA-F]{64})$").expect("valid pattern"));
    static GNU: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^([0-9a-fA-F]{64}) [ *](.+)$").expect("valid pattern"));
    let want = regex::Regex::new(pattern).ok()?;
    let numbers = |f: &str| f.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>();
    list.lines()
        .filter_map(|l| {
            let l = l.trim();
            BSD.captures(l).map(|c| (c[1].to_string(), c[2].to_string())).or_else(|| GNU.captures(l).map(|c| (c[2].to_string(), c[1].to_string())))
        })
        .filter(|(f, _)| want.is_match(f))
        .max_by_key(|(f, _)| numbers(f))
}
pub fn recognize(label: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| {
        s.label.iter().any(|l| label.get(..l.len()).is_some_and(|p| p.eq_ignore_ascii_case(l)) && !label[l.len()..].starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// What has to change in an image so that its installer starts by itself. `answers` go into the image where the
/// installer can only find them there.
pub fn start_alone(path: &std::path::Path, family: Family, answers: Option<&[u8]>) -> Result<Vec<(u64, bytes::Bytes)>, Fail> {
    let mut i = Image::open(std::fs::File::open(path).map_err(Fail::internal)?)?;
    let bad = |what: &str| Fail::new("bad_image", format!("The image has no {what}, so its installer cannot be started without questions."));
    let menu = |i: &mut Image<std::fs::File>, text: String| -> Result<Vec<(u64, bytes::Bytes)>, Fail> {
        let p = i.find("boot/grub/grub.cfg")?.ok_or_else(|| bad("boot menu"))?;
        p.replace(text.as_bytes())
    };
    let mut out = match family {
        Family::RedHat | Family::Windows => return Ok(vec![]),
        Family::Ubuntu => {
            let (k, r) = ("casper/vmlinuz", "casper/initrd");
            i.find(k)?.ok_or_else(|| bad("kernel"))?;
            i.find(r)?.ok_or_else(|| bad("initrd"))?;
            menu(&mut i, format!("set timeout=3\nmenuentry \"Install Ubuntu\" {{\n\tset gfxpayload=keep\n\tlinux\t/{k} autoinstall ---\n\tinitrd\t/{r}\n}}\n"))?
        }
        Family::Debian => {
            let (k, r) = ("install.amd/vmlinuz", "install.amd/initrd.gz");
            i.find(k)?.ok_or_else(|| bad("kernel"))?;
            i.find(r)?.ok_or_else(|| bad("initrd"))?;
            let answers = answers.unwrap_or_default();
            // The installer only looks at its own disc, so the answers take the place of a file that it does not need.
            let mut spare = None;
            for f in ["README.html", "README.txt", "README.mirrors.html", "README.mirrors.txt", "install.amd/gtk/initrd.gz"] {
                if let Some(p) = i.find(f)?.filter(|p| p.room() >= answers.len()) {
                    spare = Some((f, p));
                    break;
                }
            }
            let (name, p) = spare.ok_or_else(|| bad("room for the answers"))?;
            let mut out = menu(
                &mut i,
                format!(
                    "set timeout=3\nmenuentry \"Install Debian\" {{\n\tset gfxpayload=keep\n\tlinux\t/{k} auto=true priority=critical preseed/file=/cdrom/{name} --- quiet\n\tinitrd\t/{r}\n}}\n"
                ),
            )?;
            out.extend(p.replace(answers)?);
            out
        }
    };
    out.sort_by_key(|x| x.0);
    Ok(out)
}
/// The second disc, with the answers.
pub fn seed(label: &str, files: &[(&str, &[u8])]) -> Source {
    Source::bytes(iso::write(label, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_official_image() {
        let h = |c: char| c.to_string().repeat(64);
        let list = format!(
            "# x\n{} *ubuntu-24.04.9-live-server-amd64.iso\n{} *ubuntu-24.04.10-live-server-amd64.iso\n{} *ubuntu-24.04.11-desktop-amd64.iso\n",
            h('a'),
            h('b'),
            h('c')
        );
        let p = system("ubuntu-24.04").unwrap().source.unwrap().2;
        assert_eq!(newest(&list, p), Some(("ubuntu-24.04.10-live-server-amd64.iso".into(), h('b'))));
        let list = format!(
            "# Rocky-9.6-x86_64-minimal.iso: 1 bytes\nSHA256 (Rocky-9.6-x86_64-minimal.iso) = {}\nSHA256 (Rocky-9-latest-x86_64-minimal.iso) = {}\n",
            h('d'),
            h('e')
        );
        assert_eq!(newest(&list, system("rocky-9").unwrap().source.unwrap().2), Some(("Rocky-9.6-x86_64-minimal.iso".into(), h('d'))));
        assert_eq!(newest("", "x"), None);
        for s in SYSTEMS.iter().filter_map(|s| s.source) {
            assert!(regex::Regex::new(s.2).is_ok() && s.0.starts_with("https://") && s.0.ends_with('/'));
        }
    }

    #[test]
    fn systems_and_guests() {
        assert_eq!(recognize("Ubuntu-Server 24.04.5 LTS amd64").unwrap().id, "ubuntu-24.04");
        assert_eq!(recognize("Ubuntu 24.04.3 LTS amd64").unwrap().id, "ubuntu-desktop-24.04");
        assert_eq!(recognize("Rocky-9-6-x86_64-dvd").unwrap().id, "rocky-9");
        assert_eq!(recognize("Debian 13.1.0 amd64 n").unwrap().id, "debian-13");
        assert!(recognize("SSS_X64FREE_EN-US_DV9").is_none() && recognize("é").is_none());
        let known = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
        let s = system("debian-13").unwrap();
        assert_eq!(s.guest(&known(&["debian10_64Guest", "debian11_64Guest"])), Some(("debian11_64Guest".into(), true)));
        assert_eq!(s.guest(&known(&["debian13_64Guest"])), Some(("debian13_64Guest".into(), false)));
        assert_eq!(s.guest(&known(&["otherLinux64Guest"])).unwrap().0, "otherLinux64Guest");
        assert_eq!(system("windows-10").unwrap().guest(&known(&["otherLinux64Guest"])), None);
    }

    #[test]
    fn ids_are_safe() {
        assert_eq!(id_for("My Windows (2022).ISO"), "my-windows--2022");
        assert_eq!(id_for("../../etc"), "etc");
        assert!(!valid_id("../x") && !valid_id("a/b") && !valid_id("") && valid_id("ubuntu-24.04.5"));
    }
}
