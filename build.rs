//! Links the desktop application with its platform resources.

#[cfg(feature = "desktop")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // Swift bridge dependencies do not propagate their runtime search paths.
        println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }

    embed_resources()
}

/// The icon, and what Windows calls the program, for example in its Task Manager.
///
/// The manifest comes from the interface toolkit; a second one would not link.
#[cfg(all(feature = "desktop", windows))]
fn embed_resources() -> Result<(), Box<dyn std::error::Error>> {
    let copyright = include_str!("LICENSE")
        .lines()
        .find(|line| line.starts_with("Copyright"))
        .ok_or("LICENSE names no holder of the copyright")?;

    winresource::WindowsResource::new()
        .set_icon("assets/sharer.ico")
        .set("ProductName", "ShareR")
        .set("FileDescription", "ShareR")
        .set("InternalName", "ShareR")
        .set("OriginalFilename", "ShareR.exe")
        .set("CompanyName", "ShareR Contributors")
        .set("LegalCopyright", copyright)
        .compile()?;

    Ok(())
}

#[cfg(all(feature = "desktop", not(windows)))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "embedding the resources can fail on Windows"
)]
const fn embed_resources() -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

#[cfg(not(feature = "desktop"))]
fn main() {}
