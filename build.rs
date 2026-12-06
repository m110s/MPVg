fn main() {
    println!("cargo:rustc-link-lib=GL");

    // Custom icons (app icon + symbolic action icons) → GResource in OUT_DIR,
    // embedded with include_bytes! in window_adapted.rs
    println!("cargo:rerun-if-changed=data/mpvg.gresource.xml");
    println!("cargo:rerun-if-changed=data/icons");
    let target = format!("{}/mpvg.gresource", std::env::var("OUT_DIR").unwrap());
    let status = std::process::Command::new("glib-compile-resources")
        .args(["--sourcedir=data", &format!("--target={target}"), "data/mpvg.gresource.xml"])
        .status()
        .expect("glib-compile-resources not found (package glib2 / libglib2.0-bin)");
    assert!(status.success(), "glib-compile-resources failed: {status}");
}
