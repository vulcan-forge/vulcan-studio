use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::process::Command;
use vulcan_sdk::client::discovery::inventory::discover_inventory;
pub use vulcan_sdk::client::discovery::inventory::DiscoveredLanRobotHost;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LanRobotDiscoveryResult {
    pub local_ip: String,
    pub subnet: String,
    pub hosts: Vec<DiscoveredLanRobotHost>,
    pub message: Option<String>,
}

pub struct LanRobotDiscoveryService;

impl LanRobotDiscoveryService {
    pub async fn discover_lan_robots() -> Result<LanRobotDiscoveryResult, String> {
        Self::discover_with_progress(|_| {}).await
    }

    pub(crate) async fn discover_with_progress(
        progress: impl FnMut(Vec<DiscoveredLanRobotHost>) + Send + 'static,
    ) -> Result<LanRobotDiscoveryResult, String> {
        tauri::async_runtime::spawn_blocking(move || Self::scan(progress))
            .await
            .map_err(|error| format!("Robot discovery task failed: {}", error))?
    }

    fn scan(
        progress: impl FnMut(Vec<DiscoveredLanRobotHost>),
    ) -> Result<LanRobotDiscoveryResult, String> {
        let local_ip = resolve_private_ipv4().ok_or_else(|| {
            "Unable to detect a private LAN address on this desktop. Connect to the same network as the robot and try again.".to_string()
        })?;
        let subnet = subnet_label(local_ip);
        let hosts = discover_inventory(local_ip, progress)?;
        let message = if hosts.is_empty() {
            Some(
                "No robots replied to the Sourccey LAN discovery broadcast. Make sure the robot is powered on, on the same network, and running the discovery service."
                    .to_string(),
            )
        } else {
            None
        };

        Ok(LanRobotDiscoveryResult {
            local_ip: local_ip.to_string(),
            subnet,
            hosts,
            message,
        })
    }
}

fn resolve_private_ipv4() -> Option<Ipv4Addr> {
    try_udp_route_ipv4().filter(is_private_ipv4).or_else(|| {
        #[cfg(target_os = "windows")]
        {
            read_private_ipv4_from_ipconfig()
        }

        #[cfg(target_os = "linux")]
        {
            read_private_ipv4_from_hostname_i()
        }

        #[cfg(target_os = "macos")]
        {
            read_private_ipv4_from_ifconfig()
        }

        #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
        {
            None
        }
    })
}

fn try_udp_route_ipv4() -> Option<Ipv4Addr> {
    for destination in ["8.8.8.8:80", "1.1.1.1:80"] {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        if socket.connect(destination).is_ok() {
            if let Ok(local_addr) = socket.local_addr() {
                if let IpAddr::V4(ipv4) = local_addr.ip() {
                    if is_private_ipv4(&ipv4) {
                        return Some(ipv4);
                    }
                }
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn read_private_ipv4_from_ipconfig() -> Option<Ipv4Addr> {
    let output = Command::new("ipconfig").output().ok()?;
    let stdout = String::from_utf8(output.stdout).ok()?;
    extract_private_ipv4_from_text(&stdout)
}

#[cfg(target_os = "linux")]
fn read_private_ipv4_from_hostname_i() -> Option<Ipv4Addr> {
    let output = Command::new("hostname").arg("-I").output().ok()?;
    let stdout = String::from_utf8(output.stdout).ok()?;
    extract_private_ipv4_from_text(&stdout)
}

#[cfg(target_os = "macos")]
fn read_private_ipv4_from_ifconfig() -> Option<Ipv4Addr> {
    let output = Command::new("ifconfig").output().ok()?;
    let stdout = String::from_utf8(output.stdout).ok()?;
    extract_private_ipv4_from_text(&stdout)
}

fn extract_private_ipv4_from_text(value: &str) -> Option<Ipv4Addr> {
    value
        .split(|character: char| !(character.is_ascii_digit() || character == '.'))
        .filter_map(parse_ipv4)
        .find(is_private_ipv4)
}

fn parse_ipv4(value: &str) -> Option<Ipv4Addr> {
    value.trim().parse::<Ipv4Addr>().ok()
}

fn is_private_ipv4(ip: &Ipv4Addr) -> bool {
    ip.is_private()
}

fn subnet_label(ip: Ipv4Addr) -> String {
    let [a, b, c, _] = ip.octets();
    format!("{}.{}.{}.*", a, b, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_private_ranges() {
        assert!(is_private_ipv4(&Ipv4Addr::new(192, 168, 1, 44)));
        assert!(is_private_ipv4(&Ipv4Addr::new(10, 0, 0, 7)));
        assert!(is_private_ipv4(&Ipv4Addr::new(172, 16, 5, 9)));
        assert!(!is_private_ipv4(&Ipv4Addr::new(8, 8, 8, 8)));
    }

    #[test]
    fn extracts_private_ipv4_from_mixed_text() {
        let sample = "IPv4 Address. . . . . . . . . . . : 192.168.1.25\nSecondary: 8.8.8.8";
        assert_eq!(
            extract_private_ipv4_from_text(sample),
            Some(Ipv4Addr::new(192, 168, 1, 25))
        );
    }

    #[test]
    fn formats_subnet_label() {
        assert_eq!(subnet_label(Ipv4Addr::new(192, 168, 5, 19)), "192.168.5.*");
    }
}
