use std::cell::RefCell;
use std::time::Instant;

use super::*;
use crate::soak_tests::printed;
use crate::storage::DeviceStatus;
use crate::storage::owner_fixture::{Fault, arena_on, heap_storage_on, writes_from};

const WIDE: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    patience: Duration::from_millis(400),
};

const PAYLOAD: u64 = crate::storage::TEST_METADATA_UNITS * crate::storage::IO_UNIT as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    None,
    Interrupted,
    Receipt,
    Inconclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Second {
    None,
    Bytes,
    Changed,
    Misdirected,
    Short,
    Failed,
    Stalled,
    Untracked,
    FillWrite,
    Credits,
    Holder,
    Registrant,
}

#[derive(Clone, Default)]
struct Tape {
    bytes: Rc<RefCell<Vec<u8>>>,
    shut: Rc<Cell<bool>>,
    choke: Rc<Cell<bool>>,
    choked: Rc<Cell<u32>>,
}

impl Write for Tape {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.shut.get() {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.choke.get() {
            self.choked.set(self.choked.get() + 1);
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        Ok(())
    }
}

impl Tape {
    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8(self.bytes.borrow().clone()).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

type Taped<'s, 'a> = Plain<'s, 'a, Tape>;

#[derive(Debug, Clone)]
struct Seen {
    at_first: Option<SoakFailure>,
    named: Option<SoakFailure>,
    replaced: Option<SoakFailure>,
    live: usize,
    drained: bool,
    reached: bool,
    cancels: u32,
    receipt: Vec<String>,
}

thread_local! {
    static CANCELS: Cell<u32> = const { Cell::new(0) };
}

fn note_cancel(_: &crate::soak::monitor::Read) {
    CANCELS.set(CANCELS.get() + 1);
}

fn watched<'s, 'a, W: Write>(
    mut soak: Plain<'s, 'a, W>,
) -> Ended<'s, 'a, TestPlatform, SimDisk, W> {
    CANCELS.set(0);
    soak.observe_cancel = Some(note_cancel);
    soak.close()
}

fn ground() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (
        heap_storage_on(512 << 10, 64 << 10),
        arena_on(TestPlatform::heap(4096), 16, 8),
    )
}

fn act(failure: Option<SoakFailure>) -> &'static str {
    let Some(failure) = failure else {
        return "pass";
    };
    let text = failure.remedy(Reach::Shared);
    if text.starts_with("keep the receipt, the file of its name with .partial behind it") {
        "keep"
    } else if text.starts_with("this run proves nothing about the volume")
        || text.starts_with("this run is no verdict on the volume")
    {
        "again"
    } else {
        "step"
    }
}

fn kind_of(failure: Option<SoakFailure>) -> String {
    let text = format!("{failure:?}");
    let cut = text.find([' ', '{', ')']).unwrap_or(text.len());
    text[..cut].trim_start_matches("Some(").to_owned()
}

fn taped<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    config: SoakConfig,
    tape: &Tape,
) -> (Taped<'s, 'a>, SimControl) {
    let Device { volume, control } = Device::new(storage, arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, config, tape.clone());
    soak.device = Some(control.clone());
    (soak, control)
}

fn warm(soak: &mut Taped<'_, '_>, steps: usize) {
    for _ in 0..steps {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "premise: the warm steps fail nothing");
}

fn settle(soak: &mut Taped<'_, '_>) {
    for _ in 0..4_000 {
        if soak.reads.is_empty() {
            break;
        }
        soak.poll();
    }
    assert!(soak.reads.is_empty(), "premise: every read settled");
    assert_eq!(soak.failure(), None, "premise: settling fails nothing");
}

fn hold_read<W: Write>(soak: &mut Plain<'_, '_, W>, control: &SimControl) -> CommandToken {
    for _ in 0..10_000 {
        let before = last_read(control);
        let _ = soak.step();
        if let Some(token) = last_read(control).filter(|token| Some(*token) != before)
            && control.try_hold(token).is_ok()
        {
            return token;
        }
    }
    panic!("premise: the soak issued a read the device holds");
}

fn wrong_read(soak: &mut Taped<'_, '_>, control: &SimControl, keep_off: bool) {
    settle(soak);
    for n in 0..WIDE.keys.get() {
        soak.misremember(n, 1, 0);
    }
    soak.device = None;
    for _ in 0..4_000 {
        if !soak.reads.is_empty() {
            break;
        }
        let _ = soak.step();
    }
    assert!(!soak.reads.is_empty(), "premise: a read is live");
    assert_eq!(soak.failure(), None, "premise: the live read is unjudged");
    if !keep_off {
        soak.device = Some(control.clone());
    }
}

fn hold_fill_write(soak: &mut Taped<'_, '_>, control: &SimControl) -> CommandToken {
    let mut seen: std::collections::HashSet<_> =
        writes_from(control, PAYLOAD).into_iter().collect();
    (0..10_000)
        .find_map(|_| {
            let _ = soak.step();
            let fresh: Vec<_> = writes_from(control, PAYLOAD)
                .into_iter()
                .filter(|token| seen.insert(*token))
                .collect();
            fresh
                .into_iter()
                .rev()
                .find(|&token| control.try_hold(token).is_ok())
        })
        .expect("premise: a fill's write reached the device")
}

fn fault_of(second: Second) -> Fault {
    match second {
        Second::Changed => Fault::CorruptSuccess,
        Second::Misdirected => Fault::MisdirectedRead { source: PAYLOAD },
        Second::Short => Fault::Short { units: 0 },
        Second::Failed | Second::FillWrite => Fault::Status(DeviceStatus::Kernel(-5)),
        other => panic!("no device fault for {other:?}"),
    }
}

fn record_first(soak: &mut Taped<'_, '_>, tape: &Tape, first: First) {
    match first {
        First::None => {}
        First::Interrupted => soak.interrupt(),
        First::Receipt => {
            tape.shut.set(true);
            soak.checkpoint();
        }
        First::Inconclusive => {
            let refused = (0..4_000).find_map(|_| soak.step().err());
            assert_eq!(
                refused,
                Some(Inconclusive::Ledger),
                "premise: a full ledger"
            );
        }
    }
}

fn plain(first: First, second: Second, seed: u64, narrowed: bool) -> Seen {
    let narrow = narrowed || (first == First::Inconclusive && second != Second::Bytes);
    let config = SoakConfig {
        seed,
        capacity: if narrow { 1 } else { WIDE.capacity },
        pressure: if narrow { 1 } else { WIDE.pressure },
        ..WIDE
    };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    let mut other = (second == Second::Credits).then(|| storage.register().unwrap());
    let mut leases = Vec::new();
    if !narrow {
        warm(&mut soak, 200);
    }
    let mut held = None;
    match second {
        Second::None | Second::Credits if narrow => held = Some(hold_read(&mut soak, &control)),
        Second::None | Second::Credits => {}
        Second::Bytes if narrow => {
            held = Some(hold_read(&mut soak, &control));
            for read in &mut soak.reads {
                read.generation = read.generation.wrapping_add(1);
            }
        }
        Second::Bytes => wrong_read(&mut soak, &control, first == First::Inconclusive),
        Second::Changed | Second::Misdirected | Second::Short | Second::Failed => {
            let token = hold_read(&mut soak, &control);
            control.fault(token, fault_of(second));
            held = Some(token);
        }
        Second::Stalled => {
            hold_read(&mut soak, &control);
        }
        Second::Untracked => held = Some(hold_read(&mut soak, &control)),
        Second::FillWrite => {
            let token = hold_fill_write(&mut soak, &control);
            control.fault(token, fault_of(second));
            held = Some(token);
        }
        Second::Holder | Second::Registrant => panic!("the reserving script plants {second:?}"),
    }
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure ahead of the first"
    );
    record_first(&mut soak, &tape, first);
    soak.device = Some(control.clone());
    let (at_first, live) = (soak.failure(), soak.reads.len());
    if second == Second::Stalled {
        std::thread::sleep(config.patience + Duration::from_millis(100));
    }
    if second == Second::Untracked {
        soak.reads.pop();
    }
    if let Some(other) = other.as_mut() {
        let mut open = (0..WIDE.keys.get()).filter(|&n| soak.is_published(n));
        let lease = open.find_map(|n| other.lookup(&key(n), 4, &mut WorkBudget::new(1 << 16)).ok());
        leases.push(lease.expect("premise: a second reader's lease"));
    }
    if let Some(token) = held {
        control.release(token);
    }
    let ended = watched(soak);
    drop(leases);
    Seen {
        at_first,
        named: ended.failure,
        replaced: ended.replaced,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        reached: true,
        cancels: CANCELS.get(),
        receipt: tape.lines(),
    }
}

fn reserved(first: First, second: Second, seed: u64, _narrowed: bool) -> Seen {
    use crate::failover::evidence::Registrant;
    let (storage, _) = ground();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let tape = Tape::default();
    let config = SoakConfig {
        seed,
        patience: Duration::from_secs(10),
        ..WIDE
    };
    let (mut soak, _control, registry) = serving(&storage, &arena, config, tape.clone());
    leave_a_report_out(&mut soak, &registry);
    match first {
        First::None => {}
        First::Interrupted => soak.interrupt(),
        First::Receipt => {
            tape.shut.set(true);
            soak.checkpoint();
        }
        First::Inconclusive => panic!("no full ledger on the reserving script"),
    }
    let (at_first, live) = (soak.failure(), soak.reads.len());
    match second {
        Second::None => {}
        Second::Holder => another_host_holds(&registry),
        Second::Registrant => registry.borrow_mut().entries.push(Registrant {
            cntlid: 11,
            holder: false,
            pair: crate::storage::gate_fixture::foreign(),
        }),
        other => panic!("the plain script plants {other:?}"),
    }
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    Seen {
        at_first,
        named: ended.failure,
        replaced: ended.replaced,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        reached: true,
        cancels: 0,
        receipt: tape.lines(),
    }
}

fn ahead(first: First, second: Second, seed: u64, _narrowed: bool) -> Seen {
    if first == First::None {
        return plain(First::None, second, seed, true);
    }
    assert_eq!(first, First::Inconclusive, "the refused step is the first");
    let config = SoakConfig {
        seed,
        capacity: 1,
        pressure: 1,
        ..WIDE
    };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    let mut other = (second == Second::Credits).then(|| storage.register().unwrap());
    let mut leases = Vec::new();
    let token = match second {
        Second::FillWrite => hold_fill_write(&mut soak, &control),
        _ => hold_read(&mut soak, &control),
    };
    let held_at = Instant::now();
    match second {
        Second::None | Second::Stalled | Second::Credits => {}
        Second::Bytes => {
            for read in &mut soak.reads {
                read.generation = read.generation.wrapping_add(1);
            }
        }
        Second::Changed
        | Second::Misdirected
        | Second::Short
        | Second::Failed
        | Second::FillWrite => control.fault(token, fault_of(second)),
        other => panic!("the refused step's cut has no plant for {other:?}"),
    }
    if let Some(other) = other.as_mut() {
        let mut open = (0..WIDE.keys.get()).filter(|&n| soak.is_published(n));
        let lease = open.find_map(|n| other.lookup(&key(n), 4, &mut WorkBudget::new(1 << 16)).ok());
        leases.push(lease.expect("premise: a second reader's lease"));
    }
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure ahead of the refused step"
    );
    let stalls = second == Second::Stalled;
    if stalls {
        std::thread::sleep(Duration::from_millis(150));
    }
    let releases = !matches!(second, Second::Stalled | Second::Credits);
    let until = held_at + config.patience + Duration::from_millis(30);
    let (fired, turn) = (Rc::new(Cell::new(None::<u32>)), Rc::new(Cell::new(0_u32)));
    let (device, seen, at) = (control.clone(), Rc::clone(&fired), Rc::clone(&turn));
    AT_FLUSH.set(Some(Box::new(move || {
        if seen.get().is_some() {
            return false;
        }
        seen.set(Some(at.get()));
        if stalls {
            std::thread::sleep(until.saturating_duration_since(Instant::now()));
        }
        if releases {
            device.release(token);
        }
        true
    })));
    let mut refused = None;
    for n in 1..=4_000_u32 {
        turn.set(n);
        let stepped = soak.step();
        if soak.failure().is_some() {
            refused = stepped.err();
            break;
        }
    }
    AT_FLUSH.take();
    let reached = refused == Some(Inconclusive::Ledger) && fired.get() == Some(turn.get());
    let (at_first, live) = (soak.failure(), soak.reads.len());
    if second == Second::Credits {
        control.release(token);
    }
    let ended = watched(soak);
    drop(leases);
    Seen {
        at_first,
        named: ended.failure,
        replaced: ended.replaced,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        reached,
        cancels: CANCELS.get(),
        receipt: tape.lines(),
    }
}

fn ended_as(
    soak: Taped<'_, '_>,
    tape: &Tape,
    at_first: Option<SoakFailure>,
    reached: bool,
) -> Seen {
    let live = soak.reads.len();
    let ended = watched(soak);
    Seen {
        at_first,
        named: ended.failure,
        replaced: ended.replaced,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        reached,
        cancels: CANCELS.get(),
        receipt: tape.lines(),
    }
}

fn same_poll(second: Second, seed: u64) -> Seen {
    let config = SoakConfig {
        seed,
        capacity: 1,
        pressure: 1,
        ..WIDE
    };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    let token = hold_read(&mut soak, &control);
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure ahead of the release"
    );
    control.fault(token, fault_of(second));
    control.release(token);
    let mut refused = None;
    for _ in 0..4_000 {
        let stepped = soak.step();
        if soak.failure().is_some() {
            refused = stepped.err();
            break;
        }
    }
    let at_first = soak.failure();
    let reached = refused == Some(Inconclusive::Ledger) && kind_of(at_first) != "Inconclusive";
    ended_as(soak, &tape, at_first, reached)
}

fn same_cut(second: Second, seed: u64) -> Seen {
    let config = SoakConfig { seed, ..WIDE };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    warm(&mut soak, 200);
    let token = hold_read(&mut soak, &control);
    control.fault(token, fault_of(second));
    assert_eq!(soak.failure(), None, "premise: no failure ahead of the cut");
    let (device, mut out) = (control.clone(), Some(token));
    AT_FLUSH.set(Some(Box::new(move || match out.take() {
        Some(token) => {
            device.release(token);
            true
        }
        None => false,
    })));
    tape.choke.set(true);
    soak.checkpoint();
    AT_FLUSH.take();
    let at_first = soak.failure();
    let reached = tape.choked.get() > 0;
    ended_as(soak, &tape, at_first, reached)
}

fn reversed(first: First) -> Seen {
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, _control) = taped(&storage, &arena, WIDE, &tape);
    for _ in 0..4_000 {
        for n in 0..WIDE.keys.get() {
            soak.misremember(n, 1, 0);
        }
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let at_first = soak.failure();
    assert!(
        matches!(at_first, Some(SoakFailure::Bytes { .. })),
        "premise: the run recorded a wrong read: {at_first:?}"
    );
    record_first(&mut soak, &tape, first);
    ended_as(soak, &tape, at_first, true)
}

fn strict() -> bool {
    std::env::var_os("OAR13_STRICT").is_some()
}

fn counter(line: &str, name: &str) -> String {
    let key = format!("\"{name}\": ");
    let Some(rest) = line.split(&key).nth(1) else {
        return "absent".to_owned();
    };
    rest.split([',', '}']).next().unwrap_or("").to_owned()
}

fn attempt<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    AT_QUIESCE.take();
    AT_FLUSH.take();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    AT_QUIESCE.take();
    AT_FLUSH.take();
    caught.map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        text.unwrap_or_else(|| "a panic with no text".to_owned())
    })
}

fn named_in(receipt: &[String], word: &str) -> bool {
    receipt.iter().any(|line| {
        [" ", "(", "{", ")", "\""]
            .iter()
            .any(|tail| line.contains(&format!("{word}{tail}")))
    })
}

fn counted_in(receipt: &[String], word: &str) -> bool {
    receipt.iter().any(|line| match word {
        "Stalled" => !matches!(counter(line, "stalled").as_str(), "0" | "absent"),
        "Credits" => {
            let (leases, reported) = (counter(line, "leases"), counter(line, "credits_reported"));
            leases != "absent" && leases != reported
        }
        _ => false,
    })
}

#[derive(Debug, Default, Clone, Copy)]
struct Sum {
    pairs: usize,
    drained: usize,
    retained: usize,
    weaker: usize,
    traceless: usize,
    unreached: usize,
}

fn row(leg: &str, first: First, second: Second, seed: u64, seen: &Seen, alone: &Seen) -> Sum {
    let word = kind_of(alone.named);
    let carried = word == "Withdrawn" && format!("{:?}", seen.named).contains("withdrawn: Some");
    let ends_on_second = carried || kind_of(seen.named) == word;
    let paired = first != First::None && second != Second::None && alone.named.is_some();
    let uncut = word == "Credits" && !counted_in(&seen.receipt, &word);
    let all_cancelled = seen.live > 0 && seen.cancels as usize >= seen.live;
    let cancelled = matches!(word.as_str(), "Bytes" | "Read") && all_cancelled;
    let lost_alone = word == "Untracked" && seen.live <= 1;
    let apart = cancelled || (leg.starts_with('R') && lost_alone);
    let unseen = !ends_on_second && (uncut || apart);
    let judged = paired && seen.reached && !unseen && act(alone.named) != "again";
    let weaker = judged && !ends_on_second && act(seen.named) == "again";
    let aside = if ends_on_second {
        kind_of(seen.at_first)
    } else {
        word.clone()
    };
    let stands = carried
        || kind_of(seen.replaced) == aside
        || named_in(&seen.receipt, &aside)
        || counted_in(&seen.receipt, &aside);
    let traceless = judged && !stands;
    let last = seen.receipt.last().cloned().unwrap_or_default();
    println!(
        "OAR13 leg={leg} seed={seed} first={first:?} second={second:?} at_first={} named={} replaced={} \
         act={} alone={word} alone_act={} live={} drained={} reached={} cancels={} unseen={unseen} aside={aside} stands={stands} \
         stalled={} lifecycle={} lines={} judged={judged} weaker={weaker} traceless={traceless}",
        kind_of(seen.at_first),
        kind_of(seen.named),
        kind_of(seen.replaced),
        act(seen.named),
        act(alone.named),
        seen.live,
        seen.drained,
        seen.reached,
        seen.cancels,
        counter(&last, "stalled"),
        counter(&last, "lifecycle"),
        seen.receipt.len(),
    );
    if weaker {
        for line in printed(seen.named).lines() {
            println!("OAR13-LINE leg={leg} seed={seed} second={second:?} {line}");
        }
        println!("OAR13-LAST leg={leg} seed={seed} second={second:?} {last}");
    }
    Sum {
        pairs: usize::from(judged),
        drained: usize::from(judged && seen.drained),
        retained: usize::from(judged && !seen.drained),
        weaker: usize::from(weaker),
        traceless: usize::from(traceless),
        unreached: usize::from(paired && !judged),
    }
}

impl Sum {
    fn add(&mut self, more: Sum) {
        self.pairs += more.pairs;
        self.drained += more.drained;
        self.retained += more.retained;
        self.weaker += more.weaker;
        self.traceless += more.traceless;
        self.unreached += more.unreached;
    }
}

type Run = fn(First, Second, u64, bool) -> Seen;

fn sweep(leg: &str, firsts: &[First], seconds: &[Second], run: Run, seed: u64) -> Sum {
    let mut sum = Sum::default();
    for &second in seconds {
        let alone = match attempt(|| run(First::None, second, seed, false)) {
            Ok(alone) => alone,
            Err(error) => {
                println!(
                    "OAR13-UNREACHED leg={leg} seed={seed} first=None second={second:?} {error}"
                );
                sum.unreached += firsts.len();
                continue;
            }
        };
        row(leg, First::None, second, seed, &alone, &alone);
        for &first in firsts {
            match attempt(|| run(first, second, seed, false)) {
                Ok(seen) => sum.add(row(leg, first, second, seed, &seen, &alone)),
                Err(error) => {
                    println!(
                        "OAR13-UNREACHED leg={leg} seed={seed} first={first:?} second={second:?} {error}"
                    );
                    sum.unreached += 1;
                }
            }
        }
    }
    println!("OAR13-SUM leg={leg} seed={seed} {sum:?}");
    sum
}

const SEEDS: [u64; 20] = [
    0x5EED, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
];

fn seeds() -> Vec<u64> {
    match std::env::var_os("OAR13_SEEDS") {
        Some(_) => SEEDS.to_vec(),
        None => vec![WIDE.seed],
    }
}

fn swept(leg: &str, firsts: &[First], seconds: &[Second], run: Run) -> Sum {
    let mut total = Sum::default();
    for seed in seeds() {
        total.add(sweep(leg, firsts, seconds, run, seed));
    }
    println!("OAR13-TOTAL leg={leg} {total:?}");
    total
}

const FIRSTS: [First; 3] = [First::Interrupted, First::Receipt, First::Inconclusive];

const ON_DEVICE: [Second; 9] = [
    Second::Bytes,
    Second::Changed,
    Second::Misdirected,
    Second::Short,
    Second::Failed,
    Second::Stalled,
    Second::Untracked,
    Second::FillWrite,
    Second::Credits,
];

const IN_THE_CUT: [Second; 8] = [
    Second::Bytes,
    Second::Changed,
    Second::Misdirected,
    Second::Short,
    Second::Failed,
    Second::Stalled,
    Second::FillWrite,
    Second::Credits,
];

#[test]
fn oar13_r_pairs_inside_the_close_on_the_plain_device() {
    let total = swept("R-plain", &FIRSTS, &ON_DEVICE, plain);
    assert!(total.pairs > 0, "premise: a pair ran");
    if !strict() {
        return;
    }
    assert_eq!(
        (total.weaker, total.traceless),
        (0, 0),
        "inside the close the landed rule ends each pair on what keeps the volume"
    );
}

#[test]
fn oar13_r_pairs_inside_the_close_on_the_reserving_device() {
    let firsts = [First::Interrupted, First::Receipt];
    let seconds = [Second::Holder, Second::Registrant];
    let total = swept("R-reserving", &firsts, &seconds, reserved);
    assert!(total.pairs > 0, "premise: a pair ran");
    if !strict() {
        return;
    }
    assert_eq!((total.weaker, total.traceless), (0, 0));
}

#[test]
fn oar13_s_pairs_in_the_cut_of_the_step_a_full_ledger_refused() {
    let total = swept("S-cut", &[First::Inconclusive], &IN_THE_CUT, ahead);
    assert!(total.pairs > 0, "premise: a pair ran");
    if strict() {
        assert_eq!(
            (total.weaker, total.traceless),
            (0, 0),
            "a run that observed what keeps the volume printed an act of another run"
        );
    }
}

#[test]
fn oar13_controls_each_first_failure_alone_and_a_clean_run() {
    let seed = WIDE.seed;
    for first in FIRSTS {
        let seen = attempt(|| plain(first, Second::None, seed, false)).expect("the first alone");
        row("control", first, Second::None, seed, &seen, &seen);
        assert_eq!(
            (act(seen.named), seen.replaced),
            ("again", None),
            "{first:?}"
        );
    }
    for first in [First::Interrupted, First::Receipt] {
        let seen = attempt(|| reserved(first, Second::None, seed, false)).expect("the first alone");
        row("control", first, Second::None, seed, &seen, &seen);
        assert_eq!(
            (act(seen.named), seen.replaced),
            ("again", None),
            "{first:?}"
        );
    }
    let refused = attempt(|| ahead(First::Inconclusive, Second::None, seed, false))
        .expect("a refused step whose cut collects a clean read");
    row(
        "control",
        First::Inconclusive,
        Second::None,
        seed,
        &refused,
        &refused,
    );
    assert!(
        refused.reached,
        "premise: the refused step's own cut polled"
    );
    assert_eq!((act(refused.named), refused.replaced), ("again", None));
    let clean = attempt(|| plain(First::None, Second::None, seed, false)).expect("a clean run");
    row("control", First::None, Second::None, seed, &clean, &clean);
    assert_eq!(
        (clean.named, clean.drained),
        (None, true),
        "a clean run drains"
    );
}

#[test]
fn oar13_t_an_observation_recorded_ahead_of_a_rerun_failure_stands() {
    let kinds = [
        Second::Changed,
        Second::Misdirected,
        Second::Short,
        Second::Failed,
    ];
    let (mut reached, mut held) = (0, 0);
    for seed in seeds() {
        for second in kinds {
            for (leg, run) in [
                ("T-poll", same_poll as fn(Second, u64) -> Seen),
                ("T-cut", same_cut),
            ] {
                let Ok(seen) = attempt(|| run(second, seed)) else {
                    println!("OAR13-UNREACHED leg={leg} seed={seed} second={second:?}");
                    continue;
                };
                row(leg, First::None, second, seed, &seen, &seen);
                if !seen.reached {
                    continue;
                }
                reached += 1;
                let stands = matches!(seen.named, Some(SoakFailure::Read { .. }))
                    && seen.replaced.is_none()
                    && act(seen.named) == "keep";
                held += usize::from(stands);
            }
        }
    }
    for first in [First::Interrupted, First::Receipt] {
        let seen = attempt(|| reversed(first)).expect("the reverse order");
        let leg = format!("T-step-{first:?}");
        row(&leg, First::None, Second::Bytes, WIDE.seed, &seen, &seen);
        reached += 1;
        let stands =
            matches!(seen.named, Some(SoakFailure::Bytes { .. })) && seen.replaced.is_none();
        held += usize::from(stands);
    }
    println!("OAR13-TOTAL leg=T reached={reached} held={held}");
    assert!(reached > 2, "premise: an order in one step ran");
    assert_eq!(held, reached, "check 3");
}

#[test]
fn oar13_case_a_failed_read_in_the_cut_of_the_step_a_full_ledger_refused() {
    let seed = WIDE.seed;
    let alone = plain(First::None, Second::Failed, seed, true);
    assert!(
        matches!(alone.named, Some(SoakFailure::Read { .. })) && act(alone.named) == "keep",
        "premise: alone the failed read ends the run and keeps the volume: {:?}",
        alone.named
    );
    let seen = ahead(First::Inconclusive, Second::Failed, seed, false);
    row(
        "case",
        First::Inconclusive,
        Second::Failed,
        seed,
        &seen,
        &alone,
    );
    assert!(
        seen.reached,
        "premise: the cut of the refused step collected the read"
    );
    if strict() {
        assert_ne!(
            act(seen.named),
            "again",
            "the run observed {:?} ahead of its close and printed:\n{}",
            alone.named,
            printed(seen.named)
        );
    } else {
        assert_eq!(
            (seen.named, seen.replaced),
            (Some(SoakFailure::Inconclusive), None),
            "the first failure stands ahead of the close"
        );
    }
}

fn ahead_wide(first: First, second: Second, seed: u64, _narrowed: bool) -> Seen {
    use crate::storage::owner_fixture::read_tokens;
    if first == First::None {
        return plain(First::None, second, seed, false);
    }
    let config = SoakConfig { seed, ..WIDE };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    warm(&mut soak, 200);
    let mut known: std::collections::HashSet<_> = read_tokens(&control).into_iter().collect();
    let mut held = Vec::new();
    let (fired, turn) = (Rc::new(Cell::new(None::<u32>)), Rc::new(Cell::new(0_u32)));
    let (mut armed, mut refused) = (false, None);
    for n in 1..=20_000_u32 {
        if !armed && held.len() >= 2 {
            soak.config.capacity = soak.unsettled();
            match second {
                Second::Bytes => {
                    for read in &mut soak.reads {
                        read.generation = read.generation.wrapping_add(1);
                    }
                }
                _ => control.fault(held[0], fault_of(second)),
            }
            let (device, seen, at, out) = (
                control.clone(),
                Rc::clone(&fired),
                Rc::clone(&turn),
                held.clone(),
            );
            AT_FLUSH.set(Some(Box::new(move || {
                if seen.get().is_some() {
                    return false;
                }
                seen.set(Some(at.get()));
                for &token in &out {
                    device.release(token);
                }
                true
            })));
            armed = true;
        }
        turn.set(n);
        let stepped = soak.step();
        if soak.failure().is_some() {
            refused = stepped.err();
            break;
        }
        if !armed {
            for token in read_tokens(&control) {
                if known.insert(token) && control.try_hold(token).is_ok() {
                    held.push(token);
                }
            }
        }
    }
    AT_FLUSH.take();
    let reached = refused == Some(Inconclusive::Ledger) && fired.get() == Some(turn.get());
    let at_first = soak.failure();
    if !armed {
        for &token in &held {
            control.release(token);
        }
    }
    println!(
        "OAR13-WIDE seed={seed} second={second:?} held={} armed={armed}",
        held.len()
    );
    ended_as(soak, &tape, at_first, reached)
}

const IN_THE_WIDE_CUT: [Second; 5] = [
    Second::Bytes,
    Second::Changed,
    Second::Misdirected,
    Second::Short,
    Second::Failed,
];

#[test]
fn oar13_s_pairs_in_the_cut_of_a_refused_step_with_every_read_out() {
    let total = swept(
        "S-wide",
        &[First::Inconclusive],
        &IN_THE_WIDE_CUT,
        ahead_wide,
    );
    if strict() {
        assert_eq!((total.weaker, total.traceless), (0, 0));
    }
}

type Shipped = (Seen, u32, Duration);

fn shipped(second: Second, seed: u64, piped: bool, dir: &std::path::Path) -> Shipped {
    let config = SoakConfig {
        seed,
        capacity: 1,
        pressure: 1,
        ..WIDE
    };
    let (storage, arena) = ground();
    let path = dir.join(format!("receipt-{seed}-{second:?}-{piped}"));
    let (file, drain) = if piped {
        let (mut from, into) = std::io::pipe().expect("premise: a pipe");
        let drain = std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = std::io::Read::read_to_end(&mut from, &mut all);
            all
        });
        (
            std::fs::File::from(std::os::fd::OwnedFd::from(into)),
            Some(drain),
        )
    } else {
        let file = std::fs::File::create(&path).expect("premise: a file of the seat's directory");
        (file, None)
    };
    let receipt = Receipt::over(file, None, String::new(), Duration::from_secs(2));
    let Device { volume, control } = Device::new(&storage, &arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, config, receipt);
    soak.device = Some(control.clone());
    let token = hold_read(&mut soak, &control);
    control.fault(token, fault_of(second));
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure ahead of the refused step"
    );
    let (fired, turn) = (Rc::new(Cell::new(None::<u32>)), Rc::new(Cell::new(0_u32)));
    let (calls, span) = (
        Rc::new(Cell::new(0_u32)),
        Rc::new(Cell::new(None::<(Instant, Instant)>)),
    );
    let (device, seen, at) = (control.clone(), Rc::clone(&fired), Rc::clone(&turn));
    let (count, over) = (Rc::clone(&calls), Rc::clone(&span));
    AT_FLUSH.set(Some(Box::new(move || {
        if seen.get().is_none() {
            seen.set(Some(at.get()));
            device.release(token);
        }
        if seen.get() == Some(at.get()) {
            count.set(count.get() + 1);
            let now = Instant::now();
            over.set(Some((over.get().map_or(now, |(first, _)| first), now)));
        }
        false
    })));
    let mut refused = None;
    for n in 1..=4_000_u32 {
        turn.set(n);
        let stepped = soak.step();
        if soak.failure().is_some() {
            refused = stepped.err();
            break;
        }
    }
    AT_FLUSH.take();
    let reached = refused == Some(Inconclusive::Ledger) && fired.get() == Some(turn.get());
    let (at_first, live) = (soak.failure(), soak.reads.len());
    let Ended {
        closed,
        failure,
        replaced,
        receipt,
    } = watched(soak);
    let drained = matches!(closed, Closed::Drained(_));
    drop(receipt);
    assert_eq!(
        writers_joined(Duration::from_secs(5)),
        0,
        "premise: the writer ended"
    );
    let bytes = match drain {
        Some(drain) => drain.join().expect("premise: the pipe's reader ended"),
        None => std::fs::read(&path).expect("premise: the receipt reads back"),
    };
    let text = String::from_utf8(bytes).unwrap();
    let seen = Seen {
        at_first,
        named: failure,
        replaced,
        live,
        drained,
        reached,
        cancels: CANCELS.get(),
        receipt: text.lines().map(str::to_owned).collect(),
    };
    let width = span
        .get()
        .map_or(Duration::ZERO, |(first, last)| last - first);
    (seen, calls.get(), width)
}

#[test]
fn oar13_w_the_shipped_receipt_polls_inside_the_cut_of_the_refused_step() {
    let Some(dir) = std::env::var_os("OAR13_DIR") else {
        println!("OAR13-SKIP leg=W: OAR13_DIR names no directory");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let (mut reached, mut dropped, mut polled) = (0, 0, 0);
    for seed in seeds() {
        for piped in [false, true] {
            for second in [Second::Changed, Second::Failed] {
                let run = attempt(|| shipped(second, seed, piped, &dir));
                let Ok((seen, flushes, width)) = run else {
                    println!("OAR13-UNREACHED leg=W seed={seed} piped={piped} second={second:?}");
                    continue;
                };
                let lost = seen.reached && kind_of(seen.named) == "Inconclusive";
                println!(
                    "OAR13-W seed={seed} piped={piped} second={second:?} reached={} at_first={} named={} \
                     replaced={} act={} drained={} flushes={flushes} width_us={} lines={} lost={lost} \
                     names={}",
                    seen.reached,
                    kind_of(seen.at_first),
                    kind_of(seen.named),
                    kind_of(seen.replaced),
                    act(seen.named),
                    seen.drained,
                    width.as_micros(),
                    seen.receipt.len(),
                    named_in(&seen.receipt, "Read"),
                );
                reached += usize::from(seen.reached);
                dropped += usize::from(lost);
                polled += usize::from(seen.reached && flushes > 1);
            }
        }
    }
    println!("OAR13-TOTAL leg=W reached={reached} polled={polled} dropped={dropped}");
    assert!(
        reached > 0,
        "premise: a refused step wrote its cut line through the shipped receipt"
    );
    if strict() {
        assert_eq!(
            dropped, 0,
            "the shipped receipt's own pending flush dropped a failed read"
        );
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Edge {
    read_ops: usize,
    capacity: usize,
    steps: u32,
    most: usize,
    most_reads: usize,
    most_leases: usize,
    held: usize,
    refused: u32,
}

fn edge(seed: u64, pressure: usize, spare: usize) -> (Edge, Option<SoakFailure>) {
    use crate::storage::owner_fixture::read_tokens;
    let config = SoakConfig {
        seed,
        pressure,
        patience: Duration::from_secs(30),
        ..WIDE
    };
    let (storage, arena) = ground();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    let read_ops = soak.volume.read_shape().read_ops as usize;
    let mut seen = Edge {
        read_ops,
        capacity: pressure + read_ops + 1 + spare,
        ..Edge::default()
    };
    soak.config.capacity = seen.capacity;
    let mut known = std::collections::HashSet::new();
    let mut out = Vec::new();
    for _ in 0..20_000 {
        seen.steps += 1;
        seen.refused += u32::from(soak.step().is_err());
        for token in read_tokens(&control) {
            if known.insert(token) && control.try_hold(token).is_ok() {
                out.push(token);
            }
        }
        seen.most = seen.most.max(soak.unsettled());
        seen.most_reads = seen.most_reads.max(soak.reads.len());
        seen.most_leases = seen.most_leases.max(soak.leases.len());
        if soak.failure().is_some() {
            break;
        }
    }
    seen.held = out.len();
    let failure = soak.failure();
    for &token in &out {
        control.release(token);
    }
    let _ = watched(soak);
    (seen, failure)
}

#[test]
fn oar13_a_a_ledger_one_above_what_leases_reads_and_a_fill_hold_refuses_no_step() {
    let (mut runs, mut refused_above, mut refused_at, mut full_above) = (0, 0, 0, 0);
    for seed in seeds() {
        for pressure in [2, 4] {
            for spare in [1, 0] {
                let Ok((seen, failure)) = attempt(|| edge(seed, pressure, spare)) else {
                    println!("OAR13-UNREACHED leg=A seed={seed} pressure={pressure} spare={spare}");
                    continue;
                };
                println!(
                    "OAR13-A seed={seed} pressure={pressure} spare={spare} {seen:?} failure={}",
                    kind_of(failure)
                );
                runs += 1;
                let above = spare > 0;
                refused_above += u32::from(above) * seen.refused;
                refused_at += u32::from(!above) * seen.refused;
                full_above += u32::from(above && seen.most >= seen.capacity);
                assert!(
                    seen.most_leases <= pressure && seen.most_reads <= seen.read_ops,
                    "the ledger's terms pass their bounds: {seen:?}"
                );
            }
        }
    }
    println!(
        "OAR13-TOTAL leg=A runs={runs} refused_above={refused_above} full_above={full_above} \
         refused_at={refused_at}"
    );
    assert!(runs > 0, "premise: a run at the edge");
    assert_eq!(
        (refused_above, full_above),
        (0, 0),
        "a capacity above pressure, the read operations and one fill refused a step"
    );
}
