//! A start that fails behind the library's initialization gives back each range it took, by address, behind the function's reset read back, and gives back none where that reset is not shown.
//!
//! Each range is read from a double's own record: the arena's mapping from the platform's log, each pin from the made kernel's journal, and what the card's drivers can address from the scripted DMA port's answers for DPDK's table of external memory and for SPDK's map. The journal and the port are read at each step of the script and at each act of the card, so their ranges stand in one order with the card's writes. An unmap the kernel refuses stands in the platform's log as a call, so a case reads beside the ranges that the platform holds none mapped. Each case runs in a child of its own, since the pin's table is the process's.

use super::super::dma::DmaPort;
use super::super::ena_reset::tests::Act;
use super::super::pin_tests::Journal;
use super::boot_mark::{State, laid};
use super::*;
use crate::bind::fixture::Live;

/// What holds a range a start took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holder {
    /// The kernel's mapping of the arena.
    Mapping,
    /// The pin's table.
    Pin,
    /// DPDK's table of external memory, which gives a driver each page's device address.
    Table,
    /// SPDK's map of registered memory.
    Map,
}

/// One range under its holder: the holder, the address and the length.
type Range = (Holder, usize, usize);

/// One entry of the order in which a start's doubles were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// A range the start took.
    Took(Range),
    /// A range the release gave back.
    Gave(Range),
    /// A write of the card's control register: 1 asks the reset, and 0 ends it behind a status that showed it begun.
    Control(u32),
    /// The arena's release stood ahead of its unmap.
    Unmap,
}

/// The page of the cases' arena: 2 MiB, the configuration's hugepage.
const PAGE: usize = 2 << 20;

/// The arena of the cases' configuration: one page. Its pools hold 8 buffers of 16 KiB, 34 of 16 KiB and 8 of 4 KiB, 704 KiB in all, and the backing is the pools' end rounded up to the page.
const ARENA: usize = PAGE;

/// What a start has taken once its registration stands, in the order taken: the arena's mapping, its pin, the pins of the two pages the made library takes inside the environment's initialization, and the arena in DPDK's table and in SPDK's map. A start whose registration refuses has taken the first four.
const RANGES: [(Holder, usize); 6] = [
    (Holder::Mapping, ARENA),
    (Holder::Pin, ARENA),
    (Holder::Pin, LIBRARY_PAGE),
    (Holder::Pin, LIBRARY_PAGE),
    (Holder::Table, ARENA),
    (Holder::Map, ARENA),
];

/// Each stage behind the library's initialization, with how many of [`RANGES`] a start has taken where that stage refuses. No scripted stage behind the registration takes a range: the pools stand over the arena, and the scripted port has no ring.
const TAKEN: [(Stage, usize); 14] = [
    (Stage::Registration, 4),
    (Stage::CallerAttach, 6),
    (Stage::PortAttach, 6),
    (Stage::Map, 6),
    (Stage::Verify, 6),
    (Stage::CallerCheck, 6),
    (Stage::View, 6),
    (Stage::HeaderPool, 6),
    (Stage::PayloadPool, 6),
    (Stage::ReceivePool, 6),
    (Stage::PortStart, 6),
    (Stage::Stations, 6),
    (Stage::Wire, 6),
    (Stage::Burst, 6),
];

/// The journal and the port of one start, and what they showed so far.
struct Reader {
    journal: Journal,
    port: Fake,
    /// How many of the journal's events and of the port's calls are read.
    read: (usize, usize),
    /// The ranges the pin's table holds, in the order pinned.
    pinned: Vec<(usize, usize)>,
    /// The first range pinned, the arena's: the pages the port is asked about.
    asked: Option<(usize, usize)>,
    /// The ranges DPDK's table and SPDK's map held at the last reading.
    held: [Option<(usize, usize)>; 2],
    entries: Vec<Entry>,
}

impl Reader {
    /// What the port answers now for the arena's pages and the page behind them: the range DPDK's table translates from the arena's base, and the range SPDK's map translates from it.
    fn answers(&self) -> [Option<(usize, usize)>; 2] {
        let Some((base, extent)) = self.asked else {
            return [None; 2];
        };
        let mut pages = vec![None; extent / PAGE + 1];
        self.port.dpdk_translations(base, PAGE, &mut pages);
        let table = pages.iter().take_while(|page| page.is_some()).count();
        let map = self.port.spdk_translate(base, extent + PAGE);
        [
            (table > 0).then_some((base, table * PAGE)),
            map.map(|(_, len)| (base, len)),
        ]
    }

    /// Appends what the journal and the port recorded since the last reading. The ring's end empties the pin's table. A call of the port takes or gives a range only where the port's answer for its holder changed, so a call the port refused gives nothing back.
    fn read(&mut self) {
        let events = self.journal.events();
        for event in &events[self.read.0..] {
            match *event {
                Event::Pin(va, len) => {
                    self.asked.get_or_insert((va, len));
                    self.pinned.push((va, len));
                    self.entries.push(Entry::Took((Holder::Pin, va, len)));
                }
                Event::Unpin(va, len) => {
                    self.pinned.retain(|range| *range != (va, len));
                    self.entries.push(Entry::Gave((Holder::Pin, va, len)));
                }
                Event::End => {
                    let left = self.pinned.drain(..);
                    let gave = left.map(|(va, len)| Entry::Gave((Holder::Pin, va, len)));
                    self.entries.extend(gave);
                }
                Event::Frame(..) => {}
            }
        }
        let (calls, now) = (self.port.calls(), self.answers());
        for call in &calls[self.read.1..] {
            let (holder, at) = match call {
                Call::ExtmemRegister { .. } | Call::ExtmemUnregister => (Holder::Table, 0),
                Call::SpdkRegister | Call::SpdkUnregister => (Holder::Map, 1),
                Call::Map | Call::Unmap => panic!("a container call with no IOMMU: {call:?}"),
            };
            let (before, behind) = (self.held[at], now[at]);
            if before != behind {
                let gave = before.map(|(va, len)| Entry::Gave((holder, va, len)));
                let took = behind.map(|(va, len)| Entry::Took((holder, va, len)));
                self.entries.extend(gave.into_iter().chain(took));
                self.held[at] = behind;
            }
        }
        assert_eq!(self.held, now, "the port's answers changed with no call");
        self.read = (events.len(), calls.len());
    }

    /// The whole order behind the start. The platform's maps stand first, since the pin and the port name the address a map gave, and each unmap stands where the arena's release ran it.
    fn order(&mut self, memory: &Log) -> Vec<Entry> {
        self.read();
        let maps = memory.mapped().into_iter();
        let maps = maps.map(|(base, len)| Entry::Took((Holder::Mapping, base, len)));
        let mut unmaps = memory.ranges(Op::Unmap).into_iter();
        let rest = std::mem::take(&mut self.entries).into_iter();
        let rest = rest.filter_map(|entry| match entry {
            Entry::Unmap => {
                let unmap = unmaps.next();
                unmap.map(|(base, len)| Entry::Gave((Holder::Mapping, base, len)))
            }
            entry => Some(entry),
        });
        let order: Vec<Entry> = maps.chain(rest).collect();
        assert_eq!(unmaps.next(), None, "an unmap outside the arena's release");
        order
    }
}

/// One failed start of a process on a host without an IOMMU, over a made kernel.
struct Failed {
    ended: Ended<(), Refused>,
    process: Process,
    /// What the start's doubles showed, in one order.
    order: Vec<Entry>,
    /// The ranges DPDK's table and SPDK's map hold behind the start.
    answered: [Option<(usize, usize)>; 2],
}

impl Failed {
    /// The one start of `process`, which the script fails at `stage` under `plant`.
    fn at(mut process: Process, stage: Stage, plant: Option<Plant>) -> Self {
        process.script.physical.set(true);
        let made = Made::new();
        *process.script.made.borrow_mut() = Some(made.clone());
        let reader = Rc::new(RefCell::new(Reader {
            journal: made.journal,
            port: process.stages.fake.clone(),
            read: (0, 0),
            pinned: Vec::new(),
            asked: None,
            held: [None; 2],
            entries: Vec::new(),
        }));
        let at_step = Rc::clone(&reader);
        let watch: Watch = Box::new(move |_| at_step.borrow_mut().read());
        *process.script.watch.borrow_mut() = Some(watch);
        let at_act = Rc::clone(&reader);
        *process.script.card.observer.borrow_mut() = Some(Box::new(move |act| {
            let mut reader = at_act.borrow_mut();
            reader.read();
            if let Act::Control(value) = act {
                reader.entries.push(Entry::Control(value));
            }
        }));
        let at_unmap = Rc::clone(&reader);
        process.stages.inside_release = Some(Box::new(move || {
            let mut reader = at_unmap.borrow_mut();
            reader.read();
            reader.entries.push(Entry::Unmap);
        }));
        let config = admitting();
        let (ended, _) = process.start::<()>(Some(stage), plant, &config, |_, _| {
            panic!("the start reached its body")
        });
        let mut reader = reader.borrow_mut();
        let order = reader.order(process.memory.as_ref().expect("a start ran"));
        let answered = reader.held;
        drop(reader);
        assert_eq!(ended.body, Err(planted(stage)), "{stage:?} refuses");
        Self {
            ended,
            process,
            order,
            answered,
        }
    }

    /// The ranges the start took, in the order taken.
    fn taken(&self) -> Vec<Range> {
        let took = |entry: &Entry| match entry {
            Entry::Took(range) => Some(*range),
            _ => None,
        };
        self.order.iter().filter_map(took).collect()
    }

    /// The ranges the release gave back, in the order given.
    fn given(&self) -> Vec<Range> {
        let gave = |entry: &Entry| match entry {
            Entry::Gave(range) => Some(*range),
            _ => None,
        };
        self.order.iter().filter_map(gave).collect()
    }

    /// Asserts that the start took the ranges written out by hand for `stage`, each with its length, and returns them.
    fn took_by_hand(&self, stage: Stage, count: usize) -> Vec<Range> {
        let taken = self.taken();
        let lengths: Vec<_> = taken
            .iter()
            .map(|&(holder, _, len)| (holder, len))
            .collect();
        assert_eq!(lengths, RANGES[..count], "{stage:?}: the ranges taken");
        taken
    }

    /// The values the card's control register took, in order.
    fn controls(&self) -> Vec<u32> {
        let control = |entry: &Entry| match entry {
            Entry::Control(value) => Some(*value),
            _ => None,
        };
        self.order.iter().filter_map(control).collect()
    }
}

/// Asserts of a start that the script fails at `stage` under `plant`: it took the `count` ranges written out by hand; its release gave each of them back once, by address and length, and nothing else, and the platform holds no range mapped; the card's reset stands ahead of the first range given back, as the two writes of its control register, the second of which the release makes only behind a status that showed the reset begun; no release stage gave memory back while the card could write, and the card writes no more; and the release ran to its end through the port's proven stop.
fn gives_back_whole(stage: Stage, count: usize, plant: Option<Plant>) {
    let failed = Failed::at(Process::new(), stage, plant);
    let (taken, given) = (failed.took_by_hand(stage, count), failed.given());
    for range in &taken {
        let times = given.iter().filter(|given| *given == range).count();
        assert_eq!(
            times, 1,
            "{stage:?}: {range:?} was taken and is given back {times} times: {given:?}"
        );
    }
    let strays: Vec<&Range> = given
        .iter()
        .filter(|range| !taken.contains(range))
        .collect();
    assert!(
        strays.is_empty(),
        "{stage:?}: given back and never taken: {strays:?}"
    );
    let memory = failed.process.memory.as_ref().expect("a start ran");
    let mapped = (memory.live(), memory.live_bytes());
    assert_eq!(mapped, (0, 0), "{stage:?}: a range stays mapped");
    let order = &failed.order;
    let first = order
        .iter()
        .position(|entry| matches!(entry, Entry::Gave(_)));
    let first = first.expect("a range was given back");
    let ahead = order[..first].iter();
    let ahead = ahead
        .filter(|entry| matches!(entry, Entry::Control(_)))
        .count();
    assert_eq!(
        (failed.controls(), ahead),
        (vec![1, 0], 2),
        "{stage:?}: the reset's two writes stand ahead of the first range given back: {order:?}"
    );
    let card = &failed.process.script.card;
    assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
    assert!(!card.writes(), "{stage:?}: the function still writes");
    let stages = released(failed.ended.release);
    let proven = stages.contains(&ReleaseStage::PortStop);
    assert!(proven, "{stage:?}: the port's stop is proven: {stages:?}");
}

/// Asserts of a start that the script fails at `stage` under `plant`, over a card that shows no reset, in a directory whose mark the start lays: it took the `count` ranges written out by hand; its release gave none of them back, and each still stands, the arena mapped, each pin in the process's table and the arena in DPDK's table and in SPDK's map; the release is held at the port's stop as unproven, behind a write that asked the reset of a card that still writes; the mark stays; and the next start under the directory's lock is refused by the mark's name and the reboot's, with no stage called and nothing asked of the platform.
fn gives_nothing_back_unshown(stage: Stage, count: usize, plant: Option<Plant>) {
    let state = State::new();
    let process = state.process();
    process.script.card.resets.set(false);
    let mut failed = Failed::at(process, stage, plant);
    let (taken, given) = (failed.took_by_hand(stage, count), failed.given());
    assert_eq!(given, [], "{stage:?}: given back where no reset is shown");
    let memory = failed.process.memory.as_ref().expect("a start ran");
    for &(holder, va, len) in &taken {
        let stands = match holder {
            Holder::Mapping => (memory.live(), memory.live_bytes()) == (1, len),
            Holder::Pin => pin::covers(va, len),
            Holder::Table => failed.answered[0] == Some((va, len)),
            Holder::Map => failed.answered[1] == Some((va, len)),
        };
        assert!(stands, "{stage:?}: {holder:?} stands no more at {va:#x}");
    }
    assert_eq!(
        failed.controls().first(),
        Some(&1),
        "{stage:?}: the reset is asked"
    );
    let card = &failed.process.script.card;
    assert!(card.writes(), "{stage:?}: premise: the card still writes");
    let held = failed.ended.release.expect_err("the release is held");
    let at = (held.stage, held.cause);
    assert_eq!(at, (ReleaseStage::PortStop, Cause::Unproven), "{stage:?}");
    assert_eq!(state.mark(), laid(), "{stage:?}: the mark stays");
    // The next start, as `refusal` of `boot_mark.rs` reads a refused one.
    let mut next = Process::new();
    next.lock = failed.process.lock.take();
    let (ended, log) = next.served(None, None);
    assert_eq!(log, [], "{stage:?}: no stage is called");
    let asked = next.memory.as_ref().expect("a start ran").all();
    assert!(
        asked.is_empty(),
        "{stage:?}: the refused start called the platform"
    );
    let line = match ended.body {
        Err(StartError::BootMark(line)) => line,
        other => panic!("{stage:?}: the mark refuses the next start: {other:?}"),
    };
    for words in [
        "holds this boot's id",
        "reboot the host before the next start",
    ] {
        assert!(line.contains(words), "{stage:?}: {line}");
    }
    assert_eq!(state.mark(), laid(), "{stage:?}: the refused start");
    // The held start's ring stands in the process's table, which the next stage's start is to find empty.
    pin::end();
}

/// Runs `check` under a control's plant and asserts that it failed at the assertion whose message holds `words`. A ring that the failed check left in the process's table is ended ahead of the next check.
fn fails_at(words: &str, check: impl FnOnce()) {
    let failed = catch_unwind(AssertUnwindSafe(check));
    pin::end();
    let failed = failed.expect_err("the control passed the case");
    let message = failed.downcast_ref::<String>();
    let message = message.expect("an assertion's message");
    assert!(message.contains(words), "failed elsewhere: {message}");
}

const WHOLE: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_failed_behind_the_library_s_initialization_gives_back_each_range_behind_the_reset",
);

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start on a host without an IOMMU, failed once at each of the fourteen stages from the registration to the burst, took the ranges written out by hand for that stage, and its release gave each of them back once, by address and length, and nothing else, with the card's reset written and ended ahead of the first of them and the card writing no more, as [`gives_back_whole`] reads it.
///
/// The case rejects a release that keeps a range it took, as one that ends its run with the arena mapped; one that gives a range back twice or gives back a range the start never took; and one that unregisters, unpins or unmaps ahead of the function's reset.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_failed_behind_the_library_s_initialization_gives_back_each_range_behind_the_reset() {
    run_in_scratch(WHOLE, CHILD, || {
        assert_eq!(
            TAKEN.map(|(stage, _)| stage),
            UP[2..],
            "the fourteen stages"
        );
        for (stage, count) in TAKEN {
            gives_back_whole(stage, count, None);
        }
    });
}

const UNSHOWN: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark",
);

/// Record `b-failed-start-gives-back-what-it-took`: over a card that shows no reset, the same start failed at each of the same fourteen stages gives back none of the ranges it took, each of which still stands; its release is held at the port's stop as unproven; its mark stays; and the boot's next start is refused by name ahead of every stage, as [`gives_nothing_back_unshown`] reads it.
///
/// The case rejects a release that goes on behind a reset it asked and did not read back, and a start that lifts its mark behind such a release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark() {
    run_in_scratch(UNSHOWN, CHILD, || {
        let _live = Live::enter();
        for (stage, count) in TAKEN {
            gives_nothing_back_unshown(stage, count, None);
        }
    });
}

const KEPT_RANGES: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_release_that_ends_at_its_undo_fails_the_case_at_a_range_not_given_back",
);

/// The control of the ranges given back: under [`Plant::Refuse`] of the undo, the release ends there with every range standing, and the case fails at the first range that was taken and not given back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn negative_control_a_release_that_ends_at_its_undo_fails_the_case_at_a_range_not_given_back() {
    run_in_scratch(KEPT_RANGES, CHILD, || {
        let kept = Some(Plant::Refuse(ReleaseStage::Undo));
        for stage in [Stage::CallerAttach, Stage::Burst] {
            fails_at("was taken and is given back 0 times", || {
                gives_back_whole(stage, 6, kept);
            });
        }
    });
}

const UNRESET: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_stop_that_resets_nothing_fails_the_case_at_the_reset_s_place",
);

/// The control of the reset's place: under [`Plant::UnclearedStop`] the stop of a start that attached no port reports its functions stopped and writes nothing, the release gives each range back, and the case fails where it reads the reset's two writes ahead of the first range given back. The first three stages of [`TAKEN`] refuse with no port attached.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn negative_control_a_stop_that_resets_nothing_fails_the_case_at_the_reset_s_place() {
    run_in_scratch(UNRESET, CHILD, || {
        let words = "the reset's two writes stand ahead of the first range given back";
        for (stage, count) in &TAKEN[..3] {
            fails_at(words, || {
                gives_back_whole(*stage, *count, Some(Plant::UnclearedStop));
            });
        }
    });
}

const UNSHOWN_GIVEN: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_stop_that_resets_nothing_fails_the_unshown_case_at_a_range_given_back",
);

/// The control of the reset that is not shown: under [`Plant::UnclearedStop`] the release of a start that attached no port goes on over a card that shows no reset, and the case fails at the ranges given back. The first three stages of [`TAKEN`] refuse with no port attached.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn negative_control_a_stop_that_resets_nothing_fails_the_unshown_case_at_a_range_given_back() {
    run_in_scratch(UNSHOWN_GIVEN, CHILD, || {
        let _live = Live::enter();
        for (stage, count) in &TAKEN[..3] {
            fails_at("given back where no reset is shown", || {
                gives_nothing_back_unshown(*stage, *count, Some(Plant::UnclearedStop));
            });
        }
    });
}
