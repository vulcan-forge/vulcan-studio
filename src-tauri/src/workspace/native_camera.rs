//! Per-worker, connector-bound Kiosk camera links. Only the validated
//! observation lifecycle can install an endpoint. A webview cannot select one.
mod wire;
use super::robot_io::Payload;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{watch, Notify, Semaphore};

const NAMES: [&str; 5] = [
    "front_left",
    "front_bottom",
    "front_right",
    "wrist_left",
    "wrist_right",
];
const CHANGED: &str = "Camera link changed. Request a new frame.";
const STALE: &str = "Waiting for a fresh camera observation.";

#[derive(Default)]
pub(super) struct Hub(Mutex<HashMap<Ipv4Addr, Arc<Link>>>);

fn wall() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

impl Hub {
    pub fn clear(&self) {
        for (_, link) in self.0.lock().unwrap().drain() {
            link.close();
        }
    }

    // Control-plane notifications are sent on transitions and at most every
    // 150 ms otherwise. Retire the whole cache on epoch or identity change.
    pub fn report(&self, report: Value) {
        let Some(ip) = report["ip"]
            .as_str()
            .and_then(|s| s.parse::<Ipv4Addr>().ok())
        else {
            return;
        };
        if !ip.is_private() {
            return;
        }
        let mut links = self.0.lock().unwrap();
        let binding = report["binding"].as_str().unwrap_or_default();
        let epoch = report["epoch"].as_str().unwrap_or_default();
        let age = wall() - report["observed"].as_f64().unwrap_or_default();
        let valid = report["closed"] != true
            && (-0.05..0.45).contains(&age)
            && binding.split(':').count() == 3
            && binding.split(':').all(|s| {
                (1..=96).contains(&s.len())
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
            && epoch.len() == 32
            && epoch.bytes().all(|c| c.is_ascii_hexdigit());
        let active = report["active"] == true;
        let lost_stream = links.get(&ip).is_some_and(|link| {
            !active
                && link.binding == binding
                && link.epoch == epoch
                && link.state.lock().unwrap().active
        });
        if !valid
            || lost_stream
            || links
                .get(&ip)
                .is_some_and(|l| l.epoch != epoch || l.binding != binding)
        {
            if let Some(link) = links.remove(&ip) {
                link.close();
            }
        }
        if !valid {
            return;
        }
        let link = links.entry(ip).or_insert_with(|| {
            Arc::new(Link::new((ip, 5559).into(), binding.into(), epoch.into()))
        });
        let mut state = link.state.lock().unwrap();
        state.until = Instant::now() + Duration::from_secs_f64(0.55 - age.max(0.));
        if lost_stream {
            // The host has resumed ordinary observations. Let the fallback
            // stabilize instead of rapidly switching paths on a weak link.
            state.retry = Instant::now() + Duration::from_secs(5);
        }
        let transition = active != state.active;
        state.active = active;
        for (i, feed) in state.feeds.iter_mut().enumerate() {
            let healthy = report["healthy"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == NAMES[i]));
            if healthy != feed.healthy || transition {
                feed.healthy = healthy;
                if !healthy {
                    feed.demand = None;
                    feed.latest = None;
                    feed.original = None;
                }
                feed.signal.send_replace(());
            }
        }
        // Claim the already connected observation stream in idle mode.
        // A dashboard without visible tiles then receives no camera bytes.
        if state.task.is_none() && !active && state.retry <= Instant::now() {
            link.start(&mut state);
        }
    }

    pub async fn read(&self, args: &mut Value) -> Result<Option<Payload>, String> {
        let Some(ip) = args["ipAddress"]
            .as_str()
            .and_then(|s| s.parse::<Ipv4Addr>().ok())
        else {
            return Ok(None);
        };
        let link = self.0.lock().unwrap().get(&ip).cloned();
        let Some(link) = link else { return Ok(None) };
        if link.binding.split(':').next() != args["deviceId"].as_str() {
            return Err(CHANGED.into());
        }
        args["requiredEpoch"] = json!(link.epoch);
        link.read(args).await
    }
}

struct Link {
    endpoint: SocketAddr,
    binding: String,
    epoch: String,
    state: Mutex<State>,
    readers: Semaphore,
    wake: Notify,
}

struct State {
    closed: bool,
    active: bool,
    until: Instant,
    retry: Instant,
    task: Option<tokio::task::AbortHandle>,
    feeds: [Feed; 5],
}

struct Feed {
    healthy: bool,
    demand: Option<(u8, Instant)>,
    latest: Option<Arc<Frame>>,
    original: Option<Arc<Frame>>,
    signal: watch::Sender<()>,
}

struct Frame {
    sample: u64,
    captured: Instant,
    error_ms: f64,
    jpeg: Arc<Vec<u8>>,
    id: String,
}

impl State {
    fn live(&self) -> bool {
        !self.closed && self.until > Instant::now()
    }
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        for f in &mut self.feeds {
            f.latest = None;
            f.original = None;
            f.signal.send_replace(());
        }
    }
}

impl Link {
    fn new(endpoint: SocketAddr, binding: String, epoch: String) -> Self {
        Self {
            endpoint,
            binding,
            epoch,
            readers: Semaphore::new(32),
            wake: Notify::new(),
            state: Mutex::new(State {
                closed: false,
                active: false,
                until: Instant::now(),
                retry: Instant::now(),
                task: None,
                feeds: std::array::from_fn(|_| Feed {
                    healthy: false,
                    demand: None,
                    latest: None,
                    original: None,
                    signal: watch::channel(()).0,
                }),
            }),
        }
    }

    fn start(self: &Arc<Self>, state: &mut State) {
        let link = self.clone();
        state.task = Some(
            tokio::spawn(async move {
                let _ = wire::run(&link).await;
                let mut state = link.state.lock().unwrap();
                state.task = None;
                state.retry = Instant::now() + Duration::from_secs(5);
                state.stop();
            })
            .abort_handle(),
        );
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.stop();
    }

    fn rates(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        if !state.live() {
            return None;
        }
        let now = Instant::now();
        let rates: Vec<_> = state
            .feeds
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let (rate, until) = f.demand?;
                (f.healthy && now < until).then(|| format!("{}:{rate}", NAMES[i]))
            })
            .collect();
        Some(if rates.is_empty() {
            // No one is viewing. Release image buffers as the Kiosk pauses.
            for feed in &mut state.feeds {
                feed.latest = None;
                feed.original = None;
            }
            "-".into()
        } else {
            rates.join(",")
        })
    }

    fn publish(
        &self,
        index: usize,
        sample: u64,
        captured: Instant,
        error_ms: f64,
        preview: bool,
        jpeg: Vec<u8>,
    ) {
        let mut state = self.state.lock().unwrap();
        if !state.live() {
            return;
        }
        let f = &mut state.feeds[index];
        if !f.healthy {
            return;
        }
        let previous = if preview { &f.latest } else { &f.original };
        if previous.as_ref().is_some_and(|v| v.sample >= sample) {
            return;
        }
        let (id, jpeg) = if let Some(same) = previous.as_ref().filter(|v| *v.jpeg == jpeg) {
            (same.id.clone(), same.jpeg.clone())
        } else {
            (uuid::Uuid::new_v4().simple().to_string(), Arc::new(jpeg))
        };
        let frame = Arc::new(Frame {
            sample,
            captured,
            error_ms,
            jpeg,
            id,
        });
        if !preview {
            f.original = Some(frame.clone());
        }
        if f.latest.as_ref().is_none_or(|v| v.sample < sample) {
            f.latest = Some(frame);
        }
        f.signal.send_replace(());
    }

    async fn read(self: &Arc<Self>, args: &Value) -> Result<Option<Payload>, String> {
        let _permit = self
            .readers
            .try_acquire()
            .map_err(|_| "Too many active camera reads.")?;
        let index = NAMES
            .iter()
            .position(|&name| args["camera"] == name)
            .ok_or("Unknown native camera.")?;
        let binary = args["binary"] == true;
        let after = args["afterSample"].as_u64();
        let delay = args["minIntervalMs"].as_u64().unwrap_or_default().min(500);
        let begin = Instant::now();
        let mut changed = {
            let mut state = self.state.lock().unwrap();
            if !state.live() {
                return Err(CHANGED.into());
            }
            if !state.feeds[index].healthy {
                return Err(STALE.into());
            }
            if state.retry > begin {
                return if state.active {
                    Err(STALE.into())
                } else {
                    Ok(None)
                };
            }
            let idle = !state
                .feeds
                .iter()
                .any(|f| f.healthy && f.demand.is_some_and(|(_, until)| until > begin));
            let demand = &mut state.feeds[index].demand;
            // A still or approved snapshot also needs an original on wake.
            if binary || demand.is_none_or(|(_, until)| until <= begin) {
                let rate = args["targetFps"].as_u64().unwrap_or(5).clamp(1, 15) as u8;
                *demand = Some((rate, begin + Duration::from_millis(1500)));
            }
            if state.task.is_none() {
                self.start(&mut state);
            } else if idle {
                self.wake.notify_one();
            }
            state.feeds[index].signal.subscribe()
        };
        // One outstanding read per tile. During the pacing interval captures
        // overwrite the slot, then the reader takes the newest one or sleeps.
        if delay != 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let deadline = tokio::time::Instant::from_std(begin + Duration::from_millis(1200));
        loop {
            changed.borrow_and_update();
            let frame = {
                let state = self.state.lock().unwrap();
                if !state.live() {
                    return Err(CHANGED.into());
                }
                if state.task.is_none() {
                    return if state.active {
                        Err(STALE.into())
                    } else {
                        Ok(None)
                    };
                }
                let f = &state.feeds[index];
                if !f.healthy {
                    return Err(STALE.into());
                }
                let current = if binary { &f.latest } else { &f.original };
                current
                    .as_ref()
                    .filter(|frame| {
                        state.active
                            && after.is_none_or(|last| frame.sample > last)
                            && frame.captured.elapsed().as_secs_f64() * 1000. + frame.error_ms
                                < 500.
                    })
                    .cloned()
            };
            if let Some(frame) = frame {
                let reply = frame.reply(index, args, begin.elapsed());
                let state = self.state.lock().unwrap();
                if !state.live()
                    || !state.active
                    || !state.feeds[index].healthy
                    || state.task.is_none()
                {
                    return Err(CHANGED.into());
                }
                if frame.captured.elapsed().as_secs_f64() * 1000. + frame.error_ms >= 500. {
                    return Err(STALE.into());
                }
                return Ok(Some(reply));
            }
            if tokio::time::timeout_at(deadline, changed.changed())
                .await
                .is_err()
            {
                return Err(STALE.into());
            }
        }
    }
}

impl Frame {
    fn reply(&self, index: usize, args: &Value, wait: Duration) -> Payload {
        let binary = args["binary"] == true;
        let mut data = json!({"camera":NAMES[index],
            "observedAt":wall()-self.captured.elapsed().as_secs_f64()});
        let unchanged = args["ifFrameId"] == self.id;
        if args["ifFrameId"].is_string() {
            data["frameId"] = json!(self.id);
        }
        if unchanged {
            data["unchanged"] = json!(true);
        }
        if binary {
            data["eventDriven"] = json!(true);
            data["sampleId"] = json!(self.sample.to_string());
            data["clockErrorMs"] = json!(self.error_ms);
            data["waitMs"] = json!(wait.as_secs_f64() * 1000.);
            let mut body = Vec::with_capacity(384 + if unchanged { 0 } else { self.jpeg.len() });
            serde_json::to_writer(&mut body, &data).expect("camera metadata");
            body.push(b'\n');
            if !unchanged {
                body.extend_from_slice(&self.jpeg);
            }
            Payload::Preview(body)
        } else {
            if !unchanged {
                data["jpegBase64"] = Value::String(STANDARD.encode(self.jpeg.as_slice()));
            }
            Payload::Json(data)
        }
    }
}

#[cfg(test)]
mod tests;
