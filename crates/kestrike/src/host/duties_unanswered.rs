//! The serving duties' count of the commands that their owner's device has held with no answer.
//!
//! The command table keeps no instant for a command, so the duties take one at their status turn: for each slot of
//! the table, the token they saw there and the turn clock of its first sighting. The status turn reads the table
//! through a shared borrow and writes this array alone, so no request's and no completion's path writes for the
//! count.
//!
//! - TOKEN-AGE: an age belongs to a token, which no later issue of its table repeats. A slot that reads another
//!   token than the one seen there holds another command, whose age starts at that turn.
//! - PROVEN-TURN: a command is counted only on a turn whose tick proved the device's completion queue empty, so a
//!   command the table still holds then has no answer at the device. The proof is the turn's own: a turn whose
//!   poll ran no tick of the volume has none ([`Owner::owed_commands`]). A turn without that proof counts
//!   nothing: behind a pause of the owner's thread the first picks return the answers that came meanwhile, and
//!   the commands they end have left the table by the pick that proves the queue empty.
//! - AGE-INSIDE: a counted command went at least [`HELD_US`] with no answer. Its age starts at a reading of the
//!   turn clock that the first sighting's step takes (STEP-READING in `duties.rs`), behind the turn's poll and so
//!   behind the command's submit, and is judged on the turn's sample, which the serving loop took ahead of the
//!   poll whose pick is the proof. Both read the one turn clock.
//! - COUNTED-ONCE: a counted command stays marked while its token stands in its slot, so a later turn adds nothing
//!   for it.
//!
//! The count misses an admin command, which the driver sends outside the table, and a command whose driver call
//! never returned, which [`CommandTable::owed`](crate::storage::CommandTable::owed) leaves out. It comes behind a
//! command's thirtieth second by no bound: the first sighting comes with the first status built behind the
//! submit, and a held command stays uncounted while each status turn's pick delivers a completion or has no
//! room, and at the tenure's end. It never comes ahead of that second. A counted command may still be answered.
//! The duties take a sighting at each status they build: the first, each periodic one, one at a change of phase,
//! the one that ends the tenure, and the one built again behind a status the held cell refused.

use crate::storage::{BOOTSTRAP_COMMAND_BOUND_US, CommandToken};

/// The age from its first sighting at which a command with no answer is counted: the bound a bootstrap gives each
/// of its metadata commands, so the tree holds one number for a command its device does not answer.
pub(super) const HELD_US: u64 = BOOTSTRAP_COMMAND_BOUND_US;

/// What the status turns saw in one slot of the command table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sighting {
    /// No command was seen in the slot.
    Free,
    /// The command of this token, first seen at this turn clock.
    Since(CommandToken, u64),
    /// The command of this token, which was counted.
    Counted(CommandToken),
}

/// The sightings of one tenure's status turns and the commands they counted.
#[derive(Debug, Default)]
pub(super) struct Unanswered {
    seen: Box<[Sighting]>,
    count: u64,
}

impl Unanswered {
    /// Takes one status turn at the turn's sample `now`. `owed` is the table's view of its slots
    /// ([`Owner::owed_commands`](crate::net::Owner::owed_commands)), and `proven` says whether the turn's tick
    /// proved the device's completion queue empty. `reading` reads the turn clock at this step, once, where the
    /// turn first sees a command. The first turn sizes the sightings to the table's depth.
    pub(super) fn turn(
        &mut self,
        owed: impl ExactSizeIterator<Item = Option<CommandToken>>,
        proven: bool,
        now: u64,
        reading: &mut dyn FnMut() -> u64,
    ) {
        let mut first = None;
        if self.seen.len() != owed.len() {
            self.seen = vec![Sighting::Free; owed.len()].into_boxed_slice();
        }
        for (seen, owed) in self.seen.iter_mut().zip(owed) {
            // A slot with no owed command keeps its sighting: no later command carries that token.
            let Some(token) = owed else { continue };
            *seen = match *seen {
                Sighting::Since(held, since) if held == token => {
                    if !proven || now.saturating_sub(since) < HELD_US {
                        continue;
                    }
                    self.count += 1;
                    Sighting::Counted(token)
                }
                Sighting::Counted(held) if held == token => continue,
                _ => Sighting::Since(token, *first.get_or_insert_with(&mut *reading)),
            };
        }
    }

    /// The commands counted so far in the tenure.
    pub(super) fn count(&self) -> u64 {
        self.count
    }
}
