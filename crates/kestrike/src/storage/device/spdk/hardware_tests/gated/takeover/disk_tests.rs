use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::record_name;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::Given;
use super::super::owner_tests::{Doubled, rig, shape};
use super::commands::{overwrite, pending, readback};
use super::form::{Block, EXTENTS, Form, Tag, UNIT, extents};
use crate::storage::BufferArena;
use crate::storage::owner_fixture::TestPlatform;

const OWN: Given = Given {
    instant: None,
    rounds: super::super::instants::DEFAULT_ROUNDS,
    pace_ms: super::super::instants::DEFAULT_PACE_MS,
    endings: false,
    takeover: Some(Form::Own),
};

/// A rig over a new medium whose driver grants the queue that an armed start asks for.
fn roomy(arena: &BufferArena<TestPlatform>) -> Sim<'_> {
    let (mut rig, _) = rig(arena);
    rig.grant = Some(16);
    rig
}

/// Runs a command of the takeover over the state directory of `cycle` and returns its exit and its output.
fn ran(command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32) -> (i32, String) {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = command(timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// The object of the one line that the command of `tag` printed.
fn record(lines: &[(i32, String)], tag: &str) -> Value {
    let line = lines.iter().find_map(|(_, out)| tagged(out, tag));
    line.unwrap_or_else(|| panic!("no line {tag}: {lines:?}"))
}

/// The record `cell-<kind>.<ordinal>` that stands in the state directory of `cycle`.
fn standing(cycle: &Cycle, kind: &str, ordinal: u64) -> Value {
    let text = state::read(cycle.dir(), &record_name(kind, ordinal)).unwrap();
    serde_json::from_str(&text.expect("the record stands")).unwrap()
}

fn unit(rig: &Sim<'_>, extent: usize) -> Vec<u8> {
    let start = usize::try_from(extents(shape().bytes)[extent]).unwrap();
    rig.media.borrow()[start..start + UNIT].to_vec()
}

#[test]
fn a_tenure_s_disk_streams_overwrites_and_reads_back_the_named_extents_and_each_record_is_the_line()
{
    let cycle = Cycle::new();
    let (exercise, owner) = (&cycle.exercise, own_euid());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        [
            ran(|timing, out| pending(exercise, owner, timing, out)),
            ran(|timing, out| overwrite(exercise, owner, timing, out)),
            ran(|timing, out| readback(exercise, owner, 50_000, timing, out)),
        ]
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, lines, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
    for ((exit, out), tag) in lines.iter().zip(["PENDING", "OVERWRITE", "READBACK"]) {
        assert_eq!(*exit, 0, "{tag}: {out}");
    }
    // Four units below 64 MiB, by hand.
    let ranges = json!([
        [67_092_480, 67_096_576],
        [67_096_576, 67_100_672],
        [67_100_672, 67_104_768],
        [67_104_768, 67_108_864],
    ]);
    let [stream, written, reread] =
        ["PENDING", "OVERWRITE", "READBACK"].map(|tag| record(&lines, tag));
    let session = cycle.ledger().lines[0].session;
    let of = |ask: u64| json!({"form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "session": session, "ask": ask});
    for (record, ask) in [(&stream, 1), (&written, 2), (&reread, 3)] {
        for (member, value) in of(ask).as_object().unwrap() {
            assert_eq!(&record[member], value, "{member} of {record}");
        }
    }
    assert_eq!(
        (&stream["extents"], &stream["first"], &stream["ended"]),
        (&ranges, &json!(1), &Value::Null)
    );
    let kept = standing(&cycle, "pending", 1);
    let (ended, first) = (
        &kept["ended"],
        written["extents"][0]["sequence"].as_u64().unwrap(),
    );
    assert_eq!(
        (&ended["submitted"], &ended["outstanding"]),
        (&json!(first - 1), &json!(0)),
        "the overwrite ended the stream behind its last write, and its own blocks take the next numbers: {kept}"
    );
    assert_eq!(
        ended["terminals"],
        json!([{"status": {"kernel": 4096}, "count": first - 1}]),
        "{kept}"
    );
    for extent in 0..EXTENTS {
        let block = Block {
            tag: Tag::Verified,
            session,
            extent: extent as u64,
            sequence: first + extent as u64,
        };
        let (wrote, read) = (&written["extents"][extent], &reread["extents"][extent]);
        assert_eq!(
            unit(&rig, extent),
            block.bytes(),
            "extent {extent} on the medium"
        );
        assert_eq!(wrote["sha256"], sha256_of(&unit(&rig, extent)));
        for record in [wrote, read] {
            assert_eq!(
                (&record["range"], &record["equal"], &record["differs"]),
                (&ranges[extent], &json!(true), &Value::Null)
            );
        }
    }
    assert!(reread["waited_us"].as_u64() >= Some(50_000), "{reread}");
}
