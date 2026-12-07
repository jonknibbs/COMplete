//! Embeds the build's git commit (`GC_BUILD_HASH`, shown in Help > About) and,
//! for Windows targets, the exe icon and version information.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const PRODUCT: &str = "Game.comPLETE";
const DESCRIPTION: &str = "Game.comPLETE desktop emulator";

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");

    let hash = git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=GC_BUILD_HASH={hash}");
    // Rebuild when the checked-out commit changes, not on every file edit:
    // watch HEAD, the branch ref it points to and packed-refs. Only paths that
    // exist are listed, because Cargo treats a missing one as always changed.
    let git_path = |name: &str| git(&["rev-parse", "--path-format=absolute", "--git-path", name]);
    let mut watched = vec![git_path("HEAD"), git_path("packed-refs")];
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watched.push(git_path(&branch));
    }
    for path in watched.into_iter().flatten() {
        if PathBuf::from(&path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // A missing resource compiler costs only the exe's icon and version
        // details, so it is a warning rather than a failed build.
        if let Err(error) = embed_windows_resources(&hash) {
            println!("cargo:warning=exe icon and version info not embedded: {error}");
        }
    }
}

fn embed_windows_resources(hash: &str) -> Result<(), String> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?);
    let icon = manifest_dir.join("assets").join("icon").join("icon.ico");
    // `winresource` is a build dependency only on Windows hosts.
    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon(&icon.to_string_lossy())
            .set("ProductName", PRODUCT)
            .set("FileDescription", DESCRIPTION)
            .set("InternalName", "gc-desktop")
            .set("OriginalFilename", "gc-desktop.exe")
            .set("Comments", &format!("Build {hash}"));
        return resource.compile().map_err(|error| error.to_string());
    }

    // GNU windres passes include paths and file names to its preprocessor
    // through a shell without quoting, so paths with spaces (such as this
    // repository's) break it. Run it in OUT_DIR on relative names instead.
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| e.to_string())?);
    fs::copy(&icon, out_dir.join("app.ico")).map_err(|e| format!("copying the icon: {e}"))?;
    fs::write(out_dir.join("app.rc"), resource_script(hash))
        .map_err(|e| format!("writing app.rc: {e}"))?;
    let windres = env::var("WINDRES").unwrap_or_else(|_| "windres".to_owned());
    let mut command = Command::new(&windres);
    command.current_dir(&out_dir);
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => command.args(["--target", "pe-x86-64"]),
        Ok("x86") => command.args(["--target", "pe-i386"]),
        _ => return Err("no windres target for this architecture".to_owned()),
    };
    let status = command
        .args(["app.rc", "-O", "coff", "-o", "app_res.o"])
        .status()
        .map_err(|e| format!("running {windres}: {e}"))?;
    if !status.success() {
        return Err(format!("{windres} failed ({status})"));
    }
    println!(
        "cargo:rustc-link-arg-bins={}",
        out_dir.join("app_res.o").display()
    );
    Ok(())
}

/// A resource script with the icon and a VERSIONINFO block.
fn resource_script(hash: &str) -> String {
    let part = |name: &str| env::var(name).unwrap_or_else(|_| "0".to_owned());
    let numeric = format!(
        "{}, {}, {}, 0",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH")
    );
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    format!(
        r#"#pragma code_page(65001)
1 ICON "app.ico"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
{{
  BLOCK "StringFileInfo"
  {{
    BLOCK "040904b0"
    {{
      VALUE "ProductName", "{PRODUCT}"
      VALUE "FileDescription", "{DESCRIPTION}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "InternalName", "gc-desktop"
      VALUE "OriginalFilename", "gc-desktop.exe"
      VALUE "Comments", "Build {hash}"
    }}
  }}
  BLOCK "VarFileInfo"
  {{
    VALUE "Translation", 0x0409, 0x04b0
  }}
}}
"#
    )
}
