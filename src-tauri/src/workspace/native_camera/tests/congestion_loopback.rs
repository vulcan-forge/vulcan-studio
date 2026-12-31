//! Loopback with a delayed camera ACK, the real subscription writer and
//! binary preview replies. Separate from the opt-in physical encoder tests.
use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::{sleep, timeout},
};

#[tokio::test]
async fn lag_reduces_the_wire_rates_then_restores_original_demand() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link = Arc::new(Link::new(
        listener.local_addr().unwrap(),
        BINDING.into(),
        "c".repeat(32),
    ));
    let normal = [15, 5, 5, 5, 5];
    {
        let mut state = link.state.lock().unwrap();
        state.active = true;
        let until = Instant::now() + Duration::from_secs(15);
        state.until = until;
        for (f, rate) in state.feeds.iter_mut().zip(normal) {
            f.healthy = true;
            f.demand = Some((rate, until));
        }
        link.start(&mut state);
    }
    let (socket, peer) = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    assert!(peer.ip().is_loopback());
    socket.set_nodelay(true).unwrap();
    let (read, mut write) = socket.into_split();
    let mut requests = BufReader::new(read).lines();
    let start = Instant::now();
    let mut args = request(NAMES[0]);
    args["targetFps"] = json!(normal[0]);
    let mut reduced = false;
    let mut recovered = false;
    let mut last = 0;
    for tick in 0..12 {
        let line = timeout(Duration::from_secs(2), requests.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let mut words = line.split_ascii_whitespace();
        assert_eq!(words.next(), Some(BINDING));
        assert_eq!(words.next(), Some("preview"));
        let mut rates = [0; 5];
        for item in words.next().unwrap().split(',') {
            let (name, rate) = item.split_once(':').unwrap();
            let i = NAMES.iter().position(|v| *v == name).unwrap();
            rates[i] = rate.parse::<u8>().unwrap();
        }
        if tick > 0 {
            assert_eq!(
                words.next(),
                Some(if rates[0] < normal[0] {
                    "adaptive=1"
                } else {
                    "adaptive=0"
                })
            );
        }
        let nonce = words.next().unwrap().parse::<u64>().unwrap();
        assert!(nonce > last);
        last = nonce;
        assert_eq!(words.next(), None);
        if tick == 0 {
            assert_eq!(rates, normal);
        }
        assert!(rates[0] > rates[1]);
        for (i, &rate) in rates.iter().enumerate() {
            assert!((3..=normal[i]).contains(&rate));
        }
        // An immediate rate change can renew twice in one clock tick.
        sleep(Duration::from_millis(2)).await;
        let stamp = 1000 + start.elapsed().as_millis() as u64;
        let header = json!({"adaptive":true,"binding":BINDING,"nonce":nonce,"receivedMs":stamp,"sentMs":stamp,
            "frames":[{"name":NAMES[0],"bytes":5,"capturedMs":stamp,"preview":false}]});
        let header = serde_json::to_vec(&header).unwrap();
        let mut packet = (header.len() as u32).to_be_bytes().to_vec();
        packet.extend_from_slice(&header);
        packet.extend_from_slice(&[255, 216, tick, 255, 217]);
        // Delay transport, leaving the peer's declared processing time at 0.
        if tick == 1 {
            sleep(Duration::from_millis(95)).await;
        }
        write.write_all(&packet).await.unwrap();
        let (meta, body) = unpack(link.read(&args).await.unwrap());
        assert_eq!(body, [255, 216, tick, 255, 217]);
        assert_eq!(meta["sampleId"], stamp.to_string());
        args["afterSample"] = json!(stamp);
        args["ifFrameId"] = meta["frameId"].clone();
        eprintln!(
            "renewal {nonce} requested {rates:?}, reported cap {}",
            meta["networkFps"]
        );
        if rates[0] < normal[0] {
            assert!(rates[1] < normal[1]);
            if meta["networkFps"].as_u64().is_some_and(|v| v < 15) {
                reduced = true;
            }
        } else if reduced && meta["networkFps"].is_null() {
            recovered = true;
            break;
        }
    }
    link.close();
    assert!(reduced, "delay must reduce active subscription rates");
    assert!(recovered, "healthy renewals must release the cap");
}
