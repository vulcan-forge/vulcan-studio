//! Bounded, event-driven calls from the authenticated native registry into the
//! current Studio view. No polling, HTTP loopback round trip or motion loop here.
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{ipc::Channel, WebviewWindow};
use tokio::sync::oneshot;
use uuid::Uuid;

struct Definition {
    view: String,
    read: bool,
    schema: Value,
}

static DEFINITIONS: LazyLock<Vec<Definition>> = LazyLock::new(|| {
    let catalog: Value =
        serde_json::from_str(include_str!("../../../src/workspace/agent-tools.json"))
            .expect("Studio tool manifest");
    catalog["tools"].as_array().unwrap().iter().map(|t| {
        let read = t["access"] == "read";
        let mut props = Map::new();
        for key in ["required","optional"] {
            for field in t[key].as_array().unwrap() {
                let name = field.as_str().unwrap();
                let spec = &catalog["fields"][name];
                let property = if spec.is_array() {
                    json!({"type":"string","enum":spec})
                } else {
                    json!({"type":"string","maxLength":spec.as_u64().expect("field length")})
                };
                props.insert(name.to_owned(),property);
            }
        }
        Definition {
            view: t["view"].as_str().unwrap().to_owned(),
            read,
            schema: json!({"name":t["name"],"description":t["description"],
              "inputSchema":{"type":"object","additionalProperties":false,"properties":props,"required":t["required"]},
              "annotations":{"readOnlyHint":read,"destructiveHint":!read,"openWorldHint":false}}),
        }
    }).collect()
});

fn definition(name: &str) -> Option<&'static Definition> {
    DEFINITIONS.iter().find(|d| d.schema["name"] == name)
}

pub(super) fn is_read(name: &str) -> bool {
    definition(name).is_some_and(|d| d.read)
}

pub(super) fn is_tool(name: &str) -> bool {
    definition(name).is_some()
}

pub(super) fn tools(control: bool) -> Vec<Value> {
    DEFINITIONS
        .iter()
        .filter(|d| control || d.read)
        .map(|d| d.schema.clone())
        .collect()
}

type Reply = Result<Value, String>;
struct Surface {
    generation: String,
    view: String,
    channel: Channel<Value>,
    pending: HashMap<Uuid, oneshot::Sender<Reply>>,
}
static ACTIVE: Mutex<Option<Surface>> = Mutex::new(None);

fn check(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Only the main Studio window can host agent tools.".into());
    }
    Ok(())
}

#[tauri::command]
pub fn agent_surface_register(
    window: WebviewWindow,
    generation: String,
    view: String,
    channel: Channel<Value>,
) -> Result<(), String> {
    check(&window)?;
    if !matches!(view.as_str(), "workspace" | "simulator") || Uuid::parse_str(&generation).is_err()
    {
        return Err("Invalid Studio view.".into());
    }
    // Dropping the previous senders invalidates pending requests on navigation.
    *ACTIVE.lock().unwrap() = Some(Surface {
        generation,
        view,
        channel,
        pending: HashMap::new(),
    });
    Ok(())
}

#[tauri::command]
pub fn agent_surface_close(window: WebviewWindow, generation: String) -> Result<(), String> {
    check(&window)?;
    let mut slot = ACTIVE.lock().unwrap();
    if slot.as_ref().is_some_and(|s| s.generation == generation) {
        *slot = None;
    }
    Ok(())
}

#[tauri::command]
pub fn agent_surface_reply(
    window: WebviewWindow,
    generation: String,
    request_id: String,
    value: Option<Value>,
    failure: Option<String>,
) -> Result<(), String> {
    check(&window)?;
    finish(&generation, &request_id, value, failure)
}

fn finish(
    generation: &str,
    request_id: &str,
    value: Option<Value>,
    failure: Option<String>,
) -> Result<(), String> {
    let id = Uuid::parse_str(request_id).map_err(|_| "Invalid request ID")?;
    let sender = ACTIVE
        .lock()
        .unwrap()
        .as_mut()
        .filter(|s| s.generation == generation)
        .and_then(|s| s.pending.remove(&id))
        .ok_or("Expired tool call")?;
    let _ = sender.send(match failure {
        Some(error) => Err(error.chars().take(500).collect()),
        None => value.ok_or_else(|| "No Studio response".into()),
    });
    Ok(())
}

struct Pending(Uuid);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(surface) = ACTIVE.lock().unwrap().as_mut() {
            surface.pending.remove(&self.0);
        }
    }
}

fn validate(name: &str, args: &Value, control: bool) -> Result<&'static Definition, String> {
    let d = definition(name).ok_or("Unknown Studio tool")?;
    if !control && !d.read {
        return Err("Workspace control permission required.".into());
    }
    super::execution::validate_schema(&d.schema["inputSchema"], args)?;
    Ok(d)
}

pub(super) async fn execute(name: &str, args: &Value, control: bool) -> Reply {
    let d = validate(name, args, control)?;
    let id = Uuid::new_v4();
    let (tx, rx) = oneshot::channel();
    let channel = {
        let mut slot = ACTIVE.lock().unwrap();
        let s = slot
            .as_mut()
            .ok_or("Open the Studio workspace or simulator first.")?;
        if d.view != "both" && s.view != d.view {
            return Err(format!("Open the Studio {} first.", d.view));
        }
        // Reserve space for stop requests even when a client floods status reads.
        let stop = matches!(name, "fleet_stop" | "simulation_stop");
        if s.pending.len() >= if stop { 36 } else { 32 } {
            return Err("Studio is busy.".into());
        }
        s.pending.insert(id, tx);
        s.channel.clone()
    };
    let _guard = Pending(id);
    let timeout = Duration::from_secs(if name == "fleet_stop" { 8 } else { 3 });
    let expires = (SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + timeout)
        .as_millis() as u64;
    channel
        .send(json!({"id":id,"name":name,"args":args,"expires":expires}))
        .map_err(|_| "Studio view unavailable.")?;
    tokio::time::timeout(timeout, rx)
        .await
        .map_err(|_| "Studio timed out. Check state before retrying.")?
        .map_err(|_| "Studio view changed. Check state before retrying.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn replies_are_scoped_single_use_and_abandoned_calls_are_removed() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let channel = Channel::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(body) = body else {
                panic!("Expected JSON")
            };
            tx.send(serde_json::from_str::<Value>(&body).unwrap())
                .unwrap();
            Ok(())
        });
        *ACTIVE.lock().unwrap() = Some(Surface {
            generation: "current".into(),
            view: "workspace".into(),
            channel,
            pending: HashMap::new(),
        });
        assert!(execute("simulation_get_status", &json!({}), true)
            .await
            .is_err());
        let task = tokio::spawn(async { execute("robots_list", &json!({}), false).await });
        let call = rx.recv().await.unwrap();
        let id = call["id"].as_str().unwrap();
        assert_eq!(call["name"], "robots_list");
        assert!(finish("old", id, Some(json!({})), None).is_err());
        let reply = json!({"robots":[]});
        finish("current", id, Some(reply.clone()), None).unwrap();
        assert_eq!(task.await.unwrap().unwrap(), reply);
        assert!(finish("current", id, None, None).is_err());
        let task = tokio::spawn(async { execute("robots_list", &json!({}), false).await });
        rx.recv().await.unwrap();
        task.abort();
        let _ = task.await;
        assert!(ACTIVE.lock().unwrap().take().unwrap().pending.is_empty());
    }

    #[test]
    fn catalog_is_unique_and_scopes_are_enforced_at_dispatch() {
        let mut names = std::collections::HashSet::new();
        for d in DEFINITIONS.iter() {
            let name = d.schema["name"].as_str().unwrap();
            assert!(names.insert(name));
            assert_eq!(d.read, tools(false).iter().any(|t| t["name"] == name));
            if !d.read {
                assert!(validate(name, &json!({}), false)
                    .err()
                    .unwrap()
                    .contains("permission"));
            }
        }
        assert!(validate("missions_create", &json!({"title":"Inspect"}), true).is_ok());
        assert!(validate(
            "simulation_load_environment",
            &json!({"environment":"https://example.org"}),
            true
        )
        .is_err());
        assert!(validate(
            "fleet_stop",
            &json!({"fleet_name":"Home","url":"file:///bad"}),
            true
        )
        .is_err());
        assert!(validate(
            "simulation_navigate",
            &json!({"robot_id":"sim-1","room":"Office"}),
            true
        )
        .is_ok());
    }
}
