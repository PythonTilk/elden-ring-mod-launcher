//! The session key: everything a friend needs to match your setup, as text.
//!
//! A key is self-contained, so no server is involved. It holds the co-op
//! password, so it should be treated like one.

use std::fmt;
use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ini::Setting;

const PREFIX: &str = "ERML1-";
/// Limits for keys from other people; real keys stay far below them.
const MAX_ENCODED_LEN: usize = 512 * 1024;
const MAX_DECODED_LEN: u64 = 4 * 1024 * 1024;
const MAX_MODS: usize = 500;
const MAX_NAME_LEN: usize = 200;
const CHECKSUM_LEN: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Fingerprint(pub [u8; 16]);

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModKind {
    SeamlessCoop,
    Randomizer,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedMod {
    /// Only for display and matching; never used as a path.
    pub name: String,
    pub kind: ModKind,
    pub nexus_id: Option<u32>,
    pub fingerprint: Fingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionKey {
    /// In load order.
    pub mods: Vec<SharedMod>,
    pub settings: Vec<Setting>,
    /// The text of a `.randomizeopt` file.
    pub randomizer: Option<String>,
    /// The game executable, to notice different game versions.
    pub game: Option<Fingerprint>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("this is not a session key. Keys start with {PREFIX}")]
    NotAKey,
    #[error("this key comes from a newer launcher. Update yours to use it")]
    NewerVersion,
    #[error("part of the key is missing or changed. Copy the whole key again")]
    Damaged,
}

impl SessionKey {
    pub fn encode(&self) -> String {
        let plain = postcard::to_stdvec(self).expect("a key contains only serializable data");
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        encoder
            .write_all(&plain)
            .expect("writing to a Vec cannot fail");
        let mut bytes = encoder.finish().expect("writing to a Vec cannot fail");
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn decode(text: &str) -> Result<Self, KeyError> {
        if text.len() > MAX_ENCODED_LEN {
            return Err(KeyError::Damaged);
        }
        // Chat apps wrap long lines and people paste keys inside code marks.
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '`')
            .collect();
        let Some(body) = compact.strip_prefix(PREFIX) else {
            let newer = compact
                .strip_prefix("ERML")
                .and_then(|rest| rest.split_once('-'))
                .is_some_and(|(version, _)| version.parse::<u32>().is_ok_and(|v| v > 1));
            return Err(if newer {
                KeyError::NewerVersion
            } else {
                KeyError::NotAKey
            });
        };
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| KeyError::Damaged)?;
        let (compressed, checksum) = bytes
            .split_last_chunk::<CHECKSUM_LEN>()
            .ok_or(KeyError::Damaged)?;
        if crc32fast::hash(compressed) != u32::from_le_bytes(*checksum) {
            return Err(KeyError::Damaged);
        }
        let mut plain = Vec::new();
        DeflateDecoder::new(compressed)
            .take(MAX_DECODED_LEN)
            .read_to_end(&mut plain)
            .map_err(|_| KeyError::Damaged)?;
        let key: Self = postcard::from_bytes(&plain).map_err(|_| KeyError::Damaged)?;
        key.validate()?;
        Ok(key)
    }

    /// A checksum proves the text is intact, not that it is well meant.
    fn validate(&self) -> Result<(), KeyError> {
        let clean = |text: &str| !text.chars().any(char::is_control);
        let mods_ok = self.mods.len() <= MAX_MODS
            && self
                .mods
                .iter()
                .all(|m| clean(&m.name) && m.name.len() <= MAX_NAME_LEN);
        let settings_ok = self
            .settings
            .iter()
            .all(|s| clean(&s.section) && clean(&s.key) && clean(&s.value));
        if mods_ok && settings_ok {
            Ok(())
        } else {
            Err(KeyError::Damaged)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sample() -> SessionKey {
        SessionKey {
            mods: vec![SharedMod {
                name: "Seamless Co-op".into(),
                kind: ModKind::SeamlessCoop,
                nexus_id: Some(510),
                fingerprint: Fingerprint([7; 16]),
            }],
            settings: vec![Setting {
                section: "PASSWORD".into(),
                key: "cooppassword".into(),
                value: "grüße".into(),
            }],
            randomizer: Some("Game: ER\n".into()),
            game: None,
        }
    }

    #[test]
    fn survives_a_chat_app() {
        let key = sample().encode();
        let (head, tail) = key.split_at(30);
        let pasted = format!("  ```\n{head}\r\n{tail}```\n");
        assert_eq!(SessionKey::decode(&pasted), Ok(sample()));
    }

    #[test]
    fn explains_what_is_wrong() {
        let key = sample().encode();
        assert_eq!(SessionKey::decode("hello"), Err(KeyError::NotAKey));
        assert_eq!(SessionKey::decode("ERML2-abc"), Err(KeyError::NewerVersion));
        assert_eq!(
            SessionKey::decode(&key[..key.len() - 3]),
            Err(KeyError::Damaged)
        );
        assert_eq!(SessionKey::decode(PREFIX), Err(KeyError::Damaged));
    }

    #[test]
    fn rejects_values_that_would_add_ini_lines() {
        let mut key = sample();
        key.settings[0].value = "x\n[SAVE]".into();
        assert_eq!(SessionKey::decode(&key.encode()), Err(KeyError::Damaged));
    }

    #[test]
    fn rejects_a_decompression_bomb() {
        let mut key = sample();
        key.randomizer = Some("a".repeat(5 * 1024 * 1024));
        let text = key.encode();
        assert!(text.len() < MAX_ENCODED_LEN);
        assert_eq!(SessionKey::decode(&text), Err(KeyError::Damaged));
    }

    proptest! {
        #[test]
        fn decoding_never_panics(text in "(ERML1-)?[ -~]{0,200}") {
            let _ = SessionKey::decode(&text);
        }

        #[test]
        fn round_trips(name in "[^\\p{Cc}]{0,40}", value in "[^\\p{Cc}]{0,40}") {
            let mut key = sample();
            key.mods[0].name = name;
            key.settings[0].value = value;
            prop_assert_eq!(SessionKey::decode(&key.encode()), Ok(key));
        }
    }
}
