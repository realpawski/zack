fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/zack.ico").set_manifest_file("assets/zack.manifest").set("FileDescription", "Zack").set("ProductName", "Zack");
        r.compile().expect("the Windows SDK is needed to embed the icon");
    }
}
