fn main() {
    // GPUI looks up icon group 1 in the Windows executable for its windows.
    if std::env::var("TARGET").is_ok_and(|target| target.ends_with("-windows-msvc")) {
        let icon =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/boardcraft-icon.res");
        println!("cargo:rerun-if-changed=assets/boardcraft-icon.res");
        println!(
            "cargo:rustc-link-arg-bin=boardcraft-desktop={}",
            icon.display()
        );
    }
}
