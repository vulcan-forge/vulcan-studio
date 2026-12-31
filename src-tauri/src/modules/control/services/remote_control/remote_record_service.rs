use super::remote_teleop_service::RemoteTeleopService;
use crate::modules::control::controllers::remote_control::remote_record_controller::{
    RemoteRecordConfig, VrRecordSettings,
};
pub struct RemoteRecordService;

impl RemoteRecordService {
    fn vr_task_path(nickname: &str) -> std::path::PathBuf {
        RemoteTeleopService::keyboard_state_path(nickname).with_extension("vr-task")
    }

    fn write_vr_settings(
        nickname: &str,
        settings: Option<&VrRecordSettings>,
    ) -> Result<(), String> {
        let path = Self::vr_task_path(nickname);
        let pending = path.with_extension("vr-task.pending");
        let validation = settings.map_or(Ok(()), VrRecordSettings::validate);
        // An invalid draft must replace the previous valid settings, so headset
        // Start cannot silently reuse a stale task or episode count.
        let payload = match settings {
            Some(settings) if validation.is_ok() => serde_json::to_vec(settings),
            _ => serde_json::to_vec(&serde_json::json!({ "valid": false })),
        }
        .map_err(|error| error.to_string())?;
        std::fs::write(&pending, payload)
            .map_err(|error| format!("Could not write VR recording settings: {error}"))?;
        std::fs::rename(&pending, &path)
            .map_err(|error| format!("Could not activate VR recording settings: {error}"))?;
        validation
    }

    fn validate_config(config: &RemoteRecordConfig) -> Result<(), String> {
        if config.robot_id.trim().is_empty() {
            return Err("Recording requires a stable robot ID.".to_string());
        }
        if config.nickname.trim().is_empty() {
            return Err("Recording requires a robot nickname.".to_string());
        }
        if config.remote_ip.trim().is_empty() {
            return Err("Recording requires a robot host or IP address.".to_string());
        }
        if config.keyboard.trim().is_empty() {
            return Err("Recording requires a keyboard or input device.".to_string());
        }
        if config.repo_id.trim().is_empty() {
            return Err("Recording requires a dataset repo ID or path.".to_string());
        }
        if config.num_episodes <= 0 {
            return Err(
                "Recording requires the number of episodes to be greater than 0.".to_string(),
            );
        }
        if config.episode_time_s <= 0.0 {
            return Err("Recording requires episode time to be greater than 0.".to_string());
        }
        if config.reset_time_s < 0.0 {
            return Err("Recording requires reset time to be 0 or greater.".to_string());
        }
        if config.single_task.trim().is_empty() {
            return Err("Recording requires a task description.".to_string());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> RemoteRecordConfig {
        RemoteRecordConfig {
            robot_id: "robot-id-1".to_string(),
            nickname: "robot-1".to_string(),
            remote_ip: "192.168.1.100".to_string(),
            left_arm_port: "/dev/ttyACM0".to_string(),
            right_arm_port: "/dev/ttyACM1".to_string(),
            keyboard: "keyboard".to_string(),
            repo_id: "local/robot-1".to_string(),
            name_pattern: "Sourccey-{Task}-{number}-{timestamp}".to_string(),
            num_episodes: 10,
            episode_time_s: 300.0,
            reset_time_s: 5.0,
            single_task: "Fold the shirt".to_string(),
            vr_headset: false,
            display_data: false,
        }
    }

    #[test]
    fn invalid_draft_replaces_previously_valid_settings() {
        let nickname = format!(
            "invalid-draft-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = RemoteRecordService::vr_task_path(&nickname);
        let mut settings = VrRecordSettings {
            repo_id: "local/test".to_string(),
            name_pattern: "Demo-{Task}-{number}-{timestamp}".to_string(),
            num_episodes: 3,
            episode_time_s: 30.0,
            reset_time_s: 15.0,
            single_task: "Fold the shirt".to_string(),
        };
        RemoteRecordService::write_vr_settings(&nickname, Some(&settings)).unwrap();
        let payload: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(payload["num_episodes"], 3);

        RemoteRecordService::write_vr_settings(&nickname, None).unwrap();
        let payload: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(payload, serde_json::json!({ "valid": false }));

        RemoteRecordService::write_vr_settings(&nickname, Some(&settings)).unwrap();
        settings.num_episodes = 0;
        assert!(RemoteRecordService::write_vr_settings(&nickname, Some(&settings)).is_err());
        let payload: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(payload, serde_json::json!({ "valid": false }));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn validates_remote_record_config() {
        assert!(RemoteRecordService::validate_config(&valid_config()).is_ok());

        let mut missing_repo = valid_config();
        missing_repo.repo_id = "   ".to_string();
        assert_eq!(
            RemoteRecordService::validate_config(&missing_repo),
            Err("Recording requires a dataset repo ID or path.".to_string())
        );

        let mut invalid_episode_count = valid_config();
        invalid_episode_count.num_episodes = 0;
        assert_eq!(
            RemoteRecordService::validate_config(&invalid_episode_count),
            Err("Recording requires the number of episodes to be greater than 0.".to_string())
        );

        let mut missing_ports = valid_config();
        missing_ports.left_arm_port = "   ".to_string();
        missing_ports.right_arm_port = "".to_string();
        assert!(RemoteRecordService::validate_config(&missing_ports).is_ok());
    }

}
