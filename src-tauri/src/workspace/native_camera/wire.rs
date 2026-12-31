//! Camera-only Kiosk protocol. The peer never supplies a route or command.
use super::{Link, NAMES};
use serde::Deserialize;
use std::{
    io::{self, ErrorKind},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    binding: String,
    nonce: u64,
    received_ms: u64,
    sent_ms: u64,
    frames: Vec<Meta>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    name: String,
    bytes: usize,
    captured_ms: u64,
    preview: bool,
}

struct Batch {
    header: Header,
    // Validated camera indexes, in the same order as the header.
    images: Vec<(usize, Vec<u8>)>,
    received: Instant,
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "Invalid native camera packet")
}

async fn batch(input: &mut (impl AsyncRead + Unpin), binding: &str) -> io::Result<Batch> {
    let length = input.read_u32().await? as usize;
    if !(1..=4096).contains(&length) {
        return Err(invalid());
    }
    let mut bytes = [0; 4096];
    input.read_exact(&mut bytes[..length]).await?;
    let received = Instant::now();
    let header: Header = serde_json::from_slice(&bytes[..length]).map_err(|_| invalid())?;
    if header.binding != binding
        || header.nonce == 0
        || header.frames.len() > NAMES.len()
        || header.sent_ms < header.received_ms
    {
        return Err(invalid());
    }
    let mut used = [false; 5];
    let mut images = Vec::with_capacity(header.frames.len());
    for meta in &header.frames {
        let index = NAMES
            .iter()
            .position(|&name| meta.name == name)
            .ok_or_else(invalid)?;
        if std::mem::replace(&mut used[index], true)
            || !(4..=1_048_576).contains(&meta.bytes)
            || meta.captured_ms > header.sent_ms
        {
            return Err(invalid());
        }
        let mut jpeg = vec![0; meta.bytes];
        input.read_exact(&mut jpeg).await?;
        if !jpeg.starts_with(&[255, 216]) || !jpeg.ends_with(&[255, 217]) {
            return Err(invalid());
        }
        images.push((index, jpeg));
    }
    Ok(Batch {
        header,
        images,
        received,
    })
}

// Map the host monotonic clock to local Instant with a four-timestamp
// exchange. Prefer the lowest-delay sample from the last few renewals.
// No assumption about wall-clock agreement between Pi and workstation.
#[derive(Clone, Copy)]
struct Anchor {
    remote_ms: u64,
    local: Instant,
    error_ms: f64,
}

impl Anchor {
    fn measure(start: Instant, end: Instant, received: u64, sent: u64) -> io::Result<Self> {
        let remote_work = Duration::from_millis(sent.checked_sub(received).ok_or_else(invalid)?);
        let elapsed = end.saturating_duration_since(start);
        if remote_work > elapsed + Duration::from_millis(2) {
            return Err(invalid());
        }
        let half = elapsed.saturating_sub(remote_work) / 2;
        Ok(Self {
            remote_ms: received,
            local: start + half,
            // Include rounding of the millisecond timestamps.
            error_ms: half.as_secs_f64() * 1000. + 2.,
        })
    }

    fn capture(self, remote_ms: u64, now: Instant) -> Option<Instant> {
        let delta = Duration::from_millis(self.remote_ms.abs_diff(remote_ms));
        let at = if remote_ms >= self.remote_ms {
            self.local.checked_add(delta)?
        } else {
            self.local.checked_sub(delta)?
        };
        let age = now.saturating_duration_since(at).as_secs_f64() * 1000.;
        let future = at.saturating_duration_since(now).as_secs_f64() * 1000.;
        // Never use a possibly expired frame, including network transit time.
        (future <= self.error_ms && age + self.error_ms < 500.).then_some(at.min(now))
    }
}

pub(super) async fn run(link: &Link) -> io::Result<()> {
    let socket = timeout(
        Duration::from_millis(450),
        TcpStream::connect(link.endpoint),
    )
    .await??;
    socket.set_nodelay(true)?;
    let (read, mut write) = socket.into_split();
    let mut input = BufReader::with_capacity(32 * 1024, read);
    let mut renew = tokio::time::interval(Duration::from_millis(750));
    renew.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut nonce = 0u64;
    let mut last_ack = 0;
    let mut sent = Instant::now();
    let mut anchor: Option<Anchor> = None;
    let mut last_host_time = 0;
    loop {
        // Preserve a partially received header or body across renewals.
        let incoming = batch(&mut input, &link.binding);
        tokio::pin!(incoming);
        let packet = loop {
            tokio::select! {
                biased;
                _ = link.wake.notified(), if nonce == last_ack && nonce > 0 => {
                    // A previously hidden view or snapshot needs an immediate
                    // renewal. Preserve the in-progress read and clock sample.
                    renew.reset_immediately();
                },
                _ = renew.tick() => {
                    if nonce != last_ack {return Err(io::ErrorKind::TimedOut.into());}
                    nonce += 1;
                    let rates = link.rates().ok_or_else(invalid)?;
                    let line = format!("{} preview {rates} {nonce}\n", link.binding);
                    sent = Instant::now();
                    timeout(Duration::from_millis(150), write.write_all(line.as_bytes())).await??;
                },
                next = &mut incoming => break next?,
            }
        };
        let h = packet.header;
        if h.nonce < last_ack || h.nonce > nonce || h.sent_ms < last_host_time {
            return Err(invalid());
        }
        last_host_time = h.sent_ms;
        if h.nonce > last_ack {
            let sample = Anchor::measure(sent, packet.received, h.received_ms, h.sent_ms)?;
            if anchor.is_none_or(|a| {
                a.error_ms > sample.error_ms || a.local.elapsed() >= Duration::from_secs(3)
            }) {
                anchor = Some(sample);
            }
            last_ack = h.nonce;
        }
        let reference = anchor.ok_or_else(invalid)?;
        let now = Instant::now();
        for ((index, jpeg), meta) in packet.images.into_iter().zip(h.frames) {
            if let Some(at) = reference.capture(meta.captured_ms, now) {
                link.publish(
                    index,
                    meta.captured_ms,
                    at,
                    reference.error_ms,
                    meta.preview,
                    jpeg,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn capture_clock_excludes_host_processing_and_rejects_stale_and_future_frames() {
        let start = Instant::now();
        let end = start + Duration::from_millis(40);
        let clock = Anchor::measure(start, end, 1_000_000, 1_000_010).unwrap();
        assert_eq!(clock.error_ms, 17.);
        assert_eq!(
            clock.capture(1_000_000, end),
            Some(start + Duration::from_millis(15))
        );
        assert_eq!(
            clock.capture(1_000_005, end),
            Some(start + Duration::from_millis(20))
        );
        assert!(clock.capture(999_540, end).is_none());
        assert!(clock.capture(1_000_099, end).is_none());
        assert!(Anchor::measure(start, end, 100, 200).is_err());
    }

    #[tokio::test]
    async fn bound_framing_fails_closed() {
        for (name, size, body) in [
            ("front_left", 4, &[255, 216, 255, 217][..]),
            ("unknown", 4, &[255, 216, 255, 217]),
            ("front_left", 1_048_577, &[]),
            ("front_left", 4, &[1, 2, 3, 4]),
            ("front_left", 40, &[255, 216]),
        ] {
            let meta = json!({"name":name,"bytes":size,"preview":false,"capturedMs":42});
            let header =
                json!({"binding":"test","nonce":1,"receivedMs":42,"sentMs":43,"frames":[meta]})
                    .to_string();
            let mut bytes = (header.len() as u32).to_be_bytes().to_vec();
            bytes.extend(header.as_bytes());
            bytes.extend(body);
            assert!(batch(&mut bytes.as_slice(), "wrong").await.is_err());
            let ok = batch(&mut bytes.as_slice(), "test").await.is_ok();
            assert_eq!(ok, name == "front_left" && size == 4 && body[0] == 255);
        }
        assert!(batch(&mut 4097_u32.to_be_bytes().as_slice(), "test")
            .await
            .is_err());
    }
}
