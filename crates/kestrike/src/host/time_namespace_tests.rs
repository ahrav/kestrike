use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{PROC_TIME_INIT_INO, Refused, Source, UNFOUND, check};
use crate::exact_child::{ExactChild, Outcome, credited, entered, is_child, report};
use crate::host::config::tests::Scratch;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, Core, PUBLISH_TRIES, Policy, Terms};

const OTHER: u64 = PROC_TIME_INIT_INO + 1;

fn unverified(kind: ErrorKind) -> Result<(), Refused> {
    Err(Refused::Unverified { kind })
}

fn ns_of(root: &Path, task: &str) -> PathBuf {
    let ns = root.join(task).join("ns");
    fs::create_dir_all(&ns).unwrap();
    ns
}

#[test]
fn a_scripted_reading_passes_only_as_the_initial_inode_or_a_single_namespace() {
    assert_eq!(check(&Source::INITIAL), Ok(()));
    assert_eq!(check(&Source::SINGLE), Ok(()));
    for inode in [0, 1, PROC_TIME_INIT_INO - 1, OTHER, u64::MAX] {
        let refused = Refused::Other { inode };
        assert_eq!(check(&Source::reading(inode)), Err(refused), "{inode}");
    }
    for kind in [
        ErrorKind::NotFound,
        ErrorKind::InvalidData,
        ErrorKind::PermissionDenied,
    ] {
        assert_eq!(check(&Source::unreadable(kind)), unverified(kind));
    }
}

#[test]
fn a_tree_is_judged_by_the_time_entry_of_its_thread_s_directory() {
    let scratch = Scratch::new("time-namespace");
    let root = scratch.path("proc");
    let judged = || check(&Source::tree(&root));
    assert_eq!(judged(), unverified(ErrorKind::NotFound), "no root");
    let ns = ns_of(&root, "thread-self");
    assert_eq!(judged(), unverified(ErrorKind::NotFound), "no entry");
    fs::write(ns.join("uts"), "").unwrap();
    assert_eq!(judged(), unverified(ErrorKind::NotFound), "uts alone");
    fs::write(ns.join("mnt"), "").unwrap();
    assert_eq!(judged(), Ok(()), "a kernel with one time namespace");
    fs::remove_file(ns.join("uts")).unwrap();
    assert_eq!(judged(), Ok(()), "a kernel with no uts namespaces either");
    fs::write(ns.join("time_for_children"), "").unwrap();
    let partial = unverified(ErrorKind::InvalidData);
    assert_eq!(judged(), partial, "time_for_children beside no time");
    fs::remove_file(ns.join("time_for_children")).unwrap();
    std::os::unix::fs::symlink("time:[4026531834]", ns.join("time")).unwrap();
    assert_eq!(judged(), partial, "a time entry that names no file");
    fs::remove_file(ns.join("time")).unwrap();
    fs::write(ns.join("time"), "").unwrap();
    let inode = fs::metadata(ns.join("time")).unwrap().ino();
    assert_ne!(inode, PROC_TIME_INIT_INO);
    assert_eq!(judged(), Err(Refused::Other { inode }), "a file's inode");
    if let Some(holder) = reads_past_the_mode() {
        let reason = format!("{holder}, so the directory's mode holds no lookup or listing back");
        return crate::bind::fixture::not_run(&reason);
    }
    let under = |mode: u32| {
        fs::set_permissions(&ns, fs::Permissions::from_mode(mode)).unwrap();
        let judged = judged();
        fs::set_permissions(&ns, fs::Permissions::from_mode(0o700)).unwrap();
        judged
    };
    let denied = unverified(ErrorKind::PermissionDenied);
    assert_eq!(under(0o111), Err(Refused::Other { inode }), "search alone");
    assert_eq!(under(0o000), denied, "no permission");
    fs::remove_file(ns.join("time")).unwrap();
    assert_eq!(under(0o111), denied, "search alone and no time entry");
}

/// When the calling thread's `time` lookup returns `NotFound`, `check` judges by the directory's listing: a
/// directory that lists `time` is unverified, and one that lists `mnt` alone passes.
#[test]
fn a_listed_time_entry_refuses_a_thread_whose_lookup_finds_none() {
    let scratch = Scratch::new("time-namespace");
    let root = scratch.path("proc");
    let ns = ns_of(&root, "thread-self");
    fs::write(ns.join("mnt"), "").unwrap();
    let unfound = |source: &Source<'_>| {
        UNFOUND.set(true);
        let judged = check(source);
        UNFOUND.set(false);
        judged
    };
    assert_eq!(unfound(&Source::tree(&root)), Ok(()), "mnt alone");
    fs::write(ns.join("time"), "").unwrap();
    let listed = unverified(ErrorKind::InvalidData);
    assert_eq!(unfound(&Source::tree(&root)), listed, "time listed");
    if fs::symlink_metadata("/proc/thread-self/ns/time").is_ok() {
        assert_eq!(unfound(&Source::host()), listed, "the host's listing");
    }
}

#[test]
fn the_calling_thread_s_directory_is_read_where_the_leader_s_would_pass() {
    let scratch = Scratch::new("time-namespace");
    let root = scratch.path("proc");
    fs::write(ns_of(&root, "self").join("mnt"), "").unwrap();
    let ns = ns_of(&root, "thread-self");
    fs::write(ns.join("time"), "").unwrap();
    let inode = fs::metadata(ns.join("time")).unwrap().ino();
    assert_eq!(check(&Source::tree(&root)), Err(Refused::Other { inode }));
    fs::remove_dir_all(root.join("thread-self")).unwrap();
    let absent = unverified(ErrorKind::NotFound);
    assert_eq!(check(&Source::tree(&root)), absent, "the leader's alone");
}

#[test]
fn one_foreign_time_namespace_that_every_process_shares_is_refused() {
    let scratch = Scratch::new("time-namespace");
    let root = scratch.path("proc");
    let time = ns_of(&root, "thread-self").join("time");
    fs::write(&time, "").unwrap();
    for task in ["1", "self"] {
        fs::hard_link(&time, ns_of(&root, task).join("time")).unwrap();
    }
    let inode = fs::metadata(&time).unwrap().ino();
    let first = fs::metadata(root.join("1/ns/time")).unwrap().ino();
    assert_eq!(first, inode, "the first process shares the namespace");
    assert_eq!(check(&Source::tree(&root)), Err(Refused::Other { inode }));
}

#[test]
fn a_root_that_is_no_proc_file_system_is_unverified_whatever_it_lists() {
    let scratch = Scratch::new("time-namespace");
    let root = scratch.path("proc");
    let ns = ns_of(&root, "thread-self");
    fs::write(ns.join("mnt"), "").unwrap();
    assert_eq!(
        check(&Source::tree(&root)),
        Ok(()),
        "the tree's entries pass"
    );
    let plain = unverified(ErrorKind::Unsupported);
    assert_eq!(
        check(&Source::at(&root)),
        plain,
        "a single-namespace listing"
    );
    fs::write(ns.join("time"), "").unwrap();
    assert_eq!(check(&Source::at(&root)), plain, "a time entry");
}

fn by_link_text() -> Result<(), Refused> {
    match fs::read_link("/proc/thread-self/ns/time") {
        Ok(link) if link == Path::new("time:[4026531834]") => Ok(()),
        Ok(_) => {
            let inode = fs::metadata("/proc/thread-self/ns/time").unwrap().ino();
            Err(Refused::Other { inode })
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            match fs::symlink_metadata("/proc/thread-self/ns/mnt") {
                Ok(_) => Ok(()),
                Err(error) => unverified(error.kind()),
            }
        }
        Err(error) => unverified(error.kind()),
    }
}

#[test]
fn the_host_source_agrees_with_the_link_text_of_this_thread() {
    assert_eq!(check(&Source::host()), by_link_text());
    assert_eq!(PROC_TIME_INIT_INO, 4_026_531_834);
}

fn reads_past_the_mode() -> Option<&'static str> {
    const CAP_DAC_OVERRIDE: u32 = 1;
    const CAP_DAC_READ_SEARCH: u32 = 2;
    // SAFETY: `geteuid` reads the caller's effective user ID and has no precondition.
    if unsafe { libc::geteuid() } == 0 {
        return Some("the test user is root");
    }
    let status = fs::read_to_string("/proc/thread-self/status").unwrap();
    let effective = (status.lines())
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|set| u64::from_str_radix(set.trim(), 16).ok())
        .expect("the thread's status holds its effective capability set");
    if effective & (1 << CAP_DAC_OVERRIDE) != 0 {
        return Some("the test user holds CAP_DAC_OVERRIDE");
    }
    (effective & (1 << CAP_DAC_READ_SEARCH) != 0)
        .then_some("the test user holds CAP_DAC_READ_SEARCH")
}

/// `check` passes a process of the initial time namespace whose user holds search permission alone on the
/// calling thread's `ns` directory after the process sets `PR_SET_DUMPABLE` to 0.
#[test]
fn a_process_that_is_not_dumpable_is_judged_as_a_dumpable_one() {
    const ID: &str = concat!(
        "host::time_namespace::tests::",
        "a_process_that_is_not_dumpable_is_judged_as_a_dumpable_one",
    );
    if let Some(holder) = reads_past_the_mode() {
        let reason = format!("{holder}, so a read open of the directory passes too");
        return crate::bind::fixture::not_run(&reason);
    }
    crate::bind::fixture::run_body(ID, Duration::from_secs(60), || {
        let dumpable = by_link_text();
        let zero: libc::c_ulong = 0;
        // SAFETY: `prctl(PR_SET_DUMPABLE)` takes no memory arguments.
        assert_eq!(
            unsafe { libc::prctl(libc::PR_SET_DUMPABLE, zero, zero, zero, zero) },
            0
        );
        let ns = fs::metadata("/proc/thread-self/ns").unwrap();
        assert_eq!(
            (ns.uid(), ns.mode() & 0o777),
            (0, 0o511),
            "premise: root owns the directory"
        );
        let read = fs::File::open("/proc/thread-self/ns").map_err(|error| error.kind());
        assert_eq!(
            read.map(drop),
            Err(ErrorKind::PermissionDenied),
            "premise: a read open is denied"
        );
        assert_eq!(check(&Source::host()), dumpable);
    });
}

const UNSHARE: [&str; 5] = ["-Ur", "-T", "--boottime", "3000", "--kill-child"];

fn boottime_s() -> i64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a live `timespec` that the call writes whole.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) },
        0
    );
    now.tv_sec
}

fn working_policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 0,
        start_us: 0,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

#[test]
fn a_process_in_a_shifted_time_namespace_is_refused_on_its_own_reading() {
    const ID: &str = concat!(
        "host::time_namespace::tests::",
        "a_process_in_a_shifted_time_namespace_is_refused_on_its_own_reading",
    );
    const PARENT: &str = "KESTRIKE_TIME_NAMESPACE_PARENT";
    let own = || fs::metadata("/proc/thread-self/ns/time").map(|time| time.ino());
    if is_child(ID) {
        report(&entered(ID));
        let handed = std::env::var(PARENT).unwrap();
        let (parent, parent_s) = handed.split_once(' ').unwrap();
        let (parent, parent_s): (u64, i64) = (parent.parse().unwrap(), parent_s.parse().unwrap());
        let inode = own().unwrap();
        assert!(inode != PROC_TIME_INIT_INO && inode != parent, "{inode}");
        if parent == PROC_TIME_INIT_INO {
            let ahead_s = boottime_s() - parent_s;
            assert!((3_000..3_600).contains(&ahead_s), "{ahead_s}");
        }
        let refused = Refused::Other { inode };
        assert_eq!(check(&Source::host()), Err(refused));
        let built = Core::new(working_policy(), None, &Source::host());
        assert_eq!(built, Err(refused));
        report(&format!("refused {ID}"));
        return;
    }
    let mut probe = std::process::Command::new("unshare");
    probe.args(UNSHARE).arg("true");
    match crate::bind::fixture::output_quiet(&mut probe) {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr);
            let reason = format!("unshare refuses a time namespace: {}", said.trim());
            return crate::bind::fixture::not_run(&reason);
        }
        Err(error) => {
            let reason = format!("unshare does not start: {:?}", error.kind());
            return crate::bind::fixture::not_run(&reason);
        }
    }
    let handed = format!("{} {}", own().unwrap(), boottime_s());
    let env = [(PARENT, std::ffi::OsStr::new(&handed))];
    let child = ExactChild::spawn_under("unshare", &UNSHARE, ID, &env)
        .unwrap_or_else(|error| panic!("spawn {ID} under unshare: {error}"));
    let outcome = child.finish(Instant::now() + Duration::from_secs(60));
    let refused = format!("refused {ID}");
    assert!(
        credited(ID, &outcome)
            && matches!(&outcome, Outcome::Completed { reports } if reports.contains(&refused)),
        "{outcome:?}"
    );
}

#[test]
fn the_assumptions_record_names_the_check_by_two_of_its_lines() {
    let record = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/storage-assumptions.md");
    let record = fs::read_to_string(record).unwrap();
    let source = include_str!("time_namespace.rs");
    let row = (record.lines())
        .find(|line| line.starts_with("| ONE-TIME-NAMESPACE |"))
        .expect("the record holds the row");
    let place = "`crates/kestrike/src/host/time_namespace.rs`, `check`";
    assert!(
        row.contains(place),
        "the row names the check's file and item"
    );
    let from = source.find("pub fn check(").expect("the item");
    let item = &source[from..];
    let item = &item[..item.find("\n}\n").expect("the item's end")];
    let lines = [
        "Ok(Identity::Inode(inode)) => Err(Refused::Other { inode }),",
        "Err(kind) => Err(Refused::Unverified { kind }),",
    ];
    for line in lines {
        let held = item.lines().filter(|held| held.trim() == line).count();
        assert_eq!(held, 1, "the item holds the line once: {line}");
        assert!(row.contains(&format!("`{line}`")), "the row gives {line}");
    }
}
