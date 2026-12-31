use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RemoteInferenceConfig {
    pub nickname: String,
    pub remote_ip: String,
    pub model_path: String,
    pub single_task: String,
    pub fps: i32,
    pub episode_time_s: Option<f64>,
    pub display_data: bool,
    pub display_ip: Option<String>,
    pub display_port: Option<i32>,
    pub display_compressed_images: bool,
}
