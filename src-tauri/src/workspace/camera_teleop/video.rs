//! Optional, post-capture, frame-indexed review tracks. Never publish a partial set.
use std::{
    fs::{self, File},
    io,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub(super) struct Tracks {
    pub inputs: Vec<File>,
    scratch: tempfile::TempDir,
}
fn run(cmd: &mut Command, limit: Duration) -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status
                    .success()
                    .then(|| child.wait_with_output().ok().map(|o| o.stdout))
                    .flatten()
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
impl Tracks {
    pub fn new(root: &Path, views: &[&str]) -> io::Result<Self> {
        let scratch = tempfile::tempdir_in(root.parent().unwrap())?;
        let inputs = views
            .iter()
            .map(|v| File::create(scratch.path().join(v)))
            .collect::<io::Result<_>>()?;
        Ok(Self { inputs, scratch })
    }
    pub fn encode(self, root: &Path, views: &[&str], count: usize) -> Option<&'static str> {
        drop(self.inputs);
        let out = self.scratch.path().join("review");
        fs::create_dir(&out).ok()?;
        let deadline = Instant::now() + Duration::from_secs(300);
        for encoder in ["h264_nvenc", "h264_qsv", "h264_amf", "h264_videotoolbox"] {
            if views.iter().all(|v| {
                let path = out.join(format!("{v}.mp4"));
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    return false;
                };
                if run(
                    Command::new("ffmpeg")
                        .args([
                            "-nostdin",
                            "-v",
                            "error",
                            "-y",
                            "-f",
                            "mjpeg",
                            "-framerate",
                            "30",
                            "-i",
                        ])
                        .arg(self.scratch.path().join(v))
                        .args([
                            "-an",
                            "-c:v",
                            encoder,
                            "-pix_fmt",
                            "yuv420p",
                            "-bf",
                            "0",
                            "-g",
                            "30",
                            "-movflags",
                            "+faststart",
                        ])
                        .arg(&path),
                    left.min(Duration::from_secs(90)),
                )
                .is_none()
                {
                    return false;
                }
                run(
                    Command::new("ffprobe")
                        .args([
                            "-v",
                            "error",
                            "-select_streams",
                            "v:0",
                            "-count_packets",
                            "-show_entries",
                            "stream=nb_read_packets",
                            "-of",
                            "csv=p=0",
                        ])
                        .arg(&path),
                    Duration::from_secs(15),
                )
                .is_some_and(|b| String::from_utf8_lossy(&b).trim().parse() == Ok(count))
            }) {
                fs::rename(&out, root.join("review")).ok()?;
                return Some(encoder);
            }
        }
        None
    }
}
