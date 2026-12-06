use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn rc_path(path: &Path) -> String {
    path.to_str()
        .expect("resource path must be valid UTF-8")
        .replace('\\', "/")
}

fn find_windows_sdk_rc() -> Option<PathBuf> {
    if Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
    {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = fs::read_dir(kits_bin).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path().join("x64").join("rc.exe"))
        .filter(|path| path.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=assets/lullnudge.ico");
    println!("cargo:rerun-if-changed=assets/lullnudge.manifest");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let major = env::var("CARGO_PKG_VERSION_MAJOR").unwrap();
    let minor = env::var("CARGO_PKG_VERSION_MINOR").unwrap();
    let patch = env::var("CARGO_PKG_VERSION_PATCH").unwrap();
    let quad_dots = format!("{major}.{minor}.{patch}.0");
    let quad_commas = format!("{major},{minor},{patch},0");

    let manifest_template =
        fs::read_to_string(manifest_dir.join("assets").join("lullnudge.manifest"))
            .expect("failed to read assets/lullnudge.manifest");
    let manifest_rendered = manifest_template.replacen(
        "version=\"1.0.0.0\"",
        &format!("version=\"{quad_dots}\""),
        1,
    );
    let manifest_out = out_dir.join("lullnudge.manifest");
    fs::write(&manifest_out, manifest_rendered).expect("failed to write generated manifest");

    let icon_path = manifest_dir.join("assets").join("lullnudge.ico");
    let rc_content = format!(
        r#"1 ICON "{icon}"
1 24 "{manifest}"

1 VERSIONINFO
FILEVERSION {quad_commas}
PRODUCTVERSION {quad_commas}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "selaky"
            VALUE "FileDescription", "LullNudge - Gentle break and bedtime reminder"
            VALUE "FileVersion", "{quad_dots}"
            VALUE "InternalName", "LullNudge"
            VALUE "LegalCopyright", "Copyright (c) 2026 selaky"
            VALUE "OriginalFilename", "LullNudge.exe"
            VALUE "ProductName", "LullNudge"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        icon = rc_path(&icon_path),
        manifest = rc_path(&manifest_out),
    );

    let rc_file = out_dir.join("lullnudge.rc");
    fs::write(&rc_file, rc_content).expect("failed to write generated resource script");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let rc_exe = find_windows_sdk_rc().expect(
            "Windows SDK rc.exe is required for MSVC builds; install Windows SDK or run from a Visual Studio Developer Prompt",
        );
        let res_file = out_dir.join("lullnudge.res");
        let status = Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg(&rc_file)
            .status()
            .expect("failed to execute rc.exe");
        assert!(status.success(), "rc.exe failed to compile Windows resources");
        println!("cargo:rustc-link-arg={}", res_file.display());
    } else {
        let obj_file = out_dir.join("lullnudge.o");
        let status = Command::new("windres")
            .args(["--input"])
            .arg(&rc_file)
            .args(["--output-format", "coff", "--output"])
            .arg(&obj_file)
            .status()
            .expect(
                "windres is required to embed Windows resources; add MinGW-w64 or w64devkit to PATH",
            );
        assert!(
            status.success(),
            "windres failed to compile Windows resources"
        );
        println!("cargo:rustc-link-arg={}", obj_file.display());
    }
}
