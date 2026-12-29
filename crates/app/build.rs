fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles)
        .with_bundled_translations("../../lang")
        // One text has one translation, wherever it is.
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("the window layout did not compile");

    println!("cargo:rerun-if-changed=../../assets/brand/fastrap.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/brand/fastrap.ico");
        // Browsers show this name when a website asks to open a Roblox link.
        res.set("FileDescription", "Fastrap");
        res.set("ProductName", "Fastrap");
        res.compile().expect("could not add the program's icon");
    }
}
