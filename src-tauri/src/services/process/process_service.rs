use std::process::Command;

pub struct ProcessService;

impl ProcessService {
    fn unix_process_running(pid: u32) -> bool {
        Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .is_some_and(|output| {
                let state = String::from_utf8_lossy(&output.stdout);
                let state = state.trim();
                !state.is_empty() && !state.starts_with('Z')
            })
    }
    fn terminate_unix_tree(pid: u32) -> Result<(), String> {
        if pid <= 1 || pid == std::process::id() {
            return Err("Refusing an invalid managed process PID".into());
        }
        let mut pids = vec![pid];
        let mut index = 0;
        while index < pids.len() && pids.len() < 256 {
            if let Ok(output) = Command::new("pgrep")
                .args(["-P", &pids[index].to_string()])
                .output()
            {
                for child in String::from_utf8_lossy(&output.stdout)
                    .split_whitespace()
                    .filter_map(|p| p.parse::<u32>().ok())
                {
                    if child > 1 && child != std::process::id() && !pids.contains(&child) {
                        pids.push(child);
                    }
                }
            }
            index += 1;
        }
        pids.reverse();
        for signal in ["-TERM", "-KILL"] {
            for pid in &pids {
                if Self::unix_process_running(*pid) {
                    let _ = Command::new("kill")
                        .args([signal, &pid.to_string()])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
            }
            for _ in 0..10 {
                if pids.iter().all(|pid| !Self::unix_process_running(*pid)) {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        Err(
            "A managed robot process is still running after stop. Retry stop and check the robot."
                .into(),
        )
    }
}

mod termination_tests {
    use super::*;
    #[test]
    fn stop_checks_and_terminates_the_owned_child_tree() {
        let mut process = Command::new("sh")
            .args(["-c", "sleep 30 & wait"])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let children = Command::new("pgrep")
            .args(["-P", &process.id().to_string()])
            .output()
            .unwrap();
        let children: Vec<u32> = String::from_utf8_lossy(&children.stdout)
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect();
        assert!(!children.is_empty());
        ProcessService::terminate_unix_tree(process.id()).unwrap();
        assert!(children
            .into_iter()
            .all(|pid| !ProcessService::unix_process_running(pid)));
        let _ = process.wait();
        assert!(ProcessService::terminate_unix_tree(1).is_err());
    }
}
