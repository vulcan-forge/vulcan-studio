use super::Result;
#[cfg(target_os = "windows")]
pub fn check() -> Result<()> {
    use std::{env, path::PathBuf, process::Command};
    if Command::new("cl").output().is_ok() {
        return Ok(());
    }
    // Standalone toolchains can be present without the Visual Studio installer.
    if let Some(paths) = env::var_os("PATH") {
        if env::split_paths(&paths).any(|dir| dir.join("cl.exe").is_file()) {
            return Ok(());
        }
    }
    if let Some(root) = env::var_os("ProgramFiles") {
        let vs = PathBuf::from(root).join("Microsoft Visual Studio");
        for year in child_dirs(&vs) {
            for edition in child_dirs(&year) {
                for version in child_dirs(&edition.join("VC/Tools/MSVC")) {
                    if version.join("bin/Hostx64/x64/cl.exe").is_file() {
                        return Ok(());
                    }
                }
            }
        }
    }
    let candidates = ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|p| PathBuf::from(p).join("Microsoft Visual Studio/Installer/vswhere.exe"))
        .chain([PathBuf::from("vswhere.exe")]);
    for tool in candidates {
        if Command::new(tool)
            .args([
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ])
            .output()
            .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
        {
            return Ok(());
        }
    }
    Err("Install Visual Studio Build Tools with Desktop development with C++.".into())
}

#[cfg(target_os = "macos")]
pub fn check() -> Result<()> {
    super::run("xcode-select", &["-p"])
        .map_err(|_| "Install Xcode command line tools with xcode-select --install".into())
}

#[cfg(target_os = "linux")]
pub fn check() -> Result<()> {
    for library in [
        "openssl",
        "glib-2.0 >= 2.70",
        "gtk+-3.0",
        "javascriptcoregtk-4.1",
        "libsoup-3.0",
    ] {
        super::run("pkg-config", &["--exists", library])
            .map_err(|_| format!("Missing development package for {library}"))?;
    }
    for (key, minimum) in [("max_user_instances", 1024), ("max_user_watches", 524288)] {
        let value = std::fs::read_to_string(format!("/proc/sys/fs/inotify/{key}")).ok();
        if value
            .and_then(|v| v.trim().parse::<u64>().ok())
            .is_none_or(|v| v < minimum)
        {
            eprintln!(
                "Check fs.inotify.{key} (recommended {minimum}) or use bun tauri dev --no-watch."
            );
        }
    }
    Ok(())
}
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
pub fn check() -> Result<()> {
    Err("Unsupported desktop platform".into())
}

#[cfg(target_os = "windows")]
fn child_dirs(dir: &std::path::Path) -> impl Iterator<Item = std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_dir())
}
