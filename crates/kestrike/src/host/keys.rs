//! The clients' principal keys: the principal key file, one `<principal>=<64 hexadecimal digits>` line a principal,
//! read into owned keys that [`PrincipalKeys::with_view`] lends an owner as a [`Keys`] view at key epoch
//! [`EPOCH`].
//!
//! Invariants:
//!
//! - REFUSE-BEFORE-ACCESS: [`PrincipalKeys::load`] takes a path, the configuration's principals and its PUT grant
//!   and holds no disk, store or port, so each refusal returns before any device or store access.
//! - KEYS-NOT-QUOTED: a refusal names a principal or a line number and holds no key text, and `Debug` prints no
//!   key byte.
//! - ONE-BODY-A-RULE: the rules over the peers are [`KeyRing::load`]'s and the rules over the PUT grant are
//!   `PutPermits::load`'s, the two loads an owner's start runs over the same view. The loader runs each once
//!   over a scratch budget it drops and restates neither, and [`PrincipalKeys::with_view`] is the one body
//!   that builds the view, for the loader's check and for the caller.

use std::path::Path;

use super::config::{FileError, read};
use crate::net::{KEY_LEN, KeyEntry, KeyError, KeyRing, Keys, PutPermits};
use crate::storage::EngineBudget;

/// The key epoch a key file's keys load at.
pub const EPOCH: u32 = 1;

/// Why a principal key file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysError {
    File(FileError),
    /// The line at this number, counted from 1, opens with no principal number and `=`.
    Line(usize),
    /// The principal's value is not 64 hexadecimal digits.
    Malformed {
        principal: u32,
    },
    /// The key ring refused the peers and their keys: a principal with no key, with two, outside the
    /// configuration or configured as two peers, a key two principals share, or more than 65,535 peers.
    Ring(KeyError),
    /// The PUT grant refused the configuration's `put` key: a principal that is no peer, or one listed twice.
    Put(KeyError),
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
fn key(digits: &str) -> Option<[u8; KEY_LEN]> {
    let digits = digits.as_bytes();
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
    /// Reads the key file at the absolute `path` under the configuration file's rules, for the peers `principals`
    /// in peer order and the PUT grant `put`.
    ///
    /// # Errors
    ///
    /// In order: `File`; at the first offending line `Line` or `Malformed`; then `Ring` with the refusal of
    /// [`KeyRing::load`], and behind it `Put` with the refusal of `PutPermits::load`.
    pub fn load(path: &Path, principals: &[u32], put: &[u32]) -> Result<Self, KeysError> {
        let text = read(path).map_err(KeysError::File)?;
        // One allocation holds the keys, so no outgrown buffer of key bytes is left behind.
        let mut keys = Vec::with_capacity(text.lines().count());
        for (at, line) in text.lines().enumerate() {
            let named = line
                .split_once('=')
                .and_then(|(principal, digits)| Some((principal.parse().ok()?, digits)));
            let (principal, digits) = named.ok_or(KeysError::Line(at + 1))?;
            keys.push((
                principal,
                key(digits).ok_or(KeysError::Malformed { principal })?,
            ));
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
