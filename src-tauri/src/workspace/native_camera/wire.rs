//! Camera-only Kiosk protocol. The peer never supplies a route or command.
use super::{Body, Delay, Link, NAMES};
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
    #[serde(default)]
    adaptive: bool,
    #[serde(default)]
    on_demand: bool,
    #[serde(default)]
    dataset_v1: bool,
    #[serde(default)]
    dataset_pacing: bool,
    #[serde(default)]
    dataset: bool,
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
    repeat_ms: Option<u64>,
    name: &'a str,
    bytes: usize,
    captured_ms: u64,
    preview: bool,
}

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "Invalid native camera packet")
}

// Check the entire directory before returning any part of a batch. The
// payloads are independent and can be published as soon as each is valid.
async fn directory<'a>(
    input: &mut (impl AsyncRead + Unpin),
    link: &Link,
    bytes: &'a mut [u8; 4096],
) -> io::Result<(Header<'a>, Instant)> {
    let length = input.read_u32().await? as usize;
    if !(1..=bytes.len()).contains(&length) {
        return Err(invalid());
    }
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
    let mut seen = [false; NAMES.len()];
    for meta in &header.frames {
        let i = meta.index()?;
        if seen[i]
            || match meta.repeat_ms {
                Some(previous) => {
                    !header.adaptive
                        || meta.preview
                        || meta.previous_ms.is_some()
                        || meta.bytes != 0
                        || previous == 0
                        || previous >= meta.captured_ms
                }
                None => !(4..=1_048_576).contains(&meta.bytes),
            }
            || meta.captured_ms > header.sent_ms
            || meta.previous_ms.is_some_and(|prev| {
                !header.h264 || !meta.preview || prev >= meta.captured_ms || meta.bytes > 262144
            })
        {
            return Err(invalid());
        }
        seen[i] = true;
    }
    Ok((header, received))
}

impl Meta<'_> {
    fn index(&self) -> io::Result<usize> {
        NAMES
            .iter()
            .position(|&name| self.name == name)
            .ok_or_else(invalid)
    }
}

async fn read_image(
    input: &mut (impl AsyncRead + Unpin),
    link: &Link,
    index: usize,
    meta: &Meta<'_>,
) -> io::Result<Arc<Vec<u8>>> {
    let trailer = if meta.preview { 384 } else { 0 };
    let mut jpeg = link.receive_buffer(index, meta.bytes + trailer);
    let bytes = Arc::get_mut(&mut jpeg).expect("exclusive receive buffer");
    bytes.clear();
    let mut body = (&mut *input).take(meta.bytes as u64);
    while bytes.len() < meta.bytes {
        if body.read_buf(bytes).await? == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
    }
    if let Some(reference) = meta.previous_ms {
        if !valid_avc(&jpeg, reference == 0) {
            return Err(invalid());
        }
    } else if !jpeg.starts_with(&[255, 216]) || !jpeg.ends_with(&[255, 217]) {
        return Err(invalid());
    }
    Ok(jpeg)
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

// Renewals must not cancel a partially consumed header or body. They
// continue during a slow sibling even after the first image is visible.
struct Subscription<'a> {
    link: &'a Link,
    write: tokio::net::tcp::OwnedWriteHalf,
    renew: tokio::time::Interval,
    nonce: u64,
    last_ack: u64,
    supports_video: bool,
    adaptive: bool,
    requested_adaptive: bool,
    on_demand: bool,
    requested_video: Option<usize>,
    sent: Instant,
}

impl Subscription<'_> {
    async fn reading<T>(
        &mut self,
        read: impl std::future::Future<Output = io::Result<T>>,
    ) -> io::Result<T> {
        tokio::pin!(read);
        loop {
            tokio::select! {
                biased;
                _ = self.link.wake.notified(), if self.nonce == self.last_ack && self.nonce > 0 => {
                    self.renew.reset_immediately();
                },
                _ = self.renew.tick() => {
                    if self.nonce != self.last_ack {return Err(io::ErrorKind::TimedOut.into());}
                    self.nonce += 1;
                    let (rates, slot, quality, photos) = self.link.subscription(self.supports_video).ok_or_else(invalid)?;
                    self.requested_video = slot;
                    let mut suffix = slot.map(|n| format!(" avc={n}")).unwrap_or_default();
                    self.requested_adaptive = self.adaptive && !rates.starts_with("dataset");
                    if self.requested_adaptive {
                        use std::fmt::Write;
                        write!(suffix, " adaptive={quality}").unwrap();
                        if self.on_demand {write!(suffix," photos={photos}").unwrap();}
                    }
                    let line = format!("{} preview {rates}{suffix} {}\n", self.link.binding,self.nonce);
                    self.sent = Instant::now();
                    timeout(Duration::from_millis(150), self.write.write_all(line.as_bytes())).await??;
                },
                next = &mut read => return next,
            }
        }
    }
}

pub(super) async fn run(link: &Link) -> io::Result<()> {
    let socket = timeout(
        Duration::from_millis(450),
        TcpStream::connect(link.endpoint),
    )
    .await??;
    socket.set_nodelay(true)?;
    let (read, write) = socket.into_split();
    // Buffer small headers only. A large read_buf can then go straight
    // from the socket into the camera allocation instead of through a
    // second 32 KiB staging buffer for most 320x240 JPEGs.
    let mut input = BufReader::with_capacity(512, read);
    let mut renew = tokio::time::interval(Duration::from_millis(750));
    renew.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut sub = Subscription {
        link,
        write,
        renew,
        nonce: 0,
        last_ack: 0,
        supports_video: false,
        adaptive: false,
        requested_adaptive: false,
        on_demand: false,
        requested_video: None,
        sent: Instant::now(),
    };
    let mut active_video = None;
    let mut adaptive = false;
    let mut anchor: Option<Anchor> = None;
    let mut last_host_time = 0;
    let mut bytes = [0; 4096];
    loop {
        let (h, received) = sub.reading(directory(&mut input, link, &mut bytes)).await?;
        if h.nonce < sub.last_ack || h.nonce > sub.nonce || h.sent_ms < last_host_time {
            return Err(invalid());
        }
        last_host_time = h.sent_ms;
        let renewed = h.nonce > sub.last_ack;
        let sent = sub.sent;
        if renewed {
            let sample = Anchor::measure(sent, received, h.received_ms, h.sent_ms)?;
            if anchor.is_none_or(|a| {
                a.error_ms > sample.error_ms || a.local.elapsed() >= Duration::from_secs(3)
            }) {
                anchor = Some(sample);
            }
            // Do not spend a whole 750 ms renewal interval streaming
            // JPEGs when the very first acknowledgement advertises AVC.
            if sub.last_ack == 0
                && (h.adaptive || h.h264)
                && link
                    .state
                    .lock()
                    .unwrap()
                    .feeds
                    .iter()
                    .any(|f| f.demand.is_some())
            {
                sub.renew.reset_immediately();
            }
            {
                let mut state=link.state.lock().unwrap();
                state.supports_dataset=h.dataset_v1;
                state.dataset_pacing=h.dataset_pacing;
            }
            sub.supports_video = h.h264;
            active_video = sub.requested_video;
            adaptive = sub.requested_adaptive && h.adaptive;
            sub.adaptive = h.adaptive;
            sub.on_demand = h.on_demand;
            sub.last_ack = h.nonce;
        }
        let reference = anchor.ok_or_else(invalid)?;
        for meta in &h.frames {
            if (meta.repeat_ms.is_some() && !adaptive)
                || (meta.previous_ms.is_some() && active_video != Some(meta.index()?))
            {
                return Err(invalid());
            }
        }
        for meta in &h.frames {
            let index = meta.index()?;
            let image = if let Some(previous) = meta.repeat_ms {
                Body::Repeat(previous)
            } else {
                Body::Image(
                    sub.reading(read_image(&mut input, link, index, meta))
                        .await?,
                )
            };
            let arrived = Instant::now();
            if let Some(at) = reference.capture(meta.captured_ms, arrived) {
                if h.dataset && h.dataset_v1 && !meta.preview && meta.previous_ms.is_none() {
                    if let Body::Image(bytes) = &image {
                        let state = link.state.lock().unwrap();
                        if state.live() && state.active && state.feeds[index].healthy {
                            if let Some(tx) = &state.dataset {
                                let _ = tx.try_send((index, meta.captured_ms, bytes.clone()));
                            }
                        }
                    }
                }
                link.publish_timed(
                    index,
                    meta.captured_ms,
                    at,
                    reference.error_ms,
                    meta.preview,
                    meta.previous_ms,
                    image,
                    Some((arrived, h.sent_ms - meta.captured_ms)),
                );
            }
        }
        let now = Instant::now();
        // Exclude capture, encoding and remote work. A batch's send stamp
        // reveals queued bytes as well as slow bodies. Only count delay
        // outside the anchor uncertainty or directly observed on the body.
        let pressure = if renewed {
            let peer = Duration::from_millis(h.sent_ms - h.received_ms);
            Delay::Renewal(
                received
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
            Delay::Delivery(transit.max(now.saturating_duration_since(received)))
        };
        if link.state.lock().unwrap().feedback(now, pressure) {
            link.wake.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // The buffer tests collect each body so its identity can be checked.
    async fn batch(
        input: &mut (impl AsyncRead + Unpin),
        link: &Link,
    ) -> io::Result<[Option<Arc<Vec<u8>>>; 5]> {
        let mut bytes = [0; 4096];
        let (header, _) = directory(input, link, &mut bytes).await?;
        let mut images = std::array::from_fn(|_| None);
        for meta in &header.frames {
            let index = meta.index()?;
            images[index] = Some(read_image(input, link, index, meta).await?);
        }
        Ok(images)
    }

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
        // A duplicate later in the directory invalidates the batch before
        // even the first valid payload can be consumed or published.
        let meta = json!({"name":"front_left","bytes":4,"preview":false,"capturedMs":42});
        let header = json!({"binding":"test","nonce":1,"receivedMs":42,"sentMs":43,
            "frames":[meta,meta]})
        .to_string();
        let mut bytes = (header.len() as u32).to_be_bytes().to_vec();
        bytes.extend(header.as_bytes());
        bytes.extend([255, 216, 255, 217]);
        let mut stream = bytes.as_slice();
        assert!(batch(&mut stream, &test).await.is_err());
        assert_eq!(stream, &[255, 216, 255, 217]);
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
            for (index, image) in result.into_iter().enumerate() {
                let jpeg = image.unwrap();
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
            for (i, image) in batch.into_iter().enumerate() {
                let image = image.unwrap();
                if Some(image.as_ptr() as usize) == spares[i] {
                    reuses += 1;
                }
                link.publish(i, tick as u64, Instant::now(), 1., false, image);
                let frame = link.state.lock().unwrap().feeds[i].latest.clone().unwrap();
                let Payload::Preview(body) = frame.reply(i, &args, Duration::ZERO, None, false)
                else {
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
