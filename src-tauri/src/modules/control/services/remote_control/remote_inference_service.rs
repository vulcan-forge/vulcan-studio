use crate::modules::control::controllers::remote_control::remote_inference_controller::RemoteInferenceConfig;
use super::remote_command_utils::validate_rollout_model_path;

pub struct RemoteInferenceService;
impl RemoteInferenceService {
    fn validate_config(config: &RemoteInferenceConfig) -> Result<(), String> {
        if config.nickname.trim().is_empty() {
            return Err("Inference requires a robot nickname.".to_string());
        }
        if config.remote_ip.trim().is_empty() {
            return Err("Inference requires a robot host or IP address.".to_string());
        }
        if config.model_path.trim().is_empty() {
            return Err("Inference requires a model path.".to_string());
        }
        validate_rollout_model_path(&config.model_path)?;
        if config.single_task.trim().is_empty() {
            return Err("Inference requires a task description.".to_string());
        }
        if config.fps <= 0 {
            return Err("Inference requires FPS greater than 0.".to_string());
        }
        if let Some(episode_time_s) = config.episode_time_s {
            if episode_time_s <= 0.0 {
                return Err("Inference duration must be greater than 0 when provided.".to_string());
            }
        }
        if let Some(display_port) = config.display_port {
            if display_port <= 0 {
                return Err(
                    "Inference display port must be greater than 0 when provided.".to_string(),
                );
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> RemoteInferenceConfig {
        RemoteInferenceConfig {
            nickname: "robot-1".to_string(),
            remote_ip: "192.168.1.100".to_string(),
            model_path: "outputs/train/test/checkpoints/last/pretrained_model".to_string(),
            single_task: "Fold the shirt".to_string(),
            fps: 30,
            episode_time_s: Some(60.0),
            display_data: true,
            display_ip: None,
            display_port: None,
            display_compressed_images: false,
        }
    }

    #[test]
    fn validates_remote_inference_config() {
        assert!(RemoteInferenceService::validate_config(&valid_config()).is_ok());

        let mut invalid_fps = valid_config();
        invalid_fps.fps = 0;
        assert_eq!(
            RemoteInferenceService::validate_config(&invalid_fps),
            Err("Inference requires FPS greater than 0.".to_string())
        );
    }

}
