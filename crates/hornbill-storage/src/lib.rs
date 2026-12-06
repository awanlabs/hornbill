//! Where Hornbill keeps bytes.
//!
//! Postgres stores **relative** paths ([`RelPath`]); bytes live under a
//! storage root (a PVC today, S3 later behind the same [`Storage`] trait).
//! Originals are content-addressed, so identical uploads deduplicate:
//!
//! ```text
//! library/{owner}/{checksum[0:2]}/{checksum}.{ext}
//! ```

use std::fmt;
use std::future::Future;
use std::path::{Component, Path, PathBuf};

use hornbill_core::UserId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("invalid storage path {path:?}: {reason}")]
    InvalidPath { path: String, reason: &'static str },
    #[error("invalid checksum {0:?}: expected 64 lowercase hex characters (sha256)")]
    InvalidChecksum(String),
    #[error("invalid file extension {0:?}")]
    InvalidExtension(String),
    #[error("{path}: {source}")]
    Io {
        path: RelPath,
        #[source]
        source: std::io::Error,
    },
}

/// A path relative to the storage root. Never absolute, never escapes the
/// root, always `/`-separated. This is what goes in the database.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

impl RelPath {
    pub fn new(path: impl Into<String>) -> Result<Self, StorageError> {
        let path = path.into();
        let invalid = |reason| StorageError::InvalidPath {
            path: path.clone(),
            reason,
        };
        if path.is_empty() {
            return Err(invalid("empty"));
        }
        if path.contains('\\') {
            return Err(invalid("backslashes are not allowed"));
        }
        if path.starts_with('/') {
            return Err(invalid("must be relative"));
        }
        // Check raw segments: `Path::components` silently drops interior `.`.
        for segment in path.split('/') {
            match segment {
                "" => return Err(invalid("empty path segment")),
                "." | ".." => return Err(invalid("`.` and `..` segments are not allowed")),
                _ => {}
            }
        }
        if !Path::new(&path)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(invalid("only plain path segments are allowed"));
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A sha256 digest as 64 lowercase hex characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Checksum(String);

impl Checksum {
    pub fn parse(hex: &str) -> Result<Self, StorageError> {
        let valid = hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if valid {
            Ok(Self(hex.to_owned()))
        } else {
            Err(StorageError::InvalidChecksum(hex.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where an original upload lives: `library/{owner}/{cc}/{checksum}.{ext}`.
pub fn content_path(
    owner: UserId,
    checksum: &Checksum,
    extension: &str,
) -> Result<RelPath, StorageError> {
    let ext_ok = !extension.is_empty()
        && extension.len() <= 10
        && extension
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if !ext_ok {
        return Err(StorageError::InvalidExtension(extension.to_owned()));
    }
    let hex = checksum.as_str();
    RelPath::new(format!("library/{owner}/{}/{hex}.{extension}", &hex[..2]))
}

/// File extension for an upload: from the filename if it looks sane,
/// otherwise from the MIME type, otherwise `bin`. Always lowercase
/// alphanumeric, so it is valid for [`content_path`].
#[must_use]
pub fn extension_for(filename: &str, mime: &str) -> String {
    let valid = |ext: &str| {
        !ext.is_empty() && ext.len() <= 10 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    if let Some((_, ext)) = filename.rsplit_once('.') {
        let ext = ext.to_ascii_lowercase();
        if valid(&ext) {
            return ext;
        }
    }
    let from_mime = match mime.to_ascii_lowercase().as_str() {
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/heic" => "heic",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" => "ogg",
        _ => "bin",
    };
    from_mime.to_owned()
}

/// Where a resumable upload's bytes are staged until it completes. Under the
/// storage root, so finishing it is a rename on the same filesystem.
pub fn staging_path(upload_id: impl fmt::Display) -> Result<RelPath, StorageError> {
    RelPath::new(format!("uploads/{upload_id}"))
}

/// Where a finished export is stored: `exports/{export_id}.mp4`.
pub fn export_path(export_id: impl fmt::Display) -> Result<RelPath, StorageError> {
    RelPath::new(format!("exports/{export_id}.mp4"))
}

/// The audio uploaded for a transcription: `transcriptions/{id}.wav`.
pub fn transcription_audio_path(id: impl fmt::Display) -> Result<RelPath, StorageError> {
    RelPath::new(format!("transcriptions/{id}.wav"))
}

/// Scratch file the render worker encodes into before the export is
/// published with [`Storage::ingest`].
pub fn export_staging_path(export_id: impl fmt::Display) -> Result<RelPath, StorageError> {
    RelPath::new(format!("exports/.staging/{export_id}.mp4"))
}

/// Byte storage keyed by [`RelPath`].
pub trait Storage: Send + Sync {
    /// Write `bytes` atomically (readers never see a partial file).
    fn write(
        &self,
        path: &RelPath,
        bytes: &[u8],
    ) -> impl Future<Output = Result<(), StorageError>> + Send;
    fn read(&self, path: &RelPath) -> impl Future<Output = Result<Vec<u8>, StorageError>> + Send;
    fn exists(&self, path: &RelPath) -> impl Future<Output = Result<bool, StorageError>> + Send;
    /// Delete; deleting a missing file is not an error.
    fn delete(&self, path: &RelPath) -> impl Future<Output = Result<(), StorageError>> + Send;
    /// Move a fully written local file (e.g. a finished upload) to `dest`.
    /// The source is gone afterwards. Overwrites `dest` if it exists.
    fn ingest(
        &self,
        source: &Path,
        dest: &RelPath,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;
}

/// [`Storage`] on a local directory (a Kubernetes PVC in production).
#[derive(Debug, Clone)]
pub struct LocalFs {
    root: PathBuf,
}

impl LocalFs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The absolute path, for tools that need a file (ffmpeg, ffprobe).
    #[must_use]
    pub fn absolute(&self, path: &RelPath) -> PathBuf {
        self.root.join(path.as_str())
    }

    fn io(path: &RelPath) -> impl FnOnce(std::io::Error) -> StorageError + '_ {
        move |source| StorageError::Io {
            path: path.clone(),
            source,
        }
    }
}

impl Storage for LocalFs {
    async fn write(&self, path: &RelPath, bytes: &[u8]) -> Result<(), StorageError> {
        let target = self.absolute(path);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(Self::io(path))?;
        }
        let mut tmp_name = target.file_name().unwrap_or_default().to_os_string();
        tmp_name.push(format!(".tmp-{}", std::process::id()));
        let tmp = target.with_file_name(tmp_name);
        tokio::fs::write(&tmp, bytes)
            .await
            .map_err(Self::io(path))?;
        tokio::fs::rename(&tmp, &target)
            .await
            .map_err(Self::io(path))
    }

    async fn read(&self, path: &RelPath) -> Result<Vec<u8>, StorageError> {
        tokio::fs::read(self.absolute(path))
            .await
            .map_err(Self::io(path))
    }

    async fn exists(&self, path: &RelPath) -> Result<bool, StorageError> {
        tokio::fs::try_exists(self.absolute(path))
            .await
            .map_err(Self::io(path))
    }

    async fn ingest(&self, source: &Path, dest: &RelPath) -> Result<(), StorageError> {
        let target = self.absolute(dest);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(Self::io(dest))?;
        }
        // Same filesystem (the normal case: staging lives under the root):
        // an atomic rename. Otherwise copy, then remove the source.
        if tokio::fs::rename(source, &target).await.is_err() {
            tokio::fs::copy(source, &target)
                .await
                .map_err(Self::io(dest))?;
            tokio::fs::remove_file(source)
                .await
                .map_err(Self::io(dest))?;
        }
        Ok(())
    }

    async fn delete(&self, path: &RelPath) -> Result<(), StorageError> {
        match tokio::fs::remove_file(self.absolute(path)).await {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(Self::io(path)(err)),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn content_paths_are_relative_and_sharded() {
        let owner = UserId::generate();
        let path = content_path(owner, &Checksum::parse(SHA).unwrap(), "mp4").unwrap();
        assert_eq!(path.as_str(), format!("library/{owner}/9f/{SHA}.mp4"));
    }

    #[test]
    fn rejects_paths_that_escape_the_root() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a/./b",
            "a//b",
            "a\\b",
            "a/",
        ] {
            assert!(RelPath::new(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(RelPath::new("library/u/ab/file.mp4").is_ok());
    }

    #[test]
    fn validates_checksum_and_extension() {
        assert!(Checksum::parse(&SHA.to_uppercase()).is_err());
        assert!(Checksum::parse("abc").is_err());
        let sum = Checksum::parse(SHA).unwrap();
        for bad in ["", "MP4", "m/p4", "toolongextension"] {
            assert!(
                content_path(UserId::generate(), &sum, bad).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn extensions_come_from_filename_then_mime() {
        assert_eq!(extension_for("Beach Trip.MOV", "video/quicktime"), "mov");
        assert_eq!(extension_for("no-extension", "video/mp4"), "mp4");
        assert_eq!(extension_for("weird.ex/t", "image/png"), "png");
        assert_eq!(extension_for("archive", "application/zip"), "bin");
        assert_eq!(staging_path("abc").unwrap().as_str(), "uploads/abc");
    }

    #[tokio::test]
    async fn ingest_moves_a_staged_file_into_place() {
        let dir = tempfile::tempdir().unwrap();
        let fs = LocalFs::new(dir.path());
        let staged = fs.absolute(&staging_path("u1").unwrap());
        tokio::fs::create_dir_all(staged.parent().unwrap())
            .await
            .unwrap();
        tokio::fs::write(&staged, b"video bytes").await.unwrap();

        let dest = RelPath::new("library/u/ab/abc.mp4").unwrap();
        fs.ingest(&staged, &dest).await.unwrap();
        assert_eq!(fs.read(&dest).await.unwrap(), b"video bytes");
        assert!(!staged.exists(), "source removed");
    }

    #[tokio::test]
    async fn local_fs_write_read_delete() {
        let dir = tempfile::tempdir().unwrap();
        let fs = LocalFs::new(dir.path());
        let path = RelPath::new("library/u/ab/clip.mp4").unwrap();

        assert!(!fs.exists(&path).await.unwrap());
        fs.write(&path, b"bytes").await.unwrap();
        assert_eq!(fs.read(&path).await.unwrap(), b"bytes");
        assert!(fs.absolute(&path).starts_with(dir.path()));

        fs.delete(&path).await.unwrap();
        fs.delete(&path).await.unwrap(); // idempotent
        assert!(!fs.exists(&path).await.unwrap());
    }
}
