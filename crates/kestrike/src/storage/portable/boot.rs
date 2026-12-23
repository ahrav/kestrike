//! The same-boot chain decides when a load restores a member's stored live deadline second in place of an absent portable pair.
//!
//! The live deadline is a whole second of `CLOCK_MONOTONIC`, which counts from the host's boot and stops during a suspend.
//!
//! - SAME-BOOT: a [`BootStamp`] vouches at a [`BootWitness`] when both name one host identity, one kernel boot identity and one hypervisor disruption marker, and the witness's lower bound on the boot offset, `CLOCK_BOOTTIME - CLOCK_MONOTONIC`, lies at or below the stamp's upper bound. A higher offset shows a suspend, and a changed marker shows a disruption of the guest's clocks.
//! - CHAIN: [`BootRule::of`] returns [`BootRule::NONE`] if `writers.void` is set or the direct predecessor `own - 2` lacks a stamp that passes SAME-BOOT. Otherwise, the predecessor stamp's `since` sets the floor. The rule admits every noted writer in `floor..own` if each has a stamp that passes SAME-BOOT with `since == floor`; otherwise it returns [`BootRule::NONE`]. A tenure stamps the floor as its `since` if its load admitted a session, and `own` otherwise.
//! - STABLE-OMISSION: If a load omits a noted writer in a session below `own`, that session lies below the tenure's `since`: the load either admits every noted writer in `floor..own` or admits none and the tenure stamps `own`. Each later tenure stamps a `since` at least as large as its predecessor's.
//!
//! [`BootRule::of`] admits a session only with a witness, with the predecessor's stamp, and with one stamp value for that session.
//!
//! SAME-BOOT rests on two assumptions: every suspend lasts longer than twice the reader's bracket limit, and the hypervisor changes its marker whenever it stops the guest's monotonic clock.

use crate::failover::records::MAX_CHAIN;

pub(crate) const HOST_LEN: usize = 32;
pub(crate) const BOOT_LEN: usize = 16;
/// [`BootStamp`] encodes the host and boot identities, followed by three little-endian `u64` fields: the marker, offset bound, and chain floor.
pub(crate) const STAMP_LEN: usize = HOST_LEN + BOOT_LEN + 24;

/// The host field contains 1 to 32 ASCII graphic bytes padded to 32 bytes with zeros. The kernel boot identifier contains at least one nonzero byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootIdentity {
    host: [u8; HOST_LEN],
    boot: [u8; BOOT_LEN],
}

impl BootIdentity {
    /// `host` is the host's identifier, 1 to 32 ASCII graphic bytes. `boot` is the kernel's boot identifier as text: 32 lowercase hexadecimal digits in groups of 8, 4, 4, 4 and 12 joined by hyphens, with at least one nonzero digit.
    ///
    /// Returns `None` for any other text.
    pub fn new(host: &str, boot: &str) -> Option<Self> {
        let name = host.as_bytes();
        if name.is_empty() || name.len() > HOST_LEN || !name.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        let mut identity = Self {
            host: [0; HOST_LEN],
            boot: boot_bytes(boot)?,
        };
        identity.host[..name.len()].copy_from_slice(name);
        Some(identity)
    }

    /// Admits stored bytes under the rules of [`new`](Self::new), with only zero bytes after the host's last byte.
    fn stored(host: [u8; HOST_LEN], boot: [u8; BOOT_LEN]) -> Option<Self> {
        let len = host.iter().position(|&byte| byte == 0).unwrap_or(HOST_LEN);
        let named = len > 0 && host[..len].iter().all(u8::is_ascii_graphic);
        let padded = host[len..].iter().all(|&byte| byte == 0);
        (named && padded && boot != [0; BOOT_LEN]).then_some(Self { host, boot })
    }
}

fn boot_bytes(text: &str) -> Option<[u8; BOOT_LEN]> {
    let text = text.as_bytes();
    if text.len() != 36 {
        return None;
    }
    let nibble = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0; BOOT_LEN];
    let mut digits = 0;
    for (at, &byte) in text.iter().enumerate() {
        if matches!(at, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
            continue;
        }
        bytes[digits / 2] |= nibble(byte)? << (4 * (1 - digits % 2));
        digits += 1;
    }
    (bytes != [0; BOOT_LEN]).then_some(bytes)
}

/// One observation of the running boot: its identity, the hypervisor's disruption marker, and the bounds `[low, high]` that one suspend bracket gives the boot offset, in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootWitness {
    identity: BootIdentity,
    marker: u64,
    offset: (u64, u64),
}

impl BootWitness {
    /// Returns `None` for reversed offset bounds.
    pub(crate) fn new(identity: BootIdentity, marker: u64, offset: (u64, u64)) -> Option<Self> {
        (offset.0 <= offset.1).then_some(Self {
            identity,
            marker,
            offset,
        })
    }
}

/// A tenure stores this witness beside its live seconds. `since` identifies the tenure's chain floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BootStamp {
    identity: BootIdentity,
    marker: u64,
    offset_high: u64,
    since: u64,
}

/// [`BootStamp::decode`] returns `MalformedStamp` for a nonzero stamp with an invalid identity or `since` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MalformedStamp;

impl BootStamp {
    pub(crate) fn of(witness: &BootWitness, since: u64) -> Self {
        Self {
            identity: witness.identity,
            marker: witness.marker,
            offset_high: witness.offset.1,
            since,
        }
    }

    pub(crate) fn encode(&self) -> [u8; STAMP_LEN] {
        let mut bytes = [0; STAMP_LEN];
        bytes[..HOST_LEN].copy_from_slice(&self.identity.host);
        bytes[HOST_LEN..HOST_LEN + BOOT_LEN].copy_from_slice(&self.identity.boot);
        let words = [self.marker, self.offset_high, self.since].map(u64::to_le_bytes);
        bytes[HOST_LEN + BOOT_LEN..].copy_from_slice(words.as_flattened());
        bytes
    }

    /// `stored` returns the encoded bytes only when [`decode`](Self::decode) recovers the same stamp for session `writer`; otherwise it returns `None`.
    pub(crate) fn stored(&self, writer: u64) -> Option<[u8; STAMP_LEN]> {
        let bytes = self.encode();
        (Self::decode(&bytes, writer) == Ok(Some(*self))).then_some(bytes)
    }

    /// Decodes the stamp stored by session `writer`. All-zero bytes decode to `Ok(None)`.
    ///
    /// # Errors
    ///
    /// For a nonzero stamp, `decode` returns `MalformedStamp` if the identity violates [`BootIdentity`]'s rules, `since` exceeds `writer`, their high 32 bits differ, or the low 32 bits of `since` are zero or odd.
    pub(crate) fn decode(
        bytes: &[u8; STAMP_LEN],
        writer: u64,
    ) -> Result<Option<Self>, MalformedStamp> {
        if bytes.iter().all(|&byte| byte == 0) {
            return Ok(None);
        }
        let (host, rest) = bytes.split_at(HOST_LEN);
        let (boot, words) = rest.split_at(BOOT_LEN);
        let word = |at: usize| {
            let mut word = [0; 8];
            word.copy_from_slice(&words[8 * at..8 * at + 8]);
            u64::from_le_bytes(word)
        };
        let identity = BootIdentity::stored(
            host.try_into().map_err(|_| MalformedStamp)?,
            boot.try_into().map_err(|_| MalformedStamp)?,
        )
        .ok_or(MalformedStamp)?;
        let since = word(2);
        let epoch = since as u32;
        if since > writer || since >> 32 != writer >> 32 || epoch == 0 || epoch % 2 == 1 {
            return Err(MalformedStamp);
        }
        Ok(Some(Self {
            identity,
            marker: word(0),
            offset_high: word(1),
            since,
        }))
    }

    fn vouches(&self, now: &BootWitness) -> bool {
        self.identity == now.identity
            && self.marker == now.marker
            && now.offset.0 <= self.offset_high
    }
}

/// The writer sessions whose live seconds one load restores (CHAIN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BootRule {
    checkpoint: u64,
    floor: u64,
    writers: [u64; MAX_CHAIN + 1],
    len: usize,
}

/// `Writers` retains a session's stamp only if every `note` call for that session supplies the same `Some(stamp)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Writers {
    rows: [(u64, Option<BootStamp>); MAX_CHAIN + 1],
    len: usize,
    void: bool,
}

impl Writers {
    pub(crate) fn of(checkpoint: u64, stamp: Option<BootStamp>) -> Self {
        let mut writers = Self::default();
        writers.note(checkpoint, stamp);
        writers
    }

    pub(crate) fn note(&mut self, session: u64, stamp: Option<BootStamp>) {
        let len = self.len;
        if let Some(row) = self.rows[..len].iter_mut().find(|row| row.0 == session) {
            if row.1 != stamp {
                row.1 = None;
            }
        } else if let Some(row) = self.rows.get_mut(len) {
            *row = (session, stamp);
            self.len += 1;
        } else {
            self.void = true;
        }
    }

    pub(crate) fn void(&mut self) {
        self.void = true;
    }

    fn rows(&self) -> &[(u64, Option<BootStamp>)] {
        &self.rows[..self.len]
    }
}

impl BootRule {
    pub(crate) const NONE: Self = Self {
        checkpoint: 0,
        floor: 0,
        writers: [0; MAX_CHAIN + 1],
        len: 0,
    };

    /// If `writers.void` is set or session `own - 2` lacks a stamp that vouches for `now`, `of` returns [`NONE`](Self::NONE). Otherwise, the predecessor stamp's `since` sets the floor. The rule admits every noted writer in `floor..own` if each has a stamp that vouches for `now` with `since == floor`; otherwise `of` returns [`NONE`](Self::NONE).
    pub(crate) fn of(own: u64, now: Option<&BootWitness>, writers: &Writers) -> Self {
        let Some(now) = now.filter(|_| !writers.void) else {
            return Self::NONE;
        };
        let vouching = |session: u64| {
            let (_, stamp) = (writers.rows().iter()).find(|row| row.0 == session)?;
            stamp.filter(|stamp| stamp.vouches(now))
        };
        let Some(floor) = own
            .checked_sub(2)
            .and_then(vouching)
            .map(|stamp| stamp.since)
        else {
            return Self::NONE;
        };
        let mut rule = Self {
            checkpoint: writers.rows().first().map_or(0, |row| row.0),
            floor,
            ..Self::NONE
        };
        for &(writer, _) in writers.rows() {
            if !(floor..own).contains(&writer) {
                continue;
            }
            if vouching(writer).is_none_or(|stamp| stamp.since != floor) {
                return Self::NONE;
            }
            rule.writers[rule.len] = writer;
            rule.len += 1;
        }
        rule
    }

    pub(crate) fn since(&self, own: u64) -> u64 {
        match self.len {
            0 => own,
            _ => self.floor,
        }
    }

    fn admits(&self, writer: u64) -> bool {
        self.writers[..self.len].contains(&writer)
    }

    pub(crate) fn covers(&self, writers: &Writers) -> bool {
        self.len > 0 && writers.rows().iter().all(|row| self.admits(row.0))
    }

    pub(crate) fn restores(&self, session: u64) -> bool {
        self.admits(session.max(self.checkpoint))
    }
}
