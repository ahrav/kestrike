//! The probes measure bytes per slot in each mapped table and identify which tables each operation path references.
//!
//! The kernel keeps a referenced bit for each page of a process. A case gives each table's whole pages a mapping entry of their own, clears the bits, removes the pages' cached translations, runs one path, and reads each entry's referenced bytes from the process's mapping list.

use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::outside_probe_tests::{SEED, asked};
use super::outside_whole_disk_tests::{RAISED, mean_bytes, named, number, request, shaped};
use super::owner::{BUDGET, GUARD, HEADROOM, Opened, Storages, open};
use super::owner_tests::Scratch;
use super::sim::Sim;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{IO_UNIT, Maintained, Storage, StorageCharges, WorkBudget};

const PAGE: usize = 4096;

#[derive(Debug, Clone)]
struct Table {
    name: &'static str,
    start: usize,
    len: usize,
}

impl Table {
    /// The first address and the end of the whole pages inside the table; the two are equal for a table under a page.
    fn inner(&self) -> (usize, usize) {
        let first = self.start.next_multiple_of(PAGE);
        let end = (self.start + self.len) / PAGE * PAGE;
        (first, end.max(first))
    }

    fn pages(&self) -> usize {
        let (first, end) = self.inner();
        (end - first) / PAGE
    }
}

/// The tables of `storage`'s control mapping in their order, each ending where the next begins, then the index's shard tables and its readers' scratch.
fn tables(storage: &Storage<TestPlatform>) -> Vec<Table> {
    let inventory = storage.table_inventory().expect("a live pool");
    let mut placed = vec![
        ("gate", inventory.gate.0),
        ("state", inventory.state.0),
        ("extent_root", inventory.extent_root.0),
        ("extent_space", inventory.extent_space.0),
        ("extent_index", inventory.extent_index.0),
        ("records", inventory.records.0),
        ("tails", inventory.tails.0),
        ("free_slots", inventory.free_slots.0),
        ("telemetry", inventory.telemetry.0),
        ("retired", inventory.retired.0),
        ("retired_summary", inventory.retired_summary.0),
        ("waiting", inventory.waiting.0),
        ("parked_slots", inventory.parked_slots.0),
        ("parked_summary", inventory.parked_summary.0),
        ("policy_next", inventory.policy_next.0),
        ("domain", inventory.domain.0),
        ("pending_mark", inventory.pending_mark.0),
        ("positions", inventory.positions.0),
        ("journal_words", inventory.journal_words.0),
        ("keys", inventory.keys.0),
        ("deadlines", inventory.deadlines.0),
        ("lifetimes", inventory.lifetimes.0),
        ("generations", inventory.generations.0),
        ("versions", inventory.versions.0),
        ("steps", inventory.steps.0),
        ("watermarks", inventory.watermarks.0),
        ("block_lists", inventory.block_lists.0),
        ("block_words", inventory.block_words.0),
        ("block_bits", inventory.block_bits.0),
    ];
    placed.sort_by_key(|&(_, offset)| offset);
    let control = &storage.pool.control;
    let base = control.base().as_ptr().addr();
    let mut tables = Vec::new();
    for (at, &(name, offset)) in placed.iter().enumerate() {
        let end = placed.get(at + 1).map_or(control.len(), |&(_, next)| next);
        tables.push(Table {
            name,
            start: base + offset,
            len: end - offset,
        });
    }
    if let Some(index) = &storage.index {
        let start = index.mapping.base().as_ptr().addr();
        let shards = index.geometry.inventory().shard_bytes;
        tables.push(Table {
            name: "index_shards",
            start,
            len: shards,
        });
        tables.push(Table {
            name: "index_scratch",
            start: start + shards,
            len: index.mapping.len() - shards,
        });
    }
    tables
}

struct Entry {
    start: usize,
    end: usize,
    resident: u64,
    referenced: u64,
}

/// Each entry of the process's mapping list with its resident and referenced bytes.
fn entries() -> Vec<Entry> {
    let text = std::fs::read_to_string("/proc/self/smaps").expect("the process's mapping list");
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(first), second) = (words.next(), words.next()) else {
            continue;
        };
        let range = first.split_once('-').and_then(|(start, end)| {
            let start = usize::from_str_radix(start, 16).ok()?;
            Some((start, usize::from_str_radix(end, 16).ok()?))
        });
        if let Some((start, end)) = range {
            entries.push(Entry {
                start,
                end,
                resident: 0,
                referenced: 0,
            });
            continue;
        }
        let bytes = second
            .and_then(|kib| kib.parse::<u64>().ok())
            .map(|kib| kib * 1024);
        match (first, bytes, entries.last_mut()) {
            ("Rss:", Some(bytes), Some(entry)) => entry.resident = bytes,
            ("Referenced:", Some(bytes), Some(entry)) => entry.referenced = bytes,
            _ => {}
        }
    }
    entries
}

fn advise(table: &Table, advice: libc::c_int) {
    let (first, end) = table.inner();
    if end > first {
        // SAFETY: the range is whole pages inside one live mapping of this process, and the advice changes how the kernel dumps or forks them, not their contents.
        let status = unsafe {
            libc::madvise(
                std::ptr::with_exposed_provenance_mut(first),
                end - first,
                advice,
            )
        };
        assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
    }
}

/// Gives each table's whole pages a mapping entry of their own: neighbouring tables take different advice, and the pages between two tables keep the mapping's own.
fn part(tables: &[Table]) {
    let whole = tables.iter().filter(|table| table.pages() > 0);
    for (at, table) in whole.enumerate() {
        let advice = if at % 2 == 0 {
            libc::MADV_DONTDUMP
        } else {
            libc::MADV_DONTFORK
        };
        advise(table, advice);
    }
}

fn join(tables: &[Table]) {
    for table in tables {
        advise(table, libc::MADV_DODUMP);
        advise(table, libc::MADV_DOFORK);
    }
}

/// The tables a get runs without: the case closes their whole pages to every access for a round of hits and misses.
const SEALED: [&str; 9] = [
    "extent_space",
    "extent_index",
    "tails",
    "policy_next",
    "positions",
    "keys",
    "deadlines",
    "lifetimes",
    "steps",
];

fn protect(table: &Table, protection: libc::c_int) {
    let (first, end) = table.inner();
    if end > first {
        let pages = std::ptr::with_exposed_provenance_mut(first);
        // SAFETY: the range is whole pages of one live mapping of this process, no other thread touches the tables while a protection below reading and writing stands, and the caller returns them to reading and writing before the storage's next write.
        let status = unsafe { libc::mprotect(pages, end - first, protection) };
        assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
    }
}

/// Clears the referenced bit of every page of the process. With `flush`, each table's pages then lose their cached translations through a change of protection and its return, so the next access to a page sets its bit again.
fn cleared(tables: &[Table], flush: bool) {
    std::fs::write("/proc/self/clear_refs", "1").expect("the referenced bits clear");
    for table in tables.iter().filter(|_| flush) {
        let (first, end) = table.inner();
        if end == first {
            continue;
        }
        let pages = std::ptr::with_exposed_provenance_mut(first);
        for protection in [libc::PROT_READ, libc::PROT_READ | libc::PROT_WRITE] {
            // SAFETY: the range is whole pages of one live, readable and writable mapping of this process, and no other thread touches the tables between the two calls.
            let status = unsafe { libc::mprotect(pages, end - first, protection) };
            assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
        }
    }
}

/// Each table's resident and referenced bytes, summed over the mapping entries inside its whole pages, which cover them exactly.
fn referenced(tables: &[Table]) -> Vec<(u64, u64)> {
    let entries = entries();
    let read = |table: &Table| {
        let (first, end) = table.inner();
        let inside = (entries.iter()).filter(|entry| entry.start >= first && entry.end <= end);
        let (mut covered, mut resident, mut referenced) = (0, 0, 0);
        for entry in inside {
            covered += entry.end - entry.start;
            resident += entry.resident;
            referenced += entry.referenced;
        }
        assert_eq!(covered, end - first, "{}: its entries", table.name);
        (resident, referenced)
    };
    tables.iter().map(read).collect()
}

const PLANTED: usize = 1024;

/// `Plot` owns the private anonymous mapping shared by the planted tables and unmaps it on drop.
struct Plot {
    base: std::ptr::NonNull<u8>,
    len: usize,
}

impl Plot {
    fn new(pages: usize) -> Plot {
        let len = pages * PAGE;
        // SAFETY: With these flags and a null address hint, the kernel selects an unused address range for the private anonymous mapping.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_ne!(
            base,
            libc::MAP_FAILED,
            "{:?}",
            std::io::Error::last_os_error()
        );
        let base = std::ptr::NonNull::new(base.cast::<u8>()).expect("a mapping");
        Plot { base, len }
    }

    fn start(&self) -> usize {
        self.base.as_ptr().expose_provenance()
    }

    fn table(&self, name: &'static str, page: usize, pages: usize) -> Table {
        assert!((page + pages) * PAGE <= self.len);
        Table {
            name,
            start: self.start() + page * PAGE,
            len: pages * PAGE,
        }
    }

    fn peek(&self, at: usize) -> u8 {
        assert!(at < self.len);
        // SAFETY: the assertion keeps `at` inside the mapping, which lives as long as `self` and whose bytes are initialized.
        unsafe { self.base.as_ptr().add(at).read_volatile() }
    }

    fn poke(&self, at: usize, byte: u8) {
        assert!(at < self.len);
        // SAFETY: the assertion keeps `at` inside the mapping, which lives as long as `self`.
        unsafe { self.base.as_ptr().add(at).write_volatile(byte) }
    }

    /// A successful `/dev/zero` read confirms write access to `page` and sets its first byte to zero.
    fn writable(&self, page: usize) -> bool {
        use std::os::fd::AsRawFd;
        assert!(page * PAGE < self.len);
        let zero = std::fs::File::open("/dev/zero").expect("the zero device");
        // SAFETY: the kernel stores at most one byte at an address inside the live mapping.
        let read = unsafe {
            libc::read(
                zero.as_raw_fd(),
                self.base.as_ptr().add(page * PAGE).cast(),
                1,
            )
        };
        read == 1
    }
}

impl Drop for Plot {
    fn drop(&mut self) {
        // SAFETY: the range is the whole mapping `new` made, and every access to it goes through `&self`.
        let status = unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
        if !std::thread::panicking() {
            assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
        }
    }
}

/// Reads the referenced bytes of three planted tables of `PLANTED` pages: the first read at one page in `every`, in address order or `scattered`, the second written whole, the third left alone. Every page was written before the bits were cleared.
fn planted(flush: bool, every: usize, scattered: bool) -> Vec<(u64, u64)> {
    let plot = Plot::new(3 * PLANTED);
    let names = ["read", "written", "alone"];
    let tables: Vec<Table> = (0..3)
        .map(|at| plot.table(names[at], at * PLANTED, PLANTED))
        .collect();
    for page in 0..3 * PLANTED {
        plot.poke(page * PAGE, 1);
    }
    part(&tables);
    cleared(&tables, flush);
    let mut sum = 0u64;
    let count = PLANTED.div_ceil(every);
    for turn in 0..count {
        let at = if scattered { turn * 389 % count } else { turn };
        let page = at * every;
        sum += u64::from(plot.peek(page * PAGE));
    }
    for page in PLANTED..2 * PLANTED {
        plot.poke(page * PAGE, 2);
    }
    let read = referenced(&tables);
    join(&tables);
    assert_eq!(sum, count as u64);
    read
}

/// After a translation-cache flush, the probe can report more pages as referenced than the program explicitly reads.
#[test]
fn outside_probe_a_referenced_bit_reads_the_tables_a_path_touched() {
    let read = planted(true, 1, false);
    let whole = (PLANTED * PAGE) as u64;
    assert_eq!(read[0], (whole, whole), "the table read whole");
    assert_eq!(read[1], (whole, whole), "the table written whole");
    assert!(
        read[2].1 <= whole / 64,
        "the table left alone: {}",
        read[2].1
    );
}

#[test]
fn outside_probe_prints_the_planted_tables_with_and_without_the_flush() {
    if !asked() {
        return;
    }
    for flush in [true, false] {
        for every in [1, 4, 64] {
            for scattered in [false, true] {
                let read = planted(flush, every, scattered);
                println!(
                    "MEMPLANT flush={flush} every={every} scattered={scattered} pages={PLANTED} read={} written={} alone={}",
                    read[0].1 / PAGE as u64,
                    read[1].1 / PAGE as u64,
                    read[2].1 / PAGE as u64,
                );
            }
        }
    }
}

struct Trace<'t> {
    head: String,
    tables: &'t [Table],
}

impl Trace<'_> {
    fn start(&self) {
        cleared(self.tables, true);
    }

    fn end(&self, path: &str, done: u64) {
        let read = referenced(self.tables);
        for (table, (resident, referenced)) in self.tables.iter().zip(read) {
            let pages = table.pages();
            let share = match pages {
                0 => -1.0,
                pages => referenced as f64 / (pages * PAGE) as f64,
            };
            println!(
                "MEMREF {} path={path} ops={done} table={} bytes={} pages={pages} resident_pages={} referenced_pages={} share={share:.4}",
                self.head,
                table.name,
                table.len,
                resident / PAGE as u64,
                referenced / PAGE as u64,
            );
        }
    }
}

/// The share of `table`'s bytes that are not zero.
fn nonzero(table: &Table) -> f64 {
    if table.len == 0 {
        return -1.0;
    }
    // SAFETY: the table's bytes lie in one live mapping of the storage, every element of it was initialized, and no thread writes them during the read.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::with_exposed_provenance::<u8>(table.start),
            table.len,
        )
    };
    bytes.iter().filter(|&&byte| byte != 0).count() as f64 / table.len as f64
}

thread_local! {
    /// While set, each maintenance step of `one` advances the storage's clock by one tick and has a store stand-in certify the suffix log's durable prefix and reserve its whole region.
    static TURN: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Runs one request to its end and returns its outcome with the victims the maintenance calls of its turns evicted. With `maintained`, one maintenance call runs ahead of the request and one ahead of each poll.
fn one(
    ops: &mut impl Ops,
    storage: &Storage<TestPlatform>,
    id: &mut u64,
    request: Request,
    maintained: bool,
) -> (Outcome, usize) {
    *id += 1;
    let mut evicted = 0;
    let maintain = |evicted: &mut usize| {
        if let Some(turn) = TURN.with(std::cell::Cell::get) {
            TURN.with(|cell| cell.set(Some(turn + 1)));
            storage.platform.ticks(&[Some(turn + 1)]);
            let _ = storage.with_suffix(|log| {
                log.certified(log.durable());
                log.extend(u64::MAX);
            });
        }
        let mut work = WorkBudget::new(1 << 20);
        if maintained && let Ok(Maintained::Open(report)) = storage.maintain(&mut work) {
            *evicted += report.evicted;
        }
    };
    maintain(&mut evicted);
    watch::close();
    let mut ended: Vec<(u64, Outcome)> = Vec::new();
    ended.extend(ops.start(*id, request).map(|outcome| (*id, outcome)));
    watch::close();
    let mut rounds = 0u32;
    while ended.is_empty() {
        rounds += 1;
        assert!(rounds < 65_536, "{request:?}");
        maintain(&mut evicted);
        watch::close();
        ops.poll();
        ops.settle(&mut ended);
        watch::close();
    }
    (ended[0].1, evicted)
}

/// Fills `key` under maintenance, again behind each refusal, and returns the refusals and the victims evicted.
fn pressed(
    ops: &mut impl Ops,
    storage: &Storage<TestPlatform>,
    id: &mut u64,
    (key, classes): (u64, usize),
) -> (u32, usize) {
    let (mut refusals, mut victims) = (0, 0);
    loop {
        let (outcome, evicted) = one(ops, storage, id, request(Op::Fill, key, classes), true);
        victims += evicted;
        match outcome {
            Outcome::Acked => return (refusals, victims),
            Outcome::Refused if refusals < 4096 => {
                refusals += 1;
                if TURN.with(std::cell::Cell::get).is_some() {
                    ops.poll();
                    ops.settle(&mut Vec::new());
                    watch::close();
                }
            }
            other => panic!(
                "fill {key}: {other:?} behind {refusals} refusals, the last by {:?}, log {:?}",
                super::ops::REFUSAL.with(|refusal| refusal.borrow().last().cloned()),
                storage.with_suffix(|log| (
                    log.head(),
                    log.durable(),
                    log.bound(),
                    log.next_seq(),
                    log.pending(),
                    log.idle(),
                    log.recorded()
                ))
            ),
        }
    }
}

fn anatomy(head: &str, tables: &[Table], slots: u64, units: u64) {
    for table in tables {
        println!(
            "MEMTAB {head} table={} bytes={} pages={} per_slot={:.3} per_unit={:.4}",
            table.name,
            table.len,
            table.pages(),
            table.len as f64 / slots as f64,
            table.len as f64 / units as f64,
        );
    }
}

fn shares(head: &str, state: &str, tables: &[Table]) {
    for table in tables {
        println!(
            "MEMFILL {head} state={state} table={} bytes={} nonzero={:.4}",
            table.name,
            table.len,
            nonzero(table)
        );
    }
}

struct Sized {
    classes: Vec<Class>,
    keys: u64,
    fit: u64,
    bytes: u64,
}

/// A span whose payload holds `fit` in a hundred of `keys` objects of `classes`' mean size behind the layout's prefix.
fn sized(name: &str, keys: u64, fit: u64) -> Sized {
    let classes = named(name);
    let layout = shaped(1 << 40, keys, classes.clone(), None)
        .layout()
        .expect("a layout");
    let fit = keys * fit / 100;
    let bytes = layout.units * IO_UNIT as u64 + fit * mean_bytes(&classes) + (64 << 20);
    Sized {
        classes,
        keys,
        fit,
        bytes,
    }
}

/// One population on a simulated span that holds part of it: the case prints each table's bytes, then the referenced pages of each table behind fills on the unfilled pool, gets that hit, gets that miss, an interval with no operation, maintenance calls with nothing due, fills that evict, invalidations, and the clean stop; then, behind a warm open, the same gets and each table's share of bytes that are not zero.
#[test]
fn outside_probe_reads_the_tables_each_path_references() {
    let keys = number("OUTSIDE_MEM_KEYS", 0);
    if !asked() || keys == 0 {
        return;
    }
    let name = std::env::var("OUTSIDE_MEM_CLASSES").unwrap_or_else(|_| "one".to_owned());
    let gets = number("OUTSIDE_MEM_GETS", 1_000_000);
    let Sized {
        classes,
        keys,
        fit,
        bytes,
    } = sized(&name, keys, number("OUTSIDE_MEM_FIT", 75));
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    super::owner::UNBOUNDED.with(|unbounded| unbounded.set(true));
    HEADROOM.with(|headroom| headroom.set(Some((1, 4))));
    let shape = shaped(bytes, keys, classes.clone(), None);
    let (layout, validated, index) = shape.plan(false).expect("a plan");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    let units = (shape.payload(&layout).expect("a payload") / IO_UNIT) as u64;
    let head = format!("keys={keys} classes={name} fit={fit} units={units}");
    println!(
        "MEMCHARGE {head} root={} control={} index={} startup={} bytes={}",
        charges.root, charges.control, charges.index, charges.startup, shape.bytes
    );
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(PAGE));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let storage = tenure.volume().storage();
    let listed = tables(storage);
    anatomy(&head, &listed, keys + 1, units);
    let control = &storage.pool.control;
    println!(
        "MEMMAP {head} control_len={} tables_sum={} index_len={}",
        control.len(),
        listed[..listed.len() - 2]
            .iter()
            .map(|table| table.len)
            .sum::<usize>(),
        listed[listed.len() - 2..]
            .iter()
            .map(|table| table.len)
            .sum::<usize>(),
    );
    part(&listed);
    let trace = Trace {
        head: head.clone(),
        tables: &listed,
    };
    let count = classes.len();
    let load = fit * 9 / 10;
    let mut draws = SplitMix64::new(SEED + 9);
    let mut id = 0u64;
    {
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        trace.start();
        for key in 0..load {
            let (outcome, _) = one(
                &mut ops,
                storage,
                &mut id,
                request(Op::Fill, key, count),
                false,
            );
            assert_eq!(outcome, Outcome::Acked, "fill {key}");
        }
        trace.end("fill", load);
        let slices = number("OUTSIDE_MEM_SLICES", 1);
        for slice in 0..slices {
            trace.start();
            for _ in 0..gets / slices {
                let key = draws.next_u64() % load;
                let (outcome, _) = one(
                    &mut ops,
                    storage,
                    &mut id,
                    request(Op::Get, key, count),
                    false,
                );
                assert_eq!(outcome, Outcome::Hit, "get {key}");
            }
            let path = match slices {
                1 => "hit".to_owned(),
                _ => format!("hit-{slice}"),
            };
            trace.end(&path, gets / slices);
        }
        trace.start();
        for _ in 0..gets {
            let key = (1 << 40) + draws.next_u64() % keys;
            let (outcome, _) = one(
                &mut ops,
                storage,
                &mut id,
                request(Op::Get, key, count),
                false,
            );
            assert_eq!(outcome, Outcome::Miss, "get {key}");
        }
        trace.end("miss", gets);
        let closed: Vec<&Table> = (listed.iter())
            .filter(|table| SEALED.contains(&table.name) && table.pages() > 0)
            .collect();
        for table in &closed {
            protect(table, libc::PROT_NONE);
        }
        for _ in 0..gets {
            let key = draws.next_u64() % load;
            let (outcome, _) = one(
                &mut ops,
                storage,
                &mut id,
                request(Op::Get, key, count),
                false,
            );
            assert_eq!(outcome, Outcome::Hit, "get {key}");
            let key = (1 << 40) + draws.next_u64() % keys;
            let (outcome, _) = one(
                &mut ops,
                storage,
                &mut id,
                request(Op::Get, key, count),
                false,
            );
            assert_eq!(outcome, Outcome::Miss, "get {key}");
        }
        for table in &closed {
            protect(table, libc::PROT_READ | libc::PROT_WRITE);
        }
        println!(
            "MEMSEAL {head} path=get hits={gets} misses={gets} tables={} closed_bytes={} closed_pages={}",
            closed.len(),
            closed.iter().map(|table| table.len).sum::<usize>(),
            closed.iter().map(|table| table.pages()).sum::<usize>(),
        );
        trace.start();
        trace.end("none", 0);
        trace.start();
        for _ in 0..1000 {
            let mut work = WorkBudget::new(1 << 20);
            let maintained = storage.maintain(&mut work);
            assert!(
                matches!(maintained, Ok(Maintained::Open(_))),
                "{maintained:?}"
            );
        }
        trace.end("maintain", 1000);
        let mut next = load;
        let mut victims = 0;
        while victims == 0 {
            assert!(next < 4 * keys, "the pool never evicted");
            victims += pressed(&mut ops, storage, &mut id, (next, count)).1;
            next += 1;
        }
        let evicting = number("OUTSIDE_MEM_EVICTING", keys / 10);
        let (mut refusals, mut victims) = (0u64, 0usize);
        trace.start();
        for key in next..next + evicting {
            let (refused, evicted) = pressed(&mut ops, storage, &mut id, (key, count));
            refusals += u64::from(refused);
            victims += evicted;
        }
        trace.end("fill-evict", evicting);
        println!(
            "MEMRUN {head} path=fill-evict first={next} fills={evicting} refusals={refusals} evicted={victims}"
        );
        let (mut acked, mut other) = (0u64, 0u64);
        trace.start();
        for _ in 0..evicting {
            let key = draws.next_u64() % load;
            let (outcome, _) = one(
                &mut ops,
                storage,
                &mut id,
                request(Op::Invalidate, key, count),
                false,
            );
            match outcome {
                Outcome::Acked => acked += 1,
                _ => other += 1,
            }
        }
        trace.end("invalidate", evicting);
        println!("MEMRUN {head} path=invalidate acked={acked} other={other}");
    }
    shares(&head, "before-stop", &listed);
    trace.start();
    super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
        .unwrap_or_else(|cut| panic!("{}", cut.what));
    trace.end("stop", 1);
    join(&listed);
    drop(storages);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let storage = tenure.volume().storage();
    let listed = tables(storage);
    shares(&head, "warm-open", &listed);
    part(&listed);
    let trace = Trace {
        head,
        tables: &listed,
    };
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let (mut hits, mut misses) = (0u64, 0u64);
    trace.start();
    for _ in 0..gets {
        let key = draws.next_u64() % load;
        match one(
            &mut ops,
            storage,
            &mut id,
            request(Op::Get, key, count),
            false,
        )
        .0
        {
            Outcome::Hit => hits += 1,
            Outcome::Miss => misses += 1,
            other => panic!("get {key}: {other:?}"),
        }
    }
    trace.end("warm-get", gets);
    println!(
        "MEMRUN {} path=warm-get hits={hits} misses={misses}",
        trace.head
    );
    join(&listed);
}

/// The hosts of `OUTSIDE_MEM_HOSTS`, each as `name:disk_bytes:memory_bytes`: a disk and the memory its host holds for it.
fn hosts() -> Vec<(String, u64, u64)> {
    let text = std::env::var("OUTSIDE_MEM_HOSTS").unwrap_or_default();
    let host = |entry: &str| {
        let mut parts = entry.split(':');
        let name = parts.next()?.to_owned();
        let disk = parts.next()?.parse().ok()?;
        Some((name, disk, parts.next()?.parse().ok()?))
    };
    text.split(',')
        .filter(|entry| !entry.is_empty())
        .map(|entry| host(entry).unwrap_or_else(|| panic!("a host: {entry}")))
        .collect()
}

/// The attach charge of `keys` objects of `classes` on a span of `disk` bytes, warm or cold, by the cell's own dry check.
fn attach(disk: u64, keys: u64, classes: &[Class], warm: bool) -> u64 {
    GUARD.with(|guard| guard.set(Some(if warm { RAISED } else { 0 })));
    let shape = shaped(disk, keys, classes.to_vec(), None);
    let charged = super::shape::charged(&shape).unwrap_or_else(|refusal| panic!("{refusal}"));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    charged as u64
}

/// The tables' charge of `keys` objects of `classes` on a span of `disk` bytes, `None` where the cell's plan refuses the population.
fn charge(disk: u64, keys: u64, classes: &[Class]) -> Option<u64> {
    let shape = shaped(disk, keys, classes.to_vec(), None);
    let (_, validated, index) = shape.plan(false).ok()?;
    let charges = StorageCharges::of(&validated, Some(&index)).ok()?;
    charges.total().map(|total| total as u64)
}

/// For each host and each form, the case prints the largest population whose tables and attach charge the host's memory for one disk holds. A form is the present charge less a count of bytes a slot, opened cold or warm. The attach charge is carried in a line through two direct readings and read again directly at the population found.
#[test]
fn outside_probe_prints_the_population_a_hosts_memory_admits() {
    let hosts = hosts();
    if !asked() || hosts.is_empty() {
        return;
    }
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let less: Vec<u64> = std::env::var("OUTSIDE_MEM_LESS")
        .unwrap_or_else(|_| "0".to_owned())
        .split(',')
        .map(|bytes| bytes.parse().expect("bytes a slot"))
        .collect();
    let direct_most = number("OUTSIDE_MEM_DIRECT_MOST", 60_000_000);
    let name = std::env::var("OUTSIDE_MEM_CLASSES").unwrap_or_else(|_| "four".to_owned());
    let classes = named(&name);
    let mean = mean_bytes(&classes);
    for (host, disk, memory) in hosts {
        let (low, high) = (1_000_000u64, 3_000_000u64);
        for warm in [false, true] {
            let (at_low, at_high) = (
                attach(disk, low, &classes, warm),
                attach(disk, high, &classes, warm),
            );
            let slope = (at_high - at_low) as f64 / (high - low) as f64;
            let carried = |keys: u64| at_low as f64 + slope * (keys as f64 - low as f64);
            println!(
                "MEMATTACH host={host} classes={name} disk={disk} warm={warm} at_{low}={at_low} at_{high}={at_high} per_key={slope:.2}"
            );
            for &less in &less {
                let total = |keys: u64| {
                    let tables = charge(disk, keys, &classes)?;
                    Some(tables as f64 - (less * (keys + 1)) as f64 + carried(keys))
                };
                let admits = |keys: u64| total(keys).is_some_and(|total| total <= memory as f64);
                let (mut most, mut past) = (0u64, disk / mean);
                while most < past {
                    let middle = most + (past - most).div_ceil(2);
                    if admits(middle) {
                        most = middle;
                    } else {
                        past = middle - 1;
                    }
                }
                let direct =
                    (most > 0 && most <= direct_most).then(|| attach(disk, most, &classes, warm));
                println!(
                    "MEMHOST host={host} classes={name} disk={disk} memory={memory} warm={warm} less={less} most_keys={most} of_the_disk={:.4} tables={} attach_carried={:.0} attach_direct={direct:?} per_key={:.1}",
                    (most * mean) as f64 / disk as f64,
                    charge(disk, most.max(1), &classes).unwrap_or(0),
                    carried(most),
                    total(most.max(1)).unwrap_or(0.0) / most.max(1) as f64,
                );
            }
        }
    }
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
}

/// The case prints each table's bytes for the cell's plan of `OUTSIDE_MEM_PLAN_KEYS` objects on a span of `OUTSIDE_MEM_PLAN_BYTES` bytes, from a storage built with no device behind it.
#[test]
fn outside_probe_prints_a_plans_tables() {
    let keys = number("OUTSIDE_MEM_PLAN_KEYS", 0);
    if !asked() || keys == 0 {
        return;
    }
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let name = std::env::var("OUTSIDE_MEM_CLASSES").unwrap_or_else(|_| "four".to_owned());
    let classes = named(&name);
    let bytes = number("OUTSIDE_MEM_PLAN_BYTES", 68_719_476_736);
    let shape = shaped(bytes, keys, classes, None);
    let (layout, validated, index) = shape.plan(false).expect("a plan");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    let units = (shape.payload(&layout).expect("a payload") / IO_UNIT) as u64;
    let head = format!("keys={keys} classes={name} bytes={bytes} units={units}");
    println!(
        "MEMCHARGE {head} root={} control={} index={} startup={}",
        charges.root, charges.control, charges.index, charges.startup
    );
    let storage = shape
        .storage(false)
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    anatomy(&head, &tables(&storage), keys + 1, units);
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
}

#[cfg(target_arch = "aarch64")]
mod watch {
    //! Counts the first access of each engine call to a page of the watched tables as a read or a write.
    //!
    //! The watched tables' whole pages refuse every access. The fault handler reads from the fault's syndrome whether the access was a write, opens the one page, and lists it; `close` closes the listed pages again.
    //!
    //! Only the holder's call to `close` reprotects pages opened by the watch. Dropping the watch restores write access to every watched page and reinstates the prior signal action.

    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use super::{PAGE, Table};

    const RANGES: usize = 4;
    const LISTED: usize = 1 << 16;
    /// The offset of the context records in the machine context: the fault address, 31 registers, the stack pointer, the program counter and the state word, rounded up to 16 bytes.
    const RECORDS: usize = 288;
    const RECORDS_LEN: usize = 4096;
    const SYNDROME: u32 = 0x4553_5201;
    const _: () = assert!(size_of::<libc::mcontext_t>() == RECORDS + RECORDS_LEN);

    static STARTS: [AtomicUsize; RANGES] = [const { AtomicUsize::new(0) }; RANGES];
    static ENDS: [AtomicUsize; RANGES] = [const { AtomicUsize::new(0) }; RANGES];
    static READS: AtomicU64 = AtomicU64::new(0);
    static WRITES: AtomicU64 = AtomicU64::new(0);
    static UNREAD: AtomicU64 = AtomicU64::new(0);
    static OPENED: [AtomicUsize; LISTED] = [const { AtomicUsize::new(0) }; LISTED];
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static STANDING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    thread_local! {
        static HOLDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Faults {
        pub(super) reads: u64,
        pub(super) writes: u64,
        /// Faults whose context held no syndrome record.
        pub(super) unread: u64,
    }

    /// Whether the fault behind `context` was a write, from bit 6 of its syndrome; `None` where the context holds no syndrome record.
    ///
    /// # Safety
    ///
    /// `context` is the context the kernel passed a signal handler installed with `SA_SIGINFO`.
    unsafe fn wrote(context: *mut libc::c_void) -> Option<bool> {
        let machine = context.cast::<libc::ucontext_t>();
        // SAFETY: the kernel's context holds a whole machine context, whose records start `RECORDS` bytes in and span `RECORDS_LEN` bytes; each read below stays inside them.
        let records = unsafe {
            (&raw const (*machine).uc_mcontext)
                .cast::<u8>()
                .add(RECORDS)
        };
        let mut at = 0usize;
        while at + 16 <= RECORDS_LEN {
            // SAFETY: as above; `at + 16` lies inside the records.
            let (magic, size) = unsafe {
                (
                    records.add(at).cast::<u32>().read_unaligned(),
                    records.add(at + 4).cast::<u32>().read_unaligned() as usize,
                )
            };
            if magic == SYNDROME {
                // SAFETY: as above.
                let syndrome = unsafe { records.add(at + 8).cast::<u64>().read_unaligned() };
                return Some(syndrome >> 6 & 1 == 1);
            }
            if magic == 0 || size < 8 {
                return None;
            }
            at += size;
        }
        None
    }

    extern "C" fn fault(
        _signal: libc::c_int,
        info: *mut libc::siginfo_t,
        context: *mut libc::c_void,
    ) {
        // SAFETY: the kernel passes a valid record of the fault to a handler installed with `SA_SIGINFO`.
        let address = unsafe { (*info).si_addr() }.addr();
        let watched = (0..RANGES).any(|at| {
            let (start, end) = (
                STARTS[at].load(Ordering::Relaxed),
                ENDS[at].load(Ordering::Relaxed),
            );
            (start..end).contains(&address)
        });
        if !watched {
            // SAFETY: restoring the default action is async-signal-safe; the faulting access runs again and ends the process.
            unsafe { libc::signal(libc::SIGSEGV, libc::SIG_DFL) };
            return;
        }
        // SAFETY: `context` is this handler's own.
        let count = match unsafe { wrote(context) } {
            Some(true) => &WRITES,
            Some(false) => &READS,
            None => &UNREAD,
        };
        count.fetch_add(1, Ordering::Relaxed);
        let page = address / PAGE * PAGE;
        // SAFETY: the page lies inside a watched table of a live mapping, and `mprotect` is async-signal-safe.
        unsafe {
            libc::mprotect(
                std::ptr::with_exposed_provenance_mut(page),
                PAGE,
                libc::PROT_READ | libc::PROT_WRITE,
            );
        }
        let at = COUNT.fetch_add(1, Ordering::Relaxed);
        if at < LISTED {
            OPENED[at].store(page, Ordering::Relaxed);
        }
    }

    /// Only the holder's call to `close` drains the list and reprotects the pages the handler opened since `start` or the holder's previous call.
    pub(super) fn close() {
        if !HOLDS.with(std::cell::Cell::get) {
            return;
        }
        let count = COUNT.swap(0, Ordering::Relaxed);
        assert!(count <= LISTED, "one engine call opened {count} pages");
        for listed in &OPENED[..count] {
            let page = std::ptr::with_exposed_provenance_mut(listed.load(Ordering::Relaxed));
            // SAFETY: the handler listed a whole page of a watched table, which stays mapped while the watch stands.
            let status = unsafe { libc::mprotect(page, PAGE, libc::PROT_NONE) };
            assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
        }
    }

    pub(super) struct Watch {
        before: libc::sigaction,
        ranges: Vec<(usize, usize)>,
        _standing: std::sync::MutexGuard<'static, ()>,
    }

    /// Whether the process's `SIGSEGV` action is the watch's handler while no watch stands.
    pub(super) fn left_installed() -> bool {
        let _standing = STANDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: a zeroed `sigaction` is a valid value of the plain C record, and a null new action makes the call a read.
        let now = unsafe {
            let mut now: libc::sigaction = std::mem::zeroed();
            let status = libc::sigaction(libc::SIGSEGV, std::ptr::null(), &raw mut now);
            assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
            now
        };
        now.sa_sigaction == fault as *const () as usize
    }

    /// Closes the whole pages of `tables` and installs the handler. One watch stands at a time in a process; a second waits for the first to end.
    pub(super) fn start(tables: &[&Table]) -> Watch {
        assert!(tables.len() <= RANGES);
        let standing = STANDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for count in [&READS, &WRITES, &UNREAD] {
            count.store(0, Ordering::Relaxed);
        }
        COUNT.store(0, Ordering::Relaxed);
        // SAFETY: a zeroed `sigaction` is a valid value of the plain C record, and the calls below fill and install it.
        let (mut action, mut before): (libc::sigaction, libc::sigaction) =
            unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        action.sa_sigaction = fault as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO;
        // SAFETY: both records are valid for the calls, and the handler touches only atomics and one async-signal-safe call.
        let status = unsafe {
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(libc::SIGSEGV, &raw const action, &raw mut before)
        };
        assert_eq!(status, 0, "{:?}", std::io::Error::last_os_error());
        let mut watch = Watch {
            before,
            ranges: Vec::with_capacity(RANGES),
            _standing: standing,
        };
        HOLDS.with(|holds| holds.set(true));
        for (at, table) in tables.iter().enumerate() {
            let (first, end) = table.inner();
            STARTS[at].store(first, Ordering::Relaxed);
            ENDS[at].store(end, Ordering::Relaxed);
            watch.ranges.push((first, end));
            super::protect(table, libc::PROT_NONE);
        }
        watch
    }

    impl Watch {
        /// `end` samples the counters before `Watch::drop` restores table access and the previous signal action.
        pub(super) fn end(self) -> Faults {
            Faults {
                reads: READS.load(Ordering::Relaxed),
                writes: WRITES.load(Ordering::Relaxed),
                unread: UNREAD.load(Ordering::Relaxed),
            }
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            HOLDS.with(|holds| holds.set(false));
            let mut failed = None;
            for &(first, end) in &self.ranges {
                if end == first {
                    continue;
                }
                let pages = std::ptr::with_exposed_provenance_mut(first);
                // SAFETY: the range is whole pages of a table the caller of `start` keeps mapped while the watch stands.
                let status = unsafe {
                    libc::mprotect(pages, end - first, libc::PROT_READ | libc::PROT_WRITE)
                };
                if status != 0 {
                    failed = Some(std::io::Error::last_os_error());
                }
            }
            for at in 0..RANGES {
                STARTS[at].store(0, Ordering::Relaxed);
                ENDS[at].store(0, Ordering::Relaxed);
            }
            COUNT.store(0, Ordering::Relaxed);
            // SAFETY: `before` is the record the install returned.
            let status = unsafe {
                libc::sigaction(libc::SIGSEGV, &raw const self.before, std::ptr::null_mut())
            };
            if status != 0 {
                failed = Some(std::io::Error::last_os_error());
            }
            if !std::thread::panicking() {
                assert!(failed.is_none(), "{failed:?}");
            }
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
mod unwatched {
    pub(super) fn close() {}
}

#[cfg(not(target_arch = "aarch64"))]
use unwatched as watch;

#[cfg(target_arch = "aarch64")]
mod serving {
    use super::super::ops::JOURNALED;
    use super::super::owner::DELTA;
    use super::*;
    use crate::failover::records::Suffix;
    use crate::storage::recovery::suffix::SuffixLimits;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct Served {
        hits: u64,
        misses: u64,
        fills: u64,
        refusals: u64,
        evicted: u64,
        invalidated: u64,
        reads: usize,
        writes: usize,
    }

    /// The tables that hold a slot's full key and portable pair.
    const NAMING: [&str; 3] = ["keys", "deadlines", "lifetimes"];

    #[derive(Debug)]
    pub(super) struct Run {
        pub(super) served: Served,
        pub(super) serving: Option<watch::Faults>,
        pub(super) stopping: Option<watch::Faults>,
        pub(super) watched_bytes: usize,
        /// The suffix log's head, durable end and bound in blocks, and its next record's sequence number.
        pub(super) log: Option<(u64, u64, u64, u64)>,
    }

    /// The span holds only part of the key population. After the initial fills, the workload issues `requests` gets under maintenance over a key range twice the initial load, fills each miss, and invalidates once per 16 gets. With `watched`, each engine call counts its first access to each watched full-key or portable-pair page as a read or write, then restores page protection. A separate watch measures clean stop. With `journal = Some(blocks)`, the layout reserves `blocks` delta blocks, and the harness certifies the suffix log's durable prefix before each initial fill and each get.
    pub(super) fn served(
        name: &str,
        keys: u64,
        requests: u64,
        watched: bool,
        journal: Option<u64>,
    ) -> Run {
        DELTA.with(|delta| delta.set(journal));
        let Sized {
            classes,
            keys,
            fit,
            bytes,
        } = sized(name, keys, 75);
        BUDGET.with(|budget| budget.set(Some(RAISED)));
        GUARD.with(|guard| guard.set(Some(RAISED)));
        HEADROOM.with(|headroom| headroom.set(Some((1, 4))));
        let shape = shaped(bytes, keys, classes.clone(), None);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(PAGE));
        let mut rig = Sim::shaped(&arena, &shape);
        rig.budget = RAISED;
        super::super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        assert_eq!(record.open, Opened::Cold, "{record:?}");
        let control = rig.control().cloned().expect("an attached disk");
        let storage = tenure.volume().storage();
        if let Some(blocks) = journal {
            let layout = shape.admitted().expect("an admitted layout");
            let limits = SuffixLimits {
                flush_ns: number("OUTSIDE_MEM_JOURNAL_FLUSH", 16),
                queue_blocks: 8,
                oldest_ns: 1 << 40,
                uncertified: 64,
            };
            let opened = storage.with_suffix_attached(|log, attached| {
                let (write, pair) = attached.expect("an attached tenure");
                log.seals(write);
                let (shard, session) = pair.expect("an attached pair");
                let own = Suffix {
                    session,
                    start: 0,
                    certified: 0,
                    end: blocks,
                };
                let identity = (crate::storage::Crc32c::detect(), shard);
                log.open(identity, (limits, &layout), own, 0)
            });
            assert_eq!(opened.ok(), Some(true), "the suffix log opens");
            JOURNALED.with(|journaled| journaled.set(true));
            TURN.with(|turn| turn.set(Some(0)));
        }
        let listed = tables(storage);
        let naming: Vec<&Table> = (listed.iter())
            .filter(|table| NAMING.contains(&table.name) && table.pages() > 0)
            .collect();
        let watch = watched.then(|| watch::start(&naming));
        let count = classes.len();
        let load = fit * 9 / 10;
        let mut draws = SplitMix64::new(SEED + 9);
        let mut id = 0u64;
        let mut served = Served {
            hits: 0,
            misses: 0,
            fills: 0,
            refusals: 0,
            evicted: 0,
            invalidated: 0,
            reads: 0,
            writes: 0,
        };
        {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            for key in 0..load {
                let asked = request(Op::Fill, key, count);
                let (outcome, _) = one(&mut ops, storage, &mut id, asked, false);
                assert_eq!(outcome, Outcome::Acked, "fill {key}");
            }
            for turn in 0..requests {
                let key = draws.next_u64() % (2 * load);
                let asked = request(Op::Get, key, count);
                let (outcome, evicted) = one(&mut ops, storage, &mut id, asked, true);
                served.evicted += evicted as u64;
                match outcome {
                    Outcome::Hit => served.hits += 1,
                    Outcome::Miss => {
                        served.misses += 1;
                        let (refusals, evicted) = pressed(&mut ops, storage, &mut id, (key, count));
                        served.fills += 1;
                        served.refusals += u64::from(refusals);
                        served.evicted += evicted as u64;
                    }
                    other => panic!("get {key}: {other:?}"),
                }
                if turn % 16 == 15 {
                    let key = draws.next_u64() % (2 * load);
                    let asked = request(Op::Invalidate, key, count);
                    let (outcome, _) = one(&mut ops, storage, &mut id, asked, false);
                    assert_eq!(outcome, Outcome::Acked, "invalidate {key}");
                    served.invalidated += 1;
                }
            }
        }
        served.reads = control.accepted(crate::storage::Operation::Read);
        served.writes = control.accepted(crate::storage::Operation::Write);
        let serving = watch.map(watch::Watch::end);
        let watched_bytes = naming.iter().map(|table| table.len).sum();
        let reset = || {
            HEADROOM.with(|headroom| headroom.set(None));
            BUDGET.with(|budget| budget.set(None));
            GUARD.with(|guard| guard.set(None));
        };
        if journal.is_some() {
            let log =
                storage.with_suffix(|log| (log.head(), log.durable(), log.bound(), log.next_seq()));
            JOURNALED.with(|journaled| journaled.set(false));
            TURN.with(|turn| turn.set(None));
            DELTA.with(|delta| delta.set(None));
            reset();
            return Run {
                served,
                serving,
                stopping: None,
                watched_bytes,
                log: log.ok(),
            };
        }
        let watch = watched.then(|| watch::start(&naming));
        let mut stepped = || {
            watch::close();
            Ok(())
        };
        super::super::owner::clean_stop(&mut rig, tenure, &mut stepped)
            .unwrap_or_else(|cut| panic!("{}", cut.what));
        let stopping = watch.map(watch::Watch::end);
        reset();
        Run {
            served,
            serving,
            stopping,
            watched_bytes,
            log: None,
        }
    }

    /// A watch over a planted table counts a read of a closed page as a read, a write as a write, and nothing for a second access to a page the same call opened.
    #[test]
    fn outside_probe_a_watch_counts_a_read_and_a_write_of_a_closed_page() {
        let plot = Plot::new(8);
        let table = plot.table("planted", 0, 8);
        let watch = watch::start(&[&table]);
        let mut sum = u64::from(plot.peek(3 * PAGE));
        plot.poke(5 * PAGE, 7);
        sum += u64::from(plot.peek(5 * PAGE));
        watch::close();
        sum += u64::from(plot.peek(5 * PAGE + 1));
        let faults = watch.end();
        assert_eq!(sum, 7);
        assert_eq!((faults.reads, faults.writes, faults.unread), (2, 1, 0));
    }

    /// Only the watch holder's `watch::close()` reprotects the page it opened. The holder's next read then faults again. `watch.end()` restores write access to every table page.
    #[test]
    fn outside_probe_a_closing_call_on_a_thread_that_holds_no_watch_closes_no_page_of_a_standing_one()
     {
        let plot = Plot::new(8);
        let table = plot.table("planted", 0, 8);
        let watch = watch::start(&[&table]);
        let mut sum = u64::from(plot.peek(3 * PAGE));
        std::thread::scope(|scope| {
            let other = scope.spawn(watch::close);
            other.join().expect("the other thread's call returns");
        });
        sum += u64::from(plot.peek(3 * PAGE + 1));
        watch::close();
        sum += u64::from(plot.peek(3 * PAGE + 2));
        let faults = watch.end();
        assert_eq!(sum, 0);
        assert_eq!((faults.reads, faults.writes, faults.unread), (2, 0, 0));
        assert!((0..8).all(|page| plot.writable(page)));
    }

    /// Dropping the watch during unwinding restores the prior signal action and write access to every table page. A new watch on the same table counts one read fault on the previously opened page and one write fault after `watch::close()`.
    #[test]
    fn outside_probe_a_watch_that_a_panic_ends_opens_its_pages_and_restores_the_signal_action() {
        let plot = Plot::new(8);
        let table = plot.table("planted", 0, 8);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _watch = watch::start(&[&table]);
            let _ = plot.peek(2 * PAGE);
            std::panic::resume_unwind(Box::new("planted"));
        }));
        assert!(ended.is_err());
        assert!((0..8).all(|page| plot.writable(page)));
        assert!(!watch::left_installed());
        let watch = watch::start(&[&table]);
        assert!(!plot.writable(2));
        let _ = plot.peek(2 * PAGE);
        watch::close();
        plot.poke(2 * PAGE, 1);
        let faults = watch.end();
        assert_eq!((faults.reads, faults.writes, faults.unread), (1, 1, 0));
    }

    /// Over a load, gets with each miss filled, evictions and invalidations, no engine call's first access to a page of the full keys or the portable pairs is a read, and the counts equal those of the same run with no watch. The clean stop behind them reads those pages.
    #[test]
    fn outside_probe_the_serving_paths_write_the_full_key_and_the_portable_pair_and_do_not_read_them()
     {
        let open = served("one", 40_000, 60_000, false, None);
        let watched = served("one", 40_000, 60_000, true, None);
        let faults = watched.serving.expect("a serving watch");
        let stopping = watched.stopping.expect("a stopping watch");
        let (open, bytes) = (open.served, watched.watched_bytes);
        assert_eq!(open, watched.served);
        assert!(open.hits > 10_000 && open.evicted > 1_000, "{open:?}");
        assert!(bytes >= 44 * 40_000, "{bytes}");
        assert_eq!((faults.reads, faults.unread), (0, 0), "{faults:?}");
        assert!(faults.writes > open.fills, "{faults:?}");
        assert!(stopping.reads > 0 && stopping.unread == 0, "{stopping:?}");
    }

    /// With suffix logging enabled, the watched and unwatched runs report identical `Served` counters and log record counts.
    #[test]
    fn outside_probe_with_the_suffix_log_recording_a_removal_reads_the_full_key() {
        let open = served("one", 80_000, 80_000, false, Some(1 << 17));
        let watched = served("one", 80_000, 80_000, true, Some(1 << 17));
        let faults = watched.serving.expect("a serving watch");
        assert_eq!(open.served, watched.served);
        let (_, _, _, records) = watched.log.expect("the suffix log's state");
        assert_eq!(open.log.map(|log| log.3), Some(records));
        let served = watched.served;
        let removes = records - (80_000 * 75 / 100 * 9 / 10 + served.fills);
        assert!(
            served.evicted > 1_000 && removes >= served.evicted,
            "{removes} {served:?}"
        );
        assert!(
            faults.reads.abs_diff(removes) <= removes / 16,
            "{removes} {faults:?}"
        );
        assert_eq!(faults.unread, 0, "{faults:?}");
    }

    #[test]
    fn outside_probe_prints_the_serving_paths_with_the_naming_tables_watched() {
        let keys = number("OUTSIDE_MEM_SERVED_KEYS", 0);
        if !asked() || keys == 0 {
            return;
        }
        let name = std::env::var("OUTSIDE_MEM_CLASSES").unwrap_or_else(|_| "one".to_owned());
        let requests = number("OUTSIDE_MEM_SERVED_REQUESTS", 1_000_000);
        let blocks = number("OUTSIDE_MEM_JOURNAL_BLOCKS", 0);
        let journal = (blocks > 0).then_some(blocks);
        for watched in [false, true, false, true] {
            let Run {
                served,
                serving,
                stopping,
                watched_bytes,
                log,
            } = served(&name, keys, requests, watched, journal);
            println!(
                "MEMSERVED keys={keys} classes={name} requests={requests} watched={watched} journal={journal:?} watched_bytes={watched_bytes} {served:?} serving={serving:?} stopping={stopping:?} log={log:?}"
            );
        }
    }
}

/// Loads a pool and runs `gets` hits and as many misses with the whole pages of the `SEALED` tables closed to every access. Returns the closed bytes and the control mapping's length.
fn sealed_gets(name: &str, keys: u64, gets: u64) -> (usize, usize) {
    let Sized {
        classes,
        keys,
        fit,
        bytes,
    } = sized(name, keys, 75);
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let shape = shaped(bytes, keys, classes.clone(), None);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(PAGE));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let storage = tenure.volume().storage();
    let listed = tables(storage);
    let closed: Vec<&Table> = (listed.iter())
        .filter(|table| SEALED.contains(&table.name) && table.pages() > 0)
        .collect();
    let count = classes.len();
    let load = fit * 9 / 10;
    let mut draws = SplitMix64::new(SEED + 9);
    let mut id = 0u64;
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    for key in 0..load {
        let (outcome, _) = one(
            &mut ops,
            storage,
            &mut id,
            request(Op::Fill, key, count),
            false,
        );
        assert_eq!(outcome, Outcome::Acked, "fill {key}");
    }
    for table in &closed {
        protect(table, libc::PROT_NONE);
    }
    for _ in 0..gets {
        let key = draws.next_u64() % load;
        let (outcome, _) = one(
            &mut ops,
            storage,
            &mut id,
            request(Op::Get, key, count),
            false,
        );
        assert_eq!(outcome, Outcome::Hit, "get {key}");
        let key = (1 << 40) + draws.next_u64() % keys;
        let (outcome, _) = one(
            &mut ops,
            storage,
            &mut id,
            request(Op::Get, key, count),
            false,
        );
        assert_eq!(outcome, Outcome::Miss, "get {key}");
    }
    for table in &closed {
        protect(table, libc::PROT_READ | libc::PROT_WRITE);
    }
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
    let bytes = closed.iter().map(|table| table.len).sum();
    (bytes, storage.pool.control.len())
}

/// Gets that hit and gets that miss complete with over half of the control mapping's bytes closed: the full keys, the portable pairs, the insert steps, the position words, the policy links, the tails and the extent allocator's tables.
#[test]
fn outside_probe_gets_run_with_over_half_of_the_control_mapping_closed() {
    let (closed, control) = sealed_gets("one", 40_000, 20_000);
    assert!(2 * closed > control, "{closed} of {control}");
}
