use std::io::Write;
use std::path::Path;

use super::cell::binding::session_at;
use super::cell::device::limits;
use super::cell::owner::OwnerFile;
use super::cell::phases::End;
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
        spare_slots: 0,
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
        "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 978470 objects charge 16633990 units at the weighted mean of their classes, and a tenure's payload offers 16633975: the largest population that fits is 978469"
    );

    let sized_by = |new: u64| {
        let mut sized = plan.clone();
        sized.shape.keys += new;
        sized
    };
    let offers = |new: u64| {
        let refused = composed.held(&sized_by(new)).unwrap_err();
        let stated = "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 978469 objects charge 16633973 units at the weighted mean of their classes, and a tenure's payload offers ";
        let offered = refused.strip_prefix(stated);
        let offered = offered.and_then(|rest| rest.split_once(": the largest population"));
        offered
            .map(|(offered, _)| offered.to_owned())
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
    for new in [38, 17_860, 360_000] {
        assert_eq!(composed.attached(&sized_by(new)), Ok(()), "{new} new keys");
    }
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
        format: None,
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

fn of_kind(text: &str, kind: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = format!("verification/measurement/targets/workload-{kind}.json");
    let other = std::fs::read_to_string(root.join(&path));
    let other = other.unwrap_or_else(|error| panic!("{path}: {error}"));
    let member = |text: &str, key: &str| {
        let from = text
            .find(&format!("\"{key}\""))
            .unwrap_or_else(|| panic!("{key}"));
        let end = from + text[from..].find('}').unwrap_or_else(|| panic!("{key}")) + 1;
        text[from..end].to_owned()
    };
    let rated = text.replace(&member(text, "rates"), &member(&other, "rates"));
    let named = "\"kind\": \"ebs\"";
    assert_eq!(rated.matches(named).count(), 1);
    rated.replace(named, &format!("\"kind\": \"{kind}\""))
}

#[test]
fn the_largest_population_that_fits_passes_at_the_rates_of_each_kind_s_file_and_one_more_is_refused_with_it()
 {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        let held = std::fs::symlink_metadata(root.join("verification/measurement/targets"));
        let absent = held.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        assert!(absent, "the start tree holds no targets directory");
        return;
    }
    let text = std::fs::read_to_string(root.join(FULL));
    let text = text.unwrap_or_else(|error| panic!("{FULL}: {error}"));
    let planned_for = |composed: &Composed| {
        let bytes = composed.workload.volume_bytes();
        composed.workload.plan("run", bytes, u64::MAX)
    };
    let rates: [(&str, u64, [u64; 4]); 3] = [
        ("ebs", 1200, [998_869, 18_000, 2_400, 0]),
        ("hdd", 70, [980_399, 1_050, 580, 300]),
        ("nvme", 1200, [998_869, 18_000, 2_400, 0]),
    ];
    for (kind, rate, counted) in rates {
        let text = of_kind(&text, kind);
        assert!(
            text.contains(&format!("\"requests_per_second\": {rate}")),
            "{kind}"
        );
        let mut composed = Composed::parse(text.as_bytes()).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(composed.workload.kind, kind);
        let plan = planned_for(&composed);
        assert_eq!(plan.population, 978_469, "{kind}");
        let [_, _, _, spare] = counted;
        composed.member.spare_slots = spare as usize;
        assert_eq!(
            composed.counted(&plan, End::Refill),
            Some(counted),
            "{kind}"
        );
        assert_eq!(composed.held(&plan), Ok(()), "{kind}");
        assert_eq!(composed.planned(&plan, End::Refill), Ok(()), "{kind}");
        let fuller = text.replace(
            "\"population_objects\": 978469",
            "\"population_objects\": 978470",
        );
        let fuller = Composed::parse(fuller.as_bytes()).unwrap();
        let refused = fuller.held(&planned_for(&fuller)).unwrap_err();
        assert!(
            refused.ends_with(": the largest population that fits is 978469"),
            "{kind}: {refused}"
        );
        let far = text.replace(
            "\"population_objects\": 978469",
            "\"population_objects\": 1200000",
        );
        let far = Composed::parse(far.as_bytes()).unwrap();
        let refused = far.held(&planned_for(&far)).unwrap_err();
        assert!(
            refused.ends_with(": the largest population that fits is 978469"),
            "{kind}: the figure is that of the largest population's own plan: {refused}"
        );
    }
}

#[test]
fn a_file_with_too_little_room_for_retired_units_is_refused_with_the_units_that_hold() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        return;
    }
    let text = std::fs::read_to_string(root.join(FULL));
    let text = text.unwrap_or_else(|error| panic!("{FULL}: {error}"));
    let held = |concurrency: u64, retired: u64| {
        let text = text.replace(
            "\"concurrency\": 8",
            &format!("\"concurrency\": {concurrency}"),
        );
        let text = text.replace(
            "\"retired_units\": 531",
            &format!("\"retired_units\": {retired}"),
        );
        let composed = Composed::parse(text.as_bytes()).unwrap_or_else(|why| panic!("{why}"));
        let bytes = composed.workload.volume_bytes();
        composed.held(&composed.workload.plan("run", bytes, u64::MAX))
    };
    let refused = |retired: u64, room: u64, in_flight: u64| {
        Err(format!(
            "KESTRIKE_CELL_WORKLOAD: composition.retired_units: {retired} units are below the {room} that rates.concurrency + 1 = {in_flight} objects of the largest class's 59 units hold"
        ))
    };
    assert_eq!(held(8, 531), Ok(()));
    assert_eq!(held(8, 530), refused(530, 531, 9));
    assert_eq!(
        held(8, 58),
        refused(58, 531, 9),
        "an allowance below one object is refused by the same rule"
    );
    assert_eq!(held(32, 1947), Ok(()));
    assert_eq!(held(32, 1946), refused(1946, 1947, 33));
    assert_eq!(held(32, 531), refused(531, 1947, 33));
}

#[test]
fn a_file_whose_new_keys_pass_the_owner_s_plan_is_refused_with_the_largest_count_that_holds() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if include_str!("../../binding.rs") == include_str!("../../binding_start.rs") {
        return;
    }
    let text = std::fs::read_to_string(root.join(FULL));
    let text = text.unwrap_or_else(|error| panic!("{FULL}: {error}"));
    let rate = "\"requests_per_second\": 1200";
    assert_eq!(text.matches(rate).count(), 1);
    let text = text.replace(rate, "\"requests_per_second\": 100000");
    let composed = Composed::parse(text.as_bytes()).unwrap_or_else(|why| panic!("{why}"));
    let bytes = composed.workload.volume_bytes();
    let plan = composed.workload.plan("run", bytes, u64::MAX);
    assert_eq!(
        composed.held(&plan),
        Ok(()),
        "the population's own keys pass"
    );
    let count = 978_469 + 1_500_000 + 4 * 5_478;
    let counted = composed.counted(&plan, End::Refill);
    assert_eq!(counted, Some([count, 1_500_000, 21_912, 0]));
    let refused = composed.planned(&plan, End::Refill).unwrap_err();
    let stated = format!(
        ": the input check plans {count} keys, the 978469 of the population, 1500000 expected new keys of the open rows, 21912 above them and 0 spare slots, and the largest count that this plan holds is "
    );
    let (why, most) = refused
        .split_once(&stated)
        .unwrap_or_else(|| panic!("{refused}"));
    let most: u64 = most.parse().unwrap_or_else(|_| panic!("{refused}"));
    assert!(978_469 < most && most < count, "{most}");
    let sized = |keys: u64| {
        let mut sized = plan.clone();
        sized.shape.keys = keys;
        sized
    };
    assert_eq!(composed.attached(&sized(most)), Ok(()));
    let over = |keys: u64| composed.attached(&sized(keys)).err();
    assert!(over(most + 1).is_some(), "one key more is refused");
    assert_eq!(over(count).as_deref(), Some(why));
}
