//! A start that fails behind the library's initialization gives back each range it took, by address, behind the function's reset read back, and gives back none where that reset is not shown: two sweeps hold that of a scripted start. Two further cases lay three ordinary files in a start's directory beside such a start, hold the ranges of that same start as the sweeps do, and hold the clear that a start's caller makes behind the bring-up's return: it takes each file, by name and length, behind a release that ran to its end, and takes none behind a release that is held. The start's arena is a heap arena, so no range of it lies in a file.
//!
//! The cases read one trace. Each double writes into it inside the call in which the thing happens, so the order of its entries is the order of the calls and no reader's. The scripted stages write the entry of each acquisition stage, with whether the script refuses it, and of each release stage. The made kernel writes its pins, its unpins and its ring's end. The port's double writes each of its six calls that change a registration or a container's map, with the address, the length and the device addresses it was given and with its result, and writes no other call. Behind each such call the trace takes what the port answers for the arena's pages and for the page behind them, by value, for DPDK's table and for SPDK's map; the cases ask the port again at their own readings. Those answers are read at those places: a translation that moved and moved back between two of them shows nowhere. The card's double writes each control write, each read with its value, its two activations and the driver's stop. The platform's double writes that an unmap was entered, by its own hook; it has no hook at a map and hands its hook no result, so the arena's two scripted stages write the mapping and the unmap's result inside their own calls, from the platform's log and from what the arena's release returned: that result is the arena's word of its unmap, and no second reading of the kernel. Beside the trace the cases keep the start's own log of its calls and, for a start under a lock, the steps of its mark with the count of the stages entered at each. Each case runs in a child of its own, since the pin's table is the process's.
//!
//! What a case expects comes from outside the trace: the arena's address from the platform's one mapping, the library's two pages by the fixture's two addresses, the arena's page's device address from the fixture's frame, the six queue address registers by name, the stages of a release from the acquisitions up to the refusing one, and the count and the bytes of the three files by hand. Of the library's two pages the cases hold the address and the length, and no frame.
//!
//! No double records a file. The three files are entries of the start's directory in the pool, so each write into the trace of such a start lists that directory first, by name, length, device and inode: a file that came to stand there was taken, and one that stands there no more was given back. A listing is a reading at one place: a file that went and came back between two listings under the same name, length, device and inode shows nowhere. A file counts as gone once the pool holds it no more, so behind a proven clear the cases walk the whole pool for a regular file; the start's directory they look for at its old pathname alone, so a directory that a clear renamed empty shows nowhere. Those cases do not show four things: the files are laid by the case and not by a scripted stage, which takes no directory; the order between the card's reset and the clear is the case's own, since the case clears behind the bring-up's return; the boolean that the clear is given is the case's own reading of the release's end; and the decision of the owner's program over the release's report, with the line that joins it to the clear, is run by no case here.
//!
//! The cases do not show: a hosted start, a start under an IOMMU, device rings and unwinds; a refusal inside a stage, as SPDK's registration failing behind the external memory's with its own undo, since the registration's stage refuses ahead of both calls; of a held release, any act that is no step of the start's log (`Up`, `Down` or `Ask`) and no entry of the trace: the stages' double takes other calls, which the log does not hold, as the arming of a watchdog or the reset of a function that no claim holds; of a reset's read-back in a start, the function's command register and its pending look, which are reads of the function's file and no entry of the trace, so the cases of a start hold the card's word and the six queue addresses, and the case of the reset's walk (`native/ena_reset_tests.rs`) holds the command register and the pending look behind them; of the next start, whether it reads the posture ahead of the mark, and a mark lifted and laid again with the same bytes between the two starts; and the card, the kernel and the two libraries themselves, each of which is a double. The next start and the one behind it are two starts of one fresh scripted process in the held start's child: they share that child's pin table with the held start, and not its scripted process, whose one reservation the held start keeps. The platform's double writes the entry of an unmap entered and no other: the map's entry and the unmap's range and result are the scripted stages', so the platform's own order shows for the unmap's entry alone, and the cases hold the counts of the platform's log against the trace for the rest.

use std::fmt;
use std::os::unix::fs::MetadataExt;
use std::sync::{Mutex, PoisonError};

use super::super::dma::DmaPort;
use super::super::ena_reset::tests::{Act, Look, QUEUES, read_back};
use super::super::ena_reset::{Register, reset_shown};
use super::super::named::Check;
use super::super::named_tests::listing;
use super::super::registration_tests::{Asked, FRAME};
use super::boot_mark::{State, Taken, at, laid, refusal, watched};
use super::*;
use crate::bind::fixture::Live;
use crate::bind::record_step::{RecordStep, SCRIPT};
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

/// What the port answers about the arena's pages and the page behind them, by value: the device address DPDK's table gives each page, up to the last page it gives one; the device address and the length SPDK's map gives from the arena's base, asked over one page more than the arena; and what SPDK's map gives for the page behind the arena, asked in a call of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Answers {
    table: Vec<Option<u64>>,
    map: Option<(u64, usize)>,
    behind: Option<(u64, usize)>,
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
    let behind = port.spdk_translate(base + extent, PAGE);
    Answers { table, map, behind }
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
    /// One of the six calls that the port's double writes, with its arguments and its result.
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

/// One file as a listing finds it: the file, with its device and its inode, by which a listing tells it from another file under its name and of its length.
type Listed = (File, (u64, u64));

/// What a trace holds: its entries, and for a start with files laid beside it the start's directory with the files that stood in it at the last write, each with its device and its inode.
#[derive(Default)]
struct Written {
    entries: Vec<Entry>,
    files: Option<(PathBuf, Vec<Listed>)>,
}

impl Written {
    /// Lists the start's directory and writes each file that stands there no more, and then each that came to stand there. A file stands on where its name, its length, its device and its inode do: a file laid anew under a standing name reads as one given back and one taken.
    fn list(&mut self) {
        let Some((start, stood)) = self.files.as_mut() else {
            return;
        };
        let stand = standing(start);
        let gone = stood.iter().filter(|file| !stand.contains(file));
        let gave = gone.map(|(file, _)| Entry::GaveFile(file.clone()));
        let come = stand.iter().filter(|file| !stood.contains(file));
        let took = come.map(|(file, _)| Entry::TookFile(file.clone()));
        self.entries.extend(gave.chain(took));
        *stood = stand;
    }
}

/// The one trace of a start. A double writes into it inside the call in which the thing happens, so its order is the order of the calls.
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Written>>);

impl Trace {
    /// The trace of a start, which lists `directory` where the case lays files there beside the start.
    fn of(directory: Option<&Path>) -> Self {
        let trace = Self::default();
        trace.written().files = directory.map(|start| (start.to_owned(), Vec::new()));
        trace
    }

    fn written(&self) -> std::sync::MutexGuard<'_, Written> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `entry`, behind what a listing of the start's directory shows where the case lays files there.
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

    /// The files of the start's directory as the trace's last listing found them, each with its device and its inode; none for a start with no files laid beside it.
    fn listed(&self) -> Vec<Listed> {
        let written = self.written();
        let files = written.files.as_ref();
        files.map_or_else(Vec::new, |(_, stood)| stood.clone())
    }
}

/// The card's status as it reads while its reset is in progress, ready and resetting, and as it reads behind the reset's end, ready alone.
const RESETTING: u32 = 0x9;
const READY: u32 = 0x1;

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

/// Each stage behind the library's initialization, with how many of [`ranges`] a start has taken where that stage refuses, and with what the card's trace holds of its driver for such a start, by hand: whether the port's start activated the card's receive queue, and whether the release stopped the driver. The registration's stage refuses ahead of its first call of the port. No scripted stage behind the registration takes a range: the pools stand over the arena, and the scripted port has no ring. The port's start refuses ahead of the activation, so the three stages behind it hold one; a start that attached its port owes the driver's stop, so the eleven stages behind the port's attach hold one.
const TAKEN: [(Stage, usize, bool, bool); 14] = [
    (Stage::Registration, 4, false, false),
    (Stage::CallerAttach, 6, false, false),
    (Stage::PortAttach, 6, false, false),
    (Stage::Map, 6, false, true),
    (Stage::Verify, 6, false, true),
    (Stage::CallerCheck, 6, false, true),
    (Stage::View, 6, false, true),
    (Stage::HeaderPool, 6, false, true),
    (Stage::PayloadPool, 6, false, true),
    (Stage::ReceivePool, 6, false, true),
    (Stage::PortStart, 6, false, true),
    (Stage::Stations, 6, true, true),
    (Stage::Wire, 6, true, true),
    (Stage::Burst, 6, true, true),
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

/// The files that a start of the cases' configuration takes where it holds its pages by files, written out by hand in the order such a start takes them, each with its length: the arena's file at the arena's length, which stands from the arena's stage on; the start's list at one page of the pool, which the check lays where the environment's initialization begins, ahead of the library's first page; and the library's file at the two pages the made library takes inside that initialization. No stage behind the environment's takes a file, so a start that refuses behind its registration has taken the three.
const FILES: [(&str, usize); 3] = [
    ("arena", ARENA),
    ("held-pages", PAGE),
    (LIBRARY, 2 * LIBRARY_PAGE),
];

/// What a clear that took the three files of [`FILES`] answers, written out by hand: three files, and the sum of their lengths, 2 MiB, 2 MiB and 4 MiB.
const CLEARED: (u64, u64) = (3, 8 << 20);

/// The stages at which the cases that lay files beside a start fail it: the first stage behind the registration, and the last stage.
const FILED: [Stage; 2] = [Stage::CallerAttach, Stage::Burst];

/// The files of one held start: its directory under the start's lock, in a pool of ordinary files that reads as a pool of 2 MiB pages.
struct Files {
    start: HeldStart,
    /// The pool: a directory of the case's own, which goes with what stands in it where this value drops.
    pool: State,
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
        Self { start, pool }
    }

    fn directory(&self) -> &HeldMemory {
        self.start.made().expect("the start's directory is made")
    }

    /// Each file that stands in the start's directory, with its device and its inode, in the order of the names, and whether the directory itself stands.
    fn standing(&self) -> (Vec<Listed>, bool) {
        let start = self.directory().path();
        (standing(start), start.exists())
    }

    /// Each regular file that stands anywhere below the case's pool, under whatever name and in whatever directory, by its path.
    fn in_the_pool(&self) -> Vec<PathBuf> {
        fn below(directory: &Path, found: &mut Vec<PathBuf>) {
            for (name, status) in listing(directory).expect("the pool lists") {
                let at = directory.join(name);
                if status.is_dir() {
                    below(&at, found);
                } else if status.is_file() {
                    found.push(at);
                }
            }
        }
        let mut found = Vec::new();
        below(&self.pool.0, &mut found);
        found
    }
}

/// Each file that stands in the directory `start`, by its name and its length, with its device and its inode, in the order of the names; none where the directory is gone. The listing is the plain one of `native/named_tests.rs`; this reader's own answer is for a directory that is gone, and a start's directory of these cases holds no range's directory.
fn standing(start: &Path) -> Vec<Listed> {
    let entries = match listing(start) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("the start's directory lists: {error}"),
    };
    let file = |(name, status): (String, std::fs::Metadata)| {
        let len = status.len();
        (File { name, len }, (status.dev(), status.ino()))
    };
    entries.into_iter().map(file).collect()
}

/// Lays the file `name` of `len` bytes in `directory`, which maps nothing of it.
fn lay(directory: &HeldMemory, name: &str, len: usize) {
    let laid = directory.mapped(name, len as u64, |_| Ok(()));
    laid.expect("premise: the directory takes the file");
}

/// Which of its two ends the release of a start failed at `stage` took: `true` where it ran to its end and names the port's stop among its stages, `false` where it is held at the port's stop as unproven. A release that ended otherwise fails the case. The answer is the case's own, for the clear that the case makes: no case here runs the decision of the owner's program over the release's report. What that report names, stage by stage, the cases hold against the start's own log ([`Failed::ran_whole`], [`held_at_the_stop`]).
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
    /// The start's own log: each step the start made on its stages, in order, an acquisition stage (`Up`), a release stage (`Down`) or an ask of a function's stop (`Ask`). The stages' double takes other calls, which this log does not hold.
    log: Vec<Step>,
    /// For a start under a lock, the steps of its mark, each with the count of the acquisition stages and of the release stages the start had entered where the step was taken.
    mark: Option<Taken>,
    /// The start's trace. The made kernel writes into it while its ring stands, which a held start's does behind the start's return.
    trace: Trace,
    /// What the trace held where this value was made: behind the bring-up's return and, for a start with files laid beside it, behind the clear that the case makes.
    order: Vec<Entry>,
    /// How many entries the trace held where the bring-up returned: what stands behind them came behind the release's end.
    returned: usize,
    /// What the port answers behind the start.
    answered: Answers,
    /// For a start with files laid beside it, what the clear returned: the count of the files it took with the sum of their lengths, none where it took nothing, or its error.
    cleared: Option<std::io::Result<Option<(u64, u64)>>>,
}

impl Failed {
    /// The one start of `process`, which the script fails at `stage` under `plant`, with each double writing into one trace ([`over`](Self::over)).
    fn at(process: Process, stage: Stage, plant: Option<Plant>, files: Option<&Files>) -> Self {
        Self::over(process, stage, plant, files, false)
    }

    /// The one start of `process`, which the script fails at `stage` under `plant`. The case makes the platform and the trace ahead of the start and gives each double its writer: the platform its hook at an unmap, the made kernel's journal, the port's double, the card's observer and the script's watch, which takes the stages' entries and the arena's mapping and unmap. Behind the bring-up's return the script's, the card's and the port's writers go; the journal's stays, since the ring of a held start stands on. The start's own log is kept whole, and for a start under a lock the steps of its mark are watched, as [`watched`] of the mark's own cases takes them.
    ///
    /// With `older`, the case makes a whole reset of the card by its own hand where the start enters its port's start, ahead of the activation of the card's receive queue.
    ///
    /// With `files`, three files come to stand in the start's directory beside the start. The scripted stages take no directory, so the files come to stand by this function's own hand, each where a start that holds its pages by files takes it: the arena's file inside the arena's stage, and, where the environment's stage begins, the start's list, which the check's own making lays, and then the library's file. No range of this start passes that check, since the scripted arena lies in no file. Behind the bring-up's return this function makes the clear of the start's caller ([`HeldStart::clear_behind`]), told by the case's own reading which of its two ends the release took ([`through_the_stop`]).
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
        let mark = (process.lock.as_ref()).map(|_| watched(&process, Vec::new()));
        let config = admitting();
        let (ended, log): (Ended<(), Refused>, _) =
            process.start_over(Some(stage), plant, &config, None, platform, |_, _| {
                panic!("the start reached its body")
            });
        SCRIPT.set(None);
        process.script.watch.take();
        process.script.card.observer.take();
        process.stages.fake.write_to(None);
        trace.list();
        let returned = trace.entries().len();
        // The start's caller clears behind the bring-up's return: `true` behind a release that ran to its end through the port's proven stop, `false` behind one that is held there as unproven.
        let cleared = files.map(|files| {
            let cleared = files.start.clear_behind(through_the_stop(&ended, stage));
            trace.list();
            cleared.map(|removed| removed.map(|removed| (removed.files, removed.bytes)))
        });
        let memory = process.memory.as_ref().expect("a start ran");
        let answered = answers(&process.stages.fake, memory.mapped().first().copied());
        let order = trace.entries();
        assert_eq!(ended.body, Err(planted(stage)), "{stage:?} refuses");
        Self {
            ended,
            process,
            log,
            mark,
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
                    // The cases read a call the port refused as one that takes nothing and gives nothing back. What a refused call leaves in the double is each call's own rule; the one refused call of these cases is SPDK's unregistration under the first control's plant, which leaves the double's registration standing.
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

    /// Asserts that the start entered exactly the acquisition stages up to `stage`, of which the script refused `stage` alone, and that its release entered exactly the stages of `release`, in order, as the scripted stages wrote each entry; and that the start's own log is one list of those steps and of no other step (`Up`, `Down` or `Ask`): the acquisitions and then the release's stages, with no ask of a function's stop among them, since no start of these cases claims a function and the bring-up asks that stop of a claim alone.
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
        let acquired = UP[..=place(stage)].iter().map(|up| Step::Up(*up));
        let released = release.iter().map(|down| Step::Down(*down));
        let by_hand: Vec<Step> = acquired.chain(released).collect();
        assert_eq!(
            self.log, by_hand,
            "{stage:?}: the start's own log is the acquisitions up to the refusing one and then the release's stages, with no other step (`Up`, `Down` or `Ask`)"
        );
    }

    /// Asserts the two moments of the mark of a start under a lock, by the steps of the mark itself, each taken with the count of the stages the start had entered: the mark's link with no stage entered, and its removal's rename once, behind the entry into every stage of this start, the acquisitions up to `stage` and each stage of `release`, where the release ran to its end through the port's proven stop (`lifted`); behind a release that is held, the link alike and no rename. The steps are taken with the count of the stages entered, so the rename is held behind the entry into the last release stage and not behind that stage's end. `locked` is the row's own word on its lock: a row under a lock whose start has no observer of its mark's steps fails, as does a row with no lock whose start has one. A start with no lock has no mark and nothing more to read.
    fn marked(&self, stage: Stage, release: &[ReleaseStage], lifted: bool, locked: bool) {
        assert_eq!(
            self.mark.is_some(),
            locked,
            "{stage:?}: a row under a lock has the observer of its mark's steps, and a row with no lock has none"
        );
        let Some(mark) = &self.mark else {
            return;
        };
        let (none, whole) = ((0, 0), (place(stage) + 1, release.len()));
        assert_eq!(
            at(mark, RecordStep::Link),
            [none],
            "{stage:?}: the mark is laid once, ahead of the first stage"
        );
        let renamed = if lifted { vec![whole] } else { vec![] };
        assert_eq!(
            at(mark, RecordStep::Rename),
            renamed,
            "{stage:?}: the mark is lifted behind the entry into the last release stage of a proven stop, and not at all behind a stop that is not proven"
        );
    }

    /// Asserts that the release ran to its end through the port's proven stop, and that its report names the stages that the start's own log shows, each once and in that order.
    fn ran_whole(&self, stage: Stage) {
        let stages = released(self.ended.release.clone());
        let proven = stages.contains(&ReleaseStage::PortStop);
        assert!(proven, "{stage:?}: the port's stop is proven: {stages:?}");
        assert_eq!(
            stages,
            downs(&self.log),
            "{stage:?}: the release's report names each stage that the start's log shows, in order, and no other"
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
    /// - behind the registration, ahead of the release's first stage, the port answers for the arena's one page with that page's frame in DPDK's table and in SPDK's map, and for no page behind it: DPDK's table is asked for two pages and gives the second none, and SPDK's map is asked for the page behind the arena in a call of its own and gives none, behind each call of the port and at the end;
    /// - for a start whose registration stood, the port's calls are DPDK's registration of the arena with that frame and then SPDK's of the arena, and behind a release that ran, SPDK's unregistration of the arena and then DPDK's, each once, each passed, and no other of the six calls that the double writes; for a start that its registration refused, none of the six;
    /// - a call of one holder leaves the other holder's answer as it stood, and the answers at the end are those behind the last call;
    /// - at the end the port answers at neither of the two addresses the cases ask, the arena's base and the page behind the arena, and its double holds no registration under either holder, or, behind a held release, answers as behind the registration and holds the two registrations.
    fn port_by_hand(&self, stage: Stage, registered: bool, undone: bool) {
        let (order, base) = (&self.order, self.arena(stage));
        let frame = base as u64 + FRAME;
        let given = Answers {
            table: vec![Some(frame)],
            map: Some((frame, ARENA)),
            behind: None,
        };
        let behind = self.picked(|entry| match entry {
            Entry::Answers(answers) => answers.behind,
            _ => None,
        });
        let behind: Vec<_> = behind.into_iter().chain(self.answered.behind).collect();
        assert_eq!(
            behind,
            [],
            "{stage:?}: SPDK's map answers for the page behind the arena"
        );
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
            "{stage:?}: the port's calls: where the registration stood, each holder given the arena once and asked for it back once, and no call where it refused"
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

    /// Asserts that the function's reset stands in the trace ahead of the entry at `first`, the first `what` given back, behind the card's last activation and, for a start that attached its port, behind the driver's stop, which such a start owes: the write that asks the reset, a status that shows it in progress, the zero write, and behind that write the read-back in its phases, as [`read_back`] holds them over a card that ends its reset late: the card's word that the reset is over, and behind that word the status ready alone and each of the six queue addresses, by name, read and read zero. The whole trace holds the probe's activation once, and the activation of the port's start and the driver's stop once each where the row of [`TAKEN`] states them and not at all where it does not; the last of them stands ahead of that first `what`, so an activation or a stop of the driver behind it fails the case, as does a stop of the driver that the row does not owe. Those two writes are the card's only ones behind the later of that activation and that stop, and the card takes none behind the first `what` given back. Ahead of that place the card took the two writes of the case's own reset where the case made one (`older`), and none else. The case's own reset is held against the activation of the port's start itself: its two writes stand behind the probe's activation and ahead of that activation. Where the start was refused at its port's start itself, they stand behind the probe's activation and ahead of the driver's stop: the stage refuses ahead of the activation of the receive queue, so that row holds a reset older than the driver's stop and no activation behind a reset.
    fn reset_stands(&self, stage: Stage, what: &str, first: Option<usize>, older: bool) {
        let order = &self.order;
        let first = first.unwrap_or_else(|| panic!("{stage:?}: no {what} was given back"));
        let places = |of: fn(&Act) -> bool| -> Vec<usize> {
            let places = order.iter().enumerate();
            places
                .filter_map(|(at, entry)| {
                    matches!(entry, Entry::Card(act) if of(act)).then_some(at)
                })
                .collect()
        };
        let probes = places(|act| matches!(act, Act::Probed));
        let starts = places(|act| matches!(act, Act::Started));
        let stops = places(|act| matches!(act, Act::DriverStop));
        let row = TAKEN.iter().find(|row| row.0 == stage);
        let &(_, _, started, stopped) = row.expect("a row of the stages");
        assert_eq!(
            (probes.len(), starts.len(), stops.len()),
            (1, usize::from(started), usize::from(stopped)),
            "{stage:?}: the card's trace holds the probe's activation once, and the port's start's activation and the driver's stop once each where the row states them and not at all where it does not: {order:?}"
        );
        let last = probes.iter().chain(&starts).chain(&stops).max();
        let last = *last.expect("the probe's activation");
        assert!(
            last < first,
            "{stage:?}: the card's last activation and the driver's last stop stand ahead of the first {what} given back: {order:?}"
        );
        let from = last + 1;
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
        if older {
            // The case's own reset is held against the activation of the receive queue itself, and against the driver's stop in the row that has no such activation.
            let bound = starts.first().or(stops.first());
            let bound = *bound.expect("the row states an activation or a stop");
            assert_eq!(
                Self::controls(&order[probes[0]..bound]),
                own,
                "{stage:?}: the case's own reset stands behind the probe's activation and ahead of the port's start's activation, or of the driver's stop where the port's start refused: {order:?}"
            );
        }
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
        let looks = behind.iter().filter_map(|entry| match entry {
            Entry::Card(act) => Some(Look::Card(*act)),
            _ => None,
        });
        let looks: Vec<Look> = looks.collect();
        assert_eq!(
            read_back(&looks, &[]),
            Ok(()),
            "{stage:?}: the reset's end is read ahead of the first {what} given back: behind the zero write the card's word that the reset is over, and behind that word the status ready alone and each of the six queue addresses zero: {order:?}"
        );
    }

    /// Asserts of the card of a start whose release ran to its end, in the form with ranges and in the form with files alike: no release stage gave memory back while the card could write, by the card's own record of the stages it was told; each release stage behind the port's stop, a pool's among them, stands in the trace behind the card's last read, which [`reset_stands`](Self::reset_stands) holds to be the read-back's; and the card writes no more.
    fn card_quiet_first(&self, stage: Stage) {
        let card = &self.process.script.card;
        assert_eq!(card.given(), [], "{stage:?}: given back under a live queue");
        let order = &self.order;
        let read = order
            .iter()
            .rposition(|entry| matches!(entry, Entry::Card(Act::Read(..))));
        let read = read.unwrap_or_else(|| panic!("{stage:?}: the card was read"));
        let ahead = [
            ReleaseStage::PortBack,
            ReleaseStage::CallerStop,
            ReleaseStage::PortStop,
        ];
        let early = order[..read].iter().filter_map(|entry| match entry {
            Entry::Step(Step::Down(down), _) if !ahead.contains(down) => Some(*down),
            _ => None,
        });
        let early: Vec<ReleaseStage> = early.collect();
        assert_eq!(
            early,
            [],
            "{stage:?}: a release stage behind the port's stop was entered ahead of the read-back's end: {order:?}"
        );
        assert!(!card.writes(), "{stage:?}: the function still writes");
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

    /// Asserts that each of `taken`, the ranges the start took, stands at this `moment` behind the start's return: the arena mapped, each pin in the process's table, and the arena in DPDK's table and in SPDK's map, as the double holds them; that the port, asked anew at this moment, answers as it answered where the start returned, which [`port_by_hand`](Self::port_by_hand) reads by value; and that the trace holds no entry more than it held where the start returned.
    fn stands(&self, stage: Stage, taken: &[Range], moment: &str) {
        let written = self.trace.entries();
        assert_eq!(
            written[self.order.len()..],
            [],
            "{stage:?}: the trace holds an entry behind the start's return, {moment}"
        );
        let memory = self.process.memory.as_ref().expect("a start ran");
        let anew = answers(&self.process.stages.fake, memory.mapped().first().copied());
        assert_eq!(
            anew, self.answered,
            "{stage:?}: the port's answers, asked anew, moved behind the start's return, {moment}"
        );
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
            assert!(
                stands,
                "{stage:?}: {holder:?} stands no more at {va:#x}, {moment}"
            );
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

/// Asserts of one start that the script fails at `stage` under `plant`, with no lock or, with `locked`, under the lock of a directory of its own, over a card that ends its reset late: it entered the acquisition stages up to `stage` and no other, and its release the stages of what it acquired, to their end or to the stage that `plant` refuses, in one list of the start's own log; it took the `count` ranges written out by hand; its release gave each of them back once, by address and length, and nothing else, with the arena's one unmap passed and no range left mapped; the port, where the start's registration stood, was given the arena at the fixture's frame and asked for it back, and was asked nothing where the registration refused, as [`Failed::port_by_hand`] reads it; the card's reset stands ahead of the first range given back, behind the card's last activation and the driver's stop, written and read back, as [`Failed::reset_stands`] reads it; no release stage gave memory back while the card could write, each release stage behind the port's stop was entered behind the read-back's end, and the card writes no more, as [`Failed::card_quiet_first`] reads it; the release ran to its end through the port's proven stop, and its report names the stages of that log, as [`Failed::ran_whole`] reads it; and under a lock the start laid its mark ahead of its first stage and lifted it behind the entry into its last release stage, as [`Failed::marked`] reads it. With `older`, the start holds a whole reset of the case's own where it enters its port's start.
fn gives_back_whole(stage: Stage, count: usize, plant: Option<Plant>, older: bool, locked: bool) {
    let state = locked.then(State::new);
    let process = state.as_ref().map_or_else(Process::new, State::process);
    process.script.card.late.set(true);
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
    failed.card_quiet_first(stage);
    failed.ran_whole(stage);
    failed.marked(stage, &release, true, locked);
    if let Some(state) = &state {
        assert_eq!(state.mark(), None, "{stage:?}: the mark is lifted");
    }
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

/// Asserts of a start that the script fails at `stage` under `plant`, over a card whose reset is `unshown`: it took the `count` ranges written out by hand; its release gave none of them back and is held at the port's stop, as [`held_at_the_stop`] reads it; and each range still stands, the arena mapped, each pin in the process's table and the arena in DPDK's table and in SPDK's map, with the port's answers as behind the registration. With `locked`, the start runs under the lock of a directory whose mark it lays ahead of its first stage and never lifts, as [`Failed::marked`] reads it, and behind its return the mark turns the boot's next start back, as [`turned_back_by_its_mark`] reads it. Each range is read as standing at three moments, as [`Failed::stands`] reads it: behind the held start's return, behind the start that the mark turned back, and behind the start under a directory with no mark, which follows it or, over the card whose reset does not end, runs ahead of it; at each the port is asked anew and the held start's trace holds no entry more, as a ring's end would be.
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
    held_at_the_stop(&failed, unshown, stage, locked);
    failed.port_by_hand(stage, count == 6, false);
    failed.stands(stage, &taken, "behind the held start's return");
    if let Some(state) = &state {
        let stands = |failed: &Failed, moment: &str| failed.stands(stage, &taken, moment);
        let first = unshown == Unshown::End;
        turned_back_by_its_mark(state, &mut failed, stage, stands, first);
    }
    // The held start's ring stands in the process's table, which the next row's start is to find empty.
    pin::end();
}

/// Asserts of a start that the script fails at `stage` under `plant`, over a card whose reset is `unshown`, in a directory whose mark the start lays, with three files laid beside it in its directory as [`Failed::over`] lays them: the three files written out by hand came to stand; none of them was given back, and each still stands in the start's directory, by name, length, device and inode as the trace's last listing took them, behind a clear that took nothing; the start took the six ranges written out by hand, as the start of the ranges' cases does, gave none of them back, and each still stands, with the port's answers as behind the registration; the release is held at the port's stop, as [`held_at_the_stop`] reads it, which is what the clear was told; the mark turns the boot's next start back, as [`turned_back_by_its_mark`] reads it; and each range still stands behind that start, and again behind the start under a directory with no mark, which follows it or, over the card whose reset does not end, runs ahead of it. At both of those moments the files of the start's directory are held to the trace's last listing, each by its name, its length, its device and its inode.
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
    // What the trace's last listing holds, behind the three files taken and behind the clear: each file by its name, its length, its device and its inode. Both later readings are held to this list.
    let listed = failed.trace.listed();
    let named: Vec<File> = listed.iter().map(|(file, _)| file.clone()).collect();
    assert_eq!(named, taken, "{stage:?}: the trace's last listing");
    let stand = (listed, true);
    assert_eq!(files.standing(), stand, "{stage:?}: a file stands no more");
    let cleared = &failed.cleared;
    let kept = matches!(cleared, Some(Ok(None)));
    assert!(kept, "{stage:?}: the clear took nothing: {cleared:?}");
    let ranges = failed.took_by_hand(stage, 6);
    assert_eq!(
        failed.given(),
        [],
        "{stage:?}: a range given back where no reset is shown, beside the files"
    );
    held_at_the_stop(&failed, unshown, stage, true);
    failed.port_by_hand(stage, true, false);
    failed.stands(stage, &ranges, "behind the held start's return");
    let stands = |failed: &Failed, moment: &str| {
        failed.stands(stage, &ranges, moment);
        let files = files.standing();
        assert_eq!(
            files, stand,
            "{stage:?}: a file of the held start stands no more, by name, length, device and inode, {moment}"
        );
    };
    let first = unshown == Unshown::End;
    turned_back_by_its_mark(&state, &mut failed, stage, stands, first);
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

/// Asserts of a start that the script fails at `stage` under `plant`, in a directory whose mark the start lays, with three files laid beside it in its directory as [`Failed::over`] lays them: the three files written out by hand came to stand, in their order, each with its length; each of them stood at every listing until the bring-up returned; the clear behind it gave each of them back once, by name and length, and nothing else, answered with the count of the three and the sum of their lengths, and left nothing at the pathname of the start's directory and no regular file anywhere below the case's pool; the card's reset stands ahead of the first file given back, written and read back, as [`Failed::reset_stands`] reads it; the start took the six ranges written out by hand and its release gave each of them back once and nothing else, with the arena's one unmap passed, the port given the arena and asked for it back, and the card's reset ahead of the first range given back, each as the ranges' cases read it; no release stage gave memory back while the card could write, each release stage behind the port's stop was entered behind the read-back's end, and the card writes no more, as [`Failed::card_quiet_first`] reads it; the release ran to its end through the port's proven stop, which is what the clear was told, and its report names the stages of the start's log; and the start laid its mark ahead of its first stage and lifted it behind the entry into its last release stage. The card ends its reset late.
fn gives_back_each_file(stage: Stage, plant: Option<Plant>) {
    let state = State::new();
    let process = state.process();
    let lock = process.lock.as_ref().expect("the start holds its lock");
    let files = Files::under(lock);
    process.script.card.late.set(true);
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
    let gave = |entry: &Entry| matches!(entry, Entry::GaveFile(_));
    let first = failed.order.iter().position(gave);
    failed.reset_stands(stage, "file", first, false);
    let release = release_behind(stage);
    failed.staged(stage, &release);
    let (ranges, back) = (failed.took_by_hand(stage, 6), failed.given());
    each_given_back_once(stage, &ranges, &back);
    failed.unmapped(stage);
    failed.port_by_hand(stage, true, true);
    failed.reset_stands(stage, "range", failed.first_given(), false);
    failed.card_quiet_first(stage);
    let cleared = &failed.cleared;
    let whole = matches!(cleared, Some(Ok(Some(took))) if *took == CLEARED);
    assert!(
        whole,
        "{stage:?}: the clear ran to its end and took the three files with their bytes: {cleared:?}"
    );
    let left = files.in_the_pool();
    assert_eq!(
        left,
        [] as [PathBuf; 0],
        "{stage:?}: a file stays in the pool"
    );
    failed.ran_whole(stage);
    failed.marked(stage, &release, true, true);
    assert_eq!(state.mark(), None, "{stage:?}: the mark is lifted");
}

/// Asserts of a start that the script failed at `stage` over a card whose reset is `unshown`: its release entered the stages of what it acquired up to the port's stop and none behind it, in one list of the start's own log; it is held at that stop as unproven, and names as run the stages of that log ahead of the stop; the platform's part of the trace is closed, as [`Failed::closed`] reads it, with no unmap entered; the card's trace holds what keeps the reset from being shown, as [`Failed::reset_unshown`] reads it; a card whose reset never begins or never ends still writes; and under a lock the start laid its mark ahead of its first stage and never lifted it, as [`Failed::marked`] reads it.
fn held_at_the_stop(failed: &Failed, unshown: Unshown, stage: Stage, locked: bool) {
    let release = release_through(stage, ReleaseStage::PortStop);
    failed.staged(stage, &release);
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
    let logged = downs(&failed.log);
    let (stop, ahead) = logged.split_last().expect("the log holds the stop");
    assert_eq!(
        (*stop, &held.ran[..]),
        (ReleaseStage::PortStop, ahead),
        "{stage:?}: the held release names as run the stages that the start's log shows ahead of the stop it is held at, and no other"
    );
    failed.marked(stage, &release, false, locked);
}

/// Asserts of a held start whose mark stands in the directory `state`: the mark stays; and of two further starts, which one scripted process of its own makes in the same child, of the same posture and policy, each with its arena's stage scripted to refuse. The start under the held start's lock is turned back by the mark's name and the reboot's, as [`refusal`] reads it, with no stage called and nothing asked of the platform, so it never comes to its arena's refusal; it asks its process's reservation once and leaves it free, and the mark still stays. The start under the lock of a directory that holds no mark is turned back by no mark and by no reservation kept: it asks the reservation once, enters its arena's stage and ends with that stage's error. The start under the held start's lock runs first, or, with `unmarked_first`, behind the other. `stands` reads what the held start holds behind each of the two starts, and the held start's mark is read once more behind both.
fn turned_back_by_its_mark(
    state: &State,
    failed: &mut Failed,
    stage: Stage,
    stands: impl Fn(&Failed, &str),
    unmarked_first: bool,
) {
    assert_eq!(state.mark(), laid(), "{stage:?}: the mark stays");
    // The directory with no mark is made first, so it outlives the scripted process that comes to hold its lock.
    let unmarked = State::new();
    let mut next = Process::new();
    next.script.physical.set(true);
    let held = failed.process.lock.take();
    let free = OwnerLock::acquire(&unmarked.0);
    let free = Some(free.expect("the case's own directory locks"));
    let refused_at_its_arena = |next: &mut Process| {
        next.start::<()>(Some(Stage::Arena), None, &admitting(), |_, _| {
            panic!("the start reached its body")
        })
    };
    // Each of the two starts, with the count of the reservations its process was asked up to its end.
    let turned_back = |next: &mut Process, asked: usize| {
        let (ended, log) = refused_at_its_arena(next);
        let line = refusal(next, ended, &log);
        let named = line.starts_with("cell-unstopped holds this boot's id");
        let reboot = line.ends_with("reboot the host before the next start");
        assert!(named && reboot, "{stage:?}: {line}");
        assert_eq!(state.mark(), laid(), "{stage:?}: the refused start");
        assert_eq!(
            next.script.reserves.get(),
            asked,
            "{stage:?}: the start that the mark turned back asked its process's reservation once"
        );
    };
    let enters_its_arena = |next: &mut Process, asked: usize| {
        let (ended, log) = refused_at_its_arena(next);
        let entered = (ended.body, log, next.script.reserves.get());
        let refused = (
            Err(planted(Stage::Arena)),
            vec![Step::Up(Stage::Arena)],
            asked,
        );
        assert_eq!(
            entered, refused,
            "{stage:?}: under a directory with no mark, the start of the scripted process asks its reservation once and enters its arena's stage"
        );
    };
    let turned = "behind the start that the mark turned back";
    let entered = "behind the start under a directory with no mark";
    // The lock of the first of the two starts stays held to the end of the case, as the held start's does in its process.
    let _kept = if unmarked_first {
        next.lock = free;
        enters_its_arena(&mut next, 1);
        stands(failed, entered);
        let kept = std::mem::replace(&mut next.lock, held);
        turned_back(&mut next, 2);
        stands(failed, turned);
        kept
    } else {
        next.lock = held;
        turned_back(&mut next, 1);
        stands(failed, turned);
        let kept = std::mem::replace(&mut next.lock, free);
        enters_its_arena(&mut next, 2);
        stands(failed, entered);
        kept
    };
    assert_eq!(
        state.mark(),
        laid(),
        "{stage:?}: the held start's mark, read once more behind both starts"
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

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start on a host without an IOMMU, failed once at each of the fourteen stages from the registration to the burst, took the ranges written out by hand for that stage, each at its address, and its release gave each of them back once, by address and length, and nothing else, with the card's reset written and read back, its begin and its end, behind the card's last activation and the driver's stop and ahead of the first of them, and the card writing no more, as [`gives_back_whole`] reads it. Each stage runs once with no lock and once under the lock of a directory, whose mark the start lays ahead of its first stage and lifts behind the entry into its last release stage. The card of each row ends its reset late: behind the zero write its status reads the reset in progress once more, with each queue address as it stood. The four stages from the port's start on run once more, with no lock, with a whole reset of the card by the case's own hand where the start enters its port's start. At the three stages behind the port's start the card's receive queue is activated behind that reset. At the port's start itself the stage refuses ahead of that activation: that row holds a reset made ahead of the driver's stop, with no activation behind it.
///
/// The case rejects a release that keeps a range it took, as one that ends its run with the arena mapped; one that gives a range back twice or gives back a range the start never took; one that unregisters, unpins or unmaps ahead of the function's reset; one that rests on a reset older than the card's last activation or than the driver's stop; one whose stop returns behind the zero write with the reset's end unread, reads the six queue addresses ahead of the card's word that the reset is over, or reads one queue address twice and another never; one that enters a release stage behind the port's stop, as a pool's, ahead of the read-back's end; one that skips a stage of its sequence, as an arena unmapped past its stage; a registration at another device address than the frame of the arena's page or at another range than the arena; an undo that registers where it owes an unregistration, or unregisters once more; a start that pins or registers another range than the arena and the library's two pages; an activation of the card or a stop of the driver behind the first range given back; a port's start that does not activate the card's receive queue, or that activates it ahead of the case's own reset; a stop of the driver where the start attached no port; a report of the release that names another list of stages than the start's log holds; a step of the start's log (`Up`, `Down` or `Ask`) that is no stage of that list, as an ask of a function's stop; a map of SPDK that answers for the page behind the arena; a mark laid behind the first stage or lifted ahead of the entry into the last release stage; and a row under a lock whose start has no observer of its mark's steps.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_failed_behind_the_library_s_initialization_gives_back_each_range_behind_the_reset() {
    run_in_scratch(WHOLE, CHILD, || {
        let _live = Live::enter();
        assert_eq!(
            TAKEN.map(|(stage, ..)| stage),
            UP[2..],
            "the fourteen stages"
        );
        // Each stage, once with no lock and once under the lock of a directory.
        let each = |stages: &[(Stage, usize, bool, bool)]| {
            for &(stage, count, ..) in stages {
                gives_back_whole(stage, count, None, false, false);
                gives_back_whole(stage, count, None, false, true);
            }
        };
        // The three stages that refuse with no port attached run first. The rows over a card that the case reset ahead of the port's start run next, ahead of the other stages behind the port's attach, so a port's stop that rests on that reset fails at one of them.
        let (unported, ported) = TAKEN.split_at(3);
        assert_eq!(unported[2].0, Stage::PortAttach, "the last with no port");
        each(unported);
        let started = TAKEN
            .iter()
            .filter(|(stage, ..)| place(*stage) >= place(Stage::PortStart));
        let started: Vec<_> = started.collect();
        assert_eq!(started.len(), 4, "the stages from the port's start on");
        for (stage, count, ..) in started {
            gives_back_whole(*stage, *count, None, true, false);
        }
        each(ported);
    });
}

const UNSHOWN: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_whose_reset_is_not_shown_gives_back_no_range_and_keeps_its_mark",
);

/// Record `b-failed-start-gives-back-what-it-took`: over a card whose reset does not begin, over one whose reset begins and does not end, over one that ends its reset and reads ready clear, and over one that ends it with the event queue's high address left, the same start failed at each of the same fourteen stages, under a lock, gives back none of the ranges it took, each of which still stands; its release calls no stage behind the port's stop, is held there as unproven and names as run the stages ahead of that stop; its mark, laid ahead of its first stage, stays and is never lifted; the boot's next start, which a scripted process of its own makes in the same child, of the same posture and policy, is turned back by the mark's name ahead of every stage, with its process's reservation asked once and left free, and leaves each range standing, the port's answers as they were and the held start's ring unended; and the other start of that scripted process, under a directory with no mark, is turned back by no mark and leaves the same, as [`gives_nothing_back_unshown`] reads it. Both starts are given the arena's refusal, which the start that the mark turns back does not reach. The start under the mark runs first, but over the card whose reset does not end, where the start under a directory with no mark runs first. The held start's mark is read once more behind both. Over the first two cards each stage runs once more with no lock, and the release is held alike; the other two cards run under a lock alone. Over a card that leaves each of the other five queue addresses in its turn, the start fails at the registration and at the burst, under a lock, and the release is held alike.
///
/// The case rejects a release that goes on behind a reset it asked and did not read back, to its begin, to its end, to a status of ready alone or to each queue address; one that holds only under a lock, over a card whose reset does not begin or does not end; one that calls a later stage behind the unproven stop and still reports itself held there; a held release that names the stop or a later stage as run; an ask of a function's stop behind the held stop; a start that lifts its mark behind such a release, that lays it behind its first stage, or that admits the next start of its own policy; a next start that ends the ring of pins the held start keeps; one that is turned back for what the process holds and not for the mark, also where that happens once behind a held release, whatever directory the start runs under; one that the mark turns back with no reservation asked by its end; and a start under another directory that removes the held start's mark. Of the reservation the case holds the count behind each start and the free latch behind the start that the mark turned back, and not the order of the mark's reading and the reservation inside one start.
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
            for (stage, count, ..) in TAKEN {
                gives_nothing_back_unshown(unshown, stage, count, None, true);
            }
        }
        // Each other queue address is left once where the start attached no port and once where it attached one.
        for left in &QUEUES[..5] {
            for (stage, count, ..) in [TAKEN[0], TAKEN[13]] {
                gives_nothing_back_unshown(Unshown::Address(*left), stage, count, None, true);
            }
        }
        for unshown in [Unshown::Begin, Unshown::End] {
            for (stage, count, ..) in TAKEN {
                gives_nothing_back_unshown(unshown, stage, count, None, false);
            }
        }
    });
}

const KEPT_RANGES: &str = concat!(
    "native::bringup_tests::given_back::",
    "negative_control_a_release_that_ends_at_its_undo_fails_the_case_at_a_range_not_given_back",
);

/// The control of the ranges given back: under [`Plant::Refuse`] of the undo, the release ends there with every range standing, and the case fails at the first range that was taken and not given back. Under the plant the case's check expects the release's stages up to the refused undo and not the whole release, so the control shows that the accounting of the ranges fails under a release that keeps them, and not that the unchanged case would fail there first.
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
                gives_back_whole(stage, 6, kept, false, false);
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
        for (stage, count, ..) in &TAKEN[..3] {
            fails_at(words, || {
                gives_back_whole(*stage, *count, plant, false, false);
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
        for (stage, count, ..) in &TAKEN[..3] {
            fails_at("given back where no reset is shown", || {
                gives_nothing_back_unshown(Unshown::Begin, *stage, *count, plant, true);
            });
        }
    });
}

const FILES_WHOLE: &str = concat!(
    "native::bringup_tests::given_back::",
    "a_start_failed_with_three_files_laid_beside_it_gives_back_each_file_behind_the_reset",
);

/// Record `b-failed-start-gives-back-what-it-took`: one owner's start on a host without an IOMMU, under a lock, with three files laid beside it in its directory as a start that holds its pages by files takes them, failed once at the first stage behind its registration and once at its last stage: the three files written out by hand came to stand; each of them, by name, length, device and inode, stands at every listing until the start's release has ended; behind that release, which ran to its end through the port's proven stop, the clear takes the three, answers with their count and their bytes, and leaves nothing at the pathname of the start's directory and no regular file anywhere below the case's pool; and the six ranges of that same start are taken and each given back once, behind the reset, as the sweep of the ranges reads them, as [`gives_back_each_file`] reads it.
///
/// The case does not show four things: the files are laid by the case and not by a scripted stage, and no range of the start lies in one; the order between the card's reset and the clear is the case's own; the boolean that the clear is given is the case's own reading of the release's end; and the decision of the owner's program over the release's report, with the line that joins it to the clear, is run by no case here. It rejects a stage of the start or of its release that removes a file of the start's directory or lays one anew under its name; a clear that keeps a file of the start or its directory behind a proven stop, that moves the directory aside within the pool, or that answers with another count or sum; a release that reports its end through the port's stop with the card's reset unwritten or unread; a range given back ahead of that reset; a pool given back while the card could write, or ahead of the read-back's end; and a file in the start's directory that the case did not lay, or one of the three at another length.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_failed_with_three_files_laid_beside_it_gives_back_each_file_behind_the_reset() {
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
    "a_start_with_three_files_laid_beside_it_whose_reset_is_not_shown_gives_back_no_file_and_keeps_its_mark",
);

/// Record `b-failed-start-gives-back-what-it-took`: over a card whose reset does not begin, and over one whose reset begins and does not end, the same start with the same three files laid beside it, failed at the same two stages, ends with its release held at the port's stop as unproven; behind it the clear takes nothing and each of the three files still stands, by name, length, device and inode, with the mark; none of the start's six ranges is given back and each still stands; and the boot's next start is turned back by the mark's name ahead of every stage, behind which, and again behind the start under a directory with no mark, which follows it or, over the card whose reset does not end, runs ahead of it, each file and each range still stands, as [`keeps_each_file_unshown`] reads it.
///
/// The case does not show the four things that the case of the proven stop does not show. It rejects a release that reports its end behind a reset it asked and did not read back, behind which the clear runs; a held release that names the stop or a later stage as run; a clear that takes a file where it is told that the release is held; a start that lifts its mark behind such a release, or that admits the next start; and a next start that sets a file of the held start aside, also where the start behind it puts the file back, or that lays another file under its name.
#[cfg_attr(
    miri,
    ignore = "starts the test executable as a child, which Miri's isolation refuses"
)]
#[test]
fn a_start_with_three_files_laid_beside_it_whose_reset_is_not_shown_gives_back_no_file_and_keeps_its_mark()
 {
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
