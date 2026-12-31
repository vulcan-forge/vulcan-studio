use crate::modules::control::types::configuration::calibration_types::Calibration;
use crate::services::directory::directory_service::DirectoryService;
use std::collections::HashMap;
use std::fs;
pub struct CalibrationService;
impl CalibrationService {
    //----------------------------------------------------------//
    // Calibration Functions
    //----------------------------------------------------------//
    pub fn read_calibration(
        robot_type: &str,
        nickname: &str,
    ) -> Result<(Calibration, bool), String> {
        let calibration_path = DirectoryService::get_robot_calibration_path(
            robot_type,
            &format!("{}.json", nickname),
        )?;

        // Create the calibration directory if it doesn't exist
        if let Some(parent) = calibration_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        // Missing feedback must never be reported as a calibrated robot.
        if !calibration_path.exists() {
            let default_calibration = Self::create_default_calibration(robot_type, nickname);
            return Ok((default_calibration, false));
        }

        // Read and parse the existing calibration file
        let calibration_str = fs::read_to_string(calibration_path).map_err(|e| e.to_string())?;
        let calibration: Calibration = serde_json::from_str(&calibration_str)
            .map_err(|e| format!("Failed to parse calibration file: {}", e))?;
        let calibrated = !calibration.motors.is_empty();
        Ok((calibration, calibrated))
    }

    pub fn write_calibration(
        robot_type: &str,
        nickname: &str,
        calibration: Calibration,
    ) -> Result<(), String> {
        let calibration_path = DirectoryService::get_robot_calibration_path(
            robot_type,
            &format!("{}.json", nickname),
        )?;

        // Create the calibration directory if it doesn't exist
        if let Some(parent) = calibration_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        let calibration_str =
            serde_json::to_string_pretty(&calibration).map_err(|e| e.to_string())?;
        fs::write(calibration_path, calibration_str).map_err(|e| e.to_string())
    }

    pub fn get_calibration_modified_at(
        robot_type: &str,
        nickname: &str,
    ) -> Result<Option<u64>, String> {
        let calibration_path = DirectoryService::get_robot_calibration_path(
            robot_type,
            &format!("{}.json", nickname),
        )?;

        if !calibration_path.exists() {
            return Ok(None);
        }

        let metadata = fs::metadata(calibration_path).map_err(|e| e.to_string())?;
        let modified = metadata.modified().map_err(|e| e.to_string())?;
        let since_epoch = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?;

        Ok(Some(since_epoch.as_millis() as u64))
    }

    pub fn rename_nickname_references(
        old_nickname: &str,
        new_nickname: &str,
    ) -> Result<(), String> {
        let old_name = Self::normalize_nickname(old_nickname);
        let new_name = Self::normalize_nickname(new_nickname);
        if old_name.is_empty() || old_name == new_name {
            return Ok(());
        }

        let cache_dir = DirectoryService::studio_cache_dir()?;
        let calibration_root = cache_dir.join("calibration");
        if !calibration_root.exists() {
            return Ok(());
        }

        let teleoperators_root = calibration_root.join("teleoperators");
        if teleoperators_root.exists() {
            for entry in fs::read_dir(&teleoperators_root).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let source = entry.path().join(format!("{}.json", old_name));
                let target = entry.path().join(format!("{}.json", new_name));
                if source.exists() && !target.exists() {
                    fs::rename(&source, &target).map_err(|e| e.to_string())?;
                }
            }
        }

        let robots_root = calibration_root.join("robots");
        if robots_root.exists() {
            for entry in fs::read_dir(&robots_root).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let source = entry.path().join(format!("{}.json", old_name));
                let target = entry.path().join(format!("{}.json", new_name));
                if source.exists() && !target.exists() {
                    fs::rename(&source, &target).map_err(|e| e.to_string())?;
                }
            }
        }

        Ok(())
    }

    fn normalize_nickname(nickname: &str) -> String {
        nickname.trim().trim_start_matches('@').to_string()
    }

    pub fn create_default_calibration(_robot_type: &str, _nickname: &str) -> Calibration {
        Calibration {
            motors: HashMap::new(),
        }
    }
}

#[cfg(test)]
#[path = "tests/calibration_service_tests.rs"]
mod calibration_service_tests;
