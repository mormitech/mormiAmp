// Windows: embed the app icon in the exe (taskbar, Explorer, Start menu shortcut, file associations).
fn main() {
    println!("cargo:rerun-if-changed=packaging/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        #[cfg(windows)]
        {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("packaging/icon.ico");
            res.set("ProductName", "mormiAmp");
            res.set("FileDescription", "mormiAmp");
            if let Err(e) = res.compile() {
                panic!("embedding the Windows icon failed: {e}");
            }
        }
    }
}
