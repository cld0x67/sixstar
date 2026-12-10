use slint_build::{CompileError, CompilerConfiguration, EmbedResourcesKind};

fn main() -> Result<(), CompileError> {
    // Set here because `SLINT_EMBED_RESOURCES=false` in a packager's environment would otherwise
    // leave the fonts out of the binary.
    let config = CompilerConfiguration::new().embed_resources(EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui", config)
}
