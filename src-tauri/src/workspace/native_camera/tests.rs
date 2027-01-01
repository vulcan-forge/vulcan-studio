mod congestion_loopback;
use super::*;

const BINDING: &str = "test-01:test-boot:sourccey-v1-p3-mirrored";

fn fixture() -> Arc<Link> {
    let link = Arc::new(Link::new(
        "127.0.0.1:1".parse().unwrap(),
        BINDING.into(),
        "a".repeat(32),
    ));
    {
        let mut state = link.state.lock().unwrap();
        state.active = true;
        state.until = Instant::now() + Duration::from_secs(6);
        state.task = Some(tokio::spawn(std::future::pending::<()>()).abort_handle());
        for f in &mut state.feeds {
            f.healthy = true;
        }
    }
    link
}

#[tokio::test]
async fn recording_lease_is_capability_and_epoch_bound() {
    let hub = Hub::default();
    let link = fixture();
    let ip = Ipv4Addr::new(192, 168, 1, 2);
    hub.0.lock().unwrap().insert(ip, link.clone());
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    assert!(hub.subscribe(ip, &link.epoch, tx.clone()).is_err());
    link.state.lock().unwrap().supports_dataset = true;
    assert!(hub.subscribe(ip, "wrong", tx.clone()).is_err());
    assert!(hub
        .subscribe(Ipv4Addr::LOCALHOST, &link.epoch, tx.clone())
        .is_err());
    let lease = hub.subscribe(ip, &link.epoch, tx.clone()).unwrap();
    assert!(hub.subscribe(ip, &link.epoch, tx).is_err());
    assert_eq!(link.rates().as_deref(), Some("dataset"));
    let mut args = request(NAMES[0]);
    args["afterSample"] = json!(100);
    link.publish(0, 133, Instant::now(), 0., false, vec![1]);
    let next = link.read(&args);
    tokio::pin!(next);
    assert!(tokio::time::timeout(Duration::from_millis(8), &mut next)
        .await
        .is_err());
    link.publish(0, 199, Instant::now(), 0., false, vec![2]);
    assert_eq!(unpack(next.await.unwrap()).1, vec![2]);
    link.state.lock().unwrap().feeds[0].demand = None;
    drop(lease);
    assert_eq!(link.rates().as_deref(), Some("-"));
    link.close();
}

#[tokio::test]
async fn advancing_preview_transfers_exclusive_jpeg_without_copy() {
    let link = fixture();
    let mut bytes = Vec::with_capacity(4096);
    bytes.extend_from_slice(&[255, 216, 1, 255, 217]);
    let pointer = bytes.as_ptr() as usize;
    link.publish(0, 10, Instant::now(), 0., true, bytes);
    let mut args = request(NAMES[0]);
    args["afterSample"] = json!(9);
    let Some(Payload::Preview(data)) = link.read(&args).await.unwrap() else {
        panic!()
    };
    assert_eq!(data.as_ptr() as usize, pointer);
    assert_eq!(&data[..5], &[255, 216, 1, 255, 217]);
    link.close();
}

fn request(name: &str) -> Value {
    json!({"ipAddress":"192.168.1.2","deviceId":"test-01","binary":true,"camera":name,"ifFrameId":"initial","targetFps":12})
}

fn unpack(reply: Option<Payload>) -> (Value, Vec<u8>) {
    let Some(Payload::Preview(packet)) = reply else {
        panic!("expected binary response")
    };
    let n = packet.iter().rposition(|&b| b == 10).unwrap();
    if n + 1 == packet.len() {
        (serde_json::from_slice(&packet[..n]).unwrap(), Vec::new())
    } else {
        (
            serde_json::from_slice(&packet[n + 1..]).unwrap(),
            packet[..n].to_vec(),
        )
    }
}

#[tokio::test]
async fn waiting_read_needs_new_sample_and_respects_snapshot_boundary() {
    let link = fixture();
    let mut args = request(NAMES[0]);
    link.publish(0, 7, Instant::now(), 2., false, vec![1, 2, 3]);
    let (first, image) = unpack(link.read(&args).await.unwrap());
    assert_eq!(image, vec![1, 2, 3]);
    args["afterSample"] = json!(7);
    args["ifFrameId"] = first["frameId"].clone();
    let next = link.read(&args);
    tokio::pin!(next);
    assert!(tokio::time::timeout(Duration::from_millis(10), &mut next)
        .await
        .is_err());
    link.publish(1, 8, Instant::now(), 2., false, vec![5]);
    link.publish(0, 6, Instant::now(), 2., false, vec![5]);
    assert!(tokio::time::timeout(Duration::from_millis(10), &mut next)
        .await
        .is_err());
    link.publish(0, 8, Instant::now(), 2., false, vec![1, 2, 3]);
    let (same, body) = unpack(next.await.unwrap());
    assert!(body.is_empty() && same["unchanged"] == true && same["sampleId"] == "8");
    assert_eq!(same["frameId"], first["frameId"]);
    assert!(same["waitMs"].as_f64().unwrap() >= 10.);
    link.publish(0, 9, Instant::now(), 2., true, vec![7]);
    link.publish(0, 10, Instant::now(), 2., true, vec![8]);
    let (last, image) = unpack(link.read(&request(NAMES[0])).await.unwrap());
    assert_eq!(image, vec![8]);
    assert_eq!(last["sampleId"], "10");
    let Some(Payload::Json(full)) = link.read(&json!({"camera":NAMES[0]})).await.unwrap() else {
        panic!()
    };
    assert_eq!(full["jpegBase64"], "AQID");
    assert!(full.get("frameId").is_none());
    link.close();
}

#[tokio::test]
async fn connector_revocation_fences_pending_reads_and_discards_cached_frames() {
    let hub = Hub::default();
    let link = fixture();
    hub.0
        .lock()
        .unwrap()
        .insert("192.168.1.2".parse().unwrap(), link.clone());
    let mut args = request(NAMES[0]);
    args["deviceId"] = json!("different");
    assert!(hub.read(&mut args).await.is_err());
    let mut args = request(NAMES[0]);
    args["ipAddress"] = json!("192.168.1.7");
    assert!(hub.read(&mut args).await.unwrap().is_none());
    let mut args = request(NAMES[0]);
    link.publish(
        0,
        1,
        Instant::now() - Duration::from_millis(499),
        4.,
        false,
        vec![10],
    );
    let read = hub.read(&mut args);
    tokio::pin!(read);
    assert!(tokio::time::timeout(Duration::from_millis(10), &mut read)
        .await
        .is_err());
    hub.report(json!({"ip":"192.168.1.2","closed":true}));
    assert!(matches!(read.await,Err(e) if e == CHANGED));
    assert!(link.state.lock().unwrap().feeds[0].original.is_none());
    assert!(hub.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn permission_and_health_transitions_stop_delivery() {
    let hub = Hub::default();
    let mut report = json!({"ip":"192.168.1.2","epoch":"a".repeat(32),"observed":wall(),
        "binding":BINDING,"active":true,"healthy":["front_left"]});
    hub.report(report.clone());
    let link = hub.0.lock().unwrap().values().next().unwrap().clone();
    assert!(link.read(&request("wrist_left")).await.is_err());
    link.publish(0, 1, Instant::now(), 2., false, vec![2]);
    report["healthy"] = json!([]);
    hub.report(report.clone());
    assert!(link.state.lock().unwrap().feeds[0].latest.is_none());
    report["epoch"] = json!("b".repeat(32));
    hub.report(report.clone());
    assert!(link.state.lock().unwrap().closed);
    report["binding"] = json!("bad binding");
    hub.report(report);
    assert!(hub.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unconfirmed_native_port_failure_allows_epoch_checked_legacy_fallback() {
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let hub = Hub::default();
    let link = Arc::new(Link::new(address, BINDING.into(), "a".repeat(32)));
    {
        let mut s = link.state.lock().unwrap();
        s.until = Instant::now() + Duration::from_secs(3);
        s.feeds[0].healthy = true;
    }
    hub.0
        .lock()
        .unwrap()
        .insert("192.168.1.2".parse().unwrap(), link.clone());
    let mut args = request(NAMES[0]);
    assert!(hub.read(&mut args).await.unwrap().is_none());
    assert_eq!(args["requiredEpoch"], link.epoch);
    link.state.lock().unwrap().active = true;
    assert!(hub.read(&mut args).await.is_err());
    hub.clear();
}

#[tokio::test]
#[ignore = "set KIOSK_CAMERA_FIXTURE to the compiled Kiosk camera_fixture test executable"]
async fn kiosk_native_camera_loopback() {
    camera_loopback(false).await;
}

#[tokio::test]
#[ignore = "requires KIOSK_CAMERA_FIXTURE from Kiosk"]
async fn kiosk_native_dataset_loopback() {
    camera_loopback(true).await;
}

async fn camera_loopback(dataset: bool) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut command =
        tokio::process::Command::new(std::env::var_os("KIOSK_CAMERA_FIXTURE").unwrap());
    let video = std::env::var_os("KIOSK_AVC_FIXTURE").is_some();
    if video {
        command.env("SOURCCEY_H264_ENCODER", "test_libx264");
    }
    command
        .args(["camera_fixture", "--ignored", "--nocapture"])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command.spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let address: SocketAddr = loop {
        let line = lines.next_line().await.unwrap().expect("fixture stopped");
        if let Some(addr) = line.strip_prefix("CAMERA_ADDR=") {
            break addr.parse().unwrap();
        }
    };
    assert!(address.ip().is_loopback());
    let link = Arc::new(Link::new(address, BINDING.into(), "a".repeat(32)));
    {
        let mut s = link.state.lock().unwrap();
        s.until = Instant::now() + Duration::from_secs(9);
        s.active = true;
        for f in &mut s.feeds {
            f.healthy = true;
        }
        link.start(&mut s);
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(link
        .state
        .lock()
        .unwrap()
        .feeds
        .iter()
        .all(|f| f.latest.is_none()));
    if dataset {
        let hub = Hub::default();
        let ip = Ipv4Addr::new(192, 168, 1, 2);
        hub.0.lock().unwrap().insert(ip, link.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(25);
        let lease = hub.subscribe(ip, &link.epoch, tx).unwrap();
        let mut counts = [0usize; 5];
        let mut last = [0u64; 5];
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(2) {
            let (i, stamp, jpeg) = tokio::time::timeout(Duration::from_secs(1), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                stamp > last[i] && jpeg.starts_with(&[255, 216]) && jpeg.ends_with(&[255, 217])
            );
            last[i] = stamp;
            counts[i] += 1;
        }
        println!(
            "Full JPEG deliveries per camera over {:?}: {:?}",
            begin.elapsed(),
            counts
        );
        assert!(counts.iter().all(|&n| n > 32));
        drop(lease);
        assert_eq!(link.rates().as_deref(), Some("-"));
        link.close();
        assert!(child.wait().await.unwrap().success());
        return;
    }
    let mut readers = tokio::task::JoinSet::new();
    for name in NAMES {
        let link = link.clone();
        readers.spawn(async move {
            let mut args = request(name);
            args["targetFps"] = json!(if name == "front_left" { 12 } else { 3 });
            args["h264"] = json!(video);
            let mut count:usize = 0;
            let mut coded = 0;
            let mut payload_bytes = 0;
            let mut coded_bytes = 0;
            let mut photographed = false;
            let mut quiet = false;
            let mut ages = Vec::new();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(3) {
                let (meta, body) = unpack(link.read(&args).await.unwrap());
                assert_eq!(meta["camera"], name);
                assert_eq!(meta["eventDriven"], true);
                assert!(meta["stagesMs"].as_array().is_some_and(|v|v.len()==3 && v.iter().all(|ms|ms.as_f64().is_some_and(|v|v>=0.))));
                quiet |= meta["quiet"] == true;
                payload_bytes += body.len();
                let sample = meta["sampleId"].as_str().unwrap().parse::<u64>().unwrap();
                assert!(args["afterSample"].as_u64().is_none_or(|s| sample > s));
                if let Some(reference) = meta["previousMs"].as_str() {
                    assert!(video && name == "front_left");
                    assert!(reference.parse::<u64>().unwrap() < sample);
                    assert!(body.starts_with(&[0, 0, 0, 1]) || body.starts_with(&[0, 0, 1]));
                    coded += 1;
                    coded_bytes += body.len();
                    if !photographed && start.elapsed()>Duration::from_secs(1) {
                        let Some(Payload::Json(photo))=link.read(&json!({"camera":name})).await.unwrap() else {panic!()};
                        assert!(STANDARD.decode(photo["jpegBase64"].as_str().unwrap()).unwrap().starts_with(&[255,216]));
                        photographed=true;
                    }
                } else if meta["unchanged"] == true {
                    assert!(body.is_empty());
                    assert_eq!(meta["frameId"], args["ifFrameId"]);
                } else {
                    assert!(body.starts_with(&[255, 216]) && body.ends_with(&[255, 217]));
                }
                let age = (wall() - meta["observedAt"].as_f64().unwrap()) * 1000.;
                assert!((0.0..500.).contains(&age));
                ages.push(age);
                args["afterSample"] = json!(sample);
                args["ifFrameId"] = meta["frameId"].clone();
                count += 1;
            }
            if name == "wrist_right" {
                assert!(quiet, "a stationary scene never became quiet");
                assert!(payload_bytes < 2 * 1024, "stationary frame decoded repeatedly");
            }
            if name == "front_left" && video {
                assert!(photographed && coded >= count.saturating_sub(5), "unnecessary JPEGs: {coded}/{count}");
                eprintln!("{coded}/{count} negotiated H.264 samples ({coded_bytes} AVC bytes)");
            }
            ages.sort_by(f64::total_cmp);
            eprintln!(
                "{name}: {count} captures, {payload_bytes} preview bytes, p95 synthetic capture to Rust reply {:.1} ms",
                ages[(count * 95_usize).div_ceil(100) - 1]
            );
            assert!(count >= 8);
        });
    }
    while let Some(result) = readers.join_next().await {
        result.unwrap();
    }
    // Wait for all subscriptions to expire, then wake with a snapshot only.
    tokio::time::sleep(Duration::from_millis(2800)).await;
    assert!(link.state.lock().unwrap().feeds.iter().all(|f| f
        .latest
        .as_ref()
        .is_none_or(|v| v.captured.elapsed() > Duration::from_millis(500))));
    assert_eq!(link.rates().as_deref(), Some("-"));
    let Some(Payload::Json(photo)) = link.read(&json!({"camera":"front_left"})).await.unwrap()
    else {
        panic!()
    };
    assert!(STANDARD
        .decode(photo["jpegBase64"].as_str().unwrap())
        .unwrap()
        .starts_with(&[255, 216]));
    link.close();
    assert!(child.wait().await.unwrap().success());
}

#[tokio::test]
async fn idle_releases_images_and_a_failed_route_does_not_spin() {
    let link = fixture();
    link.publish(0, 7, Instant::now(), 2., false, vec![1]);
    assert_eq!(link.rates().as_deref(), Some("-"));
    assert!(link.state.lock().unwrap().feeds[0].original.is_none());
    let hub = Hub::default();
    let ip: Ipv4Addr = "192.168.1.2".parse().unwrap();
    hub.0.lock().unwrap().insert(ip, link.clone());
    hub.report(json!({"ip":ip,"binding":BINDING,"epoch":"a".repeat(32),
        "observed":wall(),"active":false,"healthy":["front_left"]}));
    assert!(link.state.lock().unwrap().closed);
    let mut args = request("front_left");
    assert!(hub.read(&mut args).await.unwrap().is_none());
    assert!(hub.0.lock().unwrap()[&ip]
        .state
        .lock()
        .unwrap()
        .task
        .is_none());
}

#[tokio::test]
async fn jpeg_spares_never_alias_a_reader_or_an_original() {
    let link = fixture();
    let publish = |sample, value, preview| {
        let mut buffer = link.receive_buffer(0, 4096);
        let bytes = Arc::get_mut(&mut buffer).unwrap();
        bytes.clear();
        bytes.resize(4096, value);
        let address = bytes.as_ptr();
        link.publish(0, sample, Instant::now(), 1., preview, buffer);
        address
    };
    let first = publish(1, 10, false);
    let second = publish(2, 20, false);
    assert_ne!(first, second);
    assert_eq!(publish(3, 30, false), first);
    let held = link.state.lock().unwrap().feeds[0]
        .original
        .clone()
        .unwrap();
    let preview = publish(4, 40, true);
    assert_eq!(preview, second);
    let third = publish(5, 50, true);
    assert_ne!(third, first);
    let state = link.state.lock().unwrap();
    assert_eq!(
        state.feeds[0].original.as_ref().unwrap().jpeg.as_ptr(),
        first
    );
    assert_eq!(state.feeds[0].latest.as_ref().unwrap().jpeg.as_ptr(), third);
    drop(state);
    for sample in 6..100 {
        assert_ne!(publish(sample, sample as u8, false), first);
    }
    assert!(held.jpeg.iter().all(|&v| v == 30));
    assert!(link.state.lock().unwrap().feeds[0].spare.is_some());
    link.close();
    assert!(link.state.lock().unwrap().feeds[0].spare.is_none());
}

#[tokio::test]
async fn video_requires_opt_in_and_never_replaces_an_original() {
    let link = fixture();
    let mut args = request(NAMES[0]);
    link.publish(0, 1, Instant::now(), 2., false, vec![1, 2, 3]);
    args["h264"] = json!(true);
    link.read(&args).await.unwrap();
    assert_eq!(link.subscription(false).unwrap().1, None);
    assert_eq!(link.subscription(true).unwrap().1, Some(0));
    link.publish_image(
        0,
        2,
        Instant::now(),
        2.,
        true,
        Some(0),
        Body::Image(Arc::new(vec![0, 0, 1, 101, 55])),
    );
    let (meta, bytes) = unpack(link.read(&args).await.unwrap());
    assert_eq!(meta["previousMs"], "0");
    assert_eq!(bytes, vec![0, 0, 1, 101, 55]);
    let Some(Payload::Json(photo)) = link.read(&json!({"camera":NAMES[0]})).await.unwrap() else {
        panic!()
    };
    assert_eq!(photo["jpegBase64"], "AQID");
    args["h264"] = json!(false);
    let (meta, bytes) = unpack(link.read(&args).await.unwrap());
    assert!(meta.get("previousMs").is_none());
    assert_eq!(bytes, vec![1, 2, 3]);
    assert_eq!(link.subscription(true).unwrap().1, None);
    link.close();
}

#[tokio::test]
async fn silent_delivery_retires_the_camera_socket_but_not_a_healthy_sibling() {
    let link = fixture();
    let mut pending = link.read(&request(NAMES[0])).await;
    assert_eq!(pending.err().as_deref(), Some(STALE));
    assert!(link.state.lock().unwrap().task.is_none());
    assert!(link.state.lock().unwrap().retry > Instant::now());
    // Do not release the fallback until the host confirms handoff.
    pending = link.read(&request(NAMES[0])).await;
    assert!(pending.is_err());
    link.state.lock().unwrap().active = false;
    assert!(link.read(&request(NAMES[0])).await.unwrap().is_none());
    link.close();

    let link = fixture();
    let until = Instant::now() + Duration::from_secs(2);
    link.publish(1, 1, Instant::now(), 1., false, vec![1]);
    let mut state = link.state.lock().unwrap();
    assert!(!state.delivery_stalled());
    let waiting = state.feeds[0].signal.subscribe();
    state.feeds[0].photo_until = Some(Instant::now());
    assert!(state.delivery_stalled());
    drop(waiting);
    assert!(!state.delivery_stalled());
    state.feeds[0].demand = Some((5, until));
    assert!(state.delivery_stalled());
    state.feeds[1].demand = Some((5, until));
    assert!(!state.delivery_stalled());
    drop(state);
    link.close();
}

#[tokio::test]
async fn jpeg_growth_reuses_the_exclusive_handle_and_per_feed_expiry_releases_it() {
    let link = fixture();
    let buf = Arc::new(vec![0; 4096]);
    let handle = Arc::as_ptr(&buf);
    link.state.lock().unwrap().feeds[0].recycle(buf);
    let buf = link.receive_buffer(0, 4097);
    assert_eq!(Arc::as_ptr(&buf), handle);
    assert!((5000..=MAX_SPARE).contains(&buf.capacity()));
    link.state.lock().unwrap().feeds[0].recycle(buf);
    link.state.lock().unwrap().feeds[1].demand = Some((3, Instant::now() + Duration::from_secs(1)));
    assert_eq!(link.rates().unwrap(), "front_bottom:3");
    assert!(link.state.lock().unwrap().feeds[0].spare.is_none());
    link.close();
}

#[tokio::test]
async fn oversized_images_are_delivered_once_and_not_pooled() {
    let link = fixture();
    link.publish(0, 1, Instant::now(), 1., false, vec![1; MAX_SPARE + 1]);
    let (info, bytes) = unpack(link.read(&request(NAMES[0])).await.unwrap());
    assert_eq!(bytes.len(), MAX_SPARE + 1);
    assert_eq!(info["frameId"].as_str().unwrap().len(), 32);
    link.publish(0, 2, Instant::now(), 1., false, vec![2; 4096]);
    assert!(link.state.lock().unwrap().feeds[0].spare.is_none());
    link.publish(0, u64::MAX, Instant::now(), 1., false, vec![2; 4096]);
    let (info, bytes) = unpack(link.read(&request(NAMES[0])).await.unwrap());
    assert_eq!(info["sampleId"], u64::MAX.to_string());
    assert_eq!(bytes, vec![2; 4096]);
    assert!(link.state.lock().unwrap().feeds[0].spare.is_some());
    link.state.lock().unwrap().feeds[0].demand = None;
    assert_eq!(link.rates().as_deref(), Some("-"));
    assert!(link.state.lock().unwrap().feeds[0].spare.is_none());
    link.close();
}

#[tokio::test]
async fn priority_read_finishes_with_sibling_body_still_on_the_sender() {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
        time::timeout,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link = Arc::new(Link::new(
        listener.local_addr().unwrap(),
        BINDING.into(),
        "a".repeat(32),
    ));
    {
        let mut state = link.state.lock().unwrap();
        state.active = true;
        let until = Instant::now() + Duration::from_secs(5);
        state.until = until;
        for (i, fps) in [(4, 12), (0, 3)] {
            state.feeds[i].healthy = true;
            state.feeds[i].demand = Some((fps, until));
        }
        link.start(&mut state);
    }
    let (mut socket, _) = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut line = String::new();
    BufReader::new(&mut socket)
        .read_line(&mut line)
        .await
        .unwrap();
    assert!(line.contains("wrist_right:12"));
    let header = serde_json::to_vec(
        &json!({"binding":BINDING,"nonce":1,"receivedMs":1000,"sentMs":1000,"frames":[
            {"name":"wrist_right","bytes":5,"capturedMs":1000,"preview":false},
            {"name":"front_left","bytes":131072,"capturedMs":1000,"preview":false}
        ]}),
    )
    .unwrap();
    let mut packet = (header.len() as u32).to_be_bytes().to_vec();
    packet.extend(header);
    packet.extend_from_slice(&[255, 216, 7, 255, 217, 255, 216]);
    socket.write_all(&packet).await.unwrap();
    // Send no further bytes until the priority viewer has the first image.
    let args = request("wrist_right");
    let reply = timeout(Duration::from_millis(400), link.read(&args))
        .await
        .expect("priority blocked on sibling")
        .unwrap();
    assert_eq!(unpack(reply).1, [255, 216, 7, 255, 217]);
    assert!(link.state.lock().unwrap().feeds[0].latest.is_none());
    let mut tail = vec![42; 131068];
    tail.extend([255, 217]);
    socket.write_all(&tail).await.unwrap();
    assert_eq!(
        unpack(link.read(&request("front_left")).await.unwrap())
            .1
            .len(),
        131072
    );
    link.close();
}

#[tokio::test]
async fn exclusive_video_packet_moves_into_ipc_without_copying_or_losing_photos() {
    let link = fixture();
    let mut args = request(NAMES[0]);
    args["h264"] = json!(true);
    link.publish(0, 1, Instant::now(), 2., false, vec![1, 2, 3]);
    link.read(&args).await.unwrap();
    args["afterSample"] = json!(1);
    let mut video = Vec::with_capacity(4096);
    video.extend([0, 0, 1, 101, 55]);
    let ptr = video.as_ptr();
    link.publish_image(
        0,
        2,
        Instant::now(),
        2.,
        true,
        Some(0),
        Body::Image(Arc::new(video)),
    );
    let Some(Payload::Preview(packet)) = link.read(&args).await.unwrap() else {
        panic!()
    };
    assert_eq!(packet.as_ptr(), ptr);
    assert!(packet.starts_with(&[0, 0, 1, 101, 55, 10]));
    link.publish_image(
        0,
        2,
        Instant::now(),
        2.,
        true,
        Some(0),
        Body::Image(Arc::new(vec![9])),
    );
    {
        let s = link.state.lock().unwrap();
        assert!(s.feeds[0].latest.is_none());
        assert!(!s.delivery_stalled());
    }
    let Some(Payload::Json(photo)) = link.read(&json!({"camera":NAMES[0]})).await.unwrap() else {
        panic!()
    };
    assert_eq!(photo["jpegBase64"], "AQID");
    link.close();
}

#[tokio::test]
async fn repeats_are_bound_to_the_exact_original_feed_and_current_epoch() {
    let link = fixture();
    let at = Instant::now();
    link.publish(0, 7, at, 2., false, vec![1, 2, 3]);
    let mut args = request(NAMES[0]);
    let (first, _) = unpack(link.read(&args).await.unwrap());
    args["ifFrameId"] = first["frameId"].clone();
    args["afterSample"] = json!(7);
    link.publish_image(1, 8, at, 1., false, None, Body::Repeat(7));
    link.publish_image(0, 8, at, 1., false, None, Body::Repeat(6));
    {
        let state = link.state.lock().unwrap();
        assert!(state.feeds[1].latest.is_none());
        assert_eq!(state.feeds[0].original.as_ref().unwrap().sample, 7);
    }
    link.publish_image(0, 8, at, 1., false, None, Body::Repeat(7));
    let (next, bytes) = unpack(link.read(&args).await.unwrap());
    assert_eq!(next["unchanged"], true);
    assert_eq!(next["sampleId"], "8");
    assert!(bytes.is_empty());
    link.state.lock().unwrap().feeds[0].clear_images();
    link.publish_image(0, 9, at, 1., false, None, Body::Repeat(8));
    assert!(link.state.lock().unwrap().feeds[0].original.is_none());
    link.close();
}

#[tokio::test]
async fn concurrent_stills_share_a_request_without_downgrading_video() {
    let link = fixture();
    {
        let mut s = link.state.lock().unwrap();
        s.feeds[0].demand = Some((12, Instant::now() + Duration::from_secs(2)));
        s.feeds[0].h264 = true;
    }
    let args = json!({"camera":NAMES[0]});
    let pair = async { tokio::join!(link.read(&args), link.read(&args)) };
    tokio::pin!(pair);
    assert!(tokio::time::timeout(Duration::from_millis(5), &mut pair)
        .await
        .is_err());
    assert_eq!(
        link.subscription(true),
        Some(("front_left:12".into(), Some(0), 0, 1))
    );
    link.publish(1, 1, Instant::now(), 1., false, vec![3]);
    link.publish(0, 1, Instant::now(), 1., true, vec![4]);
    assert_eq!(link.subscription(true).unwrap().3, 1);
    link.publish(0, 2, Instant::now(), 1., false, vec![5]);
    let (a, b) = pair.await;
    for result in [a, b] {
        let Some(Payload::Json(photo)) = result.unwrap() else {
            panic!()
        };
        assert_eq!(photo["jpegBase64"], "BQ==");
    }
    assert_eq!(
        link.subscription(true),
        Some(("front_left:12".into(), Some(0), 0, 0))
    );
    link.close();
}

#[tokio::test]
async fn only_one_small_recent_preview_can_preserve_cadence_under_network_pressure() {
    let link = fixture();
    let now = Instant::now();
    let until = now + Duration::from_secs(2);
    {
        let mut s = link.state.lock().unwrap();
        s.feeds[0].demand = Some((12, until));
        s.feeds[1].demand = Some((3, until));
        s.network
            .observe(now, Delay::Delivery(Duration::from_millis(60)));
        s.network.observe(
            now + Duration::from_millis(400),
            Delay::Delivery(Duration::from_millis(60)),
        );
    }
    for (id, preview, len, expected) in [
        (1, false, 1024, 8),
        (2, true, 16000, 8),
        (3, true, 4000, 12),
    ] {
        link.publish(0, id, now, 1., preview, vec![1; len]);
        assert_eq!(
            link.rates().unwrap(),
            format!("front_left:{expected},front_bottom:3")
        );
    }
    link.state.lock().unwrap().feeds[1].demand = Some((12, until));
    assert_eq!(link.rates().unwrap(), "front_left:8,front_bottom:8");
    link.state.lock().unwrap().feeds[1].demand = Some((3, until));
    // A control cut within the cooldown must still revoke the exception.
    assert!(link.state.lock().unwrap().network.observe(
        now + Duration::from_millis(410),
        Delay::Control(Duration::from_millis(35))
    ));
    assert_eq!(link.rates().unwrap(), "front_left:8,front_bottom:3");
    link.state.lock().unwrap().network.observe(
        now + Duration::from_millis(420),
        Delay::Delivery(Duration::from_millis(180)),
    );
    assert_eq!(link.rates().unwrap(), "front_left:4,front_bottom:3");
    link.close();
}
