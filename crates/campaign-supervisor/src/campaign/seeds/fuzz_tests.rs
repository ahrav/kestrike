//! The fuzz root's start, recovery, bounds and records, and runs of
//! shell-script workers. A test that runs workers needs a delegated
//! cgroup-v2 scope named by `CAMPAIGN_CGROUP_ROOT`, where each worker's pen
//! is created.

use std::os::unix::fs::PermissionsExt;

use super::super::pen_tests::Delegation;
use super::super::tests::{GATE, failing_gate};
use super::*;
use crate::step::{Outcome, Step};
use crate::store::fixture::{Case, bounded, processes, scripted, snapshot};

/// A worker that prints one counts line and exits 0.
pub(super) const PASSING: &str = "echo 'fuzz: campaign executed=3 pass=3' >&2\nexit 0";

/// A merge that copies every corpus file into the new corpus.
pub(super) const COPYING: &str = "cp \"$corpus\"/* \"$new\"/\nexit 0";

/// Each pen's limits in these tests, as [`plan`] names them.
pub(super) const PEN: Limits = Limits {
    memory: 64 << 20,
    processes: 16,
};

pub(super) fn build() -> Text {
    crate::record::Text::new(&"b".repeat(64)).unwrap()
}

/// A run of one second with `workers` workers of 64 MiB and 16 processes
/// each, on the root `fuzz` of the case.
pub(super) fn plan(case: &Case, workers: u64) -> Plan {
    Plan {
        root: case.root.join("fuzz"),
        archive: case.root.join("archive"),
        seconds: 1,
        workers,
        cgroup: case.root.join("cgroup"),
        memory: 64 << 20,
        processes: 16,
    }
}

/// An executable shell script `name` under the case's directory.
fn executable(case: &Case, name: &str, script: &str) -> PathBuf {
    let path = case.root.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A worker script `name` whose run of one input file exits 0, as
/// [`worker_with`] makes it.
pub(super) fn worker(case: &Case, name: &str, fuzz: &str, merge: &str) -> Worker {
    worker_with(case, name, fuzz, merge, "exit 0")
}

/// A worker script `name`, whose approved environment sets `KEPT`. Each
/// form writes its arguments, its working directory, then whether it
/// inherited `CARGO_MANIFEST_DIR` from the test and the value of `KEPT`:
/// the `--seeds` form to `argv` in the seeds directory, then it writes
/// `upload.input` and fails, as the worker does, when that file exists;
/// every other form to the file `argv` beside its artifact directory,
/// named for it. A run of one input file, as a rerun and the control
/// are, then runs `single` with `target`, `artifacts` and `input` set, a
/// merge runs `merge` with `new`, `corpus` and `seeds` set, and a fuzz
/// worker runs `fuzz` with `artifacts`, `corpus` and `seeds` set.
pub(super) fn worker_with(
    case: &Case,
    name: &str,
    fuzz: &str,
    merge: &str,
    single: &str,
) -> Worker {
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = --seeds ]; then\n\
         printf '%s\\n' \"$@\" \"$PWD\" \"${{CARGO_MANIFEST_DIR+inherited}}:$KEPT\" > \"$3/argv\"\n\
         set -C; printf seed > \"$3/upload.input\"; exit; fi\n\
         printf '%s\\n' \"$@\" \"$PWD\" \"${{CARGO_MANIFEST_DIR+inherited}}:$KEPT\" > \"$4.argv\"\n\
         target=$2 artifacts=$4\nshift 5\n\
         if [ $# = 1 ]; then input=$1\n{single}\nfi\n\
         if [ \"$5\" = -merge=1 ]; then new=$7 corpus=$8 seeds=$9\n{merge}\nfi\n\
         corpus=$6 seeds=$7\n{fuzz}\n"
    );
    Worker {
        program: executable(case, name, &script).into(),
        environment: vec![("KEPT".into(), Some("kept".into()))],
        gate: executable(case, "gate.sh", GATE),
        build: build(),
        provenance: crate::archive::publish_tests::built().provenance,
    }
}

/// A run of `plan` that has taken its number and written its seeds.
pub(super) fn started<'a>(
    plan: &'a Plan,
    worker: &'a Worker,
    limits: Limits,
    claimed: &'a crate::store::PrivateDir,
) -> Result<Session<'a>, Error> {
    let session = opened(plan, worker, limits, claimed)?;
    session.advance(None)?;
    Ok(session)
}

/// The JSON file at `path`.
pub(super) fn json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The sorted names under the directory `dir`.
pub(super) fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// One run of `worker` on the claimed root of `plan`, in pens under
/// `host`, closed with a kept archive: the `run.json` the run stored,
/// which equals the record the run returned.
pub(super) fn run(plan: &Plan, worker: &Worker, host: &Delegation, bounds: Bounds) -> Value {
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let mut session = started(plan, worker, PEN, &locked).unwrap();
    session.bounds = bounds;
    let stored = session.directory.join("run.json");
    let ran = session.fuzzed(&host.root()).unwrap();
    let returned = session.closed(&ran, Ok(())).unwrap();
    let record = json(&stored);
    assert_eq!(record, returned);
    record
}

/// Waits up to 20 seconds for each file of `paths`. When one is still
/// missing then, it sets `stop`, so the run under test ends, and panics
/// naming that file.
pub(super) fn awaited(paths: &[PathBuf], stop: &OnceLock<&'static str>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Some(missing) = paths.iter().find(|path| !path.exists()) {
        if Instant::now() > deadline {
            let _ = stop.set("signal");
            panic!("{} never appeared", missing.display());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_start_refuses_an_archive_whose_revision_passes_the_bound_of_a_finding_s_record() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    for (length, admitted) in [(64, true), (65, false)] {
        worker.provenance.revision = Text::new(&"a".repeat(length)).unwrap();
        let slot = plan.root.join("corpus.intake/intake-0-0");
        std::fs::create_dir_all(&slot).unwrap();
        let left = slot.join(format!("left-{length}"));
        std::fs::write(&left, "an entry a discard held").unwrap();
        let number = opened(&plan, &worker, PEN, &locked).map(|session| session.number);
        match admitted {
            true => assert_eq!(number.unwrap(), 0),
            false => assert!(matches!(number, Err(Error::Rejected(_))), "{number:?}"),
        }
        assert_eq!(
            left.exists(),
            !admitted,
            "the refusal precedes the recovery"
        );
    }
}

#[test]
fn a_start_reads_the_record_of_the_directory_its_claim_holds() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let alarmed = Record {
        next: 7,
        alarm: true,
        ..Record::default()
    };
    store(locked.dir(), &alarmed).unwrap();
    let aside = case.root.join("aside");
    std::fs::rename(&plan.root, &aside).unwrap();
    std::fs::create_dir_all(plan.root.join("corpus")).unwrap();
    let before = std::fs::read(aside.join("fuzz.json")).unwrap();
    let next = opened(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert_eq!(std::fs::read(aside.join("fuzz.json")).unwrap(), before);
    assert!(!plan.root.join("fuzz.json").exists());
    assert!(
        matches!(&next, Err(Error::Held(reason)) if reason.contains("control was missed")),
        "{next:?}"
    );
}

/// The merge's line holds the paths unquoted, so a root or an archive
/// path with a byte outside its set is refused before the root is
/// claimed: a space in the root, then a `$` in the archive.
#[test]
fn a_path_outside_the_merge_byte_set_is_rejected_before_the_root_is_claimed() {
    let case = Case::new();
    let mut spaced = plan(&case, 1);
    spaced.root = case.root.join("fuzz root");
    let mut expanded = plan(&case, 1);
    expanded.archive = case.root.join("archive$HOME");
    for plan in [spaced, expanded] {
        let ran = fuzz(&plan);
        assert!(
            matches!(&ran, Err(Error::Rejected(reason)) if reason.contains("A-Za-z0-9/._=,-")),
            "{ran:?}"
        );
        assert!(!plan.root.exists());
    }
}

/// Each byte a shell splits, quotes, expands or redirects on is refused
/// in either path, and paths of the set's bytes alone are accepted.
#[test]
fn only_the_merge_byte_set_is_accepted() {
    let plain = Path::new("/data/Fuzz-1/root_2.a=b,c");
    assert!(accepted(plain, plain).is_ok());
    assert!(accepted(Path::new(""), plain).is_err());
    for byte in " \t\n'\"\\$`;&|<>*?[]{}()~#!%:^@+\u{e9}".chars() {
        let path = format!("/data/fuzz{byte}root");
        let path = Path::new(&path);
        assert!(accepted(path, plain).is_err(), "{path:?}");
        assert!(accepted(plain, path).is_err(), "{path:?}");
    }
}

/// A kill between the swap's two renames leaves no `corpus/`: the old
/// corpus comes back by rename and the merged one is removed. A kill
/// after both leaves `corpus.old`, which is removed so the next swap's
/// rename meets no directory. The corpus each start keeps is checked by
/// its file names, and a new root gets an empty `corpus/`.
#[test]
fn a_cut_swap_is_undone_at_each_kill_point() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let fill = |name: &str, file: &str| {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    };
    fill("corpus.old", "old");
    fill("corpus.new", "merged");
    recovered(&root).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(names(&root.join("corpus")), ["old"]);
    std::fs::remove_dir_all(&root).unwrap();
    fill("corpus", "merged");
    fill("corpus.old", "old");
    recovered(&root).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(names(&root.join("corpus")), ["merged"]);
    std::fs::remove_dir_all(&root).unwrap();
    fill("corpus", "kept");
    fill("corpus.new", "merged");
    recovered(&root).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(names(&root.join("corpus")), ["kept"]);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    recovered(&root).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert!(names(&root.join("corpus")).is_empty());
}

/// A `corpus` entry that is a file fails the recovery before either copy
/// of the corpus is removed, and a symlink to a directory does too.
#[test]
fn a_corpus_that_is_no_directory_keeps_both_copies() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for directory in ["corpus.old", "corpus.new", "target"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
        std::fs::write(root.join(directory).join("input"), directory).unwrap();
    }
    std::fs::write(root.join("corpus"), "file").unwrap();
    held_as_it_stood(&root, "a file at `corpus`");
    std::fs::remove_file(root.join("corpus")).unwrap();
    std::os::unix::fs::symlink(root.join("target"), root.join("corpus")).unwrap();
    held_as_it_stood(&root, "a symlink at `corpus`");
}

/// A swap leaves the merged corpus alone.
#[test]
fn a_swap_replaces_the_corpus() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (name, file) in [("corpus", "old"), ("corpus.new", "merged")] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    }
    swapped(&root, &merge_directory(&root)).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

#[test]
fn a_swap_adopts_no_directory_that_took_the_merged_corpus_s_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::write(root.join("corpus/old"), "old").unwrap();
    let merged = crate::store::create_dir(&root.join("corpus.new")).unwrap();
    std::fs::write(root.join("corpus.new/merged"), "merged").unwrap();
    std::fs::rename(root.join("corpus.new"), root.join("aside")).unwrap();
    std::fs::create_dir(root.join("corpus.new")).unwrap();
    std::fs::write(root.join("corpus.new/theirs"), "theirs").unwrap();
    let before = snapshot(&root);
    let refused = swapped(&root, &merged).expect_err("a directory the run did not make is adopted");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(snapshot(&root), before);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

#[test]
fn a_swap_adopts_no_directory_that_takes_the_merged_corpus_s_name_during_its_sync() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::write(root.join("corpus/old"), "old").unwrap();
    let merged = crate::store::create_dir(&root.join("corpus.new")).unwrap();
    std::fs::write(root.join("corpus.new/merged"), "merged").unwrap();
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let mut replaced = false;
    let refused = crate::store::fixture::observed(
        move |step| {
            if step == Step::Sync && !replaced {
                replaced = true;
                std::fs::rename(&new, &aside).unwrap();
                std::fs::create_dir(&new).unwrap();
                std::fs::write(new.join("theirs"), "theirs").unwrap();
            }
        },
        || swapped(&root, &merged),
    );
    let refused = refused.expect_err("a directory that took the name during the sync is adopted");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("theirs"));
}

#[test]
fn a_swap_puts_back_a_directory_that_took_the_merged_corpus_s_name_ahead_of_its_rename() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::write(root.join("corpus/old"), "old").unwrap();
    let merged = crate::store::create_dir(&root.join("corpus.new")).unwrap();
    std::fs::write(root.join("corpus.new/merged"), "merged").unwrap();
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let mut replaced = false;
    let refused = crate::store::fixture::observed(
        move |step| {
            if step == Step::Rename && !replaced {
                replaced = true;
                std::fs::rename(&new, &aside).unwrap();
                std::fs::create_dir(&new).unwrap();
                std::fs::write(new.join("theirs"), "theirs").unwrap();
            }
        },
        || swapped(&root, &merged),
    );
    let refused = refused.expect_err("a directory that took the name ahead of the rename stays");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(names(&root), ["aside", "corpus", "corpus.new"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("theirs"));
}

fn swapped_under(
    script: crate::step::Script,
    root: &Path,
    merged: &crate::store::NewDir,
) -> Option<io::Result<()>> {
    let prior = crate::step::install(Some(script));
    let swap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| swapped(root, merged)));
    crate::step::install(prior);
    swap.map_err(|payload| assert!(payload.is::<crate::step::Killed>(), "the swap panicked"))
        .ok()
}

fn merged_root(root: &Path) -> crate::store::NewDir {
    std::fs::remove_dir_all(root).ok();
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::write(root.join("corpus/old"), "old").unwrap();
    let merged = crate::store::create_dir(&root.join("corpus.new")).unwrap();
    std::fs::write(root.join("corpus.new/merged"), "merged").unwrap();
    merged
}

fn substituted(root: &Path) -> impl FnMut(Step) + 'static {
    let root = root.to_path_buf();
    let mut replaced = false;
    move |step| {
        let moved = !root.join("corpus").exists() && root.join("corpus.old").exists();
        if step == Step::Rename && moved && !replaced {
            replaced = true;
            std::fs::rename(root.join("corpus.new"), root.join("aside")).unwrap();
            std::fs::create_dir(root.join("corpus.new")).unwrap();
            std::fs::write(root.join("corpus.new/theirs"), "theirs").unwrap();
        }
    }
}

#[test]
fn a_recovery_keeps_every_directory_where_a_cut_swap_left_another_directory_at_corpus() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let script = crate::step::Script {
        observe: Some(Box::new(substituted(&root))),
        nth: Some((Step::Check, 7, Outcome::Kill)),
        ..Default::default()
    };
    let cut = swapped_under(script, &root, &merged);
    assert!(cut.is_none(), "premise: the swap is killed: {cut:?}");
    assert_eq!(
        (
            snapshot(&root.join("corpus")),
            snapshot(&root.join("corpus.old"))
        ),
        (corpus("theirs"), corpus("old")),
        "premise: the kill leaves the substitute at `corpus` beside the old corpus"
    );
    held_as_it_stood(
        &root,
        "a recovery adopts a directory the swap did not verify",
    );
}

#[test]
fn a_refused_swap_puts_the_old_corpus_back_and_replaces_nothing_at_the_merged_corpus_s_name() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    for held in [None, Some("squatter")] {
        let merged = merged_root(&root);
        let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
        let mut substitute = substituted(&root);
        let new = root.join("corpus.new");
        let made = std::rc::Rc::new(std::cell::Cell::new(None));
        let squatter = std::rc::Rc::clone(&made);
        let script = crate::step::Script {
            observe: Some(Box::new(move |step| {
                substitute(step);
                if step == Step::Rename && !new.exists() && squatter.get().is_none() {
                    std::fs::create_dir(&new).unwrap();
                    if let Some(file) = held {
                        std::fs::write(new.join(file), file).unwrap();
                    }
                    squatter.set(Some(std::fs::metadata(&new).unwrap().ino()));
                }
            })),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged).expect("the swap returns");
        let new = root.join("corpus.new");
        assert_eq!(
            (
                snapshot(&root.join("corpus")),
                std::fs::metadata(&new).ok().map(|status| status.ino()),
                names(&new),
            ),
            (
                corpus("old"),
                made.get(),
                held.map(str::to_owned).into_iter().collect::<Vec<_>>()
            ),
            "{held:?}: the corpus, the directory at `corpus.new` and its entries"
        );
        let refused = refused.expect_err("a directory the run did not make is adopted");
        assert_eq!(
            refused.kind(),
            io::ErrorKind::InvalidData,
            "{held:?}: {refused}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            Some(Swap::Original(original).text()),
            "{held:?}: the record behind an exchange that put the original back"
        );
        let label = format!(
            "{held:?}: the next start removes the directory the rollback left at `corpus.old`"
        );
        held_as_it_stood(&root, &label);
        assert_eq!(
            names(&root),
            ["aside", "corpus", "corpus.new", "corpus.old", "corpus.swap"],
            "{held:?}"
        );
        assert_eq!(snapshot(&root.join("corpus")), corpus("old"), "{held:?}");
        assert_eq!(
            snapshot(&root.join("corpus.old")),
            corpus("theirs"),
            "{held:?}"
        );
        std::fs::remove_dir_all(root.join("corpus.old")).unwrap();
        std::fs::remove_dir_all(root.join("corpus.new")).unwrap();
        displaced(&root, "aside");
        let label =
            format!("{held:?}: the merged directory at `corpus` under the rollback's record");
        held_beside_the_original_at_the_merge_s_name(&root, &label);
    }
}

#[test]
fn a_swap_and_a_recovery_replace_no_directory_that_took_a_name_they_rename_to() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    std::fs::create_dir(root.join("corpus.old")).unwrap();
    std::fs::write(root.join("corpus.old/theirs"), "theirs").unwrap();
    let mut before = snapshot(&root);
    let record = Swap::Original(std::fs::metadata(root.join("corpus")).unwrap().ino());
    before.insert("corpus.swap".into(), Some(record.text().into_bytes()));
    let refused = swapped(&root, &merged).expect_err("the swap replaces `corpus.old`");
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
    assert_eq!(
        snapshot(&root),
        before,
        "a swap whose first rename failed changed the root beyond its record"
    );
    held_as_it_stood(
        &root,
        "the next start removes the directory at `corpus.old`",
    );
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("theirs"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));

    let merged = merged_root(&root);
    let taken = root.join("corpus");
    let script = crate::step::Script {
        observe: Some(Box::new(move |step| {
            if step == Step::Rename && !taken.exists() {
                std::fs::create_dir(&taken).unwrap();
            }
        })),
        ..Default::default()
    };
    let refused = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("the swap replaces the directory that took `corpus`");
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
    assert_eq!(
        names(&root),
        ["corpus", "corpus.new", "corpus.old", "corpus.swap"]
    );
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));
    assert!(names(&root.join("corpus")).is_empty());
    let label = "the next start removes the directory that took `corpus` and the merged one";
    held_as_it_stood(&root, label);

    std::fs::remove_dir_all(&root).unwrap();
    std::fs::create_dir_all(root.join("corpus.old")).unwrap();
    std::fs::write(root.join("corpus.old/old"), "old").unwrap();
    let taken = root.join("corpus");
    let refused = crate::store::fixture::observed(
        move |step| {
            if step == Step::Rename && !taken.exists() {
                std::fs::create_dir(&taken).unwrap();
            }
        },
        || recovered(&root),
    );
    let refused = refused.expect_err("the recovery replaces the directory that took `corpus`");
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    assert!(names(&root.join("corpus")).is_empty());
    held_as_it_stood(&root, "the next start removes the old corpus");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
}

#[test]
fn a_recovery_holds_on_a_pending_record_it_cannot_read_as_an_identity() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for record in [
        "",
        "1",
        "1\n\n",
        "01\n",
        " 1\n",
        "x\n",
        "1 02\n",
        "1  2\n",
        "1 2 3\n",
        "-1\n",
        "+1\n",
        "merged 1\noriginal 2",
        "merged 1\nmerged 2\n",
        "original 1\nmerged 2\n",
        "merged 1\noriginal 2\n\n",
        "merged 01\n",
        "original  1\n",
    ] {
        std::fs::remove_dir_all(&root).ok();
        for (name, file) in [("corpus", "merged"), ("corpus.old", "old")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join(file), file).unwrap();
        }
        std::fs::write(root.join("corpus.swap"), record).unwrap();
        let label = format!("{record:?}: a recovery reads the record as an identity");
        held_as_it_stood(&root, &label);
    }
}

#[test]
fn a_merge_s_cleanup_removes_its_own_directory_and_leaves_one_that_took_its_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(&root).unwrap();
    let new = root.join("corpus.new");
    let merged = crate::store::create_dir(&new).unwrap();
    std::fs::write(new.join("merged"), "merged").unwrap();
    std::fs::rename(&new, root.join("aside")).unwrap();
    discarded(&root, &merged).expect("a missing name counts as removed");
    std::fs::create_dir(&new).unwrap();
    std::fs::write(new.join("theirs"), "theirs").unwrap();
    let refused =
        discarded(&root, &merged).expect_err("a directory the run did not make is removed");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(snapshot(&new), corpus("theirs"));
    std::fs::remove_dir_all(&new).unwrap();
    std::fs::rename(root.join("aside"), &new).unwrap();
    discarded(&root, &merged).expect("the run's own directory is removed");
    assert!(names(&root).is_empty());
}

/// The directory at `corpus.new` under `root`, held as the run holds the
/// one it makes for its merge.
fn merge_directory(root: &Path) -> crate::store::NewDir {
    let merged = root.join("corpus.new");
    let entries = snapshot(&merged);
    std::fs::remove_dir_all(&merged).unwrap();
    let held = crate::store::create_dir(&merged).unwrap();
    for (name, bytes) in entries {
        std::fs::write(merged.join(name), bytes.unwrap()).unwrap();
    }
    held
}

/// The single file `name` holding its name, as a snapshot of a corpus.
fn corpus(name: &str) -> crate::store::fixture::Snapshot {
    [(PathBuf::from(name), Some(name.as_bytes().to_vec()))].into()
}

/// The swap syncs the merged corpus's filesystem before its first rename
/// and the root's directory after both renames, before it removes
/// `corpus.old`. So the merged files are durable before a rename can
/// publish them, and the old corpus stays until both renames are durable.
/// After a kill at any step, recovery restores one whole corpus: the old
/// one until the second rename and the merged one after it. After a kill
/// at any recovery step, rerunning recovery yields the same corpus, and
/// further runs leave the tree unchanged. Each tree removal is one step,
/// so each cut falls at a removal's boundary.
#[test]
fn a_swap_killed_at_each_step_is_recovered_to_one_whole_corpus() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let cut = |at: Option<usize>| {
        std::fs::remove_dir_all(&root).ok();
        for (name, file) in [("corpus", "old"), ("corpus.new", "merged")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join(file), file).unwrap();
        }
        let merged = merge_directory(&root);
        scripted(at.map(|at| (at, Outcome::Kill)), || swapped(&root, &merged))
    };
    let (swap, reached) = cut(None);
    swap.unwrap().unwrap();
    let steps = [
        Step::SyncFilesystem,
        Step::Open,
        Step::Check,
        Step::Check,
        Step::Sync,
        Step::Rename,
        Step::Check,
        Step::Sync,
        Step::Check,
        Step::Check,
        Step::Rename,
        Step::Check,
        Step::Check,
        Step::Rename,
        Step::Check,
        Step::Sync,
        Step::Rename,
        Step::Check,
        Step::Sync,
        Step::Check,
        Step::Check,
        Step::Unlink,
        Step::Sync,
        Step::Rename,
        Step::Check,
        Step::Sync,
        Step::Unlink,
        Step::Sync,
        Step::Check,
        Step::Check,
        Step::Unlink,
        Step::Sync,
    ];
    assert_eq!(reached, steps);
    let kept = [["old"; 14].as_slice(), ["merged"; 18].as_slice()].concat();
    for (at, kept) in kept.into_iter().enumerate() {
        for kill in 0.. {
            assert!(cut(Some(at)).0.is_none(), "the swap is cut at step {at}");
            let (recovery, _) = scripted([(kill, Outcome::Kill)], || recovered(&root));
            recovered(&root).unwrap();
            let label = format!("swap cut {at}, recovery cut {kill}");
            assert_eq!(names(&root), ["corpus"], "{label}");
            assert_eq!(snapshot(&root.join("corpus")), corpus(kept), "{label}");
            let after = snapshot(&root);
            recovered(&root).unwrap();
            assert_eq!(snapshot(&root), after, "{label}");
            if recovery.is_some() {
                break;
            }
        }
    }
}

#[test]
fn a_failed_lookup_in_recovery_keeps_every_copy() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (name, file) in [("corpus.old", "old"), ("corpus.new", "merged")] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    }
    let before = snapshot(&root);
    let steps = [
        (2, Step::Check),
        (3, Step::Check),
        (4, Step::Check),
        (5, Step::Open),
        (11, Step::Rename),
    ];
    for (at, step) in steps {
        std::fs::remove_file(root.join("corpus.swap")).ok();
        let failed = [(at, Outcome::Errno(libc::EIO))];
        let (recovery, reached) = scripted(failed, || recovered(&root));
        assert!(recovery.unwrap().is_err(), "step {at}");
        assert_eq!(reached.get(at), Some(&step));
        let mut after = snapshot(&root);
        let record = after.remove(Path::new("corpus.swap"));
        assert_eq!(after, before, "step {at}");
        assert_eq!(record.is_some(), step != Step::Check, "step {at}");
    }
    recovered(&root).unwrap();
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

/// A start on a root a kill left between the swap's renames, then on one
/// a kill left after both, recovers the corpus that cut keeps before it
/// counts the corpus: the old one, then the merged one, with neither
/// `corpus.old` nor `corpus.new` left.
#[test]
fn a_start_recovers_a_cut_swap_before_it_counts_the_corpus() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let layouts = [
        ([("corpus.old", "old"), ("corpus.new", "merged")], "old"),
        ([("corpus", "merged"), ("corpus.old", "old")], "merged"),
    ];
    for (layout, kept) in layouts {
        std::fs::remove_dir_all(plan.root.join("corpus")).ok();
        for (name, file) in layout {
            std::fs::create_dir_all(plan.root.join(name)).unwrap();
            std::fs::write(plan.root.join(name).join(file), file).unwrap();
        }
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        assert_eq!(session.before.into_inner(), 1, "{kept}");
        assert_eq!(snapshot(&plan.root.join("corpus")), corpus(kept));
        assert!(!plan.root.join("corpus.old").exists(), "{kept}");
        assert!(!plan.root.join("corpus.new").exists(), "{kept}");
    }
}

/// A corpus past the scan bound, 65,536 files, is held before the run
/// number advances, before a run directory exists and before the seed
/// writer runs, which here would note its start, and so is a corpus that
/// holds a subdirectory, whose files the workers would load; a corpus at
/// the bound starts. The case lowers the bound to two.
#[test]
fn a_corpus_past_its_bound_is_held_before_any_worker() {
    assert_eq!(crate::SCAN_BOUND, 65_536);
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    let noted = case.root.join("seeded");
    let script = format!(
        "#!/bin/sh\nprintf x > {}\nexec {} \"$@\"\n",
        noted.display(),
        case.root.join("worker.sh").display()
    );
    worker.program = executable(&case, "noting.sh", &script).into();
    let locked = claim(&plan.root).unwrap();
    let corpus = plan.root.join("corpus");
    std::fs::create_dir(&corpus).unwrap();
    for file in 0..3 {
        std::fs::File::create(corpus.join(file.to_string())).unwrap();
    }
    let (started_past, _) = bounded(2, || {
        started(&plan, &worker, PEN, &locked).map(|session| session.number)
    });
    assert!(
        matches!(&started_past, Err(Error::Held(reason)) if reason.contains("3 files, past the 2")),
        "{started_past:?}"
    );
    assert_eq!(names(&plan.root), ["corpus"]);
    assert!(!noted.exists());
    std::fs::remove_file(corpus.join("0")).unwrap();
    std::fs::create_dir_all(corpus.join("nested/inner")).unwrap();
    let (nested, _) = bounded(2, || {
        started(&plan, &worker, PEN, &locked).map(|session| session.number)
    });
    assert!(
        matches!(&nested, Err(Error::Held(reason)) if reason.contains("invalid data")),
        "{nested:?}"
    );
    assert_eq!(names(&plan.root), ["corpus"]);
    assert!(!noted.exists());
    std::fs::remove_dir_all(corpus.join("nested")).unwrap();
    let (number, _) = bounded(2, || {
        started(&plan, &worker, PEN, &locked).map(|session| session.number)
    });
    assert_eq!(number.unwrap(), 0);
    assert!(noted.exists());
}

/// The last 16 run directories stay, their names compared as numbers.
/// A directory whose name is no canonical run number stays as it is, and
/// so do a file and a symlink with a run number's name, which take no
/// place among the 16.
#[test]
fn the_last_sixteen_run_directories_stay() {
    let case = Case::new();
    let runs = case.root.join("runs");
    for number in 1..=22 {
        std::fs::create_dir_all(runs.join(number.to_string()).join("w0")).unwrap();
    }
    std::fs::create_dir(runs.join("notes")).unwrap();
    std::fs::create_dir(runs.join("07")).unwrap();
    std::fs::write(runs.join("30"), "file").unwrap();
    std::os::unix::fs::symlink(runs.join("notes"), runs.join("31")).unwrap();
    let above = pruned(&HeldDir::open(&runs).unwrap(), 20).unwrap();
    assert_eq!(above, [21, 22]);
    let mut kept: Vec<String> = (5..=22).map(|number: u64| number.to_string()).collect();
    kept.extend(["07", "30", "31", "notes"].map(str::to_owned));
    kept.sort();
    assert_eq!(names(&runs), kept);
}

fn recovered(root: &Path) -> io::Result<()> {
    super::recovered(&HeldDir::open(root)?)
}

fn twenty_runs(root: &Path, text: &str) {
    for number in 0..20 {
        let run = root.join("runs").join(number.to_string());
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("kept"), text).unwrap();
    }
    std::fs::create_dir_all(root.join("corpus")).unwrap();
}

fn twentieth(refused: bool) -> Record {
    let last = Last {
        run: 19,
        build: build(),
        refused: vec!["19".to_owned()],
    };
    Record {
        next: 20,
        last: refused.then_some(last),
        ..Record::default()
    }
}

#[test]
fn a_pruning_removes_no_entry_that_took_a_run_directory_s_name() {
    for (step, at, link) in [(Step::Check, 21, true), (Step::Unlink, 1, false)] {
        let case = Case::new();
        let (runs, aside) = (case.root.join("runs"), case.root.join("aside"));
        twenty_runs(&case.root, "ours");
        let held = HeldDir::open(&runs).unwrap();
        let (name, mut reached) = (runs.join("0"), 0);
        let observe = move |now| {
            reached += usize::from(now == step);
            if now == step && reached == at {
                std::fs::rename(&name, &aside).unwrap();
                match link {
                    true => std::os::unix::fs::symlink("19", &name).unwrap(),
                    false => {
                        std::fs::create_dir(&name).unwrap();
                        std::fs::write(name.join("theirs"), "theirs").unwrap();
                    }
                }
            }
        };
        let removal = crate::store::fixture::observed(observe, || pruned(&held, 19));
        assert_eq!(removal.is_ok(), link, "{removal:?}");
        let taken = runs.join("0").symlink_metadata().unwrap();
        assert_eq!(taken.is_symlink(), link);
        assert!(link || runs.join("0/theirs").exists());
        assert_eq!(std::fs::read(runs.join("19/kept")).unwrap(), b"ours");
    }
}

#[test]
fn a_pruning_removes_nothing_from_a_listing_past_the_scan_bound() {
    let case = Case::new();
    twenty_runs(&case.root, "ours");
    let before = snapshot(&case.root);
    let held = HeldDir::open(&case.root.join("runs")).unwrap();
    let (unlisted, _) = bounded(19, || pruned(&held, 19));
    assert!(unlisted.is_err());
    assert_eq!(snapshot(&case.root), before);
    bounded(20, || pruned(&held, 19)).0.unwrap();
    assert_eq!(names(&case.root.join("runs")).len(), 16);
}

#[test]
fn a_start_makes_and_removes_no_run_directory_in_a_root_that_took_the_root_s_path() {
    let moments = [
        "ahead of the start's look",
        "at the number's store",
        "behind the creation",
        "behind the look ahead of the pruning",
    ];
    for (moment, refused) in moments.into_iter().flat_map(|at| [(at, false), (at, true)]) {
        let _processes = processes();
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let locked = claim(&plan.root).unwrap();
        let (other, aside) = (case.root.join("other"), case.root.join("aside"));
        twenty_runs(&plan.root, "ours");
        twenty_runs(&other, "theirs");
        store(locked.dir(), &twentieth(refused)).unwrap();
        let session = opened(&plan, &worker, PEN, &locked).unwrap();
        let (mut ours, theirs) = (snapshot(&plan.root.join("runs")), snapshot(&other));
        let (path, away) = (plan.root.clone(), aside.clone());
        let mut exchange = Some(move || {
            std::fs::rename(&path, &away).unwrap();
            std::fs::rename(&other, &path).unwrap();
        });
        if moment == moments[0] {
            exchange.take().unwrap()();
        }
        let (mut stores, mut made, mut looked) = (0, false, false);
        let observe = move |step| {
            stores += usize::from(step == Step::Rename);
            let stored = stores == 1 && step == Step::Sync && moment == moments[1];
            made |= step == Step::Chmod;
            let behind = match moment == moments[2] {
                true => made,
                false => looked && step == Step::Stat && moment == moments[3],
            };
            looked |= made && step == Step::Check;
            if stored || behind {
                exchange.take().into_iter().for_each(|exchange| exchange());
            }
        };
        let (held, reached) = crate::store::fixture::traced(observe, || session.advance(None));
        let reason = match moment == moments[0] {
            true => "the root's path gives another runs",
            false => "runs/20 by the root's path",
        };
        assert!(
            matches!(&held, Err(Error::Held(text)) if text.contains(reason)),
            "{moment} {refused}: {held:?}"
        );
        assert_eq!(snapshot(&plan.root), theirs, "{moment} {refused}");
        let mut left = snapshot(&aside.join("runs"));
        let made = left.contains_key(Path::new("20"));
        left.retain(|path, _| !path.starts_with("20"));
        assert_eq!(made, moment != moments[0], "{moment} {refused}");
        if moment == moments[3] {
            ours.retain(|path, _| {
                !["0", "1", "2", "3", "4"]
                    .iter()
                    .any(|run| path.starts_with(run))
            });
        }
        assert_eq!(left, ours, "{moment} {refused}");
        let record = read(&aside).unwrap().unwrap();
        let last = record.last.unwrap();
        assert_eq!((record.next, last.run), (21, 20), "{moment} {refused}");
        assert_eq!(last.refused, ["20"], "{moment} {refused}");
        let stores = reached.iter().filter(|step| **step == Step::Rename).count();
        assert_eq!(stores, 1 + usize::from(moment != moments[0]), "{moment}");
    }
}

#[test]
fn a_start_recovers_the_corpus_of_the_root_it_claimed() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let (other, aside) = (case.root.join("other"), case.root.join("aside"));
    for root in [&plan.root, &other] {
        for name in ["corpus", "corpus.old", "corpus.new"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("entry"), name).unwrap();
        }
    }
    let theirs = snapshot(&other);
    std::fs::rename(&plan.root, &aside).unwrap();
    std::fs::rename(&other, &plan.root).unwrap();
    opened(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(snapshot(&plan.root), theirs);
    assert_eq!(names(&aside), ["corpus", "fuzz.json"]);
    assert_eq!(
        std::fs::read(aside.join("corpus/entry")).unwrap(),
        b"corpus"
    );
}

#[test]
fn a_start_makes_and_removes_no_run_directory_behind_a_mount() {
    use std::process::Command;
    const ID: &str = "campaign::seeds::fuzz::tests::\
        a_start_makes_and_removes_no_run_directory_behind_a_mount";
    let _processes = processes();
    if !crate::store::publish_tests::in_a_mount_namespace(ID) {
        return;
    }
    for (name, late, refused) in [
        ("", false, true),
        ("", false, false),
        ("", true, true),
        ("3", false, true),
        ("19", false, true),
    ] {
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let other = case.root.join("other");
        twenty_runs(&plan.root, "ours");
        let locked = crate::store::PrivateDir::unchecked(HeldDir::open(&plan.root).unwrap());
        twenty_runs(&other, "theirs");
        let mut record = twentieth(true);
        if !refused {
            record.last.as_mut().unwrap().refused.clear();
        }
        store(locked.dir(), &record).unwrap();
        let session = opened(&plan, &worker, PEN, &locked).unwrap();
        let (ours, theirs) = (snapshot(&plan.root.join("runs")), snapshot(&other));
        let at = plan.root.join("runs").join(name);
        let done = |command: &mut Command| command.status().unwrap().success();
        let (from, onto) = (other.join("runs").join(name), at.clone());
        let mut mount = Some(move || {
            let bound = done(Command::new("mount").arg("--bind").args([&from, &onto]));
            assert!(bound, "premise: {onto:?} is a mount");
        });
        if !late {
            mount.take().unwrap()();
        }
        let mut stores = 0;
        let observe = move |step| {
            stores += usize::from(step == Step::Rename);
            if stores == 1 && step == Step::Sync {
                mount.take().into_iter().for_each(|mount| mount());
            }
        };
        let held = crate::store::fixture::observed(observe, || session.advance(None));
        let unmounted = done(Command::new("umount").arg(&at));
        assert!(unmounted, "premise: {at:?} unmounts");
        assert!(
            matches!(&held, Err(Error::Held(_))),
            "{name:?} {late}: {held:?}"
        );
        assert_eq!(snapshot(&other), theirs, "{name:?} {late}");
        let mut left = snapshot(&plan.root.join("runs"));
        let made = left.remove(Path::new("20"));
        assert_eq!(made.is_some(), late || !name.is_empty(), "{name:?} {late}");
        assert_eq!(left, ours, "{name:?} {late}");
        let last = read(&plan.root).unwrap().unwrap().last.unwrap();
        assert_eq!(last.run, 19 + u64::from(refused), "{name:?} {late}");
        let stored = refused && name.is_empty();
        assert_eq!(!last.refused.is_empty(), stored, "{name:?} {late}");
    }
    println!("body ran {ID}");
}

/// The new run's directory is among the 16 a start keeps: with runs 0 to
/// 15 on the root, run 16 starts and run 0 goes.
#[test]
fn the_new_run_is_among_the_sixteen_kept() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    for number in 0..16 {
        std::fs::create_dir_all(plan.root.join("runs").join(number.to_string())).unwrap();
    }
    let record = Record {
        next: 16,
        failed_merges: 0,
        ..Record::default()
    };
    store(locked.dir(), &record).unwrap();
    assert_eq!(started(&plan, &worker, PEN, &locked).unwrap().number, 16);
    let mut kept: Vec<String> = (1..=16).map(|number: u64| number.to_string()).collect();
    kept.sort();
    assert_eq!(names(&plan.root.join("runs")), kept);
}

#[test]
fn a_start_prunes_no_run_directory_numbered_past_its_own() {
    for (next, stands, stays) in [
        (None, 1..18, 0..18),
        (Some(20), 21..37, 20..37),
        (Some(20), 0..37, 5..37),
    ] {
        let _processes = processes();
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let locked = claim(&plan.root).unwrap();
        for number in stands.filter(|number: &u64| Some(*number) != next) {
            let run = plan.root.join("runs").join(number.to_string());
            std::fs::create_dir_all(run.join("w0")).unwrap();
        }
        if let Some(next) = next {
            let record = Record {
                next,
                ..Record::default()
            };
            store(locked.dir(), &record).unwrap();
        }
        let started = started(&plan, &worker, PEN, &locked).map(|session| session.number);
        let mut kept: Vec<String> = stays.map(|number: u64| number.to_string()).collect();
        kept.sort();
        assert_eq!(
            names(&plan.root.join("runs")),
            kept,
            "{next:?}: {started:?}"
        );
        assert_eq!(started.unwrap(), next.unwrap_or(0));
    }
    let held = |above: &[u64]| unpruned(20, above);
    assert_eq!(held(&[]), None);
    let row = json!({
        "run": 20, "unpruned": 16, "first": "runs/21", "last": "runs/36",
        "reason": "numbered above this run: fuzz.json was lost or is older than runs/",
    });
    let above: Vec<u64> = (21..37).collect();
    assert_eq!(held(&above), Some(row.to_string()));
}

/// A start whose seed writer fails still keeps 16 run directories, the
/// failed run's among them: two failed starts on runs 0 to 15 leave runs
/// 2 to 17.
#[test]
fn a_start_whose_seeds_fail_keeps_sixteen_run_directories() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    worker.program = executable(&case, "failing.sh", "#!/bin/sh\nexit 1\n").into();
    let locked = claim(&plan.root).unwrap();
    for number in 0..16 {
        std::fs::create_dir_all(plan.root.join("runs").join(number.to_string())).unwrap();
    }
    let record = Record {
        next: 16,
        failed_merges: 0,
        ..Record::default()
    };
    store(locked.dir(), &record).unwrap();
    for _ in 0..2 {
        let failed = started(&plan, &worker, PEN, &locked).map(|session| session.number);
        assert!(
            matches!(&failed, Err(Error::Held(reason)) if reason.contains("seeds")),
            "{failed:?}"
        );
    }
    let mut kept: Vec<String> = (2..=17).map(|number: u64| number.to_string()).collect();
    kept.sort();
    assert_eq!(names(&plan.root.join("runs")), kept);
}

/// Each form's `-rss_limit_mb` is three quarters of its pen's memory limit
/// in MiB. The default 8 GiB pen sets `-rss_limit_mb=6144`, leaving 2 GiB
/// below the pen's memory limit. If rounding yields 0 MiB, the threshold
/// is 1 MiB because libFuzzer treats 0 as unlimited.
#[test]
fn each_fuzz_form_carries_the_limits_and_its_own_artifact_prefix() {
    for (artifacts, memory, rss, tail) in [
        ("/r/runs/3/w1", MEMORY, "6144", "/r/corpus"),
        ("/r/runs/3/merge", MEMORY, "6144", "-merge=1"),
        ("/r/runs/3/w0", PEN.memory, "48", "/r/corpus"),
        ("/r/runs/3/w0", (1 << 20) + 1, "1", "/r/corpus"),
    ] {
        let form = super::bounded(Path::new(artifacts), memory, [OsString::from(tail)]);
        let expected = [
            "--fuzz",
            "campaign",
            "--artifacts",
            artifacts,
            "--",
            "-max_len=65536",
            "-timeout=60",
            &format!("-rss_limit_mb={rss}"),
            &format!("-artifact_prefix={artifacts}/"),
            tail,
        ];
        assert_eq!(form, expected.map(OsString::from));
    }
}

/// Help mode probes whether the worker accepts `-merge=1` before running a
/// corpus merge.
#[test]
fn the_merge_probe_rejects_a_worker_that_refuses_a_merge() {
    let _processes = processes();
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir(&root).unwrap();
    let noted = case.root.join("probe");
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    let accepting = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" \"$PWD\" \"${{CARGO_MANIFEST_DIR+inherited}}:$KEPT\" \
         > {}\nexit 0\n",
        noted.display()
    );
    worker.program = executable(&case, "accepting.sh", &accepting).into();
    merging(&worker, &root, PEN.memory).unwrap();
    let root_text = root.display().to_string();
    let argv = std::fs::read_to_string(&noted).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "--fuzz",
            "campaign",
            "--artifacts",
            &root_text,
            "--",
            "-max_len=65536",
            "-timeout=60",
            "-rss_limit_mb=48",
            &format!("-artifact_prefix={root_text}/"),
            "-merge=1",
            &format!("-merge_control_file={root_text}/merge.txt"),
            "-help=1",
            &root_text,
            ":kept",
        ]
    );
    assert!(names(&root).is_empty());
    let refusing = "#!/bin/sh\nfor arg; do case $arg in -merge=*) exit 2;; esac; done\nexit 0\n";
    worker.program = executable(&case, "refusing.sh", refusing).into();
    let refused = merging(&worker, &root, PEN.memory);
    assert!(
        matches!(&refused, Err(Error::Rejected(reason)) if reason.contains("corpus merge")),
        "{refused:?}"
    );
    assert!(names(&root).is_empty());
}

/// A spawn failure identifies a host-side startup error.
#[test]
fn the_merge_probe_holds_a_worker_that_cannot_start() {
    let _processes = processes();
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir(&root).unwrap();
    let mut worker = worker(&case, "worker.sh", PASSING, COPYING);
    let unstartable = case.root.join("unstartable");
    std::fs::write(&unstartable, "").unwrap();
    worker.program = unstartable.into();
    let held = merging(&worker, &root, PEN.memory);
    assert!(
        matches!(&held, Err(Error::Held(reason)) if reason.contains("it cannot run")),
        "{held:?}"
    );
    assert!(names(&root).is_empty());
}

/// The monitor's bounds are 180 seconds past the deadline,
/// 1,800 seconds for a merge and 64 MiB of output. Past its kill time a
/// process has passed the time bound, whatever its output; before it, the
/// output bound alone applies.
#[test]
fn the_bounds_are_three_minutes_half_an_hour_and_64_mib_with_time_first() {
    assert_eq!(BOUNDS.grace, Duration::from_secs(180));
    assert_eq!(BOUNDS.merge, Duration::from_secs(1_800));
    assert_eq!(BOUNDS.output, 64 << 20);
    let now = Instant::now();
    let (past, ahead) = (now - Duration::from_secs(1), now + Duration::from_secs(1));
    assert_eq!(BOUNDS.passed(now, past, 0), Some("time"));
    assert_eq!(BOUNDS.passed(now, past, u64::MAX), Some("time"));
    assert_eq!(BOUNDS.passed(now, ahead, (64 << 20) + 1), Some("output"));
    assert_eq!(BOUNDS.passed(now, ahead, 64 << 20), None);
}

/// A run's number is stored before its directory exists, so after a run
/// killed once its directory exists the next run takes the next number
/// and its seed writer, which fails at a seed file that exists, writes
/// into a new directory.
#[test]
fn a_killed_runs_number_is_not_taken_again() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(killed.number, 0);
    assert_eq!(killed.bounds.grace, BOUNDS.grace);
    assert_eq!(killed.bounds.merge, BOUNDS.merge);
    assert_eq!(killed.bounds.output, BOUNDS.output);
    let seeds = killed.directory.join("seeds");
    let argv = std::fs::read_to_string(seeds.join("argv")).unwrap();
    let expected = [
        "--seeds".to_owned(),
        "campaign".to_owned(),
        seeds.display().to_string(),
        killed.directory.display().to_string(),
        ":kept".to_owned(),
    ];
    assert_eq!(argv.lines().collect::<Vec<_>>(), expected);
    drop(killed);
    let next = started(&plan, &worker, PEN, &locked);
    assert_eq!(
        next.as_ref().map(|next| next.number).ok(),
        Some(1),
        "{:?}",
        next.as_ref().err()
    );
    let next = next.unwrap();
    assert_eq!(
        names(&next.directory.join("seeds")),
        ["argv", "upload.input"]
    );
    let stored = read(&plan.root).unwrap().unwrap();
    let last = Last {
        run: 1,
        build: build(),
        refused: Vec::new(),
    };
    assert_eq!((stored.next, stored.last), (2, Some(last)));
}

/// The run number is stored before its directory is made: a start that
/// fails at the creation of `runs/0`, which a directory already holds,
/// has stored the next number 1, and the next start takes run 1 and
/// writes its seeds there.
#[test]
fn the_run_number_is_stored_before_its_directory_is_made() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    std::fs::create_dir_all(plan.root.join("runs/0")).unwrap();
    let cut = started(&plan, &worker, PEN, &locked).map(|session| session.number);
    assert!(matches!(cut, Err(Error::Held(_))), "{cut:?}");
    assert_eq!(read(&plan.root).unwrap().unwrap().next, 1);
    assert!(names(&plan.root.join("runs/0")).is_empty());
    let next = started(&plan, &worker, PEN, &locked).unwrap();
    assert_eq!(next.number, 1);
    assert_eq!(
        names(&next.directory.join("seeds")),
        ["argv", "upload.input"]
    );
}

/// A `fuzz.json` that does not parse as a record is held, and a valid
/// record padded past the size bound is unreadable, at the start and in
/// the status. The refused start has recovered the corpus by then, as
/// every start does first, and it stores no run number, makes no run
/// directory and runs no seed writer; the record's bytes stay.
#[test]
fn an_unreadable_record_holds_the_start_and_stays() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let path = plan.root.join("fuzz.json");
    let mut padded = br#"{"next": 1, "failed_merges": 0}"#.to_vec();
    padded.resize(usize::try_from(RECORD_BOUND).unwrap(), b' ');
    std::fs::write(&path, &padded).unwrap();
    assert!(status(&plan.root).unwrap().is_some());
    padded.push(b' ');
    let refusing = |build: String, refused: &str| {
        let last = format!(r#"{{"run": 0, "build": "{build}", "refused": [{refused}]}}"#);
        format!(r#"{{"next": 1, "failed_merges": 0, "last": {last}}}"#).into_bytes()
    };
    let last = |build: String| refusing(build, "");
    for refused in ["", r#""w0", "merge", "0""#] {
        std::fs::write(&path, refusing("b".repeat(64), refused)).unwrap();
        assert!(status(&plan.root).unwrap().is_some(), "{refused}");
    }
    let keyed = |next: u64, run: u64, keys: &str| {
        let last = format!(r#"{{"run": {run}, "build": "{}"}}"#, "b".repeat(64));
        let record = format!(r#""failed_merges": 0, "last": {last}, "keys": {{{keys}}}"#);
        format!(r#"{{"next": {next}, {record}}}"#).into_bytes()
    };
    let long = |length: usize| format!(r#""{}": 1"#, "k".repeat(length));
    for keys in [r#""a": 1, "b": 2"#, &long(256)] {
        std::fs::write(&path, keyed(8, 7, keys)).unwrap();
        assert!(status(&plan.root).unwrap().is_some(), "{keys}");
    }
    let expected = |found: &Result<u64, Error>, oversized: bool| match found {
        Err(Error::Unreadable(crate::store::Unreadable::Oversize)) => oversized,
        Err(Error::Held(_)) => !oversized,
        _ => false,
    };
    for (bytes, oversized) in [
        (b"{\"next\": -1}".to_vec(), false),
        (last("b".repeat(63)), false),
        (refusing("b".repeat(64), r#""w00""#), false),
        (refusing("b".repeat(64), r#""1""#), false),
        (refusing("b".repeat(64), r#""merge", "merge""#), false),
        (refusing("b".repeat(64), r#""w0", "w00""#), false),
        (keyed(2, 0, ""), false),
        (keyed(1, 1, ""), false),
        (keyed(0, 1, ""), false),
        (keyed(1, 0, r#""a": 1, "a": 2"#), false),
        (keyed(1, 0, &long(257)), false),
        (keyed(1, 0, r#""a": 0"#), false),
        (
            br#"{"next": 0, "next": 0, "failed_merges": 0}"#.to_vec(),
            false,
        ),
        (padded, true),
    ] {
        std::fs::write(&path, &bytes).unwrap();
        let refused = started(&plan, &worker, PEN, &locked).map(|session| session.number);
        assert!(expected(&refused, oversized), "{refused:?}");
        let status = status(&plan.root).map(|_| 0);
        assert!(expected(&status, oversized), "{status:?}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(names(&plan.root), ["corpus", "fuzz.json"]);
    }
}

/// `fuzz-status` reads `fuzz.json` while a run holds the root's lock and
/// leaves every file of the root as it was: a cut corpus swap stays, and
/// `fuzz.json` keeps its inode, which a rewrite of the same bytes would
/// change. A root no run has written has no status.
#[test]
fn the_status_reads_fuzz_json_and_writes_nothing_while_a_run_holds_the_root() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let locked = claim(&root).unwrap();
    assert_eq!(status(&root).unwrap(), None);
    assert!(names(&root).is_empty());
    let record = Record {
        next: 7,
        failed_merges: 2,
        ..Record::default()
    };
    store(locked.dir(), &record).unwrap();
    for directory in ["corpus.old", "corpus.new/x"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    let inode = |path: &Path| std::os::unix::fs::MetadataExt::ino(&path.metadata().unwrap());
    let (before, record_inode) = (snapshot(&root), inode(&root.join("fuzz.json")));
    assert_eq!(
        status(&root).unwrap(),
        Some(json!({
            "next": 7, "failed_merges": 2, "last": null, "alarm": false, "keys": {},
            "control": {"caught": 0, "missed": 0}, "runs": [],
        }))
    );
    assert_eq!(snapshot(&root), before);
    assert_eq!(inode(&root.join("fuzz.json")), record_inode);
}

fn recorded(case: &Case, record: &Record) -> PathBuf {
    let root = case.root.join("fuzz");
    let locked = claim(&root).unwrap();
    store(locked.dir(), record).unwrap();
    std::fs::create_dir(root.join("runs")).unwrap();
    root
}

/// For an unread `run.json`, status reports the run number,
/// `record: "unread"`, and the reason. `keys` counts worker failures by
/// key.
#[test]
fn the_status_lists_each_kept_run_by_its_record() {
    let case = Case::new();
    let root = recorded(&case, &numbered_from(13));
    let runs = root.join("runs");
    let write = |number: &str, text: &str| {
        std::fs::create_dir(runs.join(number)).unwrap();
        std::fs::write(runs.join(number).join("run.json"), text).unwrap();
    };
    write(
        "3",
        r#"{"run": 3, "ended": 30, "ending": "deadline", "failed": 0, "merge": {"adopted": true},
            "workers": [{"key": null, "rerun": null}], "seconds": 60}"#,
    );
    write(
        "4",
        r#"{"run": 4, "ended": 40, "ending": "failed workers", "failed": 4, "merge": null,
            "workers": [{"key": "b", "rerun": null}, {"key": "a", "rerun": null},
                        {"key": null, "rerun": null}, {"key": "b", "rerun": "unreproduced"},
                        {"key": "b", "rerun": null}]}"#,
    );
    std::fs::create_dir(runs.join("5")).unwrap();
    write(
        "6",
        r#"{"run": 6, "ended": "x", "ending": "deadline", "failed": 0, "workers": []}"#,
    );
    write(
        "7",
        r#"{"run": 7, "ended": 70, "ending": "deadline", "workers": []}"#,
    );
    std::fs::create_dir_all(runs.join("8/run.json")).unwrap();
    write(
        "9",
        r#"{"run": 9, "ended": 90, "ending": "deadline", "failed": 0, "merge": {"adopted": false},
                   "workers": []}"#,
    );
    let whole = r#""ended": 1, "ending": "deadline", "failed": 0, "merge": null, "workers": []"#;
    write("11", &format!(r#"{{"run": 12, {whole}}}"#));
    write("12", &format!("{{{whole}}}"));
    for other in ["x", "07", "+1"] {
        write(other, "{}");
    }
    std::fs::write(runs.join("10"), "{}").unwrap();
    let before = snapshot(&root);
    let status = status(&root).unwrap().unwrap();
    let listed = status["runs"].as_array().unwrap();
    assert_eq!(
        listed[..3],
        [
            json!({"run": 3, "ended": 30, "ending": "deadline", "failed": 0, "merge": true,
                   "keys": {}}),
            json!({"run": 4, "ended": 40, "ending": "failed workers", "failed": 4,
                   "merge": null,
                   "keys": {"a": {"failures": 1, "rerun": null},
                            "b": {"failures": 3, "rerun": "unreproduced"}}}),
            json!({"run": 5, "record": "absent"}),
        ]
    );
    let unread = |entry: &Value, number: u64, reason: &str| {
        assert_eq!(entry["run"], number);
        assert_eq!(entry["record"], "unread");
        let found = entry["reason"].as_str().unwrap();
        assert!(found.contains(reason), "{found}");
        assert_eq!(entry.as_object().unwrap().len(), 3, "{entry}");
    };
    unread(&listed[3], 6, "expected u64");
    unread(&listed[4], 7, "missing field `failed`");
    unread(&listed[5], 8, "no regular file");
    assert_eq!(
        listed[6],
        json!({"run": 9, "ended": 90, "ending": "deadline", "failed": 0, "merge": false,
               "keys": {}})
    );
    unread(&listed[7], 11, "the record names run 12");
    unread(&listed[8], 12, "missing field `run`");
    assert_eq!(listed.len(), 9);
    assert_eq!(snapshot(&root), before);
}

#[test]
fn a_run_record_that_lacks_a_member_reads_unread() {
    let case = Case::new();
    let root = recorded(&case, &numbered_from(4));
    let runs = root.join("runs");
    let whole = json!({"ended": 10, "ending": "deadline", "failed": 1, "merge": null,
                       "workers": [{"key": "a", "rerun": null}]});
    let mut lacking = [whole.clone(), whole.clone(), whole.clone()];
    lacking[0].as_object_mut().unwrap().remove("merge");
    lacking[1]["workers"][0]
        .as_object_mut()
        .unwrap()
        .remove("key");
    lacking[2]["workers"][0]
        .as_object_mut()
        .unwrap()
        .remove("rerun");
    for (number, record) in [&whole].into_iter().chain(&lacking).enumerate() {
        let run = runs.join(number.to_string());
        std::fs::create_dir(&run).unwrap();
        let mut record = record.clone();
        record["run"] = json!(number);
        std::fs::write(run.join("run.json"), record.to_string()).unwrap();
    }
    let status = status(&root).unwrap().unwrap();
    let listed = status["runs"].as_array().unwrap();
    assert_eq!(
        listed[0],
        json!({"run": 0, "ended": 10, "ending": "deadline", "failed": 1, "merge": null,
               "keys": {"a": {"failures": 1, "rerun": null}}})
    );
    for (entry, member) in listed[1..].iter().zip(["merge", "key", "rerun"]) {
        assert_eq!(entry["record"], "unread", "{entry}");
        let reason = entry["reason"].as_str().unwrap();
        assert!(
            reason.contains(&format!("missing field `{member}`")),
            "{reason}"
        );
    }
    assert_eq!(listed.len(), 4);
}

/// Status lists runs in ascending numeric order.
#[test]
fn the_status_lists_the_runs_a_root_keeps() {
    for (next, stands, runs, from_next) in [
        (18, 0..18, 2..18, None),
        (21, 0..37, 5..21, Some((16, 21, 36))),
        (0, 1..18, 0..0, Some((17, 1, 17))),
    ] {
        let case = Case::new();
        let root = recorded(&case, &numbered_from(next));
        for number in stands {
            std::fs::create_dir(root.join("runs").join(number.to_string())).unwrap();
        }
        let status = status(&root).unwrap().unwrap();
        let absent = runs.map(|run: u64| json!({"run": run, "record": "absent"}));
        assert_eq!(status["runs"], Value::from_iter(absent), "{next}");
        let from_next = from_next
            .map(|(count, first, last)| json!({"count": count, "first": first, "last": last}));
        assert_eq!(status.get("runs_from_next"), from_next.as_ref(), "{next}");
    }
}

fn numbered_from(next: u64) -> Record {
    Record {
        next,
        ..Record::default()
    }
}

#[test]
fn a_runs_entry_that_is_no_directory_holds_the_status() {
    let case = Case::new();
    let root = recorded(&case, &Record::default());
    std::fs::remove_dir(root.join("runs")).unwrap();
    std::fs::write(root.join("runs"), "").unwrap();
    let held = status(&root);
    assert!(matches!(held, Err(Error::Held(_))), "{held:?}");
}

/// A merge that exited with `code` and left the cause `cause`.
fn merge(code: i32, cause: Option<&str>) -> Option<Merged> {
    use std::os::unix::process::ExitStatusExt;
    Some(Merged {
        ended: Ended {
            status: Some(ExitStatus::from_raw(code << 8)),
            killed: None,
            out_of_memory: false,
            counts: None,
            output: "merge.stderr".into(),
            stopped: false,
            filed: None,
        },
        cause: cause.map(str::to_owned),
        files: 1,
        attempts: Some(1),
    })
}

/// `run.json` reports the corpus the workers start from and the time the
/// start completed. A start that files a killed run's failure removes the
/// failing input's corpus copy before `corpus.before` is counted. The
/// seed writer of the second start takes over a second and then notes
/// the time, and `started` is no earlier than that note, which a stamp
/// taken before the seed writer ended precedes by a second.
#[test]
fn a_runs_record_takes_its_corpus_count_and_start_after_the_leftover_intake() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let mut slow = worker_with(&case, "slow.sh", PASSING, COPYING, "exit 0");
    let done = case.root.join("done");
    let seeds = format!("#!/bin/sh\nsleep 1.1\ndate +%s > '{}'\n", done.display());
    slow.program = executable(&case, "seeds.sh", &seeds).into();
    let locked = claim(&plan.root).unwrap();
    let killed = started(&plan, &worker, PEN, &locked).unwrap();
    let artifacts = killed.directory.join("w0");
    std::fs::create_dir(&artifacts).unwrap();
    std::fs::write(artifacts.join("first-failure.input"), "i").unwrap();
    std::fs::write(artifacts.join("first-failure.claim"), "a claim\n").unwrap();
    std::fs::write(plan.root.join("corpus/same"), "i").unwrap();
    std::fs::write(plan.root.join("corpus/other"), "o").unwrap();
    drop(killed);
    let session = opened(&plan, &slow, PEN, &locked).unwrap();
    session.advance(None).unwrap();
    let directory = session.directory.clone();
    let ran = Ran {
        ending: "deadline",
        workers: Vec::new(),
        after: 1,
        merge: None,
    };
    session.closed(&ran, Ok(())).unwrap();
    let record = json(&directory.join("run.json"));
    assert_eq!(record["corpus"]["before"], 1);
    let done: u64 = std::fs::read_to_string(done)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(record["started"].as_u64().unwrap() >= done, "{record}");
}

/// A failed closing verification is recorded in `run.json` and fails the
/// run as held, once `fuzz.json` is replaced with the run's count of
/// failed merges, and the root stays usable: the next run starts with the
/// next number.
#[test]
fn a_failed_closing_check_is_recorded_and_the_root_stays_usable() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let directory = session.directory.clone();
    let ran = Ran {
        ending: "deadline",
        workers: Vec::new(),
        after: 0,
        merge: merge(1, Some("the merge ended with exit status: 1")),
    };
    let closed = session.closed(&ran, Err("the archive after the run: changed".into()));
    assert!(
        matches!(&closed, Err(Error::Held(reason)) if reason.ends_with("changed")),
        "{closed:?}"
    );
    let record = json(&directory.join("run.json"));
    assert_eq!(record["archive"], "the archive after the run: changed");
    assert_eq!(record["build"], build().as_str());
    assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, 1);
    assert_eq!(started(&plan, &worker, PEN, &locked).unwrap().number, 1);
}

/// The count of failed merges in a row, from two: an adopted merge sets
/// it to 0; an unadopted merge of a run that reached its deadline adds 1,
/// whether it exited nonzero or wrote nothing; a merge a stop ended, and
/// a run a stop kept from its merge, leave it at 2. Each record names the
/// merge's adoption and cause.
#[test]
fn the_failed_merge_count_follows_each_merge_end() {
    let _processes = processes();
    let cases = [
        ("deadline", merge(0, None), 0, Some(true)),
        ("deadline", merge(1, Some("exited 1")), 3, Some(false)),
        ("deadline", merge(0, Some("empty")), 3, Some(false)),
        ("signal", merge(0, Some("a stop came")), 2, Some(false)),
        ("signal", None, 2, None),
    ];
    for (ending, merged, failed, adopted) in cases {
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let locked = claim(&plan.root).unwrap();
        let two = Record {
            next: 0,
            failed_merges: 2,
            ..Record::default()
        };
        store(locked.dir(), &two).unwrap();
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let cause = merged.as_ref().map(|merged| merged.cause.clone());
        let ran = Ran {
            ending,
            workers: Vec::new(),
            after: 0,
            merge: merged,
        };
        let record = session.closed(&ran, Ok(())).unwrap();
        assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, failed);
        assert_eq!(record["merge"]["adopted"].as_bool(), adopted);
        assert_eq!(
            record["merge"]["cause"].as_str().map(str::to_owned),
            cause.flatten()
        );
    }
}

/// The counts line kept is the last line the `campaign` target printed,
/// whatever the lines after it, and a file without one keeps none.
#[test]
fn the_last_counts_line_is_kept() {
    let case = Case::new();
    let log = case.root.join("w0.stderr");
    std::fs::write(
        &log,
        "fuzz: campaign executed=1\n#2 NEW cov: 3\nfuzz: campaign executed=9 pass=8\n\
         fuzz: audited and tore down planted\nDone 9 runs\n",
    )
    .unwrap();
    assert_eq!(
        counts(&crate::store::open_host(&log).unwrap()).as_deref(),
        Some("fuzz: campaign executed=9 pass=8")
    );
    std::fs::write(&log, "#2 NEW cov: 3\n").unwrap();
    assert_eq!(counts(&crate::store::open_host(&log).unwrap()), None);
}

/// The counts line is read from the last 64 KiB of the output: a later
/// line past the first 64 KiB is the one kept, and a line before the last
/// 64 KiB is read as none.
#[test]
fn the_counts_line_is_read_from_the_last_64_kib() {
    let case = Case::new();
    let log = case.root.join("w0.stderr");
    let filler = "#2 NEW cov: 3\n".repeat(6_000);
    std::fs::write(
        &log,
        format!("fuzz: campaign executed=1\n{filler}fuzz: campaign executed=2\n"),
    )
    .unwrap();
    assert_eq!(
        counts(&crate::store::open_host(&log).unwrap()).as_deref(),
        Some("fuzz: campaign executed=2")
    );
    std::fs::write(&log, format!("fuzz: campaign executed=1\n{filler}")).unwrap();
    assert_eq!(counts(&crate::store::open_host(&log).unwrap()), None);
    let line = "fuzz: campaign executed=3\n";
    let edge = format!("{line}{}", "x".repeat(65_536 - line.len()));
    std::fs::write(&log, &edge).unwrap();
    assert_eq!(
        counts(&crate::store::open_host(&log).unwrap()).as_deref(),
        Some("fuzz: campaign executed=3")
    );
    std::fs::write(&log, format!("{edge}x")).unwrap();
    assert_eq!(counts(&crate::store::open_host(&log).unwrap()), None);
}

/// A FIFO with no writer at a log's name reads as no counts line, and
/// the read returns at once.
#[test]
fn a_fifo_at_a_logs_name_reads_as_no_counts_line() {
    let _processes = processes();
    let case = Case::new();
    let log = case.root.join("w0.stderr");
    let made = std::process::Command::new("mkfifo")
        .arg(&log)
        .status()
        .unwrap();
    assert!(made.success());
    let (sent, received) = std::sync::mpsc::channel();
    let path = log.clone();
    std::thread::spawn(move || {
        let log = crate::store::open_host(&path).ok();
        sent.send(log.and_then(|log| counts(&log))).unwrap()
    });
    let read = received.recv_timeout(Duration::from_secs(10));
    assert_eq!(read, Ok(None));
}

/// A second command on a root another command holds ends busy before it
/// writes a file there.
#[test]
fn a_second_command_on_the_root_ends_busy_before_it_writes() {
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.cgroup = PathBuf::from("/sys/fs/cgroup/absent");
    let _claimed = claim(&plan.root).unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(ran, Err(Error::Store(crate::store::Error::Busy))),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
}

/// A command whose cgroup root another command holds ends busy before it
/// writes a file under its root.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_second_command_on_the_cgroup_root_ends_busy_before_it_writes() {
    let _processes = processes();
    let host = Delegation::new("fuzz-busy");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.cgroup = host.root.clone();
    let _held = pen::claim(&host.root).unwrap().unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(ran, Err(Error::Store(crate::store::Error::Busy))),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
}

/// The archive is verified before the run takes a number: an archive
/// whose worker differs from its build record, and a directory that
/// holds no archive, each end the command with no `fuzz.json`, no corpus
/// and no run directory.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_archive_that_fails_verification_starts_no_run() {
    let _processes = processes();
    let host = Delegation::new("fuzz-archive");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.cgroup = host.root.clone();
    crate::archive::publish(&plan.archive, &crate::archive::publish_tests::built()).unwrap();
    let program = plan.archive.join("worker");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut bytes = std::fs::read(&program).unwrap();
    bytes.push(0);
    std::fs::write(&program, bytes).unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(&ran, Err(error) if error.to_string().contains("worker differs from its build record")),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
    std::fs::remove_dir_all(&plan.archive).unwrap();
    crate::store::create_dir(&plan.archive).unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(&ran, Err(error) if error.to_string().contains("build")),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
}

/// `/usr/bin/false` fails every invocation. The `corpus merge` reason
/// distinguishes a `-merge=1` probe failure from other rejections.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_archive_whose_worker_refuses_a_merge_starts_no_run() {
    let _processes = processes();
    let host = Delegation::new("fuzz-refused-merge");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.cgroup = host.root.clone();
    let built = crate::archive::publish_tests::built_from(Path::new("/usr/bin/false"));
    crate::archive::publish(&plan.archive, &built).unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(&ran, Err(Error::Rejected(reason)) if reason.contains("corpus merge")),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
}

/// A file a worker adds to the corpus is in the corpus the next run's
/// worker reads, when no merge replaced it: the first run's merge fails
/// here. Each run's record names each worker's exit and last counts line.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_file_a_worker_adds_is_in_the_next_runs_corpus() {
    let _processes = processes();
    let host = Delegation::new("fuzz-kept");
    let case = Case::new();
    let plan = plan(&case, 2);
    let adding = worker(
        &case,
        "adding.sh",
        &format!("printf x > \"$corpus/added-$$\"\n{PASSING}"),
        "exit 1",
    );
    let first = run(&plan, &adding, &host, BOUNDS);
    assert_eq!(first["corpus"]["before"], 0);
    assert_eq!(first["corpus"]["after"], 2);
    let worker_record = |output: &str| {
        json!({
            "code": 0, "signal": null, "killed": null, "out_of_memory": false,
            "key": null, "rerun": null,
            "counts": "fuzz: campaign executed=3 pass=3", "output": output,
        })
    };
    assert_eq!(
        first["workers"],
        json!([worker_record("w0.stderr"), worker_record("w1.stderr")])
    );
    let listing = worker(
        &case,
        "listing.sh",
        &format!("ls \"$corpus\" > \"$artifacts/listing\"\n{PASSING}"),
        "exit 1",
    );
    let second = run(&plan, &listing, &host, BOUNDS);
    assert_eq!(second["run"], 1);
    assert_eq!(second["corpus"]["before"], 2);
    let listed = std::fs::read_to_string(plan.root.join("runs/1/w0/listing")).unwrap();
    assert_eq!(
        listed
            .lines()
            .filter(|name| name.starts_with("added-"))
            .count(),
        2
    );
}

/// A merge that writes a file and exits 1, and a merge that exits 0 with
/// only a directory in `corpus.new`, each leave the corpus as it was,
/// name their cause in `run.json` and add to the failed merges in a row;
/// a merge that writes a file replaces the corpus with what it wrote and
/// sets that count to 0. The first run pins the seed writer's, the
/// workers' and the merge's command lines and working directories, and
/// the environment each receives: the approved `KEPT` alone. The workers'
/// and the merge's `-rss_limit_mb` is 48, three quarters of the pen's
/// 64 MiB.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_merge_replaces_the_corpus_only_when_it_exits_0_with_a_file() {
    let _processes = processes();
    let host = Delegation::new("fuzz-merge");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 2;
    let adding = format!("printf x > \"$corpus/added-$$\"\n{PASSING}");
    let cases = [
        (
            "failing.sh",
            "printf p > \"$new/partial\"\nexit 1",
            "the merge ended with exit status: 1",
            1,
        ),
        (
            "empty.sh",
            "mkdir \"$new/nested\"\nexit 0",
            "the merge left no regular file alone in corpus.new",
            2,
        ),
    ];
    for (run_number, (name, merge, cause, failed)) in (1..).zip(cases) {
        let corpus = plan.root.join("corpus");
        let before = if corpus.exists() {
            names(&corpus)
        } else {
            Vec::new()
        };
        let record = run(&plan, &worker(&case, name, &adding, merge), &host, BOUNDS);
        assert_eq!(record["merge"]["adopted"], false, "{name}");
        assert_eq!(record["merge"]["cause"], cause, "{name}");
        assert_eq!(record["corpus"]["merged"], run_number, "{name}");
        let kept = names(&plan.root.join("corpus"));
        assert_eq!(kept.len(), run_number, "{name}");
        assert!(before.iter().all(|file| kept.contains(file)), "{name}");
        assert!(kept.iter().all(|file| file.starts_with("added-")), "{name}");
        let byte = |file: &String| std::fs::read(corpus.join(file)).unwrap() == b"x";
        assert!(kept.iter().all(byte), "{name}");
        assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, failed);
        assert!(!plan.root.join("corpus.new").exists(), "{name}");
    }
    let run0 = plan.root.join("runs/0");
    let lines = |path: &str| -> Vec<String> {
        let text = std::fs::read_to_string(run0.join(path)).unwrap();
        text.lines().map(str::to_owned).collect()
    };
    let (root, run0_text) = (plan.root.display(), run0.display());
    let seeds = format!("{run0_text}/seeds");
    assert_eq!(
        lines("seeds/argv"),
        [
            "--seeds",
            "campaign",
            &seeds,
            &run0_text.to_string(),
            ":kept"
        ]
    );
    let w0 = format!("{run0_text}/w0");
    assert_eq!(
        lines("w0.argv"),
        [
            "--fuzz",
            "campaign",
            "--artifacts",
            &w0,
            "--",
            "-max_len=65536",
            "-timeout=60",
            "-rss_limit_mb=48",
            &format!("-artifact_prefix={w0}/"),
            "-max_total_time=2",
            &format!("{root}/corpus"),
            &seeds,
            &run0_text.to_string(),
            ":kept",
        ]
    );
    let artifacts = format!("{run0_text}/merge");
    assert_eq!(
        lines("merge.argv"),
        [
            "--fuzz",
            "campaign",
            "--artifacts",
            &artifacts,
            "--",
            "-max_len=65536",
            "-timeout=60",
            "-rss_limit_mb=48",
            &format!("-artifact_prefix={artifacts}/"),
            "-merge=1",
            &format!("-merge_control_file={run0_text}/merge.txt"),
            &format!("{root}/corpus.new"),
            &format!("{root}/corpus"),
            &seeds,
            &run0_text.to_string(),
            ":kept",
        ]
    );
    let merging = worker(
        &case,
        "merging.sh",
        &adding,
        "printf m > \"$new/merged\"\nexit 0",
    );
    let record = run(&plan, &merging, &host, BOUNDS);
    assert_eq!(record["merge"]["adopted"], true);
    assert_eq!(record["merge"]["cause"], Value::Null);
    assert_eq!(record["corpus"]["after"], 3);
    assert_eq!(record["corpus"]["merged"], 1);
    assert_eq!(names(&plan.root.join("corpus")), ["merged"]);
    assert_eq!(
        std::fs::read(plan.root.join("corpus/merged")).unwrap(),
        b"m"
    );
    assert_eq!(names(&plan.root), ["corpus", "fuzz.json", "runs"]);
    assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, 0);
}

/// A SIGINT pending when the workers would start, as one that arrived
/// while the seeds were written, starts no worker and no merge, and the
/// run's record says a signal ended it.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_signal_pending_at_the_start_starts_no_worker_and_no_merge() {
    let _processes = processes();
    let host = Delegation::new("fuzz-pending");
    let case = Case::new();
    let plan = plan(&case, 2);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    crate::sys::block_interruptions().unwrap();
    crate::sys::interrupt(libc::SIGINT).unwrap();
    let record = run(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["ending"], "signal");
    assert_eq!(record["workers"], json!([]));
    assert_eq!(record["merge"], Value::Null);
    assert_eq!(names(&plan.root.join("runs/0")), ["run.json", "seeds"]);
}

/// A stop that comes while the workers run reaches each of them as
/// SIGTERM, and no merge follows. A job that a later run's thread
/// reaches once that run's stop is set starts nothing: `waited` returns
/// `None` and creates no output file. A stop that comes after that
/// check, while the thread creates the job's output file, withholds the
/// go byte: the worker, which would write `argv` and exit 0, never runs,
/// and `waited` returns `None` once the gate has left the slot. Each
/// worker here notes its start and the SIGTERM it traps; the test marks
/// the run stopped, as the monitor does when it takes SIGINT or SIGTERM,
/// once both have started. The test's gate keeps the signal mask of the
/// thread that starts it, so this test leaves SIGTERM unblocked, as the
/// command's gate does for each worker.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_stop_during_the_run_reaches_each_worker_and_no_merge_follows() {
    let _processes = processes();
    let host = Delegation::new("fuzz-stop");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let quick = worker(&case, "quick.sh", PASSING, COPYING);
    let worker = worker(
        &case,
        "worker.sh",
        "trap 'printf x > \"$artifacts/stopped\"; exit 72' TERM\n\
         printf x > \"$artifacts/up\"\nwhile :; do sleep 0.05; done",
        COPYING,
    );
    let locked = claim(&plan.root).unwrap();
    let mut session = started(&plan, &worker, PEN, &locked).unwrap();
    session.bounds.grace = Duration::from_secs(1);
    let ran = std::thread::scope(|scope| {
        scope.spawn(|| {
            let up = [0, 1].map(|index| session.directory.join(format!("w{index}/up")));
            awaited(&up, &session.stop);
            session.stop.set("signal").unwrap();
        });
        session.fuzzed(&host.root()).unwrap()
    });
    assert_eq!(ran.ending, "signal");
    assert!(ran.merge.is_none());
    for (index, ended) in ran.workers.iter().enumerate() {
        assert_eq!(ended.status.and_then(|status| status.code()), Some(72));
        assert!(session.directory.join(format!("w{index}/stopped")).exists());
    }
    assert!(!session.directory.join("merge.stderr").exists());
    assert!(!session.directory.join("merge").exists());
    let late = started(&plan, &quick, PEN, &locked).unwrap();
    late.stop.set("signal").unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let artifacts = late.directory.join("w0");
    let made = crate::store::create_dir(&artifacts).unwrap();
    let job = Job {
        arguments: super::bounded(&artifacts, PEN.memory, []),
        log: late.directory.join("w0.stderr"),
        beside: &crate::store::HeldDir::open(&late.directory).unwrap(),
        artifacts: &made,
        limit: Instant::now() + Duration::from_secs(30),
    };
    let withheld = late.waited(&pen, &job, &Mutex::new(None)).unwrap();
    assert!(withheld.is_none());
    assert!(!late.directory.join("w0.argv").exists());
    assert!(!late.directory.join("w0.stderr").exists());
    let raced = started(&plan, &quick, PEN, &locked).unwrap();
    let artifacts = raced.directory.join("w0");
    let made = crate::store::create_dir(&artifacts).unwrap();
    let job = Job {
        arguments: super::bounded(&artifacts, PEN.memory, []),
        log: raced.directory.join("w0.stderr"),
        beside: &crate::store::HeldDir::open(&raced.directory).unwrap(),
        artifacts: &made,
        limit: Instant::now() + Duration::from_secs(30),
    };
    let (reached, wake) = std::sync::mpsc::channel();
    let (set, done) = std::sync::mpsc::channel();
    let mut first = Some((reached, done));
    let prior = crate::step::install(Some(crate::step::Script {
        observe: Some(Box::new(move |step| {
            if step == Step::Open
                && let Some((reached, done)) = first.take()
            {
                reached.send(()).unwrap();
                done.recv().unwrap();
            }
        })),
        ..Default::default()
    }));
    let (stop, slot) = (&raced.stop, Mutex::new(None));
    let ended = std::thread::scope(|scope| {
        scope.spawn(move || {
            wake.recv().unwrap();
            stop.set("signal").unwrap();
            set.send(()).unwrap();
        });
        raced.waited(&pen, &job, &slot)
    });
    crate::step::install(prior);
    assert!(!raced.directory.join("w0.argv").exists(), "{ended:?}");
    assert!(matches!(ended, Ok(None)), "{ended:?}");
    // The output file shows the call passed its first check and reached
    // the gate, and the empty slot that the gate was reaped.
    assert!(raced.directory.join("w0.stderr").exists());
    assert!(slot.lock().unwrap().is_none());
    Arc::into_inner(pen).unwrap().remove().unwrap();
}

/// A worker's output that does not open again behind its end holds the
/// run, and the hold states the output's name, the open's error and how
/// the process ended: the worker is reaped and its pen is empty by then,
/// so nothing else keeps its exit. The first worker here runs whole and
/// gives the count of the call's opens, of which the reopen is the last;
/// the second meets `EIO` at that open. Each exits 7.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_whose_output_does_not_open_again_is_held_with_its_exit_and_the_open_s_error() {
    use crate::step::Script;
    let _processes = processes();
    let host = Delegation::new("fuzz-unopened");
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", "exit 7", COPYING);
    let locked = claim(&plan.root).unwrap();
    let pen = Arc::new(Pen::create(&host.root(), 7, PEN).unwrap());
    let waited = |fault: Option<(Step, usize, Outcome)>| {
        let session = started(&plan, &worker, PEN, &locked).unwrap();
        let artifacts = session.directory.join("w0");
        let made = crate::store::create_dir(&artifacts).unwrap();
        let job = Job {
            arguments: super::bounded(&artifacts, PEN.memory, []),
            log: session.directory.join("w0.stderr"),
            beside: &crate::store::HeldDir::open(&session.directory).unwrap(),
            artifacts: &made,
            limit: Instant::now() + Duration::from_secs(30),
        };
        let prior = crate::step::install(Some(Script {
            nth: fault,
            ..Default::default()
        }));
        let ended = session.waited(&pen, &job, &Mutex::new(None));
        let reached = crate::step::install(prior).unwrap().reached;
        (
            ended.map(|ended| ended.map(|(ended, _)| ended)),
            reached,
            job.log,
        )
    };
    let (whole, reached, _) = waited(None);
    let whole = whole.unwrap().expect("no stop came");
    assert_eq!(whole.status.and_then(|status| status.code()), Some(7));
    let opens = reached.iter().filter(|step| **step == Step::Open).count();
    let reopen = (Step::Open, opens - 1, Outcome::Errno(libc::EIO));
    let (unopened, _, log) = waited(Some(reopen));
    let Err(Error::Held(hold)) = unopened else {
        panic!("the reopen failed and the call returned {unopened:?}")
    };
    for part in [
        log.to_str().unwrap(),
        "did not open again behind its process",
        "(os error 5)",
        "the process ended with exit status: 7",
    ] {
        assert!(hold.contains(part), "{part}: {hold}");
    }
    Arc::into_inner(pen).unwrap().remove().unwrap();
}

/// A SIGINT the command takes while its workers run stops the run: each
/// worker gets SIGTERM, a worker still running a grace period later is
/// killed, and no merge follows. The test blocks the signals as `fuzz`
/// does and sends SIGINT to its own thread, which runs the monitor, once
/// both workers have started. The test's gate keeps the blocked mask, so the
/// workers stay until the kill one second after the stop, well inside the
/// run's 30 seconds.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_signal_during_the_run_stops_the_workers_and_no_merge_follows() {
    let _processes = processes();
    let host = Delegation::new("fuzz-signal");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let worker = worker(
        &case,
        "worker.sh",
        "printf x > \"$artifacts/up\"\nsleep 60",
        COPYING,
    );
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let mut session = started(&plan, &worker, PEN, &locked).unwrap();
    session.bounds.grace = Duration::from_secs(1);
    let monitor = crate::sys::this_thread();
    let up = [0, 1].map(|index| session.directory.join(format!("w{index}/up")));
    let started = Instant::now();
    let ran = std::thread::scope(|scope| {
        scope.spawn(|| {
            awaited(&up, &session.stop);
            crate::sys::interrupt_thread(monitor, libc::SIGINT).unwrap();
        });
        session.fuzzed(&host.root()).unwrap()
    });
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(ran.ending, "signal");
    assert!(ran.merge.is_none());
    let killed: Vec<_> = ran.workers.iter().map(|ended| ended.killed).collect();
    assert_eq!(killed, [Some("time"), Some("time")]);
    assert!(!session.directory.join("merge").exists());
}

/// The byte check covers the archive's canonical path, which the worker
/// reads as its own and the merge's shell line receives: an archive reached
/// through a symlink to a directory whose name holds a space is refused
/// before the run takes a number. An archive reached through a symlink to
/// a run directory of the root, which pruning would remove, is refused
/// with every file of the root as it was, and it still verifies.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn an_archive_whose_canonical_path_holds_a_refused_byte_is_rejected() {
    let _processes = processes();
    let host = Delegation::new("fuzz-canonical");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.cgroup = host.root.clone();
    let spaced = case.root.join("archive dir");
    crate::archive::publish(&spaced, &crate::archive::publish_tests::built()).unwrap();
    std::os::unix::fs::symlink(&spaced, &plan.archive).unwrap();
    let ran = fuzz(&plan);
    assert!(
        matches!(&ran, Err(Error::Rejected(reason)) if reason.contains("archive dir/worker")),
        "{ran:?}"
    );
    assert!(names(&plan.root).is_empty());
    let inside = plan.root.join("runs/0/archive");
    crate::store::create_dirs(inside.parent().unwrap()).unwrap();
    crate::archive::publish(&inside, &crate::archive::publish_tests::built()).unwrap();
    std::fs::remove_file(&plan.archive).unwrap();
    std::os::unix::fs::symlink(&inside, &plan.archive).unwrap();
    let before = snapshot(&plan.root);
    let ran = fuzz(&plan);
    assert!(
        matches!(&ran, Err(Error::Rejected(reason)) if reason.contains("inside the fuzz root")),
        "{ran:?}"
    );
    assert_eq!(snapshot(&plan.root), before);
    let mut kept = crate::archive::Archive::load(&inside).unwrap();
    kept.verify().unwrap().finish().unwrap();
}

/// `fuzz` rejects a root at or below the archive, named directly or
/// through a symlink to the archive, and a root whose creation would add
/// an archive entry before its `..` components lead outside. `fuzz`
/// rejects each root before creating any directory, preserving the
/// archive's recorded entries.
#[test]
fn a_root_inside_the_archive_is_refused_before_it_is_created() {
    let _processes = processes();
    let case = Case::new();
    let mut plan = plan(&case, 1);
    crate::archive::publish(&plan.archive, &crate::archive::publish_tests::built()).unwrap();
    let linked = case.root.join("linked");
    std::os::unix::fs::symlink(&plan.archive, &linked).unwrap();
    let before = snapshot(&plan.archive);
    for root in [
        plan.archive.join("lib/fuzz"),
        plan.archive.clone(),
        linked.join("lib/fuzz/deeper"),
        plan.archive.join("lib/new/../../../fuzz"),
    ] {
        plan.root = root.clone();
        let ran = fuzz(&plan);
        assert!(
            matches!(&ran, Err(Error::Rejected(reason)) if reason.contains("inside the archive")),
            "{root:?}: {ran:?}"
        );
        assert_eq!(snapshot(&plan.archive), before, "{root:?}");
    }
    let mut kept = crate::archive::Archive::load(&plan.archive).unwrap();
    kept.verify().unwrap().finish().unwrap();
}

/// A stop that comes during the merge keeps the corpus, whatever the
/// merge wrote and however it exited, and leaves the count of
/// consecutive merges that kept the corpus as it was. The merge here
/// writes a file, notes its start and exits 0 on SIGTERM; the test marks
/// the run stopped once the merge has started. The test's gate keeps the
/// signal mask of the thread that starts it, so this test leaves SIGTERM
/// unblocked.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_stop_during_the_merge_keeps_the_corpus_and_the_failed_merge_count() {
    let _processes = processes();
    let host = Delegation::new("fuzz-merge-stop");
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(
        &case,
        "worker.sh",
        &format!("printf x > \"$corpus/added\"\n{PASSING}"),
        "printf m > \"$new/merged\"\ntrap 'exit 0' TERM\n\
         printf x > \"$artifacts.up\"\nwhile :; do sleep 0.05; done",
    );
    let locked = claim(&plan.root).unwrap();
    let failed = Record {
        next: 0,
        failed_merges: 2,
        ..Record::default()
    };
    store(locked.dir(), &failed).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let up = session.directory.join("merge.up");
    let ran = std::thread::scope(|scope| {
        scope.spawn(|| {
            awaited(std::slice::from_ref(&up), &session.stop);
            session.stop.set("signal").unwrap();
        });
        session.fuzzed(&host.root()).unwrap()
    });
    assert_eq!(ran.ending, "signal");
    let merged = ran.merge.as_ref().unwrap();
    assert_eq!(
        merged.ended.status.and_then(|status| status.code()),
        Some(0)
    );
    assert_eq!(
        merged.cause.as_deref(),
        Some("a stop came during the merge")
    );
    assert_eq!(names(&plan.root.join("corpus")), ["added"]);
    assert!(!plan.root.join("corpus.new").exists());
    session.closed(&ran, Ok(())).unwrap();
    assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, 2);
}

/// A worker whose thread fails stops the other workers, and a worker that
/// stays after the stop's SIGTERM is killed one grace period after the
/// stop, before the deadline. Worker 1 waits for worker 0 to start, makes
/// a child cgroup in its pen and exits, so its pen's removal fails its
/// thread; worker 0 ignores SIGTERM and would sleep past the run's 30
/// seconds. The grace here is one second.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_failed_worker_stops_the_others_within_the_grace() {
    let _processes = processes();
    let host = Delegation::new("fuzz-failed");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 30;
    let worker = worker(
        &case,
        "worker.sh",
        "case $artifacts in\n\
         */w0) trap '' TERM; printf x > \"$artifacts/up\"; sleep 60;;\n\
         *) while [ ! -e w0/up ]; do sleep 0.05; done\n\
         mkdir \"/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/kept\";;\n\
         esac",
        COPYING,
    );
    let locked = claim(&plan.root).unwrap();
    let mut session = started(&plan, &worker, PEN, &locked).unwrap();
    session.bounds.grace = Duration::from_secs(1);
    let started = Instant::now();
    let ran = session.fuzzed(&host.root());
    assert!(
        matches!(&ran, Err(Error::Held(reason)) if reason.contains("busy")),
        "{:?}",
        ran.as_ref().err()
    );
    assert!(session.directory.join("w0/up").exists());
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

/// A fuzz worker whose gate fails before worker startup holds the run.
/// The worker never ran, so the failed-worker count stays zero and the
/// root holds no finding.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_fuzz_worker_whose_gate_failed_holds_the_run() {
    let _processes = processes();
    let host = Delegation::new("fuzz-gate");
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    std::fs::write(&worker.gate, failing_gate("*-max_total_time=*")).unwrap();
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let ran = session.fuzzed(&host.root());
    assert!(
        matches!(&ran, Err(Error::Held(reason)) if reason.contains("os error 2")),
        "{:?}",
        ran.as_ref().err()
    );
    assert_eq!(session.failed.load(Ordering::Relaxed), 0);
    assert!(read(&plan.root).unwrap().unwrap().keys.is_empty());
    assert!(!plan.root.join("findings.jsonl").exists());
}

/// A worker whose standard error passes its bound has its pen killed, and
/// its record names the bound. The bound here is 1 MiB and the worker
/// writes 2 MB, then sleeps past the run's 30 seconds and its grace of
/// one. A worker whose output size the monitor cannot read, here one that
/// removes its own output file, counts as past the bound.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_past_its_output_bound_has_its_pen_killed() {
    let _processes = processes();
    let host = Delegation::new("fuzz-output");
    let case = Case::new();
    let mut plan = plan(&case, 1);
    plan.seconds = 30;
    let unlinking = worker(
        &case,
        "unlinking.sh",
        "rm \"$artifacts.stderr\"\nsleep 600",
        COPYING,
    );
    let worker = worker(
        &case,
        "worker.sh",
        "head -c 2000000 /dev/zero >&2\nsleep 600",
        COPYING,
    );
    let started = Instant::now();
    let record = run(
        &plan,
        &worker,
        &host,
        Bounds {
            output: 1 << 20,
            grace: Duration::from_secs(1),
            ..BOUNDS
        },
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(record["workers"][0]["killed"], "output");
    assert_eq!(record["workers"][0]["signal"], libc::SIGKILL);
    let started = Instant::now();
    let grace = Bounds {
        grace: Duration::from_secs(1),
        ..BOUNDS
    };
    let unread = run(&plan, &unlinking, &host, grace);
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(unread["workers"][0]["killed"], "output");
}

/// Worker 0 uses a 100 MiB `dd` buffer to trigger a cgroup OOM kill.
/// Worker 1 serves as the control for per-worker attribution; the record
/// lists it after worker 0's replacement when one starts before the
/// deadline, so its output file selects it.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_the_kernel_kills_for_memory_has_the_kill_recorded() {
    let _processes = processes();
    let host = Delegation::new("fuzz-memory");
    let case = Case::new();
    let plan = plan(&case, 2);
    let worker = worker(
        &case,
        "worker.sh",
        &format!(
            "case $artifacts in */w0) dd if=/dev/zero of=/dev/null bs=100M count=1;; esac\n\
             {PASSING}"
        ),
        COPYING,
    );
    let record = run(&plan, &worker, &host, BOUNDS);
    assert_eq!(record["workers"][0]["out_of_memory"], true);
    assert_eq!(record["workers"][0]["signal"], libc::SIGKILL);
    assert_eq!(record["workers"][0]["killed"], Value::Null);
    let workers = record["workers"].as_array().unwrap();
    let control = workers
        .iter()
        .find(|worker| worker["output"] == "w1.stderr");
    let control = control.expect("worker 1 ran");
    assert_eq!(control["out_of_memory"], false);
    assert_eq!(control["code"], 0);
}

/// A worker that runs past the deadline by its grace has its pen killed,
/// and one that ends inside the grace is left to end, with its exit
/// recorded; the merge still runs. The run here lasts three seconds with
/// a grace of three; worker 0 sleeps 30 seconds and worker 1 4.5, past
/// either term alone, then exits 1.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_worker_past_the_deadline_has_its_pen_killed() {
    let _processes = processes();
    let host = Delegation::new("fuzz-deadline");
    let case = Case::new();
    let mut plan = plan(&case, 2);
    plan.seconds = 3;
    let worker = worker(
        &case,
        "worker.sh",
        "case $artifacts in */w0) sleep 30;; *) sleep 4.5; exit 1;; esac\nexit 0",
        COPYING,
    );
    let started = Instant::now();
    let record = run(
        &plan,
        &worker,
        &host,
        Bounds {
            grace: Duration::from_secs(3),
            ..BOUNDS
        },
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(record["workers"][0]["killed"], "time");
    assert_eq!(record["workers"][0]["signal"], libc::SIGKILL);
    assert_eq!(record["workers"][1]["killed"], Value::Null);
    assert_eq!(record["workers"][1]["code"], 1);
    assert_eq!(record["ending"], "deadline");
    assert_eq!(
        record["merge"]["cause"],
        "the merge left no regular file alone in corpus.new"
    );
}

/// A merge that runs past its bound is killed and not adopted, whatever
/// it wrote, and the corpus stays as it was. The bound here is one
/// second and the merge writes a file, then sleeps 30 seconds and exits
/// 0.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_merge_past_its_bound_is_killed_and_not_adopted() {
    let _processes = processes();
    let host = Delegation::new("fuzz-merge-bound");
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(
        &case,
        "worker.sh",
        &format!("printf x > \"$corpus/added\"\n{PASSING}"),
        "printf m > \"$new/merged\"\nsleep 30\nexit 0",
    );
    let started = Instant::now();
    let record = run(
        &plan,
        &worker,
        &host,
        Bounds {
            merge: Duration::from_secs(1),
            ..BOUNDS
        },
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(record["merge"]["killed"], "time");
    assert_eq!(record["merge"]["adopted"], false);
    assert_eq!(names(&plan.root.join("corpus")), ["added"]);
    assert!(!plan.root.join("corpus.new").exists());
    assert_eq!(read(&plan.root).unwrap().unwrap().failed_merges, 1);
}

/// `fuzzed` reaches `corpus.new` on its second `Step::List`. When that
/// listing fails with `EIO`, the run ends held with the corpus as the
/// worker left it.
#[test]
#[ignore = "needs a delegated cgroup-v2 user scope named by CAMPAIGN_CGROUP_ROOT"]
fn a_failed_listing_of_the_merge_output_holds_the_run() {
    let _processes = processes();
    let host = Delegation::new("fuzz-merge-listing");
    let case = Case::new();
    let plan = plan(&case, 1);
    let adding = format!("printf x > \"$corpus/added\"\n{PASSING}");
    let worker = worker(&case, "worker.sh", &adding, COPYING);
    crate::sys::block_interruptions().unwrap();
    let locked = claim(&plan.root).unwrap();
    let session = started(&plan, &worker, PEN, &locked).unwrap();
    let prior = crate::step::install(Some(crate::step::Script {
        nth: Some((Step::List, 1, Outcome::Errno(libc::EIO))),
        ..Default::default()
    }));
    let ran = session.fuzzed(&host.root());
    crate::step::install(prior);
    let cause = ran
        .as_ref()
        .map(|ran| ran.merge.as_ref().map(|merged| &merged.cause));
    assert!(matches!(&ran, Err(Error::Held(_))), "{cause:?}");
    assert_eq!(names(&plan.root.join("corpus")), ["added"]);
}

#[test]
fn a_start_makes_its_seeds_in_the_run_directory_it_made() {
    let _processes = processes();
    let case = Case::new();
    let plan = plan(&case, 1);
    let worker = worker(&case, "worker.sh", PASSING, COPYING);
    let locked = claim(&plan.root).unwrap();
    std::fs::create_dir_all(plan.root.join("runs")).unwrap();
    let session = opened(&plan, &worker, PEN, &locked).unwrap();
    let (run, aside) = (session.directory.clone(), case.root.join("aside"));
    let substitute = case.root.join("substitute");
    std::fs::create_dir_all(substitute.join("seeds")).unwrap();
    std::fs::set_permissions(&substitute, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (onto, away, from) = (run.clone(), aside.clone(), substitute);
    let mut made = 0;
    let started = crate::store::fixture::observed(
        move |step| {
            made += usize::from(step == Step::Mkdir);
            if step == Step::Mkdir && made == 2 {
                std::fs::rename(&onto, &away).unwrap();
                std::fs::rename(&from, &onto).unwrap();
            }
        },
        || session.advance(None),
    );
    assert!(
        matches!(&started, Err(Error::Held(text)) if text.contains("the directory this run made")),
        "{started:?}"
    );
    assert_eq!(names(&run), ["seeds"]);
    assert!(
        names(&run.join("seeds")).is_empty(),
        "the start wrote into a directory that took its run directory's name"
    );
    assert!(
        aside.join("seeds").is_dir(),
        "the run directory the start made holds no seeds directory"
    );
    let last = read(&plan.root).unwrap().unwrap().last.unwrap();
    assert_eq!((last.run, last.refused), (0, vec!["0".to_owned()]));
}

#[test]
fn a_start_that_fails_between_its_two_looks_refuses_a_directory_that_took_its_run_s_name() {
    use crate::step::{Outcome, Script, Step};
    let _processes = processes();
    let mut listings = None;
    for (failing, exchanged) in [
        (None, false),
        (Some(Step::List), true),
        (Some(Step::List), false),
        (Some(Step::Mkdir), true),
        (Some(Step::Mkdir), false),
    ] {
        let case = Case::new();
        let plan = plan(&case, 1);
        let worker = worker(&case, "worker.sh", PASSING, COPYING);
        let locked = claim(&plan.root).unwrap();
        std::fs::create_dir_all(plan.root.join("runs")).unwrap();
        let session = opened(&plan, &worker, PEN, &locked).unwrap();
        let (run, aside) = (session.directory.clone(), case.root.join("aside"));
        let Some(kind) = failing else {
            let (clean, reached) = crate::store::fixture::traced(|_| {}, || session.advance(None));
            clean.unwrap();
            let seeds = reached.iter().rposition(|step| *step == Step::Mkdir);
            let ahead = reached[..seeds.unwrap()].iter();
            listings = Some(ahead.filter(|step| **step == Step::List).count());
            continue;
        };
        let nth = match kind {
            Step::List => listings.unwrap() - 2,
            _ => 1,
        };
        let (onto, mut reached) = (run.clone(), 0);
        crate::step::install(Some(Script {
            nth: Some((kind, nth, Outcome::Errno(libc::EIO))),
            observe: Some(Box::new(move |step| {
                if step == kind && reached == nth && exchanged {
                    std::fs::rename(&onto, &aside).unwrap();
                    std::fs::create_dir_all(onto.join("w0")).unwrap();
                    std::fs::write(onto.join("w0/first-failure.claim"), "a claim\n").unwrap();
                }
                reached += usize::from(step == kind);
            })),
            ..Default::default()
        }));
        let held = session.advance(None);
        crate::step::install(None);
        let Err(Error::Held(text)) = &held else {
            panic!("{kind:?} {exchanged}: {held:?}");
        };
        let refused = text.contains("; ") && text.contains("the directory this run made");
        assert!(text.contains("Input/output error"), "{kind:?}: {text}");
        assert_eq!(refused, exchanged, "{kind:?}: {text}");
        let last = read(&plan.root).unwrap().unwrap().last.unwrap();
        if !exchanged {
            assert_eq!((last.run, last.refused), (0, Vec::new()), "{kind:?}");
            assert!(!run.join("seeds").exists(), "{kind:?}");
            continue;
        }
        assert_eq!(
            (last.run, last.refused),
            (0, vec!["0".to_owned()]),
            "{kind:?}"
        );
        drop(session);
        started(&plan, &worker, PEN, &locked).unwrap();
        assert!(!plan.root.join("findings.jsonl").exists(), "{kind:?}");
        assert_eq!(names(&run.join("w0")), ["first-failure.claim"], "{kind:?}");
    }
}

#[test]
fn a_swap_whose_corpus_is_gone_keeps_its_record_and_the_next_start_keeps_the_merged_corpus() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let gone = root.join("corpus");
    let script = crate::step::Script {
        observe: Some(Box::new(move |step| {
            if step == Step::Rename && gone.exists() {
                std::fs::remove_dir_all(&gone).unwrap();
            }
        })),
        ..Default::default()
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the swap finds no corpus behind its record's sync");
    assert_eq!(failed.kind(), io::ErrorKind::InvalidData, "{failed}");
    held_as_it_stood(&root, "the next start removes the merged corpus");
    assert_eq!(names(&root), ["corpus.new", "corpus.swap"]);
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));
}

#[test]
fn a_recovery_holds_on_a_symlink_at_the_pending_record_s_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (name, file) in [("corpus", "theirs"), ("corpus.old", "old")] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    }
    std::os::unix::fs::symlink(root.join("absent"), root.join("corpus.swap")).unwrap();
    let held = recovered(&root).expect_err("a dangling record reads as no pending swap");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(names(&root), ["corpus", "corpus.old", "corpus.swap"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("theirs"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
}

#[test]
fn a_recovery_reads_the_recorded_directory_by_its_inode_and_its_type() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let fill = |name: &str, file: &str| {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    };
    let record = |entry: &str| {
        let inode = std::fs::symlink_metadata(root.join(entry)).unwrap().ino();
        std::fs::write(root.join("corpus.swap"), format!("{inode}\n")).unwrap();
    };
    fill("corpus", "merged");
    fill("corpus.old", "old");
    record("corpus");
    recovered(&root).expect("a record of the inode alone names the directory at `corpus`");
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));

    std::fs::remove_dir_all(&root).unwrap();
    fill("corpus.old", "old");
    std::fs::write(root.join("corpus"), "file").unwrap();
    record("corpus");
    held_as_it_stood(&root, "a file with the recorded inode reads as the corpus");
}

#[test]
fn a_merge_s_cleanup_leaves_a_directory_that_takes_its_name_behind_its_comparison() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(&root).unwrap();
    let new = root.join("corpus.new");
    let merged = crate::store::create_dir(&new).unwrap();
    std::fs::write(new.join("merged"), "merged").unwrap();
    let (taken, aside) = (new.clone(), root.join("aside"));
    let cleanup = crate::store::fixture::observed(
        move |step| {
            if step == Step::Unlink && !aside.exists() {
                std::fs::rename(&taken, &aside).unwrap();
                std::fs::create_dir(&taken).unwrap();
                std::fs::write(taken.join("theirs"), "theirs").unwrap();
            }
        },
        || discarded(&root, &merged),
    );
    assert_eq!(
        (cleanup.is_err(), std::fs::read(new.join("theirs")).ok()),
        (true, Some(b"theirs".to_vec())),
        "whether the cleanup failed, and the file of the directory that took its name"
    );
    assert!(names(&root.join("aside")).is_empty());
}

#[test]
fn a_recovery_changes_no_root_whose_corpus_name_holds_another_entry_than_a_directory() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let place = |name: &str, link: bool| match link {
        true => std::os::unix::fs::symlink(root.join("target"), root.join(name)).unwrap(),
        false => std::fs::write(root.join(name), "file").unwrap(),
    };
    let placed = [
        ("corpus", false),
        ("corpus.old", false),
        ("corpus.old", true),
        ("corpus.new", false),
        ("corpus.new", true),
    ];
    for record in [Some("1\n"), None] {
        for (name, link) in placed {
            std::fs::remove_dir_all(&root).ok();
            std::fs::create_dir_all(root.join("target")).unwrap();
            std::fs::write(root.join("target/input"), "input").unwrap();
            place(name, link);
            if let Some(record) = record {
                std::fs::write(root.join("corpus.swap"), record).unwrap();
            }
            let (before, entries) = (snapshot(&root), names(&root));
            let label = format!("record {record:?}, {name} of {entries:?}");
            let held = recovered(&root).expect_err(&label);
            assert_eq!(
                (snapshot(&root), names(&root)),
                (before, entries),
                "{label}: the recovery changed the root"
            );
            assert!(
                matches!(
                    (held.kind(), held.raw_os_error()),
                    (io::ErrorKind::InvalidData, _) | (_, Some(libc::ENOTDIR | libc::ELOOP))
                ),
                "{label}: {held}"
            );
            if name == "corpus.new" {
                assert_eq!(held.to_string(), "corpus.new is no directory", "{label}");
            }
        }
    }
}

#[test]
fn a_start_holds_on_a_file_or_a_symlink_at_the_merge_s_name_ahead_of_any_removal() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (link, recorded) in [(false, false), (true, false), (false, true), (true, true)] {
        std::fs::remove_dir_all(&root).ok();
        let kept = filled(&root, "corpus", "kept");
        let backup = Some(Backup::Filled(filled(&root, "corpus.old", "old")));
        match link {
            true => std::os::unix::fs::symlink("corpus.old", root.join("corpus.new")).unwrap(),
            false => std::fs::write(root.join("corpus.new"), "file").unwrap(),
        }
        if recorded {
            let record = Swap::Kept { kept, backup };
            std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
        }
        let label = format!("a symlink {link}, a record that admits both directories {recorded}");
        let held = held_as_it_stood(&root, &label);
        assert_eq!(held.to_string(), "corpus.new is no directory", "{label}");
        assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"), "{label}");
    }
}

#[test]
fn a_swap_and_a_recovery_change_the_root_they_opened_alone() {
    let case = Case::new();
    let (root, aside) = (case.root.join("fuzz"), case.root.join("aside"));
    let place = |root: &Path| {
        for (name, file) in [("corpus.new", "theirs"), ("corpus.old", "kept")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join(file), file).unwrap();
        }
    };
    let theirs: crate::store::fixture::Snapshot = [
        ("corpus.new", None),
        ("corpus.new/theirs", Some(b"theirs".to_vec())),
        ("corpus.old", None),
        ("corpus.old/kept", Some(b"kept".to_vec())),
    ]
    .map(|(path, bytes)| (PathBuf::from(path), bytes))
    .into();
    let merged = merged_root(&root);
    let (from, to) = (root.clone(), aside.clone());
    let (mut checks, mut placed) = (0, false);
    let swap = crate::store::fixture::observed(
        move |step| {
            checks += usize::from(step == Step::Check);
            if checks == 2 && step != Step::Check && !placed {
                placed = true;
                std::fs::rename(&from, &to).unwrap();
                place(&from);
            }
        },
        || swapped(&root, &merged),
    );
    swap.expect("the swap of the root it opened");
    assert_eq!(
        (snapshot(&root), names(&aside)),
        (theirs.clone(), vec!["corpus".to_owned()]),
        "the directory that took the root's path behind the swap's comparison, and the root \
         the swap opened"
    );
    assert_eq!(snapshot(&aside.join("corpus")), corpus("merged"));

    for directory in [&root, &aside] {
        std::fs::remove_dir_all(directory).unwrap();
    }
    for (name, file) in [("corpus.old", "old"), ("corpus.new", "merged")] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join(file), file).unwrap();
    }
    let (from, to) = (root.clone(), aside.clone());
    let mut placed = false;
    let recovery = crate::store::fixture::observed(
        move |step| {
            if step == Step::Rename && !placed {
                placed = true;
                std::fs::rename(&from, &to).unwrap();
                place(&from);
            }
        },
        || recovered(&root),
    );
    recovery.expect("the recovery of the root it opened");
    assert_eq!(
        (snapshot(&root), names(&aside)),
        (theirs, vec!["corpus".to_owned()]),
        "the directory that took the root's path ahead of the recovery's rename, and the root \
         the recovery opened"
    );
    assert_eq!(snapshot(&aside.join("corpus")), corpus("old"));
}

#[test]
fn a_recovery_refuses_a_root_behind_a_symlink_in_its_path_and_keeps_that_root() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let (other, host) = (case.root.join("other"), case.root.join("host"));
    std::os::unix::fs::symlink(&other, &host).unwrap();
    for recorded in [false, true] {
        std::fs::remove_dir_all(&other).ok();
        for (name, file) in [("corpus", "kept"), ("corpus.old", "old")] {
            std::fs::create_dir_all(other.join("run").join(name)).unwrap();
            std::fs::write(other.join("run").join(name).join(file), file).unwrap();
        }
        if recorded {
            let inode = std::fs::metadata(other.join("run/corpus")).unwrap().ino();
            std::fs::write(other.join("run/corpus.swap"), format!("{inode}\n")).unwrap();
        }
        let before = snapshot(&other);
        let recovery = recovered(&host.join("run"));
        assert_eq!(
            (
                recovery.map_err(|error| error.raw_os_error()),
                snapshot(&other)
            ),
            (Err(Some(libc::ELOOP)), before),
            "recorded {recorded}: the recovery's result through a symlink above its root, and \
             the root behind the link"
        );
    }
}

#[test]
fn a_recovery_keeps_the_backup_and_the_record_where_the_corpus_it_keeps_does_not_open() {
    use std::os::unix::fs::MetadataExt;
    if crate::sys::euid() == 0 {
        return;
    }
    let case = Case::new();
    let root = case.root.join("fuzz");
    for recorded in [false, true] {
        std::fs::remove_dir_all(&root).ok();
        for (name, file) in [("corpus", "kept"), ("corpus.old", "old")] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join(file), file).unwrap();
        }
        let inode = |name: &str| std::fs::metadata(root.join(name)).unwrap().ino();
        let record = match recorded {
            true => format!("{}\n", inode("corpus")),
            false => format!("kept {}\nbackup {}\n", inode("corpus"), inode("corpus.old")),
        };
        if recorded {
            std::fs::write(root.join("corpus.swap"), &record).unwrap();
        }
        let mode = |mode| {
            let permissions = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(root.join("corpus"), permissions).unwrap();
        };
        mode(0o300);
        let recovery = recovered(&root);
        mode(0o700);
        assert_eq!(
            (
                recovery.map_err(|error| error.raw_os_error()),
                names(&root),
                std::fs::read(root.join("corpus.old/old")).ok(),
                std::fs::read_to_string(root.join("corpus.swap")).ok()
            ),
            (
                Err(Some(libc::EACCES)),
                ["corpus", "corpus.old", "corpus.swap"]
                    .map(str::to_owned)
                    .to_vec(),
                Some(b"old".to_vec()),
                Some(record)
            ),
            "recorded {recorded}: the recovery's result with a corpus of mode 0300, the root's \
             entries, the backup and the record"
        );
    }
}

fn filled(root: &Path, name: &str, file: &str) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::create_dir_all(root.join(name)).unwrap();
    std::fs::write(root.join(name).join(file), file).unwrap();
    std::fs::metadata(root.join(name)).unwrap().ino()
}

#[test]
fn a_recovery_settles_a_record_of_an_earlier_form_that_names_the_directory_at_corpus() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    for two_fields in [true, false] {
        std::fs::remove_dir_all(&root).ok();
        let merged = filled(&root, "corpus", "merged");
        filled(&root, "corpus.old", "old");
        let device = std::fs::metadata(&root).unwrap().dev().wrapping_add(1);
        let record = match two_fields {
            true => format!("{device} {merged}\n"),
            false => format!("{merged}\n"),
        };
        std::fs::write(root.join("corpus.swap"), &record).unwrap();
        recovered(&root).unwrap_or_else(|held| panic!("{record:?}: {held}"));
        assert_eq!(names(&root), ["corpus"], "{record:?}");
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
    }
}

#[test]
fn a_swap_records_the_merged_directory_and_the_one_it_replaces() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let (cut, reached) = scripted([(10, Outcome::Kill)], || swapped(&root, &merged));
    assert!(cut.is_none() && reached.get(10) == Some(&Step::Rename));
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(format!(
            "merged {}\noriginal {original}\n",
            merged.identity().1
        )),
        "the record a swap cut ahead of its first rename leaves"
    );
}

#[test]
fn a_recovery_keeps_a_root_whose_one_corpus_directory_is_no_recorded_one() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for stranger in ["corpus", "corpus.old"] {
        for original in [Some(1), None] {
            std::fs::remove_dir_all(&root).ok();
            filled(&root, stranger, "theirs");
            let merged = filled(&root, "corpus.new", "merged");
            let record = match original {
                Some(original) => Swap::Full { merged, original },
                None => Swap::Earlier(merged),
            };
            std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
            let label = format!("a stranger at {stranger}, original {original:?}");
            held_as_it_stood(&root, &label);
        }
    }
}

#[test]
fn a_recovery_keeps_a_corpus_that_moves_to_the_backup_s_name_between_its_two_reads() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    filled(&root, "corpus", "kept");
    let (from, to) = (root.join("corpus"), root.join("corpus.old"));
    let mut checks = 0;
    let recovery = crate::store::fixture::observed(
        move |step| {
            checks += usize::from(step == Step::Check);
            if checks == 2 && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    let held = recovery.expect_err("one directory read at both names is kept and removed");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(names(&root), ["corpus.old", "corpus.swap"]);
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("kept"));
}

#[test]
fn a_recovery_removes_at_the_backup_s_name_the_directory_it_read_there_alone() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for read in [true, false] {
        std::fs::remove_dir_all(&root).ok();
        filled(&root, "corpus", "kept");
        if read {
            filled(&root, "corpus.old", "old");
        }
        let (taken, aside) = (root.join("corpus.old"), root.join("aside"));
        let mut placed = false;
        let recovery = crate::store::fixture::observed(
            move |step| {
                if step == Step::Unlink && !placed {
                    placed = true;
                    std::fs::rename(&taken, &aside).ok();
                    std::fs::create_dir(&taken).unwrap();
                    std::fs::write(taken.join("theirs"), "theirs").unwrap();
                }
            },
            || recovered(&root),
        );
        assert_eq!(
            (
                recovery.is_ok(),
                snapshot(&root.join("corpus.old")),
                snapshot(&root.join("corpus"))
            ),
            (!read, corpus("theirs"), corpus("kept")),
            "backup read {read}: whether the start went on, the directory that took \
             `corpus.old` behind the recovery's reads, and the corpus"
        );
    }
}

#[test]
fn a_restore_settles_no_record_where_another_entry_reaches_the_corpus_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for link in [false, true] {
        std::fs::remove_dir_all(&root).ok();
        filled(&root, "corpus.old", "old");
        filled(&root, "target", "input");
        let (old, aside) = (root.join("corpus.old"), root.join("aside"));
        let (staged, target) = (root.join(".corpus.swap.tmp"), root.join("target"));
        let recovery = crate::store::fixture::observed(
            move |step| {
                if step == Step::Rename && !staged.exists() && !aside.exists() {
                    std::fs::rename(&old, &aside).unwrap();
                    match link {
                        true => std::os::unix::fs::symlink(&target, &old).unwrap(),
                        false => std::fs::write(&old, "file").unwrap(),
                    }
                }
            },
            || recovered(&root),
        );
        let held = recovery.expect_err("an entry that is no directory is restored as the corpus");
        assert_eq!(
            held.kind(),
            io::ErrorKind::InvalidData,
            "link {link}: {held}"
        );
        assert!(root.join("corpus.swap").exists(), "link {link}: the record");
        assert_eq!(snapshot(&root.join("aside")), corpus("old"), "link {link}");
        assert_eq!(
            snapshot(&root.join("target")),
            corpus("input"),
            "link {link}"
        );
    }
}

#[test]
fn a_recovery_settles_no_record_where_the_corpus_names_change_during_its_sync() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = filled(&root, "corpus", "merged");
    filled(&root, "corpus.old", "old");
    std::fs::write(root.join("corpus.swap"), format!("{merged}\n")).unwrap();
    let (current, old, aside) = (
        root.join("corpus"),
        root.join("corpus.old"),
        root.join("aside"),
    );
    let mut exchanged = false;
    let recovery = crate::store::fixture::observed(
        move |step| {
            if step == Step::Sync && !exchanged {
                exchanged = true;
                std::fs::rename(&current, &aside).unwrap();
                std::fs::rename(&old, &current).unwrap();
                std::fs::rename(&aside, &old).unwrap();
            }
        },
        || recovered(&root),
    );
    let held = recovery.expect_err("a root whose names changed during the sync is settled");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(names(&root), ["corpus", "corpus.old", "corpus.swap"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("merged"));
    assert_eq!(
        std::fs::metadata(root.join("corpus.old")).unwrap().ino(),
        merged
    );
}

#[test]
fn a_swap_whose_read_of_the_installed_corpus_fails_keeps_the_merged_corpus_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let script = crate::step::Script {
        nth: Some((Step::Check, 7, Outcome::Errno(libc::EIO))),
        ..Default::default()
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the read of `corpus` behind the second rename fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO), "{failed}");
    assert_eq!(names(&root), ["corpus", "corpus.old", "corpus.swap"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
    recovered(&root).expect("the next start goes on with the merged corpus");
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

#[test]
fn a_merge_s_count_reads_the_directory_the_run_holds_whatever_holds_its_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    std::fs::create_dir_all(&root).unwrap();
    let new = root.join("corpus.new");
    let merged = crate::store::create_dir(&new).unwrap();
    std::fs::rename(&new, root.join("aside")).unwrap();
    filled(&root, "corpus.new", "theirs");
    assert_eq!(merged.regular_files().ok(), Some(Some(0)));
    std::fs::write(root.join("aside/merged"), "merged").unwrap();
    assert_eq!(merged.regular_files().ok(), Some(Some(1)));
    std::fs::create_dir(root.join("aside/nested")).unwrap();
    assert_eq!(merged.regular_files().ok(), Some(None));
}

#[test]
fn a_swap_changes_no_root_whose_corpus_is_no_directory() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (link, stood) in [(false, false), (true, false), (false, true), (true, true)] {
        let merged = merged_root(&root);
        std::fs::rename(root.join("corpus"), root.join("corpus.old")).unwrap();
        match link {
            true => std::os::unix::fs::symlink("corpus.old", root.join("corpus")).unwrap(),
            false => std::fs::write(root.join("corpus"), "file").unwrap(),
        }
        let original = std::fs::metadata(root.join("corpus.old")).unwrap().ino();
        let standing_record = stood.then(|| {
            let text = Swap::Original(original).text();
            let file = record_held_open(&root, &text);
            (text, file)
        });
        let (before, entries) = (snapshot(&root.join("corpus.old")), names(&root));
        let (watch, observe) = watched(&root, &[], |_| {});
        let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
            .expect_err("an entry that is no directory is moved");
        let mut recorded = entries.clone();
        let record = match &standing_record {
            Some((text, _)) => text.clone(),
            None => {
                recorded.push("corpus.swap".to_owned());
                Swap::Merged(merged.identity().1).text()
            }
        };
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                names(&root),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                watch.take().renames,
                snapshot(&root.join("corpus.old")),
                snapshot(&root.join("corpus.new"))
            ),
            (
                io::ErrorKind::InvalidData,
                "corpus is no directory".to_owned(),
                recorded,
                Some(record),
                usize::from(!stood),
                before,
                corpus("merged")
            ),
            "link {link}, a standing record {stood}: the refusal, the root's names, the \
             record, the swap's renames, the original at `corpus.old` and the merged \
             directory at `corpus.new`"
        );
        if let Some((_, file)) = &standing_record {
            the_record_that_stood(&root, file, &format!("link {link}"));
        }
        let put = if link { "corpus.old" } else { "file" };
        cleared(&root.join("corpus"), link, put, &format!("link {link}"));
        std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
        let label = format!("link {link}, a standing record {stood}: the next start");
        held_as_it_stood(&root, &label);
        assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"), "{label}");
    }
    let merged = merged_root(&root);
    let (watch, observe) = watched(&root, &UNRECORDED, |_| {});
    let script = crate::step::Script {
        nth: Some((Step::Check, 1, Outcome::Errno(libc::EIO))),
        observe: Some(Box::new(observe)),
        ..Default::default()
    };
    let (before, unread) = (standing(&root), io::Error::from_raw_os_error(libc::EIO));
    let refused = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("a swap whose read of corpus fails replaces a corpus");
    assert_eq!(
        (
            refused.kind(),
            refused.to_string(),
            standing(&root),
            watch.take()
        ),
        (unread.kind(), unread.to_string(), before, Watch::default()),
        "a failed read of `corpus` behind the merge at `corpus.new`: its error, the root \
         behind it, and no step that found a directory at `corpus.old`, a record, a staged \
         record or none at `corpus`, and no rename of the swap"
    );
}

#[test]
fn a_swap_whose_status_of_corpus_holds_no_file_type_or_fails_changes_no_root() {
    use std::sync::{Arc, Mutex};
    const ID: &str = "campaign::seeds::fuzz::tests::\
        a_swap_whose_status_of_corpus_holds_no_file_type_or_fails_changes_no_root";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let root = case.root.join("fuzz");
    let pending = Arc::new(Mutex::new(None::<(usize, i64)>));
    let answers = Arc::clone(&pending);
    crate::sys::tests::answered(libc::SYS_statx, move |_| {
        let mut pending = answers.lock().unwrap();
        let (skip, value) = (*pending)?;
        *pending = skip.checked_sub(1).map(|skip| (skip, value));
        (skip == 0).then_some(value)
    });
    let untyped = io::Error::new(
        io::ErrorKind::InvalidData,
        "a status query returned success and no file type",
    );
    let unread = io::Error::from_raw_os_error(libc::EIO);
    for (leg, value, lookup) in [
        ("no file type", 0, untyped),
        ("failed", -i64::from(libc::EIO), unread),
    ] {
        let merged = merged_root(&root);
        let before = standing(&root);
        *pending.lock().unwrap() = Some((1, value));
        let refused = swapped(&root, &merged);
        let unanswered = pending.lock().unwrap().take();
        let refused = refused.expect_err("a swap whose status of corpus names no directory");
        assert_eq!(
            (
                unanswered,
                refused.kind(),
                refused.to_string(),
                standing(&root)
            ),
            (None, lookup.kind(), lookup.to_string(), before),
            "{leg}: the answer left for a status query the swap did not reach, the swap's \
             error and the root behind it"
        );
    }
}

#[test]
fn a_recovery_syncs_the_root_ahead_of_each_removal_of_its_record() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let original = filled(&root, "corpus", "old");
    let merged = filled(&root, "corpus.new", "merged");
    let record = Swap::Full { merged, original };
    std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
    let (stale, pending) = (root.join("corpus.new"), root.join("corpus.swap"));
    let marks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&marks);
    let observe = move |step| match step {
        Step::Sync => seen.borrow_mut().push("sync"),
        Step::Unlink if stale.exists() => seen.borrow_mut().push("corpus.new"),
        Step::Unlink if pending.exists() => seen.borrow_mut().push("corpus.swap"),
        _ => {}
    };
    crate::store::fixture::observed(observe, || recovered(&root))
        .expect("a start with the recorded original at `corpus` goes on");
    let marks = marks.borrow();
    let removal = marks.iter().position(|mark| *mark == "corpus.new");
    assert_eq!(
        marks[removal.expect("the start removes `corpus.new`")..],
        ["corpus.new", "sync", "corpus.swap", "sync"],
        "the syncs and removals of a start that removes `corpus.new` and its record"
    );
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

#[test]
fn a_record_of_the_merged_directory_alone_admits_no_directory_at_the_backup_s_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    std::fs::rename(root.join("corpus"), root.join("corpus.old")).unwrap();
    let (watch, observe) = watched(&root, &[], |_| {});
    let failed = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("premise: the swap finds no corpus");
    assert_eq!(failed.kind(), io::ErrorKind::NotFound, "{failed}");
    assert_eq!(
        watch.take().renames,
        1,
        "the renames of a swap that found no corpus: its record's publication alone"
    );
    let record = format!("merged {}\n", merged.identity().1);
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(record.clone()),
        "the record of a swap that found no corpus"
    );
    std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
    held_as_it_stood(&root, "a directory the record leaves unnamed is removed");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    std::fs::rename(root.join("corpus.old"), root.join("aside")).unwrap();
    recovered(&root).expect("the recorded merged directory alone at `corpus` settles");
    assert_eq!(names(&root), ["aside", "corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

#[test]
fn a_record_parses_to_the_form_it_was_written_in() {
    let forms = [
        (
            "merged 7\noriginal 9\n",
            Swap::Full {
                merged: 7,
                original: 9,
            },
        ),
        ("merged 7\n", Swap::Merged(7)),
        ("original 9\n", Swap::Original(9)),
        ("7\n", Swap::Earlier(7)),
        ("3 7\n", Swap::Earlier(7)),
        (
            "kept 7\n",
            Swap::Kept {
                kept: 7,
                backup: None,
            },
        ),
        (
            "kept 7\nbackup 9\n",
            Swap::Kept {
                kept: 7,
                backup: Some(Backup::Filled(9)),
            },
        ),
        (
            "kept 7\nemptied 9\n",
            Swap::Kept {
                kept: 7,
                backup: Some(Backup::Emptied(9)),
            },
        ),
    ];
    for (text, form) in forms {
        assert_eq!(Swap::parsed(text), Some(form), "{text:?}");
        assert_eq!(Swap::parsed(&form.text()), Some(form), "{form:?}");
    }
    for refused in [
        "",
        "7",
        "7\n\n",
        "07\n",
        " 7\n",
        "x\n",
        "3 07\n",
        "3  7\n",
        "3 7 9\n",
        "-7\n",
        "+7\n",
        "merged 7\noriginal 9",
        "merged 7\nmerged 9\n",
        "original 9\nmerged 7\n",
        "merged 7\noriginal 9\n\n",
        "merged 07\n",
        "original  9\n",
        "merged\n",
        "kept\n",
        "kept 7\noriginal 9\n",
        "merged 7\nbackup 9\n",
        "backup 9\n",
        "kept 7\nbackup 09\n",
        "emptied 9\n",
        "kept 7\nemptied 09\n",
        "kept 7\nemptied  9\n",
        "merged 7\nemptied 9\n",
        "kept 7\nbackup 9\nemptied 9\n",
        "kept 7\nbackup 7\n",
        "kept 7\nemptied 7\n",
    ] {
        assert_eq!(Swap::parsed(refused), None, "{refused:?}");
    }
}

#[test]
fn a_record_names_the_state_of_each_hold_that_writes_nothing() {
    const ORIGINAL: Option<&str> = Some("corpus.new gives the recorded original");
    const VACANT: Option<&str> = Some("the root holds no corpus");
    const OTHER: Option<&str> =
        Some("the corpus directories are other directories than the recorded ones");
    const BESIDE: Option<&str> =
        Some("corpus.new holds a directory beside the recorded merged directory");
    let (merged, original, theirs) = (Some(7), Some(9), Some(11));
    let both = Swap::Full {
        merged: 7,
        original: 9,
    };
    let kept = |backup| Swap::Kept { kept: 7, backup };
    let (filled, emptied) = (Backup::Filled(9), Backup::Emptied(9));
    let rows = [
        (both, merged, original, None, None),
        (both, merged, None, None, None),
        (both, original, None, None, None),
        (both, None, original, None, None),
        (both, merged, original, theirs, None),
        (both, original, None, merged, None),
        (both, merged, None, original, ORIGINAL),
        (both, None, None, original, ORIGINAL),
        (both, theirs, None, original, ORIGINAL),
        (both, None, None, None, VACANT),
        (both, None, None, merged, VACANT),
        (both, theirs, None, None, OTHER),
        (both, original, merged, None, OTHER),
        (both, None, merged, None, OTHER),
        (Swap::Merged(7), merged, None, None, None),
        (Swap::Merged(7), merged, None, theirs, BESIDE),
        (Swap::Merged(7), merged, original, None, OTHER),
        (Swap::Merged(7), merged, original, theirs, OTHER),
        (Swap::Merged(7), None, None, merged, VACANT),
        (Swap::Merged(7), theirs, None, None, OTHER),
        (Swap::Merged(7), None, merged, None, OTHER),
        (Swap::Earlier(7), merged, None, None, None),
        (Swap::Earlier(7), merged, original, None, None),
        (Swap::Earlier(7), merged, None, theirs, BESIDE),
        (Swap::Earlier(7), merged, original, theirs, BESIDE),
        (Swap::Earlier(7), None, original, None, OTHER),
        (Swap::Earlier(7), theirs, None, None, OTHER),
        (Swap::Earlier(7), theirs, None, Some(13), OTHER),
        (Swap::Original(9), original, None, None, None),
        (Swap::Original(9), None, original, None, None),
        (Swap::Original(9), original, None, theirs, None),
        (Swap::Original(9), None, original, theirs, None),
        (Swap::Original(9), original, theirs, None, OTHER),
        (Swap::Original(9), theirs, None, None, OTHER),
        (Swap::Original(9), None, None, original, VACANT),
        (kept(None), merged, None, None, None),
        (kept(None), merged, None, theirs, None),
        (kept(None), merged, original, None, OTHER),
        (kept(None), None, None, None, VACANT),
        (kept(Some(filled)), merged, original, None, None),
        (kept(Some(filled)), merged, original, theirs, None),
        (kept(Some(filled)), merged, None, None, None),
        (kept(Some(filled)), merged, theirs, None, OTHER),
        (kept(Some(emptied)), merged, original, theirs, None),
        (kept(Some(emptied)), theirs, original, None, OTHER),
    ];
    for (record, here, there, spare, state) in rows {
        assert_eq!(
            record.unresolved(here, there, spare),
            state,
            "{record:?} with {here:?} at `corpus`, {there:?} at `corpus.old` and {spare:?} at \
             `corpus.new`"
        );
    }
}

#[test]
fn a_failed_count_of_a_merge_s_output_reads_as_no_entry_that_is_no_regular_file() {
    const ID: &str = "campaign::seeds::fuzz::tests::\
        a_failed_count_of_a_merge_s_output_reads_as_no_entry_that_is_no_regular_file";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let new = case.root.join("corpus.new");
    let merged = crate::store::create_dir(&new).unwrap();
    let empty = unfilled(&merged).expect("an output of no file is a cause, no error");
    assert!(empty.is_err(), "an output of no file");
    std::fs::create_dir(new.join("nested")).unwrap();
    let nested = unfilled(&merged).expect("a directory in the output is a cause, no error");
    assert!(nested.is_err(), "a directory in the merge's output");
    std::fs::remove_dir(new.join("nested")).unwrap();
    std::fs::write(new.join("merged"), "merged").unwrap();
    assert_eq!(unfilled(&merged).ok(), Some(Ok(1)), "one regular file");
    let mut first = true;
    crate::sys::tests::answered(libc::SYS_getdents64, move |_| {
        std::mem::take(&mut first).then_some(64)
    });
    let failed = unfilled(&merged).expect_err("a listing that is no records reads as a cause");
    assert_eq!(failed.kind(), io::ErrorKind::InvalidData, "{failed}");
}

/// Moves the directory at `from` to `aside` and puts a directory with
/// the file `theirs` in its place.
fn taken(from: &Path, aside: &Path) {
    std::fs::rename(from, aside).unwrap();
    std::fs::create_dir(from).unwrap();
    std::fs::write(from.join("theirs"), "theirs").unwrap();
}

#[test]
fn a_removal_that_refuses_a_directory_at_the_backup_s_name_keeps_the_record_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for swap in [true, false] {
        let merged = merged_root(&root);
        if !swap {
            std::fs::rename(root.join("corpus"), root.join("corpus.old")).unwrap();
            std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
            let record = Swap::Full {
                merged: merged.identity().1,
                original: filled(&root, "corpus.old", "old"),
            };
            std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
        }
        let (old, aside) = (root.join("corpus.old"), root.join("aside"));
        let installed = root.join("corpus/merged");
        let observe = move |step| {
            if step == Step::Unlink && installed.exists() && old.exists() && !aside.exists() {
                taken(&old, &aside);
            }
        };
        let refused = crate::store::fixture::observed(observe, || match swap {
            true => swapped(&root, &merged),
            false => recovered(&root),
        });
        let label = format!("swap {swap}");
        refused.expect_err(&label);
        held_as_it_stood(&root, &label);
        assert_eq!(
            names(&root),
            ["aside", "corpus", "corpus.old", "corpus.swap"],
            "{label}"
        );
        assert_eq!(
            snapshot(&root.join("corpus.old")),
            corpus("theirs"),
            "{label}"
        );
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{label}");
    }
}

#[test]
fn a_start_whose_corpus_moves_to_the_merge_s_name_keeps_it_through_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    filled(&root, "corpus", "kept");
    filled(&root, "corpus.old", "old");
    let (from, to) = (root.join("corpus"), root.join("corpus.new"));
    let moved = crate::store::fixture::observed(
        move |step| {
            if step == Step::Unlink && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    moved.expect_err("a start whose corpus left its name goes on");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("kept"));
    held_as_it_stood(&root, "the next start removes the corpus at `corpus.new`");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("kept"));
}

#[test]
fn a_restore_settles_no_record_where_a_directory_takes_the_backup_s_name_behind_its_rename() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    filled(&root, "corpus.old", "old");
    let (current, old) = (root.join("corpus"), root.join("corpus.old"));
    let restore = crate::store::fixture::observed(
        move |step| {
            if step == Step::Sync && current.exists() && !old.exists() {
                std::fs::create_dir(&old).unwrap();
                std::fs::write(old.join("theirs"), "theirs").unwrap();
            }
        },
        || recovered(&root),
    );
    let held = restore.expect_err("a restore settles beside a directory at `corpus.old`");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert!(root.join("corpus.swap").exists(), "the record");
    held_as_it_stood(
        &root,
        "the next start removes the directory at `corpus.old`",
    );
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("theirs"));
}

#[test]
fn a_recovery_reads_each_name_again_behind_the_open_of_the_corpus_it_keeps() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let third_open = |act: Box<dyn Fn()>| {
        let mut opens = 0;
        move |step| {
            opens += usize::from(step == Step::Open);
            if step == Step::Open && opens == 3 {
                act();
            }
        }
    };
    filled(&root, "corpus", "kept");
    filled(&root, "corpus.old", "old");
    let (from, aside) = (root.join("corpus"), root.join("aside"));
    let observe = third_open(Box::new(move || std::fs::rename(&from, &aside).unwrap()));
    let moved = crate::store::fixture::observed(observe, || recovered(&root));
    let held = moved.expect_err("the backup is removed where the corpus left its name");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    assert_eq!(snapshot(&root.join("aside")), corpus("kept"));

    std::fs::remove_dir_all(&root).unwrap();
    let original = filled(&root, "corpus.old", "old");
    let merged = filled(&root, "corpus.new", "merged");
    let record = Swap::Full { merged, original };
    std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
    let (old, aside) = (root.join("corpus.old"), root.join("aside"));
    let observe = third_open(Box::new(move || taken(&old, &aside)));
    let replaced = crate::store::fixture::observed(observe, || recovered(&root));
    let held = replaced.expect_err("a directory that took the backup's name is restored");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(
        names(&root),
        ["aside", "corpus.new", "corpus.old", "corpus.swap"],
        "the root behind a restore that read another directory at `corpus.old`"
    );
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("theirs"));
    assert_eq!(snapshot(&root.join("aside")), corpus("old"));
}

#[test]
fn a_rollback_settles_no_record_where_a_directory_takes_the_backup_s_name_behind_it() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let old = root.join("corpus.old");
    let mut renames = 0;
    let script = crate::step::Script {
        nth: Some((Step::Rename, 2, Outcome::Errno(libc::EIO))),
        observe: Some(Box::new(move |step| {
            renames += usize::from(step == Step::Rename);
            if step == Step::Sync && renames == 4 && !old.exists() {
                std::fs::create_dir(&old).unwrap();
                std::fs::write(old.join("theirs"), "theirs").unwrap();
            }
        })),
        ..Default::default()
    };
    swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the second rename fails");
    assert_eq!(
        names(&root),
        ["corpus", "corpus.new", "corpus.old", "corpus.swap"],
        "the root behind a rollback beside a directory at `corpus.old`"
    );
    held_as_it_stood(
        &root,
        "the next start removes the directory at `corpus.old`",
    );
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("theirs"));
}

#[test]
fn a_start_that_reads_its_corpus_at_the_merge_s_name_too_holds_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    filled(&root, "corpus", "kept");
    filled(&root, "corpus.old", "old");
    let (from, to) = (root.join("corpus"), root.join("corpus.new"));
    let mut checks = 0;
    let moved = crate::store::fixture::observed(
        move |step| {
            checks += usize::from(step == Step::Check);
            if checks == 3 && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    let held = moved.expect_err("one directory read at `corpus` and at `corpus.new` is kept");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    held_as_it_stood(&root, "the next start removes the corpus at `corpus.new`");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("kept"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
}

#[test]
fn a_start_goes_on_only_with_its_corpus_at_the_corpus_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    filled(&root, "corpus", "kept");
    let (from, to) = (root.join("corpus"), root.join("corpus.new"));
    let mut opens = 0;
    let moved = crate::store::fixture::observed(
        move |step| {
            opens += usize::from(step == Step::Open);
            if step == Step::Open && opens == 3 {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    let held = moved.expect_err("a start goes on with no directory at `corpus`");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    let held = recovered(&root).expect_err("the next start removes the corpus at `corpus.new`");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("kept"));
}

#[test]
fn an_adopted_merge_reports_the_count_read_ahead_of_its_swap() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let counted = unfilled(&merged).expect("the merge's output is counted");
    assert_eq!(counted, Ok(1));
    let failing = crate::step::Script {
        nth: Some((Step::List, 0, Outcome::Errno(libc::EIO))),
        ..Default::default()
    };
    let prior = crate::step::install(Some(failing));
    let adoption = adopted(&root, &merged, counted);
    crate::step::install(prior);
    let adoption = adoption.expect("an adopted merge lists nothing behind its swap");
    assert_eq!(adoption, (None, 1));
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

#[test]
fn a_merge_of_no_file_is_discarded_and_reports_the_corpus_it_leaves() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    std::fs::remove_file(root.join("corpus.new/merged")).unwrap();
    let counted = unfilled(&merged).expect("an output of no file is a cause, no error");
    let cause = counted.clone().expect_err("a merge of no file is adopted");
    let adoption = adopted(&root, &merged, counted).expect("the merge's directory is discarded");
    assert_eq!(adoption, (Some(cause), 1));
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

#[test]
fn a_swap_that_cancels_its_record_syncs_the_root_ahead_of_the_record_s_removal() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let pending = root.join("corpus.swap");
    let marks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&marks);
    let mut published = false;
    let observe = move |step| match step {
        Step::Sync if !aside.exists() => published |= pending.exists(),
        Step::Check if published && !aside.exists() => {
            taken(&new, &aside);
            seen.borrow_mut().push("taken");
        }
        Step::Sync => seen.borrow_mut().push("sync"),
        Step::Unlink if pending.exists() => seen.borrow_mut().push("corpus.swap"),
        _ => {}
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a directory that took `corpus.new` behind the record is adopted");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(
        *marks.borrow(),
        ["taken", "sync", "sync", "sync", "corpus.swap", "sync"],
        "the syncs and the record's removal behind the directory that took `corpus.new`"
    );
    assert_eq!(names(&root), ["aside", "corpus", "corpus.new"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

#[test]
fn a_start_whose_backup_moves_to_the_merge_s_name_records_it_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for taken in ["corpus", "corpus.old"] {
        std::fs::remove_dir_all(&root).ok();
        filled(&root, "corpus.old", "kept");
        let (from, to) = (root.join("corpus.old"), root.join("corpus.new"));
        let mut checks = 0;
        let moved = crate::store::fixture::observed(
            move |step| {
                checks += usize::from(step == Step::Check);
                if checks == 3 && from.exists() {
                    std::fs::rename(&from, &to).unwrap();
                }
            },
            || recovered(&root),
        );
        let held = moved.expect_err("one directory read at `corpus.old` and at `corpus.new`");
        assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{taken}: {held}");
        filled(&root, taken, "theirs");
        let label = format!("{taken}: the next start removes the backup at `corpus.new`");
        held_as_it_stood(&root, &label);
        assert_eq!(
            snapshot(&root.join("corpus.new")),
            corpus("kept"),
            "{taken}"
        );
    }
}

#[test]
fn a_start_whose_corpus_moves_behind_its_reads_records_it_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for taken in ["corpus", "corpus.old"] {
        std::fs::remove_dir_all(&root).ok();
        filled(&root, "corpus", "kept");
        let (from, to) = (root.join("corpus"), root.join("corpus.new"));
        let mut opens = 0;
        let moved = crate::store::fixture::observed(
            move |step| {
                opens += usize::from(step == Step::Open);
                if step == Step::Open && opens == 3 {
                    std::fs::rename(&from, &to).unwrap();
                }
            },
            || recovered(&root),
        );
        let held = moved.expect_err("a start goes on with no directory at `corpus`");
        assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{taken}: {held}");
        filled(&root, taken, "theirs");
        let label = format!("{taken}: the next start removes the corpus at `corpus.new`");
        held_as_it_stood(&root, &label);
        assert_eq!(
            snapshot(&root.join("corpus.new")),
            corpus("kept"),
            "{taken}"
        );
    }
}

#[test]
fn a_refused_swap_holds_the_directory_it_read_at_corpus_open_through_its_rollback() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let mut substitute = substituted(&root);
    let (old, theirs) = (root.join("corpus.old"), root.join("corpus.old/theirs"));
    let holders = std::rc::Rc::new(std::cell::Cell::new(None));
    let counted = std::rc::Rc::clone(&holders);
    let observe = move |step| {
        substitute(step);
        if step == Step::Check && theirs.exists() {
            let read = std::fs::metadata(&old).unwrap();
            let held = crate::store::fixture::descriptors_of((read.dev(), read.ino()));
            counted.set(Some(held));
            std::fs::remove_dir_all(&old).unwrap();
            std::fs::create_dir(&old).unwrap();
            std::fs::write(old.join("replaced"), "replaced").unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a directory that replaced the one read at `corpus` moves to `corpus.new`");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(
        holders.get(),
        Some(1),
        "the descriptors that hold the directory read at `corpus`, behind the exchange"
    );
    assert_eq!(
        names(&root),
        ["aside", "corpus", "corpus.old", "corpus.swap"]
    );
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("replaced"));
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(Swap::Original(original).text()),
        "the record behind an exchange whose refused directory left `corpus.old`"
    );
}

#[test]
fn a_start_held_on_a_directory_at_the_merge_s_name_alone_records_it_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let mut lost = Vec::new();
    for taken in ["corpus", "corpus.old"] {
        std::fs::remove_dir_all(&root).ok();
        filled(&root, "corpus.new", "kept");
        let held = recovered(&root).expect_err("a root of `corpus.new` alone gets a corpus");
        assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{taken}: {held}");
        filled(&root, taken, "theirs");
        let before = snapshot(&root);
        let next = recovered(&root).map_err(|held| held.kind());
        if next != Err(io::ErrorKind::InvalidData) || snapshot(&root) != before {
            lost.push(format!("another directory at {taken}: {next:?}"));
            continue;
        }
        std::fs::remove_dir_all(root.join(taken)).unwrap();
        std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
        recovered(&root).expect("the recorded directory alone at `corpus` releases the root");
        assert_eq!(names(&root), ["corpus"], "{taken}");
        assert_eq!(snapshot(&root.join("corpus")), corpus("kept"), "{taken}");
    }
    assert!(
        lost.is_empty(),
        "the next start went on or changed the root: {lost:?}"
    );
}

#[test]
fn a_start_whose_corpus_does_not_open_records_it_for_the_next_start() {
    if crate::sys::euid() == 0 {
        return;
    }
    let case = Case::new();
    let root = case.root.join("fuzz");
    let mode = |name: &str, mode| {
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(root.join(name), permissions).unwrap();
    };
    let mut lost = Vec::new();
    for (kept, taken) in [
        ("corpus", "corpus"),
        ("corpus", "corpus.old"),
        ("corpus.old", "corpus"),
        ("corpus.old", "corpus.old"),
    ] {
        let label = format!("the corpus at {kept}, another directory at {taken}");
        std::fs::remove_dir_all(&root).ok();
        filled(&root, kept, "kept");
        mode(kept, 0o300);
        let unopened = recovered(&root);
        mode(kept, 0o700);
        let unopened = unopened.expect_err(&label);
        assert_eq!(unopened.raw_os_error(), Some(libc::EACCES), "{label}");
        std::fs::rename(root.join(kept), root.join("corpus.new")).unwrap();
        filled(&root, taken, "theirs");
        let before = snapshot(&root);
        let next = recovered(&root).map_err(|held| held.kind());
        if next != Err(io::ErrorKind::InvalidData) || snapshot(&root) != before {
            lost.push(format!("{label}: {next:?}"));
        }
    }
    assert!(
        lost.is_empty(),
        "the next start went on or changed the root: {lost:?}"
    );
}

/// A root that a swap left behind both of its renames: the merged corpus
/// at `corpus`, the corpus it replaced at `corpus.old` and the swap's
/// record of both.
fn installed_root(root: &Path) {
    std::fs::remove_dir_all(root).ok();
    let merged = filled(root, "corpus", "merged");
    let original = filled(root, "corpus.old", "old");
    let record = Swap::Full { merged, original };
    std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
}

/// The next start on `root`, which must end held with the root as it
/// stands and the merged corpus at `corpus.new`.
fn held_with_the_merged_corpus(root: &Path, label: &str) {
    held_as_it_stood(root, label);
    assert_eq!(
        snapshot(&root.join("corpus.new")),
        corpus("merged"),
        "{label}"
    );
}

#[test]
fn a_start_that_reads_the_merged_corpus_at_two_names_under_a_swap_s_record_names_it() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    installed_root(&root);
    read_at_two_names(&root);
    held_with_the_merged_corpus(&root, "behind a corpus read at two names");
}

#[test]
fn a_start_that_reads_the_recorded_original_at_two_names_holds_on_the_two_names_and_records_it() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    installed_root(&root);
    let merged = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let original = std::fs::metadata(root.join("corpus.old")).unwrap().ino();
    let (from, to) = (root.join("corpus.old"), root.join("corpus.new"));
    let mut checks = 0;
    let moved = crate::store::fixture::observed(
        move |step| {
            checks += usize::from(step == Step::Check);
            if checks == 3 && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    let held = moved.expect_err("the original read at `corpus.old` and at `corpus.new` is kept");
    let record = Swap::Kept {
        kept: merged,
        backup: Some(Backup::Filled(original)),
    };
    assert_eq!(
        (
            held.kind(),
            held.to_string(),
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            names(&root)
        ),
        (
            io::ErrorKind::InvalidData,
            "two corpus names give one directory: every name is kept".to_owned(),
            Some(record.text()),
            vec![
                "corpus".to_owned(),
                "corpus.new".to_owned(),
                "corpus.swap".to_owned()
            ]
        ),
        "the start under the record of both directories that read the recorded original at \
         `corpus.old` and again at `corpus.new`: the hold on one directory at two names, \
         ahead of the hold on the original at `corpus.new`, the `kept` record with its \
         `backup` line, and the root's names"
    );
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"));
    recovered(&root).expect("the next start goes on under the `kept` record");
    assert_eq!(
        (names(&root), snapshot(&root.join("corpus"))),
        (vec!["corpus".to_owned()], corpus("merged")),
        "the next start, with no further move: the merged directory alone at `corpus`"
    );
}

#[test]
fn a_start_whose_merged_corpus_does_not_open_under_a_swap_s_record_names_it() {
    if crate::sys::euid() == 0 {
        return;
    }
    let case = Case::new();
    let root = case.root.join("fuzz");
    installed_root(&root);
    let mode = |mode| {
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(root.join("corpus"), permissions).unwrap();
    };
    mode(0o300);
    let unopened = recovered(&root);
    mode(0o700);
    let unopened = unopened.expect_err("a corpus of mode 0300 opens for reading");
    assert_eq!(unopened.raw_os_error(), Some(libc::EACCES), "{unopened}");
    std::fs::rename(root.join("corpus"), root.join("corpus.new")).unwrap();
    held_with_the_merged_corpus(&root, "behind a corpus that did not open");
}

#[test]
fn a_restore_under_a_swap_s_record_names_the_corpus_it_restores_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let original = filled(&root, "corpus.old", "old");
    let merged = filled(&root, "corpus.new", "merged");
    let record = Swap::Full { merged, original };
    std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
    let (from, to) = (root.join("corpus.new"), root.join("corpus"));
    let restore = crate::store::fixture::observed(
        move |step| {
            if step == Step::Rename && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(&root),
    );
    let refused = restore.expect_err("the restore replaces the directory that took `corpus`");
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
    held_as_it_stood(
        &root,
        "the next start removes the corpus the start restored",
    );
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

#[test]
fn a_swap_names_the_corpus_it_installed_ahead_of_its_reads_behind_the_installation() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (from, to) = (root.join("corpus"), root.join("corpus.new"));
    let (installed, old) = (root.join("corpus/merged"), root.join("corpus.old"));
    let moved = crate::store::fixture::observed(
        move |step| {
            if step == Step::Sync && installed.exists() && old.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || swapped(&root, &merged),
    );
    let refused = moved.expect_err("a swap whose installed corpus left its name goes on");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    held_with_the_merged_corpus(&root, "behind a swap whose installed corpus left its name");
}

#[test]
fn a_rollback_exchanges_nothing_where_another_directory_took_the_backup_s_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, old) = (root.join("corpus"), root.join("corpus.old"));
    let (first, second) = (root.join("aside"), root.join("aside.old"));
    let installed = root.join("corpus/merged");
    let observe = move |step| {
        if step == Step::Check && installed.exists() && old.exists() {
            taken(&current, &first);
            std::fs::rename(&old, &second).unwrap();
            std::fs::create_dir(&old).unwrap();
            std::fs::write(old.join("others"), "others").unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a directory that took `corpus` behind the second rename is adopted");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(
        names(&root),
        ["aside", "aside.old", "corpus", "corpus.old", "corpus.swap"]
    );
    assert_eq!(
        (
            snapshot(&root.join("corpus")),
            snapshot(&root.join("corpus.old"))
        ),
        (corpus("theirs"), corpus("others")),
        "the directories that took `corpus` and `corpus.old` behind the second rename"
    );
}

#[test]
fn a_cut_removal_leaves_no_record_that_empties_a_directory_at_the_backup_s_vacant_name() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let empties = || {
        let record = std::fs::read_to_string(root.join("corpus.swap"));
        record.is_ok_and(|record| record.contains("\nbackup "))
    };
    let mut standing = Vec::new();
    for swap in [true, false] {
        for at in 0.. {
            let kill = [(at, Outcome::Kill)];
            let cut = if swap {
                let merged = merged_root(&root);
                scripted(kill, || swapped(&root, &merged)).0
            } else {
                std::fs::remove_dir_all(&root).ok();
                filled(&root, "corpus", "kept");
                filled(&root, "corpus.old", "old");
                scripted(kill, || recovered(&root)).0
            };
            if !root.join("corpus.old").exists() && empties() {
                standing.push((swap, at));
            }
            if cut.is_some() {
                break;
            }
        }
    }
    assert_eq!(
        standing,
        [],
        "the cuts, of a swap (true) and of a start, behind which the record names a backup \
         to empty while `corpus.old` is vacant, so that the next start empties a directory \
         that gets the backup's inode there"
    );
}

#[test]
fn a_start_under_a_record_of_an_emptied_backup_removes_an_empty_directory_alone() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    for file in [None, Some("theirs")] {
        std::fs::remove_dir_all(&root).ok();
        let kept = filled(&root, "corpus", "kept");
        std::fs::create_dir(root.join("corpus.old")).unwrap();
        if let Some(file) = file {
            std::fs::write(root.join("corpus.old").join(file), file).unwrap();
        }
        let backup = std::fs::metadata(root.join("corpus.old")).unwrap().ino();
        let record = format!("kept {kept}\nemptied {backup}\n");
        std::fs::write(root.join("corpus.swap"), record).unwrap();
        let before = snapshot(&root);
        let start = recovered(&root);
        if file.is_none() {
            start.expect("an empty directory of the recorded inode is removed");
            assert_eq!(names(&root), ["corpus"]);
            continue;
        }
        let held = start.expect_err("a directory that holds a file is emptied");
        assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
        assert_eq!(snapshot(&root), before, "the start changed the root");
    }
}

#[test]
fn a_swap_installs_no_directory_that_took_the_merge_s_name_behind_its_first_rename() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, old) = (root.join("corpus"), root.join("corpus.old"));
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let installed = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = std::rc::Rc::clone(&installed);
    let observe = move |step| {
        if step == Step::Check && !current.exists() && old.exists() && !aside.exists() {
            taken(&new, &aside);
        }
        seen.set(seen.get() || current.join("theirs").exists());
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a directory that took `corpus.new` behind the first rename is adopted");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(
        !installed.get(),
        "the directory that took `corpus.new` stood at `corpus` during the swap"
    );
    assert_eq!(names(&root), ["aside", "corpus", "corpus.new"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("theirs"));
}

#[test]
fn a_swap_exchanges_nothing_where_corpus_is_vacant_behind_its_second_rename() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, aside) = (root.join("corpus"), root.join("aside"));
    let installed = root.join("corpus/merged");
    let renames = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&renames);
    let observe = move |step| {
        counted.set(counted.get() + usize::from(step == Step::Rename));
        if step == Step::Check && installed.exists() {
            std::fs::rename(&current, &aside).unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap whose installed corpus left its name goes on");
    assert_eq!(
        (refused.kind(), renames.get()),
        (io::ErrorKind::InvalidData, 3),
        "the swap's error, and its renames: the record's and the two of the installation"
    );
    assert_eq!(names(&root), ["aside", "corpus.old", "corpus.swap"]);
    recovered(&root).expect("the next start restores the corpus the swap replaced");
    assert_eq!(names(&root), ["aside", "corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

/// A start on `root` that reads the directory at `corpus` a second time
/// at `corpus.new`, where `corpus` moves at the start's third lookup.
fn read_at_two_names(root: &Path) {
    let (from, to) = (root.join("corpus"), root.join("corpus.new"));
    let mut checks = 0;
    let moved = crate::store::fixture::observed(
        move |step| {
            checks += usize::from(step == Step::Check);
            if checks == 3 && from.exists() {
                std::fs::rename(&from, &to).unwrap();
            }
        },
        || recovered(root),
    );
    let held = moved.expect_err("one directory read at `corpus` and at `corpus.new` is kept");
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{held}");
}

#[test]
fn a_start_that_refuses_keeps_a_record_that_admits_no_directory_it_read_or_names_one() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for label in [
        "a swap's record and another directory",
        "a record of an emptied backup",
    ] {
        std::fs::remove_dir_all(&root).ok();
        let record = if label.starts_with("a swap") {
            let merged = filled(&root, "aside", "merged");
            filled(&root, "corpus", "theirs");
            let original = filled(&root, "corpus.old", "old");
            Swap::Full { merged, original }
        } else {
            let kept = filled(&root, "corpus", "kept");
            let backup = Some(Backup::Emptied(filled(&root, "corpus.old", "old")));
            Swap::Kept { kept, backup }
        };
        let record = record.text();
        std::fs::write(root.join("corpus.swap"), &record).unwrap();
        read_at_two_names(&root);
        assert_eq!(
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            Some(record),
            "{label}: the record behind the refusal"
        );
        std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
        if label.starts_with("a swap") {
            held_as_it_stood(&root, label);
        } else {
            let before = snapshot(&root);
            let held = recovered(&root).expect_err(label);
            assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{label}: {held}");
            assert_eq!(
                snapshot(&root),
                before,
                "{label}: the next start changed the root"
            );
        }
        assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"), "{label}");
    }
}

/// Whether the record under `root` is a `kept` record.
fn kept_stands(root: &Path) -> bool {
    std::fs::read_to_string(root.join("corpus.swap"))
        .is_ok_and(|record| record.starts_with("kept "))
}

#[test]
fn a_swap_reads_corpus_last_ahead_of_emptying_the_backup() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, aside) = (root.join("corpus"), root.join("aside"));
    let watched = root.clone();
    let mut lookups = 0;
    let observe = move |step| {
        lookups += usize::from(step == Step::Check && kept_stands(&watched));
        if lookups == 3 && current.exists() {
            std::fs::rename(&current, &aside).unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap whose installed corpus left its name empties the backup");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(
        std::fs::read(root.join("corpus.old/old")).ok(),
        Some(b"old".to_vec()),
        "the backup's file behind a corpus that left its name at the last lookup ahead of \
         the emptying"
    );
    assert!(kept_stands(&root), "the record");
}

#[test]
fn a_backup_that_is_away_at_its_emptying_is_recorded_as_no_emptied_one() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (swap, filled) in [(true, true), (true, false), (false, true), (false, false)] {
        let merged = merged_root(&root);
        if !filled {
            std::fs::remove_file(root.join("corpus/old")).unwrap();
        }
        if !swap {
            std::fs::rename(root.join("corpus"), root.join("corpus.old")).unwrap();
            std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
        }
        let (old, aside) = (root.join("corpus.old"), root.join("aside"));
        let watched = root.clone();
        let back = std::rc::Rc::new(std::cell::Cell::new(None));
        let came = std::rc::Rc::clone(&back);
        let mut moves = 0;
        let observe = move |step| {
            if moves == 0 && step == Step::Unlink && kept_stands(&watched) && old.exists() {
                moves = 1;
                std::fs::rename(&old, &aside).unwrap();
            } else if moves == 1 {
                moves = 2;
                came.set(Some(step));
                std::fs::rename(&aside, &old).unwrap();
            }
        };
        let refused = crate::store::fixture::observed(observe, || match swap {
            true => swapped(&root, &merged),
            false => recovered(&root),
        });
        let label = format!("swap {swap}, filled {filled}");
        assert_eq!(
            back.get(),
            Some(Step::Sync),
            "{label}: the step behind an emptying that found no backup at its open, at which \
             the backup came back; an unlink there is a removal with no walk behind it"
        );
        let refused = refused.expect_err(&label);
        assert_eq!(
            refused.kind(),
            io::ErrorKind::InvalidData,
            "{label}: {refused}"
        );
        let record = std::fs::read_to_string(root.join("corpus.swap")).unwrap();
        let backup = match filled {
            true => corpus("old"),
            false => crate::store::fixture::Snapshot::new(),
        };
        assert!(
            record.contains("\nbackup ")
                && root.join("corpus.old").is_dir()
                && snapshot(&root.join("corpus.old")) == backup,
            "{label}: the record behind a backup that was away at its emptying and back at \
             the step behind it, {record:?}, and the backup with its entries"
        );
        recovered(&root).expect("the next start removes the backup that came back");
        assert_eq!(names(&root), ["corpus"], "{label}");
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{label}");
    }
}

#[test]
fn a_backup_that_leaves_its_name_behind_the_emptying_s_open_is_recorded_as_no_emptied_one() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    const ID: &str = "campaign::seeds::fuzz::tests::\
        a_backup_that_leaves_its_name_behind_the_emptying_s_open_is_recorded_as_no_emptied_one";
    let _processes = processes();
    if !crate::store::fixture::enters_alone(ID, Duration::from_secs(60)) {
        return;
    }
    let case = Case::new();
    let root = case.root.join("fuzz");
    drop(merged_root(&root));
    let (old, aside) = (root.join("corpus.old"), root.join("aside"));
    std::fs::rename(root.join("corpus"), &old).unwrap();
    std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
    let held = crate::store::HeldDir::open(&root).unwrap();
    let read = |name: &str| held.directory(&entry(name)).unwrap().unwrap();
    let (kept, backup) = (read("corpus").identity().1, read("corpus.old"));
    let record = Swap::Kept {
        kept,
        backup: Some(Backup::Filled(backup.identity().1)),
    };
    written(&held, record).unwrap();
    let leaving = Arc::new(AtomicBool::new(true));
    let (armed, to) = (Arc::clone(&leaving), aside.clone());
    crate::sys::tests::answered(libc::SYS_getdents64, move |_| {
        armed.load(Ordering::SeqCst).then(|| {
            std::fs::rename(&old, &to).ok();
            -i64::from(libc::ENOENT)
        })
    });
    let removal = unbacked(&held, kept, &backup, false);
    leaving.store(false, Ordering::SeqCst);
    assert_eq!(
        (
            removal.map_err(|refused| refused.kind()),
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            snapshot(&aside),
        ),
        (Ok(()), Some(record.text()), corpus("old")),
        "the removal of a backup that leaves `corpus.old` between the emptying's open and \
         a listing answered with ENOENT, the record behind it, and the backup's file"
    );
}

#[test]
fn a_swap_whose_lookup_of_the_merge_s_name_fails_behind_its_first_rename_rolls_back() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let script = crate::step::Script {
        nth: Some((Step::Check, 6, Outcome::Errno(libc::EIO))),
        ..Default::default()
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the lookup of `corpus.new` behind the first rename fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO), "{failed}");
    assert_eq!(names(&root), ["corpus", "corpus.new"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));
}

#[test]
fn a_rollback_names_the_original_it_put_back_for_the_next_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, old) = (root.join("corpus"), root.join("corpus.old"));
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let mut back = false;
    let observe = move |step| {
        if step == Step::Check && !current.exists() && old.exists() && !aside.exists() {
            taken(&new, &aside);
        } else if step == Step::Sync && current.join("old").exists() && aside.exists() && !back {
            back = true;
            std::fs::remove_dir_all(&new).unwrap();
            std::fs::rename(&current, &new).unwrap();
            std::fs::rename(&aside, &current).unwrap();
        }
    };
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a rollback whose original left `corpus` behind it settles");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"));
    held_as_it_stood(&root, "the next start removes the original at `corpus.new`");
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"));
}

#[test]
fn a_swap_whose_lookup_of_the_merge_s_name_fails_behind_its_record_names_the_original() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let script = crate::step::Script {
        nth: Some((Step::Check, 4, Outcome::Errno(libc::EIO))),
        ..Default::default()
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the lookup of `corpus.new` behind the record fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO), "{failed}");
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(Swap::Original(original).text()),
        "the record behind a swap that read its original at `corpus` and renamed nothing"
    );
    recovered(&root).expect("the next start goes on with the original");
    assert_eq!(names(&root), ["corpus"]);
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"));
}

/// Moves the directory at `corpus` under `root` to `corpus.new` and the
/// one at `from` to `corpus`, as another party's renames would.
fn displaced(root: &Path, from: &str) {
    let held = root.join("held");
    std::fs::rename(root.join("corpus"), &held).unwrap();
    std::fs::rename(root.join(from), root.join("corpus")).unwrap();
    std::fs::rename(&held, root.join("corpus.new")).unwrap();
}

/// Requires that a start on `root` ends held with the root as it stood
/// and the replaced corpus at `corpus.new`.
fn held_beside_the_original_at_the_merge_s_name(root: &Path, label: &str) {
    held_as_it_stood(root, label);
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"), "{label}");
}

/// Recovery on `root` must return `InvalidData` before reaching any
/// `Rename`, `Write`, `Unlink` or `Mkdir` step, and preserve the names,
/// bytes and top-level inodes of `root`.
fn held_as_it_stood(root: &Path, label: &str) -> io::Error {
    let before = standing(root);
    let (held, reached) = scripted([], || recovered(root));
    let held = held.expect("the start returns").expect_err(label);
    assert_eq!(held.kind(), io::ErrorKind::InvalidData, "{label}: {held}");
    let changing: Vec<&Step> = reached
        .iter()
        .filter(|step| {
            matches!(
                step,
                Step::Rename | Step::Write | Step::Unlink | Step::Mkdir
            )
        })
        .collect();
    assert_eq!(
        changing,
        Vec::<&Step>::new(),
        "{label}: the steps of the next start that rename, write, remove or create"
    );
    assert_eq!(
        standing(root),
        before,
        "{label}: the next start changed the root"
    );
    held
}

#[test]
fn a_settling_removes_no_record_where_the_original_left_corpus_at_one_of_its_lookups() {
    use std::os::unix::fs::MetadataExt;
    const LOOKUPS: [&str; 4] = [
        "the check of the record's publication",
        "the rollback's read of `corpus`",
        "the settling's read of `corpus.old`",
        "the settling's read of `corpus`",
    ];
    let case = Case::new();
    let root = case.root.join("fuzz");
    for lookup in 0..=LOOKUPS.len() {
        let merged = merged_root(&root);
        let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
        let watched = root.clone();
        let counted = std::rc::Rc::new(std::cell::Cell::new(0));
        let (lookups, mut away) = (std::rc::Rc::clone(&counted), false);
        let script = crate::step::Script {
            nth: Some((Step::Check, 6, Outcome::Errno(libc::EIO))),
            observe: Some(Box::new(move |step| {
                let recorded = std::fs::read_to_string(watched.join("corpus.swap"))
                    .is_ok_and(|record| record.starts_with("original "));
                lookups.set(lookups.get() + usize::from(step == Step::Check && recorded));
                if lookup > 0 && lookups.get() == lookup && !away {
                    away = true;
                    displaced(&watched, "corpus.new");
                }
            })),
            ..Default::default()
        };
        let failed = swapped_under(script, &root, &merged).expect("the swap returns");
        let Some(at) = lookup.checked_sub(1) else {
            assert_eq!(
                (
                    failed.map_err(|failed| failed.raw_os_error()),
                    counted.get()
                ),
                (Err(Some(libc::EIO)), LOOKUPS.len()),
                "a rollback that settles, and the count of its lookups under its \
                 `original` record: {LOOKUPS:?}"
            );
            continue;
        };
        let label = format!("the original left `corpus` at {}", LOOKUPS[at]);
        failed.expect_err(&label);
        assert_eq!(
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            Some(Swap::Original(original).text()),
            "{label}: the record"
        );
        held_beside_the_original_at_the_merge_s_name(&root, &label);
    }
}

/// A script under which a swap on `root` reads the original at `corpus`
/// behind the failure `exit` names. `first rename`: the first rename
/// fails. `installed read`: another party exchanges `corpus` and
/// `corpus.old` ahead of the read behind the second rename.
/// `move back`: the lookup of `corpus.new` behind the first rename fails
/// and another party moves the original back as the swap's own move
/// starts. `exchange`: another party moves the refused directory out and
/// the original back as the swap's exchange starts. `cancellation`: the
/// lookup of `corpus.new` behind the record fails. `rollback`: the
/// lookup of `corpus.new` behind the first rename fails.
/// `exchange rollback`: another directory takes `corpus.new` ahead of
/// the second rename. `rollback read` extends `rollback`, and
/// `exchange rollback read` extends `exchange rollback`. In both cases,
/// at the first lookup after the swap restores the original, another
/// party moves the original from `corpus` to `corpus.new` and the merged
/// directory to `corpus`. `taken cancellation`: once `corpus.swap`
/// exists, another directory takes `corpus.new` ahead of the swap's next
/// lookup of that name. `exchange rollback backup read` and
/// `exchange rollback move` extend `exchange rollback`. In the first,
/// another party moves the refused directory from `corpus.old` to `gone`
/// at the second lookup after the exchange. In the second, step 20
/// fails with `EIO`. `backup read`: at the first lookup after the swap's
/// first rename, another party moves the original from `corpus.old` back
/// to `corpus`.
fn leaving(root: &Path, exit: &'static str) -> crate::step::Script {
    let eio = Outcome::Errno(libc::EIO);
    let watched = root.to_path_buf();
    let (current, old) = (root.join("corpus"), root.join("corpus.old"));
    let (held, refused) = (root.join("held"), root.join("refused"));
    let (new, aside) = (root.join("corpus.new"), root.join("aside"));
    let (pending, gone) = (root.join("corpus.swap"), root.join("gone"));
    let mut substitute = substituted(root);
    let (mut renames, mut exchanged) = (0, 0);
    let observe = move |step| {
        renames += usize::from(step == Step::Rename);
        let installed = step == Step::Check && current.join("merged").exists() && old.exists();
        let back = step == Step::Check && renames >= 3 && current.join("old").exists();
        exchanged += usize::from(back && old.join("theirs").exists());
        match exit {
            "installed read" if installed => {
                std::fs::rename(&current, &held).unwrap();
                std::fs::rename(&old, &current).unwrap();
                std::fs::rename(&held, &old).unwrap();
            }
            "move back" if step == Step::Rename && renames == 3 => {
                std::fs::rename(&old, &current).unwrap();
            }
            "backup read" if step == Step::Check && !current.exists() && old.exists() => {
                std::fs::rename(&old, &current).unwrap();
            }
            "exchange rollback" | "exchange rollback move" => substitute(step),
            "exchange rollback backup read" => {
                substitute(step);
                if back && exchanged == 2 {
                    std::fs::rename(&old, &gone).unwrap();
                }
            }
            "taken cancellation" if step == Step::Check && pending.exists() && !aside.exists() => {
                taken(&new, &aside);
            }
            "rollback read" if back => displaced(&watched, "corpus.new"),
            "exchange rollback read" => {
                substitute(step);
                if back {
                    displaced(&watched, "aside");
                }
            }
            "exchange" => {
                substitute(step);
                if step == Step::Rename && current.join("theirs").exists() {
                    std::fs::rename(&current, &refused).unwrap();
                    std::fs::rename(&old, &current).unwrap();
                }
            }
            _ => {}
        }
    };
    crate::step::Script {
        at: match exit {
            "cancellation" => vec![(9, eio)],
            "first rename" => vec![(10, eio)],
            "move back" | "rollback" | "rollback read" => vec![(12, eio)],
            "exchange rollback move" => vec![(20, eio)],
            _ => Vec::new(),
        },
        observe: Some(Box::new(observe)),
        ..Default::default()
    }
}

/// The kind of an `EIO` error.
fn eio() -> io::ErrorKind {
    io::Error::from_raw_os_error(libc::EIO).kind()
}

/// Requires that a swap under [`leaving`] for `exit` returns an error of
/// kind `first` and leaves the `original` record, and that the next
/// start holds once the merged directory stands at `corpus` and the
/// original at `corpus.new`. `merged_at` names the directory the helper
/// moves to `corpus`. With `None`, the script under `exit` has made both
/// moves.
fn names_the_original(exit: &'static str, first: io::ErrorKind, merged_at: Option<&str>) {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let failed = swapped_under(leaving(&root, exit), &root, &merged)
        .expect("the swap returns")
        .expect_err(exit);
    assert_eq!(failed.kind(), first, "{exit}: {failed}");
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(Swap::Original(original).text()),
        "{exit}: the record behind a swap that read or put its original at `corpus`"
    );
    if let Some(merged_at) = merged_at {
        displaced(&root, merged_at);
    }
    held_beside_the_original_at_the_merge_s_name(&root, exit);
}

#[test]
fn a_swap_whose_first_rename_fails_names_the_original_it_reads_at_corpus() {
    names_the_original("first rename", eio(), Some("corpus.new"));
}

#[test]
fn a_swap_that_reads_the_original_at_corpus_behind_its_second_rename_names_it() {
    names_the_original(
        "installed read",
        io::ErrorKind::InvalidData,
        Some("corpus.old"),
    );
}

#[test]
fn a_swap_whose_move_back_fails_names_the_original_it_reads_at_corpus() {
    names_the_original("move back", eio(), Some("corpus.new"));
}

#[test]
fn a_swap_whose_exchange_fails_names_the_original_it_reads_at_corpus() {
    names_the_original("exchange", io::ErrorKind::NotFound, Some("aside"));
}

#[test]
fn a_rollback_names_the_original_ahead_of_its_read_of_corpus() {
    names_the_original("rollback read", io::ErrorKind::InvalidData, None);
}

#[test]
fn an_exchange_rollback_names_the_original_ahead_of_its_read_of_corpus() {
    names_the_original("exchange rollback read", io::ErrorKind::InvalidData, None);
}

#[test]
fn a_swap_whose_first_rename_fails_keeps_its_record_where_its_read_of_corpus_fails() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
    let script = crate::step::Script {
        at: vec![
            (10, Outcome::Errno(libc::EIO)),
            (11, Outcome::Errno(libc::EACCES)),
        ],
        ..Default::default()
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err("premise: the first rename fails");
    assert_eq!(failed.raw_os_error(), Some(libc::EIO), "{failed}");
    let record = Swap::Full {
        merged: merged.identity().1,
        original,
    };
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(record.text()),
        "the record behind a failed read of `corpus`"
    );
}

/// Requires of a swap under [`leaving`] for `exit`, whose write of the
/// `original` record fails at the staged file's sync: an error of kind
/// `first` whose text names the write's error, the root's names `left`
/// with the original at `corpus`, and the record of both directories.
/// Where `left` holds no `corpus.old`, the next start goes on with the
/// original.
fn keeps_its_first_error(exit: &'static str, first: io::ErrorKind, left: &[&str]) {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let record = Swap::Full {
        merged: merged.identity().1,
        original: std::fs::metadata(root.join("corpus")).unwrap().ino(),
    };
    let script = crate::step::Script {
        nth: Some((Step::Sync, 2, Outcome::Errno(libc::ENOSPC))),
        ..leaving(&root, exit)
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err(exit);
    let unwritten = io::Error::from_raw_os_error(libc::ENOSPC).to_string();
    assert!(
        failed.kind() == first && failed.to_string().contains(&unwritten),
        "{exit}: the swap's first error with the write's error beside it: {failed:?}"
    );
    assert_eq!(names(&root), left, "{exit}: the root behind the swap");
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"), "{exit}");
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(record.text()),
        "{exit}: the record behind a write that failed ahead of its publication"
    );
    if left.contains(&"corpus.old") {
        return;
    }
    recovered(&root).expect("the next start goes on with the original");
    let scratch = [".corpus.swap.tmp", "corpus.new", "corpus.swap"];
    let kept: Vec<&str> = left
        .iter()
        .copied()
        .filter(|name| !scratch.contains(name))
        .collect();
    assert_eq!(names(&root), kept, "{exit}: the root behind the next start");
    assert_eq!(snapshot(&root.join("corpus")), corpus("old"), "{exit}");
}

/// The names under a root whose swap moved nothing and left a staged
/// record beside the published one.
const UNMOVED: [&str; 4] = [".corpus.swap.tmp", "corpus", "corpus.new", "corpus.swap"];

#[test]
fn a_cancellation_whose_record_write_fails_returns_the_lookup_s_error() {
    keeps_its_first_error("cancellation", eio(), &UNMOVED);
}

#[test]
fn a_cancellation_whose_record_write_fails_settles_no_record() {
    let left = [
        ".corpus.swap.tmp",
        "aside",
        "corpus",
        "corpus.new",
        "corpus.swap",
    ];
    keeps_its_first_error("taken cancellation", io::ErrorKind::InvalidData, &left);
}

#[test]
fn a_rollback_whose_record_write_fails_returns_the_lookup_s_error() {
    keeps_its_first_error("rollback", eio(), &UNMOVED);
}

#[test]
fn an_exchange_rollback_whose_record_write_fails_moves_the_refused_directory_out() {
    let left = [
        ".corpus.swap.tmp",
        "aside",
        "corpus",
        "corpus.new",
        "corpus.swap",
    ];
    keeps_its_first_error("exchange rollback", io::ErrorKind::InvalidData, &left);
}

#[test]
fn a_swap_exit_whose_record_write_fails_returns_the_exit_s_own_error() {
    keeps_its_first_error("first rename", eio(), &UNMOVED);
    keeps_its_first_error("move back", eio(), &UNMOVED);
    let left = [".corpus.swap.tmp", "corpus", "corpus.old", "corpus.swap"];
    keeps_its_first_error("installed read", io::ErrorKind::InvalidData, &left);
    let left = [
        ".corpus.swap.tmp",
        "aside",
        "corpus",
        "corpus.swap",
        "refused",
    ];
    keeps_its_first_error("exchange", io::ErrorKind::NotFound, &left);
}

/// Requires of a swap under [`leaving`] for `exit`, whose write of the
/// `original` record fails at the staged file's sync and whose rollback
/// fails again at a later step: an error of kind `first` whose text
/// holds `started`, the write's error and `later` in that order, the
/// root's names `left`, and the record of both directories.
fn names_each_failure(
    exit: &'static str,
    first: io::ErrorKind,
    started: &str,
    later: &str,
    left: &[&str],
) {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let record = Swap::Full {
        merged: merged.identity().1,
        original: std::fs::metadata(root.join("corpus")).unwrap().ino(),
    };
    let script = crate::step::Script {
        nth: Some((Step::Sync, 2, Outcome::Errno(libc::ENOSPC))),
        ..leaving(&root, exit)
    };
    let failed = swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err(exit);
    let unwritten = io::Error::from_raw_os_error(libc::ENOSPC);
    let text = format!(
        "{started}; the write of corpus.swap failed as well: {unwritten}; a later step of the \
         rollback failed as well: {later}"
    );
    assert_eq!(
        (failed.kind(), failed.to_string()),
        (first, text),
        "{exit}: the error that started the rollback, then the write's error and the later \
         step's"
    );
    assert_eq!(names(&root), left, "{exit}: the root behind the swap");
    assert_eq!(
        std::fs::read_to_string(root.join("corpus.swap")).ok(),
        Some(record.text()),
        "{exit}: the record behind a write that failed ahead of its publication"
    );
}

#[test]
fn a_rollback_whose_record_write_and_read_of_corpus_fail_returns_the_lookup_s_error() {
    let unread = io::Error::from_raw_os_error(libc::EIO).to_string();
    let left = [".corpus.swap.tmp", "corpus", "corpus.new", "corpus.swap"];
    let moved = "corpus changed behind its read";
    names_each_failure("rollback read", eio(), &unread, moved, &left);
}

/// [`names_each_failure`] for an exchange rollback under `exit`, which
/// the mismatch at `corpus` starts.
fn names_the_mismatch_first(exit: &'static str, later: &str, left: &[&str]) {
    let mismatch = foreign("corpus").to_string();
    names_each_failure(exit, io::ErrorKind::InvalidData, &mismatch, later, left);
}

#[test]
fn an_exchange_rollback_whose_record_write_and_read_of_corpus_fail_returns_the_mismatch() {
    let left = [
        ".corpus.swap.tmp",
        "corpus",
        "corpus.new",
        "corpus.old",
        "corpus.swap",
    ];
    let moved = "corpus changed behind its read";
    names_the_mismatch_first("exchange rollback read", moved, &left);
}

#[test]
fn an_exchange_rollback_whose_record_write_and_read_of_the_backup_s_name_fail_returns_the_mismatch()
{
    let left = [".corpus.swap.tmp", "aside", "corpus", "corpus.swap", "gone"];
    let moved = "corpus.old changed behind its read";
    names_the_mismatch_first("exchange rollback backup read", moved, &left);
}

#[test]
fn an_exchange_rollback_whose_record_write_and_move_out_fail_returns_the_mismatch() {
    let left = [
        ".corpus.swap.tmp",
        "aside",
        "corpus",
        "corpus.old",
        "corpus.swap",
    ];
    let unmoved = io::Error::from_raw_os_error(libc::EIO).to_string();
    names_the_mismatch_first("exchange rollback move", &unmoved, &left);
}

/// Requires of a swap under [`leaving`] for `exit`, whose write of the
/// `original` record fails at the staged file's sync where `unwritten`
/// is set: an error, the original at `corpus` and the record of both
/// directories. Another party then moves the merged directory from
/// `merged_at` to `corpus` and the original to `corpus.new`, and the
/// next start must hold with the root as it stands.
fn holds_the_original_under_the_swap_s_record(
    exit: &'static str,
    unwritten: bool,
    merged_at: &str,
) {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let record = Swap::Full {
        merged: merged.identity().1,
        original: std::fs::metadata(root.join("corpus")).unwrap().ino(),
    };
    let script = crate::step::Script {
        nth: unwritten.then_some((Step::Sync, 2, Outcome::Errno(libc::ENOSPC))),
        ..leaving(&root, exit)
    };
    swapped_under(script, &root, &merged)
        .expect("the swap returns")
        .expect_err(exit);
    assert_eq!(
        (
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            snapshot(&root.join("corpus")),
            root.join("corpus.old").exists(),
        ),
        (Some(record.text()), corpus("old"), false),
        "{exit}: the record behind the swap, the original at `corpus` and `corpus.old`"
    );
    if merged_at != "corpus.new" {
        std::fs::rename(root.join("corpus.new"), root.join("refused")).unwrap();
    }
    displaced(&root, merged_at);
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{exit}");
    held_beside_the_original_at_the_merge_s_name(&root, exit);
}

#[test]
fn a_start_holds_on_the_original_at_the_merge_s_name_behind_a_rollback_s_failed_record_write() {
    holds_the_original_under_the_swap_s_record("rollback", true, "corpus.new");
}

#[test]
fn a_start_holds_on_the_original_at_the_merge_s_name_behind_a_swap_s_changed_backup() {
    holds_the_original_under_the_swap_s_record("backup read", false, "corpus.new");
}

#[test]
fn a_start_holds_on_the_original_at_the_merge_s_name_behind_a_cancellation_s_failed_record_write() {
    holds_the_original_under_the_swap_s_record("taken cancellation", true, "aside");
}

#[test]
fn a_start_holds_on_the_original_at_the_merge_s_name_ahead_of_the_record_of_an_unopened_corpus() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let record = Swap::Full {
        merged: merged.identity().1,
        original: std::fs::metadata(root.join("corpus")).unwrap().ino(),
    };
    std::fs::write(root.join("corpus.swap"), record.text()).unwrap();
    displaced(&root, "corpus.new");
    let unopened = std::fs::Permissions::from_mode(0o300);
    std::fs::set_permissions(root.join("corpus"), unopened).unwrap();
    let held = recovered(&root).map_err(|held| held.kind());
    let opened = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(root.join("corpus"), opened).unwrap();
    assert_eq!(
        (
            held,
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            snapshot(&root.join("corpus.new")),
        ),
        (
            Err(io::ErrorKind::InvalidData),
            Some(record.text()),
            corpus("old")
        ),
        "a start under the record of both directories whose merged directory at `corpus` \
         does not open, the record behind it, and the original at `corpus.new`"
    );
}

#[test]
fn a_record_that_names_one_directory_as_merged_and_original_is_refused_and_holds_the_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    displaced(&root, "corpus.new");
    let twice = merged.identity().1;
    let record = Swap::Full {
        merged: twice,
        original: twice,
    }
    .text();
    std::fs::write(root.join("corpus.swap"), &record).unwrap();
    let label = "a record that names the merged directory at `corpus` as the original too";
    held_beside_the_original_at_the_merge_s_name(&root, label);
    assert_eq!(Swap::parsed(&record), None, "{record:?}");
}

#[test]
fn a_record_that_names_the_kept_directory_as_its_backup_is_refused_and_holds_the_start() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for tag in ["backup", "emptied"] {
        std::fs::remove_dir_all(&root).ok();
        let kept = filled(&root, "corpus", "kept");
        filled(&root, "corpus.new", "theirs");
        let record = format!("kept {kept}\n{tag} {kept}\n");
        std::fs::write(root.join("corpus.swap"), &record).unwrap();
        let label = format!("a `kept` record whose `{tag}` line names the kept directory");
        let held = held_as_it_stood(&root, &label);
        assert_eq!(
            (held.to_string(), Swap::parsed(&record)),
            ("corpus.swap holds no directory inode".to_owned(), None),
            "{label}: the start's refusal and the parse of {record:?}"
        );
        assert_eq!(
            snapshot(&root.join("corpus.new")),
            corpus("theirs"),
            "{label}"
        );

        std::fs::remove_dir_all(&root).unwrap();
        let kept = filled(&root, "corpus", "kept");
        let removed = filled(&root, "corpus.old", "old");
        std::fs::remove_dir_all(root.join("corpus.old")).unwrap();
        filled(&root, "corpus.new", "theirs");
        let record = format!("kept {kept}\n{tag} {removed}\n");
        assert_ne!(
            kept, removed,
            "premise: two directories that stood together"
        );
        std::fs::write(root.join("corpus.swap"), &record).unwrap();
        recovered(&root).expect("a record whose second line names a removed backup settles");
        assert_eq!(
            (names(&root), snapshot(&root.join("corpus"))),
            (vec!["corpus".to_owned()], corpus("kept")),
            "`{tag}` of a removed backup: the start keeps `corpus`, removes the directory at \
             `corpus.new` and settles the record"
        );
    }
}

#[test]
fn a_swap_records_no_directory_as_both_merged_and_original() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let pending = root.join("corpus.swap");
    let records = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&records);
    let mut exchange = exchanged_at_check(&root, 2);
    let (watch, observe) = watched(&root, &["corpus.old"], move |step| {
        seen.borrow_mut()
            .extend(std::fs::read_to_string(&pending).ok());
        exchange(step);
    });
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap that reads its merged directory at `corpus` replaces a corpus");
    let left = std::fs::read_to_string(root.join("corpus.swap")).ok();
    records.borrow_mut().extend(left);
    records.borrow_mut().dedup();
    assert_eq!(
        (refused.kind(), records.take(), names(&root)),
        (
            io::ErrorKind::InvalidData,
            vec![Swap::Merged(merged.identity().1).text()],
            vec![
                "corpus".to_owned(),
                "corpus.new".to_owned(),
                "corpus.swap".to_owned()
            ]
        ),
        "the swap whose `corpus` and `corpus.new` changed places between its read of \
         `corpus.new` and its read of `corpus`, each record that stood at a step or behind \
         the swap, and the root's names: {refused}"
    );
    assert_eq!(
        watch.take(),
        Watch {
            strayed: vec![],
            renames: 1
        },
        "the steps of the swap that found a directory at `corpus.old` or none at `corpus`, \
         and its renames: the record's publication alone"
    );
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
    let label = "the start behind the swap, with the original at `corpus.new`";
    held_beside_the_original_at_the_merge_s_name(&root, label);
}

#[derive(Debug, Default, PartialEq)]
struct Watch {
    /// Each step at which `corpus` was missing or a watched name held an
    /// entry, read before the wrapped observer acts.
    strayed: Vec<Step>,
    renames: usize,
}

/// These refusal tests require the backup, record and staged-record
/// paths to stay vacant at every step.
const UNRECORDED: [&str; 3] = ["corpus.old", "corpus.swap", ".corpus.swap.tmp"];

fn watched(
    root: &Path,
    vacant: &'static [&'static str],
    mut observe: impl FnMut(Step) + 'static,
) -> (
    std::rc::Rc<std::cell::RefCell<Watch>>,
    impl FnMut(Step) + 'static,
) {
    let root = root.to_path_buf();
    let found = std::rc::Rc::new(std::cell::RefCell::new(Watch::default()));
    let seen = std::rc::Rc::clone(&found);
    let checked = move |step| {
        let taken = vacant
            .iter()
            .any(|name| root.join(name).try_exists().unwrap());
        let mut watch = seen.borrow_mut();
        if taken || !root.join("corpus").try_exists().unwrap() {
            watch.strayed.push(step);
        }
        watch.renames += usize::from(step == Step::Rename);
        drop(watch);
        observe(step);
    };
    (found, checked)
}

/// On `Step::Check` number `at`, the observer moves the directory at
/// `corpus` to `corpus.old` and the one at `corpus.new` to `corpus`, as
/// another party's renames would.
fn backed_up_at_check(root: &Path, at: usize) -> impl FnMut(Step) + 'static {
    let (current, new) = (root.join("corpus"), root.join("corpus.new"));
    let old = root.join("corpus.old");
    let mut checks = 0;
    move |step| {
        checks += usize::from(step == Step::Check);
        if step == Step::Check && checks == at {
            std::fs::rename(&current, &old).unwrap();
            std::fs::rename(&new, &current).unwrap();
        }
    }
}

#[test]
fn a_start_holds_on_the_original_at_the_backup_s_name_behind_a_swap_that_read_its_merge_at_corpus()
{
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (watch, observe) = watched(&root, &[], backed_up_at_check(&root, 2));
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap that reads its merged directory at `corpus` replaces a corpus");
    assert_eq!(
        (
            refused.kind(),
            std::fs::read_to_string(root.join("corpus.swap")).ok(),
            names(&root),
            watch.take()
        ),
        (
            io::ErrorKind::InvalidData,
            Some(Swap::Merged(merged.identity().1).text()),
            vec![
                "corpus".to_owned(),
                "corpus.old".to_owned(),
                "corpus.swap".to_owned()
            ],
            Watch {
                strayed: vec![],
                renames: 1
            }
        ),
        "the swap whose original moved to `corpus.old` and whose merged directory moved to \
         `corpus` between its read of `corpus.new` and its read of `corpus`, the record \
         behind it, the root's names, and the steps that found no `corpus` and the \
         renames of the swap: {refused}"
    );
    held_as_it_stood(&root, "the next start, with the original at `corpus.old`");
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
    assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
}

/// The helper simulates another party's move of `corpus` to `corpus.old`
/// and of `corpus.new` to `corpus` at `Step::Check` number `at`, and fails
/// the swap's write of `merged <inode>` at the staged file's sync (1) and
/// at the root directory's sync after the swap publishes `corpus.swap`
/// (2). The swap must return `InvalidData` with the `ENOSPC` message after
/// `refusal`. Under the published record the next start must return
/// `InvalidData` and leave the root unchanged. If the staged file's sync
/// fails before publication, the next start keeps `corpus` and removes
/// `corpus.old`.
fn keeps_its_refusal_s_kind_where_its_record_write_fails(at: usize, refusal: &str) {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (sync, published) in [(0, false), (1, true)] {
        let merged = merged_root(&root);
        let (watch, observe) = watched(&root, &[], backed_up_at_check(&root, at));
        let script = crate::step::Script {
            nth: Some((Step::Sync, sync, Outcome::Errno(libc::ENOSPC))),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap that reads its merged directory at `corpus` replaces a corpus");
        let unwritten = io::Error::from_raw_os_error(libc::ENOSPC);
        let text = format!("{refusal}; the write of corpus.swap failed as well: {unwritten}");
        let left: &[&str] = match published {
            true => &["corpus", "corpus.old", "corpus.swap"],
            false => &[".corpus.swap.tmp", "corpus", "corpus.old"],
        };
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                names(&root),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                watch.take()
            ),
            (
                io::ErrorKind::InvalidData,
                text,
                left.iter().map(|name| (*name).to_owned()).collect(),
                published.then(|| Swap::Merged(merged.identity().1).text()),
                Watch {
                    strayed: vec![],
                    renames: usize::from(published)
                }
            ),
            "check {at}, sync {sync}: the refusal, the root's names, the record, and the \
             steps that found no `corpus` and the renames of a refusal whose record write \
             failed"
        );
        assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"));
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"));
        let label = format!("check {at}, sync {sync}: the next start");
        match published {
            true => drop(held_as_it_stood(&root, &label)),
            false => started_with_no_record(&root, &label),
        }
    }
}

fn started_with_no_record(root: &Path, label: &str) {
    recovered(root).expect(label);
    assert_eq!(
        (names(root), snapshot(&root.join("corpus"))),
        (vec!["corpus".to_owned()], corpus("merged")),
        "{label}: the stated limit of a root with no record, whose start keeps the merged \
         directory at `corpus` and removes the original"
    );
}

#[test]
fn a_swap_that_reads_its_merge_at_corpus_keeps_its_refusal_s_kind_where_its_record_write_fails() {
    let refusal = "corpus gives the directory the run made for its merge";
    keeps_its_refusal_s_kind_where_its_record_write_fails(2, refusal);
}

/// On `Step::Check` number `at`, the observer exchanges the directories
/// at `corpus` and `corpus.new`, as another party's renames would.
fn exchanged_at_check(root: &Path, at: usize) -> impl FnMut(Step) + 'static {
    let watched = root.to_path_buf();
    let mut checks = 0;
    move |step| {
        checks += usize::from(step == Step::Check);
        if step == Step::Check && checks == at {
            displaced(&watched, "corpus.new");
        }
    }
}

#[test]
fn a_swap_that_reads_its_merge_at_corpus_replaces_no_standing_record_and_the_next_start_holds() {
    use std::os::unix::fs::MetadataExt;
    const REFUSAL: &str = "corpus gives the directory the run made for its merge";
    let case = Case::new();
    let root = case.root.join("fuzz");
    for leg in ["original", "both", "unparsed", "unread", "late"] {
        let merged = merged_root(&root);
        let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
        let both = Swap::Full {
            merged: merged.identity().1,
            original,
        };
        let record = match leg {
            "both" => both.text(),
            "unparsed" => "merged\n".to_owned(),
            _ => Swap::Original(original).text(),
        };
        let stood = std::rc::Rc::new(std::cell::RefCell::new(None));
        if leg != "late" {
            stood.replace(Some(record_held_open(&root, &record)));
        }
        let (late, written) = (std::rc::Rc::clone(&stood), (root.clone(), record.clone()));
        let mut exchange = exchanged_at_check(&root, 2);
        let (watch, observe) = watched(&root, &["corpus.old"], move |step| {
            exchange(step);
            let exchanged = written.0.join("corpus/merged").exists();
            if exchanged && late.borrow().is_none() {
                late.replace(Some(record_held_open(&written.0, &written.1)));
            }
        });
        let script = crate::step::Script {
            nth: (leg == "unread").then_some((Step::Open, 1, Outcome::Errno(libc::EIO))),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap that reads its merged directory at `corpus` replaces a corpus");
        let standing_record = stood
            .take()
            .expect("the record stands from the swap's lookup of `corpus` at the latest");
        assert_eq!(
            (
                refused.kind(),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                names(&root),
                watch.take()
            ),
            (
                io::ErrorKind::InvalidData,
                Some(record),
                vec![
                    "corpus".to_owned(),
                    "corpus.new".to_owned(),
                    "corpus.swap".to_owned()
                ],
                Watch::default()
            ),
            "{leg}: the swap whose `corpus` and `corpus.new` changed places between its read \
             of `corpus.new` and its read of `corpus` under a standing record, the record \
             behind it, the root's names, and the steps that found a directory at \
             `corpus.old` or none at `corpus` and the renames of the swap: {refused}"
        );
        the_record_that_stood(&root, &standing_record, leg);
        held_as_it_stood(&root, &format!("{leg}: the next start"));
        assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"), "{leg}");
        let unread = match leg {
            "unparsed" => Some("corpus.swap holds no directory inode".to_owned()),
            "unread" => Some(io::Error::from_raw_os_error(libc::EIO).to_string()),
            _ => None,
        };
        let text = refused.to_string();
        let named = match &unread {
            Some(unread) => text.strip_prefix(REFUSAL).is_some_and(|rest| {
                rest.contains("the read of corpus.swap failed as well") && rest.ends_with(unread)
            }),
            None => text == REFUSAL,
        };
        assert!(
            named,
            "{leg}: the refusal alone under a record that reads, and the refusal and then \
             the read's error under one that does not: {text}"
        );
    }
}

#[test]
fn a_swap_that_finds_no_corpus_replaces_no_standing_record_and_the_next_start_holds() {
    use std::os::unix::fs::MetadataExt;
    const REFUSAL: &str = "the root holds no corpus for the swap to replace";
    let case = Case::new();
    let root = case.root.join("fuzz");
    for leg in ["original", "unparsed"] {
        let merged = merged_root(&root);
        let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
        let record = match leg {
            "unparsed" => "merged\n".to_owned(),
            _ => Swap::Original(original).text(),
        };
        let standing_record = record_held_open(&root, &record);
        let (current, aside) = (root.join("corpus"), root.join("aside"));
        let mut checks = 0;
        let (watch, observe) = watched(&root, &[], move |step| {
            checks += usize::from(step == Step::Check);
            if step == Step::Check && checks == 2 {
                std::fs::rename(&current, &aside).unwrap();
            }
        });
        let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
            .expect_err("a swap that finds no corpus replaces one");
        assert_eq!(
            watch.take().renames,
            0,
            "{leg}: the renames of a swap that found no corpus under a standing record"
        );
        the_record_that_stood(&root, &standing_record, leg);
        std::fs::rename(root.join("corpus.new"), root.join("corpus")).unwrap();
        std::fs::rename(root.join("aside"), root.join("corpus.new")).unwrap();
        assert_eq!(
            (
                refused.kind(),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                names(&root)
            ),
            (
                io::ErrorKind::NotFound,
                Some(record),
                vec![
                    "corpus".to_owned(),
                    "corpus.new".to_owned(),
                    "corpus.swap".to_owned()
                ]
            ),
            "{leg}: the swap whose original left `corpus` between its read of `corpus.new` \
             and its read of `corpus` under a standing record, the record behind it, and \
             the root's names once the merged directory stands at `corpus` and the original \
             at `corpus.new`: {refused}"
        );
        held_as_it_stood(&root, &format!("{leg}: the next start"));
        assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"), "{leg}");
        let text = refused.to_string();
        let named = match leg {
            "unparsed" => text.strip_prefix(REFUSAL).is_some_and(|rest| {
                rest.contains("the read of corpus.swap failed as well")
                    && rest.ends_with("corpus.swap holds no directory inode")
            }),
            _ => text == REFUSAL,
        };
        assert!(
            named,
            "{leg}: the refusal alone under a record that reads, and the refusal and then \
             the read's error under one that does not parse: {text}"
        );
    }
}

/// When `path` names a symlink, `identity` returns the symlink's device
/// and inode.
fn identity(path: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let status = std::fs::symlink_metadata(path).unwrap();
    (status.dev(), status.ino())
}

/// The open descriptor keeps the inode of `file` from reuse.
fn identity_of(file: &std::fs::File) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let status = file.metadata().unwrap();
    (status.dev(), status.ino())
}

fn record_held_open(root: &Path, record: &str) -> std::fs::File {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(root.join("corpus.swap"))
        .unwrap();
    file.write_all(record.as_bytes()).unwrap();
    file
}

fn the_record_that_stood(root: &Path, stood: &std::fs::File, label: &str) {
    assert_eq!(
        identity(&root.join("corpus.swap")),
        identity_of(stood),
        "{label}: the file at `corpus.swap` behind the swap is the record that stood"
    );
}

fn cleared(path: &Path, link: bool, put: &str, label: &str) {
    let found = std::fs::symlink_metadata(path).unwrap().file_type();
    assert!(
        found.is_symlink() || found.is_file(),
        "{label}: the entry at {path:?} is a file or a symlink: {found:?}"
    );
    let held = match found.is_symlink() {
        true => std::fs::read_link(path).unwrap().into_os_string(),
        false => std::fs::read_to_string(path).unwrap().into(),
    };
    assert_eq!(
        (found.is_symlink(), held),
        (link, std::ffi::OsString::from(put)),
        "{label}: the entry at {path:?} behind the swap, as the fixture put it"
    );
    std::fs::remove_file(path).unwrap();
}

#[derive(Debug, Clone, Copy)]
enum Stray {
    File,
    Symlink,
    Unread,
}

impl Stray {
    fn put(self, new: &Path, target: &str) {
        match self {
            Self::File => std::fs::write(new, "theirs").unwrap(),
            Self::Symlink => std::os::unix::fs::symlink(target, new).unwrap(),
            Self::Unread => {}
        }
    }

    fn script(self) -> Option<(Step, usize, Outcome)> {
        match self {
            Self::File | Self::Symlink => None,
            Self::Unread => Some((Step::Check, 0, Outcome::Errno(libc::EIO))),
        }
    }

    fn lookup(self) -> io::Error {
        match self {
            Self::File | Self::Symlink => {
                io::Error::new(io::ErrorKind::InvalidData, "corpus.new is no directory")
            }
            Self::Unread => io::Error::from_raw_os_error(libc::EIO),
        }
    }
}

/// The root's snapshot and the inode of each entry directly under
/// `root`. A changed inode of such an entry reveals its replacement even
/// when its name and bytes match.
fn standing(root: &Path) -> (crate::store::fixture::Snapshot, Vec<(String, u64)>) {
    use std::os::unix::fs::MetadataExt;
    let inodes = names(root)
        .into_iter()
        .map(|name| {
            let inode = std::fs::symlink_metadata(root.join(&name)).unwrap().ino();
            (name, inode)
        })
        .collect();
    (snapshot(root), inodes)
}

/// Both `merged <inode>` and an earlier build's record name the merged
/// directory alone, so a start that finds it at `corpus` beside a
/// directory at `corpus.new` returns `InvalidData` and leaves the root
/// and the record as they stood.
#[test]
fn a_start_under_a_record_of_the_merged_directory_removes_no_directory_at_the_merge_s_name() {
    const BESIDE: &str = "corpus.swap stands and corpus.new holds a directory beside the \
                          recorded merged directory: every corpus directory is kept";
    const OTHER: &str = "corpus.swap stands and the corpus directories are other directories \
                         than the recorded ones: every corpus directory is kept";
    type Form = (&'static str, fn(u64, u64) -> String, bool);
    let forms: [Form; 3] = [
        ("merged", |_, inode| Swap::Merged(inode).text(), false),
        ("inode", |_, inode| format!("{inode}\n"), true),
        (
            "device and inode",
            |device, inode| format!("{device} {inode}\n"),
            true,
        ),
    ];
    let layouts = [
        ("theirs at corpus.new", Some("theirs"), false, false),
        ("an empty directory at corpus.new", None, false, false),
        (
            "old at corpus.new, a staged record beside",
            Some("old"),
            false,
            true,
        ),
        (
            "old at corpus.old, theirs at corpus.new",
            Some("theirs"),
            true,
            false,
        ),
    ];
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (form, text, admits_backup) in forms {
        for (layout, spare, backup, staged) in layouts {
            std::fs::remove_dir_all(&root).ok();
            filled(&root, "corpus", "merged");
            match spare {
                Some(spare) => drop(filled(&root, "corpus.new", spare)),
                None => std::fs::create_dir(root.join("corpus.new")).unwrap(),
            }
            if backup {
                filled(&root, "corpus.old", "old");
            }
            let (device, inode) = identity(&root.join("corpus"));
            let record = text(device, inode);
            if staged {
                std::fs::write(root.join(".corpus.swap.tmp"), &record).unwrap();
            }
            std::fs::write(root.join("corpus.swap"), &record).unwrap();
            let reason = match backup && !admits_backup {
                true => OTHER,
                false => BESIDE,
            };
            let leg = format!("{form}, {layout}");
            let held = held_as_it_stood(&root, &leg);
            assert_eq!(
                held.to_string(),
                reason,
                "{leg}: the start under the record of the merged directory at `corpus` beside \
                 a directory at `corpus.new`"
            );
        }
    }
}

/// If concurrent renames at the swap's first lookup leave another
/// directory or none at `corpus.new` and the merged directory at
/// `corpus`, the swap refuses `corpus.new`, writes `merged <inode>` when
/// `corpus.swap` is absent, and preserves a standing record, a malformed
/// one included, as the same file. The next start returns `InvalidData`
/// and leaves the root unchanged.
#[test]
fn a_swap_that_reads_its_merge_at_corpus_behind_its_first_lookup_leaves_a_record_that_holds_the_next_start()
 {
    use std::os::unix::fs::MetadataExt;
    type Moves = (
        &'static str,
        fn(&Path) -> Box<dyn FnMut(Step)>,
        &'static [&'static str],
        &'static str,
    );
    type Standing<'a> = (
        &'static str,
        fn(u64, u64) -> Option<String>,
        Option<&'a str>,
        Option<(Step, usize, Outcome)>,
    );
    let exchange: Moves = (
        "exchange",
        |root| Box::new(exchanged_at_check(root, 1)),
        &["corpus.old"],
        "corpus.new",
    );
    let backup: Moves = (
        "backup",
        |root| Box::new(backed_up_at_check(root, 1)),
        &[],
        "corpus.old",
    );
    let eio = io::Error::from_raw_os_error(libc::EIO).to_string();
    let none: Standing = ("no record", |_, _| None, None, None);
    let original: Standing = (
        "original",
        |_, original| Some(Swap::Original(original).text()),
        None,
        None,
    );
    let both: Standing = (
        "both",
        |merged, original| Some(Swap::Full { merged, original }.text()),
        None,
        None,
    );
    let unparsed: Standing = (
        "unparsed",
        |_, _| Some("merged\n".to_owned()),
        Some("corpus.swap holds no directory inode"),
        None,
    );
    let unread: Standing = (
        "unread",
        |_, original| Some(Swap::Original(original).text()),
        Some(&eio),
        Some((Step::Open, 1, Outcome::Errno(libc::EIO))),
    );
    let case = Case::new();
    let root = case.root.join("fuzz");
    for ((moves, observer, vacant, kept_at), (form, standing_text, unread, fault)) in [
        (exchange, none),
        (backup, none),
        (exchange, original),
        (backup, original),
        (exchange, both),
        (exchange, unparsed),
        (backup, unparsed),
        (exchange, unread),
    ] {
        let merged = merged_root(&root);
        let original = std::fs::metadata(root.join("corpus")).unwrap().ino();
        let standing_record = standing_text(merged.identity().1, original).map(|text| {
            let file = record_held_open(&root, &text);
            (text, file)
        });
        let (watch, observe) = watched(&root, vacant, observer(&root));
        let script = crate::step::Script {
            nth: fault,
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap whose merge's name gives another directory replaces a corpus");
        let leg = format!("{moves}, {form}");
        let refusal = foreign("corpus.new").to_string();
        let text = match unread {
            Some(unread) => format!("{refusal}; the read of corpus.swap failed as well: {unread}"),
            None => refusal,
        };
        let record = match &standing_record {
            Some((text, _)) => text.clone(),
            None => Swap::Merged(merged.identity().1).text(),
        };
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                watch.take()
            ),
            (
                io::ErrorKind::InvalidData,
                text,
                Some(record),
                Watch {
                    strayed: vec![],
                    renames: usize::from(standing_record.is_none())
                }
            ),
            "{leg}: the swap, the record behind it, and the steps that found none at \
             `corpus` or a directory at a watched name and the renames of the swap"
        );
        if let Some((_, file)) = &standing_record {
            the_record_that_stood(&root, file, &leg);
        }
        assert_eq!(
            names(&root),
            ["corpus", kept_at, "corpus.swap"],
            "{leg}: the root's names behind the swap"
        );
        held_as_it_stood(&root, &format!("{leg}: the next start"));
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{leg}");
        assert_eq!(snapshot(&root.join(kept_at)), corpus("old"), "{leg}");
    }
}

/// Another party moves `corpus` to `corpus.old` and `corpus.new` to
/// `corpus` at the swap's first lookup, and that lookup finds a file or
/// a symlink at `corpus.new`, or fails. The swap must return the
/// lookup's error and write `merged <inode>`, and when `corpus.new` is
/// vacant the next start must hold with the original at `corpus.old`.
#[test]
fn a_swap_whose_first_lookup_finds_no_directory_or_fails_records_the_merge_it_reads_at_corpus() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for leg in [Stray::File, Stray::Symlink, Stray::Unread] {
        let merged = merged_root(&root);
        let new = root.join("corpus.new");
        let (mut backup, mut placed) = (backed_up_at_check(&root, 1), false);
        let (watch, observe) = watched(&root, &[], move |step| {
            backup(step);
            if step == Step::Check && !placed {
                placed = true;
                leg.put(&new, "corpus");
            }
        });
        let script = crate::step::Script {
            nth: leg.script(),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap whose first lookup finds no merge replaces a corpus");
        let lookup = leg.lookup();
        let left: &[&str] = match leg {
            Stray::Unread => &["corpus", "corpus.old", "corpus.swap"],
            Stray::File | Stray::Symlink => &["corpus", "corpus.new", "corpus.old", "corpus.swap"],
        };
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                names(&root),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                watch.take()
            ),
            (
                lookup.kind(),
                lookup.to_string(),
                left.iter().map(|name| (*name).to_owned()).collect(),
                Some(Swap::Merged(merged.identity().1).text()),
                Watch {
                    strayed: vec![],
                    renames: 1
                }
            ),
            "{leg:?}: the refusal, the root's names and the record behind the swap, and the \
             steps that found no `corpus` and the renames of the swap"
        );
        let (stray, label) = (root.join("corpus.new"), format!("{leg:?}"));
        match leg {
            Stray::File => cleared(&stray, false, "theirs", &label),
            Stray::Symlink => cleared(&stray, true, "corpus", &label),
            Stray::Unread => {}
        }
        held_as_it_stood(&root, &format!("{leg:?}: the next start"));
        assert_eq!(snapshot(&root.join("corpus.old")), corpus("old"), "{leg:?}");
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{leg:?}");
    }
}

/// When the swap refuses `corpus.new`, it returns `InvalidData` and
/// reports the error from a failed `merged <inode>` write. A failed
/// staged-file sync leaves `.corpus.swap.tmp`; a failed root sync after
/// the publication leaves `corpus.swap`, under which the next start
/// returns `InvalidData` and leaves the root unchanged.
#[test]
fn a_swap_whose_refusal_of_the_merge_s_name_fails_to_write_its_record_keeps_its_kind() {
    keeps_its_refusal_s_kind_where_its_record_write_fails(1, &foreign("corpus.new").to_string());
}

/// When the swap refuses `corpus.new`, it returns `InvalidData` and
/// reports the error from a failed read of `corpus` or `corpus.swap`, and
/// the root holds `corpus` and `corpus.new` alone.
#[test]
fn a_swap_whose_refusal_of_the_merge_s_name_fails_a_read_keeps_its_kind_and_writes_no_record() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (unread, step) in [("corpus", Step::Check), ("corpus.swap", Step::Open)] {
        let merged = merged_root(&root);
        let (watch, observe) = watched(&root, &UNRECORDED, exchanged_at_check(&root, 1));
        let script = crate::step::Script {
            nth: Some((step, 1, Outcome::Errno(libc::EIO))),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap whose merge's name gives another directory replaces a corpus");
        let failed = io::Error::from_raw_os_error(libc::EIO);
        let text = format!(
            "{}; the read of {unread} failed as well: {failed}",
            foreign("corpus.new")
        );
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                names(&root),
                watch.take()
            ),
            (
                io::ErrorKind::InvalidData,
                text,
                vec!["corpus".to_owned(), "corpus.new".to_owned()],
                Watch::default()
            ),
            "{unread}: the refusal whose read failed, the root's names behind it, and the \
             steps that found a directory at `corpus.old`, a record, a staged record or \
             none at `corpus` and the renames of the swap"
        );
        assert_eq!(snapshot(&root.join("corpus")), corpus("merged"), "{unread}");
        assert_eq!(
            snapshot(&root.join("corpus.new")),
            corpus("old"),
            "{unread}"
        );
        started_with_no_record(&root, &format!("{unread}: the next start"));
    }
}

/// When the swap finds both `corpus.new` and `corpus` vacant at its first
/// check, it returns the `InvalidData` error for `corpus.new` and
/// preserves the names the root had.
#[test]
fn a_swap_whose_refusal_of_the_merge_s_name_finds_no_corpus_writes_no_record() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    std::fs::rename(root.join("corpus.new"), root.join("aside")).unwrap();
    std::fs::rename(root.join("corpus"), root.join("held")).unwrap();
    let (watch, observe) = watched(&root, &[], |_| {});
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap whose merge's name is vacant replaces a corpus");
    assert_eq!(
        (
            refused.kind(),
            refused.to_string(),
            names(&root),
            watch.take().renames
        ),
        (
            io::ErrorKind::InvalidData,
            foreign("corpus.new").to_string(),
            vec!["aside".to_owned(), "held".to_owned()],
            0
        ),
        "the swap whose `corpus.new` and `corpus` were vacant at its first lookup, the \
         root's names behind it, and the renames of the swap"
    );
    assert_eq!(snapshot(&root.join("aside")), corpus("merged"));
    assert_eq!(snapshot(&root.join("held")), corpus("old"));
    recovered(&root).expect("the next start makes an empty corpus");
    assert_eq!(
        (
            names(&root),
            snapshot(&root.join("corpus")),
            snapshot(&root.join("aside")),
            snapshot(&root.join("held"))
        ),
        (
            vec!["aside".to_owned(), "corpus".to_owned(), "held".to_owned()],
            crate::store::fixture::Snapshot::new(),
            corpus("merged"),
            corpus("old")
        ),
        "the next start on a root with no record and no corpus name taken, a limit: it \
         makes an empty `corpus` beside the other two directories"
    );
}

#[test]
fn a_swap_whose_merge_moved_to_the_backup_s_name_writes_no_record_and_the_next_start_removes_the_original()
 {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = merged_root(&root);
    let (current, new) = (root.join("corpus"), root.join("corpus.new"));
    let (old, mut moved) = (root.join("corpus.old"), false);
    let records = [root.join("corpus.swap"), root.join(".corpus.swap.tmp")];
    let recorded = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&recorded);
    let (watch, observe) = watched(&root, &[], move |step| {
        for name in &records {
            match std::fs::symlink_metadata(name) {
                Err(vacant) if vacant.kind() == io::ErrorKind::NotFound => {}
                entry => {
                    entry.unwrap();
                    seen.borrow_mut().push(step);
                }
            }
        }
        if step == Step::Check && !moved {
            moved = true;
            std::fs::rename(&new, &old).unwrap();
            std::fs::rename(&current, &new).unwrap();
        }
    });
    let refused = crate::store::fixture::observed(observe, || swapped(&root, &merged))
        .expect_err("a swap whose merge's name gives another directory replaces a corpus");
    assert_eq!(
        (
            refused.kind(),
            refused.to_string(),
            names(&root),
            watch.take(),
            recorded.take()
        ),
        (
            io::ErrorKind::InvalidData,
            foreign("corpus.new").to_string(),
            vec!["corpus.new".to_owned(), "corpus.old".to_owned()],
            Watch {
                strayed: vec![Step::Check],
                renames: 0
            },
            Vec::<Step>::new()
        ),
        "the swap whose merge moved to `corpus.old` and whose original moved to `corpus.new` \
         at its first lookup: the refusal, the root's names, the one step that found no \
         `corpus`, its lookup of that name, the renames of the swap, and the steps at which \
         `corpus.swap` or `.corpus.swap.tmp` held an entry"
    );
    assert_eq!(identity(&root.join("corpus.old")), merged.identity());
    assert_eq!(snapshot(&root.join("corpus.old")), corpus("merged"));
    assert_eq!(snapshot(&root.join("corpus.new")), corpus("old"));
    recovered(&root).expect("the next start has no record and goes on");
    assert_eq!(
        (
            names(&root),
            identity(&root.join("corpus")),
            snapshot(&root.join("corpus"))
        ),
        (
            vec!["corpus".to_owned()],
            merged.identity(),
            corpus("merged")
        ),
        "the stated limit of a root with no record, whose start restores the merged \
         directory from `corpus.old` and removes the original at `corpus.new`"
    );
}

/// If the lookup of `corpus.new` fails under `merged <inode>`, recovery
/// returns the lookup's error and leaves the root unchanged.
#[test]
fn a_start_under_a_record_of_the_merged_directory_keeps_the_root_where_its_lookup_of_the_merge_s_name_fails()
 {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let merged = filled(&root, "corpus", "merged");
    filled(&root, "corpus.new", "theirs");
    std::fs::write(root.join("corpus.swap"), Swap::Merged(merged).text()).unwrap();
    let before = standing(&root);
    let (held, reached) = scripted([], || recovered(&root));
    let lookups: Vec<usize> = (0..reached.len())
        .filter(|at| reached[*at] == Step::Check)
        .collect();
    assert_eq!(
        (
            held.map(|held| held.map_err(|held| held.kind())),
            lookups.len()
        ),
        (Some(Err(io::ErrorKind::InvalidData)), 3),
        "premise: with every lookup answered the start holds behind its lookups of \
         `corpus`, `corpus.old` and `corpus.new`: {reached:?}"
    );
    let unread = [(lookups[2], Outcome::Errno(libc::EIO))];
    let (failed, _) = scripted(unread, || recovered(&root));
    let failed = failed
        .expect("the start returns")
        .expect_err("a start whose lookup of `corpus.new` fails settles the record");
    assert_eq!(
        (failed.raw_os_error(), standing(&root)),
        (Some(libc::EIO), before),
        "the start whose lookup of `corpus.new` failed, and the root behind it"
    );
}

/// If `corpus` names the original directory and `corpus.new` is vacant or
/// names a different directory, the swap returns `foreign("corpus.new")`.
/// If `corpus.new` names a file or a symlink, or its lookup fails, the
/// swap returns the lookup's error. In each case the swap renames nothing
/// and leaves the root unchanged.
#[test]
fn a_swap_whose_refusal_of_the_merge_s_name_reads_the_original_at_corpus_changes_no_root() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    let legs = [
        ("theirs", true, None),
        ("vacant", false, None),
        ("file", false, Some(Stray::File)),
        ("symlink", false, Some(Stray::Symlink)),
        ("unread", false, Some(Stray::Unread)),
    ];
    for (leg, theirs, stray) in legs {
        let merged = merged_root(&root);
        let new = root.join("corpus.new");
        if !matches!(stray, Some(Stray::Unread)) {
            std::fs::rename(&new, root.join("aside")).unwrap();
        }
        if theirs {
            filled(&root, "corpus.new", "theirs");
        }
        if let Some(stray) = stray {
            stray.put(&new, "aside");
        }
        let before = standing(&root);
        let (watch, observe) = watched(&root, &UNRECORDED, |_| {});
        let script = crate::step::Script {
            nth: stray.and_then(Stray::script),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let refused = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap whose first lookup finds no merge replaces a corpus");
        let lookup = stray.map_or_else(|| foreign("corpus.new"), Stray::lookup);
        assert_eq!(
            (
                refused.kind(),
                refused.to_string(),
                standing(&root),
                watch.take()
            ),
            (lookup.kind(), lookup.to_string(), before, Watch::default()),
            "{leg}: the refusal, the root behind the swap, and the steps that found a \
             directory at `corpus.old`, a record, a staged record or none at `corpus` and \
             the renames of the swap"
        );
        assert_eq!(snapshot(&root.join("corpus")), corpus("old"), "{leg}");
    }
}

#[test]
fn a_swap_that_finds_no_corpus_returns_the_error_of_its_failed_record_write() {
    let case = Case::new();
    let root = case.root.join("fuzz");
    for (sync, published, moved_to) in [
        (0, false, "aside"),
        (1, true, "aside"),
        (0, false, "corpus.old"),
    ] {
        let merged = merged_root(&root);
        std::fs::rename(root.join("corpus"), root.join(moved_to)).unwrap();
        let (watch, observe) = watched(&root, &[], |_| {});
        let script = crate::step::Script {
            nth: Some((Step::Sync, sync, Outcome::Errno(libc::ENOSPC))),
            observe: Some(Box::new(observe)),
            ..Default::default()
        };
        let failed = swapped_under(script, &root, &merged)
            .expect("the swap returns")
            .expect_err("a swap that finds no corpus replaces one");
        let unwritten = io::Error::from_raw_os_error(libc::ENOSPC);
        let mut left = vec![moved_to.to_owned(), "corpus.new".to_owned()];
        left.push(
            if published {
                "corpus.swap"
            } else {
                ".corpus.swap.tmp"
            }
            .to_owned(),
        );
        left.sort();
        assert_eq!(
            (
                failed.kind(),
                failed.to_string(),
                names(&root),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                watch.take().renames
            ),
            (
                unwritten.kind(),
                unwritten.to_string(),
                left,
                published.then(|| Swap::Merged(merged.identity().1).text()),
                usize::from(published)
            ),
            "sync {sync}, the original at {moved_to}: the write's error, the root's names, the \
             record and the renames of a swap that found no corpus and whose record write \
             failed"
        );
        assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));
        assert_eq!(snapshot(&root.join(moved_to)), corpus("old"));
        let label = format!("sync {sync}, the original at {moved_to}: the next start");
        if published {
            held_as_it_stood(&root, &label);
            continue;
        }
        if moved_to == "corpus.old" {
            recovered(&root).expect(&label);
            assert_eq!(
                (names(&root), snapshot(&root.join("corpus"))),
                (vec!["corpus".to_owned()], corpus("old")),
                "{label}: the stated limit of a root with no record, whose start restores the \
                 original from `corpus.old` and removes the merged directory at `corpus.new`"
            );
            continue;
        }
        let held = recovered(&root).expect_err(&label);
        assert_eq!(
            (
                held.kind(),
                held.to_string(),
                names(&root),
                std::fs::read_to_string(root.join("corpus.swap")).ok(),
                identity(&root.join("corpus.new"))
            ),
            (
                io::ErrorKind::InvalidData,
                "the root holds corpus.new and no corpus: corpus.new is kept".to_owned(),
                vec![
                    "aside".to_owned(),
                    "corpus.new".to_owned(),
                    "corpus.swap".to_owned()
                ],
                Some(Swap::Original(merged.identity().1).text()),
                merged.identity()
            ),
            "{label}, behind a record write that failed ahead of its publication: the hold, \
             the root's names, the `original` record of the directory at `corpus.new`, and \
             that directory"
        );
        assert_eq!(snapshot(&root.join("corpus.new")), corpus("merged"));
        assert_eq!(snapshot(&root.join("aside")), corpus("old"));
        held_as_it_stood(&root, &format!("sync {sync}: a second start"));
    }
}
