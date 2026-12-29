//! What a read under the rule of owner and mode judges and what it decodes (`Trusted::ruled` in
//! `binder.rs`): the rule stands ahead of the record's decode, it judges the file the read opened and no
//! look at the record's name, and the consult decides from the bytes of the file it judged. Each case
//! binds the ENI alone, so it runs on a host without the capability that the in-use walk of a controller
//! needs.

use std::fs;
use std::net::Ipv4Addr;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, Unruled, mappings_path};
use super::binder_tests::{
    bind_beside, bind_eni, kernel_logs, new_binder, observed, stale_gateway, without_effects,
};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture, euid, owner_dir};
use super::lock::{DeviceLock, OwnerLock};
use super::mappings::MappingsError;
use super::mappings_tests::sample;
use super::replay_control;

/// Bytes that are no mappings record: a read that decodes them answers with the record's fault.
const NO_RECORD: &[u8] = b"no record\n";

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

/// The rule's refusal of the file at `path`, which the case's own user owns, at `mode`.
fn unruled(path: &Path, mode: u32) -> Option<Unruled> {
    let (path, owner) = (path.to_owned(), euid());
    Some(Unruled { path, owner, mode })
}

/// The rule's refusal that `result` carries, where it carries one.
fn refusal<T>(result: &Result<T, BindError>) -> Option<Unruled> {
    match result {
        Err(BindError::Mappings(MappingsError::Io(error))) => Unruled::of(error).cloned(),
        _ => None,
    }
}

/// Whether `result` is the fault of a record that was read and did not decode.
fn undecoded<T>(result: &Result<T, BindError>) -> bool {
    matches!(result, Err(BindError::Mappings(fault)) if !matches!(fault, MappingsError::Io(_)))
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

/// The rule comes ahead of the record's decode. A release's own record that others can write and that
/// holds no record refuses by its owner and mode, with nothing restored; the same bytes at 0600 answer
/// with the record's fault. A release that decoded first would answer both with the record's fault.
#[test]
fn a_release_refuses_its_record_that_others_can_write_ahead_of_its_decode() {
    let fixture = Fixture::new(4096);
    let binder = bound(&fixture);
    let own = mappings_path(&fixture.state_dir());
    let record = fs::read(&own).unwrap();
    fs::write(&own, NO_RECORD).unwrap();
    set_mode(&own, 0o666);
    let (tried, nothing) = tried_release(&fixture, &binder, &[]);
    assert_eq!(refusal(&tried), unruled(&own, 0o666), "{tried:?}");
    assert!(nothing, "the release wrote or moved");
    assert_eq!(mode_of(&own), 0o666, "the refused file stands as planted");
    set_mode(&own, 0o600);
    let (tried, nothing) = tried_release(&fixture, &binder, &[]);
    assert!(undecoded(&tried), "the same bytes at 0600: {tried:?}");
    assert!(nothing, "the release wrote or moved");
    fs::write(&own, record).unwrap();
    binder.release(&[]).expect("the record the bind wrote");
}

/// The consult's read holds the same order. Another owner's inventory that others can write and that
/// holds no record refuses a bind and a release beside it by its owner and mode; the same bytes at 0600
/// answer with the record's fault.
#[test]
fn a_consult_refuses_an_inventory_that_others_can_write_ahead_of_its_decode() {
    let fixture = Fixture::new(4096);
    let other = other_owner(&fixture, "owner-2");
    let inventory = mappings_path(&other);
    fs::write(&inventory, NO_RECORD).unwrap();
    let (binder, others) = (binder(&fixture), [other]);
    for (call, bound) in [("a bind", false), ("a release", true)] {
        if bound {
            bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI binds");
        }
        let tried = |fixture: &Fixture| match bound {
            false => tried_bind(fixture, &binder, &others),
            true => tried_release(fixture, &binder, &others),
        };
        set_mode(&inventory, 0o666);
        let (answer, nothing) = tried(&fixture);
        assert_eq!(
            refusal(&answer),
            unruled(&inventory, 0o666),
            "{call}: {answer:?}"
        );
        assert!(nothing, "{call} recorded, wrote or moved");
        assert_eq!(mode_of(&inventory), 0o666, "the refused file stands");
        set_mode(&inventory, 0o600);
        let (answer, nothing) = tried(&fixture);
        assert!(
            undecoded(&answer),
            "{call}, the same bytes at 0600: {answer:?}"
        );
        assert!(nothing, "{call} recorded, wrote or moved");
    }
}

/// The rule judges the file the read opened and no look at the record's name. The name holds a file at
/// 0600 through the whole call: when the consult first looks at another owner's inventory, when the
/// release takes its lock, at the read's own pin and behind it. Behind the pin a copy at 0600 takes the
/// name and the pinned file alone turns writable by others, so the read opens a file that others can
/// write under a name that never shows one. A rule that judged a look at the name, ahead of the read, at
/// its pin or behind it, would admit the record; the rule on the opened file refuses it.
#[test]
fn the_rule_judges_the_file_the_read_opened_and_no_look_at_its_name() {
    let copy = |fixture: &Fixture| fixture.root.join("private-copy").exists();
    let fixture = Fixture::new(4096);
    let other = other_owner(&fixture, "owner-2");
    let inventory = mappings_path(&other);
    let binder = binder(&fixture);
    let widened = widened_behind_the_pin(&fixture, &inventory, "consultRead");
    let (tried, nothing) = tried_bind(&fixture, &binder, std::slice::from_ref(&other));
    drop(widened);
    assert_eq!(
        refusal(&tried),
        unruled(&inventory, 0o666),
        "the consult: {tried:?}"
    );
    assert!(nothing, "the bind recorded, wrote or moved");
    assert_eq!(
        (copy(&fixture), mode_of(&inventory)),
        (false, 0o600),
        "premise: the copy at 0600 took the inventory's name behind the pin"
    );

    let fixture = Fixture::new(4096);
    let binder = bound(&fixture);
    let own = mappings_path(&fixture.state_dir());
    let widened = widened_behind_the_pin(&fixture, &own, "readRecord");
    let (tried, nothing) = tried_release(&fixture, &binder, &[]);
    drop(widened);
    assert_eq!(
        refusal(&tried),
        unruled(&own, 0o666),
        "the release: {tried:?}"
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
        let fixture = Fixture::new(4096);
        let first = bound(&fixture);
        let record = fs::read(mappings_path(&fixture.state_dir())).unwrap();
        let peer = fixture.root.join("owner-2");
        owner_dir(&peer, Some(&record));
        let quiet = mappings_path(&other_owner(&fixture, "quiet"));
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

/// The controls: nothing a conforming host holds is refused. A bind passes its consult beside another
/// owner's directory at 0700 with its inventory at 0600, beside one that holds no inventory, and beside
/// a link to its own directory. It then resolves its next hops, which shows the refusing cases that a
/// bind past its consult changes the neighbor table, and writes its own record at 0600. The release
/// reads that record and passes the same consult.
#[test]
fn a_bind_a_consult_and_a_release_pass_over_entries_as_the_tool_makes_them() {
    let fixture = Fixture::new(4096);
    let recorded = other_owner(&fixture, "owner-2");
    let (quiet, links) = (fixture.root.join("owner-3"), fixture.root.join("links"));
    for dir in [&quiet, &links] {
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
