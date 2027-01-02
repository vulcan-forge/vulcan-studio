//! Desktop-only bootstrap. Never change system packages, robot settings or credentials.
mod platform;
use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, String>;

#[derive(PartialEq, Debug)]
enum Mode {
    Check,
    Install,
    Launch,
    Help,
}

fn mode(args: &[String]) -> Result<Mode> {
    match args {
        [] => Ok(Mode::Install),
        [arg] if arg == "--launch" => Ok(Mode::Launch),
        [arg] if arg == "--check" => Ok(Mode::Check),
        [arg] if arg == "--help" || arg == "-h" => Ok(Mode::Help),
        _ => Err("Expected --check, --launch or no arguments.".into()),
    }
}

fn run(tool: &str, args: &[&str]) -> Result<()> {
    // A long Windows PATH can be truncated when a package runner launches Cargo.
    let executable = env::var_os("npm_execpath")
        .map(std::path::PathBuf::from)
        .filter(|p| {
            p.file_stem().is_some_and(|name| name == tool) && p.is_absolute() && p.is_file()
        })
        .or_else(|| {
            std::env::home_dir()
                .map(|p| {
                    p.join(".bun/bin")
                        .join(format!("{tool}{}", env::consts::EXE_SUFFIX))
                })
                .filter(|p| tool == "bun" && p.is_file())
        })
        .unwrap_or_else(|| tool.into());
    let status = Command::new(executable)
        .args(args)
        .status()
        .map_err(|e| format!("{tool}: {e}"))?;
    if !status.success() {
        return Err(format!("{tool} {} failed ({status})", args.join(" ")));
    }
    Ok(())
}

fn project(root: &Path) -> Result<()> {
    for name in [
        "package.json",
        "bun.lock",
        "src-tauri/Cargo.toml",
        "scripts/build/doctor.js",
    ] {
        if !root.join(name).is_file() {
            return Err(format!("Missing {name} in Studio root"));
        }
    }
    Ok(())
}

fn ensure_env(root: &Path) -> io::Result<()> {
    let path = root.join(".env");
    if path.is_file() {
        return Ok(());
    }
    let example = fs::read(root.join(".env.example"))?;
    let mut file = OpenOptions::new().create_new(true).write(true).open(path)?;
    file.write_all(&example)
}

fn setup(
    mode: Mode,
    root: &Path,
    mut exec: impl FnMut(&str, &[&str]) -> Result<()>,
    platform: impl FnOnce() -> Result<()>,
) -> Result<()> {
    project(root)?;
    exec("bun", &["scripts/build/doctor.js"])?;
    platform()?;
    if mode == Mode::Check {
        return Ok(());
    }
    ensure_env(root).map_err(|e| format!("Cannot initialize .env: {e}"))?;
    exec("bun", &["install", "--frozen-lockfile"])?;
    if mode == Mode::Launch {
        exec("bun", &["run", "tauri", "dev"])?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let result = mode(&env::args().skip(1).collect::<Vec<_>>()).and_then(|mode| {
        if mode == Mode::Help {
            println!("Run from Studio root. --check verifies prerequisites. Default initializes .env and installs locked packages. --launch also opens Tauri.");
            return Ok(());
        }
        setup(mode, Path::new("."), run, platform::check)
    });
    if let Err(e) = result {
        eprintln!("[setup] {e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
#[cfg(test)]
mod tests;
