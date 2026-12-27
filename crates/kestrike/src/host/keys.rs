//! The clients' principal keys: the principal key file, one `<principal>=<64 hexadecimal digits>` line a principal,
//! read into owned keys that [`PrincipalKeys::with_view`] lends an owner as a [`Keys`] view at key epoch
//! [`EPOCH`].
//!
//! Invariants:
//!
//! - REFUSE-BEFORE-ACCESS: [`PrincipalKeys::load`] takes a path, the configuration's principals and its PUT grant
//!   and holds no disk, store or port, so each refusal returns before any device or store access.
//! - ONE-CONFIGURATION: [`PrincipalKeys::of`] takes the key file's path, the peers and the PUT grant from one
//!   configuration value, so a start that hands it the configuration it loaded hands the key source no peer
//!   and no grant that another configuration states. Every field of a configuration is public: that the value
//!   is the loaded configuration, unchanged, is the caller's to hold. [`PrincipalKeys::load`] takes the three
//!   apart and pairs nothing.
//! - KEYS-NOT-QUOTED: no refusal holds key text, and `Debug` prints no key byte. A refusal of the loader's own
//!   rules names a principal of the configuration or a line number: each line is judged by itself, from its
//!   bytes, and a line whose key is malformed, bytes that are no text among them, names its principal where
//!   the configuration holds that principal and its line number otherwise. A refusal of [`KeyRing::load`] or of
//!   the grant's load is carried as returned, and the ring's `Unknown` names a principal that stands in the key
//!   file alone.
//! - ONE-BODY-A-RULE: the rules over the peers are [`KeyRing::load`]'s and the rules over the PUT grant are
//!   `PutPermits::load`'s, the two loads an owner's start runs over the same view. The loader runs each once
//!   over a scratch budget it drops and restates neither, and [`PrincipalKeys::with_view`] is the one body
//!   that builds the view, for the loader's check and for the caller.
//! - READ-ONCE: the configuration file and the key file are each read once, at a start, the configuration first
//!   and then the key file its `keys` value names, and nothing else pairs the two. A writer therefore publishes
//!   a change of the keys at one point. It writes the whole new key file under a name no configuration has ever
//!   named, syncs that file and its directory, and then replaces the configuration, whose `keys` line names the
//!   new file: a synced file renamed into place, and its directory synced. It leaves the earlier key file as
//!   it stands while a start that read the earlier configuration can still open it. A start then reads one
//!   configuration beside the key file that configuration was written for, wherever its two reads fall, and a
//!   power loss leaves the earlier pair or the new one. A sync that fails means the change is not made. A
//!   directory sync that fails behind the configuration's rename leaves the publication unconfirmed, and both
//!   key files stay until recovery. A change of the configuration alone is that one replacement. The loader
//!   never removes a key file, and when an earlier key file may be removed is the writer's rule to state.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use super::config::{Config, FileError, lines_of, read, read_in};
use crate::bind::HeldDirectory;
use crate::net::{KEY_LEN, KeyEntry, KeyError, KeyRing, Keys, PutPermits};
use crate::storage::EngineBudget;

/// The key epoch a key file's keys load at.
pub const EPOCH: u32 = 1;

/// Why a principal key file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeysError {
    File(FileError),
    /// The line at this number, counted from 1, opens with no principal number and `=`, or holds a malformed
    /// key for a principal outside the configuration.
    Line(usize),
    /// The value of this principal of the configuration is not 64 hexadecimal digits.
    Malformed {
        principal: u32,
    },
    /// The key ring refused the peers and their keys: a principal with no key, with two, outside the
    /// configuration or configured as two peers, or a key two principals share. A configuration names at most
    /// [`CLIENTS_MAX`](super::config::CLIENTS_MAX) clients, so the ring's own bound on its peers is one no
    /// configuration's peers reach.
    Ring(KeyError),
    /// The PUT grant refused the configuration's `put` key: a principal that is no peer, or one listed twice.
    Put(KeyError),
}

/// The refusal as a sentence for a program's error stream. KEYS-NOT-QUOTED: the sentence holds fields of the
/// refusal alone, and no refusal holds key text.
impl fmt::Display for KeysError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(refused) => refused.fmt(f),
            Self::Line(line) => write!(
                f,
                "line {line} opens with no principal's number and `=`, or holds a malformed key for a principal \
                 the file is not read for"
            ),
            Self::Malformed { principal } => {
                write!(
                    f,
                    "the key of principal {principal} is not 64 hexadecimal digits"
                )
            }
            Self::Ring(KeyError::Missing { principal }) => {
                write!(f, "the file holds no line for principal {principal}")
            }
            Self::Ring(KeyError::Unknown { principal }) => write!(
                f,
                "the file holds a line for principal {principal}, which is none of the principals it is read for"
            ),
            Self::Ring(KeyError::Duplicate { principal }) => write!(
                f,
                "the file holds two lines for principal {principal}, or it is read for that principal twice"
            ),
            Self::Ring(KeyError::Shared { first, second }) => {
                write!(f, "principals {first} and {second} hold one key")
            }
            Self::Ring(other) => write!(f, "the key ring refuses the keys: {other:?}"),
            Self::Put(KeyError::Unknown { principal }) => write!(
                f,
                "the PUT grant names principal {principal}, which is none of the principals the file is read for"
            ),
            Self::Put(KeyError::Duplicate { principal }) => {
                write!(f, "the PUT grant names principal {principal} twice")
            }
            Self::Put(other) => write!(f, "the PUT grant is refused: {other:?}"),
        }
    }
}

/// The peers' principals in peer order, the principals granted PUT and the key file's keys, which
/// [`KeyRing::load`] and `PutPermits::load` accepted together.
pub struct PrincipalKeys {
    principals: Vec<u32>,
    put: Vec<u32>,
    keys: Vec<(u32, [u8; KEY_LEN])>,
}

impl std::fmt::Debug for PrincipalKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrincipalKeys")
            .field("principals", &self.principals)
            .field("put", &self.put)
            .finish_non_exhaustive()
    }
}

/// The key of 64 hexadecimal digits.
fn key(digits: &[u8]) -> Option<[u8; KEY_LEN]> {
    if digits.len() != 2 * KEY_LEN {
        return None;
    }
    let nibble = |digit: u8| char::from(digit).to_digit(16);
    let mut key = [0; KEY_LEN];
    for (byte, [high, low]) in key.iter_mut().zip(digits.as_chunks().0) {
        *byte = u8::try_from(nibble(*high)? << 4 | nibble(*low)?).ok()?;
    }
    Some(key)
}

impl PrincipalKeys {
    /// Reads the key file `config` names, for that configuration's own clients in peer order and its own PUT
    /// grant (ONE-CONFIGURATION). It pairs what `config` states: that the value is the loaded configuration,
    /// unchanged, is the caller's to hold.
    ///
    /// # Errors
    ///
    /// As [`load`](Self::load).
    pub fn of(config: &Config) -> Result<Self, KeysError> {
        let principals: Vec<u32> = (config.clients.iter())
            .map(|client| client.principal)
            .collect();
        Self::load(&config.keys, &principals, &config.put)
    }

    /// Reads the key file at the absolute `path` under the configuration file's rules, for the peers `principals`
    /// in peer order and the PUT grant `put`.
    ///
    /// # Errors
    ///
    /// In order: `File`; at the first offending line `Line`, or `Malformed` where the line's principal is one
    /// of `principals`; then `Ring` with the refusal of [`KeyRing::load`], and behind it `Put` with the refusal
    /// of `PutPermits::load`.
    pub fn load(path: &Path, principals: &[u32], put: &[u32]) -> Result<Self, KeysError> {
        Self::parsed(&read(path).map_err(KeysError::File)?, principals, put)
    }

    /// [`read_in`] resolves `name` relative to the directory the caller checked.
    pub(crate) fn load_in(
        directory: &HeldDirectory,
        name: &OsStr,
        principals: &[u32],
        put: &[u32],
    ) -> Result<Self, KeysError> {
        let bytes = read_in(directory, name).map_err(KeysError::File)?;
        Self::parsed(&bytes, principals, put)
    }

    /// The keys of a key file's `bytes` under the loader's rules over its lines, the ring's and the grant's:
    /// [`load`](Self::load) behind its read, which a writer of a key file runs over the bytes it is about to
    /// write.
    pub(super) fn parsed(bytes: &[u8], principals: &[u32], put: &[u32]) -> Result<Self, KeysError> {
        // One allocation holds the keys, so no outgrown buffer of key bytes is left behind.
        let mut keys = Vec::with_capacity(lines_of(bytes).count());
        for (at, line) in lines_of(bytes).enumerate() {
            let named = line.iter().position(|byte| *byte == b'=').and_then(|cut| {
                let principal: u32 = std::str::from_utf8(&line[..cut]).ok()?.parse().ok()?;
                Some((principal, &line[cut + 1..]))
            });
            let (principal, digits) = named.ok_or(KeysError::Line(at + 1))?;
            let Some(key) = key(digits) else {
                // A number that stands in the file alone is text of the file, and the line's number names it.
                return Err(match principals.contains(&principal) {
                    true => KeysError::Malformed { principal },
                    false => KeysError::Line(at + 1),
                });
            };
            keys.push((principal, key));
        }
        let loaded = Self {
            principals: principals.into(),
            put: put.into(),
            keys,
        };
        loaded.accepted()?;
        Ok(loaded)
    }

    /// Runs the two loads of an owner's start over the view, in that start's order, each charging a budget no
    /// caller keeps.
    fn accepted(&self) -> Result<(), KeysError> {
        self.with_view(|keys| {
            let mut scratch = EngineBudget::new(usize::MAX);
            let ring = KeyRing::load(keys.principals, keys.entries, keys.epoch, &mut scratch)
                .map_err(KeysError::Ring)?;
            PutPermits::load(&ring, keys.put, &mut scratch)
                .map(drop)
                .map_err(KeysError::Put)
        })
    }

    /// Lends `take` the view an owner's start takes: the peers in peer order, the file's keys at key epoch
    /// [`EPOCH`] and the PUT grant, as both loads accepted them.
    pub fn with_view<R>(&self, take: impl FnOnce(Keys<'_>) -> R) -> R {
        let entries: Vec<KeyEntry<'_>> = (self.keys.iter())
            .map(|(principal, key)| KeyEntry {
                principal: *principal,
                key,
            })
            .collect();
        take(Keys {
            principals: &self.principals,
            entries: &entries,
            epoch: EPOCH,
            put: &self.put,
        })
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
