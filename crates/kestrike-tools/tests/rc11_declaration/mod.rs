//! The cases check the committed rc11 declaration and litmus files for the declared outcomes and
//! conditions, the reachability pairs of the grace, cutoff and terminal-removal shapes, the programs
//! each witness and control shares with its production test, the orderings the record scan's
//! production program shares with `register.rs`, and each variant's dropped fences. Each
//! case reads the checkout it is built from as its input.

#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{Object, Value, parse};
use kestrike_tools::rc11::reader::{Form, Program, dropped, fence_lines, program};
use kestrike_tools::rc11::relation::read_litmus;
use kestrike_tools::rc11::{AARCH64, EXPECTED, LITMUS, RC11, SETS};
use kestrike_tools::rust_text::code_text;

const CUTOFF: [&str; 4] = [
    "C0-cutoff-production-pin-first",
    "C1-cutoff-read-first",
    "C2-cutoff-admitted-reachable",
    "C3-cutoff-refused-reachable",
];
const CUTOFF_ENTRANT: &str = "P0 (atomic_int* pin, atomic_int* closed) {";
const TERMINAL: [&str; 3] = [
    "T0-terminal-removal-own-fence",
    "T1-terminal-removal-fence-dropped",
    "T2-terminal-removal-observed",
];
const TERMINAL_FENCE: &str = "  atomic_thread_fence(memory_order_release);\n";
const TERMINAL_HOLDER: &str = "P1 (atomic_int* handed, atomic_int* field) {";
const SEQUENCE_COMMIT: &str = "atomic_store_explicit(seq,2,memory_order_seq_cst);";
const L1: &str = "L1-both-fences";
const G1: &str = "G1-grace-all-fences";
const G3: &str = "G3-grace-reader-fence-alone";
const G4: &str = "G4-grace-retire-fence-dropped";
const G5: &str = "G5-grace-certify-fence-dropped";
const G10: &str = "G10-composite-all-fences";
const G11: &str = "G11-composite-retire-fence-dropped";
const G12: &str = "G12-composite-certify-fence-dropped";
const G13: &str = "G13-composite-reader-fences-alone";
const S0: &str = "S0-sequence-bracket-committed";
const S2: &str = "S2-sequence-bracket-open";
const F0: &str = "F0-fill-terminal-production";
const F3: &str = "F3-fill-terminal-acquire-fence";
const RECORD_SCAN: [&str; 2] = ["R0-record-scan-production", "R1-record-scan-loads-relaxed"];
const REGISTER: &str = "crates/kestrike/src/storage/register.rs";
const CLAIMED: [&str; 4] = [
    "!record.claimed.load(Ordering::",
    "!record.claimed.swap(true, Ordering::",
    "records[index].claimed.store(false, Ordering::",
    "record.claimed.store(false, Ordering::",
];

type Texts = BTreeMap<&'static str, String>;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn declaration() -> Value {
    parse(&fs::read_to_string(top().join(EXPECTED)).expect("the declaration reads"))
        .expect("parses")
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object"),
    }
}

fn tests(expected: &Value) -> Vec<(String, &Object)> {
    object(object(expected).get("tests").expect("tests"))
        .iter()
        .map(|(name, declared)| (name.to_string(), object(declared)))
        .collect()
}

fn string(declared: &Object, key: &str) -> Option<String> {
    match declared.get(key) {
        Some(Value::String(text)) => Some(text.to_string()),
        _ => None,
    }
}

fn field(expected: &Value, name: &str, key: &str) -> String {
    let (_, declared) = tests(expected)
        .into_iter()
        .find(|(held, _)| held == name)
        .expect("declared");
    string(declared, key).expect("the field is a string")
}

fn text(name: &str) -> String {
    read_litmus(&top(), &RC11, name).expect("the litmus file reads")
}

fn texts(names: &[&'static str]) -> Texts {
    names.iter().map(|name| (*name, text(name))).collect()
}

fn read(text: &str) -> Program {
    program(text, Form::C).unwrap_or_else(|error| panic!("the program reads: {error}"))
}

fn with(texts: &Texts, name: &'static str, planted: String) -> Texts {
    assert_ne!(texts[name], planted, "{name}");
    let mut changed = texts.clone();
    changed.insert(name, planted);
    changed
}

fn explored_lines(text: &str) -> Vec<String> {
    let comments = regex::Regex::new(r"(?s)\(\*.*?\*\)").expect("a valid pattern");
    let lines: Vec<String> = comments
        .replace_all(text, "")
        .lines()
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    lines
        .into_iter()
        .skip(1)
        .filter(|line| !line.starts_with("exists"))
        .collect()
}

fn cutoff_program_drift(texts: &Texts) -> Vec<&'static str> {
    let production = explored_lines(&texts[CUTOFF[0]]);
    let entrant = production
        .iter()
        .position(|line| line == CUTOFF_ENTRANT)
        .expect("the entrant")
        + 1;
    let mut control = production.clone();
    control.swap(entrant, entrant + 1);
    let wanted = [
        (CUTOFF[1], &control),
        (CUTOFF[2], &production),
        (CUTOFF[3], &production),
    ];
    wanted
        .into_iter()
        .filter(|(name, lines)| explored_lines(&texts[name]) != **lines)
        .map(|(name, _)| name)
        .collect()
}

fn terminal_program_drift(texts: &Texts) -> Vec<&'static str> {
    let own = explored_lines(&texts[TERMINAL[0]]);
    let holder = own
        .iter()
        .position(|line| line == TERMINAL_HOLDER)
        .expect("the holder");
    let fence = holder
        + own[holder..]
            .iter()
            .position(|line| line == TERMINAL_FENCE.trim())
            .expect("the fence");
    let mut control = own.clone();
    control.remove(fence);
    let wanted = [(TERMINAL[1], &control), (TERMINAL[2], &own)];
    wanted
        .into_iter()
        .filter(|(name, lines)| explored_lines(&texts[name]) != **lines)
        .map(|(name, _)| name)
        .collect()
}

fn sibling_drift(texts: &Texts) -> Vec<&'static str> {
    let (s0, s2, f0, f3) = (
        read(&texts[S0]),
        read(&texts[S2]),
        read(&texts[F0]),
        read(&texts[F3]),
    );
    let mut drift = Vec::new();
    let writer = &s0.threads[0];
    let mut open = s0.clone();
    open.threads[0].body.pop();
    let commits = writer
        .body
        .iter()
        .filter(|line| *line == SEQUENCE_COMMIT)
        .count();
    if commits != 1 || writer.body.last().map(String::as_str) != Some(SEQUENCE_COMMIT) || s2 != open
    {
        drift.push(S2);
    }
    assert_eq!(f0.threads.len(), 2, "F0 holds a producer and an observer");
    let mut fenced = f0.clone();
    let observer = &mut fenced.threads[1];
    assert_eq!(
        observer.body.len(),
        2,
        "the observer holds its state load and its terminal load"
    );
    let state = observer.body[0].replace("memory_order_acquire", "memory_order_relaxed");
    let terminal = observer.body[1].clone();
    observer.body = vec![
        state,
        "atomic_thread_fence(memory_order_acquire);".to_owned(),
        terminal,
    ];
    if f3 != fenced {
        drift.push(F3);
    }
    drift
}

fn claimed_orderings(source: &str) -> Option<Vec<&'static str>> {
    let code = code_text(source, Path::new(REGISTER)).ok()?;
    CLAIMED
        .iter()
        .map(|access| {
            let mut found = code.match_indices(access);
            let (at, _) = found.next()?;
            if found.next().is_some() {
                return None;
            }
            let rest = &code[at + access.len()..];
            match &rest[..rest.find(')')?] {
                "SeqCst" => Some("memory_order_seq_cst"),
                "AcqRel" => Some("memory_order_acq_rel"),
                "Acquire" => Some("memory_order_acquire"),
                "Release" => Some("memory_order_release"),
                "Relaxed" => Some("memory_order_relaxed"),
                _ => None,
            }
        })
        .collect()
}

fn record_scan_program(load: &str, swap: &str, store: &str) -> Vec<String> {
    vec![
        "{ a = 1; b = 1; }".to_owned(),
        "P0 (atomic_int* a, atomic_int* b) {".to_owned(),
        format!("atomic_store_explicit(a, 0, {store});"),
        format!("int r0 = atomic_load_explicit(a, {load});"),
        format!("int r1 = atomic_load_explicit(b, {load});"),
        "}".to_owned(),
        "P1 (atomic_int* a, atomic_int* b) {".to_owned(),
        format!("atomic_store_explicit(b, 0, {store});"),
        format!("int r0 = atomic_exchange_explicit(a, 1, {swap});"),
        "}".to_owned(),
    ]
}

fn record_scan_drift(source: &str, texts: &Texts) -> Vec<&'static str> {
    let Some(orderings) = claimed_orderings(source) else {
        return RECORD_SCAN.to_vec();
    };
    let (load, swap, refused, dropped) = (orderings[0], orderings[1], orderings[2], orderings[3]);
    if refused != dropped {
        return RECORD_SCAN.to_vec();
    }
    let wanted = [
        (RECORD_SCAN[0], record_scan_program(load, swap, dropped)),
        (
            RECORD_SCAN[1],
            record_scan_program("memory_order_relaxed", swap, dropped),
        ),
    ];
    wanted
        .into_iter()
        .filter(|(name, lines)| explored_lines(&texts[name]) != *lines)
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn the_declaration_matches_the_committed_litmus_files() {
    let expected = declaration();
    let mut stems: Vec<String> = fs::read_dir(top().join(LITMUS))
        .expect("lists")
        .map(|entry| {
            entry
                .expect("lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter_map(|name| name.strip_suffix(".litmus").map(str::to_owned))
        .collect();
    stems.sort();
    let mut names: Vec<String> = tests(&expected).into_iter().map(|(name, _)| name).collect();
    names.sort();
    assert_eq!(names, stems);
    let options = object(&expected).get("options").expect("options");
    assert_eq!(
        kestrike_tools::json::text(options),
        r#"["-model","rc11.cat","-speedcheck","false"]"#
    );
    assert_eq!(
        object(&expected).get("herd7"),
        Some(&Value::String("7.58".into()))
    );
    let wanted: BTreeMap<String, String> = [
        ("L0-no-fences", "Sometimes"),
        ("L1-both-fences", "Never"),
        ("L2a-park-fence-dropped", "Sometimes"),
        ("L2b-scan-fence-dropped", "Sometimes"),
        ("L3-intermediary-fence-unordered", "Sometimes"),
        ("L4-intermediary-fence-hb-before-scan-fence", "Never"),
        ("L5-scan-fence-hb-before-intermediary-fence", "Sometimes"),
        ("L6-production-seqcst-accesses", "Never"),
        ("L7-mixed-seqcst-rmw-vs-fenced", "Never"),
        ("G0-grace-production-seqcst", "Never"),
        ("G1-grace-all-fences", "Never"),
        ("G2-grace-pin-fence-dropped", "Sometimes"),
        ("G3-grace-reader-fence-alone", "Sometimes"),
        ("G4-grace-retire-fence-dropped", "Never"),
        ("G5-grace-certify-fence-dropped", "Never"),
        ("G6-grace-bump-relaxed", "Sometimes"),
        ("G7-grace-start-relaxed", "Sometimes"),
        ("G8-claim-production-seqcst", "Never"),
        ("G9-claim-misencoded", "Sometimes"),
        ("G10-composite-all-fences", "Never"),
        ("G11-composite-retire-fence-dropped", "Never"),
        ("G12-composite-certify-fence-dropped", "Never"),
        ("G13-composite-reader-fences-alone", "Sometimes"),
        ("G14-composite-claim-fence-dropped", "Never"),
        ("G15-composite-pin-fence-dropped", "Sometimes"),
        ("C0-cutoff-production-pin-first", "Never"),
        ("C1-cutoff-read-first", "Sometimes"),
        ("C2-cutoff-admitted-reachable", "Sometimes"),
        ("C3-cutoff-refused-reachable", "Sometimes"),
        ("T0-terminal-removal-own-fence", "Never"),
        ("T1-terminal-removal-fence-dropped", "Sometimes"),
        ("T2-terminal-removal-observed", "Sometimes"),
        ("T3-terminal-removal-terminator-fence-dropped", "Never"),
        ("S0-sequence-bracket-committed", "Never"),
        ("S1-sequence-bracket-committed-fence-dropped", "Sometimes"),
        ("S2-sequence-bracket-open", "Never"),
        ("S3-sequence-bracket-open-fence-dropped", "Sometimes"),
        ("F0-fill-terminal-production", "Never"),
        ("F1-fill-terminal-release-dropped", "Sometimes"),
        ("F2-fill-terminal-acquire-dropped", "Sometimes"),
        ("F3-fill-terminal-acquire-fence", "Never"),
        ("R0-record-scan-production", "Never"),
        ("R1-record-scan-loads-relaxed", "Sometimes"),
    ]
    .into_iter()
    .map(|(name, outcome)| (name.to_owned(), outcome.to_owned()))
    .collect();
    let outcomes: BTreeMap<String, String> = tests(&expected)
        .into_iter()
        .map(|(name, declared)| (name, string(declared, "outcome").expect("outcome")))
        .collect();
    assert_eq!(outcomes, wanted);
    for (name, declared) in tests(&expected) {
        assert!(
            text(&name).contains(&string(declared, "condition").expect("a condition")),
            "{name}"
        );
    }
}

#[test]
fn every_grace_shape_reaches_its_condition_in_some_test() {
    let expected = declaration();
    let mut shapes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, declared) in tests(&expected)
        .into_iter()
        .filter(|(name, _)| name.starts_with('G'))
    {
        let condition = string(declared, "condition").expect("a condition");
        shapes
            .entry(condition)
            .or_default()
            .insert(string(declared, "outcome").expect(&name));
    }
    assert_eq!(shapes.len(), 3);
    for outcomes in shapes.values() {
        assert_eq!(
            outcomes.iter().map(String::as_str).collect::<Vec<_>>(),
            ["Never", "Sometimes"]
        );
    }
}

#[test]
fn the_cutoff_shape_pairs_its_production_and_control_and_reaches_both_entries() {
    let expected = declaration();
    assert_eq!(
        field(&expected, CUTOFF[0], "condition"),
        field(&expected, CUTOFF[1], "condition")
    );
    let outcomes: BTreeSet<String> = CUTOFF
        .iter()
        .map(|name| field(&expected, name, "outcome"))
        .collect();
    assert_eq!(
        outcomes.into_iter().collect::<Vec<_>>(),
        ["Never", "Sometimes"]
    );
    assert_eq!(
        field(&expected, CUTOFF[2], "condition"),
        "exists (0:r0=0 /\\ 2:r0=1 /\\ 2:r1=1)"
    );
    assert_eq!(field(&expected, CUTOFF[3], "condition"), "exists (0:r0=1)");
}

#[test]
fn the_cutoff_witnesses_and_control_run_the_production_program() {
    let committed = texts(&CUTOFF);
    assert_eq!(cutoff_program_drift(&committed), Vec::<&str>::new());
    let pin = "atomic_store_explicit(pin, 1, memory_order_seq_cst);";
    let relaxed = pin.replace("seq_cst", "relaxed");
    let witness = with(
        &committed,
        CUTOFF[2],
        committed[CUTOFF[2]].replace(pin, &relaxed),
    );
    assert_eq!(cutoff_program_drift(&witness), [CUTOFF[2]]);
    let unswapped = with(&committed, CUTOFF[1], committed[CUTOFF[0]].clone());
    assert_eq!(cutoff_program_drift(&unswapped), [CUTOFF[1]]);
    let production = with(
        &committed,
        CUTOFF[0],
        committed[CUTOFF[0]].replace(pin, &relaxed),
    );
    assert_eq!(cutoff_program_drift(&production), &CUTOFF[1..]);
}

#[test]
fn the_record_scan_pair_runs_the_orderings_register_gives_the_claimed_word() {
    let expected = declaration();
    assert_eq!(
        field(&expected, RECORD_SCAN[0], "condition"),
        field(&expected, RECORD_SCAN[1], "condition")
    );
    assert_eq!(
        RECORD_SCAN.map(|name| field(&expected, name, "outcome")),
        ["Never", "Sometimes"]
    );
    let committed = texts(&RECORD_SCAN);
    let source = fs::read_to_string(top().join(REGISTER)).expect("the source reads");
    assert_eq!(
        record_scan_drift(&source, &committed),
        Vec::<&str>::new(),
        "{REGISTER} and the record scan's programs give the claimed word different orderings; \
         {} is the production program with the scan's loads at relaxed",
        RECORD_SCAN[1]
    );
    let weakened = |access: &str, to: &str| {
        let held = format!("{access}SeqCst)");
        assert_eq!(source.matches(&held).count(), 1, "{held}");
        source.replace(&held, &format!("{access}{to})"))
    };
    for to in ["Relaxed", "Acquire"] {
        assert_eq!(
            record_scan_drift(&weakened(CLAIMED[0], to), &committed),
            [RECORD_SCAN[0]],
            "the scan's load at {to}"
        );
    }
    for (access, to) in [
        (CLAIMED[1], "AcqRel"),
        (CLAIMED[2], "Release"),
        (CLAIMED[3], "Release"),
    ] {
        assert_eq!(
            record_scan_drift(&weakened(access, to), &committed),
            RECORD_SCAN,
            "{access}{to}"
        );
    }
    let control = &committed[RECORD_SCAN[1]];
    assert_eq!(control.matches("memory_order_relaxed").count(), 2);
    for planted in [
        control.replace("memory_order_relaxed", "memory_order_seq_cst"),
        control.replacen("memory_order_relaxed", "memory_order_seq_cst", 1),
    ] {
        assert_eq!(
            record_scan_drift(&source, &with(&committed, RECORD_SCAN[1], planted)),
            [RECORD_SCAN[1]]
        );
    }
    let production = with(&committed, RECORD_SCAN[0], control.clone());
    assert_eq!(record_scan_drift(&source, &production), [RECORD_SCAN[0]]);
}

#[test]
fn the_terminal_removal_shape_pairs_its_fenced_holder_and_control() {
    let expected = declaration();
    let condition = field(&expected, TERMINAL[0], "condition");
    assert_eq!(condition, field(&expected, TERMINAL[1], "condition"));
    let outcomes: Vec<String> = TERMINAL
        .iter()
        .map(|name| field(&expected, name, "outcome"))
        .collect();
    assert_eq!(outcomes, ["Never", "Sometimes", "Sometimes"]);
    assert_eq!(
        field(&expected, TERMINAL[2], "condition"),
        condition.replace(" /\\ 2:r2=0", "")
    );
}

#[test]
fn the_terminal_witness_and_control_run_the_fenced_program() {
    let committed = texts(&TERMINAL);
    assert_eq!(terminal_program_drift(&committed), Vec::<&str>::new());
    let own = &committed[TERMINAL[0]];
    let mutations = [
        own.replace("{ seq = 0;", "{ seq = 2;"),
        own.replacen(
            &format!("memory_order_seq_cst);\n{TERMINAL_FENCE}"),
            "memory_order_seq_cst);\n",
            1,
        ),
        own.replace(
            "int r2 = atomic_load_explicit(seq, memory_order_seq_cst);\n",
            "",
        ),
    ];
    for mutated in mutations {
        assert_eq!(
            terminal_program_drift(&with(&committed, TERMINAL[0], mutated)),
            &TERMINAL[1..]
        );
    }
    let fenced = committed[TERMINAL[1]].replace(
        "memory_order_acquire);\n",
        &format!("memory_order_acquire);\n{TERMINAL_FENCE}"),
    );
    assert_eq!(
        terminal_program_drift(&with(&committed, TERMINAL[1], fenced)),
        [TERMINAL[1]]
    );
    let unfenced = committed[TERMINAL[2]].replace(
        &format!("memory_order_acquire);\n{TERMINAL_FENCE}"),
        "memory_order_acquire);\n",
    );
    assert_eq!(
        terminal_program_drift(&with(&committed, TERMINAL[2], unfenced)),
        [TERMINAL[2]]
    );
}

#[test]
fn every_variant_names_its_base_and_the_committed_relations_hold() {
    let expected = declaration();
    let bases: BTreeMap<String, String> = tests(&expected)
        .into_iter()
        .filter_map(|(name, declared)| Some((name, string(declared, "drops_from")?)))
        .collect();
    let wanted_bases: BTreeMap<String, String> = [
        ("L0-no-fences", L1),
        ("L2a-park-fence-dropped", L1),
        ("L2b-scan-fence-dropped", L1),
        ("G2-grace-pin-fence-dropped", G1),
        (G3, G1),
        (G4, G1),
        (G5, G1),
        (G11, G10),
        (G12, G10),
        (G13, G10),
        ("G14-composite-claim-fence-dropped", G10),
        ("G15-composite-pin-fence-dropped", G10),
        (TERMINAL[1], TERMINAL[0]),
        ("T3-terminal-removal-terminator-fence-dropped", TERMINAL[0]),
        ("S1-sequence-bracket-committed-fence-dropped", S0),
        ("S3-sequence-bracket-open-fence-dropped", S2),
        ("F2-fill-terminal-acquire-dropped", F3),
    ]
    .into_iter()
    .map(|(name, base)| (name.to_owned(), base.to_owned()))
    .collect();
    assert_eq!(bases, wanted_bases);
    let joints: BTreeMap<String, String> = tests(&expected)
        .into_iter()
        .filter_map(|(name, declared)| Some((name, string(declared, "joint")?)))
        .collect();
    let wanted_joints: BTreeMap<String, String> = [(G4, G3), (G5, G3), (G11, G13), (G12, G13)]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
    assert_eq!(joints, wanted_joints);
    let fences: BTreeMap<String, usize> = tests(&expected)
        .into_iter()
        .filter(|(_, declared)| declared.get("base").is_some())
        .map(|(name, _)| {
            let count = fence_lines(&read(&text(&name))).len();
            (name, count)
        })
        .collect();
    let wanted_fences: BTreeMap<String, usize> = [
        (L1, 2),
        (G1, 3),
        (G10, 4),
        (TERMINAL[0], 2),
        (S0, 1),
        (S2, 1),
        (F3, 1),
    ]
    .into_iter()
    .map(|(name, count)| (name.to_owned(), count))
    .collect();
    assert_eq!(fences, wanted_fences);
    let at = |pairs: &[(&str, usize)]| {
        pairs
            .iter()
            .map(|(thread, at)| ((*thread).to_owned(), *at))
            .collect::<BTreeSet<_>>()
    };
    let wanted_drops: BTreeMap<String, BTreeSet<(String, usize)>> = [
        ("L0-no-fences", at(&[("P0", 2), ("P1", 2)])),
        ("L2a-park-fence-dropped", at(&[("P0", 2)])),
        ("L2b-scan-fence-dropped", at(&[("P1", 2)])),
        ("G2-grace-pin-fence-dropped", at(&[("P0", 2)])),
        (G3, at(&[("P1", 2), ("P2", 2)])),
        (G4, at(&[("P1", 2)])),
        (G5, at(&[("P2", 2)])),
        (G11, at(&[("P1", 2)])),
        (G12, at(&[("P2", 2)])),
        (G13, at(&[("P1", 2), ("P2", 2)])),
        ("G14-composite-claim-fence-dropped", at(&[("P0", 2)])),
        ("G15-composite-pin-fence-dropped", at(&[("P0", 5)])),
        (TERMINAL[1], at(&[("P1", 2)])),
        (
            "T3-terminal-removal-terminator-fence-dropped",
            at(&[("P0", 2)]),
        ),
        (
            "S1-sequence-bracket-committed-fence-dropped",
            at(&[("P0", 2)]),
        ),
        ("S3-sequence-bracket-open-fence-dropped", at(&[("P0", 2)])),
        ("F2-fill-terminal-acquire-dropped", at(&[("P1", 2)])),
    ]
    .into_iter()
    .map(|(name, drops)| (name.to_owned(), drops))
    .collect();
    let drops: BTreeMap<String, BTreeSet<(String, usize)>> = bases
        .iter()
        .map(|(name, base)| {
            (
                name.clone(),
                dropped(&read(&text(base)), &read(&text(name))).expect(name),
            )
        })
        .collect();
    assert_eq!(drops, wanted_drops);
}

#[test]
fn the_open_bracket_and_the_fenced_observer_keep_their_siblings_programs() {
    let committed = texts(&[S0, S2, F0, F3]);
    assert_eq!(sibling_drift(&committed), Vec::<&str>::new());
    let reader = "  int r1 = atomic_load_explicit(field, memory_order_seq_cst);";
    let producer = "  atomic_store_explicit(terminal, 2, memory_order_relaxed);";
    let field = "  atomic_store_explicit(field, 2, memory_order_relaxed);\n";
    let commit = "  atomic_store_explicit(seq, 2, memory_order_seq_cst);\n";
    let fence = "  atomic_thread_fence(memory_order_acquire);\n";
    let terminal = "  int r1 = atomic_load_explicit(terminal, memory_order_relaxed);\n";
    let stored = format!("{field}{commit}");
    for (needle, name) in [
        (reader, S2),
        (producer, F3),
        (stored.as_str(), S0),
        (fence, F3),
        (terminal, F3),
    ] {
        assert_eq!(committed[name].matches(needle).count(), 1, "{needle}");
    }
    let extra =
        format!("{terminal}  int r2 = atomic_load_explicit(state, memory_order_relaxed);\n");
    let plants = [
        (
            S2,
            committed[S2].replace(reader, &reader.replace("seq_cst", "acquire")),
        ),
        (S2, committed[S0].clone()),
        (
            S0,
            committed[S0].replace(&stored, &format!("{commit}{field}")),
        ),
        (S0, committed[S2].clone()),
        (
            S0,
            committed[S0].replace(commit, &format!("{commit}{commit}")),
        ),
        (
            F3,
            committed[F3].replace(producer, &producer.replace("relaxed", "release")),
        ),
        (
            F3,
            committed[F3].replace(fence, &fence.replace("acquire", "seq_cst")),
        ),
        (F3, committed[F3].replace(terminal, &extra)),
    ];
    for (name, planted) in plants {
        let wanted = if name == S0 { S2 } else { name };
        assert_eq!(sibling_drift(&with(&committed, name, planted)), [wanted]);
    }
}

fn aarch64_declaration() -> Value {
    parse(&fs::read_to_string(top().join(AARCH64.expected)).expect("the declaration reads"))
        .expect("parses")
}

#[test]
fn the_aarch64_declaration_matches_its_litmus_files_and_names_its_own_model() {
    let expected = aarch64_declaration();
    let mut stems: Vec<String> = fs::read_dir(top().join(AARCH64.litmus))
        .expect("lists")
        .map(|entry| {
            entry
                .expect("lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter_map(|name| name.strip_suffix(".litmus").map(str::to_owned))
        .collect();
    stems.sort();
    let wanted = [
        ("K0-clock-writer-fenced", "Never"),
        ("K1-clock-writer-fence-dropped", "Sometimes"),
        ("K2-clock-opening-barrier-dropped", "Sometimes"),
        ("K3-clock-closing-barrier-dropped", "Sometimes"),
        ("K4-clock-even-store-plain", "Sometimes"),
        ("K5-clock-writer-load-fence", "Sometimes"),
        ("K6-clock-writer-fenced-two-updates", "Never"),
        ("K7-clock-second-update-load-fence", "Sometimes"),
    ]
    .map(|(name, outcome)| (name.to_owned(), outcome.to_owned()));
    let mut outcomes: Vec<(String, String)> = tests(&expected)
        .into_iter()
        .map(|(name, declared)| (name, string(declared, "outcome").expect("outcome")))
        .collect();
    outcomes.sort();
    assert_eq!(outcomes, wanted);
    for (never, declared) in tests(&expected) {
        let condition = string(declared, "condition");
        let reached = tests(&expected).into_iter().any(|(_, other)| {
            string(other, "condition") == condition
                && string(other, "outcome").as_deref() == Some("Sometimes")
        });
        assert!(reached, "no Sometimes test shares the condition of {never}");
    }
    assert_eq!(
        stems,
        wanted
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    );
    let declared = object(&expected);
    assert_eq!(
        declared.get("model"),
        Some(&Value::String("aarch64.cat".into()))
    );
    assert_eq!(
        kestrike_tools::json::text(declared.get("options").expect("options")),
        r#"["-model","aarch64.cat","-speedcheck","false"]"#
    );
    assert_eq!(declared.get("herd7"), Some(&Value::String("7.58".into())));
    let closure = object(declared.get("closure").expect("a closure"));
    for held in ["aarch64.cat", "stdlib.cat"] {
        assert!(closure.get(held).is_some(), "{held}");
    }
    assert!(closure.get("rc11.cat").is_none());
    for (name, _) in &wanted {
        let text = read_litmus(&top(), &AARCH64, name).expect("the litmus file reads");
        assert!(text.starts_with(&format!("AArch64 {name}\n")), "{name}");
        program(&text, Form::AArch64).unwrap_or_else(|error| panic!("{name} reads: {error}"));
    }
}

/// The header of each AArch64 test states the reader's premises that the test leaves to the module
/// that reads the segment, so the file says by itself what a pass leaves out.
#[test]
fn each_aarch64_header_states_what_the_test_leaves_out() {
    for (name, _) in tests(&aarch64_declaration()) {
        let text = read_litmus(&top(), &AARCH64, &name).expect("the litmus file reads");
        let header = text
            .split_once("*)")
            .map(|(header, _)| header.split_whitespace().collect::<Vec<_>>().join(" "))
            .expect("the file opens with a comment");
        for left_out in [
            "how the kernel's copy inside a positioned read loads the bytes",
            "a move of the reader to another processor between two reads",
            "the wrap of the 16-bit generation",
            "a restart of the daemon",
            "freshness",
            "crates/kestrike/src/storage/portable/segment_v2.rs",
        ] {
            assert!(header.contains(left_out), "{name}: {left_out}");
        }
    }
    assert!(
        top()
            .join("crates/kestrike/src/storage/portable/segment_v2.rs")
            .is_file()
    );
}

#[test]
fn the_lane_script_runs_each_set_of_the_judge_from_its_own_directory() {
    let script = fs::read_to_string(top().join("scripts/rust-lane.sh")).expect("the script reads");
    let listed: Vec<&str> = script
        .lines()
        .filter_map(|line| line.strip_prefix("RC11_SETS=("))
        .map(|rest| rest.strip_suffix(')').expect("the list closes on its line"))
        .flat_map(str::split_whitespace)
        .collect();
    let sets: Vec<&str> = SETS.iter().map(|set| set.name).collect();
    assert_eq!(listed, sets);
    assert_eq!(sets, ["rc11", "aarch64"]);
    for set in SETS {
        assert_eq!(set.litmus, format!("verification/{}/litmus", set.name));
        assert_eq!(
            set.expected,
            format!("verification/{}/expected.json", set.name)
        );
    }
    assert!(script.contains(r#"for test in "$root/verification/$set/litmus"/*.litmus; do"#));
    assert_eq!(
        script
            .matches(r#"for set in "${RC11_SETS[@]}"; do"#)
            .count(),
        1,
        "the lane runs herd7 for each set"
    );
    assert_eq!(
        script
            .matches(r#"for set in "${RC11_SETS[@]:1}" "${RC11_SETS[0]}"; do"#)
            .count(),
        1,
        "the lane judges each set, the first one last"
    );
}
