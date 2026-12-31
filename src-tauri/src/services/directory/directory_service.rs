use crate::services::environment::build_service::BuildService;
use lazy_static::lazy_static;
use std::path::PathBuf;
use std::sync::Mutex;

lazy_static! {
    static ref PROJECT_ROOT_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);
}

pub struct DirectoryService;

impl DirectoryService {
    fn validate_path_segment<'a>(segment: &'a str, field_name: &str) -> Result<&'a str, String> {
        let value = segment.trim();
        if value.is_empty() {
            return Err(format!("{} cannot be empty", field_name));
        }
        if value == "." || value == ".." {
            return Err(format!(
                "Invalid {}: relative path segment is not allowed",
                field_name
            ));
        }
        if value.contains('/') || value.contains('\\') || value.contains('\0') {
            return Err(format!(
                "Invalid {}: path separators and null bytes are not allowed",
                field_name
            ));
        }
        if cfg!(windows) && value.contains(':') {
            return Err(format!(
                "Invalid {}: ':' is not allowed in path segments",
                field_name
            ));
        }
        Ok(value)
    }

    pub fn set_project_root_override(root: PathBuf) {
        let mut guard = PROJECT_ROOT_OVERRIDE.lock().unwrap();
        *guard = Some(root);
    }

    //------------------------------------------------------------//
    pub fn get_current_dir() -> Result<PathBuf, String> {
        match BuildService::is_dev_mode() {
            true => Self::get_current_dir_dev(),
            false => Self::get_current_dir_production(),
        }
    }

    pub fn get_current_dir_dev() -> Result<PathBuf, String> {
        let current_dir = std::env::current_dir()
            .map_err(|e| format!("Failed to get current directory: {}", e))?
            .parent()
            .ok_or("Failed to get parent directory")?
            .to_path_buf();
        Ok(current_dir)
    }

    pub fn get_current_dir_production() -> Result<PathBuf, String> {
        // Production build: prefer override (e.g., bundled resources), but fall back if invalid.
        let mut tried: Vec<String> = Vec::new();

        if let Some(override_root) = PROJECT_ROOT_OVERRIDE.lock().unwrap().clone() {
            tried.push(override_root.to_string_lossy().to_string());
            if override_root.is_dir() {
                return Ok(override_root);
            }
        }

        if let Ok(env_root) = std::env::var("SOURCCEY_PROJECT_ROOT") {
            let env_root = env_root.trim().to_string();
            if !env_root.is_empty() {
                let env_path = PathBuf::from(&env_root);
                tried.push(env_root);
                if env_path.is_dir() {
                    return Ok(env_path);
                }
            }
        }

        Err(format!(
            "Project root not found. Checked: {:?}. \
            Set SOURCCEY_PROJECT_ROOT to override.",
            tried
        ))
    }

    pub fn dataset_cache_dir() -> Result<PathBuf, String> {
        let home_dir = dirs::home_dir().ok_or("Could not determine home directory")?;
        Ok(home_dir.join(".cache").join("huggingface").join("lerobot"))
    }

    pub fn studio_cache_dir() -> Result<PathBuf, String> {
        let home_dir = dirs::home_dir().ok_or("Could not determine home directory")?;
        Ok(home_dir.join(".cache").join("vulcan-studio"))
    }

    pub fn get_robot_calibration_path(robot_type: &str, filename: &str) -> Result<PathBuf, String> {
        let safe_robot_type = Self::validate_path_segment(robot_type, "robot_type")?;
        let safe_filename = Self::validate_path_segment(filename, "filename")?;
        let cache_dir = Self::studio_cache_dir()?;
        Ok(cache_dir
            .join("calibration")
            .join("robots")
            .join(safe_robot_type)
            .join(safe_filename))
    }

    //------------------------------------------------------------//
    // Configuration Directory Functions
    //------------------------------------------------------------//
    pub fn get_robot_config_path(nickname: &str) -> Result<PathBuf, String> {
        let safe_nickname = Self::validate_path_segment(nickname, "nickname")?;
        let cache_dir = Self::studio_cache_dir()?;
        Ok(cache_dir.join(safe_nickname).join("config.json"))
    }

    pub fn get_remote_config_path(nickname: &str) -> Result<PathBuf, String> {
        let safe_nickname = Self::validate_path_segment(nickname, "nickname")?;
        let cache_dir = Self::studio_cache_dir()?;
        Ok(cache_dir
            .join(safe_nickname)
            .join("remote_config.json"))
    }
    //------------------------------------------------------------//
    // AI Models Directory Functions
    //------------------------------------------------------------//
    pub fn get_ai_models_path() -> Result<PathBuf, String> {
        let cache_dir = Self::studio_cache_dir()?;
        Ok(cache_dir.join("ai_models"))
    }

    pub fn get_ai_model_repository_path(repo_id: &str) -> Result<PathBuf, String> {
        let cache_dir = Self::get_ai_models_path()?;
        let repo_folder_name = repo_id
            .split('/')
            .filter(|segment| !segment.trim().is_empty())
            .next_back()
            .unwrap_or(repo_id)
            .trim();
        let safe_repo_folder_name = Self::validate_path_segment(repo_folder_name, "repo_id")?;
        Ok(cache_dir.join(safe_repo_folder_name))
    }

    pub fn get_ai_model_path(repo_id: &str, name: &str) -> Result<PathBuf, String> {
        let safe_name = Self::validate_path_segment(name, "model_name")?;
        let cache_dir = Self::get_ai_model_repository_path(repo_id)?;
        Ok(cache_dir.join(safe_name))
    }
}
