use super::super::AiModelDownloadStatus;
use super::{AiModelDownloadControl, Entry};
use std::{
    future::Future,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(1);
const CANCELLED: &str = "Model download cancelled.";

#[derive(Default)]
pub(in super::super) struct Progress {
    pub(super) total: u64,
    downloaded: u64,
    file: String,
    file_size: u64,
    file_done: u64,
    speed: u64,
    stalled: u64,
}

impl Progress {
    pub(in super::super) fn apply(&self, status: &mut AiModelDownloadStatus) {
        status.status = if self.stalled >= 30 {
            "stalled"
        } else {
            "downloading"
        }
        .into();
        status.message = None;
        status.total_bytes = Some(self.total);
        status.downloaded_bytes = Some(self.downloaded);
        status.progress =
            Some(((self.downloaded as u128 * 100 / self.total.max(1) as u128).min(99)) as u8);
        status.speed_bps = Some(self.speed);
        status.stall_seconds = self.stalled;
        status.current_file = (!self.file.is_empty()).then(|| self.file.clone());
        status.current_file_total_bytes = Some(self.file_size);
        status.current_file_bytes = Some(self.file_done);
        status.updated_at_epoch_ms = chrono::Utc::now().timestamp_millis();
    }
}

pub(super) struct Transfer<'a> {
    pub progress: Progress,
    control: &'a AiModelDownloadControl,
    emit: &'a dyn Fn(&Progress),
    last: Instant,
    changed: Instant,
    network: u64,
}

impl<'a> Transfer<'a> {
    pub fn new(control: &'a AiModelDownloadControl, emit: &'a dyn Fn(&Progress)) -> Self {
        Self {
            progress: Progress::default(),
            control,
            emit,
            last: Instant::now(),
            changed: Instant::now(),
            network: 0,
        }
    }
    pub fn start(&mut self, entry: &Entry) {
        self.progress.file.clone_from(&entry.rfilename);
        self.progress.file_size = entry.size;
        self.progress.file_done = 0;
        if self.progress.downloaded == 0 {
            self.report();
        }
    }

    pub fn check(&self) -> Result<(), String> {
        if self.control.cancel_requested.load(Ordering::Acquire) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }

    pub fn report(&mut self) {
        let now = Instant::now();
        self.progress.speed =
            (self.network as f64 / (now - self.last).as_secs_f64().max(0.001)) as u64;
        self.progress.stalled = (now - self.changed).as_secs();
        self.network = 0;
        self.last = now;
        (self.emit)(&self.progress);
    }

    pub fn advance(&mut self, count: u64, network: bool) {
        self.progress.downloaded += count;
        self.progress.file_done += count;
        if network {
            self.network += count;
        }
        self.changed = Instant::now();
        if self.last.elapsed() >= TICK {
            self.report();
        }
    }

    pub fn restart(&mut self) {
        self.progress.downloaded -= self.progress.file_done;
        self.progress.file_done = 0;
    }

    // Preserve each request future across heartbeats. Cancellation also
    // interrupts a stalled server before its read timeout elapses.
    pub async fn wait<T>(
        &mut self,
        future: impl Future<Output = reqwest::Result<T>>,
    ) -> Result<T, String> {
        self.check()?;
        tokio::pin!(future);
        loop {
            tokio::select! {
                biased;
                _ = self.control.wake.notified() => return Err(CANCELLED.into()),
                response = &mut future => return response.map_err(|e| e.without_url().to_string()),
                _ = tokio::time::sleep_until((self.last + TICK).into()) => self.report(),
            }
        }
    }
}
