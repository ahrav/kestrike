//! [`Carried`] interprets an entry's twelve expiry bytes, a `u64` deadline field and a `u32` lifetime field, as a portable pair, a live deadline second, or neither.
//!
//! A nonzero deadline field identifies a portable pair. With a zero deadline field, a nonzero lifetime field holds a live deadline in seconds. Two zero fields encode `Neither`.
//!
//! [`Carried::stored`] encodes a pair and a live deadline supplied separately.

use super::pair::PortableExpiry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carried {
    Pair(PortableExpiry),
    /// `Live` carries a deadline in whole seconds.
    Live(u32),
    Neither,
}

impl Carried {
    pub(crate) fn of((deadline_ns, lifetime_ms): (u64, u32)) -> Self {
        match (deadline_ns, lifetime_ms) {
            (0, 0) => Self::Neither,
            (0, live_s) => Self::Live(live_s),
            _ => Self::Pair(PortableExpiry {
                deadline_ns,
                lifetime_ms,
            }),
        }
    }

    /// `stored` uses `live_s` only when `pair` is `(0, 0)`. For nonzero `lifetime_ms`, it encodes `(0, lifetime_ms)` as `(1, lifetime_ms)` so `of` reads it as `Pair`.
    pub(crate) fn stored(pair: (u64, u32), live_s: u32) -> (u64, u32) {
        match pair {
            (0, 0) => (0, live_s),
            (0, lifetime_ms) => (1, lifetime_ms),
            pair => pair,
        }
    }

    pub(crate) fn pair(self) -> PortableExpiry {
        match self {
            Self::Pair(pair) => pair,
            Self::Live(_) | Self::Neither => PortableExpiry::ABSENT,
        }
    }
}
