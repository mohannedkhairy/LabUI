fn main() {
    // A clean dev checkout has no prebuilt sidecar. Match the workspace engine
    // used by the debug shell. Release staging belongs to stage-sidecar.sh.
    if std::env::var("PROFILE").as_deref() == Ok("debug") {
        let target = std::env::var("TARGET").unwrap();
        let ext = if target.contains("windows") { ".exe" } else { "" };
        let engine = format!("../engine/target/debug/labui-engine{ext}");
        println!("cargo:rerun-if-changed={engine}");
        std::fs::create_dir_all("binaries").unwrap();
        std::fs::copy(&engine, format!("binaries/labui-engine-{target}{ext}"))
            .expect("Build engine/ with cargo build -p labui-engine before compiling the desktop shell");
    }
    tauri_build::build()
}
