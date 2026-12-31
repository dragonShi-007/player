fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        if std::env::var("PROFILE").as_deref() == Ok("debug") {
            let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
                "arm64"
            } else {
                "x64"
            };
            println!(
                "cargo:rustc-link-arg=-Wl,-rpath,{}/../.runtime-cache/mpv/darwin-{arch}",
                env!("CARGO_MANIFEST_DIR")
            );
        }
    }
    tauri_build::build()
}
