//! One foreground microphone lease. Only contiguous 16 kHz mono PCM reaches
//! Whisper. Audio remains in memory and is discarded on any unconfirmed stop.
use super::{signal, transport::Transport, validate, CANCELLED, INTERRUPTED, VOICE};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const RATE: u32 = 16_000;
const FRAMES: usize = 1_600; // 100 ms
const BYTES: usize = 2 * FRAMES;
const MAX_PCM: usize = 200 * BYTES;
const NO_PHRASE: &str = "No complete phrase detected. Please try again.";

trait Events {
    async fn send(&mut self, request: &Value, attempts: usize) -> Result<Value, String>;
}

impl Events for Transport {
    async fn send(&mut self, request: &Value, attempts: usize) -> Result<Value, String> {
        self.exchange(request, attempts, Duration::from_millis(650))
            .await
    }
}

pub(super) async fn capture(
    id: &str,
    request: Value,
    transport: &mut Transport,
) -> Result<Vec<u8>, String> {
    let start = Instant::now();
    run(
        request,
        transport,
        || start.elapsed(),
        |level| {
            let finish = signal(id, "check")?["finish"] == true;
            if let Some(db) = level {
                signal(id, "listening")?;
                let mut guard = VOICE.lock().map_err(|_| CANCELLED)?;
                let state = guard
                    .as_mut()
                    .filter(|s| s.id == id && !s.cancelled)
                    .ok_or(CANCELLED)?;
                state.level = db.clamp(-100, 0);
            }
            Ok(finish)
        },
    )
    .await
}

// The transport retries a single envelope, never a newly generated request ID.
fn command(event: &mut Value, body: Value) {
    event["request_id"] = json!(uuid::Uuid::new_v4().simple().to_string());
    event["command"] = body;
}

async fn run(
    mut request: Value,
    events: &mut impl Events,
    elapsed: impl Fn() -> Duration,
    mut check: impl FnMut(Option<i32>) -> Result<bool, String>,
) -> Result<Vec<u8>, String> {
    if request["command"] != json!({"operation":"start_listening","device_id":"microphone"}) {
        return Err(INTERRUPTED.into());
    }
    let conversation = request
        .as_object_mut()
        .ok_or(INTERRUPTED)?
        .remove("conversation")
        == Some(Value::Bool(true));
    if check(None)? {
        return Err(NO_PHRASE.into());
    }
    let start = events.send(&request, 3).await?;
    if start["status"] != "completed" {
        return Err(INTERRUPTED.into());
    }
    let stream = start["listening"]["stream_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(INTERRUPTED)?;

    // Once a stream is granted, every return path goes through Stop, including
    // a lost UI pulse, cancellation, a rejected chunk or invalid PCM.
    let result = listen(
        &mut request,
        stream,
        events,
        conversation,
        elapsed,
        &mut check,
    )
    .await;
    command(
        &mut request,
        json!({"operation":"stop_listening","stream_id":stream}),
    );
    if !matches!(events.send(&request, 3).await, Ok(reply) if reply["status"] == "completed") {
        return Err("Microphone stop unconfirmed. Check the robot's Audio settings.".into());
    }
    let pcm = result?;
    check(None)?;
    wav(pcm)
}

async fn listen(
    request: &mut Value,
    stream: &str,
    events: &mut impl Events,
    conversation: bool,
    elapsed: impl Fn() -> Duration,
    check: &mut impl FnMut(Option<i32>) -> Result<bool, String>,
) -> Result<VecDeque<u8>, String> {
    let limit = Duration::from_secs(if conversation { 300 } else { 22 });
    let mut pcm = VecDeque::with_capacity(16 * BYTES);
    let mut voice = VoiceActivity::default();
    let mut sequence = 0i64;
    let mut level = None;
    let mut samples = [0u8; BYTES];
    loop {
        if check(level.take())? {
            return Ok(pcm);
        }
        if pcm.len() == MAX_PCM || elapsed() >= limit {
            return if conversation {
                Err(NO_PHRASE.into())
            } else {
                Ok(pcm)
            };
        }
        command(
            request,
            json!({"operation":"get_listening_chunk","stream_id":stream,"after_sequence":sequence-1}),
        );
        let response = events.send(request, 1).await?;
        let chunk = &response["chunk"];
        if response["status"] != "completed"
            || chunk["stream_id"] != stream
            || !chunk["error"].is_null()
            || chunk["eof"] == true
        {
            return Err(INTERRUPTED.into());
        }
        if chunk["pending"] == true {
            tokio::time::sleep(Duration::from_millis(35)).await;
            continue;
        }
        let encoded = chunk["data"].as_str().ok_or(INTERRUPTED)?;
        if chunk["sequence"] != sequence
            || chunk["sample_start"] != sequence * FRAMES as i64
            || chunk["gap_chunks"] != 0
            || chunk["frames"] != FRAMES
            || chunk["sample_format"] != "s16le"
            || chunk.get("channels").is_some_and(|v| v != 1)
            || chunk.get("sample_rate_hz").is_some_and(|v| v != RATE)
            || chunk.get("encoding").is_some_and(|v| v != "base64")
            || encoded.len() != BYTES.div_ceil(3) * 4
            || STANDARD.decode_slice(encoded, &mut samples) != Ok(BYTES)
        {
            return Err(INTERRUPTED.into());
        }
        sequence += 1;
        let db = decibels(&samples);
        pcm.extend(&samples);
        if conversation {
            if voice.complete(db) {
                check(Some(db))?;
                return Ok(pcm);
            }
            // Keep 1.5 seconds of pre-roll while waiting, not the entire room.
            if !voice.talking && pcm.len() > 15 * BYTES {
                pcm.drain(..BYTES);
            }
        }
        level = Some(db);
    }
}

fn decibels(data: &[u8; BYTES]) -> i32 {
    let energy: i64 = data
        .chunks_exact(2)
        .map(|pair| i64::from(i16::from_le_bytes([pair[0], pair[1]])).pow(2))
        .sum();
    let rms = (energy as f64 / FRAMES as f64).sqrt();
    (20. * (rms.max(1.) / 32768.).log10()).round_ties_even() as i32
}

#[derive(Default)]
struct VoiceActivity {
    history: [i32; 20],
    count: usize,
    loud: usize,
    talking: bool,
    stop_db: i32,
    quiet: usize,
}

impl VoiceActivity {
    fn complete(&mut self, db: i32) -> bool {
        if !self.talking {
            self.history[self.count % 20] = db;
            self.count += 1;
            // Freeze the 20th-percentile room floor after speech begins.
            let mut levels = self.history;
            let n = self.count.min(20);
            let floor = *levels[..n].select_nth_unstable(n / 5).1;
            let trigger = if n <= 4 { -30 } else { (floor + 6).max(-48) };
            self.loud = if db >= trigger { self.loud + 1 } else { 0 };
            if self.loud >= 2 {
                self.talking = true;
                self.stop_db = (floor + 4).clamp(-51, -32);
            }
        }
        self.quiet = if self.talking && db <= self.stop_db {
            self.quiet + 1
        } else {
            0
        };
        self.quiet >= 14
    }
}

/// Computer dictation accepts only bounded mono PCM, never a user-provided WAV header.
pub(super) fn computer_wav(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() > MAX_PCM.div_ceil(3) * 4 {
        return Err(NO_PHRASE.into());
    }
    let pcm = STANDARD.decode(encoded).map_err(|_| NO_PHRASE)?;
    if pcm.len() % 2 != 0 {
        return Err(NO_PHRASE.into());
    }
    wav(pcm.into())
}

fn wav(pcm: VecDeque<u8>) -> Result<Vec<u8>, String> {
    if !(3 * BYTES..=MAX_PCM).contains(&pcm.len()) {
        return Err(NO_PHRASE.into());
    }
    let len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(pcm.len() + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(len + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&len.to_le_bytes());
    let (first, second) = pcm.as_slices();
    wav.extend_from_slice(first);
    wav.extend_from_slice(second);
    validate(&wav)?;
    Ok(wav)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_dictation_bounds_and_format() {
        let audio = vec![1; 3 * BYTES];
        let result = computer_wav(&STANDARD.encode(&audio)).unwrap();
        assert_eq!(&result[24..28], &16_000u32.to_le_bytes());
        assert_eq!(&result[44..], &audio);
        assert!(computer_wav("invalid").is_err());
        for len in [2, 3 * BYTES + 1, MAX_PCM + 2] {
            assert!(computer_wav(&STANDARD.encode(vec![1; len])).is_err());
        }
    }

    #[derive(Default)]
    struct Fake {
        starts: usize,
        stops: usize,
        sequence: usize,
        samples: Vec<i16>,
        bad_chunk: Value,
        lose_stop: bool,
        pending: bool,
    }
    impl Events for Fake {
        async fn send(&mut self, request: &Value, attempts: usize) -> Result<Value, String> {
            assert!(request.get("conversation").is_none());
            assert_eq!(request["session_id"], "test");
            let cmd = &request["command"];
            if cmd["operation"] == "start_listening" {
                assert_eq!(attempts, 3);
                self.starts += 1;
                return Ok(json!({"status":"completed","listening":{"stream_id":"mine"}}));
            }
            assert_eq!(cmd["stream_id"], "mine");
            if cmd["operation"] == "stop_listening" {
                assert_eq!(attempts, 3);
                self.stops += 1;
                if self.lose_stop {
                    return Err(INTERRUPTED.into());
                }
                return Ok(json!({"status":"completed"}));
            }
            assert_eq!(cmd["operation"], "get_listening_chunk");
            assert_eq!(attempts, 1);
            let seq = self.sequence;
            assert_eq!(cmd["after_sequence"], seq as i64 - 1);
            if std::mem::take(&mut self.pending) {
                return Ok(
                    json!({"status":"completed","chunk":{"stream_id":"mine","pending":true}}),
                );
            }
            self.sequence += 1;
            let amplitude = self.samples.get(seq).copied().unwrap_or(0);
            let mut chunk = json!({"stream_id":"mine","sequence":seq,"sample_start":seq*FRAMES,
                "gap_chunks":0,"frames":FRAMES,"sample_format":"s16le",
                "data":STANDARD.encode(amplitude.to_le_bytes().repeat(FRAMES))});
            if let Some(bad) = self.bad_chunk.as_object() {
                chunk.as_object_mut().unwrap().extend(bad.clone());
            }
            Ok(json!({"status":"completed","chunk":chunk}))
        }
    }

    fn request(conversation: bool) -> Value {
        json!({"session_id":"test","request_id":"test_start","conversation":conversation,
          "command":{"operation":"start_listening","device_id":"microphone"}})
    }

    async fn record(fake: &mut Fake, conversation: bool, finish: usize) -> (Vec<u8>, Vec<i32>) {
        let mut levels = vec![];
        let wav = run(
            request(conversation),
            fake,
            || Duration::ZERO,
            |db| {
                levels.extend(db);
                Ok(levels.len() >= finish)
            },
        )
        .await
        .unwrap();
        assert_eq!((fake.starts, fake.stops), (1, 1));
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[24..28], &16_000u32.to_le_bytes());
        (wav, levels)
    }

    #[tokio::test]
    async fn waits_for_speech_then_silence_and_bounds_pre_roll() {
        let mut fake = Fake {
            samples: vec![0; 32],
            pending: true,
            ..Fake::default()
        };
        fake.samples[24..].fill(3072);
        let (wav, levels) = record(&mut fake, true, usize::MAX).await;
        assert_eq!(levels.len(), 46);
        assert!(levels[25] > levels[0]);
        assert_eq!(wav.len(), 44 + 36 * BYTES);
    }

    #[tokio::test]
    async fn fan_noise_and_manual_finish() {
        for (finish, count) in [(usize::MAX, 34), (16, 16)] {
            let mut fake = Fake {
                samples: vec![420; 34],
                ..Fake::default()
            };
            fake.samples[12..20].fill(3200);
            let (_, levels) = record(&mut fake, true, finish).await;
            assert_eq!(levels.len(), count);
        }
    }

    #[tokio::test]
    async fn two_phrases_with_fluctuating_background() {
        let pattern = [
            -32, -34, -36, -36, -40, -37, -37, -37, -37, -38, -38, -38, -30, -28, -28, -30, -33,
            -33, -33, -29, -28, -33, -33, -34, -38, -40, -38, -37, -38, -38, -39, -39, -38, -40,
            -37, -36, -29, -25, -31, -31, -33, -33, -32, -29, -30, -31, -32, -28, -28, -30, -32,
            -33, -30, -29, -37, -35, -37, -36, -36, -37, -38, -37, -36, -35, -38, -36, -39, -37,
        ];
        let samples = pattern
            .iter()
            .map(|&db| (32768. * 10f64.powf(db as f64 / 20.)).round() as i16)
            .collect();
        let mut fake = Fake {
            samples,
            ..Fake::default()
        };
        let (_, levels) = record(&mut fake, true, usize::MAX).await;
        assert_eq!(levels.len(), 68);
    }

    #[tokio::test]
    async fn finish_and_maximum_duration() {
        for (finish, frames) in [(11, 17600), (usize::MAX, 320000)] {
            let mut fake = Fake {
                samples: vec![200; 200],
                ..Fake::default()
            };
            let (wav, _) = record(&mut fake, false, finish).await;
            assert_eq!(wav.len(), 44 + frames * 2);
        }
    }

    #[tokio::test]
    async fn cancellation_and_expiry_release_only_an_open_stream() {
        for cancel_at in [0, 1, 6] {
            let mut fake = Fake::default();
            let mut calls = 0;
            let result = run(
                request(false),
                &mut fake,
                || Duration::ZERO,
                |_| {
                    if calls == cancel_at {
                        return Err(CANCELLED.into());
                    }
                    calls += 1;
                    Ok(false)
                },
            )
            .await;
            assert_eq!(result.unwrap_err(), CANCELLED);
            assert_eq!(
                (fake.starts, fake.stops),
                if cancel_at == 0 { (0, 0) } else { (1, 1) }
            );
        }
        let mut fake = Fake::default();
        assert_eq!(
            run(
                request(true),
                &mut fake,
                || Duration::from_secs(301),
                |_| Ok(false)
            )
            .await
            .unwrap_err(),
            NO_PHRASE
        );
        assert_eq!(fake.stops, 1);
    }

    #[tokio::test]
    async fn rejects_corrupt_stream_and_unconfirmed_stop() {
        for bad_chunk in [
            json!({"gap_chunks":1}),
            json!({"stream_id":"other"}),
            json!({"sample_format":"s32le"}),
            json!({"channels":2}),
            json!({"sample_rate_hz":44100}),
            json!({"encoding":"hex"}),
            json!({"data":"!"}),
            json!({"sequence":99}),
            json!({"sample_start":1}),
            json!({"eof":true}),
        ] {
            let mut fake = Fake {
                bad_chunk,
                ..Fake::default()
            };
            assert_eq!(
                run(request(false), &mut fake, || Duration::ZERO, |_| Ok(false))
                    .await
                    .unwrap_err(),
                INTERRUPTED
            );
            assert_eq!(fake.stops, 1);
        }
        let mut fake = Fake {
            samples: vec![200; 200],
            lose_stop: true,
            ..Fake::default()
        };
        assert!(
            run(request(false), &mut fake, || Duration::ZERO, |_| Ok(false))
                .await
                .unwrap_err()
                .contains("stop unconfirmed")
        );
        assert_eq!(fake.stops, 1);
        assert!(wav(VecDeque::from(vec![0; BYTES * 3])).is_err());
    }
}
