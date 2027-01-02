use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        build_audio_guard();
    }
    tauri_build::build()
}

// Dictation is enabled on Windows. Ship static robot-side watchdogs for both
// supported Linux architectures, independent of the desktop CPU or profile.
fn build_audio_guard() {
    let project =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../packages/audio-guard");
    for path in ["Cargo.toml", "Cargo.lock", "src"] {
        println!("cargo:rerun-if-changed={}", project.join(path).display());
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target_dir = out.join("audio-guard-target");
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    // A nested build must never acquire the desktop's target directory lock
    // or inherit flags intended for the Windows binary.
    cargo
        .current_dir(&project)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .args([
            "build",
            "--locked",
            "--release",
            "--bin",
            "vulcan-audio-guard",
            "--target-dir",
        ])
        .arg(&target_dir);
    let architectures = ["aarch64", "x86_64"];
    for arch in architectures {
        let target = format!("{arch}-unknown-linux-musl");
        let key = target.to_ascii_uppercase().replace('-', "_");
        cargo
            .env(format!("CARGO_TARGET_{key}_LINKER"), "rust-lld")
            .arg("--target")
            .arg(target);
    }
    let status = cargo
        .status()
        .expect("Could not launch Cargo for the microphone watchdog");
    assert!(status.success(), "Failed to build microphone watchdogs. Install both targets with rustup target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl");
    for arch in architectures {
        let image = target_dir.join(format!(
            "{arch}-unknown-linux-musl/release/vulcan-audio-guard"
        ));
        fs::copy(image, out.join(format!("audio-guard-{arch}")))
            .expect("Could not embed microphone watchdog");
    }
}
