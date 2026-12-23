//! Windows: the icon (resource 1, GPUI loads it for the window and the taskbar) and
//! VERSIONINFO (name in Task Manager, Properties › Details). The manifest (DPI, Common
//! Controls) comes from gpui itself (`windows-manifest`).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/mpvg.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts = version.split(['.', '-']).map(|p| p.parse::<u16>().unwrap_or(0));
    let (major, minor, patch) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    let icon = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("assets")
        .join("mpvg.ico");
    let icon = icon.display().to_string().replace('\\', "\\\\");

    // The .rc is written here: rc.exe does not join adjacent strings, so the version
    // cannot go through macros
    let rc = format!(
        r#"1 ICON "{icon}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "MPVg"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "mpvg"
      VALUE "LegalCopyright", "GPL-3.0-or-later"
      VALUE "OriginalFilename", "mpvg.exe"
      VALUE "ProductName", "MPVg"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let rc_path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("mpvg.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
