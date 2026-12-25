//! Compiles and embeds the official OpenScreen Windows application icon
//! (`icons/icons/win/icon.ico`, resource ID `1`) and `VS_VERSION_INFO` into `openscreen-win.exe`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let git_sha = env::var("GITHUB_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short=12", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string());
    let short_sha: String = git_sha.chars().take(12).collect();
    println!("cargo:rustc-env=OPENSCREEN_GIT_SHA={short_sha}");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_path = manifest_dir
        .join("..")
        .join("..")
        .join("icons")
        .join("icons")
        .join("win")
        .join("icon.ico");
    let icon_abs = fs::canonicalize(&icon_path).unwrap_or_else(|_| icon_path.clone());
    println!("cargo:rerun-if-changed={}", icon_path.display());
    println!("cargo:rerun-if-changed=build.rs");

    assert!(
        icon_abs.is_file(),
        "Official Windows icon not found at {}",
        icon_abs.display()
    );

    // Strip Win32 extended-length prefix `\\?\` because `rc.exe` rejects it in string literals.
    let icon_str = icon_abs.to_string_lossy();
    let icon_clean = icon_str.strip_prefix(r"\\?\").unwrap_or(&icon_str);
    let icon_rc_escaped = icon_clean.replace('\\', "\\\\");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("openscreen-win.rc");
    let res_path = out_dir.join("openscreen-win.res");

    // Keep Explorer, diagnostics and the archive on the same Cargo version.
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let pre = env::var("CARGO_PKG_VERSION_PRE").unwrap();
    let revision = pre
        .split('.')
        .next_back()
        .and_then(|n| n.parse::<u16>().ok())
        .unwrap_or(0);
    let numeric = format!(
        "{},{},{},{}",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        revision
    );
    let flags = if pre.is_empty() { "0x0L" } else { "0x2L" };
    let rc_contents = format!(
        r#"1 ICON "{icon_rc_escaped}"

1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEFLAGSMASK 0x3fL
FILEFLAGS {flags}
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "OpenScreen"
            VALUE "FileDescription", "OpenScreen"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "openscreen-win.exe"
            VALUE "OriginalFilename", "openscreen-win.exe"
            VALUE "ProductName", "OpenScreen"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    fs::write(&rc_path, rc_contents).expect("write openscreen-win.rc");

    let rc_exe = find_rc_exe().expect(
        "Windows Resource Compiler (rc.exe) not found in PATH or Windows Kits 10 SDK bin directory",
    );
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
        .unwrap_or_else(|err| panic!("failed to spawn {}: {err}", rc_exe.display()));
    assert!(
        output.status.success(),
        "rc.exe failed (status={}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        res_path.is_file(),
        "rc.exe did not emit expected resource file {}",
        res_path.display()
    );

    // Link ONLY into the `openscreen-win` binary so lib/integration test executables stay clean.
    println!(
        "cargo:rustc-link-arg-bin=openscreen-win={}",
        res_path.display()
    );
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            for arch in ["x64", "arm64", "x86"] {
                let cand = dir.join(arch).join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}
