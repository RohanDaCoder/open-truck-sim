//! Puts the project's icon (`assets/ots.ico`, written by `ots logo`) into the
//! Windows executable. A build without a resource compiler still succeeds, with
//! a warning and no icon.

fn main() {
    println!("cargo:rerun-if-changed=assets/ots.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("assets/ots.ico").exists()
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/ots.ico");
        if let Err(e) = resource.compile() {
            println!("cargo:warning=no icon in ots.exe: {e}");
        }
    }
}
