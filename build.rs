fn main() {
    let cfg = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/main.slint", cfg).unwrap();
    // Icon + version info ("Metro Notch") so Windows Search, Settings and Explorer show a name and icon instead of notch.exe.
    println!("cargo:rerun-if-changed=assets/notch.rc");
    println!("cargo:rerun-if-changed=assets/notch.ico");
    println!("cargo:rerun-if-changed=assets/notch.exe.manifest");
    embed_resource::compile("assets/notch.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
