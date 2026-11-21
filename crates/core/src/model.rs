//! Domain types shared by every layer.

use crate::Error;

/// Primary key of a row in `assets`.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct AssetId(pub i64);

/// Primary key of a row in `files`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct FileId(pub i64);

/// Primary key of a row in `roots`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct RootId(pub i64);

/// A 32-byte BLAKE3 content hash.
pub type ContentHash = [u8; 32];

/// Lowercase hex of a content hash (used for cache file names).
pub fn hash_hex(hash: &ContentHash) -> String {
    use std::fmt::Write;
    hash.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Defines a fieldless enum stored in SQLite as TEXT, with `as_str` and `FromStr`.
/// The strings must match the CHECK constraints in `migrations/`.
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }

        impl std::str::FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self, Error> {
                match s {
                    $($text => Ok($name::$variant),)+
                    _ => Err(Error::Parse { what: stringify!($name), value: s.to_owned() }),
                }
            }
        }
    };
}

text_enum! {
    /// Role of an indexed folder.
    RootKind { Inbox => "inbox", Library => "library", Trash => "trash" }
}

text_enum! {
    /// What a file contributes to its asset.
    FileRole { Primary => "primary", Raw => "raw", Video => "video", Sidecar => "sidecar" }
}

text_enum! {
    /// The triage verdict for an asset.
    DecisionState { Undecided => "undecided", Keep => "keep", Reject => "reject" }
}

text_enum! {
    /// Where an asset's capture time came from, from most to least trustworthy.
    TimeSource { Metadata => "metadata", Filename => "filename", Mtime => "mtime" }
}

text_enum! {
    /// Whether a file is present on disk (as of the last scan).
    FileState { Present => "present", Missing => "missing" }
}

/// What a file *is* (as opposed to [`FileRole`], what it *does* within its asset).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// A normal image: JPEG, HEIF, PNG, …
    Still,
    /// Camera RAW.
    Raw,
    Video,
    /// XMP sidecar.
    Sidecar,
}

text_enum! {
    /// Why assets were grouped together.
    GroupKind { Duplicate => "duplicate", Burst => "burst", Similar => "similar" }
}

// Written by hand because `text_enum!` has no syntax for marking a `#[default]` variant.
#[allow(clippy::derivable_impls)]
impl Default for DecisionState {
    fn default() -> Self {
        DecisionState::Undecided
    }
}

/// Current decision for one asset (mirrors a `decisions` row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Decision {
    pub state: DecisionState,
    /// Chosen as the best of its group.
    pub picked: bool,
    /// 1–5 stars, optional.
    pub rating: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_enums_round_trip() {
        for &s in DecisionState::ALL {
            assert_eq!(s.as_str().parse::<DecisionState>().unwrap(), s);
        }
        for &k in GroupKind::ALL {
            assert_eq!(k.as_str().parse::<GroupKind>().unwrap(), k);
        }
        assert!("maybe".parse::<DecisionState>().is_err());
    }
}
