// Statically compile sqlite-vec into the bundled SQLite so no loadable
// extension is needed at runtime (Windows/macOS friendly).
fn main() {
    let include = std::env::var("DEP_SQLITE3_INCLUDE")
        .expect("libsqlite3-sys bundled include path (DEP_SQLITE3_INCLUDE)");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let vendor = std::path::Path::new(&manifest).join("../../vendor/sqlite-vec");
    cc::Build::new()
        .file(vendor.join("sqlite-vec.c"))
        .include(&include)
        .include(&vendor)
        .warnings(false)
        .compile("sqlite_vec");
    println!("cargo:rerun-if-changed=../../vendor/sqlite-vec/sqlite-vec.c");
    println!("cargo:rerun-if-changed=../../vendor/sqlite-vec/sqlite-vec.h");
}