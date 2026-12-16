//! The inputs of `measure`: what `given` takes of the variables and of the workload file, and each variable it refuses ahead of any act.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::measure::clock_us;
use super::super::cell::ops::Class;
use super::super::cell::pattern::Pattern;
use super::super::cell::tools::sha256_of;
use super::given::{given, held_inputs};
use super::requests::{Batch, Row};
use super::run_tests::Scratch;

/// The cell's fixture workload: two classes with the weights 1 and 3, 8 objects and 2 requests in flight.
const WORKLOAD: &str = include_str!("../cell/fixtures/workload.json");
const BYTES: u64 = 64 << 20;

/// The variables of one run beside a scratch directory that holds the workload file. The state directory they name is yet to be made.
pub(super) struct Inputs {
    scratch: Scratch,
    pairs: Vec<(&'static str, OsString)>,
}

impl Inputs {
    /// Variables that `given` takes, over the fixture workload under the kind word `kind`.
    pub(super) fn new(kind: &str) -> Self {
        let scratch = Scratch::new();
        let workload = scratch.path().join("workload.json");
        std::fs::write(&workload, WORKLOAD.replace("made-warm", kind)).unwrap();
        let pairs: Vec<(&'static str, OsString)> = vec![
            ("RUN", "batch-7".into()),
            ("CYCLE", "4".into()),
            ("DEVICE", "/dev/nvme9n1".into()),
            ("BYTES", BYTES.to_string().into()),
            ("STATE", scratch.path().join("state").into()),
            ("LIMIT_S", "60".into()),
            ("WC_MANIFEST", scratch.path().join("wc-manifest").into()),
            ("ROW", "hit".into()),
            ("SEED", "7".into()),
            ("FILLS", "8".into()),
            ("HITS", "20".into()),
            ("WORKLOAD", workload.into()),
        ];
        Self { scratch, pairs }
    }

    pub(super) fn with(mut self, name: &'static str, value: impl Into<OsString>) -> Self {
        self.pairs.retain(|(held, _)| *held != name);
        self.pairs.push((name, value.into()));
        self
    }

    pub(super) fn without(mut self, name: &str) -> Self {
        self.pairs.retain(|(held, _)| *held != name);
        self
    }

    pub(super) fn var(&self) -> impl Fn(&str) -> Option<OsString> + '_ {
        |name: &str| {
            let short = name.strip_prefix("KESTRIKE_CELL_")?;
            let found = self.pairs.iter().find(|(held, _)| *held == short);
            found.map(|(_, value)| value.clone())
        }
    }

    pub(super) fn dir(&self) -> PathBuf {
        self.scratch.path().to_owned()
    }

    pub(super) fn state(&self) -> PathBuf {
        self.scratch.path().join("state")
    }
}

/// `given` takes the row, the seed and the two counts as stated, and of the workload file the classes, the weights, the population and the concurrency, with the file's kind word and SHA-256. The seed is any 64-bit number, in the file's seed list or not. The pattern is the cell's pattern of the seed over the fills, the file's classes and the file's weights. The limit is the clock's reading at the call and `KESTRIKE_CELL_LIMIT_S` seconds. The shape holds no CPUs, which the command reads on the thread that runs the owner.
#[test]
fn given_takes_the_sizes_the_weights_the_population_and_the_concurrency_of_the_workload() {
    let inputs = Inputs::new("ebs").with("SEED", u64::MAX.to_string());
    let before = clock_us().unwrap();
    let given = given(&inputs.var()).unwrap();
    let after = clock_us().unwrap();
    let batch = &given.batch;
    let start = batch.limit_us - 60 * 1_000_000;
    assert!(
        before <= start && start <= after,
        "{before} {start} {after}"
    );
    assert_eq!((batch.row, batch.fills, batch.hits), (Row::Hit, 8, 20));
    assert_eq!((batch.pattern.seed, batch.count()), (u64::MAX, 20));
    let class = |metadata, body| Class { metadata, body };
    let classes = [class(64, 4096), class(256, 200_000)];
    assert_eq!(batch.shape.classes, classes);
    assert_eq!(batch.pattern.classes(), classes);
    let weighted = Pattern::new(u64::MAX, 8, classes.to_vec(), &[1, 3]).unwrap();
    assert_eq!(batch.pattern, weighted, "the file's weights");
    let shape = &batch.shape;
    assert_eq!((shape.keys, shape.concurrency, shape.bytes), (8, 2, BYTES));
    assert!(shape.cpus.is_none() && shape.record.is_none());
    let drawn: Vec<usize> = (0..64).map(|key| batch.pattern.class(key)).collect();
    assert!(drawn.contains(&0) && drawn.contains(&1), "{drawn:?}");
    let bytes = WORKLOAD.replace("made-warm", "ebs");
    assert_eq!(given.kind, "ebs");
    assert_eq!(given.workload_sha256, sha256_of(bytes.as_bytes()));
    assert_eq!((given.base.run.as_str(), given.base.cycle), ("batch-7", 4));
    assert_eq!(given.base.state, inputs.state());
    let fill = given_of(Inputs::new("ebs").with("ROW", "fill")).unwrap();
    assert_eq!((fill.row, fill.count()), (Row::Fill, 8));
}

/// The fills are the count the variable states, below the workload's population as well as at it: the batch, its count and its pattern hold the fills, and the shape holds the population. The pattern's classes follow the file's weights: a file whose first class weighs nothing gives every key the second class.
#[test]
fn the_fills_are_the_variable_s_and_the_shape_s_keys_the_population() {
    let fewer = Inputs::new("ebs").with("ROW", "fill").with("FILLS", "5");
    let fewer = given_of(fewer).unwrap();
    assert_eq!((fewer.fills, fewer.count(), fewer.pattern.keys), (5, 5, 5));
    assert_eq!(fewer.shape.keys, 8, "the population");
    let hit = given_of(Inputs::new("ebs").with("FILLS", "5")).unwrap();
    assert_eq!((hit.fills, hit.count(), hit.pattern.keys), (5, 20, 5));
    assert_eq!(hit.shape.keys, 8, "the population");
    let inputs = Inputs::new("ebs");
    assert_eq!(WORKLOAD.matches("\"weights\": [1, 3]").count(), 1);
    let one = WORKLOAD
        .replace("made-warm", "ebs")
        .replace("\"weights\": [1, 3]", "\"weights\": [0, 3]");
    let path = inputs.dir().join("one.json");
    std::fs::write(&path, one).unwrap();
    let one = given_of(inputs.with("WORKLOAD", path)).unwrap();
    let drawn: Vec<usize> = (0..8).map(|key| one.pattern.class(key)).collect();
    assert_eq!(drawn, [1; 8], "the one weighted class");
}

fn given_of(inputs: Inputs) -> Result<Batch, String> {
    given(&inputs.var()).map(|given| given.batch)
}

/// An input that is the entry at a name the state directory keeps is refused under any path name. A hard link of the workload file, and of the manifest, at a name of the cell's records or of this module's has the file's device and inode, and `given` names the variable whose file it is, though the file's own path stands in another directory under a name of its own. A hard link at a name the state directory does not keep, one at such a name that is no text, a symbolic link to the file at a kept name, and a copy of the file there are no such entry, and the inputs pass.
#[test]
fn an_input_that_is_the_entry_at_a_kept_state_name_is_refused_under_any_path() {
    let named = |short: &str| Some(format!("KESTRIKE_CELL_{short}"));
    let kept = [
        "cell-record",
        "cell-samples",
        "cell-owner",
        "cell-unstopped",
        "cell-batch.batch-7.4",
    ];
    for name in kept {
        for short in ["WORKLOAD", "WC_MANIFEST"] {
            let inputs = Inputs::new("ebs");
            let file = inputs.dir().join("input");
            std::fs::copy(inputs.dir().join("workload.json"), &file).unwrap();
            let inputs = inputs.with(short, &file);
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: no state yet");
            std::fs::create_dir(inputs.state()).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: no entry");
            let entry = inputs.state().join(name);
            std::fs::hard_link(&file, &entry).unwrap();
            let refused = given(&inputs.var()).map(drop);
            assert_eq!(refused.err(), named(short), "{name}: a hard link");
            std::fs::remove_file(&entry).unwrap();
            std::os::unix::fs::symlink(&file, &entry).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: a link to it");
            std::fs::remove_file(&entry).unwrap();
            std::fs::copy(&file, &entry).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: a copy");
            std::fs::hard_link(&file, inputs.state().join("notes")).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: a free name");
            let no_text = std::ffi::OsStr::from_bytes(b"notes\xff");
            std::fs::hard_link(&file, inputs.state().join(no_text)).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: no text");
        }
    }
}

/// A name the state directory keeps is refused for a state directory that is yet to be made as for one that stands, where a link stands above it: the directory's path is resolved through its deepest level that stands. A manifest named at a kept name of that directory, by the path the link leads to, is refused, and one at a free name there is taken.
#[test]
fn a_kept_name_of_a_state_directory_yet_to_be_made_is_refused_through_a_link_above_it() {
    let named = |short: &str| Some(format!("KESTRIKE_CELL_{short}"));
    let place = |manifest: &str| {
        let inputs = Inputs::new("ebs");
        let (real, link) = (inputs.dir().join("real"), inputs.dir().join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let inputs = inputs.with("STATE", link.join("state"));
        inputs.with("WC_MANIFEST", real.join("state").join(manifest))
    };
    let refused = given(&place("cell-samples").var()).map(drop);
    assert_eq!(refused.err(), named("WC_MANIFEST"));
    assert!(given(&place("notes").var()).is_ok(), "a free name");
}

/// Behind the admission the inputs are read again against the directory the admission lock holds. `given` takes inputs whose state directory is yet to be made; a state directory that then stands at the path with a hard link of the workload file, or of the manifest, at a kept name is the one the lock is taken on, and `held_inputs` names the variable whose file it is. With the links gone it passes. Once another directory has taken the state directory's path, `held_inputs` still reads the directory the lock holds: a link at a kept name there is refused, and one in the directory at the path is not read.
#[test]
fn the_inputs_are_read_again_against_the_directory_the_lock_holds() {
    let named = |short: &str| Err(format!("KESTRIKE_CELL_{short}"));
    let inputs = Inputs::new("ebs");
    let (workload, manifest) = (inputs.dir().join("workload.json"), inputs.dir().join("wc"));
    std::fs::write(&manifest, "{}").unwrap();
    let inputs = inputs.with("WC_MANIFEST", &manifest);
    let given = given(&inputs.var()).unwrap();
    assert_eq!(given.workload, workload);
    let state = inputs.state();
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = binding::held_state(&lock);
    assert_eq!(held_inputs(&given, &held), Ok(()));
    std::fs::hard_link(&workload, state.join("cell-record")).unwrap();
    assert_eq!(held_inputs(&given, &held), named("WORKLOAD"));
    std::fs::remove_file(state.join("cell-record")).unwrap();
    std::fs::hard_link(&manifest, state.join("cell-samples")).unwrap();
    assert_eq!(held_inputs(&given, &held), named("WC_MANIFEST"));
    std::fs::remove_file(state.join("cell-samples")).unwrap();
    assert_eq!(held_inputs(&given, &held), Ok(()));
    let aside = inputs.dir().join("aside");
    std::fs::rename(&state, &aside).unwrap();
    std::fs::create_dir(&state).unwrap();
    std::fs::hard_link(&workload, state.join("cell-record")).unwrap();
    assert_eq!(
        held_inputs(&given, &held),
        Ok(()),
        "the directory at the path"
    );
    std::fs::hard_link(&workload, aside.join("cell-record")).unwrap();
    assert_eq!(
        held_inputs(&given, &held),
        named("WORKLOAD"),
        "the held one"
    );
}

/// The record's name and its staging name are looked up in the directory the admission lock holds, and an input that either resolves to is refused ahead of the retirement, with the input as it stood. No directory of a test host folds case, so a symbolic link stands in for the entry that such a directory stores under another spelling: the name's lookup resolves to the input's device and inode, and no entry that the directory lists at a reserved name has them, so the comparison of the listed entries passes the input. `held_inputs` names the variable whose file it is, for the workload file and for the manifest, at the record's name and at its staging name, and the input keeps its inode and its bytes. A link there to a copy of the input, a link that leads to no file, and a link to the input at a free name or at the name of another cycle's record resolve to no input of the run, and the inputs pass.
#[test]
fn an_input_that_the_record_s_name_resolves_to_in_the_held_directory_is_refused() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let named = |short: &str| Err(format!("KESTRIKE_CELL_{short}"));
    let inputs = Inputs::new("ebs");
    let (workload, manifest) = (inputs.dir().join("workload.json"), inputs.dir().join("wc"));
    std::fs::write(&manifest, "{}").unwrap();
    let inputs = inputs.with("WC_MANIFEST", &manifest);
    let given = given(&inputs.var()).unwrap();
    let state = inputs.state();
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = binding::held_state(&lock);
    let record = "cell-batch.batch-7.4";
    let stood = |file: &Path| {
        let inode = std::fs::metadata(file).unwrap().ino();
        (inode, std::fs::read(file).unwrap())
    };
    let (copy, nowhere) = (inputs.dir().join("copy"), inputs.dir().join("nowhere"));
    for (short, file) in [("WORKLOAD", &workload), ("WC_MANIFEST", &manifest)] {
        let before = stood(file);
        std::fs::copy(file, &copy).unwrap();
        for name in [record.to_owned(), format!("{record}.tmp")] {
            let entry = state.join(&name);
            symlink(file, &entry).unwrap();
            assert_eq!(held_inputs(&given, &held), named(short), "{name}");
            assert_eq!(stood(file), before, "{short} at {name}: the input");
            std::fs::remove_file(&entry).unwrap();
            assert_eq!(held_inputs(&given, &held), Ok(()), "{name}: no entry");
            for other in [&copy, &nowhere] {
                symlink(other, &entry).unwrap();
                assert_eq!(held_inputs(&given, &held), Ok(()), "{name}: {other:?}");
                std::fs::remove_file(&entry).unwrap();
            }
        }
        for free in ["notes", "cell-batch.batch-7.5"] {
            let entry = state.join(free);
            symlink(file, &entry).unwrap();
            assert_eq!(held_inputs(&given, &held), Ok(()), "{short} at {free}");
            std::fs::remove_file(&entry).unwrap();
        }
    }
}

const UNSHARE: [&str; 3] = ["--user", "--map-root-user", "--mount"];

/// Binds the directory `from` over the directory `over`, or says why the namespace does not.
fn bound_over(from: &Path, over: &Path) -> Result<(), String> {
    let mut mount = std::process::Command::new("mount");
    let ran = mount.arg("--bind").args([from, over]).output();
    match ran {
        Ok(ran) if ran.status.success() => Ok(()),
        Ok(ran) => Err(String::from_utf8_lossy(&ran.stderr).trim().to_owned()),
        Err(error) => Err(format!("mount does not start: {:?}", error.kind())),
    }
}

/// The body of the case below, in its mount namespace. It returns the premise that failed where the namespace binds no directory.
fn inputs_through_second_mounts_are_refused() -> Result<(), String> {
    let named = |short: &str| Some(format!("KESTRIKE_CELL_{short}"));
    let inputs = Inputs::new("ebs");
    let (state, file) = (inputs.state(), inputs.dir().join("workload.json"));
    let (alias, store) = (inputs.dir().join("alias"), inputs.dir().join("store"));
    for dir in [
        &state,
        &state.join("soak-store"),
        &state.join("notes"),
        &alias,
        &store,
    ] {
        std::fs::create_dir(dir).unwrap();
    }
    for entry in ["cell-record", "soak-store/record", "notes/workload.json"] {
        std::fs::copy(&file, state.join(entry)).unwrap();
    }
    let outside = inputs.dir().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::copy(&file, outside.join("workload.json")).unwrap();
    std::os::unix::fs::symlink(&outside, state.join("cell-samples")).unwrap();
    bound_over(&state, &alias)?;
    bound_over(&state.join("soak-store"), &store)?;
    let taken = |path: PathBuf, short: &'static str| {
        let inputs = Inputs::new("ebs").with("STATE", &state).with(short, path);
        given(&inputs.var()).map(drop).err()
    };
    for short in ["WORKLOAD", "WC_MANIFEST"] {
        let refused = named(short);
        assert_eq!(
            taken(alias.join("cell-record"), short),
            refused,
            "a kept name"
        );
        let below = alias.join("soak-store/record");
        assert_eq!(taken(below, short), refused, "below a kept directory");
        assert_eq!(
            taken(store.join("record"), short),
            refused,
            "a kept directory"
        );
        let linked = alias.join("cell-samples/workload.json");
        assert_eq!(taken(linked, short), refused, "below a link at a kept name");
        assert_eq!(
            taken(alias.join("notes/workload.json"), short),
            None,
            "free"
        );
    }
    for mounted in [&alias, &store] {
        let unmounted = std::process::Command::new("umount").arg(mounted).status();
        assert!(unmounted.is_ok_and(|ended| ended.success()), "{mounted:?}");
    }
    Ok(())
}

/// An input that is reached through a second mount is refused where it is an entry the state directory keeps, though no name of its path is one: at a kept name through a second mount of the state directory, below a directory the cell keeps through that mount, and below a second mount of such a directory itself. A file below a link that stands at a kept name is refused through the second mount as well: no entry the directory keeps has its device and inode, and its name in the state directory judges it. A file at a free name through the second mount is taken. The case binds the directories in a mount namespace of a child of its own, and says that it is skipped where the host gives no such namespace or binds no directory there.
#[test]
fn an_input_reached_through_a_second_mount_is_refused_where_the_state_directory_keeps_it() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::given_tests::",
        "an_input_reached_through_a_second_mount_is_refused_where_the_state_directory_keeps_it",
    );
    let passed = format!("passed {id}");
    if is_child(id) {
        report(&entered(id));
        match inputs_through_second_mounts_are_refused() {
            Ok(()) => report(&passed),
            Err(premise) => report(&format!("skipped {premise}")),
        }
        return;
    }
    let skipped = |premise: &str| eprintln!("skipped: inputs through a second mount: {premise}");
    let mut probe = std::process::Command::new("unshare");
    match probe.args(UNSHARE).arg("true").output() {
        Ok(probed) if probed.status.success() => {}
        Ok(probed) => {
            let said = String::from_utf8_lossy(&probed.stderr);
            return skipped(&format!("unshare refuses its namespaces: {}", said.trim()));
        }
        Err(error) => return skipped(&format!("unshare does not start: {:?}", error.kind())),
    }
    let child = ExactChild::spawn_under("unshare", &UNSHARE, id, &[]);
    let child = child.unwrap_or_else(|error| panic!("spawn {id} under unshare: {error}"));
    let outcome = child.finish(Instant::now() + Duration::from_secs(60));
    match &outcome {
        Outcome::Completed { reports } if reports.contains(&passed) => {}
        Outcome::Completed { reports } => {
            let premise = reports
                .iter()
                .find_map(|line| line.strip_prefix("skipped "));
            skipped(premise.unwrap_or_else(|| panic!("{id} in a namespace child: {outcome:?}")));
        }
        _ => panic!("{id} in a namespace child: {outcome:?}"),
    }
}

/// The batch holds neither the rate, the durations nor the seed list of the workload file: a file that differs in those alone gives the same shape and the same classes of its keys.
#[test]
fn given_takes_neither_the_rate_the_durations_nor_the_seed_list() {
    let inputs = Inputs::new("ebs");
    let first = given(&inputs.var()).unwrap();
    let changed = [
        ("\"requests_per_second\": 3", "\"requests_per_second\": 9"),
        ("\"steady_s\": 2", "\"steady_s\": 5"),
        ("\"refill_cap_s\": 60", "\"refill_cap_s\": 61"),
        ("\"seeds\": [34]", "\"seeds\": [1, 2]"),
    ];
    let mut other = WORKLOAD.replace("made-warm", "ebs");
    for (from, to) in changed {
        assert_eq!(other.matches(from).count(), 1, "{from}");
        other = other.replace(from, to);
    }
    let path = inputs.dir().join("other.json");
    std::fs::write(&path, &other).unwrap();
    let second = given(&inputs.with("WORKLOAD", path).var()).unwrap();
    assert_ne!(first.workload_sha256, second.workload_sha256);
    let shaped =
        |given: &super::given::Given| (given.batch.shape.clone(), given.batch.pattern.clone());
    assert_eq!(shaped(&first), shaped(&second));
}

/// A missing variable is refused by its name, and so is each value outside its form: an unknown row, among them a word that only starts as a row's word does, a seed that is no 64-bit number, a count of 0 or past its bound, more fills than the workload's population, a workload path that is relative, absent or no workload, and a workload or a manifest whose last name starts as a batch record's does, in any directory, or that stands at a name the cell keeps in the state directory.
#[test]
fn a_missing_or_refused_variable_is_named() {
    let named = |short: &str| format!("KESTRIKE_CELL_{short}");
    let all = [
        "RUN",
        "CYCLE",
        "DEVICE",
        "BYTES",
        "STATE",
        "LIMIT_S",
        "WC_MANIFEST",
        "ROW",
        "SEED",
        "FILLS",
        "HITS",
        "WORKLOAD",
    ];
    for short in all {
        let refused = given_of(Inputs::new("ebs").without(short));
        assert_eq!(refused.err(), Some(named(short)), "{short} is missing");
    }
    let refused = [
        ("ROW", "load"),
        ("ROW", "Hit"),
        ("ROW", "fills"),
        ("ROW", "hits"),
        ("ROW", ""),
        ("SEED", "-1"),
        ("SEED", "1.5"),
        ("SEED", "18446744073709551616"),
        ("FILLS", "0"),
        ("FILLS", "16777217"),
        ("FILLS", "9"),
        ("HITS", "0"),
        ("HITS", "16777217"),
        ("WORKLOAD", "workload.json"),
        ("WORKLOAD", "/nowhere/workload.json"),
        ("STATE", "/var/lib/kestrike/../state"),
        ("STATE", "/var/lib/kestrike/state/"),
        ("STATE", "/var/lib/kestrike//state"),
        ("STATE", "/var/lib/kestrike/./state"),
        ("STATE", "/var/lib/kestrike/state/."),
    ];
    for (short, value) in refused {
        let refused = given_of(Inputs::new("ebs").with(short, value));
        assert_eq!(refused.err(), Some(named(short)), "{short}={value}");
    }
    let most = given_of(Inputs::new("ebs").with("HITS", "16777216")).unwrap();
    assert_eq!(most.hits, 1 << 24);

    let inputs = Inputs::new("ebs");
    let record = inputs.dir().join("cell-batch.batch-7.4");
    std::fs::copy(inputs.dir().join("workload.json"), &record).unwrap();
    let refused = given_of(inputs.with("WORKLOAD", record));
    assert_eq!(refused.err(), Some(named("WORKLOAD")), "a record's name");
    let inputs = Inputs::new("ebs");
    let other = inputs.dir().join("other");
    std::fs::create_dir(&other).unwrap();
    let beside = given_of(Inputs::new("ebs").with("WC_MANIFEST", other.join("cell-batches")));
    assert!(beside.is_ok(), "{beside:?}");
    let refused = given_of(inputs.with("WC_MANIFEST", other.join("cell-batch.manifest")));
    assert_eq!(
        refused.err(),
        Some(named("WC_MANIFEST")),
        "a record's name in another directory"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-record");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let refused = given_of(inputs.with("WORKLOAD", kept));
    assert_eq!(
        refused.err(),
        Some(named("WORKLOAD")),
        "a name the cell keeps"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-samples");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let refused = given_of(inputs.with("WC_MANIFEST", kept));
    assert_eq!(
        refused.err(),
        Some(named("WC_MANIFEST")),
        "a manifest at a name the cell keeps"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-record");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let link = inputs.dir().join("link");
    std::os::unix::fs::symlink(inputs.state(), &link).unwrap();
    let refused = given_of(inputs.with("STATE", link).with("WORKLOAD", kept));
    assert_eq!(
        refused.err(),
        Some(named("WORKLOAD")),
        "a kept name of the directory the state's link names"
    );

    let inputs = Inputs::new("ebs");
    let unparsed = inputs.dir().join("unparsed.json");
    std::fs::write(&unparsed, "{}").unwrap();
    let refused = given_of(inputs.with("WORKLOAD", unparsed)).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{refused}");
}

/// Row `hit` takes a shape with a warm guard alone, since its second open must read warm: a volume whose payload gives no guard is refused by `KESTRIKE_CELL_BYTES` ahead of any act, and row `fill`, which opens cold alone, takes it.
#[test]
fn row_hit_refuses_a_volume_whose_shape_has_no_warm_guard() {
    let unguarded = (3u64 << 40).to_string();
    let fill = Inputs::new("ebs")
        .with("ROW", "fill")
        .with("BYTES", &unguarded);
    let fill = given_of(fill).unwrap();
    assert_eq!(fill.shape.guard(), Ok(None), "no warm guard");
    let hit = given_of(Inputs::new("ebs").with("BYTES", &unguarded));
    assert_eq!(hit.err(), Some("KESTRIKE_CELL_BYTES".to_owned()));
    let guarded = given_of(Inputs::new("ebs")).unwrap();
    assert!(matches!(guarded.shape.guard(), Ok(Some(_))));
}

/// A volume too small for the shape's metadata is refused under `KESTRIKE_CELL_BYTES`, which the batch holds to no member of the workload file, and a population whose metadata passes the engine's budget is refused under the workload file's variable with the shape's reason.
#[test]
fn a_volume_or_a_shape_that_cannot_attach_is_refused_ahead_of_any_act() {
    let small = Inputs::new("ebs").with("ROW", "fill").with("BYTES", "4096");
    let refused = given_of(small).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_BYTES: bytes: "),
        "{refused}"
    );
    let inputs = Inputs::new("ebs").with("ROW", "fill");
    assert_eq!(WORKLOAD.matches("\"population_objects\": 8").count(), 1);
    let populous = WORKLOAD.replace("made-warm", "ebs").replace(
        "\"population_objects\": 8",
        "\"population_objects\": 30000000",
    );
    let path = inputs.dir().join("populous.json");
    std::fs::write(&path, populous).unwrap();
    let wide = (3u64 << 40).to_string();
    let refused = given_of(inputs.with("WORKLOAD", path).with("BYTES", wide)).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_WORKLOAD: storage: "),
        "{refused}"
    );
}
