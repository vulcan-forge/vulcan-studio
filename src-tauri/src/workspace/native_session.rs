//! A verified protocol-3 observation and its dedicated control peer share
//! one epoch. Never select a command endpoint from a webview or telemetry.
mod pull;
mod sample;
use super::{native_camera::Hub, native_control::Control, robot_io::Payload};
use base64::{engine::general_purpose::STANDARD, Engine};
use prost::bytes::Bytes;
use pull::Pull;
use sample::{Sample, IDENTITY};
use serde_json::{json, Value};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

type Result<T> = std::result::Result<T, String>;
const NAMES: [&str; 5] = [
    "front_left",
    "front_bottom",
    "front_right",
    "wrist_left",
    "wrist_right",
];
const FRESH: Duration = Duration::from_millis(750);
const CHANGED: &str = "Robot link changed. Wait for fresh observations and press again.";
const LOST: &str = "Native Kiosk observation link interrupted.";
struct Photo {
    jpeg: Bytes,
    id: uuid::Uuid,
}
type Cameras = [Option<Photo>; 5];
fn token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
fn wall() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64 / 1000.
}

struct Live {
    control: Arc<Control>,
    history: std::collections::VecDeque<(u64, Arc<Sample>)>,
    sample: Arc<Sample>,
    epoch: String,
    received: u64,
    report: Option<(Instant, [bool; 5], bool)>,
}

struct State {
    live: Option<Live>,
    connected_at: f64,
    last_event: Value,
    closed: bool,
}

struct Link {
    ip: Ipv4Addr,
    device: String,
    profile: Value,
    binding: String,
    cameras: Hub,
    state: Mutex<State>,
    restart: tokio::sync::Notify,
}

pub(super) struct Session {
    link: Arc<Link>,
    task: tokio::task::AbortHandle,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

impl Session {
    pub fn matches(&self, args: &Value) -> bool {
        args["deviceId"] == self.link.device
            && args["commandPort"] == 5555
            && args["observationPort"] == 5556
            && args
                .get("expectedProfile")
                .is_none_or(|p| p == &self.link.profile)
    }

    pub async fn connect(ip: Ipv4Addr, args: &Value) -> Result<Option<Self>> {
        if args["commandPort"] != 5555 || args["observationPort"] != 5556 {
            return Ok(None);
        }
        let device = args["deviceId"].as_str().ok_or(IDENTITY)?;
        // Only an unsupported initial capability probe may choose Python.
        // Never downgrade or retry a command once a native session exists.
        let addr = (ip, 5556).into();
        let first = timeout(Duration::from_secs(2), async {
            let mut input = Pull::connect(addr).await?;
            let bytes = input.next().await?;
            Ok::<_, std::io::Error>((input, bytes))
        })
        .await;
        let Ok(Ok((input, bytes))) = first else {
            return Ok(None);
        };
        let Some(sample) = Sample::decode(bytes, device, args.get("expectedProfile"), None)? else {
            return Ok(None);
        };
        let binding = sample::binding(sample.profile(), device)?;
        let link = Arc::new(Link {
            ip,
            device: device.into(),
            profile: sample.profile().clone(),
            binding,
            cameras: Hub::default(),
            restart: tokio::sync::Notify::new(),
            state: Mutex::new(State {
                live: None,
                connected_at: wall(),
                last_event: Value::Null,
                closed: false,
            }),
        });
        let mut input = input;
        let live = link
            .establish(&mut input, sample, (ip, 5560).into())
            .await?;
        link.install(live)?;
        let task = tokio::spawn(link.clone().run(input)).abort_handle();
        Ok(Some(Self { link, task }))
    }

    pub fn close(&self) {
        self.task.abort();
        self.link.retire("disconnected", true);
    }

    // Pin the current epoch before waiting for the operation lock. The
    // actor independently checks every grant and deadline at dispatch.
    pub fn motion_epoch(&self, endpoint: &Value, part: &str) -> Result<String> {
        if !self.matches(endpoint) {
            return Err(IDENTITY.into());
        }
        self.link.motion_epoch(part)
    }

    pub(super) fn subscribe_dataset(
        &self,
        epoch: &str,
        sender: tokio::sync::mpsc::Sender<super::native_camera::Capture>,
    ) -> std::result::Result<super::native_camera::Lease, String> {
        {
            let state = self.link.state.lock().unwrap();
            let live = state.live.as_ref().ok_or(CHANGED)?;
            if live.epoch != epoch || live.sample.observation["telemetry"]["motor_snapshot_ms"].as_u64().is_none() {
                return Err("Five-camera recording requires shared motor timestamps from Kiosk.".into());
            }
        }
        self.link.cameras.subscribe(self.link.ip, epoch, sender)
    }

    pub fn recording_feedback(&self, epoch: &str, target: u64) -> Result<Option<(u64, Value, f64)>> {
        let (stamp, sample) = {
            let state = self.link.state.lock().unwrap();
            let live = state.live.as_ref().ok_or(CHANGED)?;
            let t = &live.sample.observation["telemetry"];
            let owner = &t["control"]["owner"];
            if live.epoch != epoch || live.sample.at.elapsed() >= FRESH
                || !live.control.ready() || live.control.lost()
                || t["control"]["actions_enabled"] != true || !(owner.is_null() || owner == "lan")
                || t["capabilities"]["command_expiry"] != true || t["capabilities"]["stop_motion"] != true {
                return Err(CHANGED.into());
            }
            let Some(pair) = live.history.iter().rev().filter(|(ms,s)| ms.abs_diff(target) <= 50 && s.at.elapsed() < FRESH)
                .min_by_key(|(ms,_)| ms.abs_diff(target)) else { return Ok(None) };
            pair.clone()
        };
        Ok(Some((stamp, sample.observation["state"].clone(), sample.at.elapsed().as_secs_f64())))
    }

    pub fn status(&self, compact: bool) -> Value {
        self.link.status(compact)
    }

    pub async fn request(&self, op: &str, mut args: Value) -> Result<Payload> {
        match op {
            "suspend" => {
                self.link.retire("detached", false);
                self.link.restart.notify_one();
                Ok(Payload::Json(json!({"status":"suspended"})))
            }
            "control" => self.link.command(&args).await.map(Payload::Json),
            "camera" => self.link.camera(&mut args).await,
            _ => Err("Unsupported native robot operation.".into()),
        }
    }
}

impl Link {
    async fn establish(
        &self,
        input: &mut Pull,
        first: Sample,
        endpoint: SocketAddr,
    ) -> Result<Live> {
        let epoch = token();
        let control = Arc::new(Control::at(endpoint, self.binding.clone(), epoch.clone()));
        control.observe(&first.observation, first.at);
        // Require a new observation after the command handshake before
        // making the session available. Never resume a previous lease.
        timeout(Duration::from_millis(1500), async {
            loop {
                let next = input.next().await.map_err(|_| LOST)?;
                let sample = Sample::decode(next, &self.device, Some(&self.profile), Some(&first))?
                    .ok_or(IDENTITY)?;
                if control.lost() {
                    return Err("Kiosk command handshake failed.".into());
                }
                let ready = control.ready();
                control.observe(&sample.observation, sample.at);
                if ready {
                    return Ok(Live {
                        control,
                        history: Default::default(),
                        sample: Arc::new(sample),
                        epoch,
                        received: 1,
                        report: None,
                    });
                }
            }
        })
        .await
        .map_err(|_| "Kiosk command handshake timed out.")?
    }

    fn install(&self, mut live: Live) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(CHANGED.into());
        }
        self.camera_report(&mut live);
        state.live = Some(live);
        Ok(())
    }

    fn camera_report(&self, live: &mut Live) {
        let t = &live.sample.observation["telemetry"];
        if t["capabilities"]["native_camera_v1"] != true {
            if live.report.take().is_some() {
                self.cameras.clear();
            }
            return;
        }
        let flags = NAMES.map(|name| t["cameras"][name]["healthy"] == true);
        let active = t["native_camera_active"] == true;
        if live.report.is_some_and(|(at, old, was_active)| {
            flags == old && was_active == active && at.elapsed() < Duration::from_millis(150)
        }) {
            return;
        }
        live.report = Some((live.sample.at, flags, active));
        let healthy: Vec<_> = NAMES
            .into_iter()
            .zip(flags)
            .filter_map(|(name, ok)| ok.then_some(name))
            .collect();
        self.cameras.report_with_control(
            json!({"ip":self.ip,"epoch":live.epoch,"binding":self.binding,
            "healthy":healthy,"active":active,
            "observed":wall()-live.sample.at.elapsed().as_secs_f64()}),
            live.control.take_network_peak(),
        );
    }

    fn retire(&self, reason: &str, terminal: bool) {
        let mut state = self.state.lock().unwrap();
        state.closed |= terminal;
        if let Some(live) = state.live.take() {
            if reason == "detached" {
                live.control.suspend()
            } else {
                live.control.close()
            }
            self.cameras.clear();
        }
        if !state.closed || reason == IDENTITY {
            state.last_event = json!({"channel":"native","reason":reason,"at":wall()});
        }
    }

    async fn reconnect(&self) -> Result<(Pull, Live)> {
        let mut input = Pull::connect((self.ip, 5556).into())
            .await
            .map_err(|_| LOST)?;
        let next = input.next().await.map_err(|_| LOST)?;
        let first =
            Sample::decode(next, &self.device, Some(&self.profile), None)?.ok_or(IDENTITY)?;
        let live = self
            .establish(&mut input, first, (self.ip, 5560).into())
            .await?;
        Ok((input, live))
    }

    async fn receive(&self, input: &mut Pull) -> Result<()> {
        loop {
            let bytes = timeout(FRESH, input.next())
                .await
                .map_err(|_| "sample_gap")?
                .map_err(|_| LOST)?;
            let previous = {
                let state = self.state.lock().unwrap();
                state.live.as_ref().ok_or(CHANGED)?.sample.clone()
            };
            if previous.at.elapsed() > FRESH {
                return Err("sample_gap".into());
            }
            let sample = Sample::decode(bytes, &self.device, Some(&self.profile), Some(&previous))?
                .ok_or(IDENTITY)?;
            let mut state = self.state.lock().unwrap();
            let live = state.live.as_mut().ok_or(CHANGED)?;
            if live.control.lost() {
                return Err("command_disconnected".into());
            }
            live.control.observe(&sample.observation, sample.at);
            live.sample = Arc::new(sample);
            let t = &live.sample.observation["telemetry"];
            if let Some(ms) = t["motor_snapshot_ms"].as_u64().filter(|_| t["native_camera_active"] == true) {
                if live.history.back().is_some_and(|(last,_)| *last > ms) {
                    live.history.clear();
                }
                if live.history.len() == 12 { live.history.pop_front(); }
                live.history.push_back((ms, live.sample.clone()));
            } else {
                live.history.clear();
            }
            live.received += 1;
            self.camera_report(live);
        }
    }

    async fn run(self: Arc<Self>, mut input: Pull) {
        loop {
            let result = tokio::select! {
                _=self.restart.notified()=>Err(CHANGED.to_owned()),
                result=self.receive(&mut input)=>result,
            };
            drop(input);
            let reason = result.err().unwrap_or_else(|| LOST.into());
            self.retire(&reason, reason == IDENTITY);
            if self.state.lock().unwrap().closed {
                return;
            }
            let mut delay = Duration::from_millis(200);
            loop {
                sleep(delay).await;
                match timeout(Duration::from_secs(3), self.reconnect()).await {
                    Ok(Ok((next, live))) => {
                        if self.install(live).is_err() {
                            return;
                        }
                        input = next;
                        break;
                    }
                    Ok(Err(reason)) if reason == IDENTITY => {
                        self.retire(IDENTITY, true);
                        return;
                    }
                    _ => delay = (delay * 2).min(Duration::from_secs(3)),
                }
            }
        }
    }

    fn motion_epoch(&self, part: &str) -> Result<String> {
        let state = self.state.lock().unwrap();
        let live = state.live.as_ref().ok_or(CHANGED)?;
        if live.sample.at.elapsed() >= FRESH || !live.control.ready() || live.control.lost() {
            return Err(CHANGED.into());
        }
        if !self.profile["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|p| p == part))
        {
            return Err("Operation unavailable for this robot profile.".into());
        }
        Ok(live.epoch.clone())
    }

    async fn command(&self, args: &Value) -> Result<Value> {
        let cmd = &args["control"];
        let control = {
            let state = self.state.lock().unwrap();
            let live = state.live.as_ref().ok_or(CHANGED)?;
            if !matches!(cmd["operation"].as_str(), Some("release" | "stop")) {
                let servo = cmd["operation"] == "servo";
                let max_ms = if servo { 220 } else { 300 };
                if cmd.get("linkEpoch").is_some_and(|v| v != &live.epoch)
                    || live.sample.at.elapsed()
                        >= Duration::from_millis(if servo { 220 } else { 750 })
                    || !live.control.ready()
                    || live.control.lost()
                {
                    return Err(CHANGED.into());
                }
                if let Some(at) = args.get("submittedAtMs") {
                    let age = chrono::Utc::now()
                        .timestamp_millis()
                        .checked_sub(at.as_i64().ok_or(CHANGED)?)
                        .ok_or(CHANGED)?;
                    if !(0..max_ms).contains(&age) {
                        return Err("Input expired. Press again.".into());
                    }
                }
            }
            live.control.clone()
        };
        control
            .command_at(cmd, args.get("submittedAtMs").and_then(Value::as_i64))
            .await
    }

    async fn camera(&self, args: &mut Value) -> Result<Payload> {
        if args["deviceId"] != self.device {
            return Err(IDENTITY.into());
        }
        let epoch = self
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .ok_or(CHANGED)?
            .epoch
            .clone();
        let native = self.cameras.read(args).await?;
        let sample = {
            let state = self.state.lock().unwrap();
            let live = state.live.as_ref().ok_or(CHANGED)?;
            if live.epoch != epoch || live.sample.at.elapsed() >= FRESH {
                return Err(CHANGED.into());
            }
            if let Some(frame) = native {
                return Ok(frame);
            }
            live.sample.clone()
        };
        let i = NAMES
            .iter()
            .position(|&n| args["camera"] == n)
            .ok_or("Unknown camera.")?;
        let photo = sample.photos[i]
            .as_ref()
            .ok_or("Waiting for a full-size camera image.")?;
        let observed = wall() - sample.at.elapsed().as_secs_f64();
        let mut data = json!({"camera":NAMES[i],"observedAt":observed});
        let id = photo.id.simple().to_string();
        let same = args["ifFrameId"] == id;
        if args["ifFrameId"].is_string() {
            data["frameId"] = Value::String(id)
        }
        if same {
            data["unchanged"] = Value::Bool(true)
        }
        let result = if args["binary"] == true {
            let mut body = Vec::with_capacity(256 + if same { 0 } else { photo.jpeg.len() });
            if !same {
                body.extend_from_slice(&photo.jpeg);
                body.push(b'\n')
            }
            serde_json::to_writer(&mut body, &data).map_err(|e| e.to_string())?;
            if same {
                body.push(b'\n')
            }
            Payload::Preview(body)
        } else {
            if !same {
                data["jpegBase64"] = Value::String(STANDARD.encode(&photo.jpeg))
            }
            Payload::Json(data)
        };
        if sample.at.elapsed() >= Duration::from_millis(500) {
            return Err("Camera frame expired.".into());
        }
        if !self
            .state
            .lock()
            .unwrap()
            .live
            .as_ref()
            .is_some_and(|live| live.epoch == epoch && live.sample.photos[i].is_some())
        {
            return Err(CHANGED.into());
        }
        Ok(result)
    }

    fn status(&self, compact: bool) -> Value {
        let state = self.state.lock().unwrap();
        let mut reply = json!({"ipAddress":self.ip,"commandPort":5555,"observationPort":5556,
            "nativeControlPort":5560,"transport":"rust","status":"stale","commandsEnabled":false,
            "mode":"observation-only","commandReady":false,"observationsFresh":false,"observationReady":false,
            "connectedAt":state.connected_at,"lastLinkEvent":state.last_event,"lastInterruption":state.last_event,
            "control":{"active":false},"observation":null,"observationsReceived":0,"protocolVersion":3,
            "jointStreaming":true,"jointTargets":true,"jointWaypoints":true});
        let Some(live) = state.live.as_ref() else {
            return reply;
        };
        let age = live.sample.at.elapsed();
        let ready = live.control.ready() && !live.control.lost();
        let fresh = age < FRESH;
        reply["linkEpoch"] = json!(live.epoch);
        reply["transportEpoch"] = json!(live.epoch);
        reply["control"] = live.control.status();
        reply["commandReady"] = Value::Bool(ready);
        reply["observationReady"] = Value::Bool(true);
        reply["observationsFresh"] = Value::Bool(fresh);
        reply["observationsReceived"] = Value::from(live.received);
        reply["observationAgeSeconds"] = Value::from(age.as_secs_f64());
        reply["lastObservationAt"] = Value::from(wall() - age.as_secs_f64());
        let sample = live.sample.clone();
        drop(state);
        let obs = &sample.observation;
        let t = &obs["telemetry"];
        let host = &t["control"];
        let caps = &t["capabilities"];
        if ready && fresh {
            reply["status"] = json!("connected");
            if host["actions_enabled"] == true
                && (host["owner"].is_null() || host["owner"] == "lan")
                && caps["command_expiry"] == true
                && caps["stop_motion"] == true
            {
                reply["mode"] = json!("manual-ready");
                reply["commandsEnabled"] = Value::Bool(true);
            }
        }
        reply["hostControl"] = host.clone();
        reply["observation"] = if compact {
            json!({"state":obs["state"],"cameras":obs["cameras"],"packetBytes":obs["packetBytes"],
                "interleavedVideo":obs["interleavedVideo"],"telemetry":{"control":host,"capabilities":caps,
                "schema_version":1,"host_time_ms":t["host_time_ms"]}})
        } else {
            obs.clone()
        };
        reply
    }
}
#[cfg(test)]
mod tests;
