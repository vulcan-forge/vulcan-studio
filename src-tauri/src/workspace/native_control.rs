//! Per-epoch native Studio control for a verified default-port Kiosk.
//! This task owns the socket and every renewal. It never reconnects, moves on
//! observation receipt or falls back after a command may have reached a host.
mod motion;
mod wire;
use motion::{Action, Motion, Sample};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{mpsc, oneshot, Notify},
    time::timeout,
};

const LOST: &str =
    "Robot command link interrupted. Delivery unconfirmed. Verify the robot before continuing.";
const ACK_LIMIT: Duration = Duration::from_millis(150);
const WRITE_LIMIT: Duration = Duration::from_millis(30);
type Reply = oneshot::Sender<Result<Value, String>>;

struct Request {
    submitted: Instant,
    input_ms: Option<i64>,
    command: Value,
    reply: Reply,
}

#[derive(Default)]
struct State {
    sample: Option<Sample>,
    ready: bool,
    closed: bool,
    motion: Option<(&'static str, Instant)>,
    last: Option<f64>,
}

pub(super) struct Control {
    state: Arc<Mutex<State>>,
    normal: mpsc::Sender<Request>,
    urgent: mpsc::Sender<Request>,
    cancel: Arc<Notify>,
    network_peak_us: Arc<AtomicU32>,
}

impl Control {
    pub(super) fn at(endpoint: SocketAddr, binding: String, epoch: String) -> Self {
        let (normal, inbox) = mpsc::channel(4);
        let (urgent, priority) = mpsc::channel(4);
        let control = Self {
            normal,
            urgent,
            state: Arc::default(),
            cancel: Arc::default(),
            network_peak_us: Arc::default(),
        };
        let mut actor = Actor {
            state: control.state.clone(),
            cancel: control.cancel.clone(),
            network_peak_us: control.network_peak_us.clone(),
            inbox,
            priority,
            binding,
            epoch,
            motion: Motion::default(),
            out: Vec::with_capacity(512),
            pending: VecDeque::with_capacity(5),
        };
        tokio::spawn(async move {
            let _ = actor.run(endpoint).await;
            let mut state = actor.state.lock().unwrap();
            state.ready = false;
            state.closed = true;
            state.motion = None;
        });
        control
    }

    // Read once per existing camera health report. No camera locks, IPC
    // or additional timers on the command path, including lease renewals.
    pub(super) fn take_network_peak(&self) -> Duration {
        Duration::from_micros(self.network_peak_us.swap(0, Ordering::Relaxed) as u64)
    }

    pub(super) fn ready(&self) -> bool {
        self.state.lock().unwrap().ready
    }
    pub(super) fn lost(&self) -> bool {
        self.state.lock().unwrap().closed || self.normal.is_closed()
    }

    // The observation owner has already checked the protocol, connector
    // identity, profile and grants. Never retain image or lidar payloads.
    pub(super) fn observe(&self, observation: &Value, at: Instant) {
        let sample = Sample::from(observation, at);
        let mut state = self.state.lock().unwrap();
        if !state.closed && state.sample.is_none_or(|s| at >= s.at) {
            // Latch any revocation while moving, even if another sample
            // restores the grant before the next scheduled wire renewal.
            if let Some((direction, until)) = state.motion {
                let part = if matches!(direction, "up" | "down") {
                    2
                } else {
                    3
                };
                if until > at && sample.is_none_or(|s| !s.allowed(part, at)) {
                    state.closed = true;
                    state.ready = false;
                    state.motion = None;
                    self.cancel.notify_one();
                }
            }
            state.sample = sample;
        }
    }

    pub(super) fn status(&self) -> Value {
        let state = self.state.lock().unwrap();
        let motion = state.motion.filter(|(_, until)| *until > Instant::now());
        json!({"active":motion.is_some(),"operation":motion.map(|(name,_)|name),
            "expiresInMs":motion.map_or(0,|(_,until)|until.saturating_duration_since(Instant::now()).as_millis()),
            "lastSentAt":state.last})
    }

    pub(super) fn suspend(&self) {
        self.close()
    }
    pub(super) fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.ready = false;
        state.motion = None;
        self.cancel.notify_one();
    }

    #[cfg(test)]
    async fn command(&self, cmd: &Value) -> Result<Value, String> {
        self.command_at(cmd, None).await
    }

    pub(super) async fn command_at(
        &self,
        cmd: &Value,
        input_ms: Option<i64>,
    ) -> Result<Value, String> {
        if !self.ready() {
            return Err("A fresh command handshake is required.".into());
        }
        let (reply, answer) = oneshot::channel();
        let urgent = matches!(cmd["operation"].as_str(), Some("release" | "stop"));
        let queue = if urgent { &self.urgent } else { &self.normal };
        if queue
            .try_send(Request {
                submitted: Instant::now(),
                input_ms,
                command: cmd.clone(),
                reply,
            })
            .is_err()
        {
            if urgent {
                self.close()
            }
            return Err("Control queue unavailable. Verify the robot before continuing.".into());
        }
        answer.await.map_err(|_| LOST.to_string())?
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.close()
    }
}

struct Pending {
    sent: Instant,
    reply: Option<(Reply, Value)>,
}

struct Actor {
    state: Arc<Mutex<State>>,
    cancel: Arc<Notify>,
    network_peak_us: Arc<AtomicU32>,
    inbox: mpsc::Receiver<Request>,
    priority: mpsc::Receiver<Request>,
    binding: String,
    epoch: String,
    motion: Motion,
    out: Vec<u8>,
    pending: VecDeque<Pending>,
}

async fn wait(deadline: Option<Instant>) {
    if let Some(when) = deadline {
        tokio::time::sleep_until(when.into()).await
    } else {
        std::future::pending::<()>().await
    }
}

impl Actor {
    fn sample(&self) -> Option<Sample> {
        self.state.lock().unwrap().sample
    }
    fn publish(&self) {
        let mut state = self.state.lock().unwrap();
        if !state.closed {
            state.motion = self.motion.state();
        }
    }
    async fn run(&mut self, endpoint: SocketAddr) -> io::Result<()> {
        let mut socket = timeout(
            Duration::from_millis(500),
            wire::connect(endpoint, &self.binding),
        )
        .await??;
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.ready = true;
        }
        let mut ack = [0u8; 13];
        let mut used = 0;
        loop {
            let due = self.pending.front().map(|p| p.sent + ACK_LIMIT);
            let renewal = self.motion.next();
            tokio::select! {
                biased;
                _=self.cancel.notified()=>break,
                _=wait(due)=>return Err(io::ErrorKind::TimedOut.into()),
                // An operator release never waits behind queued movement or
                // a busy webview. TCP preserves command and receipt order.
                req=self.priority.recv(),if self.pending.len()<5=>{
                    let Some(req)=req else {break};
                    self.request(&mut socket,req).await?;
                }
                incoming=socket.read(&mut ack[used..])=>{
                    let n=incoming?;
                    if n==0{return Err(io::ErrorKind::UnexpectedEof.into())}
                    used+=n;
                    if used==ack.len(){
                        used=0;
                        self.receipt(ack)?;
                    }
                }
                _=wait(renewal),if self.pending.is_empty()=>{
                    let Some(s)=self.sample() else{self.motion.revoke();self.publish();continue};
                    if let Some(action)=self.motion.tick(s,Instant::now()){
                        self.send(&mut socket,s,action,None).await?;
                    }
                    self.publish();
                }
                req=self.inbox.recv(),if self.pending.is_empty()=>{
                    let Some(req)=req else {break};
                    self.request(&mut socket,req).await?;
                }
            }
        }
        if let Some(s) = self.sample() {
            if let Some(release) = self.motion.release(s) {
                self.send(&mut socket, s, release, None).await?;
            }
        }
        Ok(())
    }

    async fn request(&mut self, socket: &mut TcpStream, req: Request) -> io::Result<()> {
        let Request {
            command,
            reply,
            submitted,
            input_ms,
        } = req;
        if self.state.lock().unwrap().closed {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let now = Instant::now();
        let op = command["operation"].as_str();
        let moving = matches!(op, Some("drive" | "servo"));
        // The original UI deadline includes registry validation, lookup
        // and any wait behind a previous receipt. Never renew from a stale input.
        let late = input_ms.is_some_and(|at| {
            let limit = if op == Some("servo") { 220 } else { 300 };
            !(0..limit).contains(&chrono::Utc::now().timestamp_millis().saturating_sub(at))
        });
        if moving
            && (late
                || reply.is_closed()
                || submitted.elapsed() >= Duration::from_millis(70)
                || command
                    .get("linkEpoch")
                    .is_some_and(|v| v != self.epoch.as_str()))
        {
            let _ = reply.send(Err("Control input expired. Press again to move.".into()));
            return Ok(());
        }
        let Some(s) = self.sample() else {
            let _ = reply.send(Err("Fresh robot clock required.".into()));
            return Ok(());
        };
        let (before, action, result) = match self.motion.prepare(&command, s, now) {
            Ok(plan) => plan,
            Err(e) => {
                let _ = reply.send(Err(e));
                return Ok(());
            }
        };
        if op == Some("stop") {
            // Snapshot the bounded backlog so a continuously busy caller
            // cannot keep this loop from sending the stop.
            for _ in 0..self.inbox.len() {
                if let Ok(old) = self.inbox.try_recv() {
                    let _ = old.reply.send(Err("Stopped before dispatch.".into()));
                }
            }
        }
        if let Some(first) = before {
            self.send(socket, s, first, None).await?;
        }
        if let Some(action) = action {
            self.send(socket, s, action, Some((reply, result))).await?;
        } else {
            let _ = reply.send(Ok(result));
        }
        self.publish();
        Ok(())
    }

    async fn send(
        &mut self,
        socket: &mut TcpStream,
        s: Sample,
        action: Action,
        reply: Option<(Reply, Value)>,
    ) -> io::Result<()> {
        let expires = s
            .host_ms
            .saturating_add(s.at.elapsed().as_millis() as u64)
            .saturating_add(300);
        wire::encode(&mut self.out, &self.binding, expires, action);
        let sent = Instant::now();
        timeout(WRITE_LIMIT, socket.write_all(&self.out)).await??;
        self.pending.push_back(Pending { sent, reply });
        self.state.lock().unwrap().last =
            Some(chrono::Utc::now().timestamp_millis() as f64 / 1000.);
        Ok(())
    }

    fn receipt(&mut self, ack: [u8; 13]) -> io::Result<()> {
        let pending = self.pending.pop_front().ok_or(io::ErrorKind::InvalidData)?;
        let elapsed = pending.sent.elapsed();
        if ack[0] > 1 || elapsed >= ACK_LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let dispatch = u32::from_be_bytes(ack[9..].try_into().unwrap());
        // ACK_LIMIT bounds elapsed to 150,000 microseconds. A negative
        // residual from clock granularity cannot signal congestion.
        self.network_peak_us.fetch_max(
            (elapsed.as_micros() as u32).saturating_sub(dispatch),
            Ordering::Relaxed,
        );
        if ack[0] == 0 {
            self.motion.revoke();
            self.publish();
            if let Some((reply, _)) = pending.reply {
                let _ = reply.send(Err(
                    "Robot rejected command. Check readiness, ownership and grants.".into(),
                ));
            }
        } else if let Some((reply, mut value)) = pending.reply {
            let received = u64::from_be_bytes(ack[1..9].try_into().unwrap());
            value["controlReceipt"] = json!({"receivedMs":received,"hostDispatchMs":f64::from(dispatch)/1000.,
                "wireRoundTripMs":elapsed.as_secs_f64()*1000.});
            let _ = reply.send(Ok(value));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
