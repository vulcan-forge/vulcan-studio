use super::*;
use tokio::net::TcpListener;

const BINDING: &str = "test-01:test-boot:sourccey-v1-p3-mirrored";
fn observation() -> Value {
    json!({"state":{"z.pos":0.0,"left_shoulder_pan.pos":0.0,"right_gripper.pos":20.0},
        "telemetry":{"host_time_ms":chrono::Utc::now().timestamp_millis(),
        "capabilities":{"base_ready":true,"lift_ready":true,"command_expiry":true,"stop_motion":true,
            "joint_feedback":true,"joint_units":"normalized","arms":{"left":{"ready":true},"right":{"ready":true}}},
        "control":{"actions_enabled":true,"owner":null,"drivers":{},"studio_parts":["base","lift","left","right"]}}})
}

fn drive(n: u64) -> Value {
    json!({"operation":"drive","controllerId":"local","sequence":n,"linkEpoch":"epoch","direction":"forward","speed":0.2,"durationMs":350})
}
fn release(n: u64) -> Value {
    json!({"operation":"release","controllerId":"local","sequence":n})
}

#[test]
fn operator_fences_grants_driver_changes_and_expired_inputs() {
    let now = Instant::now();
    for mutate in [
        "denied", "driver", "owner", "disarmed", "expiry", "stop", "ready",
    ] {
        let mut o = observation();
        let t = &mut o["telemetry"];
        match mutate {
            "denied" => t["control"]["studio_parts"] = json!(["left"]),
            "driver" => t["control"]["drivers"]["base"] = json!("cloud"),
            "owner" => t["control"]["owner"] = json!("kiosk"),
            "disarmed" => t["control"]["actions_enabled"] = json!(false),
            "expiry" => t["capabilities"]["command_expiry"] = json!(false),
            "stop" => t["capabilities"]["stop_motion"] = json!(false),
            _ => t["capabilities"]["base_ready"] = json!(false),
        }
        let blocked = Sample::from(&o, now).unwrap();
        let mut motion = Motion::default();
        assert!(motion.prepare(&drive(1), blocked, now).is_err(), "{mutate}");
        let allowed = Sample::from(&observation(), now).unwrap();
        assert_eq!(
            motion.prepare(&drive(2), allowed, now).unwrap().1,
            Some(Action::Base([0.2, 0., 0.]))
        );
        assert!(motion.prepare(&drive(2), allowed, now).is_err());
        let mut other = release(4);
        other["controllerId"] = json!("someone-else");
        assert!(motion.prepare(&other, allowed, now).is_err());
        assert_eq!(motion.tick(blocked, now + Duration::from_millis(55)), None);
        assert_eq!(motion.tick(allowed, now + Duration::from_millis(110)), None);
        assert_eq!(
            motion
                .prepare(&json!({"operation":"stop"}), blocked, now)
                .unwrap()
                .1,
            Some(Action::Stop)
        );
        assert!(motion
            .prepare(&drive(3), allowed, now + Duration::from_millis(800))
            .is_err());
    }
}

#[test]
fn servo_limits_waypoints_and_independent_jog_continuations() {
    let now = Instant::now();
    let fresh = Sample::from(&observation(), now).unwrap();
    let mut motion = Motion::default();
    let mut cmd = json!({"operation":"servo","controllerId":"local","sequence":1,"side":"left","joint":"shoulder_pan","target":7.0,"jogDirection":1});
    assert!(motion.prepare(&cmd, fresh, now).is_err());
    cmd["sequence"] = json!(2);
    cmd["target"] = json!(5.0);
    assert_eq!(
        motion.prepare(&cmd, fresh, now).unwrap().1,
        Some(Action::Joint {
            index: 0,
            target: 5.,
            feedback: true
        })
    );
    cmd["sequence"] = json!(3);
    cmd["target"] = json!(10.0);
    assert!(motion
        .prepare(&cmd, fresh, now + Duration::from_millis(24))
        .is_err());
    cmd["sequence"] = json!(4);
    assert!(motion
        .prepare(&cmd, fresh, now + Duration::from_millis(30))
        .is_ok());
    cmd["sequence"] = json!(5);
    cmd["target"] = json!(19.0);
    assert!(motion
        .prepare(&cmd, fresh, now + Duration::from_millis(60))
        .is_err());
    let mut step = json!({"operation":"servo","controllerId":"local","sequence":6,"side":"right","joint":"gripper","delta":1.0,"waypoint":19.0});
    assert!(motion
        .prepare(&step, fresh, now + Duration::from_millis(80))
        .is_err());
    step["sequence"] = json!(7);
    step["waypoint"] = json!(20.0);
    assert!(motion
        .prepare(&step, fresh, now + Duration::from_millis(90))
        .unwrap()
        .1
        .is_none());
    step["sequence"] = json!(8);
    step["waypoint"] = json!(21.0);
    assert!(motion
        .prepare(&step, fresh, now + Duration::from_millis(220))
        .is_err());
}

async fn wait_ready(control: &Control) {
    timeout(Duration::from_secs(1), async {
        while !control.ready() {
            assert!(!control.lost());
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
}
async fn read_packet(socket: &mut TcpStream) -> Vec<u8> {
    let mut packet = vec![0; socket.read_u16().await.unwrap() as usize];
    socket.read_exact(&mut packet).await.unwrap();
    packet
}
async fn fixture() -> (Arc<Control>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control = Arc::new(Control::at(
        listener.local_addr().unwrap(),
        BINDING.into(),
        "epoch".into(),
    ));
    control.observe(&observation(), Instant::now());
    let (mut peer, _) = listener.accept().await.unwrap();
    assert_eq!(read_packet(&mut peer).await, BINDING.as_bytes());
    peer.write_u8(1).await.unwrap();
    wait_ready(&control).await;
    (control, peer)
}

#[tokio::test]
async fn release_is_sent_while_move_ack_pending_and_no_replay_after_disconnect() {
    let (control, mut peer) = fixture().await;
    let mut wrong = drive(1);
    wrong["linkEpoch"] = json!("previous");
    assert!(control.command(&wrong).await.is_err());
    let first = control.clone();
    let start = tokio::spawn(async move { first.command(&drive(1)).await });
    let frame = read_packet(&mut peer).await;
    assert_eq!(&frame[..3], &[34, 15, 13]);
    assert_eq!(&frame[3..7], &0.2f32.to_le_bytes());
    let second = control.clone();
    let release_task = tokio::spawn(async move { second.command(&release(2)).await });
    let zero = timeout(Duration::from_millis(120), read_packet(&mut peer))
        .await
        .unwrap();
    assert_eq!(&zero[3..7], &0f32.to_le_bytes());
    let mut ack = [0; 13];
    ack[0] = 1;
    ack[8] = 1;
    for _ in 0..2 {
        peer.write_all(&ack).await.unwrap()
    }
    assert_eq!(
        start.await.unwrap().unwrap()["controlReceipt"]["receivedMs"],
        1
    );
    assert_eq!(release_task.await.unwrap().unwrap()["status"], "released");
    assert!(!control.status()["active"].as_bool().unwrap());
    drop(peer);
    timeout(Duration::from_secs(1), async {
        while !control.lost() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    assert!(control.command(&drive(3)).await.is_err());
}

#[tokio::test]
async fn missing_ack_invalidates_whole_epoch_and_stops_renewals() {
    let (control, mut peer) = fixture().await;
    let first = control.clone();
    let start = tokio::spawn(async move { first.command(&drive(1)).await });
    read_packet(&mut peer).await;
    assert!(start.await.unwrap().is_err());
    assert!(control.lost());
    assert!(peer.read_u8().await.is_err());
}

#[tokio::test]
#[ignore = "Set KIOSK_CONTROL_FIXTURE to the compiled native_control fixture. Loopback only."]
async fn kiosk_native_control_loopback() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut child =
        tokio::process::Command::new(std::env::var_os("KIOSK_CONTROL_FIXTURE").unwrap())
            .args(["control_fixture", "--ignored", "--nocapture"])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let addr: SocketAddr = loop {
        let line = lines.next_line().await.unwrap().unwrap();
        if let Some(endpoint) = line.strip_prefix("CONTROL_ADDR=") {
            break endpoint.parse().unwrap();
        }
    };
    assert!(addr.ip().is_loopback());
    let control = Control::at(addr, BINDING.into(), "epoch".into());
    wait_ready(&control).await;
    // Running the two Kiosk fixture tests together exercises receipts
    // during five-camera streaming. No LAN interface or physical driver.
    if std::env::var_os("KIOSK_CONTROL_LOAD").is_some() {
        tokio::time::sleep(Duration::from_millis(350)).await;
        let mut timings = Vec::with_capacity(120);
        let mut ticks = tokio::time::interval(Duration::from_millis(18));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        for n in 1..=120 {
            ticks.tick().await;
            let mut cmd = if n % 2 == 1 { drive(n) } else { release(n) };
            cmd["controllerId"] = json!("load-test");
            control.observe(&observation(), Instant::now());
            let ack = control.command(&cmd).await.unwrap();
            timings.push(ack["controlReceipt"]["wireRoundTripMs"].as_f64().unwrap());
        }
        timings.sort_by(f64::total_cmp);
        eprintln!(
            "120 simulated command round trips in ms, p50 {:.3}, p95 {:.3}, p99 {:.3}, max {:.3}",
            timings[59], timings[113], timings[118], timings[119]
        );
    }
    let mut lift = drive(3);
    lift["direction"] = json!("up");
    let servo = json!({"operation":"servo","controllerId":"local","sequence":5,"side":"left","joint":"shoulder_pan","target":2.0});
    for cmd in [
        drive(1),
        release(2),
        lift,
        release(4),
        servo,
        json!({"operation":"stop"}),
    ] {
        control.observe(&observation(), Instant::now());
        let result = control.command(&cmd).await.unwrap();
        assert!(result["controlReceipt"]["receivedMs"].is_u64());
        eprintln!("{}: {}", cmd["operation"], result["controlReceipt"]);
    }
    control.close();
    assert!(child.wait().await.unwrap().success());
}

#[tokio::test]
async fn stale_submitted_intent_rejected_and_revocation_latched() {
    let (control, mut peer) = fixture().await;
    assert!(control
        .command_at(&drive(1), Some(chrono::Utc::now().timestamp_millis() - 301))
        .await
        .is_err());
    let actor = control.clone();
    let pending = tokio::spawn(async move { actor.command(&drive(2)).await });
    let _ = read_packet(&mut peer).await;
    let mut ack = [0u8; 13];
    ack[0] = 1;
    ack[8] = 1;
    peer.write_all(&ack).await.unwrap();
    pending.await.unwrap().unwrap();
    let mut denied = observation();
    denied["telemetry"]["control"]["studio_parts"] = json!([]);
    control.observe(&denied, Instant::now());
    control.observe(&observation(), Instant::now());
    assert!(control.lost());
    assert!(control.command(&drive(3)).await.is_err());
    timeout(Duration::from_millis(500), async {
        let mut remaining = Vec::new();
        peer.read_to_end(&mut remaining).await.unwrap();
        if !remaining.is_empty() {
            assert_eq!(&remaining[5..9], &0f32.to_le_bytes());
            assert_eq!(
                remaining.len(),
                2 + u16::from_be_bytes([remaining[0], remaining[1]]) as usize
            );
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn congestion_signal_excludes_owner_time_and_stays_on_its_epoch() {
    let (control, mut peer) = fixture().await;
    let (sibling, _other) = fixture().await;
    let sender = control.clone();
    let command =
        tokio::spawn(async move { sender.command(&json!({"operation":"stop"})).await.unwrap() });
    read_packet(&mut peer).await;
    tokio::time::sleep(Duration::from_millis(12)).await;
    let mut ack = [0; 13];
    ack[0] = 1;
    ack[8] = 1;
    ack[9..].copy_from_slice(&10_000u32.to_be_bytes());
    peer.write_all(&ack).await.unwrap();
    let result = command.await.unwrap();
    let elapsed = result["controlReceipt"]["wireRoundTripMs"]
        .as_f64()
        .unwrap();
    let peak_ms = control.take_network_peak().as_secs_f64() * 1000.;
    assert!(peak_ms > 0.);
    assert!((elapsed - 10. - peak_ms).abs() < 0.0011);
    assert_eq!(control.take_network_peak(), Duration::ZERO);
    assert_eq!(sibling.take_network_peak(), Duration::ZERO);
    control.close();
    sibling.close();
}
