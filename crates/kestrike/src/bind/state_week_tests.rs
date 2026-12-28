//! An ordinary week of a state directory, over the binder, the attachment's records and the mark of the boot.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::authority_tests::{Placement, Setup, fresh_records, hold_path, marker_path};
use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{LATER_BOOT, new_binder, observed, put_back, request};
use super::fixture::{BDF, BOOT, FakeKernel, FakeMetadata, Fixture};
use super::lock::OwnerLock;
use crate::soak::week::{Ballast, week};

fn say(what: &str, at: &str, text: impl std::fmt::Display) {
    println!("ROW|{what}|{at}|{}", text.to_string().replace('\n', " // "));
}

fn driver(fixture: &Fixture) -> String {
    let (driver, by) = observed(fixture, BDF);
    format!("device on {driver:?}, override {by:?}")
}

fn bind(fixture: &Fixture, binder: &Binder<FakeKernel>, earlier: bool) -> String {
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let asked = request(true, false, &metadata, &manifest, &[]);
    let ended = match earlier {
        true => binder
            .bind_earlier(&asked)
            .0
            .map(|(boot, _)| format!("bound over boot {boot}")),
        false => binder.bind(&asked).map(|_| "bound".to_owned()),
    };
    told(fixture, binder, ended)
}

fn told(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    ended: Result<String, BindError>,
) -> String {
    let record = fs::read_to_string(mappings_path(&binder.state_dir)).ok();
    let boot = record.as_deref().map(|text| {
        let boot = text.lines().find_map(|line| line.strip_prefix("boot="));
        boot.unwrap_or("no boot line").to_owned()
    });
    let ended = ended.unwrap_or_else(|error| format!("REFUSED {error}"));
    format!("{ended} [{}; record of boot {boot:?}]", driver(fixture))
}

fn release(fixture: &Fixture, binder: &Binder<FakeKernel>) -> String {
    let ended = binder.release_found(&[]).0;
    let ended =
        ended.map(|found| found.map_or("nothing to release".to_owned(), |to| format!("{to:?}")));
    told(fixture, binder, ended)
}

fn boot(fixture: &Fixture, id: &str) {
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{id}\n"));
}

const THIRD_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000003";

/// A reboot gives the device back to its kernel driver and keeps the directory.
fn reboot(fixture: &Fixture, binder: &Binder<FakeKernel>, id: &str) {
    let path = mappings_path(&binder.state_dir);
    let standing = fs::read(&path).ok();
    let running = fs::read_to_string(binder.host.proc.join("sys/kernel/random/boot_id")).unwrap();
    // The fixture's one road back to the kernel driver is a release of a record of the running boot.
    if observed(fixture, BDF).0.as_deref() == Some("vfio-pci") {
        let record = BOUND.with_borrow(|bound| bound.clone().expect("premise: a bind was noted"));
        assert!(
            String::from_utf8_lossy(&record).contains(running.trim()),
            "premise: the noted record is of the running boot"
        );
        put_back(binder, &record);
        binder.release(&[]).expect("premise: the devices back");
    }
    match standing {
        Some(bytes) => put_back(binder, &bytes),
        None => {
            let _ = fs::remove_file(&path);
        }
    }
    boot(fixture, id);
}

thread_local! {
    static BOUND: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
}

fn note(binder: &Binder<FakeKernel>) -> Vec<u8> {
    let record = fs::read(mappings_path(&binder.state_dir)).unwrap();
    BOUND.set(Some(record.clone()));
    record
}

/// A copy of the directory from before the bind of this boot is put back while the device is bound.
#[test]
fn week_binder_put_back() {
    let what = "binder, a copy from ahead of the first bind put back in the same boot";
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    say(what, "bind", bind(&fixture, &binder, false));
    note(&binder);
    fs::remove_file(mappings_path(&binder.state_dir)).unwrap();
    // On a host the controller's names leave the kernel's class with the driver; the fixture keeps them.
    fs::remove_dir_all(fixture.host.sys.join("class/nvme/nvme1")).unwrap();
    say(
        what,
        "bind, the record gone and the controller's names with its driver",
        bind(&fixture, &binder, false),
    );

    let what =
        "binder, a copy from ahead of the first bind put back in the same boot, the names kept";
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    say(what, "bind", bind(&fixture, &binder, false));
    note(&binder);
    fs::remove_file(mappings_path(&binder.state_dir)).unwrap();
    say(
        what,
        "bind, the record gone",
        bind(&fixture, &binder, false),
    );
    say(
        what,
        "bind --earlier-boot, the record gone",
        bind(&fixture, &binder, true),
    );
    say(what, "release, the record gone", release(&fixture, &binder));
    reboot(&fixture, &binder, LATER_BOOT);
    say(
        what,
        "bind --earlier-boot behind a reboot",
        bind(&fixture, &binder, true),
    );
    say(what, "bind behind a reboot", bind(&fixture, &binder, false));

    let what =
        "binder, yesterday's copy, of an earlier boot, put back while this boot's bind stands";
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    say(what, "bind", bind(&fixture, &binder, false));
    let yesterday = note(&binder);
    reboot(&fixture, &binder, LATER_BOOT);
    say(
        what,
        "bind --earlier-boot at the boot",
        bind(&fixture, &binder, true),
    );
    let today = note(&binder);
    put_back(&binder, &yesterday);
    say(what, "bind --earlier-boot", bind(&fixture, &binder, true));
    say(what, "bind", bind(&fixture, &binder, false));
    say(what, "release", release(&fixture, &binder));
    put_back(&binder, &today);
    say(
        what,
        "release, the last copy put back",
        release(&fixture, &binder),
    );
    put_back(&binder, &today);
    say(
        what,
        "release once more, the released record put back",
        release(&fixture, &binder),
    );
    say(what, "bind", bind(&fixture, &binder, false));
    note(&binder);
    put_back(&binder, &yesterday);
    reboot(&fixture, &binder, THIRD_BOOT);
    say(
        what,
        "bind --earlier-boot behind a reboot, yesterday's copy put back",
        bind(&fixture, &binder, true),
    );

    let what = "binder, a copy of this boot put back behind its release";
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    say(what, "bind", bind(&fixture, &binder, false));
    let copy = note(&binder);
    say(what, "release", release(&fixture, &binder));
    put_back(&binder, &copy);
    say(
        what,
        "bind, the copy put back",
        bind(&fixture, &binder, false),
    );
    let writes = binder.kernel.writes.borrow().len();
    say(
        what,
        "release, the copy put back",
        release(&fixture, &binder),
    );
    let made: Vec<_> = binder.kernel.writes.borrow()[writes..].to_vec();
    say(
        what,
        "the driver writes of that release",
        format!("{made:?}"),
    );
    say(what, "bind", bind(&fixture, &binder, false));
    let _ = BOOT;
}

/// The binder's record where the file system gives no room, or takes no write, at each step of its writes, and
/// the same command once the cause is gone.
#[test]
fn week_binder_full() {
    use super::record_step::{RecordStep, Scripted, scripted_run};
    let steps = [
        (RecordStep::Create, libc::ENOSPC, [1, 2, 0]),
        (RecordStep::Write, libc::ENOSPC, [1, 2, 0]),
        (RecordStep::FileSync, libc::ENOSPC, [1, 2, 0]),
        (RecordStep::Link, libc::ENOSPC, [1, 2, 0]),
        (RecordStep::Rename, libc::ENOSPC, [1, 2, 0]),
        (RecordStep::DirectorySync, libc::EIO, [1, 2, 1]),
        (RecordStep::Create, libc::EROFS, [1, 2, 0]),
        (RecordStep::Unlink, libc::EROFS, [0, 0, 1]),
    ];
    for (step, errno, times) in steps {
        let what = format!(
            "binder, {step:?} fails with {}",
            std::io::Error::from_raw_os_error(errno)
        );
        let failing = |times: usize, body: &mut dyn FnMut() -> String| {
            // Every step of that kind fails, as on a file system that stays full through the run.
            let script = vec![(step, Scripted::Errno(errno)); times];
            scripted_run(&script, |_| {}, body).0
        };
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        say(
            &what,
            "first bind",
            failing(times[0], &mut || bind(&fixture, &binder, false)),
        );
        say(
            &what,
            "first bind, the cause gone",
            bind(&fixture, &binder, false),
        );
        if fs::read(mappings_path(&binder.state_dir)).is_err() {
            continue;
        }
        note(&binder);
        reboot(&fixture, &binder, LATER_BOOT);
        say(
            &what,
            "bind --earlier-boot",
            failing(times[1], &mut || bind(&fixture, &binder, true)),
        );
        say(
            &what,
            "bind --earlier-boot, the cause gone",
            bind(&fixture, &binder, true),
        );
        note(&binder);
        say(
            &what,
            "release",
            failing(times[2], &mut || release(&fixture, &binder)),
        );
        say(&what, "release, the cause gone", release(&fixture, &binder));
    }
}
fn private(path: &Path, bytes: &[u8]) {
    let _ = fs::remove_file(path);
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn tree(state: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let entries = fs::read_dir(state).unwrap();
    let files = entries.map(|entry| {
        let path = entry.unwrap().path();
        let bytes = fs::read(&path).unwrap();
        (path, bytes)
    });
    files.collect()
}

fn put_tree(state: &Path, files: &[(PathBuf, Vec<u8>)]) {
    for (path, _) in tree(state) {
        fs::remove_file(path).unwrap();
    }
    for (path, bytes) in files {
        private(path, bytes);
    }
}

/// What a start reads of the three files that stand to refuse it: the refused attachment's record, the
/// unconfirmed attachment's hold and the mark of the boot.
fn stops(setup: &mut Setup) -> String {
    use crate::failover::restart::LocalSource;
    use crate::failover::single_reach::HoldSource;
    setup.relock();
    let own = super::authority_tests::seeded_record();
    let local = setup.lock.local().map(|_| "admits");
    let attach = setup
        .lock
        .prepare_authority(setup.host(), &Placement)
        .map(|_| "admits");
    let held = setup.lock.held(&own);
    let boot = setup.lock.admit_boot(Some(BOOT));
    format!(
        "restart's local record {local:?}; attach {attach:?}; hold stands {held:?}; mark of the boot {boot:?}"
    )
}

/// Each of the three files damaged, and the directory put back to its state from ahead of it.
#[test]
fn week_stops() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::single_reach::HoldRecords;
    let own = super::authority_tests::seeded_record();
    for which in [
        "authority-refused",
        "authority-unconfirmed",
        "cell-unstopped",
    ] {
        let mut setup = Setup::new();
        let copy = tree(&setup.state);
        say(which, "none stands", stops(&mut setup));
        let path = match which {
            "authority-refused" => {
                fresh_records(&setup).retain_refusal(&own).unwrap();
                marker_path(&setup, &own)
            }
            "authority-unconfirmed" => {
                fresh_records(&setup).hold(&own).unwrap();
                hold_path(&setup, &own)
            }
            _ => {
                setup.lock.lay_boot_mark(BOOT).unwrap();
                setup.state.join("cell-unstopped")
            }
        };
        let whole = fs::read(&path).unwrap();
        say(which, "it stands", stops(&mut setup));
        private(&path, b"");
        say(which, "empty", stops(&mut setup));
        private(&path, &whole[..whole.len() / 2]);
        say(which, "cut", stops(&mut setup));
        private(&path, &whole);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        say(which, "mode 0000", stops(&mut setup));
        private(&path, &whole);
        say(which, "whole again", stops(&mut setup));
        put_tree(&setup.state, &copy);
        say(
            which,
            "the directory put back to its state from ahead of it",
            stops(&mut setup),
        );
    }
    let mut setup = Setup::new();
    setup.lock.lay_boot_mark(BOOT).unwrap();
    let copy = tree(&setup.state);
    let mark = setup.state.join("cell-unstopped");
    private(&mark, LATER_BOOT.as_bytes());
    say(
        "cell-unstopped",
        "a mark of another boot",
        stops(&mut setup),
    );
    say(
        "cell-unstopped",
        "behind that start",
        format!("the mark stands: {}", mark.exists()),
    );
    put_tree(&setup.state, &copy);
    say(
        "cell-unstopped",
        "a copy with this boot's mark put back behind a proven stop",
        stops(&mut setup),
    );
    let _ = OwnerLock::vacant(&setup.state);
}

/// The attachment's record files, the refusal and the hold written over a full and a read-only file system.
#[test]
fn week_authority_full() {
    use crate::failover::fresh::LocalRecords;
    use crate::failover::fresh::tests::holder;
    use crate::failover::single_reach::{HoldRecords, HoldSource};
    let Some(root) = week() else { return };
    let own = super::authority_tests::seeded_record();
    for (at, cause) in ["0 blocks free", "read-only"].into_iter().enumerate() {
        let what = format!("attachment's records, {cause}");
        let setup = Setup::new();
        let mut held = None;
        match at {
            0 => held = Some(Ballast::leaving(&root, 0)),
            _ if cause == "read-only" => {}
            _ => unreachable!(),
        }
        let each = |word: &str| {
            let mut records = fresh_records(&setup);
            let persisted = records.persist(&holder(), 0, own.pair().key).map(|_| ());
            say(
                &what,
                &format!("{word}: the fresh path's write of authority"),
                format!("{persisted:?}"),
            );
            let hold = records.hold(&own);
            say(
                &what,
                &format!("{word}: the hold's write"),
                format!("{hold:?}"),
            );
            let released = setup.lock.release_held(&own);
            say(
                &what,
                &format!("{word}: the hold's removal"),
                format!("{released:?}"),
            );
            let laid = setup.lock.lay_boot_mark(BOOT);
            say(
                &what,
                &format!("{word}: the lay of the boot's mark"),
                format!("{:?}", laid.as_ref().map(|_| ())),
            );
            if let Ok(mark) = laid {
                let lifted = setup.lock.lift_boot_mark(mark);
                say(&what, &format!("{word}: its lift"), format!("{lifted:?}"));
            }
        };
        match at {
            0 => {
                each("full");
                drop(held.take());
                each("room again");
                let _full = Ballast::leaving(&root, 0);
                let refused = fresh_records(&setup).retain_refusal(&own);
                say(
                    &what,
                    "full: the refusal's retention",
                    format!("{refused:?}"),
                );
                say(
                    &what,
                    "full: the local record behind it",
                    format!("stands: {}", setup.state.join("authority").exists()),
                );
            }
            _ => {
                // The owner lock holds `bind.lock` open for writing, so the mount is made read-only by a
                // second mount of the directory alone where the kernel takes it.
                say(
                    &what,
                    "the lock held",
                    "a remount is refused while the owner lock is held; the steps are scripted in the crate's cases",
                );
            }
        }
    }
}

/// The binder's directory under another name, and its modes changed and set back.
#[test]
fn week_binder_moved_and_modes() {
    let what = "binder, the directory renamed";
    let fixture = Fixture::new(4096);
    let mut binder = new_binder(&fixture);
    say(what, "bind", bind(&fixture, &binder, false));
    note(&binder);
    let old = binder.state_dir.clone();
    let new = old.with_file_name("moved");
    fs::rename(&old, &new).unwrap();
    say(what, "release at the old path", release(&fixture, &binder));
    binder.state_dir = new.clone();
    say(what, "bind at the new path", bind(&fixture, &binder, false));
    reboot(&fixture, &binder, LATER_BOOT);
    say(
        what,
        "bind --earlier-boot at the new path behind a reboot",
        bind(&fixture, &binder, true),
    );
    say(what, "release at the new path", release(&fixture, &binder));

    for (name, mode) in [
        ("", 0o755),
        ("", 0o777),
        ("mappings", 0o600),
        ("mappings", 0o666),
        ("mappings", 0),
        ("bind.lock", 0o644),
        ("bind.lock", 0),
    ] {
        let what = format!("binder, mode of {name:?} to {mode:04o}");
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        bind(&fixture, &binder, false);
        note(&binder);
        reboot(&fixture, &binder, LATER_BOOT);
        let path = if name.is_empty() {
            binder.state_dir.clone()
        } else {
            binder.state_dir.join(name)
        };
        let before = fs::metadata(&path).unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        say(&what, "bind --earlier-boot", bind(&fixture, &binder, true));
        fs::set_permissions(&path, before).unwrap();
        say(&what, "the mode as it stood", bind(&fixture, &binder, true));
        say(&what, "release", release(&fixture, &binder));
    }
}

/// The boot changes under a bound device, and the soak starts ahead of and behind the acts its line names.
#[test]
fn week_soak_across_a_boot() {
    for by_unit in [true, false] {
        let what = match by_unit {
            true => "soak across a boot, bind --earlier-boot",
            false => "soak across a boot, a release and a bind",
        };
        let host = crate::soak::week::Host::new();
        let state = host.state().to_owned();
        let fixture = host.setup.fixture();
        let mut binder = new_binder(fixture);
        binder.state_dir = state.clone();
        fs::remove_file(mappings_path(&state)).unwrap();
        say(what, "bind", bind(fixture, &binder, false));
        note(&binder);
        let (device, table) = crate::soak::week::healthy(&host, 1);
        let soak = |at: &str| {
            let ended = crate::soak::week::start(&host, &state, &device, &table);
            crate::soak::week::row(what, at, &ended);
        };
        reboot(fixture, &binder, LATER_BOOT);
        soak("the soak behind the boot");
        if by_unit {
            say(what, "bind --earlier-boot", bind(fixture, &binder, true));
        } else {
            say(what, "release", release(fixture, &binder));
            say(what, "bind", bind(fixture, &binder, false));
        }
        soak("the soak behind the bind");
    }
}

/// The steps the writer of the host key and the assignment takes, and what a restart reads behind a refusal that a
/// full file system kept from being retained.
#[test]
fn week_writer_steps_and_a_lost_retention() {
    use super::mappings::Mappings;
    use super::record_step::{RecordStep, Scripted, scripted_run};
    use crate::failover::fresh::LocalRecords;
    use crate::failover::restart::LocalSource;
    let setup = Setup::new();
    for name in ["host.key", "assignment"] {
        let bytes = fs::read(setup.state.join(name)).unwrap();
        fs::remove_file(setup.state.join(name)).unwrap();
        let written = || Mappings::create_bytes_in(setup.lock.directory(), name.as_ref(), &bytes);
        let (ended, reached) = scripted_run(&[], |_| {}, written);
        let steps: Vec<_> = reached.iter().map(|(step, _)| *step).collect();
        say(name, "the writer's steps", format!("{ended:?} {steps:?}"));
    }
    let own = super::authority_tests::seeded_record();
    let full = [(RecordStep::Create, Scripted::Errno(libc::ENOSPC))];
    let refused = || fresh_records(&setup).retain_refusal(&own);
    let (kept, _) = scripted_run(&full, |_| {}, refused);
    let restart = setup.lock.local().map(|_| "admits");
    let attach = setup.lock.prepare_authority(setup.host(), &Placement);
    let cause = attach.err().map(super::state_file_cause);
    say(
        "a refused first acquisition, full",
        "behind room",
        format!("retention {kept:?}; restart {restart:?}; attach refused by: {cause:?}"),
    );
}
