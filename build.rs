use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/lullnudge.rc");
    println!("cargo:rerun-if-changed=assets/lullnudge.ico");
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("lullnudge.o");
    let status = Command::new("windres")
        .args([
            "--input",
            "assets/lullnudge.rc",
            "--output-format",
            "coff",
            "--output",
        ])
        .arg(&resource)
        .status()
        .expect(
            "windres is required to embed the application icon; add MinGW-w64 or w64devkit to PATH",
        );
    assert!(
        status.success(),
        "windres failed to compile the application icon"
    );
    println!("cargo:rustc-link-arg={}", resource.display());
}
