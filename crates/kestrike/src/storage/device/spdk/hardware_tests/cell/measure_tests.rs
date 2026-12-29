//! `measure`'s steps that need no device: its variables, the workload's plan, the two tool steps and the run's end.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::binding::OwnerLock;
use super::device::io_shape;
use super::device_tests::Substituted;
use super::inputs::{Inputs, USAGE, Workload};
use super::inputs_tests::given;
use super::measure::{
    Checked, SHIPPED_INSTALL_RUN, Stopped, checked_over, clock_us, concluded, finished, guarded,
    load_figures, patched, published, sealed, sealed_by, shed,
};
use super::owner::{Cut, Opened, Shape, cpus_of, startable};
use super::owner_tests::Scratch;
use super::phases::{Plan, Ran, five_phases};
use super::phases_tests::{SAMPLES, TAPE, WARM_TAPE, plan, planned, ran};
use super::record::{
    Attached, Provenance, Released, Unjudged, busy_relayed, cell_ended, composed_busy_relayed,
    ended, ended_on, identity, membered,
};
use super::samples::{FILE_LIMIT, Samples};
use super::shape::{Arena, TABLE_DEPTH};
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use super::tools::{MEASURES_BYTES, Tools, judged, sha256_of, sha256_through, taped};
pub(crate) use super::tools_tests::filter_premise;
use crate::storage::CpuSet;
use crate::storage::test_platform::TestPlatform;

pub(crate) fn variables(state: &Path) -> HashMap<String, String> {
    let state = state.to_str().unwrap();
    let pairs = [
        ("RUN", "made-run-1".to_owned()),
        ("CYCLE", "0".to_owned()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("BYTES", "1073741824".to_owned()),
        ("STATE", state.to_owned()),
        ("LIMIT_S", "600".to_owned()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", format!("{state}/workload.json")),
        ("SEED", "6".to_owned()),
        (
            "COMMIT",
            "0123456789abcdef0123456789abcdef01234567".to_owned(),
        ),
        ("TOOLS", "/bin/sh".to_owned()),
        ("TOP", format!("{state}/script")),
        ("CLASS", "baseline".to_owned()),
    ];
    (pairs.into_iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
        .collect()
}

fn read(variables: &HashMap<String, String>) -> Result<Inputs, String> {
    Inputs::read(&|name| variables.get(name).cloned().map(Into::into))
}

const PATCH_SET: &str = "a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5";

/// Cell tests use `PATCH_SET` for both the install and commit patch sets.
pub(crate) fn cell_checked(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Checked, String> {
    let granted = super::binding::granted;
    checked_over(var, Arena::Cell, (Some(PATCH_SET), PATCH_SET), granted)
}

/// `low_cpus` returns up to three of `set`'s lowest CPU IDs below `bound`, in ascending order.
pub(crate) fn low_cpus(set: &CpuSet, bound: usize) -> Vec<usize> {
    set.cpus().filter(|&cpu| cpu < bound).take(3).collect()
}

/// `on_low_cpus` runs `run` on a scoped thread restricted to the caller's three lowest permitted CPU IDs below `RTE_MAX_LCORE`, or both if exactly two qualify. If fewer than two qualify, `on_low_cpus` panics with the bound, permitted set, and qualifying IDs. The caller retains its affinity mask.
pub(crate) fn on_low_cpus<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    on_two_low_cpus(run).unwrap_or_else(|premise| panic!("{premise}"))
}

/// `on_two_low_cpus` runs `run` as `on_low_cpus` does, and returns the text of `on_low_cpus`'s panic as its error where fewer than two CPUs qualify.
pub(crate) fn on_two_low_cpus<T: Send>(run: impl FnOnce() -> T + Send) -> Result<T, String> {
    on_cpus_below(usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap(), run)
}

fn on_cpus_below<T: Send>(bound: usize, run: impl FnOnce() -> T + Send) -> Result<T, String> {
    let permitted = CpuSet::current().unwrap();
    let low = low_cpus(&permitted, bound);
    if low.len() < 2 {
        return Err(format!(
            "the case needs two permitted CPUs below the driver's lcore bound {bound}: {permitted:?} holds {low:?}"
        ));
    }
    let masked = move || {
        CpuSet::from_cpus(&low).unwrap().apply_current().unwrap();
        run()
    };
    std::thread::scope(|scope| match scope.spawn(masked).join() {
        Ok(ran) => Ok(ran),
        Err(panic) => std::panic::resume_unwind(panic),
    })
}

#[test]
fn the_cases_that_expect_a_variable_s_refusal_run_the_input_check_on_the_low_cpus() {
    let sources = [
        ("inputs_tests.rs", include_str!("inputs_tests.rs"), 2),
        ("shape_tests.rs", include_str!("shape_tests.rs"), 8),
    ];
    for (file, source, calls) in sources {
        let calls_it = |line: &&str| line.replace("dry_checked(&", "").contains("cell_checked(&");
        let sites: Vec<&str> = source.lines().filter(calls_it).collect();
        assert_eq!(sites.len(), calls, "premise: the calls of {file}");
        let on_worker = |line: &&str| line.contains("on_low_cpus(|| cell_checked(&");
        let bare: Vec<&str> = sites.into_iter().filter(|line| !on_worker(line)).collect();
        assert_eq!(bare, Vec::<&str>::new(), "{file}");
    }
    let source = include_str!("commands_tests.rs");
    let call = concat!("super::measure::", "command(");
    assert_eq!(source.matches(call).count(), 1, "premise: the one call");
    let (ahead, behind) = source.split_at(source.find(call).unwrap());
    let case = &ahead[ahead.rfind("\nfn ").unwrap()..];
    assert_eq!(case.matches("on_low_cpus(|| {").count(), 1, "{case}");
    let opens = "        let exit = super::measure_tests::on_low_cpus(|| {\n";
    let worker = &case[case.find(opens).expect("the worker's statement")..];
    let closes = "\n        });";
    assert!(
        !worker.contains(closes),
        "the worker ends ahead of the call"
    );
    let rest = &behind[..behind.find(closes).expect("the worker's end")];
    assert_eq!(rest.lines().count(), 1, "the call is the worker's value");
}

pub(crate) fn of_this_thread(pair: &super::owner::Cpus) -> bool {
    let mask = CpuSet::current().unwrap();
    let owner = pair.owner();
    let node = super::binding::node_of(owner);
    let read = cpus_of(Ok(mask), Ok(owner)).map(|read| read.on(node));
    mask.contains(owner as usize) && read.as_ref() == Ok(pair)
}

#[test]
fn the_low_cpus_of_a_set_are_its_three_lowest_below_the_bound() {
    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    assert_eq!(
        bound, 128,
        "the made sets straddle the driver's lcore bound"
    );
    let low = |cpus: &[usize]| low_cpus(&CpuSet::from_cpus(cpus).unwrap(), bound);
    assert_eq!(low(&[126, 127, 128, 129]), [126, 127]);
    assert_eq!(low(&[0, 1, 2, 3]), [0, 1, 2]);
    assert_eq!(low(&[127, 128, 129]), [127]);
    assert_eq!(low(&[200, 201]), Vec::<usize>::new());
}

#[test]
fn a_run_on_low_cpus_holds_the_low_cpus_and_leaves_its_starter_s_mask_and_one_low_cpu_fails_it() {
    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    let permitted = CpuSet::current().unwrap();
    let lowest = low_cpus(&permitted, bound);
    let starter = std::thread::current().id();
    let ran = || (std::thread::current().id(), CpuSet::current().unwrap());
    let (worker, held) = on_low_cpus(ran);
    assert_ne!(worker, starter, "the run has a thread of its own");
    assert_eq!(held, CpuSet::from_cpus(&lowest).unwrap());
    assert_eq!(CpuSet::current().unwrap(), permitted);
    let (worker, two) = on_cpus_below(lowest[1] + 1, ran).unwrap();
    assert_ne!(worker, starter, "the bounded run has a thread of its own");
    assert_eq!(
        two,
        CpuSet::from_cpus(&lowest[..2]).unwrap(),
        "the bound holds"
    );
    assert_eq!(CpuSet::current().unwrap(), permitted, "behind the bound");
    let lone = CpuSet::from_cpus(&lowest[..1]).unwrap();
    let one = || {
        lone.apply_current().unwrap();
        std::panic::catch_unwind(|| on_low_cpus(|| ())).unwrap_err()
    };
    let failed = std::thread::scope(|scope| scope.spawn(one).join().unwrap());
    let why = failed.downcast_ref::<String>().unwrap();
    let premise =
        format!("the case needs two permitted CPUs below the driver's lcore bound {bound}: ");
    assert_eq!(why, &format!("{premise}{lone:?} holds {:?}", &lowest[..1]));
}

#[test]
fn a_bound_with_fewer_than_two_cpus_below_it_refuses_the_run_and_its_closure_stays_unrun() {
    let permitted = CpuSet::current().unwrap();
    let ran = std::sync::atomic::AtomicBool::new(false);
    let run = || ran.store(true, std::sync::atomic::Ordering::SeqCst);
    let refused = on_cpus_below(0, run);
    let premise = format!(
        "the case needs two permitted CPUs below the driver's lcore bound 0: {permitted:?} holds []"
    );
    assert_eq!(refused, Err(premise));
    let ran = ran.into_inner();
    assert!(!ran, "the refused run's closure ran");

    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    let lowest = low_cpus(&permitted, bound);
    assert!(
        !lowest.is_empty(),
        "the row needs one permitted CPU below the driver's lcore bound {bound}: {permitted:?}"
    );
    let lone = CpuSet::from_cpus(&lowest[..1]).unwrap();
    let ran = std::sync::atomic::AtomicBool::new(false);
    let one = || {
        lone.apply_current().unwrap();
        let held = CpuSet::current().unwrap();
        let run = || ran.store(true, std::sync::atomic::Ordering::SeqCst);
        (held, on_two_low_cpus(run))
    };
    let (held, refused) = std::thread::scope(|scope| scope.spawn(one).join().unwrap());
    assert_eq!(held, lone, "the thread's mask holds one low CPU");
    let premise = format!(
        "the case needs two permitted CPUs below the driver's lcore bound {bound}: {lone:?} holds {:?}",
        &lowest[..1]
    );
    assert_eq!(refused, Err(premise), "the helper on one low CPU");
    let ran = ran.into_inner();
    assert!(!ran, "the closure the helper refused ran");
    assert_eq!(CpuSet::current().unwrap(), permitted, "the starter's mask");
}

pub(crate) fn inputs(state: &Path) -> Inputs {
    read(&variables(state)).unwrap()
}

pub(crate) fn shell_in(scratch: &Scratch) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let shell = scratch.anchored().join("sh");
    std::fs::copy("/bin/sh", &shell).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    shell
}

pub(crate) fn with_shell(
    mut whole: HashMap<String, String>,
    scratch: &Scratch,
) -> HashMap<String, String> {
    let shell = shell_in(scratch).to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_TOOLS".to_owned(), shell);
    whole
}

fn pinned_in(scratch: &Scratch) -> Tools {
    let pinned = Tools::pinned(&shell_in(scratch));
    pinned.unwrap_or_else(|refused| panic!("premise: the case's own shell is pinned: {refused:?}"))
}

pub(crate) fn sh() -> Tools {
    pinned_in(&Scratch::new())
}

#[test]
fn the_shell_s_copy_and_its_pin_stay_in_the_held_directory_where_another_stands_at_its_name() {
    let (aside, stand_in) = (Scratch::new(), Scratch::new());
    let scratch = Scratch::under(aside.path());
    let moved = aside.path().join("moved");
    let mut substituted = Substituted::new(scratch.path(), &moved, stand_in.path());
    let held = pinned_in(&scratch);
    let copy =
        std::fs::read(scratch.anchored().join("sh")).expect("the copy in the held directory");
    assert_eq!(held.sha256(), sha256_of(&copy), "the pin reads the copy");
    let recheck = || held.unchanged((&mut clock(), u64::MAX));
    assert_eq!(recheck(), Ok(()));
    std::fs::write(scratch.anchored().join("sh"), b"changed").unwrap();
    let changed = Err("the tools binary changed behind its digest".to_owned());
    assert_eq!(recheck(), changed, "the pin's source is the held copy");
    let named = std::fs::read_dir(scratch.path()).unwrap().count();
    assert_eq!(named, 0, "the directory at the fixture's name");
    substituted.restored().unwrap();
}

pub(crate) fn stand_in(inputs: &Inputs, body: &str) {
    let words = shell_word(&inputs.state.join("words"));
    let script = format!("#!/bin/sh\nprintf '%s\\000' \"$#\" \"$@\" >> {words}\n{body}\n");
    std::fs::write(&inputs.top, script).unwrap();
}

/// `invocations` decodes the words log that [`stand_in`] writes: for each call, its argument count and then that many arguments, each ended by a NUL.
pub(crate) fn invocations(log: &Path) -> Vec<Vec<String>> {
    let bytes = std::fs::read(log).unwrap();
    let fields = bytes
        .strip_suffix(b"\0")
        .expect("a log that ends with a NUL");
    let mut fields = fields.split(|&byte| byte == 0);
    let text = |field: &[u8]| String::from_utf8(field.to_vec()).unwrap();
    let mut calls = Vec::new();
    while let Some(count) = fields.next() {
        let count: usize = text(count).parse().unwrap();
        let call: Vec<_> = (0..count).map(|_| text(fields.next().unwrap())).collect();
        calls.push(call);
    }
    calls
}

/// `shell_word` quotes `path` as one shell word, preserving spaces and single quotes.
///
/// # Panics
///
/// `shell_word` panics where `path` is not UTF-8.
pub(crate) fn shell_word(path: &Path) -> String {
    let text = path.to_str().expect("a stand-in's script is UTF-8");
    format!("'{}'", text.replace('\'', r"'\''"))
}

const SENTINEL: &[u8] = b"the sentinel";

/// `Quoted` exercises shell quoting in stand-in scripts: its scratch directory stands under the parent `a b'c`, whose space puts the sentinel file `a` at the path's prefix and whose single quote tests literal quote handling.
pub(crate) struct Quoted {
    inner: Scratch,
    outer: Scratch,
}

impl Quoted {
    pub(crate) fn new() -> Self {
        let outer = Scratch::new();
        std::fs::write(outer.path().join("a"), SENTINEL).unwrap();
        let parent = outer.path().join("a b'c");
        std::fs::create_dir(&parent).unwrap();
        let inner = Scratch::under(&parent);
        Self { inner, outer }
    }

    /// `held` verifies through the held descriptor that the outer directory contains exactly `a` and `a b'c` and that `a` still contains `SENTINEL`.
    pub(crate) fn held(&self) {
        let outer = self.outer.anchored();
        let listed = std::fs::read_dir(&outer).unwrap().take(3);
        let mut names: Vec<_> = listed.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, ["a", "a b'c"]);
        assert_eq!(std::fs::read(outer.join("a")).unwrap(), SENTINEL);
    }
}

impl std::ops::Deref for Quoted {
    type Target = Scratch;

    fn deref(&self) -> &Scratch {
        &self.inner
    }
}

pub(crate) fn clock() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

/// Fixture judge runs use `deadline` as their absolute cutoff in monotonic microseconds.
fn deadline(inputs: &Inputs) -> u64 {
    let now = clock_us().expect("the monotonic clock");
    now.saturating_add(inputs.limit_s.saturating_mul(1_000_000))
}

const ROWS: ([u64; 3], u64) = ([8, 9, 8], 1 << 20);

fn digest() -> String {
    Tape::parse(TAPE).unwrap().header().workload_sha256.clone()
}

fn monotonic_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable `timespec` for the call.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) },
        0
    );
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1_000
}

/// For paths other than `*_tests.rs`, `naming` matches `name`, and `crate::host` ahead of any path but `::plan`, whose values open no gate, only in code tokens; it treats comments and string literals as opaque.
fn naming(tree: &[(String, String)], name: &str) -> Vec<String> {
    use crate::oracle::guard_tests::tokens;
    let host = ["crate", "::", "host"];
    let plan = ["::", "plan"];
    let names = |text: &str| {
        let tokens = tokens(text);
        let mut windows = tokens.windows(host.len()).enumerate();
        let hosted = windows
            .any(|(at, window)| window == host && !tokens[at + host.len()..].starts_with(&plan));
        tokens.contains(&name) || hosted
    };
    let sources = tree.iter().filter(|(path, _)| !path.ends_with("_tests.rs"));
    let mut found: Vec<String> = (sources.filter(|(_, text)| names(text)))
        .map(|(path, _)| path.clone())
        .collect();
    found.sort();
    found
}

#[test]
fn no_source_of_the_executor_names_the_host_gate() {
    let cell =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/device/spdk/hardware_tests/cell");
    let mut tree = Vec::new();
    crate::oracle::guard_tests::sources(&cell, &cell, &mut tree);
    for source in ["measure.rs", "device.rs", "owner.rs", "binding.rs"] {
        assert!(tree.iter().any(|(path, _)| path == source), "{source}");
    }
    // The file that runs the product's own incarnation in a test build takes that build's gate.
    assert_eq!(
        naming(&tree, "HostGate"),
        ["lent.rs", "owners.rs", "shipped.rs"]
    );

    let source = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let planted = [
        source(
            "device.rs",
            "fn gate() { let _ = super::HostGate::qualified(); }",
        ),
        source("owner.rs", "use crate::host::serve;"),
        source("binding/journal.rs", "use crate::host::plan::SUFFIX;"),
        source("shape.rs", "use crate::host::planned::SUFFIX;"),
        source(
            "record.rs",
            "// HostGate\nconst NOTE: &str = \"crate::host::HostGate\";",
        ),
        source("gate_tests.rs", "use crate::host::HostGate;"),
        source("binding.rs", "use crate::host::plan::Plan;"),
        source("sim.rs", "use crate::host::{plan, serve};"),
    ];
    let named = ["device.rs", "owner.rs", "shape.rs", "sim.rs"];
    assert_eq!(naming(&planted, "HostGate"), named);
}

/// Each missing or malformed variable, a class outside the four, a targets file beside another class than `candidate` and a `candidate` with none are refused by the variable's name.
#[test]
fn a_missing_or_malformed_variable_is_refused_by_name() {
    let scratch = Scratch::new();
    let whole = variables(scratch.path());
    assert_eq!(read(&whole).unwrap().targets, None);
    for name in whole.keys() {
        let mut missing = whole.clone();
        missing.remove(name);
        assert_eq!(read(&missing), Err(format!("{name} is not set")));
    }
    let (longest, longer) = ("r".repeat(64), "r".repeat(65));
    let number = Some("a whole number of digits alone, at most 18446744073709551615");
    let stray = Some(
        "a targets file beside the class candidate alone, and KESTRIKE_CELL_CLASS reads baseline",
    );
    let run = Some("1 to 64 of A-Z a-z 0-9 . _ -");
    let node = Some("/dev/<name> with a name of letters and digits");
    let bytes = Some("a multiple of 4096 above 0");
    let limit = Some("1 to 604800 seconds");
    let absolute = Some("an absolute path");
    let commit = Some("40 lowercase hexadecimal digits");
    let class = Some("baseline, noise, characterization or candidate");
    let refused = |name: &str, value: &str, rule: Option<&str>| match rule {
        Some(rule) => format!("KESTRIKE_CELL_{name}: {value}: {rule}"),
        None => format!("KESTRIKE_CELL_{name}"),
    };
    for (name, value, rule) in [
        ("RUN", "a run", run),
        ("RUN", "", run),
        ("RUN", longer.as_str(), run),
        ("CYCLE", "+1", number),
        ("DEVICE", "/dev/../etc/passwd", node),
        ("DEVICE", "nvme1n1", node),
        ("DEVICE", "/dev/nvme1n1/", node),
        ("DEVICE", "/dev/nvme1n1/.", node),
        ("DEVICE", "/dev/", node),
        ("BYTES", "4097", bytes),
        ("BYTES", "0", bytes),
        ("BYTES", "18446744073709551616", number),
        ("STATE", "relative", absolute),
        ("LIMIT_S", "0", limit),
        ("LIMIT_S", "604801", limit),
        ("WC_MANIFEST", "wc.json", absolute),
        ("WORKLOAD", "workload.json", absolute),
        ("TOOLS", "kestrike-tools", absolute),
        ("TOP", ".", absolute),
        ("SEED", "six", number),
        ("COMMIT", "0123456789ABCDEF0123456789abcdef01234567", commit),
        ("COMMIT", "0123", commit),
        ("CLASS", "pilot", class),
        ("TARGETS", "/etc/kestrike/targets.json", stray),
    ] {
        let mut malformed = whole.clone();
        malformed.insert(format!("KESTRIKE_CELL_{name}"), value.to_owned());
        assert_eq!(read(&malformed), Err(refused(name, value, rule)), "{value}");
    }
    let mut widest = whole.clone();
    widest.insert("KESTRIKE_CELL_RUN".to_owned(), longest.clone());
    widest.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "604800".to_owned());
    let read_widest = read(&widest).unwrap();
    assert_eq!((read_widest.run, read_widest.limit_s), (longest, 604_800));
    let mut candidate = whole.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    let unset = "KESTRIKE_CELL_TARGETS is not set: the class candidate takes a targets file";
    assert_eq!(read(&candidate), Err(unset.to_owned()));
    candidate.insert("KESTRIKE_CELL_TARGETS".to_owned(), "t.json".to_owned());
    assert_eq!(
        read(&candidate),
        Err(refused("TARGETS", "t.json", absolute))
    );
    candidate.insert("KESTRIKE_CELL_TARGETS".to_owned(), "/t.json".to_owned());
    assert_eq!(read(&candidate).unwrap().targets, Some("/t.json".into()));
    let order = [
        ("RUN", "", run),
        ("CYCLE", "+1", number),
        ("DEVICE", "nvme1n1", node),
        ("BYTES", "0", bytes),
        ("STATE", "relative", absolute),
        ("LIMIT_S", "0", limit),
        ("WC_MANIFEST", "wc.json", absolute),
        ("WORKLOAD", "workload.json", absolute),
        ("SEED", "six", number),
        ("COMMIT", "0123", commit),
        ("TOOLS", "kestrike-tools", absolute),
        ("TOP", ".", absolute),
        ("CLASS", "pilot", class),
        ("TARGETS", "t.json", stray),
        ("SHAPE", "shape.json", absolute),
    ];
    let values = order.map(|(name, value, _)| (name, value));
    for (at, (first, value, rule)) in order.into_iter().enumerate() {
        let malformed = given(&whole, &values[at..]);
        assert_eq!(read(&malformed), Err(refused(first, value, rule)));
    }
    let beside = given(&whole, &[("CLASS", "candidate"), ("SHAPE", "shape.json")]);
    for (targets, first, value) in [
        ("t.json", "TARGETS", "t.json"),
        ("/t.json", "SHAPE", "shape.json"),
    ] {
        let malformed = given(&beside, &[("TARGETS", targets)]);
        let named = refused(first, value, absolute);
        assert_eq!(read(&malformed), Err(named), "{targets}");
    }
}

pub(crate) const WORKLOAD: &str = r#"{"kind":"made","inputs":[],
"sizes":{"object_bytes":[4096,1048576],"metadata_bytes":[64,256],"weights":[0,1],"large_object_bytes":1048576,
"volume_gib":1,"population_objects":8,"keys":"uniform"},
"rates":{"concurrency":2,"requests_per_second":3,"miss_share":0.25,"raw_flush":false},
"durations":{"steady_s":2,"saturation_s":1,"restart_span_s":3,"refill_cap_s":60},"seeds":[6,5]}"#;

pub(crate) const GOLDEN_WORKLOAD: &[u8] =
    include_bytes!("../../../../../../../kestrike-tools/tests/measure/workload.json");
pub(crate) const WARM_WORKLOAD: &[u8] = include_bytes!("fixtures/workload.json");

fn sized_as(plan: Plan) -> Plan {
    let keys = 8 + 2;
    Plan {
        shape: Shape { keys, ..plan.shape },
        ..plan
    }
}

fn frame(samples: &str) -> Vec<(String, Vec<String>)> {
    let framing = samples.lines().filter(|line| line.starts_with('{'));
    let keyed = framing.map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let phase = value["phase"].as_str().unwrap_or("").to_owned();
        (phase, value.as_object().unwrap().keys().cloned().collect())
    });
    keyed.collect()
}

fn outcomes(samples: &str, phase: &str, op: &str) -> Vec<String> {
    let begin = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
    let rows = (samples.lines().skip_while(|line| !line.starts_with(&begin))).skip(1);
    let rows = rows.take_while(|line| line.starts_with('['));
    let read = rows.map(|row| serde_json::from_str::<serde_json::Value>(row).unwrap());
    let of = read.filter(|row| row[3] == op);
    of.map(|row| row[6].as_str().unwrap().to_owned()).collect()
}

#[test]
fn the_plan_sized_from_each_test_tape_runs_the_five_phases_uncut() {
    let cold = (Opened::Cold, "Unloadable", true);
    let warm = (Opened::Warm, "Open", false);
    for (bytes, text, restart) in [
        (GOLDEN_WORKLOAD, TAPE, cold),
        (WARM_WORKLOAD, WARM_TAPE, warm),
    ] {
        let (workload, tape) = (Workload::parse(bytes).unwrap(), Tape::parse(text).unwrap());
        let plan = workload.plan("made-run-1", 67108864, u64::MAX);
        let sized = workload.sized(&plan, &tape).unwrap();
        let scratch = Scratch::new();
        let arena = sized.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, sized.shape.bytes);
        let mut now = 1_000_000u64;
        let ran = five_phases(&mut rig, scratch.path(), &sized, &tape, || {
            now += 250;
            Some(now)
        });
        assert_eq!(ran.cut, None);
        assert!(ran.samples.whole());
        let samples = ran.samples.text();
        assert_eq!(frame(samples), frame(SAMPLES), "{samples}");
        let opened = |at: usize| {
            let open = &ran.opens[at];
            (open.open, open.reason_code.as_str(), open.fallback)
        };
        let first = (Opened::Cold, "Open", false);
        assert_eq!(ran.opens.len(), 3);
        assert_eq!([opened(0), opened(1), opened(2)], [first, restart, first]);
        for phase in ["load", "refill"] {
            assert_eq!(outcomes(samples, phase, "fill"), ["acked"; 8], "{phase}");
        }
        let steady = outcomes(samples, "steady", "get");
        assert_eq!(steady.len(), 6, "{samples}");
        let misses = steady.iter().filter(|outcome| *outcome == "miss").count();
        assert_eq!(outcomes(samples, "steady", "fill"), vec!["acked"; misses]);
        let saturation = outcomes(samples, "saturation", "get");
        assert!(saturation.len() > 8 && saturation.iter().all(|outcome| outcome == "hit"));
        let replayed = outcomes(samples, "restart", "get");
        assert_eq!(replayed.len(), 9, "{samples}");
        let refilled = outcomes(samples, "restart", "fill");
        match restart.0 {
            Opened::Warm => {
                assert!(replayed.iter().any(|outcome| outcome == "hit"), "{samples}");
                assert_eq!(refilled, ["refused"], "{samples}");
            }
            _ => assert!(refilled.iter().all(|outcome| outcome == "acked")),
        }
    }
}

#[test]
fn the_generator_s_golden_workload_file_is_read_and_its_tape_is_held_to_it() {
    let workload = Workload::parse(GOLDEN_WORKLOAD).unwrap();
    let tape = Tape::parse(TAPE).unwrap();
    assert_eq!(tape.header().workload_sha256, sha256_of(GOLDEN_WORKLOAD));
    assert_eq!(tape.header().kind, workload.kind);
    assert!(workload.seeds.contains(&tape.header().seed));
    assert!(TAPE.len() as u64 <= workload.tape_bytes());
    let plan = workload.plan("made-run-1", 67108864, u64::MAX);
    assert!(workload.sized(&plan, &tape).is_ok());
    let short = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(short.plan("made-run-1", 67108864, u64::MAX), plan);
    assert_eq!((short.kind, short.seeds), (workload.kind, workload.seeds));
}

/// `Workload::sized` uses `TAPE` to turn the 8-key plan into the five-phase tests' expected plan. `Workload::parse` reports the field path for unknown keys in `sizes`, `rates`, or `durations` and for out-of-range values.
#[test]
fn a_workload_file_gives_its_plan_and_a_malformed_one_is_refused() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(
        (workload.kind.as_str(), workload.volume_bytes()),
        ("made", 1073741824)
    );
    let made = workload.plan("made-run-1", 67108864, u64::MAX);
    assert_eq!(made.shape.keys, 8);
    let sized = workload.sized(&made, &Tape::parse(TAPE).unwrap());
    assert_eq!(sized, Ok(sized_as(plan())));
    for (from, to, named) in [
        (
            r#""volume_gib":1,"#,
            r#""volume_gib":1,"more":1,"#,
            "sizes.more: the key is unknown",
        ),
        (
            r#""concurrency":2,"#,
            r#""concurrency":2,"burst":1,"#,
            "rates.burst: the key is unknown",
        ),
        (
            r#""steady_s":2,"#,
            r#""steady_s":2,"warm_s":1,"#,
            "durations.warm_s: the key is unknown",
        ),
        (
            r#""requests_per_second":3"#,
            r#""requests_per_second":0"#,
            "rates.requests_per_second: is not an integer from 1 to 1000000",
        ),
        (
            r#""steady_s":2"#,
            r#""steady_s":86401"#,
            "durations.steady_s: is not an integer from 1 to 86400",
        ),
        (
            r#""volume_gib":1"#,
            r#""volume_gib":-1"#,
            "sizes.volume_gib: is not an integer from 1 to 1048575",
        ),
        (
            r#""metadata_bytes":[64,256]"#,
            r#""metadata_bytes":[64,18446744073709551615]"#,
            "sizes.metadata_bytes: with its class's object_bytes is above 1073741824",
        ),
        (
            r#""object_bytes":[4096,1048576]"#,
            r#""object_bytes":[4096,1073741825]"#,
            "sizes.large_object_bytes: is none of sizes.object_bytes",
        ),
    ] {
        let changed = WORKLOAD.replace(from, to);
        assert_ne!(changed, WORKLOAD);
        let refused = Workload::parse(changed.as_bytes()).unwrap_err();
        assert_eq!(refused, named, "{to}");
    }
}

/// The tape step passes the generator its words and refuses a tape of another digest, kind or seed, an exit other than 0 and a generator still running at the limit, leaving no file of its own in the state directory.
#[test]
fn a_tape_of_another_workload_kind_or_seed_is_refused() {
    let scratch = Quoted::new();
    let mut inputs = inputs(scratch.path());
    let golden = scratch.path().join("golden");
    std::fs::write(&golden, TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}", shell_word(&golden)));
    let digest = digest();
    let tape = taped(
        (&inputs, &sh()),
        ("made", &digest),
        ROWS,
        (&mut clock(), u64::MAX),
    )
    .unwrap();
    assert_eq!(tape, Tape::parse(TAPE).unwrap());
    let calls = invocations(&scratch.path().join("words"));
    let workload = inputs.workload.to_str().unwrap();
    let handed = [
        "measure-tape",
        "tape",
        "--workload",
        workload,
        "--seed",
        "6",
    ];
    assert_eq!(calls, [handed.map(str::to_owned).to_vec()]);
    inputs.composed = true;
    let composed = taped(
        (&inputs, &sh()),
        ("made", &digest),
        ROWS,
        (&mut clock(), u64::MAX),
    );
    assert_eq!(composed, Ok(tape));
    let calls = invocations(&scratch.path().join("words"));
    let mut handed = handed.map(str::to_owned).to_vec();
    handed[0] = "measure-composed".to_owned();
    assert_eq!(calls.last(), Some(&handed));
    inputs.composed = false;

    let other = "0".repeat(64);
    assert!(
        taped(
            (&inputs, &sh()),
            ("made", &other),
            ROWS,
            (&mut clock(), u64::MAX)
        )
        .is_err()
    );
    assert!(
        taped(
            (&inputs, &sh()),
            ("ebs", &digest),
            ROWS,
            (&mut clock(), u64::MAX)
        )
        .is_err()
    );
    inputs.seed = 5;
    assert!(
        taped(
            (&inputs, &sh()),
            ("made", &digest),
            ROWS,
            (&mut clock(), u64::MAX)
        )
        .is_err()
    );
    inputs.seed = 6;
    stand_in(&inputs, &format!("cat {}; exit 1", shell_word(&golden)));
    let refused = taped(
        (&inputs, &sh()),
        ("made", &digest),
        ROWS,
        (&mut clock(), u64::MAX),
    );
    assert_eq!(refused, Err("measure-tape exited 1".to_owned()));
    let pid = scratch.path().join("pid");
    stand_in(
        &inputs,
        &format!("echo $$ > {}; exec sleep 600", shell_word(&pid)),
    );
    let mut polls = 0;
    let mut started = || {
        polls += 1;
        let written = std::fs::read_to_string(&pid).is_ok_and(|text| text.ends_with('\n'));
        Some(if written || polls > 20_000 { 20 } else { 0 })
    };
    let unfinished = taped(
        (&inputs, &sh()),
        ("made", &digest),
        ROWS,
        (&mut started, 20),
    )
    .unwrap_err();
    assert!(
        unfinished.contains("unfinished at the limit"),
        "{unfinished}"
    );
    let child = std::fs::read_to_string(&pid).unwrap();
    let entry = Path::new("/proc").join(child.trim());
    assert!(child.trim().parse::<u32>().is_ok() && !entry.exists());
    let mut left: Vec<_> = std::fs::read_dir(scratch.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["golden", "pid", "script", "words"]);
    scratch.held();
}

#[test]
fn a_file_of_several_blocks_hashes_as_its_bytes() {
    let scratch = Scratch::new();
    let bytes: Vec<u8> = (0..200_001u32).map(|at| (at % 251) as u8).collect();
    let path = scratch.path().join("blocks");
    std::fs::write(&path, &bytes).unwrap();
    let file = std::fs::File::open(&path).unwrap();
    assert_eq!(sha256_through(&file).ok(), Some(sha256_of(&bytes)));
    assert_eq!(
        sha256_of(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_of(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

pub(crate) fn provenance() -> Provenance {
    Provenance {
        executable_sha256: Some("e".repeat(64)),
        tools_sha256: Some("f".repeat(64)),
        workload_sha256: digest(),
        wc_manifest_sha256: Some("c".repeat(64)),
        samples_sha256: Some("a".repeat(64)),
        targets_sha256: Some("b".repeat(64)),
        load_start: Some("0.10 0.20 0.30".to_owned()),
        load_end: Some("0.40 0.50 0.60".to_owned()),
        limit_reached: false,
        teardown: None,
        unstopped: false,
        io: None,
        shape: None,
        cpus: cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap(),
        install_run: 1 << 20,
        generator: stated_generator(),
        hugepages: None,
    }
}

fn stated_generator() -> serde_json::Value {
    generator_of(4160, 100_000, 1_000_000)
}

fn generator_of(compared_bytes: u64, pattern_us: u64, span_us: u64) -> serde_json::Value {
    use super::measure::{PATTERN_BYTES, share_ppm};
    let share = share_ppm(compared_bytes, pattern_us, span_us).unwrap();
    serde_json::json!({
        "pattern_bytes": PATTERN_BYTES,
        "pattern_us": pattern_us,
        "hit_bytes": compared_bytes.min(4096),
        "compared_bytes": compared_bytes,
        "span_us": span_us,
        "share_ppm": share,
    })
}

pub(crate) fn unjudged(why: String) -> Unjudged {
    Unjudged { why, late: false }
}

pub(crate) fn released() -> Released {
    Ok("ok".to_owned())
}

pub(crate) fn whole(scratch: &Scratch) -> Ran {
    ran(&plan(), scratch).0
}

const GETS_OF_LOAD: &str = r#"GETS {"phase": "load", "gets": 0, "refused": 0, "error": 0}"#;

pub(crate) fn counts_of_no_get() -> [String; 5] {
    let counts = |phase| {
        format!("GETS {{\"phase\": \"{phase}\", \"gets\": 0, \"refused\": 0, \"error\": 0}}")
    };
    let gets = super::phases::PHASES.map(counts);
    assert_eq!(gets[0], GETS_OF_LOAD);
    gets
}

/// A whole run whose judge exits 0 ends with exit 0, the judge's line and a record holding the commit it was given, both digests, the compiler's version, the load figures with their source and the composition's words; a candidate run whose judge prints no line ends with exit 0 and the verdict `none`.
#[test]
fn a_whole_run_relays_the_judges_lines_and_records_its_provenance() {
    let outer = Scratch::new();
    let flagged = outer.path().join("--gets");
    std::fs::create_dir(&flagged).unwrap();
    let scratch = Scratch::under(&flagged);
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let sealing = OwnerLock::acquire(scratch.path()).unwrap();
    let stored = published(&sealing, ran.samples.text());
    let lines = [
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#,
        r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#,
    ];
    let seen = scratch.path().join("seen");
    let copied = format!(
        "while [ $# -gt 1 ]; do [ \"$1\" = --samples ] && cat \"$2\" > {}; shift; done",
        shell_word(&seen)
    );
    let unflagged = "for word; do [ \"$word\" = --gets ] && exit 2; done";
    let body = format!(
        "{unflagged}; {copied}; echo '{}'; echo '{}'",
        lines[0], lines[1]
    );
    stand_in(&inputs, &body);
    let samples = scratch.path().join("cell-samples");
    let judge = || {
        judged(
            (&inputs, &sh()),
            "made",
            &samples,
            (&mut clock_us, deadline(&inputs)),
        )
        .map_err(unjudged)
    };
    let manifest = b"kernel=6.1.0-wc\npatch=distribution-unpatched\n";
    let made = generator_of(9, 7, 1_000);
    let shared = serde_json::json!({"share": 3, "arena": 1, "free": 5});
    let run = Provenance {
        samples_sha256: stored,
        wc_manifest_sha256: Some(sha256_of(manifest)),
        targets_sha256: None,
        generator: made.clone(),
        hugepages: Some(shared.clone()),
        ..provenance()
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, run.clone());
    assert_eq!(
        (end.exit, end.measures.as_slice()),
        (0, [
            r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": {"warm_install_run": 1048576}}"#,
            r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1, "members": {"warm_install_run": 1048576}}"#,
        ]
        .map(str::to_owned)
        .as_slice())
    );
    let handed = std::fs::read(&seen).unwrap();
    assert_eq!(handed, ran.samples.text().as_bytes());
    let hex = |bytes: &[u8]| -> String {
        (Sha256::digest(bytes).iter())
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let hashed = hex(&handed);
    let record = &end.record;
    for (key, value) in [
        ("commit", inputs.commit.as_str()),
        ("executable_sha256", &"e".repeat(64)),
        ("tools_sha256", &"f".repeat(64)),
        ("samples_sha256", &hashed),
        ("rustc", env!("KESTRIKE_RUSTC_VERSION")),
        ("commit_patches", super::binding::patch_sets().1),
        ("load_source", "/proc/loadavg"),
        ("load_start", "0.10 0.20 0.30"),
        ("load_end", "0.40 0.50 0.60"),
        ("workload_sha256", &digest()),
        ("wc_manifest_sha256", &hex(manifest)),
        ("kernel_read", "ok"),
        ("run", "made-run-1"),
        ("kind", "made"),
        ("class", "baseline"),
        ("authority", "fixture"),
        ("coverage", "harness"),
    ] {
        assert_eq!(record[key], value, "{key}");
    }
    assert_eq!(
        (&record["seed"], &record["measures"], &record["exit"]),
        (&6.into(), &2.into(), &0.into())
    );
    assert!(record["verdict"].is_null() && record["cut"].is_null() && record["limit"].is_null());
    assert_eq!(record.get("targets_sha256"), Some(&serde_json::Value::Null));
    let installed = serde_json::json!(super::binding::patch_sets().0);
    assert_eq!(record.get("install_patches"), Some(&installed));
    assert_eq!(record.get("shape"), Some(&serde_json::Value::Null));
    let shares = (record.get("generator"), record.get("hugepages"));
    assert_eq!(shares, (Some(&made), Some(&shared)));
    assert_eq!(record["opens"].as_array().unwrap().len(), 3);
    assert_eq!(
        record["cpus"],
        serde_json::json!({"owner": 5, "recovery": 3, "node": null, "arena_node": 0, "storage_node": 0})
    );
    assert_eq!(record["warm"], serde_json::json!({"install_run": 1 << 20}));
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let read = "\n        install_run: warm_cycle::install_run(),\n";
    let wired = |command: &str| {
        let literal = command.find("let mut provenance = Provenance {");
        let literal = literal.map(|at| &command[at..]);
        let literal = literal.and_then(|rest| rest.find("\n    };\n").map(|end| &rest[..=end]));
        command.matches("install_run()").count() == 1
            && command.matches("install_run").count() == 2
            && literal.is_some_and(|literal| {
                let marks = ["/*", "//", "#["];
                literal.contains(read) && !marks.iter().any(|mark| literal.contains(mark))
            })
            && !command.contains("provenance.install_run")
    };
    assert!(wired(command));
    assert!(!wired(&command.replacen(
        "install_run(),",
        "install_run().min(16),",
        1
    )));
    let fixed = command.replacen(
        "install_run: warm_cycle::install_run(),",
        "install_run: 16,",
        1,
    );
    assert!(!wired(&format!(
        "{fixed}\n    let _ = warm_cycle::install_run();"
    )));
    assert!(!wired(&format!(
        "{command}\n    provenance.install_run = 16;"
    )));
    assert!(!wired(&format!(
        "{command}\n    let _ = warm_cycle::install_run();"
    )));
    let handed = "        provenance,\n        Attached {";
    assert_eq!(command.matches(handed).count(), 1);
    let updated = "        Provenance { install_run: 16, ..provenance },\n        Attached {";
    assert!(!wired(&command.replacen(handed, updated, 1)));
    let call = "    let ended = cell_ended(\n";
    assert_eq!(command.matches(call).count(), 1);
    let shadow = "    let provenance = Provenance { install_run: 16, ..provenance };\n";
    let shadowed = command.replacen(call, &format!("{shadow}{call}"), 1);
    assert!(!wired(&shadowed));
    let live = "\n        /*\n        install_run: warm_cycle::install_run(),\n        */\n        install_run: 16,\n";
    assert!(!wired(&command.replacen(read, live, 1)));
    let struck = "\n        /*\n        install_run: warm_cycle::install_run(),\n        */\n        ..fixture()\n";
    assert!(!wired(&command.replacen(read, struck, 1)));
    let gated = "\n        #[cfg(any())]\n        install_run: warm_cycle::install_run(),\n        ..fixture()\n";
    assert!(!wired(&command.replacen(read, gated, 1)));
    let lined = "\n        // a note\n        install_run: warm_cycle::install_run(),\n";
    assert!(!wired(&command.replacen(read, lined, 1)));
    let filled = "wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),";
    assert_eq!(include_str!("measure.rs").matches(filled).count(), 1);
    let keyed =
        "\n        targets_sha256: targets.as_ref().map(|targets| targets.sha256().to_owned()),\n";
    assert_eq!(command.matches(keyed).count(), 1);
    assert_eq!(command.matches("targets_sha256").count(), 1);
    let calls = invocations(&scratch.path().join("words"));
    let handed = [
        "measure-judge",
        "samples",
        "--workload",
        inputs.workload.to_str().unwrap(),
        "--samples",
        samples.to_str().unwrap(),
    ]
    .map(str::to_owned);
    assert_eq!(calls, [handed.to_vec()]);
    assert_eq!(state::read(scratch.path(), "cell-measures").unwrap(), None);
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut printed), 0);
    let printed = String::from_utf8(printed).unwrap();
    assert!(!printed.contains("GETS"), "{printed}");
    let (_, last) = printed.split_once("\nRECORD ").unwrap();
    let saved = state::read(scratch.path(), "cell-record").unwrap().unwrap();
    assert_eq!(saved, last);
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["samples_sha256"], hashed.as_str());

    let mut candidate = inputs.clone();
    candidate.class = "candidate".to_owned();
    candidate.targets = Some(scratch.path().join("targets.json"));
    stand_in(&candidate, &format!("{unflagged}; exit 0"));
    let judge = || {
        judged(
            (&candidate, &sh()),
            "made",
            &samples,
            (&mut clock_us, deadline(&candidate)),
        )
        .map_err(unjudged)
    };
    let end = ended((&candidate, "made"), Ok(&ran), released(), judge, run);
    assert_eq!((end.exit, end.measures.len()), (0, 0));
    assert_eq!(end.record["verdict"], "none");
    let calls = invocations(&scratch.path().join("words"));
    let targets = scratch.path().join("targets.json");
    let targets = ["--targets", targets.to_str().unwrap()].map(str::to_owned);
    let judged_under_targets = [handed.as_slice(), targets.as_slice()].concat();
    assert_eq!(calls, [handed.to_vec(), judged_under_targets]);
}

/// `ended` checks `generator` after five uncut phases and before judging, including for shed runs. A generator object of exactly the probe's six members, each a `u64`, passes even with `share_ppm` 0, with `hit_bytes` and `compared_bytes` 0, or with `hit_bytes` above `i64::MAX`. When the judge returns a `MEASURE` line, `ended` returns the line in `measures`, leaves `cut` null and returns exit 0. For any other JSON value, `ended` sets `cut` to `generator`, skips the judge and returns exit 1 with zero measures. The record retains `release`, `teardown`, `limit` and `unstopped` alongside the generator cut, and with a generator of that form those fields leave `cut` null. An earlier cut, drained hit or run refusal takes precedence; an open phase with no prior cut leaves `cut` null. In these four cases, changing `generator` changes only that field. Each record that skips the judge holds the samples digest it is given.
#[test]
fn a_whole_run_whose_generator_is_null_ends_with_exit_1_and_the_cut_generator() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let mut ran = whole(&scratch);
    assert!(ran.cut.is_none() && ran.drained_hit().is_none() && ran.samples.whole());
    let line = r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#;
    let judge = || Ok::<_, Unjudged>(vec![line.to_owned()]);
    let null = Some(&serde_json::Value::Null);
    let zero = generator_of(4096, 1, 1_000_000);
    assert_eq!(zero["share_ppm"], 0);
    let idle = generator_of(0, 100_000, 1_000_000);
    let counts = (&idle["hit_bytes"], &idle["compared_bytes"]);
    assert_eq!(counts, (&0.into(), &0.into()));
    let mut wide = stated_generator();
    wide["hit_bytes"] = (u64::MAX - 1).into();
    assert!(wide["hit_bytes"].as_i64().is_none());
    let names: Vec<String> = (stated_generator().as_object().unwrap().keys().cloned()).collect();
    assert_eq!(names.len(), 6);
    let counts = names.iter().map(|name| (name.clone(), u64::MAX.into()));
    let full = serde_json::Value::Object(counts.collect());
    for generator in [stated_generator(), zero, idle, wide, full.clone()] {
        let measured = Provenance {
            generator: generator.clone(),
            ..provenance()
        };
        let end = ended((&inputs, "made"), Ok(&ran), released(), judge, measured);
        assert_eq!((end.exit, end.measures.len()), (0, 1));
        let record = &end.record;
        assert_eq!((record.get("cut"), &record["exit"]), (null, &0.into()));
        assert_eq!(record["generator"], generator);
    }

    let unmeasured = Provenance {
        generator: serde_json::Value::Null,
        ..provenance()
    };
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let ends = |provenance: Provenance, ran: Result<&Ran, String>, released: Released| {
        let supplied = serde_json::json!(provenance.samples_sha256);
        let end = ended((&inputs, "made"), ran, released, unstarted, provenance);
        assert_eq!(end.record["samples_sha256"], supplied);
        end
    };
    let end = ends(unmeasured.clone(), Ok(&ran), released());
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let record = &end.record;
    assert_eq!(record["cut"], "generator");
    assert_eq!(
        (&record["exit"], &record["measures"], &record["kernel_read"]),
        (&1.into(), &0.into(), &"ok".into())
    );
    let unset = [
        "generator",
        "judge",
        "verdict",
        "teardown",
        "limit",
        "unstopped",
        "release",
    ];
    for key in unset {
        assert_eq!(record.get(key), null, "{key}");
    }
    let freed = shed(whole(&scratch));
    assert!(freed.samples.whole() && freed.samples.spanned("saturation").is_none());
    assert_eq!(ends(unmeasured.clone(), Ok(&freed), released()), end);
    let member = |name: &str, value: Option<serde_json::Value>| {
        let mut generator = stated_generator();
        let members = generator.as_object_mut().unwrap();
        match value {
            Some(value) => drop(members.insert(name.to_owned(), value)),
            None => drop(members.remove(name).unwrap()),
        }
        generator
    };
    let mut renamed = member("share_ppm", None);
    let members = renamed.as_object_mut().unwrap();
    assert!(
        members
            .insert("cost_ppm".to_owned(), serde_json::json!(0))
            .is_none()
    );
    assert_eq!(members.len(), 6);
    let shapes = [
        serde_json::json!(false),
        serde_json::json!(0),
        serde_json::json!("generator"),
        serde_json::json!([stated_generator()]),
        serde_json::json!({}),
        member("share_ppm", None),
        member("share_ppm", Some(serde_json::json!(-1))),
        member("share_ppm", Some(serde_json::json!(0.5))),
        member("pattern_us", Some(serde_json::json!("100000"))),
        member("cost_ppm", Some(serde_json::json!(0))),
        renamed,
    ];
    let foreign = names.iter().map(|name| {
        let mut generator = full.clone();
        let members = generator.as_object_mut().unwrap();
        let count = members.remove(name).unwrap();
        assert!(members.insert("cost_ppm".to_owned(), count).is_none());
        generator
    });
    let shapes: Vec<serde_json::Value> = shapes.into_iter().chain(foreign).collect();
    assert_eq!(shapes.len(), 17);
    for generator in &shapes {
        let unshaped = Provenance {
            generator: generator.clone(),
            ..provenance()
        };
        let mut checked = end.clone();
        checked.record["generator"] = generator.clone();
        let shaped = ends(unshaped, Ok(&freed), released());
        assert_eq!(shaped, checked, "{generator}");
    }
    let usage = USAGE.replace('\n', " ");
    let sentences = [
        "The probe's form of generator is an object of exactly those six members, each an integer from 0 to 18446744073709551615.",
        "A run whose phases ran with no cut and whose generator is null or of any other form ends with exit 1 and the cut generator, with no judge and no MEASURE line, so a record of exit 0 holds a generator of the probe's form.",
        "The generator's cut, behind the last phase and ahead of the judge: generator, where the phases ran with no cut and generator is null or of another form.",
        "a phase was cut, generator is null or of another form behind uncut phases (the cut generator),",
        "a step of the teardown failed or left a driver or the environment standing,",
        "Exit 0: every phase ran, generator is of the probe's form, the samples file was published, and the judge exited 0 inside the limit with standard output the command takes, where none of the ends of exit 1 below stands. Where no end of exit 1 stands, a judge that exits 0 and prints no MEASURE line ends the command with exit 0, no MEASURE line and a RECORD whose measures is 0 and whose verdict is none.",
        "The command runs the judge without its flag --gets. In that run a tools build that meets the condition under KESTRIKE_CELL_TOOLS prints MEASURE lines alone, and the command takes no other line: a GETS line there ends the command with exit 1. A tools build that takes --gets prints, in a run of `measure-judge samples --gets` over the published samples file that exits 0, one GETS line for each phase behind its MEASURE lines: the phase's gets and those of them that ended refused and error. A run of it that exits 1 gives no count, and it exits 1 for a file with a phase left open or absent, for one in which a get ended mismatched and for one in which one measure counts more than 2^25 rows, the judge's limit of rows of one measure. A GETS line counts every get row of its phase, and its counts are held to no limit of rows.",
        "a build with both `measure-tape tape` and `measure-judge samples`,",
        "whose judge prints GETS lines only under its flag --gets; the judge first",
        "A get ends mismatched in each of these states: its read handed off a chunk of other bytes than the pattern's, a chunk of another key than the one asked, a chunk of another version, allocation, session or split than its first chunk's, a chunk whose range does not start at the count of bytes handed off before it and end the chunk's length further on, a chunk whose range ends past the metadata and body lengths that the chunk states, or more bytes than its class holds, whether the read then completed or failed; its read handed off a chunk and ended under another key, version, allocation, session or split than its first chunk's, or under none; its read completed under another key than the one asked; it completed under another version than its get's; it completed with another split of metadata and body than its class's; it completed with another count of bytes than its class's. A read that did not complete, that handed off the pattern's bytes alone, each chunk under the asked key, under its first chunk's version, allocation, session and split and at the range that follows the bytes before it, no more than its class holds, or none, and that ended under its first chunk's key, version, allocation, session and split where it handed off a chunk, ends error.",
        "A samples file in which a get ended mismatched is one the judge refuses: it exits 1 and the command ends with exit 1 and no MEASURE line.",
        "the command's clock read at or past the limit, or its reading failed,",
        "at the reading behind the samples file's publication step, which each run that reaches its record takes,",
        "or at the reading behind the judging step, which a run takes where its samples file was published and none of the ends named ahead of it stands,",
        "the samples file was not published, the tools binary's recheck behind the judge failed, in a build of the binding file's head form the state directory's path did not name the locked directory at the judge (the start commit's build makes no such check), the judge did not start, its wait failed, the capture or the read of its output failed, it exited otherwise, or it printed output the command refuses (past 65536 bytes, not UTF-8, or a line it refuses), or the record's publication failed (RECORD's unsynced names the first error's kind, WouldBlock where the command held no lock to seal under); no MEASURE line. The record's publication and the output follow the last reading of the clock: a limit that passes while the record syncs or the lines are printed is not read, and that run ends with exit 0 where no other end of exit 1 stands.",
    ];
    for sentence in sentences {
        assert_eq!(usage.matches(sentence).count(), 1, "{sentence}");
    }

    let beside = |key: &str, stated: Provenance, stopped: Provenance, released: Released| {
        let supplied = stated.generator.clone();
        let control = ends(stated, Ok(&freed), released.clone()).record;
        assert_eq!(control["generator"], supplied, "{key}");
        let end = ends(stopped, Ok(&freed), released);
        assert_eq!((end.exit, end.measures.len()), (1, 0), "{key}");
        let cuts = (control.get("cut"), &end.record["cut"]);
        assert_eq!(cuts, (null, &"generator".into()), "{key}");
        let mut record = end.record;
        assert_eq!(record.get("generator"), null, "{key}");
        record["generator"] = control["generator"].clone();
        record["cut"] = serde_json::Value::Null;
        assert_eq!(record, control, "{key}");
        control
    };
    let refused: Released = Err("release: refused".to_owned());
    let control = beside("release", provenance(), unmeasured.clone(), refused);
    assert_eq!(control["release"], "release: refused");
    let unkept = Provenance {
        samples_sha256: None,
        ..unmeasured.clone()
    };
    let mut checked = end.clone();
    checked.record["samples_sha256"] = serde_json::Value::Null;
    assert_eq!(ends(unkept, Ok(&freed), released()), checked);
    let unpublished = Provenance {
        samples_sha256: None,
        ..provenance()
    };
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let held = [
        "    provenance.samples_sha256 = digest;\n",
        "    let kept = copy.as_ref().map(drop).map_err(Clone::clone);\n",
        "    let judge = || {\n        let judge = || {\n",
        "        guarded(kept, judge, &mut after, limit_us)\n    };\n    let ended = cell_ended(\n",
        "        judge,\n        provenance,\n        Attached {\n",
    ];
    let places = held.map(|step| command.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    for (word, count) in [("kept", 2), ("guarded", 1), ("samples_sha256", 2)] {
        assert_eq!(command.matches(word).count(), count, "{word}");
    }
    let mut after = || Some(0);
    let unrun = || -> Result<Vec<String>, String> { panic!("the judge started") };
    let end = {
        let provenance = unpublished;
        let kept = Err("the samples file was not published".to_owned());
        let judge = || guarded(kept, unrun, &mut after, 1);
        ended((&inputs, "made"), Ok(&freed), released(), judge, provenance)
    };
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let record = &end.record;
    let unset = (record.get("cut"), record.get("samples_sha256"));
    assert_eq!(unset, (null, null));
    assert_eq!(record["judge"], "the samples file was not published");
    let stated = (&record["exit"], &record["measures"], &record["generator"]);
    assert_eq!(stated, (&1.into(), &0.into(), &stated_generator()));
    type Stop = fn(&mut Provenance);
    let stops: [(&str, Stop); 2] = [
        ("teardown", |run| {
            run.teardown = Some("the environment stands".to_owned())
        }),
        ("limit", |run| run.limit_reached = true),
    ];
    for (key, stop) in stops {
        let (mut stated, mut stopped) = (provenance(), unmeasured.clone());
        stop(&mut stated);
        stop(&mut stopped);
        let control = beside(key, stated, stopped, released());
        assert!(control[key].is_string(), "{key}");
        if key == "teardown" {
            assert_eq!(control[key], "the environment stands");
        }
    }
    let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
    let unreleased = || panic!("a release ran behind an unproven stop");
    let marked = concluded(Ok((whole(&scratch), unproven)), unreleased);
    let stop = |generator: serde_json::Value| Provenance {
        teardown: marked.teardown.clone(),
        unstopped: marked.unstopped,
        generator,
        ..provenance()
    };
    let (stated, stopped) = (stop(stated_generator()), stop(serde_json::Value::Null));
    let control = beside("unstopped", stated, stopped, marked.released.clone());
    let fields = (&control["teardown"], &control["release"]);
    let written = "no release behind an unproven driver stop";
    assert_eq!(
        fields,
        (&"a driver's stop is unproven".into(), &written.into())
    );
    assert!(control["unstopped"].is_string());

    let unchanged = |ran: Result<&Ran, String>| {
        let stated = ends(provenance(), ran.clone(), released());
        assert_eq!(stated.record["generator"], stated_generator());
        let given = std::iter::once(serde_json::Value::Null).chain(shapes.iter().cloned());
        for generator in given {
            let unstated = Provenance {
                generator: generator.clone(),
                ..provenance()
            };
            let mut checked = stated.clone();
            checked.record["generator"] = generator.clone();
            let end = ends(unstated, ran.clone(), released());
            assert_eq!(end, checked, "{generator}");
        }
        (stated.record)
            .get("cut")
            .cloned()
            .expect("the record states its cut")
    };
    ran.cut = Some(Cut::new("refill-cap"));
    assert_eq!(unchanged(Ok(&ran)), "refill-cap");
    assert_eq!(unchanged(Err("tape: refused".to_owned())), "tape: refused");
    ran.cut = None;
    let drained = ran.drained.clone();
    let hit = super::ops::Drained { hit: 1, other: 0 };
    ran.drained = vec![("saturation", hit)];
    let reported = "saturation: 1 of its hits reported from the draining state";
    assert_eq!(unchanged(Ok(&ran)), reported);
    ran.drained = drained;
    ran.samples.begin("load", 1, None).unwrap();
    assert!(!ran.samples.whole());
    assert!(unchanged(Ok(&ran)).is_null());
}

#[test]
fn a_run_of_the_shipped_owner_ends_by_its_lives_words_and_the_old_cell_takes_no_peer_s_generator() {
    use super::record::Shipped;
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let peer = || serde_json::json!({"share_ppm": 0, "threads": "the peer's"});
    let ends = |generator: serde_json::Value, lives: Option<&[serde_json::Value]>| {
        let ran = Ran {
            shipped: lives.map(Shipped::of),
            ..whole(&scratch)
        };
        let provenance = Provenance {
            generator,
            ..provenance()
        };
        let judge = || Ok::<_, Unjudged>(Vec::new());
        let attached = Attached::scripted();
        cell_ended(
            (&inputs, "hdd"),
            Ok(&ran),
            released(),
            judge,
            provenance,
            attached,
        )
    };
    let null = serde_json::Value::Null;
    for generator in [null.clone(), peer()] {
        let old = ends(generator, None);
        assert_eq!((old.exit, &old.record["cut"]), (1, &"generator".into()));
        assert_eq!(old.record.get("owner_code"), None);
    }

    let phase = |begin: bool, end: bool| serde_json::json!({"begin": {"open": begin}, "end": {"open": end}});
    let life = |generator: serde_json::Value, clock: &str, journal: &[serde_json::Value]| serde_json::json!({"generator": generator, "clock": clock, "journal": journal, "store": {"calls": 3}, "phases": [{"late_ns": 1_000_000}, {"late_ns": 1_000_000}]});
    let open = [phase(true, true), phase(true, true)];
    let mut wider = peer();
    wider["pattern_us"] = 1.into();
    let other = [
        null.clone(),
        stated_generator(),
        serde_json::json!({"share_ppm": 1, "threads": "the peer's"}),
        serde_json::json!({"share_ppm": 0, "threads": "the owner's"}),
        serde_json::json!({"share_ppm": 0}),
        wider,
    ];
    for generator in other {
        let end = ends(
            stated_generator(),
            Some(&[life(generator.clone(), "segment", &open)]),
        );
        let record = &end.record;
        assert_eq!(
            (end.exit, &record["cut"]),
            (1, &"generator".into()),
            "{generator}"
        );
        assert_eq!(record["generator"], generator);
    }

    let unread = serde_json::json!({"begin": {"open": true}, "end": {"unread": "Busy"}});
    let journals = [
        (open.to_vec(), "open".into()),
        (vec![phase(false, false)], "closed".into()),
        (vec![phase(true, true), phase(true, false)], null.clone()),
        (vec![phase(true, true), unread], null.clone()),
        (Vec::new(), null.clone()),
    ];
    for (journal, word) in journals {
        let end = ends(null.clone(), Some(&[life(peer(), "segment", &journal)]));
        let record = &end.record;
        assert_eq!((end.exit, record.get("cut")), (0, Some(&null)), "{record}");
        assert_eq!(
            (&record["journal"], &record["clock"]),
            (&word, &"segment".into())
        );
        assert_eq!(
            (&record["generator"], &record["store"]["calls"]),
            (&peer(), &3.into())
        );
        assert_eq!(record["owner_record"], "cell-shipped");
        assert_eq!(record["late_ns"], 1_000_000);
        assert_eq!(record.get("gets_left_out"), None);
    }
    let apart = [
        life(peer(), "segment", &open),
        life(peer(), "scripted", &open),
    ];
    let end = ends(null.clone(), Some(&apart));
    assert_eq!(
        (end.record.get("clock"), end.record.get("clock_cause")),
        (Some(&null), Some(&null))
    );
    let full = |lives: &[Option<bool>]| {
        let lives: Vec<serde_json::Value> = (lives.iter())
            .map(|full| {
                let mut life = life(peer(), "segment", &open);
                life["volume_full"] = serde_json::json!(full);
                life
            })
            .collect();
        ends(null.clone(), Some(&lives)).record["volume_full"].clone()
    };
    assert_eq!(full(&[Some(false), Some(false)]), false);
    assert_eq!(full(&[Some(true), Some(false)]), true);
    assert_eq!(full(&[Some(true), None]), null);
    let unlived = ends(null.clone(), Some(&[]));
    assert_eq!(unlived.record["volume_full"], null);
    assert_eq!(
        (unlived.exit, &unlived.record["cut"]),
        (1, &"generator".into())
    );
}

/// `ended` receives the probe's `generator` result through `provenance.generator`.
#[test]
fn the_command_hands_ended_the_generator_as_the_probe_states_it() {
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let run = concat!(
        "                let generated = &mut provenance.generator;\n",
        "                let run = |bench: &mut Bound<'_, '_>| {\n",
        "                    drop(cycle.take());\n",
        "                    let ran = gated_pooled(\n",
        "                        bench.under(budget).bounded(),\n",
        "                        &inputs.state,\n",
        "                        &plan,\n",
        "                        tape,\n",
        "                        clock_us,\n",
        "                        step.as_mut(),\n",
        "                        (pool.as_ref(), end, Some(&clocks)),\n",
        "                    );\n",
        "                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);\n",
        "                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);\n",
        "                    *generated = match pool.as_ref() {\n",
        "                        None => generator(&ran.samples, buffer, seed, clock),\n",
        "                        Some(_) => generator_timed(&ran.samples),\n",
        "                    };\n",
        "                    ran\n",
        "                };\n",
    );
    let order = [
        "        generator: serde_json::Value::Null,\n",
        run,
        "                let ran = tenures(&of, &mut provenance.io, &mut custody, run, last);\n",
        "    let ended = cell_ended(\n",
        "        judge,\n        provenance,\n        Attached {\n",
    ];
    let places = order.map(|step| command.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    let counts = [
        (run, 1),
        ("let run = ", 1),
        ("generator", 4),
        ("generated", 2),
    ];
    for (word, count) in counts {
        assert_eq!(command.matches(word).count(), count, "{word}");
    }
    let named: Vec<&str> = (command.lines())
        .filter(|line| line.contains("provenance"))
        .collect();
    let lines = [
        "    let mut provenance = Provenance {",
        "                let generated = &mut provenance.generator;",
        "                let ran = tenures(&of, &mut provenance.io, &mut custody, run, last);",
        "    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);",
        "    provenance.samples_sha256 = digest;",
        "    provenance.load_end = load();",
        "    provenance.limit_reached = !inside(clock_us(), limit_us);",
        "        provenance,",
    ];
    assert_eq!(named, lines);
}

fn preflighted(scratch: &Scratch, first: &[u8]) -> (Checked, PathBuf, PathBuf) {
    let state = scratch.path().join("state");
    let mut candidate = super::inputs_tests::admitted(scratch);
    let at = |name: &str| scratch.path().join(name);
    let targets = at("targets.json");
    std::fs::write(&targets, first).unwrap();
    for (name, path) in [("TARGETS", &targets), ("TOP", &at("script"))] {
        let path = path.to_str().unwrap().to_owned();
        candidate.insert(format!("KESTRIKE_CELL_{name}"), path);
    }
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    let read = on_low_cpus(|| cell_checked(&|name| candidate.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    (read, targets, state)
}

/// The preflight copies the targets file once into a sealed memory file and hands the judge that copy's path. A file written or renamed to the operator's path behind the preflight is not read: the path the judge is handed reads the preflight's bytes, a write through it is refused, and the judge's stand-in reads those bytes through the word behind `--targets`.
#[test]
fn the_judge_reads_the_targets_bytes_of_the_preflight_whatever_stands_at_the_path_behind_it() {
    use std::io::Write;
    let scratch = Scratch::new();
    let at = |name: &str| scratch.path().join(name);
    let first = br#"{"the targets": "of the preflight"}"#;
    let (read, targets, state) = preflighted(&scratch, first);
    let handed = read.inputs.targets.clone().expect("a candidate's targets");
    std::fs::write(&targets, b"written in place behind the preflight").unwrap();
    assert_eq!(std::fs::read(&handed).unwrap(), first);
    std::fs::write(at("other.json"), b"renamed over the path").unwrap();
    std::fs::rename(at("other.json"), &targets).unwrap();
    assert_eq!(std::fs::read(&handed).unwrap(), first);
    let written = (std::fs::OpenOptions::new().write(true).open(&handed))
        .and_then(|mut copy| copy.write_all(b"over the copy"));
    assert!(written.is_err(), "the copy admits no write");
    assert_eq!(std::fs::read(&handed).unwrap(), first);

    std::fs::create_dir(&state).unwrap();
    let seen = at("seen");
    let copied = format!(
        "while [ $# -gt 1 ]; do [ \"$1\" = --targets ] && cat \"$2\" > {}; shift; done",
        shell_word(&seen)
    );
    stand_in(&read.inputs, &copied);
    let samples = state.join("cell-samples");
    let image = read.tools.as_ref().expect("the preflight's tools image");
    let lines = judged(
        (&read.inputs, image),
        "made",
        &samples,
        (&mut clock_us, read.plan.limit_us),
    );
    assert_eq!(lines, Ok(Vec::new()));
    assert_eq!(std::fs::read(&seen).unwrap(), first);
}

/// The judge reads the bytes hashed by `targets_sha256` through this process's `/proc/<pid>/fd/<n>` path. Those bytes stay fixed whether the child leaves the operator's targets file rewritten or restores it after the read. `shell_word` preserves the space and single quote in scratch paths embedded in the shell script.
#[test]
fn a_targets_file_rewritten_inside_the_judge_s_child_leaves_the_judge_on_the_preflight_s_bytes() {
    let scratch = Quoted::new();
    let at = |name: &str| scratch.path().join(name);
    let first = r#"{"the targets": "of the preflight"}"#;
    let rewrite = r#"{"the targets": "of the judge's child"}"#;
    let (read, targets, state) = preflighted(&scratch, first.as_bytes());
    let digest = sha256_of(first.as_bytes());
    assert_eq!(read.targets_sha256(), Some(digest.as_str()));

    std::fs::create_dir(&state).unwrap();
    let samples = state.join("cell-samples");
    let (kept, rewritten) = (at("kept"), at("rewrite"));
    std::fs::write(&kept, first).unwrap();
    std::fs::write(&rewritten, rewrite).unwrap();
    for (restored, after) in [(false, rewrite), (true, first)] {
        std::fs::write(&targets, first).unwrap();
        let (seen, there) = (
            at(&format!("seen-{restored}")),
            at(&format!("there-{restored}")),
        );
        let restore = match restored {
            true => format!("; cat {} > {}", shell_word(&kept), shell_word(&targets)),
            false => String::new(),
        };
        let body = format!(
            "while [ $# -gt 1 ]; do [ \"$1\" = --targets ] && word=\"$2\"; shift; done; \
             cat {rewritten} > {targets}; cat \"$word\" > {seen}; cat {targets} > {there}{restore}",
            rewritten = shell_word(&rewritten),
            targets = shell_word(&targets),
            seen = shell_word(&seen),
            there = shell_word(&there),
        );
        stand_in(&read.inputs, &body);
        let image = read.tools.as_ref().expect("the preflight's tools image");
        let lines = judged(
            (&read.inputs, image),
            "made",
            &samples,
            (&mut clock_us, read.plan.limit_us),
        );
        scratch.held();
        let read_back = |path: &Path| std::fs::read_to_string(path).unwrap();
        let reads = (read_back(&there), read_back(&seen), read_back(&targets));
        let wanted = (rewrite.to_owned(), first.to_owned(), after.to_owned());
        assert_eq!(
            (lines, reads),
            (Ok(Vec::new()), wanted),
            "restored: {restored}"
        );
    }
    let handed = read.inputs.targets.clone().expect("a candidate's targets");
    let named = handed.strip_prefix(format!("/proc/{}/fd", std::process::id()));
    let descriptor = named
        .ok()
        .and_then(|name| name.to_str()?.parse::<i32>().ok());
    assert!(descriptor.is_some(), "{}", handed.display());
    let calls = invocations(&state.join("words"));
    let word = ["--targets".to_owned(), handed.to_str().unwrap().to_owned()];
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| call.ends_with(&word)), "{calls:?}");
    scratch.held();
}

#[test]
fn the_words_log_holds_each_argument_of_each_call_and_a_path_that_is_not_utf_8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    stand_in(&inputs, "exit 0");
    let odd = ["a\nb", r"c\nd\\e", "", "f g"];
    let limit = std::time::Duration::from_secs(inputs.limit_s);
    for args in [&odd[..], &[]] {
        let mut call = std::process::Command::new("/bin/sh");
        call.arg(&inputs.top).args(args);
        let ran = super::units_tests::ran_within("the stand-in", call, false, limit);
        let (status, _) = ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
        assert!(status.success(), "{status:?}");
    }
    let calls = invocations(&scratch.path().join("words"));
    assert_eq!(calls, [odd.map(str::to_owned).to_vec(), Vec::new()]);
    scratch.held();
    let unnamed = std::ffi::OsStr::from_bytes(b"/a\xff");
    let refused = std::panic::catch_unwind(|| shell_word(Path::new(unnamed)));
    assert!(refused.is_err());
}

#[test]
fn a_kernel_read_that_names_an_error_leaves_the_exit_and_the_lines() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let line = r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#;
    let unread: Released = Ok("Uncategorized".to_owned());
    let judge = || Ok::<_, Unjudged>(vec![line.to_owned()]);
    let end = ended((&inputs, "made"), Ok(&ran), unread, judge, provenance());
    assert_eq!(
        (end.exit, end.measures.as_slice()),
        (0, [r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1, "members": {"warm_install_run": 1048576}}"#.to_owned()].as_slice())
    );
    assert_eq!(end.record["kernel_read"], "Uncategorized");
    let null = Some(&serde_json::Value::Null);
    let shares = (end.record.get("generator"), end.record.get("hugepages"));
    assert_eq!(shares, (Some(&stated_generator()), null));
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&0.into(), &1.into())
    );
    assert!(end.record["release"].is_null());
}

#[test]
fn a_run_whose_clean_stop_refuses_its_warm_attach_s_charge_ends_with_exit_1_and_names_the_cut() {
    let plan = super::phases_tests::planned(200_000);
    let tape = Tape::parse(super::phases_tests::WARM_TAPE).unwrap();
    let run = |budget: usize| {
        let scratch = Scratch::new();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        rig.budget = budget;
        let mut now = 1_000_000u64;
        five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            now += 250;
            Some(now)
        })
    };
    let (mut short, mut fitting) = (0usize, 268_435_456usize);
    assert_eq!(run(fitting).cut, None);
    while fitting - short > 1 {
        let middle = short + (fitting - short) / 2;
        match run(middle).cut {
            None => fitting = middle,
            Some(_) => short = middle,
        }
    }
    let refused = run(short);
    let cut = refused.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(cut, Some("warm-envelope Envelope"));
    assert_eq!(refused.opens.len(), 1, "the restart never opens");
    let first = run(0);
    let first_cut = first.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(
        (first_cut, first.opens.len()),
        (Some("open refused Envelope"), 1)
    );
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let depth = plan.shape.values().table_depth;
    let io = io_shape(&plan.shape.storage(false).unwrap(), &arena, depth, 2);
    let attempted = Provenance {
        io: Some(io.clone()),
        ..provenance()
    };

    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made-warm"),
        Ok(&refused),
        released(),
        unstarted,
        attempted,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut printed), 1);
    let printed = String::from_utf8(printed).unwrap();
    assert!(!printed.contains("MEASURE"), "{printed}");
    let record = printed.strip_prefix("\nRECORD ").unwrap();
    let record: serde_json::Value = serde_json::from_str(record).unwrap();
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&1.into(), &0.into())
    );
    assert_eq!(record["cut"], "warm-envelope Envelope");
    assert_eq!(record["io"], io, "the record keeps io beside a cut");
    let opens = record["opens"].as_array().unwrap();
    assert_eq!(opens.len(), 1);
    assert_eq!(
        (&opens[0]["open"], &opens[0]["reason_code"]),
        (&"cold".into(), &"Open".into())
    );
    assert!(record["judge"].is_null());
    let synced = state::read(scratch.path(), "cell-record").unwrap();
    assert_eq!(synced, Some(format!("{record}\n")));
}

#[test]
fn a_refused_open_with_whole_samples_ends_with_exit_1_and_its_cut() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.store_refuses = true;
    let refused = five_phases(&mut rig, scratch.path(), &plan, &tape, clock());
    assert!(refused.samples.whole());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&refused),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&1.into(), &0.into())
    );
    assert_eq!(end.record["cut"], "open refused store");
    assert_eq!(end.record["opens"][0]["open"], "refused");
    assert!(end.record["judge"].is_null());

    let mut cut = whole(&scratch);
    let behind = format!(
        "replay-behind: restart reached its cutoff {0} with {0} rows unstarted that were due 1000000 us or more before it",
        u64::MAX
    );
    cut.cut = Some(Cut::new(behind.as_str()));
    assert!(cut.samples.whole());
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], behind.as_str());

    let mut open = cut;
    open.cut = None;
    open.samples.begin("load", 1, None).unwrap();
    assert!(!open.samples.whole());
    let end = ended(
        (&inputs, "made"),
        Ok(&open),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert!(end.record["cut"].is_null() && end.record["judge"].is_null());
}

/// A cut run, a reached limit, an unclean teardown, a refused release, a run that never began and a judge that exits other than 0 or prints another line each end with exit 1 and no `MEASURE` line; the first five start no judge. Judge output that is not UTF-8 or longer than `MEASURES_BYTES`, the bound the usage text names, ends so with its refusal under `judge`, and output of exactly `MEASURES_BYTES` bytes is relayed. A limit that passes while the judge runs reads under `limit` as one reached ahead of the judge.
#[test]
fn a_cut_run_a_refused_release_and_a_failed_judge_end_with_exit_1_and_no_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let capped = super::phases::Plan {
        refill_cap_s: 0,
        ..plan()
    };
    let cut = ran(&capped, &scratch).0;
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], "refill-cap");
    assert_eq!(end.record["targets_sha256"], "b".repeat(64));
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&1.into(), &0.into())
    );

    let ran = whole(&scratch);
    let refused: Released = Err("release: VfioInUse".to_owned());
    let limit = Provenance {
        limit_reached: true,
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        limit.clone(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        refused.clone(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let unstopped = Provenance {
        teardown: Some("a driver stayed attached".to_owned()),
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        unstopped,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["teardown"], "a driver stayed attached");
    assert_eq!(end.record["exit"], 1);
    let end = ended((&inputs, "made"), Ok(&ran), refused, unstarted, limit);
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["release"], "release: VfioInUse");
    assert_eq!(end.record["exit"], 1);
    assert_eq!(end.record["targets_sha256"], "b".repeat(64));
    assert!(end.record["kernel_read"].is_null());
    let note = end.record["limit"].as_str().unwrap();
    assert!(note.contains("a run the controller ends at its limit"));
    assert!(note.contains("rebooted before the next bind"));

    let now = std::cell::Cell::new(9);
    let lines = || {
        now.set(10);
        Ok(vec!["MEASURE".to_owned()])
    };
    let late = || guarded(Ok(()), lines, &mut || Some(now.get()), 10);
    let end = ended((&inputs, "made"), Ok(&ran), released(), late, provenance());
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["judge"], "the judge ended past the limit");
    assert_eq!(end.record["limit"], note);

    let unfinished = || Err("cell-measures: unfinished at the limit".to_owned());
    now.set(9);
    let slow_to_fail = || {
        now.set(10);
        unfinished()
    };
    let cut = || guarded(Ok(()), slow_to_fail, &mut || Some(now.get()), 10);
    let end = ended((&inputs, "made"), Ok(&ran), released(), cut, provenance());
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(
        end.record["judge"],
        "cell-measures: unfinished at the limit"
    );
    assert_eq!(end.record["limit"], note);
    let inside = || guarded(Ok(()), unfinished, &mut || Some(9), 10);
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        inside,
        provenance(),
    );
    assert_eq!(
        end.record["judge"],
        "cell-measures: unfinished at the limit"
    );
    assert!(end.record["limit"].is_null());

    let unbound = Err("bind: Posture".to_owned());
    let end = ended(
        (&inputs, "made"),
        unbound,
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, &end.record["cut"]), (1, &"bind: Posture".into()));
    assert_eq!(end.record["exit"], 1);

    let samples = scratch.path().join("samples");
    let line = "MEASURE {\"target\": \"made.origin-load\", \"value\": 1, \"low\": 1, \"high\": 1}";
    let gets = counts_of_no_get();
    let behind = gets.map(|gets| format!("; echo '{gets}'")).concat();
    let refused = format!("measure-judge printed {GETS_OF_LOAD:?}");
    for (body, reason) in [
        (format!("echo '{line}'; exit 1"), None),
        (format!("echo '{line}'; echo other"), None),
        (format!("echo '{line}'; echo 'MEASURE {{'"), None),
        (format!("echo '{line} x'"), None),
        (format!("echo '{line}'; echo '{line}'"), None),
        (format!("echo '{line}'; head -c 65536 /dev/zero"), None),
        (format!("echo '{line}'{behind}"), Some(&refused)),
        (
            format!("echo '{GETS_OF_LOAD}'; echo '{line}'"),
            Some(&refused),
        ),
        (format!(":{behind}"), Some(&refused)),
    ] {
        stand_in(&inputs, &body);
        let judge = || {
            judged(
                (&inputs, &sh()),
                "made",
                &samples,
                (&mut clock_us, deadline(&inputs)),
            )
            .map_err(unjudged)
        };
        let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
        assert_eq!((end.exit, end.measures.len()), (1, 0), "{body}");
        assert_eq!(
            (&end.record["exit"], &end.record["measures"]),
            (&1.into(), &0.into()),
            "{body}: the record's exit and measures"
        );
        let judge = &end.record["judge"];
        match reason {
            Some(reason) => assert_eq!(judge, reason.as_str(), "{body}: the record's judge"),
            None => assert!(judge.is_string(), "{body}: the record's judge"),
        }
    }

    let judged_by = |body: &str| {
        stand_in(&inputs, body);
        let judge = || {
            judged((&inputs, &sh()), "made", &samples, (&mut clock(), u64::MAX)).map_err(unjudged)
        };
        ended((&inputs, "made"), Ok(&ran), released(), judge, provenance())
    };
    let end = judged_by(&format!("echo '{line}'; printf 'MEASURE \\377\\n'"));
    assert_eq!((end.exit, &end.measures), (1, &Vec::new()));
    assert_eq!(end.record["judge"], "cell-measures: not UTF-8");
    let usage = USAGE.replace('\n', " ");
    let named = format!("(past {MEASURES_BYTES} bytes, not UTF-8, or a line it refuses)");
    assert_eq!(usage.matches(&named).count(), 1);
    let bound = usize::try_from(MEASURES_BYTES).unwrap();
    let framing = r#"MEASURE {"target": "made.", "value": 1, "low": 1, "high": 1}"#.len() + 1;
    let output = scratch.path().join("output");
    for bytes in [bound, bound + 1] {
        let name = "a".repeat(bytes - framing);
        let text = format!("{}\n", line.replacen("origin-load", &name, 1));
        assert_eq!(text.len(), bytes);
        std::fs::write(&output, &text).unwrap();
        let end = judged_by(&format!("cat {}", shell_word(&output)));
        let over = format!("cell-measures: printed more than {MEASURES_BYTES} bytes");
        let open = text.strip_suffix("}\n").unwrap();
        let relayed = format!("{open}, \"members\": {{\"warm_install_run\": 1048576}}}}");
        let (exit, measures, judge) = match bytes == bound {
            true => (0, vec![relayed], serde_json::Value::Null),
            false => (1, Vec::new(), over.into()),
        };
        assert_eq!((end.exit, &end.measures), (exit, &measures), "{bytes}");
        assert_eq!(end.record["judge"], judge, "{bytes}");
    }
}

/// The identity line holds the form, the run, the cycle, the byte count, the serial and the namespace, and differs where any of the last five differs.
#[test]
fn the_identity_line_differs_in_each_of_run_cycle_byte_count_serial_and_namespace() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path()).base();
    let whole = super::inputs::Base {
        run: "made-run-1".to_owned(),
        cycle: 0,
        device: "/dev/nvme1n1".into(),
        bytes: 1 << 30,
        state: scratch.path().to_path_buf(),
        limit_s: 600,
        wc_manifest: "/etc/kestrike/wc.json".into(),
        launch: None,
    };
    assert_eq!(inputs, whole);
    let line = identity(&inputs, "vol0abc", "nvme1n1");
    assert_eq!(
        line,
        "{\"bytes\":1073741824,\"cycle\":0,\"form\":1,\"namespace\":\"nvme1n1\",\"run\":\"made-run-1\",\"serial\":\"vol0abc\"}\n"
    );
    let mut other = inputs.clone();
    other.run = "made-run-2".to_owned();
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    other = inputs.clone();
    other.cycle = 1;
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    other = inputs.clone();
    other.bytes = 4096;
    assert_ne!(identity(&other, "vol0abc", "nvme1n1"), line);
    assert_ne!(identity(&inputs, "vol0abd", "nvme1n1"), line);
    assert_ne!(identity(&inputs, "vol0abc", "nvme2n1"), line);
}

/// The whole set of variables reads; another class, a seed outside the workload's seeds, a byte count that differs from `sizes.volume_gib * 2^30`, an unreadable or malformed workload file, a tools path that is absent or has no execute bit and an absent targets file are each refused by name, with the state directory still absent.
#[test]
fn a_refused_input_is_named_before_any_effect() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let whole = super::inputs_tests::admitted(&scratch);
    let workload = scratch.path().join("workload.json");
    let refusal = |name: &str, value: &str| super::inputs_tests::refusal(&whole, &[(name, value)]);
    for own in [
        "cell-tape",
        "cell-record",
        "cell-samples",
        "cell-measures",
        "mappings",
        "cell-release",
        "cell-discard",
    ] {
        let inside = state.join(own);
        let inside = inside.to_str().unwrap();
        assert_eq!(
            refusal("WORKLOAD", inside),
            super::inputs_tests::kept("WORKLOAD", inside)
        );
        assert_eq!(
            refusal("TOP", inside),
            super::inputs_tests::kept("TOP", inside)
        );
    }
    let before_us = monotonic_us();
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    let after_us = monotonic_us();
    let first_us = read.plan.limit_us - 600 * 1_000_000;
    assert!((before_us..=after_us).contains(&first_us), "{first_us}");
    assert_eq!(read.plan.shape.bytes, 1073741824);
    assert_eq!(read.workload.kind, "made");
    let unread = |name: &str, path: &str| super::inputs_tests::unread(name, path, "NotFound");
    let tools = |path: &str| {
        let rule = "a regular file with an execute bit that the command opens";
        Some(format!("KESTRIKE_CELL_TOOLS: {path}: {rule}"))
    };
    let seed = Some("KESTRIKE_CELL_SEED: 9: one of the workload file's seeds".to_owned());
    let size = "KESTRIKE_CELL_BYTES: 2147483648: the workload's volume size, 1073741824 bytes";
    let size = Some(size.to_owned());
    let classes = "KESTRIKE_CELL_CLASS: pilot: baseline, noise, characterization or candidate";
    assert_eq!(refusal("CLASS", "pilot"), Some(classes.to_owned()));
    assert_eq!(refusal("SEED", "9"), seed);
    assert_eq!(refusal("BYTES", "2147483648"), size);
    assert_eq!(
        refusal("WORKLOAD", "/nonexistent/w.json"),
        unread("WORKLOAD", "/nonexistent/w.json")
    );
    let regular = workload.to_str().unwrap();
    assert_eq!(refusal("TOOLS", regular), tools(regular));
    assert_eq!(
        refusal("TOOLS", "/nonexistent/tools"),
        tools("/nonexistent/tools")
    );
    let mut candidate = whole.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    candidate.insert(
        "KESTRIKE_CELL_TARGETS".to_owned(),
        "/nonexistent/t".to_owned(),
    );
    let refused =
        on_low_cpus(|| cell_checked(&|name| candidate.get(name).cloned().map(Into::into))).err();
    assert_eq!(refused, unread("TARGETS", "/nonexistent/t"));
    std::fs::create_dir(scratch.path().join("up")).unwrap();
    let upward = scratch.path().join("up/../state");
    let (kept, absent) = (state.join("cell-tape"), scratch.path().join("absent"));
    let (upward, kept) = (upward.to_str().unwrap(), kept.to_str().unwrap());
    let absent = absent.to_str().unwrap();
    let classed = [("CLASS", "candidate"), ("TARGETS", absent)];
    let pairs: [(&[(&str, &str)], _, _); 7] = [
        (&[], ("STATE", upward), ("TOP", kept)),
        (&[], ("STATE", upward), ("WC_MANIFEST", kept)),
        (&[], ("TOP", kept), ("WORKLOAD", absent)),
        (&[], ("SEED", "9"), ("BYTES", "2147483648")),
        (&[], ("SHAPE", absent), ("TOOLS", absent)),
        (&[], ("SHAPE", kept), ("WORKLOAD", absent)),
        (&classed, ("TARGETS", kept), ("WORKLOAD", absent)),
    ];
    let first_of = |changes: &[(&str, &str)]| super::inputs_tests::refusal(&whole, changes);
    let worded = |(name, value): (&str, &str)| match name {
        "SEED" => seed.clone(),
        "BYTES" => size.clone(),
        "TOOLS" => tools(value),
        _ if value == kept => super::inputs_tests::kept(name, value),
        _ => unread(name, value),
    };
    for (under, first, later) in pairs {
        let alone = [under, &[later][..]].concat();
        assert_eq!(first_of(&alone), worded(later), "{later:?}");
        let both = [under, &[first, later][..]].concat();
        let stepped = format!(
            "KESTRIKE_CELL_STATE: {upward}: the state directory is a path with no .. component"
        );
        let refused = match first {
            ("STATE", _) => Some(stepped),
            _ => worded(first),
        };
        assert_eq!(first_of(&both), refused, "{first:?}");
    }
    let walked = [
        "WC_MANIFEST",
        "WORKLOAD",
        "TOOLS",
        "TOP",
        "TARGETS",
        "SHAPE",
    ];
    for (at, first) in walked.iter().enumerate() {
        let class = match walked[at..].contains(&"TARGETS") {
            true => "candidate",
            false => "baseline",
        };
        let mut inside = vec![("CLASS", class)];
        inside.extend(walked[at..].iter().map(|name| (*name, kept)));
        assert_eq!(first_of(&inside), super::inputs_tests::kept(first, kept));
    }
    let (last, ahead) = walked.split_last().unwrap();
    let variable = |name: &str| format!("KESTRIKE_CELL_{name}");
    let ahead: Vec<String> = ahead.iter().map(|name| variable(name)).collect();
    let listing = format!("in the order {} and {},", ahead.join(", "), variable(last));
    let unwrapped = USAGE.replace('\n', " ");
    assert_eq!(unwrapped.matches(&listing).count(), 1, "{listing}");
    let upward_clause = "KESTRIKE_CELL_STATE the state directory, an absolute path with no .. component (a path with one is refused by the variable's name, the path and that rule):";
    let stated = super::inputs_tests::usage_words();
    assert_eq!(stated.matches(upward_clause).count(), 1);
    let crowded = WORKLOAD
        .replace(
            r#""population_objects":8"#,
            r#""population_objects":33554432"#,
        )
        .replace("1048576", "1073741568")
        .replace(r#""concurrency":2"#, r#""concurrency":1"#);
    std::fs::write(&workload, crowded).unwrap();
    let unplaced = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .err()
        .unwrap();
    assert_eq!(unplaced, "KESTRIKE_CELL_WORKLOAD: keys: the entry cap");
    assert_eq!(refusal("BYTES", "2147483648"), size);
    assert_eq!(refusal("SHAPE", absent), Some(unplaced));
    std::fs::write(&workload, "{").unwrap();
    let malformed = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .err()
        .unwrap();
    assert!(
        malformed.starts_with("KESTRIKE_CELL_WORKLOAD: "),
        "{malformed}"
    );
    assert!(!state.exists());
}

/// The test isolates its affinity changes on a spawned thread, so the test runner's threads keep their CPU masks.
#[test]
fn the_input_check_gives_the_recovery_the_thread_s_cpus_less_the_owner_s_and_refuses_the_owner_s_cpu_alone()
 {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let whole = super::inputs_tests::admitted(&scratch);
    let check = || cell_checked(&|name| whole.get(name).cloned().map(Into::into));
    let shallow = scratch.path().join("shape.json");
    let depth_7 = serde_json::json!({
        "read_ops": 2,
        "read_commands": 4,
        "read_ahead": 0,
        "buffer_bytes": 16384,
        "table_depth": 7,
        "metadata_commands": 1,
    });
    std::fs::write(&shallow, depth_7.to_string()).unwrap();
    let shape = shallow.to_str().unwrap();
    let absent = scratch.path().join("absent");
    let absent = absent.to_str().unwrap();
    let targets = [("CLASS", "candidate"), ("TARGETS", absent)];
    let tools = format!(
        "KESTRIKE_CELL_TOOLS: {absent}: a regular file with an execute bit that the command opens"
    );
    let unread = super::inputs_tests::unread("TARGETS", absent, "NotFound").unwrap();
    let rows: [(&[(&str, &str)], &str); 5] = [
        (&[("SHAPE", shape)], "shape-record: BurstAboveDepth"),
        (&[("TOOLS", absent)], tools.as_str()),
        (&targets, unread.as_str()),
        (
            &[("SHAPE", shape), targets[0], targets[1]],
            "shape-record: BurstAboveDepth",
        ),
        (&[("TOOLS", absent), targets[0], targets[1]], tools.as_str()),
    ];
    on_low_cpus(|| {
        let mask = CpuSet::current().unwrap();
        let read = check().unwrap_or_else(|why| panic!("{why}"));
        let cpus = (read.plan.shape.cpus).expect("the checked plan's shape holds the pair");
        let owner = usize::try_from(cpus.owner()).unwrap();
        let mut recovery = mask;
        recovery.remove(owner);
        assert!(mask.contains(owner), "{cpus:?} {mask:?}");
        assert_eq!((cpus.recovery(), read.cpus), (recovery, cpus));
        let tape = Tape::parse(TAPE).unwrap();
        let sized = read.workload.sized(&read.plan, &tape).unwrap();
        assert_eq!(sized.shape.cpus, Some(cpus));
        let unset = Shape {
            cpus: None,
            ..read.plan.shape.clone()
        };
        let spare = recovery.cpus().next().unwrap();
        let both = CpuSet::from_cpus(&[owner, spare]).unwrap();
        let two = cpus_of(Ok(both), Ok(cpus.owner())).unwrap();
        let of_two = Shape {
            cpus: Some(two),
            ..unset.clone()
        };
        let lone = CpuSet::from_cpus(&[spare]).unwrap();
        let four = CpuSet::from_cpus(&[3, 7, 11, 200]).unwrap();
        let of_four = Shape {
            cpus: Some(cpus_of(Ok(four), Ok(7)).unwrap()),
            ..unset.clone()
        };
        let three = CpuSet::from_cpus(&[3, 11, 200]).unwrap();
        for (shape, held) in [(&unset, mask), (&of_two, lone), (&of_four, three)] {
            for warm in [false, true] {
                let (_, config, _) = shape.plan(warm).unwrap();
                assert_eq!(config.volume().recovery.cpus, held, "warm: {warm}");
            }
        }
        let first = || {
            rows.map(|(changes, _)| {
                let bad = given(&whole, changes);
                cell_checked(&|var| bad.get(var).cloned().map(Into::into)).err()
            })
        };
        assert_eq!(first(), rows.map(|(_, named)| Some(named.to_owned())));
        CpuSet::from_cpus(&[owner])
            .unwrap()
            .apply_current()
            .unwrap();
        for (shape, warm) in [&read.plan.shape, &sized.shape]
            .into_iter()
            .flat_map(|shape| [(shape, false), (shape, true)])
        {
            let (_, config, _) = shape.plan(warm).unwrap();
            assert_eq!(config.volume().recovery.cpus, recovery, "warm: {warm}");
        }
        let refused = check().err().unwrap();
        let alone = format!("recovery-cpus: the thread may use the owner's CPU {owner} alone");
        assert_eq!(refused, alone);
        assert_eq!(first(), rows.map(|_| Some(alone.clone())));
        CpuSet::from_cpus(&[spare])
            .unwrap()
            .apply_current()
            .unwrap();
        let moved = format!("recovery-cpus: the thread may use the owner's CPU {spare} alone");
        assert_eq!(super::owner::cpus().err(), Some(moved));
    });
    assert!(!state.exists());
    let source = include_str!("measure.rs");
    let from = source.find("\npub(crate) fn checked_over(").unwrap() + 1;
    let body = &source[from..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let opened = body.find(") -> Result<Checked, String> {\n").unwrap();
    let head: Vec<&str> = body[opened..].lines().skip(1).take(3).collect();
    let read = [
        "    let cpus = cpus()?;",
        "    startable(&cpus)?;",
        "    let inputs = Inputs::read(var)?;",
    ];
    assert_eq!(head, read);
    assert_eq!(body.matches("cpus()").count(), 1);
    let planned = "let mut plan = workload.plan(&inputs.run, inputs.bytes, limit_us);\n    plan.shape.cpus = Some(cpus);\n";
    assert_eq!(body.matches(planned).count(), 1);
    assert_eq!(body.matches("shape.cpus").count(), 1);
}

/// The filter that `unread_affinity` installs stays in force on the calling thread for the rest of the thread's life, so each later `sched_getaffinity` call of that thread fails with `EINVAL`.
pub(crate) fn unread_affinity() -> Option<i32> {
    let invalid = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EINVAL).expect("an errno");
    super::tools_tests::filter_calls(&[libc::SYS_sched_getaffinity], invalid);
    CpuSet::current()
        .err()
        .and_then(|error| error.raw_os_error())
}

#[test]
fn a_failed_read_of_the_thread_s_affinity_is_refused_with_recovery_cpus_and_no_state_directory() {
    let limit = std::time::Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let scratch = Scratch::new();
    let whole = super::inputs_tests::admitted(&scratch);
    let state = scratch.path().join("state");
    let check = || cell_checked(&|name| whole.get(name).cloned().map(Into::into));
    let admitted = on_low_cpus(|| check().map(drop));
    assert_eq!(admitted, Ok(()), "premise: the inputs are valid");
    let (answer, refused) = on_low_cpus(|| (unread_affinity(), check().err()));
    assert_eq!(answer, Some(libc::EINVAL), "premise: the filter's answer");
    let unread = "recovery-cpus: the read of the thread's permitted CPUs: InvalidInput";
    assert_eq!(refused.as_deref(), Some(unread));
    assert!(!state.exists());
}

#[test]
fn the_input_check_reads_the_affinity_ahead_of_its_first_variable_and_plans_on_that_one_read() {
    let limit = std::time::Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let scratch = Scratch::new();
    let whole = super::inputs_tests::admitted(&scratch);
    let state = scratch.path().join("state");
    on_low_cpus(|| {
        let mask = CpuSet::current().unwrap();
        let answer = std::cell::Cell::new(None);
        let read = cell_checked(&|name| {
            if answer.get().is_none() {
                answer.set(Some(unread_affinity()));
            }
            whole.get(name).cloned().map(Into::into)
        });
        let einval = Some(libc::EINVAL);
        assert_eq!(answer.get(), Some(einval), "premise: the filter's answer");
        let read = read.unwrap_or_else(|why| panic!("{why}"));
        let owner = read.cpus.owner();
        let held = usize::try_from(owner).unwrap();
        assert!(mask.contains(held), "{owner} {mask:?}");
        let placed = super::binding::node_of(owner);
        let pair = cpus_of(Ok(mask), Ok(owner)).map(|pair| pair.on(placed));
        assert_eq!(pair, Ok(read.cpus));
        assert_eq!(read.plan.shape.cpus, Some(read.cpus));
        for warm in [false, true] {
            let (_, config, _) = read.plan.shape.plan(warm).unwrap();
            let held = config.volume().recovery.cpus;
            assert_eq!(held, read.cpus.recovery(), "warm: {warm}");
        }
        let unread = CpuSet::current()
            .err()
            .and_then(|error| error.raw_os_error());
        assert_eq!(unread, einval, "premise: the filter stays behind the check");
    });
    assert!(!state.exists());
}

#[test]
fn the_input_check_and_its_plans_make_no_affinity_read_behind_the_first_variable_lookup() {
    const CASE: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_tests::",
        "the_input_check_and_its_plans_make_no_affinity_read_behind_the_first_variable_lookup",
    );
    const PROBE: &str = "KESTRIKE_CELL_CASE_AFFINITY_PROBE";
    const HELD: &str = "KESTRIKE_CELL_CASE_HELD_SCRATCH";
    if crate::exact_child::is_child(CASE) {
        super::tools_tests::coreless();
        let held = std::env::var_os(HELD).expect("the parent's scratch");
        let scratch = Scratch::under(Path::new(&held));
        let whole = super::inputs_tests::admitted(&scratch);
        on_low_cpus(|| {
            let armed = std::cell::Cell::new(false);
            let read = cell_checked(&|name| {
                if !armed.replace(true) {
                    super::tools_tests::end_at_calls(&[libc::SYS_sched_getaffinity]);
                }
                whole.get(name).cloned().map(Into::into)
            });
            assert!(armed.get(), "premise: the check looked a variable up");
            let read = read.unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(read.plan.shape.cpus, Some(read.cpus));
            for warm in [false, true] {
                let (_, config, _) = read.plan.shape.plan(warm).unwrap();
                let held = config.volume().recovery.cpus;
                assert_eq!(held, read.cpus.recovery(), "warm: {warm}");
            }
            if std::env::var_os(PROBE).is_some() {
                let read = CpuSet::current();
                panic!("the affinity read returned to its process: {read:?}");
            }
        });
        assert!(!scratch.path().join("state").exists());
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let limit = std::time::Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let held = Scratch::new();
    let ended = |env: &[(&str, &str)]| {
        let env: Vec<_> = [(HELD, held.path().as_os_str())]
            .into_iter()
            .chain(
                env.iter()
                    .map(|&(key, value)| (key, std::ffi::OsStr::new(value))),
            )
            .collect();
        let ended = super::tools_tests::ended_by(CASE, &env, limit);
        let left = std::fs::read_dir(held.path()).map_err(|error| error.kind());
        (ended, left.map(Iterator::count))
    };
    assert_eq!(ended(&[]), (Ok(None), Ok(0)), "the check and its plans");
    let probed = ended(&[(PROBE, "1")]);
    let read = (Ok(Some(libc::SIGSYS)), Ok(1));
    assert_eq!(probed, read, "a read behind the plans, and its scratch");
    let path = held.path().to_owned();
    drop(held);
    let stands = path.try_exists().map_err(|error| error.kind());
    assert_eq!(stands, Ok(false), "the case removes its children's scratch");
}

#[test]
fn an_owner_cpu_at_or_past_the_lcore_bound_is_refused_and_one_below_it_is_admitted() {
    let bound = spdk_sys::RTE_MAX_LCORE;
    let others = CpuSet::from_cpus(&[0, 1]).unwrap();
    let pair = |owner| cpus_of(Ok(others), Ok(owner)).unwrap();
    for owner in [bound, bound + 1, u32::MAX] {
        let refused = format!(
            "recovery-cpus: the thread runs on CPU {owner}, at or past the driver's lcore bound {bound}"
        );
        assert_eq!(startable(&pair(owner)), Err(refused));
    }
    assert_eq!(startable(&pair(bound - 1)), Ok(()));
}

#[test]
fn under_one_mask_the_pair_s_owner_is_each_cpu_the_thread_is_moved_to() {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let permitted: Vec<usize> = CpuSet::current().unwrap().cpus().collect();
                assert!(
                    permitted.len() >= 3,
                    "the case needs three permitted CPUs, so its mask leaves the lowest out: {permitted:?}"
                );
                let shifted: Vec<usize> = permitted[1..].iter().copied().take(3).collect();
                let mask = CpuSet::from_cpus(&shifted).unwrap();
                // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
                let running = || usize::try_from(unsafe { libc::sched_getcpu() }).ok();
                for &target in &shifted {
                    let mut recovery = mask;
                    recovery.remove(target);
                    let turn = || {
                        CpuSet::from_cpus(&[target])
                            .unwrap()
                            .apply_current()
                            .unwrap();
                        mask.apply_current().unwrap();
                        let (before, read, after) = (running(), super::owner::cpus(), running());
                        (before == Some(target) && after == Some(target)).then_some(read)
                    };
                    let held: Vec<_> = (0..512)
                        .filter_map(|_| turn())
                        .take(8)
                        .map(|read| read.unwrap_or_else(|why| panic!("{why}")))
                        .collect();
                    let stayed = held.len();
                    assert_eq!(stayed, 8, "{stayed} of 512 turns stayed on CPU {target}");
                    let named = |owner: u32| usize::try_from(owner) == Ok(target);
                    let others = (held.iter()).filter(|pair| !named(pair.owner())).count();
                    assert!(
                        others < 2,
                        "{others} of eight turns on CPU {target} name another owner"
                    );
                    for pair in held.iter().filter(|pair| named(pair.owner())) {
                        assert_eq!(pair.recovery(), recovery, "{mask:?}");
                    }
                }
            })
            .join()
            .unwrap();
    });
}

#[test]
fn the_pair_is_the_cpu_and_the_set_less_it_and_an_empty_remainder_or_a_failed_read_is_refused() {
    let set = |cpus: &[usize]| CpuSet::from_cpus(cpus).unwrap();
    let failed = || std::io::Error::from_raw_os_error(libc::EINVAL);
    let pair = |set, cpu| cpus_of(set, cpu).map(|pair| (pair.owner(), pair.recovery()));
    assert_eq!(pair(Ok(set(&[2, 3])), Ok(3)), Ok((3, set(&[2]))));
    assert_eq!(pair(Ok(set(&[0, 4, 9])), Ok(4)), Ok((4, set(&[0, 9]))));
    assert_eq!(pair(Ok(set(&[0, 1])), Ok(7)), Ok((7, set(&[0, 1]))));
    assert_eq!(pair(Ok(set(&[5])), Ok(1024)), Ok((1024, set(&[5]))));
    let ends = set(&[0, 1023]);
    assert_eq!(pair(Ok(ends), Ok(1024)), Ok((1024, ends)));
    assert_eq!(pair(Ok(ends), Ok(u32::MAX)), Ok((u32::MAX, ends)));
    let alone = cpus_of(Ok(set(&[6])), Ok(6)).unwrap_err();
    assert_eq!(
        alone,
        "recovery-cpus: the thread may use the owner's CPU 6 alone"
    );
    let unread = cpus_of(Err(failed()), Ok(6)).unwrap_err();
    assert!(
        unread.starts_with("recovery-cpus: the read of the thread's permitted CPUs: "),
        "{unread}"
    );
    let unread = cpus_of(Ok(set(&[0, 1])), Err(failed())).unwrap_err();
    assert!(
        unread.starts_with("recovery-cpus: the read of the thread's CPU: "),
        "{unread}"
    );
    let source = include_str!("owner.rs");
    let from = source.find("pub(crate) fn cpus() -> Result<Cpus, String> {\n");
    let body = &source[from.unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let code = (body.lines().skip(1)).filter(|line| !line.trim_start().starts_with("//"));
    let read = [
        "    let set = CpuSet::current();",
        "    let policy = set.as_ref().map(CpuSet::seat_current);",
        "    if let Ok(Err(error)) = policy {",
        "        let kind = error.kind();",
        "        return Err(format!(\"recovery-cpus: the thread's seat: {kind:?}\"));",
        "    }",
        "    let cpu = unsafe { libc::sched_getcpu() };",
        "    let cpu = u32::try_from(cpu).map_err(|_| std::io::Error::last_os_error());",
        "    let pair = cpus_of(set, cpu)?;",
        "    Ok(pair.on(super::binding::node_of(pair.owner)))",
    ];
    assert_eq!(code.collect::<Vec<_>>(), read);
}

#[test]
fn the_usage_text_states_the_cpu_policy_with_the_refusal_s_word_and_the_record_s_key() {
    let alone = cpus_of(Ok(CpuSet::from_cpus(&[6]).unwrap()), Ok(6)).unwrap_err();
    let word = alone.split(':').next().unwrap();
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let unbound = Err("bind: Posture".to_owned());
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let own = Provenance {
        cpus: cpus_of(Ok(CpuSet::from_cpus(&[4, 9]).unwrap()), Ok(9)).unwrap(),
        ..provenance()
    };
    let end = ended((&inputs, "made"), unbound, released(), judge, own);
    let pair = serde_json::json!({"owner": 9, "recovery": 1, "node": null, "arena_node": 0, "storage_node": 0});
    let record = end.record.as_object().unwrap();
    let keys: Vec<&String> = (record.iter())
        .filter(|(_, value)| **value == pair)
        .map(|(key, _)| key)
        .collect();
    assert_eq!(keys, ["cpus"]);
    let sentence = format!(
        "\nThe recovery helpers and the warm load's scoped workers are placed on the CPUs the invoking thread may use, less
the CPU it runs on at the input check, which the driver's environment pins the owner to; a scoped worker's
placement is best effort. A thread that may use that CPU alone is refused with {word} at the input check,
ahead of the state directory's creation, and RECORD states that CPU and the count of the others under {}.\n",
        keys[0]
    );
    assert_eq!(USAGE.matches(&sentence).count(), 1, "{sentence}");
    let lcores = spdk_sys::RTE_MAX_LCORE;
    let beyond = cpus_of(Ok(CpuSet::from_cpus(&[0]).unwrap()), Ok(lcores)).unwrap();
    let past = startable(&beyond).unwrap_err();
    assert_eq!(past.split(':').next(), Some(word));
    let bound = format!(
        "\nThe driver's environment starts on a CPU below {lcores}, its lcore bound: a thread that runs on CPU {lcores} or above at the input
check is refused there with {word}, ahead of the state directory's creation.\n"
    );
    assert_eq!(USAGE.matches(&bound).count(), 1, "{bound}");
}

/// The fixture tape's header holds the digest of the fixture workload file, its kind and one of its seeds, and the file's plan is the one the warm five-phase test runs.
#[test]
fn the_single_extent_fixture_gives_its_tape_and_its_plan() {
    let bytes = WARM_WORKLOAD;
    let workload = Workload::parse(bytes).unwrap();
    let tape = Tape::parse(WARM_TAPE).unwrap();
    assert_eq!(
        tape.header().workload_sha256,
        super::tools::sha256_of(bytes)
    );
    assert_eq!(
        (tape.header().kind.as_str(), tape.header().seed),
        ("made-warm", 34)
    );
    assert!(workload.seeds.contains(&34));
    let plan = workload.plan("made-run-1", 67108864, u64::MAX);
    let sized = workload.sized(&plan, &tape).unwrap();
    assert_eq!((plan.shape.keys, sized.shape.keys), (8, 10));
    assert_eq!(sized, sized_as(planned(200_000)));
}

#[test]
fn membered_writes_the_member_behind_a_comma_where_the_object_holds_a_member_and_alone_where_it_holds_none()
 {
    assert_eq!(
        membered("MEASURE {}", 16),
        r#"MEASURE {"members": {"warm_install_run": 16}}"#
    );
    assert_eq!(
        membered(r#"MEASURE {"target": "made.steady-p99", "value": 2}"#, 16),
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "members": {"warm_install_run": 16}}"#
    );
}

/// A record that syncs is the state directory's `cell-record` line and leaves the end as it was; a record that fails to sync ends with exit 1, no `MEASURE` line and a record that says so.
#[test]
fn an_unsynced_record_ends_with_exit_1_and_no_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let line = "MEASURE {}".to_owned();
    let judge = || Ok::<_, Unjudged>(vec![line.clone()]);
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((end.exit, end.measures.len()), (0, 1));
    let kept = sealed(&inputs, end.clone(), true);
    assert_eq!(kept, end);
    let synced = state::read(scratch.path(), "cell-record").unwrap().unwrap();
    assert_eq!(synced, format!("{}\n", end.record));

    state::remove(scratch.path(), "cell-record").unwrap();
    // A directory at the record's name is no entry of the seal's look: the refused seal leaves it where it
    // stands and takes nothing aside.
    let named = scratch.path().join("cell-record");
    std::fs::create_dir(&named).unwrap();
    let identity = |path: &std::path::Path| {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.is_dir(), meta.dev(), meta.ino())
    };
    let stood = identity(&named);
    let unsynced = sealed(&inputs, end, true);
    assert_eq!((unsynced.exit, unsynced.measures.len()), (1, 0));
    assert_eq!(
        (&unsynced.record["exit"], &unsynced.record["measures"]),
        (&1.into(), &0.into())
    );
    assert!(unsynced.record["unsynced"].is_string());
    assert_eq!(
        identity(&named),
        stood,
        "the directory stands at the record's name"
    );
    assert!(
        stood.0
            && !scratch
                .path()
                .join(state::aside_name("cell-record"))
                .exists()
    );
}

#[test]
fn a_load_reading_is_three_decimal_figures_or_none() {
    assert_eq!(
        load_figures("0.10 12.50 3.07 2/345 6789\n").as_deref(),
        Some("0.10 12.50 3.07")
    );
    for text in [
        "",
        "0.10 0.20",
        "0.10 0.20 high 1/2 3\n",
        "0.10 0.20 .30 1/2 3\n",
        "0.10 0.20 0. 1/2 3\n",
        "0.10 0.20 1 1/2 3\n",
        "0.10 -0.20 0.30 1/2 3\n",
        "0.10\t0.20 0.30 1/2 3\n",
        "0.10 0.20 0.30\n",
    ] {
        assert_eq!(load_figures(text), None, "{text:?}");
    }
}

#[test]
fn the_end_prints_the_relayed_lines_in_order_then_the_record_and_the_record_alone_unsynced() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let lines = [
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#,
        r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#,
    ];
    let judge = || Ok::<_, Unjudged>(lines.map(str::to_owned).to_vec());
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end.clone(), true, &mut printed), 0);
    let [first, second] = [
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": {"warm_install_run": 1048576}}"#,
        r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1, "members": {"warm_install_run": 1048576}}"#,
    ];
    let expected = format!("\n{first}\n\n{second}\n\nRECORD {}\n", end.record);
    assert_eq!(String::from_utf8(printed).unwrap(), expected);

    state::remove(scratch.path(), "cell-record").unwrap();
    std::fs::create_dir(scratch.path().join("cell-record")).unwrap();
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut printed), 1);
    let printed = String::from_utf8(printed).unwrap();
    let record = printed.strip_prefix("\nRECORD ").unwrap();
    assert!(!record.contains("MEASURE") && record.ends_with('\n'));
    let record: serde_json::Value = serde_json::from_str(record).unwrap();
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&1.into(), &0.into())
    );
}

#[test]
fn the_judge_starts_behind_published_samples_and_counts_only_inside_the_limit() {
    let lines = || Ok(vec!["MEASURE".to_owned()]);
    let unstarted = || -> Result<Vec<String>, String> { panic!("the judge started") };
    let unkept = Err("the samples file was not published: its sealed copy: OutOfMemory".to_owned());
    let unpublished = guarded(unkept, unstarted, &mut || Some(0), 10);
    let cut = |why: &str, late| {
        let why = why.to_owned();
        Err(Unjudged { why, late })
    };
    assert_eq!(
        unpublished,
        cut(
            "the samples file was not published: its sealed copy: OutOfMemory",
            false
        )
    );
    let reads = std::cell::Cell::new(0);
    let mut counted = || {
        reads.set(reads.get() + 1);
        Some(9)
    };
    let inside = guarded(Ok(()), lines, &mut counted, 10);
    assert_eq!((inside, reads.get()), (Ok(vec!["MEASURE".to_owned()]), 1));
    let late = cut("the judge ended past the limit", true);
    assert_eq!(guarded(Ok(()), lines, &mut || Some(10), 10), late);
    assert_eq!(guarded(Ok(()), lines, &mut || None, 10), late);
    let failed = || Err("measure-judge exited 1".to_owned());
    let inside = guarded(Ok(()), failed, &mut counted, 10);
    let exited = "measure-judge exited 1";
    assert_eq!((inside, reads.get()), (cut(exited, false), 2));
    assert_eq!(
        guarded(Ok(()), failed, &mut || Some(10), 10),
        cut(exited, true)
    );
    assert_eq!(guarded(Ok(()), failed, &mut || None, 10), cut(exited, true));

    let now = std::cell::Cell::new(9);
    let mut shared = || Some(now.get());
    let slow = || {
        now.set(10);
        Ok(vec!["MEASURE".to_owned()])
    };
    assert_eq!(guarded(Ok(()), slow, &mut shared, 10), late);
    now.set(9);
    let slow_to_fail = || {
        now.set(10);
        Err("measure-judge exited 1".to_owned())
    };
    let failed_late = guarded(Ok(()), slow_to_fail, &mut shared, 10);
    assert_eq!(failed_late, cut(exited, true));
    now.set(8);
    let timely = || {
        now.set(9);
        Ok(vec!["MEASURE".to_owned()])
    };
    let inside = guarded(Ok(()), timely, &mut shared, 10);
    assert_eq!(inside, Ok(vec!["MEASURE".to_owned()]));
}

#[test]
fn the_record_and_the_usage_text_state_the_io_bounds_of_an_attach() {
    let storage = plan().shape.storage(false).unwrap();
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let io = io_shape(
        &storage,
        &arena,
        TABLE_DEPTH,
        super::device::limits().unwrap().commands(),
    );
    let expected = serde_json::json!({
        "table_depth": 8,
        "queue_depth_requested": 10,
        "read_ops": 2,
        "read_commands": 4,
        "read_ahead": 0,
        "metadata_commands": 1,
        "reservation_commands": 2,
        "buffer_bytes": 16384,
    });
    assert_eq!(io, expected);
    let stated = [
        format!("a command table of {}", io["table_depth"]),
        format!("queue depth of {}", io["queue_depth_requested"]),
        format!("{} read commands", io["read_commands"]),
        format!("{} metadata command,", io["metadata_commands"]),
        format!("{} reservation commands", io["reservation_commands"]),
        format!("a read-ahead\nof {}", io["read_ahead"]),
        format!("buffers of {} bytes", io["buffer_bytes"]),
    ];
    for phrase in &stated {
        assert!(USAGE.contains(phrase.as_str()), "{phrase}");
    }
    let tried = "RECORD states under io the bounds the run's last volume attach was tried with, also\nwhere that attach was refused, and null where the run tried no volume attach;";
    assert!(USAGE.contains(tried));
    let device = include_str!("device.rs");
    assert_eq!(device.matches("self.io").count(), 3);
    let from = device.find("    fn try_attach_under<'s>(").unwrap();
    let body = &device[from..];
    let body = &body[..body.find("\n    }\n").unwrap()];
    let at = |body: &str, line: &str| {
        assert_eq!(body.matches(line).count(), 1, "{line}");
        body.find(line).unwrap()
    };
    let assigned = "\n        let disk = self.start_under(&authority, ArenaRegistration::register, attach)?;\n        let Planner {\n            table_depth,\n            tick,\n            budget,\n        } = self.planner();\n        let reserved = disk\n            .reservation_limits()\n            .map_or(0, |limits| limits.commands());\n        let io = polled(io_shape(storage, self.arena, table_depth, reserved), tick);\n        let granted = granted(disk.attach_facts());\n        let part = granted.map(|(_, queue)| queue.part);\n        let (mut io, short) = queued(io, granted);\n        io[\"part_bytes\"] = serde_json::json!(part);\n        self.io = Some(io);\n        if short {\n            let _ = self.stop_driver(disk);\n            return Err(Refused::new(QUEUE_SHORT));\n        }\n        let mut budget = EngineBudget::new(budget);\n        match Volume::attach(\n";
    at(body, assigned);
    assert_eq!(body.matches("self.io").count(), 1);
    let from = device
        .find("    fn over<C: FnMut() -> Option<u64>>(")
        .unwrap();
    let stretch = &device[from..];
    let stretch = &stretch[..stretch.find("\n    }\n").unwrap()];
    let merge = "\n        let ended = run.stretch(&mut rig, stretch);\n        self.unstopped = !rig.idle();\n        let Spdk {\n            authorities,\n            io,\n            started,\n            ..\n        } = rig;\n        self.io = io.or(self.io.take());\n";
    at(stretch, merge);
    assert!(stretch.ends_with("\n        ended"));
    assert_eq!(stretch.matches("ended").count(), 2);
    let behind = &stretch[stretch.find("run.stretch(").unwrap()..];
    assert!(
        !behind.contains('?') && !behind.contains("return"),
        "{behind}"
    );
    let measure = include_str!("measure.rs");
    let body_of = |signature: &str| {
        let body = &measure[at(measure, signature)..];
        &body[..body.find("\n}\n").unwrap()]
    };
    let driven = body_of("\nfn driven<T>(");
    let handed = "\n    let ran = run(&mut bench);\n    reported(&mut bench.started);\n    *io = bench.io.take();\n    let idle = !bench.unstopped;\n    drop(bench);\n    drop(unwound);\n    drop(guard);\n    if !idle {\n";
    at(driven, handed);
    let kept = "\n        std::mem::forget((env, arena));\n        let unproven = \"a driver's stop is unproven\".to_owned();\n        return Ok((ran, Stopped::Unproven(unproven)));\n    }\n    let last = last(&ran);\n";
    at(driven, kept);
    let tenures = body_of("\npub(crate) fn tenures_by<T>(");
    let custody = "\n    let ended = custody_ended(of.state, of.boot, early, ended);\n    if let Ok((_, Stopped::Unproven(_))) = &ended {\n        *custody = Some(lock);\n    }\n    ended";
    at(tenures, custody);
    let words = driven.split(|letter: char| !(letter.is_alphanumeric() || letter == '_'));
    assert_eq!(words.filter(|word| *word == "io").count(), 4);
    let recorded = "\n    let ended = cell_ended(\n        (&inputs, &workload.kind),\n        ran.as_ref().map_err(Clone::clone),\n        released,\n        judge,\n        provenance,\n        Attached {\n";
    at(body_of("\nunsafe fn measured("), recorded);
    let carried = [
        "\n        driven(of, io, bound, run, last)\n",
        "tenures(&of, &mut provenance.io, &mut custody, run, last)",
        "provenance.io",
    ];
    for line in carried {
        at(measure, line);
    }

    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let attached = Provenance {
        io: Some(io.clone()),
        ..provenance()
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, attached);
    assert_eq!(end.record["io"], io);
    let named = &end.record["io"];
    assert_eq!(named["read_commands"], storage.read_commands);
    assert_eq!(named["read_ahead"], storage.read_ahead);
    assert_eq!(
        named["buffer_bytes"],
        crate::storage::volume_fixture::BUFFER
    );
    assert_eq!(
        (&end.record["authority"], &end.record["coverage"]),
        (&"fixture".into(), &"harness".into())
    );
    let unbound = Err("bind: Posture".to_owned());
    let end = ended((&inputs, "made"), unbound, released(), judge, provenance());
    assert_eq!(end.record.get("io"), Some(&serde_json::Value::Null));
}

/// On a `limit` cut inside a stretch, `ended` preserves `Provenance::io` in the record, skips the judge, and returns exit code 1.
#[test]
fn a_run_cut_inside_a_stretch_keeps_its_io_in_the_record() {
    let storage = plan().shape.storage(false).unwrap();
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let limits = super::device::limits().unwrap().commands();
    let io = io_shape(&storage, &arena, TABLE_DEPTH, limits);
    let scratch = Scratch::new();
    let short = Plan {
        limit_us: super::phases_tests::FIRST_US + 1_000_000,
        ..plan()
    };
    let (ran, _) = ran(&short, &scratch);
    assert_eq!(ran.cut.as_ref().map(|cut| cut.what.as_str()), Some("limit"));
    assert_eq!(ran.opens.len(), 1);
    let state = Scratch::new();
    let inputs = inputs(state.path());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let attached = Provenance {
        io: Some(io.clone()),
        ..provenance()
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), unstarted, attached);
    assert_eq!((end.exit, &end.record["cut"]), (1, &"limit".into()));
    assert_eq!(end.record["io"], io);
}

#[test]
fn the_record_line_stays_within_4096_bytes_whatever_a_step_reports() {
    let storage = plan().shape.storage(false).unwrap();
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let long = "\u{e9}".repeat(40_000);
    let noted = Provenance {
        io: Some(io_shape(&storage, &arena, TABLE_DEPTH, 2)),
        limit_reached: true,
        unstopped: true,
        teardown: Some(long.clone()),
        ..provenance()
    };
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let refused = Err(long.clone());
    let end = ended(
        (&inputs, "made"),
        Err(long.clone()),
        refused,
        unstarted,
        noted,
    );
    let line = format!("RECORD {}", end.record);
    assert!(line.len() <= 4096, "{}", line.len());
    for key in ["cut", "teardown", "release"] {
        let text = end.record[key].as_str().unwrap();
        assert!(
            long.starts_with(text) && (255..=256).contains(&text.len()),
            "{key}"
        );
    }
    let judged = Provenance {
        io: Some(io_shape(&storage, &arena, TABLE_DEPTH, 2)),
        ..provenance()
    };
    let judge = || Err(unjudged(long.clone()));
    let end = ended((&inputs, "made"), Ok(&ran), Ok(long.clone()), judge, judged);
    let line = format!("RECORD {}", end.record);
    assert!(line.len() <= 4096, "{}", line.len());
    for key in ["kernel_read", "judge"] {
        let text = end.record[key].as_str().unwrap();
        assert!(
            long.starts_with(text) && (255..=256).contains(&text.len()),
            "{key}"
        );
    }
    assert_eq!(end.record["opens"].as_array().unwrap().len(), 3);
}

#[test]
fn the_record_line_stays_within_4096_bytes_where_every_note_is_escaped() {
    let storage = plan().shape.storage(false).unwrap();
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    for (one, width) in [("\u{1}", 6), ("\"", 2), ("\\", 2), ("\n", 2), ("\u{e9}", 2)] {
        let long = one.repeat(40_000);
        let noted = Provenance {
            io: Some(io_shape(&storage, &arena, TABLE_DEPTH, 2)),
            limit_reached: true,
            unstopped: true,
            teardown: Some(long.clone()),
            ..provenance()
        };
        let refused = Err(long.clone());
        let end = ended(
            (&inputs, "made"),
            Err(long.clone()),
            refused,
            unstarted,
            noted,
        );
        for key in ["cut", "teardown", "release"] {
            let text = end.record[key].as_str().unwrap();
            assert_eq!(text, one.repeat(256 / width), "{key} {one:?}");
        }
        let failing = |_: &[u8]| (None, Err(std::io::Error::other("the directory's sync")));
        let amended = sealed_by(end, None, failing, |_| false, |_| {});
        assert!(amended.record["unsynced"].is_string());
        let line = format!("RECORD {}", amended.record);
        assert!(line.len() <= 4096, "{one:?} {}", line.len());
    }
    let mixed = format!("{}\u{1}", "a".repeat(251));
    let end = ended(
        (&inputs, "made"),
        Err(mixed.clone()),
        Err(mixed.clone()),
        unstarted,
        provenance(),
    );
    assert_eq!(end.record["cut"].as_str().unwrap(), "a".repeat(251));
    let shifted = format!("a{}", "\u{e9}".repeat(40_000));
    let end = ended(
        (&inputs, "made"),
        Err(shifted.clone()),
        Err(shifted.clone()),
        unstarted,
        provenance(),
    );
    let text = end.record["cut"].as_str().unwrap();
    assert!(shifted.starts_with(text) && text.len() == 255);
}

#[test]
fn a_whole_run_behind_an_unproven_stop_starts_no_judge() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let unproven = Provenance {
        unstopped: true,
        teardown: None,
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        Ok("ok".to_owned()),
        unstarted,
        unproven,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert!(end.record["verdict"].is_null());
}

fn rows_of(ran: &Ran, phase: &str) -> Vec<serde_json::Value> {
    let text = ran.samples.text();
    let begun = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
    let from = text.find(&begun).expect("the phase's first line");
    (text[from..].lines().skip(1))
        .take_while(|line| line.starts_with('['))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_refused_fill_of_load_ends_with_exit_1_and_a_record_that_names_the_fill() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let mut refusing = plan();
    refusing.shape.keys = 3;
    let cut = ran(&refusing, &scratch).0;
    let rows = rows_of(&cut, "load");
    let last = rows.last().unwrap();
    assert_eq!((&last[3], &last[6]), (&"fill".into(), &"refused".into()));
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let named = format!("load: fill of key {} refused", last[4]);
    assert_eq!(end.record["cut"], named);
    assert!(named.len() <= 256);
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&1.into(), &0.into())
    );
}

#[test]
fn a_refill_whose_fills_fail_ends_with_exit_0_and_the_judge_s_other_lines() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = super::phases_tests::refill_gone(&scratch).1.ran;
    assert!(ran.cut.is_none() && ran.samples.whole());
    let rows = rows_of(&ran, "refill");
    let mut keys: Vec<u64> = rows.iter().map(|row| row[4].as_u64().unwrap()).collect();
    keys.sort_unstable();
    assert_eq!(keys, (0..8).collect::<Vec<u64>>());
    assert!(rows.iter().all(|row| row[3] == "fill"));
    assert!(rows.iter().any(|row| row[6] == "error"));
    let acked = rows.iter().filter(|row| row[6] == "acked").count();
    assert!(
        acked < 8,
        "the acknowledged fills are short of the population"
    );

    let samples = scratch.path().join("samples");
    std::fs::write(&samples, ran.samples.text()).unwrap();
    let lines = [
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#,
        r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#,
    ];
    stand_in(
        &inputs,
        &format!("echo '{}'; echo '{}'", lines[0], lines[1]),
    );
    let judge = || {
        judged(
            (&inputs, &sh()),
            "made",
            &samples,
            (&mut clock_us, deadline(&inputs)),
        )
        .map_err(unjudged)
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!(
        (end.exit, end.measures.as_slice()),
        (0, [
            r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": {"warm_install_run": 1048576}}"#,
            r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1, "members": {"warm_install_run": 1048576}}"#,
        ]
        .map(str::to_owned)
        .as_slice())
    );
    assert!(end.record["cut"].is_null() && end.record["judge"].is_null());
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&0.into(), &2.into())
    );
    assert_eq!(end.record["opens"].as_array().unwrap().len(), 3);
}

/// Each `MEASURE` line ends with `members.warm_install_run`, which matches `RECORD`'s `warm.install_run`, at the
/// measure executable's tick and at the test build's.
#[test]
fn each_measure_line_carries_the_install_tick_that_the_record_states() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let line = r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#;
    let lead =
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": "#;
    for (install_run, member) in [
        (16, r#"{"warm_install_run": 16}}"#),
        (1 << 20, r#"{"warm_install_run": 1048576}}"#),
    ] {
        let judge = || Ok::<_, Unjudged>(vec![line.to_owned()]);
        let run = Provenance {
            install_run,
            ..provenance()
        };
        let end = ended((&inputs, "made"), Ok(&ran), released(), judge, run);
        let printed = format!("{lead}{member}");
        assert_eq!(end.measures, std::slice::from_ref(&printed));
        assert_eq!(
            end.record["warm"],
            serde_json::json!({"install_run": install_run})
        );
        let mut out = Vec::new();
        assert_eq!(finished(&inputs, end, true, &mut out), 0);
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with(&format!("\n{printed}\n\nRECORD ")), "{out}");
        state::remove(scratch.path(), "cell-record").unwrap();
    }
}

/// The usage text states `RECORD`'s `warm.install_run`, the line's member and the measure executable's build, each
/// sentence once on whole lines; the test reads the names and numbers from `warm.rs`, `RECORD` and a `MEASURE` line.
#[test]
fn the_usage_states_the_install_tick_of_the_record_the_lines_and_the_measure_executable() {
    let warm = include_str!("../../../../volume/warm.rs");
    let after = |from: &str, to: &str| -> String {
        let at = warm.find(from).unwrap_or_else(|| panic!("{from}")) + from.len();
        warm[at..][..warm[at..].find(to).unwrap()].to_owned()
    };
    let variable = after("option_env!(\"", "\")");
    let value = after("match value.as_bytes() {\n        b\"", "\" =>");
    let tick = after("\n    None => ", ",\n");
    let publish = after("#[cfg(test)]\nconst PUBLISH_RUN: usize = ", ";\n");
    let bits = after("#[cfg(test)]\nconst RUN_BITS: u32 = ", ";\n");
    let shipped = "#[cfg(not(test))]\npub(super) const INSTALL_RUN: usize = 1 << 20;\n";
    assert!(warm.contains(shipped) && SHIPPED_INSTALL_RUN == 1 << 20);
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let end = ended(
        (&inputs, "made"),
        Ok(&whole(&scratch)),
        released(),
        judge,
        provenance(),
    );
    let keys = |value: &serde_json::Value| -> Vec<String> {
        value.as_object().unwrap().keys().cloned().collect()
    };
    let [key] = keys(&end.record["warm"]).try_into().unwrap();
    let line = membered(
        r#"MEASURE {"target": "made.x", "value": 1, "low": 1, "high": 1}"#,
        0,
    );
    let line: serde_json::Value =
        serde_json::from_str(line.strip_prefix("MEASURE ").unwrap()).unwrap();
    let [member] = keys(&line["members"]).try_into().unwrap();
    let sentences = [
        format!(
            "RECORD's warm.{key} is the warm load's install tick the executable was built with: the entries a \
             lane installs, and the pairs a destination publishes, in one tick."
        ),
        format!(
            "A measured run of the start form starts the cell recipe's measure executable, built with \
             {variable}={value}, whose RECORD reads {SHIPPED_INSTALL_RUN} there; the publication's run of {publish} \
             and the group bits of {bits} stay the test build's, so that result is no timing of a shipped build."
        ),
        format!(
            "A measured run of a later build starts the recipe's copy of the binary as <binary> measure: the binary \
             is built outside tests with the shipped tick, publication run and group bits, and its RECORD reads \
             {SHIPPED_INSTALL_RUN} there."
        ),
        format!(
            "Each MEASURE line carries the same number as members.{member}, its last member: {SHIPPED_INSTALL_RUN} \
             from the measure executable or the binary and {tick} from any other test executable."
        ),
    ];
    let lines: Vec<&str> = USAGE.lines().collect();
    for sentence in sentences {
        let whole_lines = (0..lines.len())
            .flat_map(|from| (from + 1..=lines.len()).map(move |to| (from, to)))
            .filter(|&(from, to)| lines[from..to].join(" ") == sentence)
            .count();
        assert_eq!(whole_lines, 1, "{sentence}");
        assert_eq!(
            USAGE.replace('\n', " ").matches(&sentence).count(),
            1,
            "{sentence}"
        );
    }
}

#[test]
fn the_generator_s_share_is_the_stated_quotient_of_its_other_five_members() {
    use super::measure::{PATTERN_BYTES, generated, generator};
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let (ran, _) = ran(&plan, &Scratch::new());
    let (mut within, mut hit_bytes, mut begin_us, mut end_us) = (false, 0, 0, 0);
    let mut compared_bytes = 0;
    for line in ran.samples.text().lines() {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        match (&value["phase"], &value[3], &value[6]) {
            (phase, _, _) if phase == "saturation" => match value["begin_us"].as_u64() {
                Some(at) => (within, begin_us) = (true, at),
                None => (within, end_us) = (false, value["end_us"].as_u64().unwrap()),
            },
            (_, op, outcome) if within && op == "get" && outcome == "hit" => {
                hit_bytes += value[5].as_u64().unwrap();
                let loaded = tape.load()[value[4].as_u64().unwrap() as usize];
                let class = plan.shape.classes[loaded.request.class];
                compared_bytes += (class.metadata + class.body) as u64;
            }
            _ => {}
        }
    }
    let saturation = super::samples::Spanned {
        phase: "saturation",
        begin_us,
        end_us,
        hit_bytes,
        compared_bytes: Some(compared_bytes),
    };
    assert!(saturation.hit_bytes > 0 && compared_bytes > hit_bytes);
    assert_eq!(ran.samples.spanned("saturation"), Some(&saturation));
    let mut readings = [Some(0), Some(100), Some(400)].into_iter();
    let mut clock = || readings.next().flatten();
    let figures = generator(&ran.samples, 16_384, 6, (&mut clock, u64::MAX));
    let span_us = saturation.end_us - saturation.begin_us;
    let share = u128::from(compared_bytes) * 300 * 1_000_000 / (67_108_864 * u128::from(span_us));
    let stated = serde_json::json!({
        "pattern_bytes": 67_108_864,
        "pattern_us": 300,
        "hit_bytes": saturation.hit_bytes,
        "compared_bytes": compared_bytes,
        "span_us": span_us,
        "share_ppm": share as u64,
    });
    assert_eq!((&figures, PATTERN_BYTES), (&stated, 67_108_864));
    let pieces = |buffer_bytes: u32, other: Option<usize>| {
        let mut readings = [Some(0), Some(100), Some(400)].into_iter();
        let mut clock = || readings.next().flatten();
        let mut lengths = Vec::new();
        let figures = generated(
            &ran.samples,
            buffer_bytes,
            6,
            (&mut clock, u64::MAX),
            |pattern, piece| {
                lengths.push(piece.len());
                pattern.matches(piece) && Some(lengths.len()) != other
            },
        );
        (figures, lengths)
    };
    let (uneven, lengths) = pieces(48_000, None);
    assert_eq!((PATTERN_BYTES % 48_000, &uneven), (4_864, &stated));
    let (last, whole) = lengths.split_last().unwrap();
    assert_eq!((whole.len(), *last), (PATTERN_BYTES / 48_000, 4_864));
    assert!(whole.iter().all(|length| *length == 48_000));
    let (even, lengths) = pieces(16_384, None);
    assert_eq!((&even, lengths.len()), (&stated, PATTERN_BYTES / 16_384));
    assert!(lengths.iter().all(|length| *length == 16_384));
    for other in [1, 2_048, 4_096] {
        let (figures, lengths) = pieces(16_384, Some(other));
        assert_eq!((figures.is_null(), lengths.len()), (true, 4_096), "{other}");
    }

    let failed = generator(&ran.samples, 16_384, 6, (&mut || None, u64::MAX));
    assert!(failed.is_null());
    let unclosed = generator(&Samples::bounded(0), 16_384, 6, (&mut || Some(1), u64::MAX));
    assert!(unclosed.is_null());
    let header = tape.header().clone();
    let spanned = |span_us: u64, hits: &[u64], metadata: u64, readings: [Option<u64>; 2]| {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "made-run-1").unwrap();
        samples.begin("saturation", 10, None).unwrap();
        for (key, &bytes) in (0..).zip(hits) {
            let row = super::timed::Sample {
                intended_us: 10,
                start_us: 10,
                end_us: 10,
                op: super::ops::Op::Get,
                key,
                bytes,
                outcome: super::ops::Outcome::Hit,
            };
            samples.take(row).unwrap();
        }
        let size = |key: u64| hits.get(key as usize).map(|body| body + metadata);
        samples.end_compared(10 + span_us, &size).unwrap();
        let mut readings = [Some(0)].into_iter().chain(readings);
        generator(
            &samples,
            16_384,
            6,
            (&mut || readings.next().flatten(), u64::MAX),
        )
    };
    let wide = [Some(0), Some(u64::MAX - 1)];
    assert!(spanned(0, &[1], 0, wide).is_null());
    assert!(spanned(1, &[u64::MAX - 1], 0, wide).is_null());
    assert_eq!(spanned(1, &[1], 0, wide)["hit_bytes"], 1);
    for unordered in [[Some(500), Some(400)], [Some(500), Some(500)]] {
        assert!(spanned(1, &[1], 0, unordered).is_null(), "{unordered:?}");
    }
    for unread in [[Some(500), None], [None, Some(500)]] {
        assert!(spanned(1, &[1], 0, unread).is_null(), "{unread:?}");
    }
    assert_eq!(spanned(1, &[0], 0, [Some(500), Some(501)])["share_ppm"], 0);
    let exact = spanned(1 << 48, &[1 << 63], 0, [Some(0), Some(1 << 48)]);
    assert_eq!(exact["share_ppm"], 137_438_953_472_000_000_u64);
    assert!(spanned(1, &[u64::MAX, 1], 0, [Some(0), Some(1)]).is_null());
    let full = [Some(0), Some(1)];
    assert!(spanned(1, &[u64::MAX], 0, full).is_null());
    assert_eq!(
        spanned(1, &[u64::MAX - 1], 0, full)["hit_bytes"],
        u64::MAX - 1
    );
    let members = |figures: serde_json::Value| {
        let member = |name: &str| figures[name].as_u64().unwrap();
        (
            member("hit_bytes"),
            member("compared_bytes"),
            member("share_ppm"),
        )
    };
    let timed = [Some(0), Some(1 << 26)];
    let bare = members(spanned(1, &[4096, 4096], 0, timed));
    assert_eq!(bare, (8192, 8192, 8_192_000_000));
    let headed = members(spanned(1, &[4096, 4096], 64, timed));
    assert_eq!(headed, (8192, 8320, 8_320_000_000));
}

#[test]
fn a_span_counts_the_gets_that_hit_alone_and_states_no_compared_bytes_where_a_hit_s_size_is_unknown()
 {
    use super::measure::generator;
    use super::ops::{Op, Outcome};
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let rows = [
        (Op::Get, Outcome::Hit, 4096),
        (Op::Get, Outcome::Miss, 8192),
        (Op::Get, Outcome::Refused, 8192),
        (Op::Get, Outcome::Error, 8192),
        (Op::Get, Outcome::Mismatched, 8192),
        (Op::Fill, Outcome::Acked, 8192),
        (Op::Get, Outcome::Hit, 4096),
    ];
    let spanned = |unsized_key: Option<u64>| {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "made-run-1").unwrap();
        samples.begin("saturation", 10, None).unwrap();
        for (key, (op, outcome, bytes)) in (0..).zip(rows) {
            let row = super::timed::Sample {
                intended_us: 10,
                start_us: 10,
                end_us: 10,
                op,
                key,
                bytes,
                outcome,
            };
            samples.take(row).unwrap();
        }
        let size = |key: u64| (Some(key) != unsized_key).then_some(4160);
        samples.end_compared(11, &size).unwrap();
        let span = *samples.spanned("saturation").unwrap();
        let mut readings = [Some(0), Some(0), Some(1 << 26)].into_iter();
        let mut clock = || readings.next().flatten();
        let figures = generator(&samples, 16_384, 6, (&mut clock, u64::MAX));
        ((span.hit_bytes, span.compared_bytes), figures)
    };
    let (sums, figures) = spanned(None);
    assert_eq!(sums, (8192, Some(8320)));
    assert_eq!(
        (&figures["hit_bytes"], &figures["compared_bytes"]),
        (&8192.into(), &8320.into())
    );
    for missed in 1..6 {
        let (sums, figures) = spanned(Some(missed));
        assert_eq!(sums, (8192, Some(8320)), "{missed}");
        assert!(!figures.is_null(), "{missed}");
    }
    for hit in [0, 6] {
        let (sums, figures) = spanned(Some(hit));
        assert_eq!(sums, (8192, None), "{hit}");
        assert!(figures.is_null(), "{hit}");
    }
}

#[test]
fn the_generator_makes_its_pattern_s_bytes_ahead_of_its_first_reading_and_none_between_its_two() {
    use super::measure::{PATTERN_BYTES, generator};
    let (ran, _) = ran(&plan(), &Scratch::new());
    let before = crate::instrument::allocated_bytes();
    let (mut made, mut reads) = ([0usize; 3], 0usize);
    let mut clock = || {
        made[reads.min(2)] = crate::instrument::allocated_bytes().wrapping_sub(before);
        reads += 1;
        Some(100 * reads as u64)
    };
    let figures = generator(&ran.samples, 16_384, 6, (&mut clock, u64::MAX));
    assert_eq!((reads, &figures["pattern_us"]), (3, &100.into()));
    assert!(made[0] < PATTERN_BYTES, "{made:?}");
    assert!(made[1] >= PATTERN_BYTES, "{made:?}");
    assert_eq!(made[2], made[1], "{made:?}");
}

#[test]
fn the_generator_makes_no_pattern_byte_where_less_than_its_reserve_of_the_limit_is_left() {
    use super::measure::{GENERATOR_RESERVE, PATTERN_BYTES, generator};
    let (ran, _) = ran(&plan(), &Scratch::new());
    let reserve_us = 2_000_000;
    assert_eq!(GENERATOR_RESERVE, std::time::Duration::from_secs(2));
    let limit_us = 10 * reserve_us;
    let run = |admission: Option<u64>| {
        let before = crate::instrument::allocated_bytes();
        let mut reads = 0u64;
        let mut clock = || {
            reads += 1;
            match reads {
                1 => admission,
                timed => Some(100 * timed),
            }
        };
        let figures = generator(&ran.samples, 16_384, 6, (&mut clock, limit_us));
        let made = crate::instrument::allocated_bytes().wrapping_sub(before);
        (figures.is_null(), reads, made >= PATTERN_BYTES)
    };
    let short = [
        Some(limit_us - reserve_us + 1),
        Some(limit_us - 1),
        Some(limit_us),
        Some(u64::MAX),
        None,
    ];
    for admission in short {
        assert_eq!(run(admission), (true, 1, false), "{admission:?}");
    }
    for admission in [Some(limit_us - reserve_us), Some(0)] {
        assert_eq!(run(admission), (false, 3, true), "{admission:?}");
    }
}

#[test]
fn the_generator_states_no_figure_where_a_reading_of_its_compare_is_at_or_past_the_limit() {
    use super::measure::generator;
    let (ran, _) = ran(&plan(), &Scratch::new());
    let limit_us = 20_000_000;
    let run = |compare: [u64; 2]| {
        let mut readings = [0].into_iter().chain(compare);
        let mut reads = 0;
        let mut clock = || {
            reads += 1;
            readings.next()
        };
        let figures = generator(&ran.samples, 16_384, 6, (&mut clock, limit_us));
        (figures["pattern_us"].as_u64(), reads)
    };
    assert_eq!(run([limit_us - 200, limit_us - 100]), (Some(100), 3));
    let reads = std::cell::Cell::new(0u64);
    let mut clock = || {
        reads.set(reads.get() + 1);
        Some(100 * reads.get())
    };
    let mut at_pieces = Vec::new();
    let figures = super::measure::generated(
        &ran.samples,
        16_384,
        6,
        (&mut clock, limit_us),
        |pattern, piece| {
            at_pieces.push(reads.get());
            pattern.matches(piece)
        },
    );
    assert_eq!(
        (figures["pattern_us"].as_u64(), reads.get()),
        (Some(100), 3)
    );
    assert_eq!(at_pieces, vec![2; 4_096]);
    assert_eq!(run([limit_us - 200, limit_us]), (None, 3));
    assert_eq!(run([limit_us - 200, limit_us + 100]), (None, 3));
    assert_eq!(run([limit_us, limit_us + 100]), (None, 2));
    assert_eq!(run([limit_us + 100, limit_us + 200]), (None, 2));
}

fn thread_cpu() -> std::time::Duration {
    let mut spent = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: `spent` is writable for one `timespec` record.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, spent.as_mut_ptr()) };
    assert_eq!(read, 0);
    // SAFETY: a zero result means the kernel filled the whole record.
    let spent = unsafe { spent.assume_init() };
    std::time::Duration::new(spent.tv_sec as u64, spent.tv_nsec as u32)
}

/// The case checks the order in the source of `generated`, since `std::hint::black_box` provides only a best-effort optimization barrier.
#[test]
fn the_generator_sets_its_pattern_up_ahead_of_the_span_it_times() {
    let measure = include_str!("measure.rs");
    let from = measure.find("\npub(crate) fn generated(").unwrap();
    let body = &measure[from..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let at = |line: &str| {
        assert_eq!(body.matches(line).count(), 1, "{line}");
        body.find(line).unwrap()
    };
    let pattern = at("    let mut pattern = std::hint::black_box(Pattern::new(seed, 0, 1));\n");
    let first = at("    let Some(first) = clock().filter(|&at| at < limit_us) else {\n");
    let last = at("    let last = clock().filter(|&at| at < limit_us);\n");
    assert!(pattern < first && first < last, "{pattern} {first} {last}");
    let ahead = "between two readings of the clock; the compare's pattern is set up ahead of the first of them.";
    assert_eq!(super::inputs_tests::usage_words().matches(ahead).count(), 1);
}

#[test]
fn the_generator_spends_the_processor_time_of_its_pattern_s_compare_between_its_two_readings() {
    use super::measure::{generated, generator};
    use super::ops::Pattern;
    let (ran, _) = ran(&plan(), &Scratch::new());
    let spent = |run: &dyn Fn(super::tools::Clock<'_>) -> serde_json::Value| {
        let mut marks = Vec::new();
        let mut clock = || {
            marks.push(thread_cpu());
            Some(100 * marks.len() as u64)
        };
        let figures = run((&mut clock, u64::MAX));
        assert_eq!((marks.len(), &figures["pattern_us"]), (3, &100.into()));
        marks[2] - marks[1]
    };
    let itself = spent(&|clock| generator(&ran.samples, 16_384, 6, clock));
    let compared = spent(&|clock| generated(&ran.samples, 16_384, 6, clock, Pattern::matches));
    let skipped = spent(&|clock| generated(&ran.samples, 16_384, 6, clock, |_, _| true));
    assert!(skipped * 4 < compared, "{skipped:?} {compared:?}");
    assert!(compared <= itself * 4, "{compared:?} {itself:?}");
}

/// The store of staged rows takes the rows of a phase inside the room that the runner gave ahead of it and grows for none of them. The row past the room grows the store inside the phase's span, and the phase stands with the count of its growths in what the record reads, also behind the shed that frees a whole run's rows and text: the record states it under `samples_grown`, and states no such member for a run whose phases stayed inside their rooms. A phase that no room was given counts none, since its store grows as it did before a runner gave rooms.
#[test]
fn a_row_past_the_room_given_ahead_of_a_phase_grows_the_store_and_the_record_names_the_phase() {
    use super::ops::{Op, Outcome};
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let row = |key: u64| super::timed::Sample {
        intended_us: 10,
        start_us: 10,
        end_us: 10,
        op: Op::Get,
        key,
        bytes: 4096,
        outcome: Outcome::Hit,
    };
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.roomed(3);
    samples.begin("steady", 10, None).unwrap();
    let room = samples.staged_bytes();
    assert_eq!(room, 3 * std::mem::size_of::<super::timed::Sample>());
    for key in 0..3 {
        samples.take(row(key)).unwrap();
    }
    assert_eq!(
        (samples.staged_bytes(), samples.grown()),
        (room, Vec::new())
    );
    samples.take(row(3)).unwrap();
    assert!(samples.staged_bytes() > room);
    assert_eq!(samples.grown(), [("steady", 1)], "the open phase's growth");
    samples.end(11).unwrap();
    samples.begin("saturation", 12, None).unwrap();
    for key in 0..64 {
        samples.take(row(key)).unwrap();
    }
    samples.end(13).unwrap();
    assert_eq!(
        samples.grown(),
        [("steady", 1)],
        "a phase with no room given counts none"
    );
    samples.roomed(64);
    samples.begin("restart", 14, None).unwrap();
    for key in 0..64 {
        samples.take(row(key)).unwrap();
    }
    samples.end(15).unwrap();
    assert_eq!(
        samples.grown(),
        [("steady", 1)],
        "the restart stayed inside its room"
    );

    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let run = (&inputs, "made");
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let stated = |ran: &Ran| {
        let attached = Attached::scripted();
        let ended = cell_ended(run, Ok(ran), released(), judge, provenance(), attached);
        ended.record.get("samples_grown").cloned()
    };
    let whole = whole(&scratch);
    assert_eq!(
        stated(&whole),
        None,
        "each phase of the run stayed inside its room"
    );
    let plan = plan();
    let load = Tape::parse(TAPE).unwrap().load().len();
    let rooms = whole.samples.rooms();
    let named: Vec<&str> = rooms.iter().map(|(phase, _)| *phase).collect();
    assert_eq!(
        named,
        super::phases::PHASES,
        "the runner gives each phase its room"
    );
    for &(phase, room) in rooms {
        let most = super::phases::rows_most(phase, &plan, load);
        assert!(
            most > 0 && room as u64 >= most,
            "{phase}: room for {room} of {most} rows"
        );
    }
    let most = |phase: &str| super::phases::rows_most(phase, &plan, load);
    let spans = [plan.rate * plan.steady_s, plan.rate * plan.restart_span_s];
    assert_eq!([most("load"), most("refill")], [load as u64; 2]);
    assert_eq!(
        [most("steady"), most("restart")],
        spans.map(|rows| 2 * rows)
    );
    assert_eq!(most("saturation"), plan.saturation_s * 524_288);
    assert_eq!(most("fills-load"), 0, "a phase of fills writes no row");
    let grew = super::measure::shed(Ran { samples, ..whole });
    assert_eq!(grew.samples.staged_bytes(), 0);
    assert_eq!(stated(&grew), Some(serde_json::json!({"steady": 1})));
}

#[test]
fn a_span_states_the_compared_bytes_of_every_hit_of_its_phase_across_the_flushes_of_its_rows() {
    use super::ops::{Op, Outcome};
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let row = |key: u64, outcome: Outcome| super::timed::Sample {
        intended_us: 10,
        start_us: 10,
        end_us: 10,
        op: Op::Get,
        key,
        bytes: 4096,
        outcome,
    };
    let size = |key: u64| (key < 8).then_some(100 << key);
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin("saturation", 10, None).unwrap();
    samples.take(row(0, Outcome::Hit)).unwrap();
    samples.take(row(9, Outcome::Miss)).unwrap();
    samples.rows().unwrap();
    samples.take(row(1, Outcome::Hit)).unwrap();
    samples.rows().unwrap();
    samples.rows().unwrap();
    samples.take(row(2, Outcome::Hit)).unwrap();
    samples.end_compared(11, &size).unwrap();
    let span = *samples.spanned("saturation").unwrap();
    assert_eq!((span.hit_bytes, span.compared_bytes), (12_288, Some(700)));
    let text = samples.text().to_owned();
    assert_eq!(text.matches("\"hit\"").count(), 3);

    samples.begin("restart", 12, None).unwrap();
    samples.take(row(3, Outcome::Hit)).unwrap();
    samples.rows().unwrap();
    samples.end(13).unwrap();
    assert_eq!(samples.spanned("restart").unwrap().compared_bytes, None);
    samples.begin("refill", 14, None).unwrap();
    samples.end_compared(15, &size).unwrap();
    assert_eq!(samples.spanned("refill").unwrap().compared_bytes, Some(0));

    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin("saturation", 10, None).unwrap();
    samples.take(row(8, Outcome::Hit)).unwrap();
    samples.rows().unwrap();
    samples.take(row(0, Outcome::Hit)).unwrap();
    samples.end_compared(11, &size).unwrap();
    let span = *samples.spanned("saturation").unwrap();
    assert_eq!((span.hit_bytes, span.compared_bytes), (8_192, None));

    let twice = |flushed: &[u64], staged: &[u64], size: &dyn Fn(u64) -> Option<u64>| {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "made-run-1").unwrap();
        samples.begin("saturation", 10, None).unwrap();
        for &key in flushed {
            samples.take(row(key, Outcome::Hit)).unwrap();
        }
        samples.rows().unwrap();
        for &key in staged {
            samples.take(row(key, Outcome::Hit)).unwrap();
        }
        samples.end_compared(11, size).unwrap();
        samples.spanned("saturation").unwrap().compared_bytes
    };
    assert_eq!(twice(&[1, 1], &[1], &size), Some(600));
    assert_eq!(twice(&[1], &[2, 1], &size), Some(800));
    let large = |key: u64| Some(u64::MAX - key);
    assert_eq!(twice(&[0], &[], &large), Some(u64::MAX));
    assert_eq!(twice(&[1], &[1], &large), None);
    assert_eq!(twice(&[1, 1], &[], &large), None);
    assert_eq!(twice(&[], &[1, 1], &large), None);
}

#[test]
fn a_flush_inside_a_phase_reserves_a_key_for_each_staged_hit_and_none_for_other_rows() {
    use super::ops::{Op, Outcome};
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let row = |key: u64, outcome: Outcome| super::timed::Sample {
        intended_us: 10,
        start_us: 10,
        end_us: 10,
        op: Op::Get,
        key,
        bytes: 4096,
        outcome,
    };
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin("saturation", 10, None).unwrap();
    for key in 0..64 {
        samples.take(row(key, Outcome::Miss)).unwrap();
    }
    samples.rows().unwrap();
    assert_eq!(samples.kept_keys_capacity(), 0);
    assert_eq!(samples.text().matches("\"miss\"").count(), 64);
    for key in 0..64 {
        let outcome = if key == 7 {
            Outcome::Hit
        } else {
            Outcome::Error
        };
        samples.take(row(key, outcome)).unwrap();
    }
    samples.rows().unwrap();
    assert!((1..64).contains(&samples.kept_keys_capacity()));
    samples.end_compared(11, &|key| Some(key)).unwrap();
    assert_eq!(
        samples.spanned("saturation").unwrap().compared_bytes,
        Some(7)
    );
}

#[test]
fn a_close_refused_for_its_line_s_length_keeps_the_phase_s_hits_for_the_close_that_follows() {
    use super::ops::{Op, Outcome};
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let row = |key: u64| super::timed::Sample {
        intended_us: 10,
        start_us: 10,
        end_us: 10,
        op: Op::Get,
        key,
        bytes: 4096,
        outcome: Outcome::Hit,
    };
    let phase: &'static str = Box::leak("p".repeat(4_071).into_boxed_str());
    let size = |key: u64| Some(100 << key);
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin(phase, 1, None).unwrap();
    samples.take(row(0)).unwrap();
    samples.take(row(1)).unwrap();
    let closing = format!("{{\"phase\":\"{phase}\",\"end_us\":{}}}", u64::MAX);
    assert_eq!(closing.len(), 4_113);
    let refused = samples.end_compared(u64::MAX, &size);
    assert_eq!(
        refused.map_err(|cut| cut.what),
        Err("samples: a line above 4096 bytes".to_owned())
    );
    assert!(!samples.whole() && samples.spanned(phase).is_none());
    let keys = |text: &str| -> Vec<u64> {
        let rows = text.lines().filter(|line| line.starts_with('['));
        rows.map(|row| serde_json::from_str::<serde_json::Value>(row).unwrap()[4].as_u64())
            .map(Option::unwrap)
            .collect()
    };
    assert_eq!(keys(samples.text()), [0, 1]);
    let ahead = samples.text().len() as u64;
    samples.take(row(2)).unwrap();
    samples.end_compared(2, &size).unwrap();
    let span = *samples.spanned(phase).unwrap();
    assert_eq!((span.hit_bytes, span.compared_bytes), (12_288, Some(700)));
    assert_eq!(keys(samples.text()), [0, 1, 2]);

    let limit = ahead + 4_096;
    let mut samples = Samples::bounded(limit);
    samples.header(&header, "made-run-1").unwrap();
    samples.begin(phase, 1, None).unwrap();
    samples.take(row(0)).unwrap();
    samples.take(row(1)).unwrap();
    let refused = samples.end_compared(u64::MAX, &size);
    assert_eq!(
        refused.map_err(|cut| cut.what),
        Err(format!("samples: the file would pass {limit} bytes"))
    );
    assert_eq!((keys(samples.text()), samples.whole()), (vec![0, 1], false));
}

super::binding::refusal_cases! {
    #[test]
    fn a_flush_whose_key_reservation_is_refused_writes_its_rows_once_and_its_phase_closes_with_no_compared_sum()
     {
        use super::ops::{Op, Outcome};
        use super::samples::{row_bytes, unwritten};
        let header = Tape::parse(TAPE).unwrap().header().clone();
        let row = |key: u64, outcome: Outcome| super::timed::Sample {
            intended_us: 10,
            start_us: 10,
            end_us: 10,
            op: Op::Get,
            key,
            bytes: 4096,
            outcome,
        };
        let size = |key: u64| Some(100 << key);
        let staged = [
            row(0, Outcome::Hit),
            row(9, Outcome::Miss),
            row(1, Outcome::Hit),
        ];
        let flushed = |refuse: bool, cut: Option<Cut>| {
            let mut samples = Samples::bounded(FILE_LIMIT);
            samples.header(&header, "made-run-1").unwrap();
            samples.begin("saturation", 10, None).unwrap();
            for misses in [64, 1] {
                for key in 16..16 + misses {
                    samples.take(row(key, Outcome::Miss)).unwrap();
                }
                samples.rows().unwrap();
            }
            for sample in staged {
                samples.take(sample).unwrap();
            }
            let owed = staged.iter().map(row_bytes).sum::<u64>() as usize;
            let room = samples.text_capacity() - samples.text().len();
            assert!(owed <= room, "{owed} {room}");
            assert_eq!(samples.kept_keys_capacity(), 0);
            let fired = crate::instrument::refusals();
            if refuse {
                crate::instrument::refuse_next();
            }
            let flush = match cut {
                Some(cut) => Err(unwritten(cut, samples.rows())),
                None => samples.rows(),
            };
            let fired = crate::instrument::refusals() - fired;
            (samples, flush, fired)
        };
        let sums = |samples: &Samples, phase: &str| {
            let span = samples.spanned(phase).unwrap();
            (span.hit_bytes, span.compared_bytes)
        };

        let (mut refused, flush, fired) = flushed(true, None);
        assert_eq!((flush, fired), (Ok(()), 1));
        let (mut control, flush, fired) = flushed(false, None);
        assert_eq!((flush, fired), (Ok(()), 0));
        let written = refused.text().to_owned();
        assert_eq!(written, control.text());
        let rows = written.lines().filter(|line| line.starts_with('['));
        assert_eq!((rows.count(), written.matches("\"hit\"").count()), (68, 2));
        assert_eq!(refused.kept_keys_capacity(), 0);
        assert!(control.kept_keys_capacity() >= 2);

        for samples in [&mut refused, &mut control] {
            samples.take(row(2, Outcome::Hit)).unwrap();
            samples.rows().unwrap();
            samples.end_compared(11, &size).unwrap();
        }
        assert_eq!(sums(&refused, "saturation"), (12_288, None));
        assert_eq!(sums(&control, "saturation"), (12_288, Some(700)));
        assert_eq!(refused.text(), control.text());

        refused.begin("restart", 12, None).unwrap();
        refused.take(row(3, Outcome::Hit)).unwrap();
        refused.rows().unwrap();
        refused.take(row(4, Outcome::Hit)).unwrap();
        refused.end_compared(13, &size).unwrap();
        assert_eq!(sums(&refused, "restart"), (8_192, Some(2_400)));

        let (cut_run, kept, fired) = flushed(true, Some(Cut::new("limit")));
        assert_eq!((kept, fired), (Err(Cut::new("limit")), 1));
        assert_eq!((cut_run.text(), cut_run.whole()), (written.as_str(), false));
    }
}

#[test]
fn the_share_is_the_floor_of_the_stated_quotient_and_none_at_a_span_of_zero_or_past_u64() {
    use super::measure::share_ppm;
    assert_eq!(share_ppm(200, 200, 1), Some(596));
    assert_eq!(share_ppm(400, 200, 1), Some(1192));
    assert_eq!(share_ppm(400, 200, 2), Some(596));
    assert_eq!(share_ppm(0, 200, 1), Some(0));
    assert_eq!(share_ppm(7 << 23, 1, 1_000_000), Some(0));
    assert_eq!(share_ppm(8 << 23, 1, 1_000_000), Some(1));
    assert_eq!(share_ppm(400, 200, 0), None);
    assert_eq!(share_ppm(u64::MAX, u64::MAX, 1), None);
    let largest = share_ppm(1 << 63, 1 << 48, 1 << 48);
    assert_eq!(largest, Some(137_438_953_472_000_000));
}

const NODE_PAGES: &str = "/sys/devices/system/node/node0/hugepages/hugepages-2048kB/free_hugepages";

fn free_pages<'r>(
    (host, node): (Option<u64>, Option<u64>),
    read: &'r std::cell::RefCell<Vec<String>>,
) -> impl Fn(&Path) -> Option<u64> + 'r {
    use super::measure::FREE_PAGES;
    move |path: &Path| {
        let path = path.to_str().unwrap();
        read.borrow_mut().push(path.to_owned());
        match path {
            FREE_PAGES => host,
            NODE_PAGES => node,
            other => panic!("{other} was read"),
        }
    }
}

#[test]
fn a_hugepage_share_refuses_an_arena_above_it_and_fewer_free_pages_read_through_its_seam() {
    use super::measure::{FREE_PAGES, hugepaged};
    let shape = plan().shape;
    let arena = shape.cell_pools().unwrap().backing_len().div_ceil(2 << 20) as u64;
    assert!(arena >= 1);
    let unread = |_: &Path| -> Option<u64> { panic!("a free count was read") };
    assert_eq!(hugepaged(None, shape.cell_pools(), unread), Ok(None));
    let above = format!(
        "hugepages: the arena takes {arena} pages of 2 MiB, above the share of {}",
        arena - 1
    );
    assert_eq!(
        hugepaged(Some(arena - 1), shape.cell_pools(), unread),
        Err(above)
    );
    let read = std::cell::RefCell::new(Vec::new());
    let fewer = format!(
        "hugepages: {} free pages of 2 MiB, fewer than the share of {arena}",
        arena - 1
    );
    let counts = free_pages((Some(arena - 1), Some(arena)), &read);
    assert_eq!(
        hugepaged(Some(arena), shape.cell_pools(), counts),
        Err(fewer)
    );
    let lost = "hugepages: the count of free pages of 2 MiB is unread".to_owned();
    let counts = free_pages((None, Some(arena)), &read);
    assert_eq!(
        hugepaged(Some(arena), shape.cell_pools(), counts),
        Err(lost)
    );
    assert_eq!(read.take(), [FREE_PAGES, FREE_PAGES]);
    let counts = free_pages((Some(arena + 1), Some(arena)), &read);
    let figures = serde_json::json!({"share": arena + 1, "arena": arena, "free": arena + 1});
    assert_eq!(
        hugepaged(Some(arena + 1), shape.cell_pools(), counts),
        Ok(Some(figures))
    );
    assert_eq!(read.take(), [FREE_PAGES, NODE_PAGES]);
    let counts = free_pages((Some(arena + 3), Some(arena + 3)), &read);
    let roomy = hugepaged(Some(arena + 1), shape.cell_pools(), counts);
    let figures = serde_json::json!({"share": arena + 1, "arena": arena, "free": arena + 3});
    assert_eq!(roomy, Ok(Some(figures)));

    let source = include_str!("measure.rs");
    let body = &source[source.find("\npub(crate) fn checked_over(").unwrap()..];
    let shared = body
        .find("hugepaged(inputs.hugepages, arena.pools(&plan.shape), free_pages)?;")
        .unwrap();
    let read = body.find("let cpus = cpus()?;").unwrap();
    assert!(read < shared && shared < body.find("Ok(Checked {").unwrap());
}

#[test]
fn a_hugepage_share_refuses_an_arena_above_the_free_pages_of_the_node_it_binds_to() {
    use super::measure::{FREE_PAGES, hugepaged};
    let shape = Shape {
        concurrency: 64,
        ..plan().shape
    };
    let pools = shape.cell_pools().unwrap();
    assert_eq!(pools.nodes().nodes().collect::<Vec<_>>(), [0]);
    let arena = pools.backing_len().div_ceil(2 << 20) as u64;
    assert!(arena >= 2, "{arena}");
    let (share, host) = (arena + 1, arena + 9);
    let read = std::cell::RefCell::new(Vec::new());
    let fewer = format!(
        "hugepages: {} free pages of 2 MiB on the arena's nodes (0), fewer than the {arena} the arena takes",
        arena - 1
    );
    let counts = free_pages((Some(host), Some(arena - 1)), &read);
    assert_eq!(
        hugepaged(Some(share), shape.cell_pools(), counts),
        Err(fewer)
    );
    let lost = "hugepages: the count of free pages of 2 MiB on node 0 is unread".to_owned();
    let counts = free_pages((Some(host), None), &read);
    assert_eq!(
        hugepaged(Some(share), shape.cell_pools(), counts),
        Err(lost)
    );
    assert_eq!(
        read.take(),
        [FREE_PAGES, NODE_PAGES, FREE_PAGES, NODE_PAGES]
    );
    let counts = free_pages((Some(host), Some(arena)), &read);
    let figures = serde_json::json!({"share": share, "arena": arena, "free": host});
    assert_eq!(
        hugepaged(Some(share), shape.cell_pools(), counts),
        Ok(Some(figures))
    );
}

/// Distinct arena sizes and a share below both make the refusal's page count identify the pools each check counted: `checked` counts `Shape::pools` and `cell_checked` counts `Shape::cell_pools`.
#[test]
fn each_input_check_holds_the_hugepage_share_to_the_pages_of_its_runner_s_arena() {
    use super::measure::checked;
    use super::shape::{Record, arena_pages};
    let scratch = Scratch::new();
    let whole = super::inputs_tests::admitted(&scratch);
    let record = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":262144,"table_depth":8,"metadata_commands":1}"#;
    let file = scratch.path().join("shape.json");
    std::fs::write(&file, record).unwrap();
    let shape = Shape {
        record: Some(Record::parse(record.as_bytes()).unwrap()),
        ..plan().shape
    };
    let stand = arena_pages(&shape.pools().unwrap());
    let cell = arena_pages(&shape.cell_pools().unwrap());
    assert!(1 < stand && stand < cell, "premise: {stand} and {cell}");
    let share = (stand - 1).to_string();
    let changes = [
        ("SHAPE", file.to_str().unwrap()),
        ("HUGEPAGES", share.as_str()),
    ];
    let changed = given(&whole, &changes);
    let var = |name: &str| changed.get(name).cloned().map(Into::into);
    let above = |arena: u64| {
        Some(format!(
            "hugepages: the arena takes {arena} pages of 2 MiB, above the share of {share}"
        ))
    };
    assert_eq!(on_low_cpus(|| checked(&var).err()), above(stand));
    assert_eq!(on_low_cpus(|| cell_checked(&var).err()), above(cell));
}

#[test]
fn the_io2_kind_s_two_drivers_call_the_input_check_that_counts_the_stand_s_arena() {
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let kind =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/device/spdk/hardware_tests/io2");
    let drivers = ["measure.rs", "characterize.rs"];
    let read = drivers.map(|file| std::fs::read_to_string(kind.join(file)).ok());
    let found = read.iter().flatten().count();
    assert_eq!(found, if head_form { drivers.len() } else { 0 });
    for (file, source) in drivers.iter().zip(read.iter().flatten()) {
        let opened = "\nuse super::super::cell::measure::{";
        let (_, imported) = source.split_once(opened).expect(file);
        let (imported, _) = imported.split_once("\n};").expect(file);
        let names: Vec<&str> = imported.split(',').map(str::trim).collect();
        assert!(names.contains(&"checked"), "{file}: {names:?}");
        assert_eq!(source.matches(" checked(var)").count(), 1, "{file}");
        assert!(!source.contains("cell_checked"), "{file}");
        assert!(!source.contains("cell_form::checked"), "{file}");
    }
}

#[test]
fn the_cell_s_record_prints_the_peak_of_warm_reads_beside_its_warm_open_alone() {
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let workload = Workload::parse(WARM_WORKLOAD).unwrap();
    let tape = Tape::parse(WARM_TAPE).unwrap();
    let plan = workload.plan("made-run-1", 67108864, u64::MAX);
    let sized = workload.sized(&plan, &tape).unwrap();
    let scratch = Scratch::new();
    let arena = sized.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, sized.shape.bytes);
    let mut now = 1_000_000u64;
    let ran = five_phases(&mut rig, scratch.path(), &sized, &tape, || {
        now += 250;
        Some(now)
    });
    let opened: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(opened, [Opened::Cold, Opened::Warm, Opened::Cold]);
    let warm = head_form.then_some(1);
    assert_eq!(ran.peaks, [None, warm, None]);
    let inputs = inputs(scratch.path());
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let peak = |row: &serde_json::Value| row.get("warm_reads_peak").cloned();
    let attached = Attached::scripted();
    let run = (&inputs, "made");
    let cell = cell_ended(run, Ok(&ran), released(), judge, provenance(), attached);
    let rows = cell.record["opens"].as_array().unwrap();
    let peaks: Vec<_> = rows.iter().map(peak).collect();
    let null = serde_json::Value::Null;
    assert_eq!(
        peaks,
        [Some(null.clone()), warm.map(Into::into), Some(null)]
    );
    let shared = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    let rows = shared.record["opens"].as_array().unwrap();
    assert_eq!(rows.len(), ran.opens.len());
    for (row, open) in rows.iter().zip(&ran.opens) {
        assert_eq!((row, peak(row)), (&open.json(), None));
    }
}

const NONE_DRAINED: &str = r#""gets_reported_from_draining":{"load":{"hit":0,"other":0},"refill":{"hit":0,"other":0},"restart":{"hit":0,"other":0},"saturation":{"hit":0,"other":0},"steady":{"hit":0,"other":0}},"#;
const WHOLE_WRITTEN: &str = r#""payload_writes":{"load":{"commands":536,"members":536},"refill":{"commands":536,"members":536},"restart":{"commands":402,"members":402},"saturation":{"commands":0,"members":0},"steady":{"commands":134,"members":134}},"#;

#[test]
fn a_run_with_no_get_reported_from_the_draining_state_reads_zeros_in_every_phase_beside_its_other_members()
 {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let attached = Attached::scripted();
    let run = (&inputs, "made");
    let end = cell_ended(run, Ok(&ran), released(), judge, provenance(), attached);
    let (e, f, a, b, c) = (
        "e".repeat(64),
        "f".repeat(64),
        "a".repeat(64),
        "b".repeat(64),
        "c".repeat(64),
    );
    let rustc = serde_json::Value::from(env!("KESTRIKE_RUSTC_VERSION"));
    let (installed, committed) = super::binding::patch_sets();
    let installed = serde_json::json!(installed);
    let workload = digest();
    let generator = stated_generator();
    let ahead = format!(
        r#"{{"authority":"fixture","bodies":{{"word":"whole"}},"class":"baseline","clock":"scripted","clock_cause":null,"commit":"0123456789abcdef0123456789abcdef01234567","commit_patches":"{committed}","compare":"whole","concurrency":2,"coverage":"harness","cpus":{{"arena_node":0,"node":null,"owner":5,"recovery":3,"storage_node":0}},"cut":null,"cycle":0,"executable_sha256":"{e}","exit":0,"fills_in_flight":2,"form":1,"generator":{generator},"#
    );
    let opens = r#"[{"authority":"fixture","coverage":"harness","fallback":null,"format_version":32772,"generation":3,"open":"cold","owner_file":false,"reason_code":"Open","session":12884901894,"warm_reads_peak":null},{"authority":"fixture","coverage":"harness","fallback":"harness","format_version":32772,"generation":3,"open":"cold","owner_file":true,"reason_code":"Unloadable","session":12884901898,"warm_reads_peak":null},{"authority":"fixture","coverage":"harness","fallback":null,"format_version":32772,"generation":3,"open":"cold","owner_file":false,"reason_code":"Open","session":12884901900,"warm_reads_peak":null}]"#;
    let behind = format!(
        r#""hugepages":null,"install_patches":{installed},"io":null,"journal":"closed","judge":null,"kernel_read":"ok","kind":"made","limit":null,"load_end":"0.40 0.50 0.60","load_source":"/proc/loadavg","load_start":"0.10 0.20 0.30","measures":0,"opens":{opens},{WHOLE_WRITTEN}"phases":["load","steady","saturation","restart","refill"],"pool_bytes":null,"release":null,"restart_wait_us":null,"run":"made-run-1","rustc":{rustc},"samples_sha256":"{a}","seed":6,"shape":null,"shape_product":null,"shape_run":null,"shape_selected":null,"targets_sha256":"{b}","teardown":null,"tools_sha256":"{f}","unstopped":null,"verdict":"none","warm":{{"install_run":1048576}},"wc_manifest_sha256":"{c}","workload_sha256":"{workload}"}}"#
    );
    let mut beside = end.record.clone();
    let seconds = (beside.as_object_mut().unwrap()).remove("drive_seconds");
    assert_eq!(beside.to_string(), format!("{ahead}{NONE_DRAINED}{behind}"));
    let seconds = seconds.expect("the record states drive_seconds");
    let phases: Vec<&str> = (seconds.as_object().unwrap().keys())
        .map(String::as_str)
        .collect();
    assert_eq!(
        phases,
        ["load", "refill", "restart", "saturation", "steady"]
    );
    let written = |phase: &str| -> u64 {
        let listed = seconds[phase].as_array().unwrap().iter();
        listed.map(|second| second[3].as_u64().unwrap()).sum()
    };
    assert!(written("load") > 0 && written("refill") > 0);
    let escaped = end.record.to_string().contains('\\');
    assert!(
        !escaped,
        "the performance contracts' reader takes no escape"
    );

    let unbound = Err("bind: Posture".to_owned());
    let end = ended((&inputs, "made"), unbound, released(), judge, provenance());
    let text = end.record.to_string();
    assert_eq!(text.matches(NONE_DRAINED).count(), 1, "{text}");
}

/// A sealed row requires the commit's native library, so `candidate` admission requires `install_patches` to match `commit_patches`. Other classes accept any patch-set pair, and each record states the pair it ran over.
#[test]
fn a_record_states_both_patch_sets_and_a_candidate_over_another_library_than_the_commit_s_is_refused()
 {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let whole = super::inputs_tests::admitted(&scratch);
    let state = scratch.path().join("state");
    let targets = scratch.path().join("targets.json");
    std::fs::write(&targets, b"{}").unwrap();
    let classed = |class: &str| {
        let mut given = whole.clone();
        given.insert("KESTRIKE_CELL_CLASS".to_owned(), class.to_owned());
        if class == "candidate" {
            let targets = targets.to_str().unwrap().to_owned();
            given.insert("KESTRIKE_CELL_TARGETS".to_owned(), targets);
        }
        given
    };
    let other = "0f".repeat(32);
    let refusal = |installed: &str| {
        format!(
            "KESTRIKE_CELL_CLASS: candidate asks for a sealed row, which a run takes over the commit's native library: the install states the patch set {installed} and the commit {PATCH_SET}"
        )
    };
    let (other, word) = (other.as_str(), "start-form");
    let rows = [
        ("equal digests", (Some(PATCH_SET), PATCH_SET), None),
        (
            "another digest",
            (Some(other), PATCH_SET),
            Some(refusal(other)),
        ),
        ("no digest", (None, PATCH_SET), Some(refusal("none"))),
        ("the start form's word", (Some(word), word), None),
    ];
    for (row, sets, refused) in rows {
        let admitted = refused.map_or(Ok(()), Err);
        let unbound = Err("bind: Posture".to_owned());
        let judge = || Ok::<_, Unjudged>(Vec::new());
        let run = (&inputs, "made");
        let end = ended_on(sets, run, unbound, released(), judge, provenance());
        let text = end.record.to_string();
        let installed = sets
            .0
            .map_or_else(|| "null".to_owned(), |set| format!("\"{set}\""));
        let members = [
            format!(r#","commit_patches":"{}","#, sets.1),
            format!(r#","install_patches":{installed},"#),
        ];
        for member in &members {
            let stated = text.matches(member.as_str()).count();
            assert_eq!(stated, 1, "{row}: {member} in {text}");
        }
        assert_eq!(text.matches("_patches\"").count(), 2, "{row}: {text}");
        for class in super::inputs::CLASSES {
            let given = classed(class);
            let var = |name: &str| given.get(name).cloned().map(Into::into);
            let read =
                on_low_cpus(|| checked_over(&var, Arena::Cell, sets, super::binding::granted))
                    .map(drop);
            let expected = match class {
                "candidate" => admitted.clone(),
                _ => Ok(()),
            };
            assert_eq!(read, expected, "{row}: {class}");
            assert_eq!(patched(class, sets), expected, "{row}: {class}");
            assert!(!state.exists(), "{row}: {class}");
        }
    }
    let built = super::binding::patch_sets();
    let given = classed("candidate");
    let var = |name: &str| given.get(name).cloned().map(Into::into);
    let own = on_low_cpus(|| super::measure::cell_checked(&var)).map(drop);
    assert_eq!(own, patched("candidate", built), "the cell's entry");
    let stand = on_low_cpus(|| super::measure::checked(&var)).map(drop);
    assert_eq!(stand, patched("candidate", built), "the stand's entry");
    let handed = |source: &'static str| -> Vec<&'static str> {
        let lines = source.lines().map(str::trim);
        lines.filter(|line| line.contains("patch_sets()")).collect()
    };
    assert_eq!(
        handed(include_str!("measure.rs")),
        [
            "checked_over(var, Arena::Cell, binding::patch_sets(), binding::granted)",
            "checked_over(var, Arena::Stand, binding::patch_sets(), binding::granted)",
        ]
    );
    let read = "let sets = super::binding::patch_sets();";
    assert_eq!(handed(include_str!("record.rs")), [read, read]);
}

#[test]
fn a_hit_reported_from_the_draining_state_ends_the_run_with_exit_1_its_phase_s_count_and_no_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = super::phases_tests::drained_in_saturation(&scratch, true)
        .1
        .ran;
    assert!(ran.samples.whole(), "every begun phase is closed");
    let sealing = OwnerLock::acquire(scratch.path()).unwrap();
    let stored = published(&sealing, ran.samples.text());
    assert!(stored.is_some());
    let held = std::fs::read_to_string(scratch.path().join("cell-samples")).unwrap();
    assert_eq!(held, ran.samples.text(), "the published samples");
    let ran = shed(ran);
    assert!(ran.samples.text().is_empty());
    let started = std::cell::Cell::new(false);
    let judge = || {
        started.set(true);
        Ok::<_, Unjudged>(vec!["MEASURE {}".to_owned()])
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((end.exit, end.measures.len(), started.get()), (1, 0, false));
    let record = &end.record;
    let cut = "saturation: 1 of its hits reported from the draining state";
    assert_eq!(record["cut"], cut);
    let counted = serde_json::json!({
        "load": {"hit": 0, "other": 0},
        "steady": {"hit": 0, "other": 0},
        "saturation": {"hit": 1, "other": 0},
        "restart": {"hit": 0, "other": 0},
        "refill": {"hit": 0, "other": 0},
    });
    assert_eq!(record["gets_reported_from_draining"], counted);
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&1.into(), &0.into())
    );
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut printed), 1);
    let printed = String::from_utf8(printed).unwrap();
    assert!(!printed.contains("MEASURE"));
    let last = printed.strip_prefix("\nRECORD ").unwrap();
    let saved = state::read(scratch.path(), "cell-record").unwrap().unwrap();
    assert_eq!(saved, last);
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["gets_reported_from_draining"], counted);
    assert_eq!((&saved["exit"], &saved["cut"]), (&1.into(), &cut.into()));
}

#[test]
fn a_whole_run_whose_counts_hold_a_hit_reported_from_the_draining_state_starts_no_judge() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let mut ran = whole(&scratch);
    assert!(ran.cut.is_none() && ran.samples.whole());
    let none = super::ops::Drained::default();
    let two = super::ops::Drained { hit: 2, other: 1 };
    let five = super::ops::Drained { hit: 5, other: 0 };
    ran.drained = vec![
        ("load", none),
        ("steady", two),
        ("saturation", five),
        ("restart", none),
        ("refill", none),
    ];
    let sealing = OwnerLock::acquire(scratch.path()).unwrap();
    let stored = published(&sealing, ran.samples.text());
    assert!(stored.is_some());
    let held = std::fs::read_to_string(scratch.path().join("cell-samples")).unwrap();
    assert_eq!(held, ran.samples.text(), "the published samples");
    let mut ran = shed(ran);
    assert!(ran.samples.text().is_empty());
    let names: Vec<&str> = ran.drained.iter().map(|&(phase, _)| phase).collect();
    assert_eq!(
        names,
        super::phases::PHASES,
        "the shed run's counts stand in the order the phases ran"
    );
    let started = std::cell::Cell::new(false);
    let judge = || {
        started.set(true);
        Ok::<_, Unjudged>(vec!["MEASURE {}".to_owned()])
    };
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((end.exit, end.measures.len(), started.get()), (1, 0, false));
    assert_eq!(
        end.record["cut"],
        "steady: 2 of its hits reported from the draining state"
    );
    let counted = serde_json::json!({
        "load": {"hit": 0, "other": 0},
        "steady": {"hit": 2, "other": 1},
        "saturation": {"hit": 5, "other": 0},
        "restart": {"hit": 0, "other": 0},
        "refill": {"hit": 0, "other": 0},
    });
    assert_eq!(end.record["gets_reported_from_draining"], counted);
    assert_eq!(
        (&end.record["exit"], &end.record["measures"]),
        (&1.into(), &0.into())
    );

    ran.cut = Some(Cut::new("limit"));
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, &end.record["cut"]), (1, &"limit".into()));
}

#[test]
fn a_get_in_error_reported_from_the_draining_state_is_counted_in_the_record_of_a_judged_run() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = super::phases_tests::drained_in_saturation(&scratch, false)
        .1
        .ran;
    let sealing = OwnerLock::acquire(scratch.path()).unwrap();
    let stored = published(&sealing, ran.samples.text());
    assert!(stored.is_some());
    let held = std::fs::read_to_string(scratch.path().join("cell-samples")).unwrap();
    assert_eq!(held, ran.samples.text(), "the published samples");
    let ran = shed(ran);
    assert!(ran.samples.text().is_empty());
    let line = r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#;
    let carried = r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": {"warm_install_run": 1048576}}"#;
    let judge = || Ok::<_, Unjudged>(vec![line.to_owned()]);
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!(
        (end.exit, end.measures.as_slice()),
        (0, &[carried.to_owned()][..])
    );
    let record = &end.record;
    let counted = serde_json::json!({
        "load": {"hit": 0, "other": 0},
        "steady": {"hit": 0, "other": 0},
        "saturation": {"hit": 0, "other": 1},
        "restart": {"hit": 0, "other": 0},
        "refill": {"hit": 0, "other": 0},
    });
    assert_eq!(record["gets_reported_from_draining"], counted);
    assert!(record["cut"].is_null());
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&0.into(), &1.into())
    );
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut printed), 0);
    let printed = String::from_utf8(printed).unwrap();
    let (relayed, last) = printed.split_once("\nRECORD ").unwrap();
    assert_eq!(relayed, format!("\n{carried}\n"));
    let saved = state::read(scratch.path(), "cell-record").unwrap().unwrap();
    assert_eq!(saved, last);
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["gets_reported_from_draining"], counted);
}

#[test]
fn the_record_line_stays_within_7904_bytes_with_every_count_and_both_patch_sets_at_their_largest() {
    let storage = plan().shape.storage(false).unwrap();
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let inputs = Inputs {
        volume_rates: Some((u64::MAX, u64::MAX)),
        ..inputs(scratch.path())
    };
    let mut ran = whole(&scratch);
    let most = super::ops::Drained {
        hit: u64::MAX,
        other: u64::MAX,
    };
    ran.drained = super::phases::PHASES.map(|phase| (phase, most)).to_vec();
    ran.concurrency = u32::MAX;
    ran.fills = u32::MAX;
    let long = "\u{e9}".repeat(40_000);
    ran.cut = Some(Cut::new(long.clone()));
    let shape = serde_json::json!({
        "sha256": "a".repeat(64),
        "read_ops": u32::MAX,
        "read_commands": u32::MAX,
        "read_ahead": u8::MAX,
        "buffer_bytes": u32::MAX,
        "table_depth": u16::MAX,
        "metadata_commands": u32::MAX,
    });
    let generator = r#"{"pattern_bytes":67108864,"pattern_us":18446744073709551615,"hit_bytes":18446744073709551615,"compared_bytes":18446744073709551615,"span_us":18446744073709551615,"share_ppm":18446744073709551615}"#;
    let hugepages = r#"{"share":18446744073709551615,"arena":18446744073709551615,"free":18446744073709551615}"#;
    let noted = Provenance {
        shape: Some(shape),
        io: Some(io_shape(&storage, &arena, TABLE_DEPTH, u32::MAX)),
        limit_reached: true,
        unstopped: true,
        teardown: Some(long.clone()),
        install_run: usize::MAX,
        generator: serde_json::from_str(generator).unwrap(),
        hugepages: Some(serde_json::from_str(hugepages).unwrap()),
        ..provenance()
    };
    let refused = Err(long.clone());
    let bounds = r#"{"queue_pairs":4294967295,"table_depth":4294967295,"read_ops":4294967295,"read_commands":4294967295,"read_ahead":255,"metadata_commands":4294967295,"write_commands":4294967295,"open_writes":4294967295,"write_join":4294967295,"buffer_bytes":4294967295,"read_buffers":4294967295,"write_buffers":4294967295,"maintenance_buffers":4294967295,"submit_burst":4294967295,"terminal_burst":4294967295,"validate_bytes":18446744073709551615,"events":18446744073709551615}"#;
    let bounds = || serde_json::from_str::<serde_json::Value>(bounds).unwrap();
    let sets = (Some(PATCH_SET), PATCH_SET);
    let run = (&inputs, "made");
    let note = super::clocked::Note {
        wait_us: Some(u64::MAX),
        label: Some("committed"),
    };
    let serving = serde_json::json!({
        "clock": "boottime",
        "period_us": u64::MAX,
        "deadline_us": u64::MAX,
        "reports": {"sent": u64::MAX, "ended": u64::MAX, "given_up": u64::MAX},
        "answer_us": {"p99": u64::MAX, "max": u64::MAX},
        "start_gap_us_max": u64::MAX,
    });
    let arrival = r#"{"arena_bytes":18446744073709551615,"arrival":"paced, a diagnostic","begins":"when the last fragment landed","buffer_bytes":18446744073709551615,"gap_ns":18446744073709551615,"pace_us":18446744073709551615,"turn_copy_bytes":18446744073709551615,"turn_fragments":4294967295,"word":"fragments"}"#;
    let waits = r#"{"load":{"ahead":18446744073709551615,"bodies":18446744073709551615,"checked":18446744073709551615,"checks_us":18446744073709551615,"checks_us_max":18446744073709551615,"mismatched":18446744073709551615},"refill":{"ahead":18446744073709551615,"bodies":18446744073709551615,"checked":18446744073709551615,"checks_us":18446744073709551615,"checks_us_max":18446744073709551615,"mismatched":18446744073709551615},"restart":{"ahead":18446744073709551615,"bodies":18446744073709551615,"checked":18446744073709551615,"checks_us":18446744073709551615,"checks_us_max":18446744073709551615,"mismatched":18446744073709551615},"saturation":{"ahead":18446744073709551615,"bodies":18446744073709551615,"checked":18446744073709551615,"checks_us":18446744073709551615,"checks_us_max":18446744073709551615,"mismatched":18446744073709551615},"steady":{"ahead":18446744073709551615,"bodies":18446744073709551615,"checked":18446744073709551615,"checks_us":18446744073709551615,"checks_us_max":18446744073709551615,"mismatched":18446744073709551615}}"#;
    let parsed = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let attached = Attached {
        clock: "segment-untrusted",
        clock_cause: Some(long.clone()),
        shape_selected: Some(false),
        compared: Some((bounds(), bounds())),
        notes: vec![note; 3],
        pool_bytes: Some(u64::MAX),
        serving: Some(serving),
        bodies: (
            super::arrival::Word::Fragments,
            Some((parsed(arrival), parsed(waits))),
        ),
        ..Attached::scripted()
    };
    let end = super::record::ended_attached(sets, run, &ran, refused, (noted, attached));
    let counted = &end.record["gets_reported_from_draining"];
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let pair = (&counted[phase]["hit"], &counted[phase]["other"]);
        assert_eq!(pair, (&u64::MAX.into(), &u64::MAX.into()), "{phase}");
    }
    let stated = (
        &end.record["install_patches"],
        &end.record["commit_patches"],
    );
    assert_eq!(stated, (&PATCH_SET.into(), &PATCH_SET.into()));
    let cut = end.record["cut"].as_str().unwrap();
    assert!(long.starts_with(cut) && (255..=256).contains(&cut.len()));
    assert!(end.record["shape"].is_object());
    assert_eq!(end.record["warm"]["install_run"], usize::MAX);
    let largest = |text: &str| text.matches(&u64::MAX.to_string()).count();
    let members = (&end.record["generator"], &end.record["hugepages"]);
    let held = (
        largest(&members.0.to_string()),
        largest(&members.1.to_string()),
    );
    assert_eq!(held, (5, 3), "{members:?}");
    assert_eq!(end.record["opens"].as_array().unwrap().len(), 3);
    let failing = |_: &[u8]| (None, Err(std::io::Error::other("the directory's sync")));
    let amended = sealed_by(end, None, failing, |_| false, |_| {});
    assert!(amended.record["unsynced"].is_string());
    let line = format!("RECORD {}", amended.record);
    let members = [
        (r#""clock":"segment-untrusted""#, 1),
        (r#""shape_selected":false"#, 1),
        (
            r#""shape_scope":"the attach alone: the command table and its shares, the read-ahead, the storage poll, the buffers and the open writes; the requests and the fills in flight, the index, the storage's marks and the end of a fill refused for want of a run are the cell's own""#,
            1,
        ),
        (r#""compare":"whole""#, 1),
        (r#""journal":"closed""#, 1),
        (
            r#""phases":["load","steady","saturation","restart","refill"]"#,
            1,
        ),
        (r#""clock_wait_us":18446744073709551615"#, 3),
        (r#""pool_bytes":18446744073709551615"#, 1),
        (r#""concurrency":4294967295"#, 1),
        (r#""fills_in_flight":4294967295"#, 1),
        (r#""label":"committed""#, 3),
        (
            r#""serving":{"answer_us":{"max":18446744073709551615,"p99":18446744073709551615},"clock":"boottime","deadline_us":18446744073709551615,"period_us":18446744073709551615,"reports":{"ended":18446744073709551615,"given_up":18446744073709551615,"sent":18446744073709551615},"start_gap_us_max":18446744073709551615}"#,
            1,
        ),
        (
            r#""volume_rates":{"bytes_per_s":18446744073709551615,"operations":18446744073709551615}"#,
            1,
        ),
        (r#""arena_node":0"#, 1),
        (r#""node":null"#, 1),
        (r#""storage_node":0"#, 1),
    ];
    let caused = format!("\"clock_cause\":{}", amended.record["clock_cause"]);
    assert_eq!(amended.record["clock_cause"], amended.record["cut"]);
    let objects = format!("\"shape_product\":{0},\"shape_run\":{0}", bounds());
    assert_eq!(line.matches(&objects).count(), 1, "{objects}");
    let bodies = format!("\"bodies\":{arrival},");
    let fragments = format!("\"fragments\":{waits},");
    for member in [&bodies, &fragments] {
        assert_eq!(line.matches(member.as_str()).count(), 1, "{member}");
    }
    let added: usize = (members.iter())
        .map(|(member, times)| times * (member.len() + 1))
        .sum::<usize>()
        + caused.len()
        + objects.len()
        + 2
        + bodies.len()
        + fragments.len();
    assert!((3678..=3680).contains(&added), "{added}");
    assert_eq!(line.matches(&caused).count(), 1, "{caused}");
    for (member, times) in members {
        assert_eq!(line.matches(member).count(), times, "{member}");
    }
    let seconds = format!("\"drive_seconds\":{},", amended.record["drive_seconds"]);
    assert_eq!(line.matches(&seconds).count(), 1, "{seconds}");
    let bound = 4096 + 2 * PATCH_SET.len() + added + seconds.len();
    assert!(line.len() <= bound, "{}", line.len());
}

/// A record states the two rates of its run's inputs under `volume_rates`, as `operations` and `bytes_per_s`, beside `shape_scope`, and a run that states none writes neither member. A writer that assumed a rate would state one for the second record, and one that wrote a null there would change the bytes of every record of a run at no rate.
#[test]
fn a_record_states_its_run_s_two_rates_under_volume_rates_beside_shape_scope_and_neither_where_the_run_states_none()
 {
    let scratch = Scratch::new();
    let ran = whole(&scratch);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let rated = Inputs {
        volume_rates: Some((256_000, 4_194_304_000)),
        ..inputs(scratch.path())
    };
    let end = ended((&rated, "made"), Ok(&ran), released(), judge, provenance());
    let stated = serde_json::json!({"operations": 256_000, "bytes_per_s": 4_194_304_000_u64});
    assert_eq!(end.record["volume_rates"], stated);
    assert!(
        end.record["shape_scope"]
            .as_str()
            .is_some_and(|scope| scope.starts_with("the attach alone"))
    );
    let unrated = inputs(scratch.path());
    let end = ended(
        (&unrated, "made"),
        Ok(&ran),
        released(),
        judge,
        provenance(),
    );
    let members = end.record.as_object().unwrap();
    let written = ["volume_rates", "shape_scope"].map(|member| members.contains_key(member));
    assert_eq!(written, [false, false]);
    assert!(members.contains_key("shape_selected"));
}

#[test]
fn the_usage_text_states_the_count_s_key_and_the_cut_of_a_hit_reported_from_the_draining_state() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = super::phases_tests::drained_in_saturation(&scratch, true)
        .1
        .ran;
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        unstarted,
        provenance(),
    );
    let record = end.record.as_object().unwrap();
    let counts = |value: &serde_json::Value| {
        let phases = value.as_object()?;
        let pair = |counts: &serde_json::Value| {
            let counts = counts.as_object()?;
            (counts.len() == 2).then_some(())?;
            Some((counts.get("hit")?.as_u64()?, counts.get("other")?.as_u64()?))
        };
        let read: Option<Vec<(u64, u64)>> = phases.values().map(pair).collect();
        read.filter(|read| read.len() == 5)
    };
    let keys: Vec<&String> = (record.iter())
        .filter(|(_, value)| counts(value).is_some())
        .map(|(key, _)| key)
        .collect();
    let [key] = keys.as_slice() else {
        panic!("{keys:?}");
    };
    let cut = record["cut"].as_str().unwrap();
    let form = cut.replace("saturation", "<phase>").replace('1', "<count>");
    let sentence = format!(
        "\nA get whose read ends while a command of it is still on the device is reported at the poll that finds the read
drained. RECORD counts such gets under {key} for each of the five phases, as hit and
other; a phase with none reads 0 for both. A phase that ran to its end with such a hit is cut behind its closing
line as `{form}`: exit 1 and no MEASURE line. A get
that ended in error or mismatched that way counts under other and cuts nothing.\n"
    );
    assert_eq!(USAGE.matches(&sentence).count(), 1, "{sentence}");
}

#[test]
fn a_load_whose_segments_wait_together_records_more_members_than_payload_commands() {
    let text = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":65536,"table_depth":8,"metadata_commands":1}"#;
    let mut single = super::phases_tests::planned(16 * 1024);
    single.shape.record = Some(super::shape::Record::parse(text.as_bytes()).unwrap());
    let single = ran(&single, &Scratch::new()).0.written_in("load");
    assert!(single.commands > 0, "premise: the load writes");
    assert_eq!(
        single.commands, single.members,
        "a join size of 0 issues one member a command"
    );
    super::binding::head_form! {
        let text = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":65536,"table_depth":8,"metadata_commands":1,"write_join":65536}"#;
        let mut joined = super::phases_tests::planned(16 * 1024);
        joined.shape.record = Some(super::shape::Record::parse(text.as_bytes()).unwrap());
        let scratch = Scratch::new();
        let inputs = inputs(scratch.path());
        let (ran_joined, _) = ran(&joined, &scratch);
        assert!(ran_joined.cut.is_none(), "{:?}", ran_joined.cut);
        let judge = || Ok::<_, Unjudged>(Vec::new());
        let end = ended(
            (&inputs, "made"),
            Ok(&ran_joined),
            released(),
            judge,
            provenance(),
        );
        let load = &end.record["payload_writes"]["load"];
        let count = |member: &str| load[member].as_u64().unwrap();
        let (commands, members) = (count("commands"), count("members"));
        assert!(commands > 0 && members > commands, "{load}");
        assert_eq!(
            (commands, members),
            (4, 8),
            "the scripted load's eight segments ride four joined commands: {load}"
        );
        let written = ran_joined.written_in("load");
        assert_eq!(
            (commands, members),
            (written.commands, written.members),
            "the record holds the run's own count of joined commands"
        );
        assert_eq!(members, single.members, "a join carries the load's members");
        assert!(
            commands < single.commands,
            "{commands} joined commands, {} single",
            single.commands
        );
    }
}

#[test]
fn a_run_of_exit_0_states_the_saturation_s_busy_turns_and_a_refused_run_states_none() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let phases: Vec<&str> = ran.busy.iter().map(|&(phase, _)| phase).collect();
    assert_eq!(phases, super::phases::PHASES);

    let lines: Vec<serde_json::Value> = (ran.samples.text().lines())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let edge = |name: &str| {
        let edge = |line: &serde_json::Value| line["phase"] == "saturation" && line[name].is_u64();
        let at = lines.iter().position(edge).unwrap();
        (at, lines[at][name].as_u64().unwrap())
    };
    let ((first, begin_us), (last, end_us)) = (edge("begin_us"), edge("end_us"));
    let hit = |row: &&serde_json::Value| row[3] == "get" && row[6] == "hit";
    let hits = lines[first + 1..last].iter().filter(hit).count() as u64;
    assert!(hits > 0 && end_us > begin_us);

    let judge = || Ok::<_, Unjudged>(vec!["MEASURE {}".to_owned()]);
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    let measure = end.measures[0].clone();
    assert_eq!(
        busy_relayed(end.clone(), None),
        end,
        "a run that left no count"
    );
    let composed = composed_busy_relayed(end.clone(), Some(&ran)).measures;
    let end = busy_relayed(end, Some(&ran));
    let [_, relayed, filled] = end.measures.as_slice() else {
        panic!("{:?}", end.measures);
    };
    let line = relayed
        .strip_prefix("BUSY ")
        .expect("the saturation's busy line");
    let busy: serde_json::Value = serde_json::from_str(line).unwrap();
    let counted = |line: &serde_json::Value, name: &str| {
        let count = line[name].as_u64();
        count.unwrap_or_else(|| panic!("{name}: {line}"))
    };
    let count = |name: &str| counted(&busy, name);
    assert_eq!((end.exit, &busy["phase"]), (0, &"saturation".into()));
    assert_eq!((count("hits"), count("span_us")), (hits, end_us - begin_us));
    let busy_ns = count("busy_ns");
    assert!(busy_ns.is_multiple_of(1_000) && busy_ns <= count("span_us") * 1_000);
    assert!(count("busy_turns") >= 1 && busy_ns > 0, "{busy}");
    assert!(count("cpu_ns") > 0 && count("owner_cpu_ns") > 0, "{busy}");
    assert_eq!(busy.as_object().unwrap().len(), 8, "{busy}");
    for name in busy.as_object().unwrap().keys() {
        assert!(USAGE.contains(name.as_str()), "the usage names {name}");
    }
    let _ = count("idle_turns");
    let filled = filled
        .strip_prefix("FILL-BUSY ")
        .expect("the load's busy line");
    let load = lines.iter().take_while(|line| line["phase"] != "steady");
    let edge = |name: &str| load.clone().find_map(|line| line[name].as_u64()).unwrap();
    let span_us = edge("end_us") - edge("begin_us");
    let acked = |row: &&serde_json::Value| row[3] == "fill" && row[6] == "acked";
    let fills = load.clone().filter(acked).count() as u64;
    let stated: serde_json::Value = serde_json::from_str(filled).unwrap();
    let count = |name: &str| counted(&stated, name);
    assert_eq!(stated["phase"], "load");
    assert!(fills > 0);
    assert_eq!((count("fills"), count("span_us")), (fills, span_us));
    let (busy_ns, made_ns) = (count("busy_ns"), count("made_ns"));
    assert!(made_ns > 0 && made_ns < busy_ns, "{stated}");
    let mut unmade = stated.clone();
    unmade["made_ns"] = serde_json::Value::Null;
    assert_eq!(
        composed[1..],
        [relayed.clone(), format!("FILL-BUSY {unmade}")]
    );
    assert!(made_ns.is_multiple_of(1_000) && busy_ns.is_multiple_of(1_000));
    assert!(busy_ns <= span_us * 1_000, "{stated}");
    assert!(count("busy_turns") >= 1 && count("cpu_ns") > 0 && count("owner_cpu_ns") > 0);
    let mut members: Vec<&String> = busy.as_object().unwrap().keys().collect();
    members.retain(|name| *name != "hits");
    let (fills, made) = ("fills".to_owned(), "made_ns".to_owned());
    members.extend([&fills, &made]);
    members.sort();
    assert_eq!(
        stated.as_object().unwrap().keys().collect::<Vec<_>>(),
        members
    );
    for name in members {
        assert!(USAGE.contains(name.as_str()), "the usage names {name}");
    }
    assert_eq!(
        end.record["measures"], 1,
        "the record counts the MEASURE lines"
    );
    let mut printed = Vec::new();
    let exit = finished(&inputs, end.clone(), true, &mut printed);
    let printed = String::from_utf8(printed).unwrap();
    let lead = format!("\n{measure}\n\nBUSY {line}\n\nFILL-BUSY {filled}\n\nRECORD ");
    assert!(exit == 0 && printed.starts_with(&lead), "{exit}: {printed}");
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let relays = "\n    let ended = busy_relayed(ended, ran.as_ref().ok());\n";
    assert_eq!(command.matches(relays).count(), 1, "the command relays");
    assert_eq!(command.matches("busy_relayed(").count(), 1);
    state::remove(scratch.path(), "cell-record").unwrap();
    std::fs::create_dir(scratch.path().join("cell-record")).unwrap();
    let mut printed = Vec::new();
    let exit = finished(&inputs, end, true, &mut printed);
    let printed = String::from_utf8(printed).unwrap();
    let unsynced = printed.starts_with("\nRECORD ") && !printed.contains("BUSY");
    assert!(exit == 1 && unsynced, "{exit}: {printed}");

    let refused = || Err::<Vec<String>, _>(unjudged("the judge failed".to_owned()));
    let end = ended(
        (&inputs, "made"),
        Ok(&ran),
        released(),
        refused,
        provenance(),
    );
    let end = busy_relayed(end, Some(&ran));
    assert_eq!((end.exit, end.measures.len()), (1, 0));
}

#[test]
fn a_busy_time_past_the_nanosecond_count_and_a_failed_processor_reading_read_null() {
    use super::phases::Busy;
    use super::timed::Turns;
    let turns = Turns {
        busy_us: u64::MAX / 1_000 + 1,
        busy: 2,
        idle: 3,
        hits: 4,
        ..Turns::default()
    };
    let busy = Busy {
        turns,
        span_us: 5,
        cpu_ns: None,
        owner_cpu_ns: Some(6),
    };
    let text: serde_json::Value = serde_json::from_str(&super::record::busy_text(&busy)).unwrap();
    let stated = serde_json::json!({
        "phase": "saturation",
        "busy_ns": null,
        "busy_turns": 2,
        "idle_turns": 3,
        "hits": 4,
        "span_us": 5,
        "cpu_ns": null,
        "owner_cpu_ns": 6,
    });
    assert_eq!(text, stated);
    let most = Turns {
        busy_us: u64::MAX / 1_000,
        ..turns
    };
    let text = super::record::busy_text(&Busy {
        turns: most,
        ..busy
    });
    assert!(text.contains("\"busy_ns\":18446744073709551000,"), "{text}");
}

#[test]
fn the_load_s_line_states_its_fills_and_their_making_each_null_where_its_nanoseconds_overflow() {
    use super::phases::Busy;
    use super::timed::Turns;
    let busy = |busy_us: u64, made_us: u64| Busy {
        turns: Turns {
            busy_us,
            busy: 2,
            idle: 3,
            hits: 4,
            fills: 5,
            made_us,
            apart: None,
        },
        span_us: 6,
        cpu_ns: Some(7),
        owner_cpu_ns: None,
    };
    let past = u64::MAX / 1_000 + 1;
    for (busy_us, made_us, busy_ns, made_ns) in [
        (900, 80, Some(900_000), Some(80_000)),
        (past, 80, None, Some(80_000)),
        (past, past, None, None),
    ] {
        let ran = busy(busy_us, made_us);
        let text = super::record::fill_busy_text(&ran, Some(made_us));
        let text: serde_json::Value = serde_json::from_str(&text).unwrap();
        let stated = serde_json::json!({
            "phase": "load",
            "busy_ns": busy_ns,
            "busy_turns": 2,
            "idle_turns": 3,
            "fills": 5,
            "made_ns": made_ns,
            "span_us": 6,
            "cpu_ns": 7,
            "owner_cpu_ns": null,
        });
        assert_eq!(text, stated);
        let composed = super::record::fill_busy_text(&ran, None);
        let composed: serde_json::Value = serde_json::from_str(&composed).unwrap();
        let mut unmade = stated;
        unmade["made_ns"] = serde_json::Value::Null;
        assert_eq!(composed, unmade, "the composed measure's line");
    }
}

#[test]
fn the_two_words_of_the_cell_read_their_defaults_unset_and_refuse_every_other_word() {
    use super::ops::Compare;
    use super::phases::End;
    let worded = |name: &'static str, word: Option<&'static str>| {
        move |asked: &str| (asked == name).then_some(word?.into())
    };
    let compare = |word| Compare::named(&worded("KESTRIKE_CELL_COMPARE", word));
    assert_eq!(compare(None), Ok(Compare::Whole));
    assert_eq!(compare(Some("whole")), Ok(Compare::Whole));
    assert_eq!(compare(Some("edges")), Ok(Compare::Edges));
    let ends = |word| End::named(&worded("KESTRIKE_CELL_ENDS", word));
    assert_eq!(ends(None), Ok(End::Refill));
    assert_eq!(ends(Some("saturation")), Ok(End::Saturation));
    for word in ["", "sampled", "Edges", "edges ", "whole,edges"] {
        let refused = format!("KESTRIKE_CELL_COMPARE: {word}: whole or edges");
        assert_eq!(compare(Some(word)), Err(refused), "{word:?}");
    }
    for word in ["", "refill", "Saturation", "saturation ", "steady"] {
        let refused = format!("KESTRIKE_CELL_ENDS: {word}: saturation");
        assert_eq!(ends(Some(word)), Err(refused), "{word:?}");
    }
    assert_eq!(
        (Compare::Whole.word(), Compare::Edges.word()),
        ("whole", "edges")
    );
    let unread = |asked: &str| {
        asked.ends_with("_COMPARE").then(|| {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![0xff])
        })
    };
    let refused = Compare::named(&unread).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_COMPARE: ") && refused.ends_with("a value in UTF-8"),
        "{refused}"
    );
}

/// The table of 1,834,944 objects takes more than the 268,435,456 bytes of the default, and the stated bytes hold it.
#[test]
fn a_run_of_the_product_s_owner_reads_its_workload_under_the_engine_bytes_it_states() {
    let scratch = Scratch::new();
    let whole = super::inputs_tests::admitted(&scratch);
    let workload = scratch.path().join("drive.json");
    let text = concat!(
        r#"{"kind":"nvme","inputs":[],"sizes":{"object_bytes":[8192,15743,241011,8076],"#,
        r#""metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"#,
        r#""volume_gib":120,"population_objects":1834944,"keys":"uniform"},"#,
        r#""rates":{"concurrency":8,"requests_per_second":1000,"miss_share":0.05,"raw_flush":false},"#,
        r#""durations":{"steady_s":48,"saturation_s":60,"restart_span_s":48,"refill_cap_s":3600},"#,
        r#""seeds":[1]}"#
    );
    let bytes = (120_u64 << 30).to_string();
    let read = |kind: &str, owner: &[(&str, &str)]| {
        std::fs::write(&workload, text.replace("nvme", kind)).unwrap();
        let row = [
            ("WORKLOAD", workload.to_str().unwrap()),
            ("SEED", "1"),
            ("CLASS", "characterization"),
            ("BYTES", bytes.as_str()),
        ];
        let changed = super::inputs_tests::given(&whole, &[&row, owner].concat());
        let read = |name: &str| changed.get(name).cloned().map(Into::into);
        on_low_cpus(|| cell_checked(&read)).map(drop)
    };
    let limit = |bytes: u64| format!("EngineBudgetExceeded {{ limit: {bytes},");
    let product = [("OWNER", "product"), ("SINCE_TRIM_BYTES", "0")];
    let stated = |bytes| [product[0], product[1], ("ENGINE_BYTES", bytes)];
    for kind in ["nvme", "hdd"] {
        for (owner, bytes) in [
            (&[][..], 268_435_456),
            (&[("ENGINE_BYTES", "536870912")], 268_435_456),
            (&product, 268_435_456),
            (&stated("268439552"), 268_439_552),
        ] {
            let refused = read(kind, owner).unwrap_err();
            assert!(
                refused.contains(&limit(bytes)),
                "{kind} {owner:?}: {refused}"
            );
        }
        assert_eq!(read(kind, &stated("536870912")), Ok(()), "{kind}");
    }
}

#[test]
fn the_input_check_reads_the_two_words_beside_the_class_characterization_alone() {
    let scratch = Scratch::new();
    let whole = super::inputs_tests::admitted(&scratch);
    let checked = |changes: &[(&str, &str)]| {
        let changed = super::inputs_tests::given(&whole, changes);
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let read = checked(&[]).unwrap();
    assert_eq!(read.compare, super::ops::Compare::Whole);
    assert_eq!(read.end, super::phases::End::Refill);
    let pairs = ("CLASS", "characterization");
    let read = checked(&[pairs, ("COMPARE", "edges"), ("ENDS", "saturation")]).unwrap();
    assert_eq!(read.compare, super::ops::Compare::Edges);
    assert_eq!(read.end, super::phases::End::Saturation);
    let refusals = [
        ("COMPARE", "sampled", "whole or edges"),
        ("ENDS", "refill", "saturation"),
    ];
    let stand = on_low_cpus(|| {
        let changed = super::inputs_tests::given(&whole, &[("COMPARE", "sampled"), ("ENDS", "x")]);
        super::measure::checked(&|name| changed.get(name).cloned().map(Into::into)).map(drop)
    });
    let named = stand
        .as_ref()
        .err()
        .map(|why| why.contains("COMPARE") || why.contains("ENDS"));
    assert_ne!(
        named,
        Some(true),
        "the stand's check reads neither word: {stand:?}"
    );
    for (name, word, rule) in refusals {
        let refused = format!("KESTRIKE_CELL_{name}: {word}: {rule}");
        assert_eq!(checked(&[(name, word)]).err(), Some(refused), "{name}");
    }
    let targets = scratch.path().join("targets.json");
    std::fs::write(&targets, "{}").unwrap();
    let candidate = [
        ("CLASS", "candidate"),
        ("TARGETS", targets.to_str().unwrap()),
        ("COMPARE", "edges"),
    ];
    let refused = format!(
        "KESTRIKE_CELL_COMPARE: edges: {}",
        super::measure::SEALED_WHOLE
    );
    assert_eq!(checked(&candidate).err(), Some(refused.clone()));
    for class in ["baseline", "noise"] {
        let sealed = checked(&[("CLASS", class), ("COMPARE", "edges")]).err();
        assert_eq!(sealed, Some(refused.clone()), "{class}");
    }
    let whole_compare = checked(&candidate[..2]).map(drop);
    let named = whole_compare
        .as_ref()
        .err()
        .map(|why| why.contains("COMPARE"));
    assert_ne!(named, Some(true), "{whole_compare:?}");
    let short = [candidate[0], candidate[1], ("ENDS", "saturation")];
    let refused = format!(
        "KESTRIKE_CELL_ENDS: saturation: {}",
        super::measure::SEALED_FIVE
    );
    assert_eq!(checked(&short).err(), Some(refused.clone()));
    for class in ["baseline", "noise"] {
        let sealed = checked(&[("CLASS", class), ("ENDS", "saturation")]).err();
        assert_eq!(sealed, Some(refused.clone()), "{class}");
    }
    use super::arrival::{PACE_WHOLE, PLANNED, POOLED, SEALED};
    assert_eq!(checked(&[]).unwrap().arrival, None);
    assert_eq!(checked(&[("BODIES", "whole")]).unwrap().arrival, None);
    let named = |rule: &str| Some(format!("KESTRIKE_CELL_BODIES: fragments: {rule}"));
    let fragments = ("BODIES", "fragments");
    let sealed = [candidate[0], candidate[1], fragments];
    assert_eq!(checked(&sealed).err(), named(SEALED));
    for class in ["baseline", "noise"] {
        let sealed = checked(&[("CLASS", class), fragments]).err();
        assert_eq!(sealed, named(SEALED), "{class}");
    }
    assert_eq!(checked(&[pairs, fragments]).err(), named(POOLED));
    // The fixture's workload is of a kind the host plans no start for.
    let pooled = [pairs, ("COMPARE", "edges"), fragments];
    assert_eq!(checked(&pooled).err(), named(PLANNED));
    let other = Some("KESTRIKE_CELL_BODIES: pieces: whole or fragments".to_owned());
    assert_eq!(checked(&[pairs, ("BODIES", "pieces")]).err(), other);
    let paced = Some(format!("KESTRIKE_CELL_ARRIVAL_US: 10: {PACE_WHOLE}"));
    assert_eq!(checked(&[pairs, ("ARRIVAL_US", "10")]).err(), paced);
}

/// A record states the member `serving` it is handed and holds none otherwise. A run that the rig's look cut states the cut's word, starts no judge and prints no figure.
#[test]
fn the_record_states_serving_where_it_is_handed_and_a_run_the_look_cut_gives_no_figure() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let mut ran = whole(&scratch);
    let run = (&inputs, "made");
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let fixture = cell_ended(
        run,
        Ok(&ran),
        released(),
        judge,
        provenance(),
        Attached::scripted(),
    );
    assert_eq!(fixture.record.get("serving"), None);
    let serving = serde_json::json!({
        "clock": "boottime",
        "period_us": 100_000,
        "deadline_us": 1_000_000,
        "reports": {"sent": 12, "ended": 11, "given_up": 1},
        "answer_us": {"p99": 930, "max": 262_000},
        "start_gap_us_max": 100_400,
    });
    let served = || Attached {
        serving: Some(serving.clone()),
        ..Attached::scripted()
    };
    let stated = cell_ended(run, Ok(&ran), released(), judge, provenance(), served());
    assert_eq!(stated.record["serving"], serving);
    for word in ["read-step window-closed", "read-step serving-withdrawn"] {
        ran.cut = Some(Cut::new(word));
        let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
        let cut = cell_ended(run, Ok(&ran), released(), unstarted, provenance(), served());
        assert_eq!((cut.exit, cut.measures.len()), (1, 0), "{word}");
        assert_eq!(cut.record["cut"], word);
        assert_eq!(cut.record["serving"], serving, "{word}");
    }
}

#[test]
fn the_record_states_the_clock_the_compare_the_phases_and_the_journal() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let ran = whole(&scratch);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let run = (&inputs, "made");
    let attached = Attached::scripted();
    let plain = cell_ended(run, Ok(&ran), released(), judge, provenance(), attached);
    assert_eq!(plain.record.get("recovery_share"), None, "no share stated");
    let share = crate::storage::HostShare {
        bytes: 64 << 20,
        interval: 1_000_000,
        owners: 1,
    };
    let shared = Attached {
        recovery_share: Some(share),
        ..Attached::scripted()
    };
    let shared = cell_ended(run, Ok(&ran), released(), judge, provenance(), shared);
    assert_eq!(
        shared.record["recovery_share"],
        serde_json::json!({"bytes": 67_108_864, "interval": 1_000_000, "owners": 1})
    );
    let mut unopened = whole(&scratch);
    for open in &mut unopened.opens {
        open.open = super::owner::Opened::Refused;
    }
    for (ran, why) in [
        (Err("no tenure".to_owned()), "no run stood"),
        (Ok(&unopened), "each open was refused"),
    ] {
        let shared = Attached {
            recovery_share: Some(share),
            ..Attached::scripted()
        };
        let ended = cell_ended(run, ran, released(), judge, provenance(), shared);
        assert_eq!(ended.record.get("recovery_share"), None, "{why}");
    }
    let member = |end: &super::record::Ended, name: &str| end.record[name].clone();
    assert_eq!(
        (ran.concurrency, member(&plain, "concurrency")),
        (2, 2.into())
    );
    let planned = |ran: Result<&Ran, String>| {
        let attached = Attached {
            concurrency: Some(7),
            ..Attached::scripted()
        };
        let ended = cell_ended(run, ran, released(), judge, provenance(), attached);
        member(&ended, "concurrency")
    };
    assert_eq!(planned(Ok(&ran)), 2, "the run's own count");
    assert_eq!(
        planned(Err("no tenure".to_owned())),
        7,
        "the plan's count where no run stood"
    );
    let unrun = cell_ended(
        run,
        Err("no tenure".to_owned()),
        released(),
        judge,
        provenance(),
        Attached::scripted(),
    );
    assert_eq!(member(&unrun, "concurrency"), serde_json::Value::Null);
    let names = ["clock", "compare", "journal"];
    let stated: Vec<_> = names.iter().map(|name| member(&plain, name)).collect();
    let expected = serde_json::json!(["scripted", "whole", "closed"]);
    assert_eq!(serde_json::Value::Array(stated), expected);
    let five = serde_json::json!(super::phases::PHASES);
    assert_eq!(member(&plain, "phases"), five);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let edges = Attached {
        clock: "scripted",
        clock_cause: None,
        shape_selected: None,
        compared: None,
        notes: Vec::new(),
        pool_bytes: Some(1 << 31),
        concurrency: None,
        fills_in_flight: None,
        gets_in_flight: None,
        bodies: (super::arrival::Word::Whole, None),
        recovery_share: None,
        compare: "edges",
        end: super::phases::End::Saturation,
        serving: None,
        journal: super::journal::Word::Closed,
    };
    let short = super::phases_tests::short();
    let ended = cell_ended(run, Ok(&short), released(), judge, provenance(), edges);
    let stated: Vec<_> = names.iter().map(|name| member(&ended, name)).collect();
    let expected = serde_json::json!(["scripted", "edges", "closed"]);
    assert_eq!(serde_json::Value::Array(stated), expected);
    let three = serde_json::json!(["load", "steady", "saturation"]);
    assert_eq!(member(&ended, "phases"), three);
    let verdict = serde_json::json!("none");
    assert_eq!((ended.exit, &ended.record["verdict"]), (0, &verdict));
    assert_eq!(ended.record["measures"], 0);
    for member in ["gets_reported_from_draining", "payload_writes"] {
        let keys: Vec<&str> = (ended.record[member].as_object().unwrap().keys())
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["load", "saturation", "steady"], "{member}");
        assert_eq!(
            plain.record[member].as_object().unwrap().len(),
            5,
            "{member}"
        );
    }
    let refused = cell_ended(
        run,
        Err("the bind was refused".to_owned()),
        released(),
        || -> Result<Vec<String>, Unjudged> { panic!("the judge started") },
        provenance(),
        Attached::scripted(),
    );
    assert_eq!(member(&refused, "phases"), serde_json::json!([]));
    use super::arrival::Word;
    let stated = |bodies| {
        let attached = Attached {
            bodies,
            ..Attached::scripted()
        };
        let ended = cell_ended(run, Ok(&ran), released(), judge, provenance(), attached);
        (
            member(&ended, "bodies"),
            ended.record.get("fragments").cloned(),
        )
    };
    let word = |word: &str| serde_json::json!({"word": word});
    assert_eq!(stated((Word::Whole, None)), (word("whole"), None));
    let unlaid = stated((Word::Fragments, None));
    assert_eq!(unlaid, (word("fragments"), None), "a run with no arena");
    let settings = serde_json::json!({"word": "fragments", "pace_us": 0});
    let waits = serde_json::json!({"load": {"bodies": 1}});
    let laid = stated((Word::Fragments, Some((settings.clone(), waits.clone()))));
    assert_eq!(laid, (settings, Some(waits)));
}

#[test]
fn a_run_that_ends_behind_its_saturation_with_a_mismatched_get_is_refused_by_its_count() {
    use super::measure::short_held;
    use super::ops::{Op, Outcome};
    use super::timed::Sample;
    let sample = |number: u64, outcome| Sample {
        intended_us: number,
        start_us: number,
        end_us: number,
        op: Op::Get,
        key: number,
        bytes: number,
        outcome,
    };
    let tape = Tape::parse(TAPE).unwrap();
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(tape.header(), "r").unwrap();
    samples.begin("steady", 1, None).unwrap();
    samples.take(sample(7, Outcome::Hit)).unwrap();
    samples.take(sample(8, Outcome::Miss)).unwrap();
    assert_eq!(samples.mismatched(), 0);
    assert_eq!(short_held(samples.mismatched()), Ok(Vec::new()));
    samples.take(sample(9, Outcome::Mismatched)).unwrap();
    samples.take(sample(10, Outcome::Mismatched)).unwrap();
    assert_eq!(samples.mismatched(), 2);
    let refused = short_held(samples.mismatched());
    assert_eq!(refused, Err("2 gets ended mismatched".to_owned()));
    let source = include_str!("measure.rs");
    let counted = "let mismatched = ran.as_ref().map_or(0, |ran| ran.samples.mismatched());";
    let (ahead, behind) = source.split_once(counted).expect("the command counts them");
    assert!(!ahead.contains("ran.map(shed)") && behind.contains("ran.map(shed)"));
    let judged = "if end == End::Saturation {\n                binding::state_held(sealing.as_ref(), &inputs.state)?;\n                return short_held(mismatched);";
    assert!(
        behind.contains(judged),
        "the short run's judge reads the count"
    );
    let wired = [
        "let pool = pooled(compare, tape.header().seed, &plan, super::ops::RUN_BYTES)\n                    .map_err(Untenured::refused)?;\n                pool_bytes = pool.as_ref().map(Pool::run_bytes);",
        "Some(_) => generator_timed(&ran.samples),",
        "            compare: compare.word(),\n            end,\n",
    ];
    for line in wired {
        assert_eq!(source.matches(line).count(), 1, "{line}");
    }
}

#[test]
fn the_edges_compare_refuses_a_workload_with_a_record_below_two_blocks() {
    use super::measure::{POOL_SHORT, pooled};
    use super::ops::{BLOCK, Class, Compare};
    let mut plan = plan();
    let seed = Tape::parse(TAPE).unwrap().header().seed;
    let run = super::ops::BLOCKS * 1024;
    let drawn = pooled(Compare::Edges, seed, &plan, run).unwrap();
    assert_eq!(drawn.map(|pool| pool.run_bytes()), Some(run as u64));
    assert!(pooled(Compare::Edges, seed, &plan, run + 1).is_err());
    assert_eq!(super::ops::RUN_BYTES, 1 << 31);
    let class = |metadata, body| Class { metadata, body };
    plan.shape.classes.push(class(48, 2 * BLOCK - 48));
    assert!(pooled(Compare::Edges, seed, &plan, run).unwrap().is_some());
    plan.shape.classes.push(class(48, 2 * BLOCK - 49));
    let refused = pooled(Compare::Edges, seed, &plan, run).err();
    assert_eq!(refused.as_deref(), Some(POOL_SHORT));
    assert!(pooled(Compare::Whole, seed, &plan, run).unwrap().is_none());
}

#[test]
fn the_edges_pool_is_drawn_where_memavailable_reads_its_bytes_or_more() {
    use super::measure::{POOL_UNREAD, available_in, mem_available, pooled_within};
    use super::ops::{Compare, Pool};
    let plan = plan();
    let seed = Tape::parse(TAPE).unwrap().header().seed;
    let run = super::ops::BLOCKS * 1024;
    let bytes = Pool::bytes(plan.shape.largest().unwrap(), run).unwrap() as u64;
    let within = |compare, free: Option<u64>| pooled_within(compare, seed, &plan, run, &|| free);
    assert!(within(Compare::Edges, Some(bytes)).unwrap().is_some());
    let short = within(Compare::Edges, Some(bytes - 1)).err().unwrap();
    let stated = format!(
        "pool: the bodies of the edges compare take {bytes} bytes of memory and MemAvailable reads {}",
        bytes - 1
    );
    assert_eq!(short, stated);
    let unread = within(Compare::Edges, None).err();
    assert_eq!(unread.as_deref(), Some(POOL_UNREAD));
    assert!(
        within(Compare::Whole, None).unwrap().is_none(),
        "the whole compare draws no pool"
    );

    let meminfo = "MemTotal:       259000000 kB\nMemFree:        1 kB\nMemAvailable:   2097152 kB\nBuffers: 0 kB\n";
    assert_eq!(available_in(meminfo), Some(1 << 31));
    let unread = [
        "MemTotal: 5 kB\n",
        "MemAvailable: 5\n",
        "MemAvailable: -5 kB\n",
        "MemAvailable: 5 MB\n",
        "MemAvailable:  kB\n",
        "MemAvailable: 18014398509481984 kB\n",
        "MemAvailable: 5 kB\nMemAvailable: 6 kB\n",
        " MemAvailable: 5 kB\n",
    ];
    for text in unread {
        assert_eq!(available_in(text), None, "{text:?}");
    }
    assert!(
        mem_available().is_some_and(|free| free > 0),
        "this host's reading"
    );
}

#[test]
fn the_record_states_the_two_bounds_and_each_phase_s_places_only_for_a_run_that_held_them() {
    use super::timed::Places;
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let mut ran = whole(&scratch);
    let judge = || Ok::<_, Unjudged>(Vec::new());
    let run = (&inputs, "made");
    let unset = cell_ended(
        run,
        Ok(&ran),
        released(),
        judge,
        provenance(),
        Attached::scripted(),
    );
    let keys = unset.record.as_object().unwrap();
    assert!(!keys.contains_key("bounds") && !keys.contains_key("in_flight"));
    let waited = Places {
        most: 32,
        waited: 16,
        wait_p99_us: Some(10_239),
    };
    let idle = Places {
        most: 3,
        waited: 0,
        wait_p99_us: None,
    };
    for (phase, busy) in &mut ran.busy {
        if *phase == "steady" {
            busy.turns.apart = Some([idle, waited]);
        }
    }
    let attached = Attached {
        gets_in_flight: Some(8),
        ..Attached::scripted()
    };
    let stated = cell_ended(run, Ok(&ran), released(), judge, provenance(), attached);
    let fills = stated.record["fills_in_flight"].clone();
    assert_eq!(
        stated.record["bounds"],
        serde_json::json!({"gets": 8, "fills": fills})
    );
    let places = serde_json::json!({"steady": {
        "gets": {"most": 3, "waited": 0, "wait_p99_us": null},
        "fills": {"most": 32, "waited": 16, "wait_p99_us": 10_239},
    }});
    assert_eq!(stated.record["in_flight"], places);
    let mut rest = stated.record.clone();
    for key in ["bounds", "in_flight"] {
        rest.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(
        rest, unset.record,
        "the two members are all that such a run adds"
    );
}
