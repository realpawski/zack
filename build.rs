fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/zack.ico").set_manifest_file("assets/zack.manifest").set("FileDescription", "Zack").set("ProductName", "Zack");
        r.compile().expect("the Windows SDK is needed to embed the icon");
        // Only the recorder needs these, and the "N" editions of Windows do not have all of them.
        if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
            println!("cargo:rustc-link-lib=delayimp");
            for l in ["mfplat", "mf", "mfreadwrite", "d3d11"] {
                println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{l}.dll");
            }
        }
    }
}
