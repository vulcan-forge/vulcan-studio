//! Native Universal Robot Connector sessions and the compatibility worker.
use super::native_camera::Hub;
use crate::services::setup::local_setup_service::LocalSetupService;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{oneshot, Mutex},
};

pub(super) enum Payload {
    Json(Value),
    Preview(Vec<u8>),
}
type Reply = oneshot::Sender<Result<Payload, String>>;
struct Worker {
    cameras: Arc<Hub>,
    child: Child,
    reader: tauri::async_runtime::JoinHandle<()>,
    input: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<String, Reply>>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cameras.clear();
    }
}
static WORKER: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
fn worker() -> &'static Mutex<Option<Worker>> {
    WORKER.get_or_init(|| Mutex::new(None))
}

// A camera reply can contain a 1.4 MB base64 string. Transfer ownership
// of the parsed data to the caller without copying it or a LiDAR tree.
fn response_data(mut response: Value) -> Result<Value, String> {
    if response["ok"] == true {
        Ok(response
            .get_mut("data")
            .map(Value::take)
            .unwrap_or(Value::Null))
    } else {
        Err(response["error"]
            .as_str()
            .unwrap_or("Robot operation failed")
            .to_owned())
    }
}

// Consume the body even when a caller timed out. A missing or invalid
// length must stop the worker rather than desynchronize subsequent replies.
async fn read_reply(reader: &mut (impl AsyncBufRead + Unpin)) -> Option<(String, Result<Payload, String>)> {
    let mut line = Vec::new();
    reader.take(1_450_001).read_until(b'\n', &mut line).await.ok()?;
    if line.last() != Some(&b'\n') || line.len() > 1_450_000 {
        return None;
    }
    let response: Value = serde_json::from_slice(&line).ok()?;
    let id = response["id"].as_str()?.to_owned();
    let Some(length) = response.get("binaryBytes") else {
        return Some((id, response_data(response).map(Payload::Json)));
    };
    let size = usize::try_from(length.as_u64()?).ok()?;
    if !(4..=1_048_576).contains(&size) || response["ok"] != true {
        return None;
    }
    // WebCodecs can take ownership directly when the JPEG starts at zero.
    let mut packet = Vec::with_capacity(size + line.len());
    // Append into spare capacity without zeroing every JPEG byte. Never
    // read ahead into another worker reply, even if already buffered.
    let mut body = reader.take(size as u64);
    while packet.len() < size {
        if body.read_buf(&mut packet).await.ok()? == 0 {
            return None;
        }
    }
    if !packet.starts_with(&[0xff, 0xd8]) || !packet.ends_with(&[0xff, 0xd9]) {
        return None;
    }
    packet.push(b'\n');
    serde_json::to_writer(&mut packet, &response["data"]).ok()?;
    Some((id, Ok(Payload::Preview(packet))))
}

async fn spawn(app: &AppHandle) -> Result<Worker, String> {
    let app = app.clone();
    let (uv, script) = tauri::async_runtime::spawn_blocking(move || {
        let root = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("robot-bridge");
        std::fs::create_dir_all(root.join("robot-protocol")).map_err(|e| e.to_string())?;
        for (name, contents) in [
            (
                "worker.py",
                include_str!("../../../scripts/robot_bridge/worker.py"),
            ),
            (
                "connector.py",
                include_str!("../../../scripts/robot_bridge/connector.py"),
            ),
            (
                "preview_demand.py",
                include_str!("../../../scripts/robot_bridge/preview_demand.py"),
            ),
            (
                "robot_control.py",
                include_str!("../../../scripts/robot_bridge/robot_control.py"),
            ),
            (
                "robot-protocol/sourccey_pb2.py",
                include_str!("../../../scripts/robot_bridge/robot-protocol/sourccey_pb2.py"),
            ),
        ] {
            std::fs::write(root.join(name), contents).map_err(|e| e.to_string())?;
        }
        Ok::<_, String>((
            if std::env::var_os("SOURCCEY_ROBOT_PYTHON").is_some() {
                std::path::PathBuf::new()
            } else {
                LocalSetupService::resolve_uv_binary(&app)?
            },
            root.join("worker.py"),
        ))
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut command = if let Some(python) = std::env::var_os("SOURCCEY_ROBOT_PYTHON") {
        Command::new(python)
    } else {
        let mut command = Command::new(uv);
        command.args([
            "run",
            "--isolated",
            "--no-project",
            "--python",
            "3.12",
            "--with",
            "pyzmq>=26,<28",
            "--with",
            "protobuf>=6.31,<7",
            "python",
        ]);
        command
    };
    command
        .args(["-u", "-B"])
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start robot transport: {e}"))?;
    let input = Arc::new(Mutex::new(
        child
            .stdin
            .take()
            .ok_or("Robot transport input is unavailable")?,
    ));
    let output = child
        .stdout
        .take()
        .ok_or("Robot transport output is unavailable")?;
    let pending: Arc<Mutex<HashMap<String, Reply>>> = Arc::new(Mutex::new(HashMap::new()));
    let replies = pending.clone();
    let cameras = Arc::new(Hub::default());
    let links = cameras.clone();
    let reader = tauri::async_runtime::spawn(async move {
        let mut reader = BufReader::with_capacity(64 * 1024, output);
        while let Some((id, result)) = read_reply(&mut reader).await {
            if id == "@camera" {
                if let Ok(Payload::Json(report)) = result {
                    links.report(report);
                }
                continue;
            }
            if let Some(reply) = replies.lock().await.remove(&id) {
                let _ = reply.send(result);
            }
        }
        links.clear();
        for (_, reply) in replies.lock().await.drain() {
            let _ = reply.send(Err("Robot transport stopped. Reconnect the robot.".into()));
        }
    });
    Ok(Worker {
        cameras,
        child,
        reader,
        input,
        pending,
    })
}

pub async fn request(app: &AppHandle, op: &str, args: Value) -> Result<Value, String> {
    match exchange(app, op, args).await? {
        Payload::Json(data) => Ok(data),
        Payload::Preview(_) => Err("Unexpected binary camera reply".into()),
    }
}

pub(super) async fn preview(app: &AppHandle, mut args: Value) -> Result<Vec<u8>, String> {
    args["binary"] = Value::Bool(true);
    match exchange(app, "camera", args).await? {
        Payload::Preview(packet) => Ok(packet),
        Payload::Json(data) if data["unchanged"] == true => {
            let mut header = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
            header.push(b'\n');
            Ok(header)
        }
        Payload::Json(_) => Err("Binary preview unavailable".into()),
    }
}

// The existing execution lifecycle serializes connection changes. Snapshot
// route handles briefly and release the table before any IPC or socket wait.
#[derive(Clone)]
enum Route {
    Native(Arc<super::native_session::Session>),
    Legacy,
}
fn routes() -> &'static std::sync::Mutex<HashMap<std::net::Ipv4Addr, Route>> {
    static ROUTES: OnceLock<std::sync::Mutex<HashMap<std::net::Ipv4Addr, Route>>> = OnceLock::new();
    ROUTES.get_or_init(Default::default)
}

// Read the native cache without a worker request or touching the control channel.
pub(super) fn subscribe_dataset(
    ip: &str,
    epoch: &str,
    sender: tokio::sync::mpsc::Sender<super::native_camera::Capture>,
) -> Result<super::native_camera::Lease, String> {
    let ip = ip.parse::<std::net::Ipv4Addr>().map_err(|_| "Invalid recording target.")?;
    let Some(Route::Native(session)) = routes().lock().unwrap().get(&ip).cloned() else {
        return Err("Recording needs a native LAN session.".into());
    };
    session.subscribe_dataset(epoch, sender)
}

pub(super) fn recording_feedback(ip: &str, epoch: &str, target: u64) -> Result<Option<(u64, Value, f64)>, String> {
    let ip = ip.parse::<std::net::Ipv4Addr>().map_err(|_| "Invalid robot address.")?;
    let Some(Route::Native(session)) = routes().lock().unwrap().get(&ip).cloned() else { return Err("Lost recording session.".into()) };
    session.recording_feedback(epoch, target)
}

pub(super) fn recording_status(ip: &str) -> Option<Value> {
    let ip = ip.parse::<std::net::Ipv4Addr>().ok()?;
    let Route::Native(session) = routes().lock().unwrap().get(&ip).cloned()? else { return None };
    Some(session.status(true))
}

// None selects the existing compatibility status check. A native failure
// is terminal for this input, even if the robot reconnects immediately.
pub(super) fn motion_epoch(ip: &str, endpoint: &Value, part: &str) -> Option<Result<String, String>> {
    let ip = ip.parse::<std::net::Ipv4Addr>().ok()?;
    let route = routes().lock().unwrap().get(&ip).cloned();
    match route {
        Some(Route::Native(session)) => Some(session.motion_epoch(endpoint, part)),
        _ => None,
    }
}

async fn exchange(app: &AppHandle, op: &str, args: Value) -> Result<Payload, String> {
    let address = args["ipAddress"]
        .as_str()
        .and_then(|v| v.parse::<std::net::Ipv4Addr>().ok())
        .filter(|ip| ip.is_private());
    if op == "status" {
        if !args["ipAddress"].is_null() && address.is_none() {
            return Err("Invalid robot address.".into());
        }
        let (sessions, legacy) = {
            let table = routes().lock().unwrap();
            let mut sessions = Vec::new();
            let mut legacy = false;
            for (_, route) in table
                .iter()
                .filter(|(ip, _)| address.is_none_or(|v| v == **ip))
            {
                match route {
                    Route::Native(session) => sessions.push(session.clone()),
                    Route::Legacy => legacy = true,
                }
            }
            (sessions, legacy)
        };
        let compact = args["jointFeedback"] == true;
        let mut connections = Vec::new();
        if legacy {
            if let Payload::Json(mut data) = legacy_exchange(app, op, args).await? {
                if let Some(rows) = data["connections"].as_array_mut() {
                    connections.append(rows)
                }
            }
        }
        connections.extend(sessions.into_iter().map(|s| s.status(compact)));
        let mut result = json!({});
        result["connections"] = Value::Array(connections);
        return Ok(Payload::Json(result));
    }
    let ip = address.ok_or("Use a private robot LAN address.")?;
    let route = {
        let table = routes().lock().unwrap();
        if matches!(op, "connect" | "restore") && table.len() >= 4 && !table.contains_key(&ip) {
            return Err(
                "Disconnect a robot before opening another connection (maximum four).".into(),
            );
        }
        table.get(&ip).cloned()
    };
    if matches!(op, "connect" | "restore") {
        if let Some(Route::Native(session)) = &route {
            if !session.matches(&args) {
                return Err("Robot identity changed. Disconnect and verify the device.".into());
            }
            let status = session.status(false);
            if status["status"] != "connected" {
                return Err("Kiosk unavailable. Disconnect to verify a new session.".into());
            }
            return Ok(Payload::Json(json!({"connection":status})));
        }
        if route.is_none() {
            if let Some(session) = super::native_session::Session::connect(ip, &args).await? {
                let status = session.status(false);
                routes()
                    .lock()
                    .unwrap()
                    .insert(ip, Route::Native(Arc::new(session)));
                return Ok(Payload::Json(json!({"connection":status})));
            }
        }
        let result = legacy_exchange(app, op, args).await?;
        routes().lock().unwrap().insert(ip, Route::Legacy);
        return Ok(result);
    }
    if op == "disconnect" {
        routes().lock().unwrap().remove(&ip);
        if let Some(Route::Native(session)) = route {
            session.close();
            return Ok(Payload::Json(
                json!({"ipAddress":ip,"status":"disconnected","commandsEnabled":false}),
            ));
        }
    } else if let Some(Route::Native(session)) = route {
        return session.request(op, args).await;
    }
    legacy_exchange(app, op, args).await
}

async fn legacy_exchange(app: &AppHandle, op: &str, mut args: Value) -> Result<Payload, String> {
    let binary = op == "camera" && args["binary"] == true;
    let (input, pending, cameras) = {
        let mut guard = worker().lock().await;
        if let Some(current) = guard.as_mut() {
            if current.reader.inner().is_finished()
                || current
                    .child
                    .try_wait()
                    .map_err(|e| e.to_string())?
                    .is_some()
            {
                *guard = None;
            }
        }
        if guard.is_none() {
            if op == "status" {
                return Ok(Payload::Json(json!({"connections":[]})));
            }
            if !matches!(op, "connect" | "restore") {
                return Err("Connect the robot observation link first.".into());
            }
            *guard = Some(spawn(app).await?);
        }
        let current = guard.as_ref().ok_or("Robot transport is unavailable")?;
        (current.input.clone(), current.pending.clone(), current.cameras.clone())
    };
    if matches!(op, "connect" | "restore") {
        args["nativeCamera"] = json!(true);
    } else if op == "camera" {
        // A native wait holds neither the worker lock nor a request slot on
        // the control pipe. Older hosts still use the protocol-3 fallback.
        if let Some(reply) = cameras.read(&mut args).await? {
            return Ok(reply);
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let Value::Object(mut body) = args else {
        return Err("Invalid robot request".into());
    };
    body.insert("id".into(), json!(id));
    body.insert("op".into(), json!(op));
    let (send, receive) = oneshot::channel();
    {
        let mut queue = pending.lock().await;
        if queue.len() >= 32 {
            return Err("Robot transport is busy. Try again.".into());
        }
        queue.insert(id.clone(), send);
    }
    let line = serde_json::to_string(&body).map_err(|e| e.to_string())? + "\n";
    if let Err(error) = input.lock().await.write_all(line.as_bytes()).await {
        pending.lock().await.remove(&id);
        return Err(format!("Robot transport is unavailable: {error}"));
    }
    // First connect may prepare the small transport environment; no ML runtime is installed.
    let deadline = if op == "connect" { 180 } else if binary { 2 } else { 12 };
    let result = tokio::time::timeout(Duration::from_secs(deadline), receive).await;
    pending.lock().await.remove(&id);
    match result {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("Robot transport stopped. Reconnect the robot.".into()),
        Err(_) => Err("Robot transport timed out. Reconnect and check the network.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn binary_frames_do_not_consume_the_next_json_reply() {
        let mut stream = br#"{"id":"preview","ok":true,"binaryBytes":7,"data":{"observedAt":1}}
"#.to_vec();
        let jpeg = [255, 216, 10, 0, 13, 255, 217];
        stream.extend_from_slice(&jpeg);
        stream.extend_from_slice(br#"{"id":"status","ok":true,"data":{"fresh":true}}
"#);
        let mut reader = BufReader::with_capacity(3, stream.as_slice());
        let (id, Ok(Payload::Preview(packet))) = read_reply(&mut reader).await.unwrap() else { panic!() };
        assert_eq!(id, "preview");
        assert_eq!(packet.rsplitn(2, |b| *b == b'\n').nth(1).unwrap(), jpeg);
        assert_eq!(&packet[jpeg.len()..], b"\n{\"observedAt\":1}");
        let (id, Ok(Payload::Json(status))) = read_reply(&mut reader).await.unwrap() else { panic!() };
        assert_eq!(id, "status");
        assert_eq!(status["fresh"], true);
        for size in [0, 3, 7, 1_048_577] {
            let bad = format!("{}\n", json!({"id":"x","ok":true,"binaryBytes":size}));
            assert!(read_reply(&mut bad.as_bytes()).await.is_none());
        }
    }

    #[test]
    fn response_transfers_frame_storage_and_preserves_reply_semantics() {
        let reply = json!({"ok":true,"data":{"jpegBase64":"A".repeat(256 * 1024)}});
        let frame = reply["data"]["jpegBase64"].as_str().unwrap().as_ptr();
        let data = response_data(reply).unwrap();
        assert_eq!(data["jpegBase64"].as_str().unwrap().as_ptr(), frame);
        assert_eq!(response_data(json!({"ok":true})), Ok(Value::Null));
        assert_eq!(
            response_data(json!({"ok":false,"error":"disconnected"})),
            Err("disconnected".to_owned())
        );
        assert_eq!(
            response_data(json!({"data":"ignored"})),
            Err("Robot operation failed".to_owned())
        );
    }
}
