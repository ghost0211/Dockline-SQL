use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest_dir.join("assets").join("icon.ico");
    if !icon.exists() {
        println!("cargo:warning=assets/icon.ico not found; skipping Windows icon embedding");
        return;
    }

    let Some(rc) = find_rc() else {
        println!("cargo:warning=Windows SDK rc.exe not found; skipping Windows icon embedding");
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("dockline.rc");
    let res_path = out_dir.join("dockline.res");

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.5.0".into());
    let numeric_version = version.split(['-', '+']).next().unwrap_or(version.as_str());
    let mut parts = numeric_version
        .split('.')
        .map(|p| p.parse::<u16>().unwrap_or(0));
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    let icon_escaped = icon.to_string_lossy().replace('\\', "\\\\");

    let rc_content = format!(
        r#"1 ICON "{icon_escaped}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Dockline SQL"
            VALUE "FileDescription", "Dockline SQL - Desktop MySQL Client"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "dockline-sql"
            VALUE "OriginalFilename", "dockline-sql.exe"
            VALUE "ProductName", "Dockline SQL"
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

    fs::write(&rc_path, rc_content).expect("write generated dockline.rc");

    let status = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("invoke rc.exe");
    assert!(status.success(), "rc.exe failed with status {status}");

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(path) = Command::new("where").arg("rc.exe").output()
        && path.status.success()
    {
        let stdout = String::from_utf8_lossy(&path.stdout);
        if let Some(first) = stdout.lines().find(|line| !line.trim().is_empty()) {
            let candidate = PathBuf::from(first.trim());
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let base = Path::new(root);
        let Ok(entries) = fs::read_dir(base) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        for ver in versions {
            let candidate = ver.join(arch).join("rc.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}
