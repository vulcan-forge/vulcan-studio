use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const REV: &str = "0123456789abcdef0123456789abcdef01234567";
const META: &str = "/api/models/org/robot?blobs=true";

fn control() -> AiModelDownloadControl {
    AiModelDownloadControl {
        cancel_requested: AtomicBool::new(false),
        wake: tokio::sync::Notify::new(),
    }
}

fn manifest(path: &str) -> String {
    json!({"sha":REV,"siblings":[{"rfilename":path,"size":6,
        "lfs":{"sha256":format!("{:x}",Sha256::digest(b"abcdef"))}}]})
    .to_string()
}

async fn mock(responses: Vec<(String, String, String)>) -> (Hub, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub = Hub {
        base: Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap(),
        client: Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap(),
        token: Some("test-token".into()),
    };
    let peer = tokio::spawn(async move {
        for (path, status, body) in responses {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with(&format!("GET {path} HTTP/1.1")));
            assert!(request
                .to_lowercase()
                .contains("authorization: bearer test-token"));
            if status.starts_with("206") {
                assert!(request.to_lowercase().contains("range: bytes=3-"));
            }
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    (hub, peer)
}

#[tokio::test]
async fn pinned_resume_verifies_contents_and_preserves_existing_model_until_complete() {
    let cache = tempfile::tempdir().unwrap();
    let target = cache.path().join("robot");
    fs::create_dir(&target).unwrap();
    let file = target.join("weights.bin");
    fs::write(&file, b"oldold").unwrap();
    let path = format!("/org/robot/resolve/{REV}/weights.bin");
    let meta = (META.to_owned(), "200 OK".into(), manifest("weights.bin"));
    let (hub, peer) = mock(vec![
        meta.clone(),
        (path.clone(), "200 OK".into(), "abc".into()),
        meta.clone(),
        (
            path,
            "206 Partial Content\r\nContent-Range: bytes 3-5/6".into(),
            "def".into(),
        ),
        meta,
    ])
    .await;
    let control = control();
    let status = RefCell::new(super::super::AiModelDownloadStatus::default());
    let emit = |p: &Progress| p.apply(&mut status.borrow_mut());
    for i in 0..3 {
        let result = hub
            .download(
                "org/robot",
                cache.path(),
                &target,
                &mut Transfer::new(&control, &emit),
            )
            .await;
        if i == 0 {
            assert!(result.is_err());
            assert_eq!(fs::read(&file).unwrap(), b"oldold");
        } else {
            result.unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"abcdef");
            assert_eq!(status.borrow().downloaded_bytes, Some(6));
        }
    }
    peer.await.unwrap();
}

#[tokio::test]
async fn invalid_paths_and_bad_content_never_replace_a_model() {
    for bad in [
        "..", "a\\b", "a:b", "COM1.txt", "NUL", "", ".git", "file.", "a/b",
    ] {
        assert!(!safe_component(bad));
    }
    let cache = tempfile::tempdir().unwrap();
    let target = cache.path().join("robot");
    let (hub, peer) = mock(vec![
        (META.into(), "200 OK".into(), manifest("../other")),
        (META.into(), "200 OK".into(), manifest("config.json")),
        (
            format!("/org/robot/resolve/{REV}/config.json"),
            "200 OK".into(),
            "123456".into(),
        ),
    ])
    .await;
    for _ in 0..2 {
        assert!(hub
            .download(
                "org/robot",
                cache.path(),
                &target,
                &mut Transfer::new(&control(), &|_| {})
            )
            .await
            .is_err());
    }
    assert!(!cache.path().join("other").exists());
    assert!(!target.join("config.json").exists());
    peer.await.unwrap();
}

#[tokio::test]
async fn cancellation_interrupts_a_stalled_transfer() {
    let control = control();
    let mut transfer = Transfer::new(&control, &|_| {});
    let cancel = async {
        tokio::task::yield_now().await;
        control.cancel_requested.store(true, Ordering::Release);
        control.wake.notify_one();
    };
    let (result, ()) = tokio::join!(
        transfer.wait(std::future::pending::<reqwest::Result<()>>()),
        cancel
    );
    assert!(result.unwrap_err().contains("cancelled"));
}
