//! The tests exercise `inspect_writer` and its scan of other processes against synthetic `/proc` trees.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::clock_record::{MAPPING_WAIT, inspect_writer, maps_writable, other_writer};
use super::clock_writer::WriterRecord;

const BOOT: &str = "db9e86bf-88ef-4d44-9227-72b44517e344";
/// `ABC` is the SHA-256 of the three bytes `abc`, which each tree stores as the process's executable.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const DAEMON: u32 = 4242;
const OTHER: u32 = 5000;
const PAUSE: Duration = Duration::from_millis(100);

fn mapping_line(dev: u64, ino: u64, perms: &str) -> String {
    let (major, minor) = (libc::major(dev), libc::minor(dev));
    format!(
        "ffff80000000-ffff80001000 {perms} 00000000 {major:02x}:{minor:02x} {ino}                    /dev/shm/shm0\n"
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
        std::fs::create_dir_all(dir.join("fd")).unwrap();
        std::fs::create_dir_all(dir.join("fdinfo")).unwrap();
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

    fn descriptor(&self, pid: u32, number: u32, target: &Path, flags: &str) {
        let dir = self.proc.join(pid.to_string());
        symlink(target, dir.join("fd").join(number.to_string())).unwrap();
        let ino = std::fs::metadata(target).unwrap().ino();
        let text = format!("pos:\t0\nflags:\t{flags}\nmnt_id:\t26\nino:\t{ino}\n");
        std::fs::write(dir.join("fdinfo").join(number.to_string()), text).unwrap();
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
fn a_process_that_maps_the_segment_shared_and_writable_gets_its_record() {
    let tree = Tree::new();
    let others = format!(
        "aaaac0000000-aaaac0001000 r-xp 00000000 103:01 77 /usr/bin/clockbound\n{}",
        tree.mapping("rw-s")
    );
    tree.process(DAEMON, &others);
    assert_eq!(tree.record(), Ok(tree.expected()));
    tree.process(OTHER, &tree.mapping("r--s"));
    tree.descriptor(OTHER, 3, &tree.segment, "0100000");
    tree.descriptor(
        OTHER,
        4,
        &tree.proc.join("sys/kernel/random/boot_id"),
        "0100002",
    );
    assert_eq!(
        tree.record(),
        Ok(tree.expected()),
        "a reader of the segment and a writer of another file are no writers of it"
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
}

#[test]
fn the_mapping_is_awaited_to_its_bound() {
    let tree = Tree::new();
    let dir = tree.process(DAEMON, &tree.mapping("r--s"));
    let pauses = RefCell::new(Vec::new());
    let appears = |time| {
        pauses.borrow_mut().push(time);
        std::fs::write(dir.join("maps"), tree.mapping("rw-s")).unwrap();
    };
    let record = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || Duration::ZERO,
        appears,
    );
    assert_eq!((record, pauses.take()), (Ok(tree.expected()), vec![PAUSE]));

    std::fs::write(dir.join("maps"), tree.mapping("rw-p")).unwrap();
    let clock = Cell::new(Duration::ZERO);
    let waits = |time| {
        pauses.borrow_mut().push(time);
        clock.set(clock.get() + MAPPING_WAIT / 2);
    };
    let refused = inspect_writer(&tree.proc, DAEMON, &tree.segment, || clock.get(), waits);
    assert_eq!(pauses.take(), vec![PAUSE; 2]);
    let sentence = refused.expect_err("no mapping inside the wait");
    assert!(
        sentence.contains("maps no shared writable mapping"),
        "{sentence}"
    );
}

#[test]
fn a_segment_that_is_absent_at_the_first_look_is_awaited_with_its_mapping() {
    let tree = Tree::new();
    let dir = tree.process(DAEMON, "");
    std::fs::remove_file(&tree.segment).unwrap();
    let pauses = RefCell::new(Vec::new());
    let made = Cell::new(None);
    let appears = |time| {
        pauses.borrow_mut().push(time);
        if pauses.borrow().len() < 2 {
            return;
        }
        std::fs::write(&tree.segment, [0; 80]).unwrap();
        let meta = std::fs::metadata(&tree.segment).unwrap();
        let maps = mapping_line(meta.dev(), meta.ino(), "rw-s");
        std::fs::write(dir.join("maps"), maps).unwrap();
        made.set(Some((meta.dev(), meta.ino())));
    };
    let given = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || Duration::ZERO,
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

    std::fs::remove_file(&tree.segment).unwrap();
    let clock = Cell::new(Duration::ZERO);
    let waits = |_| clock.set(clock.get() + MAPPING_WAIT / 2);
    let sentence = inspect_writer(&tree.proc, DAEMON, &tree.segment, || clock.get(), waits)
        .expect_err("no segment inside the wait");
    assert_eq!(clock.get(), MAPPING_WAIT);
    assert!(sentence.contains("is not read"), "{sentence}");
}

#[test]
fn a_segment_replaced_by_another_file_during_the_wait_is_recorded_by_the_file_the_process_maps() {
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
fn another_writer_of_the_segment_refuses_the_record() {
    type Lay = fn(&Tree);
    let writers: [(&str, Lay); 5] = [
        ("a shared writable mapping", |tree| {
            tree.process(OTHER, &tree.mapping("rw-s"));
        }),
        ("a descriptor open for reading and writing", |tree| {
            tree.process(OTHER, "");
            tree.descriptor(OTHER, 7, &tree.segment, "0100002");
        }),
        ("a descriptor open for writing", |tree| {
            tree.process(OTHER, "");
            tree.descriptor(OTHER, 7, &tree.segment, "0100001");
        }),
        ("a descriptor whose flags are not stated", |tree| {
            tree.process(OTHER, "");
            tree.descriptor(OTHER, 7, &tree.segment, "0100000");
            let text = format!("pos:\t0\nino:\t{}\n", tree.ino);
            std::fs::write(tree.proc.join("5000/fdinfo/7"), text).unwrap();
        }),
        ("a descriptor whose inode is not stated", |tree| {
            tree.process(OTHER, "");
            tree.descriptor(OTHER, 7, &tree.segment, "0100000");
            std::fs::write(
                tree.proc.join("5000/fdinfo/7"),
                "pos:\t0\nflags:\t0100000\n",
            )
            .unwrap();
        }),
    ];
    for (name, lay) in writers {
        let tree = Tree::new();
        tree.process(DAEMON, &tree.mapping("rw-s"));
        assert_eq!(tree.record(), Ok(tree.expected()), "{name}: alone");
        lay(&tree);
        let sentence = tree.record().expect_err(name);
        assert!(sentence.contains("5000"), "{name}: {sentence}");
    }
}

#[test]
fn a_process_that_ended_during_the_scan_is_skipped_and_an_unread_one_refuses_the_record() {
    let tree = Tree::new();
    tree.process(DAEMON, &tree.mapping("rw-s"));
    let other = tree.process(OTHER, "");
    tree.descriptor(OTHER, 7, &tree.segment, "0100002");
    std::fs::remove_file(other.join("fd/7")).unwrap();
    assert_eq!(
        other_writer(&tree.proc, DAEMON, tree.dev, tree.ino),
        Ok(None),
        "a descriptor closed between its flags and its status"
    );
    std::fs::remove_file(other.join("fdinfo/7")).unwrap();
    let looped = other.join("fd/8");
    symlink(&looped, &looped).unwrap();
    let elsewhere = format!("pos:\t0\nflags:\t0100002\nino:\t{}\n", tree.ino + 1);
    std::fs::write(other.join("fdinfo/8"), elsewhere).unwrap();
    assert!(
        std::fs::metadata(&looped).is_err(),
        "premise: the descriptor's status is not read"
    );
    assert_eq!(
        other_writer(&tree.proc, DAEMON, tree.dev, tree.ino),
        Ok(None),
        "a descriptor of another inode is judged by its fdinfo alone"
    );
    std::fs::remove_dir_all(other.join("fdinfo")).unwrap();
    assert_eq!(
        other_writer(&tree.proc, DAEMON, tree.dev, tree.ino),
        Ok(None)
    );
    std::fs::remove_file(other.join("maps")).unwrap();
    assert_eq!(
        other_writer(&tree.proc, DAEMON, tree.dev, tree.ino),
        Ok(None)
    );
    assert_eq!(tree.record(), Ok(tree.expected()));

    std::fs::create_dir(other.join("maps")).unwrap();
    let sentence = tree.record().expect_err("mappings that are not read");
    assert!(sentence.contains("5000/maps is not read"), "{sentence}");
    std::fs::remove_dir(other.join("maps")).unwrap();
    std::fs::write(other.join("maps"), "").unwrap();
    std::fs::write(other.join("fdinfo"), "").unwrap();
    let sentence = tree.record().expect_err("descriptors that are not listed");
    assert!(sentence.contains("5000/fdinfo is not read"), "{sentence}");
}

#[test]
fn a_look_that_fails_is_taken_again_until_it_passes_or_the_wait_ends() {
    let tree = Tree::new();
    tree.process(DAEMON, &tree.mapping("rw-s"));
    let other = tree.process(OTHER, "");
    tree.descriptor(OTHER, 7, &tree.segment, "0100002");
    let pauses = Cell::new(0_u32);
    let closes = |_| {
        pauses.set(pauses.get() + 1);
        if pauses.get() == 3 {
            std::fs::remove_file(other.join("fdinfo/7")).unwrap();
        }
    };
    let given = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || PAUSE * pauses.get(),
        closes,
    );
    assert_eq!((given, pauses.get()), (Ok(tree.expected()), 3));

    tree.descriptor(OTHER, 9, &tree.segment, "0100001");
    pauses.set(0);
    let counts = |_| pauses.set(pauses.get() + 1);
    let sentence = inspect_writer(
        &tree.proc,
        DAEMON,
        &tree.segment,
        || PAUSE * pauses.get(),
        counts,
    )
    .expect_err("a writer that stays");
    assert_eq!(PAUSE * pauses.get(), MAPPING_WAIT);
    assert!(sentence.contains("process 5000 "), "{sentence}");
}

#[test]
fn a_process_that_ended_or_states_no_user_gets_no_record() {
    type Break = fn(&Tree, &Path);
    let rows: [(&str, &str, Break); 5] = [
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
    ];
    for (name, said, broken) in rows {
        let tree = Tree::new();
        let dir = tree.process(DAEMON, &tree.mapping("rw-s"));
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
