//! Camera-only Kiosk protocol. The peer never supplies a route or command.
use super::{Delay, Link, NAMES};
use serde::Deserialize;
use std::{
    io::{self, ErrorKind},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header<'a> {
    #[serde(default)]
    h264: bool,
    binding: &'a str,
    nonce: u64,
    received_ms: u64,
    sent_ms: u64,
    #[serde(borrow)]
    frames: Vec<Meta<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta<'a> {
    previous_ms: Option<u64>,
    name: &'a str,
    bytes: usize,
    captured_ms: u64,
    preview: bool,
}

struct Image {
    previous_ms: Option<u64>,
    jpeg: Arc<Vec<u8>>,
    captured_ms: u64,
    preview: bool,
}

struct Batch {
    h264: bool,
    nonce: u64,
    received_ms: u64,
    sent_ms: u64,
    received: Instant,
    images: [Option<Image>; NAMES.len()],
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "Invalid native camera packet")
}

async fn batch(input: &mut (impl AsyncRead + Unpin), link: &Link) -> io::Result<Batch> {
    let length = input.read_u32().await? as usize;
    if !(1..=4096).contains(&length) {
        return Err(invalid());
    }
    let mut bytes = [0; 4096];
    input.read_exact(&mut bytes[..length]).await?;
    let received = Instant::now();
    let header: Header<'_> = serde_json::from_slice(&bytes[..length]).map_err(|_| invalid())?;
    if header.binding != link.binding
        || header.nonce == 0
        || header.frames.len() > NAMES.len()
        || header.sent_ms < header.received_ms
    {
        return Err(invalid());
    }
    let mut images = [const { None }; NAMES.len()];
    for meta in &header.frames {
        let index = NAMES
            .iter()
            .position(|&name| meta.name == name)
            .ok_or_else(invalid)?;
        if images[index].is_some()
            || !(4..=1_048_576).contains(&meta.bytes)
            || meta.captured_ms > header.sent_ms
        {
            return Err(invalid());
        }
        let mut jpeg = link.receive_buffer(index, meta.bytes);
        // Only a retired, exclusively owned allocation is eligible. Limit
        // read_buf to this JPEG even if a larger buffer was recycled.
        let bytes = Arc::get_mut(&mut jpeg).expect("exclusive receive buffer");
        bytes.clear();
        let mut body = (&mut *input).take(meta.bytes as u64);
        while bytes.len() < meta.bytes {
            if body.read_buf(bytes).await? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
        }
        if let Some(reference) = meta.previous_ms {
            if !header.h264
                || !meta.preview
                || reference >= meta.captured_ms
                || meta.bytes > 262144
                || !valid_avc(&jpeg, reference == 0)
            {
                return Err(invalid());
            }
        } else if !jpeg.starts_with(&[255, 216]) || !jpeg.ends_with(&[255, 217]) {
            return Err(invalid());
        }
        images[index] = Some(Image {
            previous_ms: meta.previous_ms,
            jpeg,
            captured_ms: meta.captured_ms,
            preview: meta.preview,
        });
    }
    Ok(Batch {
        h264: header.h264,
        nonce: header.nonce,
        received_ms: header.received_ms,
        sent_ms: header.sent_ms,
        images,
        received,
    })
}

// Each Annex B IDR must carry its own parameter sets. A delta must
// reference an earlier capture and cannot masquerade as an IDR.
fn valid_avc(bytes: &[u8], key: bool) -> bool {
    if !bytes.starts_with(&[0, 0, 1]) && !bytes.starts_with(&[0, 0, 0, 1]) {
        return false;
    }
    let (mut sps, mut pps) = (false, false);
    for nal in bytes.windows(4).filter(|w| w[..3] == [0, 0, 1]) {
        match nal[3] & 31 {
            7 => sps = true,
            8 => pps = true,
            5 => return key && sps && pps,
            1 => return !key,
            _ => {}
        }
    }
    false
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
    let mut supports_video = false;
    let mut requested_video = None;
    let mut active_video = None;
    let mut sent = Instant::now();
    let mut anchor: Option<Anchor> = None;
    let mut last_host_time = 0;
    loop {
        // Preserve a partially received header or body across renewals.
        let incoming = batch(&mut input, link);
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
                    let (rates, slot) = link.subscription(supports_video).ok_or_else(invalid)?;
                    requested_video = slot;
                    let suffix = slot.map(|n| format!(" avc={n}")).unwrap_or_default();
                    let line = format!("{} preview {rates}{suffix} {nonce}\n", link.binding);
                    sent = Instant::now();
                    timeout(Duration::from_millis(150), write.write_all(line.as_bytes())).await??;
                },
                next = &mut incoming => break next?,
            }
        };
        let h = packet;
        if h.nonce < last_ack || h.nonce > nonce || h.sent_ms < last_host_time {
            return Err(invalid());
        }
        last_host_time = h.sent_ms;
        let renewed = h.nonce > last_ack;
        if renewed {
            let sample = Anchor::measure(sent, h.received, h.received_ms, h.sent_ms)?;
            if anchor.is_none_or(|a| {
                a.error_ms > sample.error_ms || a.local.elapsed() >= Duration::from_secs(3)
            }) {
                anchor = Some(sample);
            }
            supports_video = h.h264;
            active_video = requested_video;
            last_ack = h.nonce;
        }
        let reference = anchor.ok_or_else(invalid)?;
        let now = Instant::now();
        // Exclude capture, encoding and remote work. A batch's send stamp
        // reveals queued bytes as well as slow bodies. Only count delay
        // outside the anchor uncertainty or directly observed on the body.
        let pressure = if renewed {
            let peer = Duration::from_millis(h.sent_ms - h.received_ms);
            Delay::Renewal(
                h.received
                    .saturating_duration_since(sent)
                    .saturating_sub(peer),
            )
        } else {
            let remote = Duration::from_millis(h.sent_ms.saturating_sub(reference.remote_ms));
            let error = Duration::from_secs_f64(reference.error_ms / 1000.);
            let transit = now
                .saturating_duration_since(reference.local)
                .saturating_sub(remote)
                .saturating_sub(error);
            Delay::Delivery(transit.max(now.saturating_duration_since(h.received)))
        };
        if link.state.lock().unwrap().feedback(now, pressure) {
            link.wake.notify_one();
        }
        for (index, image) in h.images.into_iter().enumerate() {
            let Some(image) = image else { continue };
            if image.previous_ms.is_some() && active_video != Some(index) {
                return Err(invalid());
            }
            if let Some(at) = reference.capture(image.captured_ms, now) {
                link.publish_image(
                    index,
                    image.captured_ms,
                    at,
                    reference.error_ms,
                    image.preview,
                    image.previous_ms,
                    image.jpeg,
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
        let make = |binding: &str| {
            Link::new(
                "127.0.0.1:1".parse().unwrap(),
                binding.into(),
                "a".repeat(32),
            )
        };
        let test = make("test");
        let wrong = make("wrong");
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
            assert!(batch(&mut bytes.as_slice(), &wrong).await.is_err());
            let ok = batch(&mut bytes.as_slice(), &test).await.is_ok();
            assert_eq!(ok, name == "front_left" && size == 4 && body[0] == 255);
        }
        assert!(batch(&mut 4097_u32.to_be_bytes().as_slice(), &test)
            .await
            .is_err());
    }

    fn packet(length: usize, marker: u8) -> Vec<u8> {
        let frames =
            NAMES.map(|name| json!({"name":name,"bytes":length,"capturedMs":42,"preview":false}));
        let header =
            json!({"binding":"test","nonce":1,"receivedMs":42,"sentMs":43,"frames":frames})
                .to_string();
        let mut bytes = (header.len() as u32).to_be_bytes().to_vec();
        bytes.extend(header.as_bytes());
        for i in 0..NAMES.len() {
            bytes.extend([255, 216]);
            bytes.resize(bytes.len() + length - 4, marker + i as u8);
            bytes.extend([255, 217]);
        }
        bytes
    }

    #[tokio::test]
    async fn smaller_jpegs_reuse_exactly_the_declared_range() {
        let link = Link::new(
            "127.0.0.1:1".parse().unwrap(),
            "test".into(),
            "a".repeat(32),
        );
        let mut bytes = packet(15, 10);
        bytes.extend(packet(20, 20));
        let mut stream = bytes.as_slice();
        let old: Vec<_> = {
            let mut state = link.state.lock().unwrap();
            state
                .feeds
                .iter_mut()
                .map(|feed| {
                    let image = Arc::new(vec![1; 4096]);
                    let ptr = image.as_ptr();
                    feed.recycle(image);
                    ptr
                })
                .collect()
        };
        for (length, marker) in [(15, 10), (20, 20)] {
            let result = batch(&mut stream, &link).await.unwrap();
            for (index, image) in result.images.into_iter().enumerate() {
                let jpeg = image.unwrap().jpeg;
                assert_eq!(jpeg.len(), length);
                if length == 15 {
                    assert_eq!(jpeg.as_ptr(), old[index]);
                }
                assert!(jpeg[2..length - 2]
                    .iter()
                    .all(|&v| v == marker + index as u8));
            }
        }
        assert!(stream.is_empty());
    }

    // Run each size in a separate process for comparable heap warmup.
    #[tokio::test]
    #[ignore = "synthetic receive, cache and binary reply benchmark"]
    async fn benchmark_jpeg_reuse_small() {
        measure_reuse(24 * 1024).await;
    }

    #[tokio::test]
    #[ignore = "synthetic receive, cache and binary reply benchmark"]
    async fn benchmark_jpeg_reuse_large() {
        measure_reuse(256 * 1024).await;
    }

    async fn measure_reuse(size: usize) {
        use super::super::Payload;
        let link = Link::new(
            "127.0.0.1:1".parse().unwrap(),
            "test".into(),
            "a".repeat(32),
        );
        {
            let mut state = link.state.lock().unwrap();
            state.until = Instant::now() + Duration::from_secs(120);
            for feed in &mut state.feeds {
                feed.healthy = true;
            }
        }
        let packets = [packet(size, 1), packet(size, 2)];
        let args = json!({"binary":true, "ifFrameId":"initial"});
        let mut iterations = 0;
        let mut reuses = 0;
        let start = Instant::now();
        for tick in 0..500 {
            let spares = link
                .state
                .lock()
                .unwrap()
                .feeds
                .each_ref()
                .map(|feed| feed.spare.as_ref().map(|jpeg| jpeg.as_ptr() as usize));
            let batch = batch(&mut packets[tick % 2].as_slice(), &link)
                .await
                .unwrap();
            for (i, image) in batch.images.into_iter().enumerate() {
                let image = image.unwrap();
                if Some(image.jpeg.as_ptr() as usize) == spares[i] {
                    reuses += 1;
                }
                link.publish(i, tick as u64, Instant::now(), 1., false, image.jpeg);
                let frame = link.state.lock().unwrap().feeds[i].latest.clone().unwrap();
                let Payload::Preview(body) = frame.reply(i, &args, Duration::ZERO, None) else {
                    panic!()
                };
                std::hint::black_box(body);
                iterations += 1;
            }
        }
        assert_eq!(reuses, iterations - 2 * NAMES.len());
        eprintln!(
            "{size} B: {reuses}/{iterations} receive buffers reused, {:.2} us/frame",
            start.elapsed().as_secs_f64() * 1e6 / iterations as f64
        );
    }
}
