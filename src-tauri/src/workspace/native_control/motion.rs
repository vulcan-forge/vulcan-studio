//! All leases, controller tombstones and jog history belong to one link epoch.
//! Input messages are validated again at dispatch, including native renewals.
use super::*;
use std::collections::HashMap;

const PARTS: [&str; 4] = ["left", "right", "lift", "base"];
const KEYS: [&str; 12] = [
    "left_shoulder_pan.pos",
    "left_shoulder_lift.pos",
    "left_elbow_flex.pos",
    "left_wrist_flex.pos",
    "left_wrist_roll.pos",
    "left_gripper.pos",
    "right_shoulder_pan.pos",
    "right_shoulder_lift.pos",
    "right_elbow_flex.pos",
    "right_wrist_flex.pos",
    "right_wrist_roll.pos",
    "right_gripper.pos",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Base([f32; 3]),
    Lift(f32),
    Joint {
        index: usize,
        target: f32,
        feedback: bool,
    },
    Stop,
}

impl Action {
    pub(super) fn key(index: usize) -> &'static str {
        KEYS[index]
    }
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub(super) at: Instant,
    pub(super) host_ms: u64,
    enabled: bool,
    ready: [bool; 4],
    feedback: bool,
    position: [Option<f64>; 12],
    z: Option<f64>,
}

impl Sample {
    pub(super) fn from(o: &Value, at: Instant) -> Option<Self> {
        let t = &o["telemetry"];
        let caps = &t["capabilities"];
        let ctl = &t["control"];
        let owner = &ctl["owner"];
        let enabled = ctl["actions_enabled"] == true
            && (owner.is_null() || owner == "lan")
            && caps["command_expiry"] == true
            && caps["stop_motion"] == true;
        let ready = std::array::from_fn(|i| {
            let part = PARTS[i];
            let granted = ctl.get("studio_parts").is_none_or(|v| {
                v.as_array()
                    .is_some_and(|parts| parts.iter().any(|p| p == part))
            });
            let driver = &ctl["drivers"][part];
            granted
                && (ctl["drivers"].is_null() || ctl["drivers"].is_object())
                && (driver.is_null() || driver == "lan")
                && match i {
                    0 | 1 => {
                        caps["joint_units"] == "normalized" && caps["arms"][part]["ready"] == true
                    }
                    2 => caps["lift_ready"] == true,
                    _ => caps["base_ready"] == true,
                }
        });
        Some(Self {
            at,
            host_ms: t["host_time_ms"].as_u64().filter(|&v| v > 0)?,
            enabled,
            ready,
            feedback: caps["joint_feedback"] == true,
            position: KEYS.map(|k| o["state"][k].as_f64()),
            z: o["state"]["z.pos"]
                .as_f64()
                .filter(|v| (-100.0..=100.0).contains(v)),
        })
    }
    pub(super) fn allowed(&self, part: usize, now: Instant) -> bool {
        self.enabled
            && self.ready[part]
            && now.saturating_duration_since(self.at)
                < Duration::from_millis(if part < 2 { 220 } else { 750 })
    }
}

struct Lease {
    controller: String,
    direction: &'static str,
    speed: f32,
    until: Instant,
    next: Instant,
}

impl Lease {
    fn part(&self) -> usize {
        if matches!(self.direction, "up" | "down") {
            2
        } else {
            3
        }
    }
    fn drive(&self, s: Sample) -> Option<Action> {
        let v = self.speed;
        Some(match self.direction {
            "up" | "down" => Action::Lift(
                (s.z? + if self.direction == "up" { 7. } else { -7. }).clamp(-100., 100.) as f32,
            ),
            "forward" => Action::Base([v, 0., 0.]),
            "backward" => Action::Base([-v, 0., 0.]),
            "left" => Action::Base([0., v, 0.]),
            "right" => Action::Base([0., -v, 0.]),
            "turn_left" => Action::Base([0., 0., v]),
            "turn_right" => Action::Base([0., 0., -v]),
            _ => return None,
        })
    }
}

struct Servo {
    at: Instant,
    controller: String,
    index: usize,
    target: f64,
    jog: Option<f64>,
    absolute: bool,
}

#[derive(Default)]
pub(super) struct Motion {
    seen: HashMap<String, u64>,
    lease: Option<Lease>,
    servo: [Option<Servo>; 2],
    last_servo: Option<Instant>,
    last_side: [Option<Instant>; 2],
}

pub(super) type Plan = (Option<Action>, Option<Action>, Value);

impl Motion {
    pub(super) fn state(&self) -> Option<(&'static str, Instant)> {
        self.lease.as_ref().map(|l| (l.direction, l.until))
    }
    pub(super) fn next(&self) -> Option<Instant> {
        self.lease.as_ref().map(|l| l.next.min(l.until))
    }
    pub(super) fn revoke(&mut self) {
        self.lease = None;
        self.servo = [None, None];
    }
    pub(super) fn release(&mut self, s: Sample) -> Option<Action> {
        let l = self.lease.take()?;
        // Never write a stale lift position or supersede a changed driver.
        if !s.enabled || !s.ready[l.part()] {
            return None;
        }
        if l.part() == 2 {
            if s.at.elapsed() >= Duration::from_millis(220) {
                return None;
            }
            s.z.map(|v| Action::Lift(v as f32))
        } else {
            Some(Action::Base([0.; 3]))
        }
    }
    pub(super) fn tick(&mut self, s: Sample, now: Instant) -> Option<Action> {
        let lease = self.lease.as_mut()?;
        // A stalled runtime cannot reissue an expired hold.
        if now >= lease.until
            || now.saturating_duration_since(lease.next) >= Duration::from_millis(200)
            || !s.allowed(lease.part(), now)
        {
            return self.release(s);
        }
        let result = lease.drive(s);
        lease.next = now + Duration::from_millis(50);
        if result.is_none() {
            self.revoke()
        }
        result
    }
    fn sequence(&mut self, cmd: &Value, now: Instant) -> Result<(), String> {
        let id = cmd["controllerId"]
            .as_str()
            .filter(|v| (1..=100).contains(&v.len()))
            .ok_or("Invalid controller ID.")?;
        let sequence = cmd["sequence"]
            .as_u64()
            .filter(|&v| v < 1 << 53)
            .ok_or("Invalid controller sequence.")?;
        if let Some(last) = self.seen.get_mut(id) {
            if *last >= sequence {
                return Err("Outdated control request ignored.".into());
            }
            *last = sequence;
        } else {
            if self.seen.len() >= 64 {
                return Err("Reconnect to clear retired controllers.".into());
            }
            self.seen.insert(id.into(), sequence);
        }
        if self
            .lease
            .as_ref()
            .is_some_and(|l| l.until > now && l.controller != id)
        {
            return Err("Another controller is moving this robot. Stop first.".into());
        }
        Ok(())
    }

    pub(super) fn prepare(&mut self, cmd: &Value, s: Sample, now: Instant) -> Result<Plan, String> {
        let operation = cmd["operation"]
            .as_str()
            .ok_or("Invalid control request.")?;
        if operation != "stop" || cmd.get("controllerId").is_some() {
            self.sequence(cmd, now)?
        }
        if operation != "servo" {
            self.servo = [None, None];
        }
        match operation {
            "release" => Ok((
                None,
                self.release(s),
                json!({"status":"released","operation":"release","actionsDisarmed":false}),
            )),
            "stop" => {
                self.revoke();
                Ok((
                    None,
                    Some(Action::Stop),
                    json!({"status":"sent","operation":"stop"}),
                ))
            }
            "drive" => {
                let direction = [
                    "forward",
                    "backward",
                    "left",
                    "right",
                    "turn_left",
                    "turn_right",
                    "up",
                    "down",
                ]
                .into_iter()
                .find(|&k| cmd["direction"] == k)
                .ok_or("Unknown direction.")?;
                let speed = cmd
                    .get("speed")
                    .map_or(Some(0.2), Value::as_f64)
                    .filter(|v| (0.05..=1.0).contains(v))
                    .ok_or("Invalid drive speed.")?;
                let duration = cmd
                    .get("durationMs")
                    .map_or(Some(350), Value::as_u64)
                    .filter(|v| (100..=1000).contains(v))
                    .ok_or("Invalid drive duration.")?;
                let lease = Lease {
                    controller: cmd["controllerId"].as_str().unwrap().into(),
                    direction,
                    speed: speed as f32,
                    until: now + Duration::from_millis(duration),
                    next: now + Duration::from_millis(50),
                };
                if !s.allowed(lease.part(), now) {
                    return Err("Fresh observations, ownership and robot permission are required for movement.".into());
                }
                let action = lease.drive(s).ok_or("Fresh lift feedback required.")?;
                let prior = if self
                    .lease
                    .as_ref()
                    .is_some_and(|l| l.direction != direction)
                {
                    self.release(s)
                } else {
                    None
                };
                self.lease = Some(lease);
                Ok((
                    prior,
                    Some(action),
                    json!({"status":"sent","operation":"drive","durationMs":duration,"direction":direction}),
                ))
            }
            "servo" => self.servo(cmd, s, now),
            _ => Err("Unknown control operation.".into()),
        }
    }
    fn servo(&mut self, c: &Value, s: Sample, now: Instant) -> Result<Plan, String> {
        let side = match c["side"].as_str() {
            Some("left") => 0,
            Some("right") => 1,
            _ => return Err("Choose an arm.".into()),
        };
        if !s.allowed(side, now) {
            return Err("Fresh feedback and a calibrated, authorized arm are required.".into());
        }
        let joint = [
            "shoulder_pan",
            "shoulder_lift",
            "elbow_flex",
            "wrist_flex",
            "wrist_roll",
            "gripper",
        ]
        .iter()
        .position(|k| c["joint"] == *k)
        .ok_or("Unknown joint.")?;
        let index = side * 6 + joint;
        let key = KEYS[index];
        let floor = if joint == 5 { 0. } else { -100. };
        let current = s.position[index]
            .filter(|v| (floor..=100.).contains(v))
            .ok_or("Fresh joint feedback is required.")?;
        let controller = c["controllerId"].as_str().unwrap();
        let absolute = c.get("target").is_some();
        let jog = match c.get("jogDirection") {
            Some(v) => Some(
                v.as_f64()
                    .filter(|v| v.abs() == 1.0 && absolute)
                    .ok_or("Invalid jog direction.")?,
            ),
            None => None,
        };
        let prior = self.servo[side].as_ref().filter(|prev| {
            absolute
                && prev.absolute
                && prev.controller == controller
                && prev.index == index
                && now.duration_since(prev.at) < Duration::from_millis(240)
                && prev.jog == jog
                && (jog.is_some() || c["target"].as_f64() == Some(prev.target))
        });
        let limit = if prior.is_some() {
            25
        } else if jog.is_some() {
            75
        } else {
            150
        };
        if self
            .last_servo
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(25))
            || self.last_side[side]
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(limit))
        {
            return Err("Wait briefly before the next servo step.".into());
        }
        let bounded = |v: &Value| {
            v.as_f64()
                .filter(|v| (floor..=100.).contains(v))
                .ok_or("Target is outside joint limits.")
        };
        let target = if absolute {
            if c.get("delta").is_some() || c.get("waypoint").is_some() {
                return Err("Cannot combine target and relative commands.".into());
            }
            let target = bounded(&c["target"])?;
            if let Some(dir) = jog {
                let lead = if prior.is_some() { 20.00001 } else { 6.00001 };
                if !(0.0..=lead).contains(&((target - current) * dir))
                    || prior
                        .is_some_and(|p| !(0.0..=7.50001).contains(&((target - p.target) * dir)))
                {
                    return Err("Jog no longer matches the measured position.".into());
                }
            }
            target
        } else {
            let delta = c["delta"]
                .as_f64()
                .filter(|d| d.abs() > 0. && d.abs() <= 10.)
                .ok_or("Invalid relative joint step.")?;
            if let Some(w) = c.get("waypoint") {
                let target = bounded(w)?;
                let distance = target - current;
                if delta.abs() > 2.000001
                    || (distance.abs() > 0.00001
                        && (distance * delta < 0. || distance.abs() > delta.abs() + 0.00001))
                {
                    return Err("Joint position changed. Check the reading and try again.".into());
                }
                target
            } else {
                let target = (current + delta).clamp(floor, 100.);
                if target == current {
                    return Err("Joint is already at its travel limit.".into());
                }
                target
            }
        };
        if target == current
            || (!absolute && (target - current).abs() <= 0.00001 && c.get("waypoint").is_some())
        {
            return Ok((
                None,
                None,
                json!({"status":"at_target","operation":"servo","joint":key,"target":target}),
            ));
        }
        self.last_servo = Some(now);
        self.last_side[side] = Some(now);
        self.servo[side] = Some(Servo {
            at: now,
            controller: controller.into(),
            index,
            target,
            jog,
            absolute,
        });
        Ok((
            self.release(s),
            Some(Action::Joint {
                index,
                target: target as f32,
                feedback: s.feedback,
            }),
            json!({"status":"sent","operation":"servo","joint":key,"target":target,"detail":"Command accepted. Confirm the reported position."}),
        ))
    }
}
