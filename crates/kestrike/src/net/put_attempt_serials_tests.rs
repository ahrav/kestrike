//! A rule of the oracle: 'two attempts share one serial'. The serial of an upload attempt
//! is the fill serial the owner's storage issues under the shard gate, from a per-shard counter that only
//! grows. One key routes to one shard, so two attempts of one key never carry one serial.
//!
//! `oracle::attempts` raises the rule, and `net::world_tests::narrate::rules` holds a copy of its text.
//!
//! Both tests run the same steps on one scene of the net tests (`recorded`): one client's upload of key 6
//! publishes; its second upload of key 6 is cancelled once the client holds that attempt's serial; a GET of
//! key 6 follows. `net::adapters::Attempt` records both attempts into one `oracle::Recorder`, and the
//! serial of each is the one the client's `put_receipt` names.
//!
//! - `two_attempts_of_one_key_carry_distinct_serials_and_pass_the_oracle`: `oracle::check` of the recorded
//!   rows does not answer 'two attempts share one serial', it satisfies History, Bytes, Custody and
//!   Resources, and the two serials differ.
//! - `the_recorded_attempts_under_one_serial_fail_the_oracles_rule`: the same recorded rows, with the
//!   second attempt's serial replaced by the first's, are judged 'two attempts share one serial'. The
//!   oracle's rule therefore reads the rows these steps record.

use crate::oracle::{Label, Obligation, OpId, Recorder, Row, Serial, Verdict, check};
use crate::storage::owner_fixture::storage_windowed;

use super::adapters::{Attempt, LEN, drive, get, tenures};
use super::frame::Status;
use super::owner_tests::{FOUR_SLOTS, PRINCIPALS};
use super::put_tests::scene_over;
use super::upload::UploadOutcome;

/// The key both attempts upload.
const NAME: u8 = 6;

const RULE: (Obligation, &str) = (Obligation::History, "two attempts share one serial");

const JUDGED: [Obligation; 4] = [
    Obligation::History,
    Obligation::Bytes,
    Obligation::Custody,
    Obligation::Resources,
];

/// What one run of the steps left: each attempt's operation, serial and outcome, and every recorded row.
struct Recorded {
    ops: [OpId; 2],
    serials: [Option<Serial>; 2],
    outcomes: [Option<UploadOutcome>; 2],
    rows: Vec<Row>,
}

impl Recorded {
    /// The verdicts are judged from these premises: the first attempt published, the second ended
    /// cancelled, and the client held a serial for each.
    fn premises(&self) {
        assert_eq!(
            self.outcomes[0],
            Some(UploadOutcome::Published),
            "premise: the first attempt publishes"
        );
        assert_eq!(
            self.outcomes[1],
            Some(UploadOutcome::Failed(Status::Cancelled)),
            "premise: the second attempt ends cancelled"
        );
        assert!(
            self.serials.iter().all(Option::is_some),
            "premise: the client held a serial for each attempt: {:?}",
            self.serials
        );
    }
}

/// Uploads key [`NAME`] until it publishes, begins a second upload of it, cancels that one once the
/// client holds its serial and a source slot holds its first fragment, drives until the cancel is
/// decided and every source slot returned, then reads the key. The scene and its fixtures are gone
/// when this returns, so a caller's failed assertion unwinds through none of them.
fn recorded() -> Recorded {
    let mut out = None;
    let storage = storage_windowed(4, 8);
    scene_over(storage, FOUR_SLOTS, &PRINCIPALS, |mut scene| {
        let mut rec = Recorder::new(1);
        let mut tenures = tenures(&scene);
        let mut first = Attempt::begin(&mut scene, &mut rec, (NAME, Label(1)), LEN, &mut tenures);
        first.run(&mut scene, &mut rec, 600);
        let first = (first.op, first.serial, first.outcome);
        let mut second = Attempt::begin(&mut scene, &mut rec, (NAME, Label(2)), LEN, &mut tenures);
        for _ in 0..400 {
            if second.serial.is_some() && second.supply(&mut scene, &mut rec, 0) {
                break;
            }
            drive(&mut scene, 1);
            second.observe(&scene, &mut rec);
        }
        second.cancel(&mut scene, &mut rec);
        for _ in 0..3_000 {
            second.observe(&scene, &mut rec);
            if second.outcome.is_some() && second.slots.iter().all(Option::is_none) {
                break;
            }
            drive(&mut scene, 1);
        }
        get(&mut scene, &mut rec, NAME, Label(1));
        out = Some(Recorded {
            ops: [first.0, second.op],
            serials: [first.1, second.serial],
            outcomes: [first.2, second.outcome],
            rows: rec.rows().to_vec(),
        });
    });
    out.expect("the scene ran its body")
}

/// The second attempt of a key draws its serial from the same shard counter after the first, so the
/// recorded history never violates 'two attempts share one serial'.
#[test]
fn two_attempts_of_one_key_carry_distinct_serials_and_pass_the_oracle() {
    let recorded = recorded();
    recorded.premises();
    let verdict: Verdict = check(&Recorder::rebuilt(recorded.rows.clone()));
    assert_ne!(
        verdict.violated(),
        Some(RULE),
        "the attempts carry serials {:?}",
        recorded.serials
    );
    assert!(
        verdict.satisfies(&JUDGED),
        "the recorded history satisfies History, Bytes, Custody and Resources: {verdict:?}"
    );
    assert_ne!(
        recorded.serials[0], recorded.serials[1],
        "two attempts of key {NAME} share one serial"
    );
}

/// The oracle's rule keys on (key, serial) of the rows these steps record: with the second attempt's
/// rows renamed to the first attempt's serial, the verdict is the rule.
#[test]
fn the_recorded_attempts_under_one_serial_fail_the_oracles_rule() {
    let recorded = recorded();
    recorded.premises();
    let [first, second] = recorded.ops;
    let mut rows = recorded.rows;
    let mut renamed = 0;
    for row in rows
        .iter_mut()
        .filter(|row| row.op == second && row.serial.is_some())
    {
        row.serial = recorded.serials[0];
        renamed += 1;
    }
    assert!(
        renamed > 0,
        "premise: the second attempt recorded rows that name its serial"
    );
    assert!(
        rows.iter()
            .any(|row| row.op == first && row.serial == recorded.serials[0]),
        "premise: the first attempt recorded rows that name its serial"
    );
    let verdict = check(&Recorder::rebuilt(rows));
    assert_eq!(verdict.violated(), Some(RULE), "{verdict:?}");
}
