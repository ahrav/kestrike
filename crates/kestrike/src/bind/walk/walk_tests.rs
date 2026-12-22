//! The walk's descriptor reads below the procfs seam: a descriptor the walk
//! cannot identify fails the walk.

use std::ffi::CStr;
use std::io;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use super::super::identity::walk_label;
use super::super::reading_label_tests::printed;
use super::{Facts, Node, Os, Queue, Status, Unanswered, Walker, answer, keep, unfailed};

/// A descriptor table whose descriptor `n` answers `statx` with record `n`.
struct Records(Vec<libc::statx>);

impl Os for Records {
    type Table = ();

    fn status(&self, _: &CStr) -> io::Result<Status> {
        unreachable!("a descriptor read reads no status")
    }

    fn open(&self, _: &CStr) -> io::Result<()> {
        unreachable!("a descriptor read opens no table")
    }

    fn entries(&self, _: &(), _: &mut [u8], _: impl FnMut(&CStr)) -> io::Result<()> {
        unreachable!("a descriptor read lists no table")
    }

    fn node(&self, _: &(), name: &CStr) -> io::Result<Option<Node>> {
        let at: usize = name.to_str().unwrap().parse().unwrap();
        Node::of(&self.0[at])
    }

    fn shares_leader_table(&self, _: u32, _: u32) -> bool {
        unreachable!("a descriptor read compares no tables")
    }

    fn started(&self, _: u32, _: u32) -> Option<u64> {
        unreachable!("a descriptor read reads no start time")
    }

    fn last_task(&self) -> Option<u32> {
        Some(0)
    }
}

#[unit_fixture]
/// A `statx` record that reports the fields in `mask` for a file of type
/// `kind` with device number `major:minor`.
fn statx_record(mask: u32, kind: libc::mode_t, (major, minor): (u32, u32)) -> libc::statx {
    // SAFETY: `statx` holds integers alone, and zero is a value of each.
    let mut record: libc::statx = unsafe { std::mem::zeroed() };
    record.stx_mask = mask;
    record.stx_mode = u16::try_from(kind).unwrap();
    record.stx_rdev_major = major;
    record.stx_rdev_minor = minor;
    record
}

/// The walk fails when it cannot identify a descriptor. A descriptor whose
/// `statx` record withholds the file's type may be the device the walk
/// looks for, so reading it fails the walk. A record that states a block
/// device's type is kept by its device number, and one that states a
/// regular file's type and withholds its inode is passed over, since the
/// file is known to be no device.
#[test]
fn a_descriptor_whose_file_type_is_withheld_fails_the_walk() {
    let device = Node::Device {
        block: true,
        major: 259,
        minor: 3,
    };
    let read = |record: libc::statx| {
        let os = Records(vec![record]);
        let queue = Queue::<()>::default();
        let matches = |node: Node| node == device;
        let facts = Facts {
            reports_count: true,
            kcmp: true,
            begun: None,
            walkers: 1,
        };
        let mut walker = Walker::new(&os, &queue, &matches, facts);
        walker.read(&(), c"0");
        (walker.found.clone(), walker.failed)
    };
    assert_eq!(
        read(statx_record(libc::STATX_TYPE, libc::S_IFBLK, (259, 3))),
        (vec![device], None),
        "premise: a block device's descriptor is found"
    );
    assert_eq!(
        read(statx_record(libc::STATX_TYPE, libc::S_IFREG, (0, 0))),
        (vec![], None),
        "premise: a regular file of unknown inode is passed over"
    );
    assert_eq!(
        read(statx_record(0, libc::S_IFBLK, (259, 3))),
        (vec![], Some(Unanswered::Unread)),
        "a descriptor of unknown type was passed over"
    );
}

/// A walker that panics fails the walk as a failed walker. The walk
/// catches the panic, sets the queue aborted so that no other walker waits
/// for the work it left, and has no answer, and the check prints that
/// cause under the walk's walker label. The table here panics at its first
/// read, the stat of the queued process's `task` directory.
#[test]
fn a_walker_that_panics_fails_the_walk_under_the_walker_label() {
    let os = Records(Vec::new());
    let queue = Queue::<()>::default();
    queue.push(&queue.processes, &mut vec![7], true);
    queue.listed.store(true, Ordering::Release);
    let facts = Facts {
        reports_count: true,
        kcmp: true,
        begun: None,
        walkers: 1,
    };
    let found = Mutex::new(Ok(Vec::new()));
    Walker::new(&os, &queue, &|_| true, facts).walk(&found);
    assert!(
        queue.aborted.load(Ordering::Acquire),
        "premise: the walker panicked at the table's first read"
    );
    let refused = answer(found, Ok(()));
    assert_eq!(refused, Err(Unanswered::Walker));
    assert_eq!(
        refused.map_err(|cause| printed(walk_label(cause))),
        Err("kestrike-bind: identity: unverifiable what=processes-walker".to_owned())
    );
}

/// A `found` that a panic left poisoned holds no answer a walk can trust,
/// so the walk fails as a failed walker whatever the cell holds and
/// whatever its rounds returned.
#[test]
fn a_poisoned_found_fails_the_walk_as_a_failed_walker() {
    let found = Mutex::new(Ok(vec![Node::File {
        major: 8,
        minor: 1,
        inode: 12,
    }]));
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = found.lock().unwrap();
        panic!("a panic under the lock");
    }));
    assert!(
        poisoned.is_err() && found.is_poisoned(),
        "premise: the lock is poisoned"
    );
    assert_eq!(answer(found, Ok(())), Err(Unanswered::Walker));
}

/// The walkers' shared result holds each node once, however many walkers,
/// rounds and closing passes find it: a closing pass reads again the
/// tables an earlier pass read, and a walk makes up to 300 of them, so a
/// result that kept every read would grow with the passes where the
/// answer needs each node once. A node that one early pass alone found
/// stays, and the walk's answer names each node once, in ascending order.
#[test]
fn the_walkers_result_keeps_each_node_once_however_many_passes_find_it() {
    let node = |inode| Node::File {
        major: 8,
        minor: 1,
        inode,
    };
    let found = Mutex::new(Ok(Vec::new()));
    // One early pass alone finds the first node.
    keep(&found, Ok(vec![node(30)]));
    for pass in 0..300 {
        // Each pass finds one node at two reads of a table and another at
        // one, as a table read at its listing and at its relisting gives.
        keep(&found, Ok(vec![node(20), node(10), node(20)]));
        let kept = found.lock().unwrap().as_ref().map_or(0, Vec::len);
        assert_eq!(kept, 3, "behind pass {pass}");
    }
    assert_eq!(
        answer(found, Ok(())),
        Ok(vec![node(10), node(20), node(30)])
    );
}

/// A walker keeps the cause of its first failure: a later failure of
/// another kind and a later failed read leave it standing, and the
/// walker's run returns it, so the label a bind prints for that walker is
/// the label of what it met first.
#[test]
fn a_walker_that_fails_twice_returns_its_first_cause() {
    let os = Records(Vec::new());
    let queue = Queue::<()>::default();
    queue.listed.store(true, Ordering::Release);
    let facts = Facts {
        reports_count: true,
        kcmp: true,
        begun: None,
        walkers: 1,
    };
    let mut walker = Walker::new(&os, &queue, &|_| true, facts);
    walker.fail(Unanswered::Descriptors);
    walker.fail(Unanswered::Threads);
    walker.note(&io::Error::other("a read that failed"));
    assert_eq!(walker.run(), Err(Unanswered::Descriptors));
}

/// A walk returns the cause of the first walker that failed or could not
/// start. A walker that fails later, a walker that finds nodes and rounds
/// or closing passes that fail behind it leave that cause standing, and a
/// walk whose walkers all read on returns the cause of its rounds or its
/// closing passes.
#[test]
fn a_walk_returns_the_cause_of_its_first_failed_walker() {
    let file = Node::File {
        major: 8,
        minor: 1,
        inode: 12,
    };
    let found = Mutex::new(Ok(Vec::new()));
    keep(&found, Ok(vec![file]));
    keep(&found, Err(Unanswered::Descriptors));
    keep(&found, Err(Unanswered::Threads));
    keep(&found, Ok(vec![file]));
    assert_eq!(
        answer(found, Err(Unanswered::Moving)),
        Err(Unanswered::Descriptors)
    );
    let found = Mutex::new(Ok(Vec::new()));
    keep(&found, Ok(vec![file, file]));
    assert_eq!(
        answer(found, Err(Unanswered::Moving)),
        Err(Unanswered::Moving)
    );
    let found = Mutex::new(Ok(Vec::new()));
    keep(&found, Ok(vec![file, file]));
    assert_eq!(answer(found, Ok(())), Ok(vec![file]));
}

/// A closing pass reads `found` behind its own reads. The reading passes
/// while every walker read on, returns the cause of the first walker that
/// failed, and takes a `found` that a panic left poisoned for a failed
/// walker: the cause the walk's answer returns for each.
#[test]
fn a_closing_pass_reads_a_failed_walker_s_cause_as_the_walk_s_answer_returns_it() {
    let file = Node::File {
        major: 8,
        minor: 1,
        inode: 12,
    };
    let found = Mutex::new(Ok(Vec::new()));
    keep(&found, Ok(vec![file]));
    assert_eq!(unfailed(&found), Ok(()));
    keep(&found, Err(Unanswered::Descriptors));
    keep(&found, Err(Unanswered::Threads));
    assert_eq!(unfailed(&found), Err(Unanswered::Descriptors));
    assert_eq!(answer(found, Ok(())), Err(Unanswered::Descriptors));

    let found = Mutex::new(Ok(vec![file]));
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = found.lock().unwrap();
        panic!("a panic under the lock");
    }));
    assert!(
        poisoned.is_err() && found.is_poisoned(),
        "premise: the lock is poisoned"
    );
    assert_eq!(unfailed(&found), Err(Unanswered::Walker));
    assert_eq!(answer(found, Ok(())), Err(Unanswered::Walker));
}
