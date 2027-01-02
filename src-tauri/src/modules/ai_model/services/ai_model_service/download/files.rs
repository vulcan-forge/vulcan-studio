//! Only write through new private files. Previously cached files, including
//! untrusted partial downloads, are read-only until an atomic replacement.
use super::{Entry, Transfer, INVALID};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const UNSAFE: &str = "Unsafe path in model cache.";
pub(super) fn io_error(error: io::Error) -> String {
    format!("Model cache: {error}")
}

pub(in super::super) fn safe_component(s: &str) -> bool {
    let base = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !s.is_empty()
        && s.len() <= 255
        && !s.ends_with(['.', ' '])
        && !s
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && !matches!(
            base.as_str(),
            "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            base.strip_prefix(p)
                .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
        })
        && !s.eq_ignore_ascii_case(".git")
        && !s.to_ascii_lowercase().starts_with(".vulcan-")
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(e)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(UNSAFE.into());
        }
    }
    if m.is_symlink() {
        return Err(UNSAFE.into());
    }
    Ok(Some(m))
}

pub(super) fn ensure_dir(path: &Path) -> Result<(), String> {
    match metadata(path)? {
        Some(m) if m.is_dir() => Ok(()),
        None => fs::create_dir(path).map_err(io_error),
        _ => Err(UNSAFE.into()),
    }
}

fn length(path: &Path) -> Result<Option<u64>, String> {
    match metadata(path)? {
        Some(m) if m.is_file() => Ok(Some(m.len())),
        None => Ok(None),
        _ => Err(UNSAFE.into()),
    }
}

pub(super) fn safe_file(root: &Path, name: &str) -> Result<PathBuf, String> {
    let mut path = root.to_owned();
    let mut components = name.split('/').peekable();
    while let Some(part) = components.next() {
        if !safe_component(part) {
            return Err(UNSAFE.into());
        }
        path.push(part);
        if components.peek().is_some() {
            ensure_dir(&path)?;
        }
    }
    Ok(path)
}

enum Hash {
    Git(Sha1),
    Lfs(Sha256),
}
impl Hash {
    fn new(entry: &Entry) -> Self {
        if entry.lfs.is_some() {
            Self::Lfs(Sha256::new())
        } else {
            Self::Git(Sha1::new().chain_update(format!("blob {}\0", entry.size)))
        }
    }
    fn update(&mut self, block: &[u8]) {
        match self {
            Self::Git(h) => h.update(block),
            Self::Lfs(h) => h.update(block),
        }
    }
    fn finish(self) -> String {
        match self {
            Self::Git(h) => format!("{:x}", h.finalize()),
            Self::Lfs(h) => format!("{:x}", h.finalize()),
        }
    }
}

impl Entry {
    pub(super) fn digest(&self) -> Result<&str, String> {
        let (digest, len) = match &self.lfs {
            Some(info) => (info.sha256.as_str(), 64),
            None => (self.blob_id.as_deref().ok_or(INVALID)?, 40),
        };
        if digest.len() != len || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(INVALID.into());
        }
        Ok(digest)
    }
}

fn read(
    path: &Path,
    transfer: &mut Transfer<'_>,
    mut consume: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut input = File::open(path).map_err(io_error)?;
    let mut block = vec![0; 256 * 1024];
    loop {
        transfer.check()?;
        let count = input.read(&mut block).map_err(io_error)?;
        if count == 0 {
            break;
        }
        consume(&block[..count])?;
        transfer.advance(count as u64, false);
    }
    Ok(())
}

pub(super) struct Writer {
    tmp: NamedTempFile,
    hash: Hash,
    partial: PathBuf,
    pub len: u64,
}

impl Writer {
    pub fn open(
        dest: &Path,
        entry: &Entry,
        url: &reqwest::Url,
        transfer: &mut Transfer<'_>,
    ) -> Result<Option<Self>, String> {
        let parent = dest.parent().ok_or(UNSAFE)?;
        let id = Sha256::digest(url.as_str().as_bytes());
        let partial = parent.join(format!(".vulcan-{id:x}.partial"));
        if length(dest)? == Some(entry.size) {
            let mut hash = Hash::new(entry);
            read(dest, transfer, |bytes| {
                hash.update(bytes);
                Ok(())
            })?;
            if hash.finish().eq_ignore_ascii_case(entry.digest()?) {
                return Ok(None);
            }
            transfer.restart();
        }
        let mut writer = Self {
            tmp: NamedTempFile::new_in(parent).map_err(io_error)?,
            hash: Hash::new(entry),
            partial: partial.clone(),
            len: 0,
        };
        if length(&partial)?.is_some_and(|n| n > 0 && n <= entry.size) {
            read(&partial, transfer, |bytes| writer.write(bytes))?;
            if writer.len > entry.size {
                return Err(UNSAFE.into());
            }
        }
        Ok(Some(writer))
    }

    pub fn restart(&mut self, entry: &Entry, transfer: &mut Transfer<'_>) -> Result<(), String> {
        self.tmp.as_file().set_len(0).map_err(io_error)?;
        self.tmp.rewind().map_err(io_error)?;
        self.hash = Hash::new(entry);
        self.len = 0;
        transfer.restart();
        Ok(())
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.tmp.write_all(bytes).map_err(io_error)?;
        self.hash.update(bytes);
        self.len += bytes.len() as u64;
        Ok(())
    }

    pub fn keep_partial(self) -> Result<(), String> {
        if self.len > 0 {
            self.tmp
                .persist(&self.partial)
                .map_err(|e| io_error(e.error))?;
        }
        Ok(())
    }

    pub fn publish(self, entry: &Entry, dest: &Path) -> Result<(), String> {
        if self.len != entry.size || !self.hash.finish().eq_ignore_ascii_case(entry.digest()?) {
            let _ = fs::remove_file(self.partial);
            return Err(format!(
                "Model file failed verification: {}",
                entry.rfilename
            ));
        }
        self.tmp.as_file().sync_all().map_err(io_error)?;
        self.tmp.persist(dest).map_err(|e| io_error(e.error))?;
        let _ = fs::remove_file(self.partial);
        Ok(())
    }
}
