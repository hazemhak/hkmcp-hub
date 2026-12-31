fn main() {
    println!("cargo:rerun-if-env-changed=HKMCP_UPDATE_PUBKEY");
    // The add-on for the sign-in screen is a library of its own that has to be built first. The agent carries it, so that
    // both are always of the same version and one signature covers them.
    println!("cargo:rerun-if-env-changed=HKCUA_UNLOCK_DLL");
    let to = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("a folder")).join("unlock.dll");
    match std::env::var("HKCUA_UNLOCK_DLL") {
        Ok(from) if !from.is_empty() => {
            println!("cargo:rerun-if-changed={from}");
            std::fs::copy(from, to).expect("the add-on for the sign-in screen");
        }
        _ => std::fs::write(to, "").expect("a file"),
    }
    // Icon, manifest and version need the resource compiler, which only Windows has.
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets");
        let mut r = winresource::WindowsResource::new();
        r.set_icon_with_id("assets/hkcua.ico", "1");
        r.set_manifest_file("assets/hkcua.manifest");
        r.set("ProductName", "HK Computer Use Agent");
        r.set("FileDescription", "HK Computer Use Agent");
        r.set("CompanyName", "HKMCP Hub");
        r.set("OriginalFilename", "HKCUA.exe");
        r.compile().expect("resources");
    }
}
