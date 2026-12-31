//! Protocol 3 field numbers match robot-protocol/sourccey_pb2.py. Unknown
//! protobuf fields remain forward compatible. No protoc or Python at runtime.
use super::{Cameras, Photo, NAMES};
use prost::{bytes::Bytes, Message};
use serde_json::{json, Value};
use std::time::Instant;

#[derive(Message)]
struct Joints {
    #[prost(float, tag = "1")]
    pan: f32,
    #[prost(float, tag = "2")]
    lift: f32,
    #[prost(float, tag = "3")]
    elbow: f32,
    #[prost(float, tag = "4")]
    flex: f32,
    #[prost(float, tag = "5")]
    roll: f32,
    #[prost(float, tag = "6")]
    grip: f32,
}
#[derive(Message)]
struct Position {
    #[prost(float, tag = "1")]
    z: f32,
}
#[derive(Message)]
struct Velocity {
    #[prost(float, tag = "1")]
    x: f32,
    #[prost(float, tag = "2")]
    y: f32,
    #[prost(float, tag = "3")]
    theta: f32,
}
#[derive(Message)]
struct Camera {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(bytes = "bytes", tag = "2")]
    image: Bytes,
}
#[derive(Message)]
struct Packet {
    #[prost(message, optional, tag = "1")]
    left: Option<Joints>,
    #[prost(message, optional, tag = "2")]
    right: Option<Joints>,
    #[prost(message, optional, tag = "3")]
    position: Option<Position>,
    #[prost(message, optional, tag = "4")]
    velocity: Option<Velocity>,
    #[prost(message, repeated, tag = "5")]
    cameras: Vec<Camera>,
    #[prost(uint32, tag = "6")]
    version: u32,
    #[prost(bytes = "bytes", tag = "7")]
    telemetry: Bytes,
    #[prost(bool, tag = "8")]
    partial: bool,
}

pub(super) struct Sample {
    pub at: Instant,
    pub observation: Value,
    pub photos: Cameras,
}

const PARTS: [&str; 4] = ["base", "lift", "left", "right"];
const INVALID: &str = "Invalid Kiosk observation.";
pub(super) const IDENTITY: &str =
    "Kiosk identity or grants changed. Disconnect and verify the robot again.";

pub(super) fn binding(profile: &Value, device: &str) -> Result<String, &'static str> {
    if profile.as_object().map(|o| o.len()) != Some(5)
        || profile["version"].as_u64() != Some(1)
        || profile["device"] != device
    {
        return Err(IDENTITY);
    }
    let mut binding = String::new();
    for field in ["device", "boot", "revision"] {
        let id = profile[field].as_str().ok_or(IDENTITY)?;
        if !(1..=96).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(IDENTITY);
        }
        if !binding.is_empty() {
            binding.push(':')
        }
        binding.push_str(id);
    }
    let parts = profile["parts"].as_array().ok_or(IDENTITY)?;
    if parts.len() > 4
        || parts
            .iter()
            .enumerate()
            .any(|(i, v)| !v.as_str().is_some_and(|s| PARTS.contains(&s)) || parts[..i].contains(v))
    {
        return Err(IDENTITY);
    }
    Ok(binding)
}

// Live grants can only narrow the original profile, including on a renewal.
// Never treat a heartbeat or a camera as evidence of motor feedback.
fn normalize(telemetry: &mut Value, has_state: bool) -> Result<(), &'static str> {
    let control = telemetry["control"].as_object().ok_or(IDENTITY)?;
    let caps = &telemetry["capabilities"];
    let parts = caps["connector"]["parts"].as_array().ok_or(IDENTITY)?;
    let enabled = match control.get("studio_parts") {
        None => parts,
        Some(grants) => grants
            .as_array()
            .filter(|a| a.len() <= 4 && a.iter().all(|p| parts.contains(p)))
            .ok_or(IDENTITY)?,
    };
    let allowed = PARTS.map(|name| has_state && enabled.iter().any(|p| p == name));
    let caps = &mut telemetry["capabilities"];
    for (i, key) in ["base_ready", "lift_ready"].iter().enumerate() {
        caps[*key] = Value::Bool(allowed[i] && caps[*key] == true);
    }
    if caps.get("arms").is_none() {
        caps["arms"] = json!({})
    }
    caps["arms"]
        .as_object_mut()
        .ok_or(IDENTITY)?
        .retain(|name, arm| {
            arm["ready"] == true
                && match name.as_str() {
                    "left" => allowed[2],
                    "right" => allowed[3],
                    _ => false,
                }
        });
    if !allowed.contains(&true) || caps["command_expiry"] != true || caps["stop_motion"] != true {
        caps["command_expiry"] = Value::Bool(false);
    }
    Ok(())
}

impl Sample {
    pub fn profile(&self) -> &Value {
        &self.observation["telemetry"]["capabilities"]["connector"]
    }
    pub fn decode(
        bytes: Bytes,
        device: &str,
        expected: Option<&Value>,
        last: Option<&Sample>,
    ) -> Result<Option<Self>, &'static str> {
        let at = Instant::now();
        let size = bytes.len();
        let pkt = Packet::decode(bytes).map_err(|_| INVALID)?;
        if pkt.version != 3 || pkt.telemetry.len() > 131072 || pkt.cameras.len() > 16 {
            return Err(INVALID);
        }
        // Only the initial probe may choose the compatibility worker.
        if pkt.telemetry.is_empty() && expected.is_none() && last.is_none() {
            return Ok(None);
        }
        let mut telemetry: Value = serde_json::from_slice(&pkt.telemetry).map_err(|_| INVALID)?;
        let caps = &telemetry["capabilities"];
        let profile = &caps["connector"];
        if expected.is_some_and(|v| v != profile) {
            return Err(IDENTITY);
        }
        if caps["native_control_v1"] != true {
            return if last.is_some() {
                Err(IDENTITY)
            } else {
                Ok(None)
            };
        }
        if expected.is_none() || last.is_none() {
            binding(profile, device)?;
        }
        if telemetry["schema_version"].as_u64() != Some(1)
            || !telemetry["host_time_ms"]
                .as_u64()
                .is_some_and(|t| (1..1 << 53).contains(&t))
        {
            return Err(INVALID);
        }
        let mut state = json!({});
        for (side, arm) in [("left", pkt.left), ("right", pkt.right)] {
            if let Some(v) = arm {
                for (name, value) in [
                    ("shoulder_pan", v.pan),
                    ("shoulder_lift", v.lift),
                    ("elbow_flex", v.elbow),
                    ("wrist_flex", v.flex),
                    ("wrist_roll", v.roll),
                    ("gripper", v.grip),
                ] {
                    if !value.is_finite() {
                        return Err(INVALID);
                    }
                    state[format!("{side}_{name}.pos")] = Value::from(value);
                }
            }
        }
        if let Some(v) = pkt.position {
            if !v.z.is_finite() {
                return Err(INVALID);
            }
            state["z.pos"] = Value::from(v.z);
        }
        if let Some(v) = pkt.velocity {
            for (name, value) in [("x.vel", v.x), ("y.vel", v.y), ("theta.vel", v.theta)] {
                if !value.is_finite() {
                    return Err(INVALID);
                }
                state[name] = Value::from(value);
            }
        }
        normalize(
            &mut telemetry,
            state.as_object().is_some_and(|o| !o.is_empty()),
        )?;
        let native = telemetry["capabilities"]["native_camera_v1"] == true
            && telemetry["native_camera_active"] == true;
        let mut photos: Cameras = Default::default();
        // A fallback image is an original from this packet only. Never
        // resurrect a cached image across camera handoff or health loss.
        if !native {
            for frame in pkt.cameras {
                let Some(i) = NAMES.iter().position(|&v| v == frame.name) else {
                    continue;
                };
                let jpeg = frame.image;
                if telemetry["cameras"][&frame.name]["healthy"] != true
                    || pkt.partial
                    || !(4..=1048576).contains(&jpeg.len())
                    || !jpeg.starts_with(&[255, 216])
                    || !jpeg.ends_with(&[255, 217])
                {
                    continue;
                }
                let id = last
                    .and_then(|s| s.photos[i].as_ref())
                    .filter(|p| p.jpeg == jpeg)
                    .map(|p| p.id)
                    .unwrap_or_else(uuid::Uuid::new_v4);
                photos[i] = Some(Photo { jpeg, id });
            }
        }
        let cameras: Vec<_> = NAMES.iter().zip(&photos)
            .filter(|(name,_)|telemetry["cameras"][**name]["healthy"]==true)
            .map(|(name,photo)| {
                json!({"name":name,"jpegBytes":photo.as_ref().map_or(0,|p|p.jpeg.len()),
                    "imageAvailable":photo.is_some() || telemetry["capabilities"]["native_camera_v1"]==true})
            }).collect();
        let mut observation =
            json!({"cameras":cameras,"packetBytes":size,"interleavedVideo":pkt.partial});
        observation["telemetry"] = telemetry;
        observation["state"] = state;
        Ok(Some(Self {
            at,
            observation,
            photos,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn telemetry() -> Value {
        json!({"schema_version":1, "host_time_ms":12345,
        "control":{"actions_enabled":true,"studio_parts":["base"]},
        "capabilities":{"native_control_v1":true,"command_expiry":true,"stop_motion":true,
        "connector":{"version":1,"boot":"b","device":"test","revision":"r1","parts":["base","left"]},
        "base_ready":true,"lift_ready":true,"arms":{"left":{"ready":true}}},
        "cameras":{"front_left":{"healthy":true}}})
    }
    fn packet(t: &Value) -> Packet {
        Packet {
            version: 3,
            telemetry: t.to_string().into_bytes().into(),
            velocity: Some(Velocity::default()),
            ..Default::default()
        }
    }
    fn read(pkt: Packet, last: Option<&Sample>) -> Result<Option<Sample>, &'static str> {
        Sample::decode(
            pkt.encode_to_vec().into(),
            "test",
            last.map(Sample::profile),
            last,
        )
    }
    #[test]
    fn capability_is_negotiated_once_and_bound_to_identity() {
        let mut t = telemetry();
        let first = read(packet(&t), None).unwrap().unwrap();
        t["capabilities"]["native_control_v1"] = json!(false);
        assert!(read(packet(&t), None).unwrap().is_none());
        assert_eq!(read(packet(&t), Some(&first)).err(), Some(IDENTITY));
        t = telemetry();
        t["capabilities"]["connector"]["boot"] = json!("new");
        assert_eq!(read(packet(&t), Some(&first)).err(), Some(IDENTITY));
        t = telemetry();
        t["control"]["studio_parts"] = json!(["lift"]);
        assert_eq!(read(packet(&t), Some(&first)).err(), Some(IDENTITY));
        t["capabilities"]["connector"]["device"] = json!("other");
        assert_eq!(read(packet(&t), None).err(), Some(IDENTITY));
    }
    #[test]
    fn grants_narrow_driver_readiness_and_heartbeat_disables_commands() {
        let mut t = telemetry();
        let first = read(packet(&t), None).unwrap().unwrap();
        let caps = &first.observation["telemetry"]["capabilities"];
        assert_eq!(caps["base_ready"], true);
        assert_eq!(caps["lift_ready"], false);
        assert_eq!(caps["arms"], json!({}));
        let mut pkt = packet(&t);
        pkt.velocity = None;
        let hb = read(pkt, Some(&first)).unwrap().unwrap();
        assert_eq!(hb.observation["state"], json!({}));
        assert_eq!(
            hb.observation["telemetry"]["capabilities"]["command_expiry"],
            false
        );
        t["control"]["studio_parts"] = json!([]);
        let revoked = read(packet(&t), Some(&first)).unwrap().unwrap();
        assert_eq!(
            revoked.observation["telemetry"]["capabilities"]["base_ready"],
            false
        );
    }
    #[test]
    fn reject_malformed_or_incompatible_feedback() {
        let mut pkt = packet(&telemetry());
        pkt.version = 2;
        assert_eq!(read(pkt, None).err(), Some(INVALID));
        let mut pkt = packet(&telemetry());
        pkt.velocity.as_mut().unwrap().x = f32::NAN;
        assert_eq!(read(pkt, None).err(), Some(INVALID));
        let mut t = telemetry();
        t["schema_version"] = json!(2);
        assert_eq!(read(packet(&t), None).err(), Some(INVALID));
    }
}
