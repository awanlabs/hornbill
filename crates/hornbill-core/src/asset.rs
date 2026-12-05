use serde::{Deserialize, Serialize};

/// What kind of media an asset is. Derived from the upload's MIME type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "asset_kind", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Video,
    Image,
    Audio,
}

impl AssetKind {
    /// The kind for a MIME type, or `None` if Hornbill does not accept it.
    #[must_use]
    pub fn from_mime(mime: &str) -> Option<Self> {
        let top = mime.split('/').next()?.trim().to_ascii_lowercase();
        match top.as_str() {
            "video" => Some(Self::Video),
            "image" => Some(Self::Image),
            "audio" => Some(Self::Audio),
            _ => None,
        }
    }
}

/// Where an asset is in its processing lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "sqlx", derive(sqlx::Type))]
#[cfg_attr(
    feature = "sqlx",
    sqlx(type_name = "asset_status", rename_all = "lowercase")
)]
#[serde(rename_all = "lowercase")]
pub enum AssetStatus {
    /// Uploaded; probe/proxies not done yet.
    Processing,
    /// Metadata known; ready to use.
    Ready,
    /// Processing failed permanently (see the asset's `error`).
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_from_mime() {
        assert_eq!(AssetKind::from_mime("video/mp4"), Some(AssetKind::Video));
        assert_eq!(AssetKind::from_mime("Image/HEIC"), Some(AssetKind::Image));
        assert_eq!(AssetKind::from_mime("audio/mpeg"), Some(AssetKind::Audio));
        assert_eq!(AssetKind::from_mime("application/pdf"), None);
        assert_eq!(AssetKind::from_mime(""), None);
    }
}
