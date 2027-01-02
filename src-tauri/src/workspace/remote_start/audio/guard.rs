//! Fixed architecture allowlist. Never derive executable paths from SSH output.
pub(super) fn image(architecture: &str) -> Result<&'static [u8], String> {
    #[cfg(windows)]
    match architecture {
        "aarch64" => Ok(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/audio-guard-aarch64"
        ))),
        "x86_64" => Ok(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/audio-guard-x86_64"
        ))),
        _ => Err("Unsupported robot microphone architecture.".into()),
    }
    #[cfg(not(windows))]
    {
        let _ = architecture;
        Err("Robot dictation is unavailable on this platform.".into())
    }
}

// Always run the bundled image in a private temporary directory. No SSH
// arguments come from the webview. Keep the binary separate from audio data.
pub(super) const COMMAND: &str = r#"set -eu
umask 077
d=$(mktemp -d)
trap 'rm -f "$d/guard"; rmdir "$d"' EXIT
uname -m
IFS= read -r n
case "$n" in *[!0-9]*|'') exit 1;; esac
[ "${#n}" = 8 ]
head -c "$n" > "$d/guard"
[ "$(wc -c < "$d/guard")" -eq "$n" ]
chmod 700 "$d/guard"
trap '' HUP
"$d/guard"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_architectures_can_select_a_watchdog() {
        for name in ["", "armv7l", "../aarch64", "x86_64\nextra"] {
            assert!(image(name).is_err());
        }
        #[cfg(windows)]
        for (name, machine) in [("aarch64", 183u16), ("x86_64", 62u16)] {
            let bytes = image(name).unwrap();
            assert_eq!(&bytes[..6], b"\x7fELF\x02\x01");
            assert_eq!(&bytes[18..20], &machine.to_le_bytes());
        }
        #[cfg(not(windows))]
        assert!(image("aarch64").is_err());
    }
}
