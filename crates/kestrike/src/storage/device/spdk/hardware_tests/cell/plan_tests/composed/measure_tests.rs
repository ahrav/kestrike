use std::collections::HashMap;

use super::cell::binding::{self, BOOT, OwnerLock, RecordStep, Scripted};
use super::cell::binding_tests::{Bound, RESTORED, SERIAL};
use super::cell::commands_tests::listed;
use super::cell::inputs::Inputs;
use super::cell::inputs_tests::{admitted, given};
use super::cell::measure::{
    Admitted, Claim, Device, admit_by, claimed, clock_us, finished, published_pinned,
    sealing_inputs, unwound,
};
use super::cell::measure_steps_tests::identity_of;
use super::cell::measure_tests::{
    clock, inputs, invocations, on_low_cpus, provenance, sh, shell_word, stand_in,
};
use super::cell::owner_tests::{Scratch, scripted};
use super::cell::record::{Attached, Binding, Unjudged, cell_ended, identity};
use super::cell::state;
use super::cell::tools::sha256_of;
use super::file::COMPOSED;
use super::input::Composed;
use super::input_tests::{TAPE, WORKLOAD};
use super::measure::{
    USAGE, begun_composed, captured_in, checked, judged, of_run, published, retired, taped,
};
use super::tape::Taped;

const PLAIN: &str = include_str!("../../fixtures/workload.json");
const MEASURED: &str =
    r#"MEASURE {"target": "made-composed.steady-p99", "value": 2, "low": 1, "high": 3}"#;

fn composed_inputs(scratch: &Scratch) -> HashMap<String, String> {
    let workload = scratch.path().join("composed.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    let changes = [("WORKLOAD", workload.to_str().unwrap()), ("SEED", "34")];
    given(&admitted(scratch), &changes)
}

fn refusal(whole: &HashMap<String, String>, changes: &[(&str, &str)]) -> String {
    let changed = given(whole, changes);
    let read = on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)));
    match read {
        Ok(_) => panic!("the input check takes {changes:?}"),
        Err(refused) => refused,
    }
}

#[test]
fn the_input_check_takes_a_composed_file_and_a_step_gate_and_refuses_a_plain_file_and_an_input_at_the_composed_file_s_name()
 {
    use std::os::fd::AsRawFd;
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let read = on_low_cpus(|| checked(&|name| whole.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(read.composed.sha256, sha256_of(WORKLOAD.as_bytes()));
    assert_eq!(read.composed.member.retired_units, 150);
    assert_eq!((read.plan.shape.bytes, read.plan.population), (1 << 30, 8));
    assert_eq!(read.inputs.seed, 34);

    let plain = scratch.path().join("plain.json");
    std::fs::write(&plain, PLAIN).unwrap();
    assert_eq!(
        refusal(&whole, &[("WORKLOAD", plain.to_str().unwrap())]),
        "KESTRIKE_CELL_WORKLOAD: composition: the key is missing"
    );
    assert_eq!(
        refusal(&whole, &[("STEP", "1000000,1000001")]),
        "KESTRIKE_CELL_STEP: a descriptor that is no open pipe end of its side"
    );
    assert!(read.step.is_none(), "no gate without the variable");
    let (go, _release) = std::io::pipe().unwrap();
    let (_word, ready) = std::io::pipe().unwrap();
    let pair = format!("{},{}", go.as_raw_fd(), ready.as_raw_fd());
    let gated = given(&whole, &[("STEP", &pair)]);
    let taken = on_low_cpus(|| checked(&|name| gated.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    assert!(taken.step.is_some(), "the gate of two pipe ends");
    assert_eq!(taken.inputs.step, Some((go.as_raw_fd(), ready.as_raw_fd())));
    drop(taken);
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let vacant = state.join("vacant");
    let unread = given(&whole, &[("WC_MANIFEST", vacant.to_str().unwrap())]);
    let taken = on_low_cpus(|| checked(&|name| unread.get(name).cloned().map(Into::into)));
    assert!(
        taken.is_ok(),
        "the control: the input check reads no manifest, so a vacant name passes it"
    );
    for name in [COMPOSED.to_owned(), format!("{COMPOSED}.tmp")] {
        let kept = state.join(name);
        assert_eq!(
            refusal(&whole, &[("WC_MANIFEST", kept.to_str().unwrap())]),
            "KESTRIKE_CELL_WC_MANIFEST",
            "a reserved name that holds no entry yet"
        );
        std::fs::write(&kept, WORKLOAD).unwrap();
        let kept = kept.to_str().unwrap();
        assert_eq!(refusal(&whole, &[("TOP", kept)]), "KESTRIKE_CELL_TOP");
        assert_eq!(
            refusal(&whole, &[("WORKLOAD", kept)]),
            "KESTRIKE_CELL_WORKLOAD"
        );
    }
    assert_eq!(refusal(&whole, &[("SEED", "6")]), "KESTRIKE_CELL_SEED");
    assert_eq!(
        refusal(&whole, &[("BYTES", "2147483648")]),
        "KESTRIKE_CELL_BYTES"
    );
}

/// A start form whose composed check calls no reader of the owner takes `product`, one that reads the owner behind the compare refuses an empty compare first, and one that reads the owner where the end's word is unset alone takes each row beside `ENDS=saturation`, where no reader of the end asks for the owner. In both forms the check refuses an owner's word that is no UTF-8 beside that set end, in the reader's words; a form that reads the word lossily states the rule of the one word there. In both forms it refuses, with no owner named, a word that stands beside `product` alone, by the word's name and whether the end's word is unset or set; a form that reads no word of the product's table where the owner is unset takes both rows. The head form's composed check refuses a set owner in words of its own, which the case below holds, so there this case ends behind those rows.
#[test]
fn the_start_form_s_composed_check_admits_an_unset_owner_and_refuses_a_set_one_ahead_of_the_compare()
 {
    use std::os::unix::ffi::OsStringExt;
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let unset = on_low_cpus(|| checked(&|name| whole.get(name).cloned().map(Into::into)));
    assert_eq!(unset.map(drop), Ok(()), "an unset owner");
    let (class, end) = (("CLASS", "characterization"), ("ENDS", "saturation"));
    let ended = given(&whole, &[class, end]);
    let torn = |name: &str| match name {
        "KESTRIKE_CELL_OWNER" => Some(std::ffi::OsString::from_vec(vec![0xff])),
        name => ended.get(name).cloned().map(Into::into),
    };
    assert_eq!(
        on_low_cpus(|| checked(&torn)).map(drop),
        Err("KESTRIKE_CELL_OWNER: \u{fffd}: a value in UTF-8".to_owned())
    );
    let beside = "KESTRIKE_CELL_STORE_MS: a word beside KESTRIKE_CELL_OWNER=product alone";
    assert_eq!(refusal(&whole, &[("STORE_MS", "20")]), beside);
    assert_eq!(refusal(&whole, &[class, end, ("STORE_MS", "20")]), beside);
    if include_str!("../../binding.rs") != include_str!("../../binding_start.rs") {
        return;
    }
    assert_eq!(
        refusal(&whole, &[("OWNER", "product")]),
        "KESTRIKE_CELL_OWNER: product: the start form of the cell starts no owner of the product's"
    );
    assert_eq!(
        refusal(&whole, &[("OWNER", ""), ("COMPARE", "")]),
        "KESTRIKE_CELL_OWNER: : the one word is product"
    );
    let unserved = "the start form of the cell starts no owner of the product's";
    let one = "the one word is product";
    for (word, rule) in [("product", unserved), ("", one), ("cell", one)] {
        assert_eq!(
            refusal(&whole, &[class, end, ("OWNER", word)]),
            format!("KESTRIKE_CELL_OWNER: {word}: {rule}")
        );
    }
    let unset = on_low_cpus(|| checked(&|name| ended.get(name).cloned().map(Into::into)));
    assert_eq!(unset.map(drop), Ok(()), "an unset owner beside a set end");
}

super::cell::binding::head_form! {
/// The head form's composed check refuses each set owner, and with the owner unset a word that stands beside `product` alone, whether the end's word is unset or set; an unset owner with no such word passes beside a set end. A head form whose check reads nothing of the owner takes every row beside `ENDS=saturation`, where no reader of the end asks for the owner, and answers `product` with the refusal of a word of the product's run; one that reads the owner behind the compare and the end refuses the empty compare first. The start form refuses a set owner in its own words, which the case above holds with the two rows of a word beside `product` that both forms refuse alike, so the start tree compiles no line of this case.
#[test]
fn the_head_form_s_composed_check_refuses_a_set_owner_and_a_word_beside_product_whatever_the_end_holds()
 {
    type Changes<'c> = &'c [(&'c str, &'c str)];
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let answer = |changes: Changes<'_>| {
        let changed = given(&whole, changes);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into))).map(drop)
    };
    let owner = |word: &str, rule: &str| Err(format!("KESTRIKE_CELL_OWNER: {word}: {rule}"));
    let one = "the one word is product";
    let unserved = "the composed measure starts no owner of the product's";
    let beside = "KESTRIKE_CELL_STORE_MS: a word beside KESTRIKE_CELL_OWNER=product alone";
    let (class, end) = (("CLASS", "characterization"), ("ENDS", "saturation"));
    let rows: [(Changes<'_>, Result<(), String>); 10] = [
        (&[("OWNER", "cell")], owner("cell", one)),
        (&[("OWNER", "")], owner("", one)),
        (&[("OWNER", "product")], owner("product", unserved)),
        (&[class, end, ("OWNER", "cell")], owner("cell", one)),
        (&[class, end, ("OWNER", "")], owner("", one)),
        (
            &[class, end, ("OWNER", "product")],
            owner("product", unserved),
        ),
        (
            &[("OWNER", "product"), ("COMPARE", ""), ("ENDS", "")],
            owner("product", unserved),
        ),
        (&[("STORE_MS", "20")], Err(beside.to_owned())),
        (&[class, end, ("STORE_MS", "20")], Err(beside.to_owned())),
        (&[class, end], Ok(())),
    ];
    let answered = rows
        .each_ref()
        .map(|(changes, _)| (*changes, answer(changes)));
    assert_eq!(answered, rows);
}
}

#[test]
fn the_input_check_refuses_a_stated_rate_of_a_kind_the_product_plans_no_start_for_and_makes_no_state_directory()
 {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let rates = [
        ("VOLUME_IOPS", "256000"),
        ("VOLUME_BYTES_PER_SEC", "4194304000"),
    ];
    // The head form's `granted` refuses the rates in the plan's words. The start form's refuses every stated rate by the two variables' names, since the start commit's crate plans no start from a rate.
    let named = match include_str!("../../binding.rs") != include_str!("../../binding_start.rs") {
        true => {
            "KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC: the product plans no \
             start for the kind made-composed"
        }
        false => {
            "KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC: the start commit's \
             crate plans no start from a rate"
        }
    };
    assert_eq!(refusal(&whole, &rates), named);
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn the_input_check_reads_the_phases_of_fills_the_end_and_the_compare_and_refuses_each_beside_a_sealed_class()
 {
    use super::cell::measure::{SEALED_FIVE, SEALED_WHOLE};
    use super::cell::ops::Compare;
    use super::cell::phases::End;
    use super::input::Fills;
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let check = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let words = |changes: &[(&str, &str)]| {
        let read = check(changes).unwrap_or_else(|why| panic!("{changes:?}: {why}"));
        let spare = read.composed.member.spare_slots;
        (
            read.fills,
            read.end == End::Saturation,
            read.compare == Compare::Edges,
            spare,
        )
    };
    let fills = |load: bool, reads: bool, seconds: u64| Fills {
        load,
        reads,
        seconds,
    };
    let none = fills(false, false, 0);
    assert_eq!(words(&[]), (none, false, false, 0));
    let class = ("CLASS", "characterization");
    assert_eq!(words(&[class]), (none, false, false, 0));
    let all = [
        class,
        ("FILLS", "load,reads"),
        ("FILLS_S", "30"),
        ("ENDS", "saturation"),
        ("COMPARE", "edges"),
    ];
    assert_eq!(
        words(&all),
        (fills(true, true, 30), true, true, 2 + 150),
        "a slot for each of the 2 requests in flight and each of the 150 retired units"
    );
    let unset_seconds = (fills(true, false, 120), false, false, 152);
    assert_eq!(words(&[class, ("FILLS", "load")]), unset_seconds);
    let reads = (fills(false, true, 3600), false, false, 152);
    assert_eq!(
        words(&[class, ("FILLS", "reads"), ("FILLS_S", "3600")]),
        reads
    );

    let refused = |changes: &[(&str, &str)]| check(changes).map(drop).unwrap_err();
    let rule = "load, reads or load,reads";
    for word in ["reads,load", "load,", "fills", ""] {
        assert_eq!(
            refused(&[class, ("FILLS", word)]),
            format!("KESTRIKE_CELL_FILLS: {word}: {rule}")
        );
    }
    let rule = "1 to 3600 seconds in digits alone, beside a set KESTRIKE_CELL_FILLS";
    for seconds in ["0", "3601", "30s", "+30", ""] {
        assert_eq!(
            refused(&[class, ("FILLS", "load"), ("FILLS_S", seconds)]),
            format!("KESTRIKE_CELL_FILLS_S: {seconds}: {rule}")
        );
    }
    assert_eq!(
        refused(&[class, ("FILLS_S", "30")]),
        format!("KESTRIKE_CELL_FILLS_S: 30: {rule}")
    );
    for class in ["baseline", "noise"] {
        let class = ("CLASS", class);
        assert_eq!(
            refused(&[class, ("FILLS", "load,reads")]),
            format!("KESTRIKE_CELL_FILLS: load,reads: {SEALED_FIVE}")
        );
        assert_eq!(
            refused(&[class, ("ENDS", "saturation")]),
            format!("KESTRIKE_CELL_ENDS: saturation: {SEALED_FIVE}")
        );
        assert_eq!(
            refused(&[class, ("COMPARE", "edges")]),
            format!("KESTRIKE_CELL_COMPARE: edges: {SEALED_WHOLE}")
        );
    }
}

#[test]
fn the_input_check_takes_the_two_counts_in_flight_beside_a_shape_record_and_plans_for_the_fills() {
    use super::cell::measure::{FILLS_SHAPED, SEALED_FILLS, SEALED_GETS};
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let check = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let refused = |changes: &[(&str, &str)]| check(changes).map(drop).unwrap_err();
    let named =
        |name: &str, word: &str, rule: &str| format!("KESTRIKE_CELL_{name}: {word}: {rule}");
    let (gets, fills) = ("GETS_IN_FLIGHT", "FILLS_IN_FLIGHT");
    for sealed in ["baseline", "noise"] {
        let class = ("CLASS", sealed);
        assert_eq!(
            refused(&[class, (fills, "4")]),
            named(fills, "4", SEALED_FILLS)
        );
        assert_eq!(
            refused(&[class, (gets, "plan")]),
            named(gets, "plan", SEALED_GETS)
        );
    }
    let class = ("CLASS", "characterization");
    assert_eq!(
        refused(&[class, (gets, "2")]),
        named(gets, "2", FILLS_SHAPED)
    );
    assert_eq!(
        refused(&[class, (fills, "2")]),
        named(fills, "2", FILLS_SHAPED)
    );

    let shaped = scratch.path().join("shape.json");
    let members = r#"{"read_ops":32,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    std::fs::write(&shaped, members).unwrap();
    let shape = ("SHAPE", shaped.to_str().unwrap());
    let phase = ("FILLS", "load");
    let unset = check(&[class, shape, phase]).unwrap();
    let counts = |read: &super::measure::Checked| {
        let shape = &read.plan.shape;
        (shape.values().gets, shape.filling())
    };
    assert_eq!(counts(&unset), (None, 2), "the file's one count");
    assert_eq!(unset.composed.member.spare_slots, 2 + 150);
    let apart = check(&[class, shape, phase, (gets, "8"), (fills, "1")]).unwrap();
    assert_eq!(counts(&apart), (Some(8), 1));
    assert_eq!(
        apart.composed.member.spare_slots,
        1 + 150,
        "a slot for the one fill in flight and each of the 150 retired units"
    );
    let hits = check(&[class, shape, phase, (gets, "8")]).unwrap();
    assert_eq!(
        counts(&hits),
        (Some(8), 2),
        "the unset fills stand at the file's count"
    );

    let rule = "a count at or below the 32 read operations of the run's shape";
    assert_eq!(
        refused(&[class, shape, (gets, "33")]),
        named(gets, "33", rule)
    );
    let rule = "counts whose requests in flight hold at most the 56 lease credits of the tenure's storage, twice the larger count and 16: 20 gets hold one each and 20 fills two each, 60 together";
    assert_eq!(
        refused(&[class, shape, (gets, "20"), (fills, "20")]),
        named(gets, "20", rule)
    );
}

#[test]
fn the_record_s_member_full_states_the_drive_the_boot_the_span_the_settings_and_each_phase_s_commands()
 {
    use super::measure::{CONDITION, MARKS, full};
    let device = Device {
        serial: "vol0123".to_owned(),
        namespace: "1".to_owned(),
        size: 1 << 30,
        step: Binding::Bind,
        bound: None,
        resolved: None,
        boot: "6f2a9a1c-0000-4000-8000-000000000001".to_owned(),
    };
    let settings = serde_json::json!({"ends": "saturation"});
    let commands = vec![
        ("load", [0, 12]),
        ("fills-load", [0, 7]),
        ("steady", [5, 3]),
    ];
    let stated = full(&device, 1 << 30, (Some(settings.clone()), commands));
    let expected = serde_json::json!({
        "drive": {"serial": "vol0123", "namespace": "1"},
        "boot": "6f2a9a1c-0000-4000-8000-000000000001",
        "span_bytes": 1_073_741_824u64,
        "condition": CONDITION,
        "marks": MARKS,
        "settings": settings,
        "commands": {
            "load": {"reads": 0, "writes": 12},
            "fills-load": {"reads": 0, "writes": 7},
            "steady": {"reads": 5, "writes": 3},
        },
    });
    assert_eq!(stated, expected);
    assert!(MARKS.contains("the measuring cell's") && MARKS.contains("where the product keeps"));
    let unrun = full(&device, 1 << 30, (None, Vec::new()));
    assert_eq!(
        (&unrun["settings"], &unrun["commands"]),
        (&serde_json::Value::Null, &serde_json::json!({}))
    );
}

#[test]
fn with_no_shape_named_the_input_check_takes_the_product_s_shape_of_the_file_s_kind_and_the_clock_word_of_the_measure_command()
 {
    use super::cell::clocked::Provider;
    use super::cell::shape::Record;
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let kind = "\"kind\": \"made-composed\"";
    assert_eq!(WORKLOAD.matches(kind).count(), 1);
    let check = |word: &str, changes: &[(&str, &str)]| {
        let workload = scratch.path().join(format!("{word}.json"));
        let text = WORKLOAD.replace(kind, &format!("\"kind\": \"{word}\""));
        std::fs::write(&workload, text).unwrap();
        let mut changed = given(&whole, &[("WORKLOAD", workload.to_str().unwrap())]);
        changed.extend(given(&HashMap::new(), changes));
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let values = |record: Option<Record>| record.map(|record| record.values());
    let head = include_str!("../../binding.rs") != include_str!("../../binding_start.rs");
    let unset = match binding::clock_segment(None) {
        Some(true) => Provider::Segment,
        _ => Provider::Scripted,
    };
    assert_eq!(unset == Provider::Segment, head);
    for word in ["ebs", "nvme", "hdd"] {
        let read = check(word, &[]).unwrap_or_else(|why| panic!("{word}: {why}"));
        let product = Record::selected(word, None).unwrap();
        assert_eq!(product.is_some(), head, "{word}");
        assert_eq!(values(read.plan.shape.record), values(product), "{word}");
        assert_eq!(read.clock, unset, "{word}: the unset word");
        assert_eq!(
            read.shape, None,
            "{word}: the record states a named file alone"
        );
    }
    let unkinded = check("made-composed", &[]).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        values(unkinded.plan.shape.record),
        None,
        "a kind outside the product's"
    );

    let named = scratch.path().join("shape.json");
    let record = r#"{"read_ops":2,"read_commands":1,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    std::fs::write(&named, record).unwrap();
    let read = check("nvme", &[("SHAPE", named.to_str().unwrap())]).unwrap();
    let stated = Record::parse(record.as_bytes()).unwrap();
    assert_eq!(
        values(read.plan.shape.record),
        Some(stated.values()),
        "a named shape stays"
    );
    let digest = read.shape.as_ref().map(|shape| shape["sha256"].clone());
    assert_eq!(digest, Some(sha256_of(record.as_bytes()).into()));

    let scripted = check("nvme", &[("CLOCK", "scripted")]).unwrap();
    assert_eq!(scripted.clock, Provider::Scripted);
    let refused = check("nvme", &[("CLOCK", "monotonic")])
        .map(drop)
        .unwrap_err();
    let words = binding::CLOCK_WORDS;
    assert_eq!(refused, format!("KESTRIKE_CELL_CLOCK: monotonic: {words}"));
    assert_eq!(words == "segment or scripted", head);
}

#[test]
fn the_input_check_refuses_a_candidate_over_another_native_patch_set_ahead_of_its_input_files() {
    use super::measure::checked_over;
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let (absent, targets) = (
        scratch.path().join("absent"),
        scratch.path().join("targets"),
    );
    std::fs::write(&targets, "").unwrap();
    let (absent, targets) = (absent.to_str().unwrap(), targets.to_str().unwrap());
    let check = |class: &str, sets: (Option<&str>, &str)| {
        let mut changes = vec![("CLASS", class), ("WORKLOAD", absent)];
        if class == "candidate" {
            changes.push(("TARGETS", targets));
        }
        let changed = given(&whole, &changes);
        let var = |name: &str| changed.get(name).cloned().map(Into::into);
        on_low_cpus(|| checked_over(&var, sets)).map(drop)
    };
    let reached = Err("KESTRIKE_CELL_WORKLOAD".to_owned());
    assert_eq!(check("candidate", (Some("3f2a"), "3f2a")), reached);
    assert_eq!(
        check("candidate", (Some("start-form"), "start-form")),
        reached
    );
    let rule = "KESTRIKE_CELL_CLASS: candidate asks for a sealed row, which a run takes over the commit's native library: the install states the patch set";
    assert_eq!(
        check("candidate", (Some("9c1b"), "3f2a")),
        Err(format!("{rule} 9c1b and the commit 3f2a"))
    );
    assert_eq!(
        check("candidate", (None, "3f2a")),
        Err(format!("{rule} none and the commit 3f2a"))
    );
    for class in ["baseline", "noise", "characterization"] {
        for sets in [(Some("9c1b"), "3f2a"), (None, "3f2a")] {
            assert_eq!(check(class, sets), reached, "{class}");
        }
    }
}

#[test]
fn the_composed_judge_holds_the_clock_first_and_a_short_run_to_its_state_directory_and_its_mismatch_count()
 {
    let source = include_str!("measure.rs");
    let counted = "let mismatched = ran.as_ref().map_or(0, |ran| ran.samples.mismatched());";
    let (ahead, behind) = source.split_once(counted).expect("the command counts them");
    assert!(!ahead.contains("ran.map(shed)") && behind.contains("ran.map(shed)"));
    let judged = "        let judge = || {\n            clock_held(&inputs.class, clocks.word(), clocks.cause().as_deref())?;\n            if end == End::Saturation {\n                binding::state_held(sealing.as_ref(), &inputs.state)?;\n                return short_held(mismatched);\n            }\n            let tools = tools.as_ref().map_err(Clone::clone)?;";
    assert_eq!(behind.matches(judged).count(), 1);
}

super::cell::binding::head_form! {
#[test]
fn a_workload_at_72_in_flight_on_nvme_attaches_under_the_plan_s_turn_and_is_refused_by_name_under_the_cell_s()
 {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let changes = [
        ("\"kind\": \"made-composed\"", "\"kind\": \"nvme\""),
        ("\"concurrency\": 2,", "\"concurrency\": 72,"),
        ("\"retired_units\": 150,", "\"retired_units\": 8000,"),
    ];
    let mut text = WORKLOAD.to_owned();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replace(from, to);
    }
    let workload = scratch.path().join("wide.json");
    std::fs::write(&workload, text).unwrap();
    let check = |turn: &str| {
        let changes = [
            ("WORKLOAD", workload.to_str().unwrap()),
            ("CLASS", "characterization"),
            ("TURN", turn),
        ];
        let changed = given(&whole, &changes);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let puts = binding::owner_turn("nvme").expect("the plan's turn").puts;
    let buffers = binding::buffers("nvme", None)
        .unwrap()
        .expect("the plan's buffers")
        .1;
    assert!(
        puts < buffers && buffers <= 72,
        "{puts} PUTs, {buffers} buffers"
    );
    let read = check("plan").unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(read.plan.shape.concurrency, 72);
    assert_eq!(read.turn.as_ref().map(|(turn, _)| turn.puts), Some(puts));
    assert_eq!(read.plan.shape.values().fills, Some(puts));
    let refused = check("cell").map(drop).unwrap_err();
    assert_eq!(refused, "shape-record: ReceiveBuffersBelowFills");
}
}

super::cell::binding::head_form! {
#[test]
fn the_input_check_reads_the_bodies_word_and_the_pace_and_asks_the_kind_s_turn_for_fragments() {
    use super::cell::arrival::{PACE_WHOLE, PLANNED, POOLED, SEALED, Turn, Word};
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let changes = [
        ("\"kind\": \"made-composed\"", "\"kind\": \"nvme\""),
        ("\"concurrency\": 2,", "\"concurrency\": 72,"),
        ("\"retired_units\": 150,", "\"retired_units\": 8000,"),
    ];
    let mut text = WORKLOAD.to_owned();
    for (from, to) in changes {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replace(from, to);
    }
    let workload = scratch.path().join("wide.json");
    std::fs::write(&workload, text).unwrap();
    let check = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let asked = |changes: &[(&str, &str)]| {
        let read = check(changes).unwrap_or_else(|why| panic!("{changes:?}: {why}"));
        read.arrival
    };
    let class = ("CLASS", "characterization");
    let (edges, fragments) = (("COMPARE", "edges"), ("BODIES", "fragments"));
    assert_eq!(asked(&[]), None);
    assert_eq!(asked(&[class, edges]), None);
    assert_eq!(asked(&[class, edges, ("BODIES", "whole")]), None);
    let nvme = [
        class,
        edges,
        fragments,
        ("WORKLOAD", workload.to_str().unwrap()),
        ("TURN", "plan"),
    ];
    let (batch, copy_bytes) = binding::arrival_turn("nvme").expect("the plan's turn");
    let (jobs, threaded) = binding::body_checks("nvme").expect("the plan's checks");
    let turn = Turn {
        fragments: batch,
        copy_bytes,
        jobs,
        threaded,
        edged: super::cell::arrival::EDGED,
    };
    assert_eq!(asked(&nvme), Some((turn, 0)));
    let paced = [&nvme[..], &[("ARRIVAL_US", "250")]].concat();
    assert_eq!(asked(&paced), Some((turn, 250)));

    let refused = |changes: &[(&str, &str)]| check(changes).map(drop).unwrap_err();
    let named = |rule: &str| format!("KESTRIKE_CELL_BODIES: fragments: {rule}");
    assert_eq!(refused(&[class, fragments]), named(POOLED));
    assert_eq!(
        refused(&[class, edges, fragments]),
        named(PLANNED),
        "the host plans no turn for the fixture's kind"
    );
    for sealed in ["baseline", "noise"] {
        assert_eq!(refused(&[("CLASS", sealed), fragments]), named(SEALED));
    }
    assert_eq!(
        refused(&[class, ("BODIES", "pieces")]),
        format!("KESTRIKE_CELL_BODIES: pieces: {}", Word::RULE)
    );
    assert_eq!(
        refused(&[class, ("ARRIVAL_US", "5")]),
        format!("KESTRIKE_CELL_ARRIVAL_US: 5: {PACE_WHOLE}")
    );
}
}

super::cell::binding::head_form! {
    #[test]
    fn under_the_planned_turn_the_input_check_takes_the_product_s_shape_with_a_fill_record_for_each_put_and_the_attach_runs_it()
     {
        use super::cell::clocked::{Clocked, Clocks};
        use super::cell::owner::{CellRig, shut};
        use super::cell::shape::{Record, Values};
        use super::cell::sim::Sim;
        use super::rig::{Composed, Opening};
        use crate::storage::test_platform::TestPlatform;
        use crate::storage::volume_fixture::facts_for;
        use crate::storage::{AttachFacts, QueueGrant};
        fn facts_of(word: &str, capacity: u64) -> Option<AttachFacts> {
            let (kind, shape) = crate::host::plan::planned_shape(word);
            let mut facts = facts_for(capacity, shape.buffer_bytes);
            facts.kind = kind;
            facts.identify.grant(QueueGrant {
                entries: 128,
                commands: 96,
                pairs: crate::storage::AttachShape::queue_pairs(kind),
                part: 262_144,
            });
            Some(facts)
        }
        let scratch = Scratch::new();
        let whole = composed_inputs(&scratch);
        let members = [
            "\"kind\": \"made-composed\"",
            "\"concurrency\": 2",
            "\"retired_units\": 150",
        ];
        for member in members {
            assert_eq!(WORKLOAD.matches(member).count(), 1, "{member}");
        }
        for word in ["ebs", "nvme", "hdd"] {
            let turn = binding::owner_turn(word).unwrap();
            let product = Record::selected(word, None).unwrap().unwrap().values();
            let (gets, puts) = (product.read_ops, turn.puts);
            if word == "ebs" {
                assert_eq!((gets, puts, product.write_buffers), (8, 4, Some(8)));
            }
            let retired = (u64::from(gets.max(puts)) + 1) * 64;
            let text = WORKLOAD
                .replace(members[0], &format!("\"kind\": \"{word}\""))
                .replace(members[1], &format!("\"concurrency\": {gets}"))
                .replace(members[2], &format!("\"retired_units\": {retired}"));
            let workload = scratch.path().join(format!("{word}-turn.json"));
            std::fs::write(&workload, text).unwrap();
            let path = workload.to_str().unwrap();
            let changes = [
                ("WORKLOAD", path),
                ("TURN", "plan"),
                ("CLASS", "characterization"),
            ];
            let changed = given(&whole, &changes);
            let read = on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)))
                .unwrap_or_else(|why| panic!("{word}: {why}"));
            let shape = read.plan.shape;
            let filled = Values {
                fills: Some(puts),
                ..product
            };
            assert_eq!(shape.values(), filled, "{word}");

            let arena = shape.cell_arena(TestPlatform::heap(4096));
            let storage = shape.storage(false).unwrap();
            let mut rig = Sim::shaped(&arena, &shape);
            rig.facts = Some(match word {
                "nvme" => |capacity| facts_of("nvme", capacity),
                "hdd" => |capacity| facts_of("hdd", capacity),
                _ => |capacity| facts_of("ebs", capacity),
            });
            let clocks = Clocks::scripted();
            let mut wrapped = Composed::over(&mut rig, &shape, read.composed.member);
            wrapped.turn = Some(turn);
            let mut wrapped = wrapped.clocked(Some(&clocks));
            wrapped.opening(false);
            let mut clocked = Clocked::over(&mut wrapped, &clocks);
            let authority = clocked.authority().unwrap();
            let volume = (clocked.try_attach(&storage, authority))
                .unwrap_or_else(|refused| panic!("{word}: {:?}", refused.reason));
            shut(&mut clocked, volume).unwrap();
            let (shape_run, shape_product) = clocks.compared().expect("both objects");
            assert_eq!(shape_run, shape_product, "{word}");
            assert_eq!(shape_run["read_ops"], gets, "{word}");
            assert_eq!(clocks.selected(), Some(true), "{word}");
        }
    }
}

#[test]
fn the_input_check_refuses_an_input_that_crosses_a_link_at_the_composed_file_s_name() {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let [state, outside, plain, alias] =
        ["state", "outside", "plain", "alias"].map(|name| scratch.path().join(name));
    std::fs::create_dir(&state).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("composed.json"), WORKLOAD).unwrap();
    let check = |through: &std::path::Path| {
        let workload = through.join("composed.json");
        let changed = given(&whole, &[("WORKLOAD", workload.to_str().unwrap())]);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)).map(drop))
    };
    std::os::unix::fs::symlink(&outside, &plain).unwrap();
    assert_eq!(check(&plain), Ok(()), "the control: an unreserved link");
    for name in [COMPOSED.to_owned(), format!("{COMPOSED}.tmp")] {
        let link = state.join(&name);
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        std::os::unix::fs::symlink(format!("state/{name}"), &alias).unwrap();
        let refused = Err("KESTRIKE_CELL_WORKLOAD".to_owned());
        assert_eq!(check(&link), refused, "through the link at {name}");
        assert_eq!(check(&alias), refused, "through a link to {name}");
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_file(&alias).unwrap();
    }
}

#[test]
fn the_input_check_of_the_command_holds_the_file_s_population() {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let check = |from: &str, to: &str| {
        assert_eq!(WORKLOAD.matches(from).count(), 1, "{from}");
        let workload = scratch.path().join("other.json");
        std::fs::write(&workload, WORKLOAD.replace(from, to)).unwrap();
        let changed = given(&whole, &[("WORKLOAD", workload.to_str().unwrap())]);
        on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)).map(drop))
    };
    let population = "\"population_objects\": 8";
    assert_eq!(check(population, "\"population_objects\": 7008"), Ok(()));
    let refused = check(population, "\"population_objects\": 20000").unwrap_err();
    assert!(
        refused.starts_with(
            "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 20000 objects charge "
        ),
        "{refused}"
    );
}

/// `checked` treats a dangling link at `cell-record.tmp` as occupied because publication needs that staging name.
#[test]
fn the_input_check_refuses_an_entry_at_the_samples_or_the_record_s_staging_name_and_leaves_it() {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let check =
        || on_low_cpus(|| checked(&|name| whole.get(name).cloned().map(Into::into)).map(drop));
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let earlier = ["cell-composed", "cell-record", "cell-samples"];
    for name in earlier {
        std::fs::write(state.join(name), "an earlier run's\n").unwrap();
    }
    assert_eq!(
        check(),
        Ok(()),
        "the control: no staging name holds an entry"
    );

    let (record, samples) = (
        state.join("cell-record.tmp"),
        state.join("cell-samples.tmp"),
    );
    std::os::unix::fs::symlink(scratch.path().join("absent"), &record).unwrap();
    let refused = "KESTRIKE_CELL_STATE: cell-record.tmp: the staging name is occupied or unread";
    assert_eq!(check(), Err(refused.to_owned()));
    let link = identity_of(&record);
    std::fs::write(&samples, "another writer's staging\n").unwrap();
    let staged = identity_of(&samples);
    let refused = "KESTRIKE_CELL_STATE: cell-samples.tmp: the staging name is occupied or unread";
    assert_eq!(check(), Err(refused.to_owned()));

    assert_eq!(
        (identity_of(&record), identity_of(&samples)),
        (link, staged)
    );
    let kept = std::fs::read_to_string(&samples).unwrap();
    assert_eq!(kept, "another writer's staging\n");
    for name in [record, samples] {
        std::fs::remove_file(name).unwrap();
    }
    assert_eq!(
        check(),
        Ok(()),
        "the control: both staging names are vacant again"
    );
    for owned in [
        "cell-owner-scope.tmp",
        "cell-owner.tmp",
        "soak-store.retiring.tmp",
    ] {
        let staging = state.join(owned);
        std::fs::write(&staging, "another writer's staging\n").unwrap();
        let staged = identity_of(&staging);
        let refused =
            format!("KESTRIKE_CELL_STATE: {owned}: the staging name is occupied or unread");
        assert_eq!(check(), Err(refused));
        assert_eq!(identity_of(&staging), staged);
        std::fs::remove_file(&staging).unwrap();
    }
    for name in earlier {
        let kept = std::fs::read_to_string(state.join(name)).unwrap();
        assert_eq!(kept, "an earlier run's\n", "{name}");
    }
    assert_eq!(listed(&state), earlier);
}

#[test]
fn the_composed_file_is_published_under_its_name_with_a_sealed_copy_and_an_earlier_one_is_removed()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(retired(dir), Ok(()));
    let text = "{\"form\":1}\n";
    let copy = published(dir, text).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join(COMPOSED)).unwrap(), text);
    assert_eq!(copy.sha256(), sha256_of(text.as_bytes()));
    assert_eq!(std::fs::read_to_string(copy.path()).unwrap(), text);
    assert_eq!(retired(dir), Ok(()));
    assert!(!dir.join(COMPOSED).exists());
    std::fs::create_dir(dir.join(COMPOSED)).unwrap();
    assert_eq!(retired(dir), Err(format!("{COMPOSED}: no regular file")));
    let refused = published(dir, text).map(drop).unwrap_err();
    assert!(
        refused.starts_with("cell-composed was not published: "),
        "{refused}"
    );
    assert!(dir.join(COMPOSED).is_dir());
}

/// When only another writer's regular file occupies `COMPOSED.tmp`, `published` creates `COMPOSED` and preserves the staging file's inode and contents.
#[test]
fn a_publication_leaves_an_entry_at_the_composed_name_s_staging_name() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let text = "{\"form\":1}\n";
    let staged = dir.join(format!("{COMPOSED}.tmp"));
    std::fs::write(&staged, "another writer's staging\n").unwrap();
    let staging = identity_of(&staged);
    let copy = published(dir, text).map(|copy| copy.sha256().to_owned());
    let kept = std::fs::read_to_string(&staged).ok();
    assert_eq!(kept.as_deref(), Some("another writer's staging\n"));
    assert_eq!(identity_of(&staged), staging, "by its inode");
    assert_eq!(copy, Ok(sha256_of(text.as_bytes())));
    assert_eq!(std::fs::read_to_string(dir.join(COMPOSED)).unwrap(), text);
    assert_eq!(listed(dir), ["cell-composed", "cell-composed.tmp"]);
}

/// If the directory sync after installation fails, `published` returns an error and removes `COMPOSED` if the name still identifies the installed file. If another writer replaces `COMPOSED` before the sync, `published` preserves the replacement's inode and contents.
#[test]
fn a_failed_publication_removes_its_own_file_and_leaves_one_that_took_the_composed_name() {
    let text = "{\"form\":1}\n";
    let unsynced = || vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let failed = (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let publish = || published(dir, text).map(drop);
    let (refused, reached) = scripted(unsynced(), Box::new(|_| {}), publish);
    assert!(reached.contains(&failed), "premise: {reached:?}");
    assert_eq!(listed(dir), [""; 0], "the publication's own file");
    let refused = refused.unwrap_err();
    assert!(
        refused.starts_with("cell-composed was not published: "),
        "{refused}"
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    let (named, side) = (dir.join(COMPOSED), dir.join("side"));
    std::fs::write(&side, "another writer's lines\n").unwrap();
    let theirs = identity_of(&side);
    let mut arrived = false;
    let arrive = {
        let named = named.clone();
        move |step: RecordStep| {
            if step == RecordStep::DirectorySync && !arrived {
                arrived = true;
                std::fs::rename(&side, &named).unwrap();
            }
        }
    };
    let publish = || published(dir, text).map(drop);
    let (refused, reached) = scripted(unsynced(), Box::new(arrive), publish);
    assert!(reached.contains(&failed), "premise: {reached:?}");
    let kept = std::fs::read_to_string(&named).ok();
    assert_eq!(kept.as_deref(), Some("another writer's lines\n"));
    assert_eq!(identity_of(&named), theirs, "by its inode");
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(listed(dir), [COMPOSED]);
}

#[test]
fn a_retirement_that_finds_no_composed_file_syncs_the_directory_and_leaves_a_file_that_arrives() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (named, side) = (dir.join(COMPOSED), dir.join("side"));
    std::fs::write(&side, "another writer's lines\n").unwrap();
    let theirs = identity_of(&side);
    let mut arrived = false;
    let arrive = {
        let named = named.clone();
        move |_: RecordStep| {
            if !arrived {
                arrived = true;
                std::fs::rename(&side, &named).unwrap();
            }
        }
    };
    let (retired_ahead, reached) = scripted(vec![], Box::new(arrive), || retired(dir));
    let synced = (RecordStep::DirectorySync, None);
    assert!(reached.contains(&synced), "{reached:?}");
    let kept = std::fs::read_to_string(&named).ok();
    assert_eq!(kept.as_deref(), Some("another writer's lines\n"));
    assert_eq!(identity_of(&named), theirs, "by its inode");
    assert_eq!(retired_ahead, Ok(()));
    assert_eq!(listed(dir), [COMPOSED]);

    let scratch = Scratch::new();
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (refused, _) = scripted(unsynced, Box::new(|_| {}), || retired(scratch.path()));
    let refused = refused.unwrap_err();
    assert!(refused.starts_with("cell-composed: "), "{refused}");
}

#[test]
fn a_retirement_whose_composed_file_goes_behind_its_open_syncs_the_directory() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let named = dir.join(COMPOSED);
    std::fs::write(&named, "an earlier run's lines\n").unwrap();
    state::TAKING.set(Some(Box::new(move || {
        std::fs::remove_file(&named).unwrap()
    })));
    let (retired, reached) = scripted(vec![], Box::new(|_| {}), || retired(dir));
    let went = state::TAKING.take().is_none();
    assert!(went, "premise: the file went inside the removal");
    let synced = (RecordStep::DirectorySync, None);
    assert!(reached.contains(&synced), "{reached:?}");
    assert_eq!(retired, Ok(()));
    assert_eq!(listed(dir), [""; 0]);
}

#[test]
fn a_reuse_that_cannot_retire_the_composed_file_hands_its_binding_back_and_ends_1_with_a_record() {
    let _quiet = binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let state = bound.state.as_path();
    let inputs = inputs(state);
    let line = identity(&inputs.base(), SERIAL, "nvme1n1");
    std::fs::write(state.join("cell-identity"), &line).unwrap();
    for name in ["cell-record", "cell-samples"] {
        std::fs::write(state.join(name), "an earlier run's\n").unwrap();
    }
    std::fs::create_dir(state.join(COMPOSED)).unwrap();
    let reused = |_: &OwnerLock| {
        Ok(Device {
            serial: SERIAL.to_owned(),
            namespace: "nvme1n1".to_owned(),
            size: inputs.bytes + 4096,
            step: Binding::Reuse,
            bound: Some(bound.recorded.clone()),
            resolved: None,
            boot: BOOT.to_owned(),
        })
    };
    let user = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(state).unwrap());
    let Admitted { device, lock, left } = admit_by(&inputs.base(), user, reused, claimed).unwrap();
    assert_eq!(left, None, "the admission");
    let began = begun_composed(&binding::held_state(&lock), &device, left);
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    let (cut, standing) = began.expect_err("the beginning is refused");
    assert!(
        bound.record().is_some(),
        "premise: the reused record stands"
    );

    let limit_us = clock_us().unwrap() + 200_000;
    let released = unwound(&device, standing, &bound.binder(), limit_us);
    assert_eq!(
        bound.record(),
        None,
        "the release removed the reused record"
    );
    assert_eq!(bound.overrides().0, RESTORED, "and restored the override");
    let why = format!("KESTRIKE_CELL_STATE: {COMPOSED}: no regular file");
    assert_eq!(cut, why);

    let (sealing, copy) = published_pinned(&inputs.state, &claim, &mut None, None);
    assert!(sealing.is_some() && copy.is_err());
    let judge = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let run = (&inputs, "made-composed");
    let attached = Attached::scripted();
    let end = cell_ended(
        run,
        Err(cut),
        released.clone(),
        judge,
        provenance(),
        attached,
    );
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    assert_eq!(finished(&sealed_in, end, true, &mut Vec::new()), 1);
    let saved = state::read(state, "cell-record").unwrap().unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let ended = (saved["exit"].as_i64(), saved["cut"].as_str());
    assert_eq!(ended, (Some(1), Some(why.as_str())));
    let handed = (saved["kernel_read"].as_str(), saved["release"].as_str());
    let returned = released.as_ref().map_err(String::as_str);
    assert_eq!(handed, (returned.ok().map(String::as_str), returned.err()));
    assert!(state.join(COMPOSED).is_dir(), "the directory stays");
    assert!(!state.join("cell-samples").exists(), "the earlier samples");
}

#[test]
fn a_tape_of_another_file_kind_or_seed_is_refused() {
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, None).unwrap();
    assert_eq!(of_run(&tape, &composed, 34), Ok(()));
    let other = "the tape is of another workload, kind or seed: ";
    assert!(of_run(&tape, &composed, 35).unwrap_err().starts_with(other));
    let spaced = Composed::parse(format!("{WORKLOAD} ").as_bytes()).unwrap();
    assert!(of_run(&tape, &spaced, 34).unwrap_err().starts_with(other));
    let renamed = TAPE.replacen("\"kind\":\"made-composed\"", "\"kind\":\"made-other\"", 1);
    assert_ne!(renamed, TAPE);
    let renamed = Taped::read(&renamed, None).unwrap();
    assert!(
        of_run(&renamed, &composed, 34)
            .unwrap_err()
            .starts_with(other)
    );
}

#[test]
fn the_tape_and_the_judge_start_measure_composed_with_their_words_and_refuse_a_nonzero_exit() {
    let scratch = Scratch::new();
    let mut inputs = inputs(scratch.path());
    inputs.seed = 34;
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let golden = scratch.path().join("golden");
    std::fs::write(&golden, TAPE).unwrap();
    let printed = format!("cat {}", shell_word(&golden));
    stand_in(&inputs, &printed);
    let tape = taped((&inputs, &sh()), &composed, (&mut clock(), u64::MAX));
    assert_eq!(tape, Taped::read(TAPE, None));
    stand_in(&inputs, &format!("{printed}; exit 2"));
    let refused = taped((&inputs, &sh()), &composed, (&mut clock(), u64::MAX));
    assert_eq!(refused, Err("measure-composed tape exited 2".to_owned()));

    let line = r#"MEASURE {"target": "made-composed.steady-p99", "value": 2, "low": 1, "high": 3}"#;
    let [samples, lines, targets] =
        ["samples", "lines", "targets"].map(|name| scratch.path().join(name));
    let judge = |inputs: &Inputs| {
        let files = (samples.as_path(), lines.as_path());
        judged(
            (inputs, &sh()),
            "made-composed",
            files,
            (&mut clock(), u64::MAX),
        )
    };
    stand_in(&inputs, &format!("echo '{line}'"));
    assert_eq!(judge(&inputs), Ok(vec![line.to_owned()]));
    let targeted = Inputs {
        targets: Some(targets.clone()),
        ..inputs.clone()
    };
    assert_eq!(judge(&targeted), Ok(vec![line.to_owned()]));
    stand_in(&inputs, &format!("echo '{line}'; exit 2"));
    let refused = judge(&inputs);
    assert_eq!(refused, Err("measure-composed judge exited 2".to_owned()));

    let word = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let workload = word(&inputs.workload);
    let tape = [
        "measure-composed",
        "tape",
        "--workload",
        &workload,
        "--seed",
        "34",
    ];
    let (samples, lines, targets) = (word(&samples), word(&lines), word(&targets));
    let judge = ["measure-composed", "judge", "--workload", &workload];
    let judge = [&judge[..], &["--samples", &samples, "--composed", &lines]].concat();
    let targeted = [&judge[..], &["--targets", &targets]].concat();
    let handed = [&tape[..], &tape[..], &judge[..], &targeted[..], &judge[..]];
    let calls = invocations(&scratch.path().join("words"));
    assert_eq!(calls, handed);
}

#[test]
fn the_digest_line_is_written_for_a_run_whose_record_states_no_cut_and_for_no_other() {
    use super::cell::ops::Drained;
    use super::cell::owner::Cut;
    use super::cell::record::Provenance;
    use super::measure::{closed_for, completed};
    use super::run_tests::fixture_run;
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let whole = fixture_run().cell;
    assert_eq!(whole.cut, None, "premise: no cut ends the fixture's run");
    let probed = provenance().generator;
    let mut cut = fixture_run().cell;
    cut.cut = Some(Cut::new("limit"));
    let mut drained = fixture_run().cell;
    let reported = Drained { hit: 1, other: 0 };
    drained.drained.push(("steady", reported));
    let unprobed = serde_json::Value::Null;
    let hit = "steady: 1 of its hits reported from the draining state";
    let member = |name: &str, value: Option<serde_json::Value>| {
        let mut other = probed.clone();
        let members = other.as_object_mut().unwrap();
        match value {
            Some(value) => drop(members.insert(name.to_owned(), value)),
            None => drop(members.remove(name).unwrap()),
        }
        other
    };
    let mut renamed = member("share_ppm", None);
    renamed["cost_ppm"] = serde_json::json!(0);
    let others = [
        serde_json::json!({}),
        member("share_ppm", None),
        member("share_ppm", Some(serde_json::json!(-1))),
        member("pattern_us", Some(serde_json::json!("100000"))),
        member("cost_ppm", Some(serde_json::json!(0))),
        renamed,
    ];
    let mut runs = vec![
        (&whole, &probed, None),
        (&whole, &unprobed, Some("generator")),
        (&cut, &probed, Some("limit")),
        (&drained, &probed, Some(hit)),
    ];
    runs.extend(
        others
            .iter()
            .map(|other| (&whole, other, Some("generator"))),
    );
    let samples = "0".repeat(64);
    let unsealed = "the run's lines\n";
    for (ran, generator, stated) in runs {
        let provenance = Provenance {
            generator: generator.clone(),
            ..provenance()
        };
        let judge = || Ok(Vec::new());
        let run = (&inputs, "made-composed");
        let attached = Attached::scripted();
        let end = cell_ended(
            run,
            Ok(ran),
            Ok("read".to_owned()),
            judge,
            provenance,
            attached,
        );
        assert_eq!(end.record["cut"].as_str(), stated, "the record's cut");
        assert_eq!(completed(ran, generator), stated.is_none(), "{stated:?}");
        let mut text = unsealed.to_owned();
        assert_eq!(
            closed_for(&mut text, Some(ran), generator, &samples),
            Ok(())
        );
        match stated {
            Some(cut) => assert_eq!(text, unsealed, "a run cut {cut} takes no digest line"),
            None => {
                let line = text.strip_prefix(unsealed).expect("the lines stand");
                let closes = format!("\",\"samples_sha256\":\"{samples}\"}}\n");
                assert!(line.len() == 171 && line.ends_with(&closes), "{line}");
            }
        }
    }
    let mut text = unsealed.to_owned();
    assert_eq!(closed_for(&mut text, None, &probed, &samples), Ok(()));
    assert_eq!(text, unsealed, "a run that was refused ahead of its phases");

    let source = include_str!("measure.rs");
    let command = &source[source.find("\nfn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let decided = "\n        (Some(lock), Some(mut text), Ok(copy)) => {\n            let uncut = ran.as_ref().ok();\n            closed_for(&mut text, uncut, &provenance.generator, copy.sha256())\n                .and_then(|()| published(&binding::held_state(lock), &text))\n        }\n";
    assert!(
        command.contains(decided),
        "the command hands closed_for its own run, generator and samples digest, and publishes the text it returns"
    );
    for (word, count) in [
        ("closed_for(", 1),
        ("closing(", 0),
        ("published(", 1),
        ("uncut", 2),
        ("composed_busy_relayed(", 1),
        (" busy_relayed(", 0),
    ] {
        assert_eq!(command.matches(word).count(), count, "{word}");
    }
}

#[test]
fn a_judge_that_prints_no_measure_line_fails_the_judgment_where_no_targets_file_is_given() {
    let scratch = Scratch::new();
    let mut inputs = inputs(scratch.path());
    inputs.seed = 34;
    let [samples, lines, targets] =
        ["samples", "lines", "targets"].map(|name| scratch.path().join(name));
    let judge = |inputs: &Inputs| {
        let files = (samples.as_path(), lines.as_path());
        judged(
            (inputs, &sh()),
            "made-composed",
            files,
            (&mut clock(), u64::MAX),
        )
    };
    stand_in(&inputs, "true");
    assert_eq!(inputs.targets, None);
    assert_eq!(
        judge(&inputs),
        Err("measure-composed judge printed no MEASURE line".to_owned())
    );
    let targeted = Inputs {
        targets: Some(targets.clone()),
        ..inputs.clone()
    };
    assert_eq!(
        judge(&targeted),
        Ok(Vec::new()),
        "a targets file that holds no row of the kind gives no line"
    );
}

#[test]
fn the_tape_s_capture_and_parse_take_the_workload_s_bounds_and_the_judge_s_capture_its_own() {
    let scratch = Scratch::new();
    let mut inputs = inputs(scratch.path());
    inputs.seed = 34;
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let golden = scratch.path().join("golden");
    std::fs::write(&golden, TAPE).unwrap();
    let printed = format!("cat {}", shell_word(&golden));
    let bound = (8 + 18 + 8) * 64 + 4096;
    let padded = |lines: usize| format!("{printed}; printf '%{lines}s' '' | tr ' ' '\\n'");
    let tape = |inputs: &Inputs| taped((inputs, &sh()), &composed, (&mut clock(), u64::MAX));
    stand_in(&inputs, &padded(bound - TAPE.len() + 1));
    assert_eq!(
        tape(&inputs),
        Err("cell-tape: printed more than 6272 bytes".to_owned()),
        "one byte past 64 bytes a row of the workload's three sections and 4096 for the head"
    );
    stand_in(&inputs, &padded(bound - TAPE.len()));
    let parsed = tape(&inputs).unwrap_err();
    assert!(
        parsed.ends_with(": a line behind the last section"),
        "a capture at the bound reaches the parse: {parsed}"
    );

    let shorter = TAPE
        .replacen("[2833333,\"replace\",1,1,19]\n", "", 1)
        .replacen("\"rows\":18", "\"rows\":17", 1);
    assert_eq!(shorter.lines().count() + 1, TAPE.lines().count());
    assert_eq!(
        Taped::read(&shorter, None).map(drop),
        Ok(()),
        "the text is a tape of 17 open rows"
    );
    let other = scratch.path().join("shorter");
    std::fs::write(&other, &shorter).unwrap();
    stand_in(&inputs, &format!("cat {}", shell_word(&other)));
    let counted = tape(&inputs).unwrap_err();
    assert!(
        counted.contains("section open declares 17 rows"),
        "the parse holds the tape to the workload's 18 open rows: {counted}"
    );

    stand_in(&inputs, &printed);
    let late = taped((&inputs, &sh()), &composed, (&mut || Some(100), 100));
    assert_eq!(
        late,
        Err("cell-tape: the limit passed ahead of its start".to_owned())
    );

    let [samples, lines] = ["samples", "lines"].map(|name| scratch.path().join(name));
    let files = (samples.as_path(), lines.as_path());
    stand_in(&inputs, "printf '%65537s' ''");
    let over = judged(
        (&inputs, &sh()),
        "made-composed",
        files,
        (&mut clock(), u64::MAX),
    );
    assert_eq!(
        over,
        Err("cell-measures: printed more than 65536 bytes".to_owned())
    );
    stand_in(&inputs, &format!("echo '{MEASURED}'"));
    let late = judged(
        (&inputs, &sh()),
        "made-composed",
        files,
        (&mut || Some(100), 100),
    );
    assert_eq!(
        late,
        Err("cell-measures: the limit passed ahead of its start".to_owned())
    );
}

#[test]
fn the_tape_and_the_judge_read_the_bytes_the_input_check_read_behind_an_edit_and_a_replacement() {
    let scratch = Scratch::new();
    let whole = composed_inputs(&scratch);
    let read = on_low_cpus(|| checked(&|name| whole.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    let source = scratch.path().join("composed.json");
    std::fs::create_dir(&read.inputs.state).unwrap();
    let [golden, seen, other] = ["golden", "seen", "other"].map(|name| scratch.path().join(name));
    std::fs::write(&golden, TAPE).unwrap();
    let copied = format!(
        "while [ $# -gt 1 ]; do [ \"$1\" = --workload ] && cat \"$2\" > {}; shift; done",
        shell_word(&seen)
    );
    let handed = |body: &str| {
        let _ = std::fs::remove_file(&seen);
        stand_in(&read.inputs, &format!("{copied}; {body}"));
    };
    let opened = || std::fs::read_to_string(&seen).ok();
    let edit = || std::fs::write(&source, format!("{WORKLOAD} ")).unwrap();
    let replace = || {
        std::fs::write(&other, PLAIN).unwrap();
        std::fs::rename(&other, &source).unwrap();
    };
    let changes: [&dyn Fn(); 2] = [&edit, &replace];
    for change in changes {
        change();
        assert_ne!(std::fs::read_to_string(&source).unwrap(), WORKLOAD);
        handed(&format!("cat {}", shell_word(&golden)));
        let tape = taped(
            (&read.inputs, &sh()),
            &read.composed,
            (&mut clock(), u64::MAX),
        );
        assert_eq!(opened().as_deref(), Some(WORKLOAD), "the tape's word");
        assert_eq!(tape, Taped::read(TAPE, None));
        handed(&format!("echo '{MEASURED}'"));
        let files = (golden.as_path(), golden.as_path());
        let judging = (&read.inputs, &sh());
        let lines = judged(judging, "made-composed", files, (&mut clock(), u64::MAX));
        assert_eq!(opened().as_deref(), Some(WORKLOAD), "the judge's word");
        assert_eq!(lines, Ok(vec![MEASURED.to_owned()]));
    }
}

#[test]
fn a_tool_s_capture_stages_in_the_admitted_directory_where_the_state_path_names_another() {
    let scratch = Scratch::new();
    let under = std::fs::canonicalize(scratch.path()).unwrap();
    let [state, aside, golden, seen] =
        ["state", "aside", "golden", "seen"].map(|name| under.join(name));
    std::fs::create_dir(&state).unwrap();
    let mut inputs = inputs(&state);
    (inputs.seed, inputs.top) = (34, under.join("script"));
    std::fs::write(&golden, TAPE).unwrap();
    let held = std::fs::File::open(&state);
    let admitted = identity_of(&state);
    std::fs::rename(&state, &aside).unwrap();
    std::fs::create_dir(&state).unwrap();
    let staging = captured_in(&inputs, &held, admitted).unwrap();

    let stages = format!(
        "for fd in /proc/$PPID/fd/*; do link=$(readlink \"$fd\"); case \"$link\" in {}/*'.out (deleted)') echo \"$link\" >> {};; esac; done",
        shell_word(&under),
        shell_word(&seen)
    );
    let stand_in = |body: &str| {
        let script = format!("#!/bin/sh\n{stages}\n{body}\n");
        std::fs::write(&inputs.top, script).unwrap();
    };
    let staged = |name: &str| {
        let noted = std::fs::read_to_string(&seen).unwrap_or_default();
        let _ = std::fs::remove_file(&seen);
        let held = format!("{}/.{name}.", aside.display());
        let stood = !noted.is_empty() && noted.lines().all(|line| line.starts_with(&held));
        assert!(stood, "{name}: {noted:?}");
    };
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    stand_in(&format!("cat {}", shell_word(&golden)));
    let tape = taped((&staging, &sh()), &composed, (&mut clock(), u64::MAX));
    staged("cell-tape");
    assert_eq!(tape, Taped::read(TAPE, None));
    stand_in(&format!("echo '{MEASURED}'"));
    let files = (golden.as_path(), golden.as_path());
    let lines = judged(
        (&staging, &sh()),
        "made-composed",
        files,
        (&mut clock(), u64::MAX),
    );
    staged("cell-measures");
    assert_eq!(lines, Ok(vec![MEASURED.to_owned()]));
    assert_eq!((listed(&state), listed(&aside)), (Vec::new(), Vec::new()));

    let other = captured_in(&inputs, &std::fs::File::open(&state), admitted);
    let another = "KESTRIKE_CELL_STATE: the held directory is another than the admitted one";
    assert_eq!(other.map(drop), Err(another.to_owned()));
    let unopened = Err(std::io::ErrorKind::NotFound.into());
    let unread = "KESTRIKE_CELL_STATE: the admitted directory is unread: NotFound";
    let refused = captured_in(&inputs, &unopened, admitted);
    assert_eq!(refused.map(drop), Err(unread.to_owned()));
}

#[test]
fn the_usage_text_names_the_case_s_path_the_member_s_keys_and_the_budget_s_range() {
    let module = module_path!();
    let module = module.split_once("::").unwrap().1;
    let case = module.replace("measure_tests", "measure::measure");
    assert!(USAGE.contains(&format!("--ignored --exact {case} --nocapture")));
    for stated in [
        "retired_units",
        "invalidate_share",
        "replace_share",
        "attach_budget_bytes (a power of two from 268435456 to\n4294967296)",
        "Each attach takes as its budget attach_budget_bytes less the invalidation history, the bytes of a\ncoverage table of one entry for each key of sizes.population_objects",
        "command holds the plan that the tape's new keys size to its watermarks and to the dry charge",
        "It takes KESTRIKE_CELL_STEP as that command does, with its own words",
        "fills-load, fills-back, steady and saturation",
        "It waits at no restart and no refill.",
        "KESTRIKE_CELL_TOOLS\nnames a build that holds measure-composed with its words tape and judge",
    ] {
        assert!(USAGE.contains(stated), "{stated}");
    }
}

#[test]
fn the_composed_measure_probes_with_the_admitted_serial_and_reads_sysfs_counts_as_the_cell_does() {
    let source = include_str!("measure.rs");
    let tokens = crate::oracle::guard_tests::tokens(source).concat();
    let probe = "device_of(&inputs.base(),inputs.admitted_serial.as_deref(),&*binder,lock,)";
    assert_eq!(
        tokens.matches(probe).count(),
        1,
        "the probe is given the serial"
    );
    assert_eq!(tokens.matches("device(&inputs.base()").count(), 0);
    let count = "fnfree_pages(count:&Path)->Option<u64>{free_pages_of(Path::new(\"\"),count)}";
    assert_eq!(
        source
            .matches("free_pages_of(Path::new(\"/sys\"), count)")
            .count(),
        1
    );
    assert_eq!(tokens.matches(count).count(), 1, "the count's reader");
    assert_eq!(tokens.matches("shown_attribute").count(), 0);
}

super::cell::binding::head_form! {
    #[test]
    fn a_composed_run_under_the_shipped_clock_takes_the_recovery_share_of_its_kind_s_plan() {
        use super::cell::shape::Record;
        let scratch = Scratch::new();
        let whole = composed_inputs(&scratch);
        let gets = Record::selected("ebs", None).unwrap().unwrap().values().read_ops;
        let changes = [
            (
                "\"kind\": \"made-composed\"",
                "\"kind\": \"ebs\"".to_owned(),
            ),
            ("\"concurrency\": 2", format!("\"concurrency\": {gets}")),
            (
                "\"retired_units\": 150",
                format!("\"retired_units\": {}", (u64::from(gets) + 1) * 64),
            ),
        ];
        let mut text = WORKLOAD.to_owned();
        for (from, to) in changes {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text = text.replace(from, &to);
        }
        let workload = scratch.path().join("ebs-share.json");
        std::fs::write(&workload, text).unwrap();
        let check = |clock: &str| {
            let changes = [
                ("WORKLOAD", workload.to_str().unwrap()),
                ("CLOCK", clock),
                ("TURN", "plan"),
                ("CLASS", "characterization"),
            ];
            let changed = given(&whole, &changes);
            let read = on_low_cpus(|| checked(&|name| changed.get(name).cloned().map(Into::into)));
            let shape = read
                .unwrap_or_else(|why| panic!("{clock}: {why}"))
                .plan
                .shape;
            let stated = shape.record.as_ref().and_then(Record::share);
            (stated, shape.recovery_share().unwrap())
        };
        let (stated, stored) = check("segment");
        assert_eq!(
            stated,
            Some(stored),
            "the shape record states the share its storage takes"
        );
        let planned = (stored.bytes, stored.interval);
        assert_eq!(planned, (67_108_864, 1_000_000), "the plan's share of ebs");
        let (stated, fixture) = check("scripted");
        assert_eq!(stated, None, "the scripted clock keeps the fixture's share");
        assert_ne!(fixture, stored, "the fixture's share is no plan's");
    }
}

#[test]
fn the_measure_s_entry_clears_the_helpers_wait_on_its_thread_ahead_of_its_command_and_a_case_s_thread_keeps_the_default()
 {
    let waits = || crate::storage::volume::WAIT_RECOVERY.with(std::cell::Cell::get);
    let entered = std::thread::spawn(move || {
        let default = waits();
        super::measure::polled();
        (default, waits())
    });
    assert_eq!(entered.join().ok(), Some((true, false)));
    assert!(waits(), "the case's thread starts its pools under the wait");

    let source = include_str!("measure.rs");
    let entry = source.split("\nfn measure() {\n").nth(1);
    let body = entry.and_then(|rest| rest.split("\n}\n").next());
    let order = body.map(|body| (body.find("    polled();\n"), body.find("command(&var)")));
    assert!(
        matches!(order, Some((Some(cleared), Some(command))) if cleared < command),
        "{order:?}"
    );
    let cleared = "WAIT_RECOVERY.with(|wait| wait.set(false))";
    assert_eq!(source.matches(cleared).count(), 1);
    let started = include_str!("../../../../../../volume/helpers.rs");
    let taken = "            wait: WAIT.with(std::cell::Cell::get),\n";
    assert_eq!(started.matches(taken).count(), 1);
    let waited = "        if self.wait && self.running > 0 {\n";
    assert_eq!(started.matches(waited).count(), 1);
}
