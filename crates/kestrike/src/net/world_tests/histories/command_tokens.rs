//! The command table issues no token twice: two device reads that run one after the other on one table
//! slot carry different tokens.
//!
//! Property: the command table's invariant (`storage/device/table.rs`, module documentation): every
//! issue, a refused one included, advances the slot's generation, so no token repeats in a table's life.
//! A token is its slot in the low 16 bits and the slot's generation above them. In the oracle's custody
//! model the property is the rule RETAKEN below, "an exclusive custodian retook an incarnation it had
//! returned" of `narrate/rules.rs`, with the storage as custodian, the table slot as resource and the
//! token as incarnation, as `command` of `net/put_tests.rs` records a device command. The histories here
//! run no oracle over the device's log. The step `device-log` reads the log and raises the rule itself
//! under `Obligation::Custody` when a read command's token is one an earlier read command of the log
//! carried. Its premise holds that the device delivered each read before it took the next, so the
//! storage had returned the earlier command when it took the later one.
//!
//! The histories run the single-owner world over the fixture storage. The uploading client issues two
//! GETs of the resident object of key 1, each read to its decision before the next step, so the owner's
//! volume runs their two device reads in sequence. The world's read check (`misread`) judges each decided
//! GET on the outcome and bytes the client observed, through `handout_misread` of `histories.rs`, before
//! any other reading of it: a complete read of bytes that are no registered content of the key fails
//! COMPLETE_MISREAD (`narrate/rules.rs`) under `Obligation::Bytes`. Key 1 holds the resident alone here,
//! so a GET the read check passed as `Complete` returned the resident's bytes; a GET that ends another way
//! leaves the read's premise, FIRST or SECOND, unformed.
//!
//! - `ct1-reads-in-sequence-on-one-slot`: after the second read, the step `device-log` reads the device's
//!   log (`SimControl::events`). Its premises are LOGGED, that the log dropped no event of the device's
//!   life, and SHARED, that two submitted reads name one table slot and the device delivered each
//!   submitted read before it took the next. It then fails RETAKEN when two submitted reads carry one
//!   token.
//! - `ct1-reads-in-sequence`: the same two GETs, judged by their reads alone.
//!
//! A premise that does not form ends the run unsuccessful under its name.
//!
//! - In the `ct1-reads-in-sequence-second-read-altered` control, the second history's step `second-read`
//!   changes the first byte the GET returned before the world's read check, and the run fails through
//!   COMPLETE_MISREAD under `Obligation::Bytes`.
//! - In the `ct1-reads-in-sequence-second-token-read-as-first` control, the first history's step
//!   `device-log` reads the last submitted read's token as the first's once its premises formed, and the
//!   run fails through RETAKEN under `Obligation::Custody`.

use crate::storage::device::slot_of;

use super::super::narrate::rules::COMPLETE_MISREAD;
use super::*;

/// The rule of the step `device-log`, which the oracle's custody check raises over recorded rows.
const RETAKEN: &str = "an exclusive custodian retook an incarnation it had returned";

const FIRST: &str = "the first GET read the resident exactly";
const SECOND: &str = "the second GET read the resident exactly";
const LOGGED: &str = "the device's log kept every event";
const SHARED: &str = "two delivered reads named one table slot";
const DISTINCT: &str = "no read command's token was issued twice";

/// Retires the decided GET and judges it: the world's read check on its outcome and on its bytes as
/// `read` leaves them, whose failure is the run's; then the premise `witness`, that the GET ended
/// `Complete` with the resident's bytes.
fn judge_read(
    world: &mut Mixed<'_, '_, '_>,
    witness: &'static str,
    read: impl Fn(&mut Vec<u8>),
) -> u64 {
    let (outcome, mut bytes) = fresh_result(world);
    read(&mut bytes);
    if outcome.is_some_and(|outcome| handout_misread(world, outcome, &bytes)) {
        return 0;
    }
    let exact = outcome == Some(Outcome::Complete) && bytes == version_a();
    premised(world, exact, witness)
}

fn first_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, FIRST, |_| {})
}

fn second_read(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, SECOND, |_| {})
}

/// A control: the first byte the second GET returned is changed before the world's read check, so the
/// bytes are no registered content of the key.
fn second_read_altered(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_read(world, SECOND, |bytes| {
        if let Some(first) = bytes.first_mut() {
            *first ^= 1;
        }
    })
}

/// The token of each read command the device's log holds, in submission order, and whether the reads ran
/// in sequence: the device delivered each one before it took the next, and delivered the last.
fn submitted_reads(world: &Mixed<'_, '_, '_>) -> (Vec<CommandToken>, bool) {
    let mut submitted = Vec::new();
    let mut open = None;
    let mut in_sequence = true;
    for event in world.scene.control.events() {
        match event {
            DiskEvent::Submitted(token, Operation::Read) => {
                in_sequence &= open.is_none();
                submitted.push(token);
                open = Some(token);
            }
            DiskEvent::Delivered(token) if open == Some(token) => open = None,
            _ => {}
        }
    }
    (submitted, in_sequence && open.is_none())
}

/// Judges the device's log of read commands. The premises come first and read the log as the device
/// wrote it: it dropped no event, two submitted reads name one table slot, and the device delivered each
/// submitted read before it took the next. The rule then judges the tokens as `read` leaves them: a read
/// whose token an earlier read of the log carried took a command the storage had returned.
fn judge_tokens(world: &mut Mixed<'_, '_, '_>, read: impl Fn(&mut [CommandToken])) -> u64 {
    let whole = world.scene.control.evicted() == 0;
    if premised(world, whole, LOGGED) == 0 {
        return 0;
    }
    let (mut tokens, in_sequence) = submitted_reads(world);
    let shared = tokens.iter().enumerate().any(|(at, &later)| {
        tokens[..at]
            .iter()
            .any(|&earlier| slot_of(earlier) == slot_of(later))
    });
    if premised(world, shared && in_sequence, SHARED) == 0 {
        return 0;
    }
    read(&mut tokens);
    let retaken = tokens
        .iter()
        .enumerate()
        .any(|(at, later)| tokens[..at].contains(later));
    if retaken {
        return fail(world, Obligation::Custody, rule!(RETAKEN));
    }
    mark(world, DISTINCT)
}

fn device_log(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_tokens(world, |_| {})
}

/// A control: the rule is handed the log with the last submitted read's token read as the first's.
fn device_log_second_as_first(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    judge_tokens(world, |tokens| {
        if let [first, .., last] = tokens {
            *last = *first;
        }
    })
}

const ON_ONE_SLOT: [Step; 6] = [
    step("first-get", active_put, fresh_get),
    step("first-read", fresh_decided, first_read),
    step("second-get", active_put, fresh_get),
    step("second-read", fresh_decided, second_read),
    step("device-log", always, device_log),
    JUDGE,
];

const READS: [Step; 5] = [
    step("first-get", active_put, fresh_get),
    step("first-read", fresh_decided, first_read),
    step("second-get", active_put, fresh_get),
    step("second-read", fresh_decided, second_read),
    JUDGE,
];

const READS_SECOND_ALTERED: [Step; 5] = replaced(
    READS,
    "second-read",
    step("second-read-altered", fresh_decided, second_read_altered),
);

const ON_ONE_SLOT_SECOND_AS_FIRST: [Step; 6] = replaced(
    ON_ONE_SLOT,
    "device-log",
    step(
        "device-log-second-as-first",
        always,
        device_log_second_as_first,
    ),
);

const ON_ONE_SLOT_WITNESSES: &[&str] = &[FIRST, SECOND, LOGGED, SHARED, DISTINCT];

const READS_WITNESSES: &[&str] = &[FIRST, SECOND];

/// The read check's obligation and the token rule's.
const TOKENS_JUDGED: &[Obligation] = &[Obligation::Bytes, Obligation::Custody];

const READS_JUDGED: &[Obligation] = &[Obligation::Bytes];

/// The obligation each mark judges: a read's mark is recorded only after the world's read check passed
/// the GET, and DISTINCT only after the token rule passed the log.
pub(super) const CHECKS: [(&str, Obligation); 3] = [
    (FIRST, Obligation::Bytes),
    (SECOND, Obligation::Bytes),
    (DISTINCT, Obligation::Custody),
];

pub(super) const COMMAND_TOKENS: [History; 4] = [
    history(
        "ct1-reads-in-sequence-on-one-slot",
        &ON_ONE_SLOT,
        ON_ONE_SLOT_WITNESSES,
        TOKENS_JUDGED,
        Expect::Pass,
    ),
    history(
        "ct1-reads-in-sequence",
        &READS,
        READS_WITNESSES,
        READS_JUDGED,
        Expect::Pass,
    ),
    control(
        history(
            "ct1-reads-in-sequence-second-read-altered",
            &READS_SECOND_ALTERED,
            READS_WITNESSES,
            READS_JUDGED,
            Expect::Violation(Obligation::Bytes, COMPLETE_MISREAD),
        ),
        &[FIRST],
    ),
    control(
        history(
            "ct1-reads-in-sequence-second-token-read-as-first",
            &ON_ONE_SLOT_SECOND_AS_FIRST,
            ON_ONE_SLOT_WITNESSES,
            TOKENS_JUDGED,
            Expect::Violation(Obligation::Custody, RETAKEN),
        ),
        &[SHARED],
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{ROOTS, ends_as_declared_at, first_failure};
    use super::COMMAND_TOKENS;

    /// Each history of the family ends as it declares under the sibling families' pinned roots, a control
    /// in its named rule, and its bundle replays equal.
    #[test]
    fn the_command_token_family_ends_as_declared_under_pinned_roots() {
        for history in &COMMAND_TOKENS {
            for root in ROOTS {
                assert_eq!(
                    first_failure(history.name, root),
                    history.expect.failure(),
                    "{} at {root}",
                    history.name
                );
                ends_as_declared_at(history, root);
            }
        }
    }
}
