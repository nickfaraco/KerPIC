//! Domain types shared by every layer.

use crate::Error;

/// Primary key of a row in `assets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(pub i64);

/// Defines a fieldless enum stored in SQLite as TEXT, with `as_str` and `FromStr`.
/// The strings must match the CHECK constraints in `migrations/0001_init.sql`.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
