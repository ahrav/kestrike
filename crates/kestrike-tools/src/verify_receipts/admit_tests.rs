//! Each case that calls `planted` reads a scratch top that holds the registry of the checkout
//! this crate stands in, whose root is two directories above `CARGO_MANIFEST_DIR`, beside the
//! inventory and the catalog that the case gives it, most often that checkout's with the
//! case's edits.
//! The case of a strict read whose parse finds no room reads one file alone, which it writes
//! into an empty scratch top.
//! A sparse catalog keeps the scratch directory small at both `READ_LIMIT` and `READ_LIMIT + 1`.
//! The cases of a citation's place read the checkout itself.
//! The case of the `saved-join-only` list and the case of the `blocked` mapping read a scratch
//! top that holds a workflow and a Quint declaration alone, and the case of an absent
//! declaration one that holds a workflow and the declaration's directory with no file in it.
//! The first reads the checkout's workflow first. The case of
//! the path list as the runner and the upload action read it reads a scratch top that holds a
//! workflow alone.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{
    Checkout, QUINT_DECLARATION, QuintDeclaration, WORKFLOW, admitted, bounded, limited,
    quint_blocks, quint_shards_uploaded, quint_withheld, read_strict, saved_join_only,
};
use crate::heap::{self, refusals};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::selector::{READ_BYTES, load_inventory, read_committed};
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::records::{keyed, malformed};
use crate::verify_receipts::shared::READ_LIMIT;
use crate::verify_receipts::test_support::{
    BUFFER_NO_ROOM, ROOM, fifo_at, no_room, padded, unwaited, wide,
};

const INVENTORY: &str = "scripts/test-inventory.json";
const REGISTRY: &str = "scripts/test-registry.json";
const CATALOG: &str = "verification/obligations.json";

const NEEDS_FIELDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text(name: &str) -> String {
    fs::read_to_string(checkout().join(name)).expect("the checkout's file reads")
}

fn records(catalog: &Value) -> &[Value] {
    match catalog {
        Value::Object(top) => match top.get("records") {
            Some(Value::Array(records)) => records,
            other => panic!("a list of records, not {other:?}"),
        },
        other => panic!("a catalog, not {other:?}"),
    }
}

/// The checkout's catalog with the records of `more` ahead of its own, so a filter that stops at
/// the first record it drops keeps none of the checkout's.
fn catalog_with(more: &[&str]) -> String {
    let mut catalog = json::parse(&text(CATALOG)).expect("the catalog is JSON");
    let Value::Object(members) = &mut catalog else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(records)) = members.get_mut("records") else {
        panic!("the catalog holds a list of records");
    };
    let more = more.iter().map(|record| json::parse(record));
    records.splice(0..0, more.map(|record| record.expect("the record is JSON")));
    json::line(&catalog)
}

/// The checkout's inventory with `target` as the target of the qualified lane `lane`, or with
/// that lane's target removed.
fn inventory_with(lane: &str, target: Option<&str>) -> String {
    let mut inventory = json::parse(&text(INVENTORY)).expect("the inventory is JSON");
    let declared = match &mut inventory {
        Value::Object(top) => match top.get_mut("qualified") {
            Some(Value::Object(lanes)) => lanes.get_mut(lane),
            _ => None,
        },
        _ => None,
    };
    let Some(Value::Object(declared)) = declared else {
        panic!("the inventory declares the qualified lane {lane}");
    };
    match target {
        Some(target) => declared.insert("target", Value::String(target.into())),
        None => assert!(declared.remove("target").is_some(), "{lane} holds a target"),
    }
    json::line(&inventory)
}

/// `planted` makes a scratch top with the checkout's registry, `inventory` and `catalog`.
fn planted(inventory: &str, catalog: &str) -> Scratch {
    let scratch = Scratch::new("verify-receipts-admit");
    let registry = text(REGISTRY);
    for (name, text) in [
        (INVENTORY, inventory),
        (REGISTRY, registry.as_str()),
        (CATALOG, catalog),
    ] {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().expect("a directory")).expect("the directory is made");
        let mut file = fs::File::create_new(&path).expect("the file is new");
        file.write_all(text.as_bytes())
            .expect("the file is written");
    }
    scratch
}

/// Each record of `read`'s catalog the shape rule fails under `read`'s own fuzz lanes, as the
/// admission names it: the record and the rule's sentence.
fn refused(read: &Checkout) -> Vec<String> {
    let kept = records(&read.catalog).iter().enumerate();
    kept.filter_map(|(index, record)| malformed(index, record, &read.fuzz))
        .map(|refusal| format!("{}: {}", json::line(&refusal.record), refusal.reason))
        .collect()
}

/// A record the catalog's shape rule fails gives the declared inventory no test, and the read
/// keeps it in the catalog, where the admission's judgment refuses it by the rule's sentence.
#[test]
fn a_record_of_the_wrong_shape_gives_the_declaration_no_test_and_stays_for_the_admission() {
    let lacking =
        r#"{"id": "lacking", "job": "workspace", "tests": ["unit::a_test_no_record_cites"]}"#;
    let scratch = planted(&text(INVENTORY), &catalog_with(&[lacking]));
    let top = checkout();
    let committed = Checkout::read(&top).expect("the checkout reads");
    // The checkout's catalog holds admitted records alone, so the selector's own load, which
    // filters none, declares the same inventory.
    let [inventory, registry, catalog] = [INVENTORY, REGISTRY, CATALOG].map(|name| top.join(name));
    let loaded = load_inventory(&inventory, &registry, &catalog).expect("the checkout loads");
    assert_eq!(committed.inventory, loaded);
    let read = Checkout::read(&scratch.0).expect("the scratch top reads");
    assert_eq!(read.inventory, committed.inventory);
    let (held, kept) = (records(&committed.catalog), records(&read.catalog));
    assert_eq!(kept.len(), held.len() + 1);
    assert_eq!(refused(&read), [format!(r#""lacking": {NEEDS_FIELDS}"#)]);
}

/// `rewritten` reads the scratch top of `first`, whose inventory another writer changes twice: it holds
/// the text `strict` from the first read on and the text `then` from the strict read on.
fn rewritten<'a>(first: &'a Scratch, strict: &str, then: &str) -> Result<Checkout<'a>, Fault> {
    let written =
        |file: &Path, text| fs::write(file, text).expect("the inventory is written again");
    let strictly = |file: &Path| {
        written(file, strict);
        bounded(file, READ_BYTES)
    };
    Checkout::read_through(&first.0, strictly, |inventory, registry, catalog| {
        written(inventory, then);
        read_committed(inventory, registry, catalog)
    })
}

/// The inventory that the strict read parsed names the lanes of the filter, of the declaration and
/// of the judgments, and it is the one that the declaration reads. Where the file holds another
/// name of a test lane or of a fuzz lane ahead of that read, and a third one behind it, the checkout
/// reads as it does where the file holds the strict read's text alone.
#[test]
fn the_strict_parse_of_the_inventory_names_the_lanes_and_is_the_one_declared() {
    let (catalog, later) = (text(CATALOG), text(INVENTORY));
    for lane in ["campaigns", "fuzz"] {
        let (earlier, admitted) = (format!("{lane}-first"), format!("{lane}-admitted"));
        let key = |name: &str| format!("\"{name}\": {{");
        assert_eq!(later.matches(&key(lane)).count(), 1, "{lane}");
        let strict = later.replace(&key(lane), &key(&admitted));
        let first = planted(&later.replace(&key(lane), &key(&earlier)), &catalog);
        let alone = planted(&strict, &catalog);
        let quiet = Checkout::read(&alone.0).unwrap_or_else(|fault| panic!("{lane}: {fault}"));
        let read = rewritten(&first, &strict, &later);
        let read = read.unwrap_or_else(|fault| panic!("{lane}: {fault}"));
        let holds =
            |lanes: &[Text]| [&earlier, &admitted, lane].map(|name| lanes.contains(&name.into()));
        let fuzz = lane == "fuzz";
        assert_eq!(holds(&read.fuzz), [false, fuzz, false], "{lane}");
        assert_eq!(holds(&read.qualified), [false, !fuzz, false], "{lane}");
        assert_eq!(read.fuzz, quiet.fuzz, "{lane}");
        assert_eq!(read.qualified, quiet.qualified, "{lane}");
        assert_eq!(read.inventory, quiet.inventory, "{lane}");
        assert_eq!(read.committed, quiet.committed, "{lane}");
    }
}

/// The schema holds the inventory that the declaration reads, also where the selector's own read
/// finds another document at the path. A test lane without its target breaks the schema's rule of a
/// fuzz lane's rows, and a sound file that the selector reads behind it does not stand in for it.
#[test]
fn a_strict_parse_that_breaks_the_schema_is_refused_beside_a_sound_later_file() {
    let broken = inventory_with("campaigns", None);
    let strict = planted(&broken, &text(CATALOG));
    let quiet = crash_of(Checkout::read(&strict.0));
    let head = format!(
        "Refusal: malformed inventory {}: fuzz row ",
        strict.0.join(INVENTORY).display()
    );
    assert!(quiet.starts_with(&head), "{quiet}");
    let read = rewritten(&strict, &broken, &text(INVENTORY));
    assert_eq!(crash_of(read), quiet);
}

/// `apart` reads the top of `strict`, whose catalog the strict parse reads, with the selector
/// reading the catalog of `other`.
fn apart<'a>(strict: &'a Scratch, other: &Scratch) -> Checkout<'a> {
    let other = other.0.join(CATALOG);
    let bound = |file: &Path| bounded(file, READ_BYTES);
    let read = Checkout::read_through(&strict.0, bound, |inventory, registry, _| {
        read_committed(inventory, registry, &other)
    });
    read.expect("the scratch top reads")
}

/// The declaration takes its records from the strict parse of the catalog, the one the admission
/// judges. Where the selector's parse reads a record apart from the strict parse, the strict
/// parse decides: a record it admits gives the declaration its test, and a record it fails gives
/// none and stays for the admission.
#[test]
fn the_strict_parse_of_the_catalog_decides_what_the_declaration_takes() {
    let cited = "unit::a_test_no_record_cites";
    let sound = format!(
        r#"{{"id": "apart", "property": "p", "transition": "t", "invariant": "i", "job": "workspace", "tests": ["{cited}"], "controls": [], "reference": "r"}}"#
    );
    let lacking = sound.replace(r#", "reference": "r""#, "");
    let inventory = text(INVENTORY);
    let admitted = planted(&inventory, &catalog_with(&[&sound]));
    let failed = planted(&inventory, &catalog_with(&[&lacking]));
    let read = apart(&admitted, &failed);
    let whole = Checkout::read(&admitted.0).expect("the scratch top reads");
    assert!(json::line(&whole.inventory).contains(cited));
    assert_eq!(read.inventory, whole.inventory);
    assert_eq!(refused(&read), [""; 0]);
    let read = apart(&failed, &admitted);
    let top = checkout();
    let committed = Checkout::read(&top).expect("the checkout reads");
    assert!(!json::line(&committed.inventory).contains(cited));
    assert_eq!(read.inventory, committed.inventory);
    assert_eq!(refused(&read), [format!(r#""apart": {NEEDS_FIELDS}"#)]);
}

#[test]
fn an_inventory_that_repeats_a_member_is_an_unreadable_checkout() {
    let inventory = json::parse(&text(INVENTORY)).expect("the inventory is JSON");
    let once = json::line(&inventory);
    let twice = once.replacen('{', r#"{"qualified": {}, "#, 1);
    let catalog = text(CATALOG);
    let sound = planted(&once, &catalog);
    assert!(Checkout::read(&sound.0).is_ok());
    let scratch = planted(&twice, &catalog);
    let crash = match Checkout::read(&scratch.0) {
        Ok(_) => panic!("the read returns a crash"),
        Err(crash) => crash.to_string(),
    };
    let read = scratch.0.join(INVENTORY);
    assert_eq!(
        crash,
        format!(
            "Crash: unreadable {}: repeats the member 'qualified'",
            read.display()
        )
    );
}

fn crash_of(read: Result<Checkout<'_>, Fault>) -> String {
    read.map_or_else(|crash| crash.to_string(), |_| "no crash".to_owned())
}

#[test]
fn an_inventory_the_selector_s_reader_refuses_ends_the_strict_read_with_the_reader_s_sentence() {
    let twice = r#"{"qualified": {}, "qualified": {}}"#;
    let regular = planted(twice, &text(CATALOG));
    let read = regular.0.join(INVENTORY);
    let parsed = format!(
        "Crash: unreadable {}: repeats the member 'qualified'",
        read.display()
    );
    let length = u64::try_from(twice.len()).expect("the text's length is a bound");
    let under = length - 1;
    let within = |bound| {
        let strictly = |file: &Path| bounded(file, bound);
        crash_of(Checkout::read_through(&regular.0, strictly, read_committed))
    };
    let crashes = [
        crash_of(Checkout::read(&regular.0)),
        within(length),
        within(under),
    ];
    let refused = format!(
        "Crash: unreadable {0}: unreadable input {0}: over {under} bytes",
        read.display()
    );
    assert_eq!(crashes, [parsed.clone(), parsed, refused]);
}

#[test]
fn the_first_read_of_the_inventory_follows_no_link_and_waits_for_no_writer() {
    let catalog = text(CATALOG);
    let linked = planted("{}", &catalog);
    let link = linked.0.join(INVENTORY);
    let outside = Scratch::new("verify-receipts-admit-outside");
    let target = outside.0.join("inventory.json");
    fs::write(&target, r#"{"qualified": 5}"#).expect("the target is written");
    fs::remove_file(&link).expect("the inventory is removed");
    symlink(&target, &link).expect("the link is made");

    let piped = planted("{}", &catalog);
    let fifo = piped.0.join(INVENTORY);
    fs::remove_file(&fifo).expect("the inventory is removed");
    fifo_at(&fifo);
    let top = piped.0.clone();
    let from_fifo = unwaited(&fifo, move || crash_of(Checkout::read(&top)));

    let crashes = [crash_of(Checkout::read(&linked.0)), from_fifo];
    let held = [
        format!(
            "Crash: unreadable {0}: [Errno 40] Too many levels of symbolic links: '{0}'",
            link.display()
        ),
        format!(
            "Crash: unreadable {}: it is no regular file",
            fifo.display()
        ),
    ];
    assert_eq!(crashes, held);
    let strict = |top: &Path| {
        let read = read_strict(top, INVENTORY, |file| bounded(file, READ_BYTES));
        read.expect_err("the strict read refuses the entry")
            .to_string()
    };
    let refused = |path: &Path, words: &str| {
        format!(
            "Crash: unreadable {0}: unreadable input {0}: {words}",
            path.display()
        )
    };
    let looped = io::Error::from_raw_os_error(libc::ELOOP).to_string();
    let top = piped.0.clone();
    let from_fifo = unwaited(&fifo, move || strict(&top));
    assert_eq!(
        [strict(&linked.0), from_fifo],
        [
            refused(&link, &looped),
            refused(&fifo, "not a regular file")
        ]
    );
}

fn catalog_of(records: &str) -> String {
    let mut catalog = json::parse(&text(CATALOG)).expect("the catalog is JSON");
    let Value::Object(members) = &mut catalog else {
        panic!("the catalog is an object");
    };
    let records = json::parse(records).expect("the records are JSON");
    members.insert("records", records);
    json::line(&catalog)
}

#[test]
fn a_records_map_or_text_gives_the_declaration_no_record_and_stays_for_the_admission() {
    let inventory = text(INVENTORY);
    let empty = planted(&inventory, &catalog_of("[]"));
    let declared = Checkout::read(&empty.0).expect("the scratch top reads");
    for records in [r#"{"x": 1, "y": 2}"#, r#""ab""#] {
        let scratch = planted(&inventory, &catalog_of(records));
        let [inventory, registry, catalog] =
            [INVENTORY, REGISTRY, CATALOG].map(|name| scratch.0.join(name));
        let loaded = load_inventory(&inventory, &registry, &catalog);
        let refusal = loaded.expect_err("a target names a catalog job, so the selector refuses");
        let needs = format!("malformed catalog record 0: {NEEDS_FIELDS}");
        assert_eq!(refusal.to_string(), needs, "{records}");
        let read = Checkout::read(&scratch.0).expect("the scratch top reads");
        assert_eq!(read.inventory, declared.inventory, "{records}");
        let places: Vec<String> = keyed(&read.catalog, &read.fuzz)
            .map(|refusal| json::line(&refusal.record))
            .collect();
        assert_eq!(places, ["0", "1"], "{records}");
    }
}

#[test]
fn a_catalog_over_the_read_limit_is_a_crash_and_one_at_the_limit_is_read() {
    let scratch = Scratch::new("verify-receipts-admit");
    let path = scratch.0.join(CATALOG);
    fs::create_dir_all(path.parent().expect("the catalog stands in a directory"))
        .expect("the directory is made");
    let file = File::create_new(&path).expect("the catalog is new");
    let longest = usize::try_from(READ_LIMIT + 1).expect("the limit is a length");
    crate::fixtures::fits(longest).expect("RLIMIT_FSIZE admits a file one byte over the limit");
    let sentence = || {
        read_strict(&scratch.0, CATALOG, limited)
            .expect_err("a catalog of NUL bytes is no JSON")
            .to_string()
    };
    let shown = path.display();
    file.set_len(READ_LIMIT).expect("the catalog grows");
    assert_eq!(
        sentence(),
        format!("Crash: unreadable {shown}: expected a value at byte 0")
    );
    file.set_len(READ_LIMIT + 1).expect("the catalog grows");
    assert_eq!(
        sentence(),
        format!("Crash: unreadable {shown}: {shown}: it holds more than {READ_LIMIT} bytes")
    );
}

#[test]
fn a_fifo_at_the_catalog_s_path_is_refused_with_no_wait_for_a_writer() {
    let scratch = Scratch::new("verify-receipts-admit-fifo");
    let path = scratch.0.join(CATALOG);
    fs::create_dir_all(path.parent().expect("the catalog stands in a directory"))
        .expect("the directory is made");
    fifo_at(&path);
    let top = scratch.0.clone();
    let read = unwaited(&path, move || {
        read_strict(&top, CATALOG, limited)
            .map(|catalog| json::line(&catalog))
            .map_err(|fault| fault.to_string())
    });
    let shown = path.display();
    assert_eq!(
        read,
        Err(format!(
            "Crash: unreadable {shown}: {shown}: it is no regular file"
        ))
    );
}

/// The architecture of the hosts the workflow runs `job` on, as `jobs` read its runner.
fn runner_of(
    jobs: &[(
        crate::json::Text,
        crate::verify_receipts::catalog::WorkflowJob,
    )],
    job: &str,
) -> Option<crate::verify_receipts::lane::Arch> {
    let found = jobs.iter().find(|(name, _)| *name == job);
    found.and_then(|(_, job)| job.arch)
}

/// The module that the record of `fields` names, which places a `loom` record's tests.
fn module_of(fields: &json::Object) -> Option<&json::Text> {
    match fields.get("module") {
        Some(Value::String(module)) => Some(module),
        _ => None,
    }
}

/// The checkout's records of the lanes `miri` and `sweep` run the library of the crate that the
/// inventory's `miri` entry names. Each test they cite is placed in that library, is a test
/// function in its file under those lanes' build, and has one text there for its controls.
#[test]
fn each_citation_of_a_lane_that_runs_the_kernel_s_library_is_a_test_of_that_library() {
    use crate::selector::cited_tests;
    use crate::verify_receipts::placement::{LIBRARY_CRATE, Required, Resolved};

    let top = checkout();
    let read = Checkout::read(&top).unwrap();
    let required =
        Required::read(&read.inventory, &read.catalog, &read.fuzz, LIBRARY_CRATE).unwrap();
    let mut catalog = read.catalog();
    let jobs = read.jobs().unwrap();
    let runner = |job: &str| runner_of(&jobs, job);
    let mut cited = 0;
    for record in records(&read.catalog) {
        let Value::Object(fields) = record else {
            continue;
        };
        let Some(Value::String(job)) = fields.get("job") else {
            continue;
        };
        let Some(lane) = job.to_str().filter(|job| ["miri", "sweep"].contains(job)) else {
            continue;
        };
        for test in cited_tests(record) {
            let resolved = required.resolved(&test, job, module_of(fields));
            let placed = matches!(resolved, Resolved::Library(Some(krate)) if krate.to_str() == Some("kestrike"));
            assert!(placed, "{test:?}");
            let builds = catalog.builds_of(lane, runner(lane));
            let unresolved = catalog.unresolved(&test, resolved, builds);
            assert_eq!(unresolved, Ok(None), "{test:?}");
            let text = catalog.resolved_text(
                &test,
                lane,
                required.resolved(&test, job, module_of(fields)),
                builds,
            );
            let text = text.unwrap().expect("the library gives a text");
            assert!(!text.is_empty(), "{test:?}");
            cited += 1;
        }
    }
    assert!(cited >= 15, "{cited} citations of the two lanes");
}

/// The checkout's records cite tests that the committed lists of five targets of the kernel
/// crate hold, none of them a holder: three unit targets at their own files of `src`, the
/// integration target `soak_cli` and the worker `sim_worker`, which runs its own harness. Each
/// citation that a committed list places in a target that is no holder holds there: as a test
/// function of the target's own source, or for the worker as a case of the table of cases in
/// its root.
#[test]
fn each_citation_of_a_second_target_of_the_kernel_is_held_by_that_target_s_source() {
    use std::collections::BTreeMap;

    use crate::selector::cited_tests;
    use crate::verify_receipts::placement::{LIBRARY_CRATE, Required, Resolved};

    let top = checkout();
    let read = Checkout::read(&top).unwrap();
    let required =
        Required::read(&read.inventory, &read.catalog, &read.fuzz, LIBRARY_CRATE).unwrap();
    let mut catalog = read.catalog();
    let jobs = read.jobs().unwrap();
    let runner = |job: &str| runner_of(&jobs, job);
    let mut cited: BTreeMap<String, usize> = BTreeMap::new();
    for record in records(&read.catalog) {
        let Value::Object(fields) = record else {
            continue;
        };
        let Some(Value::String(job)) = fields.get("job") else {
            continue;
        };
        for test in cited_tests(record) {
            let Resolved::Target(place) = required.resolved(&test, job, module_of(fields)) else {
                continue;
            };
            let target = format!("{:?}/{:?}", place.krate, place.target);
            let resolved = required.resolved(&test, job, module_of(fields));
            let word = job.to_str().unwrap();
            let builds = catalog.builds_of(word, runner(word));
            let unresolved = catalog.unresolved(&test, resolved, builds);
            assert_eq!(unresolved, Ok(None), "{test:?}");
            *cited.entry(target).or_default() += 1;
        }
    }
    for target in [
        "failover_unit",
        "net_unit",
        "sim_worker",
        "soak_cli",
        "storage_unit",
    ] {
        let place = format!("'kestrike'/'{target}'");
        assert!(cited.contains_key(&place), "{target}: {cited:?}");
    }
}

/// No citation of the checkout's catalog is left to a search: each is placed in one target, by
/// a holder, by a committed list, by the library of the lane that runs one crate's library or
/// by the entry of its own lane, or it is a case of a checker's declaration. The library
/// holder's citations are test functions of the library file its crate's manifest selects, and
/// the citations that the entry of a lane places are held by that entry's target under the
/// lane's own build: the `loom`, `asan` and `qemu` lanes and each qualified lane that names a
/// crate and a target.
#[test]
fn each_citation_of_the_checkout_is_placed_in_one_target_or_is_a_checker_s_case() {
    use std::collections::BTreeMap;

    use crate::selector::cited_tests;
    use crate::verify_receipts::checker::Checker;
    use crate::verify_receipts::placement::{LIBRARY_CRATE, Required, Resolved};

    let top = checkout();
    let read = Checkout::read(&top).unwrap();
    let required =
        Required::read(&read.inventory, &read.catalog, &read.fuzz, LIBRARY_CRATE).unwrap();
    let mut catalog = read.catalog();
    let jobs = read.jobs().unwrap();
    let runner = |job: &str| runner_of(&jobs, job);
    let mut placed: BTreeMap<&str, usize> = BTreeMap::new();
    for record in records(&read.catalog) {
        let Value::Object(fields) = record else {
            continue;
        };
        let Some(Value::String(job)) = fields.get("job") else {
            continue;
        };
        let word = job.to_str().unwrap();
        let builds = catalog.builds_of(word, runner(word));
        for test in cited_tests(record) {
            let kind = match required.resolved(&test, job, module_of(fields)) {
                Resolved::Unplaced
                | Resolved::Shared(..)
                | Resolved::Foreign(_)
                | Resolved::NoLibrary(_) => panic!("{word}: {test:?}"),
                Resolved::Case => {
                    assert!(Checker::of(word).is_some(), "{word}: {test:?}");
                    "case"
                }
                Resolved::Holder(_) => "holder",
                Resolved::Library(_) => "library",
                Resolved::Target(_) => "target",
                Resolved::Lane(_) => "lane",
            };
            let resolved = required.resolved(&test, job, module_of(fields));
            let unresolved = catalog.unresolved(&test, resolved, builds);
            assert_eq!(unresolved, Ok(None), "{word}: {test:?}");
            *placed.entry(kind).or_default() += 1;
        }
    }
    for kind in ["case", "holder", "library", "target", "lane"] {
        assert!(placed.contains_key(kind), "{kind}: {placed:?}");
    }
}

/// A stand-in for the `evidence-quint` upload step up to its path list: the name and the
/// `path: |` line, which the admission reads, in the committed workflow's form and at its
/// indentation.
const AHEAD_OF_LIST: &str = "      - name: Evidence
        uses: actions/upload-artifact@v4
        with:
          name: >-
            evidence-quint-${{ github.run_id
            }}-${{ github.run_attempt }}
          path: |
";

/// A stand-in for what stands behind the path list in the committed workflow: a next key of
/// the step at the `path` key's indentation, and a later step that uploads the raw shards of a
/// refused judgment, whose own path is the shards directory.
const BEHIND_LIST: &str = "          retention-days: 90
      - name: Raw shards of a refused judgment
        uses: actions/upload-artifact@v4
        with:
          name: >-
            quint-refused-${{ github.run_id
            }}-${{ github.run_attempt }}
          path: ${{ steps.prepare.outputs.path }}/shards
";

/// A workflow whose `evidence-quint` upload lists each of `paths` below the join's evidence
/// directory, as [`listed_workflow`] writes a list, with [`BEHIND_LIST`] behind the list also
/// where `paths` holds no path.
fn quint_workflow(paths: &[&str]) -> String {
    let list: String = paths
        .iter()
        .map(|path| format!("${{{{ steps.prepare.outputs.path }}}}/{path}\n"))
        .collect();
    let mut workflow = listed_workflow(&list);
    if paths.is_empty() {
        workflow.push_str(BEHIND_LIST);
    }
    workflow
}

/// A workflow whose `evidence-quint` upload lists the text `list`, with the committed list's
/// indentation ahead of each of its lines, so a line that opens with blanks stands deeper
/// than that list. A list that ends with a newline has [`BEHIND_LIST`] behind it, and a list
/// that ends with none ends the file.
fn listed_workflow(list: &str) -> String {
    let mut workflow = AHEAD_OF_LIST.to_owned();
    for line in list.split_inclusive('\n') {
        workflow.push_str("            ");
        workflow.push_str(line);
    }
    if list.ends_with('\n') {
        workflow.push_str(BEHIND_LIST);
    }
    workflow
}

/// `joined` is [`saved_join_only`] over `catalog` with a parse of the Quint declaration of its
/// own, as one admission of the checkout at `top` makes it.
fn joined(top: &Path, catalog: &Value) -> Result<Vec<Text>, Fault> {
    saved_join_only(top, &QuintDeclaration::new(top), catalog, &[])
}

/// The admission reads the upload of the Quint join's evidence by the text of its path list
/// alone: the leading run of lines that open with an expression, which every planted list is.
/// It answers that the list names the shard runs' directory where a line names the directory
/// `shards` directly behind its leading expression, behind one separator or more, once the
/// blanks and the separators behind it are dropped, as the upload action drops them: the
/// blanks at the line's end first, so a blank ahead of a separator stays part of the name. A
/// directory `shards` under another parent, a second expression among them, a name in another
/// case, the expression with `shards` appended behind no separator, and a glob answer false, a
/// glob the action would expand to the shard runs among them.
/// Under every other list the admission names, under `saved-join-only` and sorted, the two
/// Quint records that no gate withholds, and neither the record a gate withholds, the record
/// of another job nor the Quint record that lacks the members of a record.
/// The committed workflow lists the directory. A step of another form is a crash.
#[test]
fn the_admission_lists_the_quint_records_as_saved_join_only_until_the_upload_lists_the_shards_directory()
 {
    let uploaded = |top: &Path| quint_shards_uploaded(top).map_err(|fault| fault.to_string());
    assert_eq!(uploaded(&checkout()), Ok(true));
    let scratch = Scratch::new("verify-receipts-admit");
    let [workflow, declaration] = [WORKFLOW, QUINT_DECLARATION].map(|name| scratch.0.join(name));
    for file in [&workflow, &declaration] {
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    }
    let withheld = r#"{"tests": ["unit::held"], "blocked": {"unit::held": "a gate"}}"#;
    fs::write(&declaration, withheld).expect("the declaration is written");
    let record = |id: &str, job: &str, test: &str| {
        format!(
            r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "{job}", "tests": ["{test}"], "controls": [], "reference": "r"}}"#
        )
    };
    // The second unwithheld record sorts ahead of the first, and the last record is a Quint
    // record of no valid shape.
    let records = [
        record("joined", "quint", "unit::a_case"),
        record("held", "quint", "unit::held"),
        record("built", "workspace", "unit::a_case"),
        record("ahead", "quint", "unit::a_case"),
        r#"{"id": "lacking", "job": "quint"}"#.to_owned(),
    ]
    .join(", ");
    let catalog = json::parse(&format!(r#"{{"records": [{records}]}}"#)).expect("a catalog");
    // Each shape lists its paths below the join's evidence directory.
    let shapes: [(&[&str], bool); 17] = [
        (&["receipt.json", "shards"], true),
        (&["shards", "receipt.json"], true),
        (&["receipt.json", "/shards"], true),
        (&["receipt.json", "shards "], true),
        (&["receipt.json", "shards/ "], true),
        (&["receipt.json", "shards//"], true),
        (&["receipt.json", "shards /"], false),
        (&["receipt.json", "archive/shards"], false),
        (&["receipt.json", "backup/shards"], false),
        (&["receipt.json", "shards/*/shards"], false),
        (&["receipt.json", "${{ github.run_id }}/shards"], false),
        (&["receipt.json", "Shards"], false),
        (&["receipt.json", "shards/report.json"], false),
        (&["receipt.json", "shards/**"], false),
        (&["receipt.json", "shards.json"], false),
        (&["receipt.json", "quint-shards"], false),
        (&["receipt.json"], false),
    ];
    for (paths, answered) in shapes {
        fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
        assert_eq!(uploaded(&scratch.0), Ok(answered), "{paths:?}");
        let named = joined(&scratch.0, &catalog).expect("the records are read");
        let wanted: &[&str] = if answered { &[] } else { &["ahead", "joined"] };
        assert_eq!(named, wanted, "{paths:?}");
    }
    let listed = "${{ steps.prepare.outputs.path }}";
    let appended = listed_workflow(&format!("{listed}/receipt.json\n{listed}shards\n"));
    fs::write(&workflow, appended).expect("the workflow is written");
    assert_eq!(uploaded(&scratch.0), Ok(false));
    // A `}}` inside a single-quoted string ends no expression, and a doubled quote stands for
    // a quote inside one. The last line leaves its string open, so no expression ends on it.
    let quoted = [
        ("${{ steps.prepare.outputs.path || '}}' }}/shards", true),
        (
            "${{ format('it''s }} {0}', steps.prepare.outputs.path) }}/shards",
            true,
        ),
        ("${{ format('}}/shards", false),
    ];
    for (line, answered) in quoted {
        let listed = listed_workflow(&format!("{line}\n"));
        fs::write(&workflow, listed).expect("the workflow is written");
        assert_eq!(uploaded(&scratch.0), Ok(answered), "{line}");
        let named = joined(&scratch.0, &catalog).expect("the records are read");
        let wanted: &[&str] = if answered { &[] } else { &["ahead", "joined"] };
        assert_eq!(named, wanted, "{line}");
    }
    let plain = AHEAD_OF_LIST.replace(
        "path: |\n",
        "path: ${{ steps.prepare.outputs.path }}/shards\n",
    );
    fs::write(&workflow, plain).expect("the workflow is written");
    assert_eq!(
        uploaded(&scratch.0),
        Err(
            "Crash: the committed workflow holds no evidence-quint upload step of the shape this checkout reads"
                .to_owned()
        )
    );
}

/// The admission answers for a path list as the workflow's runner ends an expression and as
/// the upload action trims a listed line, in three forms. A final entry that ends the file
/// with no newline is an entry, behind another entry and alone, whatever it names. An
/// expression ends at its first `}}` outside a single-quoted string, on whichever line of
/// the list that stands: a line inside a quoted string is no entry, whether the leading
/// expression or one behind a name holds the string and whether or not that expression ends
/// in the list, and the name is what stands behind the leading expression's end on that
/// end's line. The action trims each listed line as JavaScript's `trim` does, which drops
/// U+FEFF, behind a final entry and behind one ahead of another, and keeps U+0085.
/// The answers are of the list's text. The list ends at the first line that opens with no
/// expression or stands shallower than its first line: a key of the step at the `path` key's
/// depth ends it, with the directory in the key's value and a final newline or none behind
/// that value. A line ends at a line feed, which the read also gives for a carriage return,
/// and at no other character; each list here is written with line feeds alone.
/// Thirteen lists hold the read to its rule beside those: the name starts at a byte offset,
/// a quote opens a string only inside an expression, a blank inside the line stays part of
/// the name, a blank outside ASCII behind the name does not, a name ahead of an expression
/// with no end in the list stays a name, the name runs to the end of its line, through an
/// expression behind it, a line end inside an expression gives the expression that opens
/// behind it no listed line, the walk goes on behind a line that holds a second expression
/// and behind a name whose expression ends on a later line, a comment or an exclusion that
/// names the directory is no entry, a comment ends the list ahead of an entry behind it, and
/// a line deeper than the list's first line stays in the list.
/// A `path` key with no list behind it is no upload step of the form the admission reads,
/// whether the step's next key behind it opens with a name or with an expression: a key at
/// the `path` key's depth that opens with an expression is no entry, and neither is the line
/// of its value that names the directory, with a final newline or none behind it. A list
/// whose first line is blank, a comment, an exclusion or a path behind no expression is no
/// such step either.
#[test]
fn the_admission_reads_a_path_list_as_the_runner_and_the_upload_action_read_it() {
    let scratch = Scratch::new("verify-receipts-admit");
    let workflow = scratch.0.join(WORKFLOW);
    fs::create_dir_all(workflow.parent().expect("a directory")).expect("the directory is made");
    let lists = [
        // A final entry with no newline: the directory behind another entry, the directory
        // alone, another name alone, and a name below another directory that ends in
        // `/shards`.
        (
            "${{ env.EVIDENCE }}/receipt.json\n${{ env.EVIDENCE }}/shards",
            true,
        ),
        ("${{ env.EVIDENCE }}/shards", true),
        ("${{ env.EVIDENCE }}/receipt.json", false),
        ("${{ env.EVIDENCE }}/archive/shards", false),
        // A second line inside a quoted string: of a leading expression that ends on a line
        // that opens otherwise, of one that ends on a third line that opens with `${{`, and of
        // an expression behind a name, whose own end has `/shards` behind it or stands on a
        // line that opens otherwise. A leading expression holds its string in a comparison
        // and gives the directory, as `&&` gives its second operand behind a first that holds.
        (
            "${{ env.EVIDENCE != '\n${{ env.EVIDENCE }}/shards\n' && env.EVIDENCE }}/receipt.json\n",
            false,
        ),
        (
            "${{ env.EVIDENCE != '\n${{ env.EVIDENCE }}/shards\n${{ ' && env.EVIDENCE }}/receipt.json\n",
            false,
        ),
        (
            "${{ env.EVIDENCE }}/receipt.json${{ format('\n${{ env.EVIDENCE }}/shards\n${{ ') }}/shards\n",
            false,
        ),
        (
            "${{ env.EVIDENCE }}/receipt.json${{ format('\n${{ env.EVIDENCE }}/shards\n') }}\n",
            false,
        ),
        // An expression that ends on its second line, behind a quoted `}}`.
        (
            "${{ env.EVIDENCE != '}}\n${{ ' && env.EVIDENCE }}/shards\n",
            true,
        ),
        // The action's trim of each line drops a run of U+FEFF and a blank, ahead of another
        // entry and behind the list's last name, and it keeps U+0085. The no of the third row
        // follows that trim: the line break that a YAML reader of the workflow makes of U+0085
        // is not modelled.
        (
            "${{ env.EVIDENCE }}/shards\u{feff} \u{feff}\n${{ env.EVIDENCE }}/receipt.json\n",
            true,
        ),
        ("${{ env.EVIDENCE }}/shards\u{feff} \u{feff}\n", true),
        ("${{ env.EVIDENCE }}/shards\u{85}\n", false),
        // U+00A0 behind the list's last name, a blank outside ASCII.
        ("${{ env.EVIDENCE }}/shards\u{a0}\n", true),
        // A character of two bytes ahead of the `}}`.
        ("${{ env.EVIDENCE || '\u{e9}' }}/shards\n", true),
        // A quote in a name, outside every expression.
        (
            "${{ env.EVIDENCE }}/it's.json\n${{ env.EVIDENCE }}/shards\n",
            true,
        ),
        // A blank between the expression's end and the separator.
        ("${{ env.EVIDENCE }} /shards\n", false),
        // The directory ahead of an expression that ends on a line that opens otherwise.
        (
            "${{ env.EVIDENCE }}/shards\n${{ env.EVIDENCE != '\n' && env.EVIDENCE }}/receipt.json\n",
            true,
        ),
        // An expression behind the name, on the name's line.
        ("${{ env.EVIDENCE }}/shards${{ github.run_id }}\n", false),
        // An expression that opens behind the end of one that runs over a line end.
        ("${{ format('\n${{ ') }}${{ env.EVIDENCE }}/shards\n", false),
        // The directory on a line of its own behind a line that holds a second expression, and
        // behind a name whose expression ends on a later line than it opens.
        (
            "${{ env.EVIDENCE }}/receipt-${{ github.run_id }}.json\n${{ env.EVIDENCE }}/shards\n",
            true,
        ),
        (
            "${{ env.EVIDENCE != '}}\n${{ ' && env.EVIDENCE }}/receipt.json\n${{ env.EVIDENCE }}/shards\n",
            true,
        ),
        // A comment that names the directory, behind a listed line.
        (
            "${{ env.EVIDENCE }}/receipt.json\n# ${{ env.EVIDENCE }}/shards\n",
            false,
        ),
        // An entry that names the directory behind a comment. The no is the read's own: it
        // ends the list at the comment, where the upload action passes over a comment and
        // reads the entry behind it.
        (
            "${{ env.EVIDENCE }}/receipt.json\n# a note\n${{ env.EVIDENCE }}/shards\n",
            false,
        ),
        // An exclusion that names the directory, behind a listed line.
        (
            "${{ env.EVIDENCE }}/receipt.json\n!${{ env.EVIDENCE }}/shards\n",
            false,
        ),
        // A line two blanks deeper than the list's first line, and the directory on a line
        // back at the first line's depth.
        (
            "${{ env.EVIDENCE }}/receipt.json\n  ${{ env.EVIDENCE }}/pins.txt\n${{ env.EVIDENCE }}/shards\n",
            true,
        ),
    ];
    let no_step = "Crash: the committed workflow holds no evidence-quint upload step of the shape this checkout reads";
    // Each list stands at its own depths behind the `path` key, which stands ten blanks deep.
    let stepped: [(&str, Result<bool, &str>); 4] = [
        // A key of the step's inputs at the `path` key's depth, behind a list of one entry at
        // the committed list's depth. The key's value names the directory, and the list ends
        // ahead of the key, with a final newline behind the value and with none.
        (
            "            ${{ env.EVIDENCE }}/receipt.json\n          ${{ 'note' }}: >-\n            ${{ env.EVIDENCE }}/shards\n",
            Ok(false),
        ),
        (
            "            ${{ env.EVIDENCE }}/receipt.json\n          ${{ 'note' }}: >-\n            ${{ env.EVIDENCE }}/shards",
            Ok(false),
        ),
        // The same key behind a `path` key with no list: the key's line is no entry, so the
        // step holds no list, with a final newline behind the key's value and with none.
        (
            "          ${{ 'note' }}: >-\n            ${{ env.EVIDENCE }}/shards\n",
            Err(no_step),
        ),
        (
            "          ${{ 'note' }}: >-\n            ${{ env.EVIDENCE }}/shards",
            Err(no_step),
        ),
    ];
    let mut differing = Vec::new();
    let mut held = |written: String, list: &str, wanted: Result<bool, &str>| {
        fs::write(&workflow, written).expect("the workflow is written");
        let said = quint_shards_uploaded(&scratch.0).map_err(|fault| fault.to_string());
        if said != wanted.map_err(str::to_owned) {
            differing.push(format!("{list:?} answers {said:?}, not {wanted:?}"));
        }
    };
    for (list, answered) in lists {
        held(listed_workflow(list), list, Ok(answered));
    }
    for (list, wanted) in stepped {
        held(format!("{AHEAD_OF_LIST}{list}"), list, wanted);
    }
    // The step's next key stands behind a `path` key with no list, and a valid entry that
    // names the directory stands behind each first line that is no entry.
    assert_eq!(quint_workflow(&[]), format!("{AHEAD_OF_LIST}{BEHIND_LIST}"));
    held(quint_workflow(&[]), "", Err(no_step));
    for first in [
        "",
        "# a note",
        "!${{ env.EVIDENCE }}/pins.txt",
        "receipt.json",
    ] {
        let list = format!("{first}\n${{{{ env.EVIDENCE }}}}/shards\n");
        held(listed_workflow(&list), &list, Err(no_step));
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// The admission answers from the upload step whose artifact name opens with the Quint
/// upload's words. Each row plants a step ahead of that one which lists the shards directory
/// behind another text than the inputs' key `name:` and those words, and the answer stays the no
/// of the real step, which lists `receipt.json` alone; a workflow that holds the planted step
/// alone has no upload step of the form the admission reads. The first four rows hold a name
/// that only ends in the words, behind a `-` or a blank, folded and on the key's line: they refuse
/// a pattern that takes the words anywhere in a name, or behind a blank, in either form. The next
/// three hold the words behind another key, in a comment, and under `name:` in the step's
/// environment: they refuse a pattern that asks nothing of what stands ahead of the key. The
/// next two fold the name behind another mark than `>-`, a form that the admission does not
/// read. The last three are the real step's own form with a blank, a tab or a comment behind the
/// mark: the workflow's reader drops each, so the planted step answers with its own list.
#[test]
fn the_admission_answers_from_the_upload_step_whose_name_opens_with_the_quint_upload_s_words() {
    let scratch = Scratch::new("verify-receipts-admit");
    let workflow = scratch.0.join(WORKFLOW);
    fs::create_dir_all(workflow.parent().expect("a directory")).expect("the directory is made");
    let real = quint_workflow(&["receipt.json"]);
    let no_step = "Crash: the committed workflow holds no evidence-quint upload step of the shape this checkout reads";
    let listed = "            ${{ steps.prepare.outputs.path }}/shards\n";
    let mut differing = Vec::new();
    let (passed_over, read) = ([Ok(false), Err(no_step)], [Ok(true), Ok(true)]);
    for (named, answers) in [
        (
            "with:\n          name: >-\n            backup-evidence-quint-",
            passed_over,
        ),
        (
            "with:\n          name: >-\n            backup evidence-quint-",
            passed_over,
        ),
        ("with:\n          name: backup-evidence-quint-", passed_over),
        ("with:\n          name: backup evidence-quint-", passed_over),
        (
            "with:\n          artifact-name: evidence-quint-",
            passed_over,
        ),
        ("with:\n          # name: evidence-quint-", passed_over),
        ("env:\n          name: evidence-quint-", passed_over),
        (
            "with:\n          name: >\n            evidence-quint-",
            passed_over,
        ),
        (
            "with:\n          name: |-\n            evidence-quint-",
            passed_over,
        ),
        (
            "with:\n          name: >- \n            evidence-quint-",
            read,
        ),
        (
            "with:\n          name: >-\t\n            evidence-quint-",
            read,
        ),
        (
            "with:\n          name: >- # the join's\n            evidence-quint-",
            read,
        ),
    ] {
        let own = "with:\n          name: >-\n            evidence-quint-";
        let planted = AHEAD_OF_LIST.replace(own, named);
        assert_ne!(planted, AHEAD_OF_LIST);
        let planted = planted + listed;
        for (behind, wanted) in [real.as_str(), BEHIND_LIST].into_iter().zip(answers) {
            fs::write(&workflow, planted.clone() + behind).expect("the workflow is written");
            let said = quint_shards_uploaded(&scratch.0).map_err(|fault| fault.to_string());
            if said != wanted.map_err(str::to_owned) {
                differing.push(format!(
                    "a step with {named:?} answers {said:?}, not {wanted:?}"
                ));
            }
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// The admission holds the `blocked` mapping of the Quint declaration to the lane's own
/// validation whatever the upload lists. A mapping that names an undeclared case, an empty
/// gate, or a case beside no `tests` member is the same fault under an upload that lists the
/// shards directory as under one that lists the saved files alone, with no Quint record in the
/// catalog. So is a declaration that stands and holds no JSON text, a list in an object's place,
/// or an object that repeats a member, which the lane's judge refuses to read.
#[test]
fn a_malformed_blocked_mapping_is_a_fault_whether_or_not_the_upload_lists_the_shards_directory() {
    let scratch = Scratch::new("verify-receipts-admit");
    let [workflow, declaration] = [WORKFLOW, QUINT_DECLARATION].map(|name| scratch.0.join(name));
    for file in [&workflow, &declaration] {
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    }
    let catalog = json::parse(r#"{"records": []}"#).expect("a catalog");
    let named = |top: &Path| joined(top, &catalog).map_err(|fault| fault.to_string());
    let undeclared = "Crash: the blocked mapping names an undeclared case or empty gate";
    let malformed = [
        (
            r#"{"tests": ["unit::held"], "blocked": {"unit::other": "a gate"}}"#,
            undeclared,
        ),
        (
            r#"{"tests": ["unit::held"], "blocked": {"unit::held": ""}}"#,
            undeclared,
        ),
        (
            r#"{"blocked": {"unit::held": "a gate"}}"#,
            "KeyError: 'tests'",
        ),
    ];
    let lists: [&[&str]; 2] = [&["receipt.json", "shards"], &["receipt.json"]];
    for (declared, fault) in malformed {
        fs::write(&declaration, declared).expect("the declaration is written");
        for paths in lists {
            fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
            assert_eq!(
                named(&scratch.0),
                Err(fault.to_owned()),
                "{declared} {paths:?}"
            );
        }
    }
    let unread = [
        ("{", "Crash: unreadable "),
        ("[]", "AttributeError: "),
        (
            r#"{"tests": [], "blocked": {}, "blocked": {}}"#,
            "Crash: unreadable ",
        ),
    ];
    for (declared, opening) in unread {
        fs::write(&declaration, declared).expect("the declaration is written");
        for paths in lists {
            fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
            let fault = named(&scratch.0).expect_err("the declaration is a fault");
            assert!(fault.starts_with(opening), "{declared} {paths:?}: {fault}");
        }
    }
}

/// A checkout with no declaration names no record and ends in no fault where no record asks
/// for the file: under an upload that lists the directory, and under one that does not, a glob
/// spelling of the directory among them, over a catalog with no Quint record or with one that
/// fails the shape rule. Over a shape-valid Quint record an upload that does not list the
/// directory still ends in the crash of the absent file. A check that chose that branch by a
/// record's job alone would end the runs of the malformed record in the crash under the lists
/// that do not name the directory, and one that passed every absent declaration would end
/// the last two runs with no fault, where the case holds the crash of the absent file.
#[test]
fn an_absent_declaration_is_no_fault_where_no_shape_valid_quint_record_asks_for_it() {
    let scratch = Scratch::new("verify-receipts-admit-absent");
    let [workflow, declaration] = [WORKFLOW, QUINT_DECLARATION].map(|name| scratch.0.join(name));
    for file in [&workflow, &declaration] {
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    }
    let catalog = json::parse(r#"{"records": []}"#).expect("a catalog");
    let lacking = r#"{"records": [{"id": "lacking", "job": "quint"}]}"#;
    let lacking = json::parse(lacking).expect("a catalog");
    let named = |catalog: &Value| joined(&scratch.0, catalog).map_err(|fault| fault.to_string());
    let listed: [&[&str]; 2] = [&["receipt.json", "shards"], &["receipt.json", "/shards"]];
    let unlisted: [&[&str]; 2] = [&["receipt.json"], &["receipt.json", "shards/**"]];
    for paths in listed.into_iter().chain(unlisted) {
        fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
        assert_eq!(named(&catalog), Ok(Vec::new()), "{paths:?}");
        assert_eq!(
            named(&lacking),
            Ok(Vec::new()),
            "a malformed record, {paths:?}"
        );
    }
    let record = citing("joined", "unit::free", "unit::free");
    let asked = json::parse(&format!(r#"{{"records": [{record}]}}"#)).expect("a catalog");
    for paths in unlisted {
        fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
        let fault = named(&asked).expect_err("the record asks for the file");
        assert!(
            fault.starts_with("Crash: unreadable ") && fault.contains("[Errno 2] No such file"),
            "{paths:?}: {fault}"
        );
    }
}

/// A valid file whose parse finds no room is a crash that names the file and the reservation:
/// under the thread's limit the reader is refused the one reservation of the file's wide
/// array, and with the limit lifted the same file is read. The control is a file that is no
/// JSON ahead of its wide array, which is the crash of its own fault under the limit, on no
/// refused request, and without it. The crash names the file and the parser's reservation, so
/// the case rejects a split form that words a refused reservation as a file that is no
/// document, or that leaves the reservation out of its sentence.
///
/// The crash carries the mark of a refused reservation (`Fault::found_no_room`) and the
/// control's carries none, for the parse and for the reader's own fault of the kind: a file
/// with spaces behind its document up to twice the thread's limit, which the read buffer
/// finds no room for ahead of any parse. Its crash names the file, then the reader's fault,
/// which names the file ahead of the room for one more chunk of 8,192 bytes. A strict read
/// that builds either crash with no mark fails the row.
#[test]
fn a_strict_read_whose_parse_finds_no_room_is_a_crash_of_the_file_and_the_reservation() {
    let scratch = Scratch::new("verify-receipts-admit-no-room");
    let catalog = |first: &str| format!(r#"{{"records": [], "samples": {}}}"#, wide(first, "0"));
    let path = scratch.0.join("catalog.json");
    let shown = path.display();
    let read = || {
        let read = read_strict(&scratch.0, "catalog.json", limited);
        read.map(|read| matches!(read, Value::Object(_)))
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    fs::write(&path, catalog("0")).expect("the catalog is written");
    let fault = format!("Crash: unreadable {shown}: {}", no_room(&catalog("0")));
    let under = refusals(|| heap::limited(ROOM, read));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(), Ok(true));

    fs::write(&path, padded(r#"{"records": []}"#)).expect("the catalog is written");
    let fault = format!("Crash: unreadable {shown}: {shown}: {BUFFER_NO_ROOM}");
    let under = refusals(|| heap::limited(ROOM, read));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(), Ok(true));

    fs::write(&path, catalog("NaN")).expect("the catalog is written");
    let blamed = format!("Crash: unreadable {shown}: holds NaN, which is no JSON value");
    let blamed = Err((blamed, false));
    assert_eq!(refusals(|| heap::limited(ROOM, read)), (blamed.clone(), 0));
    assert_eq!(read(), blamed);
}

/// [`saved_join_only`] judges the parse its command lends, whatever stands at the
/// declaration's path by then, under an upload that lists the shards directory and under one
/// that does not. The parse is taken first here, as the catalog's lookup takes it, and the
/// file is changed behind it. A declaration whose mapping withholds no record is replaced by
/// one whose mapping withholds the catalog's one record behind a gate: the check still names
/// that record where the upload does not list the directory, where a check that chose the ids
/// from a read of its own would name none. It is then replaced by one whose mapping holds an
/// empty gate, and the check still passes, where a check that held a read of its own to the
/// lane's validation would end in that gate's fault. A declaration whose mapping holds an empty
/// gate is then lent and its file removed: the check ends in that gate's fault under either
/// upload, where a check that looked at the path again would find no declaration under the
/// upload that lists the directory and pass. No step depends on when the command first asks
/// Git.
#[test]
fn the_saved_join_check_judges_the_lent_parse_whatever_stands_at_its_path_by_then() {
    let scratch = Scratch::new("verify-receipts-admit");
    let [workflow, declaration] = [WORKFLOW, QUINT_DECLARATION].map(|name| scratch.0.join(name));
    for file in [&workflow, &declaration] {
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    }
    let record = r#"{"id": "joined", "property": "p", "transition": "t", "invariant": "i", "job": "quint", "tests": ["unit::a_case"], "controls": [], "reference": "r"}"#;
    let catalog = json::parse(&format!(r#"{{"records": [{record}]}}"#)).expect("a catalog");
    let passed = r#"{"tests": ["unit::a_case"], "blocked": {}}"#;
    let withheld = r#"{"tests": ["unit::a_case"], "blocked": {"unit::a_case": "a gate"}}"#;
    let refused = r#"{"tests": ["unit::a_case"], "blocked": {"unit::a_case": ""}}"#;
    let lent = |text: &str| {
        fs::write(&declaration, text).expect("the declaration is written");
        let lent = QuintDeclaration::new(&scratch.0);
        lent.value().expect("the declaration is read");
        lent
    };
    let uploads: [(&[&str], &[&str]); 2] = [
        (&["receipt.json", "shards"], &[]),
        (&["receipt.json"], &["joined"]),
    ];
    for (paths, named) in uploads {
        fs::write(&workflow, quint_workflow(paths)).expect("the workflow is written");
        let read = lent(passed);
        for second in [withheld, refused] {
            fs::write(&declaration, second).expect("the declaration is replaced");
            let ids = saved_join_only(&scratch.0, &read, &catalog, &[]);
            assert_eq!(ids.expect("the lent parse passes"), named, "{paths:?}");
        }
        let read = lent(refused);
        fs::remove_file(&declaration).expect("the declaration is removed");
        let fault = saved_join_only(&scratch.0, &read, &catalog, &[]);
        assert_eq!(
            fault.map_err(|fault| fault.to_string()),
            Err("Crash: the blocked mapping names an undeclared case or empty gate".to_owned()),
            "{paths:?}"
        );
    }
}

/// A Quint record of the id `id` that cites the test `test` and whose one control cites the
/// test `control`.
fn citing(id: &str, test: &str, control: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "quint", "tests": ["{test}"], "controls": [{{"test": "{control}", "violation": "v"}}], "reference": "r"}}"#
    )
}

/// `unlisted_join` is [`saved_join_only`] over a catalog of `records`, under an upload that
/// does not list the shards directory and a declaration that lists the cases `unit::free` and
/// `unit::held` and whose `blocked` mapping withholds `unit::held` alone.
fn unlisted_join(records: &[String]) -> Vec<Text> {
    let scratch = Scratch::new("verify-receipts-admit");
    let [workflow, declaration] = [WORKFLOW, QUINT_DECLARATION].map(|name| scratch.0.join(name));
    for file in [&workflow, &declaration] {
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    }
    fs::write(&workflow, quint_workflow(&["receipt.json"])).expect("the workflow is written");
    let declared =
        r#"{"tests": ["unit::free", "unit::held"], "blocked": {"unit::held": "a gate"}}"#;
    fs::write(&declaration, declared).expect("the declaration is written");
    let records = records.join(", ");
    let catalog = json::parse(&format!(r#"{{"records": [{records}]}}"#)).expect("a catalog");
    joined(&scratch.0, &catalog).expect("the records are read")
}

/// A gate withholds a Quint record whose control cites a blocked case, also where no test of
/// the record does: the record is not named beside the one that cites no blocked case. A check
/// that read a record's tests and not the tests of its controls would name both.
#[test]
fn a_record_that_a_control_s_test_alone_blocks_is_withheld_from_the_saved_join() {
    let records = [
        citing("by-control", "unit::free", "unit::held"),
        citing("free", "unit::free", "unit::free"),
    ];
    assert_eq!(unlisted_join(&records), ["free"]);
}

/// A gate withholds by id: where one record of an id cites a blocked case, no record of that
/// id is named, whether it stands ahead of the blocked one in the catalog or behind it. A check
/// that withheld each record by its own citations would name the id twice.
#[test]
fn one_blocked_record_withholds_every_record_of_its_id_from_the_saved_join() {
    let records = [
        citing("twin", "unit::free", "unit::free"),
        citing("twin", "unit::held", "unit::free"),
        citing("twin", "unit::free", "unit::free"),
        citing("free", "unit::free", "unit::free"),
    ];
    assert_eq!(unlisted_join(&records), ["free"]);
}

/// Records of one id that no gate withholds are each named, in the sorted list. A check that
/// withheld an id where no record of it cites a blocked case would name neither, and one that
/// kept one name for an id would name it once.
#[test]
fn records_of_one_id_that_no_gate_withholds_are_each_named_in_the_saved_join() {
    let records = [
        citing("pair", "unit::free", "unit::free"),
        citing("ahead", "unit::free", "unit::free"),
        citing("pair", "unit::free", "unit::free"),
    ];
    assert_eq!(unlisted_join(&records), ["ahead", "pair", "pair"]);
}

/// The filter copies the records the shape rule admits and no other. A catalog of 100,000 failing
/// records ahead of one sound record yields that record for fewer bytes than one failing record in
/// a thousand holds, and a catalog that is no object is lent with no copy.
#[test]
fn the_filter_copies_the_records_the_rule_admits_and_none_it_fails() {
    let sound = r#"{"id": "sound", "property": "p", "transition": "t", "invariant": "i", "job": "workspace", "tests": ["a::one"], "controls": [], "reference": "r"}"#;
    let failing = r#"{"id": "failing", "tests": ["a::two"]}, "#.repeat(100_000);
    let catalog =
        json::parse(&format!(r#"{{"records": [{failing}{sound}]}}"#)).expect("the catalog is JSON");
    let fuzz: [Text; 0] = [];
    let (kept, asked) = crate::heap::asked(|| admitted(&catalog, &fuzz));
    let kept: &Value = &kept;
    let kept: Vec<String> = records(kept).iter().map(json::line).collect();
    let written = json::line(&json::parse(sound).expect("the record is JSON"));
    assert_eq!(kept, [written]);
    assert!(asked < 4096, "the filter asked for {asked} bytes");

    let listed = json::parse(&format!("[{failing}{sound}]")).expect("the list is JSON");
    let (lent, asked) = crate::heap::asked(|| admitted(&listed, &fuzz));
    let lent: &Value = &lent;
    assert_eq!(lent, &listed);
    assert_eq!(asked, 0);

    let sounds = format!("{sound}, ").repeat(1_000);
    let passing =
        json::parse(&format!(r#"{{"records": [{sounds}{sound}]}}"#)).expect("the catalog is JSON");
    let (lent, asked) = crate::heap::asked(|| admitted(&passing, &fuzz));
    let lent: &Value = &lent;
    assert_eq!(lent, &passing);
    assert_eq!(asked, 0, "a catalog whose records all pass is lent");
}

#[test]
fn the_quint_gates_and_the_withheld_ids_agree_over_the_records_the_shape_rule_admits() {
    let scratch = Scratch::new("verify-receipts-admit-gates");
    let declaration = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(declaration.parent().expect("a directory")).expect("the directory is made");
    let declared =
        r#"{"tests": ["unit::held", "unit::open"], "blocked": {"unit::held": "a gate"}}"#;
    fs::write(&declaration, declared).expect("the declaration is written");
    let by_control = r#"{"id": "by-control", "property": "p", "transition": "t", "invariant": "i",
        "job": "quint", "tests": ["unit::open"],
        "controls": [{"test": "unit::held", "violation": "v"}], "reference": "r"}"#;
    let lacking = r#"{"id": "lacking", "property": "p", "transition": "t", "invariant": "i",
        "job": "quint", "tests": ["unit::held"], "controls": []}"#;
    let ungated = r#"{"id": "ungated", "property": "p", "transition": "t", "invariant": "i",
        "job": "quint", "tests": ["unit::open"], "controls": [], "reference": "r"}"#;
    let catalog = |records: &[&str]| {
        json::parse(&format!(r#"{{"records": [{}]}}"#, records.join(", "))).expect("a catalog")
    };
    let gates = |catalog: &Value| {
        let blocks = quint_blocks(&scratch.0, catalog, &[]).expect("the gates are read");
        json::line(&Value::Object(blocks))
    };
    let held = r#"{"by-control": {"unit::held": "a gate"}}"#;
    assert_eq!(gates(&catalog(&[lacking, by_control, r#""a text""#])), held);
    let admitted = catalog(&[by_control, ungated]);
    assert_eq!(
        gates(&admitted),
        held,
        "an admitted record that cites no blocked case has no entry"
    );
    let withheld = quint_withheld(&scratch.0, &admitted).expect("the ids are read");
    assert_eq!(
        withheld.into_iter().collect::<Vec<_>>(),
        [Text::from("by-control")]
    );
}
