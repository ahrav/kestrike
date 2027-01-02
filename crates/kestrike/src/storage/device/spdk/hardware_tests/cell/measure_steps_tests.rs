//! The `measure` tests use stand-ins to exercise admission, tenure hand-off, release decisions, and record sealing.

use std::cell::Cell;
use std::fs::File;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::binding::{Check, Host, OwnerLock, Record};
use super::commands_tests::listed as entries;
use super::device::state_of;
use super::inputs::{Inputs, USAGE};
use super::measure::{
    Admitted, Advance, Claim, Device, Standing, Stopped, Unclaimed, Untenured, admit, admit_by,
    admitted, admitted_by, advanced, aside_unjudged, attribute_within, awaited, begun, carried,
    claim_kind, claimed, cleared, closed, collides, concluded, custody_begun, custody_ended,
    device as probed, device_started, finished, handed_back, load_of, mark, mark_written, marked,
    node_entry, node_serial, outside_run, persisted, persisted_by, pinned, placed, published,
    published_admitted, read_label, read_within, released_then, retired, reused_under, runnable,
    sealed, sealed_by, settled, shed, shown_attribute, staged, stale_step, stopped,
};
use super::measure::{Place, Refusal};
use super::measure_tests::{
    Quoted, cell_checked, clock, inputs, on_low_cpus, provenance, released, sh, shell_in,
    shell_word, stand_in, whole, with_shell,
};
use super::owner::{MARKED, RECORDS_REFUSED, Refused, UNANSWERED, redrawn};
use super::owner_tests::Scratch;
use super::phases_tests::{SAMPLES, TAPE};
use super::record::{Binding, RECORD, Unjudged, ended, identity};
use super::state;
use super::tape::Tape;
use super::tools::{TAPE as STAGED, sha256_of, sha256_through, taped, tool};

const SHORT: &str = "KESTRIKE_CELL_BYTES: 1073741824: at least 4096 bytes below the device's size, 1073745919 bytes";

fn unpinned(inputs: &Inputs) -> Option<String> {
    let rule = "a regular file with an execute bit that the command opens";
    let tools = inputs.tools.display();
    Some(format!("KESTRIKE_CELL_TOOLS: {tools}: {rule}"))
}

fn kept(name: &str, path: &Path) -> Option<String> {
    super::inputs_tests::kept(name, path.to_str().unwrap())
}

fn unread(name: &str, path: &Path) -> Option<String> {
    super::inputs_tests::unread(name, path.to_str().unwrap(), "InvalidData")
}

fn owner(dir: &Path) -> u32 {
    std::fs::metadata(dir).unwrap().uid()
}

fn device(inputs: &Inputs, step: Binding) -> Device {
    Device {
        serial: "vol0abc".to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: inputs.bytes + 4096,
        step,
        bound: None,
        resolved: None,
        boot: super::binding::BOOT.to_owned(),
    }
}

pub(crate) fn made_host(root: &Path, instance: &str, boot: &str) -> Host {
    let host = Host::rooted(root, instance, boot);
    std::fs::create_dir_all(host.sys().join("block")).unwrap();
    host
}

/// A start's probe carries a mark of the running boot to the owner's read: under it the probe answers the reuse of the standing binding as it does with no mark, the mark is the same entry with the same bytes behind it, and the probe of every other command still refuses. Another boot's mark is no mark to it, and a malformed one refuses by its standing line.
#[test]
fn a_start_s_probe_carries_a_mark_of_this_boot_over_a_reusable_binding_and_leaves_it_standing() {
    use std::os::unix::fs::MetadataExt;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = OwnerLock::acquire(&state).unwrap();
    let (nvme, _) = mappings.standing(super::binding::Check::Current).unwrap();
    super::binding_tests::on_driver(&host, nvme.bdf(), "vfio-pci");
    let started = || device_started(&inputs.base(), &host, &lock);
    let unmarked = started().unwrap();
    assert_eq!(unmarked.step, Binding::Reuse);
    assert_eq!(unmarked.bound, Some(nvme));
    mark(&state, pair.1).unwrap();
    let entry = state.join("cell-unstopped");
    let stood = std::fs::metadata(&entry).unwrap().ino();
    assert_eq!(started(), Ok(unmarked), "under a mark of this boot");
    assert_eq!(std::fs::read(&entry).ok(), Some(pair.1.as_bytes().to_vec()));
    assert_eq!(std::fs::metadata(&entry).unwrap().ino(), stood, "the entry");
    let standing = probed(&inputs.base(), &host, &lock).unwrap_err();
    let unproven =
        "a driver's stop was unproven in this boot: reboot the host before the next bind";
    assert_eq!(standing, unproven, "the probe of every other command");
    let stale = carried(&state, LATER);
    assert_eq!(stale, Ok(None), "another boot's mark");
    std::fs::write(&entry, "a mark of no boot").unwrap();
    let malformed = started().unwrap_err();
    assert!(malformed.contains("holds no boot's id"), "{malformed}");
}

/// Under a mark of the running boot a start goes on with the reuse of the standing binding alone: each other step is refused by the mark's standing line, and with no such mark every step passes.
#[test]
fn the_rule_under_a_mark_of_this_boot_refuses_every_step_but_the_reuse_by_the_mark_s_line() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let line = "a driver's stop was unproven in this boot: reboot the host before the next bind";
    for step in [Binding::Bind, Binding::RemoveThenBind, Binding::Refuse] {
        let under = reused_under(Some(line.to_owned()), device(&inputs, step));
        assert_eq!(under, Err(line.to_owned()), "{step:?} under the mark");
        let free = reused_under(None, device(&inputs, step));
        assert_eq!(free, Ok(device(&inputs, step)), "{step:?} with no mark");
    }
    let reuse = reused_under(Some(line.to_owned()), device(&inputs, Binding::Reuse));
    assert_eq!(reuse, Ok(device(&inputs, Binding::Reuse)));
}

/// The well-formed id of a later boot than the sample record's.
const LATER: &str = "7a3b0c2d-0000-4000-8000-000000000002";

#[test]
fn a_reuse_is_refused_beside_a_live_node_of_its_name_or_an_unproven_stop_of_this_boot() {
    let mut quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = OwnerLock::acquire(&state).unwrap();
    let (nvme, _) = mappings.standing(super::binding::Check::Current).unwrap();
    let driver = super::binding_tests::on_driver(&host, nvme.bdf(), "nvme");
    let driver = driver.with_file_name("driver");
    let renumbered = probed(&inputs.base(), &host, &lock).unwrap_err();
    let off = format!(
        "the recorded controller {} is off vfio-pci beside the bound volume",
        nvme.bdf()
    );
    assert_eq!(renumbered, off);
    std::fs::remove_file(&driver).unwrap();
    assert_eq!(probed(&inputs.base(), &host, &lock), Err(off));
    std::fs::create_dir_all(host.sys().join("bus/pci/drivers/vfio-pci")).unwrap();
    symlink("../../../../bus/pci/drivers/vfio-pci", &driver).unwrap();
    let reused = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(reused.step, Binding::Reuse);
    assert_eq!(
        (reused.serial.as_str(), reused.size),
        (nvme.serial(), nvme.capacity())
    );
    assert_eq!(reused.bound, Some(nvme));
    assert_eq!(reused.boot, pair.1);

    let node = host.sys().join("block/nvme1n1");
    std::fs::create_dir_all(&node).unwrap();
    let live = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(live.contains("a live node"), "{live}");
    std::fs::remove_dir(&node).unwrap();
    let listing = host.sys().join("block");
    std::fs::remove_dir(&listing).unwrap();
    std::fs::write(&listing, "an entry that is no directory").unwrap();
    let unread = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(unread.contains("NotADirectory"), "{unread}");
    std::fs::remove_file(&listing).unwrap();
    let unlisted = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert_eq!(unlisted, "the block listing: NotFound");
    symlink(host.sys().join("devices"), &listing).unwrap();
    let linked = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(linked.starts_with("the block listing: "), "{linked}");
    std::fs::remove_file(&listing).unwrap();
    std::fs::create_dir(&listing).unwrap();

    mark(&state, pair.1).unwrap();
    let unstopped = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(
        unstopped.contains("reboot the host before the next bind"),
        "{unstopped}"
    );
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    let upper = "6F2A9A1C-0000-4000-8000-000000000001";
    for malformed in [
        "",
        "6f2a9a1c",
        "not a boot's id of thirty-six bytes.",
        upper,
    ] {
        std::fs::write(state.join("cell-unstopped"), malformed).unwrap();
        let kept = marked(&state, later).unwrap_err();
        assert!(
            kept.contains("reboot the host before the next bind"),
            "{kept}"
        );
        assert!(state.join("cell-unstopped").exists());
    }
    mark(&state, pair.1).unwrap();
    assert_eq!(marked(&state, later), Ok(()));
    assert!(state.join("cell-unstopped").exists());
    assert_eq!(retired(&state, later), Ok(()));
    assert!(!state.join("cell-unstopped").exists());
    assert_eq!(
        probed(&inputs.base(), &host, &lock).unwrap().step,
        Binding::Reuse
    );
    drop(lock);

    std::fs::create_dir_all(&node).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let user = owner(&state);
    let two = freed(|| {
        admit(&inputs.base(), user, |lock| {
            probed(&inputs.base(), &host, lock)
        })
    });
    let two = two.err().unwrap();
    assert!(
        two.starts_with("KESTRIKE_CELL_DEVICE: ") && two.contains("a live node"),
        "{two}"
    );
    assert!(!state.join("cell-identity").exists());
    let path = super::binding::mappings_path(&state);
    assert!(path.exists());

    let lock =
        freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned())).unwrap();
    let aside = scratch.path().join("mappings-aside");
    std::fs::rename(&path, &aside).unwrap();
    symlink(&aside, &path).unwrap();
    let linked = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(linked.starts_with("the mappings file: "), "{linked}");
    std::fs::remove_file(&path).unwrap();
    let mut mkfifo = std::process::Command::new("mkfifo");
    let pipe = std::process::Stdio::piped;
    let made = super::binding::spawned(
        &mut quiet,
        mkfifo
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stderr(pipe())
            .stdout(pipe()),
    );
    let made = made
        .and_then(std::process::Child::wait_with_output)
        .unwrap();
    assert!(made.status.success());
    let piped = probed(&inputs.base(), &host, &lock).unwrap_err();
    assert!(piped.starts_with("the mappings file: "), "{piped}");
    let refused = super::binding::admitted_volume(&lock, pair, "vol0123456789abcdef0", None);
    assert_eq!(refused, Err(Refused::new("mappings")));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir_all(&node).unwrap();
    assert_eq!(
        probed(&inputs.base(), &host, &lock).unwrap_err(),
        "the serial is unreadable"
    );
}

/// For both `Binding::Bind` and `Binding::Reuse`, `device_of` accepts the device when the admitted serial is absent or matches the observed serial. On mismatch, the error reports the observed serial.
#[test]
fn a_probe_refuses_a_node_and_a_bound_volume_whose_serial_the_caller_did_not_admit() {
    use super::binding_tests::{Bound, SERIAL, THIRD_SERIAL, locked};
    use super::measure::device_of;
    let _quiet = super::binding::spawn_quiet();
    let other = |read: &str| {
        format!(
            "the volume's serial reads {read:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
        )
    };

    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let lock = OwnerLock::acquire(&state).unwrap();
    let (nvme, _) = mappings.standing(super::binding::Check::Current).unwrap();
    let driver = super::binding_tests::on_driver(&host, nvme.bdf(), "vfio-pci");
    assert!(driver.exists());
    let reuse = |admitted| device_of(&inputs.base(), admitted, &host, &lock);
    for admitted in [None, Some(nvme.serial())] {
        let reused = reuse(admitted).unwrap();
        assert_eq!(
            (reused.step, reused.serial.as_str()),
            (Binding::Reuse, nvme.serial())
        );
    }
    assert_eq!(
        reuse(Some(THIRD_SERIAL)),
        Err(other(nvme.serial())),
        "a bound volume"
    );
    drop(lock);

    let bound = Bound::on("nvme");
    std::fs::remove_file(super::binding::mappings_path(&bound.state)).unwrap();
    let (base, binder) = (super::exercise_tests::base(&bound.state), bound.binder());
    let lock = locked(&bound.state);
    for admitted in [None, Some(SERIAL)] {
        let fresh = device_of(&base, admitted, &binder, &lock).unwrap();
        assert_eq!((fresh.step, fresh.serial.as_str()), (Binding::Bind, SERIAL));
    }
    let exchanged = device_of(&base, Some(THIRD_SERIAL), &binder, &lock);
    assert_eq!(
        exchanged,
        Err(other(SERIAL)),
        "a node under the device's name"
    );
}

#[test]
fn the_store_is_advanced_past_the_last_session_of_the_run() {
    let next = Cell::new(0);
    let rising = || {
        next.set(next.get() + 1);
        Ok::<u64, Refused>(next.get())
    };
    let inside = || true;
    assert_eq!(advanced(rising, inside, 2, 4), Advance::Passed);
    assert_eq!(next.get(), 3);
    let level = || Ok::<u64, Refused>(2);
    assert_eq!(advanced(level, inside, 2, 8), Advance::Behind);
    let draws = Cell::new(0);
    let refused = || {
        draws.set(draws.get() + 1);
        match draws.get() {
            1 | 2 => Ok(2),
            _ => Err(Refused::new("store")),
        }
    };
    assert_eq!(advanced(refused, inside, 2, 8), Advance::Refused);
    assert_eq!(draws.get(), 3);
    draws.set(2);
    assert_eq!(advanced(refused, inside, 2, 8), Advance::Refused);
    assert_eq!(draws.get(), 3);
    assert_eq!(advanced(rising, inside, 20, 8), Advance::Behind);
    assert_eq!(next.get(), 11);

    let undrawn = || -> Result<u64, Refused> { panic!("a draw ran past the limit") };
    assert_eq!(advanced(undrawn, || false, 2, 8), Advance::Late);
    let readings = Cell::new(0);
    let twice = || {
        readings.set(readings.get() + 1);
        readings.get() <= 2
    };
    assert_eq!(advanced(level, twice, 2, 8), Advance::Late);
    assert_eq!(readings.get(), 3);
    assert_eq!(Advance::Passed.unfinished(), None);
    let behind = "the soak store stayed behind the run's sessions";
    assert_eq!(Advance::Behind.unfinished(), Some(behind));
    let late = "the limit passed ahead of the store's advance";
    assert_eq!(Advance::Late.unfinished(), Some(late));
    let unread = "a draw of the soak store was refused, and the store's place behind it is unread";
    assert_eq!(Advance::Refused.unfinished(), Some(unread));

    let unended = || Err("the environment stayed unfinished".to_owned());
    assert_eq!(stopped(Ok(()), Advance::Passed), Stopped::Clean);
    let left = |what: &str| Stopped::Unfinished(what.to_owned());
    assert_eq!(stopped(Ok(()), Advance::Behind), left(behind));
    assert_eq!(stopped(Ok(()), Advance::Refused), left(unread));
    let alone = "the environment stayed unfinished";
    assert_eq!(stopped(unended(), Advance::Passed), left(alone));
    for advance in [Advance::Behind, Advance::Late, Advance::Refused] {
        let both = format!("{alone}; {}", advance.unfinished().unwrap());
        assert_eq!(stopped(unended(), advance), left(&both), "{advance:?}");
    }
}

/// If another test forks while a lock file is held, the child can keep the lock held after the parent drops it, until exec. `freed` retries `step` on a refusal by the owner lock or by a lock the product's binder takes.
pub(crate) fn freed<T>(mut step: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let taken =
        |refused: &str| refused.contains("the owner lock") || refused.contains("WouldBlock");
    let mut tries = 0;
    loop {
        match step() {
            Err(refused) if taken(&refused) && tries < 400 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            done => return done,
        }
    }
}

fn unprobed(_: &OwnerLock) -> Result<Device, String> {
    panic!("the device was probed")
}

#[test]
fn a_state_directory_off_its_rule_is_refused_ahead_of_the_lock_and_the_device() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let user = owner(scratch.path());
    let mode = |mode| std::fs::set_permissions(scratch.path(), PermissionsExt::from_mode(mode));
    mode(0o750).unwrap();
    let refused = admit(&inputs.base(), user, unprobed).err().unwrap();
    assert!(refused.starts_with("KESTRIKE_CELL_STATE: "), "{refused}");
    mode(0o700).unwrap();
    let refused = admit(&inputs.base(), user + 1, unprobed).err().unwrap();
    assert!(refused.starts_with("KESTRIKE_CELL_STATE: "), "{refused}");
    assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert!(!outside_run(Path::new("/run/kestrike")) && !outside_run(Path::new("/var/run/cell")));
    assert!(outside_run(Path::new("/var/lib/kestrike")) && outside_run(Path::new("/runner")));
    assert!(placed(&scratch.path().join("absent/state")));
    assert!(!placed(Path::new("/run/kestrike-cell-absent/state")));
    let link = scratch.path().join("link");
    symlink("/run", &link).unwrap();
    assert!(!placed(&link.join("kestrike-cell-absent/state")));
    std::fs::remove_file(&link).unwrap();
}

#[test]
fn a_stale_mappings_file_is_removed_only_with_both_controllers_on_the_kernel_driver() {
    assert_eq!(stale_step(true, true), Binding::RemoveThenBind);
    assert_eq!(stale_step(true, false), Binding::Refuse);
    assert_eq!(stale_step(false, true), Binding::Refuse);
    assert_eq!(stale_step(false, false), Binding::Refuse);
}

#[test]
fn a_reused_binding_needs_its_identity_record_and_a_fresh_bind_writes_one() {
    // `_quiet` serializes this test with spawns that use `spawn_quiet()`: a child forked while the owner lock is held can retain the lock until exec and block reacquisition.
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let user = owner(dir);
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let held = || state::read(dir, "cell-identity").unwrap();
    let reused = freed(|| {
        admit(&inputs.base(), user, |_| {
            Ok(device(&inputs, Binding::Reuse))
        })
    });
    assert!(reused.err().unwrap().contains("no identity record"));
    assert_eq!(held(), None);

    std::fs::write(dir.join("cell-record"), "an earlier run's record\n").unwrap();
    let fresh = freed(|| admit(&inputs.base(), user, |_| Ok(device(&inputs, Binding::Bind))));
    let Admitted {
        device: admitted,
        lock,
        left,
    } = fresh.unwrap();
    assert_eq!((admitted, left), (device(&inputs, Binding::Bind), None));
    assert_eq!(held().as_deref(), Some(line.as_str()));
    assert!(dir.join("cell-record").exists());
    let locked = admit(&inputs.base(), user, unprobed).err().unwrap();
    assert!(locked.contains("the owner lock"), "{locked}");
    drop(lock);

    freed(|| {
        admit(&inputs.base(), user, |_| {
            Ok(device(&inputs, Binding::Reuse))
        })
    })
    .unwrap();
    for (serial, namespace, admitted) in [
        ("vol0abc", "nvme2n1", true),
        ("vol0abd", "nvme1n1", false),
        ("vol0abd", "nvme2n1", false),
    ] {
        let other = Device {
            serial: serial.to_owned(),
            namespace: namespace.to_owned(),
            ..device(&inputs, Binding::Reuse)
        };
        let judged = freed(|| admit(&inputs.base(), user, |_| Ok(other.clone())));
        match (admitted, judged) {
            (true, Ok(_)) => {}
            (false, Err(refused)) => assert!(refused.contains("of another run"), "{refused}"),
            (_, judged) => panic!("{serial} under {namespace}: {:?}", judged.map(drop)),
        }
    }
    let short = Device {
        size: inputs.bytes + 4095,
        ..device(&inputs, Binding::Reuse)
    };
    let refused = freed(|| admit(&inputs.base(), user, |_| Ok(short.clone())));
    let refused = refused.err().unwrap();
    assert_eq!(refused, SHORT);
    assert_eq!(held().as_deref(), Some(line.as_str()));

    std::fs::write(dir.join("cell-identity"), format!("{line}x")).unwrap();
    let extra = freed(|| admit(&inputs.base(), user, |_| Ok(device(&inputs, Binding::Bind))));
    assert!(extra.err().unwrap().contains("of another run"));
    std::fs::write(dir.join("cell-identity"), format!("{line}{line}")).unwrap();
    let longer = freed(|| admit(&inputs.base(), user, |_| Ok(device(&inputs, Binding::Bind))));
    assert!(longer.err().unwrap().contains("of another run"));
    for torn in ["", &line[..line.len() - 1], &line[..1]] {
        std::fs::write(dir.join("cell-identity"), torn).unwrap();
        let shorter = freed(|| admit(&inputs.base(), user, |_| Ok(device(&inputs, Binding::Bind))));
        let shorter = shorter.err().unwrap();
        assert!(shorter.contains("of another run"), "{torn:?}: {shorter}");
        assert_eq!(held().as_deref(), Some(torn));
    }
    std::fs::remove_file(dir.join("cell-identity")).unwrap();
    std::fs::create_dir(dir.join("cell-identity")).unwrap();
    let special = freed(|| admit(&inputs.base(), user, |_| Ok(device(&inputs, Binding::Bind))));
    assert!(special.err().unwrap().starts_with("KESTRIKE_CELL_STATE: "));
}

#[test]
fn a_tape_that_ends_at_the_limit_starts_no_tenure() {
    let tape = Tape::parse(TAPE).unwrap();
    let began = |_: &Tape| -> Result<u8, Untenured> { panic!("a tenure began at the limit") };
    let passed = "the limit passed ahead of the first tenure".to_owned();
    let late = staged(Ok(tape.clone()), &mut || Some(20), 20, began);
    assert_eq!(late, Err(Untenured::refused(passed.clone())));
    let unread = staged(Ok(tape.clone()), &mut || None, 20, began);
    assert_eq!(unread, Err(Untenured::refused(passed)));
    let began = |_: &Tape| Ok::<u8, Untenured>(7);
    assert_eq!(staged(Ok(tape.clone()), &mut || Some(19), 20, began), Ok(7));
    let refused = staged(
        Err("measure-tape exited 1".to_owned()),
        &mut || Some(1),
        20,
        began,
    );
    let exited = Untenured::refused("measure-tape exited 1".to_owned());
    assert_eq!(refused, Err(exited));
    let blocked = Untenured::marked("a stop mark".to_owned());
    let under = |_: &Tape| Err::<u8, _>(blocked.clone());
    let kept = staged(Ok(tape), &mut || Some(19), 20, under).unwrap_err();
    assert!(kept.is_marked() && kept == blocked);
}

#[test]
fn a_tool_seen_complete_at_the_limit_reads_unfinished() {
    let scratch = Quoted::new();
    let inputs = inputs(scratch.path());
    let marker = scratch.path().join("done");
    let go = scratch.path().join("go");
    let own = scratch.path().join("pid");
    let body = format!(
        "echo $$ > {}; while [ ! -e {} ]; do sleep 0.01; done; echo out; : > {}",
        shell_word(&own),
        shell_word(&go),
        shell_word(&marker)
    );
    stand_in(&inputs, &body);
    let exited = |pid: &str| {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        stat.is_ok_and(|stat| {
            (stat.rsplit_once(") ")).is_some_and(|(_, state)| state.starts_with('Z'))
        })
    };
    let mut calls = 0;
    let mut clock = || {
        calls += 1;
        if calls == 2 {
            std::fs::write(&go, "").unwrap();
            let mut waits = 0;
            let pid = || std::fs::read_to_string(&own).unwrap_or_default();
            while !(marker.exists() && exited(pid().trim())) {
                assert!(waits < 4000, "the stand-in did not exit");
                std::thread::sleep(std::time::Duration::from_millis(5));
                waits += 1;
            }
        }
        Some(if calls > 2 { 20 } else { 1 })
    };
    let ended = tool((&inputs, &sh()), &[], (STAGED, 1 << 20), (&mut clock, 20)).unwrap_err();
    assert!(ended.contains("at or past the limit"), "{ended}");
    let staged: Vec<String> = (std::fs::read_dir(scratch.path()).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with('.'))
        .collect();
    assert_eq!(staged, Vec::<String>::new());
    std::fs::remove_file(scratch.path().join("words")).unwrap();
    let late = tool(
        (&inputs, &sh()),
        &[],
        (STAGED, 1024),
        (&mut || Some(20), 20),
    )
    .unwrap_err();
    assert!(
        late.contains("the limit passed ahead of its start"),
        "{late}"
    );
    assert!(!scratch.path().join("words").exists());
    scratch.held();
}

/// The preflight ends with the usage text for a tools file with no execute bit or no ELF magic, and admits an executable whose sealed image is refused. That refusal reads as a refused step ahead of the bind: its name with the standing the admitted step leaves, then exit 1, no measure and a record whose `cut` names the step and whose `tools_sha256` is null.
#[test]
fn a_refused_tools_image_ends_the_run_ahead_of_the_bind_with_exit_1_and_no_measure() {
    use std::os::unix::fs::FileExt;
    let scratch = Scratch::new();
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, super::measure_tests::WORKLOAD).unwrap();
    let sparse = scratch.path().join("tools");
    let above = File::create(&sparse).unwrap();
    above.write_all_at(b"\x7fELF", 0).unwrap();
    above.set_len(super::tools::IMAGE_BYTES + 1).unwrap();
    let variables = super::measure_tests::variables(scratch.path());
    let preflight = |tools: &Path| {
        let mut given = variables.clone();
        let tools = tools.to_str().unwrap().to_owned();
        given.insert("KESTRIKE_CELL_TOOLS".to_owned(), tools);
        on_low_cpus(|| cell_checked(&|name| given.get(name).cloned().map(Into::into)))
    };
    let usage = |tools: &Path| {
        let rule = "a regular file with an execute bit that the command opens";
        Some(format!("KESTRIKE_CELL_TOOLS: {}: {rule}", tools.display()))
    };
    let mode = |file: &File, mode| {
        file.set_permissions(std::fs::Permissions::from_mode(mode))
            .unwrap()
    };
    mode(&above, 0o644);
    assert_eq!(preflight(&sparse).err(), usage(&sparse));
    let script = scratch.path().join("script");
    std::fs::write(&script, "#!/bin/sh\n").unwrap();
    mode(&File::open(&script).unwrap(), 0o755);
    assert_eq!(preflight(&script).err(), usage(&script));
    mode(&above, 0o755);
    let read = preflight(&sparse).unwrap_or_else(|why| {
        panic!("a refused image ended the preflight with the usage text: {why}")
    });
    let why = format!(
        "the tools image: the binary is above {} bytes",
        super::tools::IMAGE_BYTES
    );
    assert_eq!(pinned(&read.inputs).err(), Some(why.clone()));
    let (inputs, refused) = (read.inputs, read.tools);
    assert_eq!(refused.as_ref().err(), Some(&why));
    let standings = [
        (Binding::Bind, Standing::None),
        (Binding::Reuse, Standing::Unrestored),
        (Binding::RemoveThenBind, Standing::Stale),
        (Binding::Refuse, Standing::Stale),
    ];
    for (step, standing) in standings {
        let named = runnable(&refused, step).err();
        assert_eq!(named, Some((why.clone(), standing)));
    }
    let held = Ok(sh());
    let kept = runnable(&held, Binding::Bind)
        .ok()
        .map(|tools| tools.sha256());
    assert_eq!(kept, held.as_ref().ok().map(|tools| tools.sha256()));
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let at = |call: &str| command.find(call).unwrap();
    let image = at("runnable(&tools, device.step)?");
    assert!(
        image < at("approved(&manifest, device.step)?") && image < at("bind(&device, manifest,")
    );

    let unbound = handed_back(Standing::None, |_| panic!("a release with no bind"));
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let unpinned = super::record::Provenance {
        tools_sha256: None,
        samples_sha256: None,
        ..provenance()
    };
    let end = ended(
        (&inputs, "made"),
        Err(why.clone()),
        unbound,
        unstarted,
        unpinned,
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], why.as_str());
    assert!(end.record["tools_sha256"].is_null());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    let mut out = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut out), 1);
    drop(lock);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.starts_with("\nRECORD {") && !printed.contains("MEASURE"));
}

#[test]
fn an_unproven_driver_stop_skips_the_release_and_tells_the_operator_to_reboot() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
    let end = concluded(Ok((whole(&scratch), unproven)), || {
        panic!("a release ran behind an unproven driver stop")
    });
    assert!(end.unstopped && end.released.is_err());
    let stopped = super::record::Provenance {
        teardown: end.teardown.clone(),
        unstopped: end.unstopped,
        ..provenance()
    };
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let ran = end.ran.as_ref().map_err(Clone::clone);
    let record = ended((&inputs, "made"), ran, end.released, unstarted, stopped);
    assert_eq!(record.exit, 1);
    let note = record.record["unstopped"].as_str().unwrap();
    assert!(note.contains("reboot the host before the next bind"));
    assert!(record.record["kernel_read"].is_null() && record.record["limit"].is_null());

    let unfinished = Stopped::Unfinished("the arena stayed held".to_owned());
    let end = concluded(Ok((whole(&scratch), unfinished)), released);
    assert_eq!((end.unstopped, &end.released), (false, &released()));
    assert_eq!(end.teardown.as_deref(), Some("the arena stayed held"));
    let end = concluded(Ok((whole(&scratch), Stopped::Clean)), released);
    assert_eq!(
        (end.unstopped, end.teardown, end.released),
        (false, None, released())
    );
    let end = concluded(Err(Untenured::refused("mappings".to_owned())), released);
    assert_eq!((end.unstopped, end.released), (false, released()));
    assert_eq!(end.ran.err().as_deref(), Some("mappings"));

    let state = scratch.path().join("marked");
    std::fs::create_dir(&state).unwrap();
    let boot = super::binding::BOOT;
    mark(&state, boot).unwrap();
    let blocked = marked(&state, boot).unwrap_err();
    let end = concluded(Err(Untenured::marked(blocked.clone())), || {
        panic!("a release ran under a stop mark of this boot")
    });
    assert!(end.unstopped && end.released.is_err());
    assert_eq!(end.ran.as_ref().err(), Some(&blocked));
    let stopped = super::record::Provenance {
        teardown: end.teardown.clone(),
        unstopped: end.unstopped,
        ..provenance()
    };
    let ran = end.ran.as_ref().map_err(Clone::clone);
    let record = ended((&inputs, "made"), ran, end.released, unstarted, stopped);
    assert_eq!(record.exit, 1);
    assert_eq!(record.record["cut"], blocked.as_str());
    assert_eq!(record.record["unstopped"], note);
    let release = record.record["release"].as_str().unwrap();
    assert_eq!(release, "no release behind an unproven driver stop");
    assert!(record.record["kernel_read"].is_null() && record.record["teardown"].is_null());

    let unended = || Err("the environment stayed unfinished".to_owned());
    let unset = Untenured::refused("store".to_owned()).behind(unended());
    let end = concluded(Err(unset), released);
    assert_eq!((end.unstopped, &end.released), (false, &released()));
    assert_eq!(end.ran.as_ref().err().map(String::as_str), Some("store"));
    assert_eq!(end.teardown, unended().err());
    let unfinished = super::record::Provenance {
        teardown: end.teardown.clone(),
        ..provenance()
    };
    let ran = end.ran.as_ref().map_err(Clone::clone);
    let record = ended((&inputs, "made"), ran, end.released, unstarted, unfinished);
    assert_eq!(record.exit, 1);
    assert_eq!(record.record["cut"], "store");
    assert_eq!(
        record.record["teardown"],
        "the environment stayed unfinished"
    );
    assert_eq!(record.record["kernel_read"], "ok");
    assert!(record.record["unstopped"].is_null());
    let ended_clean = Untenured::refused("store".to_owned()).behind(Ok(()));
    assert_eq!(concluded(Err(ended_clean), released).teardown, None);
    let both = Untenured::marked(blocked.clone()).behind(unended());
    let end = concluded(Err(both), || panic!("a release ran under a stop mark"));
    assert_eq!((end.unstopped, end.teardown), (true, unended().err()));
    let unbound = Err("bind: Posture".to_owned());
    let clean = ended(
        (&inputs, "made"),
        unbound,
        released(),
        unstarted,
        provenance(),
    );
    assert!(clean.record["unstopped"].is_null());
}

#[test]
fn a_record_that_fails_to_sync_is_published_again_as_exit_1_or_retired() {
    use super::binding::RecordStep;
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let end = passing_end(&scratch);
    let mut written: Vec<Vec<u8>> = Vec::new();
    let once = |line: &[u8]| {
        written.push(line.to_vec());
        let published = match written.len() {
            1 => Err(io::Error::other("the directory's sync")),
            _ => Ok(()),
        };
        (None, published)
    };
    let amended = sealed_by(end.clone(), None, once, unretired, unsettled);
    assert_eq!((amended.exit, amended.measures.len()), (1, 0));
    assert!(amended.record["verdict"].is_null() && amended.record["unsynced"].is_string());
    assert_eq!(amended.record["exit"], 1);
    assert_eq!(written.len(), 2);
    assert_eq!(written[1], format!("{}\n", amended.record).into_bytes());

    // Behind two failed publications the seal hands its retirement every file whose identity it holds, the
    // newest first: the file that the amended publication handed back, then the file that the first publication
    // handed back, then the file that stood at the record's name, and none where it holds none.
    let files = Scratch::new();
    let held = |name: &str| {
        std::fs::write(files.path().join(name), name).unwrap();
        File::open(files.path().join(name)).unwrap()
    };
    let identity = |name: &str| held_identity(&held(name));
    let handed =
        |names: &[&str]| -> Vec<(u64, u64)> { names.iter().map(|name| identity(name)).collect() };
    type Row = (&'static str, bool, [bool; 2], &'static [&'static str]);
    let rows: [Row; 5] = [
        ("the seal holds no file", false, [false, false], &[]),
        ("a file stood at the name", true, [false, false], &["stood"]),
        (
            "the first publication handed its file back",
            true,
            [true, false],
            &["first", "stood"],
        ),
        (
            "the amended publication alone handed its file back",
            true,
            [false, true],
            &["second", "stood"],
        ),
        (
            "both publications handed their files back",
            true,
            [true, true],
            &["second", "first", "stood"],
        ),
    ];
    for (row, stands, hands, expected) in rows {
        let mut publications = 0;
        let failing = |_: &[u8]| {
            let wrote = ["first", "second"][publications];
            let handed = hands[publications].then(|| held(wrote));
            publications += 1;
            (handed, Err(io::Error::other("the directory's sync")))
        };
        let retired = std::cell::RefCell::new(None);
        let retire = |files: &[File]| {
            let files = files.iter().map(held_identity).collect::<Vec<_>>();
            assert!(
                retired.replace(Some(files)).is_none(),
                "{row}: one retirement"
            );
            false
        };
        let stands = stands.then(|| held("stood"));
        let unsynced = sealed_by(end.clone(), stands, failing, retire, unsettled);
        assert_eq!(
            (retired.into_inner(), unsynced.exit),
            (Some(handed(expected)), 1),
            "{row}"
        );
    }
    let kept = sealed_by(end.clone(), None, |_| (None, Ok(())), unretired, unsettled);
    assert_eq!(kept, end);

    // Behind a retirement that was handed a file and removed nothing, the seal syncs the state directory once;
    // behind one that removed an entry, or failed at a removal, it syncs nothing more.
    for unremoved in [false, true] {
        let said = std::cell::RefCell::new(Vec::new());
        let settle = |behind: &str| said.borrow_mut().push(behind.to_owned());
        let failing = |_: &[u8]| {
            let unsynced = io::Error::other("the directory's sync");
            (Some(held("wrote")), Err(unsynced))
        };
        let retire = |_: &[File]| unremoved;
        let refused = sealed_by(end.clone(), None, failing, retire, settle);
        let expected: &[&str] = match unremoved {
            true => &["a retirement that removed nothing"],
            false => &[],
        };
        assert_eq!(
            (said.into_inner(), refused.exit),
            (expected.iter().map(ToString::to_string).collect(), 1),
            "unremoved: {unremoved}"
        );
    }

    // Behind a publication that reports another entry at the record's name, the seal syncs once, with the
    // replaced publication's word, and then hands its retirement every file it holds, the newest first, as
    // behind every other failed publication: behind a replaced first publication that publication's file and
    // then the file that stood at the name, and behind a replaced amended publication the amended
    // publication's file, the first publication's and then the file that stood at the name. It syncs no
    // second time where that retirement removed nothing.
    for amended in [false, true] {
        let (calls, said) = (Cell::new(0), std::cell::RefCell::new(Vec::new()));
        let replaced = |_: &[u8]| {
            calls.set(calls.get() + 1);
            let error = match amended && calls.get() == 1 {
                true => io::Error::other("the directory's sync"),
                false => state::another(files.path(), "record"),
            };
            let wrote = ["first", "second"][calls.get() - 1];
            (Some(held(wrote)), Err(error))
        };
        let settle = |behind: &str| said.borrow_mut().push(behind.to_owned());
        let retired = std::cell::RefCell::new(None);
        let retire = |files: &[File]| {
            let files = files.iter().map(held_identity).collect::<Vec<_>>();
            assert!(retired.replace(Some(files)).is_none(), "one retirement");
            true
        };
        let refused = sealed_by(end.clone(), Some(held("stood")), replaced, retire, settle);
        let publications = 1 + usize::from(amended);
        assert_eq!(
            (calls.get(), said.into_inner(), refused.exit),
            (publications, vec!["a replaced publication".to_owned()], 1),
            "amended: {amended}"
        );
        let expected: &[&str] = match amended {
            true => &["second", "first", "stood"],
            false => &["first", "stood"],
        };
        assert_eq!(
            retired.into_inner(),
            Some(handed(expected)),
            "amended: {amended}"
        );
    }
    // A replaced amended publication behind a first publication that handed no file back hands the retirement
    // the file that stood at the name, and with no file there the seal calls its retirement with none.
    for stands in [true, false] {
        let calls = Cell::new(0);
        let unheld = |_: &[u8]| {
            calls.set(calls.get() + 1);
            let error = match calls.get() {
                1 => io::Error::other("the write"),
                _ => state::another(files.path(), "record"),
            };
            (None, Err(error))
        };
        let settled = Cell::new(0);
        let settle = |_: &str| settled.set(settled.get() + 1);
        let retired = std::cell::RefCell::new(None);
        let retire = |files: &[File]| {
            let files = files.iter().map(held_identity).collect::<Vec<_>>();
            assert!(retired.replace(Some(files)).is_none(), "one retirement");
            true
        };
        let stood = stands.then(|| held("stood"));
        let unheld = sealed_by(end.clone(), stood, unheld, retire, settle);
        assert_eq!(
            (calls.get(), settled.get(), unheld.exit),
            (2, 1, 1),
            "stands: {stands}"
        );
        let expected: &[&str] = match stands {
            true => &["stood"],
            false => &[],
        };
        assert_eq!(
            retired.into_inner(),
            Some(handed(expected)),
            "stands: {stands}"
        );
    }

    let foreign = Scratch::new();
    std::fs::create_dir(foreign.path().join("record.tmp")).unwrap();
    let calls = Cell::new(0);
    let colliding = |line: &[u8]| {
        calls.set(calls.get() + 1);
        state::published(foreign.path(), "record", line)
    };
    let refused = sealed_by(end.clone(), None, colliding, unretired, unsettled);
    assert_eq!((calls.get(), refused.exit), (1, 1));
    assert!(foreign.path().join("record.tmp").is_dir());

    // Another writer's act inside the one publication, at a step that the record's writer takes in the head form
    // and in the start form alike. A regular file put at the staging name at the writer's create refuses the
    // staging file under either writer: a staging
    // conflict, behind which that file keeps its inode and its bytes. A file put in
    // the staged file's place at the writer's rename is installed by that rename, and a file renamed onto the
    // record's name at the writer's directory sync stands behind the writer's own look: the name then holds
    // another file than the one written, a replaced publication. The head form's writer reads the file that its
    // rename installed at its own look behind the rename, and the start form's writer takes no such look, so
    // there the publication's look behind the writer's return reads it, as that look reads the renamed file in
    // both forms.
    let refused_at = |row: &str, at: RecordStep| {
        let typed = Scratch::new();
        let dir = typed.path();
        state::publish(&typed.anchored(), RECORD, b"one\n").unwrap();
        let (staging, named) = (dir.join("cell-record.tmp"), dir.join(RECORD));
        let (staged, renamed, mut planted) = (staging.clone(), named.clone(), false);
        let foreign = Planted::default();
        let seen = std::rc::Rc::clone(&foreign);
        let observe = Box::new(move |step| {
            if step != at || std::mem::replace(&mut planted, true) {
                return;
            }
            match at {
                RecordStep::Create => {
                    std::fs::write(&staged, b"another writer's staging file").unwrap();
                    seen.set(Some(identity_of(&staged)));
                }
                RecordStep::Rename => {
                    std::fs::remove_file(&staged).unwrap();
                    std::fs::write(&staged, b"another writer's file").unwrap();
                }
                _ => {
                    let side = renamed.with_file_name("side");
                    std::fs::write(&side, b"another writer's file").unwrap();
                    std::fs::rename(&side, &renamed).unwrap();
                }
            }
        });
        let (refused, reached) = sealed_under(dir, end.clone(), vec![], observe);
        assert_eq!((publications(&reached), refused.exit), (1, 1), "{row}");
        // A staging conflict retires the earlier record at its name, and a replaced publication leaves the
        // other writer's entry that stands there.
        let conflict = at == RecordStep::Create;
        let record = state::read(dir, RECORD).unwrap();
        let left = (!conflict).then_some("another writer's file");
        assert_eq!(record.as_deref(), left, "{row}");
        // The other writer's staging file stands with its inode and its bytes behind a staging conflict, and
        // nothing stands at the staging name behind a replaced publication.
        let staged = std::fs::read(&staging).ok();
        let kept = conflict.then_some(&b"another writer's staging file"[..]);
        assert_eq!(staged.as_deref(), kept, "{row}");
        let stands = staging
            .symlink_metadata()
            .is_ok()
            .then(|| identity_of(&staging));
        assert_eq!(stands, foreign.get(), "{row}");
    };
    refused_at("a file at the staging name", RecordStep::Create);
    refused_at(
        "a file that the writer's rename installed at the record's name",
        RecordStep::Rename,
    );
    refused_at(
        "a file renamed onto the record's name",
        RecordStep::DirectorySync,
    );

    let entry = scratch.path().join("cell-record");
    symlink("/nonexistent/record", &entry).unwrap();
    assert_eq!(sealed(&inputs, end.clone(), false).exit, 1);
    assert!(entry.symlink_metadata().is_ok());
    std::fs::remove_file(&entry).unwrap();
    let unlocked = sealed(&inputs, end.clone(), false);
    assert_eq!((unlocked.exit, unlocked.measures.len()), (1, 0));
    assert_eq!(unlocked.record["unsynced"], "WouldBlock");
    assert!(entry.symlink_metadata().is_err());
    symlink("/nonexistent/record", &entry).unwrap();
    assert_eq!(sealed(&inputs, end, true).exit, 1);
    assert!(entry.symlink_metadata().is_err());
}

/// An end of exit 0 for the seal's cases: a candidate run that judged no row.
fn passing_end(scratch: &Scratch) -> super::record::Ended {
    let mut candidate = inputs(scratch.path());
    candidate.class = "candidate".to_owned();
    let none = || Ok::<_, Unjudged>(Vec::new());
    let end = ended(
        (&candidate, "made"),
        Ok(&whole(scratch)),
        released(),
        none,
        provenance(),
    );
    assert_eq!((end.exit, &end.record["verdict"]), (0, &"none".into()));
    end
}

/// The end that a seal returns behind a failed publication states the failure whole: the record reads exit 1
/// with no measure, a null verdict and the error's kind under `unsynced`, and the end holds no measure.
fn assert_failure_record(refused: &super::record::Ended) {
    let record = &refused.record;
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&1.into(), &0.into()),
        "{record}"
    );
    assert!(record["verdict"].is_null(), "{record}");
    assert!(record["unsynced"].is_string(), "{record}");
    assert!(refused.measures.is_empty(), "{record}");
}

/// The device and inode of an open file.
pub(super) fn held_identity(file: &File) -> (u64, u64) {
    let meta = file.metadata().unwrap();
    (meta.dev(), meta.ino())
}

/// The retirement of a seal that holds no file: it is handed none.
fn unretired(held: &[File]) -> bool {
    assert!(held.is_empty(), "the seal handed its retirement a file");
    false
}

/// The sync of a seal whose publications report no replacement and whose retirement removed an entry or was
/// handed no file.
fn unsettled(behind: &str) {
    panic!("the seal synced the state directory behind {behind}")
}

/// `sealed_under` seals `end` in the state directory `dir` through `sealed`, as under the owner lock, with the
/// script around the whole seal: its publications, its sync behind a replaced publication and its retirement.
/// It returns the sealed end and the steps reached.
fn sealed_under(
    dir: &Path,
    end: super::record::Ended,
    outcomes: Vec<(super::binding::RecordStep, super::binding::Scripted)>,
    observe: Box<dyn FnMut(super::binding::RecordStep)>,
) -> (super::record::Ended, Vec<super::binding::RecordStep>) {
    let inputs = inputs(dir);
    let seal = || sealed(&inputs, end, true);
    let (sealed, reached) = super::owner_tests::scripted(outcomes, observe, seal);
    (sealed, reached.into_iter().map(|(step, _)| step).collect())
}

/// The publications of a seal that reached the record's writer, counted by the writer's step `Create`, which it
/// takes once in each. A publication refused ahead of that step, as by the look at the target, is not counted.
fn publications(reached: &[super::binding::RecordStep]) -> usize {
    let create = super::binding::RecordStep::Create;
    reached.iter().filter(|step| **step == create).count()
}

/// `refused_creates` gives the expected `Create` count when a directory or nonempty file already stands at the
/// staging name. The head form's writer refuses the entry before `Create`, so the count is 0. The start form's
/// writer refuses it in that step, so the count is 1.
fn refused_creates() -> usize {
    usize::from(include_str!("binding.rs") == include_str!("binding_start.rs"))
}

/// The steps that a seal reached behind its `nth` directory sync, counted from 1. The record's writer takes its
/// directory sync as its last step, so the steps behind a publication's sync follow that writer's return.
fn behind_sync(
    reached: &[super::binding::RecordStep],
    nth: usize,
) -> &[super::binding::RecordStep] {
    let sync = super::binding::RecordStep::DirectorySync;
    let synced = |(at, step): (usize, &super::binding::RecordStep)| (*step == sync).then_some(at);
    let at = reached.iter().enumerate().filter_map(synced).nth(nth - 1);
    &reached[at.expect("the seal reached that directory sync") + 1..]
}

/// Another writer's file put at `named` by a rename, over any file that stands there. Returns the device and
/// inode of the entry it installed.
fn renamed_onto(named: &Path, bytes: &[u8]) -> (u64, u64) {
    let side = named.with_file_name("side");
    std::fs::write(&side, bytes).unwrap();
    std::fs::rename(&side, named).unwrap();
    identity_of(named)
}

/// Behind a first publication that failed at its directory sync and an amended publication that succeeded, the
/// seal retires nothing: the amended record, which reads exit 1, stands at the record's name with the bytes of
/// the returned end.
#[test]
fn a_seal_whose_amended_publication_succeeds_leaves_the_amended_record_at_the_record_s_name() {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (amended, reached) = sealed_under(dir, end, unsynced, Box::new(|_| {}));
    assert_eq!(
        (publications(&reached), amended.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&amended);
    let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
    assert_eq!(renames.count(), 2, "premise: both renames ran: {reached:?}");
    assert!(!reached.contains(&RecordStep::Unlink), "{reached:?}");
    assert_eq!(
        state::read(dir, RECORD).unwrap(),
        Some(format!("{}\n", amended.record)),
        "the amended record stands at the record's name"
    );
}

/// Behind a first publication that a staging conflict refused, the seal publishes no second time and retires
/// the record at its name: an earlier record there is removed, and the entry at the staging name stays as it
/// stood, a directory, which no unlink removes, and a regular file that stood there ahead of the seal alike,
/// with its inode and its bytes: the writer creates its staging file exclusively and unlinks nothing ahead of
/// that create. The end reads exit 1 with `unsynced`.
#[test]
fn a_seal_refused_by_a_staging_conflict_retires_the_record_at_its_name() {
    for regular in [false, true] {
        let end = passing_end(&Scratch::new());
        let held = Scratch::new();
        let dir = held.path();
        state::publish(&held.anchored(), RECORD, b"an earlier record\n").unwrap();
        let staging = dir.join("cell-record.tmp");
        match regular {
            true => std::fs::write(&staging, b"another writer's staging file").unwrap(),
            false => std::fs::create_dir(&staging).unwrap(),
        }
        let conflict = identity_of(&staging);
        let (refused, reached) = sealed_under(dir, end, vec![], Box::new(|_| {}));
        assert_eq!(
            (publications(&reached), refused.exit),
            (refused_creates(), 1),
            "regular: {regular}: no publication passes its create, and the end reads exit 1"
        );
        assert!(refused.record["unsynced"].is_string(), "{}", refused.record);
        assert!(
            !reached.contains(&super::binding::RecordStep::Rename),
            "regular: {regular}: no rename: {reached:?}"
        );
        assert_eq!(
            state::read(dir, RECORD).unwrap(),
            None,
            "regular: {regular}: the retirement removed the record at its name"
        );
        let stands = match regular {
            true => std::fs::read(&staging).ok(),
            false => staging.is_dir().then(Vec::new),
        };
        let kept = match regular {
            true => b"another writer's staging file".to_vec(),
            false => Vec::new(),
        };
        assert_eq!(
            (identity_of(&staging), stands),
            (conflict, Some(kept)),
            "regular: {regular}: the entry at the staging name stays by its inode and its bytes"
        );
        assert_eq!(entries(dir), ["cell-record.tmp"], "regular: {regular}");
    }
}

/// The seal that a staging conflict refuses: at the writer's create, inside the refused publication, a regular
/// file of another writer takes the staging name, and another writer's file is renamed onto the record's name.
/// The staging file keeps its inode and its bytes. With `earlier`, a record stands at the name ahead of the
/// seal. Returns the state directory, the steps reached, the sealed end and the other writer's entry.
fn sealed_beside_a_conflict(
    earlier: bool,
    other: &'static [u8],
) -> (
    Scratch,
    Vec<super::binding::RecordStep>,
    super::record::Ended,
    (u64, u64),
) {
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let named = held.path().join(RECORD);
    if earlier {
        state::publish(&held.anchored(), RECORD, b"an earlier record\n").unwrap();
    }
    let staging = held.path().join("cell-record.tmp");
    let (planted, conflict) = (Planted::default(), Planted::default());
    let (seen, took) = (std::rc::Rc::clone(&planted), std::rc::Rc::clone(&conflict));
    let (renamed, staged, mut pending) = (named, staging.clone(), true);
    let observe = Box::new(move |step| {
        if step == super::binding::RecordStep::Create && std::mem::take(&mut pending) {
            std::fs::write(&staged, b"another writer's staging file").unwrap();
            took.set(Some(identity_of(&staged)));
            seen.set(Some(renamed_onto(&renamed, other)));
        }
    });
    let (refused, reached) = sealed_under(held.path(), end, vec![], observe);
    let planted = planted
        .get()
        .expect("the other writer's file took the name");
    assert_eq!(
        (
            Some(identity_of(&staging)),
            std::fs::read(&staging).unwrap()
        ),
        (conflict.get(), b"another writer's staging file".to_vec()),
        "the other writer's staging file stands with its inode and its bytes"
    );
    (held, reached, refused, planted)
}

/// Behind a staging conflict the seal's removal takes the file that stood at the record's name ahead of its
/// publication, and takes it only while the name holds that file. Where none stood there, a file that another
/// writer puts at the name inside the refused publication stays with its inode and its bytes: the seal
/// removes no entry by the record's name.
#[test]
fn a_seal_refused_by_a_staging_conflict_leaves_a_file_that_took_the_free_name_inside_its_publication()
 {
    let other = b"another writer's record\n";
    let (held, reached, refused, planted) = sealed_beside_a_conflict(false, other);
    let named = held.path().join(RECORD);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.to_vec()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
}

/// Behind a staging conflict the seal removes the earlier record only while the record's name still holds it.
/// A file that another writer renames over the earlier record inside the refused publication stays with its
/// inode and its bytes: the identity that the seal holds is no leave to unlink whatever stands at the name.
#[test]
fn a_seal_refused_by_a_staging_conflict_leaves_a_file_renamed_over_the_earlier_record_inside_its_publication()
 {
    let other = b"another writer's record\n";
    let (held, reached, refused, planted) = sealed_beside_a_conflict(true, other);
    let named = held.path().join(RECORD);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.to_vec()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
    assert_eq!(entries(held.path()), ["cell-record", "cell-record.tmp"]);
}

/// Where both publications fail ahead of their renames, no publication hands a file back, and the seal
/// retires by the identity of its own look: an earlier record that stood at the record's name ahead of the
/// first publication is removed, so no record of an earlier run stays beside an end that reads exit 1.
#[test]
fn a_seal_whose_publications_fail_ahead_of_their_renames_removes_the_earlier_record() {
    use super::binding::{RecordStep, Scripted};
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    state::publish(&held.anchored(), RECORD, b"an earlier record\n").unwrap();
    let unwritten = (RecordStep::Write, Scripted::Errno(libc::EIO));
    let outcomes = vec![unwritten, unwritten];
    let (refused, reached) = sealed_under(dir, end, outcomes, Box::new(|_| {}));
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert!(
        !reached.contains(&RecordStep::Rename),
        "premise: neither publication reached its rename: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        [""; 0],
        "the earlier record is gone, and nothing is staged"
    );
}

/// Behind a first publication that failed at its directory sync, the seal holds the file that publication
/// wrote, and it publishes no amended record where the record's name holds another. A file that another writer
/// renamed over the first record stays with its inode and its bytes: the publication's look behind the failed
/// sync tells it from the written file by device and inode, and no amended record is published over it. A
/// regular file that the other writer puts at the staging name behind the first rename keeps its inode and its
/// bytes: neither form of the writer unlinks the staging name behind its rename, and no amended publication
/// reaches that name.
#[test]
fn a_seal_whose_first_record_was_renamed_over_leaves_the_other_writer_s_file_and_amends_no_record()
{
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let (named, staging) = (dir.join(RECORD), dir.join("cell-record.tmp"));
    let other = b"another writer's record\n";
    // At the first publication's directory sync, which fails, another writer renames its file over the
    // record that the publication installed, and a regular file of another writer takes the staging
    // name, where a staging conflict would refuse an amended publication.
    let (planted, conflict) = (Planted::default(), Planted::default());
    let (seen, took) = (std::rc::Rc::clone(&planted), std::rc::Rc::clone(&conflict));
    let (renamed, staged, mut pending) = (named.clone(), staging.clone(), true);
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && std::mem::take(&mut pending) {
            seen.set(Some(renamed_onto(&renamed, other)));
            std::fs::write(&staged, b"another writer's staging file").unwrap();
            took.set(Some(identity_of(&staged)));
        }
    });
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (refused, reached) = sealed_under(dir, end, unsynced, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(
        refused.record["unsynced"], "Other",
        "the first publication reads a replacement"
    );
    let planted = planted
        .get()
        .expect("the other writer's file took the name");
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.to_vec()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
    assert_eq!(
        (
            Some(identity_of(&staging)),
            std::fs::read(&staging).unwrap()
        ),
        (conflict.get(), b"another writer's staging file".to_vec()),
        "the other writer's staging file stands with its inode and its bytes"
    );
}

/// Behind a first publication that failed at its directory sync and an amended publication that failed
/// ahead of its rename, the seal removes its own first record, which reads exit 0, from the record's name,
/// by the file that the first publication handed back. With `earlier`, a record of an earlier run stood at
/// the name ahead of the seal, and the first publication's rename replaced it: the seal's look holds that
/// earlier file, which the name no longer links, and the first record is removed all the same, so no record
/// of exit 0 stays beside an end that reads exit 1.
#[test]
fn a_seal_removes_its_own_first_record_behind_a_failed_amended_publication() {
    use super::binding::{RecordStep, Scripted};
    for earlier in [false, true] {
        let end = passing_end(&Scratch::new());
        let held = Scratch::new();
        let dir = held.path();
        if earlier {
            state::publish(&held.anchored(), RECORD, b"an earlier record\n").unwrap();
        }
        let stood = earlier.then(|| identity_of(&dir.join(RECORD)));
        // The writer syncs its file once in each publication, ahead of its rename: the first publication's
        // file sync passes and its directory sync fails, and the amended publication's file sync fails.
        let outcomes = vec![
            (RecordStep::DirectorySync, super::binding::eio_on(dir)),
            (RecordStep::FileSync, Scripted::Pass),
            (RecordStep::FileSync, Scripted::Errno(libc::EIO)),
        ];
        let installed = Planted::default();
        let (seen, named) = (std::rc::Rc::clone(&installed), dir.join(RECORD));
        let observe = Box::new(move |step| {
            if step == RecordStep::DirectorySync && seen.get().is_none() {
                seen.set(Some(identity_of(&named)));
            }
        });
        let (refused, reached) = sealed_under(dir, end, outcomes, observe);
        assert_eq!(
            (publications(&reached), refused.exit),
            (2, 1),
            "earlier: {earlier}: two publications, and the end reads exit 1"
        );
        assert_failure_record(&refused);
        assert!(
            installed.get().is_some() && installed.get() != stood,
            "earlier: {earlier}: premise: the first publication installed its record ahead of the failed \
             sync"
        );
        let creates = reached
            .iter()
            .enumerate()
            .filter(|(_, step)| **step == RecordStep::Create);
        let (amended, _) = creates.into_iter().nth(1).expect("two publications");
        assert!(
            reached[..amended].contains(&RecordStep::Rename)
                && !reached[amended..].contains(&RecordStep::Rename),
            "earlier: {earlier}: premise: the first publication's rename ran, and the amended publication \
             failed ahead of its own: {reached:?}"
        );
        assert_eq!(
            entries(dir),
            [""; 0],
            "earlier: {earlier}: the seal's first record is gone, and nothing is staged"
        );
    }
}

/// An error that follows the first publication's rename can read as a staging conflict: the publication's
/// reader takes every error of kind `AlreadyExists` for one. Behind such an error the seal publishes no
/// second time and removes the record that its publication installed, which reads exit 0, by the file
/// that the publication handed back.
#[test]
fn a_seal_removes_its_first_record_behind_an_error_past_the_rename_that_reads_as_a_staging_conflict()
 {
    use super::binding::{RecordStep, Scripted};
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let installed = std::rc::Rc::new(Cell::new(false));
    let (seen, named) = (std::rc::Rc::clone(&installed), dir.join(RECORD));
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && !seen.get() {
            seen.set(named.is_file());
        }
    });
    let exists = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EEXIST))];
    let (refused, reached) = sealed_under(dir, end, exists, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(refused.record["unsynced"], "AlreadyExists");
    assert!(
        installed.get(),
        "premise: the publication installed its record ahead of the failed sync"
    );
    assert_eq!(
        behind_sync(&reached, 1),
        [
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "behind the publication the seal unlinks once and syncs the state directory: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        [""; 0],
        "the seal's first record is gone, and nothing is staged"
    );
}

/// Behind a first publication that failed at its directory sync, a staging conflict that refuses the
/// amended publication leaves the seal's first record, which reads exit 0, at the record's name, with no
/// other writer's entry there. The seal removes it by the first publication's file, and the other writer's
/// staging file, which took the staging name behind the first rename, stays with its inode and its bytes.
#[test]
fn a_seal_removes_its_own_first_record_behind_an_amended_publication_that_a_staging_conflict_refuses()
 {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let (staging, mut pending) = (dir.join("cell-record.tmp"), true);
    let conflict = Planted::default();
    let (took, staged) = (std::rc::Rc::clone(&conflict), staging.clone());
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && std::mem::take(&mut pending) {
            std::fs::write(&staged, b"another writer's staging file").unwrap();
            took.set(Some(identity_of(&staged)));
        }
    });
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (refused, reached) = sealed_under(dir, end, unsynced, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1 + refused_creates(), 1),
        "one publication passes its create, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
    assert_eq!(
        renames.count(),
        1,
        "premise: the first rename ran, and the conflict refused the amended publication ahead of its \
             own: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-record.tmp"],
        "the seal's first record is gone, and the other writer's staging file stands"
    );
    assert_eq!(
        (
            Some(identity_of(&staging)),
            std::fs::read(&staging).unwrap()
        ),
        (conflict.get(), b"another writer's staging file".to_vec()),
        "with its inode and its bytes"
    );
}

/// Behind a failed amended publication the seal hands its retirement every file whose identity it holds,
/// the newest first. Where both publications fail at their directory syncs, behind their renames, the
/// record's name holds the amended record: the seal unlinks it and syncs the state directory once more,
/// and the first publication's file, which the name no longer holds, removes nothing, so no record of the
/// seal stays unsynced at the record's name over a first record that can read exit 0.
#[test]
fn a_seal_whose_publications_both_fail_at_their_directory_syncs_leaves_no_record() {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let unsynced = (RecordStep::DirectorySync, super::binding::eio_on(dir));
    let outcomes = vec![unsynced, unsynced];
    let (refused, reached) = sealed_under(dir, end, outcomes, Box::new(|_| {}));
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
    assert_eq!(renames.count(), 2, "premise: both renames ran: {reached:?}");
    assert_eq!(
        behind_sync(&reached, 2),
        [
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "behind the amended publication the seal unlinks once and syncs the state directory: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        [""; 0],
        "no record stays at the record's name, and nothing is staged"
    );
}

/// Behind a failed amended publication the seal hands its retirement every file it holds, the newest
/// first, and each removal takes its file only while the record's name holds it. Both publications fail at
/// their directory syncs, behind their renames, and at the amended publication's sync another writer
/// renames an entry onto the record's name, over the amended record. Where that entry is a link that the
/// other writer kept of the seal's first record, which reads exit 0, the seal removes it: the name holds
/// the first publication's file and not the amended publication's. Where the entry is a file of the other
/// writer, it stays with its inode and its bytes, and the seal, which removed nothing, syncs the state
/// directory once.
#[test]
fn a_seal_whose_first_record_returned_to_the_name_over_its_amended_record_leaves_no_record_of_exit_0()
 {
    use super::binding::RecordStep;
    for restored in [true, false] {
        let end = passing_end(&Scratch::new());
        let held = Scratch::new();
        let dir = held.path();
        let (named, kept) = (dir.join(RECORD), dir.join("kept"));
        let other = b"another writer's record\n";
        // At the first publication's sync the other writer keeps a link of the first record. At the
        // amended publication's sync, with the amended record at the name, it renames an entry over it.
        let seen = std::rc::Rc::new(Cell::new([None; 3]));
        let (saw, renamed, link, mut syncs) =
            (std::rc::Rc::clone(&seen), named.clone(), kept.clone(), 0);
        let observe = Box::new(move |step| {
            if step != RecordStep::DirectorySync {
                return;
            }
            syncs += 1;
            let [first, ..] = saw.get();
            if syncs == 1 {
                std::fs::hard_link(&renamed, &link).unwrap();
                saw.set([Some(identity_of(&renamed)), None, None]);
            } else if syncs == 2 {
                let amended = Some(identity_of(&renamed));
                let planted = match restored {
                    true => std::fs::rename(&link, &renamed).map(|()| identity_of(&renamed)),
                    false => Ok(renamed_onto(&renamed, other)),
                };
                saw.set([first, amended, Some(planted.unwrap())]);
            }
        });
        let unsynced = (RecordStep::DirectorySync, super::binding::eio_on(dir));
        let (refused, reached) = sealed_under(dir, end, vec![unsynced, unsynced], observe);
        assert_eq!(
            (publications(&reached), refused.exit),
            (2, 1),
            "two publications, and the end reads exit 1"
        );
        assert_failure_record(&refused);
        let [first, amended, planted] = seen.get().map(|seen| seen.expect("both syncs"));
        assert_ne!(
            first, amended,
            "premise: the amended record stood at the name at its sync"
        );
        if restored {
            assert_eq!(planted, first, "premise: the first record returned");
            assert_eq!(
                behind_sync(&reached, 2),
                [
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync,
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ],
                "the seal syncs the state directory behind the replaced publication, and then unlinks the \
                 first record and syncs the directory: {reached:?}"
            );
            assert_eq!(entries(dir), [""; 0], "no record of exit 0 stays");
        } else {
            assert_eq!(
                behind_sync(&reached, 2),
                [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
                "the seal removes nothing and syncs the state directory once: {reached:?}"
            );
            assert_eq!(
                (identity_of(&named), std::fs::read(&named).unwrap()),
                (planted, other.to_vec()),
                "the other writer's entry stands at the record's name with its inode and its bytes"
            );
            assert_eq!(entries(dir), ["cell-record", "kept"]);
        }
    }
}

/// Behind a replaced amended publication the seal hands its retirement every file it holds, the first
/// publication's among them. The first publication fails at its directory sync, behind its rename. At the amended
/// publication's rename a hard link of the first record takes the staging name: the rename of a link onto
/// the file it links changes nothing, the look behind the rename, the writer's in the head form and the
/// publication's own in the start form, reads another file than the one written, and the record's name
/// keeps the first record, which reads exit 0. The seal syncs the state directory behind the replaced
/// publication and then removes the first record by its identity.
#[test]
fn a_seal_whose_amended_rename_installed_a_link_of_its_first_record_leaves_no_record_of_exit_0() {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let (named, staging) = (dir.join(RECORD), dir.join("cell-record.tmp"));
    let first = Planted::default();
    let (seen, record, staged, mut renames) = (
        std::rc::Rc::clone(&first),
        named.clone(),
        staging.clone(),
        0,
    );
    let observe = Box::new(move |step| {
        if step == RecordStep::Rename {
            renames += 1;
            if renames == 2 {
                seen.set(Some(identity_of(&record)));
                std::fs::remove_file(&staged).unwrap();
                std::fs::hard_link(&record, &staged).unwrap();
            }
        }
    });
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (refused, reached) = sealed_under(dir, end, unsynced, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    let first = first
        .get()
        .expect("premise: the first record stood at the name at the amended rename");
    assert_eq!(
        identity_of(&staging),
        first,
        "premise: the amended rename changed nothing, and the link of the first record stays staged"
    );
    assert_eq!(
        behind_sync(&reached, 2),
        [
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync,
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "behind the replaced publication the seal syncs once and then unlinks its first record: \
             {reached:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-record.tmp"],
        "no record of exit 0 stays at the record's name"
    );
}

/// Another writer's act at the first rename of a script: it takes the staged file's place at the staging
/// name of `named`, with a hard link of the entry at `named` or, with `other`, with a file of those bytes.
/// The rename of a link onto the file it links changes nothing, and the rename of another file installs
/// it at `named`; the look behind the rename then reads another file than the one written, in both forms.
/// Returns the observer and the device and inode of the entry it staged.
fn staged_at_the_rename(
    named: &Path,
    other: Option<&'static [u8]>,
) -> (Box<dyn FnMut(super::binding::RecordStep)>, Planted) {
    let staged = Planted::default();
    let (seen, named, mut pending) = (std::rc::Rc::clone(&staged), named.to_owned(), true);
    let observe = Box::new(move |step| {
        if step != super::binding::RecordStep::Rename || !std::mem::take(&mut pending) {
            return;
        }
        let mut staging = named.clone().into_os_string();
        staging.push(".tmp");
        std::fs::remove_file(&staging).unwrap();
        match other {
            Some(bytes) => std::fs::write(&staging, bytes).unwrap(),
            None => std::fs::hard_link(&named, &staging).unwrap(),
        }
        seen.set(Some(identity_of(Path::new(&staging))));
    });
    (observe, staged)
}

/// Behind a replaced first publication the seal hands its retirement the file that this publication
/// returned and then the file of its look. An earlier record that reads exit 0 stands at the record's
/// name when the seal looks, and at the first publication's rename an entry takes the staged file's
/// place. With `linked` it is a hard link of the earlier record: the rename changes nothing and the
/// record's name keeps that record. The seal syncs the state directory once behind the replaced
/// publication and then removes the record by the identity of its look, so no record of exit 0 stays
/// beside the end of exit 1. Otherwise it is a file of another writer, which the rename installs: the
/// name holds no file of the seal, and that entry keeps its inode and its bytes behind the one sync.
#[test]
fn a_seal_whose_first_rename_installed_a_link_of_the_earlier_record_leaves_no_record_of_exit_0() {
    use super::binding::RecordStep;
    let other = b"another writer's record\n";
    let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
    for linked in [true, false] {
        let end = passing_end(&Scratch::new());
        let held = Scratch::new();
        let dir = held.path();
        let named = dir.join(RECORD);
        state::publish(&held.anchored(), RECORD, b"{\"exit\":0}\n").unwrap();
        let earlier = identity_of(&named);
        let (observe, staged) = staged_at_the_rename(&named, (!linked).then_some(other));
        let (refused, reached) = sealed_under(dir, end, vec![], observe);
        assert_eq!(
            (publications(&reached), refused.exit),
            (1, 1),
            "linked: {linked}: one publication, and the end reads exit 1"
        );
        assert_failure_record(&refused);
        let staged = staged.get().expect("an entry took the staging name");
        if linked {
            assert_eq!(
                (staged, identity_of(&dir.join("cell-record.tmp"))),
                (earlier, earlier),
                "premise: the rename changed nothing, and the link of the earlier record stays staged"
            );
            assert_eq!(
                behind_sync(&reached, 1),
                [
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync,
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ],
                "behind the replaced publication the seal syncs once and then unlinks the earlier \
                 record: {reached:?}"
            );
            assert_eq!(
                entries(dir),
                ["cell-record.tmp"],
                "no record of exit 0 stays at the record's name"
            );
        } else {
            assert_eq!(
                behind_sync(&reached, 1),
                synced,
                "the seal syncs the state directory once and unlinks nothing: {reached:?}"
            );
            assert_eq!(
                (identity_of(&named), std::fs::read(&named).unwrap()),
                (staged, other.to_vec()),
                "the other writer's entry stands at the record's name with its inode and its bytes"
            );
            assert_eq!(entries(dir), ["cell-record"]);
        }
    }
}

/// Behind a replaced amended publication the seal hands its retirement the file of its look as well, also
/// where the first publication returned no file. An earlier record that reads exit 0 stands at the
/// record's name when the seal looks, the first publication fails at its write, ahead of its rename, and
/// at the amended publication's rename a hard link of the earlier record takes the staged file's place.
/// That rename changes nothing, the record's name keeps the earlier record, and the seal removes it by
/// the identity of its look behind its one sync: no record of exit 0 stays beside the end of exit 1.
#[test]
fn a_seal_whose_amended_rename_installed_a_link_of_the_earlier_record_leaves_no_record_of_exit_0() {
    use super::binding::{RecordStep, Scripted};
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let named = dir.join(RECORD);
    state::publish(&held.anchored(), RECORD, b"{\"exit\":0}\n").unwrap();
    let earlier = identity_of(&named);
    let (observe, staged) = staged_at_the_rename(&named, None);
    let unwritten = vec![(RecordStep::Write, Scripted::Errno(libc::EIO))];
    let (refused, reached) = sealed_under(dir, end, unwritten, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
    assert_eq!(
        renames.count(),
        1,
        "premise: the first publication failed ahead of its rename: {reached:?}"
    );
    assert_eq!(
        (staged.get(), identity_of(&dir.join("cell-record.tmp"))),
        (Some(earlier), earlier),
        "premise: the amended rename changed nothing, and the link of the earlier record stays staged"
    );
    assert_eq!(
        behind_sync(&reached, 1),
        [
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync,
            RecordStep::Unlink,
            RecordStep::DirectoryOpen,
            RecordStep::DirectorySync
        ],
        "behind the replaced publication the seal syncs once and then unlinks the earlier record: \
         {reached:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-record.tmp"],
        "no record of exit 0 stays at the record's name"
    );
}

/// The seal whose retirement removes nothing: the first publication fails at its directory sync, behind
/// its rename, and the amended publication fails ahead of its rename, so the seal holds the first
/// publication's file alone. With `planted`, another writer puts its file at the record's name at the amended
/// publication's file sync, the step at which that publication fails; without it, the name is removed at the
/// first publication's directory sync. `outcomes` follow the script of the two publications.
/// Returns the state directory, the steps reached behind the amended publication's failed step, and the
/// other writer's entry.
fn sealed_behind_a_changed_name(
    planted: bool,
    other: &'static [u8],
    outcomes: Vec<(super::binding::RecordStep, super::binding::Scripted)>,
) -> (Scratch, Vec<super::binding::RecordStep>, Option<(u64, u64)>) {
    use super::binding::{RecordStep, Scripted};
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let took = Planted::default();
    let (at, nth) = match planted {
        true => (RecordStep::FileSync, 2),
        false => (RecordStep::DirectorySync, 1),
    };
    let (seen, renamed, mut visits) = (std::rc::Rc::clone(&took), dir.join(RECORD), 0);
    let observe = Box::new(move |step| {
        visits += usize::from(step == at);
        if step != at || visits != nth {
            return;
        }
        match planted {
            true => seen.set(Some(renamed_onto(&renamed, other))),
            false => std::fs::remove_file(&renamed).unwrap(),
        }
    });
    let mut script = vec![
        (RecordStep::DirectorySync, super::binding::eio_on(dir)),
        (RecordStep::FileSync, Scripted::Pass),
        (RecordStep::FileSync, Scripted::Errno(libc::EIO)),
    ];
    script.extend(outcomes);
    let (refused, reached) = sealed_under(dir, end, script, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
    assert_eq!(
        renames.count(),
        1,
        "premise: the first rename ran, and the amended publication failed ahead of its own: \
             {reached:?}"
    );
    let failed = reached
        .iter()
        .rposition(|step| *step == RecordStep::FileSync);
    let behind = reached[failed.expect("the amended publication's file sync") + 1..].to_vec();
    (held, behind, took.get())
}

/// A retirement that removes nothing leaves the seal's own renames to no removal's sync: where the
/// record's name holds another writer's file, or no entry, when the seal retires the file it holds, the
/// seal unlinks nothing and syncs the state directory once. The other writer's file keeps its inode and
/// its bytes.
#[test]
fn a_seal_whose_retirement_removes_nothing_syncs_the_state_directory_once() {
    use super::binding::RecordStep;
    let other = b"another writer's record\n";
    for planted in [true, false] {
        let (held, behind, took) = sealed_behind_a_changed_name(planted, other, vec![]);
        assert_eq!(
            behind,
            [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
            "planted: {planted}: no unlink, and one sync of the state directory"
        );
        let named = held.path().join(RECORD);
        match took {
            Some(took) => assert_eq!(
                (identity_of(&named), std::fs::read(&named).unwrap()),
                (took, other.to_vec()),
                "the other writer's entry stands at the record's name with its inode and its bytes"
            ),
            None => assert_eq!(entries(held.path()), [""; 0], "the name stays absent"),
        }
    }
}

const UNSYNCED_RETIREMENT: &str = "KESTRIKE_CELL_CASE_UNSYNCED_RETIREMENT";

/// Where the seal's sync behind a retirement that removed nothing fails, the seal says so on the error
/// stream, in a line of its own, and answers the failure with no write and no removal: the other writer's
/// entry keeps its inode and its bytes. The seal runs in a child of this case, as in the case of the sync
/// behind a replaced publication.
#[test]
fn a_seal_whose_sync_behind_a_retirement_that_removed_nothing_fails_says_so_and_leaves_the_entry() {
    use super::binding::{RecordStep, Scripted};
    let other = b"another writer's record\n";
    if started_as_the_child_of(UNSYNCED_RETIREMENT) {
        // The fixture's script fails the first publication's directory sync. The next directory sync is
        // the seal's own, behind its retirement, and fails as well.
        let unsettled = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
        let (held, behind, took) = sealed_behind_a_changed_name(true, other, unsettled);
        assert_eq!(
            behind,
            [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
            "no unlink, and one sync of the state directory"
        );
        let named = held.path().join(RECORD);
        assert_eq!(
            (identity_of(&named), std::fs::read(&named).unwrap()),
            (
                took.expect("the other writer's file took the name"),
                other.to_vec()
            ),
            "the other writer's entry stands at the record's name with its inode and its bytes"
        );
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::",
        "a_seal_whose_sync_behind_a_retirement_that_removed_nothing_fails_says_so_and_leaves_the_entry",
    );
    let said = said_by_the_child_of(case, UNSYNCED_RETIREMENT);
    let kind = io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(
        seal_s_sync_lines(&said),
        [format!("a retirement that removed nothing: {kind:?}")],
        "one line of the failed sync, with the sync's error: {said}"
    );
}

/// Behind a failed publication of the samples, `published` hands every file it holds to its removal, the
/// file that the publication wrote first and then the file of its look, and syncs the state directory
/// once where it removed nothing. Earlier samples stand at the name, and the publication fails at its
/// directory sync, behind its rename. At that sync another writer renames an entry over the written
/// samples: a link it kept of the earlier samples, which `published` then removes by the identity of its
/// look, or a file of its own, which stays with its inode and its bytes behind one sync and no unlink.
/// The publication hands the written file back behind its failed sync, and `published` hands it ahead of
/// the look's file, under both forms.
#[test]
fn a_failed_publication_of_the_samples_removes_each_file_it_holds_and_syncs_where_it_removes_nothing()
 {
    use super::binding::RecordStep;
    for restored in [true, false] {
        let _quiet = super::binding::spawn_quiet();
        let scratch = Scratch::new();
        let dir = scratch.path();
        let lock = OwnerLock::acquire(dir).expect("the owner lock of a fresh directory");
        let (named, kept) = (dir.join("cell-samples"), dir.join("kept"));
        std::fs::write(&named, b"an earlier run's samples\n").unwrap();
        std::fs::hard_link(&named, &kept).unwrap();
        let earlier = identity_of(&named);
        let other = b"another writer's samples\n";
        let planted = Planted::default();
        let (seen, renamed, link, mut pending) = (
            std::rc::Rc::clone(&planted),
            named.clone(),
            kept.clone(),
            true,
        );
        let observe = Box::new(move |step| {
            if step == RecordStep::DirectorySync && std::mem::take(&mut pending) {
                assert_ne!(
                    identity_of(&renamed),
                    earlier,
                    "premise: the written samples stand at the name at the publication's sync"
                );
                let took = match restored {
                    true => std::fs::rename(&link, &renamed).map(|()| identity_of(&renamed)),
                    false => Ok(renamed_onto(&renamed, other)),
                };
                seen.set(Some(took.unwrap()));
            }
        });
        let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
        let publish = || published(&lock, SAMPLES);
        let (digest, reached) = super::owner_tests::scripted(unsynced, observe, publish);
        assert!(digest.is_none(), "the publication failed");
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        let planted = planted
            .get()
            .expect("the other writer's entry took the name");
        if restored {
            assert_eq!(planted, earlier, "premise: the earlier samples returned");
            assert_eq!(
                behind_sync(&reached, 1),
                [
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ],
                "the removal of the look's file, behind the written file's: {reached:?}"
            );
            assert!(
                named.symlink_metadata().is_err(),
                "no samples stay at the samples' name"
            );
        } else {
            assert_eq!(
                behind_sync(&reached, 1),
                [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
                "no unlink, and one sync of the state directory: {reached:?}"
            );
            assert_eq!(
                (identity_of(&named), std::fs::read(&named).unwrap()),
                (planted, other.to_vec()),
                "the other writer's entry stands at the samples' name with its inode and its bytes"
            );
        }
        assert!(!dir.join("cell-samples.tmp").exists());
    }
}

/// A regular file of another writer at the samples' staging name keeps its inode and its bytes through a
/// publication of the samples that fails. Where the file stands there ahead of the publication, the writer's
/// exclusive create refuses the publication as a staging conflict, ahead of any rename. Where it takes the
/// name at the publication's directory sync, which fails behind the rename, the writer unlinks nothing at
/// the staging name, and `published` removes the samples that the publication installed by the file that
/// the publication handed back. Each row returns no digest and leaves no samples at the samples' name.
#[test]
fn a_failed_publication_of_the_samples_leaves_another_writer_s_file_at_the_staging_name() {
    use super::binding::RecordStep;
    for ahead in [true, false] {
        let _quiet = super::binding::spawn_quiet();
        let scratch = Scratch::new();
        let dir = scratch.path();
        let lock = OwnerLock::acquire(dir).expect("the owner lock of a fresh directory");
        let (named, staging) = (dir.join("cell-samples"), dir.join("cell-samples.tmp"));
        let plant = |staging: &Path| {
            std::fs::write(staging, b"another writer's staging file").unwrap();
            identity_of(staging)
        };
        let conflict = Planted::default();
        if ahead {
            conflict.set(Some(plant(&staging)));
        }
        let (took, staged, mut pending) = (std::rc::Rc::clone(&conflict), staging.clone(), !ahead);
        let observe = Box::new(move |step| {
            if step == RecordStep::DirectorySync && std::mem::take(&mut pending) {
                took.set(Some(plant(&staged)));
            }
        });
        let unsynced = match ahead {
            true => vec![],
            false => vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))],
        };
        let publish = || published(&lock, SAMPLES);
        let (digest, reached) = super::owner_tests::scripted(unsynced, observe, publish);
        assert!(digest.is_none(), "ahead: {ahead}: the publication failed");
        let renames = reached
            .iter()
            .filter(|(step, _)| *step == RecordStep::Rename);
        assert_eq!(
            renames.count(),
            usize::from(!ahead),
            "ahead: {ahead}: the renames: {reached:?}"
        );
        assert_eq!(
            (
                Some(identity_of(&staging)),
                std::fs::read(&staging).unwrap()
            ),
            (conflict.get(), b"another writer's staging file".to_vec()),
            "ahead: {ahead}: the other writer's staging file stands with its inode and its bytes"
        );
        assert!(
            named.symlink_metadata().is_err(),
            "ahead: {ahead}: no samples stay at the samples' name"
        );
    }
}

/// Behind a replaced publication of the samples, `published` hands its removal the file that the
/// publication wrote and then the file of its look, as behind every other failed publication. Earlier
/// samples stand at the samples' name when `published` looks, and at the publication's rename an entry
/// takes the staged file's place. With `linked` it is a hard link of the earlier samples: the rename
/// changes nothing, the name keeps the earlier samples, and `published` removes them by the identity of
/// its look. Otherwise it is a file of another writer, which the rename installs: every removal finds
/// another file at the name, that entry keeps its inode and its bytes, and `published` syncs the state
/// directory once. Each row returns no digest.
#[test]
fn a_replaced_publication_of_the_samples_removes_the_earlier_samples_and_syncs_where_it_removes_nothing()
 {
    use super::binding::RecordStep;
    let other = b"another writer's samples\n";
    for linked in [true, false] {
        let _quiet = super::binding::spawn_quiet();
        let scratch = Scratch::new();
        let dir = scratch.path();
        let lock = OwnerLock::acquire(dir).expect("the owner lock of a fresh directory");
        let (named, staging) = (dir.join("cell-samples"), dir.join("cell-samples.tmp"));
        std::fs::write(&named, b"an earlier run's samples\n").unwrap();
        let earlier = identity_of(&named);
        let (observe, staged) = staged_at_the_rename(&named, (!linked).then_some(other));
        let publish = || published(&lock, SAMPLES);
        let (digest, reached) = super::owner_tests::scripted(vec![], observe, publish);
        assert!(digest.is_none(), "linked: {linked}: the publication failed");
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        let staged = staged.get().expect("an entry took the staging name");
        if linked {
            assert_eq!(
                (staged, identity_of(&staging)),
                (earlier, earlier),
                "premise: the rename changed nothing, and the link of the earlier samples stays staged"
            );
            assert_eq!(
                behind_sync(&reached, 1),
                [
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ],
                "the removal of the look's file, behind the written file's: {reached:?}"
            );
            assert!(
                named.symlink_metadata().is_err(),
                "no samples stay at the samples' name"
            );
        } else {
            assert_eq!(
                behind_sync(&reached, 1),
                [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
                "no unlink, and one sync of the state directory: {reached:?}"
            );
            assert_eq!(
                (identity_of(&named), std::fs::read(&named).unwrap()),
                (staged, other.to_vec()),
                "the other writer's entry stands at the samples' name with its inode and its bytes"
            );
            assert!(!staging.exists());
        }
    }
}

/// Behind a first publication that another writer's entry replaced at the record's name, the seal writes
/// nothing over that entry and removes nothing: the name holds no file of the seal, and the entry keeps its
/// inode and its bytes. The seal syncs the
/// state directory once behind that publication's return, and the end reads exit 1 with `unsynced`.
#[test]
fn a_seal_whose_publication_was_replaced_leaves_the_entry_at_the_record_s_name_with_its_inode_and_bytes()
 {
    use super::binding::RecordStep;
    // The end holds a measure, so the returned end shows that the failure cleared it.
    let mut end = passing_end(&Scratch::new());
    end.measures.push("MEASURE a row".to_owned());
    end.record["measures"] = 1.into();
    let held = Scratch::new();
    let dir = held.path();
    let named = dir.join(RECORD);
    let other = b"another writer's record\n";
    // Another writer puts its file at the record's name behind the seal's rename, at the writer's directory
    // sync: ahead of the writer's own sync and, in the head form, behind the writer's look at the name, which
    // the start form's writer does not take.
    let (observe, planted) = replaced_at_a_sync_by(named.clone(), other.to_vec());
    let (refused, reached) = sealed_under(dir, end, vec![], observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(
        behind_sync(&reached, 1),
        [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
        "behind the publication the seal syncs the state directory once, and writes, renames and unlinks \
         nothing: {reached:?}"
    );
    let planted = planted
        .get()
        .expect("the other writer's file took the name");
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.to_vec()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
}

/// `published_at_a_failed_sync` publishes `line` at the record's name of an empty directory through
/// [`state::published`]. The publication's directory sync fails, and `change`, given the record's path, makes the
/// observer that takes the name from the written file at that sync. Returns the publication's error, beside which
/// the publication hands back the file that stood at the name ahead of that change.
fn published_at_a_failed_sync(
    line: &[u8],
    change: impl FnOnce(PathBuf) -> Box<dyn FnMut(super::binding::RecordStep)>,
) -> io::Error {
    let held = Scratch::new();
    let dir = held.path();
    let named = dir.join(RECORD);
    let sync = super::binding::RecordStep::DirectorySync;
    let unsynced = (sync, super::binding::eio_on(dir));
    let wrote = Planted::default();
    let (seen, mut change) = (std::rc::Rc::clone(&wrote), change(named.clone()));
    let observe = Box::new(move |step| {
        if step == sync && seen.get().is_none() {
            seen.set(Some(identity_of(&named)));
        }
        change(step);
    });
    let publish = || state::published(dir, RECORD, line);
    let ((written, published), reached) =
        super::owner_tests::scripted(vec![unsynced], observe, publish);
    assert!(
        reached.contains(&(sync, Some(unsynced.1))),
        "premise: the directory sync fails: {reached:?}"
    );
    let written = written.expect("the written file is handed back beside the error");
    assert_eq!(
        Some(held_identity(&written)),
        wrote.get(),
        "the file handed back is the one that this publication installed"
    );
    published.expect_err("the directory sync fails")
}

/// The seal of a first publication whose directory sync fails while a file of another writer takes the record's
/// name, ahead of the publication's own look. `other` makes that file's bytes from the record's. The
/// publication's look reads a replacement, so the seal publishes no amended record: it syncs the state
/// directory once behind that publication, its retirement removes nothing, since the name holds no file of the
/// seal, and the other writer's entry keeps its inode and its bytes. The end's `unsynced` word is the
/// replacement's kind and not the failed sync's.
fn sealed_over_a_file_put_at_the_failed_sync(other: fn(&[u8]) -> Vec<u8>) {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let line = end.text().into_bytes();
    let other = other(&line);
    let held = Scratch::new();
    let dir = held.path();
    let named = dir.join(RECORD);
    let (observe, planted) = replaced_at_a_sync_by(named.clone(), other.clone());
    let unsynced = (RecordStep::DirectorySync, super::binding::eio_on(dir));
    let inputs = inputs(dir);
    let seal = || sealed(&inputs, end, true);
    let (refused, reached) = super::owner_tests::scripted(vec![unsynced], observe, seal);
    let synced = reached.iter().find(|(step, _)| *step == unsynced.0);
    assert_eq!(
        synced,
        Some(&(unsynced.0, Some(unsynced.1))),
        "premise: the publication's directory sync fails"
    );
    let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
    assert_eq!(
        (publications(&reached), refused.exit),
        (1, 1),
        "one publication, and the end reads exit 1: {reached:?}"
    );
    assert_failure_record(&refused);
    assert_eq!(refused.record["unsynced"], "Other", "{}", refused.record);
    assert_eq!(
        behind_sync(&reached, 1),
        [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
        "behind the publication the seal syncs the state directory once, and writes, renames and unlinks \
         nothing: {reached:?}"
    );
    let planted = planted
        .get()
        .expect("the other writer's file took the name");
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.clone()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
    assert_eq!(
        entries(dir),
        [RECORD],
        "nothing is staged, and nothing is aside"
    );
    let refused = published_at_a_failed_sync(&line, |named| replaced_at_a_sync_by(named, other).0);
    assert!(state::replaced(&refused), "{refused}");
}

/// Another writer's file that takes the record's name at the first publication's failed directory sync is
/// neither written over by the seal's amended record nor removed.
#[test]
fn a_seal_writes_nothing_over_a_file_that_took_the_name_at_its_failed_directory_sync() {
    sealed_over_a_file_put_at_the_failed_sync(|_| b"another writer's record\n".to_vec());
}

/// The publication tells a replacement by device and inode: another writer's file that holds the seal's own
/// bytes under another inode stays, as a file of other bytes does.
#[test]
fn a_seal_writes_nothing_over_a_file_of_its_own_bytes_that_took_the_name_at_its_failed_directory_sync()
 {
    sealed_over_a_file_put_at_the_failed_sync(<[u8]>::to_vec);
}

/// An absent name is no replacement. Where the record's name is removed at the first publication's failed
/// directory sync, ahead of the publication's own look, the publication returns the writer's error, with the
/// typed cause that the head form gives it, and not that of its look. The seal publishes its amended record,
/// which writes over nobody's file at the vacant name: the record of exit 1 stands there, and the seal removes
/// nothing.
#[test]
fn a_seal_whose_record_was_removed_at_its_failed_directory_sync_leaves_its_amended_record() {
    use super::binding::RecordStep;
    let removed = |named: PathBuf| -> Box<dyn FnMut(RecordStep)> {
        let mut pending = true;
        Box::new(move |step| {
            if step == RecordStep::DirectorySync && std::mem::take(&mut pending) {
                std::fs::remove_file(&named).unwrap();
            }
        })
    };
    let end = passing_end(&Scratch::new());
    let eio = io::Error::from_raw_os_error(libc::EIO).kind();
    let mut expected = end.record.clone();
    expected["exit"] = 1.into();
    expected["measures"] = 0.into();
    expected["verdict"] = serde_json::Value::Null;
    expected["unsynced"] = format!("{eio:?}").into();
    let held = Scratch::new();
    let dir = held.path();
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (amended, reached) = sealed_under(dir, end, unsynced, removed(dir.join(RECORD)));
    assert_eq!(
        (publications(&reached), amended.exit),
        (2, 1),
        "two publications, and the end reads exit 1: {reached:?}"
    );
    assert_eq!(amended.record, expected);
    assert!(!reached.contains(&RecordStep::Unlink), "{reached:?}");
    assert_eq!(
        state::read(dir, RECORD).unwrap(),
        Some(format!("{expected}\n")),
        "the amended record stands at the record's name"
    );
    let refused = published_at_a_failed_sync(b"a record\n", removed);
    assert_eq!(
        (refused.kind(), state::replaced(&refused)),
        (eio, false),
        "the failed sync's error, and no replacement: {refused}"
    );
    assert_eq!(
        super::binding::installed_unsynced(&refused),
        refused_creates() == 0,
        "the head form's error keeps its typed cause: {refused}"
    );
}

const UNSYNCED_SEAL: &str = "KESTRIKE_CELL_CASE_UNSYNCED_SEAL";

/// Whether this process is the child that the case of `variable` started: the variable holds the number of this
/// process's parent. Under any other value of the variable the case runs as the parent.
fn started_as_the_child_of(variable: &str) -> bool {
    let parent = std::os::unix::process::parent_id().to_string();
    std::env::var(variable).is_ok_and(|by| by == parent)
}

/// Runs `case` alone in a child of the test executable, with this process's number under `variable`, and
/// returns the child's error stream. The parent restores the default disposition of `SIGCHLD` ahead of the
/// spawn and starts the child through the cell's launcher, under the launcher's limit.
///
/// # Panics
///
/// Panics where the child is unfinished at the limit or does not pass its one case.
fn said_by_the_child_of(case: &str, variable: &str) -> String {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let said = scratch.path().join("stderr");
    let mut child = super::tools_tests::launcher(case, &said);
    child.env(variable, std::process::id().to_string());
    let ran = super::commands_tests::ran_as_a_child(case, child, true, super::measure::clock_us);
    let said = super::tools_tests::error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    assert!(
        status.success() && printed.contains("test result: ok. 1 passed;"),
        "the child's seal: {status:?}\n{printed}{said}"
    );
    said
}

/// The lines of `said` in which the record's seal says a failed sync of the state directory, each from the
/// act that the sync follows.
fn seal_s_sync_lines(said: &str) -> Vec<&str> {
    let opening = "measure: cell-record: the state directory's sync behind ";
    (said.lines())
        .filter_map(|line| line.strip_prefix(opening))
        .collect()
}

/// Where the seal's sync of the state directory behind a replaced publication fails, the seal says so on the
/// error stream and answers the failure with no write and no removal: the other writer's entry keeps its
/// inode and its bytes. The seal runs in a child of this case, whose error stream the case reads. The child is
/// the process whose parent's number the variable holds: it seals in a directory it makes itself and takes no
/// path from its environment, and under any other value of the variable the case runs as the parent.
#[test]
fn a_seal_whose_sync_behind_a_replaced_publication_fails_says_so_and_leaves_the_entry() {
    use super::binding::{RecordStep, Scripted};
    let other = b"another writer's record\n";
    if started_as_the_child_of(UNSYNCED_SEAL) {
        let held = Scratch::new();
        let dir = held.path();
        let named = dir.join(RECORD);
        let (observe, planted) = replaced_at_a_sync_by(named.clone(), other.to_vec());
        // The writer's directory sync passes, and the next one, the seal's own, fails.
        let sync = RecordStep::DirectorySync;
        let outcomes = vec![(sync, Scripted::Pass), (sync, super::binding::eio_on(dir))];
        let end = passing_end(&Scratch::new());
        let (refused, reached) = sealed_under(dir, end, outcomes, observe);
        assert_failure_record(&refused);
        assert_eq!(
            behind_sync(&reached, 1),
            [RecordStep::DirectoryOpen, sync],
            "{reached:?}"
        );
        let planted = planted
            .get()
            .expect("the other writer's file took the name");
        assert_eq!(
            (identity_of(&named), std::fs::read(&named).unwrap()),
            (planted, other.to_vec()),
            "the other writer's entry stands at the record's name with its inode and its bytes"
        );
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::",
        "a_seal_whose_sync_behind_a_replaced_publication_fails_says_so_and_leaves_the_entry",
    );
    let said = said_by_the_child_of(case, UNSYNCED_SEAL);
    let kind = io::Error::from_raw_os_error(libc::EIO).kind();
    assert_eq!(
        seal_s_sync_lines(&said),
        [format!("a replaced publication: {kind:?}")],
        "one line of the failed sync, with the sync's error: {said}"
    );
}

/// Behind a first publication that failed at the directory's sync, an amended publication that another
/// writer's entry replaced at the record's name is followed by no write and by no removal of that entry: the
/// entry keeps its inode and its bytes. The seal syncs the state directory once behind the amended
/// publication's return and hands its retirement the files it holds: the name holds none of them, so nothing
/// is unlinked and no second sync follows. The end reads
/// exit 1 with `unsynced`.
#[test]
fn a_seal_whose_amended_publication_was_replaced_leaves_the_entry_at_the_record_s_name_with_its_inode_and_bytes()
 {
    use super::binding::RecordStep;
    let end = passing_end(&Scratch::new());
    let held = Scratch::new();
    let dir = held.path();
    let named = dir.join(RECORD);
    let other = b"another writer's record\n";
    // The first publication fails at its directory sync, behind its rename. Another writer puts its file at
    // the record's name at the amended publication's directory sync, the seal's second: in the head form,
    // behind that writer's look at the name, which the start form's writer does not take.
    let planted = Planted::default();
    let (seen, renamed, mut syncs) = (std::rc::Rc::clone(&planted), named.clone(), 0);
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync {
            syncs += 1;
            if syncs == 2 {
                seen.set(Some(renamed_onto(&renamed, other)));
            }
        }
    });
    let unsynced = vec![(RecordStep::DirectorySync, super::binding::eio_on(dir))];
    let (refused, reached) = sealed_under(dir, end, unsynced, observe);
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert_eq!(
        behind_sync(&reached, 2),
        [RecordStep::DirectoryOpen, RecordStep::DirectorySync],
        "behind the amended publication the seal syncs the state directory once, and writes, renames and \
         unlinks nothing: {reached:?}"
    );
    let planted = planted
        .get()
        .expect("the other writer's file took the name");
    assert_eq!(
        (identity_of(&named), std::fs::read(&named).unwrap()),
        (planted, other.to_vec()),
        "the other writer's entry stands at the record's name with its inode and its bytes"
    );
}

#[test]
fn the_kernel_read_waits_for_the_volume_and_names_its_one_result() {
    assert_eq!(read_label(Ok(4096)), "ok");
    assert_eq!(read_label(Ok(512)), "Short 512");
    let conflict = read_label(Err(io::Error::from_raw_os_error(libc::EBADE)));
    assert!(
        conflict.ends_with(&format!("errno {}", libc::EBADE)),
        "{conflict}"
    );
    assert_ne!(
        conflict,
        read_label(Err(io::Error::from_raw_os_error(libc::EIO)))
    );
    assert_eq!(
        node_serial(Path::new("/sys"), libc::makedev(259, 3)),
        PathBuf::from("/sys/dev/block/259:3/device/serial")
    );
    let (mut probes, pauses) = (0, Cell::new(0));
    let third = || {
        probes += 1;
        (probes == 3).then_some("ok")
    };
    let read = awaited(third, &mut clock(), 20, |_, wake| {
        assert!(wake <= 20);
        pauses.set(pauses.get() + 1);
    });
    assert_eq!((read, pauses.get()), (Some("ok"), 2));
    let absent = awaited(|| None::<u8>, &mut clock(), 20, |_, _| {});
    assert_eq!(absent, None);
    let unread = awaited(
        || None::<u8>,
        &mut || None,
        20,
        |_, _| panic!("a pause with no clock"),
    );
    assert_eq!(unread, None);
    let late = || -> Option<u8> { panic!("a probe at the limit") };
    assert_eq!(awaited(late, &mut || Some(20), 20, |_, _| {}), None);
}

#[test]
fn the_tools_binary_that_runs_is_the_file_whose_digest_is_recorded() {
    let scratch = Quoted::new();
    let mut inputs = inputs(scratch.path());
    let link = scratch.anchored().join("tools");
    let aside = Scratch::new();
    let copy = shell_in(&aside);
    symlink(&copy, &link).unwrap();
    inputs.tools = link.clone();
    let held = pinned(&inputs).unwrap();
    let shell = sha256_through(&File::open(&copy).unwrap()).unwrap();
    assert_eq!(held.sha256(), shell);
    assert_eq!(inputs.tools, link);
    std::fs::remove_file(&link).unwrap();
    symlink("/bin/false", &link).unwrap();
    let golden = scratch.path().join("golden");
    std::fs::write(&golden, TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}", shell_word(&golden)));
    let workload = Tape::parse(TAPE).unwrap().header().workload_sha256.clone();
    let tape = taped(
        (&inputs, &held),
        ("made", &workload),
        ([8, 9, 8], 1 << 20),
        (&mut clock(), u64::MAX),
    );
    assert_eq!(tape, Ok(Tape::parse(TAPE).unwrap()));
    drop(held);

    inputs.tools = scratch.path().join("golden");
    assert_eq!(pinned(&inputs).err(), unpinned(&inputs));
    std::fs::set_permissions(&copy, PermissionsExt::from_mode(0o644)).unwrap();
    inputs.tools = copy.clone();
    assert_eq!(pinned(&inputs).err(), unpinned(&inputs));
    std::fs::set_permissions(&copy, PermissionsExt::from_mode(0o755)).unwrap();
    let kept = pinned(&inputs).unwrap();
    assert_eq!(kept.sha256(), shell);
    assert_eq!(kept.unchanged((&mut clock(), u64::MAX)), Ok(()));
    std::fs::write(&copy, "two").unwrap();
    assert!(kept.unchanged((&mut clock(), u64::MAX)).is_err());
    let script = scratch.path().join("script");
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).unwrap();
    inputs.tools = script;
    assert_eq!(pinned(&inputs).err(), unpinned(&inputs));
    inputs.tools = scratch.path().to_owned();
    assert_eq!(pinned(&inputs).err(), unpinned(&inputs));
    scratch.held();
}

#[test]
fn an_input_file_above_its_bound_is_refused_and_the_digests_are_taken() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let mut whole = super::inputs_tests::admitted(&scratch);
    let copy = PathBuf::from(&whole["KESTRIKE_CELL_TOOLS"]);
    let workload = scratch.path().join("workload.json");
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        (read.inputs.targets.as_ref(), read.targets_sha256()),
        (None, None)
    );
    let shell = sha256_through(&File::open(&copy).unwrap()).unwrap();
    let own = sha256_through(&File::open(std::env::current_exe().unwrap()).unwrap()).unwrap();
    assert_eq!(
        (
            read.tools.as_ref().unwrap().sha256(),
            read.executable_sha256
        ),
        (shell.as_str(), own)
    );
    assert_eq!(read.inputs.tools, copy);

    let padded = format!(
        "{}{}",
        super::measure_tests::WORKLOAD,
        " ".repeat(1024 * 1024)
    );
    std::fs::write(&workload, &padded).unwrap();
    let long = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).err();
    assert_eq!(long, unread("WORKLOAD", &workload));
    std::fs::write(&workload, super::measure_tests::WORKLOAD).unwrap();
    let targets = scratch.path().join("targets.json");
    std::fs::write(&targets, "{}").unwrap();
    whole.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    whole.insert(
        "KESTRIKE_CELL_TARGETS".to_owned(),
        targets.to_str().unwrap().to_owned(),
    );
    let read = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(read.targets_sha256(), Some(sha256_of(b"{}").as_str()));
    let stated = "RECORD's targets_sha256 is the SHA-256 of the copy's bytes, null for a run with no \
                  targets file, and a copy that cannot be made or sealed refuses KESTRIKE_CELL_TARGETS \
                  as an unreadable targets file does.";
    assert!(USAGE.replace('\n', " ").contains(stated));
    std::fs::write(&targets, &padded).unwrap();
    let long = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).err();
    assert_eq!(long, unread("TARGETS", &targets));
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), "/dev/null".to_owned());
    let special =
        on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).err();
    assert_eq!(special, unread("WORKLOAD", Path::new("/dev/null")));
    assert!(!state.exists());
}

/// A targets copy whose memory file the kernel refuses ends the preflight with `KESTRIKE_CELL_TARGETS`, as an unreadable targets file does. When the filter denies `memfd_create`, the baseline passes the preflight beside its refused tools image, so the candidate's refusal comes from the creation of the targets copy.
#[test]
fn a_targets_copy_that_cannot_be_made_is_refused_as_an_unreadable_targets_file() {
    let limit = std::time::Duration::from_secs(super::commands_tests::CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let baseline = super::inputs_tests::admitted(&scratch);
    let targets = scratch.path().join("t");
    std::fs::write(&targets, "{}").unwrap();
    let path = |path: &Path| path.to_str().unwrap().to_owned();
    let mut candidate = baseline.clone();
    candidate.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    candidate.insert("KESTRIKE_CELL_TARGETS".to_owned(), path(&targets));
    let read = |given: &std::collections::HashMap<String, String>| {
        cell_checked(&|name| given.get(name).cloned().map(Into::into))
    };
    let copied = on_low_cpus(|| read(&candidate).map(|preflight| preflight.tools.is_ok()));
    assert_eq!(copied, Ok(true), "premise: the copy is made with no filter");
    let filtered = on_low_cpus(|| {
        super::tools_tests::refuse_calls(&[libc::SYS_memfd_create]);
        let tools_refused = read(&baseline).map(|preflight| preflight.tools.is_err());
        (tools_refused, read(&candidate).err())
    });
    let rule = "a file the check copies into a sealed memory file: the copy gave PermissionDenied";
    let refused = Some(format!("KESTRIKE_CELL_TARGETS: {}: {rule}", path(&targets)));
    assert_eq!(filtered, (Ok(true), refused));
    assert!(!state.exists());
}

#[test]
fn a_metadata_prefix_that_fills_the_volume_is_refused_ahead_of_any_effect() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let mut whole = super::measure_tests::variables(&state);
    let workload = scratch.path().join("workload.json");
    let populous = super::measure_tests::WORKLOAD.replace(
        "\"population_objects\":8",
        "\"population_objects\":16777216",
    );
    assert_ne!(populous, super::measure_tests::WORKLOAD);
    std::fs::write(&workload, populous).unwrap();
    let path = workload.to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), path);
    let refused = on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)))
        .err()
        .unwrap();
    let named = "KESTRIKE_CELL_WORKLOAD: bytes: the metadata prefix fills the volume";
    assert_eq!(refused, named);
    assert!(!state.exists());
}

#[test]
fn a_run_cut_by_an_unacknowledged_fill_or_at_the_samples_limit_ends_with_exit_1() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let mut refusing = super::phases_tests::plan();
    refusing.shape.keys = 3;
    let cut = super::phases_tests::ran(&refusing, &scratch).0;
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let named = end.record["cut"].as_str().unwrap();
    assert!(
        named.starts_with("load: fill of key ") && named.ends_with(" refused"),
        "{named}"
    );
    assert_eq!(end.record["measures"], 0);

    let mut bounded = super::phases_tests::plan();
    bounded.samples_limit = 2000;
    let cut = super::phases_tests::ran(&bounded, &scratch).0;
    assert!(cut.samples.text().len() <= 2000 && !cut.samples.whole());
    let end = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    let named = end.record["cut"].as_str().unwrap();
    assert_eq!(named, "samples: the file would pass 2000 bytes");
}

#[test]
fn the_samples_are_published_under_the_owner_lock_with_their_digest() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let other = OwnerLock::acquire(dir).unwrap();
    let claim = Claim::of(&other).unwrap();
    let samples = Some(SAMPLES);
    let (unlocked, unwritten) = published_admitted(dir, &claim, &mut None, samples);
    assert!(unlocked.is_none() && unwritten.is_none());
    assert!(!dir.join("cell-samples").exists());
    let digest = published(&other, SAMPLES);
    assert_eq!(digest, Some(sha256_of(SAMPLES.as_bytes())));
    assert!(OwnerLock::acquire(dir).is_err());
    drop(other);
    std::fs::remove_file(dir.join("cell-samples")).unwrap();
    let taken = |(lock, digest): (Option<OwnerLock>, Option<String>)| lock.zip(digest);
    let written = freed(|| {
        let published = published_admitted(dir, &claim, &mut None, samples);
        taken(published).ok_or("the owner lock".to_owned())
    });
    let (lock, digest) = written.unwrap();
    assert_eq!(digest, sha256_of(SAMPLES.as_bytes()));
    let held = state::read(dir, "cell-samples").unwrap();
    assert_eq!(held.as_deref(), Some(SAMPLES));
    assert!(OwnerLock::acquire(dir).is_err());
    let entry = dir.join("cell-samples");
    std::fs::remove_file(&entry).unwrap();
    symlink("/nonexistent/samples", &entry).unwrap();
    let unwritten = published(&lock, SAMPLES);
    assert!(unwritten.is_none());
    assert!(entry.symlink_metadata().is_err());
    // A directory at the samples' name is no entry of the look: the refused publication leaves it where it
    // stands and takes nothing aside.
    std::fs::create_dir(&entry).unwrap();
    let stood = identity_of(&entry);
    assert!(published(&lock, SAMPLES).is_none());
    assert!(entry.is_dir() && identity_of(&entry) == stood);
    assert!(!dir.join(state::aside_name("cell-samples")).exists());
    std::fs::remove_dir(&entry).unwrap();
    drop(lock);
    assert!(persisted(dir).is_ok());
    assert!(persisted(&dir.join("absent/below")).is_err());
    assert!(persisted(Path::new("state")).is_ok());
}

/// Behind a failed publication of the samples, `published` takes an entry from the samples' name only while
/// that name holds a file it holds, and unlinks it at a name aside under the limit that `state::unlinked`
/// states. A
/// file that another writer puts at the samples' name inside a publication that fails ahead of its rename
/// stays with its inode and its bytes, from either start: with no samples at the name ahead of the
/// publication, `published` holds no file, and with earlier samples there it holds the file of its look,
/// which the name no longer holds. In the second start it removed nothing with a file in hand, and syncs the
/// state directory once.
#[test]
fn a_file_that_another_writer_puts_at_the_samples_name_inside_a_failed_publication_stays() {
    use super::binding::{RecordStep, Scripted};
    for earlier in [false, true] {
        let _quiet = super::binding::spawn_quiet();
        let scratch = Scratch::new();
        let dir = scratch.path();
        let lock = OwnerLock::acquire(dir).expect("the owner lock of a fresh directory");
        let named = dir.join("cell-samples");
        if earlier {
            std::fs::write(&named, b"an earlier run's samples\n").unwrap();
        }
        let other = b"another writer's samples\n";
        let planted = Planted::default();
        let (seen, renamed, mut pending) = (std::rc::Rc::clone(&planted), named.clone(), true);
        let observe = Box::new(move |step| {
            if step == RecordStep::Create && std::mem::take(&mut pending) {
                seen.set(Some(renamed_onto(&renamed, other)));
            }
        });
        let unwritten = vec![(RecordStep::Write, Scripted::Errno(libc::EIO))];
        let publish = || published(&lock, SAMPLES);
        let (digest, reached) = super::owner_tests::scripted(unwritten, observe, publish);
        assert!(
            digest.is_none(),
            "earlier: {earlier}: the publication failed"
        );
        let reached: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        assert!(
            !reached.contains(&RecordStep::Rename) && !reached.contains(&RecordStep::Unlink),
            "earlier: {earlier}: the publication failed ahead of its rename, and nothing is unlinked: \
             {reached:?}"
        );
        let synced = reached
            .iter()
            .filter(|step| **step == RecordStep::DirectorySync);
        assert_eq!(
            synced.count(),
            usize::from(earlier),
            "earlier: {earlier}: one sync behind a removal that removed nothing, and none with no file \
             held: {reached:?}"
        );
        let planted = planted
            .get()
            .expect("the other writer's file took the name");
        assert_eq!(
            (identity_of(&named), std::fs::read(&named).unwrap()),
            (planted, other.to_vec()),
            "earlier: {earlier}: the other writer's entry stands at the samples' name with its inode and \
             its bytes"
        );
        assert!(!dir.join("cell-samples.tmp").exists());
    }
}

#[test]
fn the_first_identity_record_is_claimed_and_a_second_claim_leaves_it() {
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let first = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let second = identity(&inputs.base(), "vol0abd", "nvme1n1");
    assert!(claimed(dir, &first).unwrap());
    assert!(!claimed(dir, &second).unwrap());
    assert!(!claimed(dir, &first).unwrap());
    let held = state::read(dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(first.as_str()));
    let entries = std::fs::read_dir(dir).unwrap().count();
    assert_eq!(entries, 1);
}

#[test]
fn an_identity_claim_refuses_a_name_that_holds_another_file_than_the_one_it_wrote() {
    use super::ledger::linked;
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    let mismatch = |dir: &Path| {
        let named = format!(
            "{} is another entry than the file written",
            dir.join("cell-identity").display()
        );
        Err(Unclaimed::Refused(named))
    };

    let scratch = Scratch::new();
    let dir = scratch.path();
    let unnamed = |file: &File, named: &Path| {
        assert_eq!(
            file.metadata()?.nlink(),
            1,
            "the written file has the mark's name"
        );
        assert_eq!(entries(dir), ["cell-identity.tmp"], "the mark stands alone");
        let written = (file.metadata()?.dev(), file.metadata()?.ino());
        assert_eq!(identity_of(&dir.join("cell-identity.tmp")), written);
        linked(file, named)
    };
    assert_eq!(
        super::measure::claimed_by(dir, &line, unnamed, state::sync_directory),
        Ok(true)
    );
    assert_eq!(entries(dir), ["cell-identity"]);
    let claimed = std::fs::symlink_metadata(dir.join("cell-identity")).unwrap();
    assert_eq!(claimed.permissions().mode() & 0o7777, 0o600, "the mode");

    for (bytes, what) in [(&line, "the same bytes"), (&other, "other bytes")] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let replacement = dir.join("replacement");
        std::fs::write(&replacement, bytes).unwrap();
        let replaced = identity_of(&replacement);
        let swapped = |file: &File, named: &Path| {
            assert_ne!((file.metadata()?.dev(), file.metadata()?.ino()), replaced);
            std::fs::hard_link(&replacement, named)?;
            std::fs::remove_file(&replacement)
        };
        let refused = super::measure::claimed_by(dir, &line, swapped, state::sync_directory);
        assert_eq!(refused, mismatch(dir), "{what}");
        let named = dir.join("cell-identity");
        assert_eq!(
            identity_of(&named),
            replaced,
            "{what}: the other file is kept"
        );
        assert_eq!(entries(dir), ["cell-identity"], "{what}");
    }

    let scratch = Scratch::new();
    let dir = scratch.path();
    let aliased = |file: &File, named: &Path| {
        linked(file, &dir.join("alias"))?;
        symlink(dir.join("alias"), named)
    };
    let refused = super::measure::claimed_by(dir, &line, aliased, state::sync_directory);
    assert_eq!(refused, mismatch(dir), "a link to the written file");
    let link = std::fs::symlink_metadata(dir.join("cell-identity")).unwrap();
    assert!(link.file_type().is_symlink(), "the link is kept");
    assert_eq!(
        entries(dir),
        ["alias", "cell-identity"],
        "the mark is removed"
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    let removed = |file: &File, named: &Path| {
        linked(file, named)?;
        std::fs::remove_file(named)
    };
    let refused = super::measure::claimed_by(dir, &line, removed, state::sync_directory);
    assert!(
        matches!(&refused, Err(Unclaimed::Refused(why)) if why.contains("os error 2")),
        "a name removed behind the link: {refused:?}"
    );
    assert!(entries(dir).is_empty(), "no name stays");

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let named = dir.join("cell-identity");
    let (observe, planted) = replaced_at_a_sync_by(named.clone(), b"other\n".to_vec());
    let (refused, _) = super::owner_tests::scripted(Vec::new(), observe, || {
        super::measure::claimed_by(&dir, &line, linked, state::sync_directory)
    });
    assert_eq!(
        refused,
        mismatch(&dir),
        "a name replaced during the directory sync"
    );
    let held = std::fs::read_to_string(&named).unwrap();
    assert_eq!(held, "other\n", "the replacement is kept");
    assert_eq!(Some(identity_of(&named)), planted.get(), "by its inode");
    assert_eq!(entries(&dir), ["cell-identity"], "the mark is removed");
}

/// A claim that stops or ends `Left` while `cell-identity` and `cell-identity.tmp` both link its file reads as
/// unresolved to the next admission. A claim that leaves a mark of one link reads as cut: the admission removes the mark
/// and claims.
#[test]
fn a_claim_killed_between_its_link_and_its_verdict_reads_as_unresolved_to_the_next_command() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let scratch = Scratch::new();
    let line = identity(&inputs(scratch.path()).base(), "vol0abc", "nvme1n1");
    let both = ["cell-identity", "cell-identity.tmp"];
    let next = |dir: &Path| admitted(dir, &line, Binding::Bind);
    let held = |dir: &Path| state::read(dir, "cell-identity").unwrap();

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &line);
    let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
    let written = identity_of(&named);
    assert_eq!(next(dir), unresolved(), "the killed claim");
    assert_eq!(entries(dir), both, "both names stay");
    assert_eq!(identity_of(&named), written, "the killed claim's file");
    assert_eq!(identity_of(&mark), written, "one file");
    assert_eq!(held(dir).as_deref(), Some(line.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    assert_eq!(
        next(dir),
        Ok(()),
        "the cut claim's mark is removed and the next claim stands"
    );
    assert_eq!(entries(dir), ["cell-identity"], "the identity alone");
    assert_eq!(held(dir).as_deref(), Some(line.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    let earlier = identity(&inputs(dir).base(), "vol0abd", "nvme1n1");
    assert_ne!(earlier, line, "premise: the cut claim held another line");
    cut(dir, &earlier);
    assert_eq!(
        next(dir),
        Ok(()),
        "a cut mark of another line is removed and the next claim stands"
    );
    assert_eq!(entries(dir), ["cell-identity"], "the identity alone");
    let claimed_line = held(dir);
    assert_eq!(claimed_line.as_deref(), Some(line.as_str()), "its own line");

    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(claimed(dir, &line), Ok(true));
    assert_eq!(
        entries(dir),
        ["cell-identity"],
        "a resolved claim leaves no mark"
    );
    assert_eq!(next(dir), Ok(()), "the resolved claim is admitted");
    let canonical = std::fs::canonicalize(dir).unwrap();
    let reserved = collides(&canonical, &canonical.join("cell-identity.tmp")).unwrap();
    assert!(reserved, "a measured target never takes the mark's name");

    let scratch = Scratch::new();
    let dir = scratch.path();
    let removing = || panic!("killed ahead of the mark's removal");
    state::TAKING.set(Some(Box::new(removing)));
    let ended = catch_unwind(AssertUnwindSafe(|| claimed(dir, &line)));
    assert_eq!(killed_at(ended), "killed ahead of the mark's removal");
    let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
    let written = identity_of(&named);
    assert_eq!(next(dir), unresolved(), "a claim killed behind its verdict");
    assert_eq!(entries(dir), both);
    assert_eq!(identity_of(&named), written, "the claim's file");
    assert_eq!(identity_of(&mark), written, "one file");
    assert_eq!(held(dir).as_deref(), Some(line.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    let removing = || panic!("killed inside the admission's removal");
    state::TAKING.set(Some(Box::new(removing)));
    let ended = catch_unwind(AssertUnwindSafe(|| next(dir)));
    assert_eq!(killed_at(ended), "killed inside the admission's removal");
    assert_eq!(entries(dir), ["cell-identity.tmp"], "the cut mark stays");
    assert_eq!(
        next(dir),
        Ok(()),
        "the next admission removes it and claims"
    );
    assert_eq!(entries(dir), ["cell-identity"]);

    let scratch = Scratch::new();
    let (dir, moved) = (scratch.path().join("state"), scratch.path().join("moved"));
    std::fs::create_dir(&dir).unwrap();
    let unread = |file: &File, named: &Path| {
        super::ledger::linked(file, named)?;
        std::fs::rename(&dir, &moved)?;
        std::fs::write(&dir, "")
    };
    let left = super::measure::claimed_by(&dir, &line, unread, state::sync_directory);
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&moved, &dir).unwrap();
    let unread_entry = "cell-identity was linked, and the entry at its name is unread: ";
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unread_entry)),
        "the identity's name read as no directory's entry: {left:?}"
    );
    assert_eq!(entries(&dir), both, "a Left claim keeps its mark");
    assert_eq!(next(&dir), unresolved(), "the Left claim");
    assert_eq!(entries(&dir), both);

    let scratch = Scratch::new();
    let dir = scratch.path();
    let unsynced = |_: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(libc::EIO)) };
    let left = super::measure::claimed_by(dir, &line, super::ledger::linked, unsynced);
    let unproven = "cell-identity was linked and unsynced, and its removal is unproven: ";
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unproven)),
        "{left:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-identity.tmp"],
        "the identity is unlinked"
    );
    let mark = std::fs::symlink_metadata(dir.join("cell-identity.tmp")).unwrap();
    assert_eq!(mark.nlink(), 1, "the kept mark has one link");
    assert_eq!(next(dir), Ok(()), "no identity of the Left claim stands");
    assert_eq!(entries(dir), ["cell-identity"]);

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &line);
    std::fs::hard_link(dir.join("cell-identity.tmp"), dir.join("third")).unwrap();
    assert_eq!(
        next(dir),
        unresolved(),
        "a killed claim's file under a third link"
    );
    let three = ["cell-identity", "cell-identity.tmp", "third"];
    assert_eq!(entries(dir), three, "each name stays");
    let mark = std::fs::symlink_metadata(dir.join("cell-identity.tmp")).unwrap();
    assert_eq!(mark.nlink(), 3, "on one file");
}

/// `admitted` preserves `cell-identity.tmp` when it returns `Refused` for another run's directory or a bound volume
/// lacking `cell-identity`. For a directory, dangling symlink, or FIFO at `cell-identity.tmp`, `admitted` returns
/// `Left` within 30 seconds.
#[test]
fn the_admission_leaves_the_mark_of_a_directory_it_refuses_and_refuses_a_mark_it_cannot_read() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    let both = ["cell-identity", "cell-identity.tmp"];
    let another = Err(Unclaimed::Refused(
        "the state directory is of another run, cycle, size or device".to_owned(),
    ));
    let bound = Err(Unclaimed::Refused(
        "the state directory holds a bound volume and no identity record".to_owned(),
    ));
    let elsewhere =
        |dir: &Path| std::fs::rename(dir.join("cell-identity"), dir.join("moved")).unwrap();

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    let mark = identity_of(&dir.join("cell-identity.tmp"));
    std::fs::write(dir.join("cell-identity"), &other).unwrap();
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        another,
        "a cut mark beside another run's identity"
    );
    assert_eq!(entries(dir), both);
    assert_eq!(
        identity_of(&dir.join("cell-identity.tmp")),
        mark,
        "the cut mark stays"
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &other);
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        another,
        "another run's killed claim"
    );
    assert_eq!(entries(dir), both);
    elsewhere(dir);
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        another,
        "its identity moved away"
    );
    assert_eq!(
        admitted(dir, &other, Binding::Bind),
        unresolved(),
        "for its own run"
    );
    assert_eq!(
        admitted(dir, &other, Binding::Reuse),
        bound,
        "for its own bound volume"
    );
    assert_eq!(entries(dir), ["cell-identity.tmp", "moved"]);

    for held in [
        format!("{line}x"),
        format!("{line}{line}"),
        line[..line.len() - 1].to_owned(),
        String::new(),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        killed(dir, &held);
        elsewhere(dir);
        assert_eq!(
            admitted(dir, &line, Binding::Bind),
            another,
            "a two-link mark of other bytes: {held:?}"
        );
        assert_eq!(entries(dir), ["cell-identity.tmp", "moved"], "{held:?}");
    }

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &other);
    elsewhere(dir);
    std::fs::write(dir.join("cell-identity"), &line).unwrap();
    let mark = identity_of(&dir.join("cell-identity.tmp"));
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        another,
        "another run's killed claim beside the command's own identity"
    );
    let beside = ["cell-identity", "cell-identity.tmp", "moved"];
    assert_eq!(entries(dir), beside);
    assert_eq!(
        identity_of(&dir.join("cell-identity.tmp")),
        mark,
        "the other run's mark stays"
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    assert_eq!(
        admitted(dir, &line, Binding::Reuse),
        bound,
        "a cut mark of a bound volume"
    );
    assert_eq!(entries(dir), ["cell-identity.tmp"]);

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    let mark = identity_of(&dir.join("cell-identity.tmp"));
    std::fs::create_dir(dir.join("cell-identity")).unwrap();
    let unread = admitted(dir, &line, Binding::Bind);
    assert!(
        matches!(&unread, Err(Unclaimed::Refused(why)) if why.starts_with("KESTRIKE_CELL_STATE: ")),
        "an unread identity beside a cut mark: {unread:?}"
    );
    assert_eq!(entries(dir), both);
    assert_eq!(
        identity_of(&dir.join("cell-identity.tmp")),
        mark,
        "the cut mark stays"
    );

    type Plant = fn(&Path);
    let planted: [(&str, Plant, &str); 3] = [
        (
            "a directory",
            |mark| std::fs::create_dir(mark).unwrap(),
            "is no regular file",
        ),
        (
            "a link",
            |mark| symlink("cell-identity", mark).unwrap(),
            "is unread: ",
        ),
        ("a fifo", super::inputs_tests::fifo, "is no regular file"),
    ];
    for (what, plant, opening) in planted {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        plant(&dir.join("cell-identity.tmp"));
        let (sent, answered) = std::sync::mpsc::channel();
        let (at, own) = (dir.clone(), line.clone());
        std::thread::spawn(move || sent.send(admitted(&at, &own, Binding::Bind)));
        let deadline = std::time::Duration::from_secs(30);
        let refused = answered
            .recv_timeout(deadline)
            .expect("the admission answers");
        let opened = format!("cell-identity.tmp {opening}");
        assert!(
            matches!(&refused, Err(Unclaimed::Left(why)) if why.starts_with(&opened)),
            "{what}: {refused:?}"
        );
        assert_eq!(entries(&dir), ["cell-identity.tmp"], "{what} stays");
    }
}

/// Claim and admission remove `cell-identity.tmp` only when the path still names the file they hold. A failed removal
/// turns a claimed verdict and the admission into `Left` and an already claimed verdict into `Refused`.
#[test]
fn a_mark_is_removed_only_as_the_claim_s_file_and_a_failed_removal_reaches_the_verdict() {
    use super::binding::{RecordStep, Scripted};
    let sync = RecordStep::DirectorySync;
    let (pass, eio) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let scratch = Scratch::new();
    let line = identity(&inputs(scratch.path()).base(), "vol0abc", "nvme1n1");
    let unproven = "cell-identity.tmp's removal behind the claim's verdict is unproven: ";
    let unremoved = "cell-identity.tmp of a cut claim has an unproven removal: ";
    let replaced = |dir: &Path| {
        let mark = dir.join("cell-identity.tmp").display().to_string();
        format!("{mark} is another entry than the file written")
    };
    let only_mark = vec![std::ffi::OsString::from("cell-identity.tmp")];

    let scratch = Scratch::new();
    let dir = scratch.path();
    let outcomes = vec![(sync, pass), (sync, pass), (sync, eio)];
    let claim = || claimed(dir, &line);
    let (left, _) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), claim);
    assert!(
        matches!(&left, Err(Unclaimed::Left(why))
            if why.starts_with(unproven) && why.ends_with("(os error 5)")),
        "the removal's sync fails behind a claimed verdict: {left:?}"
    );
    assert_eq!(entries(dir), ["cell-identity"]);
    assert_eq!(admitted(dir, &line, Binding::Bind), Ok(()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    std::fs::write(dir.join("cell-identity"), &line).unwrap();
    let outcomes = vec![(sync, pass), (sync, eio)];
    let claim = || claimed(dir, &line);
    let (refused, _) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), claim);
    let stood = format!("cell-identity stood; {unproven}");
    assert!(
        matches!(&refused, Err(Unclaimed::Refused(why))
            if why.starts_with(&stood) && why.ends_with("(os error 5)")),
        "the removal's sync fails behind an already claimed verdict: {refused:?}"
    );
    assert_eq!(entries(dir), ["cell-identity"]);

    let scratch = Scratch::new();
    let dir = scratch.path();
    let mark = dir.join("cell-identity.tmp");
    std::fs::write(&mark, "another\n").unwrap();
    let planted = identity_of(&mark);
    let refused = super::measure::claimed_by(dir, &line, no_identity_link, state::sync_directory);
    assert!(
        matches!(&refused, Err(Unclaimed::Refused(why))
            if why.starts_with("cell-identity.tmp: ") && why.contains("os error 17")),
        "an entry at the mark's name: {refused:?}"
    );
    assert_eq!(
        (entries(dir), identity_of(&mark)),
        (only_mark.clone(), planted)
    );

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let mark = dir.join("cell-identity.tmp");
    let (named, side, at) = (dir.join("cell-identity"), dir.join("side"), mark.clone());
    let mut planted = false;
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && named.exists() && !planted {
            std::fs::write(&side, "another\n").unwrap();
            std::fs::rename(&side, &at).unwrap();
            planted = true;
        }
    });
    let (left, _) = super::owner_tests::scripted(Vec::new(), observe, || claimed(&dir, &line));
    assert!(
        matches!(&left, Err(Unclaimed::Left(why))
            if why.starts_with(unproven) && why.ends_with(&replaced(&dir))),
        "a mark replaced behind the identity's link: {left:?}"
    );
    let kept = std::fs::read_to_string(&mark).unwrap();
    assert_eq!(kept, "another\n", "the other mark stays");
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(line.as_str()));
    let both = ["cell-identity", "cell-identity.tmp"];
    assert_eq!(entries(&dir), both, "no aside name stays");
    assert_eq!(
        admitted(&dir, &line, Binding::Bind),
        Ok(()),
        "the next admission reads the one-link entry at the mark's name as a cut claim's"
    );
    assert_eq!(entries(&dir), ["cell-identity"], "and removes it");
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(line.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    let aside = format!("cell-identity.tmp.{}.aside", std::process::id());
    std::fs::write(dir.join(&aside), "kept\n").unwrap();
    let left = claimed(dir, &line);
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unproven)),
        "an entry at the removal's aside name: {left:?}"
    );
    let stood = ["cell-identity", "cell-identity.tmp", aside.as_str()];
    assert_eq!(entries(dir), stood, "both names and the entry stay");
    assert_eq!(admitted(dir, &line, Binding::Bind), unresolved());
    assert_eq!(entries(dir), stood);
    let kept = std::fs::read_to_string(dir.join(&aside)).unwrap();
    assert_eq!(kept, "kept\n", "the entry at the aside name");

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    let left = with_one_failed_directory_sync(|| admitted(dir, &line, Binding::Bind));
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unremoved)),
        "the admission's removal is unsynced: {left:?}"
    );
    assert!(
        entries(dir).is_empty(),
        "the mark is unlinked ahead of the sync"
    );

    let already = |dir: &Path| {
        assert_eq!(claimed(dir, &line), Ok(true));
        let removing = || panic!("killed ahead of the mark's removal");
        state::TAKING.set(Some(Box::new(removing)));
        let again = || claimed(dir, &line);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(again));
        assert_eq!(killed_at(ended), "killed ahead of the mark's removal");
        let mark = std::fs::symlink_metadata(dir.join("cell-identity.tmp")).unwrap();
        assert_eq!(mark.nlink(), 1, "an already claimed verdict's mark");
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    already(dir);
    let beside = admitted(dir, &line, Binding::Bind);
    assert_eq!(
        beside,
        Ok(()),
        "a cut mark beside the command's own identity"
    );
    assert_eq!(entries(dir), ["cell-identity"]);
    let scratch = Scratch::new();
    let dir = scratch.path();
    already(dir);
    let standing = identity_of(&dir.join("cell-identity"));
    let left = with_one_failed_directory_sync(|| admitted(dir, &line, Binding::Bind));
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unremoved)),
        "the removal beside the command's own identity is unsynced: {left:?}"
    );
    assert_eq!(entries(dir), ["cell-identity"], "the identity alone");
    assert_eq!(identity_of(&dir.join("cell-identity")), standing);
    let held = state::read(dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(line.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    cut(&dir, &line);
    let (mark, side) = (dir.join("cell-identity.tmp"), dir.join("side"));
    let swap = move || {
        std::fs::write(&side, "another\n").unwrap();
        std::fs::rename(&side, &mark).unwrap();
    };
    state::TAKING.set(Some(Box::new(swap)));
    let left = admitted(&dir, &line, Binding::Bind);
    assert!(
        matches!(&left, Err(Unclaimed::Left(why))
            if why.starts_with(unremoved) && why.ends_with(&replaced(&dir))),
        "a mark replaced between the admission's check and its rename: {left:?}"
    );
    let kept = std::fs::read_to_string(dir.join("cell-identity.tmp")).unwrap();
    assert_eq!((entries(&dir), kept.as_str()), (only_mark, "another\n"));
    assert_eq!(
        admitted(&dir, &line, Binding::Bind),
        Ok(()),
        "the next admission removes the one-link entry and claims"
    );
    assert_eq!(entries(&dir), ["cell-identity"]);
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(line.as_str()));
}

/// Where a claim killed before its verdict holds the device's serial, the measure reports `identity-unsynced` and
/// removes `cell-samples`. Where it holds another serial, the measure refuses the directory as another run's and
/// `cell-samples` stays.
#[test]
fn the_measure_cuts_its_own_unresolved_claim_and_refuses_another_run_s() {
    let _quiet = super::binding::spawn_quiet();
    let own = "identity-unsynced: cell-identity's claim of an earlier command has no verdict";
    let another = "the state directory is of another run, cycle, size or device";
    for (serial, refusal, samples) in [
        ("vol0abc", own, None),
        ("vol0abd", another, Some("samples\n")),
    ] {
        let scratch = Scratch::new();
        let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
        std::fs::write(dir.join("cell-samples"), "samples\n").unwrap();
        let earlier = identity(&inputs.base(), serial, "nvme1n1");
        killed(dir, &earlier);
        let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
        let run = || {
            let admitted = admit_by(&inputs.base(), owner(dir), fresh, claimed)?;
            let begun = begun(dir, &admitted.device, admitted.left);
            begun.map_err(|(why, _)| why)
        };
        assert_eq!(freed(run), Err(refusal.to_owned()), "{serial}");
        let kept = state::read(dir, "cell-samples").unwrap();
        assert_eq!(kept.as_deref(), samples, "{serial}");
        let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
        assert_eq!(
            identity_of(&named),
            identity_of(&mark),
            "{serial}: both names stay"
        );
    }
}

#[test]
fn the_measure_refuses_a_tmpfs_state_directory_ahead_of_its_device_probe() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let inputs = inputs(dir);
    std::fs::write(dir.join("cell-samples"), "samples\n").unwrap();
    let admitted = |kind: libc::c_long| {
        let _typed = super::binding::typed_as(dir, Ok(kind));
        let probed = Cell::new(false);
        let probe = |_: &OwnerLock| {
            probed.set(true);
            Err("probed".to_owned())
        };
        let admitted = admit_by(&inputs.base(), owner(dir), probe, claimed).map(drop);
        (admitted, probed.get(), entries(dir))
    };
    let left = vec!["bind.lock".into(), "cell-samples".into()];
    assert_eq!(
        [admitted(libc::TMPFS_MAGIC), admitted(libc::XFS_SUPER_MAGIC)],
        [
            (
                Err(format!(
                    "KESTRIKE_CELL_STATE: {}: StateDirectory",
                    super::measure::HELD_STATE
                )),
                false,
                left.clone()
            ),
            (Err("KESTRIKE_CELL_DEVICE: probed".to_owned()), true, left),
        ],
        "(the admission, the probe run, the entries left) with the state directory read as tmpfs, then as XFS"
    );
    let kept = state::read(dir, "cell-samples").unwrap();
    assert_eq!(kept.as_deref(), Some("samples\n"));
}

/// A volatile root that is a symlink includes the state directories beneath its target.
#[test]
fn the_measure_refuses_a_state_directory_below_a_volatile_root_s_link_target_ahead_of_its_device_probe()
 {
    use std::os::unix::fs::DirBuilderExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let target = scratch.path().join("target");
    let state = target.join("state");
    let made = std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&state);
    made.unwrap();
    let run = scratch.path().join("var-run");
    symlink(&target, &run).unwrap();
    std::fs::write(state.join("cell-samples"), "samples\n").unwrap();
    let inputs = inputs(&state);
    let admitted = |root: PathBuf| {
        let _root = super::binding::volatile_at(root);
        let probed = Cell::new(false);
        let probe = |_: &OwnerLock| {
            probed.set(true);
            Err("probed".to_owned())
        };
        let admitted = admit_by(&inputs.base(), owner(&state), probe, claimed).map(drop);
        (admitted, probed.get())
    };
    assert_eq!(
        [admitted(run), admitted(scratch.path().join("elsewhere"))],
        [
            (
                Err(format!(
                    "KESTRIKE_CELL_STATE: {}: StateDirectory",
                    super::measure::HELD_STATE
                )),
                false
            ),
            (Err("KESTRIKE_CELL_DEVICE: probed".to_owned()), true),
        ],
        "(the admission, the probe run) with the volatile root a link to the state directory's parent, then a \
         root that names no directory"
    );
    let kept = state::read(&state, "cell-samples").unwrap();
    assert_eq!(kept.as_deref(), Some("samples\n"));
}

#[test]
fn an_identity_the_admission_refuses_outranks_a_mark_that_alone_reads_left() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let base = inputs(scratch.path()).base();
    let line = identity(&base, "vol0abc", "nvme1n1");
    let other = identity(&base, "vol0abd", "nvme1n1");
    let another = "the state directory is of another run, cycle, size or device";
    let refused = Err(Unclaimed::Refused(another.to_owned()));
    let beside = ["cell-identity", "cell-identity.tmp", "moved"];
    let elsewhere =
        |dir: &Path| std::fs::rename(dir.join("cell-identity"), dir.join("moved")).unwrap();

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &line);
    elsewhere(dir);
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        unresolved(),
        "premise: the mark alone reads Left"
    );
    std::fs::write(dir.join("cell-identity"), &other).unwrap();
    let mark = identity_of(&dir.join("cell-identity.tmp"));
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        refused,
        "an unresolved claim of the command's line beside another run's identity"
    );
    assert_eq!(entries(dir), beside);
    assert_eq!(identity_of(&dir.join("cell-identity.tmp")), mark);
    let standing = state::read(dir, "cell-identity").unwrap();
    assert_eq!(standing.as_deref(), Some(other.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    std::fs::create_dir(dir.join("cell-identity.tmp")).unwrap();
    let alone = admitted(dir, &line, Binding::Bind);
    assert!(
        matches!(&alone, Err(Unclaimed::Left(_))),
        "premise: the mark alone reads Left: {alone:?}"
    );
    std::fs::write(dir.join("cell-identity"), &other).unwrap();
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        refused,
        "a mark that is no regular file beside another run's identity"
    );
    assert_eq!(entries(dir), ["cell-identity", "cell-identity.tmp"]);
    let standing = state::read(dir, "cell-identity").unwrap();
    assert_eq!(standing.as_deref(), Some(other.as_str()));

    let scratch = Scratch::new();
    let dir = scratch.path();
    killed(dir, &line);
    elsewhere(dir);
    std::fs::create_dir(dir.join("cell-identity")).unwrap();
    let unread = admitted(dir, &line, Binding::Bind);
    assert!(
        matches!(&unread, Err(Unclaimed::Refused(why)) if why.starts_with("KESTRIKE_CELL_STATE: ")),
        "an unread identity beside an unresolved claim of the command's line: {unread:?}"
    );
    assert_eq!(entries(dir), beside);

    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
    for (name, bytes) in standing {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    killed(dir, &identity(&inputs.base(), "vol0abc", "nvme1n1"));
    let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
    std::fs::rename(&named, dir.join("moved")).unwrap();
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    std::fs::write(&named, &other).unwrap();
    let kept = (identity_of(&named), identity_of(&mark));
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let run = || {
        let admitted = admit_by(&inputs.base(), owner(dir), fresh, claimed)?;
        let begun = begun(dir, &admitted.device, admitted.left);
        begun.map_err(|(why, _)| why)
    };
    assert_eq!(
        freed(run),
        Err(another.to_owned()),
        "the device's unresolved mark beside another run's identity"
    );
    for (name, bytes) in standing {
        let held = state::read(dir, name).unwrap();
        assert_eq!(held.as_deref(), Some(bytes), "{name} survives");
    }
    assert_eq!((identity_of(&named), identity_of(&mark)), kept);
    assert_eq!(identity_of(&mark), identity_of(&dir.join("moved")));
}

#[test]
fn the_files_of_an_earlier_run_are_removed_behind_the_admission() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let names = ["cell-record", "cell-samples"];
    for stale in names {
        std::fs::write(dir.join(stale), "an earlier run's file\n").unwrap();
    }
    std::fs::write(dir.join("cell-identity"), "kept\n").unwrap();
    let earlier = "6f2a9a1c-0000-4000-8000-000000000001";
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    mark(dir, earlier).unwrap();
    let unstopped = retired(dir, earlier).unwrap_err();
    assert!(unstopped.contains("reboot the host"), "{unstopped}");
    for stale in names.iter().chain(&["cell-unstopped"]) {
        assert!(dir.join(stale).exists(), "{stale}");
    }
    assert_eq!(retired(dir, later), Ok(()));
    for stale in names.iter().chain(&["cell-unstopped"]) {
        assert!(!dir.join(stale).exists(), "{stale}");
    }
    assert!(dir.join("cell-identity").exists());
    assert_eq!(retired(dir, later), Ok(()));
    std::fs::create_dir(dir.join("cell-samples")).unwrap();
    std::fs::write(dir.join("cell-record"), "an earlier run's record\n").unwrap();
    mark(dir, earlier).unwrap();
    assert!(
        retired(dir, later)
            .unwrap_err()
            .starts_with("cell-samples: ")
    );
    let kept = std::fs::read_to_string(dir.join("cell-record")).unwrap();
    assert_eq!(kept, "an earlier run's record\n");
    assert!(dir.join("cell-unstopped").exists());
}

/// A removal takes an entry aside to a name that holds this process's number, and refuses where an entry
/// stands at that name. An earlier process of this number that stopped between its rename aside and its
/// unlink leaves such an entry. `retired` removes it ahead of the run, at the record's and at the samples'
/// aside name, so the seal's retirement finds the name free: a record of exit 0 that stands at the record's
/// name when the seal looks is removed by the identity of that look where both publications fail ahead of
/// their renames, and, with `own`, a record of exit 0 that the seal's first publication installed ahead of
/// its failed directory sync is removed by the file that the publication handed back where the amended
/// publication fails ahead of its rename. No record stays at the record's name. An
/// aside name of another entry or of another process stays, and a directory at one of the two aside names
/// refuses the sweep with nothing removed.
#[test]
fn a_file_at_this_process_s_aside_names_is_removed_ahead_of_the_run_and_the_seal_retires_its_record()
 {
    use super::binding::{RecordStep, Scripted};
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    for own in [false, true] {
        let held = Scratch::new();
        let dir = held.path();
        let asides = [RECORD, "cell-samples"].map(state::aside_name);
        let mut others = [
            state::aside_name("cell-identity"),
            "cell-record.0.aside".to_owned(),
        ];
        others.sort();
        for left in asides.iter().chain(&others) {
            std::fs::write(dir.join(left), "an earlier process's file\n").unwrap();
        }
        assert_eq!(retired(dir, later), Ok(()));
        let end = passing_end(&Scratch::new());
        let unwritten = (RecordStep::Write, Scripted::Errno(libc::EIO));
        let outcomes = match own {
            true => vec![
                (RecordStep::DirectorySync, super::binding::eio_on(dir)),
                (RecordStep::FileSync, Scripted::Pass),
                (RecordStep::FileSync, Scripted::Errno(libc::EIO)),
            ],
            false => {
                state::publish(&held.anchored(), RECORD, b"{\"exit\":0}\n").unwrap();
                vec![unwritten, unwritten]
            }
        };
        let (refused, reached) = sealed_under(dir, end, outcomes, Box::new(|_| {}));
        assert_eq!(
            (publications(&reached), refused.exit),
            (2, 1),
            "own: {own}: two publications, and the end reads exit 1"
        );
        assert_failure_record(&refused);
        let renames = reached.iter().filter(|step| **step == RecordStep::Rename);
        assert_eq!(
            renames.count(),
            usize::from(own),
            "own: {own}: premise: the first publication's rename alone ran, or none: {reached:?}"
        );
        assert_eq!(
            entries(dir),
            others.each_ref().map(String::as_str),
            "own: {own}: the sweep removed both aside names of this process, no record of exit 0 stays at \
             the record's name, and the other aside names stand"
        );
        std::fs::create_dir(dir.join(&asides[1])).unwrap();
        std::fs::write(dir.join(RECORD), "an earlier run's record\n").unwrap();
        assert_eq!(
            retired(dir, later),
            Err(format!("{}: no regular file", asides[1])),
            "a directory at the samples' aside name"
        );
        assert!(
            dir.join(RECORD).exists(),
            "nothing is removed behind the refusal"
        );
    }
}

/// The sweep takes this process's two aside names ahead of every check that can refuse at another name, so
/// the seal of a run that the sweep refuses finds those names free. A file stands at the record's aside
/// name of this process, a directory at the samples' name and an earlier run's record of exit 0 at the
/// record's name. `retired` returns the error that names the samples' name, and the aside file is gone.
/// The seal's two publications then fail at their writes, and its retirement removes the earlier record by
/// the identity of its look: no record of exit 0 stands beside the end of exit 1. A directory at an aside
/// name refuses the sweep with the error that names it and with nothing removed, a file at the other aside
/// name included. The read of the stop mark stands behind the two names as well: a stop mark of this boot
/// refuses the sweep, and a file at an aside name is gone behind that refusal.
#[test]
fn a_sweep_refused_at_another_name_removes_this_process_s_aside_names_and_the_seal_retires_the_record()
 {
    use super::binding::{RecordStep, Scripted};
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    let held = Scratch::new();
    let dir = held.path();
    let asides = [RECORD, "cell-samples"].map(state::aside_name);
    std::fs::write(dir.join(&asides[0]), "an earlier process's file\n").unwrap();
    std::fs::create_dir(dir.join("cell-samples")).unwrap();
    state::publish(&held.anchored(), RECORD, b"{\"exit\":0}\n").unwrap();
    assert_eq!(
        retired(dir, later),
        Err("cell-samples: no regular file".to_owned()),
        "the sweep refuses at the samples' name"
    );
    assert_eq!(
        entries(dir),
        ["cell-record", "cell-samples"],
        "the aside file is gone, and the entries at the other names stand"
    );
    let end = passing_end(&Scratch::new());
    let unwritten = (RecordStep::Write, Scripted::Errno(libc::EIO));
    let outcomes = vec![unwritten, unwritten];
    let (refused, reached) = sealed_under(dir, end, outcomes, Box::new(|_| {}));
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert!(
        !reached.contains(&RecordStep::Rename),
        "premise: both publications failed ahead of their renames: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-samples"],
        "no record of exit 0 stands at the record's name"
    );

    std::fs::remove_dir(dir.join("cell-samples")).unwrap();
    std::fs::write(dir.join(&asides[0]), "an earlier process's file\n").unwrap();
    std::fs::create_dir(dir.join(&asides[1])).unwrap();
    std::fs::write(dir.join(RECORD), "an earlier run's record\n").unwrap();
    assert_eq!(
        retired(dir, later),
        Err(format!("{}: no regular file", asides[1])),
        "a directory at the samples' aside name"
    );
    let mut stand = vec![asides[0].as_str(), asides[1].as_str(), "cell-record"];
    stand.sort_unstable();
    assert_eq!(entries(dir), stand, "nothing is removed behind the refusal");

    std::fs::remove_dir(dir.join(&asides[1])).unwrap();
    mark(dir, later).unwrap();
    assert_eq!(
        retired(dir, later),
        Err(
            "a driver's stop was unproven in this boot: reboot the host before the next bind"
                .to_owned()
        ),
        "a stop mark of this boot refuses the sweep"
    );
    assert_eq!(
        entries(dir),
        ["cell-record", "cell-unstopped"],
        "the aside file is gone behind the stop mark's refusal, and the record and the mark stand"
    );
}

/// A removal can leave a symbolic link at an aside name: the seal's look holds a link itself, and its removal
/// takes the link through the aside name, where it stays when the process stops there. The sweep removes
/// every entry but a directory at this process's two aside names, a link itself and not the file it names. A
/// link to a file outside the state directory stands at the record's aside name, a directory at the samples'
/// name and an earlier run's record of exit 0 at the record's name. `retired` returns the error that names
/// the samples' name, the link is gone and its target keeps its bytes. The seal's two publications then fail
/// at their writes, and its retirement removes the earlier record by the identity of its look: no record of
/// exit 0 stands beside the end of exit 1.
#[test]
fn a_link_at_this_process_s_aside_name_is_removed_by_a_refused_sweep_and_the_seal_retires_the_record()
 {
    use super::binding::{RecordStep, Scripted};
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    let (held, outside) = (Scratch::new(), Scratch::new());
    let dir = held.path();
    let target = outside.path().join("target");
    std::fs::write(&target, "a file outside the state directory\n").unwrap();
    symlink(&target, dir.join(state::aside_name(RECORD))).unwrap();
    std::fs::create_dir(dir.join("cell-samples")).unwrap();
    state::publish(&held.anchored(), RECORD, b"{\"exit\":0}\n").unwrap();
    assert_eq!(
        retired(dir, later),
        Err("cell-samples: no regular file".to_owned()),
        "the sweep refuses at the samples' name"
    );
    assert_eq!(
        entries(dir),
        ["cell-record", "cell-samples"],
        "the link is gone, and the entries at the other names stand"
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "a file outside the state directory\n",
        "the link's target keeps its bytes"
    );
    let end = passing_end(&Scratch::new());
    let unwritten = (RecordStep::Write, Scripted::Errno(libc::EIO));
    let outcomes = vec![unwritten, unwritten];
    let (refused, reached) = sealed_under(dir, end, outcomes, Box::new(|_| {}));
    assert_eq!(
        (publications(&reached), refused.exit),
        (2, 1),
        "two publications, and the end reads exit 1"
    );
    assert_failure_record(&refused);
    assert!(
        !reached.contains(&RecordStep::Rename),
        "premise: both publications failed ahead of their renames: {reached:?}"
    );
    assert_eq!(
        entries(dir),
        ["cell-samples"],
        "no record of exit 0 stands at the record's name"
    );
}

#[test]
fn a_refused_admission_leaves_the_stop_mark_of_an_earlier_boot() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
    let inputs = inputs(&state);
    let earlier = "6f2a9a1c-0000-4000-8000-000000000001";
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    let host = made_host(scratch.path(), "i-0123456789abcdef0", later);
    mark(&state, earlier).unwrap();
    let user = owner(&state);
    let unread = freed(|| {
        admit(&inputs.base(), user, |lock| {
            probed(&inputs.base(), &host, lock)
        })
    });
    let unread = unread.err().unwrap();
    assert_eq!(unread, "KESTRIKE_CELL_DEVICE: the serial is unreadable");
    let short = Device {
        size: inputs.bytes + 4095,
        ..device(&inputs, Binding::Bind)
    };
    let sized = |_: &OwnerLock| marked(&state, later).map(|()| short.clone());
    let refused = freed(|| admit(&inputs.base(), user, sized)).err().unwrap();
    assert_eq!(refused, SHORT);
    let held = std::fs::read_to_string(state.join("cell-unstopped")).unwrap();
    assert_eq!(held, earlier);
    assert!(!state.join("cell-identity").exists());
}

#[test]
fn a_stale_mappings_file_is_discarded_and_every_other_step_leaves_the_file() {
    let scratch = Scratch::new();
    let path = super::binding::mappings_path(scratch.path());
    let mappings = Record::sample();
    mappings.write(&scratch.anchored());
    let lock =
        freed(|| OwnerLock::acquire(scratch.path()).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let (stale, _) = mappings.standing(Check::Current).unwrap();
    let stale = Some(&stale);
    for step in [Binding::Bind, Binding::Reuse, Binding::Refuse] {
        assert_eq!(cleared(step, &lock, stale), Ok(()));
        assert!(path.exists(), "{step:?}");
    }
    let standing = std::fs::read(&path).unwrap();
    let other = mappings.swapped("vol0123456789abcdef1", "0000:00:1e.0");
    let (other, _) = other.standing(Check::Current).unwrap();
    let replaced = Err("the mappings file: mappings-replaced".to_owned());
    assert_eq!(
        cleared(Binding::RemoveThenBind, &lock, Some(&other)),
        replaced
    );
    let unread = Err("the mappings file: no record was read".to_owned());
    assert_eq!(cleared(Binding::RemoveThenBind, &lock, None), unread);
    assert_eq!(std::fs::read(&path).ok(), Some(standing));
    assert_eq!(cleared(Binding::RemoveThenBind, &lock, stale), Ok(()));
    assert_eq!(entries(scratch.path()), ["bind.lock"]);
    let gone = cleared(Binding::RemoveThenBind, &lock, stale).unwrap_err();
    let unread = "the mappings file: unread, Io(";
    assert!(gone.starts_with(unread), "{gone}");
}

#[test]
fn a_stale_mappings_file_is_discarded_in_the_locked_directory_behind_a_re_pointed_state_path() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let (state, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    std::fs::create_dir(&state).unwrap();
    Record::sample().write(&scratch.held_at(&state));
    let lock = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    std::fs::rename(&state, &aside).unwrap();
    std::fs::create_dir(&state).unwrap();
    Record::sample().write(&scratch.held_at(&state));
    let stand_in = std::fs::read(super::binding::mappings_path(&state)).unwrap();
    let (stale, _) = Record::sample().standing(Check::Current).unwrap();
    assert_eq!(
        cleared(Binding::RemoveThenBind, &lock, Some(&stale)),
        Ok(())
    );
    assert!(!super::binding::mappings_path(&aside).exists());
    assert_eq!(
        std::fs::read(super::binding::mappings_path(&state)).ok(),
        Some(stand_in)
    );
}

#[test]
fn a_state_directory_under_run_is_refused_with_nothing_created() {
    let scratch = Scratch::new();
    let link = scratch.path().join("link");
    symlink("/run", &link).unwrap();
    let state = link.join("kestrike-cell-absent/state");
    let refused = settled(&state, owner(scratch.path())).unwrap_err();
    assert_eq!(refused, "KESTRIKE_CELL_STATE: a directory outside /run");
    assert!(!Path::new("/run/kestrike-cell-absent").exists());
    let direct = settled(Path::new("/run/kestrike-cell-absent/state"), 0).unwrap_err();
    assert_eq!(direct, "KESTRIKE_CELL_STATE: a directory outside /run");
    assert!(!Path::new("/run/kestrike-cell-absent").exists());
}

#[test]
fn the_second_of_two_first_claimants_is_refused_and_the_first_identity_stands() {
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let first = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let second = identity(&inputs.base(), "vol0abd", "nvme1n1");
    assert_eq!(admitted(dir, &first, Binding::Bind), Ok(()));
    let loser = admitted(dir, &second, Binding::Bind).unwrap_err();
    assert!(matches!(&loser, Unclaimed::Refused(why) if why.contains("of another run")));
    let held = state::read(dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(first.as_str()));
    assert_eq!(admitted(dir, &first, Binding::Reuse), Ok(()));

    let identity = dir.join("cell-identity");
    std::fs::remove_file(&identity).unwrap();
    let other_wins = || {
        std::fs::write(&identity, &first).unwrap();
        Ok(false)
    };
    assert_eq!(admitted_by(dir, &first, Binding::Bind, other_wins), Ok(()));
    std::fs::remove_file(&identity).unwrap();
    let unsynced = with_one_failed_directory_sync(|| {
        admitted_by(dir, &first, Binding::Bind, other_wins).unwrap_err()
    });
    assert!(
        unsynced.why().starts_with("KESTRIKE_CELL_STATE: "),
        "{unsynced:?}"
    );
    std::fs::remove_file(&identity).unwrap();
    let collided = admitted_by(dir, &second, Binding::Bind, other_wins).unwrap_err();
    assert!(collided.why().contains("of another run"), "{collided:?}");
    let held = state::read(dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(first.as_str()));
    std::fs::remove_file(&identity).unwrap();
    let vanished = admitted_by(dir, &first, Binding::Bind, || Ok(false)).unwrap_err();
    assert!(vanished.why().contains("of another run"), "{vanished:?}");
}

#[test]
fn the_tenures_run_under_the_boot_marker_where_a_kill_proves_no_stop() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let marker = dir.join("cell-unstopped");
    let clean = || -> Result<(u8, Stopped), Untenured> { Ok((7, Stopped::Clean)) };
    let unproven = || -> Result<(u8, Stopped), Untenured> {
        Ok((
            7,
            Stopped::Unproven("a driver's stop is unproven".to_owned()),
        ))
    };
    assert_eq!(custody_begun(dir, "b1", false), Ok(()));
    assert!(!marker.exists());
    assert_eq!(custody_ended(dir, "b1", false, clean()), clean());
    assert!(!marker.exists());
    assert_eq!(custody_begun(dir, "b1", true), Ok(()));
    assert!(marked(dir, "b1").unwrap_err().contains("reboot the host"));
    assert_eq!(custody_ended(dir, "b1", true, clean()), clean());
    assert!(!marker.exists());

    for early in [false, true] {
        assert_eq!(custody_begun(dir, "b1", early), Ok(()));
        assert_eq!(custody_ended(dir, "b1", early, unproven()), unproven());
        assert!(marked(dir, "b1").unwrap_err().contains("reboot the host"));
        std::fs::remove_file(&marker).unwrap();
    }
    assert_eq!(custody_begun(dir, "b1", true), Ok(()));
    let unset = Untenured::refused("arena".to_owned());
    let refused: Result<(u8, Stopped), Untenured> = Err(unset.clone());
    assert_eq!(custody_ended(dir, "b1", true, refused.clone()), refused);
    assert!(!marker.exists());

    std::fs::create_dir(&marker).unwrap();
    for early in [false, true] {
        let unread = custody_begun(dir, "b1", early).unwrap_err();
        assert!(unread.is_marked(), "{unread:?}");
        assert!(unread.why().starts_with("cell-unstopped: "), "{unread:?}");
        assert!(marker.is_dir());
    }
    let unmarked = custody_ended(dir, "b1", false, unproven()).unwrap().1;
    let Stopped::Unproven(what) = unmarked else {
        panic!("the stop reads proven")
    };
    assert!(what.contains("cell-unstopped: "), "{what}");
    let kept = custody_ended(dir, "b1", true, clean()).unwrap().1;
    assert!(matches!(kept, Stopped::Unfinished(_)), "{kept:?}");
    let unfinished = Ok((7, Stopped::Unfinished("the environment stands".to_owned())));
    let Stopped::Unfinished(both) = custody_ended(dir, "b1", true, unfinished).unwrap().1 else {
        panic!("the teardown reads finished or its stop unproven")
    };
    assert!(
        both.starts_with("the environment stands; cell-unstopped: "),
        "{both}"
    );

    let unended = || Err("the environment stayed unfinished".to_owned());
    let rows = [
        (unset.clone(), "cell-unstopped: "),
        (
            unset.clone().behind(unended()),
            "the environment stayed unfinished; cell-unstopped: ",
        ),
        (
            Untenured::marked("a stop mark".to_owned()).behind(unended()),
            "the environment stayed unfinished; cell-unstopped: ",
        ),
    ];
    for (refusal, teardown) in rows {
        let refused: Result<(u8, Stopped), Untenured> = Err(refusal.clone());
        let kept = custody_ended(dir, "b1", true, refused).unwrap_err();
        assert_eq!(kept.why(), refusal.why());
        assert_eq!(kept.is_marked(), refusal.is_marked());
        let end = concluded(Err(kept), released);
        let left = end.teardown.unwrap();
        assert!(left.starts_with(teardown), "{left}");
        assert_eq!(
            end.ran.as_ref().err().map(String::as_str),
            Some(refusal.why())
        );
        assert_eq!(end.unstopped, refusal.is_marked());
    }
    std::fs::remove_dir(&marker).unwrap();
    for refusal in [unset.clone(), unset.behind(unended())] {
        let refused: Result<(u8, Stopped), Untenured> = Err(refusal.clone());
        assert_eq!(custody_ended(dir, "b1", true, refused), Err(refusal));
    }
}

#[test]
fn the_stop_mark_is_written_again_until_a_write_succeeds_under_a_boot_id() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let marker = dir.join("cell-unstopped");
    std::fs::create_dir(&marker).unwrap();
    let pauses = Cell::new(0);
    let pause = || {
        pauses.set(pauses.get() + 1);
        if pauses.get() == 3 {
            std::fs::remove_dir(&marker).unwrap();
        }
    };
    mark_written(dir, || Some("b1".to_owned()), pause);
    assert_eq!(pauses.get(), 3, "a pause behind each failed write");
    assert_eq!(std::fs::read(&marker).unwrap(), b"b1");
    assert!(marked(dir, "b1").unwrap_err().contains("reboot the host"));

    let scratch = Scratch::new();
    let dir = scratch.path();
    let (reads, pauses) = (Cell::new(0), Cell::new(0));
    let boot = || {
        reads.set(reads.get() + 1);
        (reads.get() > 2).then(|| "b1".to_owned())
    };
    mark_written(dir, boot, || {
        assert!(!dir.join("cell-unstopped").exists(), "no boot id, no mark");
        pauses.set(pauses.get() + 1);
    });
    assert_eq!((reads.get(), pauses.get()), (3, 2));
    assert_eq!(std::fs::read(dir.join("cell-unstopped")).unwrap(), b"b1");
}

#[test]
fn the_seal_and_the_samples_are_published_in_the_locked_directory_behind_a_re_pointed_state_path() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let (state, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let lock = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    std::fs::rename(&state, &aside).unwrap();
    std::fs::create_dir(&state).unwrap();
    std::fs::write(state.join("cell-record"), b"the stand-in's record").unwrap();
    let digest = super::measure::published(&lock, "samples\n");
    let sealed_in = super::measure::sealing_inputs(&inputs, Some(&lock));
    let published = state::publish(&sealed_in.state, "cell-record", b"the sealed record\n");
    let sealed = std::fs::read(aside.join("cell-record")).ok();
    let retired = state::remove(&sealed_in.state, "cell-record").is_ok();
    assert!(published.is_ok());
    assert_eq!(sealed.as_deref(), Some(&b"the sealed record\n"[..]));
    assert_eq!(
        super::measure::sealing_inputs(&inputs, None).state,
        inputs.state
    );
    let behind = super::binding::state_held(Some(&lock), &state);
    assert_eq!(
        behind,
        Err("the state directory's path names another directory than the locked one".to_owned())
    );
    assert_eq!(super::binding::state_held(Some(&lock), &aside), Ok(()));
    assert_eq!(super::binding::state_held(None, &state), Ok(()));
    let source = include_str!("measure.rs");
    let judge = concat!(
        "            binding::state_held(sealing.as_ref(), &inputs.state)?;\n",
        "            let lines = judged(judging, &workload.kind, &samples, (&mut now, limit_us))?;\n",
        "            binding::state_held(sealing.as_ref(), &inputs.state)?;\n",
    );
    assert!(source.contains(judge));
    assert!(digest.is_some() && retired);
    assert_eq!(
        std::fs::read(aside.join("cell-samples")).ok().as_deref(),
        Some(&b"samples\n"[..])
    );
    assert!(!aside.join("cell-record").exists());
    assert_eq!(
        std::fs::read(state.join("cell-record")).ok().as_deref(),
        Some(&b"the stand-in's record"[..])
    );
    assert!(!state.join("cell-samples").exists());

    let samples = aside.join("cell-samples");
    let (name, mut pending) = (aside.join("cell-samples.tmp"), true);
    let observe = Box::new(move |step| {
        let renaming = step == super::binding::RecordStep::Rename;
        if renaming && std::mem::replace(&mut pending, false) {
            std::fs::remove_file(&name).unwrap();
            std::fs::write(&name, b"another writer's samples").unwrap();
        }
    });
    let (replaced, _) = super::owner_tests::scripted(vec![], observe, || {
        super::measure::published(&lock, "later samples\n")
    });
    assert!(replaced.is_none());
    assert_eq!(
        std::fs::read(&samples).ok().as_deref(),
        Some(&b"another writer's samples"[..]),
        "the entry another writer installed at the samples' name stays"
    );
}

/// The stop mark is installed by a link of a file that has no name, so its write makes no exclusive create of the
/// staging name. Another writer's file at that name keeps its inode and its bytes, and the first write installs
/// the mark.
#[test]
fn the_stop_mark_is_written_beside_another_entry_at_its_staging_name_which_stays() {
    use super::binding::RecordStep;
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let staging = dir.join("cell-unstopped.tmp");
    std::fs::write(&staging, b"another writer's file").unwrap();
    let planted = std::fs::symlink_metadata(&staging).unwrap().ino();
    let pauses = Cell::new(0);
    let pause = || pauses.set(pauses.get() + 1);
    let ((), reached) = super::owner_tests::scripted(vec![], Box::new(|_| {}), || {
        mark_written(dir, || Some("b1".to_owned()), pause)
    });
    let creates = reached
        .iter()
        .filter(|(step, _)| *step == RecordStep::Create)
        .count();
    assert_eq!(
        (pauses.get(), creates),
        (0, 0),
        "(pauses, exclusive creates of the staging name)"
    );
    assert_eq!(
        std::fs::read(&staging).ok().as_deref(),
        Some(&b"another writer's file"[..])
    );
    let stands = std::fs::symlink_metadata(&staging).unwrap().ino();
    assert_eq!(
        stands, planted,
        "the entry at the staging name, by its inode"
    );
    assert_eq!(std::fs::read(dir.join("cell-unstopped")).unwrap(), b"b1");
}

#[test]
fn the_command_holds_behind_its_own_unproven_stop_alone_and_ahead_of_its_parting() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let marker = dir.join("cell-unstopped");
    std::fs::write(&marker, b"no boot's id").unwrap();
    let refused = custody_begun(dir, "b1", false).unwrap_err();
    assert!(refused.is_marked(), "{refused:?}");
    let end = concluded(Err(refused), || panic!("a release ran under a stop mark"));
    assert_eq!((end.unstopped, end.unproven), (true, false));
    assert_eq!(std::fs::read(&marker).unwrap(), b"no boot's id");
    let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
    let end = concluded(Ok((whole(&scratch), unproven)), || {
        panic!("a release ran behind an unproven driver stop")
    });
    assert_eq!((end.unstopped, end.unproven), (true, true));
    let unfinished = Stopped::Unfinished("the arena stayed held".to_owned());
    let end = concluded(Ok((whole(&scratch), unfinished)), released);
    assert_eq!((end.unstopped, end.unproven), (false, false));

    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let tail = concat!(
        "    let stopped_in = stopped_in(custody.as_ref(), &sealed_in.state);\n",
        "    let hold = || {\n",
        "        if unproven {\n",
        "            let boot = || Some(device.boot.clone());\n",
        "            mark_written(&stopped_in, boot, || std::thread::sleep(MARK_PAUSE));\n",
        "        }\n",
        "    };\n",
        "    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);\n",
        "    parted(sealing.or(custody), unstopped);\n",
    );
    assert!(command.contains(tail), "{command}");
    assert_eq!(command.matches("mark_written(").count(), 1);
    assert_eq!(
        command.matches("unproven").count(),
        3,
        "the field, its binding and the hold"
    );
    let stated = "Where the stop mark cannot be written behind an unproven stop, the command does not end: \
                  it keeps the owner lock and writes the mark again each second, and ending it there is a \
                  killed owner.";
    assert!(USAGE.replace('\n', " ").contains(stated));
}

#[test]
fn a_refused_session_draw_resets_the_store_once_and_draws_again() {
    let draws = Cell::new(0);
    let healthy = || {
        draws.set(draws.get() + 1);
        std::collections::VecDeque::from([Ok(1u64), Ok(2)])
    };
    let kept = redrawn(healthy, || panic!("a healthy store was removed"));
    assert_eq!((kept.unwrap().len(), draws.get()), (2, 1));
    let refusing = || {
        draws.set(draws.get() + 1);
        match draws.get() {
            2 => std::collections::VecDeque::from([
                Ok(1u64),
                Err(Refused::store(RECORDS_REFUSED)),
                Err(Refused::store(MARKED)),
            ]),
            _ => std::collections::VecDeque::from([Ok(1), Ok(2)]),
        }
    };
    let reset = Cell::new(false);
    let fresh = redrawn(refusing, || {
        reset.set(true);
        Ok(())
    });
    assert_eq!(fresh, Ok(std::collections::VecDeque::from([Ok(1), Ok(2)])));
    assert!(reset.get() && draws.get() == 3);
    let of_records = || Err::<u64, _>(Refused::store(RECORDS_REFUSED));
    let unremoved = redrawn(
        || std::collections::VecDeque::from([of_records()]),
        || Err("soak-store PermissionDenied".to_owned()),
    );
    assert_eq!(unremoved, Err("soak-store PermissionDenied".to_owned()));
    let refusing = redrawn(
        || std::collections::VecDeque::from([of_records()]),
        || Ok(()),
    );
    assert_eq!(refusing, Err("the soak store refuses a session".to_owned()));
    let read = "soak-store InputOutputError";
    let unanswered = [
        (Refused::new("store"), UNANSWERED),
        (Refused::store(read), read),
    ];
    for (refused, stated) in unanswered {
        for beside in [None, Some(MARKED), Some(RECORDS_REFUSED)] {
            let draws = Cell::new(0);
            let cut = redrawn(
                || {
                    draws.set(draws.get() + 1);
                    let beside = beside.map(|reason| Err::<u64, _>(Refused::store(reason)));
                    beside
                        .into_iter()
                        .chain([Ok(1), Err(refused.clone())])
                        .collect()
                },
                || panic!("a store was removed behind {refused:?}"),
            );
            assert_eq!(cut, Err(stated.to_owned()), "{refused:?} beside {beside:?}");
            assert_eq!(draws.get(), 1, "{refused:?} beside {beside:?}");
        }
    }
    assert_eq!(
        node_entry(Path::new("/sys"), libc::makedev(259, 3)),
        PathBuf::from("/sys/dev/block/259:3")
    );
}

#[test]
fn a_stop_mark_is_removed_only_between_two_boot_ids_of_the_written_form() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let marker = dir.join("cell-unstopped");
    let earlier = "6f2a9a1c-0000-4000-8000-000000000001";
    let later = "7a3b0c2d-0000-4000-8000-000000000002";
    let mut unterminated = earlier.as_bytes().to_vec();
    unterminated[35] = 0xff;
    let malformed: [&[u8]; 6] = [
        &[b'-'; 36],
        &[b'6'; 36],
        b"6f2a9a1c0-000-4000-8000-000000000001",
        b"6f2a9a1c-0000-4000-8000-00000000001\n",
        &unterminated,
        &[b'a'; 257],
    ];
    for held in malformed {
        std::fs::write(&marker, held).unwrap();
        let kept = marked(dir, later).unwrap_err();
        assert!(
            kept.contains("reboot the host before the next bind"),
            "{kept}"
        );
        assert_eq!(std::fs::read(&marker).unwrap(), held);
    }
    std::fs::write(&marker, earlier).unwrap();
    for current in ["", "the boot behind a reboot", &"-".repeat(36)] {
        let kept = marked(dir, current).unwrap_err();
        assert!(
            kept.contains("reboot the host before the next bind"),
            "{kept}"
        );
        assert_eq!(std::fs::read(&marker).unwrap(), earlier.as_bytes());
    }
    assert_eq!(marked(dir, later), Ok(()));
    assert_eq!(std::fs::read(&marker).unwrap(), earlier.as_bytes());
    assert_eq!(retired(dir, later), Ok(()));
    assert!(!marker.exists());
    assert_eq!(marked(dir, "the boot behind a reboot"), Ok(()));
}

/// A name that a removal of another process than this one renames the stop mark to: that of the process 41, or
/// of the process 42 where this process is 41. A removal of this process takes its entry to this process's own
/// name of that form and is refused beside an entry there, so an entry planted at this name stands in no
/// removal's way.
pub(crate) fn aside_of_another() -> &'static str {
    match std::process::id() {
        41 => "cell-unstopped.42.aside",
        _ => "cell-unstopped.41.aside",
    }
}

/// The well-formed id of an earlier boot than [`LATER`].
const EARLIER: &str = "6f2a9a1c-0000-4000-8000-000000000001";

/// Whether this tree is the start tree. Its crate holds no owner's admission, so its check of the stop mark
/// judges no entry at a name aside: it refuses each entry there, whatever the entry holds.
fn start_form() -> bool {
    include_str!("binding.rs") == include_str!("binding_start.rs")
}

/// What this tree's check answers for the one entry at a name aside, `entry`, which the head form refuses by
/// the line `head`: the line of `marked`, and a start's read. The head form carries a mark of the running
/// boot, `current`, to the owner's read and refuses every other entry it turns down. The start form judges no
/// entry there, so it refuses each by its own words and carries none.
fn read_aside(
    entry: &Path,
    head: String,
    current: bool,
) -> (String, Result<Option<String>, String>) {
    match (start_form(), current) {
        (true, _) => (unjudged(entry), Err(unjudged(entry))),
        (false, true) => (head.clone(), Ok(Some(head))),
        (false, false) => (head.clone(), Err(head)),
    }
}

/// The cell's refusal of a mark of the boot [`LATER`] at the mark's own name, read in a directory of `scratch`
/// that holds one: the standing words.
fn standing(scratch: &Scratch) -> String {
    let own = scratch.path().join("own");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("cell-unstopped"), LATER).unwrap();
    marked(&own, LATER).unwrap_err()
}

/// A directory of `scratch` whose one entry, at [`aside_of_another`], is `planted`'s, with the path of that entry as a
/// person reads it.
fn set_aside(scratch: &Scratch, planted: impl FnOnce(&Path)) -> (PathBuf, PathBuf) {
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    planted(&dir.join(aside_of_another()));
    let entry = std::fs::canonicalize(&dir)
        .unwrap()
        .join(aside_of_another());
    (dir, entry)
}

/// Holds the cell's reads over `dir` in the boot [`LATER`] to the turn-down of the entry at [`aside_of_another`] by the
/// line `expected`, whole where `whole` is set and as the line's opening where the line ends in a system's
/// text: `marked` refuses, a start's read is refused and carries nothing, and a tenure of either kind is
/// refused as marked with no entry installed or removed.
#[track_caller]
fn turned_down(dir: &Path, expected: &str, whole: bool) {
    let refused = marked(dir, LATER);
    let line = refused.clone().err().unwrap_or_default();
    match whole {
        true => assert_eq!(line, expected),
        false => assert!(line.starts_with(expected), "{refused:?}"),
    }
    assert_eq!(carried(dir, LATER), Err(line.clone()));
    for early in [false, true] {
        let begun = custody_begun(dir, LATER, early);
        assert_eq!(begun, Err(Untenured::marked(line.clone())), "{early}");
    }
    assert_eq!(entries(dir), [aside_of_another()]);
}

/// A removal that is turned down, or a process that ends between a removal's rename and its unlink, leaves the
/// stop mark at the removing process's name with the mark's own name free. A mark of the running boot there
/// refuses each read, also where the check is handed the path of a descriptor of the directory, and no tenure
/// begins or installs a mark behind it. The head form refuses it as it does at the mark's own name, which the
/// second directory gives: `marked` by the standing words behind the entry's path, and a start's read carries
/// that line to the owner's read. The start form judges no entry there: `marked` and a start's read refuse by
/// the start form's words behind the entry's path.
#[test]
fn a_mark_of_this_boot_that_a_removal_set_aside_refuses_as_it_does_at_the_mark_s_own_name() {
    use std::os::fd::AsRawFd;
    let scratch = Scratch::new();
    let standing = standing(&scratch);
    let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, LATER).unwrap());
    let head = format!("{}: {standing}", entry.display());
    let (line, started) = read_aside(&entry, head, true);
    let held = File::open(&dir).unwrap();
    let anchored = PathBuf::from(format!("/proc/thread-self/fd/{}", held.as_raw_fd()));
    let read = (
        marked(&dir, LATER),
        marked(&anchored, LATER),
        carried(&dir, LATER),
        [false, true].map(|early| custody_begun(&dir, LATER, early)),
    );
    let refused = Err(Untenured::marked(line.clone()));
    let expected = (
        Err(line.clone()),
        Err(line),
        started,
        [refused.clone(), refused],
    );
    assert_eq!(read, expected);
    assert_eq!(entries(&dir), [aside_of_another()]);
    assert_eq!(
        kept_at(&dir.join(aside_of_another())).1.unwrap(),
        LATER.as_bytes()
    );
}

/// A stale mark at the mark's own name does not end the check: the directory's judgment is asked behind it, so
/// a mark of the running boot at a name aside refuses each read as it does with the mark's own name free, in
/// the head form by the standing words behind the aside entry's path and in the start form by that form's
/// words behind it. No tenure begins, so none unlinks the stale mark: both entries stay with their bytes.
#[test]
fn a_stale_mark_at_the_mark_s_own_name_does_not_end_the_check_ahead_of_a_mark_of_this_boot_aside() {
    let scratch = Scratch::new();
    let standing = standing(&scratch);
    let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, LATER).unwrap());
    std::fs::write(dir.join("cell-unstopped"), EARLIER).unwrap();
    let head = format!("{}: {standing}", entry.display());
    let (line, started) = read_aside(&entry, head, true);
    let read = (
        marked(&dir, LATER),
        carried(&dir, LATER),
        [false, true].map(|early| custody_begun(&dir, LATER, early)),
    );
    let refused = Err(Untenured::marked(line.clone()));
    let expected = (Err(line), started, [refused.clone(), refused]);
    assert_eq!(read, expected);
    assert_eq!(entries(&dir), ["cell-unstopped", aside_of_another()]);
    let held =
        ["cell-unstopped", aside_of_another()].map(|name| kept_at(&dir.join(name)).1.unwrap());
    assert_eq!(held, [EARLIER.as_bytes(), LATER.as_bytes()]);
}

/// The cases of the directory that the owner lock holds, which the head form alone compiles.
mod locked;

/// A state path whose last name links nothing names no directory to read, so the check fails by the open's
/// error in both forms: a directory that was not read shows no name free of a mark. The check and a start's
/// read are refused by the same line, nothing is carried, and neither read makes an entry at the path. The
/// case rests on no premise of the host, where the case of a locked directory whose path stops resolving
/// needs a thread's own descriptor table.
#[test]
fn a_state_path_whose_last_name_links_nothing_fails_the_check() {
    let scratch = Scratch::new();
    let unmade = scratch.path().join("unmade");
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let failed = format!("cell-unstopped: the state directory: {absent}");
    let read = (marked(&unmade, LATER), carried(&unmade, LATER));
    assert_eq!(read, (Err(failed.clone()), Err(failed)));
    let made = std::fs::symlink_metadata(&unmade).map(drop);
    assert_eq!(
        made.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound)
    );
}

/// The check's own read of the mark's own name stays first in both forms: an entry there that holds no
/// boot's id, and one that is no regular file, refuses ahead of every listing, by the own name's line. So
/// beside such an entry a mark of this boot at a name aside is not the answer, and a start's read carries
/// nothing: a check that asked for the names aside first would carry that mark to the owner's read in the
/// head form. Both entries stay as they stood.
#[test]
fn the_check_s_own_read_refuses_an_entry_that_holds_no_boot_s_id_ahead_of_every_name_aside() {
    type Row = (fn(&Path), &'static str);
    let rows: [Row; 2] = [
        (
            |own| std::fs::write(own, "no boot's id").unwrap(),
            "cell-unstopped holds no boot's id: reboot the host before the next bind and remove the file",
        ),
        (
            |own| std::fs::create_dir(own).unwrap(),
            "cell-unstopped: cell-unstopped is no regular file",
        ),
    ];
    for (planted, refused) in rows {
        let scratch = Scratch::new();
        let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, LATER).unwrap());
        let own = dir.join("cell-unstopped");
        planted(&own);
        let stood = [kept_at(&own), kept_at(&entry)];
        let read = (marked(&dir, LATER), carried(&dir, LATER));
        let refused = refused.to_owned();
        assert_eq!(read, (Err(refused.clone()), Err(refused)));
        assert_eq!([kept_at(&own), kept_at(&entry)], stood);
    }
}

/// What stands at `entry`, read by its name with no link followed: its type, with the bytes of a regular file
/// and the target of a symbolic link.
fn kept_at(entry: &Path) -> (std::fs::FileType, Option<Vec<u8>>, Option<PathBuf>) {
    let kind = std::fs::symlink_metadata(entry).unwrap().file_type();
    let bytes = kind.is_file().then(|| std::fs::read(entry).unwrap());
    let target = (kind.is_symlink()).then(|| std::fs::read_link(entry).unwrap());
    (kind, bytes, target)
}

/// A mark of an earlier boot at a name aside is stale as it is at the mark's own name: each read passes. The
/// entry stays where it stands, with its bytes, behind a tenure that begins with no mark and behind an early
/// tenure's install and removal of its own mark at the mark's own name. The entry stands at a name aside of
/// another process than this one, since the early tenure's clean end removes its mark through this process's
/// own name aside and is refused beside an entry there. The start form reads no entry at a name aside, so it
/// cannot tell this mark stale: it turns the entry down as it does every entry there, and the entry stays.
#[test]
fn a_mark_of_an_earlier_boot_that_a_removal_set_aside_is_stale_and_stays_where_it_stands() {
    let scratch = Scratch::new();
    let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, EARLIER).unwrap());
    let dir = dir.as_path();
    if start_form() {
        turned_down(dir, &unjudged(&entry), true);
        assert_eq!(
            kept_at(&dir.join(aside_of_another())).1.unwrap(),
            EARLIER.as_bytes()
        );
        return;
    }
    let read = (marked(dir, LATER), carried(dir, LATER));
    assert_eq!(read, (Ok(()), Ok(None)));
    assert_eq!(custody_begun(dir, LATER, false), Ok(()));
    assert_eq!(entries(dir), [aside_of_another()]);
    assert_eq!(custody_begun(dir, LATER, true), Ok(()));
    assert_eq!(entries(dir), ["cell-unstopped", aside_of_another()]);
    let clean = || -> Result<((), Stopped), Untenured> { Ok(((), Stopped::Clean)) };
    assert_eq!(custody_ended(dir, LATER, true, clean()), clean());
    assert_eq!(entries(dir), [aside_of_another()]);
    assert_eq!(
        kept_at(&dir.join(aside_of_another())).1.unwrap(),
        EARLIER.as_bytes()
    );
}

/// Bytes at a name aside that are no boot's id show no earlier boot, so the entry is turned down as it is at
/// the mark's own name, by a line that names the entry's path, and it stays with its bytes. The start form
/// turns it down unread, by that form's words behind the path.
#[test]
fn bytes_that_are_no_boot_s_id_at_a_name_aside_are_turned_down_and_stay() {
    for held in [&b"no boot's id"[..], b"", &[b'6'; 36]] {
        let scratch = Scratch::new();
        let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, held).unwrap());
        let head = format!(
            "{} holds no boot's id; reboot the host before the next start and remove the file",
            entry.display()
        );
        turned_down(&dir, &read_aside(&entry, head, false).0, true);
        assert_eq!(kept_at(&dir.join(aside_of_another())).1.unwrap(), held);
    }
}

/// An entry at a name aside that is no regular file shows no boot, so it is turned down by a line that names
/// its path and the read that failed, and it stays. The link's target holds an earlier boot's id: the entry is
/// judged as it stands at its name. The start form turns it down by its name, by that form's words behind the
/// path.
#[test]
fn an_entry_at_a_name_aside_that_is_no_regular_file_is_turned_down_and_stays() {
    let planted: [fn(&Path); 2] = [
        |entry| std::fs::create_dir(entry).unwrap(),
        |entry| {
            let earlier = entry.parent().unwrap().with_file_name("earlier");
            std::fs::write(&earlier, EARLIER).unwrap();
            symlink(&earlier, entry).unwrap();
        },
    ];
    for planted in planted {
        let scratch = Scratch::new();
        let (dir, entry) = set_aside(&scratch, planted);
        let stood = kept_at(&entry);
        assert!(!stood.0.is_file(), "{stood:?}");
        let head = format!("{}: read: ", entry.display());
        turned_down(&dir, &read_aside(&entry, head, false).0, start_form());
        assert_eq!(kept_at(&entry), stood);
    }
}

/// A mark of this boot at the mark's own name changes the answer for no entry at a name aside that the check
/// turns down: the entry is answered first. The head form refuses a mark of this boot aside by the standing
/// words behind its path and carries that line to the owner's read. It passes an earlier boot's mark aside, so
/// it refuses by the mark at its own name and carries that one. It turns down bytes that are no boot's id and
/// an entry that is no regular file by the entry's own line, and carries nothing. The start form reads none of
/// them: it refuses each by its own words behind the entry's path and carries nothing, in this boot and in
/// another one, in which the mark at its own name reads stale. No tenure begins, and both entries stay as they
/// stood.
#[test]
fn a_mark_of_this_boot_at_the_mark_s_own_name_stands_behind_each_entry_at_a_name_aside() {
    type Head = fn(&Path, &str) -> (String, bool, bool);
    type Row = (fn(&Path), Head);
    let current: Head = |entry, standing| {
        let line = format!("{}: {standing}", entry.display());
        (line, true, true)
    };
    let stale: Head = |_, standing| (standing.to_owned(), true, true);
    let unformed: Head = |entry, _| {
        let unformed =
            "holds no boot's id; reboot the host before the next start and remove the file";
        (format!("{} {unformed}", entry.display()), true, false)
    };
    let unread: Head = |entry, _| (format!("{}: read: ", entry.display()), false, false);
    let rows: [Row; 5] = [
        (|entry| std::fs::write(entry, LATER).unwrap(), current),
        (|entry| std::fs::write(entry, EARLIER).unwrap(), stale),
        (
            |entry| std::fs::write(entry, "no boot's id").unwrap(),
            unformed,
        ),
        (|entry| std::fs::create_dir(entry).unwrap(), unread),
        (|entry| symlink("nowhere", entry).unwrap(), unread),
    ];
    for (planted, head) in rows {
        let scratch = Scratch::new();
        let standing = standing(&scratch);
        let (dir, entry) = set_aside(&scratch, planted);
        std::fs::write(dir.join("cell-unstopped"), LATER).unwrap();
        let stood = kept_at(&entry);
        let (line, started) = if start_form() {
            let line = unjudged(&entry);
            assert_eq!(marked(&dir, EARLIER), Err(line.clone()), "in another boot");
            (line.clone(), Err(line))
        } else {
            let (expected, whole, carries) = head(&entry, &standing);
            let line = marked(&dir, LATER).unwrap_err();
            match whole {
                true => assert_eq!(line, expected),
                false => assert!(line.starts_with(&expected), "{line}"),
            }
            let started = match carries {
                true => Ok(Some(line.clone())),
                false => Err(line.clone()),
            };
            (line, started)
        };
        let read = (
            marked(&dir, LATER),
            carried(&dir, LATER),
            [false, true].map(|early| custody_begun(&dir, LATER, early)),
        );
        let refused = Err(Untenured::marked(line.clone()));
        assert_eq!(read, (Err(line), started, [refused.clone(), refused]));
        assert_eq!(entries(&dir), ["cell-unstopped", aside_of_another()]);
        assert_eq!(
            kept_at(&dir.join("cell-unstopped")).1.unwrap(),
            LATER.as_bytes()
        );
        assert_eq!(kept_at(&entry), stood);
    }
}

/// The start form's refusal of the entry at `entry`, whose name is one that a removal sets the stop mark aside to.
fn unjudged(entry: &Path) -> String {
    format!(
        "{}: this build did not read it; this line is no clearance to bind, here or in another state directory, and no handback of a device; a removal of the stop mark takes this name; the entry stays",
        entry.display()
    )
}

/// The start form of the binding file holds no admission, so its check judges no entry's bytes. It refuses an
/// entry at a name that a removal sets the stop mark aside to, whatever boot the entry names and whatever it
/// holds, by a line that names the entry and says what this build knows of it and no more: that the build did
/// not read the entry, that the line clears no bind, here or in another state directory, and hands no device
/// back, that a removal of the stop mark takes the entry's name, and that the entry stays. What a reader must
/// not lose stands first, since a record holds a bounded part of the line. The line tells nobody to take a
/// directory, and no word of it says what the entry is: not that it is stale, of this boot or of an earlier
/// one, the evidence of a stop, or a cause for a reboot. The name is that of a
/// process of any number, this one's among them, read in any ASCII case. Each row runs with the mark's own
/// name free and with a mark of this boot there, and each entry stays where it stood.
#[test]
fn the_start_form_refuses_an_entry_at_a_removal_name_of_the_stop_mark_whatever_it_holds() {
    let planted: [fn(&Path); 6] = [
        |entry| std::fs::write(entry, LATER).unwrap(),
        |entry| std::fs::write(entry, EARLIER).unwrap(),
        |entry| std::fs::write(entry, "no boot's id").unwrap(),
        |entry| std::fs::write(entry, "").unwrap(),
        |entry| std::fs::create_dir(entry).unwrap(),
        |entry| symlink("nowhere", entry).unwrap(),
    ];
    let own = format!("cell-unstopped.{}.aside", std::process::id());
    let names = [
        aside_of_another(),
        &own,
        "CELL-UNSTOPPED.41.ASIDE",
        "Cell-Unstopped.4294967295.aSiDe",
    ];
    for name in names {
        for planted in planted {
            for beside in [false, true] {
                let scratch = Scratch::new();
                let dir = scratch.path().join("state");
                std::fs::create_dir(&dir).unwrap();
                planted(&dir.join(name));
                let mut standing = vec![std::ffi::OsString::from(name)];
                if beside {
                    std::fs::write(dir.join("cell-unstopped"), LATER).unwrap();
                    standing.push("cell-unstopped".into());
                    standing.sort();
                }
                let entry = std::fs::canonicalize(&dir).unwrap().join(name);
                let stood = kept_at(&entry);
                let refused = Err(Refusal {
                    current: false,
                    place: Place::Aside,
                    line: unjudged(&entry),
                });
                let read = aside_unjudged(&dir);
                assert_eq!(read, refused, "{name}, {beside}");
                let line = read.map_err(|refusal| refusal.line).unwrap_err();
                let said = line
                    .strip_prefix(&format!("{}: ", entry.display()))
                    .unwrap();
                assert!(said.contains("this build did not read it"), "{said}");
                let unsaid = [
                    "take a ",
                    "new state directory",
                    "stale",
                    "this boot",
                    "earlier boot",
                    "evidence",
                    "unproven",
                    "reboot",
                ];
                for told in unsaid {
                    assert!(!said.contains(told), "{said}");
                }
                assert_eq!(entries(&dir), standing);
                assert_eq!(kept_at(&entry), stood, "{name}, {beside}");
            }
        }
    }
}

/// A state directory that does not list fails the start form's check: a listing that was not made shows no
/// name free of an entry. A path that names a file does not list for any user, and a directory with no mode
/// bit does not list for a user whom the mode binds.
#[test]
fn the_start_form_fails_where_the_state_directory_does_not_list() {
    let scratch = Scratch::new();
    let failed = |errno: i32| {
        let error = io::Error::from_raw_os_error(errno);
        Err(Refusal {
            current: false,
            place: Place::Own,
            line: format!("cell-unstopped: the state directory: {error}"),
        })
    };
    let file = scratch.path().join("file");
    std::fs::write(&file, LATER).unwrap();
    assert_eq!(aside_unjudged(&file), failed(libc::ENOTDIR));
    let closed = scratch.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::write(closed.join(aside_of_another()), LATER).unwrap();
    let mode = |mode| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode));
    mode(0o000).unwrap();
    let bound = std::fs::read_dir(&closed).is_err();
    let read = aside_unjudged(&closed);
    mode(0o700).unwrap();
    if bound {
        assert_eq!(read, failed(libc::EACCES));
    }
}

/// The measure's record holds at most 256 bytes of a refusal's line in its member `cut`, counted as JSON
/// writes them, so a long path cuts the start form's line short there. Behind an entry's path of 64 bytes
/// that need no escape, the member holds the line whole. Behind such a path of 128 bytes it still holds the
/// two things whose loss would do most harm, which stand first: that this build did not read the entry, and
/// that the line is no clearance to bind, here or in another state directory, and no handback of a device.
#[test]
fn the_record_holds_the_start_form_s_line_whole_behind_a_path_of_64_bytes() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let (dir, entry) = set_aside(&scratch, |entry| std::fs::write(entry, EARLIER).unwrap());
    let refused = aside_unjudged(&dir).unwrap_err().line;
    let said = refused
        .strip_prefix(&format!("{}: ", entry.display()))
        .unwrap();
    let cut = |bytes: usize| {
        let name = "/cell-unstopped.4194304.aside";
        let above = "d".repeat(bytes - 1 - name.len());
        let path = format!("/{above}{name}: ");
        assert_eq!(path.len(), bytes + 2);
        let line = format!("{path}{said}");
        let end = concluded(Err(Untenured::marked(line.clone())), || {
            panic!("a release ran behind a refused tenure")
        });
        let stopped = super::record::Provenance {
            teardown: end.teardown.clone(),
            unstopped: end.unstopped,
            ..provenance()
        };
        let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
        let ran = end.ran.as_ref().map_err(Clone::clone);
        let record = ended((&inputs, "made"), ran, end.released, unstarted, stopped);
        let held = record.record["cut"].as_str().unwrap().to_owned();
        (path, line, held)
    };
    let (_, line, held) = cut(64);
    assert_eq!(held, line);
    let (path, line, held) = cut(128);
    let first = "this build did not read it; this line is no clearance to bind, here or in another state directory, and no handback of a device";
    assert!(line.starts_with(&held), "{held}");
    assert!(held.starts_with(&format!("{path}{first}")), "{held}");
}

/// The start form's check passes a directory that opens, lists and holds no entry at a name that a removal
/// sets the stop mark aside to: an empty one, and one whose entries stand at the mark's own name, which the
/// cell's own read judges, at the removal names of other records, that of an open record among them, which
/// the exercise's listing passes over, and at names that differ from the stop mark's removal name by a
/// number no process has, by its spelling or by a byte more.
#[test]
fn the_start_form_passes_a_directory_that_holds_no_removal_name_of_the_stop_mark() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    assert_eq!(aside_unjudged(&dir), Ok(()));
    let others = [
        "cell-unstopped",
        "cell-open.3.41.aside",
        "cell-identity.41.aside",
        "cell-unstopped.tmp",
        "cell-unstopped.aside",
        "cell-unstopped..aside",
        "cell-unstopped.0.aside",
        "cell-unstopped.041.aside",
        "cell-unstopped.+41.aside",
        "cell-unstopped.4294967296.aside",
        "cell-unstopped.41.aside.tmp",
        "cell-unstopped.41.asides",
        "cell-unstopped41.aside",
        "xcell-unstopped.41.aside",
    ];
    for name in others {
        std::fs::write(dir.join(name), LATER).unwrap();
    }
    assert_eq!(aside_unjudged(&dir), Ok(()));
    let mut standing = others.map(std::ffi::OsString::from);
    standing.sort();
    assert_eq!(entries(&dir), standing);
}

#[test]
fn an_input_at_a_name_of_the_state_directory_is_refused_and_stands_unchanged() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir_all(state.join("soak-store.removed")).unwrap();
    std::fs::create_dir(state.join("soak-store")).unwrap();
    std::fs::create_dir(state.join("cell-release")).unwrap();
    let link = scratch.path().join("link");
    symlink(&state, &link).unwrap();
    let whole = with_shell(super::measure_tests::variables(&state), &scratch);
    let refusal = |name: &str, path: &Path| {
        let mut changed = whole.clone();
        let path = path.to_str().unwrap().to_owned();
        changed.insert(format!("KESTRIKE_CELL_{name}"), path);
        if name == "TARGETS" {
            changed.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
        }
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)).err())
    };
    let beside = state.join("workload.json");
    std::fs::write(&beside, super::measure_tests::WORKLOAD).unwrap();
    assert_eq!(refusal("WORKLOAD", &beside), None);
    let outside = scratch.path().join("targets.json");
    std::fs::write(&outside, "{}").unwrap();
    assert_eq!(refusal("TARGETS", &outside), None);
    assert_eq!(refusal("TOOLS", &scratch.path().join("sh")), None);

    let spelled = [
        state.join("cell-tape"),
        state.join("../state/cell-record"),
        link.join("cell-samples"),
        state.join("cell-samples.tmp"),
        state.join("cell-unstopped.tmp"),
        state.join("soak-store/00000001"),
        state.join("soak-store.removed/00000001"),
        state.join("cell-release/mappings"),
        state.join("cell-release/workload.json"),
        link.join("cell-release/bind.lock"),
        state.join(state::aside_name("cell-record")),
        state.join(state::aside_name("cell-samples")),
    ];
    for spelling in &spelled {
        let placed = std::fs::canonicalize(spelling.parent().unwrap()).unwrap();
        let placed = scratch.held_at(&placed.join(spelling.file_name().unwrap()));
        for (name, bytes) in [
            ("WORKLOAD", super::measure_tests::WORKLOAD),
            ("TARGETS", "{}"),
            (
                "WC_MANIFEST",
                "kernel=6.1.0-wc
",
            ),
        ] {
            std::fs::write(&placed, bytes).unwrap();
            let named = kept(name, spelling);
            assert_eq!(refusal(name, spelling), named, "{}", spelling.display());
            assert_eq!(std::fs::read_to_string(&placed).unwrap(), bytes);
        }
        std::fs::remove_file(&placed).unwrap();
        std::fs::copy("/bin/sh", &placed).unwrap();
        let image = std::fs::read(&placed).unwrap();
        let named = kept("TOOLS", spelling);
        assert_eq!(refusal("TOOLS", spelling), named, "{}", spelling.display());
        assert_eq!(std::fs::read(&placed).unwrap(), image);
        std::fs::remove_file(&placed).unwrap();
    }
    let record = state.join("cell-record");
    std::fs::write(&record, super::measure_tests::WORKLOAD).unwrap();
    let aside = scratch.path().join("workload.json");
    symlink(&record, &aside).unwrap();
    let through = refusal("WORKLOAD", &aside);
    assert_eq!(through, kept("WORKLOAD", &aside));
    let stood = std::fs::read_to_string(&record).unwrap();
    assert_eq!(stood, super::measure_tests::WORKLOAD);
    let top = scratch.path().join("top");
    symlink(state.join("soak-store"), &top).unwrap();
    assert_eq!(refusal("TOP", &top), kept("TOP", &top));
    std::fs::remove_file(&top).unwrap();
    symlink(scratch.path(), &top).unwrap();
    assert_eq!(refusal("TOP", &top), None);

    let away = scratch.path().join("away");
    std::fs::create_dir(&away).unwrap();
    let held = away.join("workload.json");
    std::fs::write(&held, super::measure_tests::WORKLOAD).unwrap();
    assert_eq!(refusal("WORKLOAD", &held), None);
    let crossing = state.join("cell-release/mappings.tmp");
    symlink(&away, &crossing).unwrap();
    let alias = scratch.path().join("alias");
    symlink(&crossing, &alias).unwrap();
    let relative = scratch.path().join("relative");
    symlink("state/cell-release/mappings.tmp", &relative).unwrap();
    let slash = scratch.path().join("slash");
    symlink("alias/", &slash).unwrap();
    let slashdot = scratch.path().join("slashdot");
    symlink("alias/.", &slashdot).unwrap();
    for through in [&crossing, &alias, &relative, &slash, &slashdot] {
        let spelling = through.join("workload.json");
        let refused = refusal("WORKLOAD", &spelling);
        let named = kept("WORKLOAD", &spelling);
        assert_eq!(refused, named, "{}", spelling.display());
        assert!(crossing.is_symlink());
        let stood = std::fs::read_to_string(&held).unwrap();
        assert_eq!(stood, super::measure_tests::WORKLOAD);
    }
    let direct = scratch.path().join("direct");
    symlink(&away, &direct).unwrap();
    let dangling = scratch.path().join("dangling");
    symlink(state.join("cell-release/unmade"), &dangling).unwrap();
    let unowned = scratch.path().join("unowned");
    symlink(away.join("unmade"), &unowned).unwrap();
    let ended = |link: &Path, ending: &str| PathBuf::from(format!("{}{ending}", link.display()));
    for name in ["WC_MANIFEST", "TOP"] {
        let tail = alias.join("absent/tail");
        assert_eq!(refusal(name, &tail), kept(name, &tail));
        assert_eq!(refusal(name, &direct.join("absent/tail")), None);
        for ending in ["/", "//", "/.", "/./"] {
            let ended = ended(&dangling, ending);
            assert_eq!(refusal(name, &ended), kept(name, &ended), "{ending}");
        }
        assert_eq!(refusal(name, &ended(&direct, "/")), None);
        let walk = "a path the check walks against the names this command keeps in the state directory: the walk gave NotFound";
        let unwalked = format!("KESTRIKE_CELL_{name}: {}: {walk}", unowned.display());
        assert_eq!(refusal(name, &unowned), Some(unwalked));
    }
    let state = std::fs::canonicalize(&state).unwrap();
    // The sweep ahead of a run removes a file at this process's aside name of the record and of the samples,
    // so an input there, or at its staging form, collides. The same names under another process's number are
    // no names of this run, and an input there is admitted.
    for name in ["cell-record", "cell-samples"] {
        let own = state.join(state::aside_name(name));
        let staged = state.join(format!("{}.tmp", state::aside_name(name)));
        let other = state.join(format!("{name}.0.aside"));
        for (path, collision) in [(&own, true), (&staged, true), (&other, false)] {
            let read = collides(&state, path);
            assert!(
                matches!(read, Ok(read) if read == collision),
                "{}: {read:?}",
                path.display()
            );
        }
        std::fs::write(&other, super::measure_tests::WORKLOAD).unwrap();
        assert_eq!(refusal("WORKLOAD", &other), None, "{}", other.display());
        std::fs::remove_file(&other).unwrap();
    }
    for ending in ["", "/", "//", "/.", "/./", "/tail", "//tail", "/./tail"] {
        let crossed = collides(&state, &ended(&dangling, ending));
        assert!(matches!(crossed, Ok(true)), "{ending}: {crossed:?}");
        let clear = collides(&state, &ended(&direct, ending));
        assert!(matches!(clear, Ok(false)), "{ending}: {clear:?}");
        let unread = collides(&state, &ended(&unowned, ending));
        assert!(unread.is_err(), "{ending}: {unread:?}");
    }
    assert!(dangling.is_symlink() && !state.join("cell-release/unmade").exists());
}

/// A manifest at a staging name that the acquisition of the owner lock sweeps is refused by the input check, under the manifest's variable and in the check's standing words, and stands with its inode, its bytes and its one link. The file is one the sweep takes: of the case's own user, with one link, mode 0600 and no byte, at `mappings.tmp`, at `authority.tmp` and at a refused and an unconfirmed record's staging name. The case takes the measure's order: the check, and behind a check that passed alone the admission over the same inputs, with a probe that reads no device. Wherever the check passed, the admission is required to succeed, so a file that stands behind it stands behind an acquisition that ran. A check that read the list of `owned` alone would pass the manifest at each of the authority record's three names, and the admission's lock would unlink it; so would a check that handed the binder's rule the name behind the strip of its staging suffix. `mappings.tmp` is held in both forms as the staging name of `mappings`, so its row holds the refusal and does not turn with the binder's rule. The other side: a file of the same making at `notes.tmp`, at a refused record's name with 63 digits, at `authority.TMP`, at `Authority.tmp`, at a refused record's name whose 64 digits are uppercase and at `authority.tmp.tmp`, none of which the sweep takes, passes the check and stands unchanged behind the admission. A rule that folded the record's letters would refuse the fourth and the fifth, and one that also asked the binder's rule of the name behind the strip would refuse the last. The premise, in a fixture of its own in which no check runs: the admission removes a file of the same making at each of the four names. Under the start form the check holds `mappings.tmp` alone and the acquisition sweeps nothing, so a file at one of the other three stands there behind a check that passed.
#[test]
fn an_input_at_a_swept_staging_name_is_refused_ahead_of_the_owner_lock_and_stands_unchanged() {
    let digest = "0123456789abcdef".repeat(4);
    // Each swept staging name, with whether the start form's check holds it as well.
    let taken = [
        ("mappings.tmp".to_owned(), true),
        ("authority.tmp".to_owned(), false),
        (format!("authority-refused-{digest}.tmp"), false),
        (format!("authority-unconfirmed-{digest}.tmp"), false),
    ];
    let staged = |scratch: &Scratch, name: &str| {
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
        let file = state.join(name);
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o600)).unwrap();
        let meta = std::fs::symlink_metadata(&file).unwrap();
        let eligible = meta.is_file() && meta.uid() == owner(&state) && meta.nlink() == 1;
        assert!(
            eligible && meta.len() == 0,
            "premise: a file the sweep takes"
        );
        (state, file)
    };
    let admission = |inputs: &Inputs| {
        // `_quiet` keeps a spawn of another case from holding the owner lock's file across this acquisition.
        let _quiet = super::binding::spawn_quiet();
        let user = owner(&inputs.state);
        freed(|| admit(&inputs.base(), user, |_| Ok(device(inputs, Binding::Bind)))).map(drop)
    };
    let ordered = |scratch: &Scratch, name: &str| {
        let (state, file) = staged(scratch, name);
        let stood = (
            std::fs::metadata(&file).unwrap().ino(),
            std::fs::read(&file).unwrap(),
        );
        std::fs::write(state.join("workload.json"), super::measure_tests::WORKLOAD).unwrap();
        let shell = scratch.path().join("sh");
        std::fs::copy("/bin/sh", &shell).unwrap();
        let mut given = super::measure_tests::variables(&state);
        for (variable, path) in [("WC_MANIFEST", &file), ("TOOLS", &shell)] {
            let path = path.to_str().unwrap().to_owned();
            given.insert(format!("KESTRIKE_CELL_{variable}"), path);
        }
        let var =
            |name: &str| -> Option<std::ffi::OsString> { given.get(name).cloned().map(Into::into) };
        let refused = on_low_cpus(|| cell_checked(&var).err());
        let passed = refused.is_none();
        let admitted = passed.then(|| admission(&Inputs::read(&var).unwrap()));
        (refused, admitted, file, stood)
    };
    let unchanged = |name: &str, passed: bool, admitted, file: &Path, stood: &(u64, Vec<u8>)| {
        let ran: Option<Result<(), String>> = passed.then_some(Ok(()));
        assert_eq!(admitted, ran, "{name}: the admission behind the check");
        let stands = std::fs::symlink_metadata(file).map(|meta| (meta.ino(), meta.nlink()));
        let stands = stands.map_err(|error| error.kind());
        assert_eq!(
            stands,
            Ok((stood.0, 1)),
            "{name}: the entry and its one name"
        );
        assert_eq!(std::fs::read(file).unwrap(), stood.1, "{name}: its bytes");
    };
    for (name, on_start) in &taken {
        let scratch = Scratch::new();
        let (refused, admitted, file, stood) = ordered(&scratch, name);
        let named = Cell::new(on_start.then(|| kept("WC_MANIFEST", &file)).flatten());
        super::binding::head_form! {
            named.set(kept("WC_MANIFEST", &file));
        }
        assert_eq!(refused, named.into_inner(), "{name}");
        unchanged(name, refused.is_none(), admitted, &file, &stood);
    }
    let short = format!("authority-refused-{}.tmp", "0".repeat(63));
    let upper = format!("authority-refused-{}.tmp", digest.to_uppercase());
    let free = [
        "notes.tmp",
        short.as_str(),
        "authority.TMP",
        "Authority.tmp",
        upper.as_str(),
        "authority.tmp.tmp",
    ];
    for name in free {
        let scratch = Scratch::new();
        let (refused, admitted, file, stood) = ordered(&scratch, name);
        assert_eq!(refused, None, "{name}: a free name");
        unchanged(name, true, admitted, &file, &stood);
    }
    super::binding::head_form! {
        for (name, _) in &taken {
            let scratch = Scratch::new();
            let (state, file) = staged(&scratch, name);
            let admitted = admission(&inputs(&state));
            assert_eq!(admitted, Ok(()), "premise: {name}: the admission");
            let gone = std::fs::symlink_metadata(&file).map(drop);
            let gone = gone.map_err(|error| error.kind());
            assert_eq!(gone, Err(io::ErrorKind::NotFound), "premise: {name}");
        }
    }
}

#[test]
fn a_failed_sweep_of_an_earlier_run_s_files_refuses_the_run_with_and_without_a_left_identity() {
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    std::fs::create_dir(dir.join("cell-samples")).unwrap();
    let steps = [
        (Binding::Bind, Standing::None),
        (Binding::Reuse, Standing::Unrestored),
        (Binding::RemoveThenBind, Standing::Stale),
    ];
    for (step, standing) in steps {
        let admitted = device(&inputs, step);
        let unswept = "cell-samples: no regular file";
        let refused = begun(dir, &admitted, None);
        assert_eq!(refused, Err((unswept.to_owned(), standing.clone())));
        let refused = begun(dir, &admitted, Some("left".to_owned()));
        let both = format!("identity-unsynced: left; {unswept}");
        assert_eq!(refused, Err((both, standing)), "{step:?}");
        assert!(dir.join("cell-samples").is_dir());
    }
}

#[test]
fn a_seal_without_the_owner_lock_leaves_another_commands_record_and_prints_exit_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let ran = whole(&scratch);
    let mut candidate = inputs.clone();
    candidate.class = "candidate".to_owned();
    let none = || Ok::<_, Unjudged>(Vec::new());
    let end = ended(
        (&candidate, "made"),
        Ok(&ran),
        released(),
        none,
        provenance(),
    );
    assert_eq!(end.exit, 0);
    let record = dir.join("cell-record");
    let theirs = "the record of the command that holds the owner lock\n";
    std::fs::write(&record, theirs).unwrap();
    let other = freed(|| OwnerLock::acquire(dir).map_err(|_| "the owner lock".to_owned()));
    let other = other.unwrap();
    let claim = Claim::of(&other).unwrap();
    let (sealing, digest) = published_admitted(dir, &claim, &mut None, Some(SAMPLES));
    assert!(sealing.is_none() && digest.is_none());
    let unlocked = sealed(&inputs, end.clone(), sealing.is_some());
    assert_eq!((unlocked.exit, unlocked.measures.len()), (1, 0));
    assert_eq!(unlocked.record["unsynced"], "WouldBlock");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), theirs);
    let mut printed = Vec::new();
    assert_eq!(finished(&inputs, end, false, &mut printed), 1);
    let printed = String::from_utf8(printed).unwrap();
    let line = printed.strip_prefix("\nRECORD ").unwrap();
    let shown: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(
        (&shown["exit"], &shown["unsynced"]),
        (&1.into(), &"WouldBlock".into())
    );
    assert_eq!(std::fs::read_to_string(&record).unwrap(), theirs);
    assert!(!dir.join("cell-record.tmp").exists() && !dir.join("cell-samples").exists());
    drop(other);
}

struct Failing {
    room: usize,
    flush: bool,
    taken: Vec<u8>,
}

impl io::Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let fits = bytes.len().min(self.room);
        if fits == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.room -= fits;
        self.taken.extend_from_slice(&bytes[..fits]);
        Ok(fits)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.flush {
            true => Err(io::ErrorKind::StorageFull.into()),
            false => Ok(()),
        }
    }
}

#[test]
fn a_line_that_standard_output_refuses_ends_with_exit_1_behind_the_synced_record() {
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let ran = whole(&scratch);
    let lines = vec![
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#.to_owned(),
        r#"MEASURE {"target": "made.fill-throughput", "value": 1, "low": 1, "high": 1}"#.to_owned(),
    ];
    let first = concat!(
        "\n",
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3, "members": {"warm_install_run": 1048576}}"#,
        "\n"
    );
    let judge = || Ok::<_, Unjudged>(lines.clone());
    let end = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((end.exit, end.measures.len()), (0, 2));
    let synced = format!("{}\n", end.record);
    let mut all = Vec::new();
    assert_eq!(finished(&inputs, end.clone(), true, &mut all), 0);
    assert!(all.starts_with(first.as_bytes()) && all.len() > 2 * first.len());
    for (room, flush) in [
        (0, false),
        (first.len(), false),
        (all.len() - 1, false),
        (usize::MAX, true),
    ] {
        std::fs::remove_file(dir.join("cell-record")).unwrap();
        let mut out = Failing {
            room,
            flush,
            taken: Vec::new(),
        };
        let exit = finished(&inputs, end.clone(), true, &mut out);
        assert_eq!(exit, 1, "{room} {flush}");
        let record = std::fs::read_to_string(dir.join("cell-record")).unwrap();
        assert_eq!(record, synced);
        let printed = match flush {
            true => first.len(),
            false => room,
        };
        assert_eq!(out.taken, all[..printed]);
    }
}

#[test]
fn a_kernel_attribute_is_bounded_by_the_bytes_read_and_a_special_entry_reads_as_none() {
    let online = Path::new("/sys/devices/system/cpu/online");
    let reported = std::fs::metadata(online).unwrap().len();
    let text = std::fs::read_to_string(online).unwrap();
    assert!((text.len() as u64) < 64 && reported > 64, "{reported}");
    assert_eq!(attribute_within(online, 64).as_deref(), Some(text.trim()));
    assert_eq!(attribute_within(online, text.len() - 1), None);

    let scratch = Scratch::new();
    let serial = scratch.path().join("serial");
    std::fs::write(&serial, format!("vol0abc{}\n", " ".repeat(4088))).unwrap();
    assert_eq!(attribute_within(&serial, 4096).as_deref(), Some("vol0abc"));
    std::fs::write(&serial, format!("vol0abc{}\n", " ".repeat(4089))).unwrap();
    assert_eq!(attribute_within(&serial, 4096), None);
    std::fs::write(&serial, [b'v', 0xff, b'\n']).unwrap();
    assert_eq!(attribute_within(&serial, 4096), None);
    let link = scratch.path().join("link");
    symlink(online, &link).unwrap();
    assert_eq!(attribute_within(&link, 4096), None);
    assert_eq!(attribute_within(scratch.path(), 4096), None);
    let pipe = scratch.path().join("pipe");
    let mut mkfifo = std::process::Command::new("mkfifo");
    let made = super::binding::output_quiet(mkfifo.arg(&pipe)).unwrap();
    assert!(made.status.success());
    assert_eq!(attribute_within(&pipe, 4096), None);

    let (proc, real) = (Path::new("/proc"), Path::new("/proc/loadavg"));
    let figures = load_of(proc, real).unwrap();
    assert_eq!(figures.split(' ').count(), 3, "{figures}");
    assert_eq!(load_of(Path::new("/sys"), real), None);
    let dir = scratch.path();
    symlink(proc, dir.join("away")).unwrap();
    assert_eq!(load_of(dir, &dir.join("away/loadavg")), None);
    assert_eq!(load_of(dir, &pipe), None);
    assert_eq!(load_of(dir, &link), None);
    assert_eq!(load_of(dir, dir), None);
    let source = scratch.path().join("loadavg");
    std::fs::write(&source, "0.10 12.50 3.07 2/345 6789\n").unwrap();
    assert_eq!(load_of(dir, &source).as_deref(), Some("0.10 12.50 3.07"));
    for partial in [
        "0.10 12.50 3.07",
        "0.10 12.50 3.07\n",
        "0.10 12.50 3.07 2/345\n",
        "0.10 12.50 3.07 2/345 6789",
        "0.10 12.50 3.07 2-345 6789\n",
        "0.10 12.50 3.07 2/345 6789 7\n",
        "0.10 12.50 3.07 2/345 pid\n",
    ] {
        std::fs::write(&source, partial).unwrap();
        assert_eq!(load_of(dir, &source), None, "{partial:?}");
    }
    let long = format!("0.10 12.50 3.07 2/345 {}\n", "6".repeat(240));
    std::fs::write(&source, long).unwrap();
    assert_eq!(load_of(dir, &source), None);
}

#[test]
fn a_claim_is_classified_by_its_link_its_directory_sync_and_its_unlink() {
    let errno = io::Error::from_raw_os_error;
    let unreached = || -> io::Result<()> { panic!("a step ran behind the claim's decision") };
    assert_eq!(claim_kind(Ok(()), || Ok(()), unreached), Ok(true));
    let taken = claim_kind(Err(errno(libc::EEXIST)), unreached, unreached);
    assert_eq!(taken, Ok(false));
    let unlinked = claim_kind(Err(errno(libc::ENOSPC)), unreached, unreached);
    assert!(
        matches!(&unlinked, Err(Unclaimed::Refused(_))),
        "{unlinked:?}"
    );

    let traced = |second: io::Result<()>, unlink: io::Result<()>| {
        let trace = std::cell::RefCell::new(Vec::new());
        let mut left = vec![second, Err(errno(libc::EIO))];
        let sync = || {
            trace.borrow_mut().push("sync");
            left.pop().expect("two syncs at most")
        };
        let unlink = || {
            trace.borrow_mut().push("unlink");
            unlink
        };
        let unclaimed = claim_kind(Ok(()), sync, unlink).unwrap_err();
        (unclaimed, trace.into_inner())
    };
    let (removed, trace) = traced(Ok(()), Ok(()));
    assert!(
        matches!(&removed, Unclaimed::Refused(why) if why.contains("removed again")),
        "{removed:?}"
    );
    assert_eq!(trace, ["sync", "unlink", "sync"]);
    let (left, trace) = traced(Err(errno(libc::ENOSPC)), Ok(()));
    let Unclaimed::Left(why) = &left else {
        panic!("{left:?}");
    };
    assert!(
        why.starts_with("cell-identity was linked and unsynced, and its removal is unproven: ")
    );
    assert!(why.contains(&errno(libc::ENOSPC).to_string()), "{why}");
    assert_eq!(trace, ["sync", "unlink", "sync"]);
    for code in [libc::EACCES, libc::EIO, libc::ENOENT, libc::EROFS] {
        let (left, trace) = traced(Ok(()), Err(errno(code)));
        let Unclaimed::Left(why) = &left else {
            panic!("{left:?}");
        };
        assert!(
            why.starts_with("cell-identity was linked and unsynced, and its removal is unproven: ")
        );
        assert_eq!(left.why(), why);
        assert_eq!(trace, ["sync", "unlink"]);
    }
}

/// `admit_by` uses the directory it locked for the identity claim, and the device probe reads the stop mark there, after an ancestor symlink of the state path changes target.
#[test]
fn the_admission_claims_and_reads_the_stop_mark_in_the_directory_it_locked() {
    let (scratch, other, links) = (Scratch::new(), Scratch::new(), Scratch::new());
    let (locked, elsewhere) = (scratch.path().join("state"), other.path().join("state"));
    for dir in [&locked, &elsewhere] {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700)).unwrap();
    }
    let alias = links.path().join("alias");
    symlink(scratch.path(), &alias).unwrap();
    let given = alias.join("state");
    let inputs = inputs(&given);
    let user = owner(&given);
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let retargeting = |_: &OwnerLock| {
        std::fs::remove_file(&alias).unwrap();
        symlink(other.path(), &alias).unwrap();
        Ok(device(&inputs, Binding::Bind))
    };
    let claimed_in = std::cell::RefCell::new(None);
    let claim = |state: &Path, line: &str| {
        claimed_in.replace(Some(state.to_owned()));
        claimed(state, line)
    };
    let Admitted { lock, left, .. } = admit_by(&inputs.base(), user, retargeting, claim).unwrap();
    assert_eq!(left, None);
    assert_eq!(std::fs::canonicalize(&given).unwrap(), elsewhere);
    let claimed_in = claimed_in.take().expect("the claim ran");
    let (held, named) = (
        std::fs::metadata(&locked).unwrap(),
        std::fs::metadata(&claimed_in).unwrap(),
    );
    assert_eq!(
        (named.dev(), named.ino()),
        (held.dev(), held.ino()),
        "the claim names the locked directory: {claimed_in:?}"
    );
    let identity = state::read(&locked, "cell-identity").unwrap();
    assert_eq!(identity.as_deref(), Some(line.as_str()));
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

    let boot = super::binding::BOOT;
    let host = made_host(&scratch.path().join("host"), "i-0123456789abcdef0", boot);
    let unmarked = probed(&inputs.base(), &host, &lock);
    mark(&elsewhere, boot).unwrap();
    assert!(marked(&given, boot).is_err());
    assert_eq!(probed(&inputs.base(), &host, &lock), unmarked);
}

/// The owner lock binds a measure's claim to the directory it holds across a rename. Where that directory is renamed
/// aside and a fresh directory takes its path before `linked` creates `cell-identity`, a claim killed behind that
/// link leaves both names on one file in the held directory and the fresh one empty, and the next admission of the
/// held directory reads the claim as unresolved.
#[test]
fn a_measure_s_claim_links_its_mark_and_its_identity_in_the_directory_its_lock_holds() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let inputs = inputs(&path);
    let user = owner(&path);
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let moving = |file: &File, named: &Path| {
        std::fs::rename(&path, &aside)?;
        super::owner_tests::private(&path);
        super::ledger::linked(file, named)
    };
    let kill = |_: &Path| -> io::Result<()> { panic!("killed behind the identity's link") };
    let claim = |state: &Path, line: &str| super::measure::claimed_by(state, line, moving, kill);
    let admission = || admit_by(&inputs.base(), user, fresh, claim).map(drop);
    let ended = catch_unwind(AssertUnwindSafe(admission));
    assert_eq!(killed_at(ended), "killed behind the identity's link");
    assert!(
        entries(&path).is_empty(),
        "the directory at the path receives no entry"
    );
    let (named, mark) = (aside.join("cell-identity"), aside.join("cell-identity.tmp"));
    assert_eq!(
        identity_of(&named),
        identity_of(&mark),
        "both names link one file in the held directory"
    );
    assert_eq!(admitted(&aside, &line, Binding::Bind), unresolved());
    assert_eq!(identity_of(&named), identity_of(&mark), "both names stay");
}

/// A launch's admission reads and claims the identity record in the directory its start holds. Its base spells that directory as a held descriptor, so where the path the owner lock resolved names another directory behind the admission's check, the claim still lands in the held one and the directory at the path receives no entry.
#[test]
fn a_launch_s_admission_claims_its_identity_in_the_directory_its_start_holds() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let inputs = inputs(&path);
    let user = owner(&path);
    let held = super::commands::state_held(&path, user).unwrap();
    let base = super::inputs::Base {
        state: super::commands::pinned(&held),
        launch: super::commands_tests::launch_at(&path),
        ..inputs.base()
    };
    let line = identity(&base, "vol0abc", "nvme1n1");
    let rebinding = |_: &OwnerLock| {
        std::fs::rename(&path, &aside).unwrap();
        super::owner_tests::private(&path);
        Ok(device(&inputs, Binding::Bind))
    };
    let claimed_in = std::cell::RefCell::new(None);
    let claim = |state: &Path, line: &str| {
        claimed_in.replace(Some(state.to_owned()));
        claimed(state, line)
    };
    let Admitted { lock, left, .. } = admit_by(&base, user, rebinding, claim).unwrap();
    assert_eq!(left, None);
    assert_eq!(claimed_in.take(), Some(base.state.clone()));
    let identity = state::read(&aside, "cell-identity").unwrap();
    assert_eq!(
        identity.as_deref(),
        Some(line.as_str()),
        "the held directory"
    );
    let at_path = std::fs::read_dir(&path).unwrap().count();
    assert_eq!(at_path, 0, "the directory at the path receives no entry");

    // The probe of a launch reads the stop mark in the held directory too: a mark there refuses the probe
    // while the directory at the path holds none.
    let boot = super::binding::BOOT;
    let host = made_host(&scratch.path().join("host"), "i-0123456789abcdef0", boot);
    let unmarked = probed(&base, &host, &lock);
    mark(&aside, boot).unwrap();
    let refused = probed(&base, &host, &lock).unwrap_err();
    assert!(refused.contains("unproven in this boot"), "{refused}");
    assert_ne!(unmarked, Err(refused), "the mark alone refuses the probe");
    drop(lock);
}

#[test]
fn an_identity_left_linked_and_unsynced_ends_through_the_record_with_exit_1_and_no_measure_line() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let user = owner(dir);
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let held = || state::read(dir, "cell-identity").unwrap();
    std::fs::write(dir.join("cell-samples"), "an earlier run's samples\n").unwrap();
    let errno = io::Error::from_raw_os_error;
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));

    let removed = |_: &Path, _: &str| {
        let mut syncs = vec![Ok(()), Err(errno(libc::EIO))];
        claim_kind(Ok(()), move || syncs.pop().unwrap(), || Ok(()))
    };
    let refused = freed(|| admit_by(&inputs.base(), user, fresh, removed).map(drop));
    let refused = refused.unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: ") && refused.contains("removed again"),
        "{refused}"
    );
    assert!(dir.join("cell-samples").exists() && held().is_none());

    let left = |state: &Path, line: &str| {
        std::fs::write(state.join("cell-identity"), line).unwrap();
        claim_kind(
            Ok(()),
            || Err(errno(libc::EIO)),
            || Err(errno(libc::EACCES)),
        )
    };
    let Admitted {
        device: admitted,
        lock,
        left,
    } = freed(|| admit_by(&inputs.base(), user, fresh, left)).unwrap();
    assert_eq!(admitted, device(&inputs, Binding::Bind));
    let (cut, standing) = begun(dir, &admitted, left).unwrap_err();
    let named =
        "identity-unsynced: cell-identity was linked and unsynced, and its removal is unproven: ";
    assert!(cut.starts_with(named), "{cut}");
    assert_eq!(standing, Standing::None);
    assert!(!dir.join("cell-samples").exists());
    assert_eq!(held().as_deref(), Some(line.as_str()));

    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let unreleased = handed_back(standing, |_| panic!("a release ran"));
    let end = ended(
        (&inputs, "ebs"),
        Err(cut.clone()),
        unreleased,
        unjudged,
        provenance(),
    );
    assert_eq!((end.exit, end.measures.len()), (1, 0));
    assert_eq!(end.record["cut"], cut.as_str());
    assert_eq!(end.record["release"], "no bind stood");
    let mut out = Vec::new();
    assert_eq!(finished(&inputs, end, true, &mut out), 1);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("\nRECORD ") && !printed.contains("MEASURE "));
    let stored = state::read(dir, "cell-record").unwrap().unwrap();
    assert!(stored.contains("identity-unsynced: "), "{stored}");
    assert_eq!(held().as_deref(), Some(line.as_str()));
    drop(lock);

    assert_eq!(begun(dir, &admitted, None), Ok(()));
}

fn with_one_failed_directory_sync<T>(act: impl FnOnce() -> T) -> T {
    use super::binding::{RecordStep, Scripted};
    let (step, eio) = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let (value, reached) = super::owner_tests::scripted(vec![(step, eio)], Box::new(|_| {}), act);
    assert!(reached.contains(&(step, Some(eio))));
    value
}

fn no_identity_link(_: &File, _: &Path) -> io::Result<()> {
    panic!("the identity is linked behind the mark's failed setup")
}

#[test]
fn a_name_installed_ahead_of_a_failed_directory_sync_is_removed_again() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let first = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let second = identity(&inputs.base(), "vol0abd", "nvme1n1");
    let unsynced = with_one_failed_directory_sync(|| {
        super::measure::claimed_by(dir, &first, no_identity_link, state::sync_directory)
    })
    .unwrap_err();
    let unmarked = "cell-identity.tmp was linked and unsynced: ";
    assert!(
        matches!(&unsynced, Unclaimed::Refused(why) if why.starts_with(unmarked)),
        "{unsynced:?}"
    );
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    let linked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, mark, name) = (
        linked.clone(),
        dir.join("cell-identity.tmp"),
        dir.join("cell-identity"),
    );
    let observe = move |step: super::binding::RecordStep| {
        if step == super::binding::RecordStep::DirectorySync {
            seen.borrow_mut().push((mark.exists(), name.exists()));
        }
    };
    let (passed, failed) = (
        super::binding::Scripted::Pass,
        super::binding::Scripted::Errno(libc::EIO),
    );
    let sync = super::binding::RecordStep::DirectorySync;
    let outcomes = vec![(sync, passed), (sync, failed)];
    let claim = || claimed(dir, &first);
    let (unsynced, _) = super::owner_tests::scripted(outcomes, Box::new(observe), claim);
    assert!(
        matches!(&unsynced, Err(Unclaimed::Refused(why)) if why.contains("removed again")),
        "{unsynced:?}"
    );
    let marked = [(true, false), (true, true), (true, false), (false, false)];
    assert_eq!(
        linked.take(),
        marked,
        "the mark stands at the sync ahead of the link"
    );
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    let outcomes = vec![(sync, passed), (sync, failed)];
    let admission = || admitted(dir, &first, Binding::Bind);
    let (refused, _) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), admission);
    let refused = refused.unwrap_err();
    assert!(
        matches!(&refused, Unclaimed::Refused(why)
            if why.starts_with("KESTRIKE_CELL_STATE: ") && why.contains("removed again")),
        "{refused:?}"
    );
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
    assert_eq!(admitted(dir, &second, Binding::Bind), Ok(()));
    let standing = with_one_failed_directory_sync(|| admitted(dir, &second, Binding::Bind));
    let standing = standing.unwrap_err();
    assert!(
        matches!(&standing, Unclaimed::Refused(why) if why.starts_with("KESTRIKE_CELL_STATE: ")),
        "{standing:?}"
    );
    let held = state::read(dir, "cell-identity").unwrap();
    assert_eq!(held.as_deref(), Some(second.as_str()));

    let lock = OwnerLock::acquire(dir).expect("the owner lock of a directory that no case locked");
    let digest = with_one_failed_directory_sync(|| published(&lock, SAMPLES));
    assert!(digest.is_none());
    assert!(!dir.join("cell-samples.tmp").exists());
    assert!(!dir.join("cell-samples").exists());
    let digest = published(&lock, SAMPLES);
    assert_eq!(digest, Some(sha256_of(SAMPLES.as_bytes())));
    drop(lock);

    assert!(!dir.join("cell-unstopped").exists());
    let begun = with_one_failed_directory_sync(|| custody_begun(dir, "b1", true));
    let unwritten = begun.unwrap_err();
    assert!(!unwritten.is_marked(), "{unwritten:?}");
    assert!(unwritten.why().starts_with("cell-unstopped: "));
    assert!(!dir.join("cell-unstopped").exists());
}

/// An early tenure installs its custody mark by a link, which keeps an entry that stands at the name. A mark that another writer puts at the name between the owner's read of the name and its install stays by its inode and its bytes, whether it holds this boot's id, an earlier boot's or no boot's, the owner adds no entry of its own, and the tenure is refused as unmarked.
#[test]
fn a_custody_mark_that_arrives_between_the_read_and_the_install_is_kept_and_the_tenure_refused() {
    use super::binding::RecordStep;
    let earlier = "6f2a9a1c-0000-4000-8000-000000000001";
    let boot = super::binding::BOOT;
    let rows = [
        (boot, Some("unproven in this boot")),
        ("another\n", Some("holds no boot's id")),
        (earlier, None),
    ];
    for (bytes, read) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        let (marker, staged) = (dir.join("cell-unstopped"), dir.join("cell-unstopped.tmp"));
        let planted = Planted::default();
        let (held, arrival) = (std::rc::Rc::clone(&planted), marker.clone());
        let arrive = std::rc::Rc::new(move || {
            if held.get().is_none() {
                std::fs::write(&arrival, bytes).unwrap();
                held.set(Some(identity_of(&arrival)));
            }
        });
        // The install's step behind the read: the hook ahead of the link, or a file sync of a record write.
        let (placing, synced) = (std::rc::Rc::clone(&arrive), arrive);
        state::PLACING.set(Some(Box::new(move || placing())));
        let observe = Box::new(move |at| {
            if at == RecordStep::FileSync {
                synced();
            }
        });
        let begin = || custody_begun(&dir, boot, true);
        let (begun, _) = super::owner_tests::scripted(Vec::new(), observe, begin);
        state::PLACING.take();
        assert!(planted.get().is_some(), "{bytes:?}: the mark arrived");
        let refused = begun.expect_err("the tenure begins over another writer's mark");
        assert!(!refused.is_marked(), "{refused:?}");
        assert_eq!(refused.why(), "cell-unstopped: Other", "{bytes:?}");
        let kept = std::fs::read_to_string(&marker).ok();
        assert_eq!(kept.as_deref(), Some(bytes), "the other file is kept");
        let entry = Some(identity_of(&marker));
        assert_eq!(entry, planted.get(), "{bytes:?}: by its inode");
        assert!(!staged.exists(), "{bytes:?}: no entry of the owner");
        match (marked(&dir, boot), read) {
            (Err(blocked), Some(read)) => assert!(blocked.contains(read), "{blocked}"),
            (Ok(()), None) => {}
            (blocked, _) => panic!("{bytes:?}: {blocked:?}"),
        }
    }
}

/// A clean end removes the custody mark only where it is the file this owner installed. A mark that another writer put at the name during the tenure, by a rename over the owner's or behind an unlink of it, stays by its inode and its bytes, and the end reads unfinished. An unproven stop behind such a mark of this boot leaves it too, and the mark the owner installed is removed by a clean end, which leaves the directory empty.
#[test]
fn a_clean_end_removes_the_owner_s_own_custody_mark_and_leaves_another_writer_s() {
    let boot = super::binding::BOOT;
    let clean = || -> Result<((), Stopped), Untenured> { Ok(((), Stopped::Clean)) };
    let unproven =
        || -> Result<((), Stopped), Untenured> { Ok(((), Stopped::Unproven("a stop".to_owned()))) };
    for renamed in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let (marker, staged) = (dir.join("cell-unstopped"), dir.join("cell-unstopped.tmp"));
        assert_eq!(custody_begun(dir, boot, true), Ok(()));
        match renamed {
            true => {
                std::fs::write(dir.join("side"), boot).unwrap();
                std::fs::rename(dir.join("side"), &marker).unwrap();
            }
            false => {
                std::fs::remove_file(&marker).unwrap();
                std::fs::write(&marker, boot).unwrap();
            }
        }
        let another = identity_of(&marker);
        assert_eq!(custody_ended(dir, boot, true, unproven()), unproven());
        assert_eq!(
            identity_of(&marker),
            another,
            "{renamed}: behind the rewrite"
        );
        let ended = custody_ended(dir, boot, true, clean()).unwrap().1;
        assert_eq!(
            ended,
            Stopped::Unfinished("cell-unstopped: Other".to_owned()),
            "{renamed}"
        );
        assert_eq!(identity_of(&marker), another, "{renamed}: by its inode");
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), boot);
        assert!(!staged.exists(), "{renamed}: no entry of the owner");
        assert!(
            marked(dir, boot).is_err(),
            "{renamed}: the mark still holds"
        );
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(custody_begun(dir, boot, true), Ok(()));
    assert_eq!(custody_ended(dir, boot, true, unproven()), unproven());
    assert_eq!(custody_ended(dir, boot, true, clean()), clean());
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
}

pub(crate) type Planted = std::rc::Rc<Cell<Option<(u64, u64)>>>;

pub(crate) fn replaced_at_a_sync(
    named: PathBuf,
) -> (Box<dyn FnMut(super::binding::RecordStep)>, Planted) {
    replaced_at_a_sync_by(named, b"another\n".to_vec())
}

pub(crate) fn replaced_at_a_sync_by(
    named: PathBuf,
    bytes: Vec<u8>,
) -> (Box<dyn FnMut(super::binding::RecordStep)>, Planted) {
    let planted = Planted::default();
    let held = std::rc::Rc::clone(&planted);
    let observe = Box::new(move |at| {
        let synced = at == super::binding::RecordStep::DirectorySync;
        if synced && named.exists() && held.get().is_none() {
            let side = named.with_file_name("side");
            std::fs::write(&side, &bytes).unwrap();
            std::fs::rename(&side, &named).unwrap();
            held.set(Some(identity_of(&named)));
        }
    });
    (observe, planted)
}

pub(crate) fn identity_of(path: &Path) -> (u64, u64) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

fn unresolved() -> Result<(), Unclaimed> {
    let why = "cell-identity's claim of an earlier command has no verdict";
    Err(Unclaimed::Left(why.to_owned()))
}

fn killed_at<T: std::fmt::Debug>(ended: std::thread::Result<T>) -> String {
    let stopped = ended.expect_err("the call ends at its kill");
    match stopped.downcast::<&str>() {
        Ok(said) => (*said).to_owned(),
        Err(stopped) => *stopped.downcast::<String>().expect("the kill's words"),
    }
}

fn cut(dir: &Path, line: &str) {
    let kill =
        |_: &File, _: &Path| -> io::Result<()> { panic!("killed ahead of the identity's link") };
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::measure::claimed_by(dir, line, kill, state::sync_directory)
    }));
    assert_eq!(killed_at(ended), "killed ahead of the identity's link");
    assert_eq!(entries(dir), ["cell-identity.tmp"], "the cut claim's mark");
}

fn killed(dir: &Path, line: &str) {
    let kill = |_: &Path| -> io::Result<()> { panic!("killed behind the identity's link") };
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::measure::claimed_by(dir, line, super::ledger::linked, kill)
    }));
    assert_eq!(killed_at(ended), "killed behind the identity's link");
}

/// When a removal fails to rename an identity back, the distinct identity at the aside name blocks admission regardless of whether `cell-identity.tmp` exists. Admission preserves the single-link mark if present and succeeds once both entries are gone.
#[test]
fn the_admission_refuses_beside_an_identity_that_a_removal_took_aside_and_keeps_the_mark() {
    use super::measure::displaced;
    let inputs = inputs(Scratch::new().path());
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    let aside = "cell-identity.4194304.aside";
    let refused = |name: &str| {
        let why = "holds an identity that a removal took aside and did not return";
        Err(Unclaimed::Refused(format!(
            "KESTRIKE_CELL_STATE: {name} {why}"
        )))
    };

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    let mark = identity_of(&dir.join("cell-identity.tmp"));
    std::fs::write(dir.join(aside), &other).unwrap();
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        refused(aside),
        "a mark of one link"
    );
    assert_eq!(entries(dir), [aside, "cell-identity.tmp"]);
    assert_eq!(
        identity_of(&dir.join("cell-identity.tmp")),
        mark,
        "the mark stays"
    );
    std::fs::remove_file(dir.join("cell-identity.tmp")).unwrap();
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        refused(aside),
        "no mark"
    );
    assert_eq!(entries(dir), [aside], "and nothing is claimed");
    std::fs::remove_file(dir.join(aside)).unwrap();
    assert_eq!(admitted(dir, &line, Binding::Bind), Ok(()));
    assert_eq!(entries(dir), ["cell-identity"]);

    let scratch = Scratch::new();
    let dir = scratch.path();
    cut(dir, &line);
    for unformed in [
        "cell-identity.aside",
        "cell-identity.04.aside",
        "cell-identity.4294967296.aside",
    ] {
        std::fs::write(dir.join(unformed), &other).unwrap();
    }
    let held = File::open(dir.join("cell-identity.tmp")).unwrap();
    assert_eq!(
        displaced(dir, Some(&held), 4).unwrap(),
        None,
        "no removal's name"
    );
    std::fs::hard_link(dir.join("cell-identity.tmp"), dir.join(aside)).unwrap();
    assert_eq!(
        displaced(dir, Some(&held), 5).unwrap(),
        None,
        "a link of the mark"
    );
    assert_eq!(displaced(dir, None, 5).unwrap().as_deref(), Some(aside));
    let over = displaced(dir, Some(&held), 4).unwrap_err();
    assert_eq!(over.kind(), io::ErrorKind::QuotaExceeded, "{over}");
    assert_eq!(
        admitted(dir, &line, Binding::Bind),
        unresolved(),
        "the mark's own second link"
    );
}

#[test]
fn a_custody_mark_s_cleanup_behind_a_failed_directory_sync_removes_its_own_mark_alone() {
    use super::binding::{RecordStep, Scripted};
    let unsynced = || vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let unlinks = |reached: &[(RecordStep, Option<Scripted>)]| {
        let unlinked = |(at, _): &&(RecordStep, Option<Scripted>)| *at == RecordStep::Unlink;
        reached.iter().filter(unlinked).count()
    };
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let marker = dir.join("cell-unstopped");
    let begin = || custody_begun(&dir, "b1", true);
    let (begun, reached) = super::owner_tests::scripted(unsynced(), Box::new(|_| {}), begin);
    let refused = begun.unwrap_err();
    assert!(refused.why().starts_with("cell-unstopped: "), "{refused:?}");
    assert!(!refused.why().contains(" stays"), "{refused:?}");
    assert_eq!(unlinks(&reached), 1, "the owner's own mark: {reached:?}");
    assert!(!marker.exists(), "the owner's own mark is removed");

    let (observe, planted) = replaced_at_a_sync(marker.clone());
    let begin = || custody_begun(&dir, "b1", true);
    let (begun, reached) = super::owner_tests::scripted(unsynced(), observe, begin);
    let refused = begun.unwrap_err();
    assert!(!refused.is_marked(), "{refused:?}");
    assert_eq!(
        refused.why(),
        "cell-unstopped: Other",
        "the identity check behind the failed sync reads another file: {refused:?}"
    );
    assert_eq!(unlinks(&reached), 0, "another file: {reached:?}");
    let kept = std::fs::read_to_string(&marker).ok();
    assert_eq!(kept.as_deref(), Some("another\n"), "the other file is kept");
    assert_eq!(Some(identity_of(&marker)), planted.get(), "by its inode");

    std::fs::remove_file(&marker).unwrap();
    symlink(dir.join("absent"), &marker).unwrap();
    assert!(
        custody_begun(&dir, "b1", true).is_err(),
        "a link at the name"
    );
    let link = std::fs::symlink_metadata(&marker).unwrap();
    assert!(link.file_type().is_symlink(), "the link is kept");
    let unread = state::remove_own(&dir, "cell-unstopped").unwrap_err();
    assert!(
        unread
            .to_string()
            .starts_with(&marker.display().to_string())
    );
    let link = std::fs::symlink_metadata(&marker).unwrap();
    assert!(link.file_type().is_symlink(), "the cleanup keeps the link");
}

#[test]
fn an_identity_replaced_at_a_failed_directory_sync_is_left_in_place() {
    use super::binding::{RecordStep, Scripted};
    let sync = RecordStep::DirectorySync;
    let unsynced = || vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let mismatch = |dir: &Path| {
        let named = dir.join("cell-identity").display().to_string();
        format!("{named} is another entry than the file written")
    };
    let dir = scratch.path().to_owned();
    let named = dir.join("cell-identity");
    let planted = Planted::default();
    let swapped = |file: &File, named: &Path| {
        super::ledger::linked(file, named)?;
        let side = named.with_file_name("side");
        std::fs::write(&side, "another\n")?;
        std::fs::rename(&side, named)?;
        planted.set(Some(identity_of(named)));
        Ok(())
    };
    let claim = || super::measure::claimed_by(&dir, &line, swapped, state::sync_directory);
    let (refused, reached) = super::owner_tests::scripted(unsynced(), Box::new(|_| {}), claim);
    let unmarked = "; cell-identity.tmp's removal behind the claim's verdict is unproven: ";
    assert!(
        matches!(&refused, Err(Unclaimed::Refused(why))
            if why.starts_with(&mismatch(&dir)) && why.contains(unmarked) && why.ends_with("(os error 5)")),
        "an identity replaced at the link, the mark's removal unsynced: {refused:?}, {reached:?}"
    );
    let kept = std::fs::read_to_string(&named).ok();
    assert_eq!(kept.as_deref(), Some("another\n"), "replaced at the link");
    assert_eq!(Some(identity_of(&named)), planted.get(), "at the link");
    assert_eq!(entries(&dir), ["cell-identity"], "the mark is unlinked");

    for (bytes, what) in [
        ("another\n", "other bytes"),
        (line.as_str(), "the claim's bytes"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        let named = dir.join("cell-identity");
        let (observe, planted) = replaced_at_a_sync_by(named.clone(), bytes.into());
        let claim = || {
            super::measure::claimed_by(&dir, &line, super::ledger::linked, state::sync_directory)
        };
        let (refused, reached) = super::owner_tests::scripted(unsynced(), observe, claim);
        let unsynced = "was linked and unsynced, and another entry stands at its name: ";
        assert!(
            matches!(&refused, Err(Unclaimed::Refused(why))
                if why.contains(unsynced) && why.ends_with(&mismatch(&dir))),
            "an identity replaced during the failed sync, {what}: {refused:?}, {reached:?}"
        );
        let kept = std::fs::read_to_string(&named).ok();
        assert_eq!(kept.as_deref(), Some(bytes), "{what}");
        assert_eq!(Some(identity_of(&named)), planted.get(), "{what}");
        assert_eq!(
            entries(&dir),
            ["cell-identity"],
            "{what}: the mark is removed"
        );
    }

    // The rollback behind the failed verdict sync checks the identity's name and then takes it aside; an entry
    // that replaces the claim's file between the check and the rename stays at the name by its inode and bytes.
    for (bytes, what) in [
        ("another\n", "other bytes"),
        (line.as_str(), "the claim's bytes"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path().to_owned();
        let named = dir.join("cell-identity");
        let planted = Planted::default();
        let (held, side, at) = (
            std::rc::Rc::clone(&planted),
            dir.join("side"),
            named.clone(),
        );
        let bytes_planted = bytes.to_owned();
        let replacing = move || {
            std::fs::write(&side, &bytes_planted).unwrap();
            std::fs::rename(&side, &at).unwrap();
            held.set(Some(identity_of(&at)));
        };
        state::TAKING.set(Some(Box::new(replacing)));
        let unsynced =
            |_: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(libc::EIO)) };
        let refused = super::measure::claimed_by(&dir, &line, super::ledger::linked, unsynced);
        let unreached = state::TAKING.take().is_some();
        let replaced =
            "cell-identity was linked and unsynced, and another entry stands at its name: ";
        assert!(
            matches!(&refused, Err(Unclaimed::Refused(why))
                if why.starts_with(replaced) && why.ends_with(&mismatch(&dir))),
            "an identity replaced behind the rollback's check, {what}: {refused:?}"
        );
        assert!(!unreached, "{what}: the rollback took the name aside");
        let kept = std::fs::read_to_string(&named).ok();
        assert_eq!(
            kept.as_deref(),
            Some(bytes),
            "{what}: the replacement's bytes"
        );
        assert_eq!(
            Some(identity_of(&named)),
            planted.get(),
            "{what}: by its inode"
        );
        assert_eq!(
            entries(&dir),
            ["cell-identity"],
            "{what}: the mark is removed"
        );
    }

    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let aside = dir.join(format!("cell-identity.{}.aside", std::process::id()));
    let vanishing = move || std::fs::remove_file(&aside).unwrap();
    state::DISCARDING.set(Some(Box::new(vanishing)));
    let syncs = Cell::new(0);
    let unsynced_once = |at: &Path| {
        syncs.set(syncs.get() + 1);
        match syncs.get() {
            1 => Err(io::Error::from_raw_os_error(libc::EIO)),
            _ => state::sync_directory(at),
        }
    };
    let left = super::measure::claimed_by(&dir, &line, super::ledger::linked, unsynced_once);
    let reached = state::DISCARDING.take().is_none();
    assert!(reached, "the rollback compared the entry at the aside name");
    let unproven = "cell-identity was linked and unsynced, and its removal is unproven: ";
    assert!(
        matches!(&left, Err(Unclaimed::Left(why))
            if why.starts_with(unproven) && why.ends_with("(os error 2)")),
        "the aside name is empty at the rollback's unlink: {left:?}"
    );
    assert_eq!(syncs.get(), 1, "the verdict's one sync");
    assert_eq!(entries(&dir), ["cell-identity.tmp"], "the mark stays");
}

#[test]
fn an_identity_replaced_at_a_failed_sync_refuses_the_run_and_retires_nothing() {
    use super::binding::{RecordStep, Scripted};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let user = owner(dir);
    let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
    for (name, bytes) in standing {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let replaced = |state: &Path, line: &str| {
        let (observe, _) = replaced_at_a_sync(state.join("cell-identity"));
        let sync = RecordStep::DirectorySync;
        let unsynced = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
        let claim = || {
            super::measure::claimed_by(state, line, super::ledger::linked, state::sync_directory)
        };
        super::owner_tests::scripted(unsynced, observe, claim).0
    };
    let run = || {
        let admitted = admit_by(&inputs.base(), user, fresh, replaced)?;
        let begun = begun(dir, &admitted.device, admitted.left);
        begun.map_err(|(why, _)| why)
    };
    let refused = freed(run).unwrap_err();
    for (name, bytes) in standing {
        let kept = std::fs::read_to_string(dir.join(name)).ok();
        assert_eq!(kept.as_deref(), Some(bytes), "{name} survives");
    }
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: ")
            && refused.contains("was linked and unsynced, and another entry stands at its name: ")
            && refused.ends_with("is another entry than the file written"),
        "the verdict's sync fails with the identity replaced: {refused}"
    );
    let other = std::fs::read_to_string(dir.join("cell-identity")).ok();
    assert_eq!(other.as_deref(), Some("another\n"), "the other entry");
    let marks = |name: &std::ffi::OsString| name.to_string_lossy().starts_with("cell-identity.tmp");
    let stray: Vec<_> = entries(dir).into_iter().filter(marks).collect();
    assert!(stray.is_empty(), "the mark is removed: {stray:?}");
}

#[test]
fn an_identity_replaced_behind_the_rollback_s_check_refuses_the_run_though_its_restore_is_unsynced()
{
    use super::binding::{RecordStep, Scripted};
    let _quiet = super::binding::spawn_quiet();
    for restore in [libc::EIO, libc::ENOENT] {
        let scratch = Scratch::new();
        let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
        let user = owner(dir);
        let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
        for (name, bytes) in standing {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let named = dir.join("cell-identity");
        let planted = Planted::default();
        let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
        let replaced = |state: &Path, line: &str| {
            let (held, side, at) = (
                std::rc::Rc::clone(&planted),
                dir.join("side"),
                named.clone(),
            );
            let replacing = move || {
                std::fs::write(&side, "another\n").unwrap();
                std::fs::rename(&side, &at).unwrap();
                held.set(Some(identity_of(&at)));
            };
            state::TAKING.set(Some(Box::new(replacing)));
            let (sync, eio) = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
            let unreturned = Scripted::Errno(restore);
            let unsynced = vec![(sync, Scripted::Pass), (sync, eio), (sync, unreturned)];
            let claim = || {
                let linked = super::ledger::linked;
                super::measure::claimed_by(state, line, linked, state::sync_directory)
            };
            let returned = {
                let (held, at, mut syncs) = (std::rc::Rc::clone(&planted), named.clone(), 0);
                move |step: RecordStep| {
                    syncs += usize::from(step == sync);
                    if step == sync && syncs == 3 {
                        let stands = std::fs::symlink_metadata(&at)
                            .ok()
                            .map(|_| identity_of(&at));
                        assert!(stands.is_some(), "the restore's sync finds the name empty");
                        assert_eq!(stands, held.get(), "the other entry, at its name");
                    }
                }
            };
            let (claimed, reached) =
                super::owner_tests::scripted(unsynced, Box::new(returned), claim);
            let failed: Vec<_> = (reached.iter())
                .filter(|step| matches!(step.1, Some(Scripted::Errno(_))))
                .collect();
            assert_eq!(
                failed,
                [&(sync, Some(eio)), &(sync, Some(unreturned))],
                "the verdict's sync and the restore's sync: {reached:?}"
            );
            claimed
        };
        let run = || {
            let admitted = admit_by(&inputs.base(), user, fresh, replaced)?;
            let begun = begun(dir, &admitted.device, admitted.left);
            begun.map_err(|(why, _)| why)
        };
        let refused = freed(run).unwrap_err();
        assert!(
            state::TAKING.take().is_none(),
            "the rollback took the name aside"
        );
        let another = "was linked and unsynced, and another entry stands at its name: ";
        let unsynced = concat!(
            "is another entry than the file written, ",
            "and the directory sync behind its return failed: "
        );
        assert!(
            refused.starts_with("KESTRIKE_CELL_STATE: ")
                && refused.contains(another)
                && refused.contains(unsynced)
                && refused.ends_with(&format!("(os error {restore})")),
            "the restore's sync fails behind a replaced identity: {refused}"
        );
        for (name, bytes) in standing {
            let kept = state::read(dir, name).unwrap();
            assert_eq!(kept.as_deref(), Some(bytes), "{name} survives");
        }
        let other = std::fs::read_to_string(&named).ok();
        assert_eq!(other.as_deref(), Some("another\n"), "the other entry");
        assert_eq!(Some(identity_of(&named)), planted.get(), "by its inode");
        let left = ["bind.lock", "cell-identity", "cell-record", "cell-samples"];
        assert_eq!(entries(dir), left, "no mark and no aside entry stay");
    }
}

#[test]
fn a_rollback_whose_aside_entry_is_gone_beside_another_identity_refuses_the_run_and_retires_nothing()
 {
    refused_beside_another_identity("unlinked");
}

#[test]
fn a_rollback_whose_rename_back_meets_a_third_file_refuses_the_run_and_retires_nothing() {
    refused_beside_another_identity("retaken");
}

#[test]
fn a_rollback_whose_taken_file_left_the_aside_name_refuses_the_run_and_retires_nothing() {
    refused_beside_another_identity("moved");
}

fn refused_beside_another_identity(scene: &str) {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let user = owner(dir);
    let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
    for (name, bytes) in standing {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let named = dir.join("cell-identity");
    let aside = dir.join(format!("cell-identity.{}.aside", std::process::id()));
    let (kept, side) = (dir.join("kept"), dir.join("side"));
    let planted = Planted::default();
    let plant = |bytes: &'static str| {
        let (held, side, at) = (std::rc::Rc::clone(&planted), side.clone(), named.clone());
        move || {
            std::fs::write(&side, bytes).unwrap();
            std::fs::rename(&side, &at).unwrap();
            held.set(Some(identity_of(&at)));
        }
    };
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let rolled_back = |state: &Path, line: &str| {
        match scene {
            "unlinked" => {
                let (gone, another) = (aside.clone(), plant("another\n"));
                state::DISCARDING.set(Some(Box::new(move || {
                    std::fs::remove_file(&gone).unwrap();
                    another();
                })));
            }
            "retaken" => {
                state::TAKING.set(Some(Box::new(plant("another\n"))));
                state::RETURNING.set(Some(Box::new(plant("a third\n"))));
            }
            _ => {
                state::TAKING.set(Some(Box::new(plant("another\n"))));
                let (from, to) = (aside.clone(), kept.clone());
                let moving = move || std::fs::rename(&from, &to).unwrap();
                state::RETURNING.set(Some(Box::new(moving)));
            }
        }
        let unsynced =
            |_: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(libc::EIO)) };
        super::measure::claimed_by(state, line, super::ledger::linked, unsynced)
    };
    let run = || {
        let admitted = admit_by(&inputs.base(), user, fresh, rolled_back)?;
        let begun = begun(dir, &admitted.device, admitted.left);
        begun.map_err(|(why, _)| why)
    };
    let refused = freed(run).unwrap_err();
    let unreached = [
        state::TAKING.take().is_some(),
        state::DISCARDING.take().is_some(),
        state::RETURNING.take().is_some(),
    ];
    assert_eq!(unreached, [false; 3], "{scene}: each seam it set ran");
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: cell-identity was linked and unsynced, "),
        "{scene}: {refused}"
    );
    assert!(!refused.contains("identity-unsynced"), "{scene}: {refused}");
    for (name, bytes) in standing {
        let held = state::read(dir, name).unwrap();
        assert_eq!(held.as_deref(), Some(bytes), "{scene}: {name} survives");
    }
    let read = |path: &Path| match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{scene}: {}: {error}", path.display()),
    };
    let (stands, taken, moved) = match scene {
        "unlinked" => (Some("another\n"), None, None),
        "retaken" => (Some("a third\n"), Some("another\n"), None),
        _ => (None, None, Some("another\n")),
    };
    assert_eq!(
        read(&named).as_deref(),
        stands,
        "{scene}: the identity's name"
    );
    assert_eq!(read(&aside).as_deref(), taken, "{scene}: the aside name");
    assert_eq!(read(&kept).as_deref(), moved, "{scene}: the moved file");
    if stands.is_some() {
        assert_eq!(
            Some(identity_of(&named)),
            planted.get(),
            "{scene}: by inode"
        );
    }
    let unreturned = scene != "unlinked";
    let mark = dir.join("cell-identity.tmp").exists();
    assert_eq!(mark, unreturned, "{scene}: the mark stays unless resolved");
}

/// A rollback takes another file from the identity's name, and the claim's own file stands at that name again ahead
/// of the return. The run is refused with the claim unresolved: the identity and the mark link the claim's file and
/// the other file stays at the aside name. The next command of the same line is cut as `identity-unsynced` and
/// moves none of the three.
#[test]
fn a_claim_s_own_file_put_back_inside_its_rollback_refuses_the_run_and_cuts_the_next_command() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let user = owner(dir);
    let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
    let aside = dir.join(format!("cell-identity.{}.aside", std::process::id()));
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let rolled_back = |state: &Path, line: &str| {
        let (side, at) = (dir.join("side"), named.clone());
        state::TAKING.set(Some(Box::new(move || {
            std::fs::write(&side, "another\n").unwrap();
            std::fs::rename(&side, &at).unwrap();
        })));
        let (own, at) = (mark.clone(), named.clone());
        state::RETURNING.set(Some(Box::new(move || {
            std::fs::hard_link(&own, &at).unwrap();
        })));
        let unsynced =
            |_: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(libc::EIO)) };
        super::measure::claimed_by(state, line, super::ledger::linked, unsynced)
    };
    let run = || admit_by(&inputs.base(), user, fresh, rolled_back).map(drop);
    let refused = freed(run).unwrap_err();
    let unreached = [
        state::TAKING.take().is_some(),
        state::RETURNING.take().is_some(),
    ];
    assert_eq!(unreached, [false; 2], "each seam it set ran");
    let unreturned = "KESTRIKE_CELL_STATE: cell-identity was linked and unsynced, and an entry taken from its name was not returned: ";
    assert!(refused.starts_with(unreturned), "{refused}");
    let claim = identity_of(&mark);
    let stands = |what: &str| {
        let names = (identity_of(&named), identity_of(&mark));
        assert_eq!(names, (claim, claim), "{what}: both names link one file");
        let taken = std::fs::read(&aside).unwrap();
        assert_eq!(taken, b"another\n", "{what}: the aside name");
    };
    stands("behind the refused run");
    let next = || {
        let admitted = admit(&inputs.base(), user, fresh)?;
        begun(dir, &admitted.device, admitted.left).map_err(|(why, _)| why)
    };
    let cut = "identity-unsynced: cell-identity's claim of an earlier command has no verdict";
    assert_eq!(freed(next), Err(cut.to_owned()));
    stands("behind the next command");
}

#[test]
fn another_identity_that_arrives_inside_the_rollback_s_sync_refuses_the_run_and_retires_nothing() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    super::owner_tests::private(&dir);
    let (inputs, user) = (inputs(&dir), owner(&dir));
    let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
    for (name, bytes) in standing {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let named = dir.join("cell-identity");
    let synced = Cell::new(0);
    let arriving = |_: &Path| -> io::Result<()> {
        synced.set(synced.get() + 1);
        if synced.get() == 2 {
            std::fs::write(&named, "another\n").unwrap();
        }
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let claim = |state: &Path, line: &str| {
        super::measure::claimed_by(state, line, super::ledger::linked, arriving)
    };
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let refused = admit_by(&inputs.base(), user, fresh, claim)
        .map(|admitted| admitted.left)
        .unwrap_err();
    assert_eq!(
        synced.get(),
        2,
        "premise: it arrived inside the second sync"
    );
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: cell-identity was linked and unsynced, ")
            && refused.ends_with("; another entry stands at its name"),
        "{refused}"
    );
    for (name, bytes) in standing {
        let held = state::read(&dir, name).unwrap();
        assert_eq!(held.as_deref(), Some(bytes), "{name} survives");
    }
    let other = std::fs::read_to_string(&named).ok();
    assert_eq!(other.as_deref(), Some("another\n"), "the other identity");
    let left = ["bind.lock", "cell-identity", "cell-record", "cell-samples"];
    assert_eq!(entries(&dir), left, "the resolved claim's mark is removed");
}

#[test]
fn an_unproven_rollback_beside_an_unread_identity_refuses_the_run_keeps_its_mark_and_retires_nothing()
 {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    super::owner_tests::private(&dir);
    let (inputs, user) = (inputs(&dir), owner(&dir));
    if user == 0 {
        return eprintln!("not run: this user reads a directory of mode 000");
    }
    let standing = [("cell-record", "a record\n"), ("cell-samples", "samples\n")];
    for (name, bytes) in standing {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let mode = |bits: u32| {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    let synced = Cell::new(0);
    let unsynced = |_: &Path| -> io::Result<()> {
        synced.set(synced.get() + 1);
        if synced.get() == 2 {
            mode(0o000);
        }
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let closing = |state: &Path, line: &str| {
        super::measure::claimed_by(state, line, super::ledger::linked, unsynced)
    };
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let admitted = admit_by(&inputs.base(), user, fresh, closing).map(|admitted| admitted.left);
    mode(0o700);
    assert_eq!(
        synced.get(),
        2,
        "premise: the rollback's sync closed the directory"
    );
    let refused = admitted.unwrap_err();
    let unread = "its removal is unproven: ";
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: cell-identity was linked and unsynced, ")
            && refused.contains(unread)
            && refused.contains("; the entry at its name is unread: "),
        "{refused}"
    );
    for (name, bytes) in standing {
        let held = state::read(&dir, name).unwrap();
        assert_eq!(held.as_deref(), Some(bytes), "{name} survives");
    }
    let left = [
        "bind.lock",
        "cell-identity.tmp",
        "cell-record",
        "cell-samples",
    ];
    assert_eq!(entries(&dir), left, "the mark stays");
}

#[test]
fn a_rollback_whose_aside_entry_is_gone_reads_left_beside_an_empty_name_or_the_claim_s_own_file() {
    for returned in [false, true] {
        let scratch = Scratch::new();
        let (dir, inputs) = (scratch.path().to_owned(), inputs(scratch.path()));
        let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
        let named = dir.join("cell-identity");
        let aside = dir.join(format!("cell-identity.{}.aside", std::process::id()));
        let (from, to) = (aside.clone(), named.clone());
        let leaving = move || match returned {
            true => std::fs::rename(&from, &to).unwrap(),
            false => std::fs::remove_file(&from).unwrap(),
        };
        state::DISCARDING.set(Some(Box::new(leaving)));
        let unsynced =
            |_: &Path| -> io::Result<()> { Err(io::Error::from_raw_os_error(libc::EIO)) };
        let left = super::measure::claimed_by(&dir, &line, super::ledger::linked, unsynced);
        assert!(
            state::DISCARDING.take().is_none(),
            "{returned}: the seam ran"
        );
        let unproven = "cell-identity was linked and unsynced, and its removal is unproven: ";
        assert!(
            matches!(&left, Err(Unclaimed::Left(why))
                if why.starts_with(unproven) && why.ends_with("(os error 2)")),
            "{returned}: {left:?}"
        );
        let mark = dir.join("cell-identity.tmp");
        match returned {
            true => {
                assert_eq!(entries(&dir), ["cell-identity", "cell-identity.tmp"]);
                assert_eq!(identity_of(&named), identity_of(&mark), "one file");
                assert_eq!(admitted(&dir, &line, Binding::Bind), unresolved());
            }
            false => assert_eq!(entries(&dir), ["cell-identity.tmp"], "the mark stays"),
        }
    }
}

#[test]
fn an_identity_absent_at_the_rollback_s_take_is_refused_as_removed_behind_the_second_sync() {
    for at_the_rename in [false, true] {
        let scratch = Scratch::new();
        let (dir, inputs) = (scratch.path().to_owned(), inputs(scratch.path()));
        let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
        let named = dir.join("cell-identity");
        let gone = named.clone();
        let leave = move || std::fs::remove_file(&gone).unwrap();
        let syncs = Cell::new(0);
        let mut leave = Some(leave);
        let verdict = |at: &Path| {
            syncs.set(syncs.get() + 1);
            match syncs.get() {
                1 => {
                    match (at_the_rename, leave.take()) {
                        (true, Some(leave)) => state::TAKING.set(Some(Box::new(leave))),
                        (false, Some(leave)) => leave(),
                        (_, None) => {}
                    }
                    Err(io::Error::from_raw_os_error(libc::EIO))
                }
                _ => state::sync_directory(at),
            }
        };
        let refused = super::measure::claimed_by(&dir, &line, super::ledger::linked, verdict);
        assert!(
            state::TAKING.take().is_none(),
            "{at_the_rename}: the seam ran"
        );
        let removed = "cell-identity was linked, unsynced and removed again: ";
        assert!(
            matches!(&refused, Err(Unclaimed::Refused(why))
                if why.starts_with(removed) && why.ends_with("(os error 5)")),
            "{at_the_rename}: {refused:?}"
        );
        assert_eq!(syncs.get(), 2, "{at_the_rename}: the verdict's two syncs");
        let none: [&str; 0] = [];
        assert_eq!(entries(&dir), none, "{at_the_rename}: the mark is unlinked");
    }
}

#[test]
fn a_measure_s_probe_reads_the_stop_mark_in_the_directory_its_lock_holds() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let boot = super::binding::BOOT;
    for held_marked in [true, false] {
        let scratch = Scratch::new();
        let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
        super::owner_tests::private(&path);
        let inputs = inputs(&path);
        let user = owner(&path);
        let host = made_host(&scratch.path().join("host"), "i-0123456789abcdef0", boot);
        let unmarked = std::cell::RefCell::new(None);
        let probe = |lock: &OwnerLock| {
            unmarked.replace(probed(&inputs.base(), &host, lock).err());
            std::fs::rename(&path, &aside).unwrap();
            super::owner_tests::private(&path);
            let stopped = if held_marked { &aside } else { &path };
            mark(stopped, boot).unwrap();
            probed(&inputs.base(), &host, lock)
        };
        let claim = |_: &Path, _: &str| -> Result<bool, Unclaimed> {
            panic!("the claim runs behind a refused probe")
        };
        let refused = admit_by(&inputs.base(), user, probe, claim).map(drop);
        let refused = refused.unwrap_err();
        let unmarked = unmarked
            .take()
            .expect("the probe of the unmarked directory refuses");
        let clean = format!("KESTRIKE_CELL_DEVICE: {unmarked}");
        let stop = marked(if held_marked { &aside } else { &path }, boot).unwrap_err();
        match held_marked {
            true => assert_eq!(refused, format!("KESTRIKE_CELL_DEVICE: {stop}")),
            false => assert_eq!(refused, clean, "a mark in the directory at the path"),
        }
        assert_ne!(clean, format!("KESTRIKE_CELL_DEVICE: {stop}"));
        for dir in [&path, &aside] {
            let claims =
                |name: &std::ffi::OsString| name.to_string_lossy().starts_with("cell-identity");
            let claimed: Vec<_> = entries(dir).into_iter().filter(claims).collect();
            assert!(claimed.is_empty(), "{held_marked}: {claimed:?}");
        }
    }
}

#[test]
fn a_cut_measure_seals_unlocked_where_its_state_path_names_another_directory_than_the_admitted_one()
{
    use super::measure::{resealed, sealing_inputs};
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let inputs = inputs(&path);
    let user = owner(&path);
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    killed(&path, &line);
    let theirs = [
        ("cell-identity", other.as_str()),
        ("cell-record", "another run's record\n"),
        ("cell-samples", "another run's samples\n"),
    ];
    let moving = |_: &OwnerLock| {
        std::fs::rename(&path, &aside).unwrap();
        super::owner_tests::private(&path);
        for (name, bytes) in theirs {
            std::fs::write(path.join(name), bytes).unwrap();
        }
        Ok(device(&inputs, Binding::Bind))
    };
    let Admitted { device, lock, left } = admit_by(&inputs.base(), user, moving, claimed).unwrap();
    assert_eq!(Err(Unclaimed::Left(left.clone().unwrap())), unresolved());
    let saved = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs.clone()
    };
    let (cut, standing) = begun(&super::binding::held_state(&lock), &device, left).unwrap_err();
    assert!(cut.starts_with("identity-unsynced: "), "{cut}");
    let claim = Claim::of(&lock).unwrap();
    assert_eq!(claim.dir(), identity_of(&aside), "the renamed directory");
    drop(lock);
    let kept: Vec<_> = (theirs.iter())
        .map(|(name, _)| identity_of(&path.join(name)))
        .collect();

    let sealing = resealed(&saved.state, &claim, &mut None);
    assert!(
        sealing.is_none(),
        "the saved path names another directory than the admitted one"
    );
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let unreleased = handed_back(standing, |_| panic!("a release ran"));
    let end = ended(
        (&saved, "ebs"),
        Err(cut.clone()),
        unreleased,
        unjudged,
        provenance(),
    );
    let sealed_in = sealing_inputs(&saved, sealing.as_ref());
    let mut out = Vec::new();
    assert_eq!(finished(&sealed_in, end, sealing.is_some(), &mut out), 1);
    let printed = String::from_utf8(out).unwrap();
    assert!(
        printed.contains("\nRECORD ") && printed.contains("\"unsynced\":"),
        "{printed}"
    );
    for ((name, bytes), entry) in theirs.iter().zip(&kept) {
        let held = state::read(&path, name).unwrap();
        assert_eq!(held.as_deref(), Some(*bytes), "{name} keeps its bytes");
        assert_eq!(identity_of(&path.join(name)), *entry, "{name}: its inode");
    }
    assert_eq!(entries(&path).len(), theirs.len(), "and no lock file");

    let sealing = resealed(&aside, &claim, &mut None);
    assert!(
        sealing.is_some(),
        "the admitted directory under its new path"
    );
}

#[test]
fn a_measure_publishes_its_samples_behind_a_lock_taken_again_in_the_directory_it_admitted() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let claimed_under = |lock: OwnerLock| Claim::of(&lock).unwrap();
    let claim = claimed_under(OwnerLock::acquire(&path).unwrap());
    assert_eq!(claim.dir(), identity_of(&path), "the locked directory");
    let stored = |dir: &Path| state::read(dir, "cell-samples").unwrap();

    let (sealing, digest) = published_admitted(&path, &claim, &mut None, None);
    assert!(sealing.is_some(), "a cut run keeps the lock for its record");
    assert_eq!((digest, stored(&path)), (None, None), "a cut run");
    drop(sealing);

    let (sealing, digest) = published_admitted(&path, &claim, &mut None, Some(SAMPLES));
    assert!(sealing.is_some(), "the lock taken again is kept");
    assert_eq!(digest, Some(sha256_of(SAMPLES.as_bytes())));
    assert_eq!(stored(&path).as_deref(), Some(SAMPLES));
    drop(sealing);
    let first = identity_of(&path.join("cell-samples"));
    let claim = claimed_under(OwnerLock::acquire(&path).unwrap());

    std::fs::rename(&path, &aside).unwrap();
    super::owner_tests::private(&path);
    let theirs = path.join("cell-samples");
    std::fs::write(&theirs, "another run's samples\n").unwrap();
    let kept = identity_of(&theirs);
    let unchanged = |what: &str| {
        let held = stored(&path);
        assert_eq!(held.as_deref(), Some("another run's samples\n"), "{what}");
        assert_eq!(identity_of(&theirs), kept, "{what}: its inode");
        assert_eq!(stored(&aside).as_deref(), Some(SAMPLES), "{what}");
        let admitted_samples = identity_of(&aside.join("cell-samples"));
        assert_eq!(admitted_samples, first, "{what}: its inode");
    };
    let later = Some("later samples\n");
    let (sealing, digest) = published_admitted(&path, &claim, &mut None, later);
    assert!(
        sealing.is_none() && digest.is_none(),
        "the path names another directory than the admitted one: {digest:?}"
    );
    unchanged("another directory at the path");
    assert_eq!(entries(&path), ["cell-samples"], "and no lock file");

    let mut custody = Some(OwnerLock::acquire(&aside).unwrap());
    let (sealing, digest) = published_admitted(&path, &claim, &mut custody, later);
    assert!(
        sealing.is_some() && custody.is_none(),
        "the custody lock on the admitted directory seals"
    );
    assert_eq!(digest, Some(sha256_of(b"later samples\n")));
    assert_eq!(stored(&aside).as_deref(), later, "in the held directory");
    assert_eq!(stored(&path).as_deref(), Some("another run's samples\n"));
    assert_eq!(identity_of(&theirs), kept, "under the custody lock");

    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let read = concat!(
        "        device_of(\n",
        "            &inputs.base(),\n",
        "            inputs.admitted_serial.as_deref(),\n",
        "            &*binder,\n",
        "            lock,\n",
        "        )\n",
        "    }) {\n",
        "        Ok(admitted) => admitted,\n",
        "        Err(reason) => return usage(&reason),\n",
        "    };\n",
        "    let began = begun(&binding::held_state(&lock), &device, left);\n",
        "    let claim = match Claim::of(&lock) {\n",
        "        Ok(claim) => claim,\n",
        "        Err(error) => {\n",
        "            let unread = format!(\"its directory is unread: {:?}\", error.kind());\n",
        "            return usage(&format!(\"KESTRIKE_CELL_STATE: the owner lock: {unread}\"));\n",
        "        }\n",
        "    };\n",
    );
    assert!(command.contains(read), "{command}");
    let sealed = concat!(
        "    let text = ran.as_mut().ok().map(|ran| ran.samples.taken_text());\n",
        "    let (sealing, copy) = published_pinned(&inputs.state, &claim, &mut custody, text);\n",
        "    let digest = copy.as_ref().ok().map(|copy| copy.sha256().to_owned());\n",
        "    provenance.samples_sha256 = digest;\n",
    );
    assert!(command.contains(sealed), "{command}");
    let judged = concat!(
        "            let samples = copy.as_ref().map_err(Clone::clone)?.path();\n",
        "            binding::state_held(sealing.as_ref(), &inputs.state)?;\n",
        "            let lines = judged(judging, &workload.kind, &samples, (&mut now, limit_us))?;\n",
    );
    assert!(command.contains(judged), "{command}");
    for (call, count) in [
        ("admitted: claim.dir(),", 1),
        ("begun(", 1),
        ("Claim::of(", 1),
        ("&claim", 1),
        ("state_of(", 0),
        ("published_pinned(", 1),
        ("published_admitted(", 0),
        ("published(", 0),
        ("resealed(", 0),
        ("acquire(", 0),
        ("SAMPLES", 0),
        ("let samples", 1),
    ] {
        assert_eq!(command.matches(call).count(), count, "{call}");
    }
}

/// If another directory replaces the admitted directory at the state path, a custody lock taken at that path holds
/// the replacement. Publication requires the locked directory's device and inode to equal the admitted ones, so the
/// replacement keeps its samples.
#[test]
fn a_custody_lock_on_another_directory_than_the_admitted_one_publishes_no_samples_and_stays_held() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    std::fs::rename(&path, &aside).unwrap();
    super::owner_tests::private(&path);
    let theirs = path.join("cell-samples");
    std::fs::write(&theirs, "another run's samples\n").unwrap();
    let kept = identity_of(&theirs);
    let mut custody = Some(OwnerLock::acquire(&path).unwrap());
    let held_by =
        |custody: &Option<OwnerLock>| custody.as_ref().and_then(|lock| state_of(lock).ok());
    assert_eq!(held_by(&custody), Some(identity_of(&path)), "premise");
    assert_eq!(
        claim.dir(),
        identity_of(&aside),
        "premise: the admitted one"
    );
    assert_ne!(held_by(&custody), Some(claim.dir()), "premise: another");

    let later = Some("later samples\n");
    let unpublished = |what: &str| {
        let held = state::read(&path, "cell-samples").unwrap();
        assert_eq!(held.as_deref(), Some("another run's samples\n"), "{what}");
        assert_eq!(identity_of(&theirs), kept, "{what}: by its inode");
        assert!(!aside.join("cell-samples").exists(), "{what}: the admitted");
        assert!(OwnerLock::acquire(&path).is_err(), "{what}: custody holds");
    };
    let (sealing, digest) = published_admitted(&path, &claim, &mut custody, later);
    assert!(
        sealing.is_none() && digest.is_none(),
        "a custody lock on another directory than the admitted one: {digest:?}"
    );
    assert_eq!(held_by(&custody), Some(identity_of(&path)), "it stays held");
    unpublished("another directory");
}

#[test]
fn a_lookup_that_fails_behind_a_successful_link_leaves_the_identity_and_ends_start_with_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (inputs, moved) = (inputs(&dir), scratch.path().join("moved"));
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let unread = |file: &File, named: &Path| {
        super::ledger::linked(file, named)?;
        std::fs::rename(&dir, &moved)?;
        std::fs::write(&dir, "")
    };
    let restored = || {
        std::fs::remove_file(&dir).unwrap();
        std::fs::rename(&moved, &dir).unwrap();
    };
    let left = super::measure::claimed_by(&dir, &line, unread, state::sync_directory);
    restored();
    let unread_entry = "cell-identity was linked, and the entry at its name is unread: ";
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unread_entry)),
        "{left:?}"
    );
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "the entry stays linked"
    );
    std::fs::remove_file(dir.join("cell-identity")).unwrap();

    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let claim = |held: &Path, line: &str| {
        let (held, fixture) = (
            std::fs::metadata(held).unwrap(),
            std::fs::metadata(&dir).unwrap(),
        );
        assert_eq!((held.dev(), held.ino()), (fixture.dev(), fixture.ino()));
        super::measure::claimed_by(&dir, line, unread, state::sync_directory)
    };
    let base = inputs.base();
    let started = super::commands::admitted_start_by(&base, owner(&dir), fresh, claim);
    restored();
    let (exit, why) = started.map(drop).unwrap_err();
    assert_eq!(exit, 1, "{why}");
    assert!(
        why.starts_with("identity-unsynced: ") && why.contains(unread_entry),
        "{why}"
    );
    let cut = concat!(
        "Exit 1: the identity record stood linked and unsynced, or linked with the entry at its name unread, ",
        "or the claim's mark cell-identity.tmp, which stands beside the identity from the claim's link until ",
        "the claim's verdict removes it, held this command's line under a second link (an earlier claim that ",
        "ended unresolved or stopped before the mark's removal), stood as no regular file or unread, or had an ",
        "unproven removal behind a claimed verdict or by the admission (the cut identity-unsynced in each; a ",
        "refusal of the identity record comes first and exits 2)",
    );
    let usage = USAGE.replace('\n', " ");
    assert!(usage.contains(cut), "{cut}");
    let repeated = concat!(
        "While cell-identity.tmp holds a command's line under a second link, at cell-identity or at the ",
        "cell-identity.<pid>.aside of an identity's removal that stopped, each later measure or start of that ",
        "run, cycle, size and device that reaches the mark is cut as identity-unsynced, until the cell's pass ",
        "that empties the state directory, or the operator on the rig at rest, removes the entry of the mark's ",
        "device and inode number at one of those two names and then the mark. A sync of the state directory goes ",
        "between the two removals: without it a loss of power can bring the entry back with no mark beside it. ",
        "A cell-identity of another device or inode number stays. Where a ",
        "mappings record of this boot stands in the state directory, the operator removes the mark alone and ",
        "leaves cell-identity: a command that finds a bound volume and no identity record refuses the state ",
        "directory with exit 2. The next command that goes on to claim or admit removes a mark with one link.",
    );
    assert!(usage.contains(repeated), "{repeated}");
    let unread = concat!(
        "Exit 2 also where, behind the admission, the command cannot open the admitted directory or an entry at ",
        "cell-identity, cell-identity.tmp, cell-record or cell-samples in it. By then it has bound nothing, its ",
        "cell-identity stands, and an earlier run's cell-record and cell-samples are removed where that removal ",
        "did not fail. A verdict identity-unsynced of that admission is dropped: the refusal names the unread ",
        "directory alone.",
    );
    assert!(usage.contains(unread), "{unread}");
}

/// `admitted_start` returns code 1 with `identity-unsynced` where a claim killed before its verdict holds the
/// device's line, and code 2 where it holds another serial's line. Both names keep linking one file.
#[test]
fn a_start_exits_1_over_its_own_unresolved_claim_and_2_over_another_run_s() {
    let _quiet = super::binding::spawn_quiet();
    let own = "identity-unsynced: cell-identity's claim of an earlier command has no verdict";
    let another = "the state directory is of another run, cycle, size or device";
    for (serial, exit, refusal) in [("vol0abc", 1, own), ("vol0abd", 2, another)] {
        let scratch = Scratch::new();
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let inputs = inputs(&dir);
        killed(&dir, &identity(&inputs.base(), serial, "nvme1n1"));
        let (named, mark) = (dir.join("cell-identity"), dir.join("cell-identity.tmp"));
        let claim = identity_of(&named);
        let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
        let base = inputs.base();
        let started = super::commands::admitted_start(&base, owner(&dir), fresh);
        let refused = started.map(drop).unwrap_err();
        assert_eq!(refused, (exit, refusal.to_owned()), "{serial}");
        let stood = (identity_of(&named), identity_of(&mark));
        assert_eq!(stood, (claim, claim), "{serial}: both names stay");
    }
}

#[test]
fn a_lookup_that_fails_behind_a_successful_sync_leaves_the_identity_and_ends_start_with_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (inputs, moved) = (inputs(&dir), scratch.path().join("moved"));
    let line = identity(&inputs.base(), "vol0abc", "nvme1n1");
    let synced = std::cell::Cell::new(0);
    let unread = |at: &Path| {
        state::sync_directory(at)?;
        synced.set(synced.get() + 1);
        std::fs::rename(&dir, &moved)?;
        std::fs::write(&dir, "")
    };
    let restored = || {
        std::fs::remove_file(&dir).unwrap();
        std::fs::rename(&moved, &dir).unwrap();
    };
    let left = super::measure::claimed_by(&dir, &line, super::ledger::linked, unread);
    restored();
    let unread_entry = "cell-identity was linked, and the entry at its name is unread: ";
    assert!(
        matches!(&left, Err(Unclaimed::Left(why)) if why.starts_with(unread_entry)),
        "{left:?}"
    );
    assert_eq!(synced.get(), 1, "one sync, which succeeded");
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "the entry stays linked"
    );
    std::fs::remove_file(dir.join("cell-identity")).unwrap();

    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let claim = |held: &Path, line: &str| {
        let (held, fixture) = (
            std::fs::metadata(held).unwrap(),
            std::fs::metadata(&dir).unwrap(),
        );
        assert_eq!((held.dev(), held.ino()), (fixture.dev(), fixture.ino()));
        super::measure::claimed_by(&dir, line, super::ledger::linked, unread)
    };
    let base = inputs.base();
    let started = super::commands::admitted_start_by(&base, owner(&dir), fresh, claim);
    restored();
    let (exit, why) = started.map(drop).unwrap_err();
    assert_eq!(exit, 1, "{why}");
    assert!(
        why.starts_with("identity-unsynced: ") && why.contains(unread_entry),
        "{why}"
    );
    let held = state::read(&dir, "cell-identity").unwrap();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "start removes nothing"
    );
}

#[test]
fn the_directories_behind_a_linked_state_path_are_synced_and_a_failed_sync_is_returned() {
    let scratch = Scratch::new();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let target = root.join("var/lib/cell-data");
    std::fs::create_dir_all(target.join("run")).unwrap();
    std::fs::create_dir_all(root.join("srv")).unwrap();
    std::fs::create_dir_all(root.join("mid")).unwrap();
    symlink(&target, root.join("mid/hop")).unwrap();
    symlink("../mid/hop", root.join("srv/cells")).unwrap();
    let state = root.join("srv/cells/run");
    let mut synced: Vec<PathBuf> = Vec::new();
    let mut record = |holder: &Path| {
        synced.push(holder.to_owned());
        Ok(())
    };
    assert!(persisted_by(&state, &mut record).is_ok());
    for holder in ["srv", "mid", "var", "var/lib", "var/lib/cell-data", ""] {
        let holder = root.join(holder);
        let holder = std::fs::canonicalize(holder).unwrap();
        assert!(synced.contains(&holder), "{}", holder.display());
    }
    let unique: std::collections::HashSet<&PathBuf> = synced.iter().collect();
    assert_eq!(unique.len(), synced.len());
    let parent = root.join("var/lib");
    let mut failing = |holder: &Path| match holder == parent {
        true => Err(io::Error::from_raw_os_error(libc::EIO)),
        false => Ok(()),
    };
    let failed = persisted_by(&state, &mut failing).unwrap_err();
    assert_eq!(failed.raw_os_error(), Some(libc::EIO));
    symlink("again", root.join("again")).unwrap();
    let looped = persisted_by(&root.join("again/state"), &mut |_| Ok(()));
    assert!(looped.is_err());
}

#[test]
fn a_whole_runs_samples_are_freed_behind_their_digest_and_the_end_reads_the_same() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let lines = vec![
        r#"MEASURE {"target": "made.steady-p99", "value": 2, "low": 1, "high": 3}"#.to_owned(),
    ];
    let ran = whole(&scratch);
    assert!(ran.samples.whole() && !ran.samples.text().is_empty());
    let judge = || Ok::<_, Unjudged>(lines.clone());
    let held = ended((&inputs, "made"), Ok(&ran), released(), judge, provenance());
    assert_eq!((held.exit, held.measures.len()), (0, 1));
    let freed = shed(ran);
    assert!(freed.samples.whole() && freed.samples.text().is_empty());
    assert_eq!(freed.samples.staged_bytes(), 0);
    let judge = || Ok::<_, Unjudged>(lines.clone());
    let after = ended(
        (&inputs, "made"),
        Ok(&freed),
        released(),
        judge,
        provenance(),
    );
    assert_eq!(after, held);

    let mut bounded = super::phases_tests::plan();
    bounded.samples_limit = 2000;
    let cut = super::phases_tests::ran(&bounded, &scratch).0;
    let text = cut.samples.text().to_owned();
    assert!(!cut.samples.whole() && !text.is_empty());
    let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let held = ended(
        (&inputs, "made"),
        Ok(&cut),
        released(),
        unstarted,
        provenance(),
    );
    let kept = shed(cut);
    assert!(!kept.samples.whole());
    assert_eq!(kept.samples.text(), text);
    let after = ended(
        (&inputs, "made"),
        Ok(&kept),
        released(),
        unstarted,
        provenance(),
    );
    assert_eq!((after.exit, &after), (1, &held));
}

#[test]
fn a_kernel_attribute_on_another_mount_than_its_sysfs_root_is_left_unread() {
    let online = Path::new("/sys/devices/system/cpu/online");
    let text = std::fs::read_to_string(online).unwrap();
    let real = Path::new("/sys");
    assert_eq!(shown_attribute(real, online).as_deref(), Some(text.trim()));
    let covered = [
        "/sys/fs/cgroup/cgroup.controllers",
        "/sys/kernel/security/lsm",
    ];
    let covered: Vec<&Path> = (covered.iter().map(Path::new))
        .filter(|entry| attribute_within(entry, 4096).is_some())
        .collect();
    assert!(!covered.is_empty());
    for entry in covered {
        assert_eq!(shown_attribute(real, entry), None, "{}", entry.display());
        let mounted = entry.parent().unwrap();
        assert_eq!(shown_attribute(mounted, entry), None, "{}", entry.display());
    }
    assert!(attribute_within(Path::new("/proc/version"), 4096).is_some());
    let other = shown_attribute(Path::new("/proc"), Path::new("/proc/version"));
    assert_eq!(other, None);

    let scratch = Scratch::new();
    let sys = scratch.path().join("sys");
    let device = sys.join("devices/pci0000:00/nvme/nvme1");
    std::fs::create_dir_all(device.join("nvme1n1")).unwrap();
    std::fs::create_dir_all(sys.join("block")).unwrap();
    std::fs::write(device.join("serial"), "vol0abc \n").unwrap();
    symlink("..", device.join("nvme1n1/device")).unwrap();
    symlink(
        "../devices/pci0000:00/nvme/nvme1/nvme1n1",
        sys.join("block/nvme1n1"),
    )
    .unwrap();
    let serial = sys.join("block/nvme1n1/device/serial");
    assert_eq!(shown_attribute(&sys, &serial).as_deref(), Some("vol0abc"));
    symlink("/sys/devices/system/cpu", sys.join("block/away")).unwrap();
    let crossed = sys.join("block/away/online");
    assert_eq!(
        attribute_within(&crossed, 4096).as_deref(),
        Some(text.trim())
    );
    assert_eq!(shown_attribute(&sys, &crossed), None);
    std::fs::remove_file(device.join("serial")).unwrap();
    symlink(online, device.join("serial")).unwrap();
    assert_eq!(shown_attribute(&sys, &serial), None);
    assert_eq!(shown_attribute(&sys.join("absent"), &serial), None);
}

/// The case holds the source, by its spellings: the body of `mount`, the body of `on` and the body of the closure `piped` of `stepping` each hold one record, start it with `zeroed()`, spell no `uninit()` and take it with one `assume_init()`. Over a zeroed start a call that returns 0 and wrote no record reads as no mount id, as another file system type and as no pipe end; no case asserts by a run what the three answer for such a call. A start that left the record unwritten would hand such a call's bytes on as the kernel's answer.
#[test]
fn a_sysfs_read_and_the_step_s_pipe_check_start_each_record_zeroed() {
    let source = include_str!("measure.rs");
    for (open, close) in [
        (
            "\nfn mount(file: &File) -> Option<(u64, bool)> {\n",
            "\n}\n",
        ),
        (
            "\nfn on(file: &File, own: libc::c_long) -> bool {\n",
            "\n}\n",
        ),
        (
            "\n    let piped = |fd: i32, mode: libc::c_int| {\n",
            "\n    };\n",
        ),
    ] {
        assert_eq!(source.matches(open).count(), 1, "{open}");
        let body = &source[source.find(open).unwrap() + open.len()..];
        let body = &body[..body.find(close).unwrap()];
        assert_eq!(body.matches("MaybeUninit::<").count(), 1, "{open}");
        assert_eq!(body.matches(">::zeroed();\n").count(), 1, "{open}");
        assert!(!body.contains("uninit()"), "{open}");
        assert_eq!(body.matches(".assume_init()").count(), 1, "{open}");
    }
}

const SYSFS_READ_CHILD: std::time::Duration = std::time::Duration::from_secs(60);
const SYSFS_READ_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The read keeps its root open until it has compared the root's mount with the attribute's. The path handed for the attribute leads through `/proc/self/fd/N`, where N is the lowest free descriptor number ahead of the read, the number that the read's first open, the root's, takes. That path resolves only while the root's descriptor is open, so the attribute's text comes back only from a read that still holds its root when it opens the attribute. A read that closed the root once it had the root's mount id would find no entry at the path. The case runs alone in a child, where no other case takes or frees a descriptor.
#[test]
fn a_sysfs_read_holds_its_root_open_across_the_comparison_of_the_mounts() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::",
        "a_sysfs_read_holds_its_root_open_across_the_comparison_of_the_mounts",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(id, SYSFS_READ_CHILD, || {
        use std::os::fd::AsRawFd;
        let scratch = Scratch::new();
        let root = scratch.path().join("sys");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("serial"), "vol0abc \n").unwrap();
        let next = File::open("/dev/null").unwrap().as_raw_fd();
        let through = PathBuf::from(format!("/proc/self/fd/{next}/serial"));
        let free = std::fs::symlink_metadata(&through).map(drop);
        let free = free.map_err(|error| error.kind());
        assert_eq!(
            free,
            Err(io::ErrorKind::NotFound),
            "premise: descriptor {next} is free ahead of the read"
        );
        let read = shown_attribute(&root, &through);
        assert_eq!(read.as_deref(), Some("vol0abc"), "through {next}");
    });
}

/// The read opens no FIFO at the attribute's path. A writer waits in a blocking open of the FIFO, which the case knows ahead of the read: the writer's thread has told that its next call is the open, and its task then reads as asleep. The read answers `None`, and the writer's open has not returned a bound later. A read that opened the entry for reading and asked its type behind that open would release the writer. The case then opens the FIFO itself, which lets the writer end. The other side: a regular attribute beside the FIFO is read with its text.
#[test]
fn a_sysfs_read_opens_no_fifo_at_the_attribute_s_path_and_releases_no_writer_that_waits_on_it() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::",
        "a_sysfs_read_opens_no_fifo_at_the_attribute_s_path_and_releases_no_writer_that_waits_on_it",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(id, SYSFS_READ_CHILD, || {
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let scratch = Scratch::new();
        let root = scratch.path().join("sys");
        std::fs::create_dir(&root).unwrap();
        let (fifo, regular) = (root.join("fifo"), root.join("serial"));
        super::inputs_tests::fifo(&fifo);
        std::fs::write(&regular, "vol0abc \n").unwrap();
        let (opening, returned) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (told, heard) = std::sync::mpsc::channel();
        let writer = {
            let (fifo, opening, returned) = (fifo.clone(), opening.clone(), returned.clone());
            std::thread::spawn(move || {
                told.send(std::fs::read_link("/proc/thread-self")).unwrap();
                opening.store(true, Ordering::SeqCst);
                let end = std::fs::OpenOptions::new().write(true).open(&fifo);
                returned.store(true, Ordering::SeqCst);
                end.map(drop).map_err(|error| error.kind())
            })
        };
        let task = heard.recv_timeout(SYSFS_READ_WAIT).expect("the writer");
        let stat = Path::new("/proc")
            .join(task.expect("the writer's task"))
            .join("stat");
        let asleep = || {
            let stat = std::fs::read_to_string(&stat).expect("the writer's task file");
            let state = stat
                .rsplit_once(") ")
                .map(|(_, fields)| fields.starts_with("S "));
            opening.load(Ordering::SeqCst) && state == Some(true)
        };
        let until = std::time::Instant::now() + SYSFS_READ_WAIT;
        while !asleep() {
            let waited = std::time::Instant::now() < until;
            assert!(waited, "premise: the writer waits in its open");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let early = returned.load(Ordering::SeqCst);
        assert!(!early, "premise: the writer's open has not returned");
        let read = shown_attribute(&root, &fifo);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let released = returned.load(Ordering::SeqCst);
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        let ended = writer.join().unwrap();
        drop(reader);
        assert_eq!((read, released), (None, false), "the read, the writer");
        assert_eq!(ended, Ok(()), "the writer's open behind the case's own");
        let beside = shown_attribute(&root, &regular);
        assert_eq!(beside.as_deref(), Some("vol0abc"));
    });
}

/// The read opens no FIFO at its root's path. A FIFO with no writer stands there, and the read answers `None` inside the bound, from a thread of its own. A read that opened its root for reading would wait in that open for a writer. Behind the bound the case opens the FIFO for writing with no wait, which succeeds only where a reader waits in an open, and so lets such a read end. The other side: with a directory at the root's path the same attribute is read with its text.
#[test]
fn a_sysfs_read_opens_no_fifo_at_its_root_s_path_and_waits_in_no_open_for_a_writer() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::measure_steps_tests::",
        "a_sysfs_read_opens_no_fifo_at_its_root_s_path_and_waits_in_no_open_for_a_writer",
    );
    assert_eq!(super::tools::children_awaited(), Ok(()));
    crate::exact_child::run(id, SYSFS_READ_CHILD, || {
        use std::os::unix::fs::OpenOptionsExt;
        let scratch = Scratch::new();
        let (root, real) = (scratch.path().join("sys"), scratch.path().join("real"));
        super::inputs_tests::fifo(&root);
        std::fs::create_dir(&real).unwrap();
        let regular = real.join("serial");
        std::fs::write(&regular, "vol0abc \n").unwrap();
        let (told, heard) = std::sync::mpsc::channel();
        let reading = {
            let (root, regular) = (root.clone(), regular.clone());
            std::thread::spawn(move || told.send(shown_attribute(&root, &regular)))
        };
        let read = heard.recv_timeout(SYSFS_READ_WAIT);
        let writing = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&root);
        let waited = writing.map(drop).map_err(|error| error.raw_os_error());
        assert_eq!(read, Ok(None), "the read at a FIFO's path");
        assert_eq!(
            waited,
            Err(Some(libc::ENXIO)),
            "no reader waits on the FIFO"
        );
        assert_eq!(reading.join().unwrap(), Ok(()));
        let beside = shown_attribute(&real, &regular);
        assert_eq!(beside.as_deref(), Some("vol0abc"));
    });
}

#[test]
fn a_hugepage_count_is_read_from_sysfs_alone_whatever_its_root_is() {
    use super::measure::{FREE_PAGES, free_pages_of};
    let scratch = Scratch::new();
    let sys = scratch.path().join("sys");
    let count = sys.join("kernel/mm/hugepages/hugepages-2048kB/free_hugepages");
    std::fs::create_dir_all(count.parent().unwrap()).unwrap();
    std::fs::write(&count, "7\n").unwrap();
    assert_eq!(shown_attribute(&sys, &count).as_deref(), Some("7"));
    assert_eq!(
        free_pages_of(&sys, &count),
        None,
        "a plain directory's file"
    );

    let real = Path::new(FREE_PAGES);
    let Some(text) = attribute_within(real, 4096) else {
        println!("not run: this host has no count of free 2 MiB pages");
        return;
    };
    let free = text.trim().parse::<u64>().ok();
    assert!(free.is_some(), "{text:?}");
    let read = |sys: &str| free_pages_of(Path::new(sys), real);
    assert_eq!(read("/sys").is_some(), free.is_some(), "the mount's root");
    assert!(
        read("/sys/kernel").is_some(),
        "a directory of the same sysfs mount"
    );
    assert_eq!(read("/proc"), None, "another mount");
}

#[test]
fn a_state_path_with_a_parent_step_is_refused_with_nothing_created() {
    let (scratch, aside) = (Scratch::new(), Scratch::new());
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, super::measure_tests::WORKLOAD).unwrap();
    let refusal = |state: &Path| {
        let mut whole = with_shell(super::measure_tests::variables(state), &aside);
        let path = workload.to_str().unwrap().to_owned();
        whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), path);
        whole.insert("KESTRIKE_CELL_TOP".to_owned(), "/".to_owned());
        on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into)).err())
    };
    let upward = |state: &Path| {
        format!(
            "KESTRIKE_CELL_STATE: {}: the state directory is a path with no .. component",
            state.display()
        )
    };
    for detour in ["absent/../elsewhere", "absent/elsewhere/..", "../state"] {
        let state = scratch.path().join(detour);
        assert_eq!(refusal(&state), Some(upward(&state)), "{detour}");
    }
    assert_eq!(refusal(&scratch.path().join("absent/./plain//state")), None);
    let entries = std::fs::read_dir(scratch.path()).unwrap().count();
    assert_eq!(entries, 1);
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::write(state.join("cell-tape"), super::measure_tests::WORKLOAD).unwrap();
    let mut whole = super::measure_tests::variables(&scratch.path().join("absent/../state"));
    let inside = state.join("cell-tape").to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), inside);
    let spelled =
        on_low_cpus(|| cell_checked(&|name| whole.get(name).cloned().map(Into::into))).err();
    assert_eq!(
        spelled,
        Some(upward(&scratch.path().join("absent/../state")))
    );
}

#[test]
fn a_stale_record_is_removed_by_the_named_controllers_driver_and_serial_alone() {
    use super::binding::{BOOT, Check};
    use super::binding_tests::{EBS, planted};
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let serial = recorded.serial().to_owned();
    let host = made_host(scratch.path(), mappings.pair().0, BOOT);
    assert_ne!(mappings.pair().1, BOOT);
    let renumbered = "0000:00:1e.0";
    assert_ne!(recorded.bdf(), renumbered);
    planted(&host, "nvme1", renumbered, &serial, EBS);
    let driver = host.sys().join("bus/pci/devices").join(renumbered);
    let driver = driver.join("driver");
    for name in ["nvme", "vfio-pci"] {
        std::fs::create_dir_all(host.sys().join("bus/pci/drivers").join(name)).unwrap();
    }
    let lock = OwnerLock::acquire(&state).unwrap();
    let step = |driver_name: Option<&str>, record: &Record| {
        let _ = std::fs::remove_file(&driver);
        if let Some(name) = driver_name {
            symlink(format!("../../../../bus/pci/drivers/{name}"), &driver).unwrap();
        }
        record.write(&scratch.held_at(&state));
        probed(&inputs.base(), &host, &lock).map(|device| (device.step, device.bound))
    };
    let stale = Some(recorded.clone());
    let removed = step(Some("nvme"), &mappings);
    assert_eq!(removed, Ok((Binding::RemoveThenBind, stale.clone())));
    let unbound = step(None, &mappings);
    assert_eq!(unbound, Ok((Binding::Refuse, stale.clone())));
    let taken = step(Some("vfio-pci"), &mappings);
    assert_eq!(taken, Ok((Binding::Refuse, stale)));
    let other = mappings.swapped("vol0123456789abcdef1", renumbered);
    let unrelated = step(Some("nvme"), &other).unwrap();
    assert_eq!(unrelated.0, Binding::Refuse);
}

#[test]
fn the_opened_node_is_held_to_the_admitted_serial_namespace_number_and_size() {
    use super::binding::Check;
    use super::measure::same_node;
    let scratch = Scratch::new();
    let sys = scratch.path().join("sys");
    let (expected, _) = Record::sample().standing(Check::Current).unwrap();
    let rdev = libc::makedev(259, 3);
    let entry = node_entry(&sys, rdev);
    std::fs::create_dir_all(entry.join("device/device")).unwrap();
    let serial = expected.serial().to_owned();
    let sectors = expected.capacity() / 512;
    let write = |name: &str, text: String| std::fs::write(entry.join(name), text).unwrap();
    let function = |bdf: &str| format!("DRIVER=nvme\nPCI_SLOT_NAME={bdf}\n");
    let whole = |write: &dyn Fn(&str, String)| {
        write("device/serial", format!("{serial:<20}\n"));
        write("nsid", format!("{}\n", expected.nsid()));
        write("size", format!("{sectors}\n"));
        write("device/device/uevent", function(expected.bdf()));
    };
    whole(&write);
    assert!(same_node(&sys, rdev, &serial, &expected));
    write("nsid", format!("{}\n", expected.nsid() + 1));
    assert!(!same_node(&sys, rdev, &serial, &expected));
    whole(&write);
    write("size", format!("{}\n", sectors + 8));
    assert!(!same_node(&sys, rdev, &serial, &expected));
    whole(&write);
    assert!(!same_node(&sys, rdev, "vol0123456789abcdef1", &expected));
    assert!(!same_node(&sys, libc::makedev(259, 4), &serial, &expected));
    std::fs::remove_file(entry.join("nsid")).unwrap();
    assert!(!same_node(&sys, rdev, &serial, &expected));
    whole(&write);
    assert!(same_node(&sys, rdev, &serial, &expected));
    write("device/device/uevent", function("0000:00:1d.0"));
    assert!(!same_node(&sys, rdev, &serial, &expected), "an address");
    let twice = function(expected.bdf()) + &function("0000:00:1d.0");
    write("device/device/uevent", twice);
    assert!(!same_node(&sys, rdev, &serial, &expected), "two addresses");
    write("device/device/uevent", "DRIVER=nvme\n".to_owned());
    assert!(!same_node(&sys, rdev, &serial, &expected), "no address");
    std::fs::remove_file(entry.join("device/device/uevent")).unwrap();
    assert!(!same_node(&sys, rdev, &serial, &expected), "no file");
}

#[test]
fn a_refused_bind_reports_the_mappings_file_that_stands_and_releases_none_of_them() {
    use super::binding::{BOOT, Binder, mappings_path};
    use super::measure::{Standing, handed_back, stood};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    let pair = mappings.pair();
    let (now, rebooted) = (scratch.path().join("now"), scratch.path().join("later"));
    let current = Binder::new(made_host(&now, pair.0, pair.1), state.clone());
    let later = Binder::new(made_host(&rebooted, pair.0, BOOT), state.clone());
    let read = |binder: &Binder| {
        let mut standing = stood(binder);
        let mut tries = 0;
        while standing == Standing::Unread && tries < 400 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            standing = stood(binder);
            tries += 1;
        }
        standing
    };
    assert_eq!(read(&current), Standing::None);
    mappings.write(&scratch.held_at(&state));
    assert_eq!(read(&current), Standing::Published);
    assert_eq!(read(&later), Standing::Stale);
    let other = OwnerLock::acquire(&state).unwrap();
    assert_eq!(stood(&current), Standing::Unread);
    drop(other);
    std::fs::remove_file(mappings_path(&state)).unwrap();
    std::fs::create_dir(mappings_path(&state)).unwrap();
    assert_eq!(stood(&current), Standing::Unread);

    let text = |standing| handed_back::<String>(standing, |_| panic!("a release ran")).unwrap_err();
    assert_eq!(text(Standing::None), "no bind stood");
    let stale = "a mappings file of another boot stands";
    assert_eq!(text(Standing::Stale), stale);
    let published = "a mappings file of this boot stands";
    assert_eq!(text(Standing::Published), published);
    assert!(text(Standing::Unread).contains("unread"));
    assert_eq!(
        handed_back(Standing::Unrestored, |_| released()),
        released()
    );
}

#[test]
fn the_owner_lock_of_an_unproven_stop_stays_held_and_every_other_lock_is_released() {
    use super::measure::parted;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (stopped, unstopped) = (scratch.path().join("a"), scratch.path().join("b"));
    std::fs::create_dir(&stopped).unwrap();
    std::fs::create_dir(&unstopped).unwrap();
    let taken = |dir: &Path| OwnerLock::acquire(dir).map_err(|_| "the owner lock".to_owned());
    parted(Some(freed(|| taken(&stopped)).unwrap()), false);
    assert!(freed(|| taken(&stopped)).is_ok());
    parted(Some(freed(|| taken(&unstopped)).unwrap()), true);
    assert!(OwnerLock::acquire(&unstopped).is_err());
    parted(None, true);
}

#[test]
fn a_limit_reached_ahead_of_the_bind_names_what_stands_for_each_step() {
    use super::measure::{Standing, timely};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, inputs) = (scratch.path(), inputs(scratch.path()));
    let taken = || OwnerLock::acquire(dir).map_err(|_| "the owner lock".to_owned());
    let steps = [
        (Binding::Bind, Standing::None),
        (Binding::Reuse, Standing::Unrestored),
        (Binding::RemoveThenBind, Standing::Stale),
        (Binding::Refuse, Standing::Stale),
    ];
    for (step, standing) in steps {
        let admitted = device(&inputs, step);
        for reading in [Some(20), Some(21), None] {
            let lock = freed(taken).unwrap();
            let late = timely(&mut || reading, 20, &admitted, lock).unwrap_err();
            let why = "the limit passed ahead of the bind".to_owned();
            assert_eq!(late, (why, standing.clone()), "{step:?} {reading:?}");
        }
        let lock = freed(taken).unwrap();
        let kept = timely(&mut || Some(19), 20, &admitted, lock);
        assert!(kept.is_ok() && OwnerLock::acquire(dir).is_err());
    }
}

#[test]
fn a_tape_the_sizing_refuses_starts_no_tenure_and_is_still_released_and_recorded() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let store = scratch.path().join("soak-store");
    std::fs::create_dir(&store).unwrap();
    std::fs::write(store.join("watermark"), "7").unwrap();
    let listing = || {
        let names = std::fs::read_dir(scratch.path()).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        (
            names,
            std::fs::read_to_string(store.join("watermark")).unwrap(),
        )
    };
    let before = listing();
    let prefix = "KESTRIKE_CELL_WORKLOAD: bytes: the metadata prefix fills the volume";
    let charge = "the tape: its load rows charge 16 units and the new keys of its open rows 180, and a tenure's payload offers 195";
    for (new, refused) in [(1450, prefix), (90, charge)] {
        let (workload, plan, tape) = super::inputs_tests::single_extent(new);
        let began = |_: &super::phases::Plan| -> Result<(super::phases::Ran, Stopped), Untenured> {
            panic!("a tenure began behind a refused tape")
        };
        let ran = staged(Ok(tape), &mut || Some(1), 20, |tape| {
            began(&workload.sized(&plan, tape).map_err(Untenured::refused)?)
        });
        let releases = Cell::new(0);
        let end = concluded(ran, || {
            releases.set(releases.get() + 1);
            released()
        });
        assert_eq!(releases.get(), 1);
        assert_eq!(
            (end.unstopped, end.teardown.clone(), end.released.clone()),
            (false, None, released())
        );
        assert_eq!(end.ran.as_ref().err().map(String::as_str), Some(refused));
        let unstarted = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
        let cut = end.ran.as_ref().map_err(Clone::clone);
        let record = ended(
            (&inputs, "made"),
            cut,
            end.released,
            unstarted,
            provenance(),
        );
        assert_eq!((record.exit, record.measures.len()), (1, 0));
        assert_eq!(record.record["cut"], refused);
        assert_eq!(listing(), before);
    }
}

/// On a cell, `command` uses the first plan only for sizing. The tenures and all five phases use the plan `sized` returns for the staged tape. `command` checks the tools file after each tool run and reads the limit after publishing the samples. `command` rebinds `inputs` once to use the admission lock's state directory, and `judged` receives `(&inputs, tools)` with that binding. `command` drops the sealed targets copy exactly once, after judging and printing the record.
#[test]
fn the_command_hands_the_sized_plan_to_the_tenures_and_checks_the_tools_behind_each_tool() {
    let source = include_str!("measure.rs");
    let command = &source[source.find("fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let sized = "let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;";
    let head = "{
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        compare,
        arrival,
        end,
        clock,
        journal,
        rated,
        cpus,
        mut step,
        hugepages,
        targets,
        bytes,
        limit_us,
    } = match cell_checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let late = Box::new(move || !inside(clock_us(), limit_us));
    let clocks = Clocks::under(clock, late).rated(rated);
    let host = Host::system();
";
    let opened = &command[command.find("-> i32 {").unwrap() + "-> i32 ".len()..];
    assert_eq!(opened.get(..head.len()), Some(head));
    let order = [
        "if let Err(reason) = settled(&inputs.state, 0) {",
        "match admitted_alone(&inputs.base(), 0, |lock| {",
        "device_of(\n            &inputs.base(),\n            inputs.admitted_serial.as_deref(),\n",
        "    let inputs = Inputs {\n        state: lock.0.state_dir().to_owned(),\n        ..inputs\n    };\n",
        "    let mut provenance = Provenance {",
        "        io: None,\n        shape,\n        cpus,\n        generator: serde_json::Value::Null,\n        hugepages,\n    };\n",
        "let tape = taped(",
        "let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));",
        "let ran = staged(tape, &mut now, limit_us, |tape| {",
        sized,
        "let budget = budget_of(&plan.shape, &workload.kind);",
        "super::shape::dry_checked(&plan.storing(), budget, Arena::Cell)",
        ".map_err(Untenured::refused)?;",
        "admitted: claim.dir(),",
        "shape: &plan.shape,",
        "limit_us: plan.limit_us,",
        "let ran = gated_pooled(\n                        bench.under(budget).bounded(),\n                        &inputs.state,\n                        &plan,\n",
        "let clock: Clock<'_> = (&mut clock_us, plan.limit_us);",
        "None => generator(&ran.samples, buffer, seed, clock),",
        "tenures(&of, &mut provenance.io, &mut custody, run, last)",
        "let mut ran = ran.map_err(|why| ended_behind(why, step.as_mut()));",
        "published_pinned(",
        "provenance.limit_reached = !inside(clock_us(), limit_us);",
        "let judging = (&inputs, tools);",
        "let samples = copy.as_ref().map_err(Clone::clone)?.path();",
        "judged(judging, &workload.kind, &samples, (&mut now, limit_us))?;",
        "tools.unchanged((&mut now, limit_us)).map(|()| lines)",
        "    let locked = sealing.is_some();\n    drop(copy);\n",
        "let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);",
        "    drop(tools);\n    drop(targets);\n    exit",
    ];
    let mut rest = &opened[head.len()..];
    for step in order {
        let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
        rest = &rest[at + step.len()..];
    }
    let unsized_plan = &command[..command.find(sized).unwrap()];
    assert!(!unsized_plan.contains("&plan") && !unsized_plan.contains("plan."));
    for (call, count) in [
        ("workload.sized(", 1),
        ("dry_checked(", 1),
        ("budget_of(", 1),
        ("budget", 4),
        ("tools.unchanged((&mut now, limit_us))", 2),
        ("taped(", 1),
        ("judged(", 1),
        ("gated_pooled(", 1),
        ("tenures(", 1),
        ("limit_reached =", 1),
        ("cell_checked(var)", 1),
        ("drop(targets)", 1),
        ("let targets", 0),
        ("let inputs", 1),
        ("let judging", 1),
        ("judging", 2),
        ("cpus", 2),
    ] {
        assert_eq!(command.matches(call).count(), count, "{call}");
    }
}

#[test]
fn a_stale_record_whose_removal_fails_to_sync_reads_as_no_bind_standing() {
    use super::binding::{BOOT, Binder, Check, RecordStep, Scripted, eio_on, mappings_path};
    use super::binding_tests::{EBS, planted};
    use super::measure::{Standing, bind};
    let _quiet = super::binding::spawn_quiet();
    let other = Scratch::new();
    let start = include_str!("binding.rs") == include_str!("binding_start.rs");
    for at_state in [true, false] {
        if start && !at_state {
            continue;
        }
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        let inputs = inputs(&state);
        let mappings = Record::sample();
        let (recorded, _) = mappings.standing(Check::Boot).unwrap();
        let host = made_host(scratch.path(), mappings.pair().0, BOOT);
        let renumbered = "0000:00:1e.0";
        planted(&host, "nvme1", renumbered, recorded.serial(), EBS);
        std::fs::create_dir_all(host.sys().join("bus/pci/drivers/nvme")).unwrap();
        let driver = host.sys().join("bus/pci/devices").join(renumbered);
        symlink("../../../../bus/pci/drivers/nvme", driver.join("driver")).unwrap();
        mappings.write(&scratch.held_at(&state));
        let lock = OwnerLock::acquire(&state).unwrap();
        let device = probed(&inputs.base(), &host, &lock).unwrap();
        assert_eq!(device.step, Binding::RemoveThenBind);
        let binder = Binder::new(host, state.clone());
        let manifest = mappings.manifest();
        let mut now = clock();
        let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
        let failing = match at_state {
            true => state.as_path(),
            false => other.path(),
        };
        let failed = (RecordStep::DirectorySync, eio_on(failing));
        let (bound, reached) = super::owner_tests::scripted(vec![failed], Box::new(|_| {}), || {
            bind(&device, &manifest, &binder, lock, limit, &inputs.base())
        });
        let taken = match at_state {
            true => failed.1,
            false => Scripted::Pass,
        };
        let synced = (RecordStep::DirectorySync, Some(taken));
        assert!(reached.contains(&synced), "{at_state}: {reached:?}");
        assert!(!mappings_path(&state).exists(), "{at_state}");
        let why = bound
            .err()
            .map(|(why, standing)| (why, standing == Standing::None));
        let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
        let unsynced = (format!("the mappings file: {eio:?}"), true);
        let driver = ("wc-manifest: Wc(Kernel)".to_owned(), true);
        match at_state {
            true => assert_eq!(why, Some(unsynced), "the state directory's sync fails"),
            false => assert_eq!(why, Some(driver), "the removal passes and the bind goes on"),
        }
    }
}

#[test]
fn a_bind_is_refused_where_the_state_path_was_re_pointed_behind_the_stale_record_s_removal() {
    use super::binding::{BOOT, Binder, Check, RecordStep, mappings_path};
    use super::binding_tests::{EBS, planted};
    use super::measure::bind;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let scratch = Scratch::new();
    let (state, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let host = made_host(scratch.path(), mappings.pair().0, BOOT);
    let renumbered = "0000:00:1e.0";
    planted(&host, "nvme1", renumbered, recorded.serial(), EBS);
    std::fs::create_dir_all(host.sys().join("bus/pci/drivers/nvme")).unwrap();
    let driver = host.sys().join("bus/pci/devices").join(renumbered);
    symlink("../../../../bus/pci/drivers/nvme", driver.join("driver")).unwrap();
    mappings.write(&scratch.held_at(&state));
    let lock = OwnerLock::acquire(&state).unwrap();
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::RemoveThenBind);
    let binder = Binder::new(host, state.clone());
    let manifest = mappings.manifest();
    let mut readings = 0;
    let mut now = || {
        readings += 1;
        Some(readings)
    };
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let (path, moved, mut pending) = (state.clone(), aside.clone(), true);
    let observe = Box::new(move |step| {
        if step == RecordStep::DirectorySync && std::mem::replace(&mut pending, false) {
            std::fs::rename(&path, &moved).unwrap();
            super::owner_tests::private(&path);
        }
    });
    let (bound, _) = super::owner_tests::scripted(vec![], observe, || {
        bind(&device, &manifest, &binder, lock, limit, &inputs.base())
    });
    let (why, _) = bound.unwrap_err();
    assert_eq!(
        why,
        "the state directory's path names another directory than the locked one"
    );
    assert_eq!(readings, 0, "no clock reading for a bind, and no bind");
    assert!(
        !mappings_path(&aside).exists(),
        "the stale record is removed"
    );
    assert!(
        !mappings_path(&state).exists(),
        "the stand-in holds no record"
    );
}

/// `bind` reads the clock for the bind once, behind the removal of a stale record and the release of the owner lock. A reading at the limit, past it or absent refuses the bind with no bind standing for either step: the reading finds the mappings name empty and the owner lock free.
#[test]
fn a_bind_refused_at_its_own_clock_reading_finds_no_record_and_the_owner_lock_free() {
    use super::binding::{BOOT, Binder, Check, mappings_path};
    use super::binding_tests::{EBS, planted};
    use super::measure::{Standing, bind};
    let _quiet = super::binding::spawn_quiet();
    const LIMIT: u64 = 20;
    for step in [Binding::Bind, Binding::RemoveThenBind] {
        for reading in [Some(LIMIT), Some(LIMIT + 1), None] {
            let scratch = Scratch::new();
            let state = scratch.path().join("state");
            std::fs::create_dir(&state).unwrap();
            let inputs = inputs(&state);
            let mappings = Record::sample();
            let (recorded, _) = mappings.standing(Check::Boot).unwrap();
            let host = made_host(scratch.path(), mappings.pair().0, BOOT);
            let renumbered = "0000:00:1e.0";
            planted(&host, "nvme1", renumbered, recorded.serial(), EBS);
            std::fs::create_dir_all(host.sys().join("bus/pci/drivers/nvme")).unwrap();
            let driver = host.sys().join("bus/pci/devices").join(renumbered);
            symlink("../../../../bus/pci/drivers/nvme", driver.join("driver")).unwrap();
            if step == Binding::RemoveThenBind {
                mappings.write(&scratch.held_at(&state));
            }
            let path = mappings_path(&state);
            let taken = || OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned());
            let lock = freed(taken).unwrap();
            let device = probed(&inputs.base(), &host, &lock).unwrap();
            assert_eq!(device.step, step);
            let binder = Binder::new(host, state.clone());
            let manifest = mappings.manifest();
            let mut seen = Vec::new();
            let mut now = || {
                seen.push((path.exists(), freed(taken).is_ok()));
                reading
            };
            let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, LIMIT);
            let bound = bind(&device, &manifest, &binder, lock, limit, &inputs.base());
            let why = "the limit passed ahead of the bind".to_owned();
            assert_eq!(bound, Err((why, Standing::None)), "{step:?} {reading:?}");
            assert_eq!(seen, [(false, true)], "{step:?} {reading:?}");
        }
    }
}

#[test]
fn a_stale_record_whose_controller_is_off_its_kernel_driver_is_refused_at_the_bind_and_stands() {
    use super::binding::{BOOT, Binder, Check, mappings_path};
    use super::binding_tests::{EBS, planted};
    use super::measure::{Standing, bind};
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let host = made_host(scratch.path(), mappings.pair().0, BOOT);
    planted(&host, "nvme1", "0000:00:1e.0", recorded.serial(), EBS);
    mappings.write(&scratch.held_at(&state));
    let path = mappings_path(&state);
    let lock = OwnerLock::acquire(&state).unwrap();
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(device.step, Binding::Refuse);
    let before = std::fs::read(&path).unwrap();
    let binder = Binder::new(host, state.clone());
    let manifest = mappings.manifest();
    let mut readings = 0;
    let mut now = || {
        readings += 1;
        Some(readings)
    };
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let (why, standing) =
        bind(&device, &manifest, &binder, lock, limit, &inputs.base()).unwrap_err();
    assert!(
        why.starts_with("the mappings file is of another boot"),
        "{why}"
    );
    assert_eq!(standing, Standing::Stale);
    assert_eq!(readings, 0, "a refused step reads no clock for a bind");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_refused_bind_that_left_a_device_off_its_kernel_driver_is_handed_to_the_release() {
    use super::binding::Unbound;
    use super::measure::{Standing, refused_bind};
    let unbound = |unrestored: bool, manifest: bool| Unbound {
        why: "the binder's refusal".to_owned(),
        unrestored,
        manifest,
    };
    let reads = Cell::new(0);
    let unread = || {
        reads.set(reads.get() + 1);
        Standing::None
    };
    let (why, standing) = refused_bind(unbound(true, false), unread);
    assert_eq!(
        (why.as_str(), standing.clone(), reads.get()),
        ("bind: the binder's refusal", Standing::Unrestored, 0)
    );
    assert_eq!(handed_back(standing, |_| released()), released());
    for stands in [Standing::None, Standing::Stale, Standing::Published] {
        let (why, standing) = refused_bind(unbound(false, false), || stands.clone());
        assert_eq!(
            (why.as_str(), standing),
            ("bind: the binder's refusal", stands)
        );
    }
    let (why, standing) = refused_bind(unbound(false, true), || Standing::None);
    assert_eq!(
        (why.as_str(), standing),
        ("wc-manifest: the binder's refusal", Standing::None)
    );
}

#[test]
fn a_run_that_starts_with_a_kept_store_beside_a_live_one_zeroes_ahead_of_its_first_open() {
    use super::owner::{KEPT, keep_store, recover_store};
    let scratch = Scratch::new();
    let dir = scratch.path();
    let (store, kept) = (dir.join("soak-store"), dir.join(KEPT));
    for text in ["the erased volume\n", "the killed run\n"] {
        std::fs::create_dir(&store).unwrap();
        std::fs::write(store.join("watermark"), text).unwrap();
        for (path, mode) in [(store.clone(), 0o700), (store.join("watermark"), 0o600)] {
            std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
        }
        if !kept.exists() {
            assert_eq!(keep_store(dir), Ok(()));
        }
    }
    assert_eq!(recover_store(dir), Ok(()));
    let restored = std::fs::read_to_string(store.join("watermark")).unwrap();
    assert_eq!(restored, "the erased volume\n");
    assert!(!kept.exists());

    let plan = super::phases_tests::plan();
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan
        .shape
        .arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let mut rig = super::sim::Sim::new(&arena, plan.shape.bytes);
    let standing = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, root) = (std::rc::Rc::clone(&standing), store.clone());
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() {
            seen.borrow_mut().push(root.is_dir());
        }
    }));
    let mut now = 5_000_000;
    let ran = super::phases::five_phases(&mut rig, dir, &plan, &tape, || {
        now += 250;
        Some(now)
    });
    assert_eq!(ran.cut, None);
    assert_eq!(ran.opens.len(), 3);
    let standing = standing.take();
    assert!(standing.len() > ran.opens.len(), "{standing:?}");
    assert!(standing[0], "{standing:?}");
    assert!(
        standing[1..].iter().all(|standing| !standing),
        "{standing:?}"
    );
    assert!(!store.exists());
}

#[test]
fn a_tenure_is_refused_under_a_stop_mark_of_this_boot_and_the_mark_stands() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let boot = super::binding::BOOT;
    let earlier = "6f2a9a1c-0000-4000-8000-000000000001";
    let held = || std::fs::read_to_string(dir.join("cell-unstopped")).unwrap();
    mark(dir, boot).unwrap();
    for early in [false, true] {
        let refused = custody_begun(dir, boot, early).unwrap_err();
        assert!(refused.is_marked(), "{refused:?}");
        assert!(refused.why().contains("unproven in this boot"));
        assert_eq!(held(), boot);
    }
    mark(dir, earlier).unwrap();
    assert_eq!(custody_begun(dir, boot, false), Ok(()));
    assert_eq!(held(), earlier);
    assert_eq!(custody_begun(dir, boot, true), Ok(()));
    assert_eq!(held(), boot);

    let source = include_str!("measure.rs");
    let from = source.find("pub(crate) fn tenures_by<T>(").unwrap();
    let body = &source[from..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let at = |call: &str| body.find(call).unwrap();
    let full = "bound(&state, of.binding, of.boot, of.shape.cpus)?;";
    let compared = at("admitted_at(of.state, of.admitted).map_err(Untenured::refused)?;");
    let (locked, checked) = (at(full), at("custody_begun(of.state"));
    assert!(compared < locked);
    let held = at("let held = match tenure_dir(&lock, of.state, of.admitted) {");
    let marks = at("    let of = &Tenures {\n        state: &held,\n        ..*of\n    };\n");
    assert!(locked < held && held < marks && marks < checked);
    let from = source.find("pub(crate) fn tenure_dir(").unwrap();
    let dir = &source[from..];
    let dir = &dir[..dir.find("\n}\n").unwrap()];
    let compared = concat!(
        "    held_dir(lock, state).map_err(|cut| cut.what)?;\n",
        "    match state_of(lock) {\n",
        "        Ok(held) if held == admitted => Ok(binding::held_state(lock)),\n",
    );
    assert!(dir.contains(compared), "{dir}");
    assert_eq!(body.matches(".bound(").count(), 1);
    let device = include_str!("device.rs");
    let from = device.find("pub(crate) fn bound(").unwrap();
    let bound = &device[from..];
    let bound = &bound[..bound.find("\n}\n").unwrap()];
    let forward = [
        "    unmarked(",
        "        &Host::system(),",
        "        (state, boot),",
        "        binding,",
        "        |held, boot| quiet(&Host::system(), binding, held, boot),",
        "        pooled(&Host::system(), no_iommu_allowed(), started(cpus)),",
        "    )",
    ];
    let body = bound.split_once(" {\n").map(|(_, body)| body);
    assert_eq!(body, Some(forward.join("\n").as_str()), "{bound}");
    assert_eq!(bound.matches(';').count(), 0);
    assert!(!device.contains("sched_getcpu"));
    let from = device.find("pub(crate) fn started(").unwrap();
    let started = &device[from..];
    let started = &started[..started.find("\n}\n").unwrap()];
    let handed = started.split_once(" {\n").map(|(_, body)| body);
    let real = "    initialized(cpus, Environment::initialize)";
    assert_eq!(handed, Some(real), "{started}");
    let (driven, closed) = (
        at("drive(of"),
        at("custody_ended(of.state, of.boot, early, ended)"),
    );
    assert!(locked < checked && checked < driven && driven < closed);
    assert!(closed < at("*custody = Some(lock);"));
    let from = source.find("pub(crate) fn closed<T>(").unwrap();
    let tail = &source[from..];
    let tail = &tail[..tail.find("\n}\n").unwrap()];
    let ended = tail.find("custody_ended(").unwrap();
    assert!(ended < tail.find("drop(held)").unwrap());
}

/// After environment startup, each refusal carries the result of `unbound(env)`. `tenures_by` passes the result of `drive` to `custody_ended`; `driven` combines `finish(env, arena)` with `advance` through `stopped`.
#[test]
fn the_tenures_carry_each_refusal_with_the_environment_s_end_and_the_stop_with_the_advance() {
    let source = include_str!("measure.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        &text[..text.find("\n}\n").unwrap()]
    };
    let tenures = body("pub(crate) fn tenures_by<T>(");
    let driven = body("fn driven<T>(");
    let forward = body("pub(crate) fn tenures<T>(");
    assert!(forward.ends_with(concat!(
        "    let early = no_iommu_allowed();\n",
        "    tenures_by(of, early, custody, unbound, |of, bound| {\n",
        "        driven(of, io, bound, run, last)\n",
        "    })",
    )));
    let rows = [
        (tenures, "        return Err(why.behind(unbound(env)));\n"),
        (
            tenures,
            "    let held = match tenure_dir(&lock, of.state, of.admitted) {\n",
        ),
        (
            tenures,
            "    let ended = drive(of, (Lent::of(&mut lock), env));\n    let ended = custody_ended(of.state, of.boot, early, ended);\n",
        ),
        (
            driven,
            "    let unset = |why: String, env| Err(Untenured::refused(why).behind(unbound(env)));\n",
        ),
        (driven, "        return unset(cut.what, env);\n"),
        (
            driven,
            "        Err(refused) => return unset(refused.code, env),\n",
        ),
        (
            driven,
            "        advanced(|| lock.drawn(), timely, last, tries)\n",
        ),
        (
            driven,
            "    let stopped = stopped(finish(env, arena), advance);\n    Ok((ran, stopped))",
        ),
    ];
    for (text, line) in rows {
        assert_eq!(text.matches(line).count(), 1, "{line}");
    }
    assert!(tenures.ends_with("        *custody = Some(lock);\n    }\n    ended"));
    assert!(driven.ends_with("Ok((ran, stopped))"));
    assert_eq!(tenures.matches("unbound(env)").count(), 2);
    assert_eq!(driven.matches("custody").count(), 0);
    for rebuilt in ["Untenured {", ".teardown", ".why", ".marked"] {
        assert!(
            !tenures.contains(rebuilt) && !driven.contains(rebuilt),
            "{rebuilt}"
        );
    }
    assert_eq!(driven.matches("unset(").count(), 2);
    let closed = body("pub(crate) fn closed<T>(");
    assert!(closed.contains("    let ended = custody_ended(state, boot, early, ended);\n"));
    assert!(closed.ends_with("    drop(held);\n    ended"));
    let ended = body("pub(crate) fn custody_ended<T>(");
    assert_eq!(
        ended
            .matches("(Err(refused), Err(error)) => Err(refused.left(error)),")
            .count(),
        1
    );
    assert_eq!(ended.matches("(ended, Ok(())) => ended,").count(), 1);
}

#[test]
fn the_stop_mark_of_a_clean_tenure_is_removed_under_the_tenure_s_lock() {
    use super::binding::RecordStep;
    use std::io::ErrorKind;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let boot = super::binding::BOOT;
    let marker = dir.join("cell-unstopped");
    let locked = || freed(|| OwnerLock::acquire(&dir).map_err(|_| "the owner lock".to_owned()));
    let lock = locked().unwrap();
    mark(&dir, boot).unwrap();

    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (reached, state) = (seen.clone(), dir.clone());
    let observe = move |step: RecordStep| {
        let marked = state.join("cell-unstopped").exists();
        let second = OwnerLock::acquire(&state).map(drop);
        (reached.borrow_mut()).push((step, marked, second.map_err(|error| error.kind())));
    };
    let clean: Result<(u8, Stopped), Untenured> = Ok((7, Stopped::Clean));
    let tail = || closed(&dir, boot, true, (Some(lock), clean.clone()));
    let (ended, _) = super::owner_tests::scripted(Vec::new(), Box::new(observe), tail);
    assert_eq!(ended, clean);

    let seen = seen.borrow();
    let refused = Err(ErrorKind::WouldBlock);
    // The mark has left its name by the removal's rename when the unlink runs.
    assert!(seen.contains(&(RecordStep::Unlink, false, refused)));
    assert!(seen.contains(&(RecordStep::DirectorySync, false, refused)));
    assert!(seen.iter().all(|(_, _, second)| *second == refused));
    assert!(!marker.exists());
    drop(locked().unwrap());

    let unproven = || {
        Ok((
            7u8,
            Stopped::Unproven("a driver's stop is unproven".to_owned()),
        ))
    };
    assert_eq!(closed(&dir, boot, true, (None, unproven())), unproven());
    assert_eq!(std::fs::read(&marker).unwrap(), boot.as_bytes());
}

/// Custody follows the owner lock across a rename. A clean early stop clears `cell-unstopped` in the locked directory, admitting the next tenure. An unproven stop leaves `BOOT` in that directory's `cell-unstopped`, blocking the next tenure. The replacement directory stays empty.
fn replaced_behind_the_bind(
    early: bool,
    stopped: Stopped,
) -> (Option<String>, Vec<std::ffi::OsString>, bool) {
    use super::binding::{BOOT, Check};
    use super::measure::{Tenures, tenures_by};
    let _quiet = super::binding::spawn_quiet();
    let shape = super::owner_tests::shape();
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let scratch = Scratch::new();
    let (state, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&state);
    let host = Host::rooted(&scratch.path().join("host"), mappings.pair().0, BOOT);
    let binder = Told {
        host: &host,
        swapped: None,
        held: Ok(None),
    };
    let of = Tenures {
        state: &state,
        admitted: super::owner::dir_identity(&state).unwrap(),
        binding: &recorded,
        shape: &shape,
        scope: ("run", 1),
        limit_us: u64::MAX,
        boot: BOOT,
        binder: &binder,
    };
    let marker = |dir: &Path| std::fs::read_to_string(dir.join("cell-unstopped")).ok();
    let mut custody = None;
    let ended = tenures_by(&of, early, &mut custody, unfinished, |_, (_, env)| {
        drop(env);
        let begun = early.then(|| BOOT.to_owned());
        assert_eq!(marker(&state), begun, "the begun mark");
        std::fs::rename(&state, &aside).unwrap();
        super::owner_tests::private(&state);
        Ok((7u8, stopped.clone()))
    });
    let kept = matches!(stopped, Stopped::Unproven(_));
    assert_eq!(custody.is_some(), kept, "the lock in custody");
    assert_eq!(ended, Ok((7, stopped)));
    let next = custody_begun(&aside, BOOT, false);
    drop(custody);
    let at_name = super::commands_tests::listed(&state);
    let found = (marker(&aside), at_name, next.is_ok());
    if kept {
        let unheld = state::remove_own(&aside, "cell-unstopped");
        assert_eq!(unheld.ok(), Some(()), "the mark's open file");
    }
    found
}

fn unfinished(_: crate::native::Environment) -> Result<(), String> {
    panic!("the tenure was refused behind its bind")
}

#[test]
fn a_proven_early_stop_behind_a_replaced_state_path_removes_the_custody_mark_of_the_directory_its_lock_holds()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let found = replaced_behind_the_bind(true, Stopped::Clean);
    let cleared = (None, Vec::new(), true);
    assert_eq!(
        found, cleared,
        "(the held directory's mark, the names at the state path, the next tenure admitted)"
    );
}

#[test]
fn an_unproven_stop_behind_a_replaced_state_path_leaves_its_custody_mark_in_the_directory_its_lock_holds()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let unproven = || Stopped::Unproven("a driver's stop is unproven".to_owned());
    let found = [false, true].map(|early| replaced_behind_the_bind(early, unproven()));
    let marked = (Some(super::binding::BOOT.to_owned()), Vec::new(), false);
    assert_eq!(
        found,
        [marked.clone(), marked],
        "(the held directory's mark, the names at the state path, the next tenure admitted), late then early"
    );
}

#[test]
fn a_tenure_settles_its_custody_mark_under_its_own_lock_and_keeps_that_lock_behind_an_unproven_stop()
 {
    use super::binding::{BOOT, Check};
    use super::measure::{Tenures, tenures_by};
    let _quiet = super::binding::spawn_quiet();
    let shape = super::owner_tests::shape();
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let unproven = || Stopped::Unproven("a driver's stop is unproven".to_owned());
    let rows = [
        (true, Stopped::Clean),
        (true, unproven()),
        (false, unproven()),
    ];
    let mut found = Vec::new();
    let mut settled = Vec::new();
    for (early, stopped) in rows {
        let scratch = Scratch::new();
        let (state, other) = (scratch.path().join("state"), scratch.path().join("other"));
        super::owner_tests::private(&state);
        super::owner_tests::private(&other);
        let host = Host::rooted(&scratch.path().join("host"), mappings.pair().0, BOOT);
        let binder = Told {
            host: &host,
            swapped: None,
            held: Ok(None),
        };
        let of = Tenures {
            state: &state,
            admitted: super::owner::dir_identity(&state).unwrap(),
            binding: &recorded,
            shape: &shape,
            scope: ("run", 1),
            limit_us: u64::MAX,
            boot: BOOT,
            binder: &binder,
        };
        let mut opened = Vec::new();
        let mut custody = None;
        let ended = tenures_by(&of, early, &mut custody, unfinished, |_, (_, env)| {
            drop(env);
            opened.extend((0..2).map(|_| File::open(&other).unwrap()));
            Ok((7u8, stopped.clone()))
        });
        let kept = matches!(stopped, Stopped::Unproven(_));
        let mark = std::fs::read_to_string(state.join("cell-unstopped")).ok();
        let again = OwnerLock::acquire(&state)
            .map(drop)
            .map_err(|error| error.kind());
        found.push((ended, mark, entries(&other), again, custody.is_some()));
        let held = match kept {
            true => Err(io::ErrorKind::WouldBlock),
            false => Ok(()),
        };
        settled.push((
            Ok((7, stopped)),
            kept.then(|| BOOT.to_owned()),
            Vec::new(),
            held,
            kept,
        ));
        if kept {
            let unheld = state::remove_own(&state, "cell-unstopped");
            assert_eq!(unheld.ok(), Some(()), "the mark's open file");
        }
    }
    assert_eq!(
        found, settled,
        "(the verdict, the locked directory's mark, the names in the other directory, a second lock, the lock in custody): an early clean stop, an early unproven stop, a late unproven stop"
    );
}

#[test]
fn a_tenure_refused_behind_its_bind_ends_its_environment_once_through_the_end_it_is_given() {
    use super::binding::{BOOT, Check};
    use super::measure::{Tenures, tenures_by};
    let _quiet = super::binding::spawn_quiet();
    let shape = super::owner_tests::shape();
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let host = Host::rooted(&scratch.path().join("host"), mappings.pair().0, BOOT);
    let (other, aside) = (scratch.path().join("other"), scratch.path().join("aside"));
    super::owner_tests::private(&other);
    let swapped = || {
        std::fs::rename(&state, &aside).unwrap();
        std::fs::rename(&other, &state).unwrap();
        state.clone()
    };
    let elsewhere =
        "state-directory: the tenure's owner lock holds another directory than the admitted one";
    let rows = [
        ("another locked directory", false),
        ("a mark of this boot", true),
    ];
    for (what, marked) in rows {
        let admitted = super::owner::dir_identity(&state).unwrap();
        let binder = Told {
            host: &host,
            swapped: (!marked).then_some(&swapped as &dyn Fn() -> PathBuf),
            held: Ok(None),
        };
        if marked {
            mark(&state, BOOT).unwrap();
        }
        let of = Tenures {
            state: &state,
            admitted,
            binding: &recorded,
            shape: &shape,
            scope: ("run", 1),
            limit_us: u64::MAX,
            boot: BOOT,
            binder: &binder,
        };
        let ends = Cell::new(0_u32);
        let unbound = |env: crate::native::Environment| {
            ends.set(ends.get() + 1);
            drop(env);
            Err("the stand-in's end".to_owned())
        };
        let undriven = |_: &Tenures<'_>,
                        _: (super::device::Lent<'_>, crate::native::Environment)|
         -> Result<(u8, Stopped), Untenured> {
            panic!("the drive ran behind a refusal: {what}")
        };
        let mut custody = None;
        let refused = tenures_by(&of, true, &mut custody, unbound, undriven).unwrap_err();
        let ended = Err("the stand-in's end".to_owned());
        match marked {
            false => assert_eq!(
                refused,
                Untenured::refused(elsewhere.to_owned()).behind(ended),
                "{what}"
            ),
            true => assert_eq!(
                refused,
                Untenured::marked(refused.why().to_owned()).behind(ended),
                "{what}"
            ),
        }
        assert_eq!(ends.get(), 1, "the environment's ends, {what}");
        assert!(custody.is_none(), "{what}");
        let again = OwnerLock::acquire(&state).map(drop);
        assert!(
            again.is_ok(),
            "the refused tenure's lock, {what}: {again:?}"
        );
    }
    let unheld = state::remove_own(&state, "cell-unstopped");
    assert_eq!(unheld.ok(), Some(()), "the mark's open file");
}

#[test]
fn a_refusal_behind_the_state_directory_s_creation_leaves_the_directory_and_its_lock_alone() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = super::device_tests::BuildScratch::new();
    let state = scratch.path().join("cells/state");
    let inputs = inputs(&state);
    let user = owner(scratch.path());
    let listing = |dir: &Path| {
        let names = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(settled(&state, user), Ok(()));
    assert_eq!(listing(&state).len(), 0);
    let mode = |mode| std::fs::set_permissions(&state, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o750);
    let ruled = admit(&inputs.base(), user, unprobed).map(drop);
    let rule = "KESTRIKE_CELL_STATE: a directory of mode 0700 that the command's user owns";
    assert_eq!(ruled, Err(rule.to_owned()));
    mode(0o700);
    symlink(scratch.path(), state.join("bind.lock")).unwrap();
    let unlocked = admit(&inputs.base(), user, unprobed).map(drop).unwrap_err();
    assert!(
        unlocked.starts_with("KESTRIKE_CELL_STATE: the owner lock: "),
        "{unlocked}"
    );
    std::fs::remove_file(state.join("bind.lock")).unwrap();
    assert_eq!(listing(&state).len(), 0);
    let short = Device {
        size: inputs.bytes + 4095,
        ..device(&inputs, Binding::Bind)
    };
    let refused = freed(|| admit(&inputs.base(), user, |_| Ok(short.clone())).map(drop));
    assert_eq!(refused, Err(SHORT.to_owned()));
    assert_eq!(listing(&state), ["bind.lock"]);
    let unread = |_: &OwnerLock| Err("the serial is unreadable".to_owned());
    let refused = freed(|| admit(&inputs.base(), user, unread).map(drop));
    let named = "KESTRIKE_CELL_DEVICE: the serial is unreadable".to_owned();
    assert_eq!(refused, Err(named));
    assert_eq!(listing(&state), ["bind.lock"]);
    assert_eq!(listing(&scratch.path().join("cells")), ["state"]);
    let sentences = [
        "place, root and the PID namespace, an ENI, the kind) has no effect.",
        "sync is refused, the levels made ahead of it stay.",
        "refusal of the owner lock, of the store's rule, of the device, of its size or of the identity record leaves its\ncell-lifecycle.lock, and a refusal of the store's rule, of the device, of its size or of the identity record\nleaves its bind.lock too; the owner lock itself refuses a ramfs state directory, and the store's rule a tmpfs one.",
        "lifecycle lock, cell-lifecycle.lock, without waiting, and keeps it until its tenure holds the owner lock, or\nuntil it has handed the device back where no tenure does.",
        "measure command of the state directory holds that lock, the command exits 2 ahead of the owner lock and binds\nnothing.",
    ];
    for sentence in sentences {
        assert!(USAGE.contains(sentence), "{sentence}");
    }
}

#[test]
fn a_node_read_apart_answers_inside_its_caller_s_time_or_is_refused_at_its_end() {
    use super::measure::{ReadDeadline, clock_us, read_started};
    use super::tools::Reading;
    use std::sync::mpsc;
    use std::time::Duration;
    const LIMIT: Duration = Duration::from_secs(10);
    let end = clock_us().unwrap() + 10_000_000;
    let deadline = ReadDeadline {
        end,
        clock: &clock_us,
    };
    let owner = std::thread::current().id();
    let (ran, reader) = mpsc::channel();
    let read = move |_: super::measure::Ahead<'_>| {
        ran.send(std::thread::current().id()).unwrap();
        Some("Short 512".to_owned())
    };
    assert_eq!(
        read_within(Box::new(read), deadline),
        Ok(Some("Short 512".to_owned()))
    );
    assert_ne!(reader.recv_timeout(LIMIT).unwrap(), owner);
    assert_eq!(read_within(Box::new(|_| None), deadline), Ok(None));
    let unrun = |_: super::measure::Ahead<'_>| panic!("the read ran");
    let past = ReadDeadline { end: 0, ..deadline };
    assert_eq!(
        read_within(Box::new(unrun), past).unwrap_err(),
        "the block node's read has no time left and is not started"
    );
    let unread = ReadDeadline {
        clock: &|| None,
        ..deadline
    };
    let unopened = read_started(
        Box::new(|_| panic!("the read ran with an unread clock")),
        unread,
        |_: Reading| panic!("an unread opening clock starts no thread"),
        clock_us,
        |_, _| panic!("an unread opening clock starts no wait"),
    );
    assert_eq!(
        unopened.unwrap_err(),
        "the clock is unread during the block node's wait"
    );
    let refusing = |_: Reading| Err(io::Error::from(io::ErrorKind::WouldBlock));
    let refused = read_started(
        Box::new(|_| panic!("the read ran")),
        deadline,
        refusing,
        clock_us,
        |_, _| panic!("a refused start has no wait"),
    );
    assert_eq!(
        refused.unwrap_err(),
        "the block node's read: its thread: WouldBlock"
    );
    let failed = read_within(
        Box::new(|_| std::panic::resume_unwind(Box::new(()))),
        deadline,
    );
    assert_eq!(
        failed.unwrap_err(),
        "the block node's read ended with no answer"
    );
}

#[test]
fn the_node_timer_ends_the_wait_while_the_read_is_still_blocked() {
    use super::measure::{NodeRead, ReadDeadline, clock_us};
    use std::sync::mpsc;
    use std::time::Duration;

    const WATCHDOG: Duration = Duration::from_secs(5);
    let (entered, began) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let (returned, done) = mpsc::channel();
    let read: NodeRead = Box::new(move |_| {
        entered.send(()).unwrap();
        let released = held.recv_timeout(WATCHDOG).is_ok();
        returned.send(released).ok();
        None
    });
    let end = clock_us().unwrap().checked_add(500_000).unwrap();
    let error = read_within(
        read,
        ReadDeadline {
            end,
            clock: &clock_us,
        },
    )
    .unwrap_err();
    assert!(
        error.starts_with("the block node's read gave no answer inside the "),
        "{error}"
    );
    assert!(
        clock_us().unwrap() >= end,
        "the wait ended ahead of its deadline"
    );
    assert_eq!(began.try_recv(), Ok(()), "the worker started its read");
    assert_eq!(
        done.try_recv(),
        Err(mpsc::TryRecvError::Empty),
        "the worker is still blocked"
    );
    release.send(()).unwrap();
    assert_eq!(done.recv_timeout(WATCHDOG), Ok(true));
}

#[test]
fn the_owner_wait_uses_the_absolute_end_even_after_a_stalled_start() {
    use super::measure::{ReadDeadline, read_started};
    use super::tools::Reading;
    let now = Cell::new(0);
    let called = Cell::new(false);
    let clock = || Some(now.get());
    let kept = std::cell::RefCell::new(None);
    let start = |reading: Reading| {
        kept.replace(Some(reading));
        now.set(9_900);
        Ok(())
    };
    let late = read_started(
        Box::new(|_| panic!("the worker started at the end")),
        ReadDeadline {
            end: 10_000,
            clock: &clock,
        },
        start,
        || Some(10_000),
        |_, end| {
            now.set(10_000);
            assert_eq!(end, 10_000, "the wait uses the original instant");
            called.set(true);
            Ok(false)
        },
    );
    assert_eq!(
        late.unwrap_err(),
        "the block node's read gave no answer inside the 10 ms its caller had left"
    );
    assert!(
        called.get(),
        "the scheduled wait reached the scripted deadline"
    );
    kept.take().expect("the start was asked")();
}

#[test]
fn an_unread_clock_abandons_even_a_queued_whole_read() {
    use super::measure::{ReadDeadline, read_started};
    use super::tools::Reading;
    let asked = Cell::new(false);
    let clock = || (!asked.replace(true)).then_some(0);
    let result = read_started(
        Box::new(|_| Some("ok".to_owned())),
        ReadDeadline {
            end: 100,
            clock: &clock,
        },
        |reading: Reading| {
            reading();
            Ok(())
        },
        || Some(0),
        |_, _| panic!("the unread clock permits no wait"),
    );
    assert_eq!(
        result.unwrap_err(),
        "the clock is unread during the block node's wait"
    );
}

#[test]
fn the_node_wait_behind_a_release_starts_at_the_release_s_return() {
    const WINDOW: u64 = 1_000_000;
    let now = Cell::new(0u64);
    let release = || {
        now.set(now.get() + 800_000);
        Ok(7u8)
    };
    let read = |admitted: &u8| Ok((now.get() >= 1_100_000).then(|| format!("read {admitted}")));
    let mut clock = || Some(now.get());
    let pause = |_, wake| now.set(wake);

    let window = || now.get() + WINDOW;
    let fresh = released_then(release, window, read, &mut clock, pause);
    assert_eq!(fresh, Ok("read 7".to_owned()));

    now.set(0);
    let armed = now.get() + WINDOW;
    let spent = released_then(release, || armed, read, &mut clock, pause);
    let late = "the volume's block node did not return inside the limit";
    assert_eq!(
        spent.map_err(super::measure::ReleaseReadError::reason),
        Err(late.to_owned())
    );
    assert_eq!(now.get(), WINDOW);

    let refused = released_then(
        || Err::<u8, _>("release: the owner lock: WouldBlock".to_owned()),
        || panic!("a deadline was armed behind a refused release"),
        |_| -> Result<Option<String>, String> {
            panic!("a node was read behind a refused release")
        },
        &mut clock,
        |_, _| {},
    );
    assert_eq!(
        refused.map_err(super::measure::ReleaseReadError::reason),
        Err("release: the owner lock: WouldBlock".to_owned())
    );
}

/// The `ebs` binder must match `binding::attached` on kind checks. Both the binder and `Host` through `Reads` must match `binding::held` on standing records and `Host::resolved` on serial lookups.
#[test]
fn the_ebs_binder_checks_reads_and_resolves_through_the_binding_file_s_items() {
    use super::binding::{Binder, Check, attached, held};
    use super::binding_tests::{BDF, EBS, planted};
    use super::measure::{Reads, ebs};
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&state));
    let pair = mappings.pair();
    let host = made_host(scratch.path(), pair.0, pair.1);
    let (recorded, _) = mappings.standing(Check::Current).unwrap();
    planted(&host, "nvme1", BDF, recorded.serial(), EBS);
    let binder = ebs(Binder::new(host.clone(), state.clone())).unwrap();
    for word in ["ebs", "nvme", "hdd", "made"] {
        assert_eq!(binder.attached(word), attached(word), "{word}");
    }
    assert!(binder.attached("ebs").is_ok() && binder.attached("nvme").is_err());
    assert_eq!(binder.state_dir(), state.as_path());
    assert_eq!(binder.host().sys(), host.sys());

    let lock = freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let standing = held(&lock, pair);
    assert_eq!(standing, Ok(Some((recorded.clone(), true))));
    assert_eq!(binder.held(&lock, pair), standing);
    assert_eq!(Reads::held(&host, &lock, pair), standing);
    let resolved = host.resolved(recorded.serial());
    assert_eq!(resolved.as_ref().map(|found| found.bdf()), Ok(BDF));
    assert_eq!(binder.resolved(recorded.serial()), resolved);
    assert_eq!(Reads::resolved(&host, recorded.serial()), resolved);
    let unplanted = "vol0123456789abcdef9";
    assert!(host.resolved(unplanted).is_err());
    assert_eq!(binder.resolved(unplanted), host.resolved(unplanted));
}

/// `tenures_by` calls `of.binder.bound` once during admission, before `driven` starts the first stretch. From `staged`
/// onward, `command` uses `binder` only to initialize `Tenures::binder` and to call `release` after `tenures`.
#[test]
fn the_binder_is_read_ahead_of_the_first_stretch_and_by_no_line_of_the_timed_loop() {
    use crate::oracle::guard_tests::tokens;
    let source = include_str!("measure.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        &text[..text.find("\n}\n").unwrap()]
    };
    let binders = |text: &str| {
        tokens(text)
            .into_iter()
            .filter(|&token| token == "binder")
            .count()
    };
    let squashed = |text: &str| tokens(text).concat();
    let tenures = squashed(body("pub(crate) fn tenures_by<T>("));
    let read = "of.binder.bound(&state,of.binding,of.boot,of.shape.cpus)?;";
    assert_eq!(
        binders(body("pub(crate) fn tenures_by<T>(")),
        1,
        "{tenures}"
    );
    assert_eq!(binders(body("pub(crate) fn tenures<T>(")), 0);
    assert!(tenures.find(read).unwrap() < tenures.find("drive(of").unwrap());
    let unread = [
        ("driven", body("fn driven<T>(")),
        ("closed", body("pub(crate) fn closed<T>(")),
        ("phases.rs", include_str!("phases.rs")),
        ("timed.rs", include_str!("timed.rs")),
    ];
    for (place, text) in unread {
        let tokens = tokens(text);
        for name in ["binder", "Steps", "Reads"] {
            assert!(!tokens.contains(&name), "{place} names {name}");
        }
    }
    let command = tokens(body("fn measured("));
    let staged = ["let", "ran", "=", "staged", "("];
    let from = command.windows(staged.len()).position(|at| at == staged);
    let behind = &command[from.unwrap()..];
    let flat = behind.concat();
    let named_binder = behind.iter().filter(|&&token| token == "binder").count();
    assert_eq!(named_binder, 3, "{flat}");
    let named = [
        "binder:&*binder,",
        "gated_pooled(bench.under(budget).bounded(),&inputs.state,&plan,tape,clock_us,step.as_mut(),(pool.as_ref(),end,Some(&clocks)),)",
        "release(&device.serial,Some(&binding),&*binder,||limit_us)",
    ];
    for text in named {
        assert_eq!(flat.matches(text).count(), 1, "{text}");
    }
    let tenured = flat.find("tenures(&of,&mutprovenance.io").unwrap();
    assert!(flat.find(named[2]).unwrap() > tenured);
    assert!(flat.find(named[0]).unwrap() < flat.find("letrun=").unwrap());
    let planted = "let run = |bench| { binder.held(); five_phases(bench) };\n// binder";
    assert_eq!(binders(planted), 1);
}

#[test]
fn the_ebs_binder_binds_through_the_binder_and_admits_through_the_device_file() {
    use crate::oracle::guard_tests::tokens;
    let source = include_str!("measure.rs");
    let squashed = |text: &str| tokens(text).concat();
    let imports = &source[source.find("use super::device::{").unwrap()..];
    let imports = squashed(&imports[..imports.find('}').unwrap()]);
    assert!(
        imports.split([',', '{']).any(|item| item == "bound"),
        "{imports}"
    );
    assert_eq!(source.matches("impl Steps for Binder {").count(), 1);
    let steps = &source[source.find("impl Steps for Binder {").unwrap()..];
    let steps = squashed(&steps[..steps.find("\n}\n").unwrap()]);
    let forwards = [
        "->Result<Option<Recorded>,Unbound>{Binder::bind(self,serial,manifest,allow_no_iommu)}",
        "->Result<(OwnerLock,Environment),Untenured>{bound(state,binding,boot,cpus)}",
        "->Result<Recorded,String>{Binder::release(self,serial,whole,left)}",
        "->Result<(),String>{binding::attached(kind)}",
    ];
    for forward in forwards {
        assert_eq!(steps.matches(forward).count(), 1, "{forward}");
    }
}

#[test]
fn the_measure_command_checks_the_kind_word_through_the_binder_ahead_of_any_write_of_state() {
    use crate::oracle::guard_tests::tokens;
    let source = include_str!("measure.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        tokens(&text[..text.find("\n}\n").unwrap()]).concat()
    };
    let ordered = |body: &str, texts: &[&str]| {
        let places: Vec<usize> = (texts.iter())
            .map(|text| {
                assert_eq!(body.matches(text).count(), 1, "{text}");
                body.find(text).unwrap()
            })
            .collect();
        assert!(
            places.windows(2).all(|pair| pair[0] < pair[1]),
            "{places:?}"
        );
        places
    };
    let command = body("fn measured(");
    let gate = [
        concat!(
            "lethost=Host::system();",
            "ifletSome(handed)=inputs.step{unsafe{handed_closed(handed)};}",
            "ifunsafe{libc::geteuid()}!=0",
            "||!host.in_initial_pid_namespace().is_ok_and(|own|own){returnusage(\"\");}",
            "letbinder=matchkind_gate(var,host,&inputs.state,&workload.kind,kind){",
            "Ok(binder)=>binder,Err(status)=>returnstatus,};letmanifest",
        ),
        "settled(&inputs.state,0)",
    ];
    let places = ordered(&command, &gate);
    assert_eq!(command[..places[1]].matches("publish").count(), 0);
    let root = "usage(\"measure runs as root in the host's PID namespace\")";
    assert_eq!(source.matches(root).count(), 1, "{root}");
    let steps = [
        "binding::without_eni(var)",
        "kind(Binder::new(host,state.to_owned()))",
        "binder.attached(word)",
        ".map_err(|reason|usage(&reason))",
    ];
    let gate = body("\npub(crate) fn kind_gate(");
    ordered(&gate, &steps);
    assert_eq!(gate.matches("publish").count(), 0, "{gate}");
    assert_eq!(source.matches("kind_gate(").count(), 2, "measure.rs");
}

struct Told<'h> {
    host: &'h Host,
    swapped: Option<&'h dyn Fn() -> PathBuf>,
    held: Result<Option<(super::binding::Recorded, bool)>, String>,
}

impl super::measure::Reads for Told<'_> {
    fn host(&self) -> &Host {
        self.host
    }

    fn held(
        &self,
        _: &OwnerLock,
        _: (&str, &str),
    ) -> Result<Option<(super::binding::Recorded, bool)>, String> {
        self.held.clone()
    }

    fn resolved(&self, _: &str) -> Result<super::binding::Resolved, String> {
        Err("a told controller".to_owned())
    }
}

impl super::measure::Steps for Told<'_> {
    fn attached(&self, _: &str) -> Result<(), String> {
        unreachable!("a told kind attaches nothing")
    }

    fn state_dir(&self) -> &Path {
        unreachable!("a told kind names no state directory")
    }

    fn bind(
        &self,
        _: &str,
        _: &super::binding::Manifest,
        _: bool,
    ) -> Result<Option<super::binding::Recorded>, super::binding::Unbound> {
        unreachable!("a told kind binds nothing")
    }

    fn bound(
        &self,
        state: &Path,
        _: &super::binding::Recorded,
        _: &str,
        _: Option<super::owner::Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
        let at = self.swapped.map(|swapped| swapped());
        let at = at.as_deref().unwrap_or(state);
        let lock = OwnerLock::acquire(at).map_err(|_| Untenured::refused("lock".to_owned()))?;
        Ok((lock, crate::native::Environment::detached()))
    }

    fn release(
        &self,
        _: &str,
        _: Option<&super::binding::Recorded>,
        _: super::measure::Left<'_>,
    ) -> Result<super::binding::Recorded, String> {
        unreachable!("a told kind releases nothing")
    }
}

#[test]
fn the_probe_and_the_settle_step_read_through_the_kind_they_are_given() {
    use super::binding::{BOOT, Check};
    use super::binding_tests::{EBS, planted};
    use super::commands::{Settle, settle_by, settle_held};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let inputs = inputs(&state);
    let mappings = Record::sample();
    let (recorded, _) = mappings.standing(Check::Boot).unwrap();
    let host = made_host(scratch.path(), mappings.pair().0, BOOT);
    let renumbered = "0000:00:1e.0";
    planted(&host, "nvme1", renumbered, recorded.serial(), EBS);
    std::fs::create_dir_all(host.sys().join("bus/pci/drivers/nvme")).unwrap();
    let driver = host
        .sys()
        .join("bus/pci/devices")
        .join(renumbered)
        .join("driver");
    symlink("../../../../bus/pci/drivers/nvme", &driver).unwrap();
    mappings.write(&scratch.held_at(&state));
    let told = |held| Told {
        host: &host,
        swapped: None,
        held,
    };

    let lock = OwnerLock::acquire(&state).unwrap();
    let probe = |kind: &dyn super::measure::Reads| {
        probed(&inputs.base(), kind, &lock).map(|device| (device.step, device.bound))
    };
    let stale = Some(recorded.clone());
    assert_eq!(probe(&host), Ok((Binding::RemoveThenBind, stale)));
    let refused = probe(&told(Err("a told record".to_owned())));
    assert_eq!(refused, Err("a told record".to_owned()));
    let unresolved = probe(&told(Ok(None)));
    assert_eq!(
        unresolved,
        Err("the controller: a told controller".to_owned())
    );
    drop(lock);

    let pair = Some((mappings.pair().0.to_owned(), BOOT.to_owned()));
    let serial = recorded.serial().to_owned();
    assert_eq!(
        settle_by(&state, &serial, pair.clone(), &host),
        Settle::Read
    );
    let current = told(Ok(Some((recorded.clone(), true))));
    assert_eq!(
        settle_by(&state, &serial, pair.clone(), &current),
        Settle::Release
    );
    let other = settle_by(&state, "vol0123456789abcdef1", pair.clone(), &current);
    let named = "the mappings record names another volume".to_owned();
    assert_eq!(other, Settle::Refuse(named), "a record of another serial");
    let refusing = told(Err("a told record".to_owned()));
    let step = settle_by(&state, &serial, pair.clone(), &refusing);
    assert_eq!(step, Settle::Refuse("a told record".to_owned()));
    let stale = (Settle::Read, Some(recorded.clone()));
    assert_eq!(settle_held(&state, &serial, pair.clone(), &host), stale);
    let held = (Settle::Release, Some(recorded.clone()));
    assert_eq!(settle_held(&state, &serial, pair.clone(), &current), held);
    let none = (Settle::Read, None);
    assert_eq!(settle_held(&state, &serial, pair, &told(Ok(None))), none);
}

#[test]
fn a_misbound_hand_back_is_keyed_by_the_written_record_s_serial_and_any_other_by_the_probed_one() {
    use super::binding::Check;
    use super::measure::{Standing, handed_back, handed_serial};
    let (held, _) = Record::sample().standing(Check::Current).unwrap();
    let other = Record::sample().swapped("vol0123456789abcdef1", "0000:00:1f.0");
    let (wrote, _) = other.standing(Check::Current).unwrap();
    assert_ne!(wrote.serial(), held.serial());
    let handed = |standing: Standing| {
        let mut given = Vec::new();
        let released = handed_back(standing, |made| {
            let serial = handed_serial(held.serial(), made).to_owned();
            given.push((serial, made.cloned()));
            Ok(())
        });
        assert_eq!(released, Ok(()));
        given
    };
    let misbound = handed(Standing::Misbound(Box::new(wrote.clone())));
    assert_eq!(misbound, [(wrote.serial().to_owned(), Some(wrote.clone()))]);
    let same = handed(Standing::Misbound(Box::new(held.clone())));
    assert_eq!(same, [(held.serial().to_owned(), Some(held.clone()))]);
    let unrestored = handed(Standing::Unrestored);
    assert_eq!(unrestored, [(held.serial().to_owned(), None)]);

    let squashed = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let measure = squashed(include_str!("measure.rs"));
    let keyed = "letSome(whole)=held_to(device.step,device.bound.as_ref(),wrote)else{\
                 returnErr(UNHELD_BIND.to_owned());};\
                 letserial=handed_serial(&device.serial,wrote);release(serial,Some(whole),binder,||limit_us)";
    assert_eq!(measure.matches(keyed).count(), 1);
    let unwound = "released:unwound(&device,standing,&*binder,limit_us)";
    assert_eq!(measure.matches(unwound).count(), 1);
    assert_eq!(measure.matches("release(&device.serial,whole").count(), 0);
    let commands = squashed(include_str!("commands.rs"));
    let start = "handed(handed_serial(&device.serial,made),whole);held_or_kept(made.or(wrote.as_ref()),hand)";
    assert_eq!(commands.matches(start).count(), 1);
}

#[test]
fn the_measure_command_s_admission_holds_the_lifecycle_lock_or_refuses_ahead_of_the_owner_lock() {
    use super::commands::{BUSY, LIFECYCLE, lifecycle};
    use super::measure::admitted_alone;
    let _quiet = super::binding::spawn_quiet();
    let scratch = super::device_tests::BuildScratch::new();
    let state = scratch.path().join("cells/state");
    let inputs = inputs(&state);
    let user = owner(scratch.path());
    let listing = || {
        let names = std::fs::read_dir(&state).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let held = || lifecycle(&state).map(drop).map_err(|error| error.kind());
    let busy = Err(io::ErrorKind::WouldBlock);
    let alone = |probe: &dyn Fn(&OwnerLock) -> Result<Device, String>| {
        admitted_alone(&inputs.base(), user, probe).map(|(cycle, admitted)| {
            drop(admitted);
            cycle
        })
    };
    assert_eq!(settled(&state, user), Ok(()));
    let mode = |mode| std::fs::set_permissions(&state, PermissionsExt::from_mode(mode)).unwrap();
    mode(0o750);
    let rule = "KESTRIKE_CELL_STATE: a directory of mode 0700 that the command's user owns";
    assert_eq!(alone(&unprobed).map(drop), Err(rule.to_owned()));
    assert_eq!(listing().len(), 0, "a refused directory takes no lock file");
    mode(0o700);

    let other = lifecycle(&state).unwrap();
    let refused = alone(&unprobed).map(drop);
    assert_eq!(refused, Err(format!("KESTRIKE_CELL_STATE: {BUSY}")));
    assert_eq!(listing(), [LIFECYCLE], "no owner lock beside a held lock");
    drop(other);

    std::fs::remove_file(state.join(LIFECYCLE)).unwrap();
    std::fs::create_dir(state.join(LIFECYCLE)).unwrap();
    let unlocked = alone(&unprobed).map(drop).unwrap_err();
    let named = format!("KESTRIKE_CELL_STATE: {LIFECYCLE}: ");
    assert!(unlocked.starts_with(&named), "{unlocked}");
    assert_eq!(
        listing(),
        [LIFECYCLE],
        "no owner lock beside an unusable lock"
    );
    std::fs::remove_dir(state.join(LIFECYCLE)).unwrap();

    symlink(scratch.path(), state.join("bind.lock")).unwrap();
    let unlocked = alone(&unprobed).map(drop).unwrap_err();
    assert!(
        unlocked.starts_with("KESTRIKE_CELL_STATE: the owner lock: "),
        "{unlocked}"
    );
    assert_eq!(
        held(),
        Ok(()),
        "a refused admission frees the lifecycle lock"
    );
    std::fs::remove_file(state.join("bind.lock")).unwrap();
    assert_eq!(listing(), [LIFECYCLE]);

    let unread = |_: &OwnerLock| Err("the serial is unreadable".to_owned());
    let refused = freed(|| alone(&unread).map(drop));
    let named = "KESTRIKE_CELL_DEVICE: the serial is unreadable".to_owned();
    assert_eq!(refused, Err(named));
    assert_eq!(listing(), ["bind.lock", LIFECYCLE]);
    assert_eq!(held(), Ok(()), "a refused device frees the lifecycle lock");

    let bindable = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let cycle = freed(|| alone(&bindable)).unwrap();
    assert_eq!(held(), busy, "the admission's lifecycle lock");
    let second = alone(&unprobed).map(drop);
    assert_eq!(second, Err(format!("KESTRIKE_CELL_STATE: {BUSY}")));
    drop(cycle);
    assert_eq!(held(), Ok(()), "the lock ends with the returned file");

    let source = include_str!("measure.rs");
    let command = &source[source.find("\nunsafe fn measured(").unwrap()..];
    let command = &command[..command.find("\n}\n").unwrap()];
    let order = [
        "if let Err(reason) = settled(&inputs.state, 0) {",
        "match admitted_alone(&inputs.base(), 0, |lock| {",
        "    let mut cycle = Some(cycle);\n",
        "let binding = bind(&device, manifest, &*binder, lock, clock, &inputs.base())?;",
        "let tape = taped(",
        "let run = |bench: &mut Bound<'_, '_>| {\n                    drop(cycle.take());\n",
        "tenures(&of, &mut provenance.io, &mut custody, run, last)",
        "release(&device.serial, Some(&binding), &*binder, || limit_us)",
        "Err((why, standing)) => unbound(why, standing),\n    };\n    drop(cycle);\n",
    ];
    let mut rest = command;
    for step in order {
        let at = rest.find(step).unwrap_or_else(|| panic!("{step}"));
        rest = &rest[at + step.len()..];
    }
    assert_eq!(command.matches("drop(cycle").count(), 2, "{command}");
    assert_eq!(command.matches("admit(").count(), 0, "{command}");
}

#[test]
fn a_directory_that_takes_the_state_path_ahead_of_the_seal_s_lock_gains_no_lock_file_and_no_samples()
 {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    let (from, to) = (path.clone(), aside.clone());
    let re_point = move || {
        std::fs::rename(&from, &to).unwrap();
        super::owner_tests::private(&from);
        std::fs::write(from.join("cell-samples"), "another run's samples\n").unwrap();
    };
    super::measure::REACQUIRING.set(Some(Box::new(re_point)));
    let (sealing, digest) = published_admitted(&path, &claim, &mut None, Some(SAMPLES));
    let unreached = super::measure::REACQUIRING.take().is_some();
    assert!(
        !unreached,
        "premise: the path was re-pointed ahead of the lock"
    );
    assert!(
        sealing.is_none() && digest.is_none(),
        "the state path names another directory: {digest:?}"
    );
    let held = state::read(&path, "cell-samples").unwrap();
    assert_eq!(held.as_deref(), Some("another run's samples\n"));
    assert_eq!(
        entries(&path),
        ["cell-samples"],
        "the directory at the path gains no lock file"
    );
    assert_eq!(
        entries(&aside),
        ["bind.lock"],
        "the admitted directory holds its own lock file and no samples"
    );
    drop(OwnerLock::acquire(&aside).expect("the admitted directory's lock is released"));
}

#[test]
fn a_claim_keeps_the_admitted_directory_open_and_seals_in_no_directory_made_behind_its_removal() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join("state");
    super::owner_tests::private(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    let admitted = claim.dir();
    assert_eq!(admitted, identity_of(&path), "the admitted directory");
    let linked = std::fs::canonicalize(&path).unwrap();
    let mut removed = linked.clone().into_os_string();
    removed.push(" (deleted)");
    let removed = PathBuf::from(removed);
    let open_on = |place: &Path| {
        let numbered = std::fs::read_dir("/proc/thread-self/fd").unwrap();
        let of = |entry: io::Result<std::fs::DirEntry>| std::fs::read_link(entry.ok()?.path()).ok();
        (numbered.filter_map(of)).any(|link| link == place)
    };
    assert!(open_on(&linked), "a descriptor of the admitted directory");
    std::fs::remove_file(path.join("bind.lock")).unwrap();
    std::fs::remove_dir(&path).unwrap();
    assert!(
        open_on(&removed),
        "the claim keeps the removed directory, so its numbers are in use"
    );
    super::owner_tests::private(&path);
    assert_ne!(identity_of(&path), admitted, "a directory made behind it");
    let (sealing, digest) = published_admitted(&path, &claim, &mut None, Some(SAMPLES));
    assert!(
        sealing.is_none() && digest.is_none(),
        "the admitted directory is gone: {digest:?}"
    );
    let none: [&str; 0] = [];
    assert_eq!(entries(&path), none, "no lock file and no samples");
    drop(claim);
    assert!(!open_on(&removed), "the descriptor ends with the claim");
}

struct Bindless<'h> {
    binder: super::binding::Binder,
    behind: &'h dyn Fn(),
}

impl super::measure::Reads for Bindless<'_> {
    fn host(&self) -> &Host {
        self.binder.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(super::binding::Recorded, bool)>, String> {
        super::measure::Reads::held(&self.binder, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<super::binding::Resolved, String> {
        super::measure::Reads::resolved(&self.binder, serial)
    }
}

impl super::measure::Steps for Bindless<'_> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        super::measure::Steps::attached(&self.binder, kind)
    }

    fn state_dir(&self) -> &Path {
        super::measure::Steps::state_dir(&self.binder)
    }

    fn bind(
        &self,
        _: &str,
        _: &super::binding::Manifest,
        _: bool,
    ) -> Result<Option<super::binding::Recorded>, super::binding::Unbound> {
        unreachable!("a tenure binds no volume")
    }

    fn bound(
        &self,
        state: &Path,
        binding: &super::binding::Recorded,
        boot: &str,
        _: Option<super::owner::Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
        let start = |_: &super::binding::Recorded| Ok(crate::native::Environment::detached());
        let host = self.binder.host();
        let (lock, env) = super::device::unmarked(host, (state, boot), binding, marked, start)?;
        env.registered();
        (self.behind)();
        Ok((lock, env))
    }

    fn release(
        &self,
        _: &str,
        _: Option<&super::binding::Recorded>,
        _: super::measure::Left<'_>,
    ) -> Result<super::binding::Recorded, String> {
        unreachable!("a tenure releases no volume")
    }
}

fn bound_state(scratch: &Scratch) -> (PathBuf, Host, super::binding::Recorded, String) {
    let root = scratch.path();
    let path = root.join("state");
    super::owner_tests::private(&path);
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(&path));
    let (instance, boot) = mappings.pair();
    let host = made_host(&root.join("now"), instance, boot);
    let (binding, _) = mappings.standing(super::binding::Check::Current).unwrap();
    (path, host, binding, boot.to_owned())
}

#[test]
fn a_tenure_reads_and_writes_its_stop_mark_in_the_directory_its_lock_holds_behind_a_re_pointed_path()
 {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let root = scratch.path();
    let (path, host, binding, boot) = bound_state(&scratch);
    let aside = root.join("aside");
    let admitted = identity_of(&path);
    let theirs = Cell::new(None);
    let re_point = || {
        std::fs::rename(&path, &aside).unwrap();
        super::owner_tests::private(&path);
        std::fs::write(path.join("cell-unstopped"), &boot).unwrap();
        theirs.set(Some(identity_of(&path.join("cell-unstopped"))));
    };
    let binder = Bindless {
        binder: super::binding::Binder::new(host, path.clone()),
        behind: &re_point,
    };
    let shape = super::owner_tests::shape();
    let of = super::measure::Tenures {
        state: &path,
        admitted,
        binding: &binding,
        shape: &shape,
        scope: (super::sim::RUN, super::sim::CYCLE),
        limit_us: u64::MAX,
        boot: &boot,
        binder: &binder,
    };
    let (mut io, mut custody) = (None, None);
    let unstopped = |bench: &mut super::device::Bound<'_, '_>| bench.unstopped = true;
    let ended = super::measure::tenures(&of, &mut io, &mut custody, unstopped, |_| None);
    assert!(
        theirs.get().is_some(),
        "premise: the path was re-pointed behind the lock"
    );
    let held = aside.join("cell-unstopped");
    match &ended {
        Ok(((), Stopped::Unproven(_))) => {
            assert!(custody.is_some(), "the tenure's lock goes to custody");
            let written = std::fs::read(&held).ok();
            assert_eq!(written.as_deref(), Some(boot.as_bytes()), "the held one");
        }
        Err(refused) => {
            assert!(refused.why().starts_with("arena "), "{refused:?}");
            assert!(!refused.is_marked(), "{refused:?}");
            assert!(!held.exists(), "a tenure that drove nothing writes no mark");
            println!(
                "not run: the stop mark's write in the held directory, since the arena was refused: {}",
                refused.why()
            );
        }
        other => panic!("{other:?}"),
    }
    let stands = identity_of(&path.join("cell-unstopped"));
    assert_eq!(Some(stands), theirs.get(), "the other mark, by its inode");
    assert_eq!(entries(&path), ["cell-unstopped"], "the path's directory");
}

/// A tenure in another directory than the admitted one is refused ahead of its drive. A state path that names another directory, or that is a link, even one to the admitted directory, has the tenure refused ahead of its lock: the binder is not called, and the other directory keeps its one entry alone. `tenure_dir` refuses a lock that holds another directory, in the head form also where the lock's state path names the admitted one again. The case hands it such a lock itself, since the frame gives its binder the path of a descriptor of the admitted directory and a lock of the head form so holds that directory; in the start form the lock goes by the path that descriptor resolves to, and a directory that takes that path ahead of the lock file's open is the one it holds.
#[test]
fn a_tenure_whose_lock_holds_another_directory_than_the_admitted_one_is_refused_ahead_of_its_drive()
{
    let another =
        "state-directory: the tenure's owner lock holds another directory than the admitted one";
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let root = scratch.path();
    let (first, other) = (root.join("admitted"), root.join("other"));
    super::owner_tests::private(&first);
    let admitted = identity_of(&first);
    let (path, host, binding, boot) = bound_state(&scratch);
    let binder = Bindless {
        binder: super::binding::Binder::new(host, path.clone()),
        behind: &|| panic!("the binder took a lock"),
    };
    let shape = super::owner_tests::shape();
    let of = super::measure::Tenures {
        state: &path,
        admitted,
        binding: &binding,
        shape: &shape,
        scope: (super::sim::RUN, super::sim::CYCLE),
        limit_us: u64::MAX,
        boot: &boot,
        binder: &binder,
    };
    let (mut io, mut custody) = (None, None);
    let driven = Cell::new(false);
    let drive = |_: &mut super::device::Bound<'_, '_>| driven.set(true);
    let ended = super::measure::tenures(&of, &mut io, &mut custody, drive, |_| None);
    let refused = ended.expect_err("a tenure in another directory than the admitted one");
    assert_eq!(refused, Untenured::refused(another.to_owned()));
    assert!(!driven.get() && custody.is_none());
    assert_eq!(entries(&path), ["mappings"], "no mark and no lock file");
    let linked = root.join("linked");
    symlink(&first, &linked).unwrap();
    let of = super::measure::Tenures {
        state: &linked,
        ..of
    };
    let ended = super::measure::tenures(&of, &mut io, &mut custody, drive, |_| None);
    let link = Untenured::refused("state-directory NotADirectory".to_owned());
    assert_eq!(ended.unwrap_err(), link, "a link to the admitted one");
    assert!(!driven.get() && custody.is_none());

    let lock = OwnerLock::acquire(&path).expect("the refused tenure holds no lock");
    std::fs::rename(&path, &other).unwrap();
    std::fs::rename(&first, &path).unwrap();
    let held = super::measure::tenure_dir(&lock, &path, admitted);
    let by_path = "the start form compares the directory at the lock's state path";
    match include_str!("binding.rs") != include_str!("binding_start.rs") {
        true => assert_eq!(held, Err(another.to_owned())),
        false => assert_eq!(held, Ok(path), "{by_path}"),
    }
}

#[test]
fn the_judge_reads_the_sealed_copy_of_the_published_samples_whatever_stands_at_their_name() {
    use super::binding::{RecordStep, Scripted};
    use super::measure::published_pinned;
    use std::io::Write;
    let quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let inputs = inputs(&state);
    let claimed_under = |lock: OwnerLock| Claim::of(&lock).unwrap();
    let claim = claimed_under(OwnerLock::acquire(&state).unwrap());
    let stored = |dir: &Path| state::read(dir, "cell-samples").unwrap();

    let (sealing, copy) = published_pinned(&state, &claim, &mut None, Some(SAMPLES.to_owned()));
    let copy = copy.expect("the published samples' copy");
    assert!(sealing.is_some(), "the lock taken again seals");
    assert_eq!(copy.sha256(), sha256_of(SAMPLES.as_bytes()));
    assert_eq!(stored(&state).as_deref(), Some(SAMPLES));

    let named = state.join("cell-samples");
    std::fs::write(&named, b"written in place behind the publication").unwrap();
    assert_eq!(std::fs::read(copy.path()).unwrap(), SAMPLES.as_bytes());
    std::fs::write(state.join("side"), b"renamed over the samples' name").unwrap();
    std::fs::rename(state.join("side"), &named).unwrap();
    assert_eq!(std::fs::read(copy.path()).unwrap(), SAMPLES.as_bytes());
    let written = (std::fs::OpenOptions::new().write(true).open(copy.path()))
        .and_then(|mut copy| copy.write_all(b"over the copy"));
    assert!(written.is_err(), "the copy admits no write");
    let read = File::open(copy.path()).unwrap();
    let hashed = sha256_through(&read).unwrap();
    assert_eq!(hashed, copy.sha256(), "the digest the record states");

    let seen = scratch.path().join("seen");
    let copied = format!(
        "while [ $# -gt 1 ]; do [ \"$1\" = --samples ] && cat \"$2\" > {}; shift; done",
        shell_word(&seen)
    );
    stand_in(&inputs, &copied);
    drop(sealing);
    drop(quiet);
    let handed = copy.path();
    let limit: super::tools::Clock<'_> = (&mut clock(), u64::MAX);
    let lines = super::tools::judged((&inputs, &sh()), "made", &handed, limit);
    assert_eq!(lines, Ok(Vec::new()));
    let judged = std::fs::read(&seen).ok();
    assert_eq!(
        judged.as_deref(),
        Some(SAMPLES.as_bytes()),
        "the judge's bytes"
    );
    let _quiet = super::binding::spawn_quiet();

    std::fs::remove_file(&named).unwrap();
    let claim = claimed_under(OwnerLock::acquire(&state).unwrap());
    let unpublished = Some("the samples file was not published".to_owned());
    let (sealing, copy) = published_pinned(&state, &claim, &mut None, None);
    assert!(sealing.is_some(), "a cut run seals");
    assert_eq!(copy.err(), unpublished, "a cut run has no copy");
    drop(sealing);
    let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let publish = || published_pinned(&state, &claim, &mut None, Some(SAMPLES.to_owned()));
    let ((sealing, copy), reached) =
        super::owner_tests::scripted(vec![failed], Box::new(|_| {}), publish);
    assert!(reached.contains(&(failed.0, Some(failed.1))), "{reached:?}");
    assert!(sealing.is_some(), "an unsynced publication keeps its lock");
    assert_eq!(copy.err(), unpublished, "and has no copy");
    assert_eq!(stored(&state), None, "and no samples file");
    drop(sealing);
    let absent = scratch.path().join("absent");
    let (sealing, copy) = published_pinned(&absent, &claim, &mut None, Some(SAMPLES.to_owned()));
    assert!(sealing.is_none(), "an unlocked seal");
    assert_eq!(copy.err(), unpublished, "an unlocked seal has no copy");
}

#[test]
fn the_stop_mark_behind_an_unproven_stop_is_written_in_the_directory_the_custody_lock_holds() {
    use super::measure::{published_pinned, sealing_inputs, stopped_in};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let root = scratch.path();
    let (path, aside, moved) = (root.join("state"), root.join("aside"), root.join("moved"));
    super::owner_tests::private(&path);
    let inputs = inputs(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    std::fs::rename(&path, &aside).unwrap();
    super::owner_tests::private(&path);
    let mut custody = Some(OwnerLock::acquire(&path).unwrap());
    let (sealing, copy) = published_pinned(&path, &claim, &mut custody, Some(SAMPLES.to_owned()));
    assert!(
        sealing.is_none() && copy.is_err() && custody.is_some(),
        "the custody lock holds another directory than the admitted one"
    );
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    assert_eq!(
        sealed_in.state, inputs.state,
        "an unlocked seal's directory"
    );
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    if head {
        std::fs::rename(&path, &moved).unwrap();
        super::owner_tests::private(&path);
    }
    let driven = if head { &moved } else { &path };
    let stopped = stopped_in(custody.as_ref(), &sealed_in.state);
    let boot = super::binding::BOOT;
    let unpaused = || panic!("the mark's write paused");
    mark_written(&stopped, || Some(boot.to_owned()), unpaused);
    let written = std::fs::read(driven.join("cell-unstopped")).ok();
    assert_eq!(written.as_deref(), Some(boot.as_bytes()), "the driven one");
    assert!(!aside.join("cell-unstopped").exists(), "the admitted one");
    if head {
        let none: [&str; 0] = [];
        assert_eq!(entries(&path), none, "the directory at the path");
    }
    drop(custody);
    assert_eq!(stopped_in(None, &sealed_in.state), sealed_in.state);
}

#[test]
fn a_tenure_s_early_mark_its_cleanup_and_its_stop_mark_stay_in_the_directory_its_lock_holds() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (path, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
    super::owner_tests::private(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let admitted = state_of(&lock).unwrap();
    let held = super::measure::tenure_dir(&lock, &path, admitted).unwrap();
    std::fs::rename(&path, &aside).unwrap();
    super::owner_tests::private(&path);
    let boot = super::binding::BOOT;
    let marker = aside.join("cell-unstopped");
    let none: [&str; 0] = [];

    assert_eq!(custody_begun(&held, boot, true), Ok(()));
    let early = std::fs::read(&marker).ok();
    assert_eq!(early.as_deref(), Some(boot.as_bytes()), "the early mark");
    assert_eq!(entries(&path), none, "the directory at the path");
    let clean: Result<(u8, Stopped), Untenured> = Ok((7, Stopped::Clean));
    assert_eq!(closed(&held, boot, true, (None, clean.clone())), clean);
    assert!(!marker.exists(), "a clean end removes the early mark");
    assert_eq!(entries(&path), none, "the directory at the path");

    let unproven = || -> Result<(u8, Stopped), Untenured> {
        let why = "a driver's stop is unproven".to_owned();
        Ok((7, Stopped::Unproven(why)))
    };
    assert_eq!(closed(&held, boot, false, (None, unproven())), unproven());
    let stopped = std::fs::read(&marker).ok();
    assert_eq!(stopped.as_deref(), Some(boot.as_bytes()), "the stop mark");
    assert_eq!(entries(&path), none, "the directory at the path");
    drop(lock);
}

const THEIR_CUT: &str = "the other command's cut";

fn sealed_by_another_command(inputs: &Inputs, serial: &str) {
    use super::measure::sealing_inputs;
    let probe = |_: &OwnerLock| {
        let serial = serial.to_owned();
        Ok(Device {
            serial,
            ..device(inputs, Binding::Bind)
        })
    };
    let user = owner(&inputs.state);
    let Admitted { device, lock, left } = admit_by(&inputs.base(), user, probe, claimed).unwrap();
    assert_eq!(left, None, "the other command's claim");
    begun(&super::binding::held_state(&lock), &device, left).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    let samples = Some("the other command's samples\n");
    let (sealing, digest) = published_admitted(&inputs.state, &claim, &mut None, samples);
    assert!(sealing.is_some() && digest.is_some(), "it publishes");
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let cut = Err(THEIR_CUT.to_owned());
    let end = ended((inputs, "ebs"), cut, released(), unjudged, provenance());
    let sealed_in = sealing_inputs(inputs, sealing.as_ref());
    assert_eq!(finished(&sealed_in, end, true, &mut Vec::new()), 1);
}

fn kept_in(dir: &Path, names: &[&str]) -> Vec<((u64, u64), Vec<u8>)> {
    let kept = |name: &&str| {
        let named = dir.join(name);
        (identity_of(&named), std::fs::read(&named).unwrap())
    };
    names.iter().map(kept).collect()
}

#[test]
fn a_cut_measure_seals_unlocked_where_another_run_claimed_its_directory_behind_its_admission_lock()
{
    use super::measure::{claimed_by, resealed, sealing_inputs};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join("state");
    super::owner_tests::private(&path);
    let inputs = inputs(&path);
    let user = owner(&path);
    let other = identity(&inputs.base(), "vol0abd", "nvme1n1");
    let unsynced = |state: &Path, line: &str| {
        let failed = |_: &Path| Err(io::Error::from_raw_os_error(libc::EIO));
        claimed_by(state, line, super::ledger::linked, failed)
    };
    let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
    let Admitted { device, lock, left } = admit_by(&inputs.base(), user, fresh, unsynced).unwrap();
    let (cut, standing) = begun(&super::binding::held_state(&lock), &device, left).unwrap_err();
    let unproven = cut.starts_with("identity-unsynced: ") && cut.contains("removal is unproven");
    assert!(unproven, "{cut}");
    let mark = path.join("cell-identity.tmp");
    assert_eq!(
        entries(&path),
        ["bind.lock", "cell-identity.tmp"],
        "premise"
    );
    let links = std::fs::metadata(&mark).unwrap().nlink();
    assert_eq!(links, 1, "premise: the mark of an unlinked identity");
    let claim = Claim::of(&lock).unwrap();
    let saved = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs.clone()
    };
    drop(lock);

    sealed_by_another_command(&inputs, "vol0abd");
    let theirs = ["cell-identity", "cell-record", "cell-samples"];
    let kept = kept_in(&path, &theirs);
    assert_eq!(
        kept[0].1,
        other.as_bytes(),
        "premise: the other run's claim"
    );
    assert!(!mark.exists(), "premise: its admission removed the mark");

    let sealing = resealed(&saved.state, &claim, &mut None);
    assert!(sealing.is_none(), "another run claimed the directory");
    let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
    let unreleased = handed_back(standing, |_| panic!("a release ran"));
    let end = ended(
        (&saved, "ebs"),
        Err(cut),
        unreleased,
        unjudged,
        provenance(),
    );
    let sealed_in = sealing_inputs(&saved, sealing.as_ref());
    let mut out = Vec::new();
    assert_eq!(finished(&sealed_in, end, sealing.is_some(), &mut out), 1);
    let printed = String::from_utf8(out).unwrap();
    assert!(
        printed.contains("\nRECORD ") && printed.contains("\"unsynced\":"),
        "{printed}"
    );
    assert_eq!(kept_in(&path, &theirs), kept, "the other run's entries");
    drop(OwnerLock::acquire(&path).expect("the lock of the comparison is released"));
}

type Parting = fn(&Device, OwnerLock, &Inputs, &Path) -> (String, Standing);

fn parted_late(device: &Device, lock: OwnerLock, _: &Inputs, _: &Path) -> (String, Standing) {
    super::measure::timely(&mut || Some(20), 20, device, lock).unwrap_err()
}

fn parted_unapproved(device: &Device, lock: OwnerLock, _: &Inputs, _: &Path) -> (String, Standing) {
    let unread = Err("unread".to_owned());
    let refused = super::measure::approved(&unread, device.step).map(drop);
    drop(lock);
    refused.unwrap_err()
}

fn parted_unbound(
    device: &Device,
    lock: OwnerLock,
    inputs: &Inputs,
    root: &Path,
) -> (String, Standing) {
    use super::binding::{BOOT, Binder, INSTANCE};
    let binder = Binder::new(made_host(root, INSTANCE, BOOT), inputs.state.clone());
    let manifest = Record::sample().manifest();
    let mut now = || Some(0);
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    super::measure::bind(device, &manifest, &binder, lock, clock, &inputs.base()).unwrap_err()
}

#[test]
fn a_claim_stands_no_longer_where_another_file_takes_the_identity_s_name_alone() {
    use super::measure::resealed;
    let _quiet = super::binding::spawn_quiet();
    for replaced in [false, true] {
        let scratch = Scratch::new();
        let path = scratch.path().join("state");
        super::owner_tests::private(&path);
        let inputs = inputs(&path);
        let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
        let Admitted { device, lock, left } =
            admit_by(&inputs.base(), owner(&path), fresh, claimed).unwrap();
        begun(&super::binding::held_state(&lock), &device, left).unwrap();
        let claim = Claim::of(&lock).unwrap();
        let named = path.join("cell-identity");
        let line = std::fs::read(&named).unwrap();
        let before = entries(&path);
        if replaced {
            std::fs::write(path.join("aside"), &line).unwrap();
            std::fs::rename(path.join("aside"), &named).unwrap();
        }
        assert_eq!(entries(&path), before, "premise: the same names");
        assert_eq!(
            std::fs::read(&named).unwrap(),
            line,
            "premise: the same bytes"
        );
        let mut custody = Some(lock);
        let sealing = resealed(&inputs.state, &claim, &mut custody);
        let row = format!("replaced {replaced}, under the custody lock");
        assert_eq!(sealing.is_some(), !replaced, "{row}");
        assert_eq!(
            custody.is_some(),
            replaced,
            "{row}: the lock stays with the caller"
        );
        drop((sealing, custody));
        let sealing = resealed(&inputs.state, &claim, &mut None);
        assert_eq!(
            sealing.is_some(),
            !replaced,
            "replaced {replaced}, with no custody lock"
        );
        drop(sealing);
        drop(OwnerLock::acquire(&path).expect("a lock that seals nothing is released"));
    }
}

#[test]
fn a_measure_refused_behind_its_admission_seals_unlocked_where_another_command_sealed_in_between() {
    use super::measure::{resealed, sealing_inputs};
    let _quiet = super::binding::spawn_quiet();
    let partings: [(&str, Parting); 3] = [
        ("the limit", parted_late),
        ("the manifest", parted_unapproved),
        ("the bind", parted_unbound),
    ];
    let gaps: [(&str, Option<(&str, bool)>); 3] = [
        ("no other command", None),
        ("a command of the same line", Some(("vol0abc", false))),
        (
            "another line in the emptied directory",
            Some(("vol0abd", true)),
        ),
    ];
    let theirs = ["cell-identity", "cell-record", "cell-samples"];
    for (site, parting) in partings {
        for (gap, other) in gaps {
            let scratch = Scratch::new();
            let path = scratch.path().join("state");
            super::owner_tests::private(&path);
            let inputs = inputs(&path);
            let fresh = |_: &OwnerLock| Ok(device(&inputs, Binding::Bind));
            let Admitted { device, lock, left } =
                admit_by(&inputs.base(), owner(&path), fresh, claimed).unwrap();
            begun(&super::binding::held_state(&lock), &device, left).unwrap();
            let claim = Claim::of(&lock).unwrap();
            let (why, standing) = parting(&device, lock, &inputs, scratch.path());
            let free = OwnerLock::acquire(&path).is_ok();
            assert!(free, "{site}: premise: the admission lock is released");
            let kept = other.map(|(serial, emptied)| {
                if emptied {
                    std::fs::remove_file(path.join("cell-identity")).unwrap();
                }
                sealed_by_another_command(&inputs, serial);
                kept_in(&path, &theirs)
            });

            let sealing = resealed(&inputs.state, &claim, &mut None);
            assert_eq!(sealing.is_some(), kept.is_none(), "{site}, {gap}");
            let unjudged = || -> Result<Vec<String>, Unjudged> { panic!("the judge started") };
            let unreleased = handed_back(standing, |_| panic!("a release ran"));
            let cut = Err(why.clone());
            let end = ended((&inputs, "ebs"), cut, unreleased, unjudged, provenance());
            let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
            let mut out = Vec::new();
            let exit = finished(&sealed_in, end, sealing.is_some(), &mut out);
            assert_eq!(exit, 1, "{site}, {gap}");
            let record = std::fs::read_to_string(path.join("cell-record")).unwrap();
            match kept {
                Some(kept) => {
                    assert_eq!(kept_in(&path, &theirs), kept, "{site}, {gap}");
                    assert!(record.contains(THEIR_CUT), "{site}, {gap}: {record}");
                }
                None => assert!(record.contains(&why), "{site}, {gap}: {record}"),
            }
        }
    }
}

#[test]
fn a_sync_error_behind_a_completed_unlink_reads_left_whatever_it_carries() {
    let errno = io::Error::from_raw_os_error;
    let another = || state::another(Path::new("state"), "cell-identity");
    assert!(state::replaced(&another()), "premise");
    let mut syncs = vec![Err(another()), Err(errno(libc::EIO))];
    let synced = claim_kind(Ok(()), || syncs.pop().expect("two syncs"), || Ok(()));
    let Err(Unclaimed::Left(why)) = &synced else {
        panic!("{synced:?}");
    };
    assert!(why.contains("its removal is unproven"), "{why}");
    assert!(syncs.is_empty(), "both syncs ran");

    let mut syncs = vec![Err(errno(libc::EIO))];
    let unlinked = claim_kind(Ok(()), || syncs.pop().expect("one sync"), || Err(another()));
    let stands = "another entry stands at its name";
    assert!(
        matches!(&unlinked, Err(Unclaimed::Refused(why)) if why.contains(stands)),
        "{unlinked:?}"
    );
}

#[test]
fn a_refused_sealed_copy_publishes_no_samples_and_names_its_error_s_kind() {
    use super::measure::{guarded, published_pinned_by};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let path = scratch.path().join("state");
    super::owner_tests::private(&path);
    let lock = OwnerLock::acquire(&path).unwrap();
    let claim = Claim::of(&lock).unwrap();
    drop(lock);
    let refused = |_: String| Err(io::Error::from_raw_os_error(libc::ENOMEM));
    let samples = Some(SAMPLES.to_owned());
    let (sealing, copy) = published_pinned_by(&path, &claim, &mut None, samples, refused);
    assert!(sealing.is_some(), "the record keeps its lock");
    let why = copy.err().expect("a refused copy");
    assert_eq!(
        why,
        "the samples file was not published: its sealed copy: OutOfMemory"
    );
    assert_eq!(entries(&path), ["bind.lock"], "no publication was tried");
    let unstarted = || -> Result<Vec<String>, String> { panic!("the judge started") };
    let unjudged = guarded(Err(why.clone()), unstarted, &mut || Some(0), 10);
    assert_eq!(unjudged, Err(Unjudged { why, late: false }));
}

#[test]
fn the_admission_takes_the_same_volume_under_another_node_and_refuses_another_volume_run_cycle_or_size()
 {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), inputs(scratch.path()).base());
    let stood = identity(&base, "vol0abc", "nvme1n1");
    assert_eq!(admitted(dir, &stood, Binding::Bind), Ok(()));
    let moved = identity(&base, "vol0abc", "nvme0n1");
    assert_eq!(
        admitted(dir, &moved, Binding::Bind),
        Ok(()),
        "the volume's node moved over a reboot"
    );
    let recorded = state::read(dir, "cell-identity").unwrap();
    assert_eq!(
        recorded.as_deref(),
        Some(stood.as_str()),
        "the recorded name stays"
    );
    let another = Err(Unclaimed::Refused(
        "the state directory is of another run, cycle, size or device".to_owned(),
    ));
    let other = identity(&base, "vol0abd", "nvme1n1");
    assert_eq!(
        admitted(dir, &other, Binding::Bind),
        another,
        "another volume under the recorded node's name"
    );
    let (mut run, mut cycle, mut size) = (base.clone(), base.clone(), base.clone());
    run.run.push('x');
    cycle.cycle += 1;
    size.bytes += 4096;
    for (changed, what) in [(run, "run"), (cycle, "cycle"), (size, "size")] {
        let line = identity(&changed, "vol0abc", "nvme0n1");
        assert_eq!(admitted(dir, &line, Binding::Bind), another, "{what}");
    }
    assert_eq!(recorded, state::read(dir, "cell-identity").unwrap());
    assert_eq!(entries(dir), ["cell-identity"]);
}
