use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../VERSION");
    println!("cargo:rerun-if-changed=resources/quill.rc");
    println!("cargo:rerun-if-changed=resources/app.manifest");
    println!("cargo:rerun-if-changed=resources/QuillDock.ico");

    let version = fs::read_to_string("../VERSION")
        .unwrap_or_else(|_| "2.1.3".to_string())
        .trim()
        .to_string();
    println!("cargo:rustc-env=QUILL_VERSION={version}");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_path = out_dir.join("quill.res");
    let rc_dir = PathBuf::from("resources");

    // Try MSVC rc.exe first, then MinGW windres. Gracefully skip on macOS cross-check without windres.
    let compiled = Command::new("rc")
        .current_dir(&rc_dir)
        .args(["/nologo", &format!("/fo{}", res_path.display()), "quill.rc"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
        || Command::new("x86_64-w64-mingw32-windres")
            .current_dir(&rc_dir)
            .args(["-O", "coff", "quill.rc", &res_path.to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

    if compiled && res_path.exists() {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
