//! The kind of a refused mappings path on the public start's own path, over the scripted stages: each state a start refuses its mappings in is matched as a value, beside the sentence that states it.
//!
//! The cases make each state in a directory of their own or over the scripted host, and write each kind and each sentence out here.

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::Ordering;

use super::super::super::bringup_tests::{self, Script, hosted_public_start};
use super::super::super::dataplane_tests::{BOOT, mappings};
use super::super::config::{ConfigError, MappingsKind, MappingsRefusal};
use super::super::runtime::{PLANT, Plant, Runtime, StartError};
use super::{BIND_WRITES, Bound, Scripted};
use crate::bind::fixture::Live;
use crate::bind::{Mappings, OwnerLock};

/// The mark's name in the mappings' directory.
const MARK: &str = "cell-unstopped";

/// The refusal of a start that was refused as the configuration's own under its mappings: the kind and the sentence a caller holds.
fn refusal(started: Result<Runtime, StartError>) -> MappingsRefusal {
    match started.err() {
        Some(StartError::Config(ConfigError::Mappings(refusal))) => refusal,
        other => panic!("refused as the mappings': {other:?}"),
    }
}

/// A directory that holds no `mappings` file and a file of other text are two states of a refused path, and each is refused under a kind of its own: the first as `Unread`, a file that cannot be read, and the second as `Format`, a file that reads and is no inventory of a format this build reads. Both sentences end with the program that writes the file, so a caller that holds the sentence alone tells the two apart by its words.
///
/// The case rejects a start that names one kind for both states, and one that names either state by the other's kind.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_directory_with_no_file_and_a_file_of_other_text_are_refused_under_two_kinds() {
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
    // The system's own words for a file that is not there, read by the case's own open of it.
    let no_file = std::fs::File::open(&file).expect_err("the directory holds no file");
    let absent = refusal(scene.public(config.clone()).0);
    assert_eq!(
        absent.kind(),
        MappingsKind::Unread,
        "a directory with no file"
    );
    assert_eq!(
        absent.sentence(),
        format!("{file:?}: the file cannot be read: {no_file}; {BIND_WRITES}")
    );
    std::fs::write(&file, "no inventory\n").expect("the case's own file");
    let closed = std::fs::set_permissions(&file, Permissions::from_mode(0o600));
    closed.expect("the case's own file");
    let other_text = refusal(scene.public(config).0);
    assert_eq!(
        other_text.kind(),
        MappingsKind::Format,
        "a file of other text"
    );
    assert_eq!(
        other_text.sentence(),
        format!("{file:?}: the file holds no line of a format this build reads; {BIND_WRITES}")
    );
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
}

/// Each state in which the public start refuses its mappings ahead of its function's claim is refused under the kind of that state, beside its sentence: a directory that does not stand and one another user can write, as `Directory`; a path through a proc file system, as `Proc`; a lock that a second holder has, as `Lock`; a file another user can write, as `File`; a record of an earlier build's format, as `OtherFormat`; and an inventory that records a storage controller, beside the interface or alone, as `Role`. The case makes each state in a directory of its own, as the user that runs it.
///
/// The case rejects a start that names one kind for two of these states, as one that names every refusal of the directory's walk `Directory` or every refusal of the read `Format`, and one whose refusal holds the kind of one state and the sentence of another.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_state_the_start_refuses_ahead_of_its_claim_names_its_kind() {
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
    let file = |directory: &Path, text: &str, mode: u32| {
        let written = directory.join("mappings");
        std::fs::write(&written, text).expect("the case's own file");
        let moded = std::fs::set_permissions(&written, Permissions::from_mode(mode));
        moded.expect("the case's own file");
        written
    };

    let absent = bound.root.join("absent");
    let open = directory("open", 0o777);
    let loose = file(&directory("loose", 0o700), "no inventory\n", 0o666);
    let earlier = directory("earlier", 0o700);
    let earlier = file(&earlier, "format=3\nan earlier build's record\n", 0o600);
    // The walk refuses the first path it meets at or below `/proc`, by that path: here the directory as the case names it.
    let proc = Path::new("/proc/self/cwd");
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
            "a path through a proc file system",
            refused(&proc.join("mappings")),
            MappingsKind::Proc,
            format!(
                "the mappings' directory: {proc:?} is an entry of a proc file system, which names another directory to another process"
            ),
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
            "a record of an earlier build's format",
            refused(&earlier),
            MappingsKind::OtherFormat,
            format!(
                "{earlier:?}: the file holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; step 9 of RB-wave states the crossing, in which the build that wrote the record releases it"
            ),
        ),
    ];
    for (what, refusal, kind, sentence) in rows {
        assert_eq!(refusal.kind(), kind, "the kind of {what}");
        assert_eq!(refusal.sentence(), sentence, "the sentence of {what}");
    }

    // The lock's own words for a second holder, read by the case's own second take of it.
    let entry = bound.root.join("mappings");
    let holder = OwnerLock::acquire(&bound.root).expect("the case's own directory");
    let held = OwnerLock::acquire(&bound.root).map(drop);
    let held = held.expect_err("a second take of a held lock");
    let locked = refused(&entry);
    drop(holder);
    assert_eq!(locked.kind(), MappingsKind::Lock, "the kind of a held lock");
    assert_eq!(
        locked.sentence(),
        format!("the lock of {:?}: {held}", bound.root)
    );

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
        let owner = refused(&entry);
        assert_eq!(owner.kind(), MappingsKind::Role, "{lines}");
        assert_eq!(owner.sentence(), format!("{entry:?}: {lines}"));
    }
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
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

/// Asserts, for each state in which the public start refuses its mappings at its function's claim, at the mark of the boot or behind its bring-up's check of the host, that the refusal holds the kind of that state beside its sentence, with `plant` as the defect planted on each start's polling thread. A record written on another instance and one that names another boot are `NotCurrent`; a function that does not show the mark its record states is `OtherFunction`; a function on its kernel driver is `Claim`; a host whose boot ID does not read is `HostUnread`; a mark that holds the running boot's ID is `Marked`; and a mark's name that links no regular file is `MarkStep`.
fn each_state_at_and_behind_the_claim_names_its_kind(plant: Option<Plant>) {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("kinds-claimed");
    let scene = Scripted::new();
    let file = bound.root.join("mappings");
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    let mut earlier = mappings(false);
    earlier.boot = "earlier".into();
    // A record that states a mark the scratch host's function does not show: the scripted claim is the production one over that host.
    let mut exchanged = mappings(false);
    exchanged.marks.eni = Some(crate::bind::InstanceMark::of(u64::MAX));
    let records = [
        (
            "a record of another instance",
            other,
            MappingsKind::NotCurrent,
            format!("the file was written on another instance; {BIND_WRITES}"),
        ),
        (
            "a record of another boot",
            earlier,
            MappingsKind::NotCurrent,
            "the boot identity the record names differs from the one this host reads now; this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them".to_owned(),
        ),
        (
            "an exchanged function",
            exchanged,
            MappingsKind::OtherFunction,
            "the record states the inode number of the bound function's directory under /sys/bus/pci/devices, and the function at the recorded address does not show it: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read; the way on is a reboot and a bind behind it, since this start bars every release and bind on this boot".to_owned(),
        ),
    ];
    for (what, inventory, kind, sentence) in records {
        inventory.write(&file).expect("the case's own inventory");
        let refusal = claimed(&scene, &bound, plant, |_| {});
        assert_eq!(refusal.kind(), kind, "the kind of {what}");
        assert_eq!(refusal.sentence(), format!("{file:?}: {sentence}"));
    }
    let written = mappings(false).write(&file);
    written.expect("the case's own inventory");

    let unbound = claimed(&scene, &bound, plant, |script| {
        script.driver.set(Some("ena"));
    });
    let kernel = "the kind of a function on its kernel driver";
    assert_eq!(unbound.kind(), MappingsKind::Claim, "{kernel}");
    assert_eq!(
        unbound.sentence(),
        format!("{file:?}: Inventory(\"binding\")")
    );

    let unread = claimed(&scene, &bound, plant, |script| {
        script.plant.set(Some(bringup_tests::Plant::Unidentified));
    });
    let host = "the kind of a host whose boot ID does not read";
    assert_eq!(unread.kind(), MappingsKind::HostUnread, "{host}");
    assert_eq!(
        unread.sentence(),
        format!(
            "{file:?}: the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so the file cannot be held to this host and this boot"
        )
    );

    let mark = bound.root.join(MARK);
    std::fs::write(&mark, BOOT).expect("the case's own directory");
    let marked = claimed(&scene, &bound, plant, |_| {});
    assert_eq!(marked.kind(), MappingsKind::Marked, "a mark of this boot");
    assert_eq!(
        marked.sentence(),
        format!(
            "{file:?}: {MARK} holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start"
        )
    );
    std::fs::remove_file(&mark).expect("the case's own mark");

    // No regular file at the mark's name: the admission's read of it fails, which says nothing of a boot.
    std::fs::create_dir(&mark).expect("the case's own directory");
    let unjudged = claimed(&scene, &bound, plant, |_| {});
    let step = "the kind of a mark that does not read";
    assert_eq!(unjudged.kind(), MappingsKind::MarkStep, "{step}");
    let read = format!("{file:?}: {MARK}: read: ");
    assert!(unjudged.sentence().starts_with(&read), "{unjudged}");
    assert!(!unjudged.sentence().contains("reboot"), "{unjudged}");
}

/// The states a start meets at its function's claim, at the mark of the boot and behind its bring-up's check of the host are each refused under their own kind.
///
/// The case rejects a start whose refusals of an inventory name one kind for two states, as one that names every state the check of the running host refuses `NotCurrent`, and one that names a failed read of the mark as a standing mark, which would send an operator to a reboot that corrects nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_state_the_start_refuses_at_and_behind_its_claim_names_its_kind() {
    each_state_at_and_behind_the_claim_names_its_kind(None);
}

/// The control of `hosted-start-names-the-kind-of-its-refused-mappings-path`: a start whose refusals of an inventory all name the kind of a record that is not current refuses an exchanged function as `NotCurrent`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the kind of an exchanged function")]
fn negative_control_a_start_that_names_every_refused_inventory_not_current_misnames_an_exchanged_function()
 {
    each_state_at_and_behind_the_claim_names_its_kind(Some(Plant::EveryInventoryNotCurrent));
}
