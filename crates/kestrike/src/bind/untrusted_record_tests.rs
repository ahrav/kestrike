//! The rule of owner and mode on the mappings files a bind and a release decide from: a release's own
//! record, and each other owner's state directory with the inventory in it. An entry the rule refuses
//! ends the bind or the release with `Untrusted`, which names the entry and the check it failed, ahead
//! of every driver write and every network write. Entries as the tool makes them pass.

use std::fs;
use std::net::Ipv4Addr;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, OPENED, PathFault, Trusted, Untrusted, mappings_path};
use super::binder_tests::{
    bind_beside, bind_eni, kernel_logs, new_binder, observed, private_base, stale_gateway,
    without_effects,
};
use super::fixture::{
    ENI_BDF, FakeKernel, FakeMetadata, Fixture, StandInOverflow, euid, not_run, owner_dir,
};
use super::held_directory::{Misplaced, UNREAD};
use super::lock::{DeviceLock, OverflowUserRefusal, OwnerLock};
use super::mappings::MappingsError;
use super::mappings_tests::sample;
use super::replay_control;

/// Bytes that are no mappings record: a read that decodes them answers with the record's fault.
const NO_RECORD: &[u8] = b"no record\n";

/// A fixture under the binder cases' private base. The walk of another owner's directory judges every
/// ancestor, so a fixture under a sticky directory that others can write is refused at that directory.
fn fixture() -> Fixture {
    Fixture::under(&private_base(), 4096)
}

fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Another owner's state directory `name` of `fixture` as the tool makes one, holding an inventory the
/// tool's writer wrote. The inventory records the fixture's controller and no ENI, so it names no
/// device of a bind of the ENI alone.
fn other_owner(fixture: &Fixture, name: &str) -> PathBuf {
    let dir = fixture.root.join(name);
    owner_dir(&dir, None);
    sample(None).write(&mappings_path(&dir)).unwrap();
    dir
}

/// Arms a change of the record at `name` around the read that follows `phase`, which no look at the
/// name can see. Behind the read's pin of the file, a copy at 0600 takes the name and the pinned file
/// turns writable by others, in that order. The name holds a file at 0600 ahead of `phase`, between
/// `phase` and the pin, and behind the pin; the file the read opened alone reads 0666.
fn widened_behind_the_pin(
    fixture: &Fixture,
    name: &Path,
    phase: &'static str,
) -> replay_control::Ahead {
    let private = fixture.root.join("private-copy");
    fs::copy(name, &private).unwrap();
    set_mode(&private, 0o600);
    let (pinned, name) = (fs::File::open(name).unwrap(), name.to_owned());
    replay_control::ahead_of(phase, move || {
        let widen = Box::new(move || {
            fs::rename(&private, &name).unwrap();
            pinned
                .set_permissions(fs::Permissions::from_mode(0o666))
                .unwrap();
        });
        super::held_directory::PINNED.set(Some(widen));
    })
}

/// A binder of `fixture` whose bind changes the neighbor table at its next hops: the gateway's entry
/// stands stale and the binder holds the gateway's answer, so a bind that resolved its next hops ahead
/// of a refusal would flush the entry and solicit the gateway.
fn binder(fixture: &Fixture) -> Binder<FakeKernel> {
    stale_gateway(fixture);
    let binder = new_binder(fixture);
    let gateway = Ipv4Addr::new(10, 0, 1, 1);
    (binder.kernel.answers.borrow_mut()).insert(gateway, "0a:00:00:00:01:01");
    binder
}

/// [`binder`] with the fixture's ENI bound beside no other owner.
fn bound(fixture: &Fixture) -> Binder<FakeKernel> {
    let binder = binder(fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI binds");
    binder
}

/// The entry and the check of a refusal by the rule, as a case names them.
fn untrusted(path: &Path, fault: PathFault) -> Option<(PathBuf, PathFault)> {
    Some((path.to_owned(), fault))
}

/// The entry and the check of a refusal by the rule, which carries the error of no call: a refusal
/// of an entry that could not be examined is none of a case here.
fn refusal<T>(result: Result<T, BindError>) -> Option<(PathBuf, PathFault)> {
    match result {
        Err(BindError::Untrusted(Untrusted {
            path,
            fault,
            cause: None,
        })) => Some((path, fault)),
        _ => None,
    }
}

/// Whether both locks of a refused bind or release are free again.
fn locks_free(fixture: &Fixture) -> bool {
    DeviceLock::acquire(&fixture.device_locks(), ENI_BDF).is_ok()
        && OwnerLock::acquire(&fixture.state_dir()).is_ok()
}

/// A bind of the ENI by `binder`, which has bound nothing, beside `others`: the bind's answer, with
/// whether the bind left no record, wrote no driver file, changed no neighbor entry, left the ENI on
/// `ena` and freed its locks.
fn tried_bind(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
) -> (Result<(), BindError>, bool) {
    let tried = bind_beside(binder, (false, true), others).map(drop);
    let nothing = without_effects(binder)
        && observed(fixture, ENI_BDF).0.as_deref() == Some("ena")
        && locks_free(fixture);
    (tried, nothing)
}

/// [`tried_bind`] with the consult's refusal for its answer.
fn refused_bind(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
) -> (Option<(PathBuf, PathFault)>, bool) {
    let (tried, nothing) = tried_bind(fixture, binder, others);
    (refusal(tried), nothing)
}

/// A release beside `others` by `binder`, which bound the ENI: the release's answer, with whether the
/// release kept its record byte for byte, reached the kernel with no write, command, solicitation or
/// group open, left the ENI on `vfio-pci` and freed its locks.
fn tried_release(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
) -> (Result<(), BindError>, bool) {
    let own = mappings_path(&binder.state_dir);
    let (record, logs) = (fs::read(&own).unwrap(), kernel_logs(binder));
    let tried = binder.release(others).map(drop);
    let nothing = fs::read(&own).ok().as_deref() == Some(record.as_slice())
        && kernel_logs(binder) == logs
        && observed(fixture, ENI_BDF).0.as_deref() == Some("vfio-pci")
        && locks_free(fixture);
    (tried, nothing)
}

/// [`tried_release`] with the refusal for its answer.
fn refused_release(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
) -> (Option<(PathBuf, PathFault)>, bool) {
    let (tried, nothing) = tried_release(fixture, binder, others);
    (refusal(tried), nothing)
}

/// A release decides which devices to restore, with which addresses and routes, from its mappings file.
/// Where group or others can write that file, another user can have written it, so the release refuses
/// it, names it, and restores nothing. Each of the two write bits refuses alone: 0664 holds the group's
/// and 0602 the others'. The rule comes ahead of the record's decode: a file that others can write and
/// that holds no record refuses by its mode as well, where a release that decoded first would answer
/// with the record's fault.
#[test]
fn a_release_refuses_its_own_mappings_file_that_group_or_others_can_write_with_no_write() {
    for (mode, garbled) in [
        (0o666, false),
        (0o664, false),
        (0o602, false),
        (0o666, true),
    ] {
        let fixture = fixture();
        let binder = bound(&fixture);
        let own = mappings_path(&fixture.state_dir());
        if garbled {
            fs::write(&own, NO_RECORD).unwrap();
        }
        set_mode(&own, mode);
        let (refused, nothing) = refused_release(&fixture, &binder, &[]);
        assert_eq!(
            refused,
            untrusted(&own, PathFault::Writable(mode)),
            "mode {mode:04o}, garbled: {garbled}"
        );
        assert!(nothing, "mode {mode:04o}: the release wrote or moved");
        assert_eq!(mode_of(&own), mode, "the refused file stands as planted");
    }
}

/// A device counts as free only where no other owner's inventory records it. An inventory that group or
/// others can write shows no device as free, since another user can have taken its record of one out: a
/// bind and a release beside it refuse and name the file, where the inventory as it stands records no
/// device of theirs. The rule comes ahead of the inventory's decode: one that others can write and that
/// holds no record refuses by its mode as well.
#[test]
fn a_bind_and_a_release_refuse_beside_another_owner_s_inventory_that_group_or_others_can_write() {
    for (mode, garbled) in [
        (0o666, false),
        (0o664, false),
        (0o602, false),
        (0o666, true),
    ] {
        let fixture = fixture();
        let other = other_owner(&fixture, "owner-2");
        let inventory = mappings_path(&other);
        if garbled {
            fs::write(&inventory, NO_RECORD).unwrap();
        }
        set_mode(&inventory, mode);
        let expected = untrusted(&inventory, PathFault::Writable(mode));
        let (binder, others) = (binder(&fixture), [other]);
        let (refused, nothing) = refused_bind(&fixture, &binder, &others);
        assert_eq!(
            refused, expected,
            "a bind, mode {mode:04o}, garbled: {garbled}"
        );
        assert!(
            nothing,
            "mode {mode:04o}: the bind recorded, wrote or moved"
        );
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI binds");
        let (refused, nothing) = refused_release(&fixture, &binder, &others);
        assert_eq!(
            refused, expected,
            "a release, mode {mode:04o}, garbled: {garbled}"
        );
        assert!(nothing, "mode {mode:04o}: the release wrote or moved");
        assert_eq!(
            mode_of(&inventory),
            mode,
            "the refused file stands as planted"
        );
    }
}

/// In a directory that its group can write, another user can replace the inventory whatever the
/// inventory's own mode is, and in a directory on the way to it another user can replace the directory.
/// The walk judges the listed directory and every entry on the way to it, ahead of any read of the 0600
/// inventory: each inventory here holds no record, and a consult that read it ahead of the walk would
/// answer with the record's fault. It judges a listed path that leads to the binder's own directory too,
/// which the consult then skips: a link that another user can retarget names no directory to skip.
#[test]
fn a_bind_and_a_release_refuse_beside_a_directory_on_a_listed_path_that_its_group_can_write() {
    for row in [
        "the directory",
        "a directory on the way",
        "a link to the binder's own directory",
    ] {
        let fixture = fixture();
        let shared = fixture.root.join("shared");
        let (listed, widened) = match row {
            "the directory" => {
                let other = other_owner(&fixture, "owner-2");
                (other.clone(), other)
            }
            "a directory on the way" => (other_owner(&fixture, "shared/owner-2"), shared),
            _ => {
                owner_dir(&shared, None);
                owner_dir(&fixture.state_dir(), None);
                symlink(fixture.state_dir(), shared.join("own")).unwrap();
                (shared.join("own"), shared)
            }
        };
        set_mode(&widened, 0o770);
        if row != "a link to the binder's own directory" {
            fs::write(mappings_path(&listed), NO_RECORD).unwrap();
        }
        let expected = untrusted(&widened, PathFault::Writable(0o770));
        let (binder, others) = (binder(&fixture), [listed]);
        let (refused, nothing) = refused_bind(&fixture, &binder, &others);
        assert_eq!(refused, expected, "a bind beside {row}");
        assert!(nothing, "{row}: the bind recorded, wrote or moved");
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI binds");
        let (refused, nothing) = refused_release(&fixture, &binder, &others);
        assert_eq!(refused, expected, "a release beside {row}");
        assert!(nothing, "{row}: the release wrote or moved");
    }
}

/// The consult skips or reads the directory its walk judged, and no other resolution of the listed
/// path. A listed link leads to the binder's own directory when the consult opens it, and to another
/// owner's directory, whose inventory records the ENI, when the walk reaches it. A consult that judged
/// one resolution of the path and skipped by the other would pass over that owner's record and go on.
/// The consult refuses the path as one that names another directory, for a bind and for a release.
#[test]
fn a_consult_refuses_a_listed_path_that_its_walk_resolved_to_another_directory() {
    for (call, phase) in [
        ("a bind", "consultRecords"),
        ("a release", "releaseConsult"),
    ] {
        let fixture = fixture();
        let first = bound(&fixture);
        let record = fs::read(mappings_path(&fixture.state_dir())).unwrap();
        let (peer, links) = (fixture.root.join("owner-2"), fixture.root.join("links"));
        owner_dir(&peer, Some(&record));
        for dir in [&links, &fixture.state_dir()] {
            owner_dir(dir, None);
        }
        let (listed, next) = (links.join("listed"), links.join("next"));
        symlink(fixture.state_dir(), &listed).unwrap();
        symlink(&peer, &next).unwrap();
        let binder = match call {
            "a bind" => {
                first.release(&[]).expect("premise: the ENI back on ena");
                binder(&fixture)
            }
            _ => first,
        };
        let retargeted = listed.clone();
        let ahead = replay_control::ahead_of(phase, move || {
            let mut entries = Some((next, retargeted));
            OPENED.set(Some(Box::new(move |_: &Path| {
                if let Some((next, listed)) = entries.take() {
                    fs::rename(next, listed).unwrap();
                }
            })));
        });
        let others = [listed.clone()];
        let (tried, nothing) = match call {
            "a bind" => tried_bind(&fixture, &binder, &others),
            _ => tried_release(&fixture, &binder, &others),
        };
        drop(ahead);
        OPENED.set(None);
        assert_eq!(
            fs::read_link(&listed).unwrap(),
            peer,
            "premise, {call}: the walk met the link at the other owner's directory"
        );
        assert!(
            matches!(
                tried,
                Err(BindError::Mappings(MappingsError::Format(
                    "state directory"
                )))
            ),
            "{call}: {tried:?}"
        );
        assert!(nothing, "{call} recorded, wrote or moved");
    }
}

/// A record stands on its directory's mount. A file mounted at the record's name answers for its own
/// owner and mode and supplies its own bytes, so the consult and the release pin the record through the
/// held directory's comparison of the two mounts and refuse a record whose mount they cannot hold to
/// the directory's. The comparison's stand-in fails once at each read. A reader that pinned the record
/// with no look at its mount would leave the stand-in unread and go on.
#[test]
fn a_consult_and_a_release_read_a_record_on_its_directory_s_mount_alone() {
    let misplaced = |tried: &Result<(), BindError>| match tried {
        Err(BindError::Mappings(MappingsError::Io(error))) => {
            matches!(Misplaced::of(error), Some(Misplaced::Unread(..)))
        }
        _ => false,
    };
    let unread = |phase| replay_control::ahead_of(phase, || UNREAD.set(Some(libc::EIO)));
    for (row, phase, beside, bound_first) in [
        ("the consult of a bind", "consultRead", true, false),
        ("the consult of a release", "consultRead", true, true),
        ("a release's own record", "readRecord", false, true),
    ] {
        let fixture = fixture();
        let others: Vec<PathBuf> = (beside.then(|| other_owner(&fixture, "owner-2")))
            .into_iter()
            .collect();
        let binder = match bound_first {
            true => bound(&fixture),
            false => binder(&fixture),
        };
        let ahead = unread(phase);
        let (tried, nothing) = match bound_first {
            true => tried_release(&fixture, &binder, &others),
            false => tried_bind(&fixture, &binder, &others),
        };
        drop(ahead);
        assert_eq!(UNREAD.take(), None, "{row}: the read met the stand-in");
        assert!(misplaced(&tried), "{row}: {tried:?}");
        assert!(nothing, "{row} recorded, wrote or moved");
    }
}

/// The rule judges the file the read opened, and no look at its name. The name holds a file at 0600
/// through the whole call: when the consult first looks at another owner's inventory, when the release
/// takes its lock, at the read's own pin and behind it. Behind the pin a copy at 0600 takes the name
/// and the pinned file alone turns writable by others, so the read opens a file that others can write
/// under a name that never shows one. A rule that judged a look at the name, ahead of the read, at its
/// pin or behind it, would admit the record; the rule on the opened file refuses it.
#[test]
fn the_rule_judges_the_file_the_read_opened_and_no_look_at_its_name() {
    let copy = |fixture: &Fixture| fixture.root.join("private-copy").exists();
    let fixture = fixture();
    let other = other_owner(&fixture, "owner-2");
    let inventory = mappings_path(&other);
    let binder = binder(&fixture);
    let widened = widened_behind_the_pin(&fixture, &inventory, "consultRead");
    let (refused, nothing) = refused_bind(&fixture, &binder, std::slice::from_ref(&other));
    drop(widened);
    assert_eq!(
        refused,
        untrusted(&inventory, PathFault::Writable(0o666)),
        "the consult"
    );
    assert!(nothing, "the bind recorded, wrote or moved");
    assert_eq!(
        (copy(&fixture), mode_of(&inventory)),
        (false, 0o600),
        "premise: the copy at 0600 took the inventory's name behind the pin"
    );

    let fixture = self::fixture();
    let binder = bound(&fixture);
    let own = mappings_path(&fixture.state_dir());
    let widened = widened_behind_the_pin(&fixture, &own, "readRecord");
    let (refused, nothing) = refused_release(&fixture, &binder, &[]);
    drop(widened);
    assert_eq!(
        refused,
        untrusted(&own, PathFault::Writable(0o666)),
        "the release"
    );
    assert!(nothing, "the release wrote or moved");
    assert_eq!(
        (copy(&fixture), mode_of(&own)),
        (false, 0o600),
        "premise: the copy at 0600 took the record's name behind the pin"
    );
}

/// The consult decides from the bytes of the file its read pinned. Another owner's inventory at 0600
/// records the ENI when the read pins it, and behind the pin an inventory at 0600 that records no ENI
/// takes the name. Both files pass the rule, so the bytes alone decide: the consult refuses with the
/// other owner, for a bind and for a release. A consult that judged the pinned file and decoded a second
/// open of the name would read the inventory without the ENI and go on.
#[test]
fn a_consult_decides_from_the_bytes_of_the_inventory_its_read_pinned() {
    for call in ["a bind", "a release"] {
        let fixture = fixture();
        let first = bound(&fixture);
        let record = fs::read(mappings_path(&fixture.state_dir())).unwrap();
        let peer = fixture.root.join("owner-2");
        owner_dir(&peer, Some(&record));
        let quiet = mappings_path(&other_owner(&fixture, "quiet"));
        set_mode(&quiet, 0o600);
        let unclaimed = fs::read(&quiet).unwrap();
        let binder = match call {
            "a bind" => {
                first.release(&[]).expect("premise: the ENI back on ena");
                binder(&fixture)
            }
            _ => first,
        };
        let inventory = mappings_path(&peer);
        let name = inventory.clone();
        let ahead = replay_control::ahead_of("consultRead", move || {
            let replace = Box::new(move || fs::rename(&quiet, &name).unwrap());
            super::held_directory::PINNED.set(Some(replace));
        });
        let others = [peer.clone()];
        let (tried, nothing) = match call {
            "a bind" => tried_bind(&fixture, &binder, &others),
            _ => tried_release(&fixture, &binder, &others),
        };
        drop(ahead);
        assert_eq!(
            (fs::read(&inventory).unwrap(), mode_of(&inventory)),
            (unclaimed, 0o600),
            "premise, {call}: the inventory without the ENI took the name behind the pin"
        );
        assert!(
            matches!(
                &tried,
                Err(BindError::OtherOwner { bdf, state_dir, .. }) if bdf == ENI_BDF && *state_dir == peer
            ),
            "{call}: {tried:?}"
        );
        assert!(nothing, "{call} recorded, wrote or moved");
    }
}

/// A release reads the overflow user ID for its rule behind the owner lock, which read the same file
/// first. A read that fails there ends the release as the lock's own read does, with `Lock` and the
/// file's refusal, ahead of the record's read. Returned as an unreadable record it would send an
/// operator to the record. The record here holds no record at 0600, so a release that reached it would
/// answer with the record's fault and reach no device lock, whose read of the same file fails alike.
#[test]
fn a_release_whose_rule_cannot_read_the_overflow_user_id_refuses_as_its_lock_does() {
    let fixture = fixture();
    let binder = bound(&fixture);
    let own = mappings_path(&fixture.state_dir());
    fs::write(&own, NO_RECORD).unwrap();
    assert_eq!(mode_of(&own), 0o600, "premise: the rule admits the file");
    let (record, logs) = (fs::read(&own).unwrap(), kernel_logs(&binder));
    let _overflow = StandInOverflow::holding(&fixture.root, &format!("{}\n", u32::MAX));
    let file = fixture.root.join("overflowuid");
    let ahead = replay_control::ahead_of("ownerLockHeld", move || {
        fs::write(file, "no user ID\n").unwrap();
    });
    let released = binder.release(&[]);
    drop(ahead);
    assert!(
        matches!(&released, Err(BindError::Lock(error)) if OverflowUserRefusal::of(error).is_some()),
        "{released:?}"
    );
    assert_eq!(fs::read(&own).unwrap(), record, "the record is kept");
    assert_eq!(kernel_logs(&binder), logs);
}

/// The rule refuses an entry of any user other than root and the binder's, whatever the entry's mode. A
/// binder given another user than the one that owns the case's entries refuses another owner's 0700
/// directory at its consult, and its own 0600 record at a release, by their owner. The record is one a
/// binder of the case's own user wrote, since the stranger's bind refuses its own writer. Root owns what
/// it makes and is always trusted, so the case needs another user.
#[test]
fn a_consult_and_a_release_refuse_an_entry_of_a_user_the_rule_does_not_trust() {
    let user = euid();
    if user == 0 {
        not_run("root owns every entry the case makes, and the rule trusts root");
        return;
    }
    let fixture = fixture();
    let other = other_owner(&fixture, "owner-2");
    let stranger = Binder {
        owner: user + 1,
        ..binder(&fixture)
    };
    let (refused, nothing) = refused_bind(&fixture, &stranger, std::slice::from_ref(&other));
    assert_eq!(
        refused,
        untrusted(&other, PathFault::Owner(user)),
        "another owner's directory"
    );
    assert!(nothing, "the bind recorded, wrote or moved");
    bind_eni(&binder(&fixture), None, &FakeMetadata::new()).expect("premise: the ENI binds");
    let (refused, nothing) = refused_release(&fixture, &stranger, &[]);
    assert_eq!(
        refused,
        untrusted(&mappings_path(&fixture.state_dir()), PathFault::Owner(user)),
        "the release's own record"
    );
    assert!(nothing, "the release wrote or moved");
}

/// A bind writes its record as the calling thread's user, and the binder's own release reads that
/// record under the rule. A binder given another user than the one that runs the case would move the
/// ENI under a record its release refuses, with no way back through the same binder. The bind refuses
/// first, behind its consult, with its own record's path and the user that would write it, ahead of its
/// record, of every neighbor change and of every driver write. A bind that judged the other owners alone
/// would go on and bind. Root is always trusted, so the case needs another user.
#[test]
fn a_bind_refuses_where_the_rule_does_not_trust_the_user_that_writes_its_record() {
    let user = euid();
    if user == 0 {
        not_run("root writes every record the case makes, and the rule trusts root");
        return;
    }
    let fixture = fixture();
    let stranger = Binder {
        owner: user + 1,
        ..binder(&fixture)
    };
    let own = mappings_path(&fixture.state_dir());
    let (refused, nothing) = refused_bind(&fixture, &stranger, &[]);
    assert_eq!(
        refused,
        untrusted(&own, PathFault::Owner(user)),
        "a bind beside no other owner"
    );
    assert!(nothing, "the bind recorded, wrote or moved");
    bind_eni(&binder(&fixture), None, &FakeMetadata::new())
        .expect("the control: a binder given the user that runs the case binds");
}

/// The rule on one file's metadata, half by half. The mode half reads the two write bits of group and
/// others and no other bit. The owner half comes first and trusts the user the rule was read for, never
/// the overflow user, which an unmapped owner reads as. A link's own mode is 0777, so the rule refuses a
/// link's metadata, where the walk of a directory's path passes a link by its owner.
#[test]
fn the_rule_admits_an_entry_of_a_trusted_owner_that_neither_group_nor_others_can_write() {
    let fixture = fixture();
    let (file, link) = (
        fixture.root.join("judged"),
        fixture.root.join("judged-link"),
    );
    fs::write(&file, b"judged").unwrap();
    symlink(&file, &link).unwrap();
    let user = euid();
    let judged = |trusted: Trusted, mode| {
        set_mode(&file, mode);
        trusted.admits_entry(&fs::metadata(&file).unwrap())
    };
    let trusted = Trusted::read(user).unwrap();
    for mode in [0o600, 0o644, 0o400, 0o755, 0o640, 0o604] {
        assert_eq!(judged(trusted, mode), Ok(()), "mode {mode:04o}");
    }
    for mode in [0o666, 0o664, 0o602, 0o620, 0o622] {
        let writable = Err(PathFault::Writable(mode));
        assert_eq!(judged(trusted, mode), writable, "mode {mode:04o}");
    }
    assert_eq!(
        trusted.admits_entry(&fs::symlink_metadata(&link).unwrap()),
        Err(PathFault::Writable(0o777)),
        "a link's own metadata"
    );
    if user != 0 {
        let stranger = Trusted::read(user + 1).unwrap();
        for mode in [0o600, 0o666] {
            let owner = Err(PathFault::Owner(user));
            assert_eq!(judged(stranger, mode), owner, "mode {mode:04o}");
        }
    }
    let _overflow = StandInOverflow::holding(&fixture.root, &format!("{user}\n"));
    let unmapped = Trusted::read(user).unwrap();
    assert_eq!(
        judged(unmapped, 0o600),
        Err(PathFault::Overflow(user)),
        "an owner that reads as the overflow user"
    );
}

/// The controls: nothing a conforming host holds is refused. A bind passes its consult beside another
/// owner's directory at 0700 with its inventory at 0600, beside one that holds no inventory, and beside
/// a link to its own directory in a directory at 0700. It then resolves its next hops, which shows the
/// refusing cases that a bind past its consult changes the neighbor table, and writes its own record at
/// 0600. The release reads that record and passes the same consult.
#[test]
fn a_bind_a_consult_and_a_release_pass_over_entries_as_the_tool_makes_them() {
    let fixture = fixture();
    let recorded = other_owner(&fixture, "owner-2");
    let (quiet, links) = (fixture.root.join("owner-3"), fixture.root.join("links"));
    for dir in [&quiet, &links, &fixture.state_dir()] {
        owner_dir(dir, None);
    }
    symlink(fixture.state_dir(), links.join("own")).unwrap();
    assert_eq!(
        (mode_of(&recorded), mode_of(&mappings_path(&recorded))),
        (0o700, 0o600),
        "premise: another owner's directory and inventory as the tool makes them"
    );
    let (binder, others) = (binder(&fixture), [recorded, quiet, links.join("own")]);
    bind_beside(&binder, (false, true), &others).expect("a bind beside the other owners");
    let flushed = (binder.kernel.runs.borrow().iter()).any(|run| run.contains("neigh flush"));
    assert!(
        flushed && !binder.kernel.solicits.borrow().is_empty(),
        "the bind behind its consult flushed the stale gateway and solicited it"
    );
    let own = mappings_path(&fixture.state_dir());
    assert_eq!(mode_of(&own), 0o600, "the record as the bind writes it");
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("vfio-pci"));
    binder
        .release(&others)
        .expect("a release beside the other owners");
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    assert!(!own.exists(), "the release removed its record");
}
