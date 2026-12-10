//! [`PermissionLevel`]: when the assistant asks.

use serde::{Deserialize, Serialize};

/// The global permission level. `Automatic` is the default for new and
/// existing users (see `grants::parse_store` for the one-shot migration).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionLevel {
    /// Reads and browses without asking; asks before anything that changes
    /// something.
    Ask,
    /// Works on its own inside the user's folders; asks before deleting,
    /// moving, sharing, sending or publishing, and after reading outside
    /// content in the current task.
    #[default]
    Automatic,
    /// Does everything without asking. Signing in, paying and the local
    /// network still ask.
    Full,
}

impl PermissionLevel {
    /// The wire name (the one `Serialize` writes).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Automatic => "automatic",
            Self::Full => "full",
        }
    }

    /// Every level, in order.
    pub const ALL: [Self; 3] = [Self::Ask, Self::Automatic, Self::Full];

    /// The level whose wire name is exactly `name`. Pure.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.as_str() == name)
    }

    /// Parse the IPC string form. Strict: anything else is refused, never
    /// mapped to a level.
    pub fn parse(raw: &str) -> Result<Self, String> {
        Self::from_name(raw.trim()).ok_or_else(|| {
            format!("unknown permission level {raw:?} (expected ask, automatic or full)")
        })
    }
}

impl<'de> Deserialize<'de> for PermissionLevel {
    /// Tolerant on read: a value this version does not know (one a newer
    /// version wrote, or a corrupt one) loads as `Ask` (fail closed)
    /// instead of failing the whole store.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = serde_json::Value::deserialize(deserializer)?;
        Ok(raw.as_str().and_then(Self::from_name).unwrap_or(Self::Ask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_round_trip_and_parse_strictly() {
        for level in [
            PermissionLevel::Ask,
            PermissionLevel::Automatic,
            PermissionLevel::Full,
        ] {
            let json = serde_json::to_string(&level).expect("json");
            assert_eq!(json, format!("\"{}\"", level.as_str()));
            assert_eq!(
                serde_json::from_str::<PermissionLevel>(&json).expect("read"),
                level
            );
            assert_eq!(
                PermissionLevel::parse(level.as_str()).expect("parse"),
                level
            );
        }
        assert_eq!(PermissionLevel::default(), PermissionLevel::Automatic);
        for bad in ["", "allow", "FULL", "yolo"] {
            assert!(PermissionLevel::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_unknown_stored_value_loads_as_ask() {
        for raw in [r#""yolo""#, r#""FULL""#, "3", "null", "{}"] {
            assert_eq!(
                serde_json::from_str::<PermissionLevel>(raw).expect("read"),
                PermissionLevel::Ask,
                "{raw}"
            );
        }
    }
}
