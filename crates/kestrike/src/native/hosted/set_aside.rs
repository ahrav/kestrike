//! The end record of a start that is contained where it did not come up, set aside ahead of the asking that start owes its network function, so that its publication asks the allocator for nothing.
//!
//! Invariants owned by this module:
//!
//! - NOTHING IS ASKED OF THE ALLOCATOR BEHIND THE NOTICE: [`SetAside::publish`] runs on the polling thread between the containment's notice and that thread's park, with the start's network function in reach of memory the process hands back at its exit. A refused allocation ends a Rust process, and the park is there to keep this one. So the record is formed in room the value was made with, from bytes it formed where the allocator could still be asked, and is published through [`Mappings::write_bytes_unowned`], which asks for nothing either. A record that passes the room, and a step of the write that fails, lose the record and nothing else.
//! - ONE FORMAT: every pair of the record but three is formed by the parts of [`End::record`] itself, where the allocator may be asked: at the value's making, ahead of the start's first stage, and behind each count the start's observer reads, each of which stands ahead of the asking. The three formed in place are the stage that refused and the stage held, by the words the end record of a start that returns is formed by ([`FailedAt`], [`HeldAt`]), and the stages' times, under the key the record's own writer gives each ([`TimeOf`]). The verdict is formed ahead as well: a start that read no third count meets no rule for 0 whatever stage refused it and wherever its release is held, so the verdict waits for neither stage, and the record's reader holds it to the pairs it reads.
//! - NOTHING STANDS AHEAD OF THE CONTAINMENT: the value holds memory and one descriptor of the state directory. It makes no file and no name there, so a start that ends otherwise, and one whose process is ended ahead of its containment, leave the state directory as a start with no such value leaves it.

use std::io::Write;

use super::super::bringup::{self, ReleaseStage};
use super::runtime::Stage;
use super::{END, End, FailedAt, HeldAt, RECORD_BYTES, Record, Seen, TimeOf};
use crate::bind::{HeldDirectory, Mappings};

/// The end record of one start, as far as it stands while the start names no stage, with what its publication needs.
pub(super) struct SetAside {
    /// A descriptor of the start's state directory of the value's own: the polling thread publishes through it, and the starter's stands in the frames of another thread.
    state: HeldDirectory,
    /// The start as its end record holds it, with no stage named, not ready and with no third count; its other counts are the ones its observer has read.
    end: End,
    /// The record's bytes ahead of the word of the stage that refused: its first pairs and `failed=`.
    opening: String,
    /// The record's bytes between the word of the stage held and the stages' times: the line feed of that pair, then the page size, the backing and the counts.
    counts: String,
    /// The record's last pair, its verdict.
    verdict: String,
    /// Room for one record of the most bytes a record holds.
    room: Box<[u8]>,
}

impl SetAside {
    /// The record of `end`, a start that names no stage yet, over `state`. `None` where `state` gives no second descriptor: such a start sets nothing aside and, contained, publishes no record.
    pub(super) fn over(state: &HeldDirectory, end: End) -> Option<Self> {
        let state = state.try_clone().ok()?;
        let room = usize::try_from(RECORD_BYTES).ok()?;
        let mut aside = Self {
            state,
            end,
            opening: String::new(),
            counts: String::new(),
            verdict: String::new(),
            room: vec![0; room].into_boxed_slice(),
        };
        aside.form();
        Some(aside)
    }

    /// Takes the counts `seen` holds and forms again the pairs they change. Its caller stands where the allocator may be asked.
    pub(super) fn recount(&mut self, seen: &Seen) {
        self.end.arena.clone_from(&seen.arena);
        self.end.environment.clone_from(&seen.environment);
        self.end.second.clone_from(&seen.second);
        self.end.view.clone_from(&seen.view);
        self.form();
    }

    /// ONE FORMAT: the pairs that name no stage and no time, by the parts of the end record's own writer.
    fn form(&mut self) {
        self.opening = self.end.opening().text() + "failed=";
        self.counts = format!("\n{}", self.end.with_counts(Record::default()).text());
        self.verdict = Record::default().with("ok", self.end.ok()).text();
    }

    /// Forms the record of a start that `failed` refused and whose release is held at `held`, with `times` as the time of each stage that completed, and publishes it as the state directory's end record. Answers whether the record is published.
    ///
    /// NOTHING IS ASKED OF THE ALLOCATOR BEHIND THE NOTICE: the bytes go into the value's room, the two words and the times are written from fieldless names and numbers, and a record that passes the room is not published.
    pub(super) fn publish(
        &mut self,
        failed: Stage,
        held: Option<ReleaseStage>,
        times: &[(bringup::Stage, u64)],
    ) -> bool {
        let room = self.room.len();
        let mut left = &mut self.room[..];
        let formed = (left.write_all(self.opening.as_bytes()))
            .and_then(|()| write!(left, "{}\nheld={}", FailedAt(failed), HeldAt(held)))
            .and_then(|()| left.write_all(self.counts.as_bytes()))
            .and_then(|()| {
                let mut timed = times.iter();
                timed.try_for_each(|(stage, took)| writeln!(left, "{}={took}", TimeOf(*stage)))
            })
            .and_then(|()| left.write_all(self.verdict.as_bytes()));
        if formed.is_err() {
            return false;
        }
        let record = room - left.len();
        Mappings::write_bytes_unowned(&self.state, END.as_ref(), &self.room[..record])
    }
}
