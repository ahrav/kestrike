//! Binder processes killed at each call of the count, each witnessed by a
//! surviving parent.
//!
//! The parent owns the fixture tree, so the kernel's side of the device
//! survives the child: the soft block size and the open files outside the
//! binder. A child runs [`the_count_child_binds_to_its_cut`] by exact test
//! ID in a fresh process, logs every device call and driver write before it
//! takes effect, reports its cut and blocks there. The parent sends
//! `SIGKILL`, waits for the child, and reads the log and the tree.
//!
//! A death at any call of the count writes no driver attribute. Its
//! descriptors end with it, so the device is as the binder found it once
//! an open finds no open file: a death behind the canary's set leaves the
//! canary until then. The record the bind published stays for a release,
//! and the bind behind that release moves where nothing holds the
//! namespace open, and where an open file stands it refuses as any bind
//! does, until the file is released.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_volume, new_binder};
use super::cut_tests::{DEADLINE, LIFETIME, STRAY, handed, reached, rendezvous};
use super::fake_disk::{Reference, hold_open, soft_size};
use super::fixture::{Action, BDF, FakeKernel, Fixture, Journal, Live, VOLUME, host_at, temp_base};
use super::identity::IdentityError;
use crate::exact_child::{self, ExactChild, Outcome};

/// The child test's own ID, which the parent runs by exact name.
const CHILD: &str = "bind::count_cut_tests::the_count_child_binds_to_its_cut";

/// The environment the parent hands each child.
const ROOT: &str = "KESTRIKE_COUNT_CUT_ROOT";
const AT: &str = "KESTRIKE_COUNT_CUT_AT";
const LOG: &str = "KESTRIKE_COUNT_CUT_LOG";

/// The volume's namespace in the fixture tree.
const NAMESPACE: &str = "nvme1n1";

/// The device calls of a bind that moves, in order. A cut stops the child
/// before the call at its place; the cut at the list's length stops it
/// behind the sync, before the first driver write.
const CALLS: [&str; 8] = [
    "geometry nvme1n1",
    "size nvme1n1",
    "set nvme1n1 512",
    "open nvme1n1",
    "size nvme1n1",
    "claim nvme1n1",
    "size nvme1n1",
    "sync nvme1n1",
];

/// The device calls of a bind beside an open file: the second claim reads
/// the canary, and the last call sets the size as found again.
const REFUSED: [&str; 8] = [
    "geometry nvme1n1",
    "size nvme1n1",
    "set nvme1n1 512",
    "open nvme1n1",
    "size nvme1n1",
    "claim nvme1n1",
    "size nvme1n1",
    "set nvme1n1 4096",
];

/// The cut's name in a child's report.
fn name(cut: usize) -> &'static str {
    [
        "count/before-call-0",
        "count/before-call-1",
        "count/before-call-2",
        "count/before-call-3",
        "count/before-call-4",
        "count/before-call-5",
        "count/before-call-6",
        "count/before-call-7",
        "count/before-first-driver-write",
    ][cut]
}

/// The child's side: when the marker names this test, it binds the
/// fixture's volume over the parent's tree and stops at the cut its
/// environment names. Outside a child it does nothing.
#[test]
fn the_count_child_binds_to_its_cut() {
    if !exact_child::is_child(CHILD) {
        return;
    }
    exact_child::report(&exact_child::entered(CHILD));
    let env = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("{key} is set"));
    let root = handed(ROOT);
    let cut: usize = env(AT).parse().unwrap();
    let host = host_at(&root);
    let state_dir = root.join("run");
    let kernel = FakeKernel::new(&host);
    let log = || {
        let mut options = OpenOptions::new();
        options.create(true).append(true).open(handed(LOG)).unwrap()
    };
    kernel.journal.replace(Some(Journal {
        log: log(),
        record: mappings_path(&state_dir),
    }));
    kernel.disk.log.replace(Some(log()));
    let stop: Action = Box::new(move || {
        rendezvous(name(cut));
    });
    if cut < CALLS.len() {
        kernel.disk.before_call.replace(Some((cut, stop)));
    } else {
        kernel
            .before_write
            .replace(Some(("1f.0/driver_override", stop)));
    }
    let binder = Binder {
        host,
        kernel,
        state_dir,
    };
    let result = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
    exact_child::report(&format!("result {result:?}"));
}

/// The fixture host whose namespace's first open sets 4,096 bytes on every
/// page size, so the canary is 512 bytes, with no open descriptor of the
/// parent's, so the parent may spawn while it holds it.
fn fixture() -> Fixture {
    fixture_under(&temp_base())
}

fn fixture_under(base: &Path) -> Fixture {
    let fixture = Fixture::under(base, 512).unlisted();
    let sectors = ((64u64 << 30) + 4096) / 512;
    fixture.file("sys/class/nvme/nvme1/nvme1n1/size", &format!("{sectors}\n"));
    fixture
}

/// Runs a bind over `fixture` in a child to `cut`, kills it there, and
/// returns the lines it logged once its death is confirmed.
fn killed_at(fixture: &Fixture, cut: usize) -> Vec<String> {
    let log = fixture.root.join(format!("log-{cut}"));
    let (lifetime, at) = (LIFETIME.as_millis().to_string(), cut.to_string());
    let env = [
        (ROOT, fixture.root.as_os_str()),
        (AT, OsStr::new(&at)),
        (LOG, log.as_os_str()),
        (STRAY, OsStr::new(&lifetime)),
    ];
    let mut child = ExactChild::spawn(CHILD, &env).unwrap();
    let until = Instant::now() + DEADLINE;
    let mut reports = Vec::new();
    while let Some(report) = child.next_report(until) {
        let at = report == reached(name(cut));
        reports.push(report);
        if at {
            let outcome = child.kill();
            assert!(
                matches!(
                    outcome,
                    Outcome::Crashed {
                        signal: libc::SIGKILL,
                        ..
                    }
                ),
                "{} dies by the kill: {outcome:?}",
                name(cut)
            );
            let text = fs::read_to_string(&log).unwrap();
            return text.lines().map(str::to_owned).collect();
        }
    }
    let outcome = child.finish(until);
    panic!(
        "{} was not reached within {DEADLINE:?}, missing evidence: {reports:?}\n{outcome:?}",
        name(cut)
    );
}

/// The `unbind` writes of the `nvme` driver among `binder`'s writes.
fn unbinds(binder: &Binder<FakeKernel>) -> usize {
    let writes = binder.kernel.writes.borrow();
    writes
        .iter()
        .filter(|(path, _)| path.ends_with("nvme/unbind"))
        .count()
}

/// What the killed child left: the calls of `calls` up to its cut and no
/// driver write in its log, the controller on `nvme` with no override, the
/// bind's record, and the size `size` on the device.
fn left_by_the_kill(fixture: &Fixture, cut: usize, calls: &[&str], log: &[String], size: u32) {
    let calls: Vec<String> = calls[..(cut + 1).min(calls.len())]
        .iter()
        .map(|call| format!("device {call}"))
        .collect();
    let devices: Vec<&String> = (log.iter())
        .filter(|line| line.starts_with("device "))
        .collect();
    assert_eq!(devices, calls.iter().collect::<Vec<_>>(), "{}", name(cut));
    // The cut before the first driver write logs that write and stops
    // before it takes effect.
    let writes = log.iter().filter(|line| line.starts_with("write ")).count();
    assert_eq!(writes, usize::from(cut == CALLS.len()), "{}", name(cut));
    assert_eq!(fixture.host.driver(BDF).as_deref(), Some("nvme"));
    assert_eq!(fixture.host.driver_override(BDF), Some(None));
    assert!(mappings_path(&fixture.state_dir()).exists());
    assert_eq!(soft_size(&fixture.host, NAMESPACE), size, "{}", name(cut));
}

/// A bind killed at each call of the count, with nothing holding the
/// namespace open, writes no driver attribute. The canary stands on the
/// device from its set to the second claim's open. Behind a release of the
/// record, the next bind's first open sets the first open's size again and
/// that bind moves.
#[test]
fn a_bind_killed_at_each_call_of_the_count_leaves_the_next_bind_an_unused_device() {
    for cut in 0..=CALLS.len() {
        let fixture = fixture();
        let log = killed_at(&fixture, cut);
        let size = if (3..=5).contains(&cut) { 512 } else { 4096 };
        left_by_the_kill(&fixture, cut, &CALLS, &log, size);
        let _live = Live::enter();
        let binder = new_binder(&fixture);
        binder.release(&[]).unwrap();
        bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
        assert_eq!(unbinds(&binder), 1, "{}", name(cut));
        assert_eq!(*binder.kernel.disk.outside_at_unbind.borrow(), [0]);
        assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096, "{}", name(cut));
    }
}

/// The child must preserve the root's exact path bytes to reach the tree its parent created.
#[test]
fn a_child_under_a_base_with_a_component_outside_utf_8_binds_over_the_tree_its_parent_made() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    let base = crate::scratch::own_dir(&temp_base(), "count-cut-base", 0o700);
    let named = base.join(OsStr::from_bytes(b"base-\xff"));
    fs::DirBuilder::new().mode(0o700).create(&named).unwrap();
    let fixture = fixture_under(&named);
    assert!(
        fixture.root.to_str().is_none(),
        "premise: the root is outside UTF-8"
    );
    let log = killed_at(&fixture, 0);
    left_by_the_kill(&fixture, 0, &CALLS, &log, 4096);
    drop(fixture);
    fs::remove_dir_all(&base).unwrap();
}

/// A bind killed at each call of the count beside an open file that no
/// table shows writes no driver attribute, and the canary it set stands
/// while that file does. Behind a release of the record, the next bind
/// refuses at its own count and leaves the size it found. Once the file is
/// released, the bind after it moves, and its first open sets the first
/// open's size again.
#[test]
fn a_bind_killed_at_each_call_of_the_count_beside_an_open_file_moves_only_once_it_is_released() {
    for cut in 0..REFUSED.len() {
        let fixture = fixture();
        let held = hold_open(&fixture.host, NAMESPACE, NAMESPACE, Reference::InFlight);
        let log = killed_at(&fixture, cut);
        let size = if cut >= 3 { 512 } else { 4096 };
        left_by_the_kill(&fixture, cut, &REFUSED, &log, size);
        let _live = Live::enter();
        let binder = new_binder(&fixture);
        binder.release(&[]).unwrap();
        let refusal = bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap_err();
        assert!(
            matches!(&refusal, BindError::Identity(IdentityError::OpenFile(name)) if name == NAMESPACE),
            "{}: {refusal:?}",
            name(cut)
        );
        assert_eq!(unbinds(&binder), 0, "{}", name(cut));
        assert_eq!(soft_size(&fixture.host, NAMESPACE), size, "{}", name(cut));
        fs::remove_file(held).unwrap();
        bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
        assert_eq!(unbinds(&binder), 1, "{}", name(cut));
        assert_eq!(*binder.kernel.disk.outside_at_unbind.borrow(), [0]);
        assert_eq!(soft_size(&fixture.host, NAMESPACE), 4096, "{}", name(cut));
    }
}
