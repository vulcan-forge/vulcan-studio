use crate::utils::windows_process::configure_std_command;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Manager};

pub struct LocalSetupService;

impl LocalSetupService {
    pub fn resolve_uv_binary(app_handle: &AppHandle) -> Result<PathBuf, String> {
        let app_data_dir = app_handle
            .path()
            .app_data_dir()
            .map_err(|e| format!("Failed to get app data directory: {}", e))?;
        Self::ensure_uv_binary(app_handle, &app_data_dir)
    }

    fn find_uv_binary(resource_dir: &Path) -> Option<PathBuf> {
        #[cfg(windows)]
        let candidates = [
            resource_dir.join("resources").join("uv").join("uv.exe"),
            resource_dir.join("uv").join("uv.exe"),
        ];

        #[cfg(not(windows))]
        let candidates = [
            resource_dir.join("resources").join("uv").join("uv"),
            resource_dir.join("uv").join("uv"),
        ];
        candidates.into_iter().find(|path| path.exists())
    }

    fn find_linux_uv_binary(resource_dir: &Path) -> Option<PathBuf> {
        let candidates = [
            resource_dir.join("resources").join("uv").join("uv"),
            resource_dir.join("uv").join("uv"),
        ];
        candidates.into_iter().find(|path| path.exists())
    }

    fn find_binary_in_path(binary_name: &str) -> Option<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(path_var) = std::env::var_os("PATH") {
            candidates.extend(std::env::split_paths(&path_var).map(|dir| dir.join(binary_name)));
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home_path = PathBuf::from(home);
            candidates.push(home_path.join(".local").join("bin").join(binary_name));
            candidates.push(home_path.join(".cargo").join("bin").join(binary_name));
        }
        candidates.push(PathBuf::from("/usr/local/bin").join(binary_name));
        candidates.push(PathBuf::from("/usr/bin").join(binary_name));
        candidates
            .into_iter()
            .find(|path| path.exists() && path.is_file())
    }

    fn is_command_usable(exe: &Path, args: &[&str]) -> bool {
        if !exe.exists() {
            return false;
        }
        let mut command = Command::new(exe);
        command.args(args);
        configure_std_command(&mut command);
        command
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[cfg(unix)]
    fn ensure_executable(path: &Path) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::metadata(path)
            .map_err(|e| format!("Failed to read uv binary permissions: {}", e))?;
        let mut perms = metadata.permissions();
        let mode = perms.mode();
        if mode & 0o111 == 0 {
            perms.set_mode(mode | 0o755);
            fs::set_permissions(path, perms)
                .map_err(|e| format!("Failed to set uv binary executable bit: {}", e))?;
        }
        Ok(())
    }

    #[cfg(not(unix))]
    fn ensure_executable(_path: &Path) -> Result<(), String> {
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn install_uv_macos(install_dir: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(install_dir)
            .map_err(|e| format!("Failed to create uv install directory: {}", e))?;
        let output = Command::new("bash")
            .arg("-lc")
            .arg("curl -LsSf https://astral.sh/uv/install.sh | sh")
            .env("UV_INSTALL_DIR", install_dir)
            .env("UV_NO_PROMPT", "1")
            .output()
            .map_err(|e| format!("Failed to run uv installer: {}", e))?;

        if !output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let mut details = String::new();
            if !stdout.trim().is_empty() {
                details.push_str(&format!("\nstdout: {}", stdout.trim()));
            }
            if !stderr.trim().is_empty() {
                details.push_str(&format!("\nstderr: {}", stderr.trim()));
            }
            return Err(format!(
                "uv installer failed with status: {}{}",
                output.status, details
            ));
        }

        let uv_path = install_dir.join("uv");
        if !uv_path.exists() {
            if let Some(path) = Self::find_binary_in_path("uv") {
                return Ok(path);
            }
            return Err(format!(
                "uv installer did not produce an executable at {}",
                uv_path.display()
            ));
        }

        Self::ensure_executable(&uv_path)?;
        Ok(uv_path)
    }

    fn ensure_uv_binary(app_handle: &AppHandle, app_data_dir: &Path) -> Result<PathBuf, String> {
        let uv_target_dir = app_data_dir.join("bin");
        if cfg!(target_os = "linux") {
            let linux_uv_target = uv_target_dir.join("uv");
            if Self::is_command_usable(&linux_uv_target, &["--version"]) {
                return Ok(linux_uv_target);
            }
            if let Some(system_uv) = Self::find_binary_in_path("uv") {
                if Self::is_command_usable(&system_uv, &["--version"]) {
                    return Ok(system_uv);
                }
            }
            let resource_dir = app_handle
                .path()
                .resource_dir()
                .map_err(|e| format!("Failed to get resource directory: {}", e))?;
            if let Some(uv_source) = Self::find_linux_uv_binary(&resource_dir) {
                fs::create_dir_all(&uv_target_dir)
                    .map_err(|e| format!("Failed to create bin directory: {}", e))?;
                if !linux_uv_target.exists() {
                    fs::copy(&uv_source, &linux_uv_target)
                        .map_err(|e| format!("Failed to copy uv binary: {}", e))?;
                }
                Self::ensure_executable(&linux_uv_target)?;
                if Self::is_command_usable(&linux_uv_target, &["--version"]) {
                    return Ok(linux_uv_target);
                }
            }
            return Err("Linux setup requires a native `uv` binary. Install uv and retry: https://docs.astral.sh/uv/getting-started/installation/".to_string());
        }
        #[cfg(windows)]
        let existing = [uv_target_dir.join("uv.exe"), uv_target_dir.join("uv")]
            .into_iter()
            .find(|path| path.exists());

        #[cfg(not(windows))]
        let existing = [uv_target_dir.join("uv")]
            .into_iter()
            .find(|path| path.exists());
        if let Some(path) = existing {
            #[cfg(unix)]
            {
                Self::ensure_executable(&path)?;
            }
            if Self::is_command_usable(&path, &["--version"]) {
                return Ok(path);
            }
            return Err(format!(
                "Existing uv binary is not usable: {}",
                path.display()
            ));
        }

        let resource_dir = app_handle
            .path()
            .resource_dir()
            .map_err(|e| format!("Failed to get resource directory: {}", e))?;
        if let Some(uv_source) = Self::find_uv_binary(&resource_dir) {
            let uv_file_name = uv_source
                .file_name()
                .ok_or_else(|| "Bundled uv binary has no filename".to_string())?;
            let uv_target = uv_target_dir.join(uv_file_name);
            fs::create_dir_all(&uv_target_dir)
                .map_err(|e| format!("Failed to create bin directory: {}", e))?;
            if !uv_target.exists() {
                fs::copy(&uv_source, &uv_target)
                    .map_err(|e| format!("Failed to copy uv binary: {}", e))?;
            }

            #[cfg(unix)]
            {
                Self::ensure_executable(&uv_target)?;
            }

            return Ok(uv_target);
        }

        if let Some(uv_path) =
            Self::find_binary_in_path(if cfg!(windows) { "uv.exe" } else { "uv" })
        {
            if Self::is_command_usable(&uv_path, &["--version"]) {
                return Ok(uv_path);
            }
        }

        #[cfg(target_os = "macos")]
        {
            if let Ok(uv_path) = Self::install_uv_macos(&uv_target_dir) {
                return Ok(uv_path);
            }
        }

        Err("Bundled uv binary not found for this platform. Install uv or add it to src-tauri/resources/uv.".to_string())
    }
}
