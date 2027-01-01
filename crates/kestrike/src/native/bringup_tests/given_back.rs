//! A start that fails behind the library's initialization gives back each range it took, by address, behind the function's reset read back, and gives back none where that reset is not shown. A start that holds its pages by files gives each file back so as well, by name and length.
//!
//! The cases read one trace. Each double writes into it inside the call in which the thing happens, so the order of its entries is the order of the calls and no reader's. The scripted stages write the entry of each acquisition stage, with whether the script refuses it, and of each release stage. The made kernel writes its pins, its unpins and its ring's end. The port's double writes each call with the address, the length and the device addresses it was given and with its result, and behind each call the trace takes what the port answers for the arena's pages, by value, for DPDK's table and for SPDK's map. The card's double writes each control write, each read with its value, its two activations and the driver's stop. The platform's double writes that an unmap was entered, by its own hook; it has no hook at a map and hands its hook no result, so the arena's two scripted stages write the mapping and the unmap's result inside their own calls, from the platform's log and from what the arena's release returned. Each case runs in a child of its own, since the pin's table is the process's.
//!
//! What a case expects comes from outside the trace: the arena's address from the platform's one mapping, the library's two pages and each page's device address from the fixture, the six queue address registers by name, and the stages of a release from the acquisitions up to the refusing one.
//!
//! No double records a file. The files of a held start are entries of its directory in the pool, so each write into the trace of such a start lists that directory first, by name and length: a file that came to stand there was taken, and one that stands there no more was given back. Those cases do not show three things: the files are laid by the case and not by a scripted stage, which takes no directory; the order between the card's reset and the clear is the case's own, since the case clears behind the bring-up's return; and the line of the owner's program that joins the release's report to the clear is run by no case here.
//!
//! The cases do not show: a hosted start, a start under an IOMMU, device rings and unwinds; a refusal inside a stage, as SPDK's registration failing behind the external memory's with its own undo, since the registration's stage refuses ahead of both calls; of a held release, any act that is no stage's call, no call of a double and no entry of the trace; of the next start, whether it reads the posture ahead of the mark, whether it took a reservation and gave it back, and a mark lifted and laid again with the same bytes between the two starts; and the card, the kernel and the two libraries themselves, each of which is a double. The platform's double writes the entry of an unmap entered and no other: the map's entry and the unmap's range and result are the scripted stages', so the platform's own order shows for the unmap's entry alone, and the cases hold the counts of the platform's log against the trace for the rest.

use std::fmt;
use std::sync::{Mutex, PoisonError};

use super::super::dma::DmaPort;
use super::super::ena_reset::tests::Act;
use super::super::ena_reset::{Register, reset_shown};
use super::super::named::Check;
use super::super::registration_tests::{Asked, FRAME};
use super::boot_mark::{State, laid, refusal};
use super::*;
use crate::bind::fixture::Live;
use crate::bind::{HeldMemory, HeldStart};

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

/// One file of a start's directory: its name there and its length in bytes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct File {
    name: String,
    len: u64,
}

/// The file prints as its name and its length: an assertion's message names a file so.
impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} of {} bytes", self.name, self.len)
    }
}

/// What the port answers about the arena's pages and the page behind them, by value: the device address DPDK's table gives each page, up to the last page it gives one, and the device address and the length SPDK's map gives from the arena's base.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Answers {
    table: Vec<Option<u64>>,
    map: Option<(u64, usize)>,
}

/// What `port` answers now for the pages of `arena`, a mapping's address and length, and for the page behind them; nothing where no arena is mapped.
fn answers(port: &Fake, arena: Option<(usize, usize)>) -> Answers {
    let Some((base, extent)) = arena else {
        return Answers::default();
    };
    let mut table = vec![None; extent / PAGE + 1];
    port.dpdk_translations(base, PAGE, &mut table);
    let given = table.iter().rposition(|page| page.is_some());
    table.truncate(given.map_or(0, |last| last + 1));
    let map = port.spdk_translate(base, extent + PAGE);
    Answers { table, map }
}

/// One entry of a start's trace: what one double wrote inside the call in which it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    /// The scripted stages: the start entered an acquisition stage, or its release a release stage. `true` where the script refuses the stage.
    Step(Step, bool),
    /// A mapping of the platform, written by the arena's scripted stage behind its initialization's return, from the platform's log: the address and the length. The platform's double has no hook at a map.
    MapLogged(usize, usize),
    /// The platform's unmap was entered: the platform's own hook, ahead of the kernel's answer.
    Unmap,
    /// The range and the result of that unmap, written by the arena's scripted release stage behind the call's return: the address and the length from the platform's log, and the code where the kernel refused it, from what the arena's release returned.
    Unmapped(usize, usize, Option<OsCode>),
    /// The made kernel: a pin, an unpin, a frame read or the ring's end.
    Kernel(Event),
    /// A call of the port, with its arguments and its result.
    Port(Asked),
    /// What the port answers behind that call.
    Answers(Answers),
    /// The card: a control write, a read with its value, an activation or the driver's stop.
    Card(Act),
    /// A file that came to stand in the start's directory.
    TookFile(File),
    /// A file that stands in the start's directory no more.
    GaveFile(File),
}

/// What a trace holds: its entries, and for a start that holds its pages by files the start's directory with the files that stood in it at the last write.
#[derive(Default)]
struct Written {
    entries: Vec<Entry>,
    files: Option<(PathBuf, Vec<File>)>,
}

impl Written {
    /// Lists the start's directory and writes each file that stands there no more, and then each that came to stand there.
    fn list(&mut self) {
        let Some((start, stood)) = self.files.as_mut() else {
            return;
        };
        let stand = standing(start);
        let gone = stood.iter().filter(|file| !stand.contains(file));
        let gave = gone.cloned().map(Entry::GaveFile);
        let come = stand.iter().filter(|file| !stood.contains(file));
        let took = come.cloned().map(Entry::TookFile);
        self.entries.extend(gave.chain(took));
        *stood = stand;
    }
}

/// The one trace of a start. A double writes into it inside the call in which the thing happens, so its order is the order of the calls.
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Written>>);

impl Trace {
    /// The trace of a start that holds its pages by the files of `directory`, where it holds them so.
    fn of(directory: Option<&Path>) -> Self {
        let trace = Self::default();
        trace.written().files = directory.map(|start| (start.to_owned(), Vec::new()));
        trace
    }

    fn written(&self) -> std::sync::MutexGuard<'_, Written> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `entry`, behind what a listing of the start's directory shows where the start holds its pages by files.
    fn write(&self, entry: Entry) {
        let mut written = self.written();
        written.list();
        written.entries.push(entry);
    }

    /// Lists the start's directory alone: the case's reading behind a file it laid itself and behind its clear.
    fn list(&self) {
        self.written().list();
    }

    fn entries(&self) -> Vec<Entry> {
        self.written().entries.clone()
    }
}

/// The card's status as it reads while its reset is in progress, ready and resetting, and as it reads behind the reset's end, ready alone.
const RESETTING: u32 = 0x9;
const READY: u32 = 0x1;

/// The six queue address registers of the card, by name: the admin queue's, the admin completion queue's and the event queue's, each by its low and its high half.
const QUEUES: [Register; 6] = [
    Register::AqBaseLo,
    Register::AqBaseHi,
    Register::AcqBaseLo,
    Register::AcqBaseHi,
    Register::AenqBaseLo,
    Register::AenqBaseHi,
];

/// The status reads of one wait of the reset that runs to its end. The fixture's card states a reset timeout of 100 ms, and a wait pauses 1, 2, 4 and 8 ms and then 10 ms at a time, with one read behind each pause: nine pauses of 10 ms behind the first four bring the sum to 105 ms, the first at or above the timeout.
const WAIT_READS: usize = 13;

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

/// The place of `stage` in the acquisition order.
fn place(stage: Stage) -> usize {
    let at = UP.iter().position(|up| *up == stage);
    at.expect("an acquisition stage")
}

/// The release stages of a start that `stage` refuses, in order: the stages of the acquisitions ahead of that stage.
fn release_behind(stage: Stage) -> Vec<ReleaseStage> {
    release_of(&UP[..place(stage)])
}

/// The release stages of [`release_behind`] up to `last` and with it.
fn release_through(stage: Stage, last: ReleaseStage) -> Vec<ReleaseStage> {
    let mut stages = release_behind(stage);
    let at = stages.iter().position(|down| *down == last);
    stages.truncate(at.expect("a stage of the release") + 1);
    stages
}

/// The name of the file the cases lay for the made library's pages.
const LIBRARY: &str = "library-0";

/// The files of a held start of the cases' configuration, written out by hand in the order such a start takes them, each with its length: the arena's file at the arena's length, which stands from the arena's stage on; the start's list at one page of the pool, which the check lays where the environment's initialization begins, ahead of the library's first page; and the library's file at the two pages the made library takes inside that initialization. No stage behind the environment's takes a file, so a start that refuses behind its registration has taken the three.
const FILES: [(&str, usize); 3] = [
    ("arena", ARENA),
    ("held-pages", PAGE),
    (LIBRARY, 2 * LIBRARY_PAGE),
];

/// The stages at which the cases of a start held by files fail it: the first stage behind the registration, and the last stage.
const FILED: [Stage; 2] = [Stage::CallerAttach, Stage::Burst];

/// The files of one held start: its directory under the start's lock, in a pool of ordinary files that reads as a pool of 2 MiB pages.
struct Files {
    start: HeldStart,
    /// The pool: a directory of the case's own, which goes with what stands in it where this value drops.
    _pool: State,
}

impl Files {
    /// Makes the directory of the start that holds `lock`, as the start's caller does ahead of the bring-up.
    fn under(lock: &OwnerLock) -> Self {
        let pool = State::new();
        let start = lock.held_start(&pool.0);
        let start = start.expect("premise: the lock names a directory in the pool");
        let start = start.paged(PAGE as u64);
        let made = start.directory().map(drop);
        made.expect("premise: the pool takes the start's directory");
        Self { start, _pool: pool }
    }

    fn directory(&self) -> &HeldMemory {
        self.start.made().expect("the start's directory is made")
    }

    /// Each file that stands in the start's directory, in the order of the names, and whether the directory itself stands.
    fn standing(&self) -> (Vec<File>, bool) {
        let start = self.directory().path();
        (standing(start), start.exists())
    }
}

/// Each file that stands in the directory `start`, by its name and its length, in the order of the names; none where the directory is gone. It reads as `standing` of `native/named_tests.rs` does, for a start that holds no range's directory.
fn standing(start: &Path) -> Vec<File> {
    let entries = match std::fs::read_dir(start) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("the start's directory lists: {error}"),
    };
    let file = |entry: std::io::Result<std::fs::DirEntry>| {
        let entry = entry.expect("the directory lists");
        let name = entry.file_name().into_string().expect("a name of text");
        let len = entry.metadata().expect("the entry's status reads").len();
        File { name, len }
    };
    let mut files: Vec<File> = entries.map(file).collect();
    files.sort();
    files
}

/// Lays the file `name` of `len` bytes in `directory`, which maps nothing of it.
fn lay(directory: &HeldMemory, name: &str, len: usize) {
    let laid = directory.mapped(name, len as u64, |_| Ok(()));
    laid.expect("premise: the directory takes the file");
}

/// Which of its two ends the release of a start failed at `stage` took: `true` where it ran to its end and names the port's stop among its stages, `false` where it is held at the port's stop as unproven. A release that ended otherwise fails the case.
fn through_the_stop(ended: &Ended<(), Refused>, stage: Stage) -> bool {
    match &ended.release {
        Ok(report) if report.stages.contains(&ReleaseStage::PortStop) => true,
        Err(held) if (held.stage, &held.cause) == (ReleaseStage::PortStop, &Cause::Unproven) => {
            false
        }
        other => panic!("{stage:?}: the release took neither of its two ends: {other:?}"),
    }
}

/// A whole reset of `card` by the case's own hand, read back over a function whose bus mastering reads off with no request pending: the premise of a start whose function was reset ahead of its port's start.
fn reset_by_hand(card: &Card) {
    let quiet = || Ok(PROBED & !BUS_MASTER);
    let shown = reset_shown(quiet, || Ok(()), card, |_| {});
    shown.expect("premise: the card's reset is shown");
}

/// One failed start of a process on a host without an IOMMU, over a made kernel.
struct Failed {
    ended: Ended<(), Refused>,
    process: Process,
    /// The start's trace. The made kernel writes into it while its ring stands, which a held start's does behind the start's return.
    trace: Trace,
    /// What the trace held where this value was made: behind the bring-up's return and, for a start that holds its pages by files, behind its caller's clear.
    order: Vec<Entry>,
    /// How many entries the trace held where the bring-up returned: what stands behind them came behind the release's end.
    returned: usize,
    /// What the port answers behind the start.
    answered: Answers,
    /// For a start that holds its pages by files, what its caller's clear returned: whether it took the start's directory away, or its error.
    cleared: Option<std::io::Result<bool>>,
}

impl Failed {
    /// The one start of `process`, which the script fails at `stage` under `plant`, with each double writing into one trace ([`over`](Self::over)).
    fn at(process: Process, stage: Stage, plant: Option<Plant>, files: Option<&Files>) -> Self {
        Self::over(process, stage, plant, files, false)
    }

    /// The one start of `process`, which the script fails at `stage` under `plant`. The case makes the platform and the trace ahead of the start and gives each double its writer: the platform its hook at an unmap, the made kernel's journal, the port's double, the card's observer and the script's watch, which takes the stages' entries and the arena's mapping and unmap. Behind the bring-up's return the script's, the card's and the port's writers go; the journal's stays, since the ring of a held start stands on.
    ///
    /// With `older`, the case makes a whole reset of the card by its own hand where the start enters its port's start, ahead of the activation of the card's receive queue.
    ///
    /// With `files`, the start holds its pages by files. The scripted stages take no directory, so the files come to stand by this function's own hand, each where a held start takes it: the arena's file inside the arena's stage, and, where the environment's stage begins, the start's list, which the check's own making lays, and then the library's file. No range of this start passes that check, since the scripted arena lies in no file. Behind the bring-up's return this function makes the clear of the start's caller ([`HeldStart::clear_behind`]), told which of its two ends the release took ([`through_the_stop`]).
    fn over(
        mut process: Process,
        stage: Stage,
        plant: Option<Plant>,
        files: Option<&Files>,
        older: bool,
    ) -> Self {
        process.script.physical.set(true);
        let directory = files.map(|files| files.directory().clone());
        let trace = Trace::of(directory.as_ref().map(HeldMemory::path));
        let made = Made::new();
        let kernel = trace.clone();
        made.journal
            .write_to(move |event| kernel.write(Entry::Kernel(event)));
        *process.script.made.borrow_mut() = Some(made);
        let platform = TestPlatform::heap(4096);
        let unmap = trace.clone();
        platform.before_unmap(move || unmap.write(Entry::Unmap));
        let (asked, port, log) = (trace.clone(), process.stages.fake.clone(), platform.log());
        let write = move |call: &Asked| {
            asked.write(Entry::Port(call.clone()));
            let arena = log.mapped().first().copied();
            asked.write(Entry::Answers(answers(&port, arena)));
        };
        process.stages.fake.write_to(Some(Rc::new(write)));
        let acted = trace.clone();
        // The script writes the entry of each release stage, so the card's word of the same stage stays out.
        let observer = move |act| match act {
            Act::Release(_) => {}
            act => acted.write(Entry::Card(act)),
        };
        *process.script.card.observer.borrow_mut() = Some(Box::new(observer));
        if let Some(directory) = directory.clone() {
            let arena = move || lay(&directory, FILES[0].0, ARENA);
            process.stages.inside_arena = Some(Box::new(arena));
        }
        let (told, log) = (trace.clone(), platform.log());
        let card = Rc::clone(&process.script.card);
        let watch: Watch = Box::new(move |watched| match watched {
            Watched::Step(step, refuses) => {
                told.write(Entry::Step(step, refuses));
                match (step, &directory) {
                    (Step::Up(Stage::Environment), Some(directory)) => {
                        let list = Check::over(directory);
                        drop(list.expect("premise: the check lays the start's list"));
                        told.list();
                        lay(directory, LIBRARY, 2 * LIBRARY_PAGE);
                        told.list();
                    }
                    (Step::Up(Stage::PortStart), _) if older => reset_by_hand(&card),
                    _ => {}
                }
            }
            Watched::MapLogged(base, len) => told.write(Entry::MapLogged(base, len)),
            Watched::Unmapped(kept) => {
                let unmaps = log.calls(Op::Unmap);
                let unmap = unmaps.last().expect("the platform's log holds the unmap");
                told.write(Entry::Unmapped(unmap.base, unmap.len, kept));
            }
        });
        *process.script.watch.borrow_mut() = Some(watch);
        let config = admitting();
        let (ended, _): (Ended<(), Refused>, _) =
            process.start_over(Some(stage), plant, &config, None, platform, |_, _| {
                panic!("the start reached its body")
            });
        process.script.watch.take();
        process.script.card.observer.take();
        process.stages.fake.write_to(None);
        trace.list();
        let returned = trace.entries().len();
        // The start's caller clears behind the bring-up's return: `true` behind a release that ran to its end through the port's proven stop, `false` behind one that is held there as unproven.
        let cleared = files.map(|files| {
            let cleared = files.start.clear_behind(through_the_stop(&ended, stage));
            trace.list();
            cleared.map(|removed| removed.is_some())
        });
        let memory = process.memory.as_ref().expect("a start ran");
        let answered = answers(&process.stages.fake, memory.mapped().first().copied());
        let order = trace.entries();
        assert_eq!(ended.body, Err(planted(stage)), "{stage:?} refuses");
        Self {
            ended,
            process,
            trace,
            order,
            returned,
            answered,
            cleared,
        }
    }

    /// The entries of the start's order that `pick` takes, in that order.
    fn picked<T>(&self, pick: impl Fn(&Entry) -> Option<T>) -> Vec<T> {
        self.order.iter().filter_map(pick).collect()
    }

    /// Each range the trace shows taken or given back, in the trace's order: the place of its entry, `true` where it was taken, and the range. A mapping, a pin and a registration call of the port that passed take a range; an unmap the platform entered, an unpin, the ring's end, for each range the ring still held, and an unregistration call that passed give one back. A call of the port names its range itself, and an unmap is the platform's call of the same place in the platform's log. Whether the kernel unmapped the range is the unmap's result, which [`unmapped`](Self::unmapped) reads.
    fn moved(&self) -> Vec<(usize, bool, Range)> {
        let memory = self.process.memory.as_ref().expect("a start ran");
        let mut unmaps = memory.calls(Op::Unmap).into_iter();
        let mut pinned: Vec<(usize, usize)> = Vec::new();
        let mut moved = Vec::new();
        for (at, entry) in self.order.iter().enumerate() {
            let (took, range) = match entry {
                Entry::MapLogged(base, len) => (true, (Holder::Mapping, *base, *len)),
                Entry::Unmap => {
                    let unmap = unmaps.next();
                    let unmap = unmap.expect("the platform's log holds each unmap it entered");
                    (false, (Holder::Mapping, unmap.base, unmap.len))
                }
                Entry::Kernel(Event::Pin(va, len)) => {
                    pinned.push((*va, *len));
                    (true, (Holder::Pin, *va, *len))
                }
                Entry::Kernel(Event::Unpin(va, len)) => {
                    pinned.retain(|range| *range != (*va, *len));
                    (false, (Holder::Pin, *va, *len))
                }
                Entry::Kernel(Event::End) => {
                    let left = pinned.drain(..);
                    moved.extend(left.map(|(va, len)| (at, false, (Holder::Pin, va, len))));
                    continue;
                }
                Entry::Port(asked) => {
                    let (took, holder) = match asked.call {
                        Call::ExtmemRegister { .. } => (true, Holder::Table),
                        Call::ExtmemUnregister => (false, Holder::Table),
                        Call::SpdkRegister => (true, Holder::Map),
                        Call::SpdkUnregister => (false, Holder::Map),
                        Call::Map | Call::Unmap => {
                            panic!("a container call with no IOMMU: {asked:?}")
                        }
                    };
                    // A call the port refused takes nothing and gives nothing back.
                    if asked.result.is_err() {
                        continue;
                    }
                    (took, (holder, asked.va, asked.len))
                }
                _ => continue,
            };
            moved.push((at, took, range));
        }
        moved
    }

    /// The ranges the start took, in the order taken.
    fn taken(&self) -> Vec<Range> {
        let moved = self.moved().into_iter();
        moved
            .filter_map(|(_, took, range)| took.then_some(range))
            .collect()
    }

    /// The ranges the release gave back, in the order given.
    fn given(&self) -> Vec<Range> {
        let moved = self.moved().into_iter();
        moved
            .filter_map(|(_, took, range)| (!took).then_some(range))
            .collect()
    }

    /// The place in the trace of the first range given back.
    fn first_given(&self) -> Option<usize> {
        let mut moved = self.moved().into_iter();
        moved.find_map(|(at, took, _)| (!took).then_some(at))
    }

    /// The files the start took, in the order in which they came to stand in its directory.
    fn files_taken(&self) -> Vec<File> {
        self.picked(|entry| match entry {
            Entry::TookFile(file) => Some(file.clone()),
            _ => None,
        })
    }

    /// The files that were given back, in the order in which the listings found them gone: the files one listing found gone stand in the order of their names, since no record holds the order of one clear's removals.
    fn files_given(&self) -> Vec<File> {
        self.picked(|entry| match entry {
            Entry::GaveFile(file) => Some(file.clone()),
            _ => None,
        })
    }

    /// The files that a listing ahead of the bring-up's return found gone: what a stage of the start or of its release removed.
    fn files_removed(&self) -> Vec<File> {
        let inside = &self.order[..self.returned];
        let gone = inside.iter().filter_map(|entry| match entry {
            Entry::GaveFile(file) => Some(file.clone()),
            _ => None,
        });
        gone.collect()
    }

    /// The address of the start's arena: the one mapping the platform made.
    fn arena(&self, stage: Stage) -> usize {
        let memory = self.process.memory.as_ref().expect("a start ran");
        let mapped = memory.mapped();
        let [(base, _)] = mapped[..] else {
            panic!("{stage:?}: the platform made one mapping: {mapped:?}");
        };
        base
    }

    /// Asserts that the start took the `count` ranges written out by hand for `stage`, each with its holder, its address and its length, and returns them. The addresses come from outside the trace: the arena's is the one mapping the platform made, and the library's two pages are the fixture's.
    fn took_by_hand(&self, stage: Stage, count: usize) -> Vec<Range> {
        let taken = self.taken();
        let by_hand = ranges(self.arena(stage));
        assert_eq!(taken, by_hand[..count], "{stage:?}: the ranges taken");
        taken
    }

    /// Asserts that the start entered exactly the acquisition stages up to `stage`, of which the script refused `stage` alone, and that its release entered exactly the stages of `release`, in order, as the scripted stages wrote each entry.
    fn staged(&self, stage: Stage, release: &[ReleaseStage]) {
        let ups = self.picked(|entry| match entry {
            Entry::Step(Step::Up(up), refuses) => Some((*up, *refuses)),
            _ => None,
        });
        let acquired = UP[..=place(stage)].iter();
        let by_hand: Vec<(Stage, bool)> = acquired.map(|up| (*up, *up == stage)).collect();
        assert_eq!(
            ups, by_hand,
            "{stage:?}: the acquisitions are those up to the refusing one"
        );
        let downs = self.picked(|entry| match entry {
            Entry::Step(Step::Down(down), _) => Some(*down),
            _ => None,
        });
        assert_eq!(
            downs, release,
            "{stage:?}: the release's calls are the sequence of what the start acquired"
        );
    }

    /// Asserts what closes the platform's part of the trace, which the platform's double cannot write itself. The trace holds as many mappings as the platform's log holds map calls, each right behind the entry of the arena's stage, with no entry of another double between the two. It holds as many unmaps entered as the log holds unmap calls. And each unmap entered has right behind it the range and the result that the arena's release stage wrote: an unmap with none was entered by no scripted stage.
    fn closed(&self, stage: Stage) {
        let order = &self.order;
        let places = |of: fn(&Entry) -> bool| -> Vec<usize> {
            let places = order.iter().enumerate();
            places
                .filter_map(|(at, entry)| of(entry).then_some(at))
                .collect()
        };
        let maps = places(|entry| matches!(entry, Entry::MapLogged(..)));
        let unmaps = places(|entry| matches!(entry, Entry::Unmap));
        let memory = self.process.memory.as_ref().expect("a start ran");
        let calls = memory.all();
        let count = |of: fn(Op) -> bool| calls.iter().filter(|call| of(call.op)).count();
        let logged = (
            count(|op| matches!(op, Op::Map | Op::MapHuge(_))),
            count(|op| op == Op::Unmap),
        );
        assert_eq!(
            (maps.len(), unmaps.len()),
            logged,
            "{stage:?}: the trace holds each map and each unmap of the platform's log"
        );
        for map in maps {
            let entered = map.checked_sub(1).map(|ahead| &order[ahead]);
            let arena = matches!(entered, Some(Entry::Step(Step::Up(Stage::Arena), _)));
            assert!(
                arena,
                "{stage:?}: the mapping stands right behind the entry of the arena's stage: {order:?}"
            );
        }
        for unmap in unmaps {
            let result = matches!(order.get(unmap + 1), Some(Entry::Unmapped(..)));
            assert!(
                result,
                "{stage:?}: an unmap that no scripted stage entered has no range and no result behind it: {order:?}"
            );
        }
    }

    /// Asserts that the platform entered one unmap, the arena's, and that the arena's release returned from it with the arena unmapped: the trace is closed as [`closed`](Self::closed) reads it and holds one unmap entered, whose result names the arena's address and length and no code, and the platform holds no range mapped.
    fn unmapped(&self, stage: Stage) {
        self.closed(stage);
        let result = Entry::Unmapped(self.arena(stage), ARENA, None);
        let results = self.picked(|entry| match entry {
            Entry::Unmapped(..) => Some(entry.clone()),
            _ => None,
        });
        assert_eq!(
            results,
            [result],
            "{stage:?}: the one unmap's result: the arena, unmapped"
        );
        let memory = self.process.memory.as_ref().expect("a start ran");
        let mapped = (memory.live(), memory.live_bytes());
        assert_eq!(mapped, (0, 0), "{stage:?}: a range stays mapped");
    }

    /// Asserts what the trace holds of the port for a start that gave the port its arena (`registered`) or was refused ahead of that, and whose release took the arena from the port again (`undone`) or was held, each value written out by hand from the arena's address and the fixture's frame:
    ///
    /// - behind the registration, ahead of the release's first stage, the port answers for the arena's one page with that page's frame in DPDK's table and in SPDK's map, and for no page behind it;
    /// - the port's calls are DPDK's registration of the arena with that frame and then SPDK's of the arena, and behind a release that ran, SPDK's unregistration of the arena and then DPDK's, each once, each passed, and no other call;
    /// - a call of one holder leaves the other holder's answer as it stood, and the answers at the end are those behind the last call;
    /// - at the end the port answers for no page and its double holds no registration under either holder, or, behind a held release, answers as behind the registration and holds the two registrations.
    fn port_by_hand(&self, stage: Stage, registered: bool, undone: bool) {
        let (order, base) = (&self.order, self.arena(stage));
        let frame = base as u64 + FRAME;
        let given = Answers {
            table: vec![Some(frame)],
            map: Some((frame, ARENA)),
        };
        let stand = |stands: bool| {
            if stands {
                given.clone()
            } else {
                Answers::default()
            }
        };
        let answer = |entry: &Entry| match entry {
            Entry::Answers(answers) => Some(answers.clone()),
            _ => None,
        };
        let release = |entry: &Entry| matches!(entry, Entry::Step(Step::Down(_), _));
        let ahead = order.iter().position(release).unwrap_or(order.len());
        let answered = order[..ahead].iter().filter_map(answer).next_back();
        assert_eq!(
            answered.unwrap_or_default(),
            stand(registered),
            "{stage:?}: behind the registration the port answers for the arena's page with its frame"
        );
        let call = |call: Call, iovas: &[u64]| Asked {
            call,
            va: base,
            len: ARENA,
            iovas: iovas.to_vec(),
            result: Ok(()),
        };
        let pages = ARENA / PAGE;
        let up = [
            call(Call::ExtmemRegister { pages }, &[frame]),
            call(Call::SpdkRegister, &[]),
        ];
        let down = [
            call(Call::SpdkUnregister, &[]),
            call(Call::ExtmemUnregister, &[]),
        ];
        let up = up.iter().filter(|_| registered);
        let down = down.iter().filter(|_| registered && undone);
        let by_hand: Vec<Asked> = up.chain(down).cloned().collect();
        let asked = self.picked(|entry| match entry {
            Entry::Port(asked) => Some(asked.clone()),
            _ => None,
        });
        assert_eq!(
            asked, by_hand,
            "{stage:?}: the port's calls: each holder given the arena once and asked for it back once"
        );
        let mut last = Answers::default();
        for pair in order.windows(2) {
            let [Entry::Port(asked), Entry::Answers(now)] = pair else {
                continue;
            };
            let table = matches!(
                asked.call,
                Call::ExtmemRegister { .. } | Call::ExtmemUnregister
            );
            let other = match table {
                true => last.map == now.map,
                false => last.table == now.table,
            };
            assert!(
                other,
                "{stage:?}: the port's answer for the other holder moved at {asked:?}: {last:?} to {now:?}"
            );
            last = now.clone();
        }
        assert_eq!(
            self.answered, last,
            "{stage:?}: the port's answers moved behind its last call"
        );
        let stands = registered && !undone;
        assert_eq!(
            self.answered,
            stand(stands),
            "{stage:?}: the port's answers for the arena's page at the end"
        );
        let held = self.process.stages.fake.held();
        let table = [(base, ARENA, vec![frame])];
        let map = [(base, ARENA)];
        let by_hand = match stands {
            true => (table.to_vec(), map.to_vec()),
            false => (Vec::new(), Vec::new()),
        };
        assert_eq!(
            held, by_hand,
            "{stage:?}: the registrations the port's double holds at the end, under both holders"
        );
    }

    /// The card's control writes among `entries`, in order.
    fn controls(entries: &[Entry]) -> Vec<u32> {
        let control = |entry: &Entry| match entry {
            Entry::Card(Act::Control(value)) => Some(*value),
            _ => None,
        };
        entries.iter().filter_map(control).collect()
    }

    /// The values the card answered for `register` among `entries`, in order.
    fn reads(entries: &[Entry], register: Register) -> Vec<u32> {
        let read = |entry: &Entry| match entry {
            Entry::Card(Act::Read(read, value)) if *read == register => Some(*value),
            _ => None,
        };
        entries.iter().filter_map(read).collect()
    }

    /// Asserts that the function's reset stands in the trace ahead of the entry at `first`, the first `what` given back, behind the card's last activation and, for a start that attached its port, behind the driver's stop, which such a start owes: the write that asks the reset, a status that shows it in progress, the zero write, and behind that write a last status of ready alone and each of the six queue addresses, by name, read and read zero. Those two writes are the card's only ones behind the later of that activation and that stop, and the card takes none behind the first `what` given back. Ahead of that place the card took the two writes of the case's own reset where the case made one (`older`), and none else.
    fn reset_stands(&self, stage: Stage, what: &str, first: Option<usize>, older: bool) {
        let order = &self.order;
        let first = first.unwrap_or_else(|| panic!("{stage:?}: no {what} was given back"));
        let last = |of: fn(&Act) -> bool| {
            let mut ahead = order[..first].iter();
            ahead.rposition(|entry| matches!(entry, Entry::Card(act) if of(act)))
        };
        let activated = last(|act| matches!(act, Act::Probed | Act::Started));
        let activated = activated.unwrap_or_else(|| panic!("{stage:?}: the card was activated"));
        let attached = place(stage) > place(Stage::PortAttach);
        let from = match (attached, last(|act| matches!(act, Act::DriverStop))) {
            (false, _) => activated + 1,
            (true, Some(stopped)) => activated.max(stopped) + 1,
            // The start attached its port and the trace holds no stop of the driver: no entry stands behind it.
            (true, None) => first,
        };
        let behind = &order[from..first];
        let written = (Self::controls(behind), Self::controls(&order[first..]));
        assert_eq!(
            written,
            (vec![1, 0], vec![]),
            "{stage:?}: the reset's two writes stand ahead of the first {what} given back, behind the card's last activation and the driver's stop: {order:?}"
        );
        let own = if older { vec![1, 0] } else { vec![] };
        assert_eq!(
            Self::controls(&order[..from]),
            own,
            "{stage:?}: premise: the card's writes ahead of its last activation and the driver's stop"
        );
        let at = |write: u32| {
            let wrote = behind
                .iter()
                .position(|entry| *entry == Entry::Card(Act::Control(write)));
            wrote.expect("the write stands")
        };
        let (asked, zero) = (at(1), at(0));
        let begun = Self::reads(&behind[asked..zero], Register::DevSts).contains(&RESETTING);
        assert!(
            begun,
            "{stage:?}: the reset's begin is read ahead of the zero write: {order:?}"
        );
        let ended = &behind[zero..];
        let ready = Self::reads(ended, Register::DevSts).last() == Some(&READY);
        let quiet = QUEUES.map(|queue| {
            let read = Self::reads(ended, queue);
            !read.is_empty() && read.iter().all(|address| *address == 0)
        });
        assert!(
            ready && quiet == [true; 6],
            "{stage:?}: the reset's end is read ahead of the first {what} given back, the last status ready alone and each of the six queue addresses zero: {order:?}"
        );
    }

    /// Asserts the premise of a start over a card whose reset is `unshown`: the trace holds the write that asks the reset and, behind it, what keeps that reset from being shown. Where the reset never begins, each status read of one whole wait behind the asking shows ready alone. Where it begins and never ends, the zero is written and each status read of one whole wait behind it shows ready with the reset in progress. Where it ends and the card reads ready clear, each status read behind the zero write shows neither. Where it ends with a queue address left, that register reads an address behind the zero write.
    fn reset_unshown(&self, unshown: Unshown, stage: Stage) {
        let order = &self.order;
        let wrote = |write: u32| {
            let wrote = order
                .iter()
                .position(|entry| *entry == Entry::Card(Act::Control(write)));
            wrote.unwrap_or_else(|| panic!("{stage:?}: premise: the card takes {write}: {order:?}"))
        };
        // The status reads of the wait behind the write at `at`: those up to the card's next write.
        let waited = |at: usize| {
            let behind = order[at + 1..].iter();
            let wait: Vec<Entry> = behind
                .take_while(|entry| !matches!(entry, Entry::Card(Act::Control(_))))
                .cloned()
                .collect();
            Self::reads(&wait, Register::DevSts)
        };
        let asked = wrote(1);
        let shown = match unshown {
            Unshown::Begin => waited(asked) == [READY; WAIT_READS],
            Unshown::End => {
                let zero = wrote(0);
                let begun = Self::reads(&order[asked..zero], Register::DevSts).contains(&RESETTING);
                begun && waited(zero) == [RESETTING; WAIT_READS]
            }
            Unshown::Ready => {
                let status = Self::reads(&order[wrote(0)..], Register::DevSts);
                !status.is_empty() && status.iter().all(|status| *status == 0)
            }
            Unshown::Address(left) => {
                let left = Self::reads(&order[wrote(0)..], left);
                !left.is_empty() && left.iter().all(|address| *address != 0)
            }
        };
        assert!(
            shown,
            "{stage:?}: premise: the card keeps its reset from being shown as {unshown:?}: {order:?}"
        );
    }

    /// Asserts that each of `taken`, the ranges the start took, stands now: the arena mapped, each pin in the process's table, and the arena in DPDK's table and in SPDK's map, which [`port_by_hand`](Self::port_by_hand) reads by value; and that the trace holds no entry more than it held where the start returned.
    fn stands(&self, stage: Stage, taken: &[Range]) {
        let written = self.trace.entries();
        assert_eq!(
            written[self.order.len()..],
            [],
            "{stage:?}: the trace holds an entry behind the start's return"
        );
        let memory = self.process.memory.as_ref().expect("a start ran");
        let (table, map) = self.process.stages.fake.held();
        for &(holder, va, len) in taken {
            let stands = match holder {
                Holder::Mapping => (memory.live(), memory.live_bytes()) == (1, len),
                Holder::Pin => pin::covers(va, len),
                Holder::Table => table
                    .iter()
                    .any(|(at, extent, _)| (*at, *extent) == (va, len)),
                Holder::Map => map.contains(&(va, len)),
            };
            assert!(stands, "{stage:?}: {holder:?} stands no more at {va:#x}");
        }
    }
}

/// Asserts that each of `taken` stands once among `given`, and that `given` holds nothing else.
fn each_given_back_once<T: PartialEq + fmt::Debug>(stage: Stage, taken: &[T], given: &[T]) {
    for took in taken {
        let times = given.iter().filter(|given| *given == took).count();
        assert_eq!(
            times, 1,
            "{stage:?}: {took:?} was taken and is given back {times} times: {given:?}"
        );
    }
    let strays: Vec<&T> = given
        .iter()
        .filter(|given| !taken.contains(given))
        .collect();
    assert!(
        strays.is_empty(),
        "{stage:?}: given back and never taken: {strays:?}"
    );
}

/// Asserts of the one start of `process` that the script fails at `stage` under `plant`: it entered the acquisition stages up to `stage` and no other, and its release the stages of what it acquired, to their end or to the stage that `plant` refuses; it took the `count` ranges written out by hand; its release gave each of them back once, by address and length, and nothing else, with the arena's one unmap passed and no range left mapped; the port was given the arena at the fixture's frame and asked for it back, as [`Failed::port_by_hand`] reads it; the card's reset stands ahead of the first range given back, behind the card's last activation and the driver's stop, written and read back, as [`Failed::reset_stands`] reads it; no release stage gave memory back while the card could write, and the card writes no more; and the release ran to its end through the port's proven stop. With `older`, the start holds a whole reset of the case's own ahead of its port's start.
fn gives_back_whole(
    process: Process,
    stage: Stage,
    count: usize,
    plant: Option<Plant>,
    older: bool,
) {
    let failed = Failed::over(process, stage, plant, None, older);
    let release = match plant {
        Some(Plant::Refuse(refused)) => release_through(stage, refused),
        _ => release_behind(stage),
    };
    failed.staged(stage, &release);
    let (taken, given) = (failed.took_by_hand(stage, count), failed.given());
    each_given_back_once(stage, &taken, &given);
    failed.unmapped(stage);
    failed.port_by_hand(stage, count == 6, true);
    failed.reset_stands(stage, "range", failed.first_given(), older);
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
    /// The reset ends, and the card then reads ready clear.
    Ready,
    /// The reset ends with the address of one queue left: that queue address register reads an address where it is read back.
    Address(Register),
}

impl Unshown {
    /// Keeps the reset of `process`'s card from being shown, in this way.
    fn on(self, process: &Process) {
        let card = &process.script.card;
        match self {
            Self::Begin => card.resets.set(false),
            Self::End => card.ends.set(false),
            Self::Ready => card.readies.set(false),
            Self::Address(left) => card.left.set(Some(left)),
        }
    }
}

/// Asserts of a start that the script fails at `stage` under `plant`, over a card whose reset is `unshown`: it took the `count` ranges written out by hand; its release gave none of them back and is held at the port's stop, as [`held_at_the_stop`] reads it; and each range still stands, the arena mapped, each pin in the process's table and the arena in DPDK's table and in SPDK's map, with the port's answers as behind the registration. With `locked`, the start runs under the lock of a directory whose mark it lays, and behind its return the mark turns the boot's next start back, as [`turned_back_by_its_mark`] reads it; behind that start and a further one each range still stands, and the held start's trace holds no entry more, as a ring's end would be.
fn gives_nothing_back_unshown(
    unshown: Unshown,
    stage: Stage,
    count: usize,
    plant: Option<Plant>,
    locked: bool,
) {
    let state = locked.then(State::new);
    let process = state.as_ref().map_or_else(Process::new, State::process);
    unshown.on(&process);
    let mut failed = Failed::at(process, stage, plant, None);
    let (taken, given) = (failed.took_by_hand(stage, count), failed.given());
    assert_eq!(
        given,
        [],
        "{stage:?}: given back where no reset is shown, over a card whose reset is not shown as {unshown:?}, under a lock: {locked}"
    );
    held_at_the_stop(&failed, unshown, stage);
    failed.port_by_hand(stage, count == 6, false);
    failed.stands(stage, &taken);
    if let Some(state) = &state {
        turned_back_by_its_mark(state, &mut failed, stage);
        failed.stands(stage, &taken);
    }
    // The held start's ring stands in the process's table, which the next row's start is to find empty.
    pin::end();
}

/// Asserts of a start that holds its pages by files and that the script fails at `stage` under `plant`, over a card whose reset is `unshown`, in a directory whose mark the start lays: the start took the files written out by hand; none of them was given back, and each still stands in the start's directory, by name and length, behind a clear that took nothing; the release is held at the port's stop, as [`held_at_the_stop`] reads it, which is what the clear was told; the mark turns the boot's next start back, as [`turned_back_by_its_mark`] reads it; and each file still stands behind that start.
fn keeps_each_file_unshown(unshown: Unshown, stage: Stage, plant: Option<Plant>) {
    let state = State::new();
    let process = state.process();
    unshown.on(&process);
    let lock = process.lock.as_ref().expect("the start holds its lock");
    let files = Files::under(lock);
    let mut failed = Failed::at(process, stage, plant, Some(&files));
    let (taken, given) = (failed.files_taken(), failed.files_given());
    assert_eq!(taken, files_by_hand(), "{stage:?}: the files taken");
    assert_eq!(
        given,
        [],
        "{stage:?}: a file given back where no reset is shown"
    );
    let stand = (taken, true);
    assert_eq!(files.standing(), stand, "{stage:?}: a file stands no more");
    let cleared = &failed.cleared;
    let kept = matches!(cleared, Some(Ok(false)));
    assert!(kept, "{stage:?}: the clear took nothing: {cleared:?}");
    held_at_the_stop(&failed, unshown, stage);
    turned_back_by_its_mark(&state, &mut failed, stage);
    let behind = files.standing();
    assert_eq!(behind, stand, "{stage:?}: behind the refused start");
    // The held start's ring stands in the process's table, which the next row's start is to find empty.
    pin::end();
}

/// The files of [`FILES`], as a listing of a start's directory gives them.
fn files_by_hand() -> Vec<File> {
    let file = |(name, len): (&str, usize)| File {
        name: name.to_owned(),
        len: len as u64,
    };
    FILES.map(file).to_vec()
}

/// Asserts of a start that holds its pages by files and that the script fails at `stage` under `plant`: the start took the files written out by hand, in their order, each with its length; each of them stood at every listing until the bring-up returned; the clear behind it gave each of them back once, by name and length, and nothing else, and left no file of the start and no directory; the platform's part of the trace is closed, as [`Failed::closed`] reads it; the card's reset stands ahead of the first file given back, written and read back, as [`Failed::reset_stands`] reads it, and the card writes no more; and the release ran to its end through the port's proven stop, which is what the clear was told.
fn gives_back_each_file(stage: Stage, plant: Option<Plant>) {
    let state = State::new();
    let process = state.process();
    let lock = process.lock.as_ref().expect("the start holds its lock");
    let files = Files::under(lock);
    let failed = Failed::at(process, stage, plant, Some(&files));
    let (taken, given) = (failed.files_taken(), failed.files_given());
    assert_eq!(taken, files_by_hand(), "{stage:?}: the files taken");
    let early = failed.files_removed();
    assert_eq!(
        early,
        [],
        "{stage:?}: a file went ahead of the release's end"
    );
    each_given_back_once(stage, &taken, &given);
    let stay = files.standing();
    let none = (Vec::new(), false);
    assert_eq!(stay, none, "{stage:?}: a file or the directory stays");
    failed.closed(stage);
    let gave = |entry: &Entry| matches!(entry, Entry::GaveFile(_));
    let first = failed.order.iter().position(gave);
    failed.reset_stands(stage, "file", first, false);
    let card = &failed.process.script.card;
    assert!(!card.writes(), "{stage:?}: the function still writes");
    let cleared = &failed.cleared;
    let ended = matches!(cleared, Some(Ok(true)));
    assert!(ended, "{stage:?}: the clear ran to its end: {cleared:?}");
    let stages = released(failed.ended.release);
    let proven = stages.contains(&ReleaseStage::PortStop);
    assert!(proven, "{stage:?}: the port's stop is proven: {stages:?}");
}

/// Asserts of a start that the script failed at `stage` over a card whose reset is `unshown`: its release entered the stages of what it acquired up to the port's stop and none behind it, as the scripted stages wrote each entry, and is held there as unproven; the platform's part of the trace is closed, as [`Failed::closed`] reads it, with no unmap entered; the card's trace holds what keeps the reset from being shown, as [`Failed::reset_unshown`] reads it; and a card whose reset never begins or never ends still writes.
fn held_at_the_stop(failed: &Failed, unshown: Unshown, stage: Stage) {
    failed.staged(stage, &release_through(stage, ReleaseStage::PortStop));
    failed.closed(stage);
    let unmapped = failed.order.contains(&Entry::Unmap);
    assert!(!unmapped, "{stage:?}: the held release entered an unmap");
    failed.reset_unshown(unshown, stage);
    let writes = failed.process.script.card.writes();
    let unended = matches!(unshown, Unshown::Begin | Unshown::End);
    assert_eq!(
        writes, unended,
        "{stage:?}: premise: the card writes until its reset ends"
    );
    let held = failed
        .ended
        .release
        .as_ref()
        .expect_err("the release is held");
    let at = (held.stage, &held.cause);
    assert_eq!(at, (ReleaseStage::PortStop, &Cause::Unproven), "{stage:?}");
}

/// Asserts of a held start whose mark stands in the directory `state`: the mark stays; the boot's next start, of the same posture and policy under the directory's lock, is turned back by the mark's name and the reboot's, as [`refusal`] reads it, with no stage called and nothing asked of the platform, and the mark still stays; and a further start of this process, under the lock of a directory that holds no mark, is turned back by no mark: it enters its arena's stage, which the script refuses, and ends with that stage's error.
fn turned_back_by_its_mark(state: &State, failed: &mut Failed, stage: Stage) {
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
    let unmarked = State::new();
    let mut beside = unmarked.process();
    beside.script.physical.set(true);
    let (ended, log) = beside.start::<()>(Some(Stage::Arena), None, &admitting(), |_, _| {
        panic!("the start reached its body")
    });
    let entered = (ended.body, log);
    let refused = (Err(planted(Stage::Arena)), vec![Step::Up(Stage::Arena)]);
    assert_eq!(
        entered, refused,
        "{stage:?}: a directory with no mark turns a start of this process back"
    );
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

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start on a host without an IOMMU, failed once at each of the fourteen stages from the registration to the burst, took the ranges written out by hand for that stage, each at its address, and its release gave each of them back once, by address and length, and nothing else, with the card's reset written and read back, its begin and its end, behind the card's last activation and the driver's stop and ahead of the first of them, and the card writing no more, as [`gives_back_whole`] reads it. Each stage runs once with no lock and once under the lock of a directory, whose mark the start lifts behind its proven stop. The four stages from the port's start on run once more over a card that the case reset by its own hand ahead of that stage.
///
/// The case rejects a release that keeps a range it took, as one that ends its run with the arena mapped; one that gives a range back twice or gives back a range the start never took; one that unregisters, unpins or unmaps ahead of the function's reset; one that rests on a reset older than the card's last activation or than the driver's stop; one whose stop returns behind the zero write with the reset's end unread, or reads one queue address twice and another never; one that skips a stage of its sequence, as an arena unmapped past its stage; a registration at another device address than each page's frame or at another range than the arena; an undo that registers where it owes an unregistration, or unregisters once more; and a start that pins or registers another range than the arena and the library's two pages.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_failed_behind_the_library_s_initialization_gives_back_each_range_behind_the_reset() {
    run_in_scratch(WHOLE, CHILD, || {
        let _live = Live::enter();
        assert_eq!(
            TAKEN.map(|(stage, _)| stage),
            UP[2..],
            "the fourteen stages"
        );
        // Each stage, once with no lock and once under the lock of a directory.
        let each = |stages: &[(Stage, usize)]| {
            for &(stage, count) in stages {
                gives_back_whole(Process::new(), stage, count, None, false);
                let state = State::new();
                gives_back_whole(state.process(), stage, count, None, false);
                assert_eq!(state.mark(), None, "{stage:?}: the mark is lifted");
            }
        };
        // The three stages that refuse with no port attached run first. The rows over a card that the case reset ahead of the port's start run next, ahead of the other stages behind the port's attach, so a port's stop that rests on that reset fails at one of them.
        let (unported, ported) = TAKEN.split_at(3);
        assert_eq!(unported[2].0, Stage::PortAttach, "the last with no port");
        each(unported);
        let started = TAKEN
            .iter()
            .filter(|(stage, _)| place(*stage) >= place(Stage::PortStart));
        let started: Vec<_> = started.collect();
        assert_eq!(started.len(), 4, "the stages from the port's start on");
        for (stage, count) in started {
            gives_back_whole(Process::new(), *stage, *count, None, true);
        }
        each(ported);
    });
}

const UNSHOWN: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark",
);

/// Record `b-failed-start-gives-back-what-it-took`: over a card whose reset does not begin, over one whose reset begins and does not end, over one that ends its reset and reads ready clear, and over one that ends it with the event queue's high address left, the same start failed at each of the same fourteen stages gives back none of the ranges it took, each of which still stands; its release calls no stage behind the port's stop and is held there as unproven; its mark stays; the boot's next start, of the same posture and policy, is turned back by the mark's name ahead of every stage, and leaves each range standing and the held start's ring unended; and a start of the same process under a directory with no mark is turned back by no mark, as [`gives_nothing_back_unshown`] reads it. Over the first two cards each stage runs once more with no lock, and the release is held alike. Over a card that leaves each of the other five queue addresses in its turn, the start fails at the registration and at the burst, and the release is held alike.
///
/// The case rejects a release that goes on behind a reset it asked and did not read back, to its begin, to its end, to a status of ready alone or to each queue address; one that holds only under a lock; one that calls a later stage behind the unproven stop and still reports itself held there; a start that lifts its mark behind such a release, or that admits the next start of its own policy; a next start that ends the ring of pins the held start keeps; and one that is turned back for what the process holds and not for the mark.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark() {
    run_in_scratch(UNSHOWN, CHILD, || {
        let _live = Live::enter();
        // The card that keeps the last of the six queue addresses runs each stage: a read-back reads the five ahead of it zero.
        let [.., last] = QUEUES;
        let cards = [
            Unshown::Begin,
            Unshown::End,
            Unshown::Ready,
            Unshown::Address(last),
        ];
        for unshown in cards {
            for (stage, count) in TAKEN {
                gives_nothing_back_unshown(unshown, stage, count, None, true);
            }
        }
        // Each other queue address is left once where the start attached no port and once where it attached one.
        for left in &QUEUES[..5] {
            for (stage, count) in [TAKEN[0], TAKEN[13]] {
                gives_nothing_back_unshown(Unshown::Address(*left), stage, count, None, true);
            }
        }
        for unshown in [Unshown::Begin, Unshown::End] {
            for (stage, count) in TAKEN {
                gives_nothing_back_unshown(unshown, stage, count, None, false);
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
                gives_back_whole(Process::new(), stage, 6, kept, false);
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
        let plant = Some(Plant::UnclearedStop);
        for (stage, count) in &TAKEN[..3] {
            fails_at(words, || {
                gives_back_whole(Process::new(), *stage, *count, plant, false);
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
                gives_nothing_back_unshown(Unshown::Begin, *stage, *count, plant, true);
            });
        }
    });
}

const FILES_WHOLE: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_failed_with_its_pages_held_by_files_gives_back_each_file_behind_the_reset",
);

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start that holds its pages by files, on a host without an IOMMU, failed once at the first stage behind its registration and once at its last stage, took the three files written out by hand; each of them, by name and length, stands at every listing until the start's release has ended; and behind that release, which ran to its end through the port's proven stop, the clear leaves none of them and no directory of the start, as [`gives_back_each_file`] reads it.
///
/// The case does not show three things: the files are laid by the case and not by a scripted stage; the order between the card's reset and the clear is the case's own; and the line of the owner's program that joins the release's report to the clear is run by no case here. It rejects a stage of the start or of its release that removes a file of the start's directory; a clear that keeps a file of the start or its directory behind a proven stop; a release that reports its end through the port's stop with the card's reset unwritten or unread; and a file in the start's directory that the case did not lay, or one of the three at another length.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_failed_with_its_pages_held_by_files_gives_back_each_file_behind_the_reset() {
    run_in_scratch(FILES_WHOLE, CHILD, || {
        let _live = Live::enter();
        assert_eq!(
            (UP[2], UP[3], UP[15]),
            (Stage::Registration, FILED[0], FILED[1]),
            "the first stage behind the registration, and the last"
        );
        for stage in FILED {
            gives_back_each_file(stage, None);
        }
    });
}

const FILES_UNSHOWN: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_held_by_files_whose_reset_is_not_shown_gives_back_no_file_and_keeps_its_mark",
);

/// Record `b-failed-start-gives-back-what-it-took`: over a card whose reset does not begin, and over one whose reset begins and does not end, the same start failed at the same two stages ends with its release held at the port's stop as unproven; behind it each of the three files still stands, by name and length, with the mark; and the boot's next start is turned back by the mark's name ahead of every stage, behind which each file still stands, as [`keeps_each_file_unshown`] reads it.
///
/// The case does not show the three things that the case of the proven stop does not show. It rejects a release that reports its end behind a reset it asked and did not read back, behind which the clear runs; a clear that takes a file where it is told that the release is held; and a start that lifts its mark behind such a release, or that admits the next start.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_held_by_files_whose_reset_is_not_shown_gives_back_no_file_and_keeps_its_mark() {
    run_in_scratch(FILES_UNSHOWN, CHILD, || {
        let _live = Live::enter();
        for unshown in [Unshown::Begin, Unshown::End] {
            for stage in FILED {
                keeps_each_file_unshown(unshown, stage, None);
            }
        }
    });
}

const FILES_UNRESET: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_stop_that_resets_nothing_fails_the_files_case_at_the_reset_s_place",
);

/// The control of the reset's place: under [`Plant::UnclearedStop`] the stop of a start that attached no port reports its functions stopped and writes nothing, the release runs to its end, the files go back, and the case fails where it reads the reset's two writes ahead of the first file given back. The first of the cases' two stages refuses with no port attached.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn negative_control_a_stop_that_resets_nothing_fails_the_files_case_at_the_reset_s_place() {
    run_in_scratch(FILES_UNRESET, CHILD, || {
        let _live = Live::enter();
        let words = "the reset's two writes stand ahead of the first file given back";
        fails_at(words, || {
            gives_back_each_file(FILED[0], Some(Plant::UnclearedStop));
        });
    });
}

const FILES_UNSHOWN_GIVEN: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_stop_that_resets_nothing_fails_the_unshown_files_case_at_a_file_given_back",
);

/// The control of the reset that is not shown: under [`Plant::UnclearedStop`] the release of a start that attached no port runs to its end over a card that shows no reset, the files go back, and the case fails at the files given back. The first of the cases' two stages refuses with no port attached.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn negative_control_a_stop_that_resets_nothing_fails_the_unshown_files_case_at_a_file_given_back() {
    run_in_scratch(FILES_UNSHOWN_GIVEN, CHILD, || {
        let _live = Live::enter();
        let plant = Some(Plant::UnclearedStop);
        fails_at("a file given back where no reset is shown", || {
            keeps_each_file_unshown(Unshown::Begin, FILED[0], plant);
        });
    });
}
