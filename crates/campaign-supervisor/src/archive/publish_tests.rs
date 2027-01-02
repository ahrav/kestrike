//! Publication and verification of archives of a small dynamically linked
//! host executable, on the checkout's filesystem: what a published record
//! names, every verification's reads, refusals before a use, changes
//! during and after a use, and kills at every step of a publication.

use std::fs::{self, File, FileTimes};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::verify::resolves_into;
use super::{Archive, Built, Error, Invalid, Unfinished, publish};
use crate::exit::Exit;
use crate::record::{Build, Digest, Native, Provenance, Text};
use crate::step::{Outcome, Step};
use crate::store::fixture::{Case, descriptors_of, name, observed, processes, scripted, stamped};
use crate::store::{COPY_CHUNK, Name, Refusal, Store, Unreadable, View, open_host};

/// The executable every test archives: dynamically linked against the C
/// library alone.
const EXECUTABLE: &str = "/usr/bin/true";

fn text(value: &str) -> Text {
    Text::new(value).expect("the text is ASCII")
}

pub(crate) fn built() -> Built {
    built_from(Path::new(EXECUTABLE))
}

/// The fixture build of the executable at `path`, with its identity now.
pub(crate) fn built_from(path: &Path) -> Built {
    let digest = Digest::of(b"fixture");
    Built {
        executable: path.to_owned(),
        identity: open_host(path).expect("the executable opens").identity(),
        lock: b"version = 4\n".to_vec(),
        provenance: Provenance {
            cargo: text("cargo 1.0.0 (fake)"),
            command: text("test --locked"),
            dirty: true,
            environment: std::collections::BTreeMap::new(),
            native: Native {
                install_record: text("native"),
                install_record_sha256: digest,
                link_plan_sha256: digest,
                package: text("spdk-sys"),
            },
            revision: text(&"f".repeat(40)),
            target: text("x86_64-unknown-linux-gnu"),
            toolchain: text("rustc 1.0.0 (fake)"),
            untracked: 2,
        },
    }
}

/// A published archive at `case.root/archive`.
pub(super) fn published(case: &Case) -> PathBuf {
    let output = case.root.join("archive");
    publish(&output, &built()).expect("the archive publishes");
    output
}

fn sha256(path: &Path) -> Digest {
    Digest::of(&fs::read(path).expect("the file reads"))
}

/// `traced` returns `op`'s result and each step it takes through the
/// step seam, in order.
pub(super) fn traced<T>(op: impl FnOnce() -> T) -> (T, Vec<Step>) {
    let (value, reached) = scripted([], op);
    (value.expect("nothing is scripted"), reached)
}

pub(super) fn reads(steps: &[Step]) -> usize {
    steps.iter().filter(|&&step| step == Step::Read).count()
}

/// A verification that takes the steps of `first`, in order, runs the
/// full check; `what` names the verification `later` traces.
pub(super) fn assert_full(first: &[Step], later: &[Step], what: &str) {
    assert!(
        later == first,
        "{what} takes {} steps with {} reads, the first {} with {}",
        later.len(),
        reads(later),
        first.len(),
        reads(first)
    );
}

/// Makes `path` writable by its owner, as a tamperer would.
fn writable(path: &Path) {
    let mode = fs::metadata(path).expect("it exists").permissions().mode();
    fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200)).expect("it is chmodded");
}

/// Flips the last byte of `path` in place and restores its modification
/// time and its mode. The rewrite keeps the file's device, inode and
/// size, so its status-change time tells the new version apart.
pub(super) fn flip_keeping_mtime(path: &Path) {
    let status = fs::metadata(path).expect("it exists");
    let modified = status.modified().expect("it has an mtime");
    writable(path);
    let mut bytes = fs::read(path).expect("it reads");
    *bytes.last_mut().expect("it holds bytes") ^= 1;
    fs::write(path, &bytes).expect("it is rewritten");
    let file = File::options().write(true).open(path).expect("it opens");
    file.set_times(FileTimes::new().set_modified(modified))
        .expect("the mtime is restored");
    file.set_permissions(status.permissions())
        .expect("the mode is restored");
}

/// Replaces the archive's build record with `change` applied to it,
/// through the store, so the new record verifies under its own checksum.
fn reseal(output: &Path, change: impl FnOnce(&mut Build)) {
    let mut record = Archive::load(output).expect("it loads").record().clone();
    change(&mut record);
    fs::remove_file(output.join("build")).expect("the record is removed");
    let store = Store::open(output).expect("the archive opens as a store");
    store
        .create_record(store.root(), &name("build"), &record)
        .expect("the record is written");
}

/// Appends one byte to `entry` of the archive at `output`.
fn append(output: &Path, entry: &str) {
    let path = output.join(entry);
    writable(&path);
    let mut bytes = fs::read(&path).expect("it reads");
    bytes.push(0);
    fs::write(&path, bytes).expect("it is rewritten");
}

fn verified(output: &Path) -> Result<(), Invalid> {
    Archive::load(output)?.verify().map(drop)
}

/// A published archive holds the executable, the lockfile's exact bytes
/// and the libraries the interpreter resolves, read-only, beside a record
/// naming each digest, the interpreter, the machine and the provenance,
/// dirty state included; its `build` pin is the record's SHA-256, a view
/// lists the archive's entries without the store's own, and the approved
/// command runs the archived executable on the archived libraries, after
/// which the next verification reads every file again.
#[test]
fn a_published_record_names_every_file_and_the_archive_verifies() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let mut archive = Archive::load(&output).expect("it loads");
    let record = archive.record().clone();
    assert_eq!(record.executable, sha256(Path::new(EXECUTABLE)));
    assert_eq!(
        fs::read(output.join("Cargo.lock")).expect("it reads"),
        b"version = 4\n"
    );
    assert_eq!(record.lock, Digest::of(b"version = 4\n"));
    let libc = record
        .libraries
        .get(&text("libc.so.6"))
        .expect("the C library is archived");
    assert_eq!(*libc, sha256(&output.join("lib/libc.so.6")));
    let loader = record.loader.clone().expect("the executable is dynamic");
    assert_eq!(loader.sha256, sha256(Path::new(loader.path.as_str())));
    assert_eq!(record.provenance, built().provenance);
    assert!(record.provenance.dirty);
    let mut names: Vec<String> = fs::read_dir(&output)
        .expect("it lists")
        .map(|entry| {
            entry
                .expect("it reads")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [".staging", ".state", "Cargo.lock", "build", "lib", "worker"]
    );
    let view = View::open(&output).expect("it opens");
    let listed = view.list(view.root(), 8).expect("it lists");
    let listed: Vec<&str> = listed.iter().map(Name::as_str).collect();
    assert_eq!(listed, ["Cargo.lock", "build", "lib", "worker"]);
    for (entry, mode) in [
        ("worker", 0o500),
        ("Cargo.lock", 0o400),
        ("lib/libc.so.6", 0o400),
    ] {
        let bits = fs::metadata(output.join(entry))
            .expect("it exists")
            .permissions()
            .mode();
        assert_eq!(bits & 0o777, mode, "{entry}");
    }
    let pins = archive.pins();
    assert_eq!(
        pins.build.as_str(),
        sha256(&output.join("build")).to_string()
    );
    assert_eq!(pins.build.as_str(), archive.id().to_string());
    assert_eq!(pins.executable.as_str(), record.executable.to_string());
    assert_eq!(
        pins.platform.as_str(),
        format!("{}-linux", std::env::consts::ARCH)
    );
    assert_eq!(pins.toolchain.as_str(), "rustc 1.0.0 (fake)");
    let (first, full) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    let approved = archive.verify().expect("it verifies");
    let canonical = output.canonicalize().expect("it resolves");
    let mut command = approved.command();
    assert_eq!(approved.executable(), canonical.join("worker"));
    assert_ne!(command.get_program(), canonical.join("worker"));
    assert!(Path::new(command.get_program()).starts_with("/proc/self/fd"));
    let pinned = fs::canonicalize(command.get_program()).expect("the program resolves");
    assert_eq!(pinned, canonical.join("worker"), "the pinned executable");
    let envs: Vec<_> = command.get_envs().collect();
    let library_path = canonical.join("lib");
    assert!(envs.contains(&("LD_LIBRARY_PATH".as_ref(), Some(library_path.as_os_str()))));
    let ran = command.status().expect("the archived executable runs");
    assert!(ran.success(), "{ran}");
    approved.finish().expect("it verifies after the use");
    let (again, after) = traced(|| archive.verify().map(drop));
    again.expect("it verifies again");
    assert_full(&full, &after, "the verification after a finish");
}

/// A second verification in one process takes the steps of the first,
/// file reads included.
/// A same-size rewrite of the record, the executable, the lockfile or a
/// library with its modification time restored fails the file's digest,
/// and a new file in the library directory fails the library listing.
#[test]
fn a_second_verification_reads_as_the_first_and_a_restored_mtime_is_refused() {
    let _processes = processes();
    for entry in [
        "build",
        "worker",
        "Cargo.lock",
        "lib/libc.so.6",
        "lib/libextra.so.1",
    ] {
        let case = Case::new();
        let output = published(&case);
        let mut archive = Archive::load(&output).expect("it loads");
        let (first, full) = traced(|| archive.verify().map(drop));
        first.expect("the first verification passes");
        assert!(reads(&full) > 0, "the first verification reads the files");
        let (second, again) = traced(|| archive.verify().map(drop));
        second.expect("the second verification passes");
        assert_full(&full, &again, "the second verification");
        let path = output.join(entry);
        if path.exists() {
            flip_keeping_mtime(&path);
        } else {
            fs::write(&path, b"x").expect("it is written");
        }
        let refused = archive.verify().map(drop);
        let expected = match entry {
            "lib/libextra.so.1" => matches!(refused, Err(Invalid::Libraries)),
            _ => {
                let name = Path::new(entry).file_name().expect("it has a name");
                matches!(&refused, Err(Invalid::Digest(digested)) if **digested == *name)
            }
        };
        assert!(expected, "{entry}: {refused:?}");
    }
}

/// Each alteration refuses the archive before a use: changed executable,
/// library or lockfile bytes, an extra, missing or symlinked library, a
/// missing or edited record, a record of another machine, interpreter or
/// interpreter digest, a record whose library the interpreter then
/// resolves outside the archive, a dynamic executable whose record names
/// no interpreter, an executable without its execute permission, and a
/// directory other users may read.
#[test]
fn every_altered_archive_is_refused_before_a_use() {
    let _processes = processes();
    type Change = fn(&Path);
    let cases: [(&str, Change); 15] = [
        ("executable", |output| append(output, "worker")),
        ("library", |output| append(output, "lib/libc.so.6")),
        ("lockfile", |output| append(output, "Cargo.lock")),
        ("extra library", |output| {
            fs::write(output.join("lib/libextra.so.1"), b"x").expect("it is written");
        }),
        ("missing library", |output| {
            fs::remove_file(output.join("lib/libc.so.6")).expect("it is removed");
        }),
        ("symlinked library", |output| {
            fs::remove_file(output.join("lib/libc.so.6")).expect("it is removed");
            symlink("/lib64/libc.so.6", output.join("lib/libc.so.6")).expect("it is linked");
        }),
        ("missing record", |output| {
            fs::remove_file(output.join("build")).expect("it is removed");
        }),
        ("edited record", |output| append(output, "build")),
        ("foreign machine", |output| {
            reseal(output, |record| record.machine = text("riscv64"))
        }),
        ("other interpreter", |output| {
            reseal(output, |record| {
                record.loader.as_mut().expect("dynamic").path = text(EXECUTABLE)
            });
        }),
        ("interpreter digest", |output| {
            reseal(output, |record| {
                record.loader.as_mut().expect("dynamic").sha256 = Digest::of(b"")
            });
        }),
        ("library resolved outside", |output| {
            reseal(output, |record| {
                record.libraries.clear();
            });
            fs::remove_file(output.join("lib/libc.so.6")).expect("it is removed");
        }),
        ("no interpreter", |output| {
            reseal(output, |record| record.loader = None);
        }),
        ("not executable", |output| {
            let worker = output.join("worker");
            fs::set_permissions(worker, fs::Permissions::from_mode(0o400)).expect("it is chmodded");
        }),
        ("shared directory", |output| {
            fs::set_permissions(output, fs::Permissions::from_mode(0o750)).expect("it is chmodded");
        }),
    ];
    for (label, change) in cases {
        let case = Case::new();
        let output = published(&case);
        change(&output);
        let refused = verified(&output).expect_err(label);
        let expected = match label {
            "executable" => matches!(&refused, Invalid::Digest(entry) if entry == "worker"),
            "library" => matches!(&refused, Invalid::Digest(entry) if entry == "libc.so.6"),
            "lockfile" => matches!(&refused, Invalid::Digest(entry) if entry == "Cargo.lock"),
            "extra library" => matches!(refused, Invalid::Libraries),
            "missing library" => {
                matches!(&refused, Invalid::Missing(entry) if entry == "libc.so.6")
            }
            "symlinked library" => {
                matches!(&refused, Invalid::Unreadable(entry, Unreadable::Symlink) if entry == "libc.so.6")
            }
            "missing record" => matches!(&refused, Invalid::Missing(entry) if entry == "build"),
            "edited record" => matches!(refused, Invalid::Record(_)),
            "foreign machine" => {
                matches!(&refused, Invalid::Machine(machine) if machine == "riscv64")
            }
            "other interpreter" | "no interpreter" => {
                matches!(&refused, Invalid::Elf(why) if why.contains("requests the interpreter"))
            }
            "not executable" => {
                matches!(&refused, Invalid::Elf(why) if why.contains("execute permission"))
            }
            "shared directory" => matches!(refused, Invalid::Refused(Refusal::Mode(0o750))),
            "interpreter digest" => matches!(refused, Invalid::Digest(_)),
            _ => matches!(refused, Invalid::Resolution(_)),
        };
        assert!(expected, "{label}: {refused:?}");
    }
}

/// An archive valid before a use that changes during it fails the check
/// after the use, exit 4, even when its bytes are restored; the next use
/// runs the full check again.
#[test]
fn a_change_during_a_use_makes_the_use_incomplete_even_when_restored() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let library = output.join("lib/libc.so.6");
    let original = fs::read(&library).expect("it reads");
    let modified = fs::metadata(&library)
        .expect("it exists")
        .modified()
        .expect("it has an mtime");
    let mut archive = Archive::load(&output).expect("it loads");
    let (first, baseline) = traced(|| archive.verify().map(drop));
    first.expect("the first verification passes");
    let approved = archive.verify().expect("it verifies");
    writable(&library);
    fs::write(&library, b"changed").expect("it is rewritten");
    fs::write(&library, &original).expect("it is restored");
    let later = modified + std::time::Duration::from_secs(1);
    let file = File::options()
        .write(true)
        .open(&library)
        .expect("it opens");
    file.set_times(FileTimes::new().set_modified(later))
        .expect("the mtime moves");
    let refused = approved.finish();
    assert!(matches!(refused, Err(Unfinished(Invalid::Changed))));
    let refused = Error::from(refused.expect_err("it is unfinished"));
    assert_eq!(Exit::Sim(refused.exit()).code(), 4);
    let (again, full) = traced(|| archive.verify().map(drop));
    again.expect("the restored archive verifies in full");
    assert_full(&baseline, &full, "the next use's verification");
    let approved = archive.verify().expect("it verifies");
    fs::write(&library, b"changed").expect("it is rewritten");
    let refused = approved.finish();
    assert!(
        matches!(&refused, Err(Unfinished(Invalid::Digest(name))) if name == "libc.so.6"),
        "{refused:?}"
    );
}

/// A file that changes after its digest is taken but before the check
/// ends is refused: the check's closing identities differ from its opening
/// ones.
#[test]
fn a_change_during_verification_is_refused() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let mut archive = Archive::load(&output).expect("it loads");
    let (_, reached) = scripted([], || archive.verify().map(drop));
    let last = reached
        .iter()
        .rposition(|&step| step == Step::Read)
        .expect("it reads");
    let mut archive = Archive::load(&output).expect("it loads");
    let lock = output.join("Cargo.lock");
    let mut index = 0;
    let refused = observed(
        move |_| {
            if index == last {
                writable(&lock);
                fs::write(&lock, b"changed").expect("it is rewritten");
            }
            index += 1;
        },
        || archive.verify().map(drop),
    );
    assert!(matches!(refused, Err(Invalid::Changed)), "{refused:?}");
}

/// Verification reports the first failed identity lookup. The worker's
/// lookup precedes the library directory's: with the directory removed
/// and an `EIO` at the worker's lookup, verification returns
/// `Invalid::Unreadable` for the worker, with exit status `Sim::Incomplete`.
#[test]
fn a_failed_identity_lookup_is_reported_ahead_of_a_later_missing_entry() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let mut archive = Archive::load(&output).expect("it loads");
    let (first, reached) = traced(|| archive.verify().map(drop));
    first.expect("it verifies");
    let opens = reached.iter().enumerate();
    let mut opens = opens.filter_map(|(index, &step)| (step == Step::Open).then_some(index));
    let worker = opens.nth(1).expect("the reading looks the worker up");
    fs::remove_dir_all(output.join("lib")).expect("the library directory is removed");
    let missing = archive.verify().map(drop).expect_err("an entry is missing");
    assert!(
        matches!(&missing, Invalid::Missing(entry) if entry == "lib"),
        "premise: {missing:?}"
    );
    assert_eq!(missing.exit(false), crate::exit::Sim::Rejected);
    let (refused, _) = scripted([(worker, Outcome::Errno(libc::EIO))], || {
        archive.verify().map(drop)
    });
    let refused = refused
        .expect("the script returns")
        .expect_err("the lookup fails");
    assert!(
        matches!(&refused, Invalid::Unreadable(entry, Unreadable::Io(_)) if entry == "worker"),
        "{refused:?}"
    );
    assert_eq!(refused.exit(false), crate::exit::Sim::Incomplete);
}

/// A kill or an `EIO` at every boundary of a publication leaves either no
/// build record or an archive that verifies in full, never a record beside
/// a missing or partial file; a kill after the executable's copy and
/// before the libraries' leaves the copy without a record, and an error
/// once the output directory's creation has begun exits 4. A boundary is
/// the first step of each run of steps of one kind, reads and writes
/// counting as one kind, the first write of each such run, and every
/// sync, rename, directory creation, unlink and close, so each copy is
/// faulted at its first source read and at its first write. The
/// sweep ends with the build record's publication. Each faulted run
/// reaches its scheduled step, the same step the unfaulted run took
/// there, and a kill ends the publication.
#[test]
fn a_fault_at_any_publication_step_leaves_no_record_or_a_complete_archive() {
    let _processes = processes();
    let built = built();
    let dry = Case::new();
    let (done, reached) = scripted([], || publish(&dry.root.join("archive"), &built));
    done.expect("nothing is scripted")
        .expect("an unfaulted publication succeeds");
    let kind = |step: Step| {
        if step == Step::Read {
            Step::Write
        } else {
            step
        }
    };
    // The record's rename is the last; its directory sync and the store's
    // closing identity check follow it.
    let record = reached
        .iter()
        .rposition(|&step| step == Step::Rename)
        .expect("it renames");
    let end = record + 4;
    assert_eq!(
        reached[record + 1..end],
        [Step::Sync, Step::Stat, Step::Check]
    );
    let created = reached
        .iter()
        .position(|&step| step == Step::Mkdir)
        .expect("the output directory is created");
    let effect = |step: Step| {
        matches!(
            step,
            Step::Sync | Step::Rename | Step::Mkdir | Step::Unlink | Step::Close
        )
    };
    let boundary = |at: usize| {
        if at == 0 || effect(reached[at]) || kind(reached[at]) != kind(reached[at - 1]) {
            return true;
        }
        reached[at] == Step::Write
            && (0..at)
                .rev()
                .take_while(|&before| kind(reached[before]) == Step::Write)
                .all(|before| reached[before] != Step::Write)
    };
    let boundaries: Vec<usize> = (0..end).filter(|&at| boundary(at)).collect();
    assert!(
        boundaries.contains(&(end - 1)),
        "the closing Check is swept"
    );
    let syncs = reached[..end]
        .windows(2)
        .filter(|pair| pair[0] == pair[1] && effect(pair[0]))
        .count();
    assert!(syncs > 0, "a run of repeated effects is swept step by step");
    let mut without_record = 0;
    for &at in &boundaries {
        for outcome in [Outcome::Kill, Outcome::Errno(libc::EIO)] {
            let case = Case::new();
            let output = case.root.join("archive");
            let (done, faulted) = scripted([(at, outcome)], || publish(&output, &built));
            assert_eq!(faulted.get(at), Some(&reached[at]), "step {at}");
            match done {
                None => assert_eq!(outcome, Outcome::Kill, "step {at}"),
                Some(_) if outcome == Outcome::Kill => panic!("step {at}: the kill is survived"),
                Some(Ok(_)) => panic!("step {at}: {outcome:?} is reached"),
                Some(Err(error)) if at >= created => {
                    assert_eq!(
                        error.exit(),
                        crate::exit::Sim::Incomplete,
                        "step {at}: {error}"
                    );
                }
                Some(Err(_)) => {}
            }
            match Archive::load(&output) {
                Ok(mut archive) => archive
                    .verify()
                    .map(drop)
                    .expect("a recorded archive verifies"),
                Err(Invalid::Missing(entry)) => {
                    assert_eq!(entry, "build");
                    let copied = output.join("worker").exists();
                    if copied && !output.join("lib/libc.so.6").exists() {
                        without_record += 1;
                    }
                }
                Err(Invalid::Unreadable(..)) => assert!(!output.exists(), "step {at}"),
                Err(other) => panic!("step {at}: {other:?}"),
            }
        }
    }
    assert!(without_record > 0);
}

/// A loaded path the loader's search path splits or expands, or that holds
/// a byte outside printable ASCII, in its last component or an earlier
/// one, is refused, and so is a publication into one before anything is
/// written.
#[test]
fn unsearchable_paths_are_refused_at_load_and_publication() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    for special in [":", ";", "$", "\u{7}", "\u{e9}"] {
        let moved = case.root.join(format!("bad{special}archive"));
        fs::rename(&output, &moved).expect("it moves");
        let refused = Archive::load(&moved).map(drop);
        assert!(matches!(refused, Err(Invalid::Path(_))), "{refused:?}");
        fs::rename(&moved, &output).expect("it moves back");
        let parent = case.root.join(format!("parent{special}"));
        fs::create_dir(&parent).expect("the parent is made");
        let nested = parent.join("archive");
        fs::rename(&output, &nested).expect("it moves");
        let refused = Archive::load(&nested).map(drop);
        assert!(matches!(refused, Err(Invalid::Path(_))), "{refused:?}");
        fs::rename(&nested, &output).expect("it moves back");
        for target in [&moved, &nested] {
            let refused = publish(target, &built()).expect_err("the path is refused");
            assert!(
                matches!(refused, Error::Invalid(Invalid::Path(_))),
                "{refused:?}"
            );
            assert!(!target.exists());
        }
        fs::remove_dir(&parent).expect("the parent is removed");
    }
}

/// A listing resolves into the archive only when it names exactly the
/// archive's libraries, each at its file in the library directory: a
/// library of the right name resolved elsewhere, an extra library and a
/// missing one are refused.
#[test]
fn a_resolution_must_name_each_library_at_its_archive_path() {
    let directory = Path::new("/archive/lib");
    let libraries = [
        (name("libc.so.6"), Digest::of(b"c")),
        (name("libm.so.6"), Digest::of(b"m")),
    ];
    let listing = |entries: &[(&str, &str)]| {
        entries
            .iter()
            .map(|&(name, path)| (name.to_owned(), path.to_owned()))
            .collect()
    };
    let exact = [
        ("libc.so.6", "/archive/lib/libc.so.6"),
        ("libm.so.6", "/archive/lib/libm.so.6"),
    ];
    resolves_into(listing(&exact), directory, &libraries).expect("the listing resolves inside");
    for refused in [
        &[
            ("libc.so.6", "/lib64/libc.so.6"),
            ("libm.so.6", "/archive/lib/libm.so.6"),
        ][..],
        &[exact[0], exact[1], ("libz.so.1", "/archive/lib/libz.so.1")],
        &[exact[0]],
    ] {
        let refused = resolves_into(listing(refused), directory, &libraries);
        assert!(
            matches!(refused, Err(Invalid::Resolution(_))),
            "{refused:?}"
        );
    }
}

/// An archive directory moved away during a use, with another archive at
/// its path, and then moved back fails the check after the use: the
/// directory's own identity changed with each rename.
#[test]
fn an_archive_swapped_during_a_use_and_restored_fails_the_finish() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let other = case.root.join("other");
    publish(&other, &built()).expect("it publishes");
    let mut archive = Archive::load(&output).expect("it loads");
    let approved = archive.verify().expect("it verifies");
    let aside = case.root.join("aside");
    fs::rename(&output, &aside).expect("it moves");
    fs::rename(&other, &output).expect("it moves");
    fs::rename(&output, &other).expect("it moves back");
    fs::rename(&aside, &output).expect("it moves back");
    let refused = approved.finish();
    assert!(
        matches!(refused, Err(Unfinished(Invalid::Changed))),
        "{refused:?}"
    );
}

/// The device and inode of the file at `path`.
fn file_of(path: &Path) -> (u64, u64) {
    let status = fs::metadata(path).expect("it exists");
    (status.dev(), status.ino())
}

/// A shell that starts the word it is given as its own program, as a gate
/// starts the program word of its command line.
fn started_behind_a_shell(program: &Path) -> Command {
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "exec \"$0\""]).arg(program);
    shell
}

/// The approved command starts the executable the verification read. The
/// verified worker loses its name, so no path names it, and another
/// executable takes the name. The command's program is the descriptor's
/// path, and it still starts the verified file; so does a shell that the
/// program was passed to and that then starts the program word, as a gate
/// does. A child the program was not passed to holds neither the
/// worker's descriptor nor the interpreter's, and its start of the
/// program word fails. The check after the use refuses the substitute by
/// its digest, and behind it this process holds no descriptor of the
/// verified worker.
#[test]
fn a_worker_replaced_behind_its_verification_starts_as_the_verified_file() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let worker = output.join("worker");
    let mut archive = Archive::load(&output).expect("it loads");
    let interpreter = archive.record().loader.clone().expect("it is dynamic");
    let files = [&worker, Path::new(interpreter.path.as_str())].map(file_of);
    let approved = archive.verify().expect("it verifies");
    fs::remove_file(&worker).expect("the verified worker loses its name");
    fs::copy("/usr/bin/false", &worker).expect("another executable takes its name");
    let named = Command::new(&worker)
        .status()
        .expect("the substitute starts");
    assert!(!named.success(), "premise: the substitute fails, {named}");
    let mut command = approved.command();
    let program = approved.program();
    assert_eq!(
        command.get_program(),
        program.path(),
        "the command's program"
    );
    let number = program.path().strip_prefix("/proc/self/fd");
    let number = number
        .ok()
        .and_then(|number| number.to_str()?.parse::<u32>().ok());
    assert!(number.is_some_and(|number| number > 2), "{program:?}");
    let ran = command.status().expect("the command starts");
    assert!(ran.success(), "the command ran the substitute: {ran}");
    let mut shell = started_behind_a_shell(program.path());
    program.pass(&mut shell);
    let behind = shell.status().expect("the shell starts");
    assert!(behind.success(), "a start behind another process: {behind}");
    let unrelated = started_behind_a_shell(program.path())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("the shell starts");
    assert!(
        !unrelated.success(),
        "an unrelated child held the descriptor"
    );
    let listed = Command::new("/bin/sh")
        .args(["-c", "exec stat -L -c %d:%i /proc/self/fd/*"])
        .stderr(std::process::Stdio::null())
        .output()
        .expect("the listing child starts");
    let listed = String::from_utf8(listed.stdout).expect("the listing is text");
    assert!(
        listed.lines().count() >= 3,
        "premise: the child lists: {listed}"
    );
    for (device, inode) in files {
        let held = format!("{device}:{inode}");
        assert!(
            listed.lines().all(|line| line != held),
            "{held} in {listed}"
        );
    }
    assert_eq!(descriptors_of(files[0]), 1, "the use's descriptor");
    drop((command, shell, program));
    let refused = approved.finish();
    assert!(
        matches!(&refused, Err(Unfinished(Invalid::Digest(entry))) if entry == "worker"),
        "{refused:?}"
    );
    assert_eq!(
        descriptors_of(files[0]),
        0,
        "a descriptor behind the finish"
    );
}

/// A start made behind a use's finish, through a program or a command the
/// use gave out, runs the verified file: both keep the descriptor open,
/// so its number names no file opened since.
#[test]
fn a_program_kept_past_its_use_still_starts_the_verified_file() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let worker = output.join("worker");
    let verified = file_of(&worker);
    let mut archive = Archive::load(&output).expect("it loads");
    let approved = archive.verify().expect("it verifies");
    let (mut command, program) = (approved.command(), approved.program());
    approved.finish().expect("it verifies after the use");
    drop(program);
    assert_eq!(descriptors_of(verified), 1, "the command's descriptor");
    let opened: Vec<File> = (0..8)
        .map(|_| File::open("/usr/bin/false").expect("another file opens"))
        .collect();
    let held = fs::canonicalize(command.get_program()).expect("the program resolves");
    assert_eq!(
        held,
        output.canonicalize().expect("it resolves").join("worker")
    );
    let ran = command.status().expect("the command starts");
    assert!(ran.success(), "{ran}");
    drop((command, opened));
    assert_eq!(
        descriptors_of(verified),
        0,
        "a descriptor behind the command"
    );
}

/// A worker moved aside and back with every identity kept passes the
/// check after the use, and the use still ran the verified file. Under
/// [`stamped`] every identity reports one status-change time, and the
/// case restores the directory's modification time, as a move aside and
/// back inside one tick of the filesystem's clock leaves them.
#[test]
fn a_worker_moved_aside_and_back_with_every_identity_kept_starts_as_the_verified_file() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let (worker, aside) = (output.join("worker"), case.root.join("aside"));
    let mut archive = Archive::load(&output).expect("it loads");
    stamped((1, 0), || {
        let approved = archive.verify().expect("it verifies");
        let modified = fs::metadata(&output)
            .expect("it exists")
            .modified()
            .expect("it has an mtime");
        fs::rename(&worker, &aside).expect("the verified worker moves aside");
        fs::copy("/usr/bin/false", &worker).expect("another executable takes its name");
        let named = Command::new(&worker)
            .status()
            .expect("the substitute starts");
        assert!(!named.success(), "premise: the substitute fails, {named}");
        let ran = approved.command().status().expect("the command starts");
        assert!(ran.success(), "the command ran the substitute: {ran}");
        fs::rename(&aside, &worker).expect("the verified worker moves back");
        let directory = File::open(&output).expect("the directory opens");
        directory
            .set_modified(modified)
            .expect("its mtime is restored");
        approved
            .finish()
            .expect("every identity is the one the use began with");
    });
}

/// A library altered after the build record's publication and before the
/// publication's closing verification makes the publication incomplete,
/// exit 4; the record stays, and the archive then fails its verification.
#[test]
fn a_failed_closing_verification_makes_the_publication_incomplete() {
    let _processes = processes();
    let built = built();
    let dry = Case::new();
    let (_, reached) = scripted([], || publish(&dry.root.join("archive"), &built));
    let record = reached
        .iter()
        .rposition(|&step| step == Step::Rename)
        .expect("it renames");
    let case = Case::new();
    let output = case.root.join("archive");
    let archived = output.clone();
    let mut index = 0;
    let failed = observed(
        move |_| {
            if index == record + 3 {
                append(&archived, "lib/libc.so.6");
            }
            index += 1;
        },
        || publish(&output, &built),
    )
    .expect_err("the closing verification fails");
    assert!(matches!(failed, Error::Incomplete(_)), "{failed}");
    assert_eq!(Exit::Sim(failed.exit()).code(), 4);
    assert!(output.join("build").exists());
    let refused = verified(&output);
    assert!(
        matches!(&refused, Err(Invalid::Digest(entry)) if entry == "libc.so.6"),
        "{refused:?}"
    );
}

/// An archive directory replaced at its path after it was loaded fails the
/// next verification, since a use runs the files the path names.
#[test]
fn an_archive_replaced_at_its_path_is_refused() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let other = case.root.join("other");
    publish(&other, &built()).expect("it publishes");
    let mut archive = Archive::load(&output).expect("it loads");
    archive
        .verify()
        .expect("it verifies")
        .finish()
        .expect("it verifies after the use");
    fs::rename(&output, case.root.join("old")).expect("it moves");
    fs::rename(&other, &output).expect("it moves");
    assert!(matches!(archive.verify().map(drop), Err(Invalid::Changed)));
    Archive::load(&output)
        .expect("it loads")
        .verify()
        .map(drop)
        .expect("the new one verifies");
}

/// A source that changes or disappears after it is opened and before its
/// copy ends makes the publication incomplete, exit 4, and leaves no build
/// record: at the first write, the state marker's, before the copy reads
/// it, so the copy holds the new bytes, and at the executable copy's
/// last write, so the copy holds the original ones. So does an
/// executable replaced or removed between its build and the publication.
#[test]
fn a_source_changed_during_its_copy_leaves_no_record() {
    let _processes = processes();
    let original = fs::read(EXECUTABLE).expect("it reads");
    let last = 1 + original.len().div_ceil(COPY_CHUNK);
    for (at, removed) in [(1, false), (1, true), (last, false), (last, true)] {
        let case = Case::new();
        let source = case.root.join("source");
        fs::copy(EXECUTABLE, &source).expect("it is copied");
        let built = built_from(&source);
        let output = case.root.join("archive");
        let mut writes = 0;
        let failed = observed(
            move |step| {
                writes += usize::from(step == Step::Write);
                if step == Step::Write && writes == at {
                    if removed {
                        fs::remove_file(&source).expect("it is removed");
                    } else {
                        fs::write(&source, b"changed").expect("it is rewritten");
                    }
                }
            },
            || publish(&output, &built),
        )
        .expect_err("the publication is incomplete");
        assert!(matches!(failed, Error::Incomplete(_)), "{failed}");
        assert_eq!(Exit::Sim(failed.exit()).code(), 4);
        if removed {
            assert!(
                failed.to_string().contains("unreadable after its copy"),
                "{failed}"
            );
        }
        let refused = Archive::load(&output).map(drop);
        assert!(
            matches!(&refused, Err(Invalid::Missing(entry)) if entry == "build"),
            "{refused:?}"
        );
        if !removed {
            let copied = fs::read(output.join("worker")).expect("the copy is published");
            let expected: &[u8] = if at == 1 { b"changed" } else { &original };
            assert_eq!(copied, expected, "write {at}");
        }
    }
    for removed in [false, true] {
        let case = Case::new();
        let source = case.root.join("source");
        fs::copy(EXECUTABLE, &source).expect("it is copied");
        let built = built_from(&source);
        if removed {
            fs::remove_file(&source).expect("it is removed");
        } else {
            fs::rename(&source, case.root.join("aside")).expect("it moves aside");
            fs::copy(EXECUTABLE, &source).expect("it is replaced");
        }
        let output = case.root.join("archive");
        let failed = publish(&output, &built).expect_err("the publication is incomplete");
        assert!(matches!(failed, Error::Incomplete(_)), "{failed}");
        assert!(!output.exists(), "nothing is written");
    }
}

/// An archive directory whose mode widens after its load fails the next
/// verification, and a directory on another filesystem
/// type than ext4 or xfs is refused at its load.
#[test]
fn a_widened_or_foreign_directory_is_refused() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    let mut archive = Archive::load(&output).expect("it loads");
    archive.verify().map(drop).expect("it verifies");
    fs::set_permissions(&output, fs::Permissions::from_mode(0o750)).expect("it is chmodded");
    let refused = archive.verify().map(drop);
    assert!(
        matches!(refused, Err(Invalid::Refused(Refusal::Mode(0o750)))),
        "{refused:?}"
    );
    let refused = Archive::load(Path::new("/proc")).map(drop);
    assert!(
        matches!(&refused, Err(Invalid::Refused(Refusal::Filesystem(kind))) if kind == "proc"),
        "{refused:?}"
    );
}

#[test]
fn shared_ancestors_refuse_pathname_uses() {
    let _processes = processes();
    let case = Case::new();
    let output = published(&case);
    fs::set_permissions(&case.root, fs::Permissions::from_mode(0o777)).expect("mode changes");
    let refused = Archive::load(&output).expect_err("the ancestor is shared");
    assert!(
        matches!(refused, Invalid::Refused(Refusal::Ancestor(_))),
        "{refused}"
    );
    fs::set_permissions(&case.root, fs::Permissions::from_mode(0o700)).expect("mode restores");
    let mut archive = Archive::load(&output).expect("the private ancestor is accepted");
    archive.verify().map(drop).expect("the archive verifies");
    fs::set_permissions(&case.root, fs::Permissions::from_mode(0o777)).expect("mode changes");
    let refused = archive
        .verify()
        .map(drop)
        .expect_err("the ancestor became shared");
    assert!(
        matches!(refused, Invalid::Refused(Refusal::Ancestor(_))),
        "{refused}"
    );
    fs::set_permissions(&case.root, fs::Permissions::from_mode(0o700)).expect("mode restores");
}

/// Verification refuses a symlink ancestor even when it resolves to the
/// loaded directory, because replacing the symlink can redirect the
/// paths a use reads by name, the library directory's among them,
/// between verification and process spawn.
#[test]
fn an_ancestor_replaced_by_a_symlink_refuses_pathname_uses() {
    let _processes = processes();
    let case = Case::new();
    let root = case.root.canonicalize().expect("the case root resolves");
    let parent = root.join("parent");
    fs::create_dir(&parent).expect("the parent is made");
    let output = parent.join("archive");
    publish(&output, &built()).expect("the archive publishes");
    let mut archive = Archive::load(&output).expect("it loads");
    archive.verify().map(drop).expect("the archive verifies");
    let moved = root.join("moved");
    fs::rename(&parent, &moved).expect("the parent moves");
    symlink(&moved, &parent).expect("a symlink takes the parent's place");
    let refused = archive
        .verify()
        .map(drop)
        .expect_err("an ancestor is a symlink");
    assert!(
        matches!(&refused, Invalid::Refused(Refusal::Ancestor(path)) if Path::new(path) == parent),
        "{refused}"
    );
}

#[test]
fn output_creation_clears_setgid_and_retries_each_call_separately() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let parent = case.root.join("parent");
    fs::create_dir(&parent).expect("parent created");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o2700)).expect("setgid set");
    let output = parent.join("archive");
    let (_, trace) = scripted([], || crate::store::create_dir(&output).expect("created"));
    assert_eq!(
        trace,
        [
            Step::Open,
            Step::Mkdir,
            Step::Open,
            Step::Stat,
            Step::Stat,
            Step::Stat,
            Step::Stat,
            Step::List,
            Step::List,
            Step::Stat,
            Step::Chmod,
            Step::Chmod
        ]
    );
    assert_eq!(
        fs::metadata(&output).expect("mode reads").mode() & 0o7777,
        0o700
    );
    fs::remove_dir(&output).expect("removed");
    for index in (0..trace.len()).filter(|&index| trace[index] != Step::Mkdir) {
        let (created, trace) = scripted([(index, Outcome::Errno(libc::EINTR))], || {
            crate::store::create_dir(&output)
        });
        created
            .expect("script returns")
            .expect("interruption retries");
        assert_eq!(trace.iter().filter(|&&step| step == Step::Mkdir).count(), 1);
        assert_eq!(
            fs::metadata(&output).expect("mode reads").mode() & 0o7777,
            0o700
        );
        fs::remove_dir(&output).expect("removed");
    }
    let victim = parent.join("victim");
    fs::write(&victim, "private").expect("victim created");
    fs::set_permissions(&victim, fs::Permissions::from_mode(0o600)).expect("mode set");
    let aside = parent.join("aside");
    let swapped = output.clone();
    let moved = aside.clone();
    let target = victim.clone();
    let mut substituted = false;
    let created = observed(
        move |step| {
            if step == Step::Stat && !substituted {
                substituted = true;
                fs::rename(&swapped, &moved).expect("new directory moves");
                symlink(&target, &swapped).expect("entry substituted");
            }
        },
        || crate::store::create_dir(&output),
    );
    created.expect("handle-bound chmod succeeds");
    assert_eq!(
        fs::metadata(&victim).expect("victim exists").mode() & 0o7777,
        0o600
    );
    assert_eq!(
        fs::metadata(&aside).expect("original exists").mode() & 0o7777,
        0o700
    );
}

/// The mode of the entry at `path`, with its set-ID bits.
fn mode(path: &Path) -> u32 {
    let status = fs::symlink_metadata(path).expect("the entry's status reads");
    status.mode() & 0o7777
}

/// `create_dir` makes and opens the last name of its path through one
/// handle on the parent. The test moves the parent aside between the
/// `mkdir` and the open, and a directory whose entry of the same name
/// carries the set-group-ID bit takes the parent's path. The call opens
/// the directory it made, and the entry the path then names keeps its
/// mode.
#[test]
fn output_creation_opens_the_directory_it_made_behind_a_replaced_parent() {
    let case = Case::new();
    let (parent, aside, other) = (
        case.root.join("parent"),
        case.root.join("aside"),
        case.root.join("other"),
    );
    fs::create_dir(&parent).expect("the parent is made");
    fs::create_dir(&other).expect("another parent is made");
    fs::create_dir(other.join("archive")).expect("the other parent takes an entry");
    fs::set_permissions(other.join("archive"), fs::Permissions::from_mode(0o2700))
        .expect("the entry takes the set-group-ID bit");
    let output = parent.join("archive");
    let (from, away, onto) = (other, aside.clone(), parent);
    let mut made = false;
    let created = observed(
        move |step| {
            if made && step == Step::Open {
                fs::rename(&onto, &away).expect("the parent moves aside");
                fs::rename(&from, &onto).expect("another directory takes the parent's path");
            }
            made = step == Step::Mkdir;
        },
        || crate::store::create_dir(&output).map(drop),
    );
    created.expect("the directory made beneath the held parent opens");
    assert_eq!(
        mode(&output),
        0o2700,
        "the call changes the mode of a directory it did not make"
    );
    assert_eq!(mode(&aside.join("archive")), 0o700);
}

/// The parent of the path is opened with no symlink followed, so a path
/// through a symlink makes no directory behind the link.
#[test]
fn output_creation_follows_no_symlink_in_the_parent_s_path() {
    let case = Case::new();
    let root = case.root.canonicalize().expect("the case root resolves");
    let names = ["first", "second", "third"];
    let real = names
        .iter()
        .fold(root.join("real"), |path, name| path.join(name));
    fs::create_dir_all(&real).expect("the target's directories are made");
    for linked in 0..names.len() {
        let (above, below) = names.split_at(linked);
        let target = above
            .iter()
            .fold(root.join("real"), |path, name| path.join(name));
        let link = target.join(format!("link-{linked}"));
        symlink(target.join(names[linked]), &link).expect("the link is made");
        let parent = below[1..].iter().fold(link, |path, name| path.join(name));
        assert!(
            parent.is_dir(),
            "premise: the path through the link at component {linked} names a directory"
        );
        let output = parent.join("archive");
        let created = crate::store::create_dir(&output).map(drop);
        let placed = crate::store::vacant_entry(&output).map(drop);
        for refused in [created, placed] {
            assert_eq!(
                refused.map_err(|error| error.raw_os_error()),
                Err(Some(libc::ELOOP)),
                "a symlink at component {linked} of the parent's path"
            );
        }
        assert!(!real.join("archive").exists(), "component {linked}");
    }
}

/// A path that ends in a slash, or whose last name is `.` or `..`, gives
/// no one name to make in its parent: the call refuses it and makes
/// nothing.
#[test]
fn output_creation_refuses_a_path_without_a_last_name() {
    let case = Case::new();
    let parent = case.root.join("parent");
    fs::create_dir(&parent).expect("the parent is made");
    let before = crate::store::fixture::snapshot(&case.root);
    for tail in [
        "archive/",
        "archive//",
        ".",
        "..",
        "archive/.",
        "archive/..",
    ] {
        let path = PathBuf::from(format!("{}/{tail}", parent.display()));
        let refused = crate::store::create_dir(&path).map(drop);
        assert_eq!(
            refused.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::InvalidInput),
            "{tail}"
        );
        assert_eq!(
            crate::store::fixture::snapshot(&case.root),
            before,
            "{tail}"
        );
    }
}

/// The index of the first step behind the creation of the first directory
/// in `steps`: the creation ends with its two permission changes.
fn behind_creation(steps: &[Step]) -> usize {
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("premise: the run makes a directory");
    let changes = steps[made..].iter().enumerate();
    let mut changes = changes.filter(|(_, step)| **step == Step::Chmod);
    let (last, _) = changes
        .nth(1)
        .expect("premise: the creation changes two permissions");
    made + last + 1
}

/// The publication's store opens over the directory the publication made
/// and holds. The test renames another empty directory onto the output's
/// path once the creation's checks are done; the publication then refuses
/// with [`crate::store::Error::Replaced`] and writes nothing into that
/// directory.
#[test]
fn a_publication_writes_into_no_directory_that_takes_the_output_s_path_behind_its_creation() {
    a_substitute_at_the_output_s_path_is_replaced(0o700, false);
}

#[test]
fn a_publication_leaves_a_substitute_of_another_mode_in_place() {
    a_substitute_at_the_output_s_path_is_replaced(0o755, false);
}

#[test]
fn a_publication_leaves_a_substitute_whose_lock_is_held_in_place() {
    a_substitute_at_the_output_s_path_is_replaced(0o700, true);
}

fn a_substitute_at_the_output_s_path_is_replaced(mode: u32, locked: bool) {
    let _processes = processes();
    let leg = format!("a substitute of mode {mode:o}, lock held: {locked}");
    let case = Case::new();
    let output = case.root.join("archive");
    let built = built();
    let (clean, steps) = scripted([], || publish(&output, &built).map(drop));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed publication succeeds"
    );
    fs::remove_dir_all(&output).expect("the probe's archive is removed");
    let behind = behind_creation(&steps);
    let substitute = case.root.join("substitute");
    fs::create_dir(&substitute).expect("the substitute is made");
    fs::set_permissions(&substitute, fs::Permissions::from_mode(mode))
        .expect("the substitute takes its mode");
    let held = locked.then(|| {
        let held = File::open(&substitute).expect("the substitute opens");
        held.try_lock()
            .expect("premise: the test locks the substitute");
        held
    });
    let mut reached = 0_usize;
    let (from, onto) = (substitute, output.clone());
    let result = observed(
        move |_| {
            if reached == behind {
                fs::rename(&from, &onto).expect("the substitute takes the output's path");
            }
            reached += 1;
        },
        || publish(&output, &built).map(drop),
    );
    assert!(
        matches!(&result, Err(Error::Store(crate::store::Error::Replaced))),
        "{leg}: {result:?}"
    );
    assert!(
        output.is_dir(),
        "{leg}: the publication removed the substitute"
    );
    assert!(
        crate::store::fixture::snapshot(&output).is_empty(),
        "{leg}: the publication wrote into a directory it did not make"
    );
    drop(held);
}

#[test]
fn a_publication_returns_no_archive_that_took_the_output_s_path_behind_its_record() {
    let _processes = processes();
    let case = Case::new();
    let output = case.root.join("archive");
    let substitute = case.root.join("substitute");
    let aside = case.root.join("aside");
    let built = built();
    let (clean, steps) = scripted([], || publish(&output, &built).map(drop));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed publication succeeds"
    );
    let made = fs::metadata(&output).expect("the published archive's status reads");
    let made = (made.dev(), made.ino());
    let (closed, closing) = scripted([], || {
        let mut archive = Archive::load_as(&output, made)?;
        archive.verify().map(drop)
    });
    assert!(
        closed.expect("the run returns").is_ok(),
        "premise: the published archive loads and verifies"
    );
    fs::remove_dir_all(&output).expect("the probe's archive is removed");
    let load = steps.len() - closing.len();
    assert_eq!(
        &steps[load..],
        &closing[..],
        "premise: the publication ends with its closing load and verification"
    );
    let recorded = steps[..load].iter().rposition(|step| *step == Step::Rename);
    let recorded = recorded.expect("premise: a rename publishes the build record");
    for behind in recorded + 1..=load {
        publish(&substitute, &built)
            .map(drop)
            .expect("premise: the substitute is a valid archive");
        let before = crate::store::fixture::snapshot(&substitute);
        let mut reached = 0_usize;
        let (from, onto, away) = (substitute.clone(), output.clone(), aside.clone());
        let result = observed(
            move |_| {
                if reached == behind {
                    fs::rename(&onto, &away).expect("the output moves aside");
                    fs::rename(&from, &onto).expect("the substitute takes the output's path");
                }
                reached += 1;
            },
            || publish(&output, &built).map(drop),
        );
        assert!(
            aside.is_dir(),
            "premise: the swap at step {behind} ran inside the publication"
        );
        let failed = match result {
            Err(failed) => failed,
            Ok(()) => panic!("step {behind}: the publication returned the substitute archive"),
        };
        assert_eq!(
            failed.exit(),
            crate::exit::Sim::Incomplete,
            "step {behind}: {failed}"
        );
        if behind == load {
            assert!(
                failed.to_string().contains(&Invalid::Changed.to_string()),
                "the closing load names another reason: {failed}"
            );
        }
        assert_eq!(
            crate::store::fixture::snapshot(&output),
            before,
            "step {behind}: the publication changed the substitute"
        );
        fs::remove_dir_all(&output).expect("the substitute is removed");
        fs::remove_dir_all(&aside).expect("the moved output is removed");
    }
}

#[test]
fn a_publication_returns_no_archive_whose_build_record_is_another_than_it_wrote() {
    let _processes = processes();
    let case = Case::new();
    let output = case.root.join("archive");
    let built = built();
    let (clean, steps) = scripted([], || publish(&output, &built).map(drop));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed publication succeeds"
    );
    let made = fs::metadata(&output).expect("the published archive's status reads");
    let made = (made.dev(), made.ino());
    let (closed, closing) = scripted([], || {
        let mut archive = Archive::load_as(&output, made)?;
        archive.verify().map(drop)
    });
    assert!(
        closed.expect("the run returns").is_ok(),
        "premise: the published archive loads and verifies"
    );
    fs::remove_dir_all(&output).expect("the probe's archive is removed");
    let load = steps.len() - closing.len();
    assert_eq!(
        &steps[load..],
        &closing[..],
        "premise: the publication ends with its closing load and verification"
    );
    let (archived, mut reached) = (output.clone(), 0_usize);
    let result = observed(
        move |_| {
            if reached == load {
                reseal(&archived, |build| {
                    build.provenance.dirty = !build.provenance.dirty;
                });
            }
            reached += 1;
        },
        || publish(&output, &built).map(|archive| archive.record().provenance.dirty),
    );
    let sealed = Archive::load(&output).expect("premise: the replaced record is valid");
    assert_ne!(
        sealed.record().provenance.dirty,
        built.provenance.dirty,
        "premise: the record was replaced inside the publication"
    );
    let failed = match result {
        Err(failed) => failed,
        Ok(dirty) => panic!("the publication returned another build's record: dirty {dirty}"),
    };
    assert_eq!(failed.exit(), crate::exit::Sim::Incomplete, "{failed}");
}

#[test]
fn a_refused_output_stays_in_place_and_the_error_names_it() {
    let _processes = processes();
    let case = Case::new();
    let output = case.root.join("archive");
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                crate::sys::private_fs(0o277).expect("private umask");
                let (result, trace) = scripted([], || publish(&output, &built()).map(drop));
                let refused = result.expect("script returns").expect_err("refused");
                assert_eq!(refused.exit(), crate::exit::Sim::Rejected);
                let sentence = "its permission bits are 0500, and the store takes 0700";
                assert!(refused.to_string().ends_with(sentence), "{refused}");
                assert!(
                    output.is_dir(),
                    "the publication removed the output the store refused"
                );
                assert!(
                    !trace.contains(&Step::Unlink),
                    "the publication removed an entry: {trace:?}"
                );
                assert!(
                    refused.to_string().contains(&output.display().to_string()),
                    "the error names no directory: {refused}"
                );
                fs::set_permissions(&output, fs::Permissions::from_mode(0o700))
                    .expect("the output takes a mode its entries list under");
                assert!(crate::store::fixture::snapshot(&output).is_empty());
            })
            .join()
            .expect("thread finishes")
    });
}

#[test]
fn an_initial_elf_read_failure_is_incomplete() {
    let _processes = processes();
    let case = Case::new();
    let output = case.root.join("archive");
    let built = built();
    let (result, trace) = scripted([], || publish(&output, &built));
    result
        .expect("script returns")
        .expect("publication succeeds");
    fs::remove_dir_all(&output).expect("fixture removed");
    let index = trace
        .iter()
        .position(|&step| step == Step::Read)
        .expect("ELF read witnessed");
    let (result, _) = scripted([(index, Outcome::Errno(libc::EIO))], || {
        publish(&output, &built)
    });
    let failed = result.expect("script returns").expect_err("read fails");
    assert_eq!(failed.exit(), crate::exit::Sim::Incomplete);
    assert!(failed.to_string().contains("failed its read"), "{failed}");
    assert!(!output.exists());
}

#[test]
fn post_creation_failures_name_the_completed_stage() {
    let case = Case::new();
    for (index, reason) in [
        (2, "opening"),
        (3, "reading its status"),
        (4, "reading its parent's status"),
        (5, "reading its parent's default ACL"),
        (6, "reading its default ACL"),
        (7, "reading its entries"),
        (9, "reading its mode"),
        (10, "setting its mode"),
        (11, "clearing its default ACL"),
    ] {
        let output = case.root.join(format!("creation-{index}"));
        let (result, _) = scripted([(index, Outcome::Errno(libc::EIO))], || {
            crate::store::create_dir(&output)
        });
        let error = result
            .expect("script returns")
            .expect_err("post-creation step fails");
        assert!(error.to_string().contains("directory created"), "{error}");
        assert!(error.to_string().contains(reason), "{error}");
        assert_eq!(
            error.kind(),
            std::io::Error::from_raw_os_error(libc::EIO).kind(),
            "the error of the failed step ({reason}) has another kind: {error}"
        );
        assert!(output.exists());
    }
}

#[test]
fn loading_an_archive_barriers_its_build_record_and_directory() {
    let _processes = processes();
    let case = Case::new();
    let path = published(&case);
    let (loaded, reached) = scripted([], || Archive::load(&path));
    loaded.expect("script").expect("archive");
    let syncs: Vec<_> = reached
        .iter()
        .enumerate()
        .filter_map(|(at, step)| (*step == Step::Sync).then_some(at))
        .collect();
    assert_eq!(syncs.len(), 2);
    for at in syncs {
        let (loaded, _) = scripted([(at, Outcome::Errno(libc::EIO))], || Archive::load(&path));
        assert!(matches!(loaded, Some(Err(Invalid::Io(_)))), "{loaded:?}");
    }
}

#[test]
fn a_mode_change_during_publication_is_incomplete() {
    let _processes = processes();
    let built = built();
    let dry = Case::new();
    let (_, reached) = scripted([], || publish(&dry.root.join("archive"), &built));
    let write = reached
        .iter()
        .rposition(|step| *step == Step::Write)
        .expect("build record write");
    let case = Case::new();
    let output = case.root.join("archive");
    let root = output.clone();
    let mut index = 0;
    let result = observed(
        move |_| {
            if index == write {
                fs::set_permissions(&root, fs::Permissions::from_mode(0o750))
                    .expect("changed mode");
            }
            index += 1;
        },
        || publish(&output, &built),
    );
    let error = result.expect_err("changed archive mode");
    assert!(
        matches!(
            error,
            Error::Store(crate::store::Error::Refused(Refusal::Mode(0o750)))
        ),
        "{error:?}"
    );
    assert_eq!(error.exit(), crate::exit::Sim::Incomplete);
    fs::set_permissions(&output, fs::Permissions::from_mode(0o700)).expect("private mode");
}

/// An output path whose given prefix holds a symlink is refused before
/// the parent is resolved, so a link placed in a shared directory cannot
/// route a new archive into its target, where the resolved path's
/// ancestors would pass.
#[test]
fn a_symlink_in_the_output_prefix_is_refused() {
    let case = Case::new();
    let elsewhere = case.root.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the target");
    let shared = case.root.join("shared");
    fs::create_dir(&shared).expect("the shared directory");
    symlink(&elsewhere, shared.join("link")).expect("the link");
    let refused =
        super::vacant(&shared.join("link/out")).expect_err("the linked prefix is refused");
    assert!(
        matches!(&refused, Invalid::Refused(Refusal::Ancestor(path)) if Path::new(path) == shared.join("link")),
        "{refused}"
    );
    assert!(!elsewhere.join("out").exists());
}

/// An output path beneath a regular file is a refused input, exit 2: the
/// given-prefix check reports the component's status failure the way the
/// parent resolution does, so the host-fault rule decides the class.
#[test]
fn an_output_prefix_under_a_file_is_rejected() {
    let case = Case::new();
    let file = case.root.join("file");
    fs::write(&file, b"bytes").expect("the file");
    let refused = super::vacant(&file.join("out")).expect_err("a file is no ancestor");
    assert!(
        matches!(&refused, Invalid::Unreadable(path, Unreadable::Io(_)) if Path::new(path) == file.join("out")),
        "{refused}"
    );
    assert_eq!(refused.exit(false), crate::exit::Sim::Rejected);
}

/// An output whose parent directory is absent is a refused input, exit 2,
/// that names the parent: the output's own absence is what the caller
/// asks for, and the check makes no directory. A refusal that names the
/// output as the unreadable entry fails here.
#[test]
fn an_output_with_no_parent_directory_names_the_parent() {
    let case = Case::new();
    let absent = case.root.join("absent");
    let refused = super::vacant(&absent.join("out")).expect_err("the parent is absent");
    assert!(
        matches!(&refused, Invalid::Unreadable(named, Unreadable::Io(error))
            if *named == format!("parent directory {}", absent.display())
                && error.kind() == std::io::ErrorKind::NotFound),
        "{refused}"
    );
    assert_eq!(refused.exit(false), crate::exit::Sim::Rejected);
    assert!(!absent.exists());
}

#[test]
fn a_publication_goes_through_no_symlink_that_takes_its_parent_s_place() {
    let _processes = processes();
    let probe = Case::new();
    let parent = probe.root.join("parent");
    fs::create_dir(&parent).expect("the parent is made");
    let output = parent.join("archive");
    let built = built();
    let (clean, steps) = scripted([], || publish(&output, &built).map(drop));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed publication of this shape succeeds"
    );
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("premise: the publication makes its output");
    for (at, step) in steps[..=made].iter().enumerate() {
        let case = Case::new();
        let (parent, aside) = (case.root.join("parent"), case.root.join("aside"));
        fs::create_dir(&parent).expect("the parent is made");
        let output = parent.join("archive");
        let mut reached = 0_usize;
        let (from, away) = (parent, aside.clone());
        let result = observed(
            move |_| {
                if reached == at {
                    fs::rename(&from, &away).expect("the parent moves aside");
                    symlink(&away, &from).expect("a symlink takes the parent's place");
                }
                reached += 1;
            },
            || publish(&output, &built).map(drop),
        );
        assert!(
            result.is_err(),
            "a publication whose parent became a symlink at step {at} ({step:?}) publishes \
             through the link"
        );
        assert!(
            !aside.join("archive").join(super::RECORD).exists(),
            "step {at} ({step:?}): a build record stands behind the link"
        );
    }
}

#[test]
fn a_publication_returns_no_archive_whose_path_resolves_through_a_symlink() {
    let _processes = processes();
    let probe = Case::new();
    let parent = probe.root.join("parent");
    fs::create_dir(&parent).expect("the parent is made");
    let built = built();
    let (clean, steps) = scripted([], || publish(&parent.join("archive"), &built).map(drop));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed publication succeeds"
    );
    let mut refused = 0;
    for (at, step) in steps.iter().enumerate().skip(behind_creation(&steps)) {
        let case = Case::new();
        let (parent, aside) = (case.root.join("parent"), case.root.join("aside"));
        fs::create_dir(&parent).expect("the parent is made");
        let output = parent.join("archive");
        let mut reached = 0_usize;
        let (from, away) = (parent, aside);
        let result = observed(
            move |_| {
                if reached == at {
                    fs::rename(&from, &away).expect("the parent moves aside");
                    symlink(&away, &from).expect("a symlink takes the parent's place");
                }
                reached += 1;
            },
            || publish(&output, &built),
        );
        match result {
            Ok(archive) => assert_eq!(
                archive.path(),
                output,
                "step {at} ({step:?}): the publication returns a path it resolved through the link"
            ),
            Err(_) => refused += 1,
        }
    }
    assert!(refused > 0, "no replacement behind the creation is refused");
}
