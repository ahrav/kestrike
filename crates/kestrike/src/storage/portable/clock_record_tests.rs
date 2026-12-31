use std::cell::{Cell, RefCell};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::clock_record::{MAPPING_WAIT, holds_lock, inspect_writer, maps_writable};
use super::clock_writer::WriterRecord;

const BOOT: &str = "db9e86bf-88ef-4d44-9227-72b44517e344";
/// `ABC` is the SHA-256 of the three bytes `abc`, which each tree stores as the process's executable.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const DAEMON: u32 = 4242;
const OTHER: u32 = 5000;
const PAUSE: Duration = Duration::from_millis(100);
const LOCK_FD: u32 = 5;
const OTHER_FD: u32 = 3;
const NO_LOCK: &str = "holds no exclusive lock on the segment file it maps";

fn mapping_line(dev: u64, ino: u64, perms: &str) -> String {
    let (major, minor) = (libc::major(dev), libc::minor(dev));
    format!(
        "ffff80000000-ffff80001000 {perms} 00000000 {major:02x}:{minor:02x} {ino}                    /dev/shm/shm0\n"
    )
}

fn lock_text(dev: u64, ino: u64, held: &str) -> String {
    let (major, minor) = (libc::major(dev), libc::minor(dev));
    format!(
        "pos:\t0\nflags:\t02100002\nmnt_id:\t26\nino:\t{ino}\nlock:\t1: {held} 4242 {major:02x}:{minor:02x}:{ino} 0 EOF\n"
    )
}

struct Tree {
    root: PathBuf,
    proc: PathBuf,
    segment: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Tree {
    fn new() -> Self {
        let base = crate::bind::fixture::temp_base();
        let root = crate::scratch::own_dir(&base, "clock-record", 0o700);
        let (proc, segment) = (root.join("proc"), root.join("shm0"));
        std::fs::create_dir_all(proc.join("sys/kernel/random")).unwrap();
        std::fs::write(proc.join("sys/kernel/random/boot_id"), format!("{BOOT}\n")).unwrap();
        std::fs::write(&segment, [0; 80]).unwrap();
        let meta = std::fs::metadata(&segment).unwrap();
        Self {
            root,
            proc,
            segment,
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }

    fn mapping(&self, perms: &str) -> String {
        mapping_line(self.dev, self.ino, perms)
    }

    fn process(&self, pid: u32, maps: &str) -> PathBuf {
        let dir = self.proc.join(pid.to_string());
        std::fs::create_dir_all(dir.join("fdinfo")).unwrap();
        std::fs::create_dir_all(dir.join("fd")).unwrap();
        let stat = format!(
            "{pid} (x) Z 9 (y) S 1 {pid} {pid} 0 -1 4194304 116 0 1 0 0 0 0 0 20 0 1 0 401869 226390016 411\n"
        );
        std::fs::write(dir.join("stat"), stat).unwrap();
        std::fs::write(
            dir.join("status"),
            "Name:\tx\nUid:\t0\t994\t993\t992\nGid:\t7\t7\t7\t7\n",
        )
        .unwrap();
        std::fs::write(dir.join("maps"), maps).unwrap();
        std::fs::write(dir.join("exe"), "abc").unwrap();
        dir
    }

    fn descriptor(&self, pid: u32, number: u32, text: &str) {
        let dir = self.proc.join(pid.to_string());
        std::fs::write(dir.join("fdinfo").join(number.to_string()), text).unwrap();
    }

    /// The fixture mirrors procfs: `/proc/<pid>/fd/<number>` points to the descriptor's open file.
    fn opens(&self, pid: u32, number: u32, file: &Path) {
        let entry = self.proc.join(format!("{pid}/fd/{number}"));
        let _ = std::fs::remove_file(&entry);
        symlink(file, entry).unwrap();
    }

    fn locks_at(&self, number: u32, file: &Path) {
        let meta = std::fs::metadata(file).unwrap();
        let text = lock_text(meta.dev(), meta.ino(), "FLOCK  ADVISORY  WRITE");
        self.descriptor(DAEMON, number, &text);
        self.opens(DAEMON, number, file);
    }

    fn locks(&self, file: &Path) {
        self.locks_at(LOCK_FD, file);
    }

    fn daemon(&self) -> PathBuf {
        let dir = self.process(DAEMON, &self.mapping("rw-s"));
        let socket = "pos:\t0\nflags:\t02004002\nmnt_id:\t10\nino:\t77\n";
        self.descriptor(DAEMON, OTHER_FD, socket);
        self.opens(DAEMON, OTHER_FD, &dir.join("status"));
        self.locks(&self.segment);
        dir
    }

    fn record(&self) -> Result<WriterRecord, String> {
        let clock = Cell::new(Duration::ZERO);
        let waits = |time| clock.set(clock.get() + time);
        inspect_writer(&self.proc, DAEMON, &self.segment, || clock.get(), waits)
    }

    fn expected(&self) -> WriterRecord {
        WriterRecord {
            boot: BOOT.as_bytes().try_into().unwrap(),
            pid: DAEMON,
            euid: 994,
            start: 401_869,
            dev: self.dev,
            ino: self.ino,
            sha256: ABC.as_bytes().try_into().unwrap(),
        }
    }
}

#[test]
fn a_process_that_maps_the_segment_and_holds_its_exclusive_lock_gets_its_record() {
    let tree = Tree::new();
    let others = format!(
        "aaaac0000000-aaaac0001000 r-xp 00000000 103:01 77 /usr/bin/clockbound\n{}",
        tree.mapping("rw-s")
    );
    tree.process(DAEMON, &others);
    tree.locks(&tree.segment);
    assert_eq!(tree.record(), Ok(tree.expected()));
}

#[test]
fn the_record_reads_no_process_beside_the_daemon() {
    let tree = Tree::new();
    tree.daemon();
    let other = tree.process(OTHER, &tree.mapping("rw-s"));
    assert_eq!(
        tree.record(),
        Ok(tree.expected()),
        "a second process that maps the segment writable"
    );
    std::fs::remove_file(other.join("maps")).unwrap();
    std::fs::create_dir(other.join("maps")).unwrap();
    std::fs::remove_dir(other.join("fdinfo")).unwrap();
    std::fs::write(other.join("fdinfo"), "").unwrap();
    assert_eq!(
        tree.record(),
        Ok(tree.expected()),
        "a second process whose mappings and descriptors cannot be read"
    );
}

#[test]
fn a_mapping_counts_only_when_shared_writable_and_of_the_segment_s_device_and_inode() {
    let tree = Tree::new();
    let writable = |maps: &str, dev: u64, ino: u64| maps_writable(maps.as_bytes(), dev, ino);
    assert!(writable(&tree.mapping("rw-s"), tree.dev, tree.ino));
    assert!(writable(&tree.mapping("-w-s"), tree.dev, tree.ino));
    for perms in ["r--s", "rw-p", "r-xp", "---s"] {
        assert!(
            !writable(&tree.mapping(perms), tree.dev, tree.ino),
            "{perms}"
        );
    }
    let shared = tree.mapping("rw-s");
    assert!(!writable(&shared, tree.dev, tree.ino + 1));
    assert!(!writable(&shared, tree.dev + 1, tree.ino));
    assert!(!writable("", tree.dev, tree.ino));
    let mut named = b"aaaac0000000-aaaac0001000 r--p 00000000 103:01 77 /srv/caf\xE9\n".to_vec();
    named.extend(shared.as_bytes());
    assert!(
        std::str::from_utf8(&named).is_err() && maps_writable(&named, tree.dev, tree.ino),
        "a mapped file whose name is no UTF-8 hides no line behind it"
    );
    let line = |device: &str| {
        format!("ffff80000000-ffff80001000 rw-s 00000000 {device} 9087316 /dev/shm/shm0\n")
    };
    assert!(
        writable(&line("103:1f"), HEX_DEV, 9_087_316),
        "a minor number in hexadecimal"
    );
    assert!(
        !writable(&line("103:31"), HEX_DEV, 9_087_316),
        "minor 31 in decimal digits names minor 49"
    );
}

/// In `HELD`, `fdinfo` encodes device number 66305 as hexadecimal major:minor `103:01`.
const HELD: &str = "pos:\t0\nflags:\t0400000\nmnt_id:\t68\nino:\t9087316\nlock:\t1: FLOCK  ADVISORY  WRITE 116794 103:01:9087316 0 EOF\n";
/// Device number 66335 is major 259 and minor 31, which `maps` and `fdinfo` print as `103:1f`.
const HEX_DEV: u64 = 66_335;

#[test]
fn a_lock_counts_only_as_an_exclusive_flock_of_the_file_s_device_and_inode() {
    let (dev, ino) = (66_305, 9_087_316);
    assert!(holds_lock(HELD.as_bytes(), dev, ino));
    assert!(!holds_lock(HELD.as_bytes(), dev, ino + 1), "another inode");
    assert!(!holds_lock(HELD.as_bytes(), dev + 1, ino), "another device");
    assert!(
        holds_lock(HELD.replace("103:01:", "103:1f:").as_bytes(), HEX_DEV, ino),
        "a minor number in hexadecimal"
    );
    assert!(
        !holds_lock(HELD.replace("103:01:", "103:31:").as_bytes(), HEX_DEV, ino),
        "minor 31 in decimal digits names minor 49"
    );
    let departures = [
        ("no lock line", HELD.replace("lock:\t1: ", "lick:\t1: ")),
        ("a shared lock", HELD.replace("WRITE", "READ ")),
        ("a record lock", HELD.replace("FLOCK ", "POSIX ")),
        (
            "an open-file-description lock",
            HELD.replace("FLOCK ", "OFDLCK"),
        ),
        (
            "a share reservation, which excludes no exclusive lock",
            HELD.replace("ADVISORY", "MSNFS   "),
        ),
        ("a mandatory lock", HELD.replace("ADVISORY ", "MANDATORY")),
        ("a waiter's line", HELD.replace("1: FLOCK", "1: -> FLOCK")),
        ("a line cut behind its file", HELD.replace(" 0 EOF", "")),
        ("a ninth field", HELD.replace(" 0 EOF", " 0 EOF x")),
        (
            "a range that ends ahead of the file's end",
            HELD.replace(" 0 EOF", " 0 79"),
        ),
        (
            "a range that starts behind the file's start",
            HELD.replace(" 0 EOF", " 16 EOF"),
        ),
        ("a cut last field", HELD.replace(" 0 EOF\n", " 0 EO")),
        (
            "a last line that no line feed ends",
            HELD.replace(" 0 EOF\n", " 0 EOF"),
        ),
        ("a decimal major", HELD.replace("103:01:", "259:01:")),
        (
            "a file of four numbers",
            HELD.replace("9087316 0", "9087316:0 0"),
        ),
        (
            "a file of two numbers",
            HELD.replace("103:01:9087316", "103:9087316"),
        ),
        ("a line without its tab", HELD.replace("lock:\t", "lock: ")),
    ];
    for (name, text) in departures {
        assert_ne!(text, HELD, "{name}: premise");
        assert!(!holds_lock(text.as_bytes(), dev, ino), "{name}");
    }
    let second = format!(
        "{}{}",
        HELD.replace("WRITE", "READ "),
        &HELD[HELD.find("lock:").unwrap()..]
    );
    assert!(
        holds_lock(second.as_bytes(), dev, ino),
        "the exclusive lock behind another lock line"
    );
}

#[test]
fn a_process_without_the_exclusive_lock_on_the_file_it_maps_gets_no_record() {
    type Lay = fn(&Tree);
    let rows: [(&str, Lay); 7] = [
        ("no lock", |tree| {
            let unlocked = format!(
                "pos:\t0\nflags:\t02100002\nmnt_id:\t26\nino:\t{}\n",
                tree.ino
            );
            tree.descriptor(DAEMON, LOCK_FD, &unlocked);
        }),
        (
            "the lock's line in the text of another file's descriptor",
            |tree| {
                let held = lock_text(tree.dev, tree.ino, "FLOCK  ADVISORY  WRITE");
                tree.descriptor(DAEMON, OTHER_FD, &held);
                let unlocked = held.replace("lock:\t", "held:\t");
                assert_ne!(
                    unlocked, held,
                    "premise: the segment's descriptor states no lock"
                );
                tree.descriptor(DAEMON, LOCK_FD, &unlocked);
            },
        ),
        ("a shared lock", |tree| {
            let shared = lock_text(tree.dev, tree.ino, "FLOCK  ADVISORY  READ ");
            tree.descriptor(DAEMON, LOCK_FD, &shared);
        }),
        ("a record lock", |tree| {
            let posix = lock_text(tree.dev, tree.ino, "POSIX  ADVISORY  WRITE");
            tree.descriptor(DAEMON, LOCK_FD, &posix);
        }),
        ("a lock of another inode", |tree| {
            let other = tree.root.join("other");
            std::fs::write(&other, [0; 80]).unwrap();
            let meta = std::fs::metadata(&other).unwrap();
            assert_ne!(meta.ino(), tree.ino, "premise: another file");
            tree.locks(&other);
        }),
        ("a waiter's line", |tree| {
            let waiting = lock_text(tree.dev, tree.ino, "-> FLOCK  ADVISORY  WRITE");
            tree.descriptor(DAEMON, LOCK_FD, &waiting);
        }),
        ("a mapped file that is not the locked one", |tree| {
            let next = tree.root.join("shm0.next");
            std::fs::write(&next, [1; 80]).unwrap();
            let meta = std::fs::metadata(&next).unwrap();
            assert_ne!(meta.ino(), tree.ino, "premise: another file");
            std::fs::rename(&next, &tree.segment).unwrap();
            let maps = mapping_line(meta.dev(), meta.ino(), "rw-s");
            std::fs::write(tree.proc.join("4242/maps"), maps).unwrap();
        }),
    ];
    for (name, lay) in rows {
        let tree = Tree::new();
        tree.daemon();
        assert_eq!(tree.record(), Ok(tree.expected()), "{name}: locked");
        lay(&tree);
        let sentence = tree.record().expect_err(name);
        assert!(sentence.contains(NO_LOCK), "{name}: {sentence}");
    }
}

#[test]
fn the_mapping_and_the_lock_are_awaited_to_their_bound() {
    let tree = Tree::new();
    let dir = tree.process(DAEMON, &tree.mapping("r--s"));
    let pauses = RefCell::new(Vec::new());
    let appears = |time| {
        pauses.borrow_mut().push(time);
        match pauses.borrow().len() {
            1 => std::fs::write(dir.join("maps"), tree.mapping("rw-s")).unwrap(),
            _ => tree.locks(&tree.segment),
        }
    };
    let record = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || PAUSE * pauses.borrow().len() as u32,
        appears,
    );
    assert_eq!(
        (record, pauses.take()),
        (Ok(tree.expected()), vec![PAUSE; 2]),
        "one pause for the mapping and one for the lock"
    );

    for (maps, said) in [
        (tree.mapping("rw-p"), "maps no shared writable mapping"),
        (tree.mapping("rw-s"), NO_LOCK),
    ] {
        std::fs::write(dir.join("maps"), maps).unwrap();
        std::fs::remove_file(dir.join("fdinfo").join(LOCK_FD.to_string())).unwrap();
        let clock = Cell::new(Duration::ZERO);
        let waits = |time| {
            pauses.borrow_mut().push(time);
            clock.set(clock.get() + MAPPING_WAIT / 2);
        };
        let refused = inspect_writer(&tree.proc, DAEMON, &tree.segment, || clock.get(), waits);
        assert_eq!(pauses.take(), vec![PAUSE; 2]);
        let sentence = refused.expect_err("unmet inside the wait");
        assert!(sentence.contains(said), "{sentence}");
        tree.locks(&tree.segment);
    }
}

/// A segment path that does not open at the first look ends the call at once with its sentence: the word asks
/// its clock for nothing and pauses for nothing, where the two other sentences of a writer that is not there
/// yet, no mapping and no lock, keep their wait. Behind a first look that opened the path the wait stands as it
/// did: a segment that goes during the wait and is made again, mapped and locked, is recorded by its new
/// file. A call that waited out a path that names no file pauses here and fails the first half; a call that
/// ended at any look that does not open fails the second. A path that opened at the first look and names no
/// file from the first pause on is awaited to the wait's bound and named then: a call that names it at its
/// second look, ahead of the bound, fails the third half.
#[test]
fn a_segment_path_that_does_not_open_at_the_first_look_is_named_at_once_and_one_that_goes_later_is_awaited()
 {
    let tree = Tree::new();
    let dir = tree.process(DAEMON, "");
    std::fs::remove_file(&tree.segment).unwrap();
    let sentence = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || panic!("a path that does not open at the first look asks no clock"),
        |_| panic!("a path that does not open at the first look is waited for by no pause"),
    )
    .expect_err("no segment at the first look");
    assert_eq!(
        sentence,
        format!(
            "the segment {:?} is not read: No such file or directory (os error 2)",
            tree.segment
        )
    );

    std::fs::write(&tree.segment, [0; 80]).unwrap();
    let pauses = RefCell::new(Vec::new());
    let made = Cell::new(None);
    let appears = |time| {
        pauses.borrow_mut().push(time);
        if pauses.borrow().len() < 2 {
            std::fs::remove_file(&tree.segment).unwrap();
            return;
        }
        std::fs::write(&tree.segment, [0; 80]).unwrap();
        let meta = std::fs::metadata(&tree.segment).unwrap();
        let maps = mapping_line(meta.dev(), meta.ino(), "rw-s");
        std::fs::write(dir.join("maps"), maps).unwrap();
        tree.locks(&tree.segment);
        made.set(Some((meta.dev(), meta.ino())));
    };
    let given = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || PAUSE * pauses.borrow().len() as u32,
        appears,
    );
    assert_eq!(pauses.take(), vec![PAUSE; 2]);
    let (dev, ino) = made.get().expect("the second pause made the segment");
    let expected = WriterRecord {
        dev,
        ino,
        ..tree.expected()
    };
    assert_eq!(given, Ok(expected));

    std::fs::write(dir.join("maps"), "").unwrap();
    let clock = Cell::new(Duration::ZERO);
    let goes = |_| {
        if clock.get().is_zero() {
            std::fs::remove_file(&tree.segment).unwrap();
        }
        clock.set(clock.get() + MAPPING_WAIT / 2);
    };
    let sentence = inspect_writer(&tree.proc, DAEMON, &tree.segment, || clock.get(), goes)
        .expect_err("no segment behind the first look");
    assert_eq!(clock.get(), MAPPING_WAIT);
    assert!(sentence.contains("is not read"), "{sentence}");
}

#[test]
fn a_segment_replaced_by_another_file_during_the_wait_is_recorded_by_the_file_the_process_maps_and_locks()
 {
    let tree = Tree::new();
    let dir = tree.process(DAEMON, "");
    let pauses = Cell::new(0_u32);
    let made = Cell::new(None);
    let replaced = |_| {
        pauses.set(pauses.get() + 1);
        if pauses.get() > 1 {
            return;
        }
        let next = tree.root.join("shm0.next");
        std::fs::write(&next, [1; 80]).unwrap();
        let meta = std::fs::metadata(&next).unwrap();
        assert_ne!(meta.ino(), tree.ino, "premise: another file");
        std::fs::rename(&next, &tree.segment).unwrap();
        let maps = mapping_line(meta.dev(), meta.ino(), "rw-s");
        std::fs::write(dir.join("maps"), maps).unwrap();
        tree.locks(&tree.segment);
        made.set(Some((meta.dev(), meta.ino())));
    };
    let given = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || PAUSE * pauses.get(),
        replaced,
    );
    assert_eq!(pauses.get(), 1);
    let (dev, ino) = made.get().expect("the pause replaced the segment");
    let expected = WriterRecord {
        dev,
        ino,
        ..tree.expected()
    };
    assert_eq!(given, Ok(expected));
}

#[test]
fn a_descriptor_that_closed_is_passed_over_and_descriptors_that_are_not_read_refuse_the_record() {
    let tree = Tree::new();
    let dir = tree.daemon();
    let closed = dir.join("fdinfo/4");
    symlink(dir.join("fdinfo/absent"), &closed).unwrap();
    assert_eq!(
        std::fs::read(&closed).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "premise: the entry is listed and its read finds no file"
    );
    assert_eq!(tree.record(), Ok(tree.expected()));
    let lock = dir.join("fdinfo").join(LOCK_FD.to_string());
    let held = std::fs::read(&lock).unwrap();
    std::fs::remove_file(&lock).unwrap();
    let sentence = tree
        .record()
        .expect_err("no lock found and a descriptor that closed");
    assert!(
        sentence.contains(NO_LOCK),
        "a scan with no lock reads every entry, so it met the closed one: {sentence}"
    );

    std::fs::remove_file(&closed).unwrap();
    std::fs::create_dir(&closed).unwrap();
    let sentence = tree
        .record()
        .expect_err("no lock found and a descriptor not read");
    assert!(sentence.contains("fdinfo/4 is not read"), "{sentence}");
    std::fs::write(&lock, held).unwrap();
    assert_eq!(tree.record(), Ok(tree.expected()));
    std::fs::remove_file(&lock).unwrap();
    std::fs::remove_dir(&closed).unwrap();
    let sentence = tree
        .record()
        .expect_err("no lock found and every descriptor read");
    assert!(sentence.contains(NO_LOCK), "{sentence}");

    std::fs::remove_dir_all(dir.join("fdinfo")).unwrap();
    std::fs::write(dir.join("fdinfo"), "").unwrap();
    let sentence = tree.record().expect_err("descriptors that are not listed");
    assert!(sentence.contains("fdinfo is not read"), "{sentence}");
}

/// `read_dir` leaves entry order unspecified. The test varies creation order and descriptor names, and asserts that one layout lists the unread descriptor ahead of the lock's.
#[test]
fn the_lock_is_found_behind_a_descriptor_that_is_not_read_whatever_the_listing_s_order() {
    let mut ahead = 0;
    for (unread, lock, lock_first) in [(4, 5, false), (4, 5, true), (5, 4, false)] {
        let tree = Tree::new();
        let dir = tree.process(DAEMON, &tree.mapping("rw-s"));
        let fdinfo = dir.join("fdinfo");
        if lock_first {
            tree.locks_at(lock, &tree.segment);
        }
        std::fs::create_dir(fdinfo.join(unread.to_string())).unwrap();
        if !lock_first {
            tree.locks_at(lock, &tree.segment);
        }
        let listed: Vec<_> = std::fs::read_dir(&fdinfo)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        let place = |number: u32| listed.iter().position(|name| *name == *number.to_string());
        ahead += usize::from(place(unread) < place(lock));
        assert_eq!(
            tree.record(),
            Ok(tree.expected()),
            "the lock at {lock} beside the unread descriptor {unread}, listed as {listed:?}"
        );
    }
    assert!(
        ahead > 0,
        "premise: one layout lists the unread descriptor ahead of the lock's"
    );
}

#[test]
fn a_link_at_the_segment_s_path_is_not_followed() {
    let tree = Tree::new();
    tree.daemon();
    let real = tree.root.join("shm0.real");
    std::fs::rename(&tree.segment, &real).unwrap();
    tree.locks(&real);
    std::fs::hard_link(&real, &tree.segment).unwrap();
    assert_eq!(
        tree.record(),
        Ok(tree.expected()),
        "control: the file itself at the path, which the process maps and locks"
    );
    std::fs::remove_file(&tree.segment).unwrap();
    symlink(&real, &tree.segment).unwrap();
    let sentence = tree.record().expect_err("a link to that file at the path");
    assert!(sentence.contains("is not read"), "{sentence}");
}

#[test]
fn a_fifo_at_the_segment_s_path_is_refused_and_holds_no_look() {
    use std::os::unix::ffi::OsStrExt;

    let tree = Tree::new();
    tree.daemon();
    assert_eq!(tree.record(), Ok(tree.expected()), "premise: a record");
    std::fs::remove_file(&tree.segment).unwrap();
    let name = std::ffi::CString::new(tree.segment.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (proc, segment) = (tree.proc.clone(), tree.segment.clone());
    let (done, waited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let clock = Cell::new(Duration::ZERO);
        let waits = |_| clock.set(clock.get() + MAPPING_WAIT / 2);
        let _ = done.send(inspect_writer(
            &proc,
            DAEMON,
            &segment,
            || clock.get(),
            waits,
        ));
    });
    let sentence = waited
        .recv_timeout(Duration::from_secs(10))
        .expect("the look returns with no writer at the FIFO")
        .expect_err("a FIFO is no segment");
    assert!(sentence.contains("is not read"), "{sentence}");
}

#[test]
fn a_process_or_a_segment_that_changes_while_the_executable_is_read_gets_no_record() {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Instant;

    type Change = fn(&Tree, &Path);
    const CHANGED: &str = "changed while the executable was read";
    let rows: [(&str, Option<&str>, Change); 4] = [
        ("control: no change", None, |_, _| {}),
        ("another start time", Some(CHANGED), |_, dir| {
            let stat = std::fs::read_to_string(dir.join("stat")).unwrap();
            let moved = stat.replace(" 401869 ", " 401870 ");
            assert_ne!(moved, stat, "premise: the start time is replaced");
            std::fs::write(dir.join("stat"), moved).unwrap();
        }),
        (
            "another segment, mapped and locked",
            Some(CHANGED),
            |tree, dir| {
                let next = tree.root.join("shm0.next");
                std::fs::write(&next, [1; 80]).unwrap();
                let meta = std::fs::metadata(&next).unwrap();
                std::fs::rename(&next, &tree.segment).unwrap();
                let maps = mapping_line(meta.dev(), meta.ino(), "rw-s");
                std::fs::write(dir.join("maps"), maps).unwrap();
                tree.locks(&tree.segment);
            },
        ),
        ("the lock given up", Some(NO_LOCK), |tree, _| {
            let shared = lock_text(tree.dev, tree.ino, "FLOCK  ADVISORY  READ ");
            tree.descriptor(DAEMON, LOCK_FD, &shared);
        }),
    ];
    for (name, said, change) in rows {
        let tree = Tree::new();
        let dir = tree.daemon();
        let exe = dir.join("exe");
        std::fs::remove_file(&exe).unwrap();
        let fifo = std::ffi::CString::new(exe.as_os_str().as_bytes()).unwrap();
        // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let (proc, segment) = (tree.proc.clone(), tree.segment.clone());
        let (done, waited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let record = inspect_writer(&proc, DAEMON, &segment, || MAPPING_WAIT, |_| {});
            let _ = done.send(record);
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut feed = loop {
            let opened = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&exe);
            match opened {
                Ok(feed) => break feed,
                Err(error) => assert!(
                    error.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline,
                    "{name}: the look opens no executable: {error}"
                ),
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        change(&tree, &dir);
        feed.write_all(b"abc").unwrap();
        drop(feed);
        let record = waited.recv_timeout(Duration::from_secs(10)).expect(name);
        match said {
            Some(said) => {
                let sentence = record.expect_err(name);
                assert!(sentence.contains(said), "{name}: {sentence}");
            }
            None => assert_eq!(record, Ok(tree.expected()), "{name}"),
        }
    }
}

#[test]
fn a_process_that_ended_or_states_no_user_gets_no_record() {
    type Break = fn(&Tree, &Path);
    let rows: [(&str, &str, Break); 6] = [
        ("state Z", "has ended", |_, dir| {
            let stat = std::fs::read_to_string(dir.join("stat")).unwrap();
            std::fs::write(dir.join("stat"), stat.replace("(y) S ", "(y) Z ")).unwrap();
        }),
        ("no stat", "stat is not read", |_, dir| {
            std::fs::remove_file(dir.join("stat")).unwrap();
        }),
        ("no effective user", "states no effective user", |_, dir| {
            std::fs::write(dir.join("status"), "Name:\tx\nUid:\t0\t994\t993\n").unwrap();
        }),
        ("no executable", "executable is not read", |_, dir| {
            std::fs::remove_file(dir.join("exe")).unwrap();
        }),
        ("a boot id in another form", "boot id", |tree, _| {
            std::fs::write(tree.proc.join("sys/kernel/random/boot_id"), BOOT).unwrap();
        }),
        (
            "a boot id that is no UTF-8",
            "does not read back as written",
            |tree, _| {
                let mut boot = format!("{BOOT}\n").into_bytes();
                boot[0] = 0xFF;
                std::fs::write(tree.proc.join("sys/kernel/random/boot_id"), boot).unwrap();
            },
        ),
    ];
    for (name, said, broken) in rows {
        let tree = Tree::new();
        let dir = tree.daemon();
        assert_eq!(tree.record(), Ok(tree.expected()), "{name}: whole");
        broken(&tree, &dir);
        let sentence = tree.record().expect_err(name);
        assert!(sentence.contains(said), "{name}: {sentence}");
    }
    let tree = Tree::new();
    let sentence = tree.record().expect_err("no process");
    assert!(
        sentence.contains("process 4242 is not opened"),
        "{sentence}"
    );
}
