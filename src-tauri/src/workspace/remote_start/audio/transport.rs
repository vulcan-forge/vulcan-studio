//! Single-owner ZMTP DEALER over an authenticated SSH channel. The robot's
//! ROUTER validates the event session, robot and profile before execution.
//! The only exec channel runs the fixed microphone watchdog. Neither route
//! accepts caller-provided destinations or commands.
use super::super::Session;
use serde_json::Value;
use std::{io, net::Ipv4Addr, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::{Child, Command},
    time::{timeout, timeout_at, Instant},
};

const MAX: usize = 16_384;
const UNAVAILABLE: &str = "Robot audio unavailable. Check SSH and the robot audio service.";
const UNCERTAIN: &str = "Audio result unconfirmed. Check the robot before retrying.";
const INVALID: &str = "Invalid robot audio event.";

pub(super) struct Transport {
    reader: Box<dyn AsyncRead + Send + Unpin>,
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    // Retain partial headers and payloads across a response timeout.
    input: Vec<u8>,
    used: usize,
    usable: bool,
    guarded: bool,
    _session: Option<Session>,
    _child: Option<Child>,
}

pub(super) async fn open(ip: Ipv4Addr, saved: Option<Session>) -> Result<Transport, String> {
    connect(ip, saved, false).await
}

pub(super) async fn guarded(ip: Ipv4Addr, saved: Option<Session>) -> Result<Transport, String> {
    connect(ip, saved, true).await
}

async fn connect(
    ip: Ipv4Addr,
    saved: Option<Session>,
    watchdog: bool,
) -> Result<Transport, String> {
    if !ip.is_private() {
        return Err(UNAVAILABLE.into());
    }
    timeout(Duration::from_secs(if watchdog { 20 } else { 8 }), async {
        let mut link = if let Some(session) = saved {
            let channel = if watchdog {
                let channel = session
                    .channel_open_session()
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                channel
                    .exec(true, super::guard::COMMAND)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                channel
            } else {
                session
                    .channel_open_direct_tcpip("127.0.0.1", 5557, "127.0.0.1", 0)
                    .await
                    .map_err(|_| UNAVAILABLE)?
            };
            let (read, write) = tokio::io::split(channel.into_stream());
            let mut link = Transport::new(read, write);
            link._session = Some(session);
            link
        } else {
            let mut cmd = Command::new("ssh");
            cmd.args([
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "ConnectTimeout=5",
                "-o",
                "ClearAllForwardings=yes",
                "-o",
                "ForwardAgent=no",
                "-o",
                "ConnectionAttempts=1",
            ]);
            if !watchdog {
                cmd.args(["-W", "127.0.0.1:5557"]);
            }
            cmd.arg(format!("sourccey@{ip}"));
            if watchdog {
                cmd.arg(super::guard::COMMAND);
            }
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            crate::utils::windows_process::configure_tokio_command(&mut cmd);
            let mut child = cmd.spawn().map_err(|_| "Set up SSH in robot settings.")?;
            let mut link = Transport::new(
                child.stdout.take().ok_or(UNAVAILABLE)?,
                child.stdin.take().ok_or(UNAVAILABLE)?,
            );
            link._child = Some(child);
            link
        };
        if watchdog {
            link.install_guard(super::guard::image).await?;
        }
        link.handshake().await.map_err(|_| UNAVAILABLE)?;
        Ok(link)
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

impl Transport {
    fn new(
        read: impl AsyncRead + Send + Unpin + 'static,
        write: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Self {
        Self {
            reader: Box::new(read),
            writer: Box::new(write),
            input: vec![0; MAX + 9],
            used: 0,
            usable: true,
            guarded: false,
            _session: None,
            _child: None,
        }
    }

    async fn install_guard(
        &mut self,
        image: fn(&str) -> Result<&'static [u8], String>,
    ) -> Result<(), String> {
        let mut line = [0u8; 16];
        for i in 0..line.len() {
            line[i] = self.reader.read_u8().await.map_err(|_| UNAVAILABLE)?;
            if line[i] == b'\n' {
                let arch = match &line[..i] {
                    b"aarch64" => "aarch64",
                    b"x86_64" => "x86_64",
                    _ => return Err(UNAVAILABLE.into()),
                };
                let bytes = image(arch)?;
                if !(1..=99_999_999).contains(&bytes.len()) {
                    return Err(UNAVAILABLE.into());
                }
                self.send(format!("{:08}\n", bytes.len()).as_bytes())
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                self.send(bytes).await.map_err(|_| UNAVAILABLE)?;
                self.guarded = true;
                return Ok(());
            }
        }
        Err(UNAVAILABLE.into())
    }

    async fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        self.writer.write_all(frame).await?;
        self.writer.flush().await
    }

    async fn handshake(&mut self) -> io::Result<()> {
        self.send(&vulcan_sdk::client::NULL_GREETING).await?;
        let mut peer = [0; 64];
        self.reader.read_exact(&mut peer).await?;
        vulcan_sdk::client::validate_null_greeting(&peer)?;
        self.send(b"\x04\x1c\x05READY\x0bSocket-Type\x00\x00\x00\x06DEALER")
            .await?;
        if !self
            .frame(true)
            .await?
            .starts_with(b"\x05READY\x0bSocket-Type\x00\x00\x00\x06ROUTER")
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    async fn fill(&mut self, end: usize) -> io::Result<()> {
        while self.used < end {
            let n = self.reader.read(&mut self.input[self.used..end]).await?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.used += n;
        }
        Ok(())
    }

    async fn frame(&mut self, ready: bool) -> io::Result<&[u8]> {
        self.fill(2).await?;
        let flags = self.input[0];
        if flags & !2 != if ready { 4 } else { 0 } {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let (offset, length) = if flags & 2 == 0 {
            (2, u64::from(self.input[1]))
        } else {
            self.fill(9).await?;
            (9, u64::from_be_bytes(self.input[1..9].try_into().unwrap()))
        };
        if length == 0 || length > MAX as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let end = offset + length as usize;
        self.fill(end).await?;
        self.used = 0;
        Ok(&self.input[offset..end])
    }

    pub(super) async fn exchange(
        &mut self,
        event: &Value,
        attempts: usize,
        budget: Duration,
    ) -> Result<Value, String> {
        let max_attempts = match event["command"]["operation"].as_str() {
            Some("start_listening" | "stop_listening") if self.guarded => 3,
            Some("get_listening_chunk") if self.guarded => 1,
            Some("record_microphone")
                if !self.guarded && event["command"]["level_only"] == true =>
            {
                1
            }
            Some("speak_text") if !self.guarded => 1,
            _ => return Err(INVALID.into()),
        };
        if !(1..=max_attempts).contains(&attempts)
            || budget.is_zero()
            || budget > Duration::from_secs(75)
            || event["schema_version"] != 4
            || event["kind"] != "audio_event"
            || ["request_id", "session_id", "profile_id", "robot_id"]
                .iter()
                .any(|&k| {
                    event[k].as_str().is_none_or(|id| {
                        id.is_empty()
                            || id.len() > 128
                            || !id
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
                    })
                })
        {
            return Err(INVALID.into());
        }
        let body = serde_json::to_vec(event).map_err(|_| INVALID)?;
        if body.len() > MAX {
            return Err(INVALID.into());
        }
        let mut packet = Vec::with_capacity(9 + body.len());
        if body.len() < 256 {
            packet.extend([0, body.len() as u8]);
        } else {
            packet.push(2);
            packet.extend((body.len() as u64).to_be_bytes());
        }
        packet.extend(body);
        if !self.usable {
            return Err(UNCERTAIN.into());
        }
        // Only a reply timeout permits a retry. A partial write, malformed
        // frame or disconnect poisons this stream. Retries reuse every byte.
        for _ in 0..attempts {
            let end = Instant::now() + budget;
            self.usable = false;
            timeout_at(end, self.send(&packet))
                .await
                .map_err(|_| UNCERTAIN)?
                .map_err(|_| UNCERTAIN)?;
            self.usable = true;
            while Instant::now() < end {
                let Ok(frame) = timeout_at(end, self.frame(false)).await else {
                    break;
                };
                let Ok(reply) =
                    frame.and_then(|b| serde_json::from_slice::<Value>(b).map_err(io::Error::from))
                else {
                    self.usable = false;
                    return Err(UNCERTAIN.into());
                };
                if reply["session_id"] != event["session_id"]
                    || reply["request_id"] != event["request_id"]
                {
                    continue;
                }
                match reply["status"].as_str() {
                    Some("queued" | "playing" | "recording") => continue,
                    Some(_) => return Ok(reply),
                    None => return Err(UNCERTAIN.into()),
                }
            }
        }
        Err(UNCERTAIN.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{duplex, split};

    fn pair() -> (Transport, Transport) {
        let (a, b) = duplex(32_768);
        let (ar, aw) = split(a);
        let (br, bw) = split(b);
        (Transport::new(ar, aw), Transport::new(br, bw))
    }

    fn event(op: &str) -> Value {
        json!({"kind":"audio_event","schema_version":4,"request_id":"req","session_id":"session",
               "robot_id":"robot","profile_id":"profile","ttl_ms":1500,"command":{"operation":op}})
    }

    #[tokio::test]
    async fn only_a_supported_watchdog_can_enable_listening() {
        for line in [
            b"armhf\n".as_slice(),
            b"0123456789abcdef",
            b"x86_64\n",
            b"aarch64\n",
        ] {
            let (mut client, mut host) = pair();
            assert!(client
                .exchange(&event("start_listening"), 1, Duration::from_secs(1))
                .await
                .is_err());
            host.send(line).await.unwrap();
            let installed = client
                .install_guard(|arch| match arch {
                    "x86_64" => Ok(b"x86"),
                    "aarch64" => Ok(b"arm"),
                    _ => panic!("unexpected architecture"),
                })
                .await;
            if line == b"x86_64\n" || line == b"aarch64\n" {
                installed.unwrap();
                assert!(client.guarded);
                let mut buf = [0; 12];
                host.reader.read_exact(&mut buf).await.unwrap();
                assert_eq!(
                    &buf,
                    if line == b"x86_64\n" {
                        b"00000003\nx86"
                    } else {
                        b"00000003\narm"
                    }
                );
            } else {
                assert!(installed.is_err() && !client.guarded);
            }
        }
    }

    fn reply(request: &str, session: &str, status: &str) -> Vec<u8> {
        let bytes =
            serde_json::to_vec(&json!({"request_id":request,"session_id":session,"status":status}))
                .unwrap();
        let mut packet = vec![0, bytes.len() as u8];
        packet.extend(bytes);
        packet
    }

    #[tokio::test]
    async fn dealer_handshake_and_only_matching_terminal_reply() {
        let (mut client, mut host) = pair();
        let mut event = event("speak_text");
        event["command"]["text"] = json!("a".repeat(500));
        let router = async {
            let mut greeting = [0; 64];
            host.reader.read_exact(&mut greeting).await.unwrap();
            assert_eq!(&greeting[12..16], b"NULL");
            greeting[11] = 1;
            host.send(&greeting).await.unwrap();
            assert_eq!(
                host.frame(true).await.unwrap(),
                b"\x05READY\x0bSocket-Type\x00\x00\x00\x06DEALER"
            );
            host.send(b"\x04\x1c\x05READY\x0bSocket-Type\x00\x00\x00\x06ROUTER")
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(host.frame(false).await.unwrap()).unwrap(),
                event
            );
            for (req, session, status) in [
                ("other", "session", "completed"),
                ("req", "old", "completed"),
                ("req", "session", "queued"),
                ("req", "session", "playing"),
                ("req", "session", "recording"),
                ("req", "session", "rejected"),
            ] {
                host.send(&reply(req, session, status)).await.unwrap();
            }
        };
        let dealer = async {
            client.handshake().await.unwrap();
            let result = client
                .exchange(&event, 1, Duration::from_secs(1))
                .await
                .unwrap();
            assert_eq!(result["status"], "rejected");
        };
        timeout(Duration::from_secs(2), async {
            tokio::join!(router, dealer);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn only_idempotent_retries_and_preserve_partial_reply() {
        let (mut client, mut host) = pair();
        let budget = Duration::from_millis(80);
        for op in [
            "speak_text",
            "record_microphone",
            "get_listening_chunk",
            "play_audio",
        ] {
            assert!(client.exchange(&event(op), 2, budget).await.is_err());
        }
        let start = event("start_listening");
        client.guarded = true;
        let router = async {
            let packet = host.frame(false).await.unwrap().to_vec();
            assert_eq!(serde_json::from_slice::<Value>(&packet).unwrap(), start);
            let response = reply("req", "session", "completed");
            host.send(&response[..5]).await.unwrap();
            assert_eq!(host.frame(false).await.unwrap(), packet);
            host.send(&response[5..]).await.unwrap();
        };
        let dealer = async {
            let response = client.exchange(&start, 3, budget).await.unwrap();
            assert_eq!(response["status"], "completed");
        };
        timeout(Duration::from_secs(2), async {
            tokio::join!(router, dealer);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn level_check_never_falls_back_to_recording_and_speech_is_sent_once() {
        let (mut client, mut host) = pair();
        let budget = Duration::from_millis(40);
        assert!(client
            .exchange(&event("record_microphone"), 1, budget)
            .await
            .is_err());
        let speech = event("speak_text");
        assert!(client.exchange(&speech, 2, budget).await.is_err());
        assert!(client.exchange(&speech, 1, budget).await.is_err());
        drop(client);
        assert_eq!(
            serde_json::from_slice::<Value>(host.frame(false).await.unwrap()).unwrap(),
            speech
        );
        assert!(host.frame(false).await.is_err());
    }

    #[tokio::test]
    async fn invalid_frames_retire_transport_without_retry() {
        for header in [
            vec![0, 0],
            vec![1, 4],
            vec![4, 7],
            vec![2, 0, 0, 0, 0, 0, 0, 64, 1],
        ] {
            let (mut client, mut host) = pair();
            host.send(&header).await.unwrap();
            let stop = event("stop_listening");
            client.guarded = true;
            assert!(client
                .exchange(&stop, 3, Duration::from_secs(1))
                .await
                .is_err());
            assert!(!client.usable);
            assert!(client
                .exchange(&stop, 1, Duration::from_secs(1))
                .await
                .is_err());
            drop(client);
            assert_eq!(
                serde_json::from_slice::<Value>(host.frame(false).await.unwrap()).unwrap(),
                stop
            );
            assert!(host.frame(false).await.is_err());
        }
    }
}
