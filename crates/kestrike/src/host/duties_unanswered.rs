//! The serving duties' count of the commands that their owner's device has held with no answer.
//!
//! The command table keeps no instant for a command, so the duties take one at their status turn: for each slot of
//! the table, the token they saw there and what the status turns know of that command. The status turn reads the
//! table through a shared borrow and writes this array alone, so no request's and no completion's path writes for
//! the count. It reads no clock: each time is a sample the serving loop handed the duties (TURN-SAMPLE in
//! `duties.rs`), and one turn is later than another where its sample stands above the other's, so two status
//! steps of one turn are one turn here.
//!
//! - TOKEN-AGE: an age belongs to a token, which no later issue of its table repeats. A slot that reads another
//!   token than the one seen there holds another command, which that turn notes anew.
//! - PROVEN-TURN: a turn is proven where its tick's pick proved the device's completion queue empty. The proof is
//!   the turn's own: a turn whose poll ran no tick of the volume has none ([`Owner::owed_commands`]). A command
//!   is counted only on a proven turn, so a command the table still holds then has no answer at the device:
//!   behind a pause of the owner's thread the first picks return the answers that came meanwhile, and the
//!   commands they end have left the table by the pick that proves the queue empty.
//! - SENT-BEHIND-A-PICK: an accepted command can stand short of its device. A driver may hold it for its next
//!   ordinary poll, as the SPDK driver holds a read of an NVMe device in a list of its own and every other
//!   command as a queue entry that waits for its doorbell (the contract of `Disk::pick_arrived` states that such a
//!   command waits for the driver's next ordinary poll), and the owner's poll releases a waiting read behind the
//!   turn's ring. So the turn whose status step first sees a command notes its token with the turn's sample and
//!   knows nothing of its send. A later proven turn that still finds the token knows the command sent: that
//!   turn's pick ran behind the acceptance, and the pick that proves the queue empty is an ordinary one with room,
//!   which hands the device each command accepted ahead of it.
//! - AGE-INSIDE: a counted command went at least [`HELD_US`] with no answer. Its age starts at a reading of the
//!   turn clock that the first sighting's step takes (STEP-READING in `duties.rs`), behind the turn's poll and so
//!   behind the command's submit, and is judged on the turn's sample, which the serving loop took ahead of the
//!   poll whose pick is the proof. Both read the one turn clock.
//!   NOT KEPT on the input that
//!   `host::duties::unanswered_tests::a_command_counts_behind_its_shown_send_and_its_date_and_not_by_its_age_since_its_first_sighting`
//!   plays. The case gives each turn by hand and runs no driver, and it plays neither a second command of a
//!   slot nor the last status of a tenure.
//!   What holds: a counted command went at least [`HELD_US`] with no answer at its device. A turn later than the
//!   one that knew the command sent dates it by its own sample, which the serving loop took behind that turn's
//!   pick and so behind the send. The age is judged on the sample of a proven turn behind the dating one, which
//!   the serving loop took ahead of the poll whose pick is the proof. The date stands behind the send and the
//!   judged sample ahead of the proof, so a pause of the owner's thread, between two turns or inside one, makes
//!   the date and the count late and never early.
//! - COUNTED-ONCE: a counted command stays marked while its token stands in its slot, so a later turn adds nothing
//!   for it.
//!
//! The count misses an admin command, which the driver sends outside the table, and a command whose driver call
//! never returned, which [`CommandTable::owed`](crate::storage::CommandTable::owed) leaves out. It comes behind a
//! command's thirtieth second by no bound: the first sighting comes with the first status built behind the
//! submit, the send is known on the first proven turn behind that one, and the date comes with the next status
//! of a later sample, which needs no proof. What waits for a proven turn is the duties' knowledge that the
//! command sent, and the count: the send itself waits for no status turn. So a held command stays short of
//! both while each status turn's pick delivers a completion or has no room. A command
//! short of its count at the tenure's end stays uncounted; the tenure's last status takes a sighting as each
//! other does and counts a command that qualifies on it. A command answered behind its thirtieth second and
//! ahead of a status turn that qualifies to count it has left the table by that turn and is never counted, so a
//! count of zero does not show that no command went longer than [`HELD_US`] with no answer. The count never
//! comes ahead of that second. A counted command may still be answered.
//! The duties take a sighting at each status they build: the first, each periodic one, one at a change of phase,
//! the one that ends the tenure, and the one built again behind a status the held cell refused.

use crate::storage::{BOOTSTRAP_COMMAND_BOUND_US, CommandToken};

/// The time above its date at which a command with no answer is counted: the bound a bootstrap gives each of its
/// metadata commands, so the tree holds one number for a command its device does not answer.
pub(super) const HELD_US: u64 = BOOTSTRAP_COMMAND_BOUND_US;

/// What the status turns know of the command in one slot of the command table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sighting {
    /// No command was seen in the slot.
    Free,
    /// The command of this token, noted on the turn of this sample: accepted, and not known sent.
    Seen(CommandToken, u64),
    /// The command of this token, known sent on the proven turn of this sample and not dated yet.
    Sent(CommandToken, u64),
    /// The command of this token, dated by this sample of a later turn than the one that knew it sent.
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
    /// proved the device's completion queue empty. The first turn sizes the sightings to the table's depth.
    pub(super) fn turn(
        &mut self,
        owed: impl ExactSizeIterator<Item = Option<CommandToken>>,
        proven: bool,
        now: u64,
    ) {
        if self.seen.len() != owed.len() {
            self.seen = vec![Sighting::Free; owed.len()].into_boxed_slice();
        }
        for (seen, owed) in self.seen.iter_mut().zip(owed) {
            // A slot with no owed command keeps its sighting: no later command carries that token.
            let Some(token) = owed else { continue };
            *seen = match *seen {
                Sighting::Seen(held, noted) if held == token => {
                    if !proven || now <= noted {
                        continue;
                    }
                    Sighting::Sent(token, now)
                }
                Sighting::Sent(held, sent) if held == token => {
                    if now <= sent {
                        continue;
                    }
                    Sighting::Since(token, now)
                }
                Sighting::Since(held, since) if held == token => {
                    if !proven || now.saturating_sub(since) < HELD_US {
                        continue;
                    }
                    self.count += 1;
                    Sighting::Counted(token)
                }
                Sighting::Counted(held) if held == token => continue,
                _ => Sighting::Seen(token, now),
            };
        }
    }

    /// The commands counted so far in the tenure.
    pub(super) fn count(&self) -> u64 {
        self.count
    }
}
