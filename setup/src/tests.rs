use super::*;
struct Project(std::path::PathBuf);
impl Project {
    fn new(tag: &str) -> Self {
        let root = env::temp_dir().join(format!("studio-setup-{}-{tag}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for name in [
            "package.json",
            "bun.lock",
            "src-tauri/Cargo.toml",
            "scripts/build/doctor.js",
            ".env.example",
        ] {
            let p = root.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "example").unwrap();
        }
        Self(root)
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
#[test]
fn flags() {
    assert_eq!(mode(&[]), Ok(Mode::Install));
    for (arg, expected) in [
        ("--launch", Mode::Launch),
        ("--check", Mode::Check),
        ("-h", Mode::Help),
    ] {
        assert_eq!(mode(&[arg.into()]), Ok(expected))
    }
    assert!(mode(&["--check".into(), "--launch".into()]).is_err());
    assert!(mode(&["--unknown".into()]).is_err());
}
#[test]
fn install_and_launch() {
    let root = Project::new("launch");
    let mut log = vec![];
    setup(
        Mode::Launch,
        &root.0,
        |tool, args| {
            log.push(format!("{tool} {}", args.join(" ")));
            Ok(())
        },
        || Ok(()),
    )
    .unwrap();
    assert_eq!(
        log,
        [
            "bun scripts/build/doctor.js",
            "bun install --frozen-lockfile",
            "bun run tauri dev"
        ]
    );
    assert_eq!(fs::read_to_string(root.0.join(".env")).unwrap(), "example");
}
#[test]
fn preserve_existing_credentials() {
    let root = Project::new("env");
    fs::write(root.0.join(".env"), "custom").unwrap();
    fs::remove_file(root.0.join(".env.example")).unwrap();
    setup(
        Mode::Install,
        &root.0,
        |_, args| {
            assert_ne!(args[0], "run");
            Ok(())
        },
        || Ok(()),
    )
    .unwrap();
    assert_eq!(fs::read_to_string(root.0.join(".env")).unwrap(), "custom");
}
#[test]
fn check_never_installs_or_writes() {
    let root = Project::new("check");
    setup(
        Mode::Check,
        &root.0,
        |_, args| {
            assert_eq!(args, ["scripts/build/doctor.js"]);
            Ok(())
        },
        || Ok(()),
    )
    .unwrap();
    assert!(!root.0.join(".env").exists());
}
#[test]
fn fail_before_install() {
    let root = Project::new("prereqs");
    assert!(setup(
        Mode::Launch,
        &root.0,
        |_, _| Err("tools".into()),
        || panic!()
    )
    .is_err());
    assert!(setup(
        Mode::Launch,
        &root.0,
        |_, _| Ok(()),
        || Err("platform".into())
    )
    .is_err());
    assert!(!root.0.join(".env").exists());
    fs::remove_file(root.0.join(".env.example")).unwrap();
    assert!(ensure_env(&root.0).is_err());
    fs::remove_file(root.0.join("bun.lock")).unwrap();
    assert!(setup(Mode::Launch, &root.0, |_, _| panic!(), || panic!()).is_err());
}
#[test]
fn install_failure_cancels_launch() {
    let root = Project::new("fail");
    assert!(setup(
        Mode::Launch,
        &root.0,
        |_, args| match args[0] {
            "install" => Err("install".into()),
            "run" => panic!(),
            _ => Ok(()),
        },
        || Ok(())
    )
    .is_err());
}
