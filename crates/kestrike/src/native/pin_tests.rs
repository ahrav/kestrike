//! The pin's table over a made ring, the kernel's ring on ordinary pages, and
//! the made kernel and library that the bring-up's cases of the pin run over.

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::dma::{DmaPort, IovaMode, NativeDma, PosturePort};
use super::env::{EnvConfig, Environment};
use super::pin::{self, Hold, KernelRing, PIECE, PinError, PinStep, Pins, Release, Ring, SLOTS};
use crate::bind::HeldMemory;
use crate::exact_child;
use crate::soak::core_below;
use crate::storage::{HugepageSize, LinuxPlatform, Platform};

const PAGE: usize = 2 << 20;

/// What a made kernel and a made library record, in the order it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// The ring pinned the range.
    Pin(usize, usize),
    /// The ring emptied the slot that held the range.
    Unpin(usize, usize),
    /// A frame of the range was read.
    Frame(usize, usize),
    /// The ring ended, and every range left its table.
    End,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Journal(Arc<Mutex<Vec<Event>>>);

impl Journal {
    fn push(&self, event: Event) {
        let mut events = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        events.push(event);
    }

    /// Takes room for `events` further events, for a case whose host then gives no memory.
    #[cfg(debug_assertions)]
    pub(crate) fn reserve(&self, events: usize) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.reserve(events);
    }

    pub(crate) fn frame(&self, va: usize, len: usize) {
        self.push(Event::Frame(va, len));
    }

    pub(crate) fn events(&self) -> Vec<Event> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The frame reads whose range held a byte outside every range pinned at that moment.
    pub(crate) fn unpinned_reads(&self) -> Vec<Event> {
        let mut pinned: Vec<(usize, usize)> = Vec::new();
        let mut unpinned = Vec::new();
        for event in self.events() {
            match event {
                Event::Pin(va, len) => pinned.push((va, len)),
                Event::Unpin(va, len) => pinned.retain(|range| *range != (va, len)),
                Event::End => pinned.clear(),
                Event::Frame(va, len) => {
                    let held = |at: usize| {
                        let holds = |&&(base, len): &&(usize, usize)| base <= at && at - base < len;
                        pinned.iter().find(holds).map(|(base, len)| base + len)
                    };
                    let mut at = va;
                    while at < va + len {
                        match held(at) {
                            Some(end) => at = end,
                            None => break,
                        }
                    }
                    if at < va + len {
                        unpinned.push(event);
                    }
                }
            }
        }
        unpinned
    }
}

/// A ring that records each call and keeps no page: the `refuse`d pin, counted from 1, fails with its code, and so does each unpin of `stuck`.
pub(crate) struct MadeRing {
    journal: Journal,
    slots: BTreeMap<u32, (usize, usize)>,
    pins: usize,
    pub(crate) refuse: Option<(usize, i32)>,
    pub(crate) stuck: bool,
}

impl MadeRing {
    pub(crate) fn new(journal: &Journal) -> Self {
        Self {
            journal: journal.clone(),
            slots: BTreeMap::new(),
            pins: 0,
            refuse: None,
            stuck: false,
        }
    }
}

impl Ring for MadeRing {
    fn pin(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32> {
        assert!(slot < SLOTS, "slot {slot} lies outside the table");
        assert!(
            len <= PIECE,
            "a piece of {len} bytes is above the kernel's bound"
        );
        self.pins += 1;
        if let Some((_, code)) = self.refuse.filter(|(nth, _)| *nth == self.pins) {
            return Err(code);
        }
        let filled = self.slots.insert(slot, (va, len));
        assert_eq!(filled, None, "slot {slot} is pinned over a range it holds");
        self.journal.push(Event::Pin(va, len));
        Ok(())
    }

    fn unpin(&mut self, slot: u32) -> Result<(), i32> {
        if self.stuck {
            return Err(libc::ENOMEM);
        }
        let (va, len) = self
            .slots
            .remove(&slot)
            .expect("an unpin names a filled slot");
        self.journal.push(Event::Unpin(va, len));
        Ok(())
    }
}

impl Drop for MadeRing {
    fn drop(&mut self) {
        self.journal.push(Event::End);
    }
}

/// The EAL as its page hold changes it. It takes a page by calling the hold it was given and reading the page's frame behind a hold that passed, and frees one by calling the release. With no hold given it reads the frame of each page it takes, as an EAL with none set does.
#[derive(Debug, Clone, Default)]
pub(crate) struct MadeLibrary {
    journal: Journal,
    hooks: Arc<Mutex<Option<(Hold, Release)>>>,
}

impl MadeLibrary {
    pub(crate) fn hooks(&self) -> Option<(Hold, Release)> {
        *self.hooks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the page's frame was read: `false` where the hold refused the page.
    pub(crate) fn take(&self, va: usize, len: usize) -> bool {
        if let Some((hold, _)) = self.hooks() {
            // SAFETY: the hold is the pin module's, which reads no byte of the range it is given.
            if unsafe { hold(va as *mut c_void, len) } != 0 {
                return false;
            }
        }
        self.journal.frame(va, len);
        true
    }

    pub(crate) fn free(&self, va: usize, len: usize) {
        if let Some((_, release)) = self.hooks() {
            // SAFETY: as for the hold.
            unsafe { release(va as *mut c_void, len) };
        }
    }
}

/// How a made library answers the setter of its page hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Setter {
    /// It keeps the two functions.
    #[default]
    Keeps,
    /// It has no page hold, as an install built without the patch.
    Lacks,
    /// It answers 0 and keeps nothing: what a start that pins the arena alone leaves the library with.
    Drops,
}

/// The made kernel and library of one case.
#[derive(Debug, Clone, Default)]
pub(crate) struct Made {
    pub(crate) journal: Journal,
    pub(crate) library: MadeLibrary,
    /// The step at which the kernel makes no ring, with its error number.
    pub(crate) ringless: Option<PinError>,
    /// The ring's pin that fails, counted from 1, with its error number.
    pub(crate) refuse: Option<(usize, i32)>,
    /// Whether the kernel refuses each unpin of the ring.
    pub(crate) stuck: bool,
    pub(crate) setter: Setter,
    /// Holds the pin back until [`started`](Self::started): the order of a start that pins behind its environment's initialization.
    pub(crate) late: bool,
    deferred: Arc<Mutex<Option<(usize, usize)>>>,
}

impl Made {
    pub(crate) fn new() -> Self {
        let journal = Journal::default();
        Self {
            library: MadeLibrary {
                journal: journal.clone(),
                hooks: Arc::default(),
            },
            journal,
            ..Self::default()
        }
    }

    /// Begins the process's pin over this kernel and library, as [`pin::begin`] does over the host's.
    pub(crate) fn begin(&self, base: usize, extent: usize) -> Result<bool, PinError> {
        if self.late
            && self
                .deferred
                .lock()
                .unwrap()
                .replace((base, extent))
                .is_none()
        {
            return Ok(true);
        }
        pin::begin_with(|| self.ring(), self.setter(), base, extent)
    }

    /// Makes the process's ring over this kernel and library, as [`pin::install`] does over the host's.
    pub(crate) fn install(&self) -> Result<bool, PinError> {
        pin::install_with(|| self.ring(), self.setter(), None)
    }

    /// Makes the process's ring over this kernel and library and installs the check of a held start over `directory`, as [`pin::install`] does for the environment of such a start.
    pub(crate) fn hold_in(&self, directory: &HeldMemory) -> Result<bool, PinError> {
        pin::install_with(|| self.ring(), self.setter(), Some(directory))
    }

    fn ring(&self) -> Result<Box<dyn Ring + Send>, PinError> {
        match self.ringless {
            Some(refused) => Err(refused),
            None => {
                let mut ring = MadeRing::new(&self.journal);
                ring.refuse = self.refuse;
                ring.stuck = self.stuck;
                Ok(Box::new(ring) as Box<dyn Ring + Send>)
            }
        }
    }

    fn setter(&self) -> impl Fn(Option<Hold>, Option<Release>) -> c_int + Send + 'static {
        let (setter, hooks) = (self.setter, Arc::clone(&self.library.hooks));
        move |hold: Option<Hold>, release: Option<Release>| -> c_int {
            match setter {
                Setter::Keeps => {
                    *hooks.lock().unwrap() = hold.zip(release);
                    0
                }
                Setter::Lacks => -libc::ENOSYS,
                Setter::Drops => 0,
            }
        }
    }
}

impl Made {
    /// The environment's initialization returned: a late pin begins here.
    pub(crate) fn started(&self) {
        let deferred = *self.deferred.lock().unwrap();
        if let Some((base, extent)) = deferred {
            self.begin(base, extent).expect("the late pin begins");
        }
    }
}

fn table() -> (Pins<MadeRing>, Journal) {
    let journal = Journal::default();
    (Pins::new(MadeRing::new(&journal)), journal)
}

/// A range is pinned in pieces of at most 1 GiB, the kernel's bound for one
/// fixed buffer, worked by hand for 2 GiB and 2 MiB from an address 2 MiB
/// under a 1 GiB boundary: three pieces of 1 GiB, 1 GiB and 2 MiB. The table
/// then holds every byte of the range and none beside it.
#[test]
fn a_range_is_pinned_in_pieces_of_at_most_one_gibibyte_and_covered_whole() {
    let (mut pins, journal) = table();
    let (base, len) = ((7 << 30) - PAGE, (2 << 30) + PAGE);
    assert_eq!(pins.pin(base, len), Ok(()));
    let pieces = [
        Event::Pin(base, 1 << 30),
        Event::Pin(base + (1 << 30), 1 << 30),
        Event::Pin(base + (2 << 30), PAGE),
    ];
    assert_eq!(journal.events(), pieces);
    assert!(pins.covers(base, len));
    assert!(pins.covers(base + (1 << 30) - PAGE, 2 * PAGE));
    assert!(!pins.covers(base - 1, 2));
    assert!(!pins.covers(base + len - 1, 2));
    assert!(!pins.covers(usize::MAX, 2));
}

/// A piece the ring refuses unpins the pieces its call pinned and gives the
/// ring's error number, and the range is then out of the table.
#[test]
fn a_refused_piece_unpins_the_pieces_of_its_call() {
    let (base, len) = (5 << 30, 3 << 30);
    let journal = Journal::default();
    let mut ring = MadeRing::new(&journal);
    ring.refuse = Some((3, libc::ENOMEM));
    let mut pins = Pins::new(ring);
    assert_eq!(pins.pin(base, len), Err(libc::ENOMEM));
    assert!(!pins.covers(base, PAGE));
    let first = (base, 1 << 30);
    let second = (base + (1 << 30), 1 << 30);
    let events = [
        Event::Pin(first.0, first.1),
        Event::Pin(second.0, second.1),
        Event::Unpin(first.0, first.1),
        Event::Unpin(second.0, second.1),
    ];
    assert_eq!(journal.events(), events);
    assert_eq!(pins.pin(base, len), Ok(()), "the slots are free again");
}

/// The table refuses an empty range, one that passes the end of the address
/// space, and one that meets a pinned piece at its head, at its tail or
/// around it, and pins nothing for any of them.
#[test]
fn the_table_refuses_an_empty_a_wrapping_and_an_overlapping_range() {
    let (mut pins, journal) = table();
    let base = 64 * PAGE;
    assert_eq!(pins.pin(base, 2 * PAGE), Ok(()));
    let pinned = journal.events();
    assert_eq!(pins.pin(base, 0), Err(libc::EINVAL));
    assert_eq!(pins.pin(usize::MAX - PAGE, 2 * PAGE), Err(libc::EINVAL));
    for (va, len) in [
        (base, 2 * PAGE),
        (base - PAGE, 2 * PAGE),
        (base + PAGE, 2 * PAGE),
        (base - PAGE, 4 * PAGE),
    ] {
        assert_eq!(pins.pin(va, len), Err(libc::EEXIST), "{va:#x} {len:#x}");
    }
    assert_eq!(journal.events(), pinned);
}

/// The table holds 16,384 ranges, the kernel's bound for one ring, and
/// refuses the next with `ENOSPC`; a range that leaves the table frees its
/// slot for the next.
#[test]
fn the_table_holds_its_slots_and_no_more_and_reuses_a_freed_one() {
    let (mut pins, _) = table();
    let page = |index: usize| (1 << 40) + index * PAGE;
    for index in 0..SLOTS as usize {
        assert_eq!(pins.pin(page(index), PAGE), Ok(()), "page {index}");
    }
    assert_eq!(pins.pin(page(SLOTS as usize), PAGE), Err(libc::ENOSPC));
    pins.unpin(page(7), PAGE);
    assert!(!pins.covers(page(7), PAGE));
    assert_eq!(pins.pin(page(SLOTS as usize), PAGE), Ok(()));
    assert_eq!(pins.pin(page(7), PAGE), Err(libc::ENOSPC));
    let full = PinError {
        step: PinStep::Page,
        code: libc::ENOSPC,
    };
    let text = full.to_string();
    assert!(text.contains("table of 16,384 ranges is full"), "{text}");
}

/// An unpin takes out the pieces that lie whole in its range and leaves a
/// piece that reaches past it. A slot the ring fails to empty is used no
/// more, and its range is out of the table, since the addresses can be
/// another mapping's by then.
#[test]
fn an_unpin_takes_whole_pieces_and_a_stuck_slot_is_used_no_more() {
    let (mut pins, journal) = table();
    let base = 64 * PAGE;
    assert_eq!(pins.pin(base, 2 * PAGE), Ok(()));
    assert_eq!(pins.pin(base + 2 * PAGE, PAGE), Ok(()));
    pins.unpin(base + 2 * PAGE, PAGE);
    pins.unpin(base, PAGE);
    assert!(
        pins.covers(base, 2 * PAGE),
        "a piece that reaches past stays"
    );
    assert_eq!(
        journal.events().last(),
        Some(&Event::Unpin(base + 2 * PAGE, PAGE))
    );
    let journal = Journal::default();
    let mut ring = MadeRing::new(&journal);
    ring.stuck = true;
    let mut pins = Pins::new(ring);
    assert_eq!(pins.pin(base, PAGE), Ok(()));
    pins.unpin(base, PAGE);
    assert!(!pins.covers(base, PAGE));
    assert_eq!(pins.pin(base, PAGE), Ok(()));
    let slots = [Event::Pin(base, PAGE), Event::Pin(base, PAGE)];
    assert_eq!(journal.events(), slots, "the second pin took another slot");
}

/// An unpin never grows the list of free slots, so it asks the host for no memory: a slot goes back for a later pin only into room that was taken where the slot was first given out. The first pin of a table meets one refused allocation, which is that room; its range is pinned all the same and leaves the table at its unpin, and its slot is then used no more, so the table holds one range fewer than its 16,384 slots.
///
/// The case rejects an unpin that grows the list, which gives the slot out again: the table then takes a range for each of its slots.
#[cfg(debug_assertions)]
#[test]
fn a_slot_whose_room_the_host_refused_is_left_unused_at_its_unpin() {
    let (mut pins, _) = table();
    let page = |index: usize| (1 << 40) + index * PAGE;
    let before = crate::instrument::refusals();
    crate::instrument::refuse_next();
    assert_eq!(pins.pin(page(0), PAGE), Ok(()));
    let refused = crate::instrument::refusals() - before;
    assert_eq!(refused, 1, "premise: the room for the slot was refused");
    pins.unpin(page(0), PAGE);
    assert!(!pins.covers(page(0), PAGE));
    for index in 1..SLOTS as usize {
        assert_eq!(pins.pin(page(index), PAGE), Ok(()), "page {index}");
    }
    assert_eq!(pins.pin(page(0), PAGE), Err(libc::ENOSPC));
}

/// In no-IOMMU mode the registration pins the arena's range ahead of its
/// read of the arena's frames, and its undo, which stands behind every
/// leased device's stop proof, ends that pin. A pin that fails ends the
/// registration at its `Pin` step with the pin's error number, with no
/// frame read and the arena releasable. A refusal behind the pin, here a
/// page with no frame, gives the range back.
///
/// The case rejects a registration that reads the frames first: its record
/// then opens with the read.
#[test]
fn the_registration_pins_the_arena_ahead_of_its_frame_read_and_its_undo_unpins_it() {
    use super::dma::DmaPolicy;
    use super::env::Environment;
    use super::registration::{RegistrationError, RegistrationStep};
    use super::registration_tests::{Fake, PinScript, new_arena, register, watchdog};
    use crate::storage::Released;

    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let port = |refused: Option<i32>, frames: bool| {
        let (fake, journal) = (Fake::iommu(), Journal::default());
        fake.physical();
        if !frames {
            fake.frameless();
        }
        let (pin, unpin, read) = (journal.clone(), journal.clone(), journal.clone());
        fake.pins(PinScript {
            pin: Box::new(move |va, len| match refused {
                Some(code) => Err(PinError {
                    step: PinStep::Arena,
                    code,
                }),
                None => {
                    pin.push(Event::Pin(va, len));
                    Ok(true)
                }
            }),
            unpin: Box::new(move |va, len| unpin.push(Event::Unpin(va, len))),
            read: Box::new(move |va, len| read.frame(va, len)),
        });
        (fake, journal)
    };
    let refusal = |step, code| RegistrationError {
        step,
        code,
        page: None,
        retained: false,
    };
    let env = Environment::detached();
    let arena = new_arena();
    let backing = arena.backing();
    let (base, extent) = (backing.base().as_ptr().addr(), backing.extent());
    let (pin, frame) = (Event::Pin(base, extent), Event::Frame(base, extent));
    let unpin = Event::Unpin(base, extent);

    let (fake, journal) = port(Some(libc::ENOMEM), true);
    let refused = refusal(RegistrationStep::Pin, Some(libc::ENOMEM));
    assert_eq!(register(&env, &arena, &fake, policy).err(), Some(refused));
    assert_eq!(journal.events(), []);

    let (fake, journal) = port(None, false);
    let refused = RegistrationError {
        page: Some(0),
        ..refusal(RegistrationStep::Address, None)
    };
    assert_eq!(register(&env, &arena, &fake, policy).err(), Some(refused));
    assert_eq!(journal.events(), [pin, frame, unpin]);

    let (fake, journal) = port(None, true);
    let registration = register(&env, &arena, &fake, policy).expect("a pinned arena registers");
    assert_eq!(journal.events(), [pin, frame]);
    assert!(registration.unregister(&watchdog()).is_ok());
    assert_eq!(journal.events(), [pin, frame, unpin]);
    assert!(matches!(arena.release(), Ok(Released::Complete)));
}

const CHILD: Duration = Duration::from_secs(120);

/// The lines of this process's one ring that list its fixed buffers, as the kernel prints them under `fdinfo`.
fn fixed_buffers() -> Vec<String> {
    let rings: Vec<_> = std::fs::read_dir("/proc/self/fd")
        .expect("this process's descriptors list")
        .filter_map(Result::ok)
        .filter(|entry| {
            let link = std::fs::read_link(entry.path());
            link.is_ok_and(|link| link.as_os_str() == "anon_inode:[io_uring]")
        })
        .collect();
    let [ring] = &rings[..] else {
        panic!("this process holds one ring: {rings:?}");
    };
    let info = Path::new("/proc/self/fdinfo").join(ring.file_name());
    let info = std::fs::read_to_string(info).expect("the ring's fdinfo reads");
    let buffers = info
        .lines()
        .skip_while(|line| !line.starts_with("UserBufs:"));
    buffers.skip(1).map(|line| line.trim().to_owned()).collect()
}

const KERNEL: &str = concat!(
    "native::pin_tests::",
    "the_kernel_s_ring_registers_a_pinned_range_and_carries_the_error_of_an_unmapped_one",
);

/// Over this host's kernel, a pinned range of ordinary pages stands in the
/// ring's table as the kernel lists it, at its slot with its address and
/// its length, and leaves that listing when it is unpinned. A range that is
/// not mapped is refused with the kernel's own error number, `EFAULT`, and a
/// ring that ends leaves the process with no ring. The premise is a kernel
/// that gives this process a ring.
#[test]
fn the_kernel_s_ring_registers_a_pinned_range_and_carries_the_error_of_an_unmapped_one() {
    exact_child::run(KERNEL, CHILD, || {
        let ring = KernelRing::open();
        let ring = ring.unwrap_or_else(|refused| panic!("premise: {refused}"));
        let mut pins = Pins::new(ring);
        let base_page = LinuxPlatform.page_size().expect("the base page size");
        let pages = vec![1u8; 4 * base_page];
        let base = pages.as_ptr().addr().next_multiple_of(base_page);
        let len = 2 * base_page;
        let listed = format!("0: {base:#x}/{len}");
        assert!(!fixed_buffers().contains(&listed));
        assert_eq!(pins.pin(base, len), Ok(()));
        assert!(pins.covers(base, len));
        assert!(fixed_buffers().contains(&listed), "{:?}", fixed_buffers());
        // The lowest page of the address space is mapped in no process.
        assert_eq!(pins.pin(base_page, base_page), Err(libc::EFAULT));
        pins.unpin(base, len);
        assert!(!pins.covers(base, len));
        assert!(!fixed_buffers().contains(&listed), "{:?}", fixed_buffers());
        drop(pins);
        let rings = std::fs::read_dir("/proc/self/fd").expect("the descriptors list");
        let rings = rings.filter_map(Result::ok).filter(|entry| {
            let link = std::fs::read_link(entry.path());
            link.is_ok_and(|link| link.as_os_str() == "anon_inode:[io_uring]")
        });
        assert_eq!(rings.count(), 0, "the ring closed");
    });
}

/// The frame ranges of the host's contiguous memory areas, as bytes, from the
/// boot's own lines: `cma: Reserved 64 MiB at 0x000000007c000000 on node -1`.
/// The cells' kernel has neither `CONFIG_CMA_DEBUGFS` nor `CONFIG_CMA_SYSFS`,
/// so those lines are the one reading of the areas.
fn areas() -> Vec<(u64, u64)> {
    let log = Command::new("dmesg").output().expect("dmesg starts");
    assert!(
        log.status.success(),
        "premise: dmesg reads the boot's lines"
    );
    let log = String::from_utf8_lossy(&log.stdout);
    let area = |line: &str| {
        let (_, reserved) = line.split_once("cma: Reserved ")?;
        let (size, at) = reserved.split_once(" MiB at 0x")?;
        let at = at.split(' ').next()?;
        let start = u64::from_str_radix(at, 16).ok()?;
        let size = size.parse::<u64>().ok()?.checked_mul(1 << 20)?;
        Some((start, start.checked_add(size)?))
    };
    log.lines().filter_map(area).collect()
}

/// The frame address of each 2 MiB page of `base..base + pages * PAGE` now, as the page map gives it.
fn frames(base: usize, pages: usize) -> Vec<u64> {
    let read = NativeDma.physical_addresses(base, PAGE, pages);
    read.unwrap_or_else(|page| panic!("premise: page {page} has a frame this process may read"))
}

fn inside(areas: &[(u64, u64)], frames: &[u64]) -> usize {
    let lies = |frame: &&u64| {
        areas
            .iter()
            .any(|(start, end)| (*start..*end).contains(*frame))
    };
    frames.iter().filter(lies).count()
}

/// Maps and writes `pages` pages of the host's pool of 2 MiB pages, which stay mapped for the life of the process.
fn pool_pages(pages: usize) -> usize {
    let mapped = LinuxPlatform.map_hugepages(pages * PAGE, HugepageSize::TwoMiB);
    let base =
        mapped.unwrap_or_else(|code| panic!("premise: the pool gives {pages} pages: {code:?}"));
    // SAFETY: the range is the mapping this call made, whole, and this function's alone.
    let writable = unsafe { LinuxPlatform.protect_read_write(base, pages * PAGE) };
    writable.unwrap_or_else(|code| panic!("premise: the mapping takes writes: {code:?}"));
    for page in 0..pages {
        // SAFETY: the page lies in the mapping this call made, which is writable and this function's alone.
        unsafe { base.as_ptr().add(page * PAGE).write_volatile(1) };
    }
    base.as_ptr().addr()
}

/// What the case asks of the kernel between its two readings: the ring change of the card `KESTRIKE_PIN_CARD` names, where it names one, and a soft offline of the page at `page`. The value is the soft offline's error number, 0 where the kernel took the page offline.
fn disturbed(page: usize) -> i32 {
    if let Ok(card) = std::env::var("KESTRIKE_PIN_CARD") {
        let rings = ["-G", card.as_str(), "rx", "8192", "tx", "1024"];
        let changed = Command::new("ethtool").args(rings).status();
        let changed = changed.expect("ethtool starts");
        assert!(changed.success(), "premise: {card} takes its largest rings");
    }
    // SAFETY: the advice names one mapped page of this process and moves or keeps its frame; the page's bytes stay.
    let offline = unsafe { libc::madvise(page as *mut c_void, PAGE, libc::MADV_SOFT_OFFLINE) };
    if offline == 0 {
        0
    } else {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }
}

/// Each page the EAL holds mapped: its address, and the device address the EAL's segment table holds for it.
fn segments() -> Vec<(usize, u64)> {
    unsafe extern "C" fn listed(list: *const sys::rte_memseg_list, held: *mut c_void) -> c_int {
        // SAFETY: the walk hands each list of the EAL's table, and `held` is the vector below, live for the walk. A segment the list holds for an address is read unaligned; one with no page reads a null address.
        unsafe {
            let held = &mut *held.cast::<Vec<(usize, u64)>>();
            let list = &*list;
            if list.external != 0 {
                return 0;
            }
            let base = list.__bindgen_anon_1.addr_64 as usize;
            for at in (base..base + list.len).step_by(list.page_sz as usize) {
                let segment = sys::rte_mem_virt2memseg(at as *const c_void, list);
                let Some(segment) = segment.as_ref() else {
                    continue;
                };
                let address = std::ptr::addr_of!(segment.__bindgen_anon_1.addr_64).read_unaligned();
                if address != 0 {
                    let iova = std::ptr::addr_of!(segment.iova).read_unaligned();
                    held.push((address as usize, iova));
                }
            }
        }
        0
    }
    let mut held: Vec<(usize, u64)> = Vec::new();
    // SAFETY: the callback reads the EAL's table and writes the vector it is given.
    unsafe { sys::rte_memseg_list_walk(Some(listed), (&raw mut held).cast()) };
    held
}

unsafe extern "C" {
    fn rte_malloc(
        kind: *const std::ffi::c_char,
        size: usize,
        align: std::ffi::c_uint,
    ) -> *mut c_void;
}

/// The pages of the case's arena: `KESTRIKE_PIN_PAGES`, or the 16,384 of the trial that found pages inside an area.
fn arena_pages() -> usize {
    let pages = std::env::var("KESTRIKE_PIN_PAGES").ok();
    pages.map_or(16_384, |pages| pages.parse().expect("a count of pages"))
}

/// On a host with no guest IOMMU and no device of ours, as root: the case
/// maps an arena from the pool, pins it as a start does, starts the
/// environment with no device allowed, and reads the device address of each
/// arena page (the page map behind the pin, as the registration reads it)
/// and of each page the EAL mapped (the EAL's segment table and SPDK's
/// translation). It then changes the rings of the card `KESTRIKE_PIN_CARD`
/// names, takes one arena page and one EAL page offline softly, and
/// allocates 64 MiB from the EAL's heap, which maps further pages. Behind
/// that, each device address equals the frame of its page as the page map
/// gives it now, for the arena, for the EAL's first pages and for the pages
/// of the growth.
///
/// The one who runs the case fills the host's memory with page cache ahead
/// of it (a read of a sparse file larger than the memory), since the pool's
/// pages land inside an area only then and only on a host with two memory
/// nodes, and names a card of the kernel's own driver; with no card named
/// the case makes the soft offline and the growth alone and says so. The
/// premise that at least one arena page lies inside an area ahead of the
/// pin is asserted: a host where none does shows nothing of a move at the
/// pin. The case prints the seconds the pin of the arena took.
///
/// With the pin taken out, the case below shows the soft offline alone
/// moving a page, which this case's last comparison refuses.
///
/// Run it alone, by its exact name with `--ignored --exact`: the pin's
/// table and the environment are the process's.
#[test]
#[ignore = "needs root, a pool of 2 MiB pages, a host with no guest IOMMU and an install built with the EAL's page hold"]
fn privileged_each_device_address_is_its_page_s_frame_behind_a_ring_change_a_soft_offline_and_a_growth()
 {
    {
        assert_eq!(
            NativeDma.guest_iommu(),
            Some(false),
            "premise: no guest IOMMU"
        );
        let areas = areas();
        assert!(!areas.is_empty(), "premise: the boot reserved an area");
        let pages = arena_pages();
        let base = pool_pages(pages);
        let ahead = inside(&areas, &frames(base, pages));
        assert!(
            ahead > 0,
            "premise: a page of the arena lies inside an area"
        );
        let begun = Instant::now();
        let pinned = pin::begin(base, pages * PAGE);
        pinned.unwrap_or_else(|refused| panic!("premise: {refused}"));
        let took = begun.elapsed();
        let arena = frames(base, pages);
        let behind = inside(&areas, &arena);
        // The environment takes a core below the native limit on a core's number: this thread's own where it is one, else the first that this thread is permitted.
        let core = core_below(sys::RTE_MAX_LCORE);
        let core = core.unwrap_or_else(|refused| panic!("premise: {refused}"));
        let config = EnvConfig {
            core,
            hugepage_dir: Path::new("/dev/hugepages"),
            allowed: &[],
        };
        let env = Environment::initialize(&config).expect("the environment starts");
        assert_eq!(
            NativeDma.iova_mode(),
            IovaMode::Pa,
            "premise: frames are device addresses"
        );
        let started = segments();
        assert!(!started.is_empty(), "premise: the EAL mapped a page");
        let offline = [disturbed(base), disturbed(started[0].0)];
        // SAFETY: the EAL is initialized; a null kind and no alignment are its defaults.
        let grown = unsafe { rte_malloc(std::ptr::null(), 64 << 20, 0) };
        assert!(!grown.is_null(), "premise: the EAL's heap grows by 64 MiB");
        let held = segments();
        assert!(
            held.len() > started.len(),
            "premise: the growth mapped pages"
        );
        assert_eq!(frames(base, pages), arena, "an arena page left its frame");
        for (address, iova) in &held {
            let now = frames(*address, 1)[0];
            assert_eq!(*iova, now, "the EAL's page at {address:#x} left its frame");
            assert_eq!(NativeDma.spdk_translate(*address, PAGE), Some((now, PAGE)));
        }
        eprintln!(
            "observe: pin-held {pages} arena pages and {} EAL pages, {} of them mapped by the growth, hold their frames; \
             {ahead} arena pages lay inside an area ahead of the pin and {behind} behind it; the pin took {took:?}; \
             the soft offlines answered {offline:?}; card {:?}",
            held.len(),
            held.len() - started.len(),
            std::env::var("KESTRIKE_PIN_CARD").ok(),
        );
        // The environment and its pages stay for the life of the process.
        std::mem::forget(env);
    }
}

/// The control of the case above with the pin taken out: an arena page that
/// nothing pins leaves its frame when it is taken offline softly, so the
/// device address read ahead of that is another page's frame behind it.
#[test]
#[ignore = "needs root and a pool of 2 MiB pages"]
fn privileged_with_no_pin_a_soft_offline_moves_a_page_off_the_frame_a_device_was_given() {
    {
        let pages = 16;
        let base = pool_pages(pages);
        let given = frames(base, pages);
        let offline = disturbed(base);
        let now = frames(base, pages);
        assert_eq!(
            offline, 0,
            "premise: the kernel takes an unpinned page offline"
        );
        assert_ne!(now[0], given[0], "the page stayed at its frame");
        eprintln!(
            "observe: pin-absent the page left frame {:#x} for {:#x}",
            given[0], now[0]
        );
    }
}

/// A registration ends only a pin its own call made. The first
/// registration of an arena pins the range. A second registration of the
/// same arena finds the range in the table, and when the library then
/// refuses it as a duplicate, its refusal leaves the pin: the first
/// registration's devices still hold frames of those pages. The first
/// registration's undo ends the pin.
///
/// The case rejects a registration that unpins whatever range it read: the
/// record then holds an unpin behind the second registration's refusal.
#[test]
fn a_refused_second_registration_leaves_the_pin_the_first_one_made() {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::dma::DmaPolicy;
    use super::env::Environment;
    use super::registration::RegistrationStep;
    use super::registration_tests::{Call, Fake, PinScript, new_arena, register, watchdog};
    use crate::storage::Released;

    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let (journal, standing) = (Journal::default(), Rc::new(Cell::new(false)));
    let port = || {
        let fake = Fake::iommu();
        fake.physical();
        let (pin, unpin, read) = (journal.clone(), journal.clone(), journal.clone());
        let (stands, gone) = (Rc::clone(&standing), Rc::clone(&standing));
        fake.pins(PinScript {
            pin: Box::new(move |va, len| {
                let own = !stands.replace(true);
                if own {
                    pin.push(Event::Pin(va, len));
                }
                Ok(own)
            }),
            unpin: Box::new(move |va, len| {
                gone.set(false);
                unpin.push(Event::Unpin(va, len));
            }),
            read: Box::new(move |va, len| read.frame(va, len)),
        });
        fake
    };
    let env = Environment::detached();
    let arena = new_arena();
    let backing = arena.backing();
    let (base, extent) = (backing.base().as_ptr().addr(), backing.extent());
    let (pin, frame) = (Event::Pin(base, extent), Event::Frame(base, extent));
    let first = register(&env, &arena, &port(), policy).expect("the first registers");
    let second = port();
    let duplicate = Call::ExtmemRegister {
        pages: extent / PAGE,
    };
    second.fail(duplicate, libc::EEXIST);
    let refused = register(&env, &arena, &second, policy).expect_err("a duplicate");
    assert_eq!(refused.step, RegistrationStep::ExtmemRegister);
    assert_eq!(refused.code, Some(libc::EEXIST));
    assert_eq!(journal.events(), [pin, frame, frame]);
    assert!(standing.get(), "the first registration's pin stands");
    assert!(first.unregister(&watchdog()).is_ok());
    let unpin = Event::Unpin(base, extent);
    assert_eq!(journal.events(), [pin, frame, frame, unpin]);
    assert!(matches!(arena.release(), Ok(Released::Complete)));
}

const MAKER: &str = concat!(
    "native::pin_tests::",
    "the_call_that_made_the_ring_is_told_so_and_a_call_that_met_one_is_told_it_made_none",
);

/// WHO LAID THE RING ENDS IT, at the pin's own calls. With no ring an arena
/// finds no table. The first install makes the ring, gives the library its
/// hold and answers that its call made it. A second install and a start's
/// begin meet that ring and answer that they made none, and the begin pins
/// its arena in it. An arena that stands is passed over whole, a range of
/// three pieces as a page: the second ask answers that it pinned nothing
/// and the ring pins no piece again. The end takes the hold away and
/// closes the ring.
///
/// The case rejects a call that answers for a ring it met: its caller would
/// then end a ring whose maker still holds devices on it. It rejects a reuse
/// that holds for a range of one piece alone.
#[test]
fn the_call_that_made_the_ring_is_told_so_and_a_call_that_met_one_is_told_it_made_none() {
    exact_child::run(MAKER, CHILD, || {
        let made = Made::new();
        let ringless = PinError {
            step: PinStep::Arena,
            code: libc::ENXIO,
        };
        assert_eq!(pin::arena(PAGE, PAGE), Err(ringless));
        assert_eq!(made.install(), Ok(true));
        assert!(made.library.hooks().is_some());
        assert_eq!(made.install(), Ok(false));
        assert_eq!(made.begin(PAGE, PAGE), Ok(false));
        assert_eq!(pin::arena(PAGE, PAGE), Ok(false));
        let (base, len) = ((7 << 30) - PAGE, (2 << 30) + PAGE);
        let pieces = [
            Event::Pin(PAGE, PAGE),
            Event::Pin(base, 1 << 30),
            Event::Pin(base + (1 << 30), 1 << 30),
            Event::Pin(base + (2 << 30), PAGE),
        ];
        assert_eq!(pin::arena(base, len), Ok(true));
        assert_eq!(made.journal.events(), pieces);
        assert_eq!(pin::arena(base, len), Ok(false), "the range stands");
        let again = made.journal.events();
        assert_eq!(again, pieces, "a covered range is pinned once");
        pin::end();
        assert!(
            made.library.hooks().is_none(),
            "the end takes the hold away"
        );
        let events = made.journal.events();
        let (pinned, ended) = events.split_at(pieces.len());
        assert_eq!((pinned, ended), (&pieces[..], &[Event::End][..]));
        assert_eq!(made.begin(PAGE, PAGE), Ok(true), "a ring behind the end");
        pin::end();
    });
}

const KEPT: &str = concat!(
    "native::pin_tests::",
    "the_first_page_hold_the_table_refuses_is_kept_with_its_error_number",
);

/// The library's hold answers -1 for a page the table refuses, and the
/// first such refusal is kept with its step and the ring's error number,
/// so that the environment can refuse by that name once its
/// initialization returned. A later refusal of another cause leaves the
/// first as it stands, and a page the table takes leaves it too.
///
/// The case rejects a hold that drops the error number: nothing is kept
/// then, and a library that went on with another allocation starts.
#[test]
fn the_first_page_hold_the_table_refuses_is_kept_with_its_error_number() {
    exact_child::run(KEPT, CHILD, || {
        let mut made = Made::new();
        made.refuse = Some((2, libc::ENOMEM));
        let page = |index: usize| (64 + index) * PAGE;
        assert_eq!(made.begin(page(0), PAGE), Ok(true));
        assert_eq!(pin::refused(), None);
        assert!(!made.library.take(page(1), PAGE), "the refused page");
        let first = PinError {
            step: PinStep::Page,
            code: libc::ENOMEM,
        };
        assert_eq!(pin::refused(), Some(first));
        assert!(made.library.take(page(2), PAGE));
        assert!(!made.library.take(page(2), PAGE), "a page the table holds");
        assert_eq!(pin::refused(), Some(first));
        pin::end();
        assert_eq!(pin::refused(), None);
    });
}
