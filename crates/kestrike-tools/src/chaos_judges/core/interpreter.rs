//! The frozen judge scripts ran under Python 3.9.25, whose interpreter raises `MemoryError`
//! where the system refuses it memory. The script's `main` catches that exception around the
//! ledger's read and the family's decision, and each other `MemoryError` ends the interpreter
//! with a traceback on standard error and exit 1.
//!
//! The judge tool reserves for a file's read the count of bytes the script's read asks for,
//! and a refusal of that reservation takes the script's path for the stage of the read. The
//! tool's parsed form of an evidence document has a size of its own. Where the system refuses
//! the memory for that form, the evidence's reader records it with [`exhaust`], and the
//! judgement reads the record with [`exhausted`] and ends as the script ends at a
//! `MemoryError` outside its handler.

use std::cell::Cell;

thread_local! {
    /// `EXHAUSTED` is true if [`exhaust`] has recorded a system refusal of a reservation on
    /// this thread since the last [`exhausted`].
    static EXHAUSTED: Cell<bool> = const { Cell::new(false) };
}

/// `exhaust` records that the system refused the calling thread the memory for the parsed
/// form of an evidence document.
pub fn exhaust() {
    EXHAUSTED.with(|held| held.set(true));
}

/// `exhausted` returns true if [`exhaust`] has recorded a refusal on the calling thread since
/// the last call, and ends that record.
pub fn exhausted() -> bool {
    EXHAUSTED.with(|held| held.replace(false))
}

#[cfg(test)]
#[path = "interpreter_tests.rs"]
mod tests;
