fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").map_or(false, |os| os == "macos") {
        println!("cargo:rustc-link-lib=framework=Carbon");
        cc::Build::new()
            .file("src/carbon_hotkey_binding.c")
            .include("src")
            .compile("carbon_hotkey_binding");
    }
}
