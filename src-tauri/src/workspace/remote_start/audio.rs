//! Owner-only audio commands. Never expose a shell or a raw event tool to an agent.
mod dictation;
mod guard;
mod transport;

use super::{load, login, registry};
use serde_json::{json, Value};
use std::{net::Ipv4Addr, time::Duration};

pub(in crate::workspace) fn valid_text(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 500
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn event(body: &Value, snapshot: &Value) -> Result<(Ipv4Addr, Value), String> {
    let link = &snapshot["connection"];
    let ip = link["ipAddress"]
        .as_str()
        .and_then(|s| s.parse::<Ipv4Addr>().ok())
        .filter(Ipv4Addr::is_private)
        .ok_or("Connect a LAN robot first.")?;
    if body["confirmed"] != true
        || snapshot["executionTransport"] != true
        || snapshot["robotId"] != body["robot"]
        || snapshot["reportedRobot"]["ipAddress"] != ip.to_string()
        || link["status"] != "connected"
        || !link["linkEpoch"].is_string()
        || body["epoch"] != link["linkEpoch"]
        || !link["observationAgeSeconds"]
            .as_f64()
            .is_some_and(|s| (0.0..0.75).contains(&s))
    {
        return Err("Robot connection changed. Request audio again.".into());
    }
    let events = &link["observation"]["telemetry"]["events"];
    let audio = &events["audio_state"];
    if events["enabled"] != true
        || ["session_id", "profile_id", "robot_id"].iter().any(|&key| {
            events[key]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 128)
        })
        || audio["executor_available"] == false
        || audio["execution_fenced"] == true
    {
        return Err("Robot audio service unavailable. Check Audio on the robot.".into());
    }
    let command = match body["name"].as_str() {
        Some("speak_text") => {
            let text = body["text"]
                .as_str()
                .filter(|s| valid_text(s))
                .ok_or("Use 1â€“500 plain text characters.")?;
            if audio["speaker_connected"] != true
                || audio["playback_allowed"] != true
                || audio["playback_enabled"] != true
                || audio["volume_percent"] == 0
            {
                return Err(
                    "Check the speaker, volume and playback switch in the robot's Audio settings."
                        .into(),
                );
            }
            json!({"operation":"speak_text","device_id":"speaker","text":text,"max_duration_ms":60000})
        }
        Some("check_microphone_level") => {
            if audio["microphone_connected"] != true
                || audio["microphone_allowed"] != true
                || audio["microphone_enabled"] != true
            {
                return Err(
                    "Check the microphone and its switch in the robot's Audio settings.".into(),
                );
            }
            json!({"operation":"record_microphone","device_id":"microphone","duration_ms":1000,
                "max_duration_ms":4000,"level_only":true})
        }
        _ => return Err("Unknown audio action.".into()),
    };
    Ok((
        ip,
        json!({"schema_version":4,"kind":"audio_event","request_id":uuid::Uuid::new_v4().simple().to_string(),
        "session_id":events["session_id"],"robot_id":events["robot_id"],"profile_id":events["profile_id"],
        "ttl_ms":1500,"command":command}),
    ))
}

async fn snapshot(token: &str, body: &Value) -> Result<(Ipv4Addr, Value), String> {
    let id = body["robot"].as_str().ok_or("Select a robot first.")?;
    let data =
        registry::browser_tool(token, "get_robot_observations", &json!({"robot_id":id})).await;
    event(body, &data)
}

fn response(result: Value, mic: bool) -> Result<Value, String> {
    match result["status"].as_str() {
        Some("completed") if mic => {
            let level = result["level_dbfs"]
                .as_i64()
                .filter(|v| (-100..=0).contains(v))
                .ok_or("Microphone level unavailable.")?;
            Ok(json!({"status":"completed","level_dbfs":level}))
        }
        Some("completed") => Ok(json!({"status":"completed"})),
        Some("changed") => Err("Robot session changed. Request audio again.".into()),
        Some("rejected" | "failed" | "unavailable" | "expired" | "cancelled") => {
            Err("Audio request failed. Check Audio on the robot.".into())
        }
        _ => Err("Audio result unconfirmed. Check the robot before retrying.".into()),
    }
}

static ACTIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
async fn open(
    token: &str,
    body: &Value,
    listening: bool,
) -> Result<(transport::Transport, Value), String> {
    let (ip, first) = snapshot(token, body).await?;
    let robot = body["robot"].as_str().unwrap().to_owned();
    let credentials = tokio::task::spawn_blocking(move || load(ip, &robot))
        .await
        .map_err(|_| "SSH unavailable.")??;
    let saved = if let Some(saved) = credentials {
        let pin = saved["pin"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Check SSH settings.")?;
        let (session, _) = login(
            ip,
            saved["user"].as_str().unwrap_or(""),
            saved["password"].as_str().unwrap_or(""),
            pin,
        )
        .await?
        .map_err(|_| "Check SSH settings.")?;
        Some(session)
    } else {
        None
    };
    let link = if listening {
        transport::guarded(ip, saved).await?
    } else {
        transport::open(ip, saved).await?
    };
    // Revalidate after SSH login and the bounded connection handshake.
    let (latest_ip, request) = snapshot(token, body).await?;
    if ip != latest_ip
        || ["session_id", "robot_id", "profile_id"]
            .iter()
            .any(|&key| first[key] != request[key])
    {
        return Err("Audio session changed. Request audio again.".into());
    }
    Ok((link, request))
}

pub(in crate::workspace) async fn run(token: &str, body: &Value) -> Result<Value, String> {
    let _guard = ACTIVE
        .try_lock()
        .map_err(|_| "An audio request is already in progress.")?;
    let (mut link, request) = open(token, body, false).await?;
    let limit = request["command"]["max_duration_ms"]
        .as_u64()
        .ok_or("Invalid audio duration.")?;
    let result = link
        .exchange(&request, 1, Duration::from_millis(limit + 3000))
        .await?;
    response(result, body["name"] == "check_microphone_level")
}

use crate::packages::whisper;
use std::time::Instant;

struct Dictation {
    id: String,
    last: Instant,
    stage: &'static str,
    finish: bool,
    cancelled: bool,
    level: i32,
}
static VOICE: std::sync::Mutex<Option<Dictation>> = std::sync::Mutex::new(None);
const INTERRUPTED: &str =
    "Microphone interrupted. Check the robot's Audio settings before retrying.";
const CANCELLED: &str = "Dictation cancelled.";
fn signal(id: &str, action: &str) -> Result<Value, String> {
    let locked = action == "check" && !crate::workspace::voice_session::unlocked();
    let mut lock = VOICE.lock().map_err(|_| CANCELLED)?;
    let state = lock.as_mut().filter(|v| v.id == id).ok_or(CANCELLED)?;
    if locked {
        state.cancelled = true;
        return Err("Windows session locked.".into());
    }
    if state.last.elapsed() > Duration::from_secs(2) {
        state.cancelled = true;
    }
    match action {
        "pulse" => state.last = Instant::now(),
        "cancel" => state.cancelled = true,
        "finish" => state.finish = true,
        "listening" | "transcribing" => {
            state.stage = if action == "listening" {
                "listening"
            } else {
                "transcribing"
            }
        }
        _ => {}
    }
    if state.cancelled {
        return Err(CANCELLED.into());
    }
    Ok(json!({"stage":state.stage,"finish":state.finish,"db":state.level}))
}
fn validate(wav: &[u8]) -> Result<(), String> {
    if wav.len() < 9644
        || wav.len() > 640044
        || &wav[..4] != b"RIFF"
        || &wav[8..16] != b"WAVEfmt "
        || wav[20..28] != [1, 0, 1, 0, 128, 62, 0, 0]
        || wav[34..40] != [16, 0, 100, 97, 116, 97]
        || wav[40..44] != ((wav.len() - 44) as u32).to_le_bytes()
    {
        return Err(INTERRUPTED.into());
    }
    if !wav[44..].chunks_exact(3200).any(|chunk| {
        let energy: i64 = chunk
            .chunks_exact(2)
            .map(|pair| i64::from(i16::from_le_bytes([pair[0], pair[1]])).pow(2))
            .sum();
        energy > 1600 * 100 * 100
    }) {
        return Err("No speech detected. Check the robot microphone and try again.".into());
    }
    Ok(())
}
async fn capture(token: &str, body: &Value, id: &str) -> Result<Vec<u8>, String> {
    let _guard = ACTIVE.try_lock().map_err(|_| "Robot audio is busy.")?;
    let (mut link, mut request) = open(token, body, true).await?;
    request["command"] = json!({"operation":"start_listening","device_id":"microphone"});
    request["conversation"] = json!(body["conversation"] == true);
    signal(id, "check")?;
    dictation::capture(id, request, &mut link).await
}

// A dropped Tauri request must release UI ownership even when the capture
// future is cancelled. The robot watchdog owns cleanup on a lost channel.
struct VoiceOwner;
impl Drop for VoiceOwner {
    fn drop(&mut self) {
        if let Ok(mut voice) = VOICE.lock() {
            *voice = None;
        }
    }
}

pub(in crate::workspace) async fn voice(
    token: &str,
    app: tauri::AppHandle,
    action: &str,
    body: Value,
) -> Result<Value, String> {
    let id = body["id"]
        .as_str()
        .filter(|s| uuid::Uuid::parse_str(s).is_ok())
        .ok_or(CANCELLED)?;
    if action != "start" && action != "computer_dictation" {
        return signal(id, action);
    }
    if !whisper::SUPPORTED || body["confirmed"] != true {
        return Err("Open dictation in Studio.".into());
    }
    let _lock = whisper::LOCK.try_lock().map_err(|_| "Whisper is busy.")?;
    let dir = crate::packages::model_root(&app)?.join(whisper::ID);
    if action == "computer_dictation" {
        let wav = dictation::computer_wav(body["pcm"].as_str().ok_or(CANCELLED)?)?;
        whisper::checked(&dir).await?;
        let text = whisper::transcribe(&dir, wav).await?;
        return Ok(json!({ "text": text }));
    }
    *VOICE.lock().map_err(|_| CANCELLED)? = Some(Dictation {
        id: id.into(),
        last: Instant::now(),
        stage: "connecting",
        finish: false,
        cancelled: false,
        level: -90,
    });
    let _owner = VoiceOwner;
    async {
        let conversation=body["conversation"]==true;
        signal(id,"check")?;
        let preflight=json!({"robot":body["robot"],"epoch":body["epoch"],"name":"check_microphone_level","confirmed":true,"conversation":conversation});
        let capture = async {
            tokio::time::timeout(Duration::from_secs(if conversation{325}else{42}),capture(token,&preflight,id))
                .await.map_err(|_|INTERRUPTED)?
        };
        let ((),wav)=tokio::try_join!(whisper::checked(&dir),capture)?;
        signal(id,"transcribing")?;
        let text=whisper::transcribe(&dir,wav).await?;
        signal(id,"check")?;
        Ok(json!({"text":text}))
    }.await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_silence_and_malformed_audio() {
        let mut data = vec![0u8; 9644];
        assert!(validate(&data).is_err());
        data[..4].copy_from_slice(b"RIFF");
        data[8..16].copy_from_slice(b"WAVEfmt ");
        data[20..28].copy_from_slice(&[1, 0, 1, 0, 128, 62, 0, 0]);
        data[34..40].copy_from_slice(&[16, 0, 100, 97, 116, 97]);
        data[40..44].copy_from_slice(&9600u32.to_le_bytes());
        assert!(validate(&data).is_err());
        data[44..].fill(20);
        validate(&data).unwrap();
    }

    #[test]
    fn audio_only_accepts_fresh_reviewed_events_for_the_selected_robot() {
        let mut snapshot = json!({"robotId":"test","executionTransport":true,"reportedRobot":{"ipAddress":"192.168.1.4"},
            "connection":{"ipAddress":"192.168.1.4","status":"connected","linkEpoch":"epoch","observationAgeSeconds":0.1,
            "observation":{"telemetry":{"events":{"enabled":true,"session_id":"s","profile_id":"p","robot_id":"r",
                "audio_state":{"speaker_connected":true,"playback_allowed":true,"playback_enabled":true,
                    "microphone_connected":true,"microphone_allowed":true,"microphone_enabled":true}}}}}});
        let mut body = json!({"name":"speak_text","text":"Hello World! I'm Sourccey","robot":"test","epoch":"epoch"});
        assert!(event(&body, &snapshot).is_err());
        body["confirmed"] = json!(true);
        let (_, speech) = event(&body, &snapshot).unwrap();
        assert_eq!(speech["command"]["text"], body["text"]);
        assert!(!guard::COMMAND.contains("Hello World"));
        body["name"] = json!("check_microphone_level");
        let (_, mic) = event(&body, &snapshot).unwrap();
        assert_eq!(
            mic["command"],
            json!({"operation":"record_microphone","device_id":"microphone","level_only":true,"duration_ms":1000,"max_duration_ms":4000})
        );
        assert_ne!(speech["request_id"], mic["request_id"]);
        body["name"] = json!("record_microphone");
        assert!(event(&body, &snapshot).is_err());
        body["name"] = json!("speak_text");
        snapshot["connection"]["observation"]["telemetry"]["events"]["audio_state"]
            ["playback_enabled"] = json!(false);
        assert!(event(&body, &snapshot).is_err());
        body["name"] = json!("check_microphone_level");
        body["epoch"] = json!("other");
        assert!(event(&body, &snapshot).is_err());
        body["epoch"] = json!("epoch");
        snapshot["connection"]["observationAgeSeconds"] = json!(2);
        assert!(event(&body, &snapshot).is_err());
        assert!(response(json!({"status":"queued"}), false).is_err());
        assert!(response(
            json!({"status":"completed","audio":{"artifact_id":"private"}}),
            true
        )
        .is_err());
        assert_eq!(
            response(
                json!({"status":"completed","level_dbfs":-13,"chunk":"data"}),
                true
            )
            .unwrap(),
            json!({"status":"completed","level_dbfs":-13})
        );
    }
}
