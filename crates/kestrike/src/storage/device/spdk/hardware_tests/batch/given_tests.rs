//! The inputs of `measure`: what `given` takes of the variables, of the workload file and of a named shape record, and each variable it refuses ahead of any act.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::commands::own_euid;
use super::super::cell::device::identified;
use super::super::cell::measure::clock_us;
use super::super::cell::measure_tests::{filter_premise, unread_affinity};
use super::super::cell::ops::Class;
use super::super::cell::owner::{Cpus, cpus_of};
use super::super::cell::pattern::Pattern;
use super::super::cell::shape::Record;
use super::super::cell::tools::sha256_of;
use super::given::{Given, given, held_inputs};
use super::kept;
use super::requests::{Batch, Hits, Row};
use super::run_tests::Scratch;
use crate::bind::configfs_pin_tests::{MOUNT_FAILED, NO_MOUNT, in_a_copy};
use crate::bind::fixture::{not_run, run_body};
use crate::storage::CpuSet;

/// The cell's fixture workload: two classes with the weights 1 and 3, 8 objects and 2 requests in flight.
const WORKLOAD: &str = include_str!("../cell/fixtures/workload.json");
const BYTES: u64 = 64 << 20;

/// The six values of `AttachShape::EBS` as a shape file holds them: one line with no line feed. The shape the product selects for the kind `ebs` also states a `write_join`, `best_fit` and `hold_full`, which this record leaves off.
pub(super) const EBS: &str = r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;
/// The SHA-256 of the bytes of [`EBS`], as `sha256sum` gives it.
pub(super) const EBS_SHA256: &str =
    "89df6c4d7186a127934b9b8432639457d5137b92fb19e836a3611d2b71d697aa";
/// The members of the harness's default shape at the fixture workload's concurrency of 2, as a shape file holds them.
const DEFAULT: &str = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;

/// The variables of one run beside a scratch directory that holds the workload file and the manifest. The state directory they name is yet to be made.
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
        std::fs::write(scratch.path().join("wc-manifest"), "{}").unwrap();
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
            ("ADMITTED_SERIAL", "vol0123456789abcdef0".into()),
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

    /// The inputs with `text` as the shape file `shape.json` beside the workload file, and the shape's variable naming that file.
    pub(super) fn shaped(self, text: &str) -> Self {
        let path = self.dir().join("shape.json");
        std::fs::write(&path, text).unwrap();
        self.with("SHAPE", path)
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

/// The pair the cases hand to `given`: the owner's CPU 7 and the recovery's CPU 3, which no thread of a case read.
pub(super) fn pair() -> Cpus {
    cpus_of(Ok(CpuSet::from_cpus(&[3, 7]).unwrap()), Ok(7)).unwrap()
}

/// `on_a_thread` runs `run` on a thread of its own and returns its value, or resumes its panic: a filter or a CPU mask that `run` sets on its thread ends with that thread.
pub(super) fn on_a_thread<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let ended = scope.spawn(run).join();
        ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// `given` takes the row, the seed and the two counts as stated, and of the workload file the classes, the weights, the population and the concurrency, with the file's kind word and SHA-256. The seed is any 64-bit number, in the file's seed list or not. The pattern is the cell's pattern of the seed over the fills, the file's classes and the file's weights. The limit is the clock's reading at the call and `KESTRIKE_CELL_LIMIT_S` seconds. The shape holds the pair the call was handed.
#[test]
fn given_takes_the_sizes_the_weights_the_population_and_the_concurrency_of_the_workload() {
    let inputs = Inputs::new("ebs").with("SEED", u64::MAX.to_string());
    // Two limits, so the limit read is the variable's and no fixed span.
    for limit_s in [7_200u64, 45] {
        let inputs = Inputs::new("ebs").with("LIMIT_S", limit_s.to_string());
        let before = clock_us().unwrap();
        let limit_us = given(&inputs.var(), pair()).unwrap().batch.limit_us;
        let after = clock_us().unwrap();
        let start = limit_us - limit_s * 1_000_000;
        assert!(
            before <= start && start <= after,
            "{limit_s}: {before} {start} {after}"
        );
    }
    let given = given(&inputs.var(), pair()).unwrap();
    let batch = &given.batch;
    assert_eq!(
        (batch.row, batch.pattern.keys, batch.hits),
        (Row::Hit, 8, Hits::Drawn(20))
    );
    assert_eq!((batch.pattern.seed, batch.count()), (u64::MAX, 20));
    let class = |metadata, body| Class { metadata, body };
    let classes = [class(64, 4096), class(256, 200_000)];
    assert_eq!(batch.shape.classes, classes);
    assert_eq!(batch.pattern.classes(), classes);
    let weighted = Pattern::new(u64::MAX, 8, classes.to_vec(), &[1, 3]).unwrap();
    assert_eq!(batch.pattern, weighted, "the file's weights");
    let shape = &batch.shape;
    assert_eq!((shape.keys, shape.concurrency, shape.bytes), (8, 2, BYTES));
    assert!(shape.cpus == Some(pair()) && shape.record.is_none());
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

/// The fills are the count the variable states, below the workload's population as well as at it: the batch holds them once, as its pattern's keys, its count follows them, and the shape holds the population. The pattern's classes follow the file's weights: a file whose first class weighs nothing gives every key the second class.
#[test]
fn the_fills_are_the_variable_s_and_the_shape_s_keys_the_population() {
    let fewer = Inputs::new("ebs").with("ROW", "fill").with("FILLS", "5");
    let fewer = given_of(fewer).unwrap();
    assert_eq!((fewer.count(), fewer.pattern.keys), (5, 5));
    assert_eq!(fewer.shape.keys, 8, "the population");
    let hit = given_of(Inputs::new("ebs").with("FILLS", "5")).unwrap();
    assert_eq!((hit.count(), hit.pattern.keys), (20, 5));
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
    given(&inputs.var(), pair()).map(|given| given.batch)
}

/// A pair handed to `given` is the pair of the shape that the checks ran on. The case runs `given` on a thread whose every read of its permitted CPUs fails, on two pairs that no thread read. Each call passes and returns a shape that holds the handed pair, so the plans behind `prefix` and `dry_checked` took their recovery CPUs from that pair: a plan of a shape with no pair reads the thread's permitted CPUs. The read fails under the cell's affinity filter, so the case holds the cell's premise first: on a host that refuses a seccomp filter it reports as not run.
#[test]
fn a_pair_handed_to_given_is_the_pair_of_the_shape_its_checks_ran_on() {
    if let Err(premise) = filter_premise(Duration::from_secs(60)) {
        eprintln!("skipped: {premise}");
        return;
    }
    let inputs = Inputs::new("ebs");
    let unread = || {
        let answer = unread_affinity();
        assert_eq!(answer, Some(libc::EINVAL), "premise: the filter's answer");
        let other = cpus_of(Ok(CpuSet::from_cpus(&[1, 2, 5]).unwrap()), Ok(2)).unwrap();
        for handed in [pair(), other] {
            let read = given(&inputs.var(), handed).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(read.batch.shape.cpus, Some(handed));
        }
        let behind = CpuSet::current().err().map(|error| error.kind());
        let refused = Some(std::io::ErrorKind::InvalidInput);
        assert_eq!(
            behind, refused,
            "premise: the filter stays behind the checks"
        );
    };
    on_a_thread(unread);
}

/// An input that is the entry at a name the state directory keeps is refused under any path name. A hard link of the workload file, and of the manifest, at a name of the cell's records or of this module's has the file's device and inode, and `given` names the variable whose file it is, though the file's own path stands in another directory under a name of its own. A hard link at a name the state directory does not keep, one at such a name that is no text, and a copy of the file at a kept name are no such entry, and the inputs pass. A symbolic link to the file at a kept name is no such entry either, but the fixed names at which a step of the run removes or replaces an entry, and the name of the run's own record, are looked up through any link: there the input is refused. At the name of another cycle's record, which the state directory keeps by its prefix, the link is followed by no gate and the input passes.
#[test]
fn an_input_that_is_the_entry_at_a_kept_state_name_is_refused_under_any_path() {
    let named = |short: &str, path: &Path| held_refusal(short, path).err();
    let kept = [
        "cell-record",
        "cell-samples",
        "cell-owner",
        "cell-unstopped",
        "cell-batch.batch-7.4",
        "cell-batch.batch-7.5",
    ];
    for name in kept {
        for short in ["WORKLOAD", "WC_MANIFEST"] {
            let inputs = Inputs::new("ebs");
            let file = inputs.dir().join("input");
            std::fs::copy(inputs.dir().join("workload.json"), &file).unwrap();
            let inputs = inputs.with(short, &file);
            assert!(
                given(&inputs.var(), pair()).is_ok(),
                "{name} {short}: no state yet"
            );
            std::fs::create_dir(inputs.state()).unwrap();
            assert!(
                given(&inputs.var(), pair()).is_ok(),
                "{name} {short}: no entry"
            );
            let entry = inputs.state().join(name);
            std::fs::hard_link(&file, &entry).unwrap();
            let refused = given(&inputs.var(), pair()).map(drop);
            assert_eq!(refused.err(), named(short, &file), "{name}: a hard link");
            std::fs::remove_file(&entry).unwrap();
            std::os::unix::fs::symlink(&file, &entry).unwrap();
            let linked = given(&inputs.var(), pair()).map(drop).err();
            let own = (name != "cell-batch.batch-7.5").then(|| named(short, &file));
            assert_eq!(linked, own.flatten(), "{name} {short}: a link to it");
            std::fs::remove_file(&entry).unwrap();
            std::fs::copy(&file, &entry).unwrap();
            assert!(
                given(&inputs.var(), pair()).is_ok(),
                "{name} {short}: a copy"
            );
            std::fs::hard_link(&file, inputs.state().join("notes")).unwrap();
            assert!(
                given(&inputs.var(), pair()).is_ok(),
                "{name} {short}: a free name"
            );
            let no_text = std::ffi::OsStr::from_bytes(b"notes\xff");
            std::fs::hard_link(&file, inputs.state().join(no_text)).unwrap();
            assert!(
                given(&inputs.var(), pair()).is_ok(),
                "{name} {short}: no text"
            );
            // The twin of the name that is no text: one that starts as this module's records do is kept by its bytes.
            let kept_bytes = std::ffi::OsStr::from_bytes(b"cell-batch.\xff");
            std::fs::hard_link(&file, inputs.state().join(kept_bytes)).unwrap();
            let refused = given(&inputs.var(), pair()).map(drop);
            assert_eq!(
                refused.err(),
                named(short, &file),
                "{name}: a kept name, no text"
            );
        }
    }
}

/// The three families of staging names beside `mappings.tmp` at which the acquisition of the owner lock sweeps a file: the authority record's, and a refused and an unconfirmed record's with a digest of 64 lowercase hexadecimal digits.
fn swept_names() -> [String; 3] {
    let digest = "0123456789abcdef".repeat(4);
    [
        "authority.tmp".to_owned(),
        format!("authority-refused-{digest}.tmp"),
        format!("authority-unconfirmed-{digest}.tmp"),
    ]
}

/// A state directory of `inputs` with a file at `name` that the owner lock's sweep removes: of the case's own user, with one link, mode 0600 and no byte. The directory has the mode the lock asks, and no lock of it is taken here. Returns the file's path.
fn swept_file(inputs: &Inputs, name: &str) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let state = inputs.state();
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let file = state.join(name);
    std::fs::write(&file, "").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o600)).unwrap();
    let meta = std::fs::symlink_metadata(&file).unwrap();
    let eligible = meta.is_file() && meta.uid() == own_euid() && meta.nlink() == 1;
    assert!(
        eligible && meta.len() == 0,
        "premise: a file the sweep takes"
    );
    file
}

/// A manifest at a staging name that the acquisition of the owner lock sweeps is refused by the first gate, ahead of the lock, and keeps its entry. The file stands in the state directory ahead of the gate, as one the sweep removes: of the case's own user, with one link and no byte, at `authority.tmp` and at a refused and an unconfirmed record's staging name. The first gate names the manifest's variable, and the entry stands with its inode and its bytes. The listing reserves the entry's device and inode as it does for the other kept names: a second name of the file outside the state directory is refused as well. A gate whose kept names left out the binder's rule of the swept staging names, which the cell's `owned` rule asks, would take the manifest, and the admission's lock would unlink it. The other side: a file of the same making at a name the binder's rule does not hold, the staging name of no owner record, a digest of 63 digits and the suffix in another case, which the sweep keeps, stands at a free name and passes.
#[test]
fn a_manifest_at_a_staging_name_that_the_owner_lock_sweeps_is_refused_at_the_first_gate() {
    use std::os::unix::fs::MetadataExt;
    for name in swept_names() {
        let inputs = Inputs::new("ebs");
        let file = swept_file(&inputs, &name);
        let stood = (inode(&file), std::fs::read(&file).unwrap());
        let inputs = inputs.with("WC_MANIFEST", &file);
        assert_eq!(first(&inputs), held_refusal("WC_MANIFEST", &file), "{name}");
        let stands = (inode(&file), std::fs::read(&file).unwrap());
        assert_eq!(stands, stood, "{name}: the entry stays");
        let links = std::fs::symlink_metadata(&file).unwrap().nlink();
        assert_eq!(links, 1, "{name}: the entry's one name");
        let second = inputs.dir().join("second-name");
        std::fs::hard_link(&file, &second).unwrap();
        let inputs = inputs.with("WC_MANIFEST", &second);
        assert_eq!(
            first(&inputs),
            held_refusal("WC_MANIFEST", &second),
            "{name}: reserved"
        );
    }
    let short = format!("authority-refused-{}.tmp", "0".repeat(63));
    for name in ["notes.tmp", short.as_str(), "authority.TMP"] {
        let inputs = Inputs::new("ebs");
        let file = swept_file(&inputs, name);
        let inputs = inputs.with("WC_MANIFEST", &file);
        assert_eq!(first(&inputs), Ok(()), "{name}: a free name");
    }
}

/// The control of the case above, in a fixture of its own in which no gate runs: the acquisition of the owner lock removes a file of the same making at each of the three staging names.
#[test]
fn the_owner_lock_s_acquisition_removes_a_file_at_a_staging_name_where_no_gate_ran() {
    for name in swept_names() {
        let inputs = Inputs::new("ebs");
        let file = swept_file(&inputs, &name);
        let (_lock, _) = locked(&inputs);
        let gone = std::fs::symlink_metadata(&file).map(drop);
        let gone = gone.map_err(|error| error.kind());
        assert_eq!(gone, Err(std::io::ErrorKind::NotFound), "{name}");
    }
}

/// An input must stand where the first gate reads it, so no input stands below a state directory that is yet to be made: a manifest named there, at a name the cell keeps or at a free one, is refused as a file that is absent. Once the directory stands, reached through a link above it, the manifest at a kept name of it is refused by that name and the one at a free name is taken.
#[test]
fn an_input_named_in_a_state_directory_stands_there_and_is_judged_by_its_name_in_it() {
    let named = |path: &Path| held_refusal("WC_MANIFEST", path).err();
    for (manifest, kept) in [("cell-samples", true), ("notes", false)] {
        let inputs = Inputs::new("ebs");
        let (real, link) = (inputs.dir().join("real"), inputs.dir().join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = real.join("state").join(manifest);
        let inputs = inputs
            .with("STATE", link.join("state"))
            .with("WC_MANIFEST", &file);
        let absent = given(&inputs.var(), pair()).map(drop);
        assert_eq!(absent.err(), named(&file), "{manifest}: absent");
        std::fs::create_dir(real.join("state")).unwrap();
        std::fs::write(&file, "{}").unwrap();
        let stands = given(&inputs.var(), pair()).map(drop);
        let refused = kept.then(|| named(&file)).flatten();
        assert_eq!(stands.err(), refused, "{manifest}: in the directory");
    }
}

/// The inputs are read again inside the admission's probe and once more behind the admission, each time against the directory the admission lock holds. `given` takes inputs whose state directory is yet to be made; a state directory that then stands at the path with a hard link of the workload file, or of the manifest, at a kept name is the one the lock is taken on, and `held_inputs` names the variable whose file it is. With the links gone it passes. Once another directory has taken the state directory's path, `held_inputs` still reads the directory the lock holds: a link at a kept name there is refused, and one in the directory at the path is not read.
#[test]
fn the_inputs_are_read_again_against_the_directory_the_lock_holds() {
    let inputs = Inputs::new("ebs");
    let (workload, manifest) = (inputs.dir().join("workload.json"), inputs.dir().join("wc"));
    let named = |short: &str| match short {
        "WORKLOAD" => held_refusal(short, &workload),
        _ => held_refusal(short, &manifest),
    };
    std::fs::write(&manifest, "{}").unwrap();
    let inputs = inputs.with("WC_MANIFEST", &manifest);
    assert!(
        !inputs.state().exists(),
        "the first gate lists no directory"
    );
    let given = given(&inputs.var(), pair()).unwrap();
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

/// The name of the run's record and each fixed name at which a step of the run removes or replaces an entry, with the staging name of each, are looked up in the state directory, and an input that one of them resolves to is refused at both gates, ahead of the retirement, with the input as it stood: the cell's record and samples, its identity record, its stop mark, the owner file and its scope, the mappings record, the handoff directory and the discard's name. So is an input that one of the soak store's three names, or the staging name of one, resolves to as a file. The case asks for no directory that folds case: a symbolic link stands in for the entry that such a directory stores under another spelling: the name's lookup resolves to the input's device and inode, and no entry that the directory lists at a reserved name has them, so the comparison of the listed entries passes the input. Each gate names the variable whose file it is, for the workload file and for the manifest, and the input keeps its inode and its bytes. The store's two markers and their staging names are not looked up: a link at one of them to the input is refused at neither gate. That is the limit the usage text states, and these rows change where the markers come to be looked up. A link there to a copy of the input, a link that leads to no file, and a link to the input at a free name or at the name of another cycle's record resolve to no input of the run, and the inputs pass.
#[test]
fn an_input_that_the_record_s_name_resolves_to_in_the_held_directory_is_refused() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let inputs = Inputs::new("ebs");
    let (workload, manifest) = (inputs.dir().join("workload.json"), inputs.dir().join("wc"));
    std::fs::write(&manifest, "{}").unwrap();
    let inputs = inputs.with("WC_MANIFEST", &manifest);
    let given = given(&inputs.var(), pair()).unwrap();
    let state = inputs.state();
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = binding::held_state(&lock);
    let record = "cell-batch.batch-7.4";
    let acted = [
        record,
        "cell-record",
        "cell-samples",
        "cell-identity",
        "cell-unstopped",
        "cell-owner",
        "cell-owner-scope",
        "mappings",
        "cell-release",
        "cell-discard",
        "soak-store",
        "soak-store.kept",
        "soak-store.removed",
    ];
    let markers = [
        "soak-store.retiring",
        "soak-store.retiring.tmp",
        "soak-store.keeping",
        "soak-store.keeping.tmp",
    ];
    let both = |at: &str| (first(&inputs), held_inputs(&given, &held), at.to_owned());
    let stood = |file: &Path| {
        let inode = std::fs::metadata(file).unwrap().ino();
        (inode, std::fs::read(file).unwrap())
    };
    let (copy, nowhere) = (inputs.dir().join("copy"), inputs.dir().join("nowhere"));
    for (short, file) in [("WORKLOAD", &workload), ("WC_MANIFEST", &manifest)] {
        let before = stood(file);
        std::fs::copy(file, &copy).unwrap();
        let staged = acted.map(|name| format!("{name}.tmp"));
        for name in acted
            .iter()
            .copied()
            .chain(staged.iter().map(String::as_str))
        {
            let entry = state.join(name);
            symlink(file, &entry).unwrap();
            let refused = (
                held_refusal(short, file),
                held_refusal(short, file),
                name.to_owned(),
            );
            assert_eq!(both(name), refused);
            assert_eq!(stood(file), before, "{short} at {name}: the input");
            std::fs::remove_file(&entry).unwrap();
            assert_eq!(both(name), (Ok(()), Ok(()), name.to_owned()), "no entry");
            for other in [&copy, &nowhere] {
                symlink(other, &entry).unwrap();
                let passed = (Ok(()), Ok(()), name.to_owned());
                assert_eq!(both(name), passed, "{other:?}");
                std::fs::remove_file(&entry).unwrap();
            }
        }
        for free in ["notes", "cell-batch.batch-7.5"] {
            let entry = state.join(free);
            symlink(file, &entry).unwrap();
            assert_eq!(held_inputs(&given, &held), Ok(()), "{short} at {free}");
            std::fs::remove_file(&entry).unwrap();
        }
        for marker in markers {
            let entry = state.join(marker);
            symlink(file, &entry).unwrap();
            let passed = (Ok(()), Ok(()), marker.to_owned());
            assert_eq!(both(marker), passed, "{short}: a marker is not looked up");
            std::fs::remove_file(&entry).unwrap();
        }
    }
}

/// The state directory of `inputs`, made with the mode the admission asks, under its owner lock, and the path of the lock's descriptor, by which the second gate lists the directory.
fn locked(inputs: &Inputs) -> (OwnerLock, PathBuf) {
    let state = inputs.state();
    if !state.is_dir() {
        std::fs::create_dir(&state).unwrap();
    }
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    let held = binding::held_state(&lock);
    (lock, held)
}

/// One of the inputs of a run: its variable's short name and the path it has beside the workload file. The first two are the paths [`Inputs::new`] gives; the third is the shape file of [`Inputs::shaped`], which a run names or not.
fn input(inputs: &Inputs, index: usize) -> (&'static str, PathBuf) {
    let (short, name) = [
        ("WORKLOAD", "workload.json"),
        ("WC_MANIFEST", "wc-manifest"),
        ("SHAPE", "shape.json"),
    ][index];
    (short, inputs.dir().join(name))
}

/// The second gate reports the rejected input as `KESTRIKE_CELL_{short}: {path}: {rule}`.
pub(super) fn held_refusal(short: &str, path: &Path) -> Result<(), String> {
    let rule = "a path that leads to the file the input check opened, by no entry the state directory keeps";
    Err(format!("KESTRIKE_CELL_{short}: {}: {rule}", path.display()))
}

/// What the first gate says of `inputs` as they stand.
fn first(inputs: &Inputs) -> Result<(), String> {
    given(&inputs.var(), pair()).map(drop)
}

/// What the second gate says of the file at `path`, as if the first gate had opened that file by that path for the variable `short`: `read` with the path and the file's device and inode in the input's place.
fn second(read: &Given, held: &Path, short: &str, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).unwrap();
    let (mut read, file) = (read.clone(), (meta.dev(), meta.ino()));
    match short {
        "WORKLOAD" => (read.workload, read.workload_file) = (path.to_owned(), file),
        _ => (read.base.wc_manifest, read.manifest_file) = (path.to_owned(), file),
    }
    held_inputs(&read, held)
}

/// An input is known at the second gate by the file the first gate opened, by device and inode, and no path name stands in for it. An input that is moved to the name of the run's record behind the first gate is refused at the second, where its old name is left absent and where another file of the same bytes stands there: the retirement would unlink the last name of the file that was read. The unchanged input passes, and so does the input put back at its name. The shape file a run names is held as the workload file and the manifest are.
#[test]
fn an_input_moved_to_the_record_s_name_behind_the_first_gate_is_refused_at_the_second() {
    for index in 0..3 {
        for replaced in [false, true] {
            let inputs = Inputs::new("ebs").shaped(EBS);
            let (short, path) = input(&inputs, index);
            let read = given(&inputs.var(), pair()).unwrap();
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: unchanged");
            let bytes = std::fs::read(&path).unwrap();
            let record = inputs.state().join("cell-batch.batch-7.4");
            std::fs::rename(&path, &record).unwrap();
            if replaced {
                std::fs::write(&path, &bytes).unwrap();
            }
            let moved = held_inputs(&read, &held);
            let refused = held_refusal(short, &path);
            assert_eq!(moved, refused, "{short}: another file {replaced}");
            std::fs::rename(&record, &path).unwrap();
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: put back");
        }
    }
}

/// An input stands as a regular file whose last name is no symbolic link, at both gates. An input that is absent, a directory at its name, and a symbolic link at its name are each refused by the first gate, and by the second where the name changed behind the first. The link leads to the very file that was read, moved to a free name beside it, so the file and its route are free and the link at the last name alone refuses it. The shape file a run names is held as the workload file and the manifest are.
#[test]
fn an_input_that_is_absent_no_regular_file_or_a_link_at_its_last_name_is_refused_at_both_gates() {
    for index in 0..3 {
        for change in ["absent", "a directory", "a link"] {
            let inputs = Inputs::new("ebs").shaped(EBS);
            let (short, path) = input(&inputs, index);
            let read = given(&inputs.var(), pair()).unwrap();
            let (_lock, held) = locked(&inputs);
            let aside = inputs.dir().join("aside");
            std::fs::rename(&path, &aside).unwrap();
            match change {
                "a directory" => std::fs::create_dir(&path).unwrap(),
                "a link" => std::os::unix::fs::symlink(&aside, &path).unwrap(),
                _ => {}
            }
            let refused = held_refusal(short, &path);
            assert_eq!(held_inputs(&read, &held), refused, "{change}");
            assert_eq!(first(&inputs), refused, "{change}: a fresh given");
        }
    }
}

/// Both gates refuse the same routes. An input that is moved into the soak store behind the first gate, with a symbolic link to it left at its old name, is refused at the second gate as a fresh `given` refuses it. So is an input whose directory is replaced, behind the first gate, by a link to a directory of the store that holds the file by then: its path still leads to the file that was read, through a name the state directory keeps. The shape file a run names is held as the workload file and the manifest are.
#[test]
fn an_input_moved_into_the_store_with_a_link_at_its_old_name_is_refused_at_both_gates() {
    use std::os::unix::fs::symlink;
    for index in 0..3 {
        for above in [false, true] {
            let inputs = Inputs::new("ebs").shaped(EBS);
            let (short, plain) = input(&inputs, index);
            let dir = inputs.dir().join("in");
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("input");
            std::fs::rename(&plain, &path).unwrap();
            let inputs = inputs.with(short, &path);
            let read = given(&inputs.var(), pair()).unwrap();
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: unchanged");
            let nested = inputs.state().join("soak-store").join("nested");
            std::fs::create_dir_all(&nested).unwrap();
            std::fs::rename(&path, nested.join("input")).unwrap();
            match above {
                false => symlink(nested.join("input"), &path).unwrap(),
                true => {
                    std::fs::remove_dir(&dir).unwrap();
                    symlink(&nested, &dir).unwrap();
                }
            }
            let again = held_inputs(&read, &held);
            let refused = held_refusal(short, &path);
            assert_eq!(again, refused, "{short}: a link above it {above}");
            let fresh = first(&inputs);
            assert_eq!(fresh, refused, "{short}: a fresh given {above}");
        }
    }
}

/// A free entry of the state directory is judged by its name and is never resolved, so a symbolic link there whose target is absent is no entry the directory keeps. The link `notes` names `inputs` beside itself, and no `inputs` stands in the state directory. A hard link of that link in the scratch directory names `inputs` beside itself there, which holds the workload file: the file reached through it passes both gates, though the link on its route has the device and inode of an entry of the state directory.
#[test]
fn a_free_link_to_an_absent_target_is_followed_by_neither_gate() {
    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let notes = inputs.state().join("notes");
    std::os::unix::fs::symlink("inputs", &notes).unwrap();
    let dangling = std::fs::metadata(&notes).unwrap_err();
    assert_eq!(dangling.kind(), std::io::ErrorKind::NotFound);
    let beside = inputs.dir().join("inputs");
    std::fs::create_dir(&beside).unwrap();
    std::fs::copy(inputs.dir().join("workload.json"), beside.join("input")).unwrap();
    let route = inputs.dir().join("route");
    std::fs::hard_link(&notes, &route).unwrap();
    assert_eq!(inode(&route), inode(&notes), "one link under two names");
    let inputs = inputs.with("WORKLOAD", route.join("input"));
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(&inputs);
    assert_eq!(held_inputs(&read, &held), Ok(()));
}

/// The inode of the entry at `path`, read with no link followed.
fn inode(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).unwrap().ino()
}

/// An entry of the state directory is reserved by the device and inode that the listing took of it, whatever stands at its name later in the scan. The workload file has a hard link at `cell-record`. Once the listing has taken that entry, a link to a free file is put at the name in its place, so a second look at the name would find an entry that is not the input: both gates still refuse the input, by the identity the listing took.
#[test]
fn an_entry_replaced_at_a_kept_name_during_the_scan_is_reserved_by_the_identity_the_listing_took() {
    let inputs = Inputs::new("ebs");
    let workload = inputs.dir().join("workload.json");
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(&inputs);
    let entry = inputs.state().join("cell-record");
    let (free, link) = (inputs.dir().join("free"), inputs.dir().join("link"));
    std::fs::write(&free, "a free file").unwrap();
    for gate in ["the first gate", "the second gate"] {
        std::fs::hard_link(&workload, &entry).unwrap();
        std::os::unix::fs::symlink(&free, &link).unwrap();
        let (from, to) = (link.clone(), entry.clone());
        let put = move |name: &OsStr| {
            if name == "cell-record" && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        };
        kept::LISTED.set(Some(Box::new(put)));
        let (refused, expected) = match gate {
            "the first gate" => (first(&inputs), held_refusal("WORKLOAD", &workload)),
            _ => (
                held_inputs(&read, &held),
                held_refusal("WORKLOAD", &workload),
            ),
        };
        kept::LISTED.set(None);
        assert_eq!(refused, expected, "{gate}");
        let replaced = std::fs::symlink_metadata(&entry).unwrap();
        assert!(replaced.is_symlink(), "{gate}: the link took the name");
        std::fs::remove_file(&entry).unwrap();
        assert_eq!(held_inputs(&read, &held), Ok(()), "{gate}: no entry");
    }
}

/// A kept entry that is gone when the listing reads it refuses the state directory at both gates. Inside the listing, ahead of the read of an entry's device and inode, the entry is moved out of the state directory, as an entry moved aside inside the scan and put back behind it would be: such an entry would stand unreserved behind a listing that went on past it. At a name the cell keeps, and at the soak store's, each gate refuses the state directory under its variable, as one that cannot be listed. At a free name the entry that is gone is no entry, and both gates pass.
#[test]
fn a_kept_entry_that_is_gone_at_its_read_refuses_the_listing_at_both_gates() {
    let inputs = Inputs::new("ebs");
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(&inputs);
    let aside = inputs.dir().join("aside");
    let state = inputs.state();
    let unlisted = format!(
        "KESTRIKE_CELL_STATE: the state directory {}: it cannot be listed: NotFound",
        state.display()
    );
    for (name, kept) in [
        ("cell-record", true),
        ("soak-store", true),
        ("notes", false),
    ] {
        let entry = state.join(name);
        for gate in ["the first gate", "the second gate"] {
            std::fs::write(&entry, "an entry").unwrap();
            let (from, to) = (entry.clone(), aside.clone());
            let moved = move |listed: &OsStr| {
                if listed == name {
                    std::fs::rename(&from, &to).unwrap();
                }
            };
            kept::READING.set(Some(Box::new(moved)));
            let said = match gate {
                "the first gate" => first(&inputs),
                _ => held_inputs(&read, &held),
            };
            kept::READING.set(None);
            assert!(!entry.exists(), "premise: {name} is gone at {gate}");
            let asked = match kept {
                true => Err(unlisted.clone()),
                false => Ok(()),
            };
            assert_eq!(said, asked, "{name} at {gate}");
            std::fs::remove_file(&aside).unwrap();
        }
    }
}

/// The entries below a directory that the state directory keeps are reserved with it, each read with no link followed. A hard link of the soak store's `watermark`, of a file three directories deep in a kept store, and of a file of the handoff directory, each in the scratch directory under a name of its own, is refused as an input at both gates, as a hard link of `cell-record` is. A hard link of a file at a free name of the state directory, and of a file below a free directory there, passes both.
#[test]
fn a_hard_link_of_a_file_below_a_kept_directory_is_refused_at_both_gates() {
    let rows = [
        ("soak-store/watermark", true),
        ("soak-store.kept.3/a/b/record", true),
        ("cell-release/claim", true),
        ("cell-record", true),
        ("notes", false),
        ("shelf/watermark", false),
    ];
    for (entry, kept) in rows {
        for index in 0..2 {
            let inputs = Inputs::new("ebs");
            let (short, path) = input(&inputs, index);
            let read = given(&inputs.var(), pair()).unwrap();
            let (_lock, held) = locked(&inputs);
            let linked = inputs.state().join(entry);
            std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
            std::fs::hard_link(&path, &linked).unwrap();
            let (again, fresh) = match kept {
                true => (held_refusal(short, &path), held_refusal(short, &path)),
                false => (Ok(()), Ok(())),
            };
            assert_eq!(held_inputs(&read, &held), again, "{entry} {short}");
            assert_eq!(first(&inputs), fresh, "{entry} {short}: given");
        }
    }
}

/// The soak store's three names, each also under the suffix `.tmp`, are looked up in the state directory, and an input below a directory that one of them resolves to is refused at both gates, under the input's own variable and with the input's inode and bytes as they stood. The case asks for no directory that folds case: a symbolic link at the store's name stands in for the directory that a state directory that folds case stores under another spelling: the link names a directory outside the state directory that holds the input, no name of the input's own route is a kept one, and the listing reserves the link and not the directory it names. With no entry at the name the input passes both gates.
#[test]
fn an_input_below_a_directory_that_a_store_s_name_resolves_to_is_refused_at_both_gates() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let stores = [
        "soak-store",
        "soak-store.tmp",
        "soak-store.kept",
        "soak-store.kept.tmp",
        "soak-store.removed",
        "soak-store.removed.tmp",
    ];
    for index in 0..2 {
        let inputs = Inputs::new("ebs");
        let (short, plain) = input(&inputs, index);
        let outside = inputs.dir().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let path = outside.join("input");
        std::fs::rename(&plain, &path).unwrap();
        let inputs = inputs.with(short, &path);
        let read = given(&inputs.var(), pair()).unwrap();
        let (_lock, held) = locked(&inputs);
        let both = || (first(&inputs), held_inputs(&read, &held));
        let stood = || {
            let inode = std::fs::metadata(&path).unwrap().ino();
            (inode, std::fs::read(&path).unwrap())
        };
        let before = stood();
        for name in stores {
            assert_eq!(both(), (Ok(()), Ok(())), "{short} at {name}: no entry");
            let entry = inputs.state().join(name);
            symlink(&outside, &entry).unwrap();
            let refused = (held_refusal(short, &path), held_refusal(short, &path));
            assert_eq!(both(), refused, "{short} at {name}");
            assert_eq!(stood(), before, "{short} at {name}: the input");
            std::fs::remove_file(&entry).unwrap();
        }
    }
}

/// The entries below a directory that one of the store's names resolves to are reserved with it, as those below a kept directory that the state directory lists. An input that is a hard link of a file below that directory, one level below it and three, is refused at both gates, though the input stands at a name of its own in the scratch directory and its route does not pass the directory. A gate that reserved the device and inode of the directory alone would take that input. Ahead of the link at the store's name the input passes both gates, also while a fixed name of the state directory, the handoff directory's, resolves to the same directory: the lookup of a fixed name reserves the one entry it resolves to and nothing below it. With both links in place the input is refused: a directory that a store's name resolves to is listed unless that same mount view of it was listed in full by then, whatever the lookup of a fixed name reserved of it by its device and inode.
#[test]
fn a_hard_link_of_a_file_below_a_directory_that_a_store_s_name_resolves_to_is_refused_at_both_gates()
 {
    for name in ["soak-store", "soak-store.kept.tmp", "soak-store.removed"] {
        for below in ["watermark", "a/b/record"] {
            for index in 0..2 {
                let inputs = Inputs::new("ebs");
                let (short, path) = input(&inputs, index);
                let read = given(&inputs.var(), pair()).unwrap();
                let (_lock, held) = locked(&inputs);
                let outside = inputs.dir().join("outside");
                let linked = outside.join(below);
                std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
                std::fs::hard_link(&path, &linked).unwrap();
                let both = || (first(&inputs), held_inputs(&read, &held));
                let at = format!("{short} at {below} below {name}");
                assert_eq!(both(), (Ok(()), Ok(())), "{at}: no entry at the name");
                let fixed = inputs.state().join("cell-release");
                std::os::unix::fs::symlink(&outside, &fixed).unwrap();
                assert_eq!(both(), (Ok(()), Ok(())), "{at}: a fixed name alone");
                std::os::unix::fs::symlink(&outside, inputs.state().join(name)).unwrap();
                assert_eq!(
                    both(),
                    (held_refusal(short, &path), held_refusal(short, &path)),
                    "{at}: both"
                );
                std::fs::remove_file(&fixed).unwrap();
                assert_eq!(
                    both(),
                    (held_refusal(short, &path), held_refusal(short, &path)),
                    "{at}"
                );
            }
        }
    }
}

/// A store's name that resolves to the state directory itself has that directory listed in full. The state directory's own first listing keeps the entries of a kept name alone, so it is no full listing of the directory: an input that is a second name of a file at a free name of the state directory passes both gates until one of the store's names resolves to the state directory, by a link to it, and is refused at both from then on. A listing that took the state directory for listed by its own first pass would still pass the input.
#[test]
fn a_store_s_name_that_resolves_to_the_state_directory_has_it_listed_in_full() {
    for index in 0..2 {
        let inputs = Inputs::new("ebs");
        let (short, path) = input(&inputs, index);
        let read = given(&inputs.var(), pair()).unwrap();
        let (_lock, held) = locked(&inputs);
        std::fs::hard_link(&path, inputs.state().join("notes")).unwrap();
        let both = || (first(&inputs), held_inputs(&read, &held));
        assert_eq!(both(), (Ok(()), Ok(())), "{short}: a free name");
        std::os::unix::fs::symlink(".", inputs.state().join("soak-store.kept")).unwrap();
        assert_eq!(
            both(),
            (held_refusal(short, &path), held_refusal(short, &path)),
            "{short}"
        );
    }
}

/// A name that differs from one of the store's names in the case of the part ahead of its first dot, the prefix the state directory keeps the store's names by, is another name where the directory folds no case: the state directory keeps no entry of it, and no lookup of a store's name resolves to it. An input below a directory of such a name in the state directory passes both gates, for a spelling of each of the store's three names. A gate that compared names with their case folded, or that reserved every directory of the state directory, would refuse it. A name that differs behind that prefix alone is still a kept one.
#[test]
fn an_input_below_a_directory_named_as_a_store_in_another_case_passes_both_gates() {
    let spelled = [
        ("Soak-Store", "soak-store"),
        ("SOAK-STORE.kept", "soak-store.kept"),
        ("Soak-store.removed", "soak-store.removed"),
    ];
    for (other, store) in spelled {
        assert!(other.eq_ignore_ascii_case(store) && other != store);
        for index in 0..2 {
            let inputs = Inputs::new("ebs");
            let (short, plain) = input(&inputs, index);
            let dir = inputs.state().join(other);
            std::fs::create_dir_all(&dir).unwrap();
            let folds = inputs.state().join(store).exists();
            assert!(!folds, "premise: the scratch directory folds no case");
            let path = dir.join("input");
            std::fs::rename(&plain, &path).unwrap();
            let inputs = inputs.with(short, &path);
            let read = given(&inputs.var(), pair())
                .unwrap_or_else(|why| panic!("{short} below {other}: given: {why}"));
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short} below {other}");
        }
    }
}

/// A listing that does not end inside its bounds refuses the state directory at both gates, in words that name the directory and the bound it passes. A kept tree of `DEPTH` levels of directories, 4, is listed, and one level more is refused; `ENTRIES` entries, 4096, the state directory's own and those below a directory it keeps, are listed, and one more is refused. A free directory is not listed, whatever it holds. Both bounds hold in the same way for a tree that stands outside the state directory and that one of the store's names resolves to, through a symbolic link at the kept store's name: the resolved directory is the first of the four levels, and the entries below it count with the state directory's own against the one bound.
#[test]
fn a_state_directory_whose_listing_passes_its_bounds_is_refused_at_both_gates() {
    assert_eq!((kept::DEPTH, kept::ENTRIES), (4, 4096));
    for resolved in [false, true] {
        bounds_hold(resolved);
    }
}

/// The rows of the bounds' case over one store: the directory at the live store's name, or, with `resolved`, a directory outside the state directory that the kept store's name resolves to.
fn bounds_hold(resolved: bool) {
    let at = if resolved {
        "a resolved store"
    } else {
        "the store"
    };
    let inputs = Inputs::new("ebs");
    let state = inputs.state();
    let refused = |bound: &str| {
        let state = state.display();
        Err(format!(
            "KESTRIKE_CELL_STATE: the state directory {state}: {bound}"
        ))
    };
    let deep = || refused("a directory it keeps holds more than 4 levels of directories");
    let many = || {
        refused("it holds more than 4096 entries, its own and those below the directories it keeps")
    };
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(&inputs);
    let store = match resolved {
        false => inputs.state().join("soak-store"),
        true => {
            let outside = inputs.dir().join("outside");
            std::os::unix::fs::symlink(&outside, inputs.state().join("soak-store.kept")).unwrap();
            outside
        }
    };
    let mut deepest = store.clone();
    for _ in 1..kept::DEPTH {
        deepest.push("level");
    }
    std::fs::create_dir_all(&deepest).unwrap();
    std::fs::write(deepest.join("record"), "a record").unwrap();
    assert_eq!(held_inputs(&read, &held), Ok(()), "{at}: the deepest level");
    assert_eq!(first(&inputs), Ok(()), "{at}: the deepest level: given");
    std::fs::create_dir(deepest.join("level")).unwrap();
    assert_eq!(held_inputs(&read, &held), deep(), "{at}: a level more");
    assert_eq!(first(&inputs), deep(), "{at}: a level more: given");
    std::fs::remove_dir(deepest.join("level")).unwrap();

    let free = inputs.state().join("notes");
    std::fs::create_dir(&free).unwrap();
    for index in 0..8 {
        std::fs::write(free.join(index.to_string()), "a note").unwrap();
    }
    let count = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    let listed = count(&inputs.state()) + count(&store) + (kept::DEPTH - 1);
    for index in listed..kept::ENTRIES {
        std::fs::write(store.join(format!("record-{index}")), "").unwrap();
    }
    assert_eq!(held_inputs(&read, &held), Ok(()), "{at}: the most entries");
    assert_eq!(first(&inputs), Ok(()), "{at}: the most entries: given");
    std::fs::write(store.join("one-more"), "").unwrap();
    assert_eq!(held_inputs(&read, &held), many(), "{at}: an entry more");
    assert_eq!(first(&inputs), many(), "{at}: an entry more: given");
    std::fs::remove_file(store.join("one-more")).unwrap();
    std::fs::write(inputs.state().join("a-free-file"), "").unwrap();
    assert_eq!(held_inputs(&read, &held), many(), "{at}: a free entry more");
}

/// Every route to a file below a kept name is refused at both gates, the one that spells the name out and the one through a hard link of the link at that name. `notes` is a symbolic link of the state directory to a directory outside it, and `route` is a hard link of that link in the scratch directory. The input below `route` passes both gates while the link stands at the free name. Once the link is renamed to `cell-samples`, the input below `route` is refused by both: the link on its route has the device and inode of an entry the state directory keeps, though no name of the route is a kept one and the file is no kept entry. The input spelled out below `cell-samples` in the state directory is refused by both as well.
#[test]
fn a_file_below_a_hard_link_of_the_link_at_a_kept_name_is_refused_at_both_gates() {
    for index in 0..2 {
        let inputs = Inputs::new("ebs");
        let (short, plain) = input(&inputs, index);
        let outside = inputs.dir().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::rename(&plain, outside.join("input")).unwrap();
        std::fs::create_dir(inputs.state()).unwrap();
        let (notes, route) = (inputs.state().join("notes"), inputs.dir().join("route"));
        std::os::unix::fs::symlink(&outside, &notes).unwrap();
        std::fs::hard_link(&notes, &route).unwrap();
        assert_eq!(inode(&route), inode(&notes), "one link under two names");
        let inputs = inputs.with(short, route.join("input"));
        let read = given(&inputs.var(), pair()).unwrap();
        let (_lock, held) = locked(&inputs);
        assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: a free link");
        let samples = inputs.state().join("cell-samples");
        std::fs::rename(&notes, &samples).unwrap();
        let refused = held_refusal(short, &route.join("input"));
        assert_eq!(held_inputs(&read, &held), refused, "{short}");
        assert_eq!(first(&inputs), refused, "{short}: given");
        let spelled = samples.join("input");
        let again = second(&read, &held, short, &spelled);
        let refused = held_refusal(short, &spelled);
        assert_eq!(again, refused, "{short}: spelled out");
        let inputs = inputs.with(short, &spelled);
        assert_eq!(first(&inputs), refused, "{short}: spelled out: given");
    }
}

/// An input that stands in the state directory at a free name passes both gates: a route that enters the state directory is judged there by its next name, and goes on along its own walk. A file below a free directory of the state directory passes, and so does a file reached through a free link there that names a directory beside the state directory by its parent.
#[test]
fn an_input_at_a_free_name_of_the_state_directory_passes_both_gates() {
    for index in 0..2 {
        for through in ["notes", "shelf"] {
            let inputs = Inputs::new("ebs");
            let (short, plain) = input(&inputs, index);
            let state = inputs.state();
            std::fs::create_dir(&state).unwrap();
            let beside = inputs.dir().join("inputs");
            std::fs::create_dir(&beside).unwrap();
            std::fs::create_dir(state.join("notes")).unwrap();
            std::os::unix::fs::symlink("../inputs", state.join("shelf")).unwrap();
            let path = state.join(through).join("input");
            std::fs::rename(&plain, &path).unwrap();
            let inputs = inputs.with(short, &path);
            let read = given(&inputs.var(), pair()).unwrap();
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short} {through}");
        }
    }
}

/// A parent component in an input's own path is walked by the held directory's parent, and the route is judged by the entries it reaches. An input spelled below a directory beside it and back passes both gates. An input spelled below a free directory of the state directory and back to a kept name there, where a hard link of it stands, is refused at both, as the kept name's own spelling is.
#[test]
fn an_input_spelled_with_a_parent_component_is_judged_by_the_route_it_walks() {
    for index in 0..2 {
        let inputs = Inputs::new("ebs");
        let (short, path) = input(&inputs, index);
        let read = given(&inputs.var(), pair()).unwrap();
        let (_lock, held) = locked(&inputs);
        let (state, beside) = (inputs.state(), inputs.dir().join("beside"));
        for made in [&beside, &state.join("notes")] {
            std::fs::create_dir(made).unwrap();
        }
        let back = beside.join("..").join(path.file_name().unwrap());
        assert_eq!(second(&read, &held, short, &back), Ok(()), "{short}");
        let inputs = inputs.with(short, &back);
        assert_eq!(first(&inputs), Ok(()), "{short}: given");
        std::fs::hard_link(&path, state.join("cell-record")).unwrap();
        let kept = state.join("notes").join("..").join("cell-record");
        let again = second(&read, &held, short, &kept);
        let refused = held_refusal(short, &kept);
        assert_eq!(again, refused, "{short}: back to a kept name");
        let inputs = inputs.with(short, &kept);
        assert_eq!(first(&inputs), refused, "{short}: given");
    }
}

/// A directory that is renamed onto the state path with an input in it is the one the second gate reads. The state directory is yet to be made at the first gate, which takes an input at the name `cell-record` of another directory, since no state directory keeps that name yet. That directory then takes the state path. The second gate refuses the input, whose path is gone, and refuses it as well where a link at the directory's old name leads to the state directory: the route then takes a kept name there.
#[test]
fn a_directory_renamed_onto_the_state_path_with_an_input_in_it_is_refused_at_the_second_gate() {
    for index in 0..2 {
        for linked in [false, true] {
            let inputs = Inputs::new("ebs");
            let (short, plain) = input(&inputs, index);
            let made = inputs.dir().join("made");
            std::fs::create_dir(&made).unwrap();
            let path = made.join("cell-record");
            std::fs::rename(&plain, &path).unwrap();
            let inputs = inputs.with(short, &path);
            assert!(!inputs.state().exists(), "premise: no state directory");
            let read = given(&inputs.var(), pair()).expect("the first gate");
            std::fs::rename(&made, inputs.state()).unwrap();
            if linked {
                std::os::unix::fs::symlink(inputs.state(), &made).unwrap();
            }
            let (_lock, held) = locked(&inputs);
            let again = held_inputs(&read, &held);
            let refused = held_refusal(short, &path);
            assert_eq!(again, refused, "{short}: a link left: {linked}");
            assert_eq!(first(&inputs), refused, "{short}: a fresh given");
        }
    }
}

/// A kept directory that another directory replaces inside the listing refuses the state directory at both gates. Once the listing has taken the soak store's entry, the store is moved aside and another directory stands at its name, so the directory the listing would descend is not the entry it reserved: each gate refuses the state directory under its variable, as one that cannot be listed. A lookup that fails otherwise than on an absent name refuses it the same way: a link at `cell-record` that leads to itself is the kind of that lookup's error at both gates.
#[test]
fn a_kept_directory_replaced_inside_the_listing_refuses_the_state_directory_at_both_gates() {
    let inputs = Inputs::new("ebs");
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(&inputs);
    let (state, aside) = (inputs.state(), inputs.dir().join("aside"));
    let store = state.join("soak-store");
    let unlisted = |kind: &str| {
        let state = state.display();
        Err(format!(
            "KESTRIKE_CELL_STATE: the state directory {state}: it cannot be listed: {kind}"
        ))
    };
    let looped = state.join("cell-record");
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    assert_eq!(
        first(&inputs),
        unlisted("FilesystemLoop"),
        "a lookup's error"
    );
    let again = held_inputs(&read, &held);
    assert_eq!(again, unlisted("FilesystemLoop"), "a lookup's error");
    std::fs::remove_file(&looped).unwrap();
    for gate in ["the first gate", "the second gate"] {
        std::fs::create_dir(&store).unwrap();
        let (from, to) = (store.clone(), aside.clone());
        let replaced = move |listed: &OsStr| {
            if listed == "soak-store" && !to.exists() {
                std::fs::rename(&from, &to).unwrap();
                std::fs::create_dir(&from).unwrap();
            }
        };
        kept::LISTED.set(Some(Box::new(replaced)));
        let said = match gate {
            "the first gate" => first(&inputs),
            _ => held_inputs(&read, &held),
        };
        kept::LISTED.set(None);
        assert_eq!(said, unlisted("InvalidData"), "{gate}");
        for left in [&store, &aside] {
            std::fs::remove_dir(left).unwrap();
        }
        assert_eq!(held_inputs(&read, &held), Ok(()), "{gate}: no store");
    }
}

/// The exit code of the mount case's copy where a bind behind the first is refused.
const LATER_BIND: i32 = 40;

/// The exit code of the mount case's copy for the first row that does not hold: this base and the row's place, which counts 2 for each row of the table ahead of it, over the workload file's rows and then the manifest's, and 1 more where the first gate held the row and the second did not. The copy's output is the case's captured one and ends with the copy, so the code carries the row.
const ROW: i32 = 50;

/// The rows of the mount case's table.
const ROWS: i32 = 10;

/// The body of the case below, in a forked copy of the case's child, over the scratch directory of `inputs`. The copy makes the state directory with its kept and free entries and the places of its second mounts, takes a user and mount namespace of its own through the crate's fixture, binds the directories there and holds each row at both gates. It exits with the fixture's code where the namespace refuses the first bind, with [`LATER_BIND`] where a bind behind the first is refused, since a namespace that binds one directory binds the others, with 0 where every row holds, and with [`ROW`] and the place of the first row that does not. The mounts end with the copy, so the case's child removes the scratch directory behind it.
fn inputs_through_second_mounts(inputs: &Inputs) -> i32 {
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    let (state, file) = (inputs.state(), inputs.dir().join("workload.json"));
    let (alias, store) = (inputs.dir().join("alias"), inputs.dir().join("store"));
    let elsewhere = inputs.dir().join("elsewhere");
    let (view, cover) = (elsewhere.join("view"), inputs.dir().join("cover"));
    let release = state.join("cell-release");
    for dir in [
        &state,
        &state.join("soak-store"),
        &state.join("notes"),
        &release,
        &alias,
        &store,
        &elsewhere,
        &view,
        &elsewhere.join("inputs"),
        &cover,
    ] {
        std::fs::create_dir(dir).unwrap();
    }
    let entries = [
        "cell-record",
        "soak-store/record",
        "notes/workload.json",
        "cell-release/claim",
    ];
    for entry in entries {
        std::fs::copy(&file, state.join(entry)).unwrap();
    }
    std::fs::copy(&file, elsewhere.join("inputs/workload.json")).unwrap();
    let outside = inputs.dir().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::copy(&file, outside.join("workload.json")).unwrap();
    std::os::unix::fs::symlink(&outside, state.join("cell-samples")).unwrap();
    // `shelf` names `inputs` beside the directory it is reached in: beside the second mount that holds the file, and beside the state directory's own path nothing.
    std::os::unix::fs::symlink("../inputs", state.join("shelf")).unwrap();
    assert!(!inputs.dir().join("inputs").exists());
    let route = inputs.dir().join("route");
    std::os::unix::fs::symlink(alias.join("cell-samples"), &route).unwrap();
    let mut fresh: Vec<Inputs> = (0..2 * ROWS).map(|_| Inputs::new("ebs")).collect();
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    if let Err(refused) = mount_code(&state, &alias, c"", libc::MS_BIND) {
        return refused;
    }
    // The cover hides the handoff directory in the state directory's own mount alone: under the second mounts the entry at the kept name is the covered directory, which the listing does not read.
    let later = [
        (state.join("soak-store"), &store),
        (state.clone(), &view),
        (cover, &release),
    ];
    for (from, over) in &later {
        if mount_code(from, over, c"", libc::MS_BIND).is_err() {
            return LATER_BIND;
        }
    }

    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(inputs);
    let rows = [
        (alias.join("cell-record"), true, "a kept name"),
        (
            alias.join("soak-store/record"),
            true,
            "below a kept directory",
        ),
        (store.join("record"), true, "a kept directory"),
        (
            alias.join("cell-samples/workload.json"),
            true,
            "below a link at a kept name",
        ),
        (
            route.join("workload.json"),
            true,
            "below a link to the link at a kept name",
        ),
        (
            alias.join("cell-release/claim"),
            true,
            "below a kept name whose entry the listing does not read",
        ),
        (
            view.join("cell-record"),
            true,
            "a kept name beside a free link",
        ),
        (alias.join("notes/workload.json"), false, "free"),
        (
            view.join("shelf/workload.json"),
            false,
            "through a free link by its parent",
        ),
        (
            elsewhere.join("inputs/workload.json"),
            false,
            "the same file by its own path",
        ),
    ];
    let mut place = ROW;
    for short in ["WORKLOAD", "WC_MANIFEST"] {
        for (path, kept, _) in &rows {
            let (expected, again) = match kept {
                true => (held_refusal(short, path), held_refusal(short, path)),
                false => (Ok(()), Ok(())),
            };
            let fresh = fresh.pop().expect("one for each row of each input");
            let fresh = fresh.with("STATE", &state).with(short, path);
            if first(&fresh) != expected {
                return place;
            }
            if second(&read, &held, short, path) != again {
                return place + 1;
            }
            place += 2;
        }
    }
    0
}

/// An input that is reached through a second mount is refused at both gates where the state directory keeps it, though no name of its path as spelled is a kept one: at a kept name through a second mount of the state directory, below a directory the cell keeps through that mount, and below a second mount of such a directory itself. A file below a link that stands at a kept name is refused through the second mount, spelled out and through a link that names that link there: no entry the directory keeps has the file's device and inode, and the name its route takes in the state directory judges it. The name alone judges a file below the handoff directory as the second mount shows it, where a mount covers that directory in the state directory's own mount and the listing reads the cover. A file at a free name through the second mount passes both gates, and so does a file reached there through a free link that names a directory by its parent, which leads nowhere from the state directory's own path.
///
/// The case takes the crate's road for a case that mounts. Its body runs in a one-case child through the mount fixture's `run_body`, and binds the directories in a forked copy that takes a user and mount namespace of its own. Where the namespace refuses the first bind the case reports `not run` through the fixture, which fails it where the run requires the body; a bind behind the first that is refused fails the case, and so does a row that does not hold. A host that refuses the user namespace itself fails the case at its own last arm, with the words `the copy exited 3`: the fixture's `in_a_copy` hands back the copy's exit code alone. The case is not in the lane's list of the cases that mount, whose count the lane's reader holds: a run under the lane's hold, which grants no mount, passes the case through its `not run` path, and only a run outside the hold with `KESTRIKE_REQUIRE_BODY` set shows the line `body ran`. The case joins that list with the cell's own second-mount cases, in one change of the list's count.
#[test]
fn an_input_reached_through_a_second_mount_is_refused_where_the_state_directory_keeps_it() {
    run_body(
        "storage::device::spdk::hardware_tests::batch::given_tests::an_input_reached_through_a_second_mount_is_refused_where_the_state_directory_keeps_it",
        Duration::from_secs(60),
        || {
            let inputs = Inputs::new("ebs");
            let outcome = in_a_copy(|| inputs_through_second_mounts(&inputs));
            drop(inputs);
            match outcome {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                MOUNT_FAILED => {
                    panic!("premise: the first bind fails with an error other than a refusal")
                }
                LATER_BIND => panic!("a bind behind the first is refused"),
                code if (ROW..ROW + 4 * ROWS).contains(&code) => {
                    let place = code - ROW;
                    let (input, row, gate) = (place / (2 * ROWS), place / 2 % ROWS, place % 2 + 1);
                    panic!(
                        "input {input}, row {row} of the table, gate {gate}: the row does not hold"
                    )
                }
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

/// The exit code of the views case's copy where its two views of the store do not stand as the case needs them: equal in device and inode, distinct in mount ID, the file shown through the second alone.
const VIEWS: i32 = 41;

/// The exit code of the views case's copy for the first check that does not hold: this base and the check's place. A place counts the workload file's checks and then the manifest's, six for each input: the input ahead of the second store name, the input behind it and the unrelated input behind it, each at the first gate and then at the second.
const VIEW_ROW: i32 = 110;

/// The body of the case below, in a forked copy of the case's child, over the scratch directory of `inputs`. The copy makes the state directory with its soak store, a directory `below` in the store with one file, and an input outside the store that is a second name of that file; it takes a user and mount namespace of its own through the crate's fixture, covers `below` in the store's own mount with another directory, and binds the store a second time, without its mounts, at a place outside the state directory. The store so stands in two mount views of one device and inode: its own, which shows the cover in `below`, and the second, which shows the file. It exits with the fixture's code where the namespace refuses the first bind, with [`LATER_BIND`] where the second is refused, with [`VIEWS`] where the two views do not stand so, with 0 where every check holds, and with [`VIEW_ROW`] and the place of the first check that does not. The mounts end with the copy, so the case's child removes the scratch directory behind it.
fn an_input_in_a_second_view_of_the_store(inputs: &Inputs) -> i32 {
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    let (state, file) = (inputs.state(), inputs.dir().join("workload.json"));
    let store = state.join("soak-store");
    let (below, cover) = (store.join("below"), inputs.dir().join("cover"));
    let (view, outside) = (inputs.dir().join("view"), inputs.dir().join("outside"));
    for dir in [&state, &store, &below, &cover, &view, &outside] {
        std::fs::create_dir(dir).unwrap();
    }
    std::fs::copy(&file, below.join("record")).unwrap();
    // The input is a second name of the file, at a path that passes neither view of the store.
    let (input, unrelated) = (outside.join("input"), outside.join("unrelated"));
    std::fs::hard_link(below.join("record"), &input).unwrap();
    std::fs::copy(&file, &unrelated).unwrap();
    let mut fresh: Vec<Inputs> = (0..2 * 3).map(|_| Inputs::new("ebs")).collect();
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    // The cover hides `below` in the store's own mount.
    if let Err(refused) = mount_code(&cover, &below, c"", libc::MS_BIND) {
        return refused;
    }
    // The second bind takes the store without the mounts below it, so it shows `below` as it stands under the cover.
    if mount_code(&store, &view, c"", libc::MS_BIND).is_err() {
        return LATER_BIND;
    }
    let viewed = |dir: &Path| kept::directory(dir).and_then(|dir| identified(&dir)).ok();
    let (Some(own), Some(second_view)) = (viewed(&store), viewed(&view)) else {
        return VIEWS;
    };
    let one_directory = (own.0, own.1) == (second_view.0, second_view.1) && own.2 != second_view.2;
    let shown = view.join("below/record").exists() && !below.join("record").exists();
    if !one_directory || !shown {
        return VIEWS;
    }
    let read = given(&inputs.var(), pair()).unwrap();
    let (_lock, held) = locked(inputs);
    let second_name = state.join("soak-store.kept");
    let mut place = VIEW_ROW;
    for short in ["WORKLOAD", "WC_MANIFEST"] {
        let checks = [
            (&input, false, Ok(())),
            (&input, true, held_refusal(short, &input)),
            (&unrelated, true, Ok(())),
        ];
        for (path, named, expected) in checks {
            // The second store name resolves to the second view of the store.
            if named && !second_name.exists() {
                std::os::unix::fs::symlink(&view, &second_name).unwrap();
            }
            let fresh = fresh.pop().expect("one for each check of each input");
            let fresh = fresh.with("STATE", &state).with(short, path);
            if first(&fresh) != expected {
                return place;
            }
            if second(&read, &held, short, path) != expected {
                return place + 1;
            }
            place += 2;
        }
        std::fs::remove_file(&second_name).unwrap();
    }
    0
}

/// An input that is a second name of a file below the soak store is refused at both gates where one mount view of the store alone shows that file. The store stands in two mount views, equal in device and inode and distinct in mount ID: its own, in which a mount covers the directory that holds the file, and a second mount of it outside the state directory, which shows the file. The store's live name leads to the first view, which the state directory's own listing descends, and a second store name, `soak-store.kept`, resolves through a link to the second. The input's own path lies outside both views, so no level of its route is an entry of either: only the listing of the second view reserves the file's device and inode. Both gates refuse the input under its variable, for the workload file and for the manifest. Ahead of the second store name the same input passes both gates, and behind it an unrelated file beside the input passes them. A listing that took the second view for listed, on the store's device and inode that the first view reserved, would pass the input.
///
/// The case takes the crate's road for a case that mounts, as the case above does: its body runs in a one-case child through the mount fixture's `run_body`, and mounts in a forked copy that takes a user and mount namespace of its own. Where the namespace refuses the first bind the case reports `not run` through the fixture, which fails it where the run requires the body; a bind behind the first that is refused, two views that do not stand as the case needs them and a check that does not hold each fail the case. A host that refuses the user namespace itself fails the case at its own last arm, with the words `the copy exited 3`. The case is not in the lane's list of the cases that mount.
#[test]
fn a_second_name_of_a_file_that_one_mount_view_of_the_store_alone_shows_is_refused_at_both_gates() {
    run_body(
        "storage::device::spdk::hardware_tests::batch::given_tests::a_second_name_of_a_file_that_one_mount_view_of_the_store_alone_shows_is_refused_at_both_gates",
        Duration::from_secs(60),
        || {
            let inputs = Inputs::new("ebs");
            let outcome = in_a_copy(|| an_input_in_a_second_view_of_the_store(&inputs));
            drop(inputs);
            match outcome {
                0 => {}
                NO_MOUNT => not_run("this host refuses a mount in a user and mount namespace"),
                MOUNT_FAILED => {
                    panic!("premise: the first bind fails with an error other than a refusal")
                }
                LATER_BIND => panic!("the second bind of the store is refused"),
                VIEWS => panic!("premise: two views of the store, the file in the second alone"),
                code if (VIEW_ROW..VIEW_ROW + 12).contains(&code) => {
                    let place = code - VIEW_ROW;
                    let (input, check, gate) = (place / 6, place / 2 % 3, place % 2 + 1);
                    panic!("input {input}, check {check}, gate {gate}: the check does not hold")
                }
                code => panic!("the copy exited {code}"),
            }
        },
    );
}

/// The batch holds neither the rate, the durations nor the seed list of the workload file: a file that differs in those alone gives the same shape and the same classes of its keys.
#[test]
fn given_takes_neither_the_rate_the_durations_nor_the_seed_list() {
    let inputs = Inputs::new("ebs");
    let first = given(&inputs.var(), pair()).unwrap();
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
    let second = given(&inputs.with("WORKLOAD", path).var(), pair()).unwrap();
    assert_ne!(first.workload_sha256, second.workload_sha256);
    let shaped =
        |given: &super::given::Given| (given.batch.shape.clone(), given.batch.pattern.clone());
    assert_eq!(shaped(&first), shaped(&second));
}

/// A missing variable is refused by its name, and so is each value outside its form: an unknown row, among them a word that only starts as a row's word does, a seed that is no 64-bit number, a count of 0 or past its bound, more fills than the workload's population, a workload path that is relative, absent or no workload, and a workload or a manifest whose last name starts as a batch record's does, in any directory, or that stands at a name the cell keeps in the state directory. The hits are a count from 1 to 16777216 in digits alone or the word `each` as it is spelled: a count of 0 or past the bound, a count with a sign, the word in another case, with a space ahead of it or behind it, twice, or cut short, and the empty value are each refused in words that hold the variable's name, the value and both forms. The word gives a batch whose hits are each fill: a row `hit` of it counts the fills. A value that is no UTF-8 is refused in the same words, with its bytes shown as text, and not by a rule of its encoding. The variable is read once: where it reads one count at its first read and another at each later one, the batch holds the first. The admitted serial is a needed variable held to no form: unset, it is refused by its name, the empty word is refused by the name and the rule of a word that is not empty, and a word with a space, with an `=` or of 21 characters, which no serial of the cell's form is, is taken as stated, for the probe's comparison to refuse.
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
        "ADMITTED_SERIAL",
        "WORKLOAD",
    ];
    for short in all {
        let refused = given_of(Inputs::new("ebs").without(short));
        let unset = format!("{} is not set", named(short));
        assert_eq!(refused.err(), Some(unset), "{short} is missing");
    }
    let number = "a whole number of digits alone, at most 18446744073709551615";
    let rows = "fill or hit";
    let hits = "1 to 16777216, or the word each";
    let route = "a path that leads to the file the input check opened, by no entry the state directory keeps";
    let refused = [
        ("ROW", "load", Some(rows)),
        ("ROW", "Hit", Some(rows)),
        ("ROW", "fills", Some(rows)),
        ("ROW", "hits", Some(rows)),
        ("ROW", "", Some(rows)),
        ("SEED", "-1", Some(number)),
        ("SEED", "1.5", Some(number)),
        ("SEED", "18446744073709551616", Some(number)),
        ("FILLS", "0", Some("1 to 16777216")),
        ("FILLS", "9", Some("at most 8, the workload's population")),
        ("HITS", "0", Some(hits)),
        ("HITS", "16777217", Some(hits)),
        ("HITS", "+20", Some(hits)),
        ("HITS", "EACH", Some(hits)),
        ("HITS", "Each", Some(hits)),
        ("HITS", "each ", Some(hits)),
        ("HITS", " each", Some(hits)),
        ("HITS", "eacheach", Some(hits)),
        ("HITS", "eac", Some(hits)),
        ("HITS", "", Some(hits)),
        (
            "ADMITTED_SERIAL",
            "",
            Some("the serial of the admitted volume, not empty"),
        ),
        ("WORKLOAD", "workload.json", Some("an absolute path")),
        ("WORKLOAD", "/nowhere/workload.json", Some(route)),
    ];
    for (short, value, rule) in refused {
        let refused = given_of(Inputs::new("ebs").with(short, value));
        let worded = rule.map(|rule| format!("{}: {value}: {rule}", named(short)));
        assert_eq!(refused.err(), worded, "{short}={value}");
    }
    let most = given_of(Inputs::new("ebs").with("HITS", "16777216")).unwrap();
    assert_eq!(most.hits, Hits::Drawn(1 << 24));
    let each = given_of(Inputs::new("ebs").with("HITS", "each")).unwrap();
    assert_eq!(
        (each.hits, each.row, each.count()),
        (Hits::Each, Row::Hit, 8)
    );
    let fewer = Inputs::new("ebs").with("HITS", "each").with("FILLS", "5");
    assert_eq!(given_of(fewer).unwrap().count(), 5, "the fills' own count");
    let raw = Inputs::new("ebs").with("HITS", OsStr::from_bytes(b"each\xff"));
    let worded = format!("{}: each\u{fffd}: {hits}", named("HITS"));
    assert_eq!(given_of(raw).err(), Some(worded), "a value of no UTF-8");
    let inputs = Inputs::new("ebs");
    let (fixed, reads) = (inputs.var(), std::cell::Cell::new(0u32));
    let changing = |name: &str| match name {
        "KESTRIKE_CELL_HITS" => {
            reads.set(reads.get() + 1);
            Some(OsString::from(if reads.get() == 1 { "7" } else { "9" }))
        }
        other => fixed(other),
    };
    let once = given(&changing, pair()).unwrap().batch.hits;
    assert_eq!((once, reads.get()), (Hits::Drawn(7), 1), "one read");
    for word in ["vol0123456789abcdef0 ", "vol=0", "vol0123456789abcdef01"] {
        let inputs = Inputs::new("ebs").with("ADMITTED_SERIAL", word);
        let taken = given(&inputs.var(), pair()).map(|given| given.admitted_serial);
        assert_eq!(taken.as_deref(), Ok(word), "a word of no serial's form");
    }

    // The fills' own bound, over a workload whose population is past it, so the population's rule refuses no such count: one fill above the most keys of a pattern is refused by the count's rule alone.
    let inputs = Inputs::new("ebs");
    let (narrow, wide) = (
        "\"population_objects\": 8,",
        "\"population_objects\": 16777217,",
    );
    let fixture = WORKLOAD.replace("made-warm", "ebs");
    assert_eq!(fixture.matches(narrow).count(), 1, "premise: the fixture");
    let peopled = inputs.dir().join("peopled.json");
    std::fs::write(&peopled, fixture.replace(narrow, wide)).unwrap();
    let inputs = inputs.with("WORKLOAD", &peopled).with("FILLS", "16777217");
    let refused = given_of(inputs);
    let bound = format!("{}: 16777217: 1 to 16777216", named("FILLS"));
    assert_eq!(refused.err(), Some(bound), "the count's own bound");

    // Each spelling names the state directory of the inputs, which stands, and the cell's own reader takes it: the refusal is this module's check of the spelling and no other's.
    let upward = "the state directory is a path with no .. component";
    let plain = "a path with no doubled slash, no last slash and no component .";
    let spellings = [
        ("sub/../state", upward),
        ("state/", plain),
        ("/state", plain),
        ("./state", plain),
        ("state/.", plain),
    ];
    for (tail, rule) in spellings {
        let inputs = Inputs::new("ebs");
        for made in [inputs.dir().join("sub"), inputs.state()] {
            std::fs::create_dir(made).unwrap();
        }
        assert!(
            given(&inputs.var(), pair()).is_ok(),
            "premise: the plain spelling"
        );
        let spelled = format!("{}/{tail}", inputs.dir().display());
        let inputs = inputs.with("STATE", &spelled);
        let read = super::super::cell::inputs::Reader(&inputs.var()).base();
        assert!(
            read.is_ok(),
            "premise: the cell's reader: {spelled}: {read:?}"
        );
        let refused = given_of(inputs);
        let worded = format!("{}: {spelled}: {rule}", named("STATE"));
        assert_eq!(refused.err(), Some(worded), "{spelled}");
    }

    let inputs = Inputs::new("ebs");
    let record = inputs.dir().join("cell-batch.batch-7.4");
    std::fs::copy(inputs.dir().join("workload.json"), &record).unwrap();
    let worded = held_refusal("WORKLOAD", &record).err();
    let refused = given_of(inputs.with("WORKLOAD", record));
    assert_eq!(refused.err(), worded, "a record's name");
    let inputs = Inputs::new("ebs");
    let other = inputs.dir().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("cell-batches"), "{}").unwrap();
    std::fs::write(other.join("cell-batch.manifest"), "{}").unwrap();
    let beside = given_of(Inputs::new("ebs").with("WC_MANIFEST", other.join("cell-batches")));
    assert!(beside.is_ok(), "{beside:?}");
    let manifest = other.join("cell-batch.manifest");
    let refused = given_of(inputs.with("WC_MANIFEST", &manifest));
    assert_eq!(
        refused.err(),
        held_refusal("WC_MANIFEST", &manifest).err(),
        "a record's name in another directory"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-record");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let refused = given_of(inputs.with("WORKLOAD", &kept));
    assert_eq!(
        refused.err(),
        held_refusal("WORKLOAD", &kept).err(),
        "a name the cell keeps"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-samples");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let refused = given_of(inputs.with("WC_MANIFEST", &kept));
    assert_eq!(
        refused.err(),
        held_refusal("WC_MANIFEST", &kept).err(),
        "a manifest at a name the cell keeps"
    );

    let inputs = Inputs::new("ebs");
    std::fs::create_dir(inputs.state()).unwrap();
    let kept = inputs.state().join("cell-record");
    std::fs::copy(inputs.dir().join("workload.json"), &kept).unwrap();
    let link = inputs.dir().join("link");
    std::os::unix::fs::symlink(inputs.state(), &link).unwrap();
    let refused = given_of(inputs.with("STATE", link).with("WORKLOAD", &kept));
    assert_eq!(
        refused.err(),
        held_refusal("WORKLOAD", &kept).err(),
        "a kept name of the directory the state's link names"
    );

    let inputs = Inputs::new("ebs");
    let unparsed = inputs.dir().join("unparsed.json");
    std::fs::write(&unparsed, "{}").unwrap();
    let refused = given_of(inputs.with("WORKLOAD", unparsed)).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{refused}");
}

/// A shape record that a run names is used or refused, and no refusal falls back to the default. `given` refuses a path that is relative or empty by the path's rule; a file that is absent, or whose last name starts as a batch record's does, in the words of the walk; a file that holds no shape record under the shape's variable, with the ends the cell's reader gives; a file of one byte past 1 MiB under the shape's variable, where the workload's reader would name the workload's; and a record that the build's attach checks refuse, in the words of the cell's input check. The row of `read_ops` 0 holds the place at which the record enters the shape: the storage's plan refuses that value, so a record that entered ahead of the prefix check would be refused there under the workload's variable, and the row asks the attach checks' words. Each refusal leaves the state directory unmade. The case gathers every row that is not refused as stated and names them together. A file of exactly 1 MiB is read whole, by the digest of its bytes, and the record of the `ebs` members is taken: the shape then holds its values and the digest of the file's bytes.
#[test]
fn a_named_shape_record_is_used_or_refused_ahead_of_any_act() {
    let variable = "KESTRIKE_CELL_SHAPE";
    let mut faults: Vec<String> = Vec::new();
    let mut refused = |what: &str, inputs: Inputs, stated: &dyn Fn(&str) -> bool| {
        let read = given(&inputs.var(), pair()).map(drop);
        let held = read.as_ref().is_err_and(|reason| stated(reason));
        if !held || inputs.state().exists() {
            faults.push(format!("{what}: {read:?}"));
        }
    };
    for value in ["shape.json", ""] {
        let rule = format!("{variable}: {value}: an absolute path");
        let inputs = Inputs::new("ebs").with("SHAPE", value);
        refused(&format!("the path {value:?}"), inputs, &|reason| {
            reason == rule
        });
    }
    let inputs = Inputs::new("ebs");
    let absent = inputs.dir().join("absent.json");
    let route = held_refusal("SHAPE", &absent).unwrap_err();
    let inputs = inputs.with("SHAPE", &absent);
    refused("an absent file", inputs, &|reason| reason == route);
    let inputs = Inputs::new("ebs");
    let record = inputs.dir().join("cell-batch.shape");
    std::fs::write(&record, EBS).unwrap();
    let route = held_refusal("SHAPE", &record).unwrap_err();
    let inputs = inputs.with("SHAPE", &record);
    refused("a record's name", inputs, &|reason| reason == route);

    let cut = DEFAULT.replace(r#","table_depth":8"#, "");
    assert_ne!(cut, DEFAULT, "premise: the member is cut");
    let unread = [
        ("[]", "is not an object"),
        (cut.as_str(), "table_depth: the key is missing"),
    ];
    for (text, end) in unread {
        let stated = |reason: &str| {
            let rest = reason.strip_prefix("KESTRIKE_CELL_SHAPE: ");
            rest.is_some_and(|rest| rest.ends_with(end))
        };
        refused(text, Inputs::new("ebs").shaped(text), &stated);
    }
    let padded = |len: usize| format!("{DEFAULT}{}", " ".repeat(len - DEFAULT.len()));
    let inputs = Inputs::new("ebs").shaped(&padded((1 << 20) + 1));
    let path = inputs.dir().join("shape.json");
    let long = format!(
        "{variable}: {}: a regular file of at most 1048576 bytes",
        path.display()
    );
    refused("a file of 1048577 bytes", inputs, &|reason| reason == long);
    let attach = [
        (
            r#""table_depth":8"#,
            r#""table_depth":7"#,
            "shape-record: BurstAboveDepth",
        ),
        (
            r#""read_ops":2"#,
            r#""read_ops":1"#,
            "shape-record: read_ops 1 is below rates.concurrency 2",
        ),
        (
            r#""read_ops":2"#,
            r#""read_ops":0"#,
            "shape-record: read_ops 0 is below rates.concurrency 2",
        ),
    ];
    for (from, to, reason) in attach {
        assert_eq!(DEFAULT.matches(from).count(), 1, "premise: {from}");
        let inputs = Inputs::new("ebs").shaped(&DEFAULT.replace(from, to));
        refused(to, inputs, &|said| said == reason);
    }
    assert!(faults.is_empty(), "not refused as stated: {faults:#?}");

    let digest = |read: &Given| {
        let record = read.batch.shape.record.as_ref().map(Record::json);
        record.map(|record| record["sha256"].clone())
    };
    let whole = padded(1 << 20);
    let edge = Inputs::new("ebs").shaped(&whole);
    let read = given(&edge.var(), pair()).unwrap();
    assert_eq!(digest(&read), Some(sha256_of(whole.as_bytes()).into()));
    let inputs = Inputs::new("ebs").shaped(EBS);
    let read = given(&inputs.var(), pair()).unwrap();
    let stated = read.batch.shape.record.as_ref().map(Record::json);
    let members = serde_json::json!({
        "read_ops": 8,
        "read_commands": 8,
        "read_ahead": 0,
        "buffer_bytes": 262144,
        "table_depth": 16,
        "metadata_commands": 1,
        "sha256": EBS_SHA256,
    });
    assert_eq!(stated, Some(members));
    assert!(!inputs.state().exists(), "the state directory is not made");
}

/// Row `hit` takes a shape with a warm guard alone, since its second open must read warm: a volume whose payload gives no guard is refused by `KESTRIKE_CELL_BYTES` ahead of any act, and row `fill`, which opens cold alone with a count, takes it. With the word `each` row `fill` opens warm behind its fills and is refused as row `hit` is.
#[test]
fn row_hit_refuses_a_volume_whose_shape_has_no_warm_guard() {
    let unguarded = (3u64 << 40).to_string();
    let fill = Inputs::new("ebs")
        .with("ROW", "fill")
        .with("BYTES", &unguarded);
    let fill = given_of(fill).unwrap();
    assert_eq!(fill.shape.guard(), Ok(None), "no warm guard");
    let hit = given_of(Inputs::new("ebs").with("BYTES", &unguarded));
    let rule = "with row hit, a count of bytes whose shape has a warm guard";
    let refused = format!("KESTRIKE_CELL_BYTES: 3298534883328: {rule}");
    assert_eq!(hit.err(), Some(refused.clone()));
    let each = Inputs::new("ebs").with("ROW", "fill").with("HITS", "each");
    let each = given_of(each.with("BYTES", &unguarded));
    let refused = refused.replace("row hit", "row fill and the word each");
    assert_eq!(each.err(), Some(refused));
    let guarded = given_of(Inputs::new("ebs")).unwrap();
    assert!(matches!(guarded.shape.guard(), Ok(Some(_))));
}

/// A volume of more units than the format's locators name is refused under `KESTRIKE_CELL_BYTES` alone, ahead of the shape: one unit above the ceiling is that refusal, where the storage configuration's refusal of the shape would be worded under the workload file's variable. A volume at the ceiling passes that check: the fixture workload's shape over it is then refused by the storage's own budget, under the workload file's variable with the storage's reason, as a shape that cannot attach is.
#[test]
fn a_volume_above_the_format_s_unit_ceiling_is_refused_under_the_bytes_variable() {
    let unit = crate::storage::IO_UNIT as u64;
    let ceiling = crate::storage::LOCATOR_START_LIMIT * unit;
    let of = |bytes: u64| {
        let inputs = Inputs::new("ebs").with("ROW", "fill");
        given_of(inputs.with("BYTES", bytes.to_string()))
    };
    let above = of(ceiling + unit);
    let refused = "KESTRIKE_CELL_BYTES: 562949953425408: at most 137438953472 units of 4096 bytes";
    assert_eq!(above.err(), Some(refused.to_owned()));
    let at = of(ceiling).unwrap_err();
    assert!(
        at.starts_with("KESTRIKE_CELL_WORKLOAD: storage: "),
        "the ceiling itself passes the bytes' check: {at}"
    );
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
