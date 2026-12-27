//! Each case lands an earlier start's recorded write on the shared media behind a later tenure's writes and reads two keys back at the restarts that follow.

use super::*;
use crate::storage::device::sim::Attempt;

fn words(panic: Box<dyn std::any::Any + Send>) -> String {
    let text = panic.downcast_ref::<String>().cloned();
    text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default()
}

type Ended = Result<(Exit, bool), String>;

struct Ran {
    end: Ended,
    writes: Vec<Attempt>,
    /// `store` holds a snapshot of `volume.store` taken after `recover_tests::tenure` returns. It is `None` if execution ends before the snapshot.
    store: Option<Shared>,
    persisted: bool,
}

const ENDS: &str = "the process ends here";

thread_local! {
    static KILL: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    static LOCAL: Cell<bool> = const { Cell::new(false) };
    static SUBMIT_KILL: Cell<Option<usize>> = const { Cell::new(None) };
    static MEDIUM_KILL: Cell<Option<usize>> = const { Cell::new(None) };
    static SUBMIT_BASE: Cell<Option<usize>> = const { Cell::new(None) };
}

struct Killing {
    inner: Shared,
    registry: Control,
}

impl Killing {
    fn tick(&self) {
        let Some((left, device)) = KILL.get() else {
            return;
        };
        if left > 0 {
            KILL.set(Some((left - 1, device)));
            return;
        }
        KILL.set(None);
        if device {
            self.registry.borrow_mut().unwind = true;
        } else {
            std::panic::panic_any(ENDS);
        }
    }
}

impl crate::storage::store::Store for Killing {
    fn namespace(&self) -> crate::failover::records::Namespace {
        crate::storage::store::Store::namespace(&self.inner)
    }

    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.tick();
        let read = crate::storage::store::Store::read(&mut self.inner, key);
        self.tick();
        read
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.tick();
        let outcome = crate::storage::store::Store::write(&mut self.inner, key, write);
        self.tick();
        outcome
    }
}

fn copy_of(store: &Shared) -> Shared {
    Shared(Rc::new(RefCell::new(store.0.borrow().clone())))
}

fn recorded(
    plan: &Plan,
    bytes: u64,
    held: (Role, &Volume),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> (Ended, Vec<Attempt>) {
    let ran = ran(plan, bytes, held, script);
    (ran.end, ran.writes)
}

/// `writes` includes the probe's recorded attempts even if `run` unwinds. It is empty if `probe` is `None`.
fn ran(
    plan: &Plan,
    bytes: u64,
    (role, volume): (Role, &Volume),
    script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>),
) -> Ran {
    let probe: RefCell<Option<SimControl>> = RefCell::new(None);
    let kept: RefCell<Option<Shared>> = RefCell::new(None);
    let log = fresh_tests::Log::default();
    let run = AssertUnwindSafe(|| {
        let (storage, arena) = initialized(plan, role);
        let gate = HostGate::serving();
        let sim = SimConfig {
            seed: 7,
            capacity: bytes,
            queue_depth: 16,
            max_transfer: 262_144,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        let (disk, control) =
            sim_attached(sim, Rc::clone(&volume.media), facts_for(bytes, 262_144));
        control.record_attempts();
        if let Some(skips) = MEDIUM_KILL.take() {
            control.unwind_after(skips, Some(crate::storage::device::sim::Unwind::Submit));
        }
        *probe.borrow_mut() = Some(control.clone());
        let disk = reserving_as(disk, &volume.registry, fresh_own(), 1);
        let fencing = Driving::new(&control, []);
        let stepped = Stepped {
            inner: &fencing,
            registry: Rc::clone(&volume.registry),
        };
        let time = Rc::new(Cell::new(0_u64));
        let mut local = match role {
            Role::Fresh if !LOCAL.get() => fresh_tests::records(&log),
            _ => fresh_tests::holding(&log, fresh_tests::local_record()),
        };
        let store = Killing {
            inner: volume.store.clone(),
            registry: Rc::clone(&volume.registry),
        };
        let mut records = StoreClient::open(store, MemLog::default()).expect("the client opens");
        let limits = disk.reservation_limits().expect("a reserving driver");
        let fencer = Fencer::new(
            &gate,
            connected(disk, fresh_own()),
            limits,
            &arena,
            &stepped,
        );
        let mut attempts = RecoveryStatus::NO_ATTEMPT;
        let recovered = recover(
            (&gate, &Source::INITIAL),
            (role, reached_over(&volume.store)),
            (&inputs(), &[]),
            Sources {
                client: &mut records,
                local: &mut local,
                plane: &mut fresh_tests::plane(),
                refusals: &mut Refusals::default(),
            },
            fencer,
            serving_clock(&time),
            (&mut attempts, 0),
        );
        let recovered = recover_tests::tenure(recovered);
        KILL.set(None);
        SUBMIT_KILL.set(None);
        volume.registry.borrow_mut().unwind = false;
        *kept.borrow_mut() = Some(copy_of(&volume.store));
        let warm = recovered.warm().is_some();
        let acquired = Acquired {
            tenure: recovered,
            control,
            time,
            renewal: None,
        };
        let exit = served(plan, (&storage, volume), acquired, (1, Some(LAB)), script);
        (exit, warm)
    });
    let end = catch_unwind(run).map_err(words);
    KILL.set(None);
    SUBMIT_KILL.set(None);
    MEDIUM_KILL.set(None);
    volume.registry.borrow_mut().unwind = false;
    let writes = (probe.borrow().as_ref()).map_or_else(Vec::new, SimControl::attempts);
    Ran {
        end,
        writes,
        store: kept.into_inner(),
        persisted: log.borrow().contains(&"record"),
    }
}

fn unit_of(byte: u64) -> u64 {
    byte / IO_UNIT as u64
}

/// The first unit of the delta region and the unit past its end.
fn region(plan: &Plan) -> (u64, u64) {
    let layout = plan.layout();
    let units = layout.units;
    (units - delta_blocks(&layout), units)
}

fn kind(plan: &Plan, attempt: &Attempt) -> &'static str {
    let (from, to) = region(plan);
    let unit = unit_of(attempt.start);
    let zero = attempt.bytes.iter().all(|&byte| byte == 0);
    match unit {
        unit if unit < ROOT_UNITS => "root",
        unit if unit == ROOT_UNITS => "activation",
        unit if unit < from => "slot",
        unit if unit < to && zero => "clear",
        unit if unit < to => "block",
        _ => "payload",
    }
}

fn cut_in_its_first_format(plan: &Plan, bytes: u64) -> (Volume, Vec<Attempt>) {
    let ran = Volume::fresh(plan, bytes);
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let (end, attempts) = recorded(plan, bytes, (Role::Fresh, &ran), idle);
    assert_eq!(end, Ok((Exit::Stopped, false)), "the fresh tenure serves");
    let live = Volume {
        media: media(bytes),
        ..ran.copied()
    };
    (live, attempts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moment {
    AheadOfTenure,
    Open,
    Stored,
    Invalidated,
    Certified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Cut,
    Stop,
}

#[derive(Debug, Clone, Copy)]
struct Second {
    fillers: u8,
    settled: bool,
    moment: Moment,
    ending: Ending,
}

fn certified_to(volume: &Volume, head: u64) -> bool {
    last_suffix(volume).is_some_and(|suffix| suffix.certified >= head)
}

/// `second` runs one tenure of `role` over `live`: PUTs of key 1, `fillers` further keys and key 2, then an INVALIDATE of key 2, with `late` landed at `shape.moment`. With `settled`, the INVALIDATE waits until the record certifies every PUT. Returns the volume the next start finds and the record's suffix beside the log's idle flag, head and durable position at the landing.
fn second(
    plan: &Plan,
    bytes: u64,
    role: Role,
    live: &Volume,
    late: &[Attempt],
    shape: Second,
) -> Result<(Volume, String, Vec<Attempt>), String> {
    let mut keys = vec![1_u8];
    keys.extend(3..3 + shape.fillers);
    keys.push(2);
    if shape.moment == Moment::AheadOfTenure {
        late.iter().for_each(|attempt| attempt.land(&live.media));
    }
    let (mut upload, mut done, mut phase, mut rounds) = (None, 0_usize, 0_u8, 0_u64);
    let (mut sent, mut cut, mut seen) = (false, None::<Volume>, String::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        if phase == 9 {
            return;
        }
        rounds += 1;
        assert!(
            rounds <= CEILING_ROUNDS + 1_000,
            "the tenure stalled in phase {phase}"
        );
        let log = round
            .storage
            .with_suffix(|log| (log.idle(), log.head(), log.durable()));
        let head = log.as_ref().map_or(0, |&(_, head, _)| head);
        let mut land = |at: Moment, ends: bool| {
            if shape.moment == at {
                late.iter()
                    .for_each(|attempt| round.control.land_attempt(attempt));
                seen = format!("{:?} {log:?}", last_suffix(live));
            }
            if ends {
                if shape.ending == Ending::Cut {
                    round.control.cut(7);
                    cut = Some(live.copied());
                }
                round.stop.store(true, Ordering::Relaxed);
            }
            ends
        };
        match phase {
            0 => {
                if live.shard().checkpoint.is_some() && last_suffix(live).is_some() {
                    land(Moment::Open, false);
                    phase = 1;
                }
            }
            1 => {
                let Some(&key) = keys.get(done) else {
                    if !shape.settled || certified_to(live, head) {
                        land(Moment::Stored, false);
                        phase = 2;
                    }
                    return;
                };
                let object = (object_key(key), 0);
                let bytes = body(FIRST, key, 0);
                let client = &mut round.clients[0];
                if let (Some(outcome), _) = put(client, &mut upload, object, &bytes, round.now) {
                    assert_eq!(outcome, UploadOutcome::Published);
                    done += 1;
                }
            }
            2 => {
                let client = &mut round.clients[0];
                sent = sent || client.invalidate(object_key(2), 0, 0).is_ok();
                if client.take_invalidated().is_some() {
                    phase = 3;
                }
            }
            3 => {
                if journal_at_rest(round) {
                    let ends = shape.moment != Moment::Certified;
                    phase = if land(Moment::Invalidated, ends) {
                        9
                    } else {
                        4
                    };
                }
            }
            _ => {
                if certified_to(live, head) && land(Moment::Certified, true) {
                    phase = 9;
                }
            }
        }
    };
    let (end, writes) = recorded(plan, bytes, (role, live), script);
    if !matches!(end, Ok((_, false))) {
        return Err(shown(end));
    }
    let next = cut.unwrap_or_else(|| live.copied());
    Ok((next, seen, writes))
}

fn shown(end: Ended) -> String {
    match end {
        Ok((exit, warm)) => format!("{exit:?} warm={warm}"),
        Err(words) => words.chars().take(110).collect(),
    }
}

/// One restart over `volume` that GETs key 1 and key 2: its end, then each GET as `own`, `missing` or its outcome and length.
fn read_two(plan: &Plan, bytes: u64, volume: &Volume) -> (String, Vec<String>) {
    let (mut fetch, mut served, mut rounds) = (None, Vec::new(), 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        let key = [1_u8, 2][served.len().min(1)];
        if served.len() == 2 || rounds > 50_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let got = get(
            &mut round.clients[0],
            &mut fetch,
            object_key(key),
            round.now,
        );
        if let Some((outcome, bytes)) = got {
            served.push(match outcome {
                Fetched::Complete if bytes == body(FIRST, key, 0) => "own".to_owned(),
                Fetched::Missing => "missing".to_owned(),
                other => format!("{other:?}/{}", bytes.len()),
            });
        }
    };
    let (end, _) = recorded(plan, bytes, (Role::Restart, volume), script);
    (shown(end), served)
}

fn late_writes(plan: &Plan, first: &[Attempt]) -> Vec<(String, Vec<Attempt>)> {
    let of = |kind_of: &str| -> Vec<Attempt> {
        (first.iter())
            .filter(|attempt| kind(plan, attempt) == kind_of)
            .cloned()
            .collect()
    };
    let (activation, clears, roots) = (of("activation"), of("clear"), of("root"));
    assert_eq!(
        (activation.len(), clears.len(), roots.len()),
        (1, 0, 2),
        "the first format writes its activation record and two roots"
    );
    let mut late = vec![("activation".to_owned(), activation)];
    for root in &roots {
        late.push((format!("root@{}", unit_of(root.start)), vec![root.clone()]));
    }
    late.push(("roots".to_owned(), roots));
    late
}

fn formatting(plan: &Plan, writes: &[Attempt]) -> Vec<Attempt> {
    (writes.iter())
        .filter(|attempt| matches!(kind(plan, attempt), "activation" | "clear" | "root"))
        .cloned()
        .collect()
}

fn blank_with(bytes: u64, lists: &[&[Attempt]]) -> Media {
    let media = media(bytes);
    for attempt in lists.iter().flat_map(|list| list.iter()) {
        attempt.land(&media);
    }
    media
}

fn named(plan: &Plan, attempt: Option<&Attempt>) -> String {
    attempt.map_or_else(
        || "none".to_owned(),
        |attempt| format!("{}@{}", kind(plan, attempt), unit_of(attempt.start)),
    )
}

fn cut_at_once(plan: &Plan, bytes: u64, volume: &Volume) -> (String, Volume) {
    let mut cut = None::<Volume>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_none() {
            round.control.cut(7);
            cut = Some(volume.copied());
        }
        round.stop.store(true, Ordering::Relaxed);
    };
    let (end, _) = recorded(plan, bytes, (Role::Restart, volume), script);
    (shown(end), cut.unwrap_or_else(|| volume.copied()))
}

const AT_REST: Second = Second {
    fillers: 0,
    settled: false,
    moment: Moment::Invalidated,
    ending: Ending::Cut,
};

struct Killed {
    line: String,
    unwound: u32,
    held: bool,
    pair: bool,
}

fn kill_history(
    plan: &Plan,
    bytes: u64,
    (first_at, second_at): (usize, usize),
    (short, late): (bool, u8),
) -> Killed {
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let scratch = Volume::fresh(plan, bytes);
    let first = ran(plan, bytes, (Role::Fresh, &scratch), idle);
    assert_eq!(
        first.end,
        Ok((Exit::Stopped, false)),
        "the fresh tenure serves"
    );
    let w = formatting(plan, &first.writes);
    let first_at = first_at.min(w.len());
    let store = first.store.expect("the fresh sequence returned");
    let registry = Rc::clone(&scratch.registry);
    let again = Volume {
        store: copy_of(&store),
        media: blank_with(bytes, &[&w[..first_at]]),
        registry: Rc::clone(&registry),
    };
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let second_ran = ran(plan, bytes, (Role::Restart, &again), idle);
    let v = formatting(plan, &second_ran.writes);
    let second_at = second_at.min(v.len());
    let (in_first, in_second) = (w.get(first_at), v.get(second_at));
    let mut line = format!(
        "KILL first={first_at}/{} second={second_at}/{} short={short} late={late} in1={} in2={} | second {}",
        w.len(),
        v.len(),
        named(plan, in_first),
        named(plan, in_second),
        shown(second_ran.end.clone()),
    );
    let mut unwound = u32::from(second_ran.end.is_err());
    let Some(store) = second_ran.store else {
        return Killed {
            line: format!("{line} | the second sequence did not return"),
            unwound,
            held: false,
            pair: false,
        };
    };
    let media = blank_with(bytes, &[&w[..first_at], &v[..second_at]]);
    if matches!(late, 1 | 5) {
        in_first
            .into_iter()
            .for_each(|attempt| attempt.land(&media));
    }
    let ids = crate::storage::volume_fixture::root_formats(&media, 4096);
    let pair = matches!(ids, [Some(a), Some(b)] if a != b);
    line = format!("{line} | two IDs under the cold start: {pair}");
    let mut current = Volume {
        store,
        media,
        registry,
    };
    if short {
        let (end, next) = cut_at_once(plan, bytes, &current);
        unwound += u32::from(end.starts_with("the "));
        line = format!("{line} | short {end}");
        current = next;
    }
    let land_behind = |volume: &Volume| {
        if matches!(late, 2 | 4) {
            in_first
                .into_iter()
                .for_each(|attempt| attempt.land(&volume.media));
        }
        if matches!(late, 3..=5) {
            in_second
                .into_iter()
                .for_each(|attempt| attempt.land(&volume.media));
        }
    };
    if short {
        land_behind(&current);
    }
    match second(plan, bytes, Role::Restart, &current, &[], AT_REST) {
        Ok((next, _, _)) => {
            line = format!("{line} | serving ok");
            current = next;
        }
        Err(words) => {
            unwound += 1;
            line = format!("{line} | serving {words}");
        }
    }
    if !short {
        land_behind(&current);
    }
    let ids = crate::storage::volume_fixture::root_formats(&current.media, 4096);
    let behind = matches!(ids, [Some(a), Some(b)] if a != b);
    line = format!("{line} | two IDs at rest: {behind}");
    let mut held = true;
    for _ in 0..2 {
        let (end, gets) = read_two(plan, bytes, &current);
        unwound += u32::from(end.starts_with("the "));
        held &= reads_hold(&gets);
        line = format!("{line} | read {end} {gets:?}");
    }
    Killed {
        line,
        unwound,
        held,
        pair,
    }
}

fn own_holds(volume: &Volume) -> bool {
    let registry = volume.registry.borrow();
    (registry.entries.iter()).any(|entry| entry.holder && entry.pair == fresh_own())
}

#[derive(Debug, Clone, Copy)]
enum Point {
    Request(usize),
    Behind(usize),
    Command(usize),
    Medium(usize),
}

type Pointed = fn(usize) -> Point;

const POINTS: [(Pointed, usize); 4] = [
    (Point::Request, 600),
    (Point::Behind, 600),
    (Point::Command, 40),
    (Point::Medium, 12),
];

fn arm(point: Point) {
    match point {
        Point::Request(at) => KILL.set(Some((at, false))),
        Point::Behind(at) => KILL.set(Some((at, true))),
        Point::Command(at) => {
            SUBMIT_BASE.set(None);
            SUBMIT_KILL.set(Some(at));
        }
        Point::Medium(at) => MEDIUM_KILL.set(Some(at)),
    }
}

struct Stepped<'c> {
    inner: &'c dyn crate::storage::ServingClock,
    registry: Control,
}

impl crate::storage::ServingClock for Stepped<'_> {
    fn now_us(&self) -> Option<u64> {
        if let Some(at) = SUBMIT_KILL.get()
            && let Ok(mut registry) = self.registry.try_borrow_mut()
        {
            let logged = registry.log.len();
            let base = SUBMIT_BASE.get().unwrap_or(logged);
            SUBMIT_BASE.set(Some(base));
            if logged == base + at {
                SUBMIT_KILL.set(None);
                registry.unwind = true;
            }
        }
        self.inner.now_us()
    }
}

struct Cut {
    unwound: bool,
    attempts: u32,
    holds: bool,
    parks: u32,
    reads: Option<Vec<String>>,
    words: String,
}

fn cut_at(plan: &Plan, bytes: u64, held: (Role, &Volume), point: Point) -> Option<(Cut, bool)> {
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    arm(point);
    let ran = ran(plan, bytes, held, idle);
    let words = ran.end.err()?;
    let cut = Cut {
        unwound: words.contains("Rerun(Unwound)"),
        attempts: held.1.shard().attempts,
        holds: own_holds(held.1),
        parks: 0,
        reads: None,
        words: format!("{point:?} ended {words}"),
    };
    Some((cut, ran.persisted))
}

fn fresh_cut(plan: &Plan, bytes: u64, point: Point) -> Option<Cut> {
    let volume = Volume::fresh(plan, bytes);
    let (mut cut, mut local) = cut_at(plan, bytes, (Role::Fresh, &volume), point)?;
    for _ in 0..3 {
        let attempts = volume.shard().attempts;
        let role = if attempts == 0 {
            Role::Fresh
        } else {
            Role::Restart
        };
        LOCAL.set(local);
        let next = second(plan, bytes, role, &volume, &[], AT_REST);
        LOCAL.set(false);
        local = local || attempts > 0;
        match next {
            Ok((next, _, _)) => {
                cut.reads = Some(read_two(plan, bytes, &next).1);
                break;
            }
            Err(words) => {
                cut.parks += u32::from(words.contains("Refused(Restart(Unheld))"));
                cut.words = format!("{}, then {words}", cut.words);
            }
        }
    }
    Some(cut)
}

fn restart_cut(plan: &Plan, bytes: u64, point: Point) -> Option<Cut> {
    let fresh = Volume::fresh(plan, bytes);
    let (volume, _, _) =
        second(plan, bytes, Role::Fresh, &fresh, &[], AT_REST).expect("the fresh tenure serves");
    let (mut cut, _) = cut_at(plan, bytes, (Role::Restart, &volume), point)?;
    let (end, gets) = read_two(plan, bytes, &volume);
    cut.words = format!("{}, then {end}", cut.words);
    cut.reads = (end == "Stopped warm=true").then_some(gets);
    Some(cut)
}

fn reads_hold(gets: &[String]) -> bool {
    matches!(gets, [first, second] if matches!(first.as_str(), "own" | "missing") && second == "missing")
}

#[test]
fn a_late_write_of_a_cut_first_format_brings_back_no_object_behind_its_acknowledged_invalidate() {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let moments = [
        Moment::AheadOfTenure,
        Moment::Open,
        Moment::Stored,
        Moment::Invalidated,
        Moment::Certified,
    ];
    let mut histories = 0_u32;
    for moment in moments {
        for ending in [Ending::Cut, Ending::Stop] {
            let (_, first) = cut_in_its_first_format(&plan, bytes);
            for (name, late) in late_writes(&plan, &first) {
                let (live, _) = cut_in_its_first_format(&plan, bytes);
                let shape = Second {
                    fillers: 2,
                    settled: false,
                    moment,
                    ending,
                };
                let (next, _, _) = second(&plan, bytes, Role::Restart, &live, &late, shape)
                    .expect("the second tenure serves");
                let case = format!("{name} at {moment:?}, {ending:?}");
                for start in 0..2 {
                    let (end, gets) = read_two(&plan, bytes, &next);
                    assert_eq!(end, "Stopped warm=true", "{case}, restart {start}");
                    assert!(reads_hold(&gets), "{case}, restart {start}: {gets:?}");
                }
                histories += 1;
            }
        }
    }
    assert_eq!(histories, 40);
}

#[test]
fn two_formats_cut_at_each_of_their_writes_serve_at_the_next_start_with_the_write_in_flight_landed_late()
 {
    let config = six_keys();
    let plan = planned(&config).expect("the configuration of six keys plans");
    let bytes = config.volume_bytes;
    let (mut histories, mut pairs) = (0_u32, 0_u32);
    for first_at in 0..=3 {
        for second_at in 0..=2 {
            for short in [false, true] {
                for late in 0..6_u8 {
                    let killed = kill_history(&plan, bytes, (first_at, second_at), (short, late));
                    assert_eq!(killed.unwound, 0, "{}", killed.line);
                    assert!(killed.held, "{}", killed.line);
                    histories += 1;
                    pairs += u32::from(killed.pair);
                }
            }
        }
    }
    assert_eq!(
        (histories, pairs),
        (144, 4),
        "four histories put roots of two format IDs under a cold start"
    );
}

#[test]
fn a_fresh_sequence_cut_at_each_request_and_each_command_reruns_serves_or_stays_unheld() {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let (mut reran, mut restarted, mut unheld) = (0_u32, 0_u32, 0_u32);
    for (point, most) in POINTS {
        for at in 0..most {
            let Some(cut) = fresh_cut(&plan, config.volume_bytes, point(at)) else {
                break;
            };
            assert!(cut.unwound, "{}", cut.words);
            let served = cut.reads.as_deref().is_some_and(reads_hold);
            match (cut.attempts, cut.holds) {
                (0, _) => reran += u32::from(served),
                (_, true) => restarted += u32::from(served),
                (_, false) => unheld += u32::from(cut.parks == 3 && cut.reads.is_none()),
            }
            let follows = served || (cut.attempts > 0 && !cut.holds && cut.parks == 3);
            assert!(follows, "{}: {:?}", cut.words, cut.reads);
        }
    }
    assert!(
        reran > 0 && restarted > 0 && unheld > 0,
        "{reran} reran, {restarted} restarted, {unheld} stayed unheld"
    );
}

#[test]
fn a_restart_sequence_cut_at_each_request_and_each_command_serves_at_the_next_start() {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let mut cuts = 0_u32;
    for (point, most) in POINTS {
        for at in 0..most {
            let Some(cut) = restart_cut(&plan, config.volume_bytes, point(at)) else {
                break;
            };
            assert!(cut.unwound && cut.holds, "{}", cut.words);
            assert_eq!(
                cut.reads,
                Some(vec!["own".to_owned(), "missing".to_owned()]),
                "{}",
                cut.words
            );
            cuts += 1;
        }
    }
    assert!(cuts > 8, "{cuts} cuts");
}

fn zeroed_for_a_rerun(plan: &Plan, bytes: u64) -> (Volume, Vec<Attempt>) {
    let first = Volume::fresh(plan, bytes);
    let longer = Second {
        fillers: 3,
        ..AT_REST
    };
    let (written, _, _) = second(plan, bytes, Role::Fresh, &first, &[], longer)
        .expect("the first record's tenure serves");
    let again = Volume {
        media: Rc::clone(&written.media),
        ..Volume::fresh(plan, bytes)
    };
    zero(&again, 0..ROOT_UNITS);
    let idle = &mut |round: &mut Round<'_, '_>| round.stop.store(true, Ordering::Relaxed);
    let cleared = ran(plan, bytes, (Role::Fresh, &again), idle);
    let words = cleared
        .end
        .expect_err("the start that zeroed a unit ends for a rerun");
    assert!(
        words.starts_with("the bring-up ended Rerun(Cleared)"),
        "{words}"
    );
    let clears = (cleared.writes.iter())
        .filter(|attempt| kind(plan, attempt) == "clear")
        .cloned()
        .collect();
    (again, clears)
}

#[test]
fn a_clear_of_a_start_that_ended_for_a_rerun_brings_back_no_object_where_it_lands_late() {
    let config = lab();
    let plan = planned(&config).expect("the lab configuration plans");
    let bytes = config.volume_bytes;
    let (_, clears) = zeroed_for_a_rerun(&plan, bytes);
    let moments = [
        Moment::Open,
        Moment::Stored,
        Moment::Invalidated,
        Moment::Certified,
    ];
    let (mut histories, mut refused, mut lost) = (0_u32, 0_u32, 0_u32);
    for moment in moments {
        for ending in [Ending::Cut, Ending::Stop] {
            for index in 0..=clears.len() {
                let (again, clears) = zeroed_for_a_rerun(&plan, bytes);
                let late = clears
                    .get(index)
                    .map_or(clears.clone(), |one| vec![one.clone()]);
                let shape = Second {
                    fillers: 2,
                    settled: false,
                    moment,
                    ending,
                };
                let (next, _, _) = second(&plan, bytes, Role::Restart, &again, &late, shape)
                    .expect("the tenure behind the rerun serves");
                let case = format!("write {index} at {moment:?}, {ending:?}");
                let (end, gets) = read_two(&plan, bytes, &next);
                histories += 1;
                if end.starts_with("the bring-up ended Held") {
                    refused += 1;
                    continue;
                }
                assert_eq!(end, "Stopped warm=true", "{case}");
                assert!(reads_hold(&gets), "{case}: {gets:?}");
                lost += u32::from(gets[0] == "missing");
            }
        }
    }
    assert_eq!(
        (clears.len(), histories, refused, lost),
        (2, 24, 12, 2),
        "two zero writes; of 24 histories 12 refuse the warm load and 2 lose key 1 with the tail"
    );
}
