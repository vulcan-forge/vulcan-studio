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

fn request(name: &str) -> Value {
    json!({"ipAddress":"192.168.1.2","deviceId":"test-01","binary":true,"camera":name,"ifFrameId":"initial","targetFps":12})
}

fn unpack(reply: Option<Payload>) -> (Value, Vec<u8>) {
    let Some(Payload::Preview(packet)) = reply else {
        panic!("expected binary response")
    };
    let n = packet.iter().position(|&b| b == 10).unwrap();
    (
        serde_json::from_slice(&packet[..n]).unwrap(),
        packet[n + 1..].to_vec(),
    )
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
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut command =
        tokio::process::Command::new(std::env::var_os("KIOSK_CAMERA_FIXTURE").unwrap());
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
    let mut readers = tokio::task::JoinSet::new();
    for name in NAMES {
        let link = link.clone();
        readers.spawn(async move {
            let mut args = request(name);
            args["targetFps"] = json!(if name == "front_left" { 12 } else { 3 });
            let mut count = 0;
            let mut ages = Vec::new();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(3) {
                let (meta, body) = unpack(link.read(&args).await.unwrap());
                assert_eq!(meta["camera"], name);
                assert_eq!(meta["eventDriven"], true);
                let sample = meta["sampleId"].as_str().unwrap().parse::<u64>().unwrap();
                assert!(args["afterSample"].as_u64().is_none_or(|s| sample > s));
                if meta["unchanged"] == true {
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
            ages.sort_by(f64::total_cmp);
            eprintln!(
                "{name}: {count} captures, p95 synthetic capture to Rust reply {:.1} ms",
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
