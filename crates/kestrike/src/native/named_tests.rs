//! A held start's check of where a range lies and the start's list, over a made ring and a made
//! library and over real mappings of the test process: files of a start's directory in a pool of
//! ordinary files, a file whose name is gone, a file beside the directory, a mapping of no file and a
//! private one. Each case that installs the process's pin runs in a child of its own, since the pin's
//! table is the process's. One case plays a crash: a first child that lets ranges in and is ended by
//! a signal, and what stands behind it.
//!
//! The premise of each case is a scratch file system whose mappings the kernel lists under the
//! file's own device and inode, as hugetlbfs, tmpfs, XFS and ext4 do.

use std::fs;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::named::{DeviceNumber, LIST, Outside, Reading};
use super::pin::{self, PinError, PinStep};
use super::pin_tests::{Event, Made};
use crate::bind::{HeldMemory, Host, OwnerLock, PAGED_RANGES, ScratchStart};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::storage::device::{marked_ahead, quiet_boot};
use crate::storage::{HugepageSize, LinuxPlatform, Platform};

const PAGE: usize = 2 << 20;

const CHILD: Duration = Duration::from_secs(120);

/// The bound of each wait for the child that crashes.
const CRASH: Duration = Duration::from_secs(60);

/// A start's directory in a pool of ordinary files, which reads as a pool of 2 MiB pages.
fn start(tag: &str) -> (ScratchStart, HeldMemory) {
    let scratch = ScratchStart::new(tag);
    let held = scratch.held.paged(PAGE as u64);
    (scratch, held)
}

/// Maps the first `pages` pages of `file` shared, for the life of the process.
fn shared(file: &fs::File, pages: usize) -> usize {
    let mapped = LinuxPlatform.map_held_hugepages(file.as_fd(), pages * PAGE, HugepageSize::TwoMiB);
    mapped.expect("premise: the file maps").as_ptr().addr()
}

/// A new file of `pages` pages at `path`, mapped shared.
fn file_at(path: &Path, pages: usize) -> usize {
    let file = fs::File::create_new(path).expect("premise: the file is new");
    file.set_len((pages * PAGE) as u64).unwrap();
    shared(&file, pages)
}

/// A new file of `pages` pages under `name` in `directory`, mapped shared.
fn file_in(directory: &HeldMemory, name: &str, pages: usize) -> usize {
    let len = pages * PAGE;
    let mapped = directory.mapped(name, len as u64, |file| {
        let mapped = LinuxPlatform.map_held_hugepages(file, len, HugepageSize::TwoMiB);
        mapped.map_err(|code| code.0)
    });
    mapped
        .expect("premise: the directory takes the file")
        .as_ptr()
        .addr()
}

/// The major and minor numbers of the device and the inode of the file at `path`, as its status
/// gives them.
fn numbers(path: &Path) -> (u32, u32, u64) {
    let found = fs::metadata(path).expect("premise: the file stands");
    let device = found.dev();
    (libc::major(device), libc::minor(device), found.ino())
}

/// The device and the inode of the file at `path`, as the check names them in a refusal.
fn file_of(path: &Path) -> (DeviceNumber, u64) {
    let (major, minor, inode) = numbers(path);
    let device = DeviceNumber::of(major, minor).expect("premise: a device number");
    (device, inode)
}

/// What the check reads of a shared mapping of the file at `path` that the directory does not name.
fn unnamed(path: &Path) -> Reading {
    let (device, inode) = file_of(path);
    Reading::Unnamed { device, inode }
}

/// The refusal that the pin keeps for the library's page at `va` whose mapping reads as `reading`.
fn outside(va: usize, reading: Reading) -> Option<PinError> {
    let refused = Outside {
        va,
        len: PAGE,
        library: true,
        reading,
    };
    Some(PinError {
        step: PinStep::Outside(refused),
        code: 0,
    })
}

/// The start's list as text: the bytes of its file up to the first zero byte.
fn list(directory: &HeldMemory) -> String {
    list_at(directory.path())
}

/// The list's first line for the start of `directory` in this process.
fn head(directory: &HeldMemory) -> String {
    let (pid, at) = (std::process::id(), directory.path().display());
    format!("held start {pid} {at}\n")
}

/// One line of the list: the range, the offset in its file and the file's name below the directory.
fn listed(va: usize, len: usize, offset: usize, name: &str) -> String {
    format!("{va:x}-{:x} {offset:x} {name}\n", va + len)
}

const UNLINKED: &str = concat!(
    "native::named_tests::",
    "a_page_of_a_file_whose_name_is_gone_is_refused_ahead_of_its_frame_read",
);

/// A page the library maps from a file whose name is gone is refused where it is held: the hold
/// answers the library with a refusal, nothing is pinned and no frame of the page is read, and the
/// refusal the pin keeps names the page's range and what the kernel reads there, a shared mapping of
/// the file by its device and inode, which the start's directory names no more. The page of a file
/// that keeps its name is let in ahead of it.
///
/// The case rejects a hold that pins without asking for the file.
#[test]
fn a_page_of_a_file_whose_name_is_gone_is_refused_ahead_of_its_frame_read() {
    exact_child::run(UNLINKED, CHILD, || {
        let (_scratch, held) = start("named-unlinked");
        let made = Made::new();
        assert_eq!(made.hold_in(&held), Ok(true));
        let kept = file_in(&held, "library-0", 1);
        let gone = file_in(&held, "library-1", 1);
        let at = held.path().join("library-1");
        let (major, minor, inode) = numbers(&at);
        let unlinked = unnamed(&at);
        fs::remove_file(&at).unwrap();
        assert!(made.library.take(kept, PAGE), "a file that keeps its name");
        assert!(!made.library.take(gone, PAGE), "the unlinked file's page");
        assert_eq!(pin::refused(), outside(gone, unlinked));
        let events = [Event::Pin(kept, PAGE), Event::Frame(kept, PAGE)];
        assert_eq!(made.journal.events(), events);
        let said = pin::refused().unwrap().to_string();
        let range = format!("{gone:#x}..{:#x}", gone + PAGE);
        let read = format!("a shared mapping of inode {inode} on device {major:x}:{minor:x}");
        assert!(said.contains(&range) && said.contains(&read), "{said}");
        let shown = format!("{:?}", pin::refused().unwrap());
        let step = format!("PinError {{ step: Outside(Outside {{ range: {range}, library: true, ");
        assert!(shown.starts_with(&step) && shown.contains(&read), "{shown}");
        pin::end();
    });
}

const BESIDE: &str = concat!(
    "native::named_tests::",
    "a_page_of_a_file_outside_the_start_s_directory_is_refused_ahead_of_its_frame_read",
);

/// A page of a file that stands in the pool beside the start's directory is refused where it is
/// held, by its range and the file's device and inode, though the directory names a file of its own
/// under the same name. Nothing is pinned for it and no frame of it is read.
///
/// The case rejects a hold that pins without asking for the file, and a check that finds the
/// mapping's name in the directory and compares no inode: the directory's own `library-0` answers
/// to the outside file's name.
#[test]
fn a_page_of_a_file_outside_the_start_s_directory_is_refused_ahead_of_its_frame_read() {
    exact_child::run(BESIDE, CHILD, || {
        let (scratch, held) = start("named-beside");
        let made = Made::new();
        assert_eq!(made.hold_in(&held), Ok(true));
        file_in(&held, "library-0", 1);
        let at = scratch.pool().join("library-0");
        let beside = file_at(&at, 1);
        assert!(!made.library.take(beside, PAGE), "the outside file's page");
        assert_eq!(pin::refused(), outside(beside, unnamed(&at)));
        assert_eq!(made.journal.events(), []);
        pin::end();
    });
}

const FILELESS: &str = concat!(
    "native::named_tests::",
    "a_page_of_an_anonymous_or_a_private_mapping_is_refused_ahead_of_its_frame_read",
);

/// A page of a mapping of no file is refused where it is held, and so is a page of a private
/// mapping of a file that the start's directory names: a write to such a page lands in the
/// process's own copy, which leaves with the process. Each page is held in a start of its own, since
/// the pin keeps its first refusal.
///
/// The case rejects a hold that pins without asking for the file, and a check that reads the
/// file and not the mapping's kind: the private mapping is of a named file.
#[test]
fn a_page_of_an_anonymous_or_a_private_mapping_is_refused_ahead_of_its_frame_read() {
    exact_child::run(FILELESS, CHILD, || {
        let (_scratch, held) = start("named-fileless");
        let made = Made::new();
        assert_eq!(made.hold_in(&held), Ok(true));
        let mapped = LinuxPlatform.map_inaccessible(PAGE);
        let anonymous = mapped.expect("premise: a page maps").as_ptr().addr();
        assert!(!made.library.take(anonymous, PAGE), "the page of no file");
        assert_eq!(pin::refused(), outside(anonymous, Reading::Anonymous));
        assert_eq!(made.journal.events(), []);
        pin::end();

        let (_scratch, held) = start("named-private");
        let made = Made::new();
        assert_eq!(made.hold_in(&held), Ok(true));
        file_in(&held, "library-0", 1);
        let at = held.path().join("library-0");
        let file = fs::File::open(&at).unwrap();
        let (none, flags) = (libc::PROT_NONE, libc::MAP_PRIVATE);
        // SAFETY: the kernel chooses the address of a new mapping of the open file, which nothing reads.
        let private =
            unsafe { libc::mmap(std::ptr::null_mut(), PAGE, none, flags, file.as_raw_fd(), 0) };
        assert_ne!(private, libc::MAP_FAILED, "premise: the file maps private");
        let private = private.addr();
        assert!(!made.library.take(private, PAGE), "the private page");
        let (device, inode) = file_of(&at);
        let read = Reading::Private { device, inode };
        assert_eq!(pin::refused(), outside(private, read));
        assert_eq!(made.journal.events(), []);
        pin::end();
    });
}

const LATER: &str = concat!(
    "native::named_tests::",
    "a_page_that_comes_behind_the_initialization_passes_the_same_check_and_enters_the_list",
);

/// A page the library takes once the start runs passes the check its first pages passed and
/// enters the list. The list read where the initialization returned holds the arena, which was
/// pinned ahead of the check's installation, and the library's first page. Each page taken later
/// adds its line, a page of a file the library made later among them, and each frame is read
/// behind its pin. A later page of no file is refused as a first one is, and adds nothing.
///
/// The case rejects a hold that pins a later page with no check and no line: the later page of no
/// file is then let in, and the list holds no line of a page.
#[test]
fn a_page_that_comes_behind_the_initialization_passes_the_same_check_and_enters_the_list() {
    exact_child::run(LATER, CHILD, || {
        let (_scratch, held) = start("named-later");
        let made = Made::new();
        let arena = file_in(&held, "arena", 2);
        assert_eq!(made.begin(arena, 2 * PAGE), Ok(true));
        assert_eq!(made.hold_in(&held), Ok(false));
        let first = file_in(&held, "library-0", 2);
        assert!(made.library.take(first, PAGE), "the first page");
        let returned = [
            head(&held),
            listed(arena, 2 * PAGE, 0, "arena"),
            listed(first, PAGE, 0, "library-0"),
        ];
        let returned = returned.concat();
        assert_eq!(list(&held), returned, "where the initialization returned");

        assert!(made.library.take(first + PAGE, PAGE), "a later page");
        let grown = file_in(&held, "library-1", 1);
        assert!(made.library.take(grown, PAGE), "a page of a later file");
        let mapped = LinuxPlatform.map_inaccessible(PAGE);
        let anonymous = mapped.expect("premise: a page maps").as_ptr().addr();
        assert!(
            !made.library.take(anonymous, PAGE),
            "a later page of no file"
        );
        assert_eq!(pin::refused(), outside(anonymous, Reading::Anonymous));
        let later = [
            listed(first + PAGE, PAGE, PAGE, "library-0"),
            listed(grown, PAGE, 0, "library-1"),
        ];
        assert_eq!(list(&held), returned + &later.concat());
        assert_eq!(made.journal.unpinned_reads(), []);
        pin::end();
    });
}

const LISTED: &str = concat!(
    "native::named_tests::",
    "the_list_holds_each_range_a_start_of_made_pages_let_in_with_its_file",
);

/// The list of a start of two ranges, read from its file in the start's directory. Its first line
/// says that it speaks for a held start, with the process and the directory. One line follows for
/// each range the start let in, in the order it let them in: the range, its offset in its file and
/// the file's name below the directory. The first range's arena, pinned ahead of the check's
/// installation, is walked in first. The library's two pages follow, the second at its offset of
/// one page. The second range's arena, pinned where it is registered, comes last. A page the
/// library gives back keeps its line.
///
/// The case rejects a list that leaves out what was pinned ahead of the check's installation: its
/// first range is then the library's page.
#[test]
fn the_list_holds_each_range_a_start_of_made_pages_let_in_with_its_file() {
    exact_child::run(LISTED, CHILD, || {
        PAGED_RANGES.set(Some(PAGE as u64));
        let scratch = ScratchStart::new("named-listed");
        let two = std::num::NonZeroU32::new(2).unwrap();
        let ranges = scratch.lock.held_ranges(scratch.pool(), two).unwrap();
        let library = ranges.start().directory().unwrap();
        let arenas = [0, 1].map(|k| {
            let range = ranges.range(k).unwrap().directory().unwrap();
            file_in(range, "arena", 2)
        });
        let made = Made::new();
        assert_eq!(made.begin(arenas[0], 2 * PAGE), Ok(true));
        assert_eq!(made.hold_in(library), Ok(false));
        let pages = file_in(library, "library-0", 2);
        assert!(made.library.take(pages, PAGE), "the first page");
        assert!(made.library.take(pages + PAGE, PAGE), "the second page");
        assert_eq!(pin::arena(arenas[1], 2 * PAGE), Ok(true));
        made.library.free(pages, PAGE);
        let lines = [
            head(library),
            listed(arenas[0], 2 * PAGE, 0, "owner.0/arena"),
            listed(pages, PAGE, 0, "library-0"),
            listed(pages + PAGE, PAGE, PAGE, "library-0"),
            listed(arenas[1], 2 * PAGE, 0, "owner.1/arena"),
        ];
        assert_eq!(list(library), lines.concat());
        pin::end();
    });
}

const FULL: &str = concat!(
    "native::named_tests::",
    "a_full_list_refuses_the_range_that_does_not_fit_and_lets_none_in_unlisted",
);

/// The list holds one page of the pool, 2 MiB here, and a range whose line does not fit is refused:
/// the start lets no range in unlisted. The library takes ranges of 4,096 bytes of one file under a
/// name of 255 bytes until the lengths of the lines fill the page. Each range up to there is let in
/// with its line. The first range whose line does not fit is refused by the list: it leaves the
/// pin's table again and no frame of it is read. The list then holds the lines of the ranges that
/// were let in and nothing of the refused one.
///
/// The case rejects a hold that lets a range in where the list did not take its line.
#[test]
fn a_full_list_refuses_the_range_that_does_not_fit_and_lets_none_in_unlisted() {
    exact_child::run(FULL, CHILD, || {
        const SMALL: usize = 4096;
        let (_scratch, held) = start("named-full");
        let made = Made::new();
        assert_eq!(made.hold_in(&held), Ok(true));
        let name = "l".repeat(255);
        let base = file_in(&held, &name, 16);
        let (mut text, mut taken) = (head(&held), 0);
        loop {
            let va = base + taken * SMALL;
            let line = listed(va, SMALL, taken * SMALL, &name);
            if text.len() + line.len() > PAGE {
                break;
            }
            assert!(made.library.take(va, SMALL), "range {taken}");
            text.push_str(&line);
            taken += 1;
            assert!(
                taken < 16 * PAGE / SMALL,
                "premise: the file outlasts the list"
            );
        }
        let refused = base + taken * SMALL;
        assert!(
            !made.library.take(refused, SMALL),
            "the range past the list"
        );
        let unlisted = Outside {
            va: refused,
            len: SMALL,
            library: true,
            reading: Reading::Unlisted(libc::ENOSPC),
        };
        let step = PinStep::Outside(unlisted);
        assert_eq!(pin::refused(), Some(PinError { step, code: 0 }));
        assert_eq!(list(&held), text);
        let events = made.journal.events();
        let (pin, unpin) = (Event::Pin(refused, SMALL), Event::Unpin(refused, SMALL));
        assert_eq!(events[events.len() - 2..], [pin, unpin]);
        assert!(!events.contains(&Event::Frame(refused, SMALL)));
        assert_eq!(made.journal.unpinned_reads(), []);
        pin::end();
    });
}

/// A registration on a held start whose pin refuses the arena's range by its file refuses at a
/// step of its own, which carries the range and what the kernel reads there: no frame is read,
/// nothing stays registered, and the arena is free to release. Its line opens with the step's name
/// and gives the pin's own words.
///
/// The case rejects a registration that reports the refusal as a failed pin with an error number:
/// the range and the kernel's reading are then gone from its line.
#[test]
fn a_registration_refuses_an_arena_outside_the_start_s_files_at_a_step_of_its_own() {
    use super::dma::DmaPolicy;
    use super::env::Environment;
    use super::pin_tests::Journal;
    use super::registration::{RegistrationError, RegistrationStep};
    use super::registration_tests::{Fake, PinScript, new_arena, register};
    use crate::storage::Released;

    let (fake, journal) = (Fake::iommu(), Journal::default());
    fake.physical();
    let read = journal.clone();
    let anonymous = |va, len| Outside {
        va,
        len,
        library: false,
        reading: Reading::Anonymous,
    };
    fake.pins(PinScript {
        pin: Box::new(move |va, len| {
            let step = PinStep::Outside(anonymous(va, len));
            Err(PinError { step, code: 0 })
        }),
        unpin: Box::new(|_, _| panic!("a refused pin is not undone")),
        read: Box::new(move |va, len| read.frame(va, len)),
    });
    let env = Environment::detached();
    let arena = new_arena();
    let backing = arena.backing();
    let outside = anonymous(backing.base().as_ptr().addr(), backing.extent());
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let refused = register(&env, &arena, &fake, policy).expect_err("the pin refuses");
    let expected = RegistrationError {
        step: RegistrationStep::Outside(outside),
        code: None,
        page: None,
        retained: false,
    };
    assert_eq!(refused, expected);
    assert_eq!(journal.events(), [], "no frame is read");
    let (start, end) = (outside.va, outside.va + outside.len);
    let line = format!(
        "Outside: on a host with no IOMMU a start lets a range into a device's reach only from a named file \
         of its directory, and the start's range {start:#x}..{end:#x} is refused: the kernel reads there a \
         mapping of no file"
    );
    assert_eq!(refused.refusal(), line);
    assert!(matches!(arena.release(), Ok(Released::Complete)));
}

/// A further start's directory in the scratch pool, which reads as a pool of 2 MiB pages.
fn further(scratch: &ScratchStart) -> HeldMemory {
    let held = scratch.lock.held_memory(scratch.pool());
    held.expect("a further start's directory")
        .paged(PAGE as u64)
}

/// One check's read of the table of mappings is bounded, and each way the table ends ahead of the
/// range's mapping refuses the range by a cause of its own. Over tables of the case's own making,
/// for a range above every line: a table that ends ahead of the range, and one whose next mapping
/// lies above it, read as no mapping at the range's first byte. A line that is no mapping's, and a
/// table that does not read, read as an unread table with the error number. A table that passes
/// 16 MiB ahead of the range reads as a long one: 409,201 lines of 41 bytes are 25 bytes above the
/// bound, and the 409,200 that lie within it read as a table that ended.
///
/// The case rejects a read with no bound, which reads the long table to its end and answers as for
/// the table that ended.
#[test]
fn a_table_that_ends_does_not_read_or_passes_its_bound_refuses_the_range_by_a_cause_of_its_own() {
    use super::named::Check;

    const LINE: &[u8] = b"00001000-00002000 r--p 00000000 00:00 0 \n";
    const BOUND: usize = 16 << 20;
    let scratch = ScratchStart::new("named-table");
    let (va, len) = (0x7000_0000, PAGE);
    let read = |name: &str, table: &[u8], readable: bool| {
        let path = scratch.pool().join(name);
        fs::write(&path, table).unwrap();
        let mut options = fs::OpenOptions::new();
        let opened = options.read(readable).write(!readable);
        let table = opened.open(&path).expect("the made table opens");
        let check = Check::reading(&further(&scratch), table);
        let mut check = check.unwrap_or_else(|unlaid| panic!("the list is laid: {unlaid:?}"));
        check.placed(va, len)
    };
    let ended = Err(Reading::Unmapped(va));
    assert_eq!(read("ends", &LINE.repeat(3), true), ended);
    let above = [
        LINE,
        b"80000000-80200000 rw-s 00000000 00:2e 5 /pool/library-0\n",
    ]
    .concat();
    assert_eq!(read("gap", &above, true), ended);
    let unread = Err(Reading::Unread(libc::EBADMSG));
    assert_eq!(read("text", b"no mapping stands here\n", true), unread);
    let unread = Err(Reading::Unread(libc::EBADF));
    assert_eq!(read("closed", LINE, false), unread);
    let within = BOUND / LINE.len();
    assert_eq!((within, within * LINE.len()), (409_200, BOUND - 16));
    assert_eq!(read("within", &LINE.repeat(within), true), ended);
    let long = Err(Reading::Long);
    assert_eq!(read("long", &LINE.repeat(within + 1), true), long);
}

const LINKED: &str = concat!(
    "native::named_tests::",
    "a_range_s_directory_is_opened_below_the_start_s_with_no_link_followed",
);

/// A range's directory is opened below the start's directory with no link followed. An arena
/// stands in a directory `owner.7` beside the start's directory, and the start's directory holds
/// a link of that name to it: the arena's range is refused by its file's device and inode, where
/// the arena of the start's own `owner.0` is let in and listed under that name.
///
/// The case rejects a check that opens `owner.<k>` through a link: the outside arena then answers
/// to the name.
#[test]
fn a_range_s_directory_is_opened_below_the_start_s_with_no_link_followed() {
    exact_child::run(LINKED, CHILD, || {
        PAGED_RANGES.set(Some(PAGE as u64));
        let scratch = ScratchStart::new("named-linked");
        let one = std::num::NonZeroU32::new(1).unwrap();
        let ranges = scratch.lock.held_ranges(scratch.pool(), one).unwrap();
        let library = ranges.start().directory().unwrap();
        let own = file_in(ranges.range(0).unwrap().directory().unwrap(), "arena", 1);
        let aside = scratch.pool().join("aside/owner.7");
        fs::create_dir_all(&aside).unwrap();
        let outside = file_at(&aside.join("arena"), 1);
        std::os::unix::fs::symlink(&aside, library.path().join("owner.7")).unwrap();
        let made = Made::new();
        assert_eq!(made.hold_in(library), Ok(true));
        assert_eq!(pin::arena(own, PAGE), Ok(true));
        let refused = Outside {
            va: outside,
            len: PAGE,
            library: false,
            reading: unnamed(&aside.join("arena")),
        };
        let step = PinStep::Outside(refused);
        assert_eq!(pin::arena(outside, PAGE), Err(PinError { step, code: 0 }));
        let lines = [head(library), listed(own, PAGE, 0, "owner.0/arena")];
        assert_eq!(list(library), lines.concat());
        assert_eq!(made.journal.events(), [Event::Pin(own, PAGE)]);
        pin::end();
    });
}

const UNLAID: &str = concat!(
    "native::named_tests::",
    "a_start_that_cannot_lay_its_list_is_refused_by_the_list_s_cause_ahead_of_every_range",
);

/// A start that cannot lay its list is refused where its check is installed, by a cause that
/// names the list, ahead of every range: the installation that made the ring ends it again, and
/// the library is left with no hold. A directory that holds a file `held-pages` already refuses
/// with `EEXIST`, and one that reads no page size, as a directory outside a hugepage pool, with
/// `EINVAL`. An arena that was pinned ahead stays out of the first directory's file. A list that
/// finds no page says so by either code the kernel gives for it, at the map and at the fault.
///
/// The case rejects an installation that goes on with no list laid, which lets ranges in that no
/// list holds.
#[test]
fn a_start_that_cannot_lay_its_list_is_refused_by_the_list_s_cause_ahead_of_every_range() {
    exact_child::run(UNLAID, CHILD, || {
        let (scratch, held) = start("named-unlaid");
        let arena = file_in(&held, "arena", 1);
        fs::write(held.path().join(LIST), "another's\n").unwrap();
        let made = Made::new();
        let unlaid = |code| {
            let step = PinStep::List;
            Err(PinError { step, code })
        };
        assert_eq!(made.hold_in(&held), unlaid(libc::EEXIST));
        assert!(made.library.hooks().is_none(), "the ring it made is ended");
        assert_eq!(made.journal.events(), [Event::End]);
        assert_eq!(made.begin(arena, PAGE), Ok(true));
        assert_eq!(made.hold_in(&held), unlaid(libc::EEXIST));
        assert!(made.library.hooks().is_some(), "a ring that stood stays");
        assert_eq!(fs::read(held.path().join(LIST)).unwrap(), b"another's\n");
        let said = unlaid(libc::EEXIST).unwrap_err().to_string();
        assert!(said.contains("a file held-pages stands in its directory already"));
        for short in [libc::ENOMEM, libc::EFAULT] {
            let said = unlaid(short).unwrap_err().to_string();
            assert!(said.contains("the file held-pages of its directory, found no page"));
        }
        pin::end();
        let unpaged = scratch.lock.held_memory(scratch.pool()).unwrap();
        assert_eq!(made.hold_in(&unpaged), unlaid(libc::EINVAL));
        assert!(!unpaged.path().join(LIST).exists(), "no file is left");
    });
}

const CRASHING: &str = concat!(
    "native::named_tests::",
    "a_child_lets_ranges_in_from_the_files_of_its_held_start_and_crashes",
);
const CRASHED: &str = concat!(
    "native::named_tests::",
    "behind_a_first_child_s_crash_each_range_it_let_in_stands_on_its_list_and_in_a_named_file_with_its_bytes",
);
const CRASHED_STATE: &str = "KESTRIKE_NAMED_CRASHED_STATE";
const CRASHED_POOL: &str = "KESTRIKE_NAMED_CRASHED_POOL";
const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

/// The ranges the crashing child lets in, in its order: the file's name below the start's directory
/// and the range's offset in it.
const LET_IN: [(&str, usize); 5] = [
    ("library-0", 0),
    ("owner.0/arena", 0),
    ("library-0", PAGE),
    ("library-1", 0),
    ("owner.1/arena", 0),
];

/// What the crashing child writes at the start of page `page` of its file `name`.
fn stamp(name: &str, page: usize) -> Vec<u8> {
    format!("page {page} of {name}, written through a range the start let in\n").into_bytes()
}

/// A new file of `pages` pages under `name` in `directory`, mapped shared, with the stamp of each
/// page under the name `called` written through the mapping at the page's start.
fn stamped(directory: &HeldMemory, name: &str, called: &str, pages: usize) -> usize {
    let len = pages * PAGE;
    let mapped = directory.mapped(name, len as u64, |file| {
        let mapped = LinuxPlatform.map_held_hugepages(file, len, HugepageSize::TwoMiB);
        mapped.map_err(|code| code.0)
    });
    let base = mapped.expect("premise: the directory takes the file");
    // SAFETY: `base..base + len` is the mapping the call above made, whole, which nothing else reaches.
    let writable = unsafe { LinuxPlatform.protect_read_write(base, len) };
    writable.expect("premise: the mapping takes writes");
    for page in 0..pages {
        let stamp = stamp(called, page);
        // SAFETY: a stamp is shorter than a page, so its bytes lie in that writable mapping, which the
        // stamp's own buffer does not overlap.
        unsafe {
            let at = base.as_ptr().add(page * PAGE);
            std::ptr::copy_nonoverlapping(stamp.as_ptr(), at, stamp.len());
        }
    }
    base.as_ptr().addr()
}

/// The child's side of the crash: under the lock of the state directory it is handed, it lays the
/// boot mark, takes a held start of two ranges in the pool it is handed, installs the hold with the
/// start's check, and passes five ranges of the start's files, each with its pages stamped, and one
/// range of a file beside the directory through it. It reports each answer of the hold and then
/// crashes by its own `abort`, with its core size at 0: `SIGABRT` ends it with no return, no drop
/// and no exit handler, and no other process sends it a signal. Outside a child it does nothing.
#[test]
fn a_child_lets_ranges_in_from_the_files_of_its_held_start_and_crashes() {
    if !exact_child::is_child(CRASHING) {
        return;
    }
    exact_child::report(&exact_child::entered(CRASHING));
    let handed = |name: &str| PathBuf::from(std::env::var_os(name).expect("premise: a directory"));
    let lock =
        OwnerLock::acquire(&handed(CRASHED_STATE)).expect("premise: the child takes the lock");
    let _mark = lock
        .lay_boot_mark(BOOT)
        .expect("premise: the child lays the mark");
    PAGED_RANGES.set(Some(PAGE as u64));
    let two = std::num::NonZeroU32::new(2).unwrap();
    let ranges = lock.held_ranges(&handed(CRASHED_POOL), two).unwrap();
    let library = ranges.start().directory().unwrap();
    let made = Made::new();
    assert_eq!(made.hold_in(library), Ok(true));
    let answered = |let_in: bool, va: usize, len: usize| {
        let word = if let_in { "let in" } else { "refused" };
        exact_child::report(&format!("{word} {va:x} {len:x}"));
    };
    let pages = stamped(library, "library-0", "library-0", 2);
    let more = stamped(library, "library-1", "library-1", 1);
    let arenas = [0, 1].map(|k| {
        let range = ranges.range(k).unwrap().directory().unwrap();
        stamped(range, "arena", &format!("owner.{k}/arena"), 2)
    });
    let beside = file_at(&handed(CRASHED_POOL).join("beside"), 1);
    answered(made.library.take(pages, PAGE), pages, PAGE);
    answered(
        pin::arena(arenas[0], 2 * PAGE) == Ok(true),
        arenas[0],
        2 * PAGE,
    );
    answered(made.library.take(pages + PAGE, PAGE), pages + PAGE, PAGE);
    answered(made.library.take(beside, PAGE), beside, PAGE);
    answered(made.library.take(more, PAGE), more, PAGE);
    answered(
        pin::arena(arenas[1], 2 * PAGE) == Ok(true),
        arenas[1],
        2 * PAGE,
    );
    let no_core = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `no_core` is an initialized limit that lives for the call.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_CORE, &no_core) }, 0);
    std::process::abort();
}

/// The entries of the directory `dir`, each by its name with its status, read through no link, in the
/// order of the names: the plain listing that the cases of a start's directory share. A caller gives its
/// own answer for a directory that does not list.
pub(super) fn listing(dir: &Path) -> std::io::Result<Vec<(String, fs::Metadata)>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        names.push(entry?.file_name().into_string().unwrap());
    }
    names.sort();
    let status = |name: String| {
        let status = fs::symlink_metadata(dir.join(&name))?;
        Ok((name, status))
    };
    names.into_iter().map(status).collect()
}

/// The files under `start` with their lengths: each name below it, a range's files under the range's
/// name, in the order of the names.
fn standing(start: &Path) -> Vec<(String, u64)> {
    let entries = |dir: &Path| listing(dir).expect("the directory lists");
    let mut found = Vec::new();
    for (name, status) in entries(start) {
        let at = start.join(&name);
        if !at.is_dir() {
            found.push((name, status.len()));
            continue;
        }
        for (file, status) in entries(&at) {
            found.push((format!("{name}/{file}"), status.len()));
        }
    }
    found
}

/// The list of the start whose directory stands at `start`, as text.
fn list_at(start: &Path) -> String {
    let bytes = fs::read(start.join(LIST)).expect("the list reads");
    let text = bytes.split(|byte| *byte == 0).next().unwrap_or_default();
    String::from_utf8(text.to_vec()).expect("the list is text")
}

/// BEHIND A FIRST CHILD'S CRASH EACH RANGE IT LET IN STANDS ON ITS LIST AND IN A NAMED FILE. A first
/// child holds a start of two ranges with the check installed, passes five ranges of its files and
/// one of a file beside its directory through the hold, and crashes: its own `abort` ends it by
/// `SIGABRT` in the middle of its body. Behind that end the child's lock is free and its mark
/// stands. Its directory holds its list, the library's two files and each range's arena at their
/// lengths. The list names the child's process and directory in its first line and holds one line
/// for each range the child was answered for as let in, by the addresses the child reported, with
/// the range's offset and its file's name, and no line for the range it was refused. Each line's
/// file is a regular file of the directory, and it holds at the line's offset, page by page, the
/// bytes the child wrote through that range. A next start that has no proof of a quiet controller
/// is refused by the mark, in a line that counts the five files, and the refusal keeps the mark. A
/// next start's directory and list, which the case lays itself under the same mark and not through
/// the owner's gate, stand beside them. Behind the refused start and behind that one, the crashed
/// start's directory reads as it did: the same names, the same lengths, the same text of the list
/// and the same bytes at each line's offset as the case read ahead of them.
///
/// Each wait for the child has one bound, [`CRASH`], and a wait that runs out of it fails the case
/// by its name and the wait's.
///
/// The premise is a pool of ordinary files: the bytes read here are the file's own, as a frame of a
/// file of the hugepage pool is that file's page.
///
/// The case rejects a hold that lets a range in with no line of it in the start's file, a list that
/// is kept in the process alone and ends with it, and a hold with no check, under which the range of
/// the file beside the directory is answered as let in.
#[test]
fn behind_a_first_child_s_crash_each_range_it_let_in_stands_on_its_list_and_in_a_named_file_with_its_bytes()
 {
    exact_child::run(CRASHED, CHILD, || {
        let user = fs::metadata("/proc/self").unwrap().uid();
        let base = crate::bind::authority_tests::states(user);
        let state = crate::scratch::own_dir(&base, "named-crashed", 0o700);
        let pool = crate::scratch::own_dir(&base, "named-crashed-pool", 0o700);
        let env = [
            (CRASHED_STATE, state.as_os_str()),
            (CRASHED_POOL, pool.as_os_str()),
        ];
        let mut child = ExactChild::spawn(CRASHING, &env).expect("premise: the child starts");
        let pid = child.id();
        let until = Instant::now() + CRASH;
        let mut reports = Vec::new();
        while let Some(report) = child.next_report(until) {
            reports.push(report);
        }
        let inside = Instant::now() < until;
        assert!(
            inside,
            "{CRASHED}: the wait for the child's reports ran out of {CRASH:?}: {reports:?}"
        );
        let outcome = child.finish(until);
        let crashed = matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGABRT,
                ..
            }
        );
        assert!(
            crashed,
            "{CRASHED}: the wait for the child's end by SIGABRT, inside {CRASH:?}: {outcome:?}"
        );

        let answers: Vec<(bool, usize, usize)> = reports[1..]
            .iter()
            .map(|report| {
                let (range, let_in) = match report.strip_prefix("let in ") {
                    Some(range) => (range, true),
                    None => (report.strip_prefix("refused ").expect("an answer"), false),
                };
                let (va, len) = range.split_once(' ').expect("a range");
                let hex = |text| usize::from_str_radix(text, 16).expect("a number");
                (let_in, hex(va), hex(len))
            })
            .collect();
        let let_in: Vec<bool> = answers.iter().map(|answer| answer.0).collect();
        assert_eq!(reports[0], exact_child::entered(CRASHING));
        assert_eq!(let_in, [true, true, true, false, true, true]);

        let lock = OwnerLock::acquire(&state).expect("the crash ended the child's owner lock");
        let marked = || lock.current_boot_mark(BOOT).is_some();
        assert!(marked(), "the child's mark stands");
        let of_state = fs::metadata(&state).unwrap();
        let (device, inode) = (of_state.dev(), of_state.ino());
        let owner = pool.join(format!("kestrike-held-{device:x}-{inode:x}"));
        let start = owner.join("0");
        let ranges: Vec<(usize, usize, &str, usize)> = answers
            .iter()
            .filter(|answer| answer.0)
            .zip(LET_IN)
            .map(|((_, va, len), (name, offset))| (*va, *len, name, offset))
            .collect();
        for (_, _, name, _) in &ranges {
            let found = fs::symlink_metadata(start.join(name)).expect("a line's file stands");
            assert!(found.is_file(), "{name} is a regular file");
        }

        // What the crashed start's directory reads: its files with their lengths, the text of its
        // list, and the bytes at the start of each page of each range the list names.
        let read = || {
            let mut bytes = Vec::new();
            for (_, len, name, offset) in &ranges {
                let file = fs::File::open(start.join(name)).expect("a line's file opens");
                for page in 0..len / PAGE {
                    let mut at_page = vec![0; stamp(name, 0).len()];
                    let place = (offset + page * PAGE) as u64;
                    file.read_exact_at(&mut at_page, place).unwrap();
                    bytes.push((*name, place, at_page));
                }
            }
            (standing(&start), list_at(&start), bytes)
        };
        let files = [
            (LIST, PAGE),
            ("library-0", 2 * PAGE),
            ("library-1", PAGE),
            ("owner.0/arena", 2 * PAGE),
            ("owner.1/arena", 2 * PAGE),
        ]
        .map(|(name, len)| (name.to_owned(), len as u64));
        let mut lines = format!("held start {pid} {}\n", start.display());
        let mut written = Vec::new();
        for (va, len, name, offset) in &ranges {
            lines.push_str(&listed(*va, *len, *offset, name));
            for page in 0..len / PAGE {
                let place = (offset + page * PAGE) as u64;
                written.push((*name, place, stamp(name, offset / PAGE + page)));
            }
        }
        let left = read();
        assert_eq!(
            left,
            (files.to_vec(), lines, written),
            "what the crash left"
        );

        let stand = format!(
            "5 files of {} bytes in length stand in {}",
            8 * PAGE,
            owner.display()
        );
        let shown = Some(("i-0123456789abcdef0", BOOT));
        let ahead = marked_ahead(&state, shown);
        let refused = quiet_boot(&Host::system(), &lock, shown, &ahead, &pool).unwrap_err();
        let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
        let said = format!(
            "cell-unstopped holds this boot's id: a process may have taken this state directory's device in \
             this boot, and no proof of a quiet controller lifts the mark: the mappings: Io({absent:?}); \
             {stand} and stay while the pool stays mounted and the files are left; reboot the host before \
             the next start"
        );
        assert_eq!(refused, said, "a next start with no proof");
        assert!(marked(), "the refusal keeps the mark");
        assert_eq!(
            read(),
            left,
            "the refused start leaves each name, length and byte"
        );

        let note = lock.held_note(&pool);
        let told = format!(
            "{stand} from an earlier start, and stay while the pool stays mounted and the files are left"
        );
        assert_eq!(note, Some(told), "the note of what stands counts the files");
        PAGED_RANGES.set(Some(PAGE as u64));
        let next = lock.held_start(&pool).unwrap();
        let beside = next.directory().unwrap();
        assert_eq!(beside.path(), owner.join("1"));
        let made = Made::new();
        assert_eq!(made.hold_in(beside), Ok(true));
        assert_eq!(list(beside), head(beside), "the next start's own list");
        assert_eq!(
            read(),
            left,
            "a next start's files and list leave each name, length and byte"
        );
        pin::end();
        drop((next, lock));
        for made in [&state, &pool] {
            fs::remove_dir_all(made).unwrap();
        }
    });
}
