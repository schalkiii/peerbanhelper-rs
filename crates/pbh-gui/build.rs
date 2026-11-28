fn main() {
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let build_dir = out_dir
        .parent()
        .and_then(|path| path.parent())
        .and_then(|path| path.parent())
        .expect("Cargo OUT_DIR layout");
    // Tauri 2.6.3 在 GNU 目标下会扫描 build_dir/build；该目录实际不存在。
    let _ = std::fs::create_dir_all(build_dir.join("build"));
    if let Some(profile_dir) = build_dir.parent() {
        if let Ok(entries) = std::fs::read_dir(build_dir) {
            for entry in entries.flatten() {
                if !entry.file_name().to_string_lossy().starts_with("webview2-com-") {
                    continue;
                }
                let loader = entry.path().join("out/x64/WebView2Loader.dll");
                if loader.exists() {
                    let _ = std::fs::copy(loader, profile_dir.join("WebView2Loader.dll"));
                    break;
                }
            }
        }
    }
    tauri_build::build()
}
