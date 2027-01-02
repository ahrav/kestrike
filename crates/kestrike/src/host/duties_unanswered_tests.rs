//! Cases of the serving duties' count of the commands their device held with no answer, on the sightings alone.
//! Each turn is given by hand: the table's view of its slots, whether the turn's tick proved the device's
//! completion queue empty, and the turn's sample. The expected counts are worked from the rule: the turn that
//! first sees a token notes it, the first proven turn of a later sample that still finds it knows it sent, the
//! first turn of a sample later still dates it by that sample, and the command counts once, on the first proven
//! turn 30 s or more above that date.

use super::unanswered::Unanswered;
use crate::storage::CommandToken;

/// Thirty seconds of the turn clock, written out.
const THIRTY_S: u64 = 30_000_000;
/// One status period of the turn clock.
const PERIOD: u64 = 1_000_000;

/// The token of `slot` at `generation`, in the command table's form: the slot in the low 16 bits.
fn token(slot: u16, generation: u64) -> CommandToken {
    CommandToken::from_raw(generation << 16 | u64::from(slot))
}

/// One status turn over `slots` at the sample `now`, and the count behind it.
fn turn(seen: &mut Unanswered, slots: &[Option<CommandToken>], proven: bool, now: u64) -> u64 {
    seen.turn(slots.iter().copied(), proven, now);
    seen.count()
}

/// A command counts once, on the first proven turn 30 s above its date. The turn that first sees it notes it,
/// and a second status of the same sample knows nothing more. The next turn, 40 s on, knows it sent and dates
/// nothing, so a reader that dates a command by the turn that first saw it counts it there; nor does a second
/// status of that sample date it. The turn a second later dates it, so a reader that dates a command by the
/// sample of the turn that knew it sent, which stands ahead of that turn's pick, counts it 29 s above the date.
/// One microsecond short of 30 s above the date it counts nothing, and a bound read as more than 30 s fails on
/// the turn at 30 s. The turns behind the count add nothing for the same command, so a reader that counts the
/// commands held at each turn, a level, fails on the first of them.
#[test]
fn a_command_counts_once_on_the_turn_thirty_seconds_behind_the_turn_that_dated_it() {
    let mut seen = Unanswered::default();
    let held = [Some(token(0, 1))];
    let first = 7 * PERIOD;
    assert_eq!(turn(&mut seen, &held, true, first), 0, "the first sighting");
    assert_eq!(
        turn(&mut seen, &held, true, first),
        0,
        "a second status of that sample"
    );
    let sent = first + 40 * PERIOD;
    assert_eq!(turn(&mut seen, &held, true, sent), 0, "the send is known");
    assert_eq!(
        turn(&mut seen, &held, true, sent),
        0,
        "a second status of that sample"
    );
    let dated = sent + PERIOD;
    assert_eq!(turn(&mut seen, &held, true, dated), 0, "the date");
    assert_eq!(
        turn(&mut seen, &held, true, dated + 29 * PERIOD),
        0,
        "30 s above the turn that knew the send"
    );
    assert_eq!(
        turn(&mut seen, &held, true, dated + THIRTY_S - 1),
        0,
        "one microsecond short of 30 s"
    );
    assert_eq!(turn(&mut seen, &held, true, dated + THIRTY_S), 1, "30 s");
    assert_eq!(turn(&mut seen, &held, true, dated + THIRTY_S + PERIOD), 1);
    assert_eq!(
        turn(&mut seen, &held, true, dated + 3 * THIRTY_S),
        1,
        "a later turn over the same command adds nothing"
    );
}

/// The twin: the device answers behind the turn 29 s above the date, the slot reads free on the next turn, 30 s
/// above the date, and no later turn counts.
#[test]
fn a_command_answered_ahead_of_thirty_seconds_never_counts() {
    let mut seen = Unanswered::default();
    let (held, free) = ([Some(token(0, 1))], [None]);
    assert_eq!(turn(&mut seen, &held, true, 0), 0);
    assert_eq!(turn(&mut seen, &held, true, PERIOD), 0, "the send is known");
    assert_eq!(turn(&mut seen, &held, true, 2 * PERIOD), 0, "the date");
    assert_eq!(turn(&mut seen, &held, true, 31 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &free, true, 32 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &free, true, 90 * PERIOD), 0);
}

/// The age is the token's. The table hands slot 3 to a new command between two status turns, so the slot never
/// reads free: the new command is noted, known sent and dated anew. A reader that keeps the age by slot counts
/// the new command 30 s above the first one's date, when its own date is 10 s old.
#[test]
fn a_slot_that_a_new_command_took_starts_its_age_again() {
    let mut seen = Unanswered::default();
    let slots = |held| [None, None, None, Some(held)];
    assert_eq!(turn(&mut seen, &slots(token(3, 1)), true, 0), 0);
    assert_eq!(turn(&mut seen, &slots(token(3, 1)), true, PERIOD), 0);
    let first = 2 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(token(3, 1)), true, first), 0);
    let taken = 20 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(token(3, 2)), true, taken), 0);
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, taken + PERIOD),
        0
    );
    let dated = taken + 2 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(token(3, 2)), true, dated), 0);
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, first + THIRTY_S),
        0,
        "30 s above the first command's date, 10 s above the second's"
    );
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, dated + THIRTY_S - 1),
        0
    );
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, dated + THIRTY_S),
        1
    );
}

/// A turn whose tick proved nothing counts nothing, however old the date. The owner's thread stands for 45 s
/// over a command the device answered meanwhile: its first turn back picks answers, so it is no proof, and by the
/// next proven turn the command has left the table. A reader that judges on every turn counts that command.
#[test]
fn an_aged_sighting_counts_on_no_turn_whose_pick_was_no_proof() {
    let mut seen = Unanswered::default();
    let (held, free) = ([Some(token(0, 1))], [None]);
    assert_eq!(turn(&mut seen, &held, true, 0), 0);
    assert_eq!(turn(&mut seen, &held, true, PERIOD), 0, "the send is known");
    assert_eq!(turn(&mut seen, &held, true, 2 * PERIOD), 0, "the date");
    assert_eq!(
        turn(&mut seen, &held, false, 47 * PERIOD),
        0,
        "the first turn back"
    );
    assert_eq!(turn(&mut seen, &free, true, 47 * PERIOD + 100), 0);
}

/// A sighting and a date need no proof; knowing the send and the count do. A command first seen on an unproven
/// turn is
/// not known sent on the next unproven turn: the first proven turn knows it sent, and the unproven turn behind
/// that one dates it. It counts on the first proven turn 30 s or more above that date, whichever turn that is.
/// A reader that takes a later turn with no pick for the send dates the command one turn sooner and counts it on
/// the proven turn 29 s above the date.
#[test]
fn a_command_still_held_counts_on_the_first_proven_turn_behind_its_thirtieth_second() {
    let mut seen = Unanswered::default();
    let held = [Some(token(0, 1))];
    assert_eq!(turn(&mut seen, &held, false, 0), 0, "seen with no proof");
    assert_eq!(
        turn(&mut seen, &held, false, PERIOD),
        0,
        "no pick, so not known sent"
    );
    assert_eq!(turn(&mut seen, &held, true, 2 * PERIOD), 0, "known sent");
    let dated = 3 * PERIOD;
    assert_eq!(
        turn(&mut seen, &held, false, dated),
        0,
        "dated with no proof"
    );
    assert_eq!(
        turn(&mut seen, &held, true, dated + 29 * PERIOD),
        0,
        "29 s above the date"
    );
    assert_eq!(turn(&mut seen, &held, false, dated + THIRTY_S), 0);
    assert_eq!(turn(&mut seen, &held, true, dated + THIRTY_S + PERIOD), 1);
    assert_eq!(
        turn(&mut seen, &held, true, dated + THIRTY_S + 2 * PERIOD),
        1
    );
}

/// Each command counts by itself. Of three commands seen on one turn, known sent on the next and dated on the
/// third, the one answered by 10 s never counts and the two the device keeps count once each; a command that
/// takes the freed slot then is dated at 12 s and counts at its own time.
#[test]
fn each_held_command_counts_by_itself() {
    let mut seen = Unanswered::default();
    let (read, write, answered) = (token(0, 4), token(1, 9), token(2, 2));
    let all = [Some(read), Some(write), Some(answered)];
    assert_eq!(turn(&mut seen, &all, true, 0), 0);
    assert_eq!(turn(&mut seen, &all, true, PERIOD), 0);
    assert_eq!(turn(&mut seen, &all, true, 2 * PERIOD), 0);
    let later = token(2, 3);
    let after = [Some(read), Some(write), Some(later)];
    assert_eq!(turn(&mut seen, &after, true, 10 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &after, true, 11 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &after, true, 12 * PERIOD), 0);
    assert_eq!(
        turn(&mut seen, &after, true, 32 * PERIOD),
        2,
        "the read and the write"
    );
    assert_eq!(turn(&mut seen, &after, true, 41 * PERIOD), 2);
    assert_eq!(
        turn(&mut seen, &after, true, 42 * PERIOD),
        3,
        "the command that took the third slot at 10 s"
    );
}

/// The count is the tenure's total and no level of the commands held at the turn. The device answers a counted
/// command, so its slot reads free on the next turn, and the count stays 1. The table then hands the slot to a
/// new command, which is noted, known sent and dated anew and counts at its own time, so the count reads 2, and
/// it stays 2 once that command is answered too. A reader that states the commands held and overdue at the
/// turn, a gauge, reads 0 behind the first answer; a reader that marks a slot counted for the tenure never
/// counts the second command.
#[test]
fn a_counted_command_stays_in_the_count_behind_its_answer_and_a_later_command_of_its_slot_adds_to_it()
 {
    let mut seen = Unanswered::default();
    let slots = |held: Option<CommandToken>| [None, held, None];
    let first = Some(token(1, 1));
    assert_eq!(turn(&mut seen, &slots(first), true, 0), 0);
    assert_eq!(
        turn(&mut seen, &slots(first), true, PERIOD),
        0,
        "the send is known"
    );
    let dated = 2 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(first), true, dated), 0, "the date");
    assert_eq!(
        turn(&mut seen, &slots(first), true, dated + THIRTY_S),
        1,
        "30 s"
    );
    let answered = dated + THIRTY_S + PERIOD;
    assert_eq!(
        turn(&mut seen, &slots(None), true, answered),
        1,
        "the answer frees the slot and leaves the count"
    );
    assert_eq!(turn(&mut seen, &slots(None), false, answered + PERIOD), 1);
    let second = Some(token(1, 2));
    let taken = answered + 2 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(second), true, taken), 1);
    assert_eq!(
        turn(&mut seen, &slots(second), true, taken + PERIOD),
        1,
        "the send is known"
    );
    let dated = taken + 2 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(second), true, dated), 1, "the date");
    assert_eq!(
        turn(&mut seen, &slots(second), true, dated + THIRTY_S - 1),
        1,
        "one microsecond short of 30 s"
    );
    assert_eq!(
        turn(&mut seen, &slots(second), true, dated + THIRTY_S),
        2,
        "the slot's second command"
    );
    assert_eq!(
        turn(&mut seen, &slots(None), true, dated + THIRTY_S + PERIOD),
        2,
        "both answered"
    );
}

/// What the count says on four histories on which a count by a command's age since its first sighting would
/// stand at 1: it stays 0 until a proven turn has shown the send, a later turn has dated the command and a
/// proven turn stands 30 s above that date. So a command is counted later than 30 s behind its first sighting,
/// and not at all while no turn shows it sent: until the count comes no ticket goes out for it, and the command
/// stands in the owner's table alone.
///
/// The first proven turn behind the first sighting comes 40 s on: it shows the send and counts nothing, the
/// turn a second later dates the command, and it counts 71 s behind its first sighting. Where the send is shown
/// and dated within 2 s, the proven turn 30 s behind the first sighting counts nothing, and the command counts
/// 2 s later. Behind a turn with no pick and a pause of 30 s, the first proven turn shows the send and counts
/// nothing, though the command stood accepted for those 30 s, and it counts 30 s above the date that the next
/// turn gives. A command that stays accepted and unsent for two minutes of the turn clock, each status turn's
/// pick proving nothing, is counted by no turn, and the first proven turn behind the two minutes shows the send
/// and counts nothing still. A reader that counts by the age since the first sighting reads 1 on the proven
/// turn of each history that stands 30 s or more behind it.
#[test]
fn a_command_counts_behind_its_shown_send_and_its_date_and_not_by_its_age_since_its_first_sighting()
{
    let held = [Some(token(0, 1))];

    let mut late = Unanswered::default();
    assert_eq!(turn(&mut late, &held, true, 0), 0, "the first sighting");
    assert_eq!(
        turn(&mut late, &held, true, 40 * PERIOD),
        0,
        "40 s behind the first sighting: the send is known"
    );
    assert_eq!(turn(&mut late, &held, true, 41 * PERIOD), 0, "the date");
    assert_eq!(
        turn(&mut late, &held, true, 70 * PERIOD),
        0,
        "29 s above the date"
    );
    assert_eq!(
        turn(&mut late, &held, true, 71 * PERIOD),
        1,
        "30 s above the date"
    );

    let mut soon = Unanswered::default();
    assert_eq!(turn(&mut soon, &held, true, 0), 0, "the first sighting");
    assert_eq!(turn(&mut soon, &held, true, PERIOD), 0, "the send is known");
    assert_eq!(turn(&mut soon, &held, true, 2 * PERIOD), 0, "the date");
    assert_eq!(
        turn(&mut soon, &held, true, THIRTY_S),
        0,
        "30 s behind the first sighting, 28 s above the date"
    );
    assert_eq!(
        turn(&mut soon, &held, true, 2 * PERIOD + THIRTY_S),
        1,
        "30 s above the date"
    );

    let mut paused = Unanswered::default();
    assert_eq!(turn(&mut paused, &held, true, 0), 0, "the first sighting");
    assert_eq!(
        turn(&mut paused, &held, false, PERIOD),
        0,
        "a turn with no pick"
    );
    assert_eq!(
        turn(&mut paused, &held, true, PERIOD + THIRTY_S),
        0,
        "behind a pause of 30 s: the send is known"
    );
    assert_eq!(
        turn(&mut paused, &held, true, 2 * PERIOD + THIRTY_S),
        0,
        "the date"
    );
    assert_eq!(
        turn(&mut paused, &held, true, 2 * PERIOD + 2 * THIRTY_S),
        1,
        "30 s above the date"
    );

    let mut unsent = Unanswered::default();
    for second in 0..=120 {
        assert_eq!(
            turn(&mut unsent, &held, false, second * PERIOD),
            0,
            "no turn shows the send: {second} s"
        );
    }
    assert_eq!(
        turn(&mut unsent, &held, true, 121 * PERIOD),
        0,
        "the first proven turn: the send is known"
    );
    assert_eq!(turn(&mut unsent, &held, true, 122 * PERIOD), 0, "the date");
    assert_eq!(
        turn(&mut unsent, &held, true, 122 * PERIOD + THIRTY_S - 1),
        0,
        "one microsecond short of 30 s above the date"
    );
    assert_eq!(
        turn(&mut unsent, &held, true, 122 * PERIOD + THIRTY_S),
        1,
        "30 s above the date"
    );
}
