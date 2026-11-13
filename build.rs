fn main() {
    println!("cargo:rustc-link-lib=GL");

    // Compile gresource (custom icons) before Rust compilation
    // This ensures include_bytes! always gets the latest gresource
    println!("cargo:rerun-if-changed=data/mpvg.gresource.xml");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-audio-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-subtitles-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-stats-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-play-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-pause-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-stop-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-seek-backward-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-seek-forward-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-fullscreen-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-fullscreen-exit-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-volume-muted-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-volume-low-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-volume-medium-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-volume-high-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-open-menu-symbolic.svg");
    println!("cargo:rerun-if-changed=data/icons/scalable/actions/mpvg-go-back-symbolic.svg");

    let status = std::process::Command::new("glib-compile-resources")
        .args(&["--sourcedir=data", "--target=data/mpvg.gresource", "data/mpvg.gresource.xml"])
        .status();

    match status {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("Warning: glib-compile-resources exited with {}", s),
        Err(e) => eprintln!("Warning: could not run glib-compile-resources: {}", e),
    }
}
