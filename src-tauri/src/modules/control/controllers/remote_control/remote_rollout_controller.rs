use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RemoteRolloutConfig {
    pub nickname: String,
    pub remote_ip: String,
    pub model_path: String,
    pub task: String,
    pub duration: f64,
    #[serde(default)]
    pub display_data: bool,
    #[serde(default = "default_true")]
    pub record_data: bool,
}
