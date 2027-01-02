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
