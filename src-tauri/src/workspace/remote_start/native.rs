//! Native kiosk IPC over pinned SSH. Payloads go to stdin, never a shell argument.
use super::{exchange, Session};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const CONTROL: &str = "timeout 3 nc -N -U /run/sourccey-host/control";
const AUDIO: &str = "timeout 3 nc -N -U /run/sourccey-host/audio-control";

async fn request(session: &Session, command: &'static str, body: Value) -> Result<Value, String> {
    let line = format!("{body}\n");
    let mut reply = exchange(session, command, Some(line.as_bytes()), 5).await?;
    if reply.get("error").is_some() || !reply["data"].is_object() {
        return Err("Request unconfirmed. Check the kiosk.".into());
    }
    Ok(reply["data"].take())
}

pub(super) fn link(snapshot: &Value, body: &Value) -> Result<(), String> {
    let c = &snapshot["connection"];
    if snapshot["robotId"] != body["robot"]
        || c["status"] != "connected"
        || !c["linkEpoch"].is_string()
        || c["linkEpoch"] != body["epoch"]
        || !c["observationAgeSeconds"]
            .as_f64()
            .is_some_and(|age| (0.0..0.75).contains(&age))
    {
        return Err("Wait for a fresh robot connection.".into());
    }
    Ok(())
}

fn presence(data: &Value) -> Result<Value, String> {
    let read = |key: &str| data[key].as_bool().ok_or("Audio status unavailable.");
    Ok(json!({"speaker_connected":read("speaker_connected")?,
        "microphone_connected":read("microphone_connected")?}))
}

pub(super) async fn audio_presence(session: &Session) -> Result<Value, String> {
    presence(&request(session, AUDIO, json!({"op":"audioStatus"})).await?)
}

pub(super) fn needs_grants(snapshot: &Value) -> bool {
    snapshot["connection"]["hostControl"]["studio_parts"]
        .as_array()
        .is_some_and(Vec::is_empty)
}

// The SDK validates the connector binding and part catalog on receipt.
// A separate authenticated read must match this exact device and boot.
pub(super) fn profile(snapshot: &Value) -> Result<&Value, String> {
    let p = &snapshot["connection"]["observation"]["telemetry"]["capabilities"]["connector"];
    if p["version"] != 1
        || !p["boot"].is_string()
        || !p["device"].is_string()
        || !p["parts"].as_array().is_some_and(|parts| {
            !parts.is_empty()
                && parts.len() <= 4
                && parts.iter().enumerate().all(|(i, v)| {
                    matches!(v.as_str(), Some("base" | "lift" | "left" | "right"))
                        && !parts[..i].contains(v)
                })
        })
    {
        return Err("Check the robot connector.".into());
    }
    Ok(p)
}

fn review(snapshot: &Value, state: &Value) -> Result<String, String> {
    let p = profile(snapshot)?;
    let control = &state["sample"]["control"];
    if state["protocol"] != 1 || state["sample"]["capabilities"]["connector"] != *p {
        return Err("Robot changed. Reconnect before starting.".into());
    }
    if control["studio_enabled"] != true {
        return Err("LAN control is disabled on the kiosk.".into());
    }
    if state["mode"] != "observe"
        || state["stopping"] == true
        || control["actions_enabled"] != false
        || !control["owner"].is_null()
        || !control["start_blocker"].is_null()
        || control["drivers"]
            .as_object()
            .is_some_and(|d| !d.is_empty())
        || !state["epoch"].is_string()
        || !needs_grants(snapshot)
        || control["studio_parts"] != json!([])
    {
        return Err("Check kiosk readiness before starting.".into());
    }
    // Bind the click to the reviewed session without exposing the private kiosk epoch.
    Ok(format!(
        "{:x}",
        Sha256::digest(json!([p, state["epoch"]]).to_string())
    ))
}

pub(super) async fn preflight(session: &Session, snapshot: &Value) -> Result<Value, String> {
    let state = request(session, CONTROL, json!({"op":"status"})).await?;
    Ok(json!({"review":review(snapshot,&state)?}))
}

fn start_request(snapshot: &Value, state: &Value, body: &Value) -> Result<Value, String> {
    let expected = review(snapshot, state)?;
    if body["review"] != expected || body["confirmed"] != true {
        return Err("Session changed. Review Start again.".into());
    }
    let p = profile(snapshot)?;
    Ok(
        json!({"op":"remote","confirmed":true,"epoch":state["epoch"],
        "studioBoot":p["boot"],"studioParts":p["parts"]}),
    )
}

pub(super) async fn start(
    session: &Session,
    snapshot: &Value,
    body: &Value,
) -> Result<Value, String> {
    let state = request(session, CONTROL, json!({"op":"status"})).await?;
    let command = start_request(snapshot, &state, body)?;
    let reply = request(session, CONTROL, command).await?;
    if !reply["session"].is_string() {
        return Err("Start unconfirmed. Check the kiosk.".into());
    }
    Ok(json!({"accepted":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_requires_a_matching_fresh_link() {
        let mut snapshot = json!({"robotId":"one","connection":{"linkEpoch":"fresh","status":"connected","observationAgeSeconds":0.1}});
        let body = json!({"robot":"one","epoch":"fresh"});
        assert!(link(&snapshot, &body).is_ok());
        assert!(link(&snapshot, &json!({"robot":"two","epoch":"fresh"})).is_err());
        assert!(link(&snapshot, &json!({"robot":"one","epoch":"previous"})).is_err());
        snapshot["connection"]["observationAgeSeconds"] = json!(1);
        assert!(link(&snapshot, &body).is_err());
    }

    #[test]
    fn audio_only_returns_presence() {
        assert_eq!(
            presence(
                &json!({"speaker_connected":true,"microphone_connected":false,"session":"private"})
            )
            .unwrap(),
            json!({"speaker_connected":true,"microphone_connected":false})
        );
        assert!(presence(&json!({"speaker_connected":"true"})).is_err());
    }

    #[test]
    fn reviewed_start_requires_same_idle_host_and_limits_parts() {
        let p = json!({"version":1,"boot":"boot","device":"robot","parts":["base","left"],"revision":"v1"});
        let snapshot = json!({"connection":{"observation":{"telemetry":{"capabilities":{"connector":p}}},"hostControl":{"studio_parts":[]}}});
        let state = json!({"protocol":1,"epoch":"one","mode":"observe","sample":{"capabilities":{"connector":p},"control":{
            "studio_enabled":true,"actions_enabled":false,"studio_parts":[],"drivers":{}}}});
        let body = json!({"confirmed":true,"review":review(&snapshot,&state).unwrap()});
        let r = start_request(&snapshot, &state, &body).unwrap();
        assert_eq!(
            r,
            json!({"op":"remote","confirmed":true,"studioParts":["base","left"],"studioBoot":"boot","epoch":"one"})
        );
        for (field, value) in [
            ("/epoch", json!("two")),
            ("/sample/control/studio_enabled", json!(false)),
            ("/sample/control/actions_enabled", json!(true)),
            ("/sample/control/drivers", json!({"left":"cloud"})),
            ("/sample/capabilities/connector/boot", json!("another")),
        ] {
            let mut altered = state.clone();
            *altered.pointer_mut(field).unwrap() = value;
            assert!(start_request(&snapshot, &altered, &body).is_err());
        }
    }
}
