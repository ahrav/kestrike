//! The ring pass over fixture process tables: its choice of thread tables,
//! judged with the running kernel's `kcmp` over this process's own threads;
//! its reading of a process table that several reader threads share; and
//! its passes over one table, timed by the pass's own opens of a ring's
//! `fdinfo`, where a listener of system calls holds the reader, ahead of
//! such an open or behind it; and its
//! reads of a ring's open record, which a listener fails or interrupts in
//! the kernel's place.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::binder::BindError;
use super::fixture::{
    Fixture, RELEASE, Slots, TRACER, held_at_opens, hold_ring, listened_behind_opens, ring_info,
    ring_info_listing, watched,
};
use super::host::CHUNK;
use super::identity::{IdentityError, ring_label};
use super::reading_label_tests::printed;
use super::rings::{Kernel, registered_files};
use super::walk::Unanswered;
use crate::exact_child;

/// Bounds a case's fresh child: each makes a few ring readings or in-use
/// checks over a fixture, some of them under a listener of system calls.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

// The case runs in a fresh child of the test executable that runs only this
// case, so `kcmp` compares this case's own threads and the thread that
// takes a private table copies no concurrent test's descriptors.
#[test]
fn a_thread_kcmp_reports_on_the_leader_s_table_is_left_to_the_reads_of_that_table() {
    exact_child::run(
        "bind::rings_tests::a_thread_kcmp_reports_on_the_leader_s_table_is_left_to_the_reads_of_that_table",
        CHILD_DEADLINE,
        a_thread_on_the_leader_s_table_is_left_to_the_reads_of_that_table,
    );
}

fn a_thread_on_the_leader_s_table_is_left_to_the_reads_of_that_table() {
    crate::exact_child::child_only();
    // The fixture's process is this test process, so `kcmp` compares its
    // real threads: one uses the leader's table and one holds its own after
    // `unshare(CLONE_FILES)`. procfs shows a shared table identically under
    // the leader and each thread on it, so a ring only in that thread's
    // fixture table is reported exactly when that table is read. Linux
    // assigns thread IDs below `PID_MAX_LIMIT`, which is 4,194,304 on 64-bit
    // hosts, so `kcmp` fails for thread ID 4,194,304 and the pass reads its
    // table.
    let pid = std::process::id();
    let reported = thread::scope(|scope| {
        let (sender, started) = mpsc::channel();
        let mut releases = Vec::new();
        for private in [false, true] {
            let (release, released) = mpsc::channel::<()>();
            releases.push(release);
            let sender = sender.clone();
            scope.spawn(move || {
                // SAFETY: `unshare` takes no memory arguments.
                let own = private && unsafe { libc::unshare(libc::CLONE_FILES) == 0 };
                // SAFETY: `gettid` takes no arguments.
                sender.send((own, unsafe { libc::gettid() })).unwrap();
                // The thread keeps its table until its release drops.
                let _ = released.recv();
            });
        }
        let threads: Vec<(bool, i32)> = started.iter().take(2).collect();
        assert!(
            threads.iter().any(|(own, _)| *own),
            "a thread unshared its table"
        );
        let pass = |status: &str| {
            let fixture = Fixture::new(4096);
            fixture.file("proc/self/status", status);
            hold_ring(&fixture, &pid.to_string(), 5, &ring_info(&["leader"]));
            for (own, tid) in &threads {
                let file = if *own { "own" } else { "shared" };
                hold_ring(
                    &fixture,
                    &format!("{pid}/task/{tid}"),
                    5,
                    &ring_info(&[file]),
                );
            }
            let uncompared = format!("{pid}/task/4194304");
            hold_ring(&fixture, &uncompared, 5, &ring_info(&["uncompared"]));
            fixture.host.registered(|_| true)
        };
        // One `NStgid` entry names this process's namespace. Two name a
        // procfs of an ancestor namespace, and none an older kernel's, so
        // the pass reads every thread's fixture table.
        [
            pass(&format!("Name:\ttest\nNStgid:\t{pid}\n{TRACER}")),
            pass(&format!("Name:\ttest\nNStgid:\t7\t{pid}\n{TRACER}")),
            pass(&format!("Name:\ttest\n{TRACER}")),
        ]
    });
    let names = |names: &[&str]| Some(names.iter().map(|name| (*name).to_owned()).collect());
    let every: Option<Vec<String>> = names(&["leader", "own", "shared", "uncompared"]);
    assert_eq!(
        reported,
        [
            names(&["leader", "own", "uncompared"]),
            every.clone(),
            every
        ]
    );
}

/// A process table of more processes than one reader takes is read by one
/// reader per eight processes, up to the host's parallelism and 32, and the
/// pass reports the registered files of every process's rings: here a ring in
/// the table under each even process's ID and in a thread's table of each odd
/// one.
#[test]
fn a_ring_of_every_process_is_reported_from_a_table_several_readers_share() {
    let fixture = Fixture::new(4096);
    let mut expected = Vec::new();
    for pid in 3000u32..3064 {
        let file = format!("file{pid}");
        let task = if pid.is_multiple_of(2) {
            pid.to_string()
        } else {
            format!("{pid}/task/{}", pid + 1000)
        };
        hold_ring(&fixture, &task, 5, &ring_info(&[&file]));
        expected.push(file);
    }
    assert_eq!(fixture.host.registered(|_| true), Some(expected));
}

/// A slot line after the count shows the kernel held the ring's lock, under
/// which it lists every filled slot, so a table that lists only its filled
/// slots reads whole: `SPARSE` is the shape Linux 6.14 prints for three
/// slots whose middle one holds `/tmp/a`. A count with no slot line after
/// it, as Linux 6.12 prints while a submission holds the lock, stays short.
/// A gapped table that holds the namespace leaves it in use.
#[test]
fn a_table_that_lists_only_its_filled_slots_is_read_whole() {
    const SPARSE: &str =
        "pos:\t0\nflags:\t02000002\nUserFiles:\t3\n    1: /tmp/a\nUserBufs:\t0\nPollList:\n";
    assert_eq!(registered_files(SPARSE, false), Some(vec!["a"]));
    let contended = "pos:\t0\nflags:\t02000002\nUserFiles:\t3\nUserBufs:\t0\nPollList:\n";
    assert_eq!(registered_files(contended, false), None);
    let fixture = Fixture::new(4096);
    let info = ring_info_listing(Slots::Filled, &["<none>", "/dev/nvme1n1", "<none>"]);
    hold_ring(&fixture, "4242", 5, &info);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "{info}"
    );
}

/// A table of empty slots lists no slot line on Linux 6.14 and later, so
/// its count alone shows it whole only where the kernel prints the count
/// under the ring's lock, Linux 6.15 and later. The pass reads the release
/// from `sys/kernel/osrelease`; an older, unparsable or missing release
/// leaves such a table short, and so does a release of 6.15 whose patch
/// level is 0, which a build of a release candidate's sources prints too.
#[test]
fn a_count_alone_is_a_whole_table_only_on_a_kernel_that_counts_under_the_lock() {
    let empty = ring_info_listing(Slots::Filled, &["<none>", "<none>"]);
    assert_eq!(registered_files(&empty, true), Some(Vec::new()));
    assert_eq!(registered_files(&empty, false), None);
    let registered = |osrelease: Option<&str>| {
        let fixture = Fixture::new(4096);
        let path = "proc/sys/kernel/osrelease";
        match osrelease {
            Some(text) => fixture.file(path, text),
            None => fs::remove_file(fixture.root.join(path)).unwrap(),
        }
        hold_ring(&fixture, "4242", 5, &empty);
        fixture.host.registered(|_| true)
    };
    for whole in ["6.15.1\n", "6.16.1\n", "6.18.0-rc2\n", "7.0.0\n"] {
        assert_eq!(registered(Some(whole)), Some(Vec::new()), "{whole}");
    }
    let older = format!("{RELEASE}\n");
    for short in [
        Some("6.14.9\n"),
        Some("6.15.0\n"),
        Some("6.15.0-1-aws\n"),
        Some(older.as_str()),
        Some("linux\n"),
        None,
    ] {
        assert_eq!(registered(short), None, "{short:?}");
    }
}

/// The record of a ring that shows a count of one registered file and no
/// slot line, of a file or of a buffer.
const COUNT_ALONE: &str = "UserFiles:\t1\nUserBufs:\t0\nPollList:\n";

/// Asserts, release by release, what a reading without closing passes
/// answers for one ring whose record is [`COUNT_ALONE`]. On each release
/// of `short` the ring is read again up to its bound and the reading
/// refuses for want of a whole listing, which the tool prints under the
/// rings' reads label. On each release of `whole` the reading answers a
/// whole, empty table.
fn assert_count_alone(short: &[&str], whole: &[&str]) {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, COUNT_ALONE);
    let registered = |osrelease: &str| {
        fixture.file("proc/sys/kernel/osrelease", &format!("{osrelease}\n"));
        fixture.host.registered_through(|_| true, false)
    };
    for release in short {
        let refused = registered(release);
        assert_eq!(refused, Err(Unanswered::Reads), "{release}");
        assert_eq!(
            refused.map_err(|cause| printed(ring_label(cause))),
            Err("kestrike-bind: identity: unverifiable what=rings-reads".to_owned()),
            "{release}"
        );
    }
    for release in whole {
        assert_eq!(registered(release), Ok(Vec::new()), "{release}");
    }
}

/// A release candidate of Linux 6.15 can precede the change that put the
/// count under the ring's lock, so a count above zero with no slot line
/// reads as a table listed short on a release of 6.15 that names one,
/// where reading the count as a whole, empty table would admit a table
/// the kernel listed short. At patch level 0 every text behind `6.15.0`
/// reads so, whatever the candidate's number and however a distribution
/// spells it. At a patch level above 0 the text names a candidate where
/// `rc` stands directly ahead of an ASCII digit, alone or inside a
/// distribution's spelling, and the three rows of patch level 3 rest on
/// that rule alone. The same record is a whole, empty table on a 6.15 of
/// a patch level above 0 whose text holds `rc` ahead of no such digit,
/// and on every later release, a candidate among them.
#[test]
fn a_count_alone_on_a_release_candidate_of_6_15_is_a_table_listed_short() {
    assert_count_alone(
        &[
            "6.15.0-rc6",
            "6.15.0-rc1",
            "6.15.0-rc7",
            "6.15.0-0.rc6.51.fc43.aarch64",
            "6.15.0-061500rc6-generic",
            "6.15.3-rc1",
            "6.15.3-0.rc1.51.fc43.aarch64",
            "6.15.3-061503rc1-generic",
        ],
        &["6.15.2-arch1-1", "6.16.1", "6.18.0-rc2", "7.0.0"],
    );
}

/// A kernel built from the sources of a release candidate of Linux 6.15
/// can print a release without the letters `rc`, as `6.15.0-1-generic`,
/// and the release does not tell such a build from 6.15 itself or from a
/// distribution's build of it that keeps patch level 0. A count above
/// zero with no slot line therefore reads as a table listed short, as a
/// ring busy at each read lists it where the kernel prints the count
/// outside the ring's lock, on every release of 6.15 whose text, which
/// the pass reads with white space cut at both ends, does not start with
/// `6.15.` and a digit from 1 to 9: one that starts `6.15.0`, a further
/// digit behind the `0` included, one with no ASCII digit behind `6.15.`,
/// as where the text ends there or holds `:`, the byte above `9`, or a
/// fullwidth digit, and one whose text reaches 6.15 and a later number by
/// another spelling. It reads so as well where the run of digits behind
/// `6.15.` does not parse to a number of at most `u32::MAX`, which leaves
/// the gate no patch level it has read: `6.15.4294967296` refuses where
/// `6.15.4294967295` does not. The reading refuses under the rings' reads
/// label, where a whole, empty table would let the in-use check answer
/// unused for a table it did not read. The same record is a whole, empty
/// table on a 6.15 whose patch level starts with a digit from 1 to 9,
/// parses and names no candidate, with a space ahead of the release as
/// without one, and on a later minor of patch level 0.
#[test]
fn a_count_alone_on_a_6_15_of_patch_level_0_is_a_table_listed_short() {
    assert_count_alone(
        &[
            "6.15.0-1-generic",
            "6.15.0",
            "6.15.0-1-aws",
            "6.15.0-061500-generic",
            "6.15.0+",
            "6.15.01-generic",
            "6.15.00",
            "6.15",
            "6.15-1-generic",
            "6.15-1.2-generic",
            "06.15.1",
            "6.15.x",
            "6.15.",
            "6.15.:",
            "6.15.\u{ff11}",
            "6.15.4294967296",
            "6.15.10000000000-generic",
        ],
        &[
            "6.15.1",
            " 6.15.1",
            "6.15.3",
            "6.15.3-1-generic",
            "6.15.9",
            "6.15.10",
            "6.15.4294967295",
            "6.16.0",
            "6.16.0-1-generic",
        ],
    );
}

/// The gate reads a release's first number only where the whole part of
/// its text ahead of the first dot is ASCII digits. A text that holds
/// more there shows no first number, as a builder's spellings of a build
/// of a candidate of 6.15 do here, and a count above zero with no slot
/// line reads as a table listed short: by the digits that start that part
/// and the number behind the dot, each of these would read as a release
/// after 6.15 and its count alone as a whole, empty table. The second
/// number is the digits that start the part behind the dot, so `6.16-rc1`
/// reads as 6.16 and its count alone as whole.
#[test]
fn a_count_alone_on_a_release_with_more_than_digits_ahead_of_its_first_dot_is_listed_short() {
    assert_count_alone(
        &[
            "6-15-rc6.42-generic",
            "6-15-rc6.51.fc43",
            "20250511-6.15.0-rc6",
        ],
        &["6.16-rc1"],
    );
}

/// What a record itself shows decides ahead of the release. On a release
/// whose count alone reads as a table listed short, here 6.15 at patch
/// level 0, a count of zero is a whole, empty table, and so is a count
/// above zero behind which a registered buffer's slot line stands: the
/// kernel prints both tables' slots under one hold of the ring's lock,
/// and the reading hands over the buffer's length as a name. The count
/// alone refuses there, and so does a record whose count of registered
/// buffers is above zero too with no slot line behind either count: the
/// reading takes a slot line, and no count, as the sign of a whole
/// listing.
#[test]
fn a_record_that_shows_its_listing_whole_is_read_whole_where_a_count_alone_is_not() {
    let fixture = Fixture::new(4096);
    fixture.file("proc/sys/kernel/osrelease", "6.15.0\n");
    hold_ring(&fixture, "4242", 5, COUNT_ALONE);
    let registered = |record: &str| {
        fixture.file("proc/4242/fdinfo/5", record);
        fixture.host.registered_through(|_| true, false)
    };
    assert_eq!(registered(COUNT_ALONE), Err(Unanswered::Reads));
    let counts = "UserFiles:\t1\nUserBufs:\t1\nPollList:\n";
    assert_eq!(registered(counts), Err(Unanswered::Reads));
    let none = "UserFiles:\t0\nUserBufs:\t0\nPollList:\n";
    assert_eq!(registered(none), Ok(Vec::new()));
    let buffer = "UserFiles:\t1\nUserBufs:\t1\n    0: 0x7f0000000000/4096\nPollList:\n";
    assert_eq!(registered(buffer), Ok(vec!["4096".to_owned()]));
}

/// A kernel that prints a ring's tables only under the ring's lock prints
/// neither for a ring that is busy at the read: the record then holds the
/// fields every descriptor has and no `UserFiles` count. On a release
/// whose count alone is a whole table, here 6.15 at patch level 1, such a
/// record still reads as a table listed short, and the reading refuses
/// under the rings' reads label.
#[test]
fn a_record_without_a_count_is_listed_short_on_a_kernel_that_counts_under_the_lock() {
    let fixture = Fixture::new(4096);
    fixture.file("proc/sys/kernel/osrelease", "6.15.1\n");
    hold_ring(&fixture, "4242", 5, COUNT_ALONE);
    let registered = || fixture.host.registered_through(|_| true, false);
    assert_eq!(
        registered(),
        Ok(Vec::new()),
        "premise: the count alone is whole on this release"
    );
    fixture.file(
        "proc/4242/fdinfo/5",
        "pos:\t0\nflags:\t02000002\nmnt_id:\t17\nino:\t1057\n",
    );
    let refused = registered();
    assert_eq!(refused, Err(Unanswered::Reads));
    assert_eq!(
        refused.map_err(|cause| printed(ring_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=rings-reads".to_owned())
    );
}

/// The release that tells whether a count alone shows a table whole is read
/// at `proc/sys/kernel/osrelease`. A mount the mount table lists at that
/// path shows its own text there, here a release that counts under the
/// lock, so an older kernel's short listing would read as an empty table.
/// The check has no answer under the cover; the same release with no mount
/// over it admits the namespace.
#[test]
fn a_release_a_mount_covers_does_not_show_a_count_alone_whole() {
    let empty = ring_info_listing(Slots::Filled, &["<none>", "<none>"]);
    let checked = |tail: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("proc/sys/kernel/osrelease", "6.16.1\n");
        fixture.mounts(&format!(
            "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\n{tail}"
        ));
        hold_ring(&fixture, "4242", 5, &empty);
        fixture.host.check_unused("nvme1n1").map(drop)
    };
    assert_eq!(
        checked(""),
        Ok(()),
        "premise: the release as the kernel shows it"
    );
    assert_eq!(
        checked("tmpfs /proc/sys/kernel/osrelease tmpfs rw 0 0\n"),
        Err(IdentityError::Unverifiable("processes-covered")),
        "a covered release admitted"
    );
}

/// A kernel that prints a registered file's path prints an unlinked file's
/// with ` (deleted)` after it, the space escaped. A ring that registered
/// the namespace's node keeps that open device after the node is unlinked
/// and made again, so the name before the suffix counts as the device's.
#[test]
fn a_registered_node_that_was_unlinked_is_in_use() {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, &ring_info(&["/var/log/other"]));
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: a ring over another file"
    );
    hold_ring(
        &fixture,
        "4243",
        5,
        &ring_info(&["/dev/nvme1n1\\040(deleted)"]),
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "a ring over the unlinked node of the namespace admitted"
    );
}

/// A round keeps each name its predicate accepts once, however many slots
/// and descriptors list it, and keeps no other name. The ring here is held
/// through five descriptors, each read on every pass over the table, and
/// its table registers the namespace in sixteen slots beside two other
/// files.
#[test]
fn a_round_keeps_each_matching_name_once_and_no_other_name() {
    let fixture = Fixture::new(4096);
    let mut files = vec!["/dev/nvme1n1"; 16];
    files.extend(["/var/log", "other"]);
    let info = ring_info(&files);
    for fd in 5..10 {
        hold_ring(&fixture, "4242", fd, &info);
    }
    let kernel = Kernel::read(&fixture.host.proc);
    let mut kept = BTreeSet::new();
    let round = fixture.host.ring_round(
        kernel,
        &|name: &str| name == "nvme1n1",
        &mut BTreeSet::new(),
        &mut kept,
    );
    assert_eq!(round, Ok(()));
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    assert_eq!(kept, ["nvme1n1"]);
}

/// One table that cannot be read while its task is present fails the pass,
/// whichever reader of a shared process table takes its process: here the
/// `fd` entry of one process among sixty-four is a file.
#[test]
fn an_unreadable_table_among_many_fails_the_pass() {
    let fixture = Fixture::new(4096);
    for pid in 3000..3064 {
        hold_ring(&fixture, &pid.to_string(), 5, &ring_info(&["file"]));
    }
    assert_eq!(
        fixture.host.registered(|_| true),
        Some(vec!["file".to_owned()]),
        "premise: every table is readable"
    );
    let table = fixture.host.proc.join("3040/fd");
    fs::remove_dir_all(&table).unwrap();
    fs::write(&table, "").unwrap();
    assert_eq!(fixture.host.registered(|_| true), None);
}

/// A `task` directory whose link count reports one task is not listed for
/// an exact pair: the one task holds the process's ID, and the pass reads
/// the table under that ID. The fixture's `task` directory names a second
/// task through a link, which its link count leaves out, so no two listings
/// of it are exact and only the count can answer. A second directory there
/// raises the count to two tasks, and the pass then lists for a pair and
/// fails for want of one.
#[test]
fn a_process_whose_link_count_reports_one_task_is_not_listed_for_an_exact_pair() {
    exact_child::run(
        "bind::rings_tests::a_process_whose_link_count_reports_one_task_is_not_listed_for_an_exact_pair",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            hold_ring(&fixture, "4242", 5, &ring_info(&["file"]));
            let task = fixture.host.proc.join("4242/task");
            symlink("4242", task.join("4243")).unwrap();
            assert_eq!(
                fixture.host.registered(|_| true),
                Some(vec!["file".to_owned()]),
                "the link count reports one task, and the pass asked two listings to agree with it"
            );
            fs::create_dir(task.join("4244")).unwrap();
            assert_eq!(
                fixture.host.registered(|_| true),
                None,
                "control: the link count reports two tasks beside three names, and the pass answered"
            );
        },
    );
}

/// A ring's `fdinfo` that lists fewer slots than its count, as the kernel
/// prints beside a submission that holds the ring's lock, is read again, and
/// the reading that lists the table whole decides. The record here holds
/// the count alone when the check first opens it. A listener holds the
/// reader inside that open while the case puts a record that lists the
/// namespace at the path, so the first read returns the count alone, from
/// the file the reader opened, and every later read lists the namespace.
#[test]
fn a_ring_table_listed_short_once_is_read_again() {
    exact_child::run(
        "bind::rings_tests::a_ring_table_listed_short_once_is_read_again",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let short = "pos:\t0\nUserFiles:\t1\nUserBufs:\t0\n";
            hold_ring(&fixture, "4242", 5, short);
            let info = fs::canonicalize(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
            let whole = fixture.root.join("whole");
            fs::write(&whole, ring_info(&["nvme1n1"])).unwrap();
            let mut replaced = false;
            let checked = held_at_opens(
                || fixture.host.check_unused("nvme1n1").map(drop),
                |open| {
                    if open == info && !replaced {
                        replaced = true;
                        fs::rename(&whole, &info).unwrap();
                    }
                },
            );
            assert!(
                replaced,
                "premise: the check's first open of the record was held"
            );
            assert_eq!(
                checked,
                Err(IdentityError::InUse("nvme1n1".into())),
                "a ring whose table one read listed short"
            );
        },
    );
}

/// A ring that holds the namespace registered and moves to an unlisted
/// descriptor number during every pass over its table shows a sign of a move
/// in each pass, so the ring reading goes on to its bound of passes and the
/// check has no answer. Each pass reads the `fdinfo` of an empty ring listed
/// first. A listener holds the reader inside its open of that record, and
/// the ring moves there, to a number the pass's listing did not return, so
/// its old number reads `ENOENT`. The refusal shows that each pass that saw
/// a number vanish was followed by another, up to the bound.
#[test]
fn a_ring_that_moves_during_every_pass_leaves_the_check_without_an_answer() {
    exact_child::run(
        "bind::rings_tests::a_ring_that_moves_during_every_pass_leaves_the_check_without_an_answer",
        CHILD_DEADLINE,
        a_ring_moves_during_every_pass,
    );
}

fn a_ring_moves_during_every_pass() {
    let fixture = Fixture::new(4096);
    let table = fixture.root.join("proc/4242/fd");
    let info = fixture.root.join("proc/4242/fdinfo");
    for fd in [5, 9] {
        hold_ring(&fixture, "4242", fd, &ring_info(&[]));
    }
    let listed = |table: &Path| -> Vec<String> {
        fs::read_dir(table)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
            .collect()
    };
    let [pause, ring] = <[String; 2]>::try_from(listed(&table)).unwrap();
    fs::write(info.join(&ring), ring_info(&["nvme1n1"])).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the ring listed last is found"
    );
    let paused = fs::canonicalize(info.join(&pause)).unwrap();
    let shift = |from: &str, to: &str| {
        fs::rename(table.join(from), table.join(to)).unwrap();
        fs::rename(info.join(from), info.join(to)).unwrap();
    };
    let mut at = ring;
    let mut moves = 0u32;
    let checked = held_at_opens(
        || fixture.host.check_unused("nvme1n1").map(drop),
        |open| {
            if open != paused {
                return;
            }
            // The ring moves to a number the next listing yields after the empty ring.
            let mut moved = false;
            for number in 100 * (moves + 1)..100 * (moves + 2) {
                let to = number.to_string();
                shift(&at, &to);
                if listed(&table) != [pause.clone(), to.clone()] {
                    fs::rename(table.join(&pause), table.join("renamed")).unwrap();
                    fs::rename(table.join("renamed"), table.join(&pause)).unwrap();
                }
                if listed(&table) == [pause.clone(), to.clone()] {
                    at = to;
                    moved = true;
                    break;
                }
                shift(&to, &at);
            }
            assert!(moved, "premise: no number lists after the empty ring");
            moves += 1;
        },
    );
    assert!(
        moves >= 2,
        "premise: the ring moved during the check, {moves} times"
    );
    assert_eq!(
        fs::read_to_string(info.join(&at)).unwrap(),
        ring_info(&["nvme1n1"]),
        "premise: the ring holds the namespace under its last number"
    );
    assert_eq!(
        checked,
        Err(IdentityError::Unverifiable("rings-passes")),
        "a ring that moved during every pass, {moves} times"
    );
    assert_eq!(
        checked.map_err(|refusal| format!("kestrike-bind: {}", BindError::Identity(refusal))),
        Err("kestrike-bind: identity: unverifiable what=rings-passes".to_owned()),
        "the line the tool prints for the check's refusal"
    );
}

/// A table whose passes each find rings at other numbers than the pass before,
/// with no descriptor vanishing, is read again until the bound of passes, and
/// the check then has no answer. The table lists a file, an empty ring, the
/// ring that holds the namespace and a second empty ring. A listener holds the
/// reader inside its open of each empty ring's `fdinfo`. In each pass, at the
/// open of the first empty ring's, the holding ring moves onto the file's
/// number, which the pass has read, and its old number takes a file in odd
/// passes and an empty ring in even ones; at the open of the second empty
/// ring's, the ring moves back. Every read succeeds, the ring is a descriptor
/// of the process at every instant, and no pass reads it. The refusal shows
/// that each pass whose ring numbers differ from the pass before is followed
/// by another, up to the bound.
#[test]
fn a_table_whose_rings_change_numbers_in_every_pass_leaves_the_check_without_an_answer() {
    exact_child::run(
        "bind::rings_tests::a_table_whose_rings_change_numbers_in_every_pass_leaves_the_check_without_an_answer",
        CHILD_DEADLINE,
        a_table_s_rings_change_numbers_in_every_pass,
    );
}

fn a_table_s_rings_change_numbers_in_every_pass() {
    let fixture = Fixture::new(4096);
    fixture.file("var/log", "");
    let log = fixture.root.join("var/log");
    let table = fixture.root.join("proc/4242/fd");
    let info = fixture.root.join("proc/4242/fdinfo");
    for fd in [5, 9, 13, 17] {
        hold_ring(&fixture, "4242", fd, &ring_info(&[]));
    }
    let listed = |table: &Path| -> Vec<String> {
        fs::read_dir(table)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
            .collect()
    };
    let order = listed(&table);
    let [file, first, ring, second] = <[String; 4]>::try_from(order.clone()).unwrap();
    // Puts `target` as the link at `number` in one step, which keeps the number's place in the listing.
    let staged = fixture.root.join("staged");
    let place = {
        let (table, staged, order) = (table.clone(), staged.clone(), order.clone());
        move |number: &str, target: &Path| {
            symlink(target, &staged).unwrap();
            fs::rename(&staged, table.join(number)).unwrap();
            let now: Vec<String> = fs::read_dir(&table)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
                .collect();
            assert_eq!(
                now, order,
                "premise: a replaced link keeps its place in the listing"
            );
        }
    };
    let ring_link = Path::new("anon_inode:[io_uring]");
    place(&file, &log);
    fs::remove_file(info.join(&file)).unwrap();
    fs::write(info.join(&ring), ring_info(&["nvme1n1"])).unwrap();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the ring is found while nothing moves"
    );
    let leave = fs::canonicalize(info.join(&first)).unwrap();
    let back = fs::canonicalize(info.join(&second)).unwrap();
    let mut passes = 0u32;
    let checked = held_at_opens(
        || fixture.host.check_unused("nvme1n1").map(drop),
        |open| {
            if open == leave {
                passes += 1;
                // The file's number holds the ring before the ring's old number lets it go.
                fs::write(info.join(&file), ring_info(&["nvme1n1"])).unwrap();
                place(&file, ring_link);
                if !passes.is_multiple_of(2) {
                    place(&ring, &log);
                    fs::remove_file(info.join(&ring)).unwrap();
                } else {
                    fs::write(info.join(&ring), ring_info(&[])).unwrap();
                }
            } else if open == back {
                // The ring's old number holds the ring again before the file's number lets it go.
                fs::write(info.join(&ring), ring_info(&["nvme1n1"])).unwrap();
                place(&ring, ring_link);
                place(&file, &log);
                fs::remove_file(info.join(&file)).unwrap();
            }
        },
    );
    assert!(
        passes >= 8,
        "premise: the ring moved in every pass, {passes} passes"
    );
    assert_eq!(
        checked,
        Err(IdentityError::Unverifiable("rings-passes")),
        "a table whose rings changed numbers in each of {passes} passes"
    );
}

/// A process under an ID an earlier round listed with another start tick is
/// one no round listed, so a round reads its rings. Here the process under
/// the ID in the first round started in tick 5 and holds a ring with no
/// registered file; the process under the ID in the second round started in
/// tick 9 and holds a ring that registers the namespace.
#[test]
fn a_ring_of_a_process_under_a_reused_id_is_read() {
    let fixture = Fixture::new(4096);
    let kernel = Kernel::read(&fixture.host.proc);
    let namespace = |name: &str| name == "nvme1n1";
    let (mut seen, mut kept) = (BTreeSet::new(), BTreeSet::new());
    fixture.thread_started(4242, 4242, 5);
    hold_ring(&fixture, "4242", 5, &ring_info(&[]));
    let first = fixture
        .host
        .ring_round(kernel, &namespace, &mut seen, &mut kept);
    assert_eq!(first, Ok(()));
    assert!(
        kept.is_empty(),
        "premise: the first process's ring is empty"
    );
    fs::remove_dir_all(fixture.host.proc.join("4242")).unwrap();
    fixture.thread_started(4242, 4242, 9);
    hold_ring(&fixture, "4242", 5, &ring_info(&["/dev/nvme1n1"]));
    let second = fixture
        .host
        .ring_round(kernel, &namespace, &mut seen, &mut kept);
    assert_eq!(second, Ok(()));
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    assert_eq!(kept, ["nvme1n1"]);
}

/// A process without a start tick under an ID an earlier round listed
/// without one may be that round's process or one the host gave its ID
/// since, so the round fails and the pass has no answer. One listing of a
/// process without a start tick completes and reads its rings. A process
/// with a start tick under that ID is one no round listed, and a round that
/// lists it again with the same tick adds no process.
#[test]
fn a_process_without_a_start_tick_under_an_id_listed_without_one_fails_the_pass() {
    let fixture = Fixture::new(4096);
    let kernel = Kernel::read(&fixture.host.proc);
    let namespace = |name: &str| name == "nvme1n1";
    let round = |seen: &mut BTreeSet<_>| {
        let mut kept = BTreeSet::new();
        let round = fixture.host.ring_round(kernel, &namespace, seen, &mut kept);
        round.map(|()| kept.into_iter().collect::<Vec<_>>())
    };
    hold_ring(&fixture, "4242", 5, &ring_info(&["/dev/nvme1n1"]));
    let registered = Some(vec!["nvme1n1".to_owned()]);
    assert_eq!(
        fixture.host.registered(namespace),
        registered,
        "premise: the pass answers while the process shows a start tick"
    );
    fs::remove_file(fixture.host.proc.join("4242/task/4242/stat")).unwrap();
    let mut seen = BTreeSet::new();
    assert_eq!(
        round(&mut seen).ok(),
        registered,
        "one listing without a tick"
    );
    assert_eq!(
        round(&mut seen),
        Err(Unanswered::Unread),
        "a second listing without a tick"
    );
    assert_eq!(fixture.host.registered(namespace), None);
    fixture.thread_started(4242, 4242, 9);
    assert_eq!(round(&mut seen).ok(), registered, "a process with a tick");
    assert_eq!(round(&mut seen), Ok(Vec::new()), "the same process");
    assert_eq!(seen.len(), 2);
}

/// A ring whose `fdinfo` shows a count and no slot at every read may hide
/// the namespace, so the ring pass reads it again up to its bound on the
/// reads of one ring and then has no answer. The check prints that cause
/// under the rings' reads label.
#[test]
fn a_ring_listed_short_at_every_read_refuses_under_the_reads_label() {
    let fixture = Fixture::new(4096);
    let unlisted = ring_info(&["a", "b"]).replace("    0: a\n    1: b\n", "");
    assert_eq!(
        registered_files(&unlisted, false),
        None,
        "premise: the text lists the table short"
    );
    hold_ring(&fixture, "4242", 5, &unlisted);
    for closing in [false, true] {
        let refused = fixture.host.registered_through(|_| true, closing);
        assert_eq!(refused, Err(Unanswered::Reads), "closing passes: {closing}");
        assert_eq!(
            refused.map_err(|cause| printed(ring_label(cause))),
            Err("kestrike-bind: identity: unverifiable what=rings-reads".to_owned())
        );
    }
}

/// A ring whose `fdinfo` is missing while its descriptor's link still
/// reads as a ring's is a ring whose table no pass read, so every pass
/// over its task's table counts as moved, and the reading refuses at its
/// bound of passes under the rings' passes label, with closing passes and
/// without. A reading that took the missing record for a ring that had
/// vanished would answer without the ring's table, which here holds the
/// namespace. Controls: with the link gone as well, the ring has left the
/// table and the reading answers without it; and a record that is missing
/// in one pass and stands in the next is read with its names. For the
/// second control the table holds two rings: the predicate writes the
/// record of the ring listed first as the pass reads the ring listed
/// behind it, so that record is missing through the first pass alone.
#[test]
fn a_ring_whose_record_is_missing_while_its_link_stands_refuses_under_the_passes_label() {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
    assert_eq!(
        fixture.host.registered_through(|_| true, false),
        Ok(vec!["nvme1n1".to_owned()]),
        "premise: the ring's table is read while its record stands"
    );
    fs::remove_file(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
    for closing in [false, true] {
        let refused = fixture.host.registered_through(|_| true, closing);
        assert_eq!(
            refused,
            Err(Unanswered::Passes),
            "a ring's link with no record, closing passes: {closing}"
        );
        assert_eq!(
            refused.map_err(|cause| printed(ring_label(cause))),
            Err("kestrike-bind: identity: unverifiable what=rings-passes".to_owned())
        );
    }
    fs::remove_file(fixture.host.proc.join("4242/fd/5")).unwrap();
    for closing in [false, true] {
        assert_eq!(
            fixture.host.registered_through(|_| true, closing),
            Ok(Vec::new()),
            "control: a ring that left the table with its record, closing passes: {closing}"
        );
    }

    let fixture = Fixture::new(4096);
    for fd in [5, 9] {
        hold_ring(&fixture, "4242", fd, &ring_info(&["listed-behind"]));
    }
    let listed: Vec<String> = fs::read_dir(fixture.host.proc.join("4242/fd"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        .collect();
    let [first, _behind] = <[String; 2]>::try_from(listed).unwrap();
    let record = fixture.host.proc.join("4242/fdinfo").join(first);
    fs::remove_file(&record).unwrap();
    let written = AtomicBool::new(false);
    let appearing = |name: &str| {
        if name == "listed-behind" && !written.swap(true, Ordering::SeqCst) {
            assert!(
                !record.exists(),
                "premise: the record is missing as the pass reads the ring behind it"
            );
            fs::write(&record, ring_info(&["listed-first"])).unwrap();
        }
        true
    };
    assert_eq!(
        fixture.host.registered_through(appearing, false),
        Ok(vec!["listed-behind".to_owned(), "listed-first".to_owned()]),
        "control: a record that is missing in one pass and stands in the next"
    );
    assert!(
        written.load(Ordering::SeqCst),
        "premise: a pass read the ring listed behind the missing record"
    );
}

/// The call on a ring's open record that [`missing_behind_its_open`] fails.
#[derive(Clone, Copy, Debug)]
enum Missing {
    /// The query of the open file's type.
    Type,
    /// A read of a piece of the record.
    Read,
    /// Neither call.
    Nothing,
}

/// Runs `body` under the listener of [`listened_behind_opens`], which
/// judges two kinds of call: a query of an open descriptor's own
/// attributes, and a read of the piece a ring's record is read through.
/// The call `missing` names fails with `ENOENT` where its descriptor is
/// open on `record`, a path as the kernel shows it; every other reported
/// call runs. Returns `body`'s value and the count of calls failed so.
fn missing_behind_its_open<T: Send>(
    record: &Path,
    missing: Missing,
    body: impl FnOnce() -> T + Send,
) -> (T, usize) {
    let named = match missing {
        Missing::Type => Some(libc::SYS_statx),
        Missing::Read => Some(libc::SYS_read),
        Missing::Nothing => None,
    };
    let mut failed = 0;
    let value = listened_behind_opens(body, |call, open| {
        (Some(call) == named && open == record).then(|| {
            failed += 1;
            libc::ENOENT
        })
    });
    (value, failed)
}

/// A ring's record can be missing behind an open that succeeded: the query
/// of the open file's type, or a read of it, answers `ENOENT`, as procfs
/// can for a descriptor that closed behind the open. Either reaches the
/// reading as a missing record, and while the ring's link stands no pass
/// read the ring's table, so the reading refuses at its bound of sixteen
/// passes under the rings' passes label. The record here stands and holds
/// the namespace, and a listener fails the one call on it with `ENOENT`
/// in the kernel's place, once in each pass. Control: under the same
/// listener with neither call failed, the reading reads the record.
#[test]
fn a_ring_whose_open_record_reads_as_missing_refuses_under_the_passes_label() {
    exact_child::run(
        "bind::rings_tests::a_ring_whose_open_record_reads_as_missing_refuses_under_the_passes_label",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
            let record = fs::canonicalize(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
            let reading = || fixture.host.registered_through(|_| true, false);
            let read = Ok(vec!["nvme1n1".to_owned()]);
            assert_eq!(
                missing_behind_its_open(&record, Missing::Nothing, reading),
                (read, 0),
                "control: the record under a listener that fails no call"
            );
            let rows = [Missing::Type, Missing::Read]
                .map(|missing| missing_behind_its_open(&record, missing, reading));
            assert_eq!(
                rows,
                [(Err(Unanswered::Passes), 16), (Err(Unanswered::Passes), 16)],
                "the reading and the calls failed, where the type query is missing and where a \
                 read is"
            );
            assert_eq!(
                printed(ring_label(Unanswered::Passes)),
                "kestrike-bind: identity: unverifiable what=rings-passes"
            );
        },
    );
}

/// The `fdinfo` of a descriptor open on a file that is no ring: it holds
/// no count of registered files and ends at a line's end.
const FILE_INFO: &str = "pos:\t0\nflags:\t0100002\nmnt_id:\t17\nino:\t1057\n";

/// What stands at a ring's number once the reader has read the number's
/// link as a ring's, from ahead of its open of the number's record on.
#[derive(Clone, Copy, Debug)]
enum Taken {
    /// Another file's link, with no ring left in the table.
    Left,
    /// Another file's link, with the ring at another number of the table.
    Moved,
    /// The ring's own link.
    Stands,
    /// A file that is no link, so a read of the link fails while the task
    /// stands.
    Unreadable,
}

/// What a ring reading answers for the namespace's name over a table whose
/// number 5 holds a ring with the namespace registered, where `taken`
/// stands at the number, and the record of a file that is no ring under
/// it, from the reader's first open of that record on. A listener holds
/// the reader ahead of that open, behind its read of the number's link as
/// a ring's, and the case changes the table there, as a process does that
/// closes the ring and opens a file between the two.
fn read_behind_a_number_taken(taken: Taken) -> Result<Vec<String>, Unanswered> {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
    fixture.file("var/log", "");
    let reading = || (fixture.host).registered_through(|name| name == "nvme1n1", false);
    assert_eq!(
        reading(),
        Ok(vec!["nvme1n1".to_owned()]),
        "premise: the ring is read while it stands at its number"
    );
    let number = fixture.host.proc.join("4242/fd/5");
    let record = fixture.host.proc.join("4242/fdinfo/5");
    let mut changed = false;
    let answer = watched(reading, |open| {
        if open != record || changed {
            return;
        }
        changed = true;
        fs::write(&record, FILE_INFO).unwrap();
        match taken {
            Taken::Stands => return,
            Taken::Left | Taken::Moved => {
                fs::remove_file(&number).unwrap();
                symlink(fixture.root.join("var/log"), &number).unwrap();
            }
            Taken::Unreadable => {
                fs::remove_file(&number).unwrap();
                fs::write(&number, "").unwrap();
            }
        }
        if matches!(taken, Taken::Moved) {
            hold_ring(&fixture, "4242", 9, &ring_info(&["nvme1n1"]));
        }
    });
    assert!(
        changed,
        "premise: the reader opened the record of the number it read as a ring's"
    );
    answer
}

/// A number whose record shows no table at every read, and whose link no
/// longer reads as a ring's behind those reads, held a ring that left it:
/// the process closed the ring, another file took the number, and the
/// record the reader opened by its path is that file's, which holds no
/// count. The reading goes on with its passes. With no ring left in the
/// table it answers without one, and with the ring at another number it
/// reads the ring there and answers with the namespace's name. A reading
/// that ended on the reads of such a record would refuse under the rings'
/// reads label where no ring is busy. Controls: the same record under a
/// link that still reads as a ring's is a ring that showed no table, and
/// the reading refuses under that label; and where the number's link
/// cannot be read behind the reads, the reading refuses as unread, as it
/// does for any link it cannot read, and does not take the ring for one
/// that left.
#[test]
fn a_number_another_file_took_behind_its_link_s_read_is_a_ring_that_left_it() {
    exact_child::run(
        "bind::rings_tests::a_number_another_file_took_behind_its_link_s_read_is_a_ring_that_left_it",
        CHILD_DEADLINE,
        || {
            let taken = [Taken::Left, Taken::Moved, Taken::Stands, Taken::Unreadable];
            assert_eq!(
                taken.map(read_behind_a_number_taken),
                [
                    Ok(Vec::new()),
                    Ok(vec!["nvme1n1".to_owned()]),
                    Err(Unanswered::Reads),
                    Err(Unanswered::Unread),
                ],
                "the reading where the number holds {taken:?}"
            );
            assert_eq!(
                printed(ring_label(Unanswered::Reads)),
                "kestrike-bind: identity: unverifiable what=rings-reads"
            );
        },
    );
}

/// A number whose record showed no table at every read, and whose link
/// then names no ring, is a sign of a move at every pass that finds it so:
/// the pass saw a ring there and read no table of it. The ring here holds
/// the namespace registered and stands at one of two numbers, with another
/// file at the other. Behind each read of its number's link as a ring's,
/// ahead of the open of the number's record, the ring leaves for the other
/// number and the file takes the number it left: the record the reader
/// opens is the file's, which shows no table at every read, and the
/// number's link names no ring behind those reads. At the next read of a
/// link the ring stands at a number again and leaves it the same way.
/// Every pass meets that pair, reads that showed no table and then a link
/// that names no ring, so the passes go on to their bound of sixteen and
/// the reading refuses under the rings' passes label. A reading that took
/// such a number for a sign the first time alone would settle on two
/// passes that name the same numbers and answer without the namespace,
/// which the ring holds throughout.
#[test]
fn a_ring_that_leaves_its_number_behind_each_read_of_its_link_refuses_under_the_passes_label() {
    exact_child::run(
        "bind::rings_tests::a_ring_that_leaves_its_number_behind_each_read_of_its_link_refuses_under_the_passes_label",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
            fixture.file("var/log", "");
            let log = fixture.root.join("var/log");
            let table = fixture.host.proc.join("4242/fd");
            let info = fixture.host.proc.join("4242/fdinfo");
            symlink(&log, table.join("9")).unwrap();
            fs::write(info.join("9"), FILE_INFO).unwrap();
            let reading = || (fixture.host).registered_through(|name| name == "nvme1n1", false);
            assert_eq!(
                reading(),
                Ok(vec!["nvme1n1".to_owned()]),
                "premise: the ring is read while it stands at its number"
            );
            // The ring at the number `ring` and the other file at `file`.
            let stand = |ring: &str, file: &str| {
                for number in [ring, file] {
                    fs::remove_file(table.join(number)).unwrap();
                }
                symlink("anon_inode:[io_uring]", table.join(ring)).unwrap();
                symlink(&log, table.join(file)).unwrap();
                fs::write(info.join(ring), ring_info(&["nvme1n1"])).unwrap();
                fs::write(info.join(file), FILE_INFO).unwrap();
            };
            let (mut at, mut other) = ("5", "9");
            let mut left = 0;
            let answer = watched(reading, |open| {
                if open != info.join(at) {
                    return;
                }
                stand(other, at);
                std::mem::swap(&mut at, &mut other);
                left += 1;
            });
            assert!(
                left >= 2,
                "premise: the ring left its number behind its link's read, {left} times"
            );
            assert_eq!(
                fs::read_to_string(info.join(at)).unwrap(),
                ring_info(&["nvme1n1"]),
                "premise: the ring holds the namespace under its last number"
            );
            assert_eq!(
                answer,
                Err(Unanswered::Passes),
                "a ring that left its number behind its link's read in every pass, {left} times"
            );
            assert_eq!(
                printed(ring_label(Unanswered::Passes)),
                "kestrike-bind: identity: unverifiable what=rings-passes"
            );
        },
    );
}

/// Runs `body` under the listener of [`listened_behind_opens`], which
/// answers reads of a piece of `record`, a ring's record by its path as
/// the kernel shows it, with an interrupt in the kernel's place, as a
/// host's system call policy can: from the record's first read on,
/// `ahead` reads in a row are interrupted and the next one runs. `at` runs
/// ahead of each interrupt's answer, with the count of reads interrupted
/// up to it. Returns `body`'s value and the count of reads interrupted.
fn interrupted_at_its_reads<T: Send>(
    record: &Path,
    ahead: usize,
    mut at: impl FnMut(usize),
    body: impl FnOnce() -> T + Send,
) -> (T, usize) {
    let (mut reads, mut interrupted) = (0, 0);
    let value = listened_behind_opens(body, |call, open| {
        if call != libc::SYS_read || open != record {
            return None;
        }
        reads += 1;
        (reads % (ahead + 1) != 0).then(|| {
            interrupted += 1;
            at(interrupted);
            libc::EINTR
        })
    });
    (value, interrupted)
}

/// A read of a ring's record that the host interrupts is made again, and
/// the eighth interrupt in a row, with no byte read between them, is the
/// read's error: a policy that answers each read with an interrupt would
/// otherwise hold the reading for as long as it answers so. While the
/// ring's task stands the reading refuses as unread, under the rings'
/// unread label, and reads the ring no further: the listener here
/// interrupts the first eight reads of the record and would let the ninth
/// run, and it answers eight. Controls: seven interrupts ahead of each
/// read that runs, of a record longer than one piece and of its end, cost
/// the reading nothing, since a read that returns bytes sets the count
/// back; and where the task has vanished by the eighth interrupt, here as
/// the listener removes its directory ahead of that answer, the interrupt
/// reaches the reading as a missing record, as every failed read under a
/// vanished task does, and the reading, which has read no byte of the
/// record by then, answers without the ring.
#[test]
fn a_ring_s_record_interrupted_at_eight_reads_in_a_row_refuses_as_unread() {
    exact_child::run(
        "bind::rings_tests::a_ring_s_record_interrupted_at_eight_reads_in_a_row_refuses_as_unread",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
            let record = fs::canonicalize(fixture.host.proc.join("4242/fdinfo/5")).unwrap();
            let reading = || (fixture.host).registered_through(|name| name == "nvme1n1", false);
            let read = Ok(vec!["nvme1n1".to_owned()]);
            assert_eq!(
                interrupted_at_its_reads(&record, 8, |_| {}, reading),
                (Err(Unanswered::Unread), 8),
                "the reading and the reads interrupted, eight interrupts in a row"
            );
            assert_eq!(
                printed(ring_label(Unanswered::Unread)),
                "kestrike-bind: identity: unverifiable what=rings-unread"
            );

            let mut files = vec!["/srv/files/registered"; 1024];
            files.push("/dev/nvme1n1");
            let long = ring_info(&files);
            assert!(
                long.len() > CHUNK,
                "premise: the record, {} bytes, is longer than one piece of the read",
                long.len()
            );
            fixture.file("proc/4242/fdinfo/5", &long);
            let (answer, interrupts) = interrupted_at_its_reads(&record, 7, |_| {}, reading);
            assert_eq!(
                answer, read,
                "control: seven interrupts ahead of each read that runs"
            );
            assert!(
                interrupts >= 3 * 7 && interrupts % 7 == 0,
                "premise: seven interrupts stood ahead of each read of the record's two pieces \
                 and of its end, {interrupts} in all"
            );

            let process = fixture.host.proc.join("4242");
            let vanish = |interrupts| {
                if interrupts == 8 {
                    fs::remove_dir_all(&process).unwrap();
                }
            };
            assert_eq!(
                interrupted_at_its_reads(&record, 8, vanish, reading),
                (Ok(Vec::new()), 8),
                "control: the task vanished by the eighth interrupt"
            );
        },
    );
}

/// A run of the ring pass whose every round lists a process no earlier
/// round listed does not settle, so the pass fails once the run has made
/// its sixteen listings, and the check prints that cause under the rings'
/// listing label. The predicate here enters one more process, with a ring
/// of its own, as the pass reads the ring of the newest one: the listing
/// that named that process has ended by then, so the next round lists it.
#[test]
fn a_run_whose_every_round_lists_a_new_process_refuses_under_the_listing_label() {
    let fixture = Fixture::new(4096);
    let hold = |process: u32| {
        let registered = format!("held-{process}");
        hold_ring(
            &fixture,
            &(4242 + process).to_string(),
            5,
            &ring_info(&[&registered]),
        );
    };
    hold(0);
    let newest = AtomicU32::new(0);
    let entering = |name: &str| {
        let read: u32 = name.strip_prefix("held-").unwrap().parse().unwrap();
        if (newest.compare_exchange(read, read + 1, Ordering::SeqCst, Ordering::SeqCst)).is_ok() {
            hold(read + 1);
        }
        false
    };
    let refused = fixture.host.registered_through(entering, false);
    assert_eq!(refused, Err(Unanswered::Listing));
    assert_eq!(
        newest.load(Ordering::SeqCst),
        16,
        "premise: each of the run's sixteen rounds read one new process"
    );
    assert_eq!(
        refused.map_err(|cause| printed(ring_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=rings-listing".to_owned())
    );
}
