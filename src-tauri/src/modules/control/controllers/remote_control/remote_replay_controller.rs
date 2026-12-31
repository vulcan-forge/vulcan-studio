use crate::modules::control::services::remote_control::remote_replay_service::RemoteReplayService;
use serde::Serialize;
use tauri::command;

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReplayDatasetSummary {
    pub name: String,
    pub repo_id: String,
    pub path: String,
    pub created_at_ms: Option<u64>,
    pub total_episodes: u64,
    pub total_frames: u64,
}

#[command]
pub fn discover_replay_datasets() -> Result<Vec<ReplayDatasetSummary>, String> {
    RemoteReplayService::discover_datasets()
}
