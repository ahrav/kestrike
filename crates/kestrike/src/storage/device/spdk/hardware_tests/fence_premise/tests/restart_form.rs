//! The restart's form without hardware: which of the earlier incarnation's writes count as in flight at its
//! disable.

use super::super::reading::{Trial, Word};
use super::{MS, PLAN, Rig, kept, status};
use crate::storage::{Operation, PoolKind, Terminal};

/// The restart's form counts as in flight the writes its disable ended. Of two kept writes, the one whose
/// terminal came ahead of the disable is a success and the one the proven stop ended was in flight, so the trial
/// reads `counted`. A second stop leaves that meeting as it is, and a disable with no write outstanding reads
/// `apart`.
#[test]
fn the_writes_a_proven_stop_ended_are_the_writes_in_flight_at_the_disable() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [ended, stopped] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Quiesced {
            token: stopped,
            op: Operation::Write,
            buffer: buffer(),
        },
        Terminal::Written {
            token: ended,
            buffer: buffer(),
            status: status(0),
        },
    ];
    writer.stopped(terminals, 50 * MS).unwrap();
    let met = writer.met.expect("the disable meets the writer");
    assert_eq!((met.at, met.in_flight, met.ready), (50 * MS, 1, true));
    let counts = " writes=4 not-submitted=0 success=3 failed=0 in-flight=1";
    assert_eq!(writer.counts(), counts);
    let flying = writer.writes.iter().find(|write| write.in_flight);
    assert_eq!(
        flying.and_then(|write| write.end),
        None,
        "the stop ended it"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    writer.stopped(Vec::new(), 70 * MS).unwrap();
    assert_eq!(writer.met.map(|met| met.at), Some(50 * MS));
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Counted);
    let mut idle = Trial::new(1, side.inputs.region_of(1));
    let mut writer = side.writer(1, 2);
    writer.stopped(Vec::new(), 60 * MS).unwrap();
    idle.writes = Some(writer);
    assert_eq!(idle.word(), Word::Apart);
}
