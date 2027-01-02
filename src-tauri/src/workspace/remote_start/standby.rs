//! Keep one recently verified SSH transport warm between review and Start.
//! Never cache motor permissions, passwords or an authorization decision.
use super::{login, Session};
use serde_json::Value;
use std::{
    net::Ipv4Addr,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

#[derive(PartialEq, Eq)]
struct Target {
    ip: Ipv4Addr,
    robot: String,
    epoch: String,
    user: String,
    pin: String,
}

impl Target {
    fn new(ip: Ipv4Addr, body: &Value, saved: &Value) -> Result<Self, String> {
        Ok(Self {
            ip,
            robot: body["robot"].as_str().ok_or("Select a robot.")?.into(),
            epoch: body["epoch"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or("Refresh this link.")?
                .into(),
            user: saved["user"].as_str().ok_or("Check Robot SSH.")?.into(),
            pin: saved["pin"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or("Verify the saved host key.")?
                .into(),
        })
    }
}

pub(super) struct Verified {
    target: Target,
    pub session: Session,
    last_used: Instant,
}

// A single slot bounds resource use. The SSH client also closes idle transports.
static READY: Mutex<Option<Verified>> = Mutex::new(None);
const REUSE: Duration = Duration::from_secs(32);

pub(super) async fn acquire(ip: Ipv4Addr, body: &Value, saved: &Value) -> Result<Verified, String> {
    let target = Target::new(ip, body, saved)?;
    if let Some(entry) = READY.lock().unwrap().take().filter(|entry| {
        entry.target == target && entry.last_used.elapsed() < REUSE && !entry.session.is_closed()
    }) {
        return Ok(entry);
    }
    let (session, _) = login(
        ip,
        &target.user,
        saved["password"].as_str().unwrap_or(""),
        &target.pin,
    )
    .await?
    .map_err(|_| "Verify the saved host key.")?;
    Ok(Verified {
        target,
        session,
        last_used: Instant::now(),
    })
}

pub(super) fn keep(mut verified: Verified) {
    verified.last_used = Instant::now();
    *READY.lock().unwrap() = Some(verified);
}

pub(super) fn clear(id: &str) {
    let mut cache = READY.lock().unwrap();
    if cache.as_ref().is_some_and(|entry| entry.target.robot == id) {
        cache.take();
    }
}

// Signal cancellation without waiting behind keyring, login or status I/O.
// Start is serialized by the caller. Stop always dispatches independently.
static PENDING: Mutex<Option<(String, oneshot::Sender<()>)>> = Mutex::new(None);
pub(in crate::workspace) fn interrupt(id: &str) {
    let mut pending = PENDING.lock().unwrap();
    if pending.as_ref().is_some_and(|(robot, _)| robot == id) {
        if let Some((_, cancel)) = pending.take() {
            let _ = cancel.send(());
        }
    }
}

pub(super) async fn cancellable<T>(
    id: &str,
    future: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let (send, mut cancelled) = oneshot::channel();
    *PENDING.lock().unwrap() = Some((id.to_owned(), send));
    let result = tokio::select! {
        biased;
        _=&mut cancelled=>Err("Start cancelled by Stop.".into()),
        reply=future=>reply,
    };
    PENDING.lock().unwrap().take();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn warm_session_is_scoped_to_the_robot_link_and_identity() {
        let ip = "192.168.1.2".parse().unwrap();
        let body = json!({"robot":"one","epoch":"link"});
        let saved = json!({"user":"operator","pin":"host"});
        let key = Target::new(ip, &body, &saved).unwrap();
        for (field, new) in [("robot", "two"), ("epoch", "next")] {
            let mut changed = body.clone();
            changed[field] = json!(new);
            assert!(Target::new(ip, &changed, &saved).unwrap() != key);
        }
        assert!(Target::new(ip, &body, &json!({"user":"operator","pin":"new"})).unwrap() != key);
        assert!(Target::new(ip, &body, &json!({"user":"operator","pin":""})).is_err());
    }
    #[tokio::test]
    async fn stop_during_login_cancels_only_the_selected_start() {
        let start = cancellable("one", std::future::pending::<Result<(), String>>());
        tokio::pin!(start);
        tokio::select! {biased; _=&mut start=>panic!("unexpected completion"), _=tokio::task::yield_now()=>{}}
        interrupt("two");
        tokio::select! {biased; _=&mut start=>panic!("wrong target"), _=tokio::task::yield_now()=>{}}
        interrupt("one");
        assert!(start.await.unwrap_err().contains("cancelled"));
    }
}
