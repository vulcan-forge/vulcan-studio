#[cfg(test)]
use serde::{Deserialize, Serialize};

#[cfg(test)]
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RemoteRecordConfig {
    pub robot_id: String,
    pub nickname: String,
    pub remote_ip: String,
    pub left_arm_port: String,
    pub right_arm_port: String,
    pub keyboard: String,
    pub repo_id: String,
    #[serde(default)]
    pub name_pattern: String,
    pub num_episodes: i32,
    pub episode_time_s: f64,
    pub reset_time_s: f64,
    pub single_task: String,
    #[serde(default)]
    pub vr_headset: bool,
    #[serde(default)]
    pub display_data: bool,
}

#[cfg(test)]
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VrRecordSettings {
    pub repo_id: String,
    pub name_pattern: String,
    pub num_episodes: i32,
    pub episode_time_s: f64,
    pub reset_time_s: f64,
    pub single_task: String,
}

#[cfg(test)]
impl VrRecordSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.repo_id.trim().is_empty() || self.single_task.trim().is_empty() {
            return Err("Record path and task are required.".to_string());
        }
        if self.num_episodes <= 0
            || !self.episode_time_s.is_finite()
            || self.episode_time_s <= 0.0
            || !self.reset_time_s.is_finite()
            || self.reset_time_s < 0.0
        {
            return Err(
                "Episodes and episode time must be positive; reset time must be nonnegative."
                    .to_string(),
            );
        }
        Ok(())
    }
}


use tauri::command;

#[command]
pub fn get_recording_host_ip(remote_ip: String) -> Result<String, String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0")
        .map_err(|error| format!("Could not inspect the desktop network: {error}"))?;
    socket
        .connect((remote_ip.trim(), 5555))
        .map_err(|error| format!("Could not find a route to the robot: {error}"))?;
    let address = socket
        .local_addr()
        .map_err(|error| format!("Could not read the desktop address: {error}"))?
        .ip();
    if !address.is_ipv4() || address.is_loopback() {
        return Err("No usable desktop IPv4 address is available for the headset.".to_string());
    }
    Ok(address.to_string())
}
