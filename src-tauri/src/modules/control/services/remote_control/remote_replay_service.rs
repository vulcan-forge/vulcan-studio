use crate::modules::control::controllers::remote_control::remote_replay_controller::ReplayDatasetSummary;
use crate::services::directory::directory_service::DirectoryService;

pub struct RemoteReplayService;

impl RemoteReplayService {
    pub fn discover_datasets() -> Result<Vec<ReplayDatasetSummary>, String> {
        const MAX_INFO_BYTES: u64 = 1024 * 1024;

        let namespace = DirectoryService::dataset_cache_dir()?.join("vulcan-studio");
        if !namespace.is_dir() {
            return Ok(Vec::new());
        }

        let mut datasets = Vec::new();
        for entry in std::fs::read_dir(&namespace)
            .map_err(|error| format!("Failed to read local Vulcan Studio datasets: {error}"))?
        {
            let entry =
                entry.map_err(|error| format!("Failed to inspect a local dataset: {error}"))?;
            let file_type = entry
                .file_type()
                .map_err(|error| format!("Failed to inspect a local dataset: {error}"))?;
            if !file_type.is_dir() || file_type.is_symlink() {
                continue;
            }

            let name = entry.file_name().to_string_lossy().trim().to_string();
            if name.is_empty() {
                continue;
            }
            let dataset_path = entry.path();
            let info_path = dataset_path.join("meta").join("info.json");
            let Ok(metadata) = std::fs::symlink_metadata(&info_path) else {
                continue;
            };
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > MAX_INFO_BYTES
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&info_path) else {
                continue;
            };
            let Ok(info) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };

            datasets.push(ReplayDatasetSummary {
                repo_id: format!("vulcan-studio/{name}"),
                name,
                path: dataset_path.to_string_lossy().to_string(),
                created_at_ms: metadata
                    .created()
                    .or_else(|_| metadata.modified())
                    .ok()
                    .and_then(|timestamp| timestamp.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|duration| u64::try_from(duration.as_millis()).ok()),
                total_episodes: info
                    .get("total_episodes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                total_frames: info
                    .get("total_frames")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            });
        }

        datasets.sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
        Ok(datasets)
    }
}
