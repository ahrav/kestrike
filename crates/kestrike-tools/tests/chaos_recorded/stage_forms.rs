//! The decision fault's form depends on whether the judge read the ledger row. Each group
//! pairs limited starts of the validity judge with one frozen case that records the fault at
//! that stage. Only the expected result comes from the witness. The command, evidence,
//! planting and stream dispositions come from each start. A second case compares a limited
//! and an unlimited run to the recorded completion on the same evidence.
//!
//! Each limited start runs under its row's limit as `Room::limit` moves it for the built image.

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

fn loader_refusal(doc: &Document, observed: &Observation, input: &Object, start: &str) -> bool {
    let Some(limit) = observed.limit() else {
        return false;
    };
    let Some(row) = start.strip_prefix("lc_all-c.address-space-") else {
        return false;
    };
    if row == "21500" {
        return image().outsized(limit) && observed.stopped_before_judging(139, b"");
    }
    let binary = env!("CARGO_BIN_EXE_kestrike-tools");
    let failed_mapping = |seen: &Observation| {
        let dynamic = std::process::Command::new("readelf")
            .args(["-dW", binary])
            .env("LC_ALL", "C")
            .output()
            .expect("read the dynamic section");
        assert!(dynamic.status.success(), "{dynamic:?}");
        let listing = String::from_utf8(dynamic.stdout).expect("readelf writes text");
        listing.lines().filter(|line| line.contains("(NEEDED)"))
            .filter_map(|line| line.split_once("Shared library: [")?.1.strip_suffix(']'))
            .any(|library| {
                let message = format!("{binary}: error while loading shared libraries: {library}: failed to map segment from shared object\n");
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
    let rerun = Observation::run(doc, &plain, observed.space());
    assert_eq!(rerun.limit(), Some(limit));
    failed_mapping(&rerun)
}

/// `classify` starts `input` under `space`. A completion that differs from its own recording
/// must match its witness at both that limit and an unlimited start.
fn classify(
    doc: &Document,
    input: &Object,
    since: &str,
    space: AddressSpace,
) -> Result<&'static str, Vec<String>> {
    judged(doc, &Observation::run(doc, input, space), input, since)
}

/// `judged` returns the class of `observed`, the run of `input`, or the differences from
/// `input` that prevent classification.
fn judged(
    doc: &Document,
    observed: &Observation,
    input: &Object,
    since: &str,
) -> Result<&'static str, Vec<String>> {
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
    if loader_refusal(doc, observed, input, start) {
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
    let sizes = image().sizes;
    println!(
        "the image maps {} KiB in a span of {} KiB and the limits are counted from {} KiB in a \
         span of {} KiB",
        sizes.kept_kib, sizes.span_kib, room.base.kept_kib, room.base.span_kib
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

/// The starts whose results change first as the room above the image shrinks: the loader's
/// refusal of a shared library, the decision fault and the verdict on an absent ledger. Each
/// start's class comes from its own run, and no case reads a row's `diverges` member.
const TIGHTEST: [&str; 3] = [
    "lc_all-c.address-space-25000",
    "lc_all-c.address-space-32000",
    "ledger-absent.lc_all-c.address-space-32000",
];

/// What [`outgrown`] found: the starts with no class under their own limits, and the starts
/// whose class with less room differs from the class under their limits.
struct Outgrown {
    unheld: Vec<String>,
    lost: Vec<Lost>,
}

/// A start in [`TIGHTEST`] that keeps its class under its limit. Under the reduced limit,
/// `judged` returns a different class or reports differences.
struct Lost {
    start: &'static str,
    /// The start's limit in kibibytes.
    limit: u64,
    /// The kibibytes `limit` leaves above the image's kept pages.
    above: u64,
    /// The kibibytes taken off `limit` for the reduced start.
    spare: u64,
    /// The exit status of the reduced start.
    exit: u8,
    /// Whether both output streams of the reduced start are files beside the tree, the start
    /// wrote nothing to either, and the tree's files stand as before the start.
    silent: bool,
    differs: String,
}

impl Lost {
    /// `at_execve` treats a [`Lost::silent`] exit with status 139 as an `execve` mapping failure
    /// where `owed`, the exit the start's row records, is another status.
    fn at_execve(&self, owed: u8) -> bool {
        self.exit == 139 && self.silent && owed != 139
    }
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: under {} KiB, {} KiB above the image's kept pages, less {} KiB: {}",
            self.start, self.limit, self.above, self.spare, self.differs
        )
    }
}

/// `outgrown` records in `unheld` each start of [`TIGHTEST`] that has no class under its limit,
/// and reruns each remaining start after reducing its limit by
/// `less(limit - image().sizes.kept_kib)`.
fn outgrown(doc: &Document, since: &str, less: impl Fn(u64) -> u64) -> Outgrown {
    let room = Room::of(doc);
    let mapped = image().sizes.kept_kib;
    let mut found = Outgrown {
        unheld: Vec::new(),
        lost: Vec::new(),
    };
    for start in TIGHTEST {
        let input = named(doc, start);
        let limit = room
            .limit(&input, AddressSpace::Recorded)
            .expect("a limited start");
        let above = limit
            .checked_sub(mapped)
            .expect("the start's limit holds the image");
        let class = match classify(doc, &input, since, AddressSpace::Recorded) {
            Ok(class) => class,
            Err(differences) => {
                let differences = differences.join("; ");
                found
                    .unheld
                    .push(format!("{start}: under {limit} KiB: {differences}"));
                continue;
            }
        };
        let spare = less(above);
        let reduced = Observation::run(doc, &input, AddressSpace::Less(spare));
        let differs = match judged(doc, &reduced, &input, since) {
            Ok(other) if other == class => continue,
            Ok(other) => format!("its class is {other} where {class} stands under its limit"),
            Err(differences) => differences.join("; "),
        };
        found.lost.push(Lost {
            start,
            limit,
            above,
            spare,
            exit: reduced.exit(),
            silent: reduced.silent(),
            differs,
        });
    }
    found
}

/// The tool's start needs address space above its image for its shared libraries, its stack
/// and what it allocates ahead of the decision. Where a start keeps its class under its own
/// limit and loses it with the stated headroom less, the failure names the sizes, so that it
/// reads as a start that needs more room. A start with no class under its own limit is the
/// witness case's to report and is named apart.
#[test]
fn the_starts_nearest_the_image_s_size_keep_their_results_with_the_headroom_less() {
    let (doc, _) = document(NAME);
    let room = Room::of(&doc);
    let found = outgrown(&doc, &now(), |_| room.headroom);
    assert!(
        found.unheld.is_empty(),
        "{} of the {} starts nearest the image's size have no class under their own limits, so \
         their headroom is unread. The witness case reports them:\n{}",
        found.unheld.len(),
        TIGHTEST.len(),
        found.unheld.join("\n")
    );
    let lost: Vec<String> = found.lost.iter().map(Lost::to_string).collect();
    let (sizes, base) = (image().sizes, room.base);
    assert!(
        lost.is_empty(),
        "the tool image keeps {} KiB mapped in a span of {} KiB and the limits of {NAME} are \
         counted from {} KiB in a span of {} KiB. \
         {} of the {} starts nearest the image's size hold their classes under their own limits \
         and lose them with the stated headroom of {} KiB less:\n{}\nThe tool's start needs more \
         address space above its image than the rows leave to spare: the binary has outgrown the \
         headroom. The judges' results under the limits stand. Look for what the start gained \
         outside its image: a shared library, a deeper stack, an allocation ahead of the \
         decision, or a host whose loader, C library or page size differs from the one the \
         sizes were measured on. docs/agents/tools.md states what to do.",
        sizes.kept_kib,
        sizes.span_kib,
        base.kept_kib,
        base.span_kib,
        lost.len(),
        TIGHTEST.len(),
        room.headroom,
        lost.join("\n")
    );
}

/// With each start's own room above the image taken off, its limit is the image's mapped size
/// and no start of [`TIGHTEST`] passes `execve`, so the headroom check reports each with its
/// limit, the room that limit leaves and the exit the signal gives in place of the row's.
#[test]
fn a_start_with_no_room_above_the_image_is_reported_with_its_sizes() {
    let (doc, _) = document(NAME);
    let room = Room::of(&doc);
    let found = outgrown(&doc, &now(), |above| above);
    assert_eq!(found.unheld, [""; 0]);
    let reported: Vec<&str> = found.lost.iter().map(|lost| lost.start).collect();
    assert_eq!(reported, TIGHTEST);
    let (sizes, base) = (image().sizes, room.base);
    for lost in &found.lost {
        let input = named(&doc, lost.start);
        let recorded = whole(&input, "address_space").expect("a limited start");
        let by_kept = (recorded + sizes.kept_kib).checked_sub(base.kept_kib);
        let by_span = (recorded + sizes.span_kib).checked_sub(base.span_kib);
        let limit = by_kept.max(by_span).expect("a limit");
        let limit = limit.next_multiple_of(image().page_kib);
        let above = limit.checked_sub(sizes.kept_kib).expect("the limit's room");
        assert_eq!(
            (lost.limit, lost.above, lost.spare),
            (limit, above, above),
            "{lost}"
        );
        let owed = json::line(input.get("exit").expect("a recorded exit"));
        let owed: u8 = owed.parse().expect("a recorded exit is a status");
        assert!(
            lost.at_execve(owed),
            "owed {owed}, gave {}, silent {}: {lost}",
            lost.exit,
            lost.silent
        );
    }
}

#[test]
fn a_lost_start_ended_at_execve_by_its_own_exit_and_no_text_of_its_differences() {
    let lost = |exit: u8, silent: bool, differs: &str| Lost {
        start: TIGHTEST[1],
        limit: 24_320,
        above: 0,
        spare: 7_844,
        exit,
        silent,
        differs: differs.to_owned(),
    };
    let own = "exit: owed 2, gave 139";
    assert!(lost(139, true, own).at_execve(2));
    let witness = "stdout: owed \"a\", gave \"\"; witness judge-2/case-limit-258000.json: \
                   stdout: owed \"b\", gave \"\"; exit: owed 2, gave 139";
    assert!(witness.ends_with(own));
    assert!(!lost(2, true, witness).at_execve(2));
    assert!(!lost(139, true, "stdout: owed \"a\", gave \"\"").at_execve(139));
    assert!(!lost(139, false, own).at_execve(2));
    assert_eq!(
        lost(139, true, own).to_string(),
        "lc_all-c.address-space-32000: under 24320 KiB, 0 KiB above the image's kept pages, less \
         7844 KiB: exit: owed 2, gave 139"
    );
}

#[test]
fn a_start_with_an_uncaptured_stream_is_not_silent_and_an_unlimited_one_has_no_loader_witness() {
    let (doc, _) = document(NAME);
    let outsized = named(&doc, "lc_all-c.address-space-21500");
    let seen = Observation::run(&doc, &outsized, AddressSpace::Recorded);
    assert!(seen.limit().is_some_and(|limit| image().outsized(limit)));
    assert_eq!((seen.exit(), seen.silent()), (139, true));
    let broken = named(&doc, "lc_all-c.address-space-25000.stderr-broken");
    let seen = Observation::run(&doc, &broken, AddressSpace::Recorded);
    assert!(seen.stopped_before_judging(141, b""));
    assert!(!seen.silent());
    let unlimited = Observation::run(&doc, &outsized, AddressSpace::Unlimited);
    assert_eq!(unlimited.limit(), None);
    let class = judged(&doc, &unlimited, &outsized, &now());
    assert!(class.is_err(), "{class:?}");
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
