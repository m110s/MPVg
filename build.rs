fn main() {
    println!("cargo:rustc-link-lib=GL");

    // Compile gresource (custom icons) before Rust compilation
    // This ensures include_bytes! always gets the latest gresource
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-audio-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-subtitles-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-stats-symbolic.svg");
    println!("cargo:rerun-if-changed=data/mpvg.gresource.xml");

    let status = std::process::Command::new("glib-compile-resources")
        .args(&["--sourcedir=data", "--target=data/mpvg.gresource", "data/mpvg.gresource.xml"])
        .status();

    match status {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("Warning: glib-compile-resources exited with {}", s),
        Err(e) => eprintln!("Warning: could not run glib-compile-resources: {}", e),
    }
}
