//! A start that fails behind the library's initialization gives back each range it took, by address, behind the function's reset read back, and gives back none where that reset is not shown.
//!
//! Each range is read from a double's own record: the arena's mapping from the platform's log, each pin from the made kernel's journal, and what the card's drivers can address from the scripted DMA port's answers, by value, for DPDK's table of external memory and for SPDK's map. The reset is read from the card's record of its control writes and of the reads it answered. The four records are read at each step of the script and at each act of the card, so what they hold stands in one order. An unmap the kernel refuses stands in the platform's log as a call, so a case reads beside the ranges that the platform holds none mapped. Each case runs in a child of its own, since the pin's table is the process's.

use super::super::dma::DmaPort;
use super::super::ena_reset::tests::Act;
use super::super::ena_reset::{QUEUE_ADDRESSES, Register};
use super::super::pin_tests::Journal;
use super::boot_mark::{State, laid, refusal};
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
    /// A write of the card's control register: 1 asks the reset, and 0 ends the asking behind a status that showed the reset begun.
    Control(u32),
    /// A read the card answered: the register and the value.
    Read(Register, u32),
}

/// The card's status as it reads while its reset is in progress, ready and resetting, and as it reads behind the reset's end, ready alone.
const RESETTING: u32 = 0x9;
const READY: u32 = 0x1;

/// The page of the cases' arena: 2 MiB, the configuration's hugepage.
const PAGE: usize = 2 << 20;

/// The arena of the cases' configuration: one page. Its pools hold 8 buffers of 16 KiB, 34 of 16 KiB and 8 of 4 KiB, 704 KiB in all, and the backing is the pools' end rounded up to the page.
const ARENA: usize = PAGE;

/// What a start has taken once its registration stands, in the order taken, where the platform mapped its arena at `base`: the arena's mapping, its pin, the pins of the two pages the made library takes inside the environment's initialization, at the fixture's two addresses, and the arena in DPDK's table and in SPDK's map. A start whose registration refuses has taken the first four.
fn ranges(base: usize) -> [Range; 6] {
    [
        (Holder::Mapping, base, ARENA),
        (Holder::Pin, base, ARENA),
        (Holder::Pin, STARTED[0], LIBRARY_PAGE),
        (Holder::Pin, STARTED[1], LIBRARY_PAGE),
        (Holder::Table, base, ARENA),
        (Holder::Map, base, ARENA),
    ]
}

/// Each stage behind the library's initialization, with how many of [`ranges`] a start has taken where that stage refuses. The registration's stage refuses ahead of its first call of the port. No scripted stage behind the registration takes a range: the pools stand over the arena, and the scripted port has no ring.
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

/// What the port answers for one holder about the arena's pages and the page behind them, by value: the device address DPDK's table gives each page, up to the last page it gives one, or the device address and the length SPDK's map gives from the arena's base.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Table(Vec<Option<u64>>),
    Map(Option<(u64, usize)>),
}

impl Answer {
    /// The bytes the answer covers from the arena's base: the pages that lead the table with an address, or the map's length.
    fn covers(&self) -> usize {
        match self {
            Self::Table(pages) => pages.iter().take_while(|page| page.is_some()).count() * PAGE,
            Self::Map(map) => map.map_or(0, |(_, len)| len),
        }
    }
}

/// The four records of one start, and what they showed so far.
struct Reader {
    memory: Log,
    journal: Journal,
    port: Fake,
    card: Rc<Card>,
    /// How many of the platform's calls, of the journal's events, of the port's calls and of the card's reads are read.
    read: [usize; 4],
    /// The ranges the pin's table holds, in the order pinned.
    pinned: Vec<(usize, usize)>,
    /// The platform's first mapping, the arena's: the pages the port is asked about.
    arena: Option<(usize, usize)>,
    /// What the port answered at the last reading for DPDK's table and for SPDK's map.
    answered: [Answer; 2],
    entries: Vec<Entry>,
}

impl Reader {
    /// What the port answers now for the arena's pages and the page behind them.
    fn answers(&self) -> [Answer; 2] {
        let Some((base, extent)) = self.arena else {
            return [Answer::Table(Vec::new()), Answer::Map(None)];
        };
        let mut pages = vec![None; extent / PAGE + 1];
        self.port.dpdk_translations(base, PAGE, &mut pages);
        let given = pages.iter().rposition(|page| page.is_some());
        pages.truncate(given.map_or(0, |last| last + 1));
        let map = self.port.spdk_translate(base, extent + PAGE);
        [Answer::Table(pages), Answer::Map(map)]
    }

    /// Appends what the four records hold since the last reading: the platform's maps and unmaps, the journal's pins and unpins, where the ring's end empties the pin's table, the ranges the port took and gave, and then the card's reads. A call of the port takes or gives a range only where the port's answer for its holder changed, so a call the port refused gives nothing back. A second call of one holder inside one reading fails the case, since the one answer read behind both would hide a range that went and came; so does an answer that changed with no call.
    fn read(&mut self) {
        let calls = self.memory.all();
        for call in &calls[self.read[0]..] {
            let range = (Holder::Mapping, call.base, call.len);
            match call.op {
                Op::Map | Op::MapHuge(_) if call.base != 0 => {
                    self.arena.get_or_insert((call.base, call.len));
                    self.entries.push(Entry::Took(range));
                }
                Op::Unmap => self.entries.push(Entry::Gave(range)),
                _ => {}
            }
        }
        let events = self.journal.events();
        for event in &events[self.read[1]..] {
            match *event {
                Event::Pin(va, len) => {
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
        let (asked, now) = (self.port.calls(), self.answers());
        let base = self.arena.map_or(0, |(base, _)| base);
        let mut called = [false; 2];
        for call in &asked[self.read[2]..] {
            let (holder, at) = match call {
                Call::ExtmemRegister { .. } | Call::ExtmemUnregister => (Holder::Table, 0),
                Call::SpdkRegister | Call::SpdkUnregister => (Holder::Map, 1),
                Call::Map | Call::Unmap => panic!("a container call with no IOMMU: {call:?}"),
            };
            let twice = std::mem::replace(&mut called[at], true);
            assert!(
                !twice,
                "two calls of {holder:?} between two readings: {asked:?}"
            );
            if self.answered[at] != now[at] {
                let (before, behind) = (self.answered[at].covers(), now[at].covers());
                let gave = (before > 0).then_some(Entry::Gave((holder, base, before)));
                let took = (behind > 0).then_some(Entry::Took((holder, base, behind)));
                self.entries.extend(gave.into_iter().chain(took));
                self.answered[at] = now[at].clone();
            }
        }
        assert_eq!(
            self.answered, now,
            "the port's answers changed with no call"
        );
        let reads = self.card.reads();
        let from = self.read[3].min(reads.len());
        let answered = reads[from..].iter();
        self.entries
            .extend(answered.map(|&(register, value)| Entry::Read(register, value)));
        self.read = [calls.len(), events.len(), asked.len(), reads.len()];
    }
}

/// One failed start of a process on a host without an IOMMU, over a made kernel.
struct Failed {
    ended: Ended<(), Refused>,
    process: Process,
    /// The calls the start made on its stages, in order.
    log: Vec<Step>,
    /// What the start's doubles showed, in one order.
    order: Vec<Entry>,
    /// What the port answers behind the start for DPDK's table and for SPDK's map.
    answered: [Answer; 2],
}

impl Failed {
    /// The one start of `process`, which the script fails at `stage` under `plant`. It starts as `Process::start_writing` does, over a platform the case makes itself: that helper makes its platform inside its call, and the reader is to hold the platform's log from the start's first call on.
    fn at(mut process: Process, stage: Stage, plant: Option<Plant>) -> Self {
        process.script.physical.set(true);
        let made = Made::new();
        *process.script.made.borrow_mut() = Some(made.clone());
        process.script.fail.set(Some(stage));
        process.script.plant.set(plant);
        let platform = TestPlatform::heap(4096);
        process.memory = Some(platform.log());
        let reader = Rc::new(RefCell::new(Reader {
            memory: platform.log(),
            journal: made.journal,
            port: process.stages.fake.clone(),
            card: Rc::clone(&process.script.card),
            read: [0; 4],
            pinned: Vec::new(),
            arena: None,
            answered: [Answer::Table(Vec::new()), Answer::Map(None)],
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
        let ahead_of_the_unmap = move || at_unmap.borrow_mut().read();
        process.stages.inside_release = Some(Box::new(ahead_of_the_unmap));
        let mut budget = EngineBudget::new(process.limit);
        let stages = Uncached(&mut process.stages);
        let ended: Ended<(), Refused> = run(
            &mut *stages.0,
            &admitting(),
            &process.inventory,
            process.lock.as_ref(),
            None,
            process.supervisor.clone(),
            None,
            platform,
            &mut budget,
            &mut process.caller,
            |_, _| panic!("the start reached its body"),
        );
        drop(stages);
        let log = process.script.log.take();
        // The hooks go, and with them the card's hold on the reader.
        process.script.watch.take();
        process.script.card.observer.take();
        let mut reader = reader.borrow_mut();
        reader.read();
        let order = std::mem::take(&mut reader.entries);
        let answered = reader.answered.clone();
        drop(reader);
        assert_eq!(ended.body, Err(planted(stage)), "{stage:?} refuses");
        Self {
            ended,
            process,
            log,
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

    /// Asserts that the start took the `count` ranges written out by hand for `stage`, each with its holder, its address and its length, and returns them. The addresses come from outside the journal and the port: the arena's is the one mapping the platform made, and the library's two pages are the fixture's.
    fn took_by_hand(&self, stage: Stage, count: usize) -> Vec<Range> {
        let memory = self.process.memory.as_ref().expect("a start ran");
        let mapped = memory.mapped();
        let [(base, _)] = mapped[..] else {
            panic!("{stage:?}: the platform made one mapping: {mapped:?}");
        };
        let taken = self.taken();
        assert_eq!(taken, ranges(base)[..count], "{stage:?}: the ranges taken");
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

/// Asserts of a start that the script fails at `stage` under `plant`: it took the `count` ranges written out by hand; its release gave each of them back once, by address and length, and nothing else, and the platform holds no range mapped; the card's reset stands ahead of the first range given back, written and read back: the write that asks it, a status that shows it in progress, the zero write, and behind that write a status that reads ready with no reset in progress and each of the six queue addresses read zero; no release stage gave memory back while the card could write, and the card writes no more; and the release ran to its end through the port's proven stop.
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
    let ahead = &order[..first.expect("a range was given back")];
    let writes = ahead
        .iter()
        .filter(|entry| matches!(entry, Entry::Control(_)))
        .count();
    assert_eq!(
        (failed.controls(), writes),
        (vec![1, 0], 2),
        "{stage:?}: the reset's two writes stand ahead of the first range given back: {order:?}"
    );
    let at = |write: u32| {
        ahead
            .iter()
            .position(|entry| *entry == Entry::Control(write))
    };
    let (asked, zero) = (at(1).expect("asked"), at(0).expect("ended"));
    let begun = ahead[asked..zero].contains(&Entry::Read(Register::DevSts, RESETTING));
    assert!(
        begun,
        "{stage:?}: the reset's begin is read ahead of the zero write: {order:?}"
    );
    let ended = &ahead[zero..];
    let ready = ended.contains(&Entry::Read(Register::DevSts, READY));
    let quiet = QUEUE_ADDRESSES.map(|address| ended.contains(&Entry::Read(address, 0)));
    assert!(
        ready && quiet == [true; 6],
        "{stage:?}: the reset's end is read ahead of the first range given back: {order:?}"
    );
    let card = &failed.process.script.card;
    assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
    assert!(!card.writes(), "{stage:?}: the function still writes");
    let stages = released(failed.ended.release);
    let proven = stages.contains(&ReleaseStage::PortStop);
    assert!(proven, "{stage:?}: the port's stop is proven: {stages:?}");
}

/// How a card keeps its reset from being shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unshown {
    /// The reset never begins: the status stays clear of it.
    Begin,
    /// The reset begins and never ends: the status keeps it behind the zero write.
    End,
}

/// Asserts of a start that the script fails at `stage` under `plant`, over a card whose reset is `unshown`, in a directory whose mark the start lays: it took the `count` ranges written out by hand; its release gave none of them back, and each still stands, the arena mapped, each pin in the process's table and the arena in DPDK's table and in SPDK's map; the release called no stage behind the port's stop, by the start's own step log, and is held there as unproven, behind a write that asked the reset of a card that still writes; the mark stays; and the next start of the same posture and policy under the directory's lock is turned back by the mark's name and the reboot's, as [`refusal`] reads it, with no stage called and nothing asked of the platform.
fn gives_nothing_back_unshown(unshown: Unshown, stage: Stage, count: usize, plant: Option<Plant>) {
    let state = State::new();
    let process = state.process();
    let card = &process.script.card;
    match unshown {
        Unshown::Begin => card.resets.set(false),
        Unshown::End => card.ends.set(false),
    }
    let mut failed = Failed::at(process, stage, plant);
    let (taken, given) = (failed.took_by_hand(stage, count), failed.given());
    assert_eq!(given, [], "{stage:?}: given back where no reset is shown");
    let memory = failed.process.memory.as_ref().expect("a start ran");
    for &(holder, va, len) in &taken {
        let stands = match holder {
            Holder::Mapping => (memory.live(), memory.live_bytes()) == (1, len),
            Holder::Pin => pin::covers(va, len),
            Holder::Table => failed.answered[0].covers() == len,
            Holder::Map => failed.answered[1].covers() == len,
        };
        assert!(stands, "{stage:?}: {holder:?} stands no more at {va:#x}");
    }
    let at = UP.iter().position(|up| *up == stage);
    let whole = release_of(&UP[..at.expect("an acquisition stage")]);
    let stop = whole
        .iter()
        .position(|down| *down == ReleaseStage::PortStop);
    assert_eq!(
        downs(&failed.log),
        whole[..=stop.expect("a stop behind the environment")],
        "{stage:?}: the release called a stage behind the port's stop"
    );
    let asked = failed.controls().first() == Some(&1);
    let begun = failed
        .order
        .contains(&Entry::Read(Register::DevSts, RESETTING));
    assert_eq!(
        (asked, begun),
        (true, unshown == Unshown::End),
        "{stage:?}: premise: the reset is asked, and begins on the card that does not end it"
    );
    let card = &failed.process.script.card;
    assert!(card.writes(), "{stage:?}: premise: the card still writes");
    let held = failed.ended.release.expect_err("the release is held");
    let at = (held.stage, held.cause);
    assert_eq!(at, (ReleaseStage::PortStop, Cause::Unproven), "{stage:?}");
    assert_eq!(state.mark(), laid(), "{stage:?}: the mark stays");
    let mut next = Process::new();
    next.script.physical.set(true);
    next.lock = failed.process.lock.take();
    let (ended, log) = next.start(None, None, &admitting(), |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    let line = refusal(&next, ended, &log);
    let named = line.starts_with("cell-unstopped holds this boot's id");
    let reboot = line.ends_with("reboot the host before the next start");
    assert!(named && reboot, "{stage:?}: {line}");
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

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start on a host without an IOMMU, failed once at each of the fourteen stages from the registration to the burst, took the ranges written out by hand for that stage, each at its address, and its release gave each of them back once, by address and length, and nothing else, with the card's reset written and read back, its begin and its end, ahead of the first of them and the card writing no more, as [`gives_back_whole`] reads it.
///
/// The case rejects a release that keeps a range it took, as one that ends its run with the arena mapped; one that gives a range back twice or gives back a range the start never took; one that unregisters, unpins or unmaps ahead of the function's reset; one whose stop returns behind the zero write with the reset's end unread; and a start that pins or registers another range than the arena and the library's two pages.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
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

/// Record `b-failed-start-gives-back-what-it-took`: over a card whose reset does not begin, and over one whose reset begins and does not end, the same start failed at each of the same fourteen stages gives back none of the ranges it took, each of which still stands; its release calls no stage behind the port's stop and is held there as unproven; its mark stays; and the boot's next start, of the same posture and policy, is turned back by the mark's name ahead of every stage, as [`gives_nothing_back_unshown`] reads it.
///
/// The case rejects a release that goes on behind a reset it asked and did not read back, to its begin or to its end; one that calls a later stage behind the unproven stop and still reports itself held there; and a start that lifts its mark behind such a release, or that admits the next start of its own policy.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark() {
    run_in_scratch(UNSHOWN, CHILD, || {
        let _live = Live::enter();
        for unshown in [Unshown::Begin, Unshown::End] {
            for (stage, count) in TAKEN {
                gives_nothing_back_unshown(unshown, stage, count, None);
            }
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
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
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
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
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
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn negative_control_a_stop_that_resets_nothing_fails_the_unshown_case_at_a_range_given_back() {
    run_in_scratch(UNSHOWN_GIVEN, CHILD, || {
        let _live = Live::enter();
        let plant = Some(Plant::UnclearedStop);
        for (stage, count) in &TAKEN[..3] {
            fails_at("given back where no reset is shown", || {
                gives_nothing_back_unshown(Unshown::Begin, *stage, *count, plant);
            });
        }
    });
}
