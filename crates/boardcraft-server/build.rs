fn main() {
    if std::env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-msvc")) {
        let version = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets/boardcraft-server-version.res");
        println!("cargo:rerun-if-changed={}", version.display());
        println!(
            "cargo:rustc-link-arg-bin=boardcraft-server={}",
            version.display()
        );
    }
}
