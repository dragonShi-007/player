fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // VLC.app 的主程序提供 @rpath，单独复制 dylib 后需改用播放器自己的资源目录。
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Resources/runtime/vlc/lib");
        if std::env::var("PROFILE").as_deref() == Ok("debug") {
            println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/runtime/vlc/lib");
        }
    }
    tauri_build::build()
}
