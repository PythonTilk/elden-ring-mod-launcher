//! Gives the Windows executable its icon and its details.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "Elden Ring Mod Launcher")
            .set("FileDescription", "Elden Ring Mod Launcher")
            .compile()
            .expect("the icon and the details can be embedded");
    }
}
