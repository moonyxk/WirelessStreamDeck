fn main() {
    println!("cargo:rerun-if-env-changed=WSD_UPDATE_PUBLIC_KEY");
    if let Ok(key) = std::env::var("WSD_UPDATE_PUBLIC_KEY")
        && !key.trim().is_empty()
    {
        println!("cargo:rustc-env=WSD_UPDATE_PUBLIC_KEY_EFFECTIVE={key}");
    }
    fastframe_i18n::build::compile_catalogs("../../i18n");
}
