//! Download a pinned Hugging Face snapshot without a Python runtime. Path
//! validation and hashing happen before any final file is replaced.
mod files;
mod progress;
#[cfg(test)]
mod tests;
use super::AiModelDownloadControl;
pub(super) use files::safe_component;
use files::{ensure_dir, safe_file, Writer};
use progress::{Progress, Transfer};
use reqwest::{header, Client, RequestBuilder, StatusCode, Url};
use serde::Deserialize;
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

const INVALID: &str = "Invalid Hugging Face repository metadata.";
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct Model {
    sha: String,
    siblings: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    rfilename: String,
    size: u64,
    #[serde(rename = "blobId")]
    blob_id: Option<String>,
    lfs: Option<Lfs>,
}

#[derive(Deserialize)]
struct Lfs {
    sha256: String,
}

fn enabled(key: &str) -> bool {
    env::var(key).is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_uppercase().as_str(),
            "1" | "ON" | "TRUE" | "YES"
        )
    })
}

fn token() -> Option<String> {
    if enabled("HF_HUB_DISABLE_IMPLICIT_TOKEN") {
        return None;
    }
    for key in ["HF_TOKEN", "HUGGING_FACE_HUB_TOKEN"] {
        if let Ok(value) = env::var(key) {
            if !value.trim().is_empty() {
                return Some(value.trim().to_owned());
            }
        }
    }
    let path = env::var_os("HF_TOKEN_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            let home = env::var_os("HF_HOME").map(PathBuf::from).or_else(|| {
                let cache = env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| dirs::home_dir().map(|p| p.join(".cache")))?;
                Some(cache.join("huggingface"))
            })?;
            Some(home.join("token"))
        })?;
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

struct Hub {
    base: Url,
    client: Client,
    token: Option<String>,
}

pub(super) async fn run(
    repo: &str,
    cache: &Path,
    target: &Path,
    control: &AiModelDownloadControl,
    emit: impl Fn(&Progress),
) -> Result<(), String> {
    if enabled("HF_HUB_OFFLINE") {
        return Err("Hugging Face downloads are disabled by HF_HUB_OFFLINE.".into());
    }
    let hub = Hub {
        base: Url::parse("https://huggingface.co/").unwrap(),
        client: Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(120))
            .referer(false)
            .build()
            .map_err(|_| "Unable to initialize model downloads.")?,
        token: token(),
    };
    hub.download(repo, cache, target, &mut Transfer::new(control, &emit))
        .await
}

impl Hub {
    fn get(&self, url: Url) -> RequestBuilder {
        // Only first-party URLs are constructed here. Reqwest strips
        // Authorization when following a cross-host redirect to blob storage.
        let request = self
            .client
            .get(url)
            .header(header::ACCEPT_ENCODING, "identity");
        if let Some(token) = &self.token {
            request.bearer_auth(token)
        } else {
            request
        }
    }

    async fn download(
        &self,
        repo: &str,
        cache: &Path,
        target: &Path,
        transfer: &mut Transfer<'_>,
    ) -> Result<(), String> {
        transfer.check()?;
        let metadata = self
            .base
            .join(&format!("api/models/{repo}?blobs=true"))
            .map_err(|_| INVALID)?;
        let mut response = transfer
            .wait(self.get(metadata).send())
            .await?
            .error_for_status()
            .map_err(|e| e.without_url().to_string())?;
        let mut bytes = Vec::new();
        while let Some(chunk) = transfer.wait(response.chunk()).await? {
            if bytes.len() + chunk.len() > LIMIT {
                return Err(INVALID.into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut model: Model = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if model.sha.len() != 40
            || !model.sha.bytes().all(|c| c.is_ascii_hexdigit())
            || model.siblings.is_empty()
        {
            return Err(INVALID.into());
        }
        let mut names = HashSet::new();
        for entry in &model.siblings {
            if !entry.rfilename.split('/').all(safe_component)
                || !names.insert(entry.rfilename.to_lowercase())
            {
                return Err(INVALID.into());
            }
            entry.digest()?;
            transfer.progress.total = transfer
                .progress
                .total
                .checked_add(entry.size)
                .ok_or(INVALID)?;
        }
        fs::create_dir_all(cache).map_err(files::io_error)?;
        ensure_dir(cache)?;
        let mut directory = cache.to_owned();
        for part in target.strip_prefix(cache).map_err(|_| INVALID)?.iter() {
            if !safe_component(part.to_str().ok_or(INVALID)?) {
                return Err(INVALID.into());
            }
            directory.push(part);
            ensure_dir(&directory)?;
        }
        // Publish discovery markers last, after weights and ancillary files.
        model
            .siblings
            .sort_by_key(|f| f.rfilename.rsplit('/').next() == Some("config.json"));
        for entry in &model.siblings {
            transfer.start(entry);
            let dest = safe_file(target, &entry.rfilename)?;
            let mut url = self
                .base
                .join(&format!("{repo}/resolve/{}/", model.sha))
                .map_err(|_| INVALID)?;
            url.path_segments_mut()
                .map_err(|_| INVALID)?
                .pop_if_empty()
                .extend(entry.rfilename.split('/'));
            let Some(mut writer) = Writer::open(&dest, entry, &url, transfer)? else {
                continue;
            };
            if writer.len < entry.size {
                let result = self.stream(url, entry, &mut writer, transfer).await;
                if let Err(err) = result {
                    writer.keep_partial()?;
                    return Err(err);
                }
            }
            transfer.check()?;
            writer.publish(entry, &dest)?;
        }
        transfer.report();
        Ok(())
    }

    async fn stream(
        &self,
        url: Url,
        entry: &Entry,
        writer: &mut Writer,
        transfer: &mut Transfer<'_>,
    ) -> Result<(), String> {
        let mut request = self.get(url);
        if writer.len > 0 {
            request = request.header(header::RANGE, format!("bytes={}-", writer.len));
        }
        let mut response = transfer
            .wait(request.send())
            .await?
            .error_for_status()
            .map_err(|e| e.without_url().to_string())?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT => {
                let range = format!("bytes {}-{}/{}", writer.len, entry.size - 1, entry.size);
                if response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    != Some(&range)
                {
                    return Err("Incorrect range returned for model download.".into());
                }
            }
            StatusCode::OK if writer.len > 0 => writer.restart(entry, transfer)?,
            StatusCode::OK => (),
            _ => return Err("Unexpected model download response.".into()),
        }
        while let Some(chunk) = transfer.wait(response.chunk()).await? {
            if chunk.len() as u64 > entry.size - writer.len {
                return Err("Model file larger than expected.".into());
            }
            writer.write(&chunk)?;
            transfer.advance(chunk.len() as u64, true);
        }
        if writer.len != entry.size {
            return Err("Incomplete model download. Retry to resume.".into());
        }
        Ok(())
    }
}
