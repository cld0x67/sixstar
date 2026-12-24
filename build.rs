use slint_build::{CompilerConfiguration, EmbedResourcesKind};

/// The manifest embedded in the Windows program: no elevation, per-monitor DPI, long paths, and
/// Windows 10 and 11 as the systems it is made for.
const MANIFEST: &str = include_str!("packaging/sixstar.exe.manifest");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Set here because `SLINT_EMBED_RESOURCES=false` in a packager's environment would otherwise
    // leave the fonts out of the binary.
    let config = CompilerConfiguration::new().embed_resources(EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui", config)?;
    // A build script runs on the host, so `cfg!(windows)` is false when cross-compiling: the
    // target's own system decides whether the program gets its icon, version and manifest.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=packaging/sixstar.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("packaging/sixstar.ico");
        resource.set_manifest(MANIFEST);
        resource.set("ProductName", "SixStar");
        resource.set("FileDescription", "SixStar");
        resource.set("OriginalFilename", "sixstar.exe");
        resource.compile()?;
    }
    Ok(())
}
