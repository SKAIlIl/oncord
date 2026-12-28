use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=OPUS_LIB_DIR");

    if let Ok(dir) = env::var("OPUS_LIB_DIR") {
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib=static=opus");
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let ucrt_lib = Path::new("C:/msys64/ucrt64/lib");
        let mingw_lib = Path::new("C:/mingw64/lib");
        if ucrt_lib.join("libopus.a").exists() {
            println!("cargo:rustc-link-search=native={}", ucrt_lib.display());
            println!("cargo:rustc-link-lib=static=opus");
            return;
        }
        if mingw_lib.join("libopus.a").exists() {
            println!("cargo:rustc-link-search=native={}", mingw_lib.display());
            println!("cargo:rustc-link-lib=static=opus");
            return;
        }
    }

    // Fallback for Linux / macOS system libopus
    println!("cargo:rustc-link-lib=opus");
}
