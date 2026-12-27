//! The record generations as a dictionary column: one 2-byte code for each slot, and each session the codes name
//! held once.
//!
//! A slot's record generation is the session of the tenure that wrote its record. The slots of one storage name
//! few sessions: the attached tenure's, and those of the earlier tenures whose records a warm load restored. So
//! the column holds a code for each slot and the 8 bytes of a session once, in the name its code indexes.
//!
//! Invariants owned by this module:
//!
//! - NAMES-ONLY-GROW: name 0 holds zero, the absent session, for the storage's whole life, and a name that holds a
//!   session keeps it. A name takes its session in one compare-exchange from zero, and a writer scans the names
//!   from 1 and takes the first that holds its session or that its exchange wins, so two lanes that name one
//!   session at once leave it under one code.
//! - NAMED-BEFORE-CODED: a writer stores a slot's code behind its name's session, which its own exchange stored
//!   or its own load read. A reader that holds a right on the slot loads the code and then the name behind the
//!   release that published the slot, so it reads the session the writer named: the writer's load of a name
//!   another lane stored precedes that release, and a later load of one atomic reads no earlier store.
//! - BOUNDED: a storage of `O` slots holds [`session_names`]`(O)` names, laid out and zeroed at initialization. A
//!   session that finds no name is refused to its caller, which stores no code for it.

use std::ops::Range;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};

use super::super::prefetch::hint_read;

/// The most names one storage holds, name 0 among them. A restorable record's portable lifetime is at most
/// `u32::MAX` milliseconds, under 50 days, so a load meets `SESSION_NAMES - 1` sessions or more only behind a new
/// tenure every 18 minutes of those days, each with a record still held.
pub(crate) const SESSION_NAMES: usize = 4096;

/// The names of a storage of `slots` slots: name 0, one for the tenure that binds, and one for each slot a load can
/// restore under a session of its own, up to [`SESSION_NAMES`].
pub(crate) fn session_names(slots: usize) -> usize {
    slots.saturating_add(2).min(SESSION_NAMES)
}

/// Every slot's record generation: the slots' codes and the names they index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Generations<'a> {
    codes: &'a [AtomicU16],
    names: &'a [AtomicU64],
}

impl<'a> Generations<'a> {
    /// The column over one code for each slot and the storage's names.
    pub(super) fn over(codes: &'a [AtomicU16], names: &'a [AtomicU64]) -> Self {
        Self { codes, names }
    }

    /// The codes of the slots in `range`, over the same names.
    pub(super) fn part(&self, range: Range<usize>) -> Self {
        Self {
            codes: &self.codes[range],
            names: self.names,
        }
    }

    /// `slot`'s record generation, the session that wrote its record, or zero for a slot that names none. Reads
    /// load it without the gate.
    ///
    /// # Panics
    ///
    /// When `slot` lies outside the column or its code names no name of the storage, which no store of this
    /// module leaves.
    #[inline(always)]
    pub(crate) fn session(&self, slot: usize) -> u64 {
        let code = self.codes[slot].load(Ordering::Relaxed);
        self.names[usize::from(code)].load(Ordering::Relaxed)
    }

    /// Hints the cache line of `slot`'s code for a read. Wrapping arithmetic forms the address and the hint alone
    /// receives it, so every `slot` is accepted.
    #[inline(always)]
    pub(crate) fn hint_read(&self, slot: usize) {
        hint_read(self.codes.as_ptr().wrapping_add(slot).cast());
    }

    /// The code of `session`, which takes the first free name when no name holds it, or `None` when every name
    /// holds another session. `last` is the caller's own memo of the code it named last: a call that names the
    /// same session again reads that one name, and every other call leaves its code there.
    #[inline(always)]
    pub(super) fn name(&self, session: u64, last: &mut u16) -> Option<u16> {
        if self.names[usize::from(*last)].load(Ordering::Relaxed) == session {
            return Some(*last);
        }
        self.scan(session).inspect(|&code| *last = code)
    }

    #[cold]
    #[inline(never)]
    fn scan(&self, session: u64) -> Option<u16> {
        if session == 0 {
            return Some(0);
        }
        (1_u16..).zip(&self.names[1..]).find_map(|(code, name)| {
            let held = match name.load(Ordering::Relaxed) {
                0 => name
                    .compare_exchange(0, session, Ordering::Relaxed, Ordering::Relaxed)
                    .map_or_else(|held| held, |_| session),
                held => held,
            };
            (held == session).then_some(code)
        })
    }

    /// Stores `code`, a value [`name`](Self::name) returned or zero, as `slot`'s.
    #[inline(always)]
    pub(super) fn set(&self, slot: usize, code: u16) {
        self.codes[slot].store(code, Ordering::Relaxed);
    }

    /// `slot`'s code, for a case that reads where a hint lands.
    #[cfg(test)]
    pub(crate) fn code(&self, slot: usize) -> &AtomicU16 {
        &self.codes[slot]
    }

    /// Stores `session` as `slot`'s record generation, for a case that plants one.
    ///
    /// # Panics
    ///
    /// When every name holds another session.
    #[cfg(test)]
    pub(crate) fn plant(&self, slot: usize, session: u64) {
        let code = self.name(session, &mut 0).expect(NAMES_SPENT);
        self.set(slot, code);
    }
}

/// Panic message of a bind whose session finds no name: a bind names its storage's one attached tenure, or in a
/// test build the sessions its cases plant.
pub(crate) const NAMES_SPENT: &str = "a bind names a session beyond the storage's session names";

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
