//! The kind of a refused mappings path on the public start's own path, over the scripted stages: a start that is refused in one of the states the cases make holds that state's kind as a value, beside the sentence that states it.
//!
//! The cases make their states in a directory of their own or over the scripted host, and write each kind and each sentence out here, whole. They take a sample of the states a start refuses: the kinds' own text names the rest.

use std::fs::Permissions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::Ordering;

use super::super::super::bringup_tests::{self, Script, hosted_public_start};
use super::super::super::dataplane_tests::{BOOT, mappings};
use super::super::config::{ConfigError, MappingsKind, MappingsRefusal};
use super::super::runtime::{PLANT, Plant, Runtime, StartError};
use super::super::trust::{private, trust};
use super::{BIND_WRITES, Bound, Scripted};
use crate::bind::fixture::Live;
use crate::bind::{Mappings, OwnerLock};

/// The mark's name in the mappings' directory.
const MARK: &str = "cell-unstopped";

/// The sentence of a file that the read refuses as no regular file, as too long, as read short or as no UTF-8: one sentence for the four, so the kind alone tells a directory in the file's place from bytes that are no text.
const NO_RECORD: &str = "the file is no regular file, is longer than a mappings file may be, was read short of its first length, or holds bytes that are no UTF-8";

/// The name of the row whose kind the control's plant changes.
const EXCHANGED: &str = "an exchanged function";

/// The refusal of a start that was refused as the configuration's own under its mappings: the kind and the sentence a caller holds.
fn refusal(started: Result<Runtime, StartError>) -> MappingsRefusal {
    match started.err() {
        Some(StartError::Config(ConfigError::Mappings(refusal))) => refusal,
        other => panic!("refused as the mappings': {other:?}"),
    }
}

/// Which of the two a refusal does not hold of its row: the kind, or with the kind held the sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Differs {
    Kind,
    Sentence,
}

/// A row that a refusal does not hold, as the comparison gives it back: the row's name and which of the two differs, and beside them the place of the comparison and both sides of it, which an ordinary case prints.
#[derive(Debug)]
struct Unheld {
    what: String,
    differs: Differs,
    at: &'static std::panic::Location<'static>,
    refusal: MappingsRefusal,
    kind: MappingsKind,
    sentence: String,
}

impl Unheld {
    /// Fails the case as an ordinary case fails on a row: by the assertion of the kind, and then by the one of the whole sentence, two assertions with two messages, so a failure says which of the two differs and prints both sides of it. The row's own place and both of its members, as held and as wanted, are printed ahead of them.
    #[track_caller]
    fn fail(self) -> ! {
        let (what, refusal) = (self.what, self.refusal);
        // Both members of the row are shown whichever differs: a kind that differs does not hide the sentence beside it.
        eprintln!("the row compared at {}", self.at);
        eprintln!("held: {:?}: {:?}", refusal.kind(), refusal.sentence());
        eprintln!("wanted: {:?}: {:?}", self.kind, self.sentence);
        assert_eq!(refusal.kind(), self.kind, "the kind of {what}");
        assert_eq!(refusal.sentence(), self.sentence, "the sentence of {what}");
        unreachable!(
            "{:?}: a row that differs fails one of the two",
            self.differs
        )
    }
}

/// Compares `refusal` with `kind`, and then with the whole of `sentence`, and gives a mismatch back as a value: the row `what`, and whether the kind differs or, with the kind held, the sentence.
#[track_caller]
fn compared(
    refusal: &MappingsRefusal,
    kind: MappingsKind,
    sentence: &str,
    what: &str,
) -> Result<(), Unheld> {
    let differs = match (refusal.kind() == kind, refusal.sentence() == sentence) {
        (false, _) => Differs::Kind,
        (true, false) => Differs::Sentence,
        (true, true) => return Ok(()),
    };
    Err(Unheld {
        what: what.to_owned(),
        differs,
        at: std::panic::Location::caller(),
        refusal: refusal.clone(),
        kind,
        sentence: sentence.to_owned(),
    })
}

/// Asserts that `refusal` holds `kind`, and then that it holds the whole of `sentence`: two assertions with two messages, so a failure says which of the two differs.
#[track_caller]
fn holds(refusal: &MappingsRefusal, kind: MappingsKind, sentence: &str, what: &str) {
    if let Err(unheld) = compared(refusal, kind, sentence, what) {
        unheld.fail();
    }
}

/// Asserts of each row, a state's name, the refusal a start made in it, and the kind and the sentence the case holds it to, that the refusal holds that kind, and then that it holds the whole of that sentence. The kinds are compared as one table and the sentences as another, so a failure says which of the two differs and shows each row that does.
#[track_caller]
fn hold(rows: &[(&str, MappingsRefusal, MappingsKind, String)]) {
    // Both members of each row are shown where a row differs: a kind that differs does not hide the sentences beside it.
    let differs =
        |(what, refusal, kind, sentence): &(&str, MappingsRefusal, MappingsKind, String)| {
            compared(refusal, *kind, sentence, what).is_err()
        };
    if rows.iter().any(differs) {
        for (what, refusal, kind, sentence) in rows {
            let (held, said) = (refusal.kind(), refusal.sentence());
            eprintln!("{what}: held: {held:?}: {said:?}; wanted: {kind:?}: {sentence:?}");
        }
    }
    let held = rows.iter();
    let held = held.map(|(what, refusal, ..)| (*what, refusal.kind()));
    let wanted = rows.iter().map(|(what, _, kind, _)| (*what, *kind));
    let (held, wanted): (Vec<_>, Vec<_>) = (held.collect(), wanted.collect());
    assert_eq!(held, wanted, "the kinds");
    let held = rows.iter();
    let held = held.map(|(what, refusal, ..)| (*what, refusal.sentence()));
    let wanted = rows.iter();
    let wanted = wanted.map(|(what, .., sentence)| (*what, sentence.as_str()));
    let (held, wanted): (Vec<_>, Vec<_>) = (held.collect(), wanted.collect());
    assert_eq!(held, wanted, "the sentences");
}

/// A directory that holds no `mappings` file, one that holds a directory at that name, and a file whose bytes are no UTF-8 are three states of a refused path, each under a kind of its own: `Unread`, a file that cannot be read; `File`, an entry that is no regular file; and `Format`, a file that reads and is no inventory this build reads. A file of other text is `Format` as well, and a file one byte longer than a mappings file may be is `Unread`: the read refuses it behind its open. The directory, the bytes that are no text and the file that is too long read by one sentence at one path, so a caller tells them apart by the kind alone.
///
/// The case rejects a start that names one kind for two of the three states, as one that names every failed read `Unread`, one that takes the kind from the error's number: the directory, the bytes that are no text and the file that is too long fail with one number; and one that names the read's own refusal of a file as the decode's.
#[cfg_attr(
    miri,
    ignore = "reads /proc/self for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_missing_file_a_directory_in_its_place_and_bytes_that_are_no_text_are_refused_under_three_kinds()
 {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("kinds-read");
    let scene = Scripted::new();
    let empty = bound.root.join("empty");
    // The rule of owner judges the directory's mode and the file's ahead of the file's text, so the case sets each behind its creation, where the process's umask no longer applies.
    std::fs::create_dir(&empty).expect("the case's own directory");
    let private = std::fs::set_permissions(&empty, Permissions::from_mode(0o700));
    private.expect("the case's own directory");
    let file = empty.join("mappings");
    let mut config = bound.config();
    config.mappings = file.clone();
    let refused = || refusal(scene.public(config.clone()).0);
    // The system's own words for a file that is not there, read by the case's own open of it.
    let no_file = std::fs::File::open(&file).expect_err("the directory holds no file");
    let absent = refused();

    std::fs::create_dir(&file).expect("the case's own entry");
    let closed = std::fs::set_permissions(&file, Permissions::from_mode(0o700));
    closed.expect("the case's own entry");
    let directory = refused();
    std::fs::remove_dir(&file).expect("the case's own entry");

    // Two bytes that open no UTF-8 sequence, in a file the rule of owner admits.
    std::fs::write(&file, [0xff, 0xfe, b'\n']).expect("the case's own file");
    let closed = std::fs::set_permissions(&file, Permissions::from_mode(0o600));
    closed.expect("the case's own file");
    let no_text = refused();

    std::fs::write(&file, "no inventory\n").expect("the case's own file");
    let other_text = refused();

    // A regular file that the rule of owner admits and that is one byte longer than a mappings file may be: the read itself refuses it, behind the open and ahead of the decode.
    let over = usize::try_from(crate::bind::MAPPINGS_BYTES).expect("the bound is an address's") + 1;
    std::fs::write(&file, vec![b'a'; over]).expect("the case's own file");
    let too_long = refused();

    let no_record = format!("{file:?}: {NO_RECORD}; {BIND_WRITES}");
    let rows = [
        (
            "a directory with no file",
            absent,
            MappingsKind::Unread,
            format!("{file:?}: the file cannot be read: {no_file}; {BIND_WRITES}"),
        ),
        (
            "a directory in the file's place",
            directory,
            MappingsKind::File,
            no_record.clone(),
        ),
        (
            "bytes that are no text",
            no_text,
            MappingsKind::Format,
            no_record.clone(),
        ),
        (
            "a file one byte over its bound",
            too_long,
            MappingsKind::Unread,
            no_record,
        ),
        (
            "a file of other text",
            other_text,
            MappingsKind::Format,
            format!("{file:?}: the file holds no line of a format this build reads; {BIND_WRITES}"),
        ),
    ];
    hold(&rows);
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
}

/// States in which the public start refuses its mappings ahead of its function's claim, each under its kind and beside its whole sentence: a directory that does not stand, one another user can write and a regular file in the directory's place, as `Directory`; a path at or below `/proc`, which the walk refuses by its name, as `Proc`; a lock that a second holder has, as `Lock`; a lock's name that links a directory and a lock's file under another open's read lease, with nobody at the lock, as `LockStep`; a file another user can write, as `File`; a file whose one `format=` line names a format this build does not read, as `OtherFormat`; and an inventory that records a storage controller, beside the interface or alone, as `Role`. The case makes each state in a directory of its own, as the user that runs it.
///
/// The case rejects a start that names one kind for two of these states, as one that names every refusal of the directory's walk `Directory` or every refusal of the read `Format`; one that names a failure ahead of the lock's first try, the duplication of a descriptor that is no directory's, as the lock's; one that names a lock entry no wait gives back as a held lock; one that takes the kind of a held lock from the error's kind, which names the open of the lock's file that a lease turns down as a held lock; and one whose refusal holds the kind of one state and the sentence of another.
#[cfg_attr(
    miri,
    ignore = "reads /proc/self for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn states_the_start_refuses_ahead_of_its_claim_name_their_kinds() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("kinds-ahead");
    let scene = Scripted::new();
    let refused = |mappings: &Path| {
        let mut config = bound.config();
        config.mappings = mappings.to_owned();
        refusal(scene.public(config).0)
    };
    // A directory of the case's own with the mode given, set behind its creation, where the process's umask no longer applies.
    let directory = |name: &str, mode: u32| {
        let made = bound.root.join(name);
        std::fs::create_dir(&made).expect("the case's own directory");
        let moded = std::fs::set_permissions(&made, Permissions::from_mode(mode));
        moded.expect("the case's own directory");
        made
    };
    let file = |directory: &Path, name: &str, text: &str, mode: u32| {
        let written = directory.join(name);
        std::fs::write(&written, text).expect("the case's own file");
        let moded = std::fs::set_permissions(&written, Permissions::from_mode(mode));
        moded.expect("the case's own file");
        written
    };

    let absent = bound.root.join("absent");
    let open = directory("open", 0o777);
    // A regular file where the path names the mappings' directory: the walk judges its owner and its mode, and the duplication of its descriptor as a directory's fails ahead of any lock entry.
    let plain = file(&bound.root, "plain", "", 0o600);
    // A directory at the lock's name: the lock's pin reads an entry that is no regular file, which no holder gives back.
    let typed = directory("typed", 0o700);
    std::fs::create_dir(typed.join("bind.lock")).expect("the case's own entry");
    let loose = file(
        &directory("loose", 0o700),
        "mappings",
        "no inventory\n",
        0o666,
    );
    let other = directory("other", 0o700);
    let other = file(&other, "mappings", "format=3\nany text\n", 0o600);
    // The walk refuses a path at or below `/proc` by its name, and two inputs hold it to that. A link of `/proc` that resolves, here to the directory the case runs in: a walk that judged the canonical path would take it for that directory. And a child of `/proc` that does not stand: the judgment of the name stands ahead of the lookup's own answer, so it is refused as a proc entry, by the name alone, and not as a directory that names no entry.
    let linked = Path::new("/proc/self/cwd");
    let proc = Path::new("/proc/kestrike-absent");
    // The premises of the two rows: the link resolves, and to a directory outside `/proc`; the child does not stand.
    let resolved = std::fs::canonicalize(linked).expect("premise: the link of /proc resolves");
    assert!(
        !resolved.starts_with("/proc"),
        "premise: the link of /proc resolves outside /proc: {resolved:?}"
    );
    let unlinked = std::fs::symlink_metadata(proc).map(drop);
    let unlinked = unlinked.map_err(|error| error.kind());
    let no_entry = Err(std::io::ErrorKind::NotFound);
    assert_eq!(
        unlinked, no_entry,
        "premise: the child of /proc does not stand"
    );
    let rows = [
        (
            "a directory that does not stand",
            refused(&absent.join("mappings")),
            MappingsKind::Directory,
            format!("the mappings' directory: {absent:?} names no entry"),
        ),
        (
            "a directory another user can write",
            refused(&open.join("mappings")),
            MappingsKind::Directory,
            format!(
                "the mappings' directory: {open:?} is to be writable by root and this user alone: its mode reads 0777"
            ),
        ),
        (
            "a regular file in the directory's place",
            refused(&plain.join("mappings")),
            MappingsKind::Directory,
            format!("the lock of {plain:?}: Not a directory (os error 20)"),
        ),
        (
            "a link of /proc that resolves",
            refused(&linked.join("mappings")),
            MappingsKind::Proc,
            format!(
                "the mappings' directory: {linked:?} is an entry of a proc file system, which names another directory to another process"
            ),
        ),
        (
            "a child of /proc that does not stand",
            refused(&proc.join("mappings")),
            MappingsKind::Proc,
            format!(
                "the mappings' directory: {proc:?} is an entry of a proc file system, which names another directory to another process"
            ),
        ),
        (
            "a lock's name that links a directory",
            refused(&typed.join("mappings")),
            MappingsKind::LockStep,
            format!("the lock of {typed:?}: permission denied"),
        ),
        (
            "a file another user can write",
            refused(&loose),
            MappingsKind::File,
            format!(
                "{loose:?} is to be a regular file that root or this user owns and no other user can write"
            ),
        ),
        (
            "a file whose one format line names a format this build does not read",
            refused(&other),
            MappingsKind::OtherFormat,
            format!(
                "{other:?}: the file holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; step 9 of RB-wave states the crossing, in which the build that wrote the record releases it"
            ),
        ),
    ];
    hold(&rows);

    // A second holder of the lock, and the standard library's own error of a lock that another open file holds: the case's own open of the lock's file and its own try, on no path of the start.
    let entry = bound.root.join("mappings");
    let holder = OwnerLock::acquire(&bound.root).expect("the case's own directory");
    let second = std::fs::File::open(bound.root.join("bind.lock")).expect("the lock's file");
    let held = second.try_lock().expect_err("a second lock of a held file");
    // The case's own try is refused as a lock that another open file holds, and by no other error: the sentence below is held to those words.
    let contended = matches!(held, std::fs::TryLockError::WouldBlock);
    assert!(contended, "premise: the second lock would block: {held:?}");
    let held = std::io::Error::from(held);
    let locked = refused(&entry);
    drop(holder);
    let sentence = format!("the lock of {:?}: {held}", bound.root);
    holds(&locked, MappingsKind::Lock, &sentence, "a held lock");

    // A read lease of another open on the lock's file, with nobody at the lock: the kernel turns down an open of the file for writing that does not wait, the start's as the case's own. That is a step of the acquisition, ahead of its try of the lock, and no held lock. The lease is asked by the helper the other cases of a lease ask by. Where the host grants none, this row alone fails, by its name, behind the rows below, which need no lease.
    let lock = bound.root.join("bind.lock");
    let leased = std::fs::File::open(&lock).expect("the lock's file");
    let what = "a lock's file under a lease";
    let probed = match crate::lease::granted(&leased, libc::F_RDLCK) {
        Ok(true) => {
            let mut unwaited = std::fs::OpenOptions::new();
            unwaited.write(true).custom_flags(libc::O_NONBLOCK);
            Ok((unwaited.open(&lock), refused(&entry)))
        }
        Ok(false) => Err("the host grants no read lease".to_owned()),
        Err(unasked) => Err(format!("the read lease: {unasked}")),
    };
    // The lease goes back here, ahead of every judgment of what was read under it; a panic above gives it back as it unwinds, since the lease is the open file's.
    drop(leased);
    let ungranted = match probed {
        Ok((unopened, stepped)) => {
            let unopened = unopened.expect_err("an open for writing of a file under a read lease");
            // The case's own open is turned down as one that would wait, and by no other error.
            let unwaited = unopened.kind() == std::io::ErrorKind::WouldBlock;
            assert!(
                unwaited,
                "premise: the open under a lease would block: {unopened}"
            );
            let sentence = format!("the lock of {:?}: {unopened}", bound.root);
            holds(&stepped, MappingsKind::LockStep, &sentence, what);
            None
        }
        Err(ungranted) => Some(ungranted),
    };

    let controller = "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone";
    let alone = Mappings {
        eni: None,
        ..mappings(true)
    };
    let owners = [
        (mappings(true), controller.to_owned()),
        (
            alone,
            format!("{controller}; the inventory records no network interface"),
        ),
    ];
    for (inventory, lines) in owners {
        inventory.write(&entry).expect("the case's own inventory");
        let sentence = format!("{entry:?}: {lines}");
        holds(&refused(&entry), MappingsKind::Role, &sentence, &lines);
    }
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
    assert_eq!(ungranted, None, "{what}: the row was not made");
}

/// A start from `bound`'s configuration on the public start's own path over `scene`'s stages, with `plant` as the defect planted on its polling thread, ahead of its function's claim, and `script` as what the case sets of the scripted host.
fn claimed(
    scene: &Scripted,
    bound: &Bound,
    plant: Option<Plant>,
    script: impl FnOnce(&Script) + Send + 'static,
) -> MappingsRefusal {
    let started = hosted_public_start(bound.config(), scene.latch, move |scripted, _| {
        script(scripted);
        PLANT.set(plant);
        Box::new(|_| {})
    });
    refusal(started)
}

/// Compares, for states in which the public start refuses its mappings at its function's claim, at the mark of the boot or behind its bring-up's check of the host, the refusal with the kind of that state and its whole sentence, with `plant` as the defect planted on each start's polling thread, and gives back the first row that the refusal does not hold. A record written on another instance and one that names another boot, by a well-formed identity or by other text, are `NotCurrent`; a function that does not show the mark its record states is `OtherFunction`; a function on its kernel driver is `Claim`; a host whose boot ID does not read is `HostUnread`; a mark that holds the running boot's ID is `Marked`; and a mark's name that links a directory is `MarkStep`.
fn states_at_and_behind_the_claim_name_their_kinds(plant: Option<Plant>) -> Result<(), Unheld> {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("kinds-claimed");
    let scene = Scripted::new();
    let file = bound.root.join("mappings");
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    // A boot identity of the kernel's form, another than the one the scripted host reads, and a text that is no boot identity: the check compares two texts.
    let mut another = mappings(false);
    another.boot = "8c1f0e7a-2b39-4d56-a4c0-17e9d3b5f682".into();
    let mut earlier = mappings(false);
    earlier.boot = "earlier".into();
    // A record that states a mark the scratch host's function does not show: the scripted claim is the production one over that host.
    let mut exchanged = mappings(false);
    exchanged.marks.eni = Some(crate::bind::InstanceMark::of(u64::MAX));
    let differs = "the boot identity the record names differs from the one this host reads now; this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them";
    let records = [
        (
            "a record of another instance",
            other,
            MappingsKind::NotCurrent,
            format!("the file was written on another instance; {BIND_WRITES}"),
        ),
        (
            "a record of another boot",
            another,
            MappingsKind::NotCurrent,
            differs.to_owned(),
        ),
        (
            "a record whose boot identity is other text",
            earlier,
            MappingsKind::NotCurrent,
            differs.to_owned(),
        ),
        (
            EXCHANGED,
            exchanged,
            MappingsKind::OtherFunction,
            "the record states the inode number of the bound function's directory under /sys/bus/pci/devices, and the function at the recorded address does not show it: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read; the way on is a reboot and a bind behind it, since this start bars every release and bind on this boot".to_owned(),
        ),
    ];
    for (what, inventory, kind, sentence) in records {
        inventory.write(&file).expect("the case's own inventory");
        let refusal = claimed(&scene, &bound, plant, |_| {});
        compared(&refusal, kind, &format!("{file:?}: {sentence}"), what)?;
    }
    let written = mappings(false).write(&file);
    written.expect("the case's own inventory");

    let unbound = claimed(&scene, &bound, plant, |script| {
        script.driver.set(Some("ena"));
    });
    let sentence = format!("{file:?}: Inventory(\"binding\")");
    let what = "a function on its kernel driver";
    compared(&unbound, MappingsKind::Claim, &sentence, what)?;

    let unread = claimed(&scene, &bound, plant, |script| {
        script.plant.set(Some(bringup_tests::Plant::Unidentified));
    });
    let sentence = format!(
        "{file:?}: the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so the file cannot be held to this host and this boot"
    );
    let what = "a host whose boot ID does not read";
    compared(&unread, MappingsKind::HostUnread, &sentence, what)?;

    let mark = bound.root.join(MARK);
    std::fs::write(&mark, BOOT).expect("the case's own directory");
    let marked = claimed(&scene, &bound, plant, |_| {});
    let sentence = format!(
        "{file:?}: {MARK} holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start"
    );
    let what = "a mark of this boot";
    compared(&marked, MappingsKind::Marked, &sentence, what)?;
    std::fs::remove_file(&mark).expect("the case's own mark");

    // A directory at the mark's name: the admission's read of the mark refuses an entry that is no regular file as invalid data, ahead of the entry's bytes, and says nothing of a boot.
    std::fs::create_dir(&mark).expect("the case's own directory");
    let unjudged = claimed(&scene, &bound, plant, |_| {});
    let sentence = format!("{file:?}: {MARK}: read: invalid data");
    let what = "a mark's name that links a directory";
    compared(&unjudged, MappingsKind::MarkStep, &sentence, what)
}

/// States a start meets at its function's claim, at the mark of the boot and behind its bring-up's check of the host are refused under their own kinds, each beside its whole sentence.
///
/// The case rejects a start whose refusals of an inventory name one kind for two states, as one that names every state the check of the running host refuses `NotCurrent`, and one that names a failed read of the mark as a standing mark.
#[cfg_attr(
    miri,
    ignore = "reads /proc/self for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn states_the_start_refuses_at_and_behind_its_claim_name_their_kinds() {
    if let Err(unheld) = states_at_and_behind_the_claim_name_their_kinds(None) {
        unheld.fail();
    }
}

/// The control of `hosted-start-names-the-kind-of-its-refused-mappings-path`: a start whose refusals of an inventory all name the kind of a record that is not current refuses an exchanged function as `NotCurrent`. The control panics with its one text where the comparison gives back the planted mismatch and no other: the row of the exchanged function holds its own whole sentence, unchanged, beside `NotCurrent` in the place of `OtherFunction`. The comparison's answer is a value, and a panic of the case's own body is caught here, so no text that a path, a sentence or a fixture prints reaches the text the control is held to. Every other end is the text below, which holds neither the control's text nor a path nor a sentence: a sentence that differs in that row, with its kind held or beside `NotCurrent`; another kind in that row, as of a check ahead of the claim that refused the start there; a row ahead of it that differs; a body that panics; and a start that holds every row.
#[cfg_attr(
    miri,
    ignore = "reads /proc/self for its scratch base, which Miri's isolation refuses"
)]
#[test]
#[should_panic(expected = "the kind of an exchanged function")]
fn negative_control_a_start_that_names_every_refused_inventory_not_current_misnames_an_exchanged_function()
 {
    let planted =
        || states_at_and_behind_the_claim_name_their_kinds(Some(Plant::EveryInventoryNotCurrent));
    match std::panic::catch_unwind(planted) {
        // The planted mismatch and no other: the row of the exchanged function holds its own whole sentence, unchanged, beside `NotCurrent` in the place of `OtherFunction`. Another kind in that row, as of a check ahead of the claim that refused the start there, is none of it.
        Ok(Err(unheld))
            if unheld.what == EXCHANGED
                && unheld.differs == Differs::Kind
                && unheld.kind == MappingsKind::OtherFunction
                && unheld.refusal.kind() == MappingsKind::NotCurrent
                && unheld.refusal.sentence() == unheld.sentence =>
        {
            panic!("the kind of an exchanged function")
        }
        _ => panic!(
            "the planted start ended otherwise than in the one mismatch the control is held to"
        ),
    }
}

/// The refusal of the walk, from which the start makes its sentence of a refused directory, prints as its sentence prints: under a precision and under a width it is cut and padded as the sentence as a string is.
///
/// The case rejects a refusal that writes its whole sentence whatever its formatter asks.
#[cfg_attr(
    miri,
    ignore = "reads /proc/thread-self for the rule of owner, which Miri's isolation refuses"
)]
#[test]
fn the_walk_s_refusal_prints_as_its_sentence_prints_under_a_width_and_a_precision() {
    let trusted = trust().expect("the case's own thread reads its rule of owner");
    let absent = Path::new("/kestrike-absent");
    let faulted = private(absent, trusted).err();
    let faulted = faulted.expect("a directory that does not stand is refused");
    let sentence = faulted.to_string();
    assert_eq!(sentence, format!("{absent:?} names no entry"));
    assert_eq!(
        format!("{faulted:.19}"),
        format!("{sentence:.19}"),
        "a precision"
    );
    assert_eq!(
        format!("{faulted:>72}"),
        format!("{sentence:>72}"),
        "a width"
    );
}
