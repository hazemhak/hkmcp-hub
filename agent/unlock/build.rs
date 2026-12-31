fn main() {
    #[cfg(windows)]
    {
        let mut r = winresource::WindowsResource::new();
        r.set("ProductName", "HK Computer Use Agent");
        r.set("FileDescription", "HK Computer Use Agent: remote unlock");
        r.set("CompanyName", "HKMCP Hub");
        r.set("OriginalFilename", "hkcua-unlock.dll");
        r.compile().expect("resources");
    }
}
