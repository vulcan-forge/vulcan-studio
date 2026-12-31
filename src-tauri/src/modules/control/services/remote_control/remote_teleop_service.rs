use crate::modules::control::controllers::remote_control::remote_teleop_controller::RemoteTeleopConfig;
use std::path::PathBuf;
pub struct RemoteTeleopService;

impl RemoteTeleopService {
    pub fn keyboard_state_path(nickname: &str) -> PathBuf {
        let safe_nickname: String = nickname
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        std::env::temp_dir().join(format!("sourccey-keyboard-{safe_nickname}.json"))
    }

    fn validate_config(config: &RemoteTeleopConfig) -> Result<(), String> {
        if config.nickname.trim().is_empty() {
            return Err("Teleoperation requires a robot nickname.".to_string());
        }
        if config.remote_ip.trim().is_empty() {
            return Err("Teleoperation requires a robot host or IP address.".to_string());
        }
        if config.keyboard.trim().is_empty() {
            return Err("Teleoperation requires a keyboard or input device.".to_string());
        }
        if config.fps <= 0 {
            return Err("Teleoperation requires FPS greater than 0.".to_string());
        }
        Ok(())
    }

}
#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> RemoteTeleopConfig {
        RemoteTeleopConfig {
            nickname: "robot-1".to_string(),
            remote_ip: "192.168.1.100".to_string(),
            left_arm_port: "COM3".to_string(),
            right_arm_port: "COM4".to_string(),
            keyboard: "keyboard".to_string(),
            fps: 30,
            display_data: false,
        }
    }

    #[test]
    fn validates_remote_teleop_start_config() {
        assert!(RemoteTeleopService::validate_config(&valid_config()).is_ok());

        let mut missing_host = valid_config();
        missing_host.remote_ip = "   ".to_string();
        assert_eq!(
            RemoteTeleopService::validate_config(&missing_host),
            Err("Teleoperation requires a robot host or IP address.".to_string())
        );

        let mut invalid_fps = valid_config();
        invalid_fps.fps = 0;
        assert_eq!(
            RemoteTeleopService::validate_config(&invalid_fps),
            Err("Teleoperation requires FPS greater than 0.".to_string())
        );
    }

}
