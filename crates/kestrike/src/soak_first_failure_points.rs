use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::*;
use crate::failover::records::Reach;
use crate::storage::DeviceStatus;
use crate::storage::owner_fixture::{Fault, writes_from};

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
    DeviceRead,
    Misdirected,
    Short,
    FailedRead,
    Stalled,
    Untracked,
    FillOpen,
    FillWrite,
    Withdrawn,
    Registrant,
}

#[derive(Clone, Default)]
struct Tape {
    bytes: Rc<RefCell<Vec<u8>>>,
    shut: Rc<Cell<bool>>,
}

impl std::io::Write for Tape {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.shut.get() {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Tape {
    fn lines(&self) -> Vec<String> {
        let text = String::from_utf8(self.bytes.borrow().clone()).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

type TapedSoak<'s, 'a> = Soak<'s, 'a, TestPlatform, SimDisk, Tape>;

#[derive(Debug, Clone)]
struct Seen {
    at_first: Option<SoakFailure>,
    named: Option<SoakFailure>,
    live: usize,
    drained: bool,
    receipt: Vec<String>,
}

fn act(failure: Option<SoakFailure>) -> &'static str {
    let Some(failure) = failure else {
        return "pass";
    };
    let text = failure.remedy(Reach::Shared);
    if text.starts_with("keep the receipt and the volume as they stand") {
        "keep"
    } else if text.contains("run the soak again") || text.ends_with("and run again") {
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
) -> (TapedSoak<'s, 'a>, SimControl) {
    let Device { volume, control } = Device::new(storage, arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, config, tape.clone());
    soak.device = Some(control.clone());
    (soak, control)
}

fn warm(soak: &mut TapedSoak<'_, '_>, steps: usize) {
    for _ in 0..steps {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "premise: the warm steps fail nothing");
}

fn settle(soak: &mut TapedSoak<'_, '_>) {
    for _ in 0..4_000 {
        if soak.reads.is_empty() {
            break;
        }
        soak.poll();
    }
    assert!(soak.reads.is_empty(), "premise: every read settled");
    assert_eq!(soak.failure(), None, "premise: settling fails nothing");
}

fn hold_read(soak: &mut TapedSoak<'_, '_>, control: &SimControl) -> crate::storage::CommandToken {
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

fn wrong_read(soak: &mut TapedSoak<'_, '_>, control: &SimControl, keep_off: bool) {
    settle(soak);
    for n in 0..CONFIG.keys.get() {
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

fn hold_fill_write(
    soak: &mut TapedSoak<'_, '_>,
    control: &SimControl,
) -> crate::storage::CommandToken {
    let mut seen: std::collections::HashSet<_> =
        writes_from(control, PAYLOAD_START).into_iter().collect();
    (0..10_000)
        .find_map(|_| {
            let _ = soak.step();
            let fresh: Vec<_> = writes_from(control, PAYLOAD_START)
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
        Second::DeviceRead => Fault::CorruptSuccess,
        Second::Misdirected => Fault::MisdirectedRead {
            source: PAYLOAD_START,
        },
        Second::Short => Fault::Short { units: 0 },
        Second::FailedRead | Second::FillWrite => Fault::Status(DeviceStatus::Kernel(-5)),
        other => panic!("no device fault for {other:?}"),
    }
}

fn record_first(soak: &mut TapedSoak<'_, '_>, tape: &Tape, first: First) {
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

fn plain(first: First, second: Second, seed: u64) -> Seen {
    let narrow = first == First::Inconclusive && second != Second::Bytes;
    let patience = Duration::from_millis(400);
    let config = SoakConfig {
        patience,
        seed,
        capacity: if narrow { 1 } else { CONFIG.capacity },
        pressure: if narrow { 1 } else { CONFIG.pressure },
        ..CONFIG
    };
    let (storage, arena) = fixture();
    let tape = Tape::default();
    let (mut soak, control) = taped(&storage, &arena, config, &tape);
    if !narrow {
        warm(&mut soak, 200);
    }
    let mut held = None;
    match second {
        Second::None if narrow => held = Some(hold_read(&mut soak, &control)),
        Second::None => {}
        Second::Bytes => wrong_read(&mut soak, &control, first == First::Inconclusive),
        Second::DeviceRead | Second::Misdirected | Second::Short | Second::FailedRead => {
            let token = hold_read(&mut soak, &control);
            control.fault(token, fault_of(second));
            held = Some(token);
        }
        Second::Stalled => {
            hold_read(&mut soak, &control);
        }
        Second::Untracked => held = Some(hold_read(&mut soak, &control)),
        Second::FillOpen => held = Some(hold_fill_write(&mut soak, &control)),
        Second::FillWrite => {
            let token = hold_fill_write(&mut soak, &control);
            control.fault(token, fault_of(second));
            held = Some(token);
        }
        Second::Withdrawn | Second::Registrant => panic!("the reserving script plants {second:?}"),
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
        std::thread::sleep(patience + Duration::from_millis(100));
    }
    if second == Second::Untracked {
        soak.reads.pop();
    }
    if let Some(token) = held {
        control.release(token);
    }
    let ended = soak.close();
    Seen {
        at_first,
        named: ended.failure,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        receipt: tape.lines(),
    }
}

fn reserved(first: First, second: Second, seed: u64) -> Seen {
    use crate::failover::evidence::Registrant;
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let tape = Tape::default();
    let config = SoakConfig { seed, ..CONFIG };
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
        Second::Withdrawn => another_host_holds(&registry),
        Second::Registrant => registry.borrow_mut().entries.push(Registrant {
            cntlid: 11,
            holder: false,
            pair: crate::storage::gate_fixture::foreign(),
        }),
        other => panic!("the plain script plants {other:?}"),
    }
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    crate::soak::AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    Seen {
        at_first,
        named: ended.failure,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        receipt: tape.lines(),
    }
}

fn reversed(first: First) -> Seen {
    let (storage, arena) = fixture();
    let tape = Tape::default();
    let (mut soak, _control) = taped(&storage, &arena, CONFIG, &tape);
    for _ in 0..4_000 {
        for n in 0..CONFIG.keys.get() {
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
    let live = soak.reads.len();
    let ended = soak.close();
    Seen {
        at_first,
        named: ended.failure,
        live,
        drained: matches!(ended.closed, Closed::Drained(_)),
        receipt: tape.lines(),
    }
}

fn strict() -> bool {
    std::env::var_os("OAR9_STRICT").is_some()
}

fn counter(line: &str, name: &str) -> String {
    let key = format!("\"{name}\": ");
    let Some(rest) = line.split(&key).nth(1) else {
        return "absent".to_owned();
    };
    rest.split([',', '}']).next().unwrap_or("").to_owned()
}

fn attempt(run: impl FnOnce() -> Seen) -> Result<Seen, String> {
    crate::soak::AT_QUIESCE.take();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    crate::soak::AT_QUIESCE.take();
    caught.map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        text.unwrap_or_else(|| "a panic with no text".to_owned())
    })
}

fn row(first: First, second: Second, seen: &Seen, alone: &Seen) -> (bool, bool) {
    let word = kind_of(alone.named);
    if first == First::None {
        println!("OAR9-ALONE second={second:?} named={:?}", alone.named);
    }
    let on_error = seen.named.is_some_and(|named| {
        let lines = printed(Some(named));
        lines.contains(&word) || (word == "Withdrawn" && lines.contains("withdrawn: Some"))
    });
    let names = on_error
        || seen.receipt.iter().any(|line| {
            [" ", "(", "{", ")"]
                .iter()
                .any(|tail| line.contains(&format!("{word}{tail}")))
        });
    let last = seen.receipt.last().cloned().unwrap_or_default();
    let stalled = counter(&last, "stalled");
    let aborted = counter(&last, "aborted_fill");
    let counted = word == "Stalled" && stalled != "0" && stalled != "absent";
    let dropped = second != Second::None && alone.named.is_some() && kind_of(seen.named) != word;
    let weaker = dropped && act(alone.named) == "keep" && act(seen.named) == "again";
    let traceless = dropped && !names && !counted;
    println!(
        "OAR9 first={first:?} second={second:?} at_first={} named={} act={} alone={word} alone_act={} \
         live={} drained={} names={names} stalled={stalled} cancelled={} missing={} aborted_fill={aborted} \
         unsettled={} lifecycle={} lines={} weaker={weaker} traceless={traceless}",
        kind_of(seen.at_first),
        kind_of(seen.named),
        act(seen.named),
        act(alone.named),
        seen.live,
        seen.drained,
        counter(&last, "cancelled"),
        counter(&last, "missing"),
        counter(&last, "unsettled"),
        counter(&last, "lifecycle"),
        seen.receipt.len(),
    );
    if weaker {
        for line in printed(seen.named).lines() {
            println!("OAR9-LINE first={first:?} second={second:?} {line}");
        }
        println!("OAR9-LAST first={first:?} second={second:?} {last}");
    }
    (weaker, traceless)
}

const FIRSTS: [First; 3] = [First::Interrupted, First::Receipt, First::Inconclusive];

const ON_DEVICE: [Second; 9] = [
    Second::Bytes,
    Second::DeviceRead,
    Second::Misdirected,
    Second::Short,
    Second::FailedRead,
    Second::Stalled,
    Second::Untracked,
    Second::FillOpen,
    Second::FillWrite,
];

fn sweep(
    firsts: &[First],
    seconds: &[Second],
    run: fn(First, Second, u64) -> Seen,
    seed: u64,
) -> (usize, usize, usize, usize) {
    let (mut pairs, mut weaker, mut traceless, mut unreached) = (0, 0, 0, 0);
    println!("OAR9-SEED seed={seed}");
    for &second in seconds {
        let alone = match attempt(|| run(First::None, second, seed)) {
            Ok(alone) => alone,
            Err(error) => {
                println!("OAR9-UNREACHED first=None second={second:?} {error}");
                unreached += firsts.len();
                continue;
            }
        };
        row(First::None, second, &alone, &alone);
        for &first in firsts {
            if first == First::Inconclusive
                && matches!(second, Second::FillWrite | Second::FillOpen)
            {
                continue;
            }
            match attempt(|| run(first, second, seed)) {
                Ok(seen) => {
                    let (weak, bare) = row(first, second, &seen, &alone);
                    pairs += usize::from(alone.named.is_some());
                    weaker += usize::from(weak);
                    traceless += usize::from(bare);
                }
                Err(error) => {
                    println!("OAR9-UNREACHED first={first:?} second={second:?} {error}");
                    unreached += 1;
                }
            }
        }
    }
    println!(
        "OAR9-SUM seed={seed} pairs={pairs} weaker={weaker} traceless={traceless} unreached={unreached}"
    );
    (pairs, weaker, traceless, unreached)
}

#[test]
fn oar9_controls_each_first_failure_alone() {
    for first in FIRSTS {
        let seen =
            attempt(|| plain(first, Second::None, CONFIG.seed)).expect("the first failure alone");
        row(first, Second::None, &seen, &seen);
        assert_eq!(
            act(seen.named),
            "again",
            "{first:?} alone asks for another run"
        );
    }
    for first in [First::Interrupted, First::Receipt] {
        let seen = attempt(|| reserved(first, Second::None, CONFIG.seed))
            .expect("the first failure alone");
        row(first, Second::None, &seen, &seen);
        assert_eq!(
            act(seen.named),
            "again",
            "{first:?} alone asks for another run"
        );
    }
    let clean = attempt(|| plain(First::None, Second::None, CONFIG.seed)).expect("a clean run");
    row(First::None, Second::None, &clean, &clean);
    assert_eq!(
        (clean.named, clean.drained),
        (None, true),
        "a clean run drains"
    );
}

const SEEDS: [u64; 20] = [
    0x5EED, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
];

fn seeds() -> Vec<u64> {
    match std::env::var_os("OAR9_SEEDS") {
        Some(_) => SEEDS.to_vec(),
        None => vec![CONFIG.seed],
    }
}

#[test]
fn oar9_pairs_on_the_plain_device() {
    let (mut pairs, mut weaker, mut traceless, mut unreached) = (0, 0, 0, 0);
    for seed in seeds() {
        let sum = sweep(&FIRSTS, &ON_DEVICE, plain, seed);
        pairs += sum.0;
        weaker += sum.1;
        traceless += sum.2;
        unreached += sum.3;
    }
    println!(
        "OAR9-TOTAL device=plain pairs={pairs} weaker={weaker} traceless={traceless} unreached={unreached}"
    );
    assert!(pairs > 0, "premise: a pair ran");
    if strict() {
        assert_eq!(
            weaker, 0,
            "a run that observed more printed an act of another run"
        );
    }
}

#[test]
fn oar9_pairs_on_the_reserving_device() {
    let firsts = [First::Interrupted, First::Receipt];
    let seconds = [Second::Withdrawn, Second::Registrant];
    let (mut pairs, mut weaker, mut traceless, mut unreached) = (0, 0, 0, 0);
    for seed in seeds() {
        let sum = sweep(&firsts, &seconds, reserved, seed);
        pairs += sum.0;
        weaker += sum.1;
        traceless += sum.2;
        unreached += sum.3;
    }
    println!(
        "OAR9-TOTAL device=reserving pairs={pairs} weaker={weaker} traceless={traceless} unreached={unreached}"
    );
    assert!(pairs > 0, "premise: a pair ran");
    if strict() {
        assert_eq!(
            weaker, 0,
            "a run that observed more printed an act of another run"
        );
    }
}

#[test]
fn oar9_the_reverse_order_keeps_the_observation() {
    for first in [First::Interrupted, First::Receipt] {
        let seen = attempt(|| reversed(first)).expect("the reverse order");
        row(first, Second::Bytes, &seen, &seen);
        assert!(
            matches!(seen.named, Some(SoakFailure::Bytes { .. })),
            "check 3: {first:?} behind a wrong read names {:?}",
            seen.named
        );
        assert_eq!(act(seen.named), "keep", "check 3");
    }
}

fn case(alone: &Seen, seen: &Seen, first: SoakFailure) {
    assert_eq!(
        act(alone.named),
        "keep",
        "premise: alone it keeps the volume"
    );
    if strict() {
        assert_ne!(
            act(seen.named),
            "again",
            "the run observed {:?} and printed:\n{}",
            alone.named,
            printed(seen.named)
        );
    } else {
        assert_eq!(seen.named, Some(first), "the first failure stands");
    }
}

#[test]
fn oar9_case_a_changed_read_behind_a_sigterm() {
    let alone = plain(First::None, Second::DeviceRead, CONFIG.seed);
    let seen = plain(First::Interrupted, Second::DeviceRead, CONFIG.seed);
    row(First::Interrupted, Second::DeviceRead, &seen, &alone);
    assert!(
        matches!(alone.named, Some(SoakFailure::Read { .. })),
        "premise"
    );
    case(&alone, &seen, SoakFailure::Interrupted);
}

#[test]
fn oar9_case_another_holder_behind_a_sigterm() {
    let alone = reserved(First::None, Second::Withdrawn, CONFIG.seed);
    let seen = reserved(First::Interrupted, Second::Withdrawn, CONFIG.seed);
    row(First::Interrupted, Second::Withdrawn, &seen, &alone);
    assert!(
        matches!(alone.named, Some(SoakFailure::Withdrawn { .. })),
        "premise"
    );
    case(&alone, &seen, SoakFailure::Interrupted);
}
