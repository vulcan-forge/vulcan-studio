//! Per-worker, connector-bound Kiosk camera links. Only the validated
//! observation lifecycle can install an endpoint. A webview cannot select one.
mod analysis;
mod congestion;
mod wire;
use super::robot_io::Payload;
use base64::{engine::general_purpose::STANDARD, Engine};
use congestion::{Congestion, Delay};
use serde::{Serialize, Serializer};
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
        self.report_with_control(report, Duration::ZERO);
    }

    pub fn report_with_control(&self, report: Value, control_delay: Duration) {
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
                    feed.network_fps = None;
                    feed.clear_images();
                }
                feed.signal.send_replace(());
            }
        }
        if !control_delay.is_zero() && state.feedback(Instant::now(), Delay::Control(control_delay))
        {
            link.wake.notify_one();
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

pub(super) type Capture = (usize, u64, Arc<Vec<u8>>);
pub(super) struct Lease(Arc<Link>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().dataset.take();
        self.0.wake.notify_one();
    }
}
impl Hub {
    pub(super) fn subscribe(
        &self,
        ip: Ipv4Addr,
        epoch: &str,
        sender: tokio::sync::mpsc::Sender<Capture>,
    ) -> Result<Lease, String> {
        let link = self.0.lock().unwrap().get(&ip).cloned().ok_or(CHANGED)?;
        let mut state = link.state.lock().unwrap();
        if link.epoch != epoch
            || !state.live()
            || !state.active
            || state.task.is_none()
            || state.feeds.iter().any(|f| !f.healthy)
        {
            return Err(CHANGED.into());
        }
        if !state.supports_dataset {
            return Err("Five-camera recording requires a compatible Kiosk release.".into());
        }
        if state.dataset.is_some() {
            return Err("Camera recording already active.".into());
        }
        state.dataset = Some(sender);
        drop(state);
        link.wake.notify_one();
        Ok(Lease(link))
    }
}

struct State {
    supports_dataset: bool,
    dataset_pacing: bool,
    dataset: Option<tokio::sync::mpsc::Sender<Capture>>,
    closed: bool,
    active: bool,
    until: Instant,
    retry: Instant,
    task: Option<tokio::task::AbortHandle>,
    feeds: [Feed; 5],
    network: Congestion,
}

enum Body {
    Image(Arc<Vec<u8>>),
    Repeat(u64),
}

#[derive(Default)]
struct Cadence {
    last: Option<Instant>,
    period: u64,
    stable: u8,
}
impl Cadence {
    fn observe(&mut self, now: Instant) {
        let Some(prev) = self.last.replace(now) else {
            return;
        };
        let delta = now.saturating_duration_since(prev).as_millis() as u64;
        if !(25..=350).contains(&delta) || self.period.abs_diff(delta) > self.period / 6 {
            self.period = delta.min(350);
            self.stable = 0;
        } else {
            self.period = (self.period * 3 + delta + 2) / 4;
            self.stable = self.stable.saturating_add(1);
        }
    }
    fn imminent(&self, now: Instant) -> Option<Duration> {
        let wait = (self.last? + Duration::from_millis(self.period)).checked_duration_since(now)?;
        (self.stable >= 3 && wait <= Duration::from_millis(5))
            .then_some(wait + Duration::from_millis(1))
    }
}
#[test]
fn predict_only_regular_imminent_frames() {
    let start = Instant::now();
    let mut cadence = Cadence::default();
    for i in 0..5 {
        cadence.observe(start + Duration::from_millis(66 * i));
    }
    assert!(cadence
        .imminent(start + Duration::from_millis(326))
        .is_some());
    assert!(cadence
        .imminent(start + Duration::from_millis(340))
        .is_none());
    cadence.observe(start + Duration::from_millis(410));
    assert!(cadence
        .imminent(start + Duration::from_millis(554))
        .is_none());
}

struct Feed {
    cadence: Cadence,
    healthy: bool,
    demand: Option<(u8, Instant)>,
    photo_until: Option<Instant>,
    h264: bool,
    network_fps: Option<u8>,
    // Retain ordering and health after transferring an exclusive video
    // payload to IPC. The independent original remains snapshot-capable.
    published: Option<(u64, Instant)>,
    latest: Option<Frame>,
    original: Option<Frame>,
    spare: Option<Arc<Vec<u8>>>,
    scene: analysis::Scene,
    signal: watch::Sender<()>,
}

// Metadata is cheap to copy. A shared JPEG remains immutable until the
// last reader, including a concurrent full-size photo, lets go of it.
#[derive(Clone)]
struct Frame {
    sample: u64,
    captured: Instant,
    error_ms: f64,
    jpeg: Arc<Vec<u8>>,
    previous_ms: Option<u64>,
    id: uuid::Uuid,
    timing: Option<(Instant, u64)>,
}

// One spare per camera, at most 1.25 MiB per robot. Outlier frames still
// follow the 1 MiB wire limit but do not enlarge the retained pool.
const MAX_SPARE: usize = 256 * 1024;
impl Feed {
    fn clear_images(&mut self) {
        self.scene = Default::default();
        self.photo_until = None;
        self.published = None;
        self.cadence = Cadence::default();
        self.latest = None;
        self.original = None;
        self.spare = None;
    }

    fn recycle(&mut self, mut jpeg: Arc<Vec<u8>>) {
        if jpeg.capacity() <= MAX_SPARE && Arc::get_mut(&mut jpeg).is_some() {
            self.spare = Some(jpeg);
        }
    }
}

impl State {
    fn feedback(&mut self, now: Instant, delay: Delay) -> bool {
        if !self.active
            || self.dataset.is_none()
                && !self
                    .feeds
                    .iter()
                    .any(|f| f.healthy && f.demand.is_some_and(|(_, until)| until > now))
        {
            return false;
        }
        self.network.observe(now, delay)
    }

    fn delivery_stalled(&self) -> bool {
        let now = Instant::now();
        let mut requested = false;
        for f in &self.feeds {
            if f.healthy
                && (f.demand.is_some_and(|(_, until)| until > now)
                    // The one-shot photo lease expires at the read deadline.
                    // Count a still-waiting reader when checking for a stall.
                    || f.signal.receiver_count() > 0)
            {
                requested = true;
                if f.published.is_some_and(|(_, at)| {
                    now.saturating_duration_since(at) < Duration::from_millis(500)
                }) {
                    return false;
                }
            }
        }
        requested
    }

    fn live(&self) -> bool {
        !self.closed && self.until > Instant::now()
    }
    fn stop(&mut self) {
        self.dataset.take();
        self.supports_dataset = false;
        self.dataset_pacing = false;
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.network = Congestion::default();
        for f in &mut self.feeds {
            f.network_fps = None;
            f.clear_images();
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
                supports_dataset: false,
                dataset_pacing: false,
                dataset: None,
                closed: false,
                active: false,
                until: Instant::now(),
                retry: Instant::now(),
                task: None,
                network: Congestion::default(),
                feeds: std::array::from_fn(|_| Feed {
                    healthy: false,
                    demand: None,
                    photo_until: None,
                    h264: false,
                    network_fps: None,
                    scene: Default::default(),
                    published: None,
                    cadence: Default::default(),
                    latest: None,
                    original: None,
                    spare: None,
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

    #[cfg(test)]
    fn rates(&self) -> Option<String> {
        self.subscription(false).map(|(rates, _, _, _)| rates)
    }

    fn subscription(&self, supported: bool) -> Option<(String, Option<usize>, u8, u8)> {
        let mut state = self.state.lock().unwrap();
        if !state.live() {
            return None;
        }
        let now = Instant::now();
        use std::fmt::Write;
        if state.dataset.is_some() {
            let lease = if state.dataset_pacing {
                state.network.dataset()
            } else {
                "dataset"
            };
            return Some((lease.into(), None, 0, 0));
        }
        let State { feeds, network, .. } = &mut *state;
        // Select the encoder from the original targets. Capped ties must not
        // steal the stream from the operator's highest-rate view.
        let mut video = None;
        let mut highest = 7;
        let mut photos = 0u8;
        for (i, feed) in feeds.iter_mut().enumerate() {
            feed.network_fps = None;
            if feed.healthy && feed.photo_until.is_some_and(|until| until > now) {
                photos |= 1 << i;
            } else {
                feed.photo_until = None;
            }
            if let Some((rate, _)) = feed
                .demand
                .filter(|(_, until)| feed.healthy && now < *until)
            {
                if supported && feed.h264 && rate > highest {
                    highest = rate;
                    video = Some(i);
                }
            } else {
                feed.demand = None;
                if feed.photo_until.is_none() && feed.signal.receiver_count() == 0 {
                    feed.clear_images();
                }
            }
        }
        let priority = video.is_none()
            && network.allow_priority()
            && feeds
                .iter()
                .filter(|f| f.demand.is_some_and(|(r, _)| r >= 12))
                .count()
                == 1;
        let mut rates = String::with_capacity(96);
        for (i, feed) in feeds.iter_mut().enumerate() {
            if let Some((requested, _)) = feed
                .demand
                .or_else(|| feed.photo_until.map(|until| (1, until)))
            {
                // Require an actual reduced JPEG delivered recently. Never
                // raise a tie, a full-size fallback, or a pending photo.
                let reduced = priority
                    && requested >= 12
                    && feed.photo_until.is_none()
                    && feed.latest.as_ref().is_some_and(|frame| {
                        frame.previous_ms.is_none()
                            && frame.captured.elapsed() < Duration::from_millis(250)
                            && frame.jpeg.len() <= 12 * 1024
                            && feed
                                .original
                                .as_ref()
                                .is_none_or(|o| o.sample != frame.sample)
                    });
                let rate = if reduced {
                    12
                } else {
                    network.rate(requested, video == Some(i))
                };
                feed.network_fps = (rate < requested).then_some(rate);
                if !rates.is_empty() {
                    rates.push(',');
                }
                write!(rates, "{}:{rate}", NAMES[i]).unwrap();
            }
        }
        if rates.is_empty() {
            *network = Congestion::default();
            rates.push('-');
        }
        Some((rates, video, network.profile(), photos))
    }

    // Take the spare under the state lock. Socket reads and any growth
    // happen outside it, so a partial packet never blocks another viewer.
    fn receive_buffer(&self, index: usize, bytes: usize) -> Arc<Vec<u8>> {
        let spare = self.state.lock().unwrap().feeds[index].spare.take();
        if let Some(mut buf) = spare {
            if bytes <= MAX_SPARE && buf.capacity() <= bytes.max(16 * 1024) * 4 {
                if buf.capacity() < bytes {
                    // Allow compressed size to fluctuate without replacing
                    // the Arc on each new high-water mark.
                    let target = (bytes + bytes / 4).next_multiple_of(4096).min(MAX_SPARE);
                    let data = Arc::get_mut(&mut buf).expect("exclusive JPEG spare");
                    data.clear();
                    data.reserve_exact(target);
                }
                return buf;
            }
        }
        Arc::new(Vec::with_capacity(bytes.next_multiple_of(4096)))
    }

    #[cfg(test)]
    fn publish(
        &self,
        index: usize,
        sample: u64,
        captured: Instant,
        error_ms: f64,
        preview: bool,
        jpeg: impl Into<Arc<Vec<u8>>>,
    ) {
        self.publish_image(
            index,
            sample,
            captured,
            error_ms,
            preview,
            None,
            Body::Image(jpeg.into()),
        );
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn publish_image(
        &self,
        index: usize,
        sample: u64,
        captured: Instant,
        error_ms: f64,
        preview: bool,
        previous_ms: Option<u64>,
        body: Body,
    ) {
        self.publish_timed(
            index,
            sample,
            captured,
            error_ms,
            preview,
            previous_ms,
            body,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_timed(
        &self,
        index: usize,
        sample: u64,
        captured: Instant,
        error_ms: f64,
        preview: bool,
        previous_ms: Option<u64>,
        body: Body,
        timing: Option<(Instant, u64)>,
    ) {
        let mut state = self.state.lock().unwrap();
        if !state.live() {
            return;
        }
        let f = &mut state.feeds[index];
        if !f.healthy {
            return;
        }
        // A coded frame is never eligible for a photo, tool call or
        // image-only grant. A decoder reset can revoke it mid-flight.
        if previous_ms.is_some() && (!preview || !f.h264) {
            return;
        }
        let previous = if preview { &f.latest } else { &f.original };
        let jpeg = match body {
            Body::Image(bytes) => bytes,
            Body::Repeat(last) => {
                // Resolve the reference while holding the same lock used
                // to invalidate unhealthy cameras and expired subscriptions.
                let Some(original) = f.original.as_ref().filter(|v| {
                    !preview && previous_ms.is_none() && v.sample == last && sample > last
                }) else {
                    return;
                };
                original.jpeg.clone()
            }
        };
        if (preview && f.published.is_some_and(|(last, _)| last >= sample))
            || previous.as_ref().is_some_and(|v| v.sample >= sample)
        {
            f.recycle(jpeg);
            return;
        }
        let (id, jpeg) = if let Some(same) = previous.as_ref().filter(|v| {
            previous_ms.is_none()
                && v.previous_ms.is_none()
                && (Arc::ptr_eq(&v.jpeg, &jpeg) || v.jpeg == jpeg)
        }) {
            let same = (same.id, same.jpeg.clone());
            f.recycle(jpeg);
            same
        } else {
            (uuid::Uuid::new_v4(), jpeg)
        };
        let frame = Frame {
            sample,
            captured,
            error_ms,
            jpeg,
            previous_ms,
            timing,
            id,
        };
        let former = if !preview {
            if f.photo_until.take().is_some() && f.demand.is_none() {
                self.wake.notify_one();
            }
            f.original.replace(frame.clone())
        } else {
            None
        };
        if f.published.is_none_or(|(last, _)| last < sample) {
            f.cadence.observe(Instant::now());
            f.published = Some((sample, captured));
            if let Some(old) = f.latest.replace(frame) {
                f.recycle(old.jpeg);
            }
        }
        // The original may also have been the latest. Wait for both
        // references to retire before checking for exclusive ownership.
        if let Some(old) = former {
            f.recycle(old.jpeg);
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
            let feed = &mut state.feeds[index];
            let video = binary && args["h264"] == true;
            let changed_codec = binary && feed.h264 != video;
            if binary || feed.demand.is_none_or(|(_, until)| until <= begin) {
                feed.h264 = video;
            }
            let demand = &mut feed.demand;
            let mut priority_changed = false;
            let waking = demand.is_none_or(|(_, until)| until <= begin);
            // Coalesce outstanding reads. A photo never revokes the
            // operator's decoder or changes an active feed's target FPS.
            let need_photo = !binary
                && feed.original.as_ref().is_none_or(|v| {
                    v.captured.elapsed().as_secs_f64() * 1000. + v.error_ms >= 500.
                        || after.is_some_and(|last| v.sample <= last)
                });
            let first_photo = need_photo && feed.photo_until.is_none_or(|t| t <= begin);
            if need_photo {
                feed.photo_until = Some(begin + Duration::from_millis(1200));
            }
            if binary {
                let rate = args["targetFps"].as_u64().unwrap_or(5).clamp(1, 15) as u8;
                priority_changed = demand.is_some_and(|(old, _)| (old >= 8) != (rate >= 8));
                *demand = Some((rate, begin + Duration::from_millis(1500)));
            }
            if state.task.is_none() {
                self.start(&mut state);
            } else if (binary && waking) || first_photo || changed_codec || priority_changed {
                self.wake.notify_one();
            }
            state.feeds[index].signal.subscribe()
        };
        // One outstanding read per tile. During the pacing interval captures
        // overwrite the slot, then the reader takes the newest one or sleeps.
        if delay != 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        // A paced JPEG reader can trade up to 6 ms for a fresh frame.
        // Never delay first paint, snapshots, or dependent video frames.
        if binary && delay > 0 && args["h264"] != true {
            changed.borrow_and_update();
            let wait = {
                let state = self.state.lock().unwrap();
                let feed = &state.feeds[index];
                feed.latest
                    .as_ref()
                    .filter(|v| {
                        after.is_some_and(|last| v.sample > last) && v.previous_ms.is_none()
                    })
                    .and_then(|_| feed.cadence.imminent(Instant::now()))
            };
            if let Some(wait) = wait {
                let _ = tokio::time::timeout(wait, changed.changed()).await;
            }
        }
        let deadline = tokio::time::Instant::from_std(begin + Duration::from_millis(1200));
        loop {
            changed.borrow_and_update();
            let (frame, network_fps, quiet) = {
                let mut state = self.state.lock().unwrap();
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
                let active = state.active;
                // During recording the socket delivers every original. Keep
                // webview reads on their own budget even when the network
                // subscription is intentionally unpaced. The permit is based
                // on capture time so encoder and IPC delay do not accumulate.
                let spacing = if binary && state.dataset.is_some() {
                    let fps = args["targetFps"].as_u64().unwrap_or(5).clamp(1, 15);
                    (1000 / fps).saturating_sub(2)
                } else {
                    1
                };
                let analyze = binary
                    && state.feeds.iter().enumerate().any(|(i, feed)| {
                        i != index
                            && feed.healthy
                            && feed.demand.is_some_and(|(_, end)| end > begin)
                    });
                let f = &mut state.feeds[index];
                if !f.healthy {
                    return Err(STALE.into());
                }
                let use_latest = binary
                    && (args["h264"] == true
                        || f.latest.as_ref().is_some_and(|v| v.previous_ms.is_none()));
                let current = if use_latest { &f.latest } else { &f.original };
                let frame = current.as_ref().filter(|frame| {
                    active
                        && after.is_none_or(|last| frame.sample.saturating_sub(last) >= spacing)
                        && frame.captured.elapsed().as_secs_f64() * 1000. + frame.error_ms < 500.
                });
                // A single advancing reader can take an exclusive preview buffer.
                // Keep originals for references, photos and tools.
                let frame = if after.is_some()
                    && use_latest
                    && f.signal.receiver_count() == 1
                    && frame.is_some_and(|v| {
                        (v.previous_ms.is_some()
                            || f.original.as_ref().is_none_or(|o| o.sample != v.sample))
                            && Arc::strong_count(&v.jpeg) == 1
                    }) {
                    f.latest.take()
                } else {
                    frame.cloned()
                };
                let quiet = if analyze {
                    // Adaptive streams may not send originals for minutes.
                    // Only a coded video packet needs the last still instead.
                    frame
                        .as_ref()
                        .and_then(|v| {
                            if v.previous_ms.is_none() {
                                Some(v)
                            } else {
                                f.original.as_ref()
                            }
                        })
                        .is_some_and(|v| {
                            v.captured.elapsed() < Duration::from_millis(500) && f.scene.observe(v)
                        })
                } else {
                    if binary {
                        f.scene = Default::default();
                    }
                    false
                };
                (frame, f.network_fps, quiet)
            };
            if let Some(frame) = frame {
                let (captured, error_ms) = (frame.captured, frame.error_ms);
                let reply = frame.reply(index, args, begin.elapsed(), network_fps, quiet);
                let state = self.state.lock().unwrap();
                if !state.live()
                    || !state.active
                    || !state.feeds[index].healthy
                    || state.task.is_none()
                {
                    return Err(CHANGED.into());
                }
                if captured.elapsed().as_secs_f64() * 1000. + error_ms >= 500. {
                    return Err(STALE.into());
                }
                return Ok(Some(reply));
            }
            if tokio::time::timeout_at(deadline, changed.changed())
                .await
                .is_err()
            {
                // The peer can acknowledge renewals while JPEG delivery
                // has stopped. Never reset a healthy sibling for one stall.
                let mut state = self.state.lock().unwrap();
                if state.live() && state.task.is_some() && state.delivery_stalled() {
                    state.retry = Instant::now() + Duration::from_secs(5);
                    state.stop();
                }
                return Err(STALE.into());
            }
        }
    }
}

// Write the preview metadata directly into the owned Tauri response. Keep
// sample IDs as decimal strings so JavaScript never rounds a u64.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewHeader<'a> {
    camera: &'a str,
    observed_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unchanged: Option<bool>,
    quiet: bool,
    event_driven: bool,
    #[serde(serialize_with = "sample_text")]
    sample_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_ms: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stages_ms: Option<[f64; 3]>,
    clock_error_ms: f64,
    wait_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    network_fps: Option<u8>,
}

fn sample_text<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

impl Frame {
    fn reply(
        self,
        index: usize,
        args: &Value,
        wait: Duration,
        network_fps: Option<u8>,
        quiet: bool,
    ) -> Payload {
        let observed_at = wall() - self.captured.elapsed().as_secs_f64();
        let mut text = [0; 32];
        let id: &str = self.id.simple().encode_lower(&mut text);
        let known = args["ifFrameId"].as_str();
        let unchanged = known == Some(id);
        if args["binary"] == true {
            let data = PreviewHeader {
                camera: NAMES[index],
                observed_at,
                frame_id: known.map(|_| id),
                unchanged: unchanged.then_some(true),
                quiet,
                event_driven: true,
                sample_id: self.sample,
                previous_ms: self.previous_ms.map(|v| v.to_string()),
                // Kiosk preparation, estimated delivery, Studio queue.
                // Only the delivery estimate crosses a clock boundary.
                stages_ms: self.timing.map(|(received, host)| {
                    let transport = received
                        .saturating_duration_since(self.captured)
                        .as_secs_f64()
                        * 1000.;
                    [
                        host as f64,
                        (transport - host as f64).max(0.),
                        received.elapsed().as_secs_f64() * 1000.,
                    ]
                }),
                clock_error_ms: self.error_ms,
                wait_ms: wait.as_secs_f64() * 1000.,
                network_fps,
            };
            let mut body = if unchanged {
                Vec::with_capacity(384)
            } else {
                // A uniquely held receive buffer already has trailer space.
                // Shared originals must remain immutable until readers finish.
                let mut bytes = match Arc::try_unwrap(self.jpeg) {
                    Ok(owned) => owned,
                    Err(shared) => {
                        let mut copy = Vec::with_capacity(shared.len() + 384);
                        copy.extend_from_slice(&shared);
                        copy
                    }
                };
                bytes.push(b'\n');
                bytes
            };
            serde_json::to_writer(&mut body, &data).expect("camera metadata");
            if unchanged {
                body.push(b'\n');
            }
            Payload::Preview(body)
        } else {
            let mut data = json!({"camera":NAMES[index], "observedAt":observed_at});
            if known.is_some() {
                data["frameId"] = json!(id);
            }
            if unchanged {
                data["unchanged"] = json!(true);
            } else {
                data["jpegBase64"] = Value::String(STANDARD.encode(self.jpeg.as_slice()));
            }
            Payload::Json(data)
        }
    }
}

#[cfg(test)]
mod tests;
