//! The sweep interrupts fresh acquisition on shared reach with process exits and power cuts.
//!
//! The shard record names this host owner of a blank active volume at `E = 0`. Each start reads its role from the
//! records and runs that role's sequence through a store handle that logs each request. [`Carried`] keeps the
//! host's local record and its retained refusal across starts, and each of its writes is durable at the call.
//!
//! The sweep ends the process at each store write, before the request and after its commit. It ends the process
//! before and after each host-local write. At each fencing-clock read, the sweep samples which pending device
//! writes reach the media and ends the process. It cuts power at each bring-up round. After each end, the same
//! host starts up to three times over the store, the media, the reservation table and the local records of that
//! instant.
//!
//! The marks:
//!
//! - OPENS: three starts after an end reach no `Live`.
//! - ASKS: a start after an end parks with a flip request.
//! - SERVED: a start that reaches `Live` after a fresh acquisition serves an object.
//! - WROTE: a start that parks with a flip request changes a media byte.
//! - SECOND: a host that reached `Live` ends short of `Live` at its next start.

use super::*;
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::LocalRecords;
use crate::failover::fresh::tests as fresh_fixture;
use crate::failover::identity::Key as ReservationKey;
use crate::failover::poll::Holder;
use crate::failover::record::LocalRecord;
use crate::failover::records::VolumeRecord;
use crate::failover::restart::{Local, LocalSource};
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::host::recover::Role;
use crate::host::serve::loop_tests::{
    FENCE_TICK, ROUND_START, Stopping, WRITE_STOP, staged_start_with,
};
use crate::storage::store::{Item, Outcome, Refusal, Store, Unavailable, Write};

/// The sweep overrides one store write's outcome with this reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    /// `Unknown`, with the write committed where the flag is set.
    Unknown(bool),
    /// `NotCommitted` with the refusal, and no commit.
    Refused(Refusal),
}

thread_local! {
    /// The current start's store requests, host-local writes and fencing-clock reads, in order.
    static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The count of store writes the current start's sequence issued.
    static WRITES: Cell<u64> = const { Cell::new(0) };
    /// The count of store reads the current start's sequence issued.
    static READS: Cell<u64> = const { Cell::new(0) };
    /// The number of the sequence's write that takes the paired reply.
    static REPLY: Cell<Option<(u64, Reply)>> = const { Cell::new(None) };
    /// The number of the sequence's read that returns no value.
    static UNREAD: Cell<Option<u64>> = const { Cell::new(None) };
    /// The hook that runs when a process ends, before the unwind.
    static AT_END: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

fn event(text: String) {
    EVENTS.with(|events| events.borrow_mut().push(text));
}

fn at_end() {
    let hook = AT_END.with(|hook| hook.borrow_mut().take());
    if let Some(mut hook) = hook {
        hook();
    }
}

fn kind(key: &Key) -> String {
    match key {
        Key::Shard(_) => "shard".to_owned(),
        Key::Volume(_) => "volume".to_owned(),
        Key::Page(_, page) => format!("page {page}"),
        Key::Standbys(_) => "standbys".to_owned(),
        Key::Replacement(_) => "receipt".to_owned(),
    }
}

/// The store handle of a start's sequence. It logs each request, fails the read [`UNREAD`] names, gives the write
/// [`REPLY`] names that reply, and passes every other request to a [`Stopping`] handle.
struct Logged(Stopping);

impl Store for Logged {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let at = READS.get();
        READS.set(at + 1);
        event(format!("read {}", kind(key)));
        if UNREAD.get() == Some(at) {
            UNREAD.set(None);
            return Err(Unavailable);
        }
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let at = WRITES.get();
        WRITES.set(at + 1);
        event(format!("write {}", kind(key)));
        match REPLY.get() {
            Some((n, reply)) if n == at => {
                REPLY.set(None);
                match reply {
                    Reply::Unknown(commits) => {
                        if commits {
                            let _ = Store::write(&mut self.0.0, key, write);
                        }
                        Outcome::Unknown
                    }
                    Reply::Refused(refusal) => Outcome::NotCommitted(refusal),
                }
            }
            _ => self.0.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }
}

/// One host's local record and retained refusal.
#[derive(Default, Clone)]
struct Desk {
    record: Option<LocalRecord>,
    retained: bool,
    /// The count of host-local writes of the current start.
    writes: u64,
    /// The write, by number, at which the process ends, and whether that write lands first.
    end: Option<(u64, bool)>,
    /// Whether a retention written before the activation write stays behind a process end.
    forgets: bool,
}

/// A host's local records, shared by the starts that hold a clone.
#[derive(Default, Clone)]
struct Carried(Rc<RefCell<Desk>>);

impl Carried {
    fn copied(&self) -> Self {
        Self(Rc::new(RefCell::new(self.0.borrow().clone())))
    }

    /// Counts one host-local write and applies it. At the write `end` names, the process ends before the write
    /// or after it.
    fn write(&self, name: &'static str, apply: impl FnOnce(&mut Desk)) {
        event(format!("local {name}"));
        let ends = {
            let mut desk = self.0.borrow_mut();
            let at = desk.writes;
            desk.writes += 1;
            match desk.end {
                Some((n, lands)) if n == at => {
                    desk.end = None;
                    if lands {
                        apply(&mut desk);
                    }
                    true
                }
                _ => {
                    apply(&mut desk);
                    false
                }
            }
        };
        if ends {
            at_end();
            panic!("the process ends at a host-local write");
        }
    }
}

impl LocalSource for Carried {
    fn local(&self) -> Result<LocalRecord, Local> {
        let desk = self.0.borrow();
        if desk.retained {
            return Err(Local::Retained);
        }
        desk.record.clone().ok_or(Local::Absent)
    }
}

impl LocalRecords for Carried {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        let (retained, stored) = {
            let desk = self.0.borrow();
            (desk.retained, desk.record.clone())
        };
        if retained {
            return Err(AdmissionError::Retained);
        }
        if let Some(record) = &stored
            && (record.binding().instance != holder.instance.as_str()
                || record.binding().volume != holder.volume.as_str())
        {
            return Err(AdmissionError::Binding);
        }
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        let record = stored.clone().unwrap_or_else(fresh_fixture::local_record);
        if record.pair().key != key {
            return Err(AdmissionError::Key);
        }
        if stored.is_none() {
            let kept = record.clone();
            self.write("persist", move |desk| desk.record = Some(kept));
        }
        Ok(record)
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.write("retain", |desk| desk.retained = !desk.forgets);
        Ok(())
    }

    fn release_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        self.write("release", |desk| desk.retained = false);
        Ok(())
    }
}

impl HoldSource for Carried {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        Ok(false)
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

impl HoldRecords for Carried {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

/// What one host's starts run over. A clone shares each part.
#[derive(Clone)]
struct World {
    store: Shared,
    media: Media,
    registry: Control,
    local: Carried,
}

impl World {
    /// A blank active volume whose shard record names this host owner at `E = 0`.
    fn blank() -> Self {
        Self::blank_of(2, 2)
    }

    /// [`World::blank`] whose shard record holds `pages` coverage pages and whose reservation table reports type
    /// `rtype` with no registrant.
    fn blank_of(pages: u16, rtype: u8) -> Self {
        let volume = VolumeRecord {
            layout: crate::storage::warm_sim::layout(),
            ..fresh_fixture::volume_record()
        };
        let shard = ShardRecord {
            pages: std::num::NonZeroU16::new(pages).unwrap(),
            ..fresh_fixture::shard_record(0)
        };
        Self {
            store: fresh_fixture::store(shard, volume),
            media: crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA),
            registry: registry_of(&Start::Table(Vec::new(), rtype)),
            local: Carried::default(),
        }
    }

    fn copied(&self) -> Self {
        let (entries, rtype) = table_of(&self.registry);
        Self {
            store: copied_store(&self.store),
            media: copied_media(&self.media),
            registry: registry_of(&Start::Table(entries, rtype)),
            local: self.local.copied(),
        }
    }

    fn record(&self) -> ShardRecord {
        stored_record(&self.store)
    }
}

thread_local! {
    /// The count of fencing-clock reads of the current start.
    static TICKS: Cell<u64> = const { Cell::new(0) };
    /// The count of rounds of the current start, and the count when its bring-up reached `Live`.
    static ROUNDS: Cell<u64> = const { Cell::new(0) };
    static BROUGHT: Cell<u64> = const { Cell::new(0) };
    /// The fencing-clock read, by number, at which the process ends, with the seed of its landings.
    static TICK_END: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// The round at which power is cut, with the seed of its landings.
    static ROUND_CUT: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}

/// One start of the host: the role it read, how it ended and what it changed.
#[derive(Clone, Debug, Default)]
struct Started {
    role: String,
    end: String,
    live: bool,
    /// The start parked with a flip request.
    asks: bool,
    /// A `Live` start answered a GET with an object.
    served: bool,
    /// The store commits and whether a media byte changed.
    commits: usize,
    wrote: bool,
    events: Vec<String>,
    /// The sequence's store writes, the fencing-clock reads and the rounds to `Live`.
    writes: u64,
    ticks: u64,
    rounds: u64,
}

impl Started {
    fn line(&self) -> String {
        let wrote = if self.wrote { " media" } else { "" };
        format!("{} {} +{}{wrote}", self.role, self.end, self.commits)
    }
}

/// Replaces each `(g, owner, E)` of a debug text with its `E`.
fn brief(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("Target {") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let close = tail.find('}').map_or(tail.len(), |close| close + 1);
        let attempts = (tail[..close].rsplit("attempts: ").next())
            .unwrap_or("?")
            .trim_end_matches([' ', '}']);
        out.push_str(&format!("E={attempts}"));
        rest = &tail[close..];
    }
    out.push_str(rest);
    out.chars().take(150).collect()
}

/// One start of this host over `world`: the role read, that role's sequence and the bring-up, then a GET of each key.
fn start(world: &World) -> Started {
    EVENTS.with(|events| events.borrow_mut().clear());
    for count in [&WRITES, &READS, &TICKS, &ROUNDS, &BROUGHT] {
        count.set(0);
    }
    world.local.0.borrow_mut().writes = 0;
    let read = crate::host::recover::role(
        &mut crate::storage::store_tests::client(&world.store),
        crate::storage::store_tests::shard(),
        &fresh_fixture::holder(),
    );
    let role = match read {
        Ok(role @ (Role::Fresh | Role::Restart)) => role,
        other => {
            return Started {
                role: format!("{other:?}"),
                end: "no sequence".to_owned(),
                ..Started::default()
            };
        }
    };
    let before = (commits(&world.store), world.media.borrow().clone());
    FENCE_TICK.with(|watch| {
        watch.replace(Some(Box::new(|_, control| {
            let at = TICKS.get();
            TICKS.set(at + 1);
            event("tick".to_owned());
            if let Some((n, seed)) = TICK_END.get()
                && n == at
            {
                TICK_END.set(None);
                let _ = control.cut(seed);
                at_end();
                panic!("the process ends at a fencing-clock read");
            }
        })));
    });
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(|turn, control| {
            ROUNDS.set(turn + 1);
            if let Some((round, seed)) = ROUND_CUT.get()
                && round == turn
            {
                ROUND_CUT.set(None);
                let _ = control.cut(seed);
                at_end();
            }
        })));
    });
    let volume = (world.store.clone(), world.media.clone());
    let through = Logged(Stopping(world.store.clone()));
    let ran = crate::sim::unwind::caught(|| {
        staged_start_with(
            (role, fresh_fixture::own()),
            (volume, world.registry.clone()),
            (through, world.local.clone()),
            |staged| match staged {
                Ok(stage) => {
                    BROUGHT.set(ROUNDS.get());
                    read_keys(stage)
                }
                Err((exit, outcome)) => Opened::Short {
                    exit: format!("{exit:?}"),
                    outcome: format!("{outcome:?}"),
                },
            },
        )
    });
    FENCE_TICK.with(|watch| watch.replace(None));
    ROUND_START.with(|observer| observer.replace(None));
    WRITE_STOP.with(|stop| stop.replace(None));
    let (end, live, asks, served) = match ran {
        Ok(Opened::Live { reason, served, .. }) => {
            let any = served.values().any(|got| *got != Got::Missing);
            (format!("Live {reason}"), true, false, any)
        }
        Ok(Opened::Short { exit, outcome }) => {
            let asks = exit.starts_with("Retire");
            (
                format!("short {} {outcome}", brief(&exit)),
                false,
                asks,
                false,
            )
        }
        Ok(Opened::Panicked(text)) | Err(text) => match text.split_once("the sequence ended ") {
            Some((_, ended)) => {
                let asks = ended.starts_with("Retire");
                (format!("ended {}", brief(ended)), false, asks, false)
            }
            None => (format!("unwound {}", brief(&text)), false, false, false),
        },
    };
    Started {
        role: format!("{role:?}"),
        end,
        live,
        asks,
        served,
        commits: commits(&world.store) - before.0,
        wrote: *world.media.borrow() != before.1,
        events: EVENTS.with(|events| events.borrow().clone()),
        writes: WRITES.get(),
        ticks: TICKS.get(),
        rounds: BROUGHT.get(),
    }
}

/// Where a start's process ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// At the sequence's store write of this number, after its commit where the flag is set.
    Store(u64, bool),
    /// At the host-local write of this number, after the write where the flag is set.
    Local(u64, bool),
    /// At the fencing-clock read of this number, with the seed of the landings.
    Tick(u64, u64),
    /// A power cut at this round, with the seed of the landings.
    Round(u64, u64),
}

/// Runs one start over `world` that ends at `end`. Returns a copy of the world at the end's instant, `None` where
/// the start never reached the end, and the start's own outcome.
fn ended_start(world: &World, end: End) -> (Option<World>, Started) {
    let taken = Rc::new(RefCell::new(None::<World>));
    let (slot, at) = (Rc::clone(&taken), world.clone());
    AT_END.with(|hook| {
        hook.replace(Some(Box::new(move || {
            if slot.borrow().is_none() {
                slot.replace(Some(at.copied()));
            }
        })));
    });
    match end {
        End::Store(n, commits) => WRITE_STOP.with(|stop| {
            stop.replace(Some((n, commits, Box::new(at_end))));
        }),
        End::Local(n, lands) => world.local.0.borrow_mut().end = Some((n, lands)),
        End::Tick(n, seed) => TICK_END.set(Some((n, seed))),
        End::Round(round, seed) => ROUND_CUT.set(Some((round, seed))),
    }
    let started = start(world);
    AT_END.with(|hook| hook.replace(None));
    TICK_END.set(None);
    ROUND_CUT.set(None);
    world.local.0.borrow_mut().end = None;
    (taken.take(), started)
}

/// One end of a start and the starts after it.
#[derive(Clone, Debug)]
struct Row {
    /// The end that cut the first start, `None` for a start that refused by itself.
    end: Option<End>,
    point: String,
    /// Whether the end falls between the retention's write and its release.
    span: bool,
    ends: Vec<String>,
    marks: Vec<String>,
}

impl Row {
    fn line(&self) -> String {
        let span = if self.span { "span" } else { "    " };
        format!(
            "{span} {} -> [{}] {}",
            self.point,
            self.ends.join(" | "),
            self.marks.join("; ")
        )
    }

    fn marked(&self, mark: &str) -> bool {
        self.marks.iter().any(|held| held.starts_with(mark))
    }
}

/// Up to three starts of the host over `world`, then one more after a `Live`.
fn timeline(point: String, span: bool, world: &World) -> Row {
    let (mut ends, mut marks) = (Vec::new(), Vec::new());
    let (mut live, mut asked) = (false, false);
    for _ in 0..3 {
        let started = start(world);
        ends.push(started.line());
        if started.asks && !asked {
            asked = true;
            marks.push("ASKS: a start parked with a flip request".to_owned());
        }
        if started.asks && started.wrote {
            marks.push("WROTE: a start that asked for a flip changed the media".to_owned());
        }
        if started.served {
            marks.push("SERVED: a fresh volume served an object".to_owned());
        }
        if started.live {
            live = true;
            break;
        }
    }
    if live {
        let again = start(world);
        ends.push(again.line());
        if !again.live {
            marks.push("SECOND: the host that served ends short of Live".to_owned());
        }
        if again.served {
            marks.push("SERVED: a fresh volume served an object".to_owned());
        }
    } else {
        marks.push("OPENS: three starts reach no Live".to_owned());
    }
    Row {
        end: None,
        point,
        span,
        ends,
        marks,
    }
}

/// The rows of one sweep and the whole start they cut.
struct Swept {
    whole: Started,
    rows: Vec<Row>,
}

impl Swept {
    fn count(&self, mark: &str) -> usize {
        self.rows.iter().filter(|row| row.marked(mark)).count()
    }
}

/// The position in `events` of the `n`th event that starts with `prefix`.
fn nth(events: &[String], prefix: &str, n: u64) -> usize {
    (events.iter().enumerate())
        .filter(|(_, event)| event.starts_with(prefix))
        .nth(n as usize)
        .map_or(usize::MAX, |(at, _)| at)
}

/// Ends a fresh start over `made` worlds at each store write, host-local write, fencing-clock read and bring-up
/// round, with `seeds` landings at each read and round, and runs the starts after each.
fn sweep(made: impl Fn() -> World, seeds: u64) -> Swept {
    let whole = start(&made());
    if !whole.live {
        return Swept {
            whole,
            rows: Vec::new(),
        };
    }
    let events = &whole.events;
    let retain = nth(events, "local retain", 0);
    let release = nth(events, "local release", 0);
    let inside = |at: usize| retain < at && at < release;
    let locals = events
        .iter()
        .filter(|event| event.starts_with("local"))
        .count() as u64;
    let mut ends = Vec::new();
    for n in 0..whole.writes {
        let at = nth(events, "write", n);
        for commits in [false, true] {
            let form = if commits { "committed" } else { "unsent" };
            let point = format!("store write {n} ({}) {form}", &events[at][6..]);
            ends.push((End::Store(n, commits), point, inside(at)));
        }
    }
    for n in 0..locals {
        let at = nth(events, "local", n);
        for lands in [false, true] {
            let form = if lands { "after" } else { "before" };
            let point = format!("{form} {}", events[at]);
            let span = match lands {
                true => retain <= at && at < release,
                false => retain < at && at <= release,
            };
            ends.push((End::Local(n, lands), point, span));
        }
    }
    for n in 0..whole.ticks {
        let at = nth(events, "tick", n);
        for seed in 1..=seeds {
            let point = format!("fencing read {n} seed {seed}");
            ends.push((End::Tick(n, seed), point, inside(at)));
        }
    }
    for round in 0..whole.rounds {
        for seed in 1..=seeds {
            let point = format!("bring-up round {round} seed {seed}");
            ends.push((End::Round(round, seed), point, false));
        }
    }
    let rows = (ends.into_iter())
        .map(|(end, point, span)| {
            let world = made();
            let (left, started) = ended_start(&world, end);
            match left {
                Some(left) => Row {
                    end: Some(end),
                    ..timeline(point, span, &left)
                },
                None => Row {
                    end: Some(end),
                    point,
                    span,
                    ends: vec![started.line()],
                    marks: vec!["UNREACHED: the start never reached its end".to_owned()],
                },
            }
        })
        .collect();
    Swept { whole, rows }
}

/// A fresh start over `world` whose sequence takes `reply` at its store write `write`, or no value at its store
/// read `read`, and the starts after it. The process lives through the refusal.
fn refused(
    world: &World,
    (write, read): (Option<(u64, Reply)>, Option<u64>),
    (point, span): (String, bool),
) -> Row {
    REPLY.set(write);
    UNREAD.set(read);
    let first = start(world);
    REPLY.set(None);
    UNREAD.set(None);
    let retained = world.local.0.borrow().retained;
    let mut row = timeline(point, span, world);
    row.ends
        .insert(0, format!("{} retained={retained}", first.line()));
    row
}

/// Runs `body` under the present form of the fresh path: the retention is written before the activation write and
/// a restart that finds the reservation unheld resumes nothing.
fn present<R>(body: impl FnOnce() -> R) -> R {
    crate::failover::fresh::PRESENT_FORM.set(true);
    let out = body();
    crate::failover::fresh::PRESENT_FORM.set(false);
    out
}

const UNHELD: &str = "Refused(Restart(Unheld)) Some((Unheld, Hold))";
const RETAINED: &str = "Retire(E=1) Some((Local, Flip))";

/// The sweep's rows whose three starts end unheld, by their points, after checking each row's ends: an end inside
/// the retained span parks with a flip request at each start, an end from the bump's commit to the Acquire parks
/// unheld at each start, and every other end reaches `Live` twice.
fn judged(swept: &Swept) -> Vec<String> {
    for mark in ["SERVED", "WROTE", "SECOND", "UNREACHED"] {
        assert_eq!(swept.count(mark), 0, "{mark}");
    }
    let mut unheld = Vec::new();
    for row in &swept.rows {
        let each = |text: &str| row.ends.iter().all(|end| end.contains(text));
        assert_eq!(row.marked("ASKS"), row.span, "{}", row.line());
        match (row.span, row.marked("OPENS")) {
            (true, dark) => assert!(
                dark && each(RETAINED) && row.ends.len() == 3,
                "{}",
                row.line()
            ),
            (false, true) => {
                assert!(each(UNHELD) && row.ends.len() == 3, "{}", row.line());
                unheld.push(row.point.clone());
            }
            (false, false) => assert!(each("Live") && row.ends.len() == 2, "{}", row.line()),
        }
    }
    unheld
}

const BUMP_TO_ACQUIRE: [&str; 5] = [
    "store write 1 (shard) committed",
    "fencing read 0 seed 1",
    "fencing read 0 seed 2",
    "fencing read 1 seed 1",
    "fencing read 1 seed 2",
];

#[test]
fn control_a_process_end_from_the_bump_to_the_acquire_or_under_the_retention_leaves_no_start_that_opens()
 {
    let swept = present(|| sweep(World::blank, 2));
    assert_eq!(judged(&swept), BUMP_TO_ACQUIRE);
    let counts = (swept.rows.len(), swept.count("OPENS"), swept.count("ASKS"));
    assert_eq!(counts, (46, 21, 16));
    let whole = &swept.whole;
    assert_eq!((whole.writes, whole.ticks, whole.rounds), (5, 7, 8));
    let reserved = table_of(&World::blank().registry);
    assert!(reserved.0.is_empty(), "the blank volume has no registrant");
}

#[test]
fn control_the_retained_span_grows_with_the_page_count() {
    for pages in [2, 8] {
        let swept = present(|| sweep(|| World::blank_of(pages, 0), 2));
        assert_eq!(judged(&swept), BUMP_TO_ACQUIRE, "{pages} pages");
        let span = 2 * (1 + usize::from(pages)) + 2 + 8;
        assert_eq!(swept.count("ASKS"), span, "{pages} pages");
    }
}

#[test]
fn control_the_retained_span_restarts_after_a_refusal_and_asks_for_a_flip_after_a_process_end() {
    present(|| {
        let lost = [
            Reply::Unknown(false),
            Reply::Unknown(true),
            Reply::Refused(Refusal::Unsent),
        ];
        for reply in lost {
            let point = (format!("the Confirm {reply:?}"), true);
            let row = refused(&World::blank(), (Some((2, reply)), None), point);
            assert!(row.marks.is_empty(), "{}", row.line());
            assert!(row.ends[0].contains("Rerun(Unactivated) Some((Confirm, Restart))"));
            assert!(row.ends[0].ends_with("retained=false"), "{}", row.line());
            assert!(row.ends[1].starts_with("Restart Live"), "{}", row.line());
        }
        for commits in [false, true] {
            let (left, _) = ended_start(&World::blank(), End::Store(2, commits));
            let row = timeline("the Confirm".to_owned(), true, &left.unwrap());
            assert!(row.marked("ASKS") && row.marked("OPENS"), "{}", row.line());
            assert!(
                row.ends.iter().all(|end| end.contains(RETAINED)),
                "{}",
                row.line()
            );
        }
    });
}

#[test]
fn control_a_second_process_end_opens_inside_a_restart_and_repeats_the_first_inside_a_fresh_rerun()
{
    present(|| {
        let first = sweep(World::blank, 1);
        let (mut reruns, mut restarts) = (0, 0);
        for cut in first.rows.iter().filter(|row| row.marks.is_empty()) {
            let end = cut.end.unwrap();
            let second = sweep(|| ended_start(&World::blank(), end).0.unwrap(), 1);
            assert!(!second.rows.is_empty(), "{}", cut.line());
            if cut.ends[0].starts_with("Fresh") {
                reruns += 1;
                assert_eq!(
                    second.count("OPENS"),
                    first.count("OPENS"),
                    "{}",
                    cut.line()
                );
                assert_eq!(second.count("ASKS"), first.count("ASKS"), "{}", cut.line());
            } else {
                restarts += 1;
                for row in &second.rows {
                    assert!(row.marks.is_empty(), "{} >> {}", cut.point, row.line());
                }
            }
        }
        assert_eq!((reruns, restarts), (5, 11));
    });
}

#[test]
fn control_a_retention_that_no_start_carries_leaves_the_span_to_the_restart() {
    let forgetful = || {
        let world = World::blank();
        world.local.0.borrow_mut().forgets = true;
        world
    };
    let swept = present(|| sweep(forgetful, 2));
    assert_eq!((swept.count("ASKS"), swept.count("OPENS")), (0, 5));
    for row in swept.rows.iter().filter(|row| row.span) {
        assert!(row.ends[0].starts_with("Restart Live"), "{}", row.line());
    }
}

#[test]
fn a_process_end_at_each_point_of_a_fresh_acquisition_opens_at_the_next_start() {
    for pages in [2, 8] {
        let swept = sweep(|| World::blank_of(pages, 0), 2);
        assert_eq!(
            swept.rows.len(),
            44 + 2 * usize::from(pages) - 6,
            "{pages} pages"
        );
        for row in &swept.rows {
            assert!(row.marks.is_empty(), "{}", row.line());
            assert!(
                row.ends.iter().all(|end| end.contains("Live")),
                "{}",
                row.line()
            );
            assert_eq!(row.ends.len(), 2, "{}", row.line());
        }
        let resumed = (swept.rows.iter())
            .filter(|row| BUMP_TO_ACQUIRE.contains(&row.point.as_str()))
            .filter(|row| row.ends[0].starts_with("Restart Live"))
            .count();
        assert_eq!(resumed, BUMP_TO_ACQUIRE.len(), "{pages} pages");
    }
}

#[test]
fn a_second_process_end_inside_the_next_start_opens_at_the_start_after_it() {
    let first = sweep(World::blank, 1);
    let mut rows = 0;
    for cut in &first.rows {
        let end = cut.end.unwrap();
        let second = sweep(|| ended_start(&World::blank(), end).0.unwrap(), 1);
        assert!(!second.rows.is_empty(), "{}", cut.line());
        for row in &second.rows {
            assert!(row.marks.is_empty(), "{} >> {}", cut.point, row.line());
        }
        rows += second.rows.len();
    }
    assert_eq!(rows, 517, "the second ends");
}

#[test]
fn a_refusal_that_asks_for_the_flip_is_retained_as_it_returns() {
    let asked = Reply::Refused(Refusal::Rejected);
    let point = ("the Confirm rejected".to_owned(), false);
    let row = refused(&World::blank(), (Some((2, asked)), None), point);
    assert!(
        row.ends[0].contains("Retire(E=1) Some((Confirm, Flip))"),
        "{}",
        row.line()
    );
    assert!(row.ends[0].ends_with("retained=true"), "{}", row.line());
    assert!(
        row.ends[1..].iter().all(|end| end.contains(RETAINED)),
        "{}",
        row.line()
    );
    let point = ("the bump unknown".to_owned(), false);
    let row = refused(
        &World::blank(),
        (Some((1, Reply::Unknown(true))), None),
        point,
    );
    assert!(row.ends[0].ends_with("retained=true"), "{}", row.line());
    assert!(
        row.ends[1..].iter().all(|end| end.contains(RETAINED)),
        "{}",
        row.line()
    );
    let point = ("the Confirm unknown".to_owned(), false);
    let row = refused(
        &World::blank(),
        (Some((2, Reply::Unknown(true))), None),
        point,
    );
    assert!(
        row.marks.is_empty() && row.ends[1].starts_with("Restart Live"),
        "{}",
        row.line()
    );
}

#[test]
fn a_restart_that_finds_nobody_holding_a_volume_a_tenure_fenced_resumes_nothing() {
    let world = World::blank();
    assert!(start(&world).live);
    world.registry.borrow_mut().entries.clear();
    let unheld = start(&world);
    assert!(unheld.end.contains(UNHELD), "{}", unheld.line());
    assert!(!unheld.wrote && unheld.commits == 0, "{}", unheld.line());
    let world = World::blank();
    let (left, _) = ended_start(&world, End::Store(1, true));
    let left = left.unwrap();
    let resumed = start(&left);
    assert!(
        resumed.live && left.record().attempts == 2,
        "{}",
        resumed.line()
    );
}
