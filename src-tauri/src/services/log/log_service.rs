use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct LogService;

impl LogService {
    const DEFAULT_MAX_BYTES: u64 = 5 * 1024 * 1024;
    const DEFAULT_MAX_FILES: usize = 5;

    /// Open a log file with append mode, creating directories if necessary
    fn open_log_file(file_path: &str) -> Result<File, String> {
        let path = Path::new(file_path);

        // Create parent directories if they don't exist
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create log directory: {}", e))?;
        }

        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("Failed to open log file: {}", e))
    }

    pub fn write_log_line(file_path: &str, format_prefix: Option<&str>, line: &str) {
        if Self::should_rotate(file_path) {
            if let Err(e) = Self::rotate_log_files(file_path) {
                eprintln!("Failed to rotate log file {}: {}", file_path, e);
            }
        }

        let mut file = match Self::open_log_file(file_path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("Failed to open log file {}: {}", file_path, e);
                return;
            }
        };

        let timestamp = Self::get_timestamp();
        let formatted = if let Some(prefix) = format_prefix {
            format!("{} [{}] {}\n", timestamp, prefix, line)
        } else {
            format!("{} {}\n", timestamp, line)
        };

        if let Err(e) = file.write_all(formatted.as_bytes()) {
            eprintln!("Failed to write to log file {}: {}", file_path, e);
        }
    }

    fn should_rotate(file_path: &str) -> bool {
        let max_bytes = Self::max_bytes();
        let path = Path::new(file_path);
        match std::fs::metadata(path) {
            Ok(meta) => meta.len() >= max_bytes,
            Err(_) => false,
        }
    }

    fn rotate_log_files(file_path: &str) -> Result<(), String> {
        let max_files = Self::max_files();
        if max_files == 0 {
            return Ok(());
        }

        let base = PathBuf::from(file_path);
        let oldest = Self::rotated_path(&base, max_files);
        if oldest.exists() {
            std::fs::remove_file(&oldest)
                .map_err(|e| format!("Failed to remove old log file {:?}: {}", oldest, e))?;
        }

        for idx in (1..max_files).rev() {
            let src = Self::rotated_path(&base, idx);
            let dst = Self::rotated_path(&base, idx + 1);
            if src.exists() {
                std::fs::rename(&src, &dst)
                    .map_err(|e| format!("Failed to rotate log file {:?}: {}", src, e))?;
            }
        }

        if base.exists() {
            let first = Self::rotated_path(&base, 1);
            std::fs::rename(&base, &first)
                .map_err(|e| format!("Failed to rotate log file {:?}: {}", base, e))?;
        }

        Ok(())
    }

    fn rotated_path(base: &Path, index: usize) -> PathBuf {
        PathBuf::from(format!("{}.{}", base.to_string_lossy(), index))
    }

    fn max_bytes() -> u64 {
        std::env::var("SOURCCEY_LOG_MAX_BYTES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(Self::DEFAULT_MAX_BYTES)
    }

    fn max_files() -> usize {
        std::env::var("SOURCCEY_LOG_MAX_FILES")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(Self::DEFAULT_MAX_FILES)
    }

    /// Get current timestamp in a readable format
    fn get_timestamp() -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();

        let secs = now.as_secs();
        let millis = now.subsec_millis();

        // Format as YYYY-MM-DD HH:MM:SS.mmm
        let datetime = chrono::DateTime::from_timestamp(secs as i64, 0).unwrap_or_default();

        format!("{}.{:03}", datetime.format("%Y-%m-%d %H:%M:%S"), millis)
    }

    fn parse_timestamp_ms(line: &str) -> Option<i64> {
        if line.len() < 23 {
            return None;
        }

        let date_part = line.get(0..19)?;
        let dot = line.get(19..20)?;
        let millis_part = line.get(20..23)?;
        if dot != "." {
            return None;
        }

        let dt = chrono::NaiveDateTime::parse_from_str(date_part, "%Y-%m-%d %H:%M:%S").ok()?;
        let millis: i64 = millis_part.parse::<i64>().ok()?;
        Some(dt.and_utc().timestamp_millis() + millis)
    }

    pub fn read_log_tail(file_path: &str, max_lines: usize) -> Result<Vec<String>, String> {
        if max_lines == 0 {
            return Ok(Vec::new());
        }

        let path = Path::new(file_path);
        if !path.exists() {
            return Ok(Vec::new());
        }

        let file = File::open(path).map_err(|e| format!("Failed to open log file: {}", e))?;
        let reader = BufReader::new(file);
        let mut lines = VecDeque::with_capacity(max_lines);

        for line in reader.lines() {
            let line = line.map_err(|e| format!("Failed to read log file: {}", e))?;
            if lines.len() == max_lines {
                lines.pop_front();
            }
            lines.push_back(line);
        }

        Ok(lines.into_iter().collect())
    }

    pub fn clear_log_dir(log_dir: &Path) -> Result<usize, String> {
        if !log_dir.exists() {
            return Ok(0);
        }

        let mut removed = 0usize;
        for entry in
            std::fs::read_dir(log_dir).map_err(|e| format!("Failed to read log dir: {}", e))?
        {
            let entry = entry.map_err(|e| format!("Failed to read log dir entry: {}", e))?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }

            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if !file_name.ends_with(".log") && !file_name.contains(".log.") {
                continue;
            }

            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }

        Ok(removed)
    }

    pub fn read_log_tail_all(
        log_dir: &Path,
        max_lines_total: usize,
        max_lines_per_file: usize,
    ) -> Result<Vec<String>, String> {
        if max_lines_total == 0 || max_lines_per_file == 0 {
            return Ok(Vec::new());
        }

        if !log_dir.exists() {
            return Ok(Vec::new());
        }

        let mut entries: Vec<(i64, usize, String)> = Vec::new();
        let mut order: usize = 0;

        for entry in
            std::fs::read_dir(log_dir).map_err(|e| format!("Failed to read log dir: {}", e))?
        {
            let entry = entry.map_err(|e| format!("Failed to read log dir entry: {}", e))?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }

            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if !file_name.contains(".log") {
                continue;
            }

            let tail = Self::read_log_tail(path.to_string_lossy().as_ref(), max_lines_per_file)?;
            for line in tail {
                let ts = Self::parse_timestamp_ms(&line).unwrap_or(i64::MIN);
                entries.push((ts, order, line));
                order += 1;
            }
        }

        entries.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

        let start = entries.len().saturating_sub(max_lines_total);
        let mut combined = Vec::with_capacity(entries.len().saturating_sub(start));
        for (_, _, line) in entries.into_iter().skip(start) {
            combined.push(line);
        }

        Ok(combined)
    }
}
