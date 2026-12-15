use embed_manifest::{embed_manifest, manifest::DpiAwareness, new_manifest};
use std::{env, path::PathBuf, process::Command};
fn sdk_rc() -> PathBuf {
    println!("cargo:rerun-if-env-changed=RC");
    if let Some(path) = env::var_os("RC") {
        return path.into();
    }
    if let Some(found) = env::var_os("PATH").and_then(|s| {
        env::split_paths(&s)
            .map(|dir| dir.join("rc.exe"))
            .find(|p| p.is_absolute() && p.is_file())
    }) {
        return found;
    }
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK missing"))
        .join("Windows Kits/10/bin");
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    std::fs::read_dir(kits)
        .expect("Windows SDK bin")
        .flatten()
        .map(|entry| entry.path().join(arch).join("rc.exe"))
        .filter(|f| f.is_file())
        .max()
        .expect("Windows SDK resource compiler (rc.exe)")
}
fn resources(name: &str, description: &str) {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = out.join(format!("{name}.res"));
    let rc_file = out.join(format!("{name}.rc"));
    let header = format!(
        "#define HUB_DESCRIPTION \"{description}\\0\"\n#define HUB_INTERNAL \"{name}\\0\"\n#define HUB_FILENAME \"{name}.exe\\0\"\n#define HUB_VERSION \"{version}\\0\"\n"
    );
    let rc = header + &std::fs::read_to_string("hub.rc").expect("resource script");
    std::fs::write(&rc_file, rc).unwrap();
    let status = Command::new(sdk_rc())
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg(&rc_file)
        .status()
        .expect("launch Windows SDK rc.exe");
    assert!(status.success(), "compile CaveCodex Hub icons");
    println!("cargo:rustc-link-arg-bin={name}={}", resource.display());
}
fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(new_manifest("CaveCodex.Hub").dpi_awareness(DpiAwareness::System))
            .expect("embed Windows common-controls manifest");
        resources("ControlRoom", "CaveCodex Hub");
        resources("Bridge", "CaveCodex Hub Bridge");
    }
    println!("cargo:rerun-if-changed=hub.rc");
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=build.rs");
}
