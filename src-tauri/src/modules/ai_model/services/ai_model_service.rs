use crate::modules::ai_model::models::ai_model::{
    ActiveModel as AiModelActiveModel, AiModel, AiModelColumn, Entity as AiModelEntity,
};
use crate::services::directory::directory_service::DirectoryService;
use crate::utils::pagination::{PaginatedResponse, PaginationParameters};
mod download;
use chrono::Utc;
use lazy_static::lazy_static;
use sea_orm::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelFilters {}

pub struct AiModelService {
    connection: DatabaseConnection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiModelSyncResult {
    pub added: usize,
    pub updated: usize,
    pub restored: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiModelDownloadStatus {
    pub running: bool,
    pub repo_id: Option<String>,
    pub model_name: Option<String>,
    pub status: String,
    pub progress: Option<u8>,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub speed_bps: Option<u64>,
    pub stall_seconds: u64,
    pub current_file: Option<String>,
    pub current_file_bytes: Option<u64>,
    pub current_file_total_bytes: Option<u64>,
    pub message: Option<String>,
    pub error: Option<String>,
    pub cancel_requested: bool,
    pub updated_at_epoch_ms: i64,
}

impl Default for AiModelDownloadStatus {
    fn default() -> Self {
        Self {
            running: false,
            repo_id: None,
            model_name: None,
            status: "idle".to_string(),
            progress: None,
            downloaded_bytes: None,
            total_bytes: None,
            speed_bps: None,
            stall_seconds: 0,
            current_file: None,
            current_file_bytes: None,
            current_file_total_bytes: None,
            message: None,
            error: None,
            cancel_requested: false,
            updated_at_epoch_ms: Utc::now().timestamp_millis(),
        }
    }
}

struct AiModelDownloadControl {
    cancel_requested: AtomicBool,
    wake: tokio::sync::Notify,
}

lazy_static! {
    static ref AI_MODEL_DOWNLOAD_STATUS: Mutex<AiModelDownloadStatus> =
        Mutex::new(AiModelDownloadStatus::default());
    static ref AI_MODEL_DOWNLOAD_CONTROL: Mutex<Option<Arc<AiModelDownloadControl>>> =
        Mutex::new(None);
}

impl AiModelService {
    pub fn new(connection: DatabaseConnection) -> Self {
        Self { connection }
    }

    pub fn model_download_status() -> AiModelDownloadStatus {
        AI_MODEL_DOWNLOAD_STATUS
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default()
    }

    pub fn begin_model_download(repo_id: &str, model_name: Option<&str>) -> Result<(), String> {
        if !is_safe_repo_id(repo_id) {
            return Err("Invalid repo_id".to_string());
        }
        if let Some(name) = model_name {
            if !name.trim().is_empty() && !is_safe_model_name(name.trim()) {
                return Err("Invalid model_name".to_string());
            }
        }

        let mut status = AI_MODEL_DOWNLOAD_STATUS
            .lock()
            .map_err(|_| "Model download status is unavailable".to_string())?;
        if status.running {
            let active = status.repo_id.as_deref().unwrap_or("another model");
            return Err(format!("A model download is already running for {active}."));
        }

        *status = AiModelDownloadStatus {
            running: true,
            repo_id: Some(repo_id.to_string()),
            model_name: model_name
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            status: "starting".to_string(),
            progress: Some(0),
            message: Some("Preparing Hugging Face download".to_string()),
            updated_at_epoch_ms: Utc::now().timestamp_millis(),
            ..AiModelDownloadStatus::default()
        };

        let control = Arc::new(AiModelDownloadControl {
            cancel_requested: AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
        });
        *AI_MODEL_DOWNLOAD_CONTROL
            .lock()
            .map_err(|_| "Model download control is unavailable".to_string())? = Some(control);
        Ok(())
    }

    pub fn cancel_model_download() -> Result<(), String> {
        let mut status = AI_MODEL_DOWNLOAD_STATUS
            .lock()
            .map_err(|_| "Model download status is unavailable".to_string())?;
        if !status.running {
            return Err("There is no active model download to cancel.".to_string());
        }
        let control = AI_MODEL_DOWNLOAD_CONTROL
            .lock()
            .map_err(|_| "Model download control is unavailable".to_string())?
            .clone()
            .ok_or_else(|| "Model download control is unavailable".to_string())?;
        status.cancel_requested = true;
        status.status = "cancelling".to_string();
        status.message = Some("Cancelling model download".to_string());
        status.updated_at_epoch_ms = Utc::now().timestamp_millis();
        control.cancel_requested.store(true, Ordering::Release);
        control.wake.notify_one();
        Ok(())
    }

    pub fn finish_model_download(app_handle: &AppHandle, result: &Result<(), String>) {
        if let Ok(mut status) = AI_MODEL_DOWNLOAD_STATUS.lock() {
            if let Ok(mut control) = AI_MODEL_DOWNLOAD_CONTROL.lock() {
                *control = None;
            }
            let cancelled = status.cancel_requested;
            status.running = false;
            status.speed_bps = Some(0);
            status.updated_at_epoch_ms = Utc::now().timestamp_millis();
            match result {
                Ok(()) => {
                    status.status = "completed".to_string();
                    status.progress = Some(100);
                    status.message = Some("Model download complete".to_string());
                    status.error = None;
                }
                Err(_) if cancelled => {
                    status.status = "cancelled".to_string();
                    status.message = Some(
                        "Model download cancelled. Partial files were kept so it can resume later."
                            .to_string(),
                    );
                    status.error = None;
                }
                Err(error) => {
                    status.status = "error".to_string();
                    status.message = Some(error.clone());
                    status.error = Some(error.clone());
                }
            }
            let _ = app_handle.emit("ai-model-download-progress", status.clone());
        }
    }

    //-------------------------------------------------------------------------//
    // Get AI Model by ID
    //-------------------------------------------------------------------------//
    pub async fn get_ai_model(&self, id: String) -> Result<Option<AiModel>, DbErr> {
        AiModelEntity::find_by_id(id)
            .filter(AiModelColumn::DeletedAt.is_null())
            .one(&self.connection)
            .await
    }

    //-------------------------------------------------------------------------//
    // Create AI Model
    //-------------------------------------------------------------------------//
    pub async fn add_ai_model(&self, model: AiModelActiveModel) -> Result<AiModel, DbErr> {
        model.insert(&self.connection).await
    }

    //-------------------------------------------------------------------------//
    // Update AI Model
    //-------------------------------------------------------------------------//
    pub async fn update_ai_model(&self, model: AiModelActiveModel) -> Result<AiModel, DbErr> {
        model.update(&self.connection).await
    }

    //-------------------------------------------------------------------------//
    // Delete AI Model (Soft Delete)
    //-------------------------------------------------------------------------//
    pub async fn delete_ai_model(&self, id: String) -> Result<(), DbErr> {
        let model = AiModelEntity::find_by_id(id).one(&self.connection).await?;

        if let Some(model) = model {
            let mut active: AiModelActiveModel = model.into();
            active.deleted_at = Set(Some(Utc::now()));
            active.updated_at = Set(Some(Utc::now()));
            active.update(&self.connection).await?;
        }

        Ok(())
    }

    //-------------------------------------------------------------------------//
    // Sync AI Models from Cache Directory
    //-------------------------------------------------------------------------//
    pub async fn sync_ai_models_from_cache(&self) -> Result<AiModelSyncResult, DbErr> {
        // Use the same resolver as downloads and the "Open cache" action. Keeping
        // a second, platform-specific reconstruction here caused installed builds
        // to scan a different location as path handling evolved.
        let cache_dir = DirectoryService::get_ai_models_path().map_err(DbErr::Custom)?;
        let model_dirs = list_model_dirs(&cache_dir);

        let mut existing = AiModelEntity::find().all(&self.connection).await?;
        let mut existing_by_path: HashMap<String, AiModel> = HashMap::new();

        for model in existing.drain(..) {
            existing_by_path.insert(model.model_path.clone(), model);
        }

        let mut added = 0;
        let mut updated = 0;
        let mut restored = 0;
        let mut seen_paths: HashSet<String> = HashSet::new();

        for (name, path) in model_dirs {
            seen_paths.insert(path.clone());
            let path_buf = PathBuf::from(&path);
            let model_path_relative = get_model_relative_path(&cache_dir, &path_buf);
            let latest_checkpoint = get_latest_checkpoint(&path_buf);
            if let Some(existing_model) = existing_by_path.get(&path) {
                let mut active: AiModelActiveModel = existing_model.clone().into();
                let mut changed = false;

                if existing_model.name != name {
                    active.name = Set(name.clone());
                    changed = true;
                }
                if existing_model.model_path_relative != model_path_relative {
                    active.model_path_relative = Set(model_path_relative.clone());
                    changed = true;
                }
                if existing_model.latest_checkpoint != latest_checkpoint {
                    active.latest_checkpoint = Set(latest_checkpoint);
                    changed = true;
                }
                if existing_model.deleted_at.is_some() {
                    active.deleted_at = Set(None);
                    changed = true;
                    restored += 1;
                }

                if changed {
                    active.updated_at = Set(Some(Utc::now()));
                    active.update(&self.connection).await?;
                    updated += 1;
                }
            } else {
                let model = AiModelActiveModel::new(
                    name,
                    path,
                    model_path_relative.clone(),
                    latest_checkpoint,
                );
                model.insert(&self.connection).await?;
                added += 1;
            }
        }

        let mut removed = 0;
        for (path, model) in existing_by_path {
            // This scan only owns the current Studio cache. Keep models
            // previously indexed in other directories available.
            if !Path::new(&path).starts_with(&cache_dir) || seen_paths.contains(&path) {
                continue;
            }
            if model.deleted_at.is_none() {
                let mut active: AiModelActiveModel = model.into();
                active.deleted_at = Set(Some(Utc::now()));
                active.updated_at = Set(Some(Utc::now()));
                active.update(&self.connection).await?;
                removed += 1;
            }
        }

        Ok(AiModelSyncResult {
            added,
            updated,
            restored,
            removed,
        })
    }

    //-------------------------------------------------------------------------//
    // Get AI Models Paginated
    //-------------------------------------------------------------------------//
    pub async fn get_ai_models_paginated(
        &self,
        _filters: AiModelFilters,
        pagination: PaginationParameters,
    ) -> Result<PaginatedResponse<AiModel>, DbErr> {
        let page = pagination.page.unwrap_or(1);
        let page_size = pagination.page_size.unwrap_or(20);
        let offset = (page - 1) * page_size;

        let query = AiModelEntity::find().filter(AiModelColumn::DeletedAt.is_null());

        let total = query.clone().count(&self.connection).await? as usize;
        let data = query
            .order_by_desc(AiModelColumn::CreatedAt)
            .offset(offset as u64)
            .limit(page_size as u64)
            .all(&self.connection)
            .await?;

        let total_pages = if page_size == 0 {
            0
        } else {
            total.div_ceil(page_size)
        };

        Ok(PaginatedResponse {
            data,
            total,
            page,
            page_size,
            total_pages,
            has_next: page < total_pages,
            has_previous: page > 1,
        })
    }

    //-------------------------------------------------------------------------//
    // Download AI Model from Hugging Face
    //-------------------------------------------------------------------------//
    pub fn download_ai_model_from_huggingface(
        app_handle: AppHandle,
        repo_id: &str,
        model_name: Option<&str>,
    ) -> Result<(), String> {
        if !is_safe_repo_id(repo_id) {
            return Err("Invalid repo_id".to_string());
        }

        let resolved_name = match model_name {
            Some(name) if !name.trim().is_empty() => name.trim().to_string(),
            _ => repo_id
                .split('/')
                .next_back()
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .ok_or_else(|| "Unable to derive model name from repo_id".to_string())?,
        };

        if !is_safe_model_name(&resolved_name) {
            return Err("Invalid model_name".to_string());
        }

        let use_custom_subdirectory = model_name
            .map(|name| !name.trim().is_empty())
            .unwrap_or(false);
        let model_path = if use_custom_subdirectory {
            DirectoryService::get_ai_model_path(repo_id, &resolved_name)?
        } else {
            DirectoryService::get_ai_model_repository_path(repo_id)?
        };
        let cache = DirectoryService::get_ai_models_path()?;
        let control = AI_MODEL_DOWNLOAD_CONTROL
            .lock()
            .map_err(|_| "Model download control is unavailable".to_string())?
            .clone()
            .ok_or_else(|| "Model download was not initialized".to_string())?;
        let _ = app_handle.emit("ai-model-download-progress", Self::model_download_status());

        // The controller runs this synchronous entry point on spawn_blocking.
        // File writes and hashing never occupy a desktop async executor thread.
        tauri::async_runtime::block_on(download::run(
            repo_id,
            &cache,
            &model_path,
            &control,
            |progress| {
                let snapshot = {
                    let Ok(mut status) = AI_MODEL_DOWNLOAD_STATUS.lock() else {
                        return;
                    };
                    if status.cancel_requested {
                        return;
                    }
                    progress.apply(&mut status);
                    status.clone()
                };
                let _ = app_handle.emit("ai-model-download-progress", snapshot);
            },
        ))
    }
}

fn list_model_dirs(root: &Path) -> Vec<(String, String)> {
    let mut results = Vec::new();
    if !root.exists() {
        return results;
    }

    let mut stack = vec![root.to_path_buf()];
    while let Some(current_dir) = stack.pop() {
        let entries = match std::fs::read_dir(&current_dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }

            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };

            if name.starts_with('.') {
                continue;
            }

            if is_discoverable_model_dir(&path) {
                results.push((name.to_string(), path.to_string_lossy().to_string()));
                continue;
            }

            stack.push(path);
        }
    }

    results.sort_by(|left, right| left.1.cmp(&right.1));
    results
}

fn is_discoverable_model_dir(path: &Path) -> bool {
    if get_latest_checkpoint(path).is_some() {
        return true;
    }

    // A Hugging Face policy snapshot is commonly runnable directly at its root
    // or from a pretrained_model directory, regardless of the host OS.
    path.join("config.json").is_file()
        || path.join("pretrained_model").join("config.json").is_file()
}

fn get_model_relative_path(root: &Path, full_path: &Path) -> Option<String> {
    if let Ok(relative) = full_path.strip_prefix(root) {
        let relative_str = relative.to_string_lossy().to_string();
        if !relative_str.is_empty() {
            return Some(relative_str);
        }
    }
    full_path
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.to_string())
}

fn get_latest_checkpoint(model_dir: &Path) -> Option<i64> {
    let checkpoints_dir = model_dir.join("checkpoints");
    if !checkpoints_dir.is_dir() {
        return None;
    }

    let mut max_step: Option<i64> = None;
    if let Ok(entries) = std::fs::read_dir(checkpoints_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(step) = name.parse::<i64>() else {
                continue;
            };
            max_step = Some(match max_step {
                Some(current) => current.max(step),
                None => step,
            });
        }
    }

    max_step
}

fn is_safe_repo_id(value: &str) -> bool {
    if value.split('/').count() > 2
        || !value.split('/').all(download::safe_component)
        || value.contains("..")
        || value.split('/').any(|part| part.starts_with('.'))
    {
        return false;
    }
    value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' || ch == '/')
}

fn is_safe_model_name(value: &str) -> bool {
    if !download::safe_component(value)
        || value.starts_with('.')
        || value.starts_with('/')
        || value.contains('\\')
        || value.contains("..")
        || value.contains('/')
    {
        return false;
    }
    value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.' || ch == ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset_download_job() {
        *AI_MODEL_DOWNLOAD_STATUS
            .lock()
            .expect("download status lock") = AiModelDownloadStatus::default();
        *AI_MODEL_DOWNLOAD_CONTROL
            .lock()
            .expect("download control lock") = None;
    }

    #[test]
    fn download_job_persists_and_rejects_concurrent_downloads() {
        reset_download_job();

        AiModelService::begin_model_download("vulcan/example-model", None)
            .expect("first download should start");
        let running = AiModelService::model_download_status();
        assert!(running.running);
        assert_eq!(running.repo_id.as_deref(), Some("vulcan/example-model"));
        assert_eq!(running.status, "starting");

        let duplicate = AiModelService::begin_model_download("vulcan/other-model", None);
        assert!(duplicate.is_err());

        AiModelService::cancel_model_download().expect("download should be cancellable");
        let cancelling = AiModelService::model_download_status();
        assert!(cancelling.running);
        assert!(cancelling.cancel_requested);
        assert_eq!(cancelling.status, "cancelling");

        reset_download_job();
    }

    #[test]
    fn download_destination_is_inside_the_sync_cache_path() {
        let cache_path = DirectoryService::get_ai_models_path().expect("model sync cache path");
        let download_path = DirectoryService::get_ai_model_repository_path("vulcan/example-model")
            .expect("model download path");

        assert_eq!(
            download_path,
            cache_path.join("example-model"),
            "downloads must be written beneath the directory scanned by refresh"
        );
    }

    #[test]
    fn discovers_pretrained_model_layout_on_every_platform() {
        let root = std::env::temp_dir().join(format!(
            "vulcan-studio-ai-model-discovery-{}",
            uuid::Uuid::now_v7()
        ));
        let model_dir = root.join("example-model");
        let pretrained_dir = model_dir.join("pretrained_model");
        std::fs::create_dir_all(&pretrained_dir).expect("create test model directory");
        std::fs::write(pretrained_dir.join("config.json"), b"{}").expect("write model config");

        let models = list_model_dirs(&root);
        assert_eq!(
            models,
            vec![(
                "example-model".to_string(),
                model_dir.to_string_lossy().to_string()
            )]
        );

        std::fs::remove_dir_all(&root).expect("remove test model directory");
    }

    #[test]
    fn discovers_hugging_face_snapshot_layout_on_every_platform() {
        let root = std::env::temp_dir().join(format!(
            "vulcan-studio-ai-model-discovery-{}",
            uuid::Uuid::now_v7()
        ));
        let model_dir = root.join("example-model");
        std::fs::create_dir_all(&model_dir).expect("create test model directory");
        std::fs::write(model_dir.join("config.json"), b"{\"type\":\"act\"}")
            .expect("write model config");

        let models = list_model_dirs(&root);
        assert_eq!(
            models,
            vec![(
                "example-model".to_string(),
                model_dir.to_string_lossy().to_string()
            )]
        );

        std::fs::remove_dir_all(&root).expect("remove test model directory");
    }
}
