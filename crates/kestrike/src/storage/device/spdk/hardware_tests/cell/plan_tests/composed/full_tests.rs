use std::io::Write;
use std::path::Path;

use super::cell::binding::session_at;
use super::cell::device::limits;
use super::cell::owner::OwnerFile;
use super::cell::shape::{Arena, Dry, Planner, charged, planned};
use super::input::{Composed, Member};
use crate::failover::records::NamedCheckpoint;
use crate::storage::device::spdk::hardware_tests::TICK;
use crate::storage::warm_cycle::Captured;

const FULL: &str = "verification/measurement/targets/workload-ebs-full.json";

#[test]
fn the_full_volume_file_passes_the_input_check_at_its_budget_and_the_cell_s_budget_refuses_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let start = include_str!("../../binding.rs") == include_str!("../../binding_start.rs");
    let targets = std::fs::symlink_metadata(root.join("verification/measurement/targets"));
    let absent = targets.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
    if start && absent {
        let said = "composed: the start tree holds no verification/measurement/targets, so the full-volume file is read in the head's tree alone\n";
        std::io::stderr().write_all(said.as_bytes()).unwrap();
        return;
    }
    let text = std::fs::read_to_string(root.join(FULL));
    let text = text.unwrap_or_else(|error| panic!("{FULL}: {error}"));
    let composed = Composed::parse(text.as_bytes()).unwrap_or_else(|why| panic!("{FULL}: {why}"));
    let member = Member {
        retired_units: 531,
        invalidate_share: (1, 100),
        replace_share: (1, 100),
        attach_budget: 1 << 29,
    };
    assert_eq!(
        (composed.member, composed.workload.kind.as_str()),
        (member, "ebs")
    );
    let planned_for = |composed: &Composed| {
        let bytes = composed.workload.volume_bytes();
        composed.workload.plan("run", bytes, u64::MAX)
    };
    let plan = planned_for(&composed);
    assert_eq!((plan.population, plan.shape.bytes), (978_469, 64 << 30));
    assert_eq!(plan.shape.concurrency, 8);
    assert_eq!(composed.held(&plan), Ok(()));

    let changed = |from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        Composed::parse(text.replace(from, to).as_bytes()).unwrap()
    };
    let lesser = changed(
        "\"attach_budget_bytes\": 536870912",
        "\"attach_budget_bytes\": 268435456",
    );
    let refused = lesser.held(&planned_for(&lesser)).unwrap_err();
    assert!(refused.ends_with(": Envelope"), "{refused}");
    let fuller = changed(
        "\"population_objects\": 978469",
        "\"population_objects\": 978470",
    );
    let refused = fuller.held(&planned_for(&fuller)).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 978470 objects charge 16633990 units at the weighted mean of their classes, and a tenure's payload offers 16633975"
    );

    let sized_by = |new: u64| {
        let mut sized = plan.clone();
        sized.shape.keys += new;
        sized
    };
    let offers = |new: u64| {
        let refused = composed.held(&sized_by(new)).unwrap_err();
        let stated = "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 978469 objects charge 16633973 units at the weighted mean of their classes, and a tenure's payload offers ";
        refused
            .strip_prefix(stated)
            .map(str::to_owned)
            .ok_or(refused)
    };
    assert_eq!(offers(38).as_deref(), Ok("16633971"));
    assert_eq!(
        offers(17_860).as_deref(),
        Ok("16631363"),
        "seed 1's new keys"
    );
    assert_eq!(
        offers(360_000).as_deref(),
        Ok("16581295"),
        "a new key for each open row"
    );
    assert_eq!(composed.held(&sized_by(37)), Ok(()));
    for new in [38, 17_860] {
        assert_eq!(composed.attached(&sized_by(new)), Ok(()), "{new} new keys");
    }
    let refused = composed.attached(&sized_by(360_000)).unwrap_err();
    assert!(refused.ends_with(": Envelope"), "{refused}");
    let refused = lesser.attached(&sized_by(17_860)).unwrap_err();
    assert!(refused.ends_with(": Envelope"), "{refused}");

    let dry = charged(&plan.shape, Arena::Cell).unwrap();
    let history = 262_144 * (8 + 8 * 48) + 65_535 * 9;
    let room = composed.member.room(978_469);
    assert_eq!((history, room), (103_350_263, Some((1 << 29) - history)));
    let lesser_room = lesser.member.room(978_469);
    assert_eq!(lesser_room, Some((1 << 28) - history));
    let values = plan.shape.values();
    let disk = Dry::new(plan.shape.bytes, &values, limits().unwrap()).unwrap();
    let file = OwnerFile {
        serial: String::new(),
        session: 0,
        captured: Captured {
            named: NamedCheckpoint {
                units: 23_867,
                ..NamedCheckpoint::default()
            },
            entries: 978_469,
        },
        nonce: 0,
    };
    let pools = Arena::Cell.pools(&plan.shape).unwrap();
    let layout = plan.shape.admitted().unwrap();
    let warm = |budget: usize| {
        let planner = Planner {
            table_depth: values.table_depth,
            tick: TICK,
            budget,
        };
        let of = (&plan.shape, layout);
        planned((planner, &pools), &disk, of, &file, session_at(1, 0))
    };
    let envelope = warm(room.unwrap()).unwrap();
    assert!(dry == envelope && envelope + history <= 1 << 29);
    assert!(
        lesser_room.unwrap() < dry,
        "the cell's budget refuses the dry charge"
    );
    assert_eq!(warm(envelope), Ok(envelope));
    assert_eq!(warm(envelope - 1), Err("Envelope".to_owned()));
    assert_eq!(warm(lesser_room.unwrap()), Err("Envelope".to_owned()));
}
