//! Each case plays a road by which one owner of a drive ends its neighbour or holds it back.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;

/// Turns of the loop behind which a case reads what the loop said: 600 seconds of the loop's clock, twenty
/// drain bounds.
const TURNS: u32 = 6_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// Owner 1's second start unwinds in its first part, ahead of the frame that bounds its tenure.
    Unwinds,
    /// Owner 1's tenure reads no stop word.
    Deaf,
    /// Owner 0's first start stands in the making of its arena.
    Unmapped,
}

struct Faulty {
    quiet: Quiet,
    fault: Fault,
    places: [AtomicU64; 2],
    released: AtomicBool,
}

impl Faulty {
    fn new(fault: Fault) -> Self {
        Self {
            quiet: Quiet::new(fault == Fault::Unwinds, false),
            fault,
            places: [AtomicU64::new(0), AtomicU64::new(0)],
            released: AtomicBool::new(false),
        }
    }

    fn stand(&self) {
        while !self.released.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
    }

    fn said(&self) -> Vec<String> {
        self.quiet.said.lock().unwrap().clone()
    }
}

impl owner_body::Owner for Faulty {
    type Platform = TestPlatform;
    type Seat = Seat<Scripted>;
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = ()
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, owner: usize, kept: Kept) -> Result<(), String> {
        let earlier = self.places[owner].fetch_add(1, Ordering::AcqRel);
        assert!(
            (self.fault, owner, earlier) != (Fault::Unwinds, 1, 1),
            "planted in the first part of owner 1's second start"
        );
        self.quiet.place(owner, kept)
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        self.quiet.lock(owner)
    }

    fn storage(&self, owner: usize) -> Result<Storage<TestPlatform>, String> {
        self.quiet.storage(owner)
    }

    fn env(&self) -> Environment {
        self.quiet.env()
    }

    fn arena(&self, owner: usize) -> Result<BufferArena<TestPlatform>, String> {
        if (self.fault, owner) == (Fault::Unmapped, 0) {
            self.stand();
        }
        self.quiet.arena(owner)
    }

    fn serial(&self) {}

    fn register<'a>(
        &self,
        owner: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        self.quiet.register(owner, env, arena)
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        let earlier = self.quiet.began[held.owner].fetch_add(1, Ordering::AcqRel);
        if (self.fault, held.owner) == (Fault::Deaf, 1) {
            self.stand();
        }
        let asks = (self.fault, held.owner, earlier) == (Fault::Unwinds, 1, 0);
        let beside = || self.quiet.began[0].load(Ordering::Acquire) > 0;
        while !held.stop.load(Ordering::Acquire) && !(asks && beside()) {
            std::thread::yield_now();
        }
        drop(held.seat);
        Tenure {
            label: Some(if asks { Ended::Rerun } else { Ended::Stopped }),
            planned: true,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        self.quiet.watchdog()
    }

    fn patience(&self) -> Duration {
        self.quiet.patience()
    }

    fn room(&self, place: &mut (), kept: Kept) -> bool {
        self.quiet.room(place, kept)
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        self.quiet.refused(owner, step, refusal);
    }

    fn ended(&self, owner: usize, end: owner_body::End) {
        self.quiet.ended(owner, end);
    }
}

/// Runs the loop of several owners over `drive` with `owner` as each thread's owner. `turn` runs once a turn
/// with the count of turns, and stores the process's stop request.
fn played<H>(
    drive: H,
    owner: &Faulty,
    mut turn: impl FnMut(u32, &AtomicBool),
) -> crate::host::owners::Ran<H>
where
    H: crate::host::owners::Holding<Seat = Seat<Scripted>>,
{
    use crate::host::owners::{Owned, Owners};
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};

    let (clock, turns, stop) = (Cell::new(0_u64), Cell::new(0_u32), AtomicBool::new(false));
    let words = [AtomicBool::new(false), AtomicBool::new(false)];
    let cells = [0, 1].map(|_| crate::host::link::StatusCell::default());
    let ranges = [0, 1].map(|owner| Owned {
        stop: &words[owner],
        cell: &cells[owner],
    });
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut now_us = || {
        clock.set(clock.get() + 100_000);
        clock.get()
    };
    let mut park = || {
        turns.set(turns.get() + 1);
        assert!(turns.get() < 4_000_000, "the loop ends: {:?}", owner.fault);
        turn(turns.get(), &stop);
        std::thread::yield_now();
    };
    let owners = Owners {
        holder: drive,
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        time: &crate::host::time_namespace::Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let said = |line: String| owner.quiet.said.lock().unwrap().push(line);
    crate::host::several::bodies(owners, owner, &said)
        .expect("the initial time namespace is admitted")
}

#[test]
fn an_owner_s_panic_ahead_of_its_frame_leaves_the_controller_shown_off_at_the_loop_s_end() {
    let (drive, _registration) = leased_drive("roads-unwinds");
    let owner = Faulty::new(Fault::Unwinds);
    let mut behind = 0;
    let run = || {
        played(drive, &owner, |_, stop| {
            behind += u32::from(owner.places[1].load(Ordering::Acquire) == 2);
            stop.store(behind > 200, Ordering::Release);
        })
    };
    let ran = catch_unwind(AssertUnwindSafe(run));
    assert_eq!(
        owner.quiet.begun(),
        [1, 1],
        "premise: owner 0 serves its one tenure as owner 1's second start unwinds"
    );
    assert_eq!(
        (count(Call::Disconnect), count(Call::Free)),
        (1, 4),
        "the one disable is proven and every pair is freed ahead of the loop's end; the loop handed its drive \
         back: {}",
        ran.is_ok()
    );
}

#[test]
fn an_owner_that_reads_no_stop_word_is_named_while_the_stop_of_all_waits_for_it() {
    let (drive, _registration) = leased_drive("roads-deaf");
    let owner = Faulty::new(Fault::Deaf);
    let (asked, said) = (Cell::new(None), RefCell::new(None));
    let ran = played(drive, &owner, |turns, stop| {
        if owner.quiet.begun() == [1, 1] && asked.get().is_none() {
            asked.set(Some(turns));
            stop.store(true, Ordering::Release);
        }
        if asked.get().is_some_and(|asked| turns == asked + TURNS) {
            said.replace(Some(owner.said()));
            owner.released.store(true, Ordering::Release);
        }
    });
    assert_eq!(ran.over, crate::host::owners::Over::Requested);
    let said = said
        .take()
        .expect("the loop waits past twenty drain bounds");
    assert!(
        said.iter().any(|line| line.contains("owner 1")),
        "600 s behind the stop of all, with owner 0 ended, the process names the owner it waits for: {said:?}"
    );
}

#[test]
fn a_first_start_that_maps_no_arena_is_named_while_it_holds_its_neighbour_s_start_back() {
    let (drive, _registration) = leased_drive("roads-unmapped");
    let owner = Faulty::new(Fault::Unmapped);
    let (read, counted) = (RefCell::new(None), Cell::new((0, 0)));
    let ran = played(Counted(drive, &counted), &owner, |turns, stop| {
        if turns == TURNS {
            read.replace(Some((counted.get().1, owner.said())));
            owner.released.store(true, Ordering::Release);
            stop.store(true, Ordering::Release);
        }
    });
    assert_eq!(ran.over, crate::host::owners::Over::Requested);
    let (lent, said) = read.take().expect("the loop runs past twenty drain bounds");
    assert!(
        lent > 0 || said.iter().any(|line| line.contains("owner 0")),
        "600 s behind the loop's start owner 1 is started, or the process names the owner that holds it back: \
         {lent} lends of its range, {said:?}"
    );
}

/// The base of the second of two ranges on the scripted drive of 4 GiB.
const LATER: u64 = 2 << 30;

/// Writes a root of `format` into both root slots of the later range on the scripted medium.
fn later_rooted(format: FormatId) {
    for slot in [Slot::A, Slot::B] {
        let block = root_of_unit(PAGE as u32, format, 1, slot);
        SCRIPT.with_borrow_mut(|script| {
            let first = LATER / 512 + slot.block() * (PAGE / 512) as u64;
            for (at, sector) in block.chunks(512).enumerate() {
                script.media.insert(first + at as u64, sector.to_vec());
            }
        });
    }
}

#[test]
fn a_later_range_with_whole_roots_of_its_own_is_lent_beside_an_unread_root_slot_of_the_first() {
    const OWN: FormatId = FormatId([0x55; 16]);
    for unread in [0, 1] {
        let mut drive = read_drive(&format!("roads-unread-{unread}"), || {
            rooted(FORMAT, Slot::A);
            rooted(FORMAT, Slot::B);
            later_rooted(OWN);
            let statuses = [[WRITE_FAULT, 0], [0, WRITE_FAULT]][unread];
            SCRIPT.with_borrow_mut(|script| script.status.extend(statuses));
        });
        let lent = drive.lend(1).map(|seat| seat.slice().base);
        assert_eq!(
            lent,
            Ok(LATER),
            "slot {unread} of the first range is unread, and the later range opens by its own two roots"
        );
    }
}

#[test]
fn a_drive_over_a_holder_s_driver_that_serves_a_part_of_the_drive_is_refused() {
    let (mut disk, entry) = held("roads-sliced", 4);
    let part = Slice {
        base: LATER,
        length: LATER,
    };
    disk.serve(part).unwrap();
    let refused = over(disk, CONFIG, &entry, 2);
    let head = refused.as_ref().ok().map(Drive::head);
    assert_eq!(
        refused.err().map(|(refusal, _)| refusal),
        Some(LendRefusal::Driver),
        "the holder read the first two slots of range 1 as the head of the drive: {head:?}"
    );
}
