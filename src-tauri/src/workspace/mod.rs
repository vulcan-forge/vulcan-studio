pub(crate) mod ai;
mod companion;
mod astra;
mod camera_teleop;
mod app_tools;
pub(crate) mod agent_surface;
mod harness;
pub mod execution;
mod registry;
mod remote_start;
mod voice_session;
#[cfg(debug_assertions)]
mod show_controls;

use axum::{
    extract::{
        ws::{Message, WebSocket},
        WebSocketUpgrade,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::LazyLock, time::Duration};
use vulcan_sdk::client::Connector;

// Share one SDK session per endpoint across previews, recording and commands.
// Workspace authorization and robot selection stay in Studio's registry.
static ROBOTS: LazyLock<Connector> = LazyLock::new(Connector::default);

fn simulator_enabled() -> bool {
    std::env::var("VULCAN_SIMULATOR").as_deref() == Ok("1")
}
fn robots() -> Value {
    robot_catalog(simulator_enabled())
}
fn robot_catalog(simulator: bool) -> Value {
    if !simulator {
        return json!([]);
    }
    json!([
        {"id":"sourccey-01","name":"Sourccey","model":"Mobile manipulator","battery":86,"latency":12,"temperature":38,"signal":96},
        {"id":"atlas-02","name":"Atlas","model":"Research platform","battery":72,"latency":18,"temperature":35,"signal":92}
    ])
}
#[derive(serde::Deserialize)]
struct SocketQuery {
    token: String,
}
#[derive(Clone)]
struct BrowserOrigin(Option<String>);

impl BrowserOrigin {
    fn allows(&self, origin: &str) -> bool {
        matches!(origin, "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost")
            || self.0.as_deref() == Some(origin)
    }
}

async fn upgrade(
    axum::extract::Query(query): axum::extract::Query<SocketQuery>,
    axum::Extension(browser_origin): axum::Extension<BrowserOrigin>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let origin = headers
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !browser_origin.allows(origin) {
        return (StatusCode::FORBIDDEN, "Origin not allowed").into_response();
    }
    let token = query.token;
    if !simulator_enabled() && !registry::browser_allowed(&token) {
        return (StatusCode::UNAUTHORIZED, "Connect a robot workspace first").into_response();
    }
    ws.max_message_size(16 * 1024)
        .on_upgrade(move |socket| session(socket, token))
}
async fn send(socket: &mut WebSocket, value: Value) -> bool {
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .is_ok()
}
async fn session(socket: WebSocket, token: String) {
    let mut connected = HashSet::<String>::new();
    let native = registry::native_owner(&token);
    session_loop(socket, token.clone(), &mut connected).await;
    for id in connected {
        if native {
            execution::detach_workspace(&id).await;
        } else {
            let _ = registry::browser_tool(&token, "disconnect_robot", &json!({"robot_id":id})).await;
        }
    }
}
fn unique_robot<'a>(list: &'a Value, id: &str) -> Option<&'a Value> {
    let mut matches = list.as_array()?.iter().filter(|r| r["id"] == id);
    let robot = matches.next()?;
    matches.next().is_none().then_some(robot)
}

fn matching_robot<'a>(previous: Option<&Value>, current: &'a Value, id: &str) -> Option<&'a Value> {
    let previous = previous?;
    let robot = unique_robot(current, id)?;
    ["bridgeId", "ipAddress", "commandPort", "observationPort", "localId"]
        .iter()
        .all(|key| previous[*key] == robot[*key])
        .then_some(robot)
}

// Keep the first visible rows still while slower responders arrive.
// Endpoints are always taken from the new registry snapshot.
fn order_discovery(previous: &Value, next: &mut Value) {
    let (Some(previous), Some(rows)) = (previous.as_array(), next.as_array_mut()) else { return };
    let order: std::collections::HashMap<_, _> = previous.iter().enumerate()
        .filter_map(|(pos, r)| r["id"].as_str().map(|id| (id, pos)))
        .collect();
    rows.sort_by_key(|r| r["id"].as_str().and_then(|id| order.get(id)).copied().unwrap_or(usize::MAX));
}

fn selected_endpoint(row: &Value, request: &Value) -> bool {
    // The client can reject a stale row, but cannot choose an address.
    request.get("endpoint").is_none_or(|selected| {
        ["bridgeId", "ipAddress", "commandPort", "observationPort"]
            .iter().all(|key| selected[*key] == row[*key])
    })
}

type LanUpdates = tokio::sync::watch::Receiver<Option<Vec<DiscoveredLanRobotHost>>>;

async fn session_loop(mut socket: WebSocket, token: String, connected: &mut HashSet<String>) {
    let demo = simulator_enabled() && !registry::browser_allowed(&token);
    let connection_mode = if demo { "simulator" } else { "bridge" };
    let visible_robots = || {
        if demo {
            robots()
        } else {
            registry::browser_robots(&token)
        }
    };
    let mut discovered = json!([]);
    let mut scan: Option<LanUpdates> = None;
    let mut scan_reported = false;
    let mut stopped = HashSet::<String>::new();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            update = async { scan.as_mut().unwrap().changed().await }, if scan.is_some() => {
                let complete = update.is_err();
                if complete {
                    scan = None;
                } else {
                    let hosts = scan.as_mut().unwrap().borrow_and_update().clone().unwrap_or_default();
                    registry::update_desktop_lan(&token, lan_rows(hosts));
                }
                let mut next = visible_robots();
                if scan_reported { order_discovery(&discovered, &mut next); }
                // A quiet LAN must not prematurely finish a pending bridge search.
                if !complete && next.as_array().is_some_and(Vec::is_empty) { continue; }
                if next == discovered && scan_reported { continue; }
                discovered = next;
                scan_reported = true;
                if !send(&mut socket, json!({"type":"discovered","robots":discovered,"mode":connection_mode})).await { return; }
            }
            _ = tick.tick() => {
                for robot in visible_robots().as_array().unwrap() {
                    if connected.contains(robot["id"].as_str().unwrap()) && !send(&mut socket, json!({"type":"telemetry","robot":robot,"status": if stopped.contains(robot["id"].as_str().unwrap()) {"stopped"} else {"ready"}})).await { return; }
                }
            }
            incoming = socket.recv() => {
                let Some(Ok(message)) = incoming else { return; };
                let Message::Text(text) = message else { continue; };
                let Ok(data) = serde_json::from_str::<Value>(&text) else {
                    if !send(&mut socket, json!({"type":"error","message":"Invalid JSON"})).await { return; }
                    continue;
                };
                let kind = data["type"].as_str().unwrap_or("");
                let request_id = data["requestId"].as_str().unwrap_or("");
                let id = data["robotId"].as_str().unwrap_or("");

                let reply = match kind {
                    "discover" => {
                        if !demo && registry::browser_allowed(&token) {
                            if scan.is_none() {
                                scan_reported = false;
                                scan = Some(start_discovery(token.clone()));
                                continue;
                            }
                            if !scan_reported { continue; }
                        }
                        discovered = visible_robots();
                        json!({"type":"discovered","robots":discovered,"mode":connection_mode})
                    },
                    "connect" => {
                        let previous = unique_robot(&discovered, id)
                            .filter(|row| selected_endpoint(row, &data));
                        let mut current = visible_robots();
                        // Discovery entries expire after 20 seconds. Refresh a stale LAN
                        // selection once and never silently retarget an old Connect button.
                        if !demo && connected.is_empty()
                            && previous.is_some_and(|r| r["bridgeId"] == "desktop-lan")
                            && unique_robot(&current, id).is_none()
                        {
                            let _ = scan_lan(&token).await;
                            current = visible_robots();
                        }
                        let Some(robot) = matching_robot(previous, &current, id) else {
                            let failure = json!({"type":"error","robotId":id,"requestId":request_id,
                                "message":"This robot is no longer available at the discovered address. Scan again and select it."});
                            if !send(&mut socket, failure).await { return; }
                            continue;
                        };
                        let result = if !demo && robot["bridgeId"]=="desktop-lan" { registry::browser_tool(&token,"connect_robot",&json!({"robot_id":id})).await } else if !demo { ai::claim(robot["localId"].as_str().unwrap_or(id)).await.map(|_| json!({})).unwrap_or_else(|error|json!({"error":error})) } else { json!({}) };
                        if result.get("error").is_some() { json!({"type":"error","robotId":id,"requestId":request_id,"message":result["error"]}) }
                        else { connected.insert(id.into()); json!({"type":"connected","robotId":id,"requestId":request_id,"mode":connection_mode}) }
                    },
                    "disconnect" => { if !demo { let _=registry::browser_tool(&token,"disconnect_robot",&json!({"robot_id":id})).await; } connected.remove(id); json!({"type":"disconnected","robotId":id}) },
                    "ping" => json!({"type":"pong"}),
                    "chat" if connected.contains(id) && !demo=>json!({"type":"error","requestId":request_id,"message":"Use an AI connection for workspace chat."}),
                    "chat" if connected.contains(id) => json!({"type":"reply","requestId":request_id,"robotId":id,"message":"I’m connected through the local simulator. You can inspect telemetry, run a system check, or try the manual controls. Natural-language robot execution will arrive with the relay and model integration; this message has not moved the robot."}),
                    "command" if connected.contains(id) && !demo => {
                        let action=data["action"].as_str().unwrap_or("");
                        let name=match action {"stop"=>"stop_robot","inspect"=>"get_robot_observations",_=>""};
                        let result=registry::browser_tool(&token,name,&json!({"robot_id":id})).await;
                        if result.get("error").is_some() { json!({"type":"error","requestId":request_id,"message":result["error"]}) }
                        else { json!({"type":"ack","requestId":request_id,"action":action,"message":result.to_string()}) }
                    },
                    "command" if connected.contains(id) => {
                        let action = data["action"].as_str().unwrap_or("");
                        match action {
                            "stop" => { stopped.insert(id.into()); json!({"type":"ack","requestId":request_id,"action":action,"message":"Simulator stopped. Resume to enable movement controls."}) },
                            "resume" => { stopped.remove(id); json!({"type":"ack","requestId":request_id,"action":action,"message":"Simulator resumed. Manual controls are available."}) },
                            "forward" | "backward" | "left" | "right" | "home" if stopped.contains(id) => json!({"type":"error","requestId":request_id,"message":"Robot is stopped. Resume before moving."}),
                            "forward" | "backward" | "left" | "right" | "home" | "inspect" => json!({"type":"ack","requestId":request_id,"action":action,"message":format!("Simulator acknowledged {action}. No physical robot command was sent.")}),
                            _ => json!({"type":"error","requestId":request_id,"message":"Unsupported action"})
                        }
                    },
                    _ => json!({"type":"error","requestId":request_id,"message":"Connect an available robot before sending requests."})
                };
                if !send(&mut socket, reply).await { return; }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connect_requires_the_same_unambiguous_discovery_target() {
        let row = json!({"id":"a","bridgeId":"desktop-lan","ipAddress":"192.168.1.2","commandPort":5555,"observationPort":5556});
        assert!(matching_robot(Some(&row), &json!([row]), "a").is_some());
        assert!(matching_robot(None, &json!([row]), "a").is_none());
        assert!(matching_robot(Some(&row), &json!([]), "a").is_none());
        assert!(matching_robot(Some(&row), &json!([row,row]), "a").is_none());
        let mut changed = row.clone();
        changed["ipAddress"] = json!("192.168.1.3");
        assert!(matching_robot(Some(&row), &json!([changed]), "a").is_none());
    }
    #[test]
    fn late_responses_preserve_rows_but_never_retarget_clicks() {
        let old = json!({"id":"first","bridgeId":"desktop-lan","ipAddress":"192.168.1.10"});
        let click = json!({"endpoint": old});
        assert!(selected_endpoint(&old, &click));
        let mut next = json!([{"id":"late"},{"id":"first","bridgeId":"desktop-lan","ipAddress":"192.168.1.11"}]);
        order_discovery(&json!([old]), &mut next);
        assert_eq!(next[0]["id"], "first");
        assert_eq!(next[1]["id"], "late");
        assert!(!selected_endpoint(&next[0], &click));
    }

    #[test]
    fn demo_devices_require_explicit_opt_in() {
        assert_eq!(robot_catalog(false), json!([]));
        assert_eq!(robot_catalog(true).as_array().unwrap().len(), 2);
    }
}


/// Credentials live in Rust memory for this app session; never in browser storage.
pub struct DesktopWorkspace {
    companion: companion::Companion,
    origin: String,
    robot_token: String,
    client: reqwest::Client,
}

pub async fn start(dev_origin: Option<String>) -> Result<DesktopWorkspace, String> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|e| format!("Could not start the desktop workspace: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let origin = format!("http://127.0.0.1:{port}");
    let companion = companion::Companion::default();
    let router = Router::new()
        .merge(companion.clone().router(origin.clone()))
        .route("/ws", get(upgrade))
        .nest("/ai", ai::router(origin.clone()))
        .merge(registry::router())
        .layer(axum::Extension(BrowserOrigin(dev_origin)));
    #[cfg(debug_assertions)]
    let router = router.merge(show_controls::routes(port));
    tauri::async_runtime::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("Desktop workspace stopped: {error}");
        }
    });
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(365))
        .build()
        .map_err(|e| e.to_string())?;
    let robot_token = registry::create_workspace()
        .map_err(|_| "Could not create the desktop robot workspace")?;
    registry::trust_native_owner(&robot_token);
    Ok(DesktopWorkspace {
        companion,
        origin,
        robot_token,
        client,
    })
}

#[tauri::command]
pub fn workspace_info(state: tauri::State<'_, DesktopWorkspace>) -> Value {
    let endpoint = state.origin.replacen("http:", "ws:", 1) + "/ws";
    let staging = option_env!("VULCAN_APP_ORIGIN") == Some("https://app.staging.vulcanrobotics.ai");
    json!({"binaryPreview":true,"staging":staging,"origin":state.origin,"endpoint":endpoint,"socketEndpoint":format!("{}?token={}",endpoint,state.robot_token)})
}

#[tauri::command]
#[expect(clippy::too_many_arguments, reason = "Keep the named arguments of the existing Tauri preview command compatible with Studio webviews")]
pub async fn workspace_camera_frame(
    state: tauri::State<'_, DesktopWorkspace>,
    robot_id: String,
    camera: String,
    if_frame_id: String,
    target_fps: Option<u8>,
    h264: Option<bool>,
    after_sample: Option<String>,
    min_interval_ms: Option<u16>,
) -> Result<tauri::ipc::Response, String> {
    let robot = registry::preview_robot(&state.robot_token, &robot_id)?;
    let args = json!({"robot_id":robot_id,"camera":camera,"if_frame_id":if_frame_id});
    let after = after_sample.map(|s| s.parse::<u64>().map_err(|_| "Invalid camera sample.")).transpose()?;
    let packet = execution::binary_preview(&robot, &args, target_fps, after, min_interval_ms.unwrap_or_default().min(500), h264 == Some(true)).await?;
    // Access may have changed while waiting for the next capture.
    if registry::preview_robot(&state.robot_token, &robot_id)?["ipAddress"] != robot["ipAddress"] {
        return Err("Camera target changed.".into());
    }
    Ok(tauri::ipc::Response::new(packet))
}

// Owner-only recording ingress. This cannot send controls or refresh the watchdog.
#[tauri::command]
pub async fn workspace_operator_sample(
    state: tauri::State<'_, DesktopWorkspace>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(jpeg) = request.body() else {
        return Err("Expected binary camera input.".into());
    };
    let header = |name: &str| request.headers().get(name).and_then(|h| h.to_str().ok()).ok_or("Missing recording header.");
    let nonce = header("x-session")?;
    let media = header("x-media-time")?.parse::<f64>().map_err(|_| "Invalid capture time.")?;
    camera_teleop::record_sample(&state.robot_token, nonce, media, jpeg).await
}

/// Native composer only. No web relay, MCP or generic robot tool can open the mic.
#[tauri::command]
pub async fn voice_input(app:tauri::AppHandle, state:tauri::State<'_,DesktopWorkspace>,action:String,body:Value)->Result<Value,String>{
    // WebView timers can be clamped when minimized. Only an active
    // conversation requests these bounded waits, one at a time.
    if action == "motion_wait" {
        let ms = body["ms"].as_u64().unwrap_or(120).clamp(12, 1500);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        return Ok(json!(voice_session::unlocked()));
    }
    if action == "wait" {
        let ms = body["ms"].as_u64().unwrap_or(120).clamp(80, 1500);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        return Ok(Value::Null);
    }
    if action == "session" {
        return Ok(json!({"unlocked":voice_session::unlocked()}));
    }
    workspace_voice(&state.robot_token, app, &action, body).await
}

use remote_start::audio::voice as workspace_voice;

// Explicitly armed by the owner in Packages. Never accept a raw scan, executable
// path, download URL or destination port from an agent or web client.
#[tauri::command]
pub async fn studio_slam(
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopWorkspace>,
    action: String,
    body: Option<Value>,
) -> Result<Value, String> {
    use crate::packages::slam::managed;
    let b = body.unwrap_or_default();
    if action=="stop" {
        managed::stop_instance(b["instance"].as_str()).await?;
        return Ok(json!({"status":"stopped"}));
    }
    if matches!(action.as_str(), "scan" | "start") && b["robot"].is_string() {
        let id = b["robot"].as_str().unwrap_or_default();
        let link = b["epoch"].as_str().ok_or("Select a connected LAN robot.")?;
        let snapshot = registry::browser_tool(&state.robot_token, "get_robot_observations", &json!({"robot_id":id})).await;
        if action == "scan" {
            return managed::submit(&snapshot,id,link,b["instance"].as_str().unwrap_or_default()).await;
        }
        let ip = managed::address(&snapshot,id,link)?;
        return managed::manage(app,&action,Some(id.to_string()),Some(ip)).await;
    }
    managed::manage(app,&action,None,None).await
}

#[tauri::command]
pub async fn workspace_request(
    state: tauri::State<'_, DesktopWorkspace>,
    area: String,
    action: String,
    body: Option<Value>,
) -> Result<Value, String> {
    if area == "robots" && action == "tool"
        && body.as_ref().is_some_and(registry::is_desktop_control)
    {
        return registry::desktop_control(&state.robot_token, body.unwrap_or(Value::Null)).await;
    }
    if area == "robots" && action == "tool"
        && body.as_ref().is_some_and(registry::is_desktop_read)
    {
        return registry::desktop_read(&state.robot_token, body.unwrap_or(Value::Null)).await;
    }
    if area == "robots" && action == "audio" {
        let result = remote_start::audio::run(&state.robot_token, &body.unwrap_or(Value::Null)).await;
        return Ok(match result {
            Ok(value) => json!({"ok":true,"data":value}),
            Err(error) => json!({"ok":false,"data":{"error":error}}),
        });
    }
    if area == "robots" && action == "ssh" {
        return Ok(match remote_start::settings(&state.robot_token,body.unwrap_or(Value::Null)).await {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => json!({"ok":false,"data":{"error":error}}),
        });
    }
    if area == "robots" && action == "start" {
        let result = remote_start::start(&state.robot_token, &body.unwrap_or(Value::Null)).await;
        return Ok(match result {
            Ok(value) => json!({"ok":true,"data":value}),
            Err(error) => json!({"ok":false,"data":{"error":error}}),
        });
    }
    if area == "robots" && action == "companion" {
        let id = body.as_ref().and_then(|v| v["robot"].as_str());
        let data = state.companion.issue(&state.robot_token, id);
        return Ok(json!({"ok":data.get("error").is_none(),"data":data}));
    }
    if area == "camera" {
        let data = camera_teleop::native(&state.robot_token, &action, &body.unwrap_or(Value::Null)).await;
        return Ok(match data {
            Ok(value) => json!({"ok":true,"data":value}),
            Err(error) => json!({"ok":false,"data":{"error":error}}),
        });
    }
    let (method, path) = request_route(&area, &action, body.as_ref())?;
    let mut request = state
        .client
        .request(method, format!("{}{}", state.origin, path))
        .header("x-vulcan-workspace", &state.robot_token)
        .bearer_auth(&state.robot_token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request
        .send()
        .await
        .map_err(|_| "The desktop workspace request failed. Try again.".to_string())?;
    let ok = response.status().is_success();
    let data: Value = response
        .json()
        .await
        .map_err(|_| "The desktop workspace returned an invalid response.".to_string())?;
    Ok(json!({"ok":ok,"data":data}))
}

fn request_route(
    area: &str,
    action: &str,
    body: Option<&Value>,
) -> Result<(reqwest::Method, String), String> {
    use reqwest::Method;
    let route = match (area, action) {
        ("ai", "connection") => (Method::GET, "/ai/connection".into()),
        ("ai", "usage" | "localmodels" | "start" | "complete" | "discover" | "link" | "logout" | "poll" | "status" | "reply" | "connect" | "disconnect" | "default" | "refresh" | "cancel" | "chat") => {
            (Method::POST, format!("/ai/{action}"))
        }
        ("robots", "session") => (Method::GET, "/registry/session".into()),
        ("robots", "pairing" | "tokens" | "tool") => (Method::POST, format!("/registry/{action}")),
        ("robots", "revoke") => (Method::DELETE, "/registry/tokens".into()),
        ("robots", "unpair") => {
            let id = body
                .and_then(|v| v["id"].as_str())
                .filter(|id| {
                    !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
                .ok_or("Invalid bridge ID")?;
            (Method::DELETE, format!("/registry/bridges/{id}"))
        }
        _ => return Err("Unsupported desktop workspace action".into()),
    };
    Ok(route)
}

use crate::modules::robot::services::discovery_service::{DiscoveredLanRobotHost, LanRobotDiscoveryService};

fn lan_rows(hosts: Vec<DiscoveredLanRobotHost>) -> Vec<Value> {
    // Before split version reporting, the native host sent its own version as kiosk_version.
    hosts.into_iter().map(|host| {
                json!({"id":host.device_id.unwrap_or_else(||format!("lan-{}",host.ip_address.replace('.',"-"))),
                    "name":host.nickname.or(host.robot_name).unwrap_or_else(||host.ip_address.clone()),
                    "model":host.robot_type.unwrap_or_else(||"Sourccey".into()),
                    "battery":null,"latency":null,"temperature":host.thermal_data.and_then(|t| t.temperature_celsius),
                    "signal":null,"readOnly":false,"bridgeId":"desktop-lan",
                    "ipAddress":host.ip_address,
                    "runtimeVersion":host.runtime_version.or_else(|| if host.firmware_version.is_none() {host.kiosk_version} else {None}),
                    "firmwareVersion":host.firmware_version,
                    "hostRunning":host.host_running,"commandPort":host.command_port,"observationPort":host.observation_port})
            }).collect()
}

// The socket consumes cumulative lists. A slow reader needs only the newest
// snapshot. No worker can update the registry after its socket goes away.
fn start_discovery(token: String) -> LanUpdates {
    let (tx, rx) = tokio::sync::watch::channel(None);
    tokio::spawn(async move {
        let partial = tx.clone();
        let local = async {
            let hosts = LanRobotDiscoveryService::discover_with_progress(move |hosts| {
                let _ = partial.send(Some(hosts));
            }).await.map(|scan| scan.hosts).unwrap_or_default();
            let _ = tx.send(Some(hosts));
        };
        tokio::select! {
            _ = tx.closed() => {}
            _ = async { tokio::join!(local, registry::refresh_paired_bridges(&token)); } => {}
        }
    });
    rx
}

async fn scan_lan(token: &str) -> Result<(), String> {
    let result = LanRobotDiscoveryService::discover_lan_robots().await;
    let rows = result.as_ref().map(|scan| lan_rows(scan.hosts.clone())).unwrap_or_default();
    registry::update_desktop_lan(token, rows);
    result.map(|_| ())
}

#[cfg(test)]
mod desktop_tests {
    use super::*;
    #[test]
    fn websocket_origin_matches_only_the_configured_dev_server_or_native_app() {
        let preview = BrowserOrigin(Some("http://127.0.0.1:3030".into()));
        assert!(preview.allows("http://127.0.0.1:3030"));
        assert!(preview.allows("tauri://localhost"));
        assert!(preview.allows("http://tauri.localhost"));
        assert!(!preview.allows("http://127.0.0.1:3000"));
        assert!(!preview.allows("https://untrusted.example"));
        assert!(!preview.allows(""));
        assert!(!BrowserOrigin(None).allows("http://127.0.0.1:3030"));
    }
    #[test]
    fn ipc_routes_cannot_escape_registered_operations() {
        assert!(request_route("ai", "chat", None).is_ok());
        assert!(request_route("robots", "unpair", Some(&json!({"id":"bridge-1"}))).is_ok());
        assert!(request_route("robots", "unpair", Some(&json!({"id":"../ai/connect"}))).is_err());
        assert!(request_route("ai", "../registry/workspaces", None).is_err());
        assert!(request_route("unknown", "chat", None).is_err());
    }

    #[tokio::test]
    async fn embedded_workspace_creates_an_authenticated_isolated_session() {
        let workspace = start(None).await.expect("start embedded workspace");
        let session = workspace
            .client
            .get(format!("{}/registry/session", workspace.origin))
            .bearer_auth(&workspace.robot_token)
            .send()
            .await
            .unwrap();
        assert!(session.status().is_success());
        let data: Value = session.json().await.unwrap();
        assert_eq!(data["bridges"], json!([]));
        let rejected = workspace
            .client
            .get(format!("{}/registry/session", workspace.origin))
            .bearer_auth("wrong-session")
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), reqwest::StatusCode::UNAUTHORIZED);
        let ai: Value = workspace
            .client
            .get(format!("{}/ai/connection", workspace.origin))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ai["connected"], false);
        assert!(ai.get("sessionId").is_none());
        registry::update_desktop_lan(
            &workspace.robot_token,
            vec![
                json!({"id":"test-device","name":"Test robot","model":"Sourccey","battery":null,"latency":null,"temperature":null,"signal":null,"readOnly":true}),
            ],
        );
        assert_eq!(
            registry::browser_robots(&workspace.robot_token)
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(registry::browser_robots("wrong-session"), json!([]));
    }
}

/// Checking updates never opens a connection or acquires robot ownership.
pub async fn ensure_update_idle(_app: &tauri::AppHandle) -> Result<(), String> {
    let status = ROBOTS.status(None, false);
    if status["connections"].as_array().is_some_and(|items| items.iter().any(|item| item["control"]["active"] == true)) {
        return Err("Release manual controls before installing a desktop update.".into());
    }
    Ok(())
}
