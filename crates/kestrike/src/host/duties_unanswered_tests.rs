//! Cases of the serving duties' count of the commands their device held with no answer, on the sightings alone.
//! Each turn is given by hand: the table's view of its slots, whether the turn's tick proved the device's
//! completion queue empty, and the turn clock. The expected counts are worked from the rule: a command counts
//! once, on the first proven turn 30 s or more behind the turn that first saw its token.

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

/// One status turn over `slots` at `now`, and the count behind it.
fn turn(seen: &mut Unanswered, slots: &[Option<CommandToken>], proven: bool, now: u64) -> u64 {
    seen.turn(slots.iter().copied(), proven, now, &mut || now);
    seen.count()
}

/// A command counts once, on the first proven turn 30 s behind its first sighting. One microsecond short it counts
/// nothing, so a bound read as 29 s fails here, and a bound read as more than 30 s fails on the turn at 30 s. The
/// turns behind the count add nothing for the same command, so a reader that counts the commands held at each
/// turn, a level, fails on the first of them.
#[test]
fn a_command_counts_once_on_the_turn_thirty_seconds_behind_its_first_sighting() {
    let mut seen = Unanswered::default();
    let held = [Some(token(0, 1))];
    let first = 7 * PERIOD;
    assert_eq!(turn(&mut seen, &held, true, first), 0, "the first sighting");
    assert_eq!(turn(&mut seen, &held, true, first + 29 * PERIOD), 0);
    assert_eq!(
        turn(&mut seen, &held, true, first + THIRTY_S - 1),
        0,
        "one microsecond short of 30 s"
    );
    assert_eq!(turn(&mut seen, &held, true, first + THIRTY_S), 1, "30 s");
    assert_eq!(turn(&mut seen, &held, true, first + THIRTY_S + PERIOD), 1);
    assert_eq!(
        turn(&mut seen, &held, true, first + 3 * THIRTY_S),
        1,
        "a later turn over the same command adds nothing"
    );
}

/// The twin: the device answers at 29 s, the slot reads free on the next turn, and no later turn counts.
#[test]
fn a_command_answered_ahead_of_thirty_seconds_never_counts() {
    let mut seen = Unanswered::default();
    let (held, free) = ([Some(token(0, 1))], [None]);
    assert_eq!(turn(&mut seen, &held, true, 0), 0);
    assert_eq!(turn(&mut seen, &held, true, 29 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &free, true, 30 * PERIOD), 0);
    assert_eq!(turn(&mut seen, &free, true, 90 * PERIOD), 0);
}

/// The age is the token's. The table hands slot 3 to a new command between two status turns, so the slot never
/// reads free: the new command's age starts at the turn that first saw its token. A reader that keeps the age by
/// slot counts the new command 30 s behind the first one's sighting, when it is 10 s old.
#[test]
fn a_slot_that_a_new_command_took_starts_its_age_again() {
    let mut seen = Unanswered::default();
    let slots = |held| [None, None, None, Some(held)];
    assert_eq!(turn(&mut seen, &slots(token(3, 1)), true, 0), 0);
    let taken = 20 * PERIOD;
    assert_eq!(turn(&mut seen, &slots(token(3, 2)), true, taken), 0);
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, THIRTY_S),
        0,
        "30 s behind the first command's sighting, 10 s behind the second's"
    );
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, taken + THIRTY_S - 1),
        0
    );
    assert_eq!(
        turn(&mut seen, &slots(token(3, 2)), true, taken + THIRTY_S),
        1
    );
}

/// A turn whose tick proved nothing counts nothing, however old the sighting. The owner's thread stands for 45 s
/// over a command the device answered meanwhile: its first turn back picks answers, so it is no proof, and by the
/// next proven turn the command has left the table. A reader that judges on every turn counts that command.
#[test]
fn an_aged_sighting_counts_on_no_turn_whose_pick_was_no_proof() {
    let mut seen = Unanswered::default();
    let (held, free) = ([Some(token(0, 1))], [None]);
    assert_eq!(turn(&mut seen, &held, true, 0), 0);
    assert_eq!(
        turn(&mut seen, &held, false, 45 * PERIOD),
        0,
        "the first turn back"
    );
    assert_eq!(turn(&mut seen, &free, true, 45 * PERIOD + 100), 0);
}

/// A sighting needs no proof, the count does: a command first seen on an unproven turn and still unanswered counts
/// on the first proven turn 30 s or more behind that sighting, whichever turn that is.
#[test]
fn a_command_still_held_counts_on_the_first_proven_turn_behind_its_thirtieth_second() {
    let mut seen = Unanswered::default();
    let held = [Some(token(0, 1))];
    assert_eq!(turn(&mut seen, &held, false, 0), 0, "seen with no proof");
    assert_eq!(turn(&mut seen, &held, false, THIRTY_S), 0);
    assert_eq!(turn(&mut seen, &held, false, THIRTY_S + PERIOD), 0);
    assert_eq!(turn(&mut seen, &held, true, THIRTY_S + 2 * PERIOD), 1);
    assert_eq!(turn(&mut seen, &held, true, THIRTY_S + 3 * PERIOD), 1);
}

/// Each command counts by itself. Of three commands seen on one turn, the one answered at 10 s never counts and
/// the two the device keeps count once each; a command that takes the freed slot later counts at its own time.
#[test]
fn each_held_command_counts_by_itself() {
    let mut seen = Unanswered::default();
    let (read, write, answered) = (token(0, 4), token(1, 9), token(2, 2));
    assert_eq!(
        turn(
            &mut seen,
            &[Some(read), Some(write), Some(answered)],
            true,
            0
        ),
        0
    );
    let later = token(2, 3);
    let after = [Some(read), Some(write), Some(later)];
    assert_eq!(turn(&mut seen, &after, true, 10 * PERIOD), 0);
    assert_eq!(
        turn(&mut seen, &after, true, THIRTY_S),
        2,
        "the read and the write"
    );
    assert_eq!(turn(&mut seen, &after, true, 39 * PERIOD), 2);
    assert_eq!(
        turn(&mut seen, &after, true, 40 * PERIOD),
        3,
        "the command that took the third slot at 10 s"
    );
}
