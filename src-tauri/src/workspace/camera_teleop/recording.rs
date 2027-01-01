use super::{json, robot_io, Instant, Result, Value, SPEED};
use std::io::{BufWriter, Seek, Write};
use tokio::sync::mpsc;

const MAX_FRAMES: usize = 30 * 300;
const WRITE_ERROR: &str = "Could not spool the recording. Check disk space.";

struct Sample {
    metadata: Value,
    jpeg: Vec<u8>,
}

pub(super) struct Recording {
    queue: mpsc::Sender<Sample>,
    writer: tokio::task::JoinHandle<Result<std::fs::File>>,
    pub count: usize,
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
        writer
            .write_all(b"\n")
            .and_then(|_| writer.write_all(&frame.jpeg))
            .map_err(|_| WRITE_ERROR)?;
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
            self.sent = sent;
        }
    }

    pub fn append(&mut self, ip: &str, media: f64, jpeg: &[u8]) -> Result<()> {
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
            let mut current = robot_io::recording_status(ip).ok_or("Recording connection lost.")?;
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
            jpeg: jpeg.to_vec(),
        });
        self.first.get_or_insert(media);
        self.last = Some(media);
        self.count += 1;
        Ok(())
    }

    pub async fn finish(self) -> Result<std::fs::File> {
        drop(self.queue);
        self.writer.await.map_err(|_| WRITE_ERROR)?
    }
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
