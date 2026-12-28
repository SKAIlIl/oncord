use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    // Workaround for GNU binutils `windres.exe` failing on non-ASCII workspace paths (e.g. Vietnamese "Tài liệu"):
    // stage `icon.ico` into the pure-ASCII `OUT_DIR` (`%LOCALAPPDATA%\Oncord-Build\...`) before `tauri-winres` runs!
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let src_ico = manifest_dir.join("icons").join("icon.ico");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ascii_ico = out_dir.join("oncord_ascii_icon.ico");
    let _ = fs::copy(&src_ico, &ascii_ico);

    let win_attrs = tauri_build::WindowsAttributes::new().window_icon_path(&ascii_ico);
    let attrs = tauri_build::Attributes::new().windows_attributes(win_attrs);
    tauri_build::try_build(attrs).expect("failed to run tauri-build");
}
