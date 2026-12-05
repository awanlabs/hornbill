//! In-process state for resumable uploads.
//!
//! - A per-upload async mutex serialises PATCH requests, so two requests can
//!   never append to the same staged file at once. This assumes one API
//!   replica (true for now); several replicas would need a distributed lock.
//! - A running sha256 per upload, fed as chunks arrive, so finishing a large
//!   upload doesn't have to re-read it. If the process restarted mid-upload
//!   the hasher is missing, and finalize re-hashes the file instead.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hornbill_core::UploadId;
use sha2::{Digest, Sha256};

#[derive(Debug, Default)]
pub struct UploadRegistry {
    sessions: Mutex<HashMap<UploadId, Arc<tokio::sync::Mutex<UploadSession>>>>,
}

/// Mutable state of one upload, held under its lock.
#[derive(Debug, Default)]
pub struct UploadSession {
    hasher: Option<Sha256>,
    /// How many bytes `hasher` has seen. Only valid while it equals the
    /// upload's `received_bytes`.
    hashed_bytes: i64,
}

impl UploadSession {
    /// Called before appending at `offset`: keeps the running hash only if it
    /// covers exactly the bytes already received.
    pub fn prepare(&mut self, offset: i64) {
        if offset == 0 {
            self.hasher = Some(Sha256::new());
            self.hashed_bytes = 0;
        } else if self.hashed_bytes != offset {
            self.hasher = None;
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        if let Some(hasher) = &mut self.hasher {
            hasher.update(bytes);
            self.hashed_bytes += i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        }
    }

    /// The finished digest as lowercase hex, if the running hash covers all
    /// `length` bytes.
    pub fn finish(&mut self, length: i64) -> Option<String> {
        if self.hashed_bytes != length {
            return None;
        }
        self.hasher.take().map(|hasher| to_hex(&hasher.finalize()))
    }
}

impl UploadRegistry {
    /// The session for `id`, created on first use.
    pub fn session(&self, id: UploadId) -> Arc<tokio::sync::Mutex<UploadSession>> {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(sessions.entry(id).or_default())
    }

    pub fn remove(&self, id: UploadId) {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&id);
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn running_hash_across_chunks() {
        let mut session = UploadSession::default();
        session.prepare(0);
        session.update(b"a");
        session.prepare(1);
        session.update(b"bc");
        assert_eq!(session.finish(3).as_deref(), Some(ABC_SHA256));
    }

    #[test]
    fn gap_invalidates_the_running_hash() {
        let mut session = UploadSession::default();
        // e.g. the process restarted after 1 byte: the next PATCH starts at 1
        // but this fresh session has hashed nothing.
        session.prepare(1);
        session.update(b"bc");
        assert_eq!(session.finish(3), None, "falls back to re-hashing the file");
    }
}
