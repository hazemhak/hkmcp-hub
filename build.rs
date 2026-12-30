fn main() {
    // The dashboard is embedded from web/dist. It is empty until `npm run build` has run.
    std::fs::create_dir_all("web/dist").expect("web/dist");
    // So are the files of the computer use agent, which only Windows can build. See BUILD.md.
    std::fs::create_dir_all("agent-dist").expect("agent-dist");
    println!("cargo:rerun-if-changed=web/dist");
    println!("cargo:rerun-if-changed=agent-dist");
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=HKMCP_UPDATE_PUBKEY");
}
