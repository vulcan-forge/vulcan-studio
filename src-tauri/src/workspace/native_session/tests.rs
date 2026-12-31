use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
#[ignore = "set SOURCCEY_ROBOT_PYTHON to a Python with pyzmq and protobuf"]
async fn real_protocol_three_with_native_receipts() {
    let mut child =
        tokio::process::Command::new(std::env::var_os("SOURCCEY_ROBOT_PYTHON").unwrap())
            .args([
                "-B",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../tests/robot_bridge/native_session_fixture.py"
                ),
            ])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
    let port = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let ip = Ipv4Addr::LOCALHOST;
    let mut pull = timeout(Duration::from_secs(2), Pull::connect((ip, port).into()))
        .await
        .unwrap()
        .unwrap();
    let bytes = timeout(Duration::from_secs(2), pull.next())
        .await
        .unwrap()
        .unwrap();
    let sample = Sample::decode(bytes, "test-01", None, None)
        .unwrap()
        .unwrap();
    let binding = sample::binding(sample.profile(), "test-01").unwrap();
    let link = Arc::new(Link {
        ip,
        device: "test-01".into(),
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
    let listener = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let peer = tokio::spawn(async move {
        let (mut peer, _) = listener.accept().await.unwrap();
        let mut buf = [0; 1024];
        let n = peer.read_u16().await.unwrap() as usize;
        peer.read_exact(&mut buf[..n]).await.unwrap();
        assert_eq!(&buf[..n], b"test-01:test-boot:sourccey-v1-p3-mirrored");
        peer.write_all(&[1]).await.unwrap();
        let n = peer.read_u16().await.unwrap() as usize;
        peer.read_exact(&mut buf[..n]).await.unwrap();
        assert!(buf[..n].windows(5).any(|s| s == b"x.vel"));
        let mut reply = vec![1];
        reply.extend(chrono::Utc::now().timestamp_millis().to_be_bytes());
        reply.extend(45u32.to_be_bytes());
        peer.write_all(&reply).await.unwrap();
    });
    let live = link.establish(&mut pull, sample, addr).await.unwrap();
    let epoch = live.epoch.clone();
    link.install(live).unwrap();
    assert_eq!(link.motion_epoch("base").unwrap(), epoch);
    assert!(link.motion_epoch("left").is_err());
    let status = link.status(true);
    assert_eq!(status["status"], "connected");
    assert_eq!(status["commandsEnabled"], true);
    assert_eq!(status["observation"]["state"]["z.pos"], 1.25);
    assert_eq!(status["observation"]["state"]["theta.vel"], -0.25);
    let telemetry = &status["observation"]["telemetry"];
    assert_eq!(telemetry["capabilities"]["lift_ready"], false);
    assert!(telemetry.get("lidar").is_none());
    assert!(link.status(false)["observation"]["telemetry"]["lidar"].is_object());
    let mut request =
        json!({"ipAddress":"127.0.0.1","camera":"front_left","binary":true,"deviceId":"wrong"});
    assert!(link.camera(&mut request).await.is_err());
    request["deviceId"] = json!("test-01");
    let Payload::Preview(bytes) = link.camera(&mut request).await.unwrap() else {
        panic!()
    };
    assert!(bytes.starts_with(&[255, 216]));
    let mut cmd = json!({"control":{"operation":"drive","direction":"forward","controllerId":"test","sequence":1,"linkEpoch":"old"}});
    assert!(link.command(&cmd).await.is_err());
    cmd["control"]["linkEpoch"] = json!(epoch);
    cmd["submittedAtMs"] = json!(chrono::Utc::now().timestamp_millis() - 310);
    assert!(link.command(&cmd).await.is_err());
    cmd["submittedAtMs"] = json!(chrono::Utc::now().timestamp_millis());
    let receipt = link.command(&cmd).await.unwrap();
    assert_eq!(receipt["controlReceipt"]["hostDispatchMs"], 0.045);
    link.retire("detached", false);
    assert!(link.motion_epoch("base").is_err());
    assert!(link.command(&cmd).await.is_err());
    assert!(link.camera(&mut request).await.is_err());
    assert_eq!(link.status(false)["status"], "stale");
    peer.await.unwrap();
    child.kill().await.unwrap();
}
