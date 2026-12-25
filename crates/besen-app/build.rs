use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        .with_style("fluent-dark".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config)?;

    println!("cargo::rerun-if-changed=../../assets");
    winresource::WindowsResource::new()
        .set("ProductName", "Vincents Besen")
        .set("FileDescription", "Vincents Besen")
        .set("LegalCopyright", "GPL-3.0-or-later")
        .set_icon("../../assets/icon.ico")
        .set_manifest_file("../../assets/app.manifest")
        .compile()?;
    Ok(())
}
