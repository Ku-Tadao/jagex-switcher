// Embeds the app icon (GPUI loads icon resource 1 for the window and taskbar) and version info.
fn main() {
    // The release workflow sets VERSION; local builds show the Cargo version.
    let version = std::env::var("VERSION").unwrap_or_else(|_| std::env::var("CARGO_PKG_VERSION").unwrap());
    println!("cargo:rustc-env=APP_VERSION={version}");
    println!("cargo:rerun-if-env-changed=VERSION");
    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id("assets/app.ico", "1").set("ProductName", "Jagex Switcher").set("FileDescription", "Jagex Switcher").set("ProductVersion", &version).set("FileVersion", &version);
    res.compile().expect("failed to embed Windows resources");
}
