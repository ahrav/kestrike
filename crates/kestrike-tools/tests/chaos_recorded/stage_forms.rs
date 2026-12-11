//! The decision fault's form depends on whether the judge read the ledger row. Each group
//! pairs limited starts of the validity judge with one frozen case that records the fault at
//! that stage. Only the expected result comes from the witness. The command, evidence,
//! planting and stream dispositions come from each start. A second case compares a limited
//! and an unlimited run to the recorded completion on the same evidence.
//!
//! Each limited start runs under its row's limit as `Room::limit` moves it for the built image.
//! The headroom case starts the starts of [`TIGHTEST`] with the file's `headroom_kib` less and
//! requires the class each has under its limit. Its failure names the image's size, the base and
//! each start's limit, so a start that needs more room above its image reads as that.

use kestrike_tools::json::{self, Object, Value};

use super::super::judges::now;
use super::super::limits::{
    AddressSpace, Observation, Room, compare, eligible, environment, image, listed_locales, whole,
};
use super::super::support::{COMMIT, Document, PYTHON, document, object, text_of};
use super::{CASES, NAME, TEMPLATE, listed, row};

const PREFIX: &str = "cluster-stale-read.ks-cluster-link-faults.0001-sound.";

const FORMS: &[(&str, &[&str])] = &[
    ("address-space-244000", &["address-space-250000"]),
    (
        "judge-2/case-limit-256000.json",
        &[
            "judge-1/case-limit-258000-archive.json",
            "judge-2/case-limit-258000.json",
            "judge-3/case-limit-258000.json",
        ],
    ),
    (
        "judge-2/case-limit-258000.json",
        &[
            "address-space-228000",
            "address-space-236000",
            "address-space-238000",
            "address-space-244000",
        ],
    ),
    (
        "judge-2/case-limit-284000.json",
        &[
            "lc_all-c.address-space-286900",
            "lc_all-c.address-space-286900.stderr-broken",
            "lc_all-c.address-space-286900.stderr-full",
            "lc_all-c.address-space-286900.stderr-closed",
        ],
    ),
];

fn named(doc: &Document, start: &str) -> Object {
    let corpus = |id: &str| doc.rows().find(|r| text_of(r, "id") == id).unwrap();
    if start.starts_with("judge-") {
        let &(file, planting) = CASES.iter().find(|(file, _)| *file == start).unwrap();
        row(corpus(TEMPLATE), file, planting)
    } else {
        corpus(&format!("{PREFIX}{start}")).clone()
    }
}

fn same_evidence(input: &Object, witness: &Object) {
    for name in ["tool", "base", "edits", "args", "cwd"] {
        assert_eq!(input.get(name), witness.get(name), "{name}");
    }
    assert_eq!(environment(input), environment(witness));
    let left = input.get("start").and_then(object).unwrap();
    let right = witness.get("start").and_then(object).unwrap();
    for name in ["integers", "named", "sources", "stdout"] {
        assert_eq!(left.get(name), right.get(name), "{name}");
    }
}

fn loader_refusal(
    doc: &Document,
    observed: &Observation,
    input: &Object,
    start: &str,
    space: AddressSpace,
) -> bool {
    let Some(row) = start.strip_prefix("lc_all-c.address-space-") else {
        return false;
    };
    if row == "21500" {
        let limit = Room::of(doc).limit(input, space).expect("a limited start");
        let limit = limit.checked_mul(1024).expect("a limit in bytes");
        return image().segments > limit && observed.stopped_before_judging(139, b"");
    }
    let image = env!("CARGO_BIN_EXE_kestrike-tools");
    let failed_mapping = |seen: &Observation| {
        let dynamic = std::process::Command::new("readelf")
            .args(["-dW", image])
            .env("LC_ALL", "C")
            .output()
            .expect("read the dynamic section");
        assert!(dynamic.status.success(), "{dynamic:?}");
        let listing = String::from_utf8(dynamic.stdout).expect("readelf writes text");
        listing.lines().filter(|line| line.contains("(NEEDED)"))
            .filter_map(|line| line.split_once("Shared library: [")?.1.strip_suffix(']'))
            .any(|library| {
                let message = format!("{image}: error while loading shared libraries: {library}: failed to map segment from shared object\n");
                seen.stopped_before_judging(127, message.as_bytes())
            })
    };
    if row == "25000" {
        return failed_mapping(observed);
    }
    let exit = match row {
        "25000.stderr-broken" => 141,
        "25000.stderr-full" | "25000.stderr-closed" => 127,
        _ => return false,
    };
    if !observed.stopped_before_judging(exit, b"") {
        return false;
    }
    let plain = named(doc, "lc_all-c.address-space-25000");
    same_evidence(input, &plain);
    assert_eq!(
        whole(input, "address_space"),
        whole(&plain, "address_space")
    );
    failed_mapping(&Observation::run(doc, &plain, space))
}

/// `classify` starts `input` under `space`. A completion that differs from its own recording
/// must match its witness at both that limit and an unlimited start.
fn classify(
    doc: &Document,
    input: &Object,
    since: &str,
    space: AddressSpace,
) -> Result<&'static str, Vec<String>> {
    let observed = Observation::run(doc, input, space);
    let mut differences = observed.against(input, since);
    if differences.is_empty() {
        return Ok("equal");
    }
    let id = text_of(input, "id");
    let start = id.strip_prefix(PREFIX).unwrap_or(id);
    let plain;
    let script = if let Some((base, _)) = start.split_once(".stderr-") {
        plain = named(doc, base);
        same_evidence(input, &plain);
        assert_eq!(
            whole(input, "address_space"),
            whole(&plain, "address_space")
        );
        &plain
    } else {
        input
    };
    if !["stdout", "stderr"]
        .iter()
        .any(|stream| text_of(script, stream).contains("MemoryError"))
    {
        return Err(differences);
    }
    if loader_refusal(doc, &observed, input, start, space) {
        return Ok("(iii)");
    }
    let completion = matches!(
        start,
        "lc_all-c.integers-20000000.address-space-380000" | "judge-2/case-large-list-380000.json"
    );
    let form = if completion {
        Some("judge-2/case-large-list-480000.json")
    } else {
        FORMS
            .iter()
            .find_map(|&(form, starts)| starts.contains(&start).then_some(form))
    };
    if let Some(form) = form {
        let witness = named(doc, form);
        same_evidence(input, &witness);
        let mut faults = observed.against(&witness, since);
        if faults.is_empty() && completion {
            faults = compare(doc, input, &witness, since, AddressSpace::Unlimited);
        }
        if faults.is_empty() {
            return Ok(if completion { "(i)" } else { "(ii)" });
        }
        differences.push(format!("witness {form}: {}", faults.join("; ")));
    }
    Err(differences)
}

#[test]
fn each_eligible_limit_start_has_its_recorded_result_or_a_witness() {
    listed();
    let (doc, _) = document(NAME);
    let locales = listed_locales();
    let since = now();
    let mut faults = Vec::new();
    let room = Room::of(&doc);
    println!(
        "the image maps {} KiB and the limits are counted from {} KiB",
        image().mapped_kib,
        room.base
    );
    let mut check = |input: &Object| {
        let id = text_of(input, "id");
        match classify(&doc, input, &since, AddressSpace::Recorded) {
            Ok(class) => println!("{class}: {id}"),
            Err(differences) => faults.push(format!("{id}: {}", differences.join("; "))),
        }
    };
    assert_eq!(doc.rows().count(), 61);
    for input in doc.rows() {
        if eligible(input, &locales) {
            check(input);
        } else {
            println!("ineligible: {}", text_of(input, "id"));
        }
    }
    for (file, _) in CASES {
        check(&named(&doc, file));
    }
    assert!(
        faults.is_empty(),
        "{} unclassified starts\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// The starts whose results change first as the room above the image shrinks, each with the
/// class it has under its limit: the loader's refusal of a shared library, the decision fault
/// and the verdict on an absent ledger.
const TIGHTEST: [(&str, &str); 3] = [
    ("lc_all-c.address-space-25000", "(iii)"),
    ("lc_all-c.address-space-32000", "equal"),
    ("ledger-absent.lc_all-c.address-space-32000", "equal"),
];

/// `outgrown` starts each start of [`TIGHTEST`] with `spare` kibibytes less than its limit and
/// gives one line for each whose class differs: the start, its limit, the room that limit
/// leaves above the image, and the difference.
fn outgrown(doc: &Document, since: &str, spare: u64) -> Vec<String> {
    let room = Room::of(doc);
    let mapped = image().mapped_kib;
    let mut faults = Vec::new();
    for (start, class) in TIGHTEST {
        let input = named(doc, start);
        let limit = room
            .limit(&input, AddressSpace::Recorded)
            .expect("a limited start");
        let above = i128::from(limit) - i128::from(mapped);
        let found = match classify(doc, &input, since, AddressSpace::Less(spare)) {
            Ok(found) if found == class => continue,
            Ok(found) => format!("its class is {found} where {class} is owed"),
            Err(differences) => differences.join("; "),
        };
        faults.push(format!(
            "{start}: under {limit} KiB, {above} KiB above the image, less {spare} KiB: {found}"
        ));
    }
    faults
}

/// The tool's start needs address space above its image for its shared libraries, its stack
/// and what it allocates ahead of the decision. Where that need grows by more than the stated
/// headroom leaves, the failure names the sizes, so that it reads as growth of the binary.
#[test]
fn the_starts_nearest_the_image_s_size_keep_their_results_with_the_headroom_less() {
    let (doc, _) = document(NAME);
    let room = Room::of(&doc);
    let faults = outgrown(&doc, &now(), room.headroom);
    assert!(
        faults.is_empty(),
        "the tool image maps {} KiB and the limits of {NAME} are counted from {} KiB. With the \
         stated headroom of {} KiB less, {} of the {} starts nearest the image's size lose their \
         results:\n{}\nThe tool's start needs more address space above its image than the rows \
         leave it: the binary has outgrown the headroom. That is growth of the binary's start, a \
         shared library or an allocation ahead of the decision, and no defect of a judge. \
         docs/agents/tools.md states what to do.",
        image().mapped_kib,
        room.base,
        room.headroom,
        faults.len(),
        TIGHTEST.len(),
        faults.join("\n")
    );
}

/// With all the room the decision start has above the image taken off, no start of
/// [`TIGHTEST`] can map the image, so the headroom check reports each with its limit, the room
/// that limit leaves and the signal that ended the start.
#[test]
fn a_start_with_no_room_above_the_image_is_reported_with_its_sizes() {
    let (doc, _) = document(NAME);
    let room = Room::of(&doc);
    let mapped = image().mapped_kib;
    let limit_of = |start: &str| {
        let limit = room.limit(&named(&doc, start), AddressSpace::Recorded);
        limit.expect("a limited start")
    };
    let spare = limit_of(TIGHTEST[1].0)
        .checked_sub(mapped)
        .expect("the decision start's limit holds the image");
    let faults = outgrown(&doc, &now(), spare);
    assert_eq!(faults.len(), TIGHTEST.len(), "{faults:?}");
    for ((start, _), fault) in TIGHTEST.iter().zip(&faults) {
        let limit = limit_of(start);
        let above = i128::from(limit) - i128::from(mapped);
        let lead =
            format!("{start}: under {limit} KiB, {above} KiB above the image, less {spare} KiB: ");
        assert!(fault.starts_with(&lead), "{fault}");
        assert!(fault.contains("gave 139"), "{fault}");
    }
}

#[test]
fn the_decision_fault_matches_the_recording_for_the_stage_reached() {
    listed();
    let (doc, _) = document(NAME);
    let archive = named(&doc, "address-space-256000");
    let since = now();
    let mut faults = Vec::new();
    for &(form, starts) in FORMS {
        let witness = named(&doc, form);
        for &start in starts {
            let input = named(&doc, start);
            same_evidence(&input, &witness);
            if environment(&input)
                .get(std::ffi::OsStr::new("LC_ALL"))
                .unwrap()
                == "C.UTF-8"
                && !eligible(&archive, &[])
            {
                continue;
            }
            let observed = Observation::run(&doc, &input, AddressSpace::Recorded);
            if observed.against(&input, &since).is_empty() {
                continue;
            }
            let differences = observed.against(&witness, &since);
            if !differences.is_empty() {
                faults.push(format!("{start} vs {form}: {}", differences.join("; ")));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn the_built_validity_judge_files_the_recorded_retry_receipt_under_the_script_limit() {
    let (doc, _) = document(NAME);
    let mut row = named(&doc, "judge-3/case-c3-decision-memoryerror.json");
    let Value::Object(oracle) = json::parse_unique(include_str!(
        "../../src/chaos_judges/core/retry_recorded.json"
    ))
    .unwrap() else {
        panic!("the recording is an object")
    };
    assert_eq!(text_of(&oracle, "commit"), COMMIT);
    assert_eq!(text_of(&oracle, "python"), PYTHON);
    assert_eq!(oracle.get("script"), row.get("tool"));
    assert_eq!(
        oracle.get("limit_bytes"),
        Some(&super::integer(409_600_000))
    );
    assert_eq!(
        super::member(&row, &["start", "address_space"]),
        &super::integer(400_000)
    );
    let Some(Value::Array(edits)) = row.get_mut("edits") else {
        panic!("the row holds edits")
    };
    let mut late = Object::new();
    late.insert(
        "path",
        Value::String("chaos/runs/cluster-stale-read/unread.txt".into()),
    );
    late.insert("text", Value::String("digest pass\n".into()));
    edits.push(Value::Object(late));
    let Some(Value::Array(written)) = row.get_mut("written") else {
        panic!("one receipt")
    };
    let [Value::Object(file)] = &mut written[..] else {
        panic!("one receipt")
    };
    file.insert(
        "text",
        Value::String(super::masked(text_of(&oracle, "receipt")).into()),
    );
    for key in ["stdout", "stderr", "exit"] {
        row.insert(key, oracle.get(key).unwrap().clone());
    }
    let differences = compare(&doc, &row, &row, &now(), AddressSpace::Recorded);
    assert!(differences.is_empty(), "{}", differences.join("; "));
}

#[test]
fn both_large_records_give_the_recorded_completion_with_and_without_the_limit() {
    listed();
    let (doc, _) = document(NAME);
    let completed = named(&doc, "judge-2/case-large-list-480000.json");
    let since = now();
    for start in [
        "lc_all-c.integers-20000000.address-space-380000",
        "judge-2/case-large-list-380000.json",
    ] {
        let input = named(&doc, start);
        same_evidence(&input, &completed);
        for limit in [AddressSpace::Recorded, AddressSpace::Unlimited] {
            let differences = compare(&doc, &input, &completed, &since, limit);
            assert!(
                differences.is_empty(),
                "{start}: {}",
                differences.join("; ")
            );
        }
    }
}
