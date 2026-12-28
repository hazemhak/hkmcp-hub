fn main() {
    // The dashboard is embedded from web/dist. It is empty until `npm run build` has run.
    std::fs::create_dir_all("web/dist").expect("web/dist");
    println!("cargo:rerun-if-changed=web/dist");
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=HKMCP_UPDATE_PUBKEY");
}
