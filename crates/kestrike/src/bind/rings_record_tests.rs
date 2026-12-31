//! A ring reading's read of one ring's `fdinfo`: what a reader holds for a
//! record of any length, which records read as no table, and that two
//! readers of one round read one ring's record one at a time. Each case
//! but one reads files of a fixture through the reader a bind runs, and
//! five also feed a scan a record in two pieces, cut at each of its
//! bytes; the one reads the record the kernel prints for a ring of this
//! process. The byte counts are those of the test allocator on the reading
//! thread, taken from before the read, so the fixture's own text stands
//! outside them.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::ffi::CString;
use std::fmt::Write;
use std::fs::{self, File};
use std::io::{self, Read};
use std::iter;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::thread_listing_tests::{register, ring, unregister};
use super::{CARRY, Kernel, READS, Reader, SCRATCH, Scan, Table, record, registered_files};
use crate::bind::fixture::{
    Fixture, RELEASE, Slots, hold_ring, listened_behind_opens, make_fifo, ring_info,
    ring_info_listing,
};
use crate::bind::host::CHUNK;
use crate::bind::identity::ring_label;
use crate::bind::reading_label_tests::printed;
use crate::bind::walk::{RECORDS, Unanswered};
use crate::exact_child;
use crate::instrument::{live_bytes, peak_bytes, reset_peak};

/// How long a case waits for a reading that must not wait at its record.
const WAIT: Duration = Duration::from_secs(30);

/// The `fdinfo` of a ring whose table lists `slots` files, the last of
/// them `/dev/<last>` and no other under that name. The slot before it
/// names a file under as many directories as it takes for the end of a
/// piece the reader reads to fall inside `last`.
fn listing(slots: usize, last: &str) -> String {
    let mut record = format!("pos:\t0\nflags:\t02000002\nUserFiles:\t{slots}\n");
    for slot in 0..slots - 2 {
        writeln!(record, "{slot:5}: /srv/files/file{slot}").unwrap();
    }
    let lead = format!("{:5}: /srv", slots - 2);
    let tail = format!("/file\n{:5}: /dev/{last}\n", slots - 1);
    let middle = record.len() + lead.len() + tail.len() - 1 - last.len() / 2;
    let directories = (CHUNK - middle % CHUNK) % CHUNK;
    let directories = "/d".repeat(directories / 2) + &"d".repeat(directories % 2);
    let record = record + &lead + &directories + &tail + "UserBufs:\t0\nPollList:\n";
    let name = record.rfind(last).unwrap();
    assert!(
        name / CHUNK < (name + last.len() - 1) / CHUNK,
        "premise: a piece of {CHUNK} bytes ends inside the last slot's name"
    );
    record
}

/// What a reader that accepts the name `wanted` alone reads of `record`,
/// the `fdinfo` of a ring of the fixture's one process: the answer of its
/// reads, the names it kept, and the most bytes the read held live at
/// once beside what the reader held before it, its scratch for the record
/// and the names it kept among them.
fn read(record: &[u8], wanted: &str) -> (Result<Option<()>, Unanswered>, Vec<String>, usize) {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, "");
    let task = fixture.host.proc.join("4242");
    let info = task.join("fdinfo/5");
    fs::write(&info, record).unwrap();
    let matches = |name: &str| name == wanted;
    let turn = Mutex::new(());
    let mut reader = Reader::new(Kernel::read(&fixture.host.proc), &matches, &turn);
    let before = live_bytes();
    reset_peak();
    let read = reader.ring_names(&task, &info);
    let peak = peak_bytes().wrapping_sub(before);
    (read, reader.names.into_iter().collect(), peak)
}

/// A reader holds for a ring's record the piece it reads it through, the
/// carry of one name and the names it keeps, whatever the record's length:
/// a table of three slots and one of a million read under the one ceiling
/// and hold the same bytes, with the wanted name in the last slot alone,
/// split between two pieces, and with no slot under the wanted name.
#[test]
fn a_record_is_read_under_one_ceiling_whatever_its_length() {
    let mut peaks = Vec::new();
    for slots in [3, 1_000_000] {
        let record = listing(slots, "nvme1n1");
        for (wanted, kept) in [("nvme1n1", vec!["nvme1n1".to_owned()]), ("nvme9n9", vec![])] {
            let (read, names, peak) = self::read(record.as_bytes(), wanted);
            println!(
                "a record of {slots} slots, {} bytes, read for {wanted}: {peak} bytes live at \
                 once, under a ceiling of {SCRATCH}",
                record.len()
            );
            assert_eq!(
                (read, names),
                (Ok(Some(())), kept),
                "{slots} slots, {wanted}"
            );
            assert!(
                peak <= SCRATCH,
                "a record of {slots} slots, {} bytes, read for {wanted}, held {peak} bytes live \
                 at once, above the ceiling of {SCRATCH}",
                record.len()
            );
            peaks.push(peak);
        }
    }
    assert!(
        peaks.iter().all(|peak| *peak >= CHUNK + CARRY),
        "premise: each count holds the reader's piece and its carry, {peaks:?}"
    );
    assert_eq!(
        peaks[..2],
        peaks[2..],
        "the bytes held at three slots and at a million"
    );
}

/// The ceiling counts a name as text, three bytes for each byte of a name
/// outside UTF-8, and a name of [`CARRY`] such bytes takes all of it. A
/// slot's last component one byte longer, as a FUSE mount can hold one, is
/// none the reader hands over: no name a reading asks for is that long, so
/// the slot is passed over with no name kept and the record reads whole,
/// as a line of any length ahead of the name's last `/` is read through,
/// a component above the carry among it, as the two cases below hold.
#[test]
fn a_name_that_fills_the_carry_is_read_and_a_longer_one_is_passed_over() {
    let slot = |name: &[u8]| {
        let mut record = b"UserFiles:\t1\n    0: /".to_vec();
        record.extend_from_slice(&b"d/".repeat(2 * CARRY));
        record.extend_from_slice(name);
        record.push(b'\n');
        record
    };
    let (read, names, peak) = self::read(&slot(&[0xff; CARRY]), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), Vec::new()));
    assert!(
        (SCRATCH - CARRY..=SCRATCH).contains(&peak),
        "a name of {CARRY} bytes outside UTF-8 held {peak} bytes live at once, the ceiling is \
         {SCRATCH}"
    );
    let (read, names, _) = self::read(&slot(&[b'n'; CARRY]), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), Vec::new()));
    let (read, names, _) = self::read(&slot(&[b'n'; CARRY + 1]), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), Vec::new()));
}

/// A path component ahead of a slot's last `/` can pass the carry: a FUSE
/// mount can hold a name that the kernel prints as more than [`CARRY`]
/// bytes, each byte as itself or as an escape of four. The scan reads past
/// such a component with no byte of it kept and hands over the slot's
/// last component, so the record reads whole under the ceiling. The
/// directory here is 1,025 spaces, 4,100 bytes as printed, above the
/// namespace's node. The same record fed one byte a piece hands over the
/// same name.
#[test]
fn a_path_component_above_the_carry_ahead_of_a_slot_s_last_is_read_past() {
    let parent = "\\040".repeat(1025);
    assert!(
        parent.len() > CARRY,
        "premise: the directory's printed text passes the carry"
    );
    let record = format!("UserFiles:\t1\n    0: /{parent}/nvme1n1\n");
    let (read, names, peak) = self::read(record.as_bytes(), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), vec!["nvme1n1".to_owned()]));
    assert!(
        peak <= SCRATCH,
        "a slot under a directory of {} bytes held {peak} bytes live at once, above the ceiling \
         of {SCRATCH}",
        parent.len()
    );
    assert_eq!(registered_files(&record, false), Some(vec!["nvme1n1"]));
}

/// What a scan makes of a record fed as `pieces`: what the record reads
/// as, and the names the scan hands over. The scan's carry is one of
/// [`CARRY`] bytes, and the call asserts that the scan left it no larger.
fn scanned<'p>(pieces: impl IntoIterator<Item = &'p [u8]>) -> (Table, Vec<String>) {
    let (mut carry, mut names) = (Vec::with_capacity(CARRY), Vec::new());
    let room = carry.capacity();
    let mut scan = Scan::new(false, &mut carry);
    let mut read = None;
    for piece in pieces {
        let keep = |name: &[u8]| names.push(String::from_utf8_lossy(name).into_owned());
        if scan.feed(piece, keep).is_break() {
            read = Some(Table::Unread);
            break;
        }
    }
    let read = read.unwrap_or_else(|| scan.end());
    assert_eq!(carry.capacity(), room, "the scan's carry grew");
    (read, names)
}

/// A parent directory whose printed text passes the carry and spans pieces
/// of the read costs the reading none of the table. The slot's last
/// component is judged whole, kept where it matches and passed where it
/// does not; a slot behind such a slot is judged as any other; and the
/// read stays under the ceiling. The kernel's mark comes off a last
/// component behind such a parent as behind any other, where the slot's
/// text begins with a `/` and where the long component begins it. No
/// answer comes from a part of a line or of a name: a record cut inside
/// the long parent reads as unread, and a slot whose last component
/// passes the carry and ends in the device's name is passed over with no
/// name kept, since the scan matches no name by its tail. Nor does the
/// place of a piece's end change what the scan hands over: a record cut
/// into two pieces at each of its bytes, one of them inside the long
/// parent at every place, hands over both slots' names each time.
#[test]
fn a_parent_above_the_carry_that_spans_pieces_costs_no_slot_its_name() {
    let parent = "p".repeat(2 * CHUNK);
    let kept = vec!["nvme1n1".to_owned()];
    let under_parent = |name: &str| format!("UserFiles:\t1\n    0: /{parent}/{name}\n");
    for (record, names) in [
        (under_parent("other"), Vec::new()),
        (under_parent("nvme1n1"), kept.clone()),
        (under_parent("nvme1n1\\040(deleted)"), kept.clone()),
        (
            format!("UserFiles:\t1\n    0: {parent}/nvme1n1\\040(deleted)\n"),
            kept.clone(),
        ),
        (
            format!("UserFiles:\t2\n    0: /{parent}/other\n    1: /dev/nvme1n1\n"),
            kept,
        ),
    ] {
        let (read, read_names, peak) = self::read(record.as_bytes(), "nvme1n1");
        assert_eq!(
            (read, read_names),
            (Ok(Some(())), names),
            "{}",
            &record[record.len() - 40..]
        );
        assert!(
            peak <= SCRATCH,
            "a slot under a parent of {} bytes held {peak} bytes live at once, above the ceiling \
             of {SCRATCH}",
            parent.len()
        );
    }

    let whole = under_parent("nvme1n1");
    let cut = &whole.as_bytes()[..whole.len() - parent.len() / 2];
    let (read, names, _) = self::read(cut, "nvme1n1");
    assert_eq!(
        (read, names),
        (Err(Unanswered::Unread), Vec::new()),
        "control: a record cut inside the long parent"
    );
    let tail = format!("UserFiles:\t1\n    0: /dev/{}nvme1n1\n", "x".repeat(CARRY));
    let (read, names, _) = self::read(tail.as_bytes(), "nvme1n1");
    assert_eq!(
        (read, names),
        (Ok(Some(())), Vec::new()),
        "control: a last component above the carry that ends in the device's name"
    );

    let long = "q".repeat(CARRY + 4);
    let record = format!("UserFiles:\t2\n    0: /{long}/nvme1n1\n    1: /dev/other\n");
    let record = record.as_bytes();
    for cut in 0..=record.len() {
        let (read, names) = scanned([&record[..cut], &record[cut..]]);
        assert_eq!(
            (read, names),
            (Table::Whole, vec!["nvme1n1".to_owned(), "other".to_owned()]),
            "the record cut into two pieces at byte {cut}"
        );
    }
}

/// The ceiling bounds a reader's scratch for a record and stands beside
/// the names the reader keeps. A record whose first slot holds the wanted
/// name and whose second holds a name of [`CARRY`] bytes outside UTF-8
/// fills the scratch while the reader holds the first name, so the read
/// holds more than [`SCRATCH`] bytes live at once: the ceiling and what
/// the kept name takes, no more. What a kept name takes is the difference
/// between two reads of one slot, one that keeps its name and one that
/// keeps none.
#[test]
fn a_kept_name_is_held_beside_the_scratch_of_a_record_that_fills_it() {
    let record = |names: &[&[u8]]| {
        let mut record = format!("UserFiles:\t{}\n", names.len()).into_bytes();
        for (slot, name) in names.iter().enumerate() {
            record.extend_from_slice(format!("{slot:5}: /dev/").as_bytes());
            record.extend_from_slice(name);
            record.push(b'\n');
        }
        record
    };
    let kept = vec!["nvme1n1".to_owned()];
    let (read, names, with_name) = self::read(&record(&[b"nvme1n1"]), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), kept.clone()));
    let (read, names, without) = self::read(&record(&[b"nvme9n9"]), "nvme1n1");
    assert_eq!((read, names), (Ok(Some(())), Vec::new()));
    let name = with_name.saturating_sub(without);
    assert!(
        name > 0,
        "premise: a kept name takes bytes beside the scratch, {with_name} against {without}"
    );
    let filled = record(&[b"nvme1n1", &[0xff; CARRY]]);
    let (read, names, peak) = self::read(&filled, "nvme1n1");
    println!(
        "a kept name takes {name} bytes; behind it a name of {CARRY} bytes outside UTF-8 held \
         {peak} bytes live at once, beside a ceiling of {SCRATCH}"
    );
    assert_eq!((read, names), (Ok(Some(())), kept));
    assert!(
        peak > SCRATCH,
        "premise: the record fills the scratch behind a kept name, {peak} bytes live at once"
    );
    assert!(
        peak - name <= SCRATCH,
        "beside a kept name of {name} bytes the read held {} bytes live at once, above the \
         ceiling of {SCRATCH}",
        peak - name
    );
}

/// A record the reader cannot open as a regular file refuses the reading
/// while its task is present, and the reading does not wait for it: a FIFO
/// no writer holds, a device and a directory, each behind a link at the
/// record's path, read as unread within the wait. procfs gives a
/// descriptor's own record as a regular file, which the reader opens.
#[test]
fn a_record_that_is_no_regular_file_refuses_the_reading_without_a_wait() {
    let fixture = Fixture::new(4096);
    let own = fs::File::open(&fixture.root).unwrap();
    let printed_by_procfs = format!("/proc/self/fdinfo/{}", own.as_raw_fd());
    assert!(
        record(Path::new(&printed_by_procfs)).is_ok(),
        "premise: procfs gives the record of a descriptor as a regular file"
    );
    hold_ring(&fixture, "4242", 5, &ring_info(&["nvme1n1"]));
    let reading = || fixture.host.registered_through(|_| true, false);
    assert_eq!(reading(), Ok(vec!["nvme1n1".to_owned()]), "premise");
    let info = fixture.host.proc.join("4242/fdinfo/5");
    let pipe = fixture.root.join("pipe");
    make_fifo(&pipe);
    for other in [
        pipe.as_path(),
        Path::new("/dev/null"),
        fixture.root.as_path(),
    ] {
        fs::remove_file(&info).unwrap();
        symlink(other, &info).unwrap();
        let refused = thread::scope(|scope| {
            let (answer, answered) = mpsc::channel();
            scope.spawn(move || answer.send(reading()));
            let refused = answered.recv_timeout(WAIT);
            if refused.is_err() {
                // A reading that waits at the FIFO ends on a writer's open
                // and reads a regular file from then on.
                fs::remove_file(&info).unwrap();
                fs::write(&info, "").unwrap();
                let mut write = fs::OpenOptions::new();
                let write = write.write(true).custom_flags(libc::O_NONBLOCK);
                drop(write.open(&pipe));
            }
            refused
        });
        assert_eq!(refused, Ok(Err(Unanswered::Unread)), "{}", other.display());
    }
    assert_eq!(
        printed(ring_label(Unanswered::Unread)),
        "kestrike-bind: identity: unverifiable what=rings-unread"
    );
}

/// A record that ends inside a line behind its count may be cut inside a
/// slot's name, so it reads as unread and never as a table that lacks the
/// name: here each cut of a record that lists the namespace in its last
/// slot, in the count, in a slot's blank text, digits and name, and behind
/// a name with no line end. The record whole lists the namespace.
#[test]
fn a_record_that_ends_inside_a_line_behind_its_count_reads_as_unread() {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, "");
    let info = fixture.host.proc.join("4242/fdinfo/5");
    let whole = ring_info(&["a", "/dev/nvme1n1"]);
    let reading = |record: &str| {
        fs::write(&info, record).unwrap();
        (fixture.host).registered_through(|name| name == "nvme1n1", false)
    };
    assert_eq!(reading(&whole), Ok(vec!["nvme1n1".to_owned()]), "premise");
    for cut in [
        "    0: a\n    1: /dev/nvme1n",
        "    0: a\n    1: /dev/nvme1n1",
        "    0: a\n    1:",
        "    0: a\n    1",
        "    0: a\n  ",
        "UserFiles:\t2",
        "    1: /dev/nvme1n1\nUserBufs:",
    ] {
        let record = &whole[..whole.find(cut).unwrap() + cut.len()];
        assert_eq!(reading(record), Err(Unanswered::Unread), "{record:?}");
        assert_eq!(registered_files(record, true), None, "{record:?}");
    }
}

/// A count that does not parse shows no table, and no later read of the
/// ring is owed one, so the reading refuses at once as unread where a
/// count with no slot behind it is read again and refuses under the reads'
/// label. A count the kernel prints parses with blank text around it.
#[test]
fn a_count_that_does_not_parse_refuses_the_reading_as_unread() {
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, "");
    let info = fixture.host.proc.join("4242/fdinfo/5");
    let reading = |count: &str| {
        let counted = format!("UserFiles:{count}\n");
        fs::write(
            &info,
            ring_info(&["a"]).replace("UserFiles:\t1\n", &counted),
        )
        .unwrap();
        fixture.host.registered_through(|_| true, false)
    };
    for parsed in ["\t1", " 1 \r", "\t+1", "1"] {
        assert_eq!(reading(parsed), Ok(vec!["a".to_owned()]), "{parsed:?}");
    }
    let above = format!("\t{}0", usize::MAX);
    for unparsed in ["", "\tx", "\t1 2", "\t-1", "\t0x1", &above, &" ".repeat(64)] {
        assert_eq!(reading(unparsed), Err(Unanswered::Unread), "{unparsed:?}");
    }
    fs::write(&info, "pos:\t0\nUserFiles:\t1\nUserBufs:\t0\n").unwrap();
    let short = fixture.host.registered_through(|_| true, false);
    assert_eq!(short, Err(Unanswered::Reads), "control: a short listing");
}

/// Every pass of a closing reading reads a ring's record under the same
/// ceiling and to the same answer. The process table here holds one ring
/// whose table of a million slots lists the namespace last, and the host
/// enters a task during each of the first two closing passes, so the
/// reading makes three. The reader of each run and of each closing pass
/// accepts the name once, and the bytes live at once up to there, from
/// before the reading, stay under a reader's two bounds together: its
/// buffer of directory records and its scratch for a ring's record.
#[test]
fn each_closing_pass_reads_a_long_record_under_the_same_ceiling() {
    const RUNS: usize = 2;
    const MOVED: usize = 2;
    let fixture = Fixture::new(4096);
    hold_ring(&fixture, "4242", 5, "");
    let info = fixture.host.proc.join("4242/fdinfo/5");
    fs::write(info, listing(1_000_000, "nvme1n1")).unwrap();
    let stat = fixture.host.proc.join("stat");
    let peaks = Mutex::new(Vec::with_capacity(RUNS + MOVED + 1));
    let before = live_bytes();
    reset_peak();
    let accepted = |name: &str| {
        if name != "nvme1n1" {
            return false;
        }
        let mut peaks = peaks.lock().unwrap();
        peaks.push(peak_bytes().wrapping_sub(before));
        if (RUNS..RUNS + MOVED).contains(&(peaks.len() - 1)) {
            fs::write(&stat, format!("processes {}\n", 1 + peaks.len())).unwrap();
        }
        reset_peak();
        true
    };
    let answer = fixture.host.registered_through(accepted, true);
    let peaks = peaks.into_inner().unwrap();
    println!("the readers' peaks of live bytes, two runs and three closing passes: {peaks:?}");
    assert_eq!(answer, Ok(vec!["nvme1n1".to_owned()]));
    assert_eq!(
        peaks.len(),
        RUNS + MOVED + 1,
        "premise: the reader of each run and of each of three closing passes read the name"
    );
    for (reader, peak) in peaks.iter().enumerate() {
        assert!(
            (CHUNK + CARRY..=RECORDS + SCRATCH).contains(peak),
            "reader {reader} held {peak} bytes live at once, the ceiling is {}",
            RECORDS + SCRATCH
        );
    }
}

/// A record made for its place of one byte: its last slot's text is `/`,
/// every slot ahead of it is empty and printed as Linux 6.12 prints one,
/// and the count of those slots and the width of the inode number in its
/// short header put the `/` at the end of the reader's first piece and
/// its line end at the start of the second.
fn a_root_across_pieces() -> String {
    let ahead = |inode: usize, slots: usize| {
        let inode = "1".repeat(inode);
        let mut record =
            format!("pos:\t0\nflags:\t02000002\nmnt_id:\t17\nino:\t{inode}\nUserFiles:\t{slots}\n");
        for slot in 0..slots - 1 {
            writeln!(record, "{slot:5}: <none>").unwrap();
        }
        write!(record, "{:5}: /", slots - 1).unwrap();
        record
    };
    // The most slots whose lines fit the piece where the count takes one
    // digit, then as many fewer as the count's own digits take; the inode
    // number's digits fill what is left, a byte each.
    let mut slots = 1 + (CHUNK - ahead(1, 1).len()) / "    0: <none>\n".len();
    while ahead(1, slots).len() > CHUNK {
        slots -= 1;
    }
    let inode = 1 + CHUNK - ahead(1, slots).len();
    let record = ahead(inode, slots) + "\nUserBufs:\t0\nPollList:\n";
    assert_eq!(
        record.find(": /\n").map(|slot| slot + 3),
        Some(CHUNK),
        "premise: a piece of {CHUNK} bytes ends between the slot's `/` and its line end"
    );
    record
}

/// What Linux 6.12.120 printed for a ring that held seven files
/// registered, its descriptors on them closed: the directory `/dev`,
/// `/dev/null`, a pipe's read end, a pidfd, a network namespace's file, a
/// UNIX socket and the directory `/proc`. The two root directories, the
/// pidfd and the namespace's file each print as `/`, and the pipe as no
/// text.
const PRINTED: &str = "pos:\t0\nflags:\t02000002\nmnt_id:\t17\nino:\t6535860\nSqMask:\t0x3\nSqHead:\t0\nSqTail:\t0\nCachedSqHead:\t0\nCqMask:\t0x7\nCqHead:\t0\nCqTail:\t0\nCachedCqTail:\t0\nSQEs:\t0\nCQEs:\t0\nSqThread:\t-1\nSqThreadCpu:\t-1\nSqTotalTime:\t0\nSqWorkTime:\t0\nUserFiles:\t7\n    0: /\n    1: null\n    2: \n    3: /\n    4: /\n    5: UNIX-STREAM\n    6: /\nUserBufs:\t0\nPollList:\nCqOverflowList:\nNAPI:\tdisabled\n";

/// Records of a ring whose table holds a slot whose text is `/` and no
/// more, or `/\040(deleted)` and no more, each with what sets it apart:
/// the slot `/` alone, as a kernel that prints paths lists a table's one
/// file; that slot behind empty ones, with the end of a piece of the read
/// between its `/` and its line end; that slot ahead of one that names the
/// namespace; that slot ahead of a name under a root, whose text begins
/// as a root's and is none, so that a scan that judged the record by its
/// last such line would read it whole; the slot `/\040(deleted)` alone;
/// and [`PRINTED`].
fn roots() -> [(String, &'static str); 6] {
    let filled = |slots: &[&str]| ring_info_listing(Slots::Filled, slots);
    [
        (filled(&["/"]), "the table's one slot"),
        (
            a_root_across_pieces(),
            "the slot across two pieces of the read",
        ),
        (
            filled(&["/", "/dev/nvme1n1"]),
            "the slot ahead of the namespace's",
        ),
        (
            filled(&["/", "/null"]),
            "the slot ahead of a name under a root",
        ),
        (
            filled(&["/\\040(deleted)"]),
            "the slot with the kernel's mark",
        ),
        (PRINTED.to_owned(), "what Linux 6.12.120 printed"),
    ]
}

/// The kernel releases the cases read a record under: the fixture's own,
/// which prints a table's count outside the ring's lock, and one that
/// prints it under the lock.
const RELEASES: [&str; 2] = [RELEASE, "6.15.1"];

/// What one read of a ring's record through [`Reader::table`] answers for
/// a reader that accepts the name `nvme1n1` alone, with the names it kept,
/// on a host whose kernel release reads `release`.
fn table(record: &str, release: &str) -> (Table, Vec<String>) {
    let fixture = Fixture::new(4096);
    fixture.file("proc/sys/kernel/osrelease", &format!("{release}\n"));
    hold_ring(&fixture, "4242", 5, record);
    let info = fixture.host.proc.join("4242/fdinfo/5");
    let matches = |name: &str| name == "nvme1n1";
    let turn = Mutex::new(());
    let mut reader = Reader::new(Kernel::read(&fixture.host.proc), &matches, &turn);
    let read = reader.table(&info);
    let read = read.expect("premise: the fixture's record is read to its end");
    (read, reader.names.into_iter().collect())
}

/// A slot whose text is `/` and no more shows no last component to match,
/// and neither does `/\040(deleted)`. Through Linux 6.13 the kernel prints
/// `/` for a file system's root directory, for a namespace's file and,
/// from Linux 6.9, for a pidfd, and an empty text, which does not refuse,
/// for an unnamed pipe, as [`PRINTED`] holds; a kernel that prints paths
/// prints `/` for what stands at the root of a mount with no parent, as a
/// device's node bound over a file and opened there does once that mount
/// is detached. A table with such a slot may hold the namespace's node, so
/// one read of its record answers unread, and never a whole table that
/// lacks the name or a short one a later read is owed: for each record of
/// [`roots`], where the kernel counts under the ring's lock and where it
/// does not. The record of the slot alone, cut into two pieces at each of
/// its bytes, reads as unread each time, and the scan hands over the empty
/// name it read behind the `/` and no other.
#[test]
fn one_read_of_a_record_whose_slot_is_a_root_alone_answers_unread() {
    for (record, shape) in roots() {
        for release in RELEASES {
            let (read, names) = table(&record, release);
            println!("{shape}, release {release}: one read answered {read:?} and kept {names:?}");
            assert_eq!(read, Table::Unread, "{shape}, release {release}");
        }
        assert_eq!(registered_files(&record, true), None, "{shape}");
    }
    let [(record, _), ..] = roots();
    let record = record.as_bytes();
    for cut in 0..=record.len() {
        let (read, names) = scanned([&record[..cut], &record[cut..]]);
        assert_eq!(
            (read, names),
            (Table::Unread, vec![String::new()]),
            "the record cut into two pieces at byte {cut}"
        );
    }
}

/// A reading of the rings that meets a table with a slot whose text is
/// `/` or `/\040(deleted)` and no more has no answer: it refuses as
/// unread, with no name, where the namespace's own slot follows such a
/// slot too, and the check prints the rings' unread label for it, not the
/// label of a table listed short, on either kind of kernel.
#[test]
fn a_ring_reading_refuses_a_table_whose_slot_is_a_root_alone_as_unread() {
    for (record, shape) in roots() {
        for release in RELEASES {
            let fixture = Fixture::new(4096);
            fixture.file("proc/sys/kernel/osrelease", &format!("{release}\n"));
            hold_ring(&fixture, "4242", 5, &record);
            let reading = (fixture.host).registered_through(|name| name == "nvme1n1", false);
            println!("{shape}, release {release}: the reading answered {reading:?}");
            assert_eq!(
                reading,
                Err(Unanswered::Unread),
                "{shape}, release {release}"
            );
            assert_eq!(
                reading.map_err(|cause| printed(ring_label(cause))),
                Err("kestrike-bind: identity: unverifiable what=rings-unread".to_owned()),
                "{shape}, release {release}"
            );
        }
    }
}

/// Controls of the refusal: a table with no slot of those two texts reads
/// as it did, where one read of its record answers whole and the reading
/// answers with the names kept. A slot under a directory hands over its
/// last component, kept where it is the namespace's and passed where it
/// is not, under a root as well; a slot `/tmp/x` names no device, as a
/// node bound over a file of another name prints on a kernel that prints
/// paths while its mount stays attached, which the reading does not
/// report; a node whose name is gone hands over its name without the
/// kernel's mark; and a name alone, as Linux 6.12 prints a slot, is judged
/// as it stands. A text that only begins as a root's is a name's: the
/// mark as a file's whole name under a directory, the mark with a byte
/// behind it under a root, and a carriage return behind the `/` or behind
/// the mark, which is a byte of the name as any other is. A slot with no
/// text, as Linux 6.12 prints a registered pipe, names no device, and a
/// name on the line behind it is that line's. The two records with a
/// carriage return, cut into two pieces at each of their bytes, read
/// whole each time with the one name: the carriage return alone, and the
/// mark with the carriage return behind it. A table of empty slots alone,
/// which shows its count and no slot line, reads whole where the kernel's
/// release reads as one that prints the count only under the ring's lock
/// and short where it does not.
#[test]
fn a_table_with_no_slot_that_is_a_root_alone_reads_as_it_did() {
    let kept = vec!["nvme1n1".to_owned()];
    for (slots, names) in [
        (&["/dev/nvme1n1"][..], &kept),
        (&["/dev/null"][..], &Vec::new()),
        (&["/nvme1n1"][..], &kept),
        (&["/null"][..], &Vec::new()),
        (&["/tmp/x"][..], &Vec::new()),
        (&["/dev/nvme1n1\\040(deleted)"][..], &kept),
        (&["/nvme1n1\\040(deleted)"][..], &kept),
        (&["nvme1n1"][..], &kept),
        (&["null"][..], &Vec::new()),
        (&["/dir/\\040(deleted)"][..], &Vec::new()),
        (&["/\\040(deleted)x"][..], &Vec::new()),
        (&["/\r"][..], &Vec::new()),
        (&["/\\040(deleted)\r"][..], &Vec::new()),
        (&[""][..], &Vec::new()),
        (&["", "nvme1n1"][..], &kept),
        (&["", "/dev/nvme1n1"][..], &kept),
        (&["/srv/a", "/dev/nvme1n1"][..], &kept),
    ] {
        let record = ring_info_listing(Slots::Filled, slots);
        assert_eq!(
            table(&record, RELEASE),
            (Table::Whole, names.clone()),
            "{slots:?}"
        );
        let fixture = Fixture::new(4096);
        hold_ring(&fixture, "4242", 5, &record);
        let reading = (fixture.host).registered_through(|name| name == "nvme1n1", false);
        assert_eq!(reading.as_ref(), Ok(names), "{slots:?}");
    }
    for (slot, name) in [("/\r", "\r"), ("/\\040(deleted)\r", "\\040(deleted)\r")] {
        let record = ring_info_listing(Slots::Filled, &[slot]);
        assert!(
            record.contains(&format!(": {slot}\n")) && slot.ends_with('\r'),
            "premise: the carriage return stands directly ahead of the line end"
        );
        let record = record.as_bytes();
        for cut in 0..=record.len() {
            let (read, names) = scanned([&record[..cut], &record[cut..]]);
            assert_eq!(
                (read, names),
                (Table::Whole, vec![name.to_owned()]),
                "{slot:?} cut into two pieces at byte {cut}"
            );
        }
    }
    let empty = ring_info_listing(Slots::Filled, &["<none>"]);
    assert_eq!(
        table(&empty, "6.15.1"),
        (Table::Whole, Vec::new()),
        "a table of empty slots where the release reads as one that counts under the ring's lock"
    );
    assert_eq!(
        table(&empty, RELEASE),
        (Table::Short, Vec::new()),
        "a table of empty slots where it does not"
    );
}

/// A record that ends in the first bytes of a slot's text, with no line
/// end, shows a slot that may be cut, so it reads as unread on either
/// kind of kernel and as no root: behind the space that follows a slot's
/// colon, behind a `/` that begins its text, and inside the kernel's mark
/// behind that `/`. A text with no `/`, as a kernel through Linux 6.13
/// prints a name, is cut as well where no line feed ends it: inside the
/// namespace's name, behind that name whole, and behind a carriage return
/// that follows it. The scan hands over the name of the whole slot ahead
/// of the cut one and no other. A slot of one component under a root is
/// held to the carry as any last component is: one of [`CARRY`] bytes is
/// handed over, and one a byte longer is passed over with no name, and
/// the record reads whole either way. The reader here keeps the
/// namespace's name alone, so the scan's own answer shows which names it
/// handed over.
#[test]
fn a_record_that_ends_in_the_first_bytes_of_a_slot_s_text_reads_as_unread() {
    for cut in [
        "    1: ",
        "    1: /",
        "    1: /\\040(del",
        "    1: nvme1n",
        "    1: nvme1n1",
        "    1: nvme1n1\r",
    ] {
        let record = format!("UserFiles:\t2\n    0: a\n{cut}");
        for release in RELEASES {
            assert_eq!(
                table(&record, release),
                (Table::Unread, Vec::new()),
                "{record:?}, release {release}"
            );
        }
        assert_eq!(
            scanned([record.as_bytes()]),
            (Table::Unread, vec!["a".to_owned()]),
            "{record:?}"
        );
    }
    let under_a_root = |name: usize| format!("UserFiles:\t1\n    0: /{}\n", "n".repeat(name));
    assert_eq!(
        table(&under_a_root(CARRY), RELEASE),
        (Table::Whole, Vec::new()),
        "a component of {CARRY} bytes under a root"
    );
    assert_eq!(
        table(&under_a_root(CARRY + 1), RELEASE),
        (Table::Whole, Vec::new()),
        "a component of {} bytes under a root",
        CARRY + 1
    );
    assert_eq!(
        scanned([under_a_root(CARRY).as_bytes()]),
        (Table::Whole, vec!["n".repeat(CARRY)]),
        "the name handed over for a component of {CARRY} bytes under a root"
    );
    assert_eq!(
        scanned([under_a_root(CARRY + 1).as_bytes()]),
        (Table::Whole, Vec::new()),
        "the names handed over for a component of {} bytes under a root",
        CARRY + 1
    );
}

/// A line feed alone ends a slot, and the kernel's mark comes off a slot's
/// text only where that text held a `/`. Through Linux 6.13 the kernel
/// prints a registered file's name alone, so a text with no `/` is a name
/// as it stands: the namespace's name with a carriage return behind it,
/// or with the text of the mark behind it, is another name than the
/// namespace's and is not kept. A kernel that prints paths appends the
/// mark to the path of a file whose opened name is gone, so the mark
/// comes off a text that held a `/`, at its start or behind other bytes,
/// and a carriage return behind such a text is a byte of its last
/// component as it is of a bare name. The case
/// [`a_table_with_no_slot_that_is_a_root_alone_reads_as_it_did`] holds
/// that the namespace's name is kept in each form a kernel prints its
/// node in, unlinked or not; here the name is kept as well where the
/// mark stands behind a text that holds its `/` behind other bytes. Each
/// text under another name, cut into two pieces at each of its bytes,
/// hands over its last component whole, the carriage return and the
/// mark's text in it. The case compares names as printed: no text here
/// shows which file a ring holds. A root is told ahead of the strip: two
/// marks behind a `/` are a path whose last component is the mark's text
/// twice, so the slot is no root, one mark comes off as the kernel's and
/// the other is handed over as the name.
#[test]
fn a_line_feed_alone_ends_a_slot_and_the_mark_comes_off_a_path_alone() {
    let behind_other_bytes = ring_info_listing(Slots::Filled, &["dir/nvme1n1\\040(deleted)"]);
    assert_eq!(
        table(&behind_other_bytes, RELEASE),
        (Table::Whole, vec!["nvme1n1".to_owned()]),
        "the mark behind a text that holds its `/` behind other bytes"
    );
    for (other, name) in [
        ("nvme1n1\r", "nvme1n1\r"),
        ("nvme1n1\\040(deleted)", "nvme1n1\\040(deleted)"),
        ("/dev/nvme1n1\r", "nvme1n1\r"),
        ("/dev/nvme1n1\\040(deleted)\r", "nvme1n1\\040(deleted)\r"),
        ("/\\040(deleted)\\040(deleted)", "\\040(deleted)"),
    ] {
        let record = ring_info_listing(Slots::Filled, &[other]);
        assert!(
            record.contains(&format!(": {other}\n")),
            "premise: the slot's text stands directly ahead of the line end"
        );
        assert_eq!(
            table(&record, RELEASE),
            (Table::Whole, Vec::new()),
            "another name than the namespace's, printed as {other:?}"
        );
        let record = record.as_bytes();
        for cut in 0..=record.len() {
            let (read, names) = scanned([&record[..cut], &record[cut..]]);
            assert_eq!(
                (read, names),
                (Table::Whole, vec![name.to_owned()]),
                "{other:?} cut into two pieces at byte {cut}"
            );
        }
    }
}

/// A slot whose last component passes the carry, as a FUSE mount can hold
/// one, ends with no name handed over, and the scan reads on: no name a
/// bind asks for is that long, so such a slot is passed over as a slot
/// under any other name is, and it costs no later slot its name. Here the
/// namespace's slot stands behind one whose last component is a byte
/// above the carry, and behind one of four times the ceiling, and the
/// reading keeps the namespace's name with no more live at once than the
/// ceiling: the reader holds no byte of such a component. The long slot
/// is a slot-shaped line, which the kernel prints only under the ring's
/// lock, so a table whose one slot it is reads whole where the kernel
/// counts outside the lock as where it counts under it, and not as a
/// table listed short. The place of a piece's end
/// changes nothing: the record cut into two pieces at each of its bytes
/// hands over the later slot's name alone. A component of [`CARRY`] bytes
/// is handed over whole, and a text of a byte more with no `/` in it is
/// passed over as a path's last component is. The bound on a name a
/// reading may ask for is held as a number, apart from the constant: a
/// name of 4,083 bytes with the kernel's mark behind it, 4,096 bytes as
/// printed, is handed over without the mark and kept by a reading that
/// asks for it, and a name of 4,084 bytes with the mark is passed over.
/// No answer comes from a part of such a line: the record that ends
/// inside it, with no line end, reads as unread on either kind of kernel.
#[test]
fn a_last_component_above_the_carry_is_passed_over_and_the_scan_reads_on() {
    let long = "n".repeat(CARRY + 1);
    let behind = |last: &str| format!("UserFiles:\t2\n    0: /mnt/{last}\n    1: /dev/nvme1n1\n");
    for last in [long.clone(), "n".repeat(4 * SCRATCH)] {
        let (read, names, peak) = self::read(behind(&last).as_bytes(), "nvme1n1");
        assert_eq!(
            (read, names),
            (Ok(Some(())), vec!["nvme1n1".to_owned()]),
            "the namespace's slot behind a last component of {} bytes",
            last.len()
        );
        assert!(
            peak <= SCRATCH,
            "behind a last component of {} bytes the read held {peak} bytes live at once, above \
             the ceiling of {SCRATCH}",
            last.len()
        );
    }
    let alone = format!("UserFiles:\t1\n    0: /mnt/{long}\n");
    for release in RELEASES {
        assert_eq!(
            table(&alone, release),
            (Table::Whole, Vec::new()),
            "such a slot as the table's one slot, release {release}"
        );
    }
    let record = behind(&long);
    let record = record.as_bytes();
    for cut in 0..=record.len() {
        assert_eq!(
            scanned([&record[..cut], &record[cut..]]),
            (Table::Whole, vec!["nvme1n1".to_owned()]),
            "the record cut into two pieces at byte {cut}"
        );
    }
    let fits = format!("UserFiles:\t1\n    0: /mnt/{}\n", &long[1..]);
    assert_eq!(
        scanned([fits.as_bytes()]),
        (Table::Whole, vec![long[1..].to_owned()]),
        "a last component of {CARRY} bytes"
    );
    let marked = |name: usize| {
        let name = "n".repeat(name);
        format!("UserFiles:\t1\n    0: /mnt/{name}\\040(deleted)\n")
    };
    let longest = "n".repeat(4083);
    assert_eq!(
        scanned([marked(4083).as_bytes()]),
        (Table::Whole, vec![longest.clone()]),
        "a name of 4,083 bytes with the mark behind it"
    );
    assert_eq!(
        scanned([marked(4084).as_bytes()]),
        (Table::Whole, Vec::new()),
        "a name of 4,084 bytes with the mark behind it"
    );
    let (read, names, _) = self::read(marked(4083).as_bytes(), &longest);
    assert_eq!(
        (read, names),
        (Ok(Some(())), vec![longest]),
        "a reading that asks for the name of 4,083 bytes, unlinked"
    );
    for (passed, text) in [
        (alone.clone(), "a path's last component"),
        (
            format!("UserFiles:\t1\n    0: {long}\n"),
            "a text with no `/`",
        ),
    ] {
        assert_eq!(
            scanned([passed.as_bytes()]),
            (Table::Whole, Vec::new()),
            "{text} of {} bytes",
            long.len()
        );
    }
    let cut = &alone[..alone.len() - 1];
    for release in RELEASES {
        assert_eq!(
            table(cut, release),
            (Table::Unread, Vec::new()),
            "the record that ends inside such a line, release {release}"
        );
    }
}

/// The kernel ends each line it prints, so a record that ends inside a
/// line ahead of its count is a part of a record, and no table is read
/// from a part: it reads as unread, and the reading refuses for the
/// cause of an unread record, which prints the rings' unread label, on
/// either kind of kernel, where a table listed short refuses for the
/// cause of its reads, under the reads' label.
/// Here each cut stands inside a line ahead of the count: in the record's
/// first line, in a later one, behind a line's text with no line end, in
/// the count's own word and behind that word with no colon. Controls: the
/// same record cut at each line's end ahead of its count, and a record of
/// no byte, show no count and no cut line, as a kernel that prints a
/// ring's tables only under the ring's lock prints a busy ring, so each
/// reads as a table listed short.
#[test]
fn a_record_that_ends_inside_a_line_ahead_of_its_count_reads_as_unread() {
    let whole = ring_info(&["a", "/dev/nvme1n1"]);
    let count = whole.find("UserFiles:").unwrap();
    let answers = |record: &str, release: &str| {
        let fixture = Fixture::new(4096);
        fixture.file("proc/sys/kernel/osrelease", &format!("{release}\n"));
        hold_ring(&fixture, "4242", 5, record);
        let reading = (fixture.host).registered_through(|name| name == "nvme1n1", false);
        (table(record, release), reading)
    };
    for cut in [
        "po",
        "mnt_id:\t1",
        "SqThreadCpu:\t-1",
        "UserFi",
        "UserFiles",
    ] {
        let end = whole.find(cut).unwrap() + cut.len();
        assert!(
            end <= count + "UserFiles".len() && !whole[..end].ends_with('\n'),
            "premise: {cut:?} ends inside a line ahead of the count"
        );
        for release in RELEASES {
            assert_eq!(
                answers(&whole[..end], release),
                ((Table::Unread, Vec::new()), Err(Unanswered::Unread)),
                "the record cut behind {cut:?}, release {release}"
            );
        }
    }
    let line_ends = whole[..count].match_indices('\n').map(|(end, _)| end + 1);
    for end in line_ends.chain([0]) {
        for release in RELEASES {
            assert_eq!(
                answers(&whole[..end], release),
                ((Table::Short, Vec::new()), Err(Unanswered::Reads)),
                "control: the record cut at a line's end, behind byte {end}, release {release}"
            );
        }
    }
    assert_eq!(
        [Unanswered::Unread, Unanswered::Reads].map(|cause| printed(ring_label(cause))),
        [
            "kestrike-bind: identity: unverifiable what=rings-unread",
            "kestrike-bind: identity: unverifiable what=rings-reads"
        ],
        "the labels of the two causes"
    );
}

/// The eighth interrupt in a row is the error of the read itself. One
/// read of a ring's record through [`Reader::table`] runs under a listener
/// that lets the record's first read through, answers the next eight with
/// an interrupt in the kernel's place, and would let each later one run.
/// The read returns that interrupt, `EINTR`, and has read the record nine
/// times, no more. The piece the first read returns holds a root's slot,
/// so an answer made from it would be [`Table::Unread`] and no error, and
/// the eight interrupts stand behind a read that returned bytes, so the
/// bound holds there as at a record's start.
#[test]
fn the_eighth_interrupt_in_a_row_is_the_error_of_a_record_s_read() {
    exact_child::run(
        "bind::rings::record_tests::the_eighth_interrupt_in_a_row_is_the_error_of_a_record_s_read",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let root = ring_info_listing(Slots::Filled, &["/"]);
            hold_ring(&fixture, "4242", 5, &root);
            let info = fixture.host.proc.join("4242/fdinfo/5");
            let record = fs::canonicalize(&info).unwrap();
            let matches = |name: &str| name == "nvme1n1";
            let turn = Mutex::new(());
            let mut reader = Reader::new(Kernel::read(&fixture.host.proc), &matches, &turn);
            let mut reads = 0;
            let read = listened_behind_opens(
                || reader.table(&info),
                |call, open| {
                    if call != libc::SYS_read || open != record {
                        return None;
                    }
                    reads += 1;
                    (2..=9).contains(&reads).then_some(libc::EINTR)
                },
            );
            assert_eq!(
                (read.map_err(|error| error.raw_os_error()), reads),
                (Err(Some(libc::EINTR)), 9),
                "the read's answer and the reads of the record: one that returned bytes, then \
                 eight interrupted"
            );
        },
    );
}

/// Bounds the fresh child of a case: the real ring's case, which registers
/// two tables with a ring, one after the other, and reads the record of
/// each, and the case of a record's read that a listener interrupts.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);
/// The slots of a real ring's table in the case below. The kernel refuses
/// a table of more slots than the caller may hold open files, 1,024 on a
/// host that sets no limit of its own.
const SLOTS: usize = 1000;
/// The files the slots of that table are registered over, in turn.
const FILES: usize = 100;
/// The bytes of a slot's name that stand ahead of the end of the reader's
/// first piece in that case.
const AHEAD: usize = 9;
/// The reads that case makes again of the real ring's record while a read
/// of it is no longer than one piece, and the readings it makes again
/// while its reading answers [`Unanswered::Reads`].
const AGAIN: usize = 8;
/// The pause ahead of each such read and each such reading. Another
/// reader of the record holds the ring's lock while the kernel prints the
/// record for it, and a read made again at once falls inside the same
/// hold.
const PAUSE: Duration = Duration::from_millis(1);

/// The name of file `file` of a real ring's table, of one length for each
/// file but the first slot's.
fn registered_name(file: usize) -> String {
    format!("registered-file-{file:03}")
}

/// Registers with `ring`, a ring of this process with no table, a table
/// of [`SLOTS`] slots over [`FILES`] files under `dir`: the first slot
/// over a file whose name is `lead` bytes long, and each later slot over
/// the next of the other files, in turn. Returns the name each slot was
/// registered under and the ring's record as a read of this process's own
/// `fdinfo` returns it. The kernel lists the table only where it takes
/// the ring's lock without waiting, and it holds that lock while it
/// prints the record, so a read that meets another reader of the record
/// lists no slot and is no longer than one piece: such a read is made
/// again behind [`PAUSE`], up to [`AGAIN`] times.
fn real_table(ring: &OwnedFd, dir: &Path, lead: usize) -> (Vec<String>, Vec<u8>) {
    let names: Vec<String> = iter::once("l".repeat(lead))
        .chain((1..FILES).map(registered_name))
        .collect();
    let files: Vec<File> = (names.iter())
        .map(|name| File::create(dir.join(name)).unwrap())
        .collect();
    let file_of = |slot: usize| {
        if slot == 0 {
            0
        } else {
            1 + (slot - 1) % (FILES - 1)
        }
    };
    let table: Vec<&File> = (0..SLOTS).map(|slot| &files[file_of(slot)]).collect();
    register(ring, &table);
    let info = format!("/proc/self/fdinfo/{}", ring.as_raw_fd());
    let mut record = fs::read(&info).unwrap();
    for _ in 0..AGAIN {
        if record.len() > CHUNK {
            break;
        }
        thread::sleep(PAUSE);
        record = fs::read(&info).unwrap();
    }
    let registered = (0..SLOTS).map(|slot| names[file_of(slot)].clone());
    (registered.collect(), record)
}

/// A record the kernel hands over in more than one piece costs no slot
/// its name. The ring here is a real ring of this process whose table
/// holds a thousand slots, so its record is longer than one piece of the
/// read, and the first slot's file has a name of the length that puts the
/// end of the reader's first piece inside a later slot's name: a first
/// table of the same ring, whose first slot's name is one byte long,
/// shows where that end falls, and each byte added to that name moves it
/// one byte back in its line. The reader a bind runs reads the record
/// under this process's own `/proc`, and the scan hands over, slot by
/// slot, the name each slot was registered under: the kernel prints a
/// registered file's name where it fits the inline buffer of the file's
/// directory entry, as each name here does, or from Linux 6.14 the file's
/// path, whose last component is that name. A reading whose every read
/// met another reader of the record answers [`Unanswered::Reads`], with
/// no name handed over, and the case makes it again.
#[test]
fn a_real_ring_s_record_of_several_pieces_hands_over_each_slot_s_name() {
    exact_child::run(
        "bind::rings::record_tests::a_real_ring_s_record_of_several_pieces_hands_over_each_slot_s_name",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let dir = fixture.root.join("registered");
            fs::create_dir(&dir).unwrap();
            let name = registered_name(0).len();
            let held = ring();
            let (_, shown) = real_table(&held, &dir, 1);
            unregister(&held);
            assert!(
                shown.len() > CHUNK,
                "premise: the kernel's record of {SLOTS} slots, {} bytes, is longer than one \
                 piece of the read",
                shown.len()
            );
            // The line that holds the first piece's end, a slot's: its
            // name is the last bytes ahead of its line end.
            let ends = |at: &u8| *at == b'\n';
            let start = shown[..CHUNK].iter().rposition(ends).unwrap() + 1;
            let end = CHUNK + shown[CHUNK..].iter().position(ends).unwrap();
            let line = end + 1 - start;
            let lead = 1 + (CHUNK + 2 * line - (end - name) - AHEAD) % line;
            let (names, record) = real_table(&held, &dir, lead);
            let cut = &record[CHUNK - AHEAD..CHUNK - AHEAD + name + 1];
            assert!(
                cut.starts_with(b"registered-file-") && cut.ends_with(b"\n"),
                "premise: the reader's first piece ends {AHEAD} bytes into a slot's name, with \
                 a first slot's name of {lead} bytes: {:?}",
                String::from_utf8_lossy(cut)
            );
            let handed = RefCell::new(Vec::with_capacity(SLOTS));
            let matches = |name: &str| {
                handed.borrow_mut().push(name.to_owned());
                false
            };
            let turn = Mutex::new(());
            let mut reader = Reader::new(Kernel::read(Path::new("/proc")), &matches, &turn);
            let info = PathBuf::from(format!("/proc/self/fdinfo/{}", held.as_raw_fd()));
            let mut read = reader.ring_names(Path::new("/proc/self"), &info);
            for _ in 0..AGAIN {
                if read != Err(Unanswered::Reads) {
                    break;
                }
                thread::sleep(PAUSE);
                read = reader.ring_names(Path::new("/proc/self"), &info);
            }
            println!(
                "a real ring's record of {SLOTS} slots, {} bytes, a first slot's name of {lead} \
                 bytes: the reading answered {read:?}",
                record.len()
            );
            assert_eq!(read, Ok(Some(())), "the reading of the real ring's record");
            assert_eq!(
                handed.into_inner(),
                names,
                "the name the scan handed over for each slot, against the name the slot was \
                 registered under"
            );
        },
    );
}

/// How long the case below keeps a reader inside its read of the ring's
/// record once the other reader stands at its table and no read of the
/// record comes. Readers that read one at a time make no such read
/// however long the reader is kept, so the span only has to outlast the
/// step from a reader's open of its table to its first read of the
/// record, which readers that do not wait take at once: a longer step, as
/// on a loaded host, lets such readers pass the case and fails no others.
/// A passing run of the case lasts this span longer.
const QUIET: Duration = Duration::from_millis(500);

/// An inotify instance that queues each open and each close of one ring's
/// record and each open of the two descriptor tables that hold the ring.
struct Opens {
    queue: File,
    record: libc::c_int,
    tables: [libc::c_int; 2],
}

impl Opens {
    /// Watches `record`, by its file, and `tables`, each by its directory.
    fn of(record: &Path, tables: [&Path; 2]) -> Self {
        // SAFETY: `inotify_init1` takes flags alone.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(
            queue >= 0,
            "premise: an inotify instance: {}",
            io::Error::last_os_error()
        );
        // SAFETY: a nonnegative result is a descriptor this call now owns.
        let queue = File::from(unsafe { OwnedFd::from_raw_fd(queue) });
        let watch = |path: &Path, events: u32| {
            let name = CString::new(path.as_os_str().as_bytes()).unwrap();
            // SAFETY: `name` is a NUL-terminated string that outlives the
            // call, and `queue` is an open inotify descriptor.
            let watch =
                unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), events) };
            assert!(
                watch >= 0,
                "premise: a watch on {}: {}",
                path.display(),
                io::Error::last_os_error()
            );
            watch
        };
        // A close between two opens keeps the kernel from joining the two
        // opens into one queued event.
        let record = watch(record, libc::IN_OPEN | libc::IN_CLOSE);
        let tables = tables.map(|table| watch(table, libc::IN_OPEN));
        Self {
            queue,
            record,
            tables,
        }
    }

    /// The events the queue holds, each as its watch and its mask, behind
    /// a wait of at most `bound` for the first of them: none where the
    /// bound passed with the queue empty.
    fn events(&self, bound: Duration) -> Vec<(libc::c_int, u32)> {
        let until = Instant::now() + bound;
        let mut buffer = [0u8; 4096];
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let mut ready = libc::pollfd {
                fd: self.queue.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let wait = libc::c_int::try_from(left.as_millis()).unwrap();
            // SAFETY: `ready` is one valid `pollfd`.
            unsafe { libc::poll(&raw mut ready, 1, wait) };
            let read = match (&self.queue).read(&mut buffer) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
                Err(error) => panic!("the watch's read: {error}"),
            };
            // An event starts with a header of 16 bytes: its watch in the
            // first four, its mask in the next four, and in the last four
            // the length of the name that follows it.
            let (mut events, mut at) = (Vec::new(), 0);
            while let Some(header) = buffer[..read].get(at..at + 16) {
                let word = |from: usize| -> [u8; 4] { header[from..from + 4].try_into().unwrap() };
                let mask = u32::from_ne_bytes(word(4));
                assert_eq!(
                    mask & libc::IN_Q_OVERFLOW,
                    0,
                    "the watch's queue overflowed"
                );
                events.push((libc::c_int::from_ne_bytes(word(0)), mask));
                at += 16 + u32::from_ne_bytes(word(12)) as usize;
            }
            if !events.is_empty() || left.is_zero() {
                return events;
            }
        }
    }

    /// Keeps the calling reader, which stands inside a read of the record
    /// and has written the record short, where it stands, and counts the
    /// opens of the record that follow: until the other reader has opened
    /// [`READS`] times and closed behind the last, which is every read a
    /// reading makes of one ring's record, or until both tables have been
    /// opened and no open of the record came for [`QUIET`]. What the queue
    /// holds on entry came ahead of the short record and is not counted.
    /// The other reader's open of its table is waited for up to [`WAIT`].
    fn met_inside_a_read(&self) -> usize {
        let (mut stood, mut met) = ([false; 2], 0);
        let mut events = self.events(Duration::ZERO);
        let mut ahead = true;
        loop {
            for (watch, mask) in events {
                if let Some(table) = self.tables.iter().position(|table| *table == watch) {
                    stood[table] = true;
                } else if watch == self.record && !ahead {
                    if mask & libc::IN_OPEN != 0 {
                        met += 1;
                    } else if mask & libc::IN_CLOSE_NOWRITE != 0 && met == READS {
                        return met;
                    }
                }
            }
            ahead = false;
            events = self.events(if stood == [true; 2] { QUIET } else { WAIT });
            if events.is_empty() {
                assert_eq!(
                    stood, [true; 2],
                    "premise: each of the two readers opened a table that holds the ring"
                );
                return met;
            }
        }
    }
}

/// No reader of a round makes another reader's read of a ring's record
/// short. The kernel lists a ring's table only where it takes the ring's
/// lock without waiting and holds that lock while it prints the record, so
/// while one read of the record is in flight another shows no table. Two
/// processes here hold one ring: one record stands under the number of
/// each, two names of one file, and two readers of one round read the two
/// processes. The first reader that reads the record is kept inside that
/// read, where it hands over the record's name, and the record reads
/// short from then until that reader leaves, as the kernel shows the ring
/// to a second opener. The reader stays until the other reader stands at
/// its table and either has made every read a reading makes of one record
/// or makes none for [`QUIET`]. The round answers with the name, and the
/// other reader made no read of the record meanwhile: it waited for the
/// first reader's read to end. Readers that share no lock, readers that
/// share one around the reads they make again alone, and readers that
/// pause between two reads for less than [`QUIET`] each let the second
/// reader's eight reads fall inside the first reader's one, and the round
/// ends with no answer on its reads of a ring no submission holds.
#[test]
fn two_readers_of_a_round_read_one_ring_s_record_one_at_a_time() {
    let fixture = Fixture::new(4096);
    let whole = ring_info(&["nvme1n1"]);
    let short = whole.replace("    0: nvme1n1\n", "");
    assert_eq!(
        registered_files(&short, false),
        None,
        "premise: the record without its slot lists the table short"
    );
    for process in ["4242", "4243"] {
        hold_ring(&fixture, process, 5, &whole);
    }
    let record = fixture.host.proc.join("4242/fdinfo/5");
    let alias = fixture.host.proc.join("4243/fdinfo/5");
    fs::remove_file(&alias).unwrap();
    fs::hard_link(&record, &alias).unwrap();
    let tables = ["4242/fd", "4243/fd"].map(|table| fixture.host.proc.join(table));
    let opens = Opens::of(&record, [&tables[0], &tables[1]]);
    let (held, met) = (AtomicBool::new(false), AtomicUsize::new(0));
    let readers = Mutex::new(HashSet::new());
    let matches = |name: &str| {
        readers.lock().unwrap().insert(thread::current().id());
        if !held.swap(true, Ordering::SeqCst) {
            fs::write(&record, &short).unwrap();
            met.store(opens.met_inside_a_read(), Ordering::SeqCst);
            fs::write(&record, &whole).unwrap();
        }
        name == "nvme1n1"
    };
    let kernel = Kernel::read(&fixture.host.proc);
    let mut names = BTreeSet::new();
    let read = (fixture.host).rings_of(kernel, &matches, &[4242, 4243], 2, &mut names);
    assert_eq!(
        (read, names),
        (Ok(()), BTreeSet::from(["nvme1n1".to_owned()])),
        "one ring that two processes hold, read by a round of two readers"
    );
    assert_eq!(
        met.load(Ordering::SeqCst),
        0,
        "the reads one reader made of the record while the other stood inside its read of it"
    );
    assert_eq!(
        readers.into_inner().unwrap().len(),
        2,
        "premise: each of the two readers read the ring's record"
    );
}
