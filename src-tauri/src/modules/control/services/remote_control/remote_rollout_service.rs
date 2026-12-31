use crate::modules::control::controllers::remote_control::remote_rollout_controller::RemoteRolloutConfig;
use super::remote_command_utils::validate_rollout_model_path;

pub struct RemoteRolloutService;
impl RemoteRolloutService {
    fn dataset_robot_slug(nickname: &str) -> String {
        let slug = nickname
            .trim()
            .trim_start_matches('@')
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' {
                    character.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .trim_matches('-')
            .to_string();

        if slug.is_empty() {
            "robot".to_string()
        } else {
            slug
        }
    }

    fn validate_config(config: &RemoteRolloutConfig) -> Result<(), String> {
        if config.nickname.trim().is_empty() {
            return Err("Rollout requires a robot nickname.".to_string());
        }
        if config.remote_ip.trim().is_empty() {
            return Err("Rollout requires a robot host or IP address.".to_string());
        }
        if config.model_path.trim().is_empty() {
            return Err("Rollout requires a model path.".to_string());
        }
        validate_rollout_model_path(&config.model_path)?;
        if config.task.trim().is_empty() {
            return Err("Rollout requires a task description.".to_string());
        }
        if config.duration <= 0.0 {
            return Err("Rollout duration must be greater than 0.".to_string());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> RemoteRolloutConfig {
        RemoteRolloutConfig {
            nickname: "robot-1".to_string(),
            remote_ip: "192.168.1.100".to_string(),
            model_path: "outputs/train/test/checkpoints/last/pretrained_model".to_string(),
            task: "Fold the shirt".to_string(),
            duration: 300.0,
            display_data: false,
            record_data: true,
        }
    }

    #[test]
    fn validates_remote_rollout_config() {
        assert!(RemoteRolloutService::validate_config(&valid_config()).is_ok());

        let mut invalid_duration = valid_config();
        invalid_duration.duration = 0.0;
        assert_eq!(
            RemoteRolloutService::validate_config(&invalid_duration),
            Err("Rollout duration must be greater than 0.".to_string())
        );
    }

    #[test]
    fn creates_safe_dataset_robot_slugs() {
        assert_eq!(
            RemoteRolloutService::dataset_robot_slug("@Robot One!"),
            "robot-one"
        );
        assert_eq!(RemoteRolloutService::dataset_robot_slug("---"), "robot");
    }
}
