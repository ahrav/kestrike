//! Replays committed traces of the volume read model `quint/read.qnt`, at nine commands and seven commands
//! ahead, against a read of a nine-extent object on a volume that reads [`MAX_READ_AHEAD`] commands ahead.
//!
//! Each read command spans one extent, so model command `k` reads extent `k`. The replay is
//! [`replay_on`], which runs each model step's production input and compares the volume's events, results,
//! accepted commands, drained flag and handed-off bytes with the model's state.

use std::collections::BTreeSet;

use serde_json::Value;

use super::device::sim::SimControl;
use super::geometry::EXTENT_PAYLOAD;
use super::sequence_read_tests::{
    DEEP_BUFFERS, EXTENT_SPAN, Published, extent_device, published, storage_of,
};
use super::volume::read_replay_tests::{Driven, Driver, replay_on};
use super::volume::{MAX_READ_AHEAD, ReadEvent, ReadOp};
use super::volume_fixture::{Device, arena_sized, step};

const EXTENTS: u32 = MAX_READ_AHEAD as u32 + 2;
const STATE: &str = "readCase::read::st";

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("sequence_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

const FIXTURES: [(&str, &str); 13] = fixtures![
    "complete",
    "handed_full",
    "cancel_full",
    "failed_ahead",
    "failed_current",
    "kept_merged",
    "one_at_a_time",
    "failed_last",
    "kept_failed_ahead",
    "walk_a",
    "walk_b",
    "walk_c",
    "walk_d",
];

struct Sequence<'s, 'a> {
    device: Device<'s, 'a>,
    published: Published<'s>,
    op: Option<ReadOp>,
}

impl<'a> Driven<'a> for Sequence<'_, 'a> {
    fn instance(&self) -> (u64, u64) {
        (u64::from(EXTENTS), u64::from(MAX_READ_AHEAD))
    }

    fn admit(&mut self) -> Result<(), String> {
        let op = self
            .device
            .volume
            .read(self.published.lease.duplicate(), u64::MAX);
        self.op = Some(op.map_err(|refusal| format!("{refusal:?}"))?);
        Ok(())
    }

    fn grant(&mut self) -> String {
        match self
            .device
            .volume
            .grant_read(self.op.expect("an admitted read"))
        {
            Ok(grant) => format!("{grant:?}"),
            Err(refusal) => format!("{refusal:?}"),
        }
    }

    fn cancel(&mut self) -> String {
        match self
            .device
            .volume
            .cancel_read(self.op.expect("an admitted read"))
        {
            Ok(()) => String::new(),
            Err(refusal) => format!("{refusal:?}"),
        }
    }

    fn control(&self) -> &SimControl {
        &self.device.control
    }

    fn step(&mut self, out: &mut Vec<ReadEvent<'a>>) {
        step(&mut self.device.volume, &self.device.control, out);
    }

    fn steps(&self) -> usize {
        usize::from(MAX_READ_AHEAD) + 2
    }

    fn drained(&self) -> bool {
        self.op
            .is_some_and(|op| self.device.volume.read_drained(op))
    }

    fn payload(&self) -> &[u8] {
        &self.published.payload
    }

    fn handed(&self, range: &std::ops::Range<u64>) -> String {
        format!(
            "{:?}",
            range.start / EXTENT_PAYLOAD..range.end.div_ceil(EXTENT_PAYLOAD)
        )
    }

    fn command(&self, command: u64) -> String {
        format!("{:?}", command - 1..command)
    }
}

#[unit_fixture]
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String, String)>, String> {
    let storage = storage_of(MAX_READ_AHEAD, 2, EXTENTS as usize);
    let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
    let device = extent_device(&storage, &buffers);
    let published = published(&storage, &device.control, EXTENTS, 0, None);
    let mut read = Sequence {
        device,
        published,
        op: None,
    };
    let reached = replay_on(json, driver, &mut read);
    let Sequence { published, .. } = read;
    drop((published.resident, published.lease));
    reached
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

#[unit_fixture]
/// The most commands any state of `json` holds outstanding.
fn peak(json: &str) -> usize {
    let trace: Value = serde_json::from_str(json).unwrap();
    trace["states"]
        .as_array()
        .unwrap()
        .iter()
        .map(|state| state[STATE]["cmds"]["#set"].as_array().unwrap().len())
        .max()
        .unwrap()
}

#[unit_fixture]
/// Whether some terminal of `json` hands off a command, issues one command for a grant kept before it and ends the
/// read `DeviceError`.
fn issues_for_a_kept_grant_before_a_failed_command(json: &str) -> bool {
    let trace: Value = serde_json::from_str(json).unwrap();
    trace["states"].as_array().unwrap().windows(2).any(|pair| {
        let ev = &pair[1][STATE]["ev"];
        pair[0][STATE]["kept"] == true
            && ev["act"] == "terminal"
            && ev["done"] == "DeviceError"
            && !ev["handed"].as_array().unwrap().is_empty()
            && ev["issued"]["#bigint"] == "1"
    })
}

/// Every committed trace replays, five of them hold eight commands at once, and together they reach each grant
/// answer, a cancel and each way a terminal ends the read. In `kept_failed_ahead` the terminal of command 1 hands
/// off commands 1 and 2 and meets the failure of command 3: the volume submits the kept grant's command at the
/// first hand-off, so the read ends `DeviceError` with command 9 outstanding.
#[test]
fn committed_deep_read_traces_replay_against_a_nine_extent_read() {
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        reached.extend(
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}")),
        );
    }
    let full = 1 + usize::from(MAX_READ_AHEAD);
    for name in ["complete", "handed_full", "cancel_full", "walk_a", "walk_b"] {
        assert_eq!(peak(fixture(name)), full, "premise: {name} fills the read");
    }
    assert!(
        issues_for_a_kept_grant_before_a_failed_command(fixture("kept_failed_ahead")),
        "premise: kept_failed_ahead issues for its kept grant in the step that ends the read at a failed command"
    );
    for (act, result, done) in [
        ("grant", "Added", ""),
        ("grant", "Merged", ""),
        ("grant", "Exhausted", ""),
        ("grant", "Stale", ""),
        ("cancel", "", "Cancelled"),
        ("terminal", "", ""),
        ("terminal", "", "Complete"),
        ("terminal", "", "DeviceError"),
    ] {
        assert!(
            reached.contains(&(act.to_owned(), result.to_owned(), done.to_owned())),
            "{act} {result} {done}"
        );
    }
}

/// Each wrong driver changes one thing a model step stands for, and the replay refuses it at the step where
/// the volume then delivers otherwise than the model.
#[test]
fn negative_control_a_wrong_driver_fails_the_deep_replay() {
    // failed_current: eight commands outstanding and a kept grant, then terminal(1, false) at 10. A first
    // command that completes instead hands off extent 0.
    assert_eq!(
        replay(fixture("failed_current"), Driver::FaultDropped).unwrap_err(),
        r#"terminal at 10: events ["0..1"]"#
    );
    // cancel_full: eight commands outstanding, then cancel at 9. Without the cancel the volume delivers no
    // Done.
    assert_eq!(
        replay(fixture("cancel_full"), Driver::CancelDropped).unwrap_err(),
        "cancel at 9: events []"
    );
    // complete: eight commands outstanding, then terminal(1, true) at 9. Ending another command instead hands
    // off nothing, because its extent waits for extent 0.
    assert_eq!(
        replay(fixture("complete"), Driver::OtherReleased).unwrap_err(),
        "terminal at 9: events []"
    );
}

/// A trace of the three-command instance is refused before any state replays.
#[test]
fn negative_control_a_trace_of_another_instance_is_refused() {
    let base = include_str!("volume/read_replay_fixtures/complete.itf.json");
    assert_eq!(
        replay(base, Driver::Faithful).unwrap_err(),
        "fixture instance"
    );
}
