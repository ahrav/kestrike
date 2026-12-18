//! A ring reading's read of one ring's `fdinfo`: what a reader holds for a
//! record of any length, and which records read as no table. Each case
//! reads files of a fixture through the reader a bind runs. The byte
//! counts are those of the test allocator on the reading thread, taken
//! from before the read, so the fixture's own text stands outside them.

use std::fmt::Write;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{CARRY, Kernel, Reader, SCRATCH, record, registered_files};
use crate::bind::fixture::{Fixture, hold_ring, make_fifo, ring_info};
use crate::bind::host::CHUNK;
use crate::bind::identity::ring_label;
use crate::bind::reading_label_tests::printed;
use crate::bind::walk::{RECORDS, Unanswered};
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
    let mut reader = Reader::new(Kernel::read(&fixture.host.proc), &matches);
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
/// name one byte longer is none the reader can hand over whole, so the
/// record reads as unread, while a line of any length ahead of the name's
/// last `/` is read through.
#[test]
fn a_name_that_fills_the_carry_is_read_and_a_longer_one_reads_as_unread() {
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
    let (read, _, _) = self::read(&slot(&[b'n'; CARRY + 1]), "nvme1n1");
    assert_eq!(read, Err(Unanswered::Unread));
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
