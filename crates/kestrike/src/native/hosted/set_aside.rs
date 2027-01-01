//! The end record of a start that is contained where it did not come up, set aside ahead of the start's first stage, so that nothing asks the allocator for it from the environment's probe to the park.
//!
//! Invariants owned by this module:
//!
//! - NOTHING IS ASKED OF THE ALLOCATOR BEHIND THE PROBE: the environment's probe turns the start's network function on, and from there until the function is shown stopped a refused allocation ends the process over a device that can still write the memory the process hands back. So whatever this record asks of the allocator, it asks in [`SetAside::over`], ahead of the start's first stage: the room for one record and a descriptor of the state directory. Behind the probe the value takes nothing and forms nothing as the start goes on, and [`SetAside::publish`] runs on the polling thread behind the containment's word to the starter and ahead of that thread's park with nothing asked: it borrows the counts from where the start's observer left them and writes them into the room.
//! - ONE FORMAT: the record is written through the one list of an end record's pairs ([`Pairs::each`]), which the starter's record is written through as well. The stage that refused and the stage held are formed by [`FailedAt`] and [`HeldAt`], which form them in the starter's record.
//! - THE COUNTS' LOCK IS GIVEN BACK AHEAD OF THE WRITE: the counts stand under a lock the starter's thread takes as well. [`SetAside::publish`] holds it while it writes the record into the room and gives it back ahead of the write's first step, so a step that waits on its file system waits without that mutex. The lock of the mappings' directory stays with the process throughout.
//! - NOTHING STANDS AHEAD OF THE CONTAINMENT: the value holds memory and one descriptor of the state directory. It makes no file and no name there, so a start that ends otherwise, and one whose process is ended ahead of its containment, leave the state directory as a start with no such value leaves it.

use std::io::Write;
use std::sync::Mutex;

use super::super::bringup::{self, ReleaseStage};
use super::runtime::Stage;
use super::{END, End, FailedAt, HeldAt, Pairs, RECORD_BYTES, Seen, shared};
use crate::bind::{HeldDirectory, Mappings};

/// The end record of one start, as far as it stands ahead of the start's first stage, with what its publication needs.
pub(super) struct SetAside {
    /// A descriptor of the start's state directory of the value's own: the polling thread publishes through it, and the starter's stands in the frames of another thread.
    state: HeldDirectory,
    /// The start as its end record holds it ahead of its first stage: what it is, its page size, its backing and its first count, with no stage named, not ready and every later count unread.
    end: End,
    /// The record's verdict by the end record's own rule, read ahead of the first stage: a start that is not ready and reads no third count meets no rule for 0, whatever stage refuses it and wherever its release is held.
    ok: bool,
    /// Room for one record of the most bytes a record holds.
    room: Box<[u8]>,
}

impl SetAside {
    /// The record of `end`, a start that names no stage yet, over `state`. `None` where `state` gives no second descriptor: such a start sets nothing aside and, contained, publishes no record.
    pub(super) fn over(state: &HeldDirectory, end: End) -> Option<Self> {
        let state = state.try_clone().ok()?;
        let room = usize::try_from(RECORD_BYTES).ok()?;
        let ok = end.ok();
        let room = vec![0; room].into_boxed_slice();
        Some(Self {
            state,
            end,
            ok,
            room,
        })
    }

    /// Forms the record of a start that `failed` refused and whose release is held at `held`, with the counts `seen` holds and `times` as the time of each stage that completed, and publishes it as the state directory's end record. Answers whether the record's publication is confirmed, as [`Mappings::write_bytes_unowned`] answers it: a record can stand under its name where the answer is `false`.
    ///
    /// NOTHING IS ASKED OF THE ALLOCATOR BEHIND THE PROBE: the pairs are written into the value's room from borrowed facts, and a record that passes the room is not published. THE COUNTS' LOCK IS GIVEN BACK AHEAD OF THE WRITE: the mutex of `seen` is held for the writing into the room alone.
    pub(super) fn publish(
        &mut self,
        seen: &Mutex<Seen>,
        failed: Stage,
        held: Option<ReleaseStage>,
        times: &[(bringup::Stage, u64)],
    ) -> bool {
        let room = self.room.len();
        let mut left = &mut self.room[..];
        let (failed, held) = (FailedAt(failed), HeldAt(held));
        let formed = {
            let seen = shared(seen);
            let view = seen.view.as_ref();
            let pairs = Pairs {
                failed: &failed,
                held: &held,
                arena: seen.arena.as_ref().map(Option::as_ref),
                environment: seen.environment.as_ref().map(Option::as_ref),
                second: seen.second.as_ref().map(Option::as_ref),
                view: view.map(|(view, count)| (*view, count.as_ref())),
                ..self.end.pairs(self.ok)
            };
            pairs.each(times, |key, value| writeln!(left, "{key}={value}"))
        };
        if formed.is_err() {
            return false;
        }
        let record = room - left.len();
        Mappings::write_bytes_unowned(&self.state, END.as_ref(), &self.room[..record])
    }
}
