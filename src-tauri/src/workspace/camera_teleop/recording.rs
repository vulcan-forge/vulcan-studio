use super::{json, Instant, Result, Value, ROBOTS, SPEED};
use std::io::{BufWriter, Seek, Write};
use tokio::sync::mpsc;
use vulcan_sdk::{
    client::{Capture, Lease},
    recording::RIG,
};

const MAX_FRAMES: usize = 30 * 300;
const WRITE_ERROR: &str = "Could not spool the recording. Check disk space.";

enum Images {
    Operator(Vec<u8>),
    Robot([Jpeg; RIG.len()]),
}
struct Sample {
    metadata: Value,
    images: Images,
}

pub(super) struct Recording {
    queue: mpsc::Sender<Sample>,
    writer: tokio::task::JoinHandle<Result<std::fs::File>>,
    count: usize,
    pub(super) robot: bool,
    pub(super) video: bool,
    rig: Option<Rig>,
    first: Option<f64>,
    last: Option<f64>,
    pub(super) epoch: Value,
    native: bool,
    feedback: Value,
    observed: Instant,
    sent: Value,
}

// Keep storage latency off the control path. The anonymous file is removed
// when the last handle closes, including failed exports and early stops.
fn spool(mut queue: mpsc::Receiver<Sample>) -> Result<std::fs::File> {
    let mut writer =
        BufWriter::with_capacity(256 * 1024, tempfile::tempfile().map_err(|_| WRITE_ERROR)?);
    while let Some(frame) = queue.blocking_recv() {
        serde_json::to_writer(&mut writer, &frame.metadata).map_err(|_| WRITE_ERROR)?;
        writer.write_all(b"\n").map_err(|_| WRITE_ERROR)?;
        match frame.images {
            Images::Operator(bytes) => writer.write_all(&bytes).map_err(|_| WRITE_ERROR)?,
            Images::Robot(images) => {
                for bytes in images {
                    writer.write_all(&bytes).map_err(|_| WRITE_ERROR)?;
                }
            }
        }
    }
    let mut file = writer.into_inner().map_err(|_| WRITE_ERROR)?;
    file.rewind().map_err(|_| WRITE_ERROR)?;
    Ok(file)
}

impl Recording {
    pub fn new(connection: &Value) -> Self {
        let (queue, rx) = mpsc::channel(16);
        let mut recording = Self {
            queue,
            writer: tokio::task::spawn_blocking(move || spool(rx)),
            count: 0,
            robot: false,
            video: false,
            rig: None,
            first: None,
            last: None,
            epoch: connection["linkEpoch"].clone(),
            native: connection["transport"] == "rust",
            feedback: Value::Null,
            observed: Instant::now(),
            sent: Value::Null,
        };
        recording.update(connection, json!({}), Instant::now());
        recording
    }

    pub fn update(&mut self, connection: &Value, sent: Value, now: Instant) {
        // Compatibility worker observations arrive on control ticks. Never
        // increase the worker request rate for recording.
        self.feedback = connection["observation"]["state"].clone();
        self.observed = now
            - std::time::Duration::from_secs_f64(
                connection["observationAgeSeconds"]
                    .as_f64()
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0),
            );
        if sent["operation"].is_string() {
            if let Some(r) = &self.rig {
                *r.command.lock().unwrap() = sent;
            } else {
                self.sent = sent;
            }
        }
    }

    pub fn append(&mut self, ip: &str, media: f64, jpeg: &[u8]) -> Result<()> {
        if self.robot {
            return Err("Recording robot cameras only.".into());
        }
        if !media.is_finite()
            || media < 0.0
            || jpeg.len() > 90_000
            || !jpeg.starts_with(&[255, 216, 255])
        {
            return Err("Invalid recording sample.".into());
        }
        if self.last.is_some_and(|last| media <= last) {
            return Ok(());
        }
        if self.count >= MAX_FRAMES {
            return Err("Recording complete.".into());
        }
        let (state, age) = if !self.native {
            (self.feedback.clone(), self.observed.elapsed().as_secs_f64())
        } else {
            let mut current = ROBOTS
                .recording_status(ip)
                .ok_or("Recording connection lost.")?;
            if current["linkEpoch"] != self.epoch
                || current["commandsEnabled"] != true
                || current["status"] != "connected"
            {
                return Err("Recording connection changed.".into());
            }
            (
                current["observation"]["state"].take(),
                current["observationAgeSeconds"].as_f64().unwrap_or(1.0),
            )
        };
        if age > 0.75 || !state.is_object() {
            return Err("Recording feedback unavailable.".into());
        }
        let elapsed = media - self.first.unwrap_or(media);
        let permit = match self.queue.try_reserve() {
            Ok(permit) => permit,
            Err(mpsc::error::TrySendError::Full(_)) => return Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(WRITE_ERROR.into()),
        };
        let sent = self.sent.take();
        permit.send(Sample {
            metadata: json!({"state":state,"sent":sent,"speed":SPEED,"elapsed":elapsed,"bytes":jpeg.len(),"age":age}),
            images:Images::Operator(jpeg.to_vec()),
        });
        self.first.get_or_insert(media);
        self.last = Some(media);
        self.count += 1;
        Ok(())
    }

    pub async fn finish(self) -> Result<std::fs::File> {
        if let Some(r) = self.rig {
            drop(r.lease);
            r.task.abort();
            let _ = r.task.await;
        }
        drop(self.queue);
        self.writer.await.map_err(|_| WRITE_ERROR)?
    }
}

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct Rig {
    lease: Lease,
    progress: Arc<AtomicUsize>,
    command: Arc<Mutex<Value>>,
    task: tokio::task::JoinHandle<Result<()>>,
}
type Jpeg = Arc<Vec<u8>>;
type Group = [(u64, Jpeg); RIG.len()];
const MAX_SKEW_MS: u64 = 30;

#[derive(Default)]
struct Synchronizer {
    queues: [std::collections::VecDeque<(u64, Jpeg)>; RIG.len()],
    last: [u64; RIG.len()],
}
impl Synchronizer {
    // Preserve host time. Consume each capture once, and retire only heads
    // too old to match any future arrival from the newest feed.
    fn push(&mut self, (i, stamp, bytes): Capture) -> Option<Group> {
        if stamp <= *self.last.get(i)? {
            return None;
        }
        self.last[i] = stamp;
        let q = &mut self.queues[i];
        if q.len() >= 4 {
            q.pop_front();
        }
        q.push_back((stamp, bytes));
        loop {
            let mut high = 0;
            for q in &self.queues {
                high = high.max(q.front()?.0);
            }
            let mut discarded = false;
            for q in &mut self.queues {
                if high - q[0].0 > MAX_SKEW_MS {
                    q.pop_front();
                    discarded = true;
                }
            }
            if !discarded {
                return Some(std::array::from_fn(|i| self.queues[i].pop_front().unwrap()));
            }
        }
    }
}

impl Recording {
    pub(super) fn count(&self) -> usize {
        self.rig
            .as_ref()
            .map_or(self.count, |r| r.progress.load(Ordering::Relaxed))
    }
    pub(super) fn maintain(&mut self, ip: &str) -> Result<()> {
        if !self.robot {
            return Ok(());
        }
        if let Some(r) = &self.rig {
            if r.task.is_finished() {
                return Err(
                    "Robot recording ended. Check camera availability and feedback.".into(),
                );
            }
            return Ok(());
        }
        let epoch = self
            .epoch
            .as_str()
            .ok_or("Missing robot epoch.")?
            .to_owned();
        let (tx, mut rx) = mpsc::channel(25);
        let lease = ROBOTS.subscribe_dataset(ip, &epoch, tx)?;
        let ip = ip.to_string();
        let queue = self.queue.clone();
        let progress = Arc::new(AtomicUsize::new(0));
        let count = progress.clone();
        let command = Arc::new(Mutex::new(Value::Null));
        let action = command.clone();
        let task = tokio::spawn(async move {
            let mut sync = Synchronizer::default();
            let mut start = None;
            let mut deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            while let Some(packet) = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .map_err(|_| "Missing synchronized frames.")?
            {
                let Some(group) = sync.push(packet) else {
                    continue;
                };
                let stamps = group.each_ref().map(|f| f.0);
                let midpoint =
                    u64::midpoint(*stamps.iter().min().unwrap(), *stamps.iter().max().unwrap());
                let Some((motor, state, age)) = ROBOTS.recording_feedback(&ip, &epoch, midpoint)?
                else {
                    continue;
                };
                if age > 0.75 || !state.is_object() {
                    return Err("Stale recording feedback.".into());
                }
                let permit = match queue.try_reserve() {
                    Ok(p) => p,
                    Err(mpsc::error::TrySendError::Full(_)) => continue,
                    Err(_) => return Err(WRITE_ERROR.into()),
                };

                let sizes = group.each_ref().map(|f| f.1.len());
                let elapsed = (stamps[0] - *start.get_or_insert(stamps[0])) as f64 / 1000.;
                let sent = action.lock().unwrap().take();
                permit.send(Sample{metadata:json!({"state":state,"sent":sent,"speed":SPEED,"elapsed":elapsed,"age":age,"bytes":sizes,"captured_ms":stamps,"motor_snapshot_ms":motor}),images:Images::Robot(group.map(|f|f.1))});
                deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
                if count.fetch_add(1, Ordering::Relaxed) + 1 >= MAX_FRAMES {
                    break;
                }
            }
            Ok(())
        });
        self.rig = Some(Rig {
            lease,
            progress,
            command,
            task,
        });
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn synchronization_never_reuses_images_or_bridges_gaps() {
    let mut sync = Synchronizer::default();
    let jpeg = Arc::new(vec![1]);
    assert!(sync.push((RIG.len(), 100, jpeg.clone())).is_none());
    for i in 0..4 {
        assert!(sync.push((i, 100 + i as u64, jpeg.clone())).is_none());
    }
    let set = sync.push((4, 130, jpeg.clone())).unwrap();
    assert!(set.iter().all(|f| Arc::ptr_eq(&f.1, &jpeg)));
    for i in 0..4 {
        assert!(sync.push((i, 134, jpeg.clone())).is_none());
    }
    assert!(sync.push((4, 130, jpeg.clone())).is_none());
    assert!(sync.push((4, 170, jpeg.clone())).is_none());
    for i in 0..3 {
        assert!(sync.push((i, 168, jpeg.clone())).is_none());
    }
    let set = sync.push((3, 168, jpeg)).unwrap();
    assert_eq!(set.map(|f| f.0), [168, 168, 168, 168, 170]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};

    #[tokio::test]
    async fn fresh_frames_keep_gaps_and_consume_each_action_once() {
        let link = json!({"linkEpoch":"worker","observationAgeSeconds":0.02,"observation":{"state":{"x.vel":0}}});
        let mut r = Recording::new(&link);
        let jpeg = [255, 216, 255, 10, 0];
        assert!(r.append("", 0., &[]).is_err());
        assert!(r.append("", f64::NAN, &jpeg).is_err());
        r.update(&link, json!({"operation":"drive"}), Instant::now());
        for time in [2.0, 2.0, 1.0, 2.125] {
            r.append("", time, &jpeg).unwrap();
        }
        assert_eq!(r.count, 2);
        let mut file = BufReader::new(r.finish().await.unwrap());
        for elapsed in [0.0, 0.125] {
            let mut line = String::new();
            file.read_line(&mut line).unwrap();
            let metadata: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(metadata["elapsed"], elapsed);
            assert_eq!(metadata["sent"]["operation"] == "drive", elapsed == 0.0);
            let mut raw = [0; 5];
            file.read_exact(&mut raw).unwrap();
            assert_eq!(raw, jpeg);
        }
    }

    #[tokio::test]
    async fn stale_or_replaced_feedback_cannot_contribute_frames() {
        for link in [
            json!({"observationAgeSeconds":1.0,"observation":{"state":{"x.vel":0}}}),
            json!({"transport":"rust","linkEpoch":"old","observationAgeSeconds":0.0,"observation":{"state":{"x.vel":0}}}),
        ] {
            let mut r = Recording::new(&link);
            assert!(r.append("invalid", 0., &[255, 216, 255]).is_err());
            assert_eq!(r.count, 0);
        }
    }
}
