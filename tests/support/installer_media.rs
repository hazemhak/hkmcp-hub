//! Makes the discs that the hub gives to a new machine, for tests/installations.sh.
//!   installer-media <system>                     prints the address and checksum of the official image
//!   installer-media <system> <image> <folder>    changes the image in place and writes answers.iso
#[tokio::main]
async fn main() {
    hkmcp_hub::net::tls::install_crypto();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| std::env::var(k).unwrap_or_default();
    let windows = a[0].starts_with("windows");
    let mut packages = vec!["docker", "htop"];
    if windows {
        packages.clear();
    }
    let setup = serde_json::json!({
        "hostname": "hub-test-1", "username": "anna", "ssh_keys": [get("SSH_KEY").trim()], "ip": "10.0.2.50/24", "gateway": "10.0.2.2", "dns": ["10.0.2.3"],
        "timezone": "Africa/Cairo", "keyboard": "us", "packages": packages,
        "script": if windows { "Set-Content C:\\profile-script.txt ran" } else { "echo ran > /root/profile-script.txt" },
        "product_key": "", "edition": 1, "register": true,
    });
    let image = a.get(1).map(std::path::Path::new);
    let to = a.get(2).map(std::path::Path::new).unwrap_or(std::path::Path::new("."));
    match hkmcp_hub::native::esxi::media(&a[0], image, to, setup, &get("TEST_PASSWORD")).await {
        Ok(t) => println!("{t}"),
        Err(f) => {
            eprintln!("{}: {}", f.code, f.message);
            std::process::exit(1);
        }
    }
}
