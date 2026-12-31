//! Trusted, app-bundled package catalog. Drivers own installation; manifests never contain commands.
pub mod slam;
pub mod whisper;
use serde_json::{json, Value};
use tauri::Manager;
const CATALOG: &str = include_str!("../../packages/catalog.json");
fn catalog() -> Result<Value, String> {
    let value: Value =
        serde_json::from_str(CATALOG).map_err(|e| format!("Invalid package catalog: {e}"))?;
    if value["schemaVersion"] != 2 {
        return Err("Unsupported package catalog version.".into());
    }
    Ok(value)
}
pub fn model_root(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|p| p.join("packages"))
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn list_packages(app: tauri::AppHandle) -> Result<Value, String> {
    let slam = slam::status().await;
    tauri::async_runtime::spawn_blocking(move || {
        let mut catalog = catalog()?;
        for package in catalog["packages"]
            .as_array_mut()
            .ok_or("Invalid package list")?
        {
            if package["id"] == whisper::ID {
                package["status"] = json!(if !whisper::SUPPORTED {
                    "planned"
                } else if whisper::installed(&model_root(&app)?.join(whisper::ID)) {
                    "installed"
                } else {
                    "available"
                });
                continue;
            }
            if package["id"] == "slam" {
                package["status"] = slam["status"].clone();
                package["connection"] = slam.clone();
                package["managed"] = slam::managed::describe(&model_root(&app)?);
                continue;
            }
            package["status"] = json!("planned");
        }
        Ok(catalog)
    })
    .await
    .map_err(|e| e.to_string())?
}
