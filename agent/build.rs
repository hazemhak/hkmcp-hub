fn main() {
    println!("cargo:rerun-if-env-changed=HKMCP_UPDATE_PUBKEY");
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
