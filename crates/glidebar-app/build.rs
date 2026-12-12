//! Generates the multi-resolution GlideBar `.ico` emblem and embeds the icon,
//! `VS_VERSION_INFO`, and `app.manifest` into the Windows PE executable.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../glidebar-core/src/icon.rs");
    println!("cargo:rerun-if-changed=../glidebar-core/src/distribution.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let manifest_src = manifest_dir.join("app.manifest");

    // 1. Render bespoke multi-resolution GlideBar .ico
    let ico_path = out_dir.join("glidebar.ico");
    let ico_bytes = glidebar_core::icon::build_ico();
    fs::write(&ico_path, ico_bytes).expect("failed to write glidebar.ico");

    // Copy manifest into OUT_DIR so relative paths in .rc have no spaces/unicode issues
    let manifest_dst = out_dir.join("app.manifest");
    fs::copy(&manifest_src, &manifest_dst).expect("failed to copy app.manifest");

    // 2. Write Win32 resource script (.rc)
    let ver = glidebar_core::distribution::CURRENT_VERSION;
    let ver_comma = format!("{},{},{},0", ver.major, ver.minor, ver.patch);
    let ver_dot = format!("{}.{}.{}.0", ver.major, ver.minor, ver.patch);
    let rc_content = format!(
        r#"1 ICON "glidebar.ico"
1 24 "app.manifest"

1 VERSIONINFO
FILEVERSION {ver_comma}
PRODUCTVERSION {ver_comma}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "GlideBar\0"
            VALUE "FileDescription", "GlideBar\0"
            VALUE "FileVersion", "{ver_dot}\0"
            VALUE "InternalName", "GlideBar\0"
            VALUE "LegalCopyright", "GPL-3.0-only\0"
            VALUE "OriginalFilename", "GlideBar.exe\0"
            VALUE "ProductName", "GlideBar\0"
            VALUE "ProductVersion", "{ver_dot}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    let rc_path = out_dir.join("glidebar.rc");
    fs::write(&rc_path, rc_content).expect("failed to write glidebar.rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let res_path = out_dir.join("glidebar.res");
        let rc_exe = find_windows_rc().expect("Windows SDK rc.exe not found");
        let status = Command::new(&rc_exe)
            .current_dir(&out_dir)
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .expect("failed to invoke rc.exe");
        assert!(status.success(), "rc.exe failed with {status}");
        println!("cargo:rustc-link-arg={}", res_path.display());
    } else {
        let obj_path = out_dir.join("glidebar_res.o");
        let windres = find_windres().expect("windres not found for GNU Windows target");
        let status = Command::new(&windres)
            .current_dir(&out_dir)
            .args(["-O", "coff", "-i"])
            .arg(&rc_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("failed to invoke windres");
        assert!(status.success(), "windres failed with {status}");
        println!("cargo:rustc-link-arg={}", obj_path.display());
    }
}

fn find_windres() -> Option<String> {
    for candidate in ["x86_64-w64-mingw32-windres", "windres", "llvm-windres"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return Some(candidate.to_string());
        }
    }
    None
}

fn find_windows_rc() -> Option<PathBuf> {
    if Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
    {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}
