use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use super::{PROC_TIME_INIT_INO, Refused, Source, check};
use crate::exact_child::{ExactChild, Outcome, credited, entered, is_child, report};
use crate::host::config::tests::Scratch;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, Core, PUBLISH_TRIES, Policy, Terms};

const OTHER: u64 = PROC_TIME_INIT_INO + 1;

fn unverified(kind: ErrorKind) -> Result<(), Refused> {
    Err(Refused::Unverified { kind })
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
fn a_proc_root_is_judged_by_the_inode_of_its_time_entry() {
    let scratch = Scratch::new("time-namespace");
    let proc = scratch.path("proc");
    let ns = proc.join("self/ns");
    let judged = || check(&Source::at(&proc));
    assert_eq!(judged(), unverified(ErrorKind::NotFound), "no proc root");
    fs::create_dir_all(&ns).unwrap();
    assert_eq!(judged(), unverified(ErrorKind::NotFound), "neither entry");
    fs::write(ns.join("uts"), "").unwrap();
    assert_eq!(judged(), Ok(()), "a kernel with one time namespace");
    std::os::unix::fs::symlink("time:[4026531834]", ns.join("time")).unwrap();
    let dangling = unverified(ErrorKind::InvalidData);
    assert_eq!(judged(), dangling, "a time entry that names no file");
    fs::remove_file(ns.join("time")).unwrap();
    fs::write(ns.join("time"), "").unwrap();
    let inode = fs::metadata(ns.join("time")).unwrap().ino();
    assert_ne!(inode, PROC_TIME_INIT_INO);
    assert_eq!(judged(), Err(Refused::Other { inode }), "a file's inode");
    fs::set_permissions(&ns, fs::Permissions::from_mode(0o000)).unwrap();
    let closed = judged();
    fs::set_permissions(&ns, fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: `geteuid` reads the caller's effective user ID and has no precondition.
    if unsafe { libc::geteuid() } != 0 {
        assert_eq!(closed, unverified(ErrorKind::PermissionDenied));
    }
}

#[test]
fn the_host_source_agrees_with_the_link_text_of_this_process() {
    let expected = match fs::read_link("/proc/self/ns/time") {
        Ok(link) if link == Path::new("time:[4026531834]") => Ok(()),
        Ok(_) => {
            let inode = fs::metadata("/proc/self/ns/time").unwrap().ino();
            Err(Refused::Other { inode })
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => unverified(error.kind()),
    };
    assert_eq!(check(&Source::host()), expected);
    assert_eq!(PROC_TIME_INIT_INO, 4_026_531_834);
}

#[test]
fn a_refusal_prints_its_code_then_what_was_read_and_the_rule() {
    let other = Refused::Other {
        inode: 4_026_532_916,
    };
    assert_eq!(
        other.to_string(),
        "time_namespace::Refused::Other inode=4026532916 initial=4026531834 rule=ONE-TIME-NAMESPACE"
    );
    let unread = Refused::Unverified {
        kind: ErrorKind::NotFound,
    };
    assert_eq!(
        unread.to_string(),
        "time_namespace::Refused::Unverified kind=NotFound rule=ONE-TIME-NAMESPACE"
    );
}

const UNSHARE: [&str; 4] = ["-Ur", "-T", "--boottime", "3000"];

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
    const PARENT_S: &str = "KESTRIKE_TIME_NAMESPACE_PARENT_S";
    if is_child(ID) {
        report(&entered(ID));
        let parent_s: i64 = std::env::var(PARENT_S).unwrap().parse().unwrap();
        let ahead_s = boottime_s() - parent_s;
        assert!((3_000..3_600).contains(&ahead_s), "{ahead_s}");
        let inode = fs::metadata("/proc/self/ns/time").unwrap().ino();
        assert_ne!(inode, PROC_TIME_INIT_INO);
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
            eprintln!("skipped: unshare refuses a time namespace: {}", said.trim());
            return;
        }
        Err(error) => {
            eprintln!("skipped: unshare does not start: {:?}", error.kind());
            return;
        }
    }
    let parent_s = boottime_s().to_string();
    let child = ExactChild::spawn_under("unshare", &UNSHARE, ID, &[(PARENT_S, &parent_s)])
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
    let record = include_str!("../../../../docs/storage-assumptions.md");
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
