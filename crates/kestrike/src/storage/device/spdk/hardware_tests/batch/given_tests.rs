//! The inputs of `measure`: what `given` takes of the variables and of the workload file, and each variable it refuses ahead of any act.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::super::cell::binding::{self, OwnerLock, spawn_quiet};
use super::super::cell::measure::clock_us;
use super::super::cell::ops::Class;
use super::super::cell::pattern::Pattern;
use super::super::cell::tools::sha256_of;
use super::given::{Given, given, held_inputs};
use super::kept;
use super::requests::{Batch, Row};
use super::run_tests::Scratch;

/// The cell's fixture workload: two classes with the weights 1 and 3, 8 objects and 2 requests in flight.
const WORKLOAD: &str = include_str!("../cell/fixtures/workload.json");
const BYTES: u64 = 64 << 20;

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
    assert_eq!(
        (batch.row, batch.pattern.keys, batch.hits),
        (Row::Hit, 8, 20)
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
    given(&inputs.var()).map(|given| given.batch)
}

/// An input that is the entry at a name the state directory keeps is refused under any path name. A hard link of the workload file, and of the manifest, at a name of the cell's records or of this module's has the file's device and inode, and `given` names the variable whose file it is, though the file's own path stands in another directory under a name of its own. A hard link at a name the state directory does not keep, one at such a name that is no text, and a copy of the file at a kept name are no such entry, and the inputs pass. A symbolic link to the file at a kept name is no such entry either, but the fixed names at which a step of the run removes or replaces an entry, and the name of the run's own record, are looked up through any link: there the input is refused. At the name of another cycle's record, which the state directory keeps by its prefix, the link is followed by no gate and the input passes.
#[test]
fn an_input_that_is_the_entry_at_a_kept_state_name_is_refused_under_any_path() {
    let named = |short: &str| Some(format!("KESTRIKE_CELL_{short}"));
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
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: no state yet");
            std::fs::create_dir(inputs.state()).unwrap();
            assert!(given(&inputs.var()).is_ok(), "{name} {short}: no entry");
            let entry = inputs.state().join(name);
            std::fs::hard_link(&file, &entry).unwrap();
            let refused = given(&inputs.var()).map(drop);
            assert_eq!(refused.err(), named(short), "{name}: a hard link");
            std::fs::remove_file(&entry).unwrap();
            std::os::unix::fs::symlink(&file, &entry).unwrap();
            let linked = given(&inputs.var()).map(drop).err();
            let own = (name != "cell-batch.batch-7.5").then(|| named(short));
            assert_eq!(linked, own.flatten(), "{name} {short}: a link to it");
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

/// An input must stand where the first gate reads it, so no input stands below a state directory that is yet to be made: a manifest named there, at a name the cell keeps or at a free one, is refused as a file that is absent. Once the directory stands, reached through a link above it, the manifest at a kept name of it is refused by that name and the one at a free name is taken.
#[test]
fn an_input_named_in_a_state_directory_stands_there_and_is_judged_by_its_name_in_it() {
    let named = |short: &str| Some(format!("KESTRIKE_CELL_{short}"));
    for (manifest, kept) in [("cell-samples", true), ("notes", false)] {
        let inputs = Inputs::new("ebs");
        let (real, link) = (inputs.dir().join("real"), inputs.dir().join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let file = real.join("state").join(manifest);
        let inputs = inputs
            .with("STATE", link.join("state"))
            .with("WC_MANIFEST", &file);
        let absent = given(&inputs.var()).map(drop);
        assert_eq!(absent.err(), named("WC_MANIFEST"), "{manifest}: absent");
        std::fs::create_dir(real.join("state")).unwrap();
        std::fs::write(&file, "{}").unwrap();
        let stands = given(&inputs.var()).map(drop);
        let refused = kept.then(|| named("WC_MANIFEST")).flatten();
        assert_eq!(stands.err(), refused, "{manifest}: in the directory");
    }
}

/// Behind the admission the inputs are read again against the directory the admission lock holds. `given` takes inputs whose state directory is yet to be made; a state directory that then stands at the path with a hard link of the workload file, or of the manifest, at a kept name is the one the lock is taken on, and `held_inputs` names the variable whose file it is. With the links gone it passes. Once another directory has taken the state directory's path, `held_inputs` still reads the directory the lock holds: a link at a kept name there is refused, and one in the directory at the path is not read.
#[test]
fn the_inputs_are_read_again_against_the_directory_the_lock_holds() {
    let named = |short: &str| Err(format!("KESTRIKE_CELL_{short}"));
    let inputs = Inputs::new("ebs");
    let (workload, manifest) = (inputs.dir().join("workload.json"), inputs.dir().join("wc"));
    std::fs::write(&manifest, "{}").unwrap();
    let inputs = inputs.with("WC_MANIFEST", &manifest);
    assert!(
        !inputs.state().exists(),
        "the first gate lists no directory"
    );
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

/// The name of the run's record and each fixed name at which a step of the run removes or replaces an entry, with the staging name of each, are looked up in the state directory, and an input that one of them resolves to is refused at both gates, ahead of the retirement, with the input as it stood: the cell's record and samples, its identity record, its stop mark, the owner file and its scope, the mappings record and the handoff directory. No directory of a test host folds case, so a symbolic link stands in for the entry that such a directory stores under another spelling: the name's lookup resolves to the input's device and inode, and no entry that the directory lists at a reserved name has them, so the comparison of the listed entries passes the input. Each gate names the variable whose file it is, for the workload file and for the manifest, and the input keeps its inode and its bytes. A link there to a copy of the input, a link that leads to no file, and a link to the input at a free name or at the name of another cycle's record resolve to no input of the run, and the inputs pass.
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
            assert_eq!(both(name), (named(short), named(short), name.to_owned()));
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

/// One of the two inputs of a run: its variable's short name and the path [`Inputs::new`] gives it.
fn input(inputs: &Inputs, index: usize) -> (&'static str, PathBuf) {
    let (short, name) = [
        ("WORKLOAD", "workload.json"),
        ("WC_MANIFEST", "wc-manifest"),
    ][index];
    (short, inputs.dir().join(name))
}

/// The refusal of both gates for the input of the variable `short`.
fn refusal(short: &str) -> Result<(), String> {
    Err(format!("KESTRIKE_CELL_{short}"))
}

/// What the first gate says of `inputs` as they stand.
fn first(inputs: &Inputs) -> Result<(), String> {
    given(&inputs.var()).map(drop)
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

/// An input is known at the second gate by the file the first gate opened, by device and inode, and no path name stands in for it. An input that is moved to the name of the run's record behind the first gate is refused at the second, where its old name is left absent and where another file of the same bytes stands there: the retirement would unlink the last name of the file that was read. The unchanged input passes, and so does the input put back at its name.
#[test]
fn an_input_moved_to_the_record_s_name_behind_the_first_gate_is_refused_at_the_second() {
    for index in 0..2 {
        for replaced in [false, true] {
            let inputs = Inputs::new("ebs");
            let (short, path) = input(&inputs, index);
            let read = given(&inputs.var()).unwrap();
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: unchanged");
            let bytes = std::fs::read(&path).unwrap();
            let record = inputs.state().join("cell-batch.batch-7.4");
            std::fs::rename(&path, &record).unwrap();
            if replaced {
                std::fs::write(&path, &bytes).unwrap();
            }
            let moved = held_inputs(&read, &held);
            assert_eq!(moved, refusal(short), "{short}: another file {replaced}");
            std::fs::rename(&record, &path).unwrap();
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: put back");
        }
    }
}

/// An input stands as a regular file whose last name is no symbolic link, at both gates. An input that is absent, a directory at its name, and a symbolic link at its name are each refused by the first gate, and by the second where the name changed behind the first. The link leads to the very file that was read, moved to a free name beside it, so the file and its route are free and the link at the last name alone refuses it.
#[test]
fn an_input_that_is_absent_no_regular_file_or_a_link_at_its_last_name_is_refused_at_both_gates() {
    for index in 0..2 {
        for change in ["absent", "a directory", "a link"] {
            let inputs = Inputs::new("ebs");
            let (short, path) = input(&inputs, index);
            let read = given(&inputs.var()).unwrap();
            let (_lock, held) = locked(&inputs);
            let aside = inputs.dir().join("aside");
            std::fs::rename(&path, &aside).unwrap();
            match change {
                "a directory" => std::fs::create_dir(&path).unwrap(),
                "a link" => std::os::unix::fs::symlink(&aside, &path).unwrap(),
                _ => {}
            }
            assert_eq!(held_inputs(&read, &held), refusal(short), "{change}");
            assert_eq!(first(&inputs), refusal(short), "{change}: a fresh given");
        }
    }
}

/// Both gates refuse the same routes. An input that is moved into the soak store behind the first gate, with a symbolic link to it left at its old name, is refused at the second gate as a fresh `given` refuses it. So is an input whose directory is replaced, behind the first gate, by a link to a directory of the store that holds the file by then: its path still leads to the file that was read, through a name the state directory keeps.
#[test]
fn an_input_moved_into_the_store_with_a_link_at_its_old_name_is_refused_at_both_gates() {
    use std::os::unix::fs::symlink;
    for index in 0..2 {
        for above in [false, true] {
            let inputs = Inputs::new("ebs");
            let (short, plain) = input(&inputs, index);
            let dir = inputs.dir().join("in");
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("input");
            std::fs::rename(&plain, &path).unwrap();
            let inputs = inputs.with(short, &path);
            let read = given(&inputs.var()).unwrap();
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
            assert_eq!(again, refusal(short), "{short}: a link above it {above}");
            let fresh = first(&inputs);
            assert_eq!(fresh, refusal(short), "{short}: a fresh given {above}");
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
    let read = given(&inputs.var()).unwrap();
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
    let read = given(&inputs.var()).unwrap();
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
        let refused = match gate {
            "the first gate" => first(&inputs),
            _ => held_inputs(&read, &held),
        };
        kept::LISTED.set(None);
        assert_eq!(refused, refusal("WORKLOAD"), "{gate}");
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
    let read = given(&inputs.var()).unwrap();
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
            let read = given(&inputs.var()).unwrap();
            let (_lock, held) = locked(&inputs);
            let linked = inputs.state().join(entry);
            std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
            std::fs::hard_link(&path, &linked).unwrap();
            let expected = match kept {
                true => refusal(short),
                false => Ok(()),
            };
            assert_eq!(held_inputs(&read, &held), expected, "{entry} {short}");
            assert_eq!(first(&inputs), expected, "{entry} {short}: given");
        }
    }
}

/// A listing that does not end inside its bounds refuses the state directory at both gates, in words that name the directory and the bound it passes. A kept tree of `DEPTH` levels of directories, 4, is listed, and one level more is refused; `ENTRIES` entries, 4096, the state directory's own and those below a directory it keeps, are listed, and one more is refused. A free directory is not listed, whatever it holds.
#[test]
fn a_state_directory_whose_listing_passes_its_bounds_is_refused_at_both_gates() {
    assert_eq!((kept::DEPTH, kept::ENTRIES), (4, 4096));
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
    let read = given(&inputs.var()).unwrap();
    let (_lock, held) = locked(&inputs);
    let store = inputs.state().join("soak-store");
    let mut deepest = store.clone();
    for _ in 1..kept::DEPTH {
        deepest.push("level");
    }
    std::fs::create_dir_all(&deepest).unwrap();
    std::fs::write(deepest.join("record"), "a record").unwrap();
    assert_eq!(held_inputs(&read, &held), Ok(()), "the deepest level");
    assert_eq!(first(&inputs), Ok(()), "the deepest level: given");
    std::fs::create_dir(deepest.join("level")).unwrap();
    assert_eq!(held_inputs(&read, &held), deep(), "a level more");
    assert_eq!(first(&inputs), deep(), "a level more: given");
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
    assert_eq!(held_inputs(&read, &held), Ok(()), "the most entries");
    assert_eq!(first(&inputs), Ok(()), "the most entries: given");
    std::fs::write(store.join("one-more"), "").unwrap();
    assert_eq!(held_inputs(&read, &held), many(), "an entry more");
    assert_eq!(first(&inputs), many(), "an entry more: given");
    std::fs::remove_file(store.join("one-more")).unwrap();
    std::fs::write(inputs.state().join("a-free-file"), "").unwrap();
    assert_eq!(held_inputs(&read, &held), many(), "a free entry more");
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
        let read = given(&inputs.var()).unwrap();
        let (_lock, held) = locked(&inputs);
        assert_eq!(held_inputs(&read, &held), Ok(()), "{short}: a free link");
        let samples = inputs.state().join("cell-samples");
        std::fs::rename(&notes, &samples).unwrap();
        assert_eq!(held_inputs(&read, &held), refusal(short), "{short}");
        assert_eq!(first(&inputs), refusal(short), "{short}: given");
        let spelled = samples.join("input");
        let again = second(&read, &held, short, &spelled);
        assert_eq!(again, refusal(short), "{short}: spelled out");
        let inputs = inputs.with(short, &spelled);
        assert_eq!(
            first(&inputs),
            refusal(short),
            "{short}: spelled out: given"
        );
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
            let read = given(&inputs.var()).unwrap();
            let (_lock, held) = locked(&inputs);
            assert_eq!(held_inputs(&read, &held), Ok(()), "{short} {through}");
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

/// The body of the case below, in its mount namespace. It returns the premise that failed where the namespace refuses its first bind, and fails where a bind behind the first is refused: a namespace that binds one directory binds the others.
fn inputs_through_second_mounts_are_refused() -> Result<(), String> {
    let inputs = Inputs::new("ebs");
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
    bound_over(&state, &alias)?;
    bound_over(&state.join("soak-store"), &store).expect("a bind behind the first");
    bound_over(&state, &view).expect("a further bind of the state directory");
    // The cover hides the handoff directory in the state directory's own mount alone: under the second mounts the entry at the kept name is the covered directory, which the listing does not read.
    bound_over(&cover, &release).expect("a bind over a kept directory");

    let read = given(&inputs.var()).unwrap();
    let (_lock, held) = locked(&inputs);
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
    for short in ["WORKLOAD", "WC_MANIFEST"] {
        for (path, kept, row) in &rows {
            let expected = match kept {
                true => refusal(short),
                false => Ok(()),
            };
            let fresh = Inputs::new("ebs").with("STATE", &state).with(short, path);
            assert_eq!(first(&fresh), expected, "{short}: {row}: given");
            let again = second(&read, &held, short, path);
            assert_eq!(again, expected, "{short}: {row}: the second gate");
        }
    }
    for mounted in [&release, &view, &alias, &store] {
        let unmounted = std::process::Command::new("umount").arg(mounted).status();
        assert!(unmounted.is_ok_and(|ended| ended.success()), "{mounted:?}");
    }
    Ok(())
}

/// An input that is reached through a second mount is refused at both gates where the state directory keeps it, though no name of its path as spelled is a kept one: at a kept name through a second mount of the state directory, below a directory the cell keeps through that mount, and below a second mount of such a directory itself. A file below a link that stands at a kept name is refused through the second mount, spelled out and through a link that names that link there: no entry the directory keeps has the file's device and inode, and the name its route takes in the state directory judges it. The name alone judges a file below the handoff directory as the second mount shows it, where a mount covers that directory in the state directory's own mount and the listing reads the cover. A file at a free name through the second mount passes both gates, and so does a file reached there through a free link that names a directory by its parent, which leads nowhere from the state directory's own path. The case binds the directories in a mount namespace of a child of its own, and says that it is skipped where the host gives no such namespace or refuses the first bind there; a later bind that is refused fails the case.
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
    probe.args(UNSHARE).arg("true");
    probe.stdin(Stdio::null()).stdout(Stdio::null());
    // The probe spawns under the crate's interlock for children, as the namespace child below does.
    let quiet = spawn_quiet();
    let probing = probe.stderr(Stdio::piped()).spawn();
    drop(quiet);
    match probing.and_then(std::process::Child::wait_with_output) {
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
    std::fs::write(other.join("cell-batches"), "{}").unwrap();
    std::fs::write(other.join("cell-batch.manifest"), "{}").unwrap();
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
