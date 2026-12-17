//! Process ends and power cuts inside the standby's takeover of the shared volume.
//!
//! Host A serves the warm fixture volume whose record names C standby, and is cut at a round. Behind the cut C
//! reads its role and runs the standby's wait with one witness. The sweep ends the takeover's process at each of
//! its store writes, ahead of the write and behind its commit, at each of its reservation commands, ahead of the
//! command and behind its execution, and at each reading of its fencing clock, where every device command that
//! waits is dropped. It cuts the first bring-up behind the takeover at each round. With the process alive it gives
//! each store write a lost reply or a refusal, fails each store read, and fails each reservation command with a
//! device status. The same ends are laid on A's own restart ahead of a takeover. Behind each end the hosts start
//! over copies of the store, the media and the reservation table of that instant:
//!
//! - the successor's order: C starts up to three times in the role it reads, A's restart follows, C starts again;
//! - the predecessor's order: A starts first, then the host the record names;
//! - the lost successor's order, where the record names C: a writer outside the hosts names A standby, A starts
//!   up to three times, and C's restart follows.
//!
//! The oracle is the ledger of the mutations A acknowledged ahead of its cut. The marks:
//!
//! - OPENS: three starts of the host that an order expects to serve reach no `Live`.
//! - ASKS: a start exits with a flip request.
//! - PREFIX, DURABLE, BYTES, COVERED: the marks of the power-cut sweep, for each host that reaches `Live`.
//! - ONE, WROTE: a host the record does not name reaches `Live`, commits a store write or changes a media byte.
//! - SECOND: a host that served ends short of `Live`, or serves another set, at its next start.

use super::*;
use crate::failover::detect::host::Revalidated;
use crate::host::fencer_tests::commands;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::{FENCE_TICK, Stopping, staged_host_with};
use crate::storage::gate_fixture::COMMAND_STOP;
use crate::storage::store::{Item, Outcome, Refusal, Store, Unavailable, Write};

/// The reply the sweep gives one store write of a sequence whose process stays alive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    /// `Unknown`, with the write committed where the flag is set.
    Unknown(bool),
    /// `NotCommitted` with the refusal, and no commit.
    Refused(Refusal),
}

thread_local! {
    /// The current start's store requests and fencing-clock reads, in order.
    static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The store writes the current start's sequence issued.
    static WRITES: Cell<u64> = const { Cell::new(0) };
    /// The store reads the current start's sequence issued, and the read, by number, that returns no value.
    static READS: Cell<u64> = const { Cell::new(0) };
    static UNREAD: Cell<Option<u64>> = const { Cell::new(None) };
    /// The fencing-clock reads of the current start.
    static TICKS: Cell<u64> = const { Cell::new(0) };
    /// The rounds of the current start, and the count at its `Live`.
    static ROUNDS: Cell<u64> = const { Cell::new(0) };
    static BROUGHT: Cell<Option<u64>> = const { Cell::new(None) };
    /// The reservation commands the device had taken when the current start's first round began.
    static SEQUENCE: Cell<Option<usize>> = const { Cell::new(None) };
    /// The sequence's write, by number, that takes the paired reply.
    static REPLY: Cell<Option<(u64, Reply)>> = const { Cell::new(None) };
    /// The fencing-clock read, by number, at which the process ends, with the seed of its landings.
    static TICK_END: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// The round at which power is cut, with the seed of its landings.
    static ROUND_CUT: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// The hook that runs at a process end, ahead of the unwind.
    static AT_END: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
    /// Whether C's row is taken out of each reservation table a cut leaves, so its takeover registers.
    static UNREGISTERED: Cell<bool> = const { Cell::new(false) };
    /// Whether A's row is taken out of each reservation table a cut leaves, and whether the table then reports
    /// reservation type 0: the table of a device that ends a lost host's registration.
    static GONE: Cell<Option<bool>> = const { Cell::new(None) };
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
/// [`REPLY`] names that reply and passes every other request to a [`Stopping`] handle.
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

/// One start of a host: the role it read, how it ended and what it changed.
#[derive(Clone, Debug, Default)]
struct Began {
    role: String,
    end: String,
    /// The start exited with a flip request.
    asks: bool,
    /// The answers of a start that reached `Live` to a GET of each key.
    served: Option<BTreeMap<u8, Got>>,
    /// The store commits of the start, and whether a media byte or the reservation table changed.
    commits: usize,
    wrote: bool,
    moved: bool,
    /// The reservation commands the start's device took, in order.
    commands: Vec<&'static str>,
    events: Vec<String>,
    /// The reservation commands the device took ahead of the bring-up.
    sequence: u64,
    /// The sequence's store writes and reads, its fencing-clock reads and the rounds to `Live`.
    writes: u64,
    reads: u64,
    ticks: u64,
    rounds: Option<u64>,
}

impl Began {
    fn line(&self) -> String {
        let wrote = if self.wrote { " media" } else { "" };
        let sequence = (self.sequence as usize).min(self.commands.len());
        format!(
            "{} {} +{}{wrote} [{}] +{}",
            self.role,
            brief(&self.end),
            self.commits,
            self.commands[..sequence].join(" "),
            self.commands.len() - sequence
        )
    }
}

/// `text` with each `(g, owner, E)` replaced by its `E`, cut to 120 characters.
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
    out.chars().take(120).collect()
}

fn identity_of(standby: bool) -> Identity {
    match standby {
        true => Identity::standby(),
        false => Identity::owner(),
    }
}

/// One start of A, or of C where `standby`, over `world`. The host reads its role: an owner runs the same-host
/// restart, and a named standby runs its wait with a witness of the record's `(g, owner, E)`. Under `forced` a host
/// of another role runs the restart sequence, as a process that read its role earlier.
fn begin(standby: bool, world: &World, forced: bool) -> Began {
    EVENTS.with(|events| events.borrow_mut().clear());
    for count in [&WRITES, &READS, &TICKS, &ROUNDS] {
        count.set(0);
    }
    BROUGHT.set(None);
    SEQUENCE.set(None);
    let identity = identity_of(standby);
    let holder = crate::failover::takeover::tests::holder_of(identity.host);
    let read = crate::host::recover::role(
        &mut crate::storage::store_tests::client(&world.store),
        shard(),
        &holder,
    );
    let (role, witness) = match read {
        Ok(Role::Restart) => ("Restart".to_owned(), None),
        Ok(Role::Standby { target }) if !forced => {
            let witness = Revalidated {
                shard: shard(),
                target,
                until_us: u64::MAX,
            };
            ("Standby".to_owned(), Some(witness))
        }
        Ok(other) if forced => (
            format!("forced over {}", brief(&format!("{other:?}"))),
            None,
        ),
        other => {
            return Began {
                role: brief(&format!("{other:?}")),
                end: "waits".to_owned(),
                ..Began::default()
            };
        }
    };
    let before = (world.state(), commands(&world.registry).len());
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
        let table = world.registry.clone();
        observer.replace(Some(Box::new(move |turn, control| {
            ROUNDS.set(turn + 1);
            if SEQUENCE.get().is_none() {
                SEQUENCE.set(Some(commands(&table).len()));
            }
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
    let registry = world.registry.clone();
    let through = Logged(Stopping(world.store.clone()));
    let ran =
        crate::sim::unwind::caught(|| {
            replaying(|| {
                staged_host_with((identity, witness), (volume, registry), through, |staged| {
                    match staged {
                        Ok(stage) => {
                            BROUGHT.set(Some(ROUNDS.get()));
                            read_keys(stage)
                        }
                        Err((exit, outcome)) => Opened::Short {
                            exit: format!("{exit:?}"),
                            outcome: format!("{outcome:?}"),
                        },
                    }
                })
            })
        });
    FENCE_TICK.with(|watch| watch.replace(None));
    ROUND_START.with(|observer| observer.replace(None));
    WRITE_STOP.with(|stop| stop.replace(None));
    let opened = ran.unwrap_or_else(Opened::Panicked);
    let end = ending(&opened);
    let after = world.state();
    let issued = commands(&world.registry);
    Began {
        role,
        asks: end.contains("Retire"),
        end,
        served: served_of(&opened).cloned(),
        commits: after.0 - before.0.0,
        wrote: after.1 != before.0.1,
        moved: after.2 != before.0.2,
        sequence: (SEQUENCE.get().unwrap_or(issued.len()) - before.1.min(issued.len())) as u64,
        commands: issued[before.1.min(issued.len())..].to_vec(),
        events: EVENTS.with(|events| events.borrow().clone()),
        writes: WRITES.get(),
        reads: READS.get(),
        ticks: TICKS.get(),
        rounds: BROUGHT.get(),
    }
}

/// Where a start ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The process ends at the sequence's store write of this number, behind its commit where the flag is set.
    Store(u64, bool),
    /// The process ends at the reservation command of this number, behind its execution where the flag is set.
    Command(u64, bool),
    /// The process ends at the fencing-clock read of this number, with the seed of the landings.
    Tick(u64, u64),
    /// Power is cut at this round, with the seed of the landings.
    Round(u64, u64),
    /// The sequence's store write of this number takes the reply, and the process lives on.
    Reply(u64, Reply),
    /// The sequence's store read of this number returns no value, and the process lives on.
    Unread(u64),
    /// The reservation command of this number completes with this NVMe status code, unexecuted, and the process
    /// lives on.
    Fault(u64, u16),
}

fn shared(world: &World) -> World {
    World {
        store: world.store.clone(),
        media: world.media.clone(),
        registry: world.registry.clone(),
    }
}

/// One start over `world` that ends at `end`. Returns a copy of the world at the end's instant, `None` where the
/// start never reached the end or the process lives on, and the start's own outcome.
fn ended(standby: bool, world: &World, end: End) -> (Option<World>, Began) {
    let taken = Rc::new(RefCell::new(None::<World>));
    let (slot, at) = (Rc::clone(&taken), shared(world));
    AT_END.with(|hook| {
        hook.replace(Some(Box::new(move || {
            if slot.borrow().is_none() {
                slot.replace(Some(at.copy()));
            }
        })));
    });
    match end {
        End::Store(n, commits) => WRITE_STOP.with(|stop| {
            stop.replace(Some((n, commits, Box::new(at_end))));
        }),
        End::Command(n, executes) => COMMAND_STOP.with(|stop| {
            stop.replace(Some((n, executes, Box::new(at_end))));
        }),
        End::Tick(n, seed) => TICK_END.set(Some((n, seed))),
        End::Round(round, seed) => ROUND_CUT.set(Some((round, seed))),
        End::Reply(n, reply) => REPLY.set(Some((n, reply))),
        End::Unread(n) => UNREAD.set(Some(n)),
        End::Fault(n, code) => {
            let status = crate::storage::DeviceStatus::Nvme(code << 1);
            world.registry.borrow_mut().fail_after = Some((n as usize, status));
        }
    }
    let began = begin(standby, world, false);
    AT_END.with(|hook| hook.replace(None));
    COMMAND_STOP.with(|stop| stop.replace(None));
    TICK_END.set(None);
    ROUND_CUT.set(None);
    REPLY.set(None);
    UNREAD.set(None);
    world.registry.borrow_mut().fail_after = None;
    (taken.take(), began)
}

/// What the starts behind the ends of one sweep counted.
#[derive(Default, Debug)]
struct Tally {
    lines: Vec<String>,
    /// The ends judged, the ends with a mark, and the starts run behind them.
    ends: usize,
    marked: usize,
    starts: usize,
    /// The ends by their kind and how the successor's first start behind each ended.
    kinds: BTreeMap<String, usize>,
    /// The most covered INVALIDATEs a cut tenure had acknowledged.
    covered: usize,
}

/// What a sweep judges each start against: the cut tenure's ledger and the objects it started with.
type Oracle<'a> = (&'a Left, &'a Based);

/// Up to three starts of a host that an order expects to serve. Returns each start's line and the set the last
/// one served.
fn opens(
    standby: bool,
    world: &World,
    (left, based): Oracle<'_>,
    (tally, marks): (&mut Tally, &mut Vec<String>),
) -> (Vec<String>, Option<BTreeMap<u8, Got>>) {
    let host = name_of(standby);
    let mut lines = Vec::new();
    for _ in 0..3 {
        tally.starts += 1;
        let began = begin(standby, world, false);
        let mut line = began.line();
        if began.asks {
            marks.push(format!("ASKS: {host}'s start ended {}", brief(&began.end)));
        }
        if began.served.is_none() && began.wrote {
            marks.push(format!(
                "WROTE: {host}'s start ended short of Live and changed the media"
            ));
        }
        if let Some(served) = began.served {
            let (prefix, found) = judged(left, &based.held, &served);
            marks.extend(found.into_iter().map(|mark| format!("{host}: {mark}")));
            line.push_str(&format!(" prefix {prefix:?}"));
            lines.push(line);
            return (lines, Some(served));
        }
        lines.push(line);
    }
    marks.push(format!(
        "OPENS: three starts of {host} reached no Live: {lines:?}"
    ));
    (lines, None)
}

/// A start, through the restart sequence, of a host the record does not name owner: it must end short of `Live`
/// over an unchanged store and media.
fn hush(standby: bool, world: &World, tally: &mut Tally, marks: &mut Vec<String>) -> String {
    tally.starts += 1;
    let began = begin(standby, world, true);
    let host = name_of(standby);
    if let Some(served) = &began.served {
        let shown = served.values().filter(|got| **got != Got::Missing).count();
        marks.push(format!(
            "ONE: {host}, which the record does not name, reached Live and answered {shown} GETs with bytes"
        ));
    }
    if began.commits != 0 {
        marks.push(format!(
            "WROTE: {host}'s start committed {} store writes",
            began.commits
        ));
    }
    if began.wrote {
        marks.push(format!("WROTE: {host}'s start changed the media"));
    }
    if began.asks {
        marks.push(format!("ASKS: {host}'s start ended {}", brief(&began.end)));
    }
    let table = if began.moved { " table changed" } else { "" };
    format!("{}{table}", began.line())
}

/// The next start of a host that served `first`: SECOND where it serves another set.
fn again(
    standby: bool,
    world: &World,
    first: &Option<BTreeMap<u8, Got>>,
    tally: &mut Tally,
    marks: &mut Vec<String>,
) {
    if first.is_none() {
        return;
    }
    tally.starts += 1;
    let began = begin(standby, world, false);
    if began.served != *first {
        let host = name_of(standby);
        marks.push(format!(
            "SECOND: {host}'s next start ended {}",
            began.line()
        ));
    }
}

/// The store's commit count, a digest of the media bytes and the reservation table of `world`.
fn digest(world: &World) -> (usize, u64, (Vec<Registrant>, u8)) {
    use std::hash::{Hash, Hasher};
    let (commits, media, table) = world.state();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    media.hash(&mut hasher);
    (commits, hasher.finish(), table)
}

/// The world a cut of A's tenure left. Under [`UNREGISTERED`] the reservation table holds no row of C, as ahead of
/// a standby's first takeover.
fn world_of(left: &Left) -> World {
    let mut world = World::of(left);
    if UNREGISTERED.get() {
        let (entries, rtype) = table_of(&world.registry);
        let c = Identity::standby().pair;
        let kept = entries
            .into_iter()
            .filter(|entry| entry.pair != c)
            .collect();
        world.registry = registry_of(&Start::Table(kept, rtype));
    }
    if let Some(untyped) = GONE.get() {
        let (entries, rtype) = table_of(&world.registry);
        let a = Identity::owner().pair;
        let kept = entries
            .into_iter()
            .filter(|entry| entry.pair != a)
            .collect();
        let rtype = if untyped { 0 } else { rtype };
        world.registry = registry_of(&Start::Table(kept, rtype));
    }
    world
}

/// Runs the orders of starts over copies of `at`, the world one end left, and appends one line with the marks.
fn behind(name: String, at: &World, oracle: Oracle<'_>, tally: &mut Tally) {
    tally.ends += 1;
    let mut marks = Vec::new();
    let record = stored_record(&at.store);
    let named = at.names_c();
    let world = at.copy();
    let (first, served) = opens(true, &world, oracle, (tally, &mut marks));
    let other = hush(false, &world, tally, &mut marks);
    again(true, &world, &served, tally, &mut marks);
    let world = at.copy();
    let returned = match named {
        true => {
            let ahead = hush(false, &world, tally, &mut marks);
            let (after, _) = opens(true, &world, oracle, (tally, &mut marks));
            format!("A {ahead}; then C {}", after.join(" / "))
        }
        false => {
            let (ahead, served) = opens(false, &world, oracle, (tally, &mut marks));
            let after = hush(true, &world, tally, &mut marks);
            again(false, &world, &served, tally, &mut marks);
            format!("A {}; then C {after}", ahead.join(" / "))
        }
    };
    let lost = match named {
        true => {
            let world = at.copy();
            let a = Identity::owner().host;
            crate::failover::takeover::tests::designate(&world.store, Some(a));
            let (took, served) = opens(false, &world, oracle, (tally, &mut marks));
            let after = hush(true, &world, tally, &mut marks);
            again(false, &world, &served, tally, &mut marks);
            format!(" | lost: A {}; then C {after}", took.join(" / "))
        }
        false => String::new(),
    };
    let point = name.split(" (").next().unwrap_or(&name);
    let point = point.rsplit(": ").next().unwrap_or(point);
    let point: String = point
        .chars()
        .filter(|c| !c.is_ascii_digit())
        .collect::<String>()
        .replace("seed", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let opened: Vec<&str> = first
        .iter()
        .map(|line| line.split(" prefix").next().unwrap_or(line))
        .collect();
    let key = format!(
        "{point}: owner {} -> C {}",
        name_of(named),
        opened.join(" / ")
    );
    *tally.kinds.entry(key).or_default() += 1;
    let mut line = format!(
        "{name}: owner {} standby {} E {} table {} -> C {}; then A {other} | {returned}{lost}",
        name_of(named),
        record
            .standby
            .map_or("none", |host| name_of(host == Identity::standby().host)),
        record.attempts,
        rows(&at.registry),
        first.join(" / "),
    );
    if !marks.is_empty() {
        tally.marked += 1;
        line.push_str(&format!(" MARKS {marks:?}"));
    }
    tally.lines.push(line);
}

/// The reservation table's rows: each registrant's host and whether it holds.
fn rows(registry: &Control) -> String {
    let (entries, _) = table_of(registry);
    let (a, c) = (Identity::owner().pair, Identity::standby().pair);
    let row = |entry: &Registrant| {
        let host = match entry.pair {
            pair if pair == a => "A",
            pair if pair == c => "C",
            _ => "?",
        };
        match entry.holder {
            true => format!("{host}*"),
            false => host.to_owned(),
        }
    };
    entries.iter().map(row).collect::<Vec<_>>().join(",")
}

/// Ends one start of A, or of C where `standby`, over `make()` at each point: each store write of its sequence,
/// unsent and committed; each reservation command, unexecuted and executed; each reading of its fencing clock and
/// each round of its bring-up, `draws` landings each; and, with the process alive, each reply of [`REPLIES`] to
/// each store write, each store read with no value and each status of [`FAULTS`] at each reservation command.
/// [`behind`] judges the starts behind each end. Under `deep` the next start of C behind each end is swept the
/// same way.
fn sweep_ends(
    name: &str,
    standby: bool,
    make: &dyn Fn() -> World,
    oracle: Oracle<'_>,
    spread: Spread,
    tally: &mut Tally,
) {
    let Spread {
        draws,
        deep,
        narrow,
        ..
    } = spread;
    tally.starts += 1;
    let whole = begin(standby, &make(), false);
    tally.lines.push(format!(
        "{name}: whole start {} writes {} reads {} ticks {} rounds {:?} events {:?}",
        whole.line(),
        whole.writes,
        whole.reads,
        whole.ticks,
        whole.rounds,
        whole.events
    ));
    let mut points = Vec::new();
    for n in 0..whole.writes {
        points.push((format!("store write {n} unsent"), End::Store(n, false)));
        points.push((format!("store write {n} committed"), End::Store(n, true)));
    }
    for n in 0..whole.sequence {
        points.push((format!("command {n} unexecuted"), End::Command(n, false)));
        points.push((format!("command {n} executed"), End::Command(n, true)));
    }
    let (ticks, rounds, writes, reads, commands) = match narrow {
        true => (0, 0, 0, 0, 0),
        false => (
            whole.ticks,
            whole.rounds.unwrap_or(0),
            whole.writes,
            whole.reads,
            whole.sequence,
        ),
    };
    for n in 0..ticks {
        for seed in 0..draws {
            points.push((format!("tick {n} seed {seed}"), End::Tick(n, seed)));
        }
    }
    for round in 0..rounds {
        for seed in 0..draws {
            points.push((
                format!("round {round} seed {seed}"),
                End::Round(round, seed),
            ));
        }
    }
    for n in 0..writes {
        for reply in REPLIES {
            points.push((format!("reply {n} {reply:?}"), End::Reply(n, reply)));
        }
    }
    for n in 0..reads {
        points.push((format!("read {n} unavailable"), End::Unread(n)));
    }
    for n in 0..commands {
        for (name, code) in FAULTS {
            points.push((format!("command {n} fails {name}"), End::Fault(n, code)));
        }
    }
    // A device end that leaves the store, the media and the table as an earlier one left them is judged once.
    let mut seen = Vec::new();
    for (point, end) in points {
        let world = make();
        tally.starts += 1;
        let (at, began) = ended(standby, &world, end);
        let at = match (at, end) {
            (Some(at), _) => at,
            (None, End::Reply(..) | End::Unread(_) | End::Fault(..)) => world,
            (None, _) => continue,
        };
        if matches!(end, End::Tick(..) | End::Round(..)) {
            let state = digest(&at);
            if seen.contains(&state) {
                continue;
            }
            seen.push(state);
        }
        let label = format!("{name} {point} ({})", began.line());
        behind(label, &at, oracle, tally);
        if deep {
            let next = format!("{name} {point} then C");
            let second = Spread {
                draws: 1,
                deep: false,
                ..spread
            };
            sweep_ends(&next, true, &|| at.copy(), oracle, second, tally);
        }
    }
}

/// The replies a sweep gives each store write of a sequence whose process stays alive.
const REPLIES: [Reply; 4] = [
    Reply::Unknown(false),
    Reply::Unknown(true),
    Reply::Refused(Refusal::Condition),
    Reply::Refused(Refusal::Unsent),
];

/// The NVMe status codes a sweep fails each reservation command with: Internal Device Error and Reservation
/// Conflict.
const FAULTS: [(&str, u16); 2] = [("internal", 0x06), ("conflict", 0x83)];

/// How a sweep spreads its ends: the landings drawn at each cut, the count of rounds from one swept cut of A's
/// tenure to the next, whether C's next start behind each end is swept, and whether a start is ended only at its
/// store writes and reservation commands.
#[derive(Clone, Copy, Debug)]
struct Spread {
    draws: u64,
    every: u64,
    deep: bool,
    narrow: bool,
}

/// Cuts one tenure of A at every round, `draws` landings a round, and judges the whole takeover behind each cut.
/// Behind each `every`-th round's first cut it ends C's start, and A's own restart, at each point.
fn sweep_takeover(
    (seed, prior): (u64, usize),
    shape: Shape,
    spread: Spread,
) -> Result<Tally, String> {
    let based = based(seed, prior, shape)?;
    let served = |cut| {
        tenure(
            (copied_store(&based.volume.0), copied_media(&based.volume.1)),
            &based.held,
            &mut Choices(based.choices.0),
            &mut { based.fills },
            based.shape,
            &based.acquire,
            cut,
        )
    };
    let whole = served(None)?;
    let mut tally = Tally::default();
    tally.lines.push(format!(
        "takeover seed {seed} prior {prior}: rounds {}..={} ledger {} publications {} covers {}/{}",
        whole.first,
        whole.rounds,
        whole.acked.len(),
        whole.publications,
        whole.covers_acked,
        whole.covers.len(),
    ));
    for round in whole.first..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..spread.draws {
            let left = served(Some((round - whole.first, cut_seed)))
                .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            let landing = (left.image.clone(), commits(&left.store));
            if seen.contains(&landing) {
                continue;
            }
            seen.push(landing);
            damage(&left);
            tally.covered = tally.covered.max(left.covers_acked);
            let oracle = (&left, &based);
            let name = format!("round {round} seed {cut_seed}");
            behind(
                format!("{name}: whole"),
                &world_of(&left),
                oracle,
                &mut tally,
            );
            if (round - whole.first) % spread.every != 0 || cut_seed != 0 {
                continue;
            }
            let make = || world_of(&left);
            let shallow = Spread {
                deep: false,
                ..spread
            };
            sweep_ends(
                &format!("{name}: C"),
                true,
                &make,
                oracle,
                spread,
                &mut tally,
            );
            sweep_ends(
                &format!("{name}: A"),
                false,
                &make,
                oracle,
                shallow,
                &mut tally,
            );
        }
    }
    Ok(tally)
}

fn unmarked(name: &str, tally: &Tally) {
    let marked: Vec<&String> = (tally.lines.iter())
        .filter(|line| line.contains("MARKS"))
        .collect();
    assert_eq!(
        tally.marked, 0,
        "{name}: {} of {} ends are marked: {marked:#?}",
        tally.marked, tally.ends
    );
}

/// Runs `body` over reservation tables that hold no row of C where `unregistered`.
fn tabled<R>(unregistered: bool, body: impl FnOnce() -> R) -> R {
    struct Restored;
    impl Drop for Restored {
        fn drop(&mut self) {
            UNREGISTERED.set(false);
        }
    }
    let _restored = Restored;
    UNREGISTERED.set(unregistered);
    body()
}

/// Runs `body` over reservation tables that hold no row of A, as a device leaves them that ends a lost host's
/// registration.
fn gone<R>(body: impl FnOnce() -> R) -> R {
    struct Restored;
    impl Drop for Restored {
        fn drop(&mut self) {
            GONE.set(None);
        }
    }
    let _restored = Restored;
    GONE.set(Some(false));
    body()
}

/// The marked lines of `tally` that hold `mark`.
fn marked(tally: &Tally, mark: &str) -> usize {
    let holds = |line: &&String| line.contains("MARKS") && line.contains(mark);
    tally.lines.iter().filter(holds).count()
}

/// The spread of the committed cases: one landing a cut, and the ends behind each twelfth round's cut.
const SPARSE: Spread = Spread {
    draws: 1,
    every: 12,
    deep: false,
    narrow: false,
};

/// The spread of the second-end case and of the control case: the process ends behind the tenure's first cut.
const FIRST: Spread = Spread {
    draws: 1,
    every: 1000,
    deep: false,
    narrow: true,
};

/// Each end of C's takeover, and of A's own restart ahead of it, leaves a volume that C's first start behind it
/// opens on the ledger, over a table that holds C's row and over one that holds none. The cases name the arm each
/// start took: the takeover again behind an unsent write, the restart's lineage arm behind the committed write,
/// with no second Register behind a Register that landed, and the self preempt behind the preempt. Where C never
/// returns, A named standby takes the volume back: by its restart where its own pair still holds, and by its
/// takeover behind C's preempt.
#[test]
fn each_end_of_a_takeover_leaves_a_volume_that_the_next_start_opens_on_the_ledger() {
    for unregistered in [false, true] {
        let tally = tabled(unregistered, || sweep_takeover((1, 1), PLAIN, SPARSE))
            .unwrap_or_else(|failure| panic!("{failure}"));
        unmarked("takeover", &tally);
        assert!(tally.ends > 150, "{}", tally.ends);
        let register = if unregistered { "register " } else { "" };
        let live = "Live MetadataOutcome::Open +3";
        let mut expected = vec![
            format!(
                "C store write unsent: owner A -> C Standby {live} [report {register}lineage report]"
            ),
            format!(
                "C store write committed: owner C -> C Restart {live} [report {register}lineage report]"
            ),
            format!("C command executed: owner C -> C Restart {live} [report preempt report]"),
            format!("C round: owner C -> C Restart {live} [report preempt report]"),
            format!(
                "A store write committed: owner A -> C Standby {live} [report {register}lineage report]"
            ),
            format!(
                "C reply Unknown(true): owner C -> C Restart {live} [report {register}lineage report]"
            ),
        ];
        if unregistered {
            expected.push(format!(
                "C command executed: owner C -> C Restart {live} [report lineage report]"
            ));
        }
        for kind in expected {
            let found = tally.kinds.keys().any(|key| key.starts_with(&kind));
            assert!(found, "{kind}: {:#?}", tally.kinds);
        }
        let lost = |text: &str| tally.lines.iter().any(|line| line.contains(text));
        assert!(lost(
            "lost: A Standby the sequence ended Rerun(Takeover) Some((Holder, Restart))"
        ));
        assert!(lost("lost: A Standby Live"));
    }
}

/// The same ends behind cuts of a tenure that acknowledged covered INVALIDATEs: no host that opens serves a
/// covered object.
#[test]
fn each_end_of_a_takeover_keeps_the_covered_invalidates_of_the_cut_tenure() {
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let tally = tabled(true, || sweep_takeover((2, 1), covering, SPARSE))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("covered", &tally);
    assert!(tally.covered > 0 && tally.ends > 100, "{tally:?}");
}

/// A second process end inside C's start behind each first one: C's start behind both opens on the ledger.
#[test]
fn a_second_end_inside_the_start_behind_a_first_end_leaves_a_volume_that_opens() {
    let deep = Spread {
        deep: true,
        ..FIRST
    };
    let tally = tabled(true, || sweep_takeover((1, 1), PLAIN, deep))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("second ends", &tally);
    assert!(tally.ends > 200, "{}", tally.ends);
}

/// Where A's row has left the reservation table by the takeover, no start opens the volume. C's takeover commits
/// its store write and refuses at Report #1 with nobody holding, each restart of C behind it refuses `Unheld`, and
/// A's own restart under the record that still names it refuses the same way. No start changes the media or asks
/// for a flip.
#[test]
fn a_volume_whose_lost_owner_left_the_reservation_table_is_opened_by_no_start() {
    let tally = gone(|| tabled(true, || sweep_takeover((1, 1), PLAIN, SPARSE)))
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert!(tally.ends > 100, "{}", tally.ends);
    assert_eq!(
        marked(&tally, "OPENS: three starts of C"),
        tally.ends,
        "{:#?}",
        tally.kinds
    );
    for mark in [
        "ASKS", "WROTE", "ONE", "PREFIX", "DURABLE", "BYTES", "SECOND",
    ] {
        assert_eq!(marked(&tally, mark), 0, "{mark}: {:#?}", tally.lines);
    }
    let unheld =
        "Restart the sequence ended Refused(Restart(Unheld)) Some((Unheld, Hold)) +0 [report]";
    let took = "Standby the sequence ended Rerun(Takeover) Some((Holder, Restart)) +1 [report]";
    let whole = format!("whole: owner A -> C {took} +0 / {unheld} +0 / {unheld}");
    let found = tally.kinds.keys().any(|key| key.starts_with(&whole));
    assert!(found, "{:#?}", tally.kinds);
    let returned = format!("| A {unheld} +0 / {unheld} +0 / {unheld}");
    let found = tally.lines.iter().any(|line| line.contains(&returned));
    assert!(found, "{:#?}", tally.lines);
}

/// Each planted defect raises its mark through the sweep, and a sweep behind the plants raises none.
#[test]
fn control_each_planted_defect_of_a_takeover_is_marked() {
    use crate::failover::restart::tests::{Plant, with_plant};
    use crate::storage::warm_sim::ReplayPlant;
    let swept = |shape: Shape| {
        tabled(true, || sweep_takeover((1, 1), shape, FIRST))
            .unwrap_or_else(|failure| panic!("{failure}"))
    };
    let armless = with_plant(Plant::NoLineage, || swept(PLAIN));
    assert!(
        marked(&armless, "OPENS: three starts of C") > 0,
        "{:#?}",
        armless.lines
    );
    let dropped = planted(Planted::Replay(ReplayPlant::DropInserts), || swept(PLAIN));
    assert!(marked(&dropped, "C: PREFIX") > 0 && marked(&dropped, "A: PREFIX") > 0);
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let paged = planted(Planted::Pages, || {
        tabled(true, || sweep_takeover((2, 1), covering, FIRST))
    })
    .unwrap_or_else(|failure| panic!("{failure}"));
    assert!(marked(&paged, "COVERED") > 0, "{:#?}", paged.lines);
    let based = based(1, 1, PLAIN).unwrap_or_else(|failure| panic!("{failure}"));
    let world = World::of(&cut_at(&based, 4));
    let (mut tally, mut marks) = (Tally::default(), Vec::new());
    hush(false, &world, &mut tally, &mut marks);
    assert!(
        marks.iter().any(|mark| mark.starts_with("ONE"))
            && marks.iter().any(|mark| mark.starts_with("WROTE")),
        "{marks:?}"
    );
    unmarked("behind the plants", &swept(PLAIN));
}

/// One tenure of `based`'s host cut at its `offset`-th serving round.
fn cut_at(based: &Based, offset: u64) -> Left {
    tenure(
        (copied_store(&based.volume.0), copied_media(&based.volume.1)),
        &based.held,
        &mut Choices(based.choices.0),
        &mut { based.fills },
        based.shape,
        &based.acquire,
        Some((offset, 0)),
    )
    .unwrap_or_else(|failure| panic!("{failure}"))
}
