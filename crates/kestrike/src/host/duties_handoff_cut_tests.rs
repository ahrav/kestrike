//! Power cuts and process stops during a planned transfer to the named standby.
//!
//! Host A serves the warm fixture volume whose record names C standby. After a set count of acknowledged mutations
//! A receives a transfer request for C, and FILLs and INVALIDATEs keep arriving through the drain. The sweep cuts
//! power at each round and stops A's process at each store write. Behind each, three orders of starts run over
//! copies of the store, the media and the reservation table: the named host then the other, the other then the
//! named, and, where the record names the tenure's host with the other standby, the standby's takeover then the
//! tenure host's return.
//!
//! The oracle is the ledger of acknowledged mutations, in acknowledgment order:
//!
//! - EXACT: behind the planned withdrawal the serving host holds the whole ledger.
//! - PREFIX, DURABLE, BYTES, COVERED: ahead of the withdrawal the serving host holds a ledger prefix at or above
//!   the durable one, each object with its FILL's bytes, and each acknowledged covered INVALIDATE answers missing.
//! - ONE: only the host the record names reaches `Live`; the other host's start keeps the store's commit count and
//!   every media byte.
//! - FOLLOWS: behind a released parked transfer write, the host the record then names serves.
//! - REFILL: a tenure behind a transfer refuses each FILL of an object whose covered INVALIDATE an earlier tenure
//!   acknowledged.
//! - EMIT: the tenure's device takes its last write ahead of the transfer write.
//! - UNDONE: behind a committed transfer whose target never serves, the outgoing host, designated standby, takes
//!   the volume over and serves the whole ledger.
//! - OPENS: the named host reaches `Live` at its first start.
//! - SECOND: a host that served serves the same set at its next start.

use super::*;
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::{
    ROUND_START, WRITE_RACE, WRITE_STOP, staged_restart_raced_as,
};

#[path = "duties_takeover_cut_tests.rs"]
mod takeover_cut_tests;

/// The base of a handing tenure: its volume, held objects, seed choices, FILL count, host and shape.
struct Based {
    volume: (Shared, Media),
    held: Held,
    choices: Choices,
    fills: u64,
    /// How the tenure's host starts: A's restart over the fixture's table, or the named host's over an earlier
    /// tenure's table.
    acquire: Start,
    shape: Shape,
    /// The objects whose covered INVALIDATE an earlier tenure of the chain acknowledged.
    covered: Vec<u8>,
}

impl Based {
    /// Whether the tenure's host is C.
    fn standby(&self) -> bool {
        matches!(self.acquire, Start::Host(true, ..))
    }
}

/// The warm volume behind `prior` tenures of host A, each ended at its clean stop.
fn based(seed: u64, prior: usize, shape: Shape) -> Result<Based, String> {
    let mut choices = Choices::of(seed);
    let mut reached = Reached::default();
    let (mut volume, mut held) = (warm_volume_certified(0), warm_objects());
    for at in 0..prior {
        (volume, _, _) = contained((seed, at), || {
            cycle(volume, &mut held, &mut choices, &mut reached)
        })?;
    }
    Ok(Based {
        volume,
        held,
        choices,
        fills: reached.fills,
        acquire: Start::Owner,
        shape,
        covered: Vec::new(),
    })
}

/// [`based`] behind `depth` whole handoffs, each a tenure that transfers the shard to the other host under a store
/// that answers every request, with the host that left designated standby ahead of the next tenure.
fn chained(seed: u64, prior: usize, shape: Shape, depth: usize) -> Result<Based, String> {
    let answered = Shape {
        faults: None,
        ..shape
    };
    let mut based = based(seed, prior, answered)?;
    let hosts = [Identity::owner().host, Identity::standby().host];
    for at in 0..depth {
        let from = based.standby();
        let early = Handoff { by: 12, ..TRANSFER };
        let left =
            handed(&based, early, None).map_err(|failure| format!("handoff {at}: {failure}"))?;
        if left.record.owner != hosts[usize::from(!from)] {
            return Err(format!(
                "handoff {at}: the tenure ended {} with the record naming its own host",
                left.ended
            ));
        }
        damage(&left);
        crate::failover::takeover::tests::designate(&left.store, Some(hosts[usize::from(from)]));
        let mut covered = based.covered;
        covered.extend(&left.covers[..left.covers_acked]);
        based = Based {
            covered,
            held: state_after(&based.held, &left.acked, left.acked.len()),
            volume: (left.store, left.media),
            choices: Choices(based.choices.0 ^ (at as u64 + 1).wrapping_mul(0x9e37_79b9)),
            fills: based.fills + 4096,
            acquire: Start::Host(!from, left.table.0, left.table.1),
            shape: answered,
        };
    }
    based.shape = shape;
    Ok(based)
}

/// One tenure of `based`'s host under `handoff`, cut at `cut` or run to its exit.
fn handed(based: &Based, handoff: Handoff, cut: Option<(u64, u64)>) -> Result<Left, String> {
    handing(handoff, || {
        tenure(
            (copied_store(&based.volume.0), copied_media(&based.volume.1)),
            &based.held,
            &mut Choices(based.choices.0),
            &mut { based.fills },
            based.shape,
            &based.acquire,
            cut,
        )
    })
}

/// The store, the media and the reservation table that one order of starts shares.
struct World {
    store: Shared,
    media: Media,
    registry: Control,
}

impl World {
    /// Copies of what `left` holds, behind one read of the shard record: the store applies its held writes at
    /// its next request, so the record the starts meet is the one this read leaves.
    fn of(left: &Left) -> Self {
        let world = Self {
            store: copied_store(&left.store),
            media: copied_media(&left.media),
            registry: registry_of(&Start::Table(left.table.0.clone(), left.table.1)),
        };
        let _ = crate::storage::store::Store::read(&mut world.store.clone(), &Key::Shard(shard()));
        world
    }

    /// The store's commit count, the media bytes and the reservation table.
    fn state(&self) -> (usize, Vec<u8>, (Vec<Registrant>, u8)) {
        (
            commits(&self.store),
            self.media.borrow().clone(),
            table_of(&self.registry),
        )
    }

    /// Whether the store's shard record names C owner.
    fn names_c(&self) -> bool {
        stored_record(&self.store).owner == Identity::standby().host
    }

    /// Copies of this world's store, media and reservation table.
    fn copy(&self) -> Self {
        let table = table_of(&self.registry);
        Self {
            store: copied_store(&self.store),
            media: copied_media(&self.media),
            registry: registry_of(&Start::Table(table.0, table.1)),
        }
    }
}

/// A start of host A, or of C where `standby`, through its restart sequence over `world`.
fn start(standby: bool, world: &World) -> Opened {
    let identity = match standby {
        true => Identity::standby(),
        false => Identity::owner(),
    };
    let volume = (world.store.clone(), world.media.clone());
    let registry = world.registry.clone();
    let ran = crate::sim::unwind::caught(|| {
        replaying(|| {
            staged_restart_raced_as(identity, (volume, registry), |staged| match staged {
                Ok(stage) => read_keys(stage),
                Err((exit, outcome)) => Opened::Short {
                    exit: format!("{exit:?}"),
                    outcome: format!("{outcome:?}"),
                },
            })
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// How a start ended, in one phrase.
fn ending(opened: &Opened) -> String {
    match opened {
        Opened::Live { reason, .. } => format!("Live {reason}"),
        Opened::Short { exit, outcome } => format!("Short {exit} {outcome}"),
        Opened::Panicked(panic) => {
            let sequence = panic.find("the sequence ended").map(|at| &panic[at..]);
            let waits = panic.contains("the role waits").then_some("the role waits");
            match sequence.or(waits) {
                Some(ended) => ended.lines().next().unwrap_or(ended).to_owned(),
                None => format!("panicked at {panic}"),
            }
        }
    }
}

fn name_of(standby: bool) -> &'static str {
    match standby {
        true => "C",
        false => "A",
    }
}

/// What the starts behind one cut or stop counted.
#[derive(Default, Debug)]
struct Handed {
    lines: Vec<String>,
    /// The cuts and the stops judged.
    cuts: usize,
    marked: usize,
    /// The starts run behind them.
    starts: usize,
    /// The cuts and stops by the tenure's phase, the named host and how each host's first start ended.
    ends: BTreeMap<String, usize>,
}

/// The start of the host the record names: it must reach `Live` and serve by the ledger's oracle, the whole ledger
/// where `whole`. Returns its ending and the set it served.
fn serving(
    standby: bool,
    world: &World,
    (left, based, whole): (&Left, &Based, bool),
    (handed, marks): (&mut Handed, &mut Vec<String>),
) -> (String, Option<BTreeMap<u8, Got>>) {
    handed.starts += 1;
    let opened = start(standby, world);
    let ended = ending(&opened);
    let host = name_of(standby);
    match opened {
        Opened::Live { served, .. } => {
            let (prefix, found) = judged(left, &based.held, &served);
            marks.extend(found.into_iter().map(|mark| format!("{host}: {mark}")));
            if whole && prefix != Some(left.acked.len()) {
                marks.push(format!(
                    "EXACT: {host} serves prefix {prefix:?} of {} behind the withdrawal",
                    left.acked.len()
                ));
            }
            (format!("{ended} prefix {prefix:?}"), Some(served))
        }
        Opened::Short { .. } | Opened::Panicked(_) => {
            marks.push(format!("OPENS: the named host {host} ended {ended}"));
            (ended, None)
        }
    }
}

/// The start of the host the record does not name: it must end short of `Live` over an unchanged store and media.
fn quiet(standby: bool, world: &World, handed: &mut Handed, marks: &mut Vec<String>) -> String {
    handed.starts += 1;
    let before = world.state();
    let opened = start(standby, world);
    let after = world.state();
    let host = name_of(standby);
    if let Opened::Live { served, .. } = &opened {
        let shown = served.values().filter(|got| **got != Got::Missing).count();
        marks.push(format!(
            "ONE: {host}, which the record does not name, reached Live and answered {shown} GETs with bytes"
        ));
    }
    if after.0 != before.0 {
        let committed = after.0 - before.0;
        marks.push(format!(
            "WROTE: {host}'s start committed {committed} store writes"
        ));
    }
    if after.1 != before.1 {
        marks.push(format!("WROTE: {host}'s start changed the media"));
    }
    let table = match after.2 == before.2 {
        true => "",
        false => " table changed",
    };
    format!("{}{table}", ending(&opened))
}

/// The set a start served, where it reached `Live`.
fn served_of(opened: &Opened) -> Option<&BTreeMap<u8, Got>> {
    match opened {
        Opened::Live { served, .. } => Some(served),
        Opened::Short { .. } | Opened::Panicked(_) => None,
    }
}

/// The next start of `standby`'s host, which served `first`: SECOND where it serves another set.
fn second(
    standby: bool,
    world: &World,
    first: &Option<BTreeMap<u8, Got>>,
    handed: &mut Handed,
    marks: &mut Vec<String>,
) {
    if first.is_none() {
        return;
    }
    handed.starts += 1;
    let again = start(standby, world);
    if served_of(&again) != first.as_ref() {
        let host = name_of(standby);
        marks.push(format!(
            "SECOND: {host}'s next start ended {}",
            ending(&again)
        ));
    }
}

/// Whether the store's record behind `left` names C owner, once the store applied its held writes.
fn names_c(left: &Left) -> bool {
    World::of(left).names_c()
}

/// The phase of `based`'s handing tenure at its cut: `transferred` once the record names the other host,
/// `withdrawn` once the transfer write was issued or the authority read withdrawn, and otherwise the later of the
/// request's delivery and the owner's drain.
fn phase_of(left: &Left, based: &Based) -> &'static str {
    let transferred = names_c(left) != based.standby();
    let withdrawn = left.rolled[2].is_some() || left.transfer.is_some();
    match (transferred, withdrawn, left.rolled) {
        (true, ..) => "transferred",
        (false, true, _) => "withdrawn",
        (false, false, [_, Some(_), _]) => "draining",
        (false, false, [Some(_), None, _]) => "requested",
        (false, false, [None, None, _]) => "serving",
    }
}

/// `identity`'s takeover of `world`'s volume through a fencer on its reservation table: it commits in the store
/// and preempts. `Err` holds the sequence's refusal.
fn take_over_as(identity: Identity, world: &World) -> Result<(), String> {
    use crate::failover::restart::tests::Stored;
    use crate::failover::takeover::tests::takeover_of;
    use crate::host::fencer_tests::fencer_of;
    use crate::host::serve::tests::host_over;
    use crate::storage::gate_fixture::{Ticking, arena_with};
    let (disk, _control) = host_over(&world.registry, &world.media, identity.pair);
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, identity.pair, &arena, &clock);
    let mut client = crate::storage::store_tests::client(&world.store);
    let local = Stored(Ok((identity.local)()));
    takeover_of(&world.store, identity.host)
        .run(&mut client, &local, &mut fencer)
        .map(drop)
        .map_err(|refused| format!("{:?}", refused.check))
}

/// The outgoing host's return over `world`, whose record names the target of a committed transfer: a writer
/// outside the hosts designates the outgoing host standby and it takes the volume over. A takeover whose write
/// committed and whose device steps refused leaves the record naming the outgoing host, whose restart follows. The
/// outgoing host must serve the whole ledger, and the target's later start must stay quiet.
fn undone(
    world: &World,
    (left, based): (&Left, &Based),
    (handed, marks): (&mut Handed, &mut Vec<String>),
) -> String {
    let target = world.names_c();
    let outgoing = match target {
        true => Identity::owner(),
        false => Identity::standby(),
    };
    crate::failover::takeover::tests::designate(&world.store, Some(outgoing.host));
    let took = crate::sim::unwind::caught(|| take_over_as(outgoing, world))
        .unwrap_or_else(|panic| Err(format!("panicked at {panic}")));
    let took = match took {
        Ok(()) => "completes".to_owned(),
        Err(refusal) => format!("refuses {refusal}"),
    };
    if world.names_c() == target {
        marks.push(format!(
            "UNDONE: the takeover {took} and the record names the target"
        ));
        return format!("the takeover {took}");
    }
    let (taken, served) = serving(!target, world, (left, based, true), (handed, marks));
    let returned = quiet(target, world, handed, marks);
    second(!target, world, &served, handed, marks);
    *handed
        .ends
        .entry(format!(
            "undone: the takeover {took}; {} ends {}",
            name_of(!target),
            taken.split(" prefix").next().unwrap_or(&taken)
        ))
        .or_default() += 1;
    format!(
        "the takeover {took}; {} ends {taken}; then {} {returned}",
        name_of(!target),
        name_of(target)
    )
}

/// Whether the tenure had withdrawn by its plan at `left`, so the next serving host owes the whole ledger: the
/// record names the other host, the transfer write was issued, or, under a store that answers every request, the
/// authority read withdrawn.
fn whole_of(left: &Left, based: &Based) -> bool {
    let transferred = names_c(left) != based.standby();
    let withdrawn = based.shape.faults.is_none() && left.rolled[2].is_some();
    transferred || left.transfer.is_some() || withdrawn
}

/// Runs the three orders of starts over what `left` holds and appends one line with the marks found.
fn judge(name: String, left: &Left, based: &Based, handed: &mut Handed) {
    handed.cuts += 1;
    damage(left);
    let c = Identity::standby().host;
    let named = names_c(left);
    let record = stored_record(&World::of(left).store);
    let phase = phase_of(left, based);
    let whole = whole_of(left, based);
    let judged = (left, based, whole);
    let mut marks = Vec::new();
    if let Some((at, end)) = left.emitted.filter(|(at, end)| end > at) {
        marks.push(format!(
            "EMIT: the tenure's device took {} writes behind the transfer write",
            end - at
        ));
    }
    for mutation in &left.acked {
        if let Mutation::Fill(n, _) = mutation
            && based.covered.contains(n)
        {
            marks.push(format!(
                "REFILL: the tenure acknowledged a FILL of object {n} behind an earlier tenure's covered INVALIDATE"
            ));
        }
    }
    let world = World::of(left);
    let (first, served) = serving(named, &world, judged, (handed, &mut marks));
    let other = quiet(!named, &world, handed, &mut marks);
    second(named, &world, &served, handed, &mut marks);
    let world = World::of(left);
    let ahead = quiet(!named, &world, handed, &mut marks);
    let (behind, _) = serving(named, &world, judged, (handed, &mut marks));
    let mut line = format!(
        "{name}: {phase} phases {:?} ledger {} durable {} owner {} standby {} E {} -> {} {first}; then {} {other} | {} {ahead}; then {} {behind}",
        left.rolled,
        left.acked.len(),
        left.durable,
        name_of(named),
        record.standby.map_or("none", |host| name_of(host == c)),
        record.attempts,
        name_of(named),
        name_of(!named),
        name_of(!named),
        name_of(named),
    );
    let rival = match named {
        true => Identity::owner(),
        false => Identity::standby(),
    };
    if named == based.standby() && record.standby == Some(rival.host) {
        let world = World::of(left);
        let took = crate::sim::unwind::caught(|| take_over_as(rival, &world))
            .unwrap_or_else(|panic| Err(format!("panicked at {panic}")));
        match took {
            Ok(()) => {
                let (taken, served) = serving(!named, &world, judged, (handed, &mut marks));
                let returned = quiet(named, &world, handed, &mut marks);
                second(!named, &world, &served, handed, &mut marks);
                line.push_str(&format!(
                    " | takeover: {} {taken}; then {} {returned}",
                    name_of(!named),
                    name_of(named)
                ));
                let taken = taken.split(" prefix").next().unwrap_or(&taken);
                let key = format!("takeover: {} ends {taken}", name_of(!named));
                *handed.ends.entry(key).or_default() += 1;
            }
            Err(refusal) => {
                marks.push(format!(
                    "TAKEOVER: {}'s takeover refused {refusal}",
                    name_of(!named)
                ));
            }
        }
    }
    let key = format!(
        "{phase}: named {} ends {}; other ends {}",
        name_of(named),
        first.split(" prefix").next().unwrap_or(&first),
        other,
    );
    *handed.ends.entry(key).or_default() += 1;
    if phase == "transferred" {
        let ends = undone(&World::of(left), (left, based), (handed, &mut marks));
        line.push_str(&format!(" | undone: {ends}"));
    }
    let parked = left.store.0.borrow().parked().len();
    if parked > 0 {
        let world = World::of(left);
        world.store.release();
        let settled = settle(&world, None, judged, (handed, &mut marks));
        line.push_str(&format!(" | {parked} parked writes released: {settled}"));
    }
    if !marks.is_empty() {
        handed.marked += 1;
        line.push_str(&format!(" MARKS {marks:?}"));
    }
    handed.lines.push(line);
}

/// Applies the store's parked writes, each under its version condition. Under [`Planted::Unconditional`] each
/// parked exact-version write first applies at the record's stored version.
fn release(store: &Shared) {
    use crate::storage::store::{Store, Write};
    if PLANTED.get() == Some(Planted::Unconditional) {
        let parked: Vec<_> = store.0.borrow().parked().iter().cloned().collect();
        for (key, write) in parked {
            let stored = store.0.borrow().current(&key).map(|item| item.version);
            if let (Write::Exact { value, .. }, Some(expect)) = (write, stored) {
                let _ = store.clone().write(&key, &Write::Exact { expect, value });
            }
        }
    }
    store.release();
}

/// The starts over `world` once its record is settled: the host the record names serves by the ledger's oracle
/// and the other stays quiet. TWO marks `live`, a host that reached `Live` earlier, where the record names the
/// other host.
fn settle(
    world: &World,
    live: Option<bool>,
    judged: (&Left, &Based, bool),
    (handed, marks): (&mut Handed, &mut Vec<String>),
) -> String {
    let named = world.names_c();
    if let Some(live) = live.filter(|live| *live != named) {
        marks.push(format!(
            "TWO: {} reached Live and the record names {}",
            name_of(live),
            name_of(named)
        ));
    }
    let (serves, served) = serving(named, world, judged, (handed, marks));
    let other = quiet(!named, world, handed, marks);
    second(named, world, &served, handed, marks);
    format!("{} {serves}; {} {other}", name_of(named), name_of(!named))
}

/// The starts behind a stop whose store write is parked with its reply lost. The write is released ahead of each
/// store write of the stopped host's restart, behind that restart, and behind a start of the other host. Behind
/// each release the host the record then names must serve by the ledger's oracle and the other must stay quiet;
/// TWO marks a host that reached `Live` while the record names the other.
fn judge_parked(name: String, left: &Left, based: &Based, handed: &mut Handed) {
    handed.cuts += 1;
    let host = based.standby();
    let whole = left.transfer.is_some();
    let judged = (left, based, whole);
    let mut marks = Vec::new();
    let mut line = format!(
        "{name}: parked {} transfer write {:?} ledger {} durable {}",
        left.store.0.borrow().parked().len(),
        left.transfer,
        left.acked.len(),
        left.durable,
    );
    for ahead in 0.. {
        let world = World::of(left);
        let ran = Rc::new(Cell::new(false));
        let (parked, raced) = (world.store.clone(), Rc::clone(&ran));
        WRITE_RACE.with(|race| {
            let step = Box::new(move || {
                release(&parked);
                raced.set(true);
            });
            race.replace(Some((ahead, step)));
        });
        handed.starts += 1;
        let opened = start(host, &world);
        WRITE_RACE.with(|race| race.replace(None));
        let behind = !ran.get();
        if behind {
            release(&world.store);
        }
        let live = served_of(&opened).map(|_| host);
        let settled = settle(&world, live, judged, (handed, &mut marks));
        let at = match behind {
            true => "behind the restart".to_owned(),
            false => format!("ahead of the restart's write {ahead}"),
        };
        line.push_str(&format!(
            " | released {at}: {} {}; then {settled}",
            name_of(host),
            ending(&opened)
        ));
        if behind {
            break;
        }
    }
    let world = World::of(left);
    let first = quiet(!host, &world, handed, &mut marks);
    release(&world.store);
    let settled = settle(&world, None, judged, (handed, &mut marks));
    line.push_str(&format!(
        " | {} {first}; released; then {settled}",
        name_of(!host)
    ));
    if !marks.is_empty() {
        handed.marked += 1;
        line.push_str(&format!(" MARKS {marks:?}"));
    }
    handed.lines.push(line);
}

/// Cuts and stops inside the start of the host the record names at `left`, the state a committed transfer left.
/// The start's process ends at each store write of its sequence, ahead of the write and behind its commit, and its
/// device loses power at each round of its bring-up, `draws` landings a round. [`settle`] runs the starts behind
/// each.
fn sweep_activation(left: &Left, based: &Based, draws: u64, handed: &mut Handed) {
    let named = names_c(left);
    let judged = (left, based, true);
    let settled = |name: String, world: &World, handed: &mut Handed| {
        handed.cuts += 1;
        let mut marks = Vec::new();
        let fresh = world.copy();
        let ends = settle(world, None, judged, (handed, &mut marks));
        let returns = undone(&fresh, (left, based), (handed, &mut marks));
        let mut line = format!("activation {name}: E {} -> {ends} | undone: {returns}", {
            stored_record(&world.store).attempts
        });
        *handed
            .ends
            .entry(format!(
                "activation: {}",
                name.split(' ').next().unwrap_or("")
            ))
            .or_default() += 1;
        if !marks.is_empty() {
            handed.marked += 1;
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        handed.lines.push(line);
    };
    'writes: for nth in 0.. {
        for commits in [false, true] {
            let world = World::of(left);
            let stopped = Rc::new(Cell::new(false));
            let at = Rc::clone(&stopped);
            WRITE_STOP
                .with(|stop| stop.replace(Some((nth, commits, Box::new(move || at.set(true))))));
            handed.starts += 1;
            let opened = start(named, &world);
            WRITE_STOP.with(|stop| stop.replace(None));
            if !stopped.get() {
                break 'writes;
            }
            let name = format!("stop at write {nth} commit {commits} ({})", ending(&opened));
            settled(name, &world, handed);
        }
    }
    // A round whose cut leaves the media and the store as the last judged cut left them is counted once.
    let mut last = None;
    'rounds: for round in 0.. {
        let mut seen = Vec::new();
        for seed in 0..draws {
            let world = World::of(left);
            let taken = Rc::new(RefCell::new(None::<(World, Vec<(u64, u64)>)>));
            let slot = Rc::clone(&taken);
            let (store, media, registry) = (
                world.store.clone(),
                world.media.clone(),
                world.registry.clone(),
            );
            ROUND_START.with(|observer| {
                observer.replace(Some(Box::new(move |turn, control| {
                    if turn != round || slot.borrow().is_some() {
                        return;
                    }
                    let waiting = waiting_on(control);
                    control.cut(seed);
                    let table = table_of(&registry);
                    let cut = World {
                        store: copied_store(&store),
                        media: copied_media(&media),
                        registry: registry_of(&Start::Table(table.0, table.1)),
                    };
                    slot.replace(Some((cut, waiting)));
                })));
            });
            handed.starts += 1;
            let _ = start(named, &world);
            ROUND_START.with(|observer| observer.replace(None));
            let Some((cut, waiting)) = taken.take() else {
                break 'rounds;
            };
            let landing = (image_of(&cut.media, &waiting), commits(&cut.store));
            let state = (cut.media.borrow().clone(), landing.1);
            if seen.contains(&landing) || last.as_ref() == Some(&state) {
                continue;
            }
            seen.push(landing);
            last = Some(state);
            let name = format!(
                "cut at round {round} seed {seed} waiting [{}]",
                regions(&waiting)
            );
            settled(name, &cut, handed);
        }
    }
}

/// Cuts one handing tenure at every round from `back` rounds ahead of its request's delivery to its exit, `draws`
/// landings a round, and stops its process at each store write from the delivery on, ahead of the write and behind
/// its commit. [`judge`] runs the starts behind each.
fn sweep_handoff(
    (seed, prior, depth): (u64, usize, usize),
    shape: Shape,
    handoff: Handoff,
    (draws, back): (u64, u64),
) -> Result<Handed, String> {
    use crate::host::duties::roll_tests::{reset, resumed_reason, started_kind, starts};
    let based = chained(seed, prior, shape, depth)?;
    reset();
    let whole = handed(&based, handoff, None)?;
    let machines = (starts(), started_kind(), resumed_reason());
    let mut handed_over = Handed::default();
    handed_over.lines.push(format!(
        "handoff seed {seed} prior {prior} depth {depth}: rounds {}..={} ledger {} publications {} History {} ended {} owner {} delivered, draining, withdrawn {:?} store writes {:?} transfer write {:?} machines {machines:?} refused starts, free slot {:?} reserves {:?} covers {}/{}",
        whole.first,
        whole.rounds,
        whole.acked.len(),
        whole.publications,
        whole.refused,
        whole.ended,
        name_of(whole.record.owner == Identity::standby().host),
        whole.rolled,
        whole.stores,
        whole.transfer,
        whole.stuck,
        whole.pool.reserves,
        whole.covers_acked,
        whole.covers.len(),
    ));
    judge("exit".to_owned(), &whole, &based, &mut handed_over);
    if names_c(&whole) != based.standby() {
        sweep_activation(&whole, &based, draws, &mut handed_over);
    }
    let delivered = whole.rolled[0].unwrap_or(whole.rounds);
    for round in delivered.saturating_sub(back).max(whole.first)..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..draws {
            let cut = Some((round - whole.first, cut_seed));
            let left = handed(&based, handoff, cut)
                .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            let landing = (left.image.clone(), commits(&left.store));
            if seen.contains(&landing) {
                continue;
            }
            seen.push(landing);
            let name = format!(
                "round {round} seed {cut_seed} waiting [{}]",
                regions(&left.waiting)
            );
            judge(name, &left, &based, &mut handed_over);
        }
    }
    let (from, to) = (whole.stores.0.unwrap_or(0), whole.stores.1);
    for nth in from..to {
        for commits in [false, true] {
            let left = halting((nth, commits), || handed(&based, handoff, None))
                .map_err(|failure| format!("store write {nth} commit {commits}: {failure}"))?;
            if !left.cut {
                return Err(format!(
                    "store write {nth} commit {commits}: the tenure ran on to {}",
                    left.ended
                ));
            }
            let name = format!("stop at store write {nth} commit {commits}");
            judge(name, &left, &based, &mut handed_over);
        }
        if based.shape.faults.is_some() {
            continue;
        }
        let left = parking(|| halting((nth, false), || handed(&based, handoff, None)))
            .map_err(|failure| format!("store write {nth} parked: {failure}"))?;
        let name = format!("stop at store write {nth} parked");
        judge_parked(name, &left, &based, &mut handed_over);
    }
    Ok(handed_over)
}

/// The request of the sweeps: a transfer delivered behind six acknowledged mutations.
const TRANSFER: Handoff = Handoff {
    at: 6,
    by: u64::MAX,
    restart: false,
    span: 60,
    foreign: false,
};

fn unmarked(name: &str, handed: &Handed) {
    assert_eq!(
        handed.marked, 0,
        "{name}: {} of {} cuts and stops are marked: {:#?}",
        handed.marked, handed.cuts, handed.lines
    );
}

#[test]
fn a_cut_or_a_stop_at_each_point_of_a_transfer_leaves_the_named_host_serving_the_ledger() {
    let handed = sweep_handoff((1, 1, 0), PLAIN, TRANSFER, (2, 4))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("transfer", &handed);
    assert!(handed.cuts > 20, "{}", handed.cuts);
    let phases = [
        "serving",
        "requested",
        "draining",
        "withdrawn",
        "transferred",
    ];
    for phase in phases {
        let judged = |key: &&String| key.starts_with(phase);
        assert!(
            handed.ends.keys().any(|key| judged(&key)),
            "{phase}: {:#?}",
            handed.ends
        );
    }
    // Both ends of the outgoing host's return: its takeover completes behind the target's preempt, and refuses
    // at its own holding ahead of it, where its restart follows.
    for took in ["completes", "refuses Holder(Own)"] {
        let returned = format!("undone: the takeover {took}; A ends Live");
        assert!(
            handed.ends.keys().any(|key| key.starts_with(&returned)),
            "{took}: {:#?}",
            handed.ends
        );
    }
}

/// The marked lines of `handed` that hold `mark`.
fn marked(handed: &Handed, mark: &str) -> usize {
    let holds = |line: &&String| line.contains("MARKS") && line.contains(mark);
    handed.lines.iter().filter(holds).count()
}

#[test]
fn a_handoff_back_from_the_target_holds_under_cuts_stops_and_covered_invalidates() {
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    // `early` arrives by the twelfth serving round, and `first` in the tenure's first serving turn.
    let early = Handoff { by: 12, ..TRANSFER };
    let first = Handoff { at: 0, ..TRANSFER };
    for (depth, shape, request) in [
        (1, PLAIN, early),
        (2, PLAIN, early),
        (0, covering, early),
        (1, covering, early),
        (2, covering, early),
        (1, PLAIN, first),
        (2, covering, first),
    ] {
        let handed = sweep_handoff((2, 0, depth), shape, request, (2, 1000))
            .unwrap_or_else(|failure| panic!("depth {depth}: {failure}"));
        unmarked("handoff", &handed);
        assert!(handed.cuts > 20, "depth {depth}: {}", handed.cuts);
        assert!(
            handed.lines[0].contains("ended Stopped"),
            "depth {depth}: {}",
            handed.lines[0]
        );
    }
}

#[test]
fn a_transfer_under_store_faults_leaves_the_named_host_serving_the_ledger() {
    for seed in [2, 3, 5] {
        let faulty = Shape {
            faults: Some(seed ^ 7),
            ..PLAIN
        };
        let handed = sweep_handoff((seed, 1, 0), faulty, TRANSFER, (2, 4))
            .unwrap_or_else(|failure| panic!("seed {seed}: {failure}"));
        unmarked("faults", &handed);
    }
}

/// A transfer request that names C reaches a tenure over a device one host reaches, whose record names no standby.
/// The request resumes `standby` at its first step with no drain stage, the tenure acknowledges every later
/// mutation, the record keeps its owner with no standby, and the restart serves the whole ledger.
#[test]
fn a_transfer_request_to_a_single_reach_owner_resumes_before_any_drain_and_the_tenure_serves_on() {
    use super::single_reach_tests::{enrolled, reach_of, restarts};
    use crate::host::duties::roll_tests::{reset, resumed_reason};
    let request = Handoff {
        span: 8,
        foreign: true,
        ..TRANSFER
    };
    for attached in [false, true] {
        let (volume, held) =
            enrolled(3, 1, reach_of(attached)).unwrap_or_else(|failure| panic!("{failure}"));
        let before = stored_record(&volume.0);
        let based = Based {
            volume,
            held,
            choices: Choices::of(3 ^ 0x5eed),
            fills: 1 << 20,
            acquire: Start::Single,
            shape: PLAIN,
            covered: Vec::new(),
        };
        reset();
        let left = handed(&based, request, None).unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(
            resumed_reason(),
            Some(crate::failover::report::Resume::Standby),
            "attached {attached}"
        );
        assert!(
            matches!(left.rolled, [Some(_), None, None]),
            "attached {attached}: {:?}",
            left.rolled
        );
        assert_eq!(
            left.acked.len(),
            request.at + request.span,
            "attached {attached}"
        );
        assert_eq!(
            (
                left.record.owner,
                left.record.standby,
                left.record.generation,
                left.transfer
            ),
            (before.owner, None, before.generation, None),
            "attached {attached}"
        );
        let (opened, history, incarnations) = restarts(&left.store, &left.media);
        let Opened::Live { served, .. } = opened else {
            panic!("attached {attached}: the restart ended {opened:?}{history}");
        };
        let (prefix, marks) = judged(&left, &based.held, &served);
        assert_eq!(
            (prefix, marks, incarnations),
            (Some(left.acked.len()), Vec::new(), 1),
            "attached {attached}"
        );
    }
}

/// Runs `body` with [`ABRUPT`] set: a handing tenure names its standby owner in the turn of an acknowledged
/// mutation, ahead of that mutation's seal.
fn abruptly<R>(body: impl FnOnce() -> R) -> R {
    struct Calm;
    impl Drop for Calm {
        fn drop(&mut self) {
            ABRUPT.set(false);
        }
    }
    let _calm = Calm;
    ABRUPT.set(true);
    body()
}

/// Each planted defect raises its mark through the sweep, and a sweep behind the plants raises none.
#[test]
fn control_each_planted_defect_of_a_handoff_is_marked() {
    use crate::host::duties::transfer_tests as driver;
    use crate::storage::warm_sim::ReplayPlant;
    let swept = |shape: Shape| sweep_handoff((1, 1, 0), shape, TRANSFER, (1, 2));
    let plain = || swept(PLAIN).unwrap_or_else(|failure| panic!("{failure}"));
    let emitting = driver::with_plant(driver::Plant::EmitAfterTransfer, plain);
    assert!(marked(&emitting, "EMIT") > 0, "{:#?}", emitting.lines);
    let abrupt = abruptly(plain);
    assert!(marked(&abrupt, "EXACT") > 0, "{:#?}", abrupt.lines);
    let dropped = planted(Planted::Replay(ReplayPlant::DropInserts), plain);
    assert!(marked(&dropped, "C: PREFIX") > 0 && marked(&dropped, "A: PREFIX") > 0);
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let paged =
        planted(Planted::Pages, || swept(covering)).unwrap_or_else(|failure| panic!("{failure}"));
    assert!(marked(&paged, "COVERED") > 0, "{:#?}", paged.lines);
    let early = Handoff { by: 12, ..TRANSFER };
    let refilled = planted(Planted::Pages, || {
        sweep_handoff((2, 0, 1), covering, early, (1, 2))
    })
    .unwrap_or_else(|failure| panic!("{failure}"));
    assert!(marked(&refilled, "REFILL") > 0, "{:#?}", refilled.lines);
    let unconditional = planted(Planted::Unconditional, plain);
    assert!(
        marked(&unconditional, "TWO") > 0,
        "{:#?}",
        unconditional.lines
    );
    let based = based(1, 1, PLAIN).unwrap_or_else(|failure| panic!("{failure}"));
    let exit = handed(&based, TRANSFER, None).unwrap_or_else(|failure| panic!("{failure}"));
    let (mut handed_over, mut marks) = (Handed::default(), Vec::new());
    quiet(
        names_c(&exit),
        &World::of(&exit),
        &mut handed_over,
        &mut marks,
    );
    assert!(
        marks.iter().any(|mark| mark.starts_with("ONE"))
            && marks.iter().any(|mark| mark.starts_with("WROTE")),
        "{marks:?}"
    );
    unmarked("behind the plants", &plain());
}
