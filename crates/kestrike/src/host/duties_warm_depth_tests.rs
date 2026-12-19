use std::fmt::Write as _;

use super::local_loss::{READ, Roomy, roomy};
use super::*;
use crate::storage::volume_fixture::{MAINTENANCE, MAINTENANCE_LEN, RECOVERY_ROOM};

#[derive(Debug, Clone, Copy)]
struct Shape {
    buffers: u32,
    room: usize,
    len: u32,
}

const ONE: Shape = Shape {
    buffers: 1,
    room: 4,
    len: 0,
};

const DEEP: Shape = Shape {
    buffers: 16,
    room: 4,
    len: 0,
};

const LONG: Shape = Shape {
    buffers: 1,
    room: 16,
    len: 16384,
};

const LONG_DEEP: Shape = Shape {
    buffers: 16,
    room: 16,
    len: 16384,
};

fn shaped<R>(shape: Shape, order: Order, run: impl FnOnce() -> R) -> R {
    let before = (
        MAINTENANCE.replace(shape.buffers),
        RECOVERY_ROOM.replace(shape.room),
        MAINTENANCE_LEN.replace(shape.len),
        ORDER.replace(order),
    );
    let ran = run();
    MAINTENANCE.set(before.0);
    RECOVERY_ROOM.set(before.1);
    MAINTENANCE_LEN.set(before.2);
    ORDER.set(before.3);
    ran
}

fn report_peak(report: &RecoveryReport) -> Option<u32> {
    let text = format!("{report:?}");
    let at = text.find("warm_reads_peak: ")? + "warm_reads_peak: ".len();
    let digits = text[at..].split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

fn peaks(inc: &Inc) -> (usize, Option<u32>) {
    let report = match &inc.opened {
        Opened::Live(ran) => ran.warm,
        Opened::Short(end) => end.warm,
    };
    (inc.peak, report.as_ref().and_then(report_peak))
}

fn variant(exit: &Exit) -> String {
    let text = format!("{exit:?}");
    let name = text.split(|c: char| !c.is_ascii_alphanumeric()).next();
    name.unwrap_or_default().to_owned()
}

fn told(inc: &Inc, held: &Held, ever: &Ever) -> String {
    let attempts = inc.after.attempts - inc.before.attempts;
    let end = match &inc.opened {
        Opened::Live(ran) => {
            let count = tally(ran, held, ever);
            let warm = ran.warm.map(|report| report.warm);
            format!(
                "live {} {count:?} {warm:?} {:?}",
                variant(&ran.exit),
                firing(&ran.entries),
            )
        }
        Opened::Short(end) => {
            let warm = end.warm.map(|report| report.warm);
            format!(
                "short {} {:?} {} {} {warm:?} {:?}",
                variant(&end.exit),
                end.outcome,
                end.verdict,
                end.fell,
                firing(&end.entries),
            )
        }
    };
    format!("{end} attempts+{attempts}")
}

fn started(
    world: &mut World,
    fault: Option<(u64, Form)>,
    also: Option<(u64, Bad)>,
    starts: [usize; 2],
) -> Vec<Inc> {
    if let Some((unit, Form::Rest(rest))) = fault {
        damage(&world.volume.1, unit, rest);
    }
    let mut incs: Vec<Inc> = Vec::new();
    for (host, starts) in starts.into_iter().enumerate() {
        let identity = match host {
            0 => Identity::owner(),
            _ => Identity::standby(),
        };
        if host == 1 && starts > 0 {
            world.take_over();
        }
        for _ in 0..starts {
            let laid = match fault {
                Some((unit, Form::Once(bad))) if incs.is_empty() => Some((unit, bad, 1)),
                Some((unit, Form::Always(bad))) => Some((unit, bad, u64::MAX)),
                Some((_, Form::Once(_) | Form::Rest(_))) | None => None,
            };
            let laid = laid.map(|(unit, bad, times)| ReadFault { unit, bad, times });
            let second = also.filter(|_| incs.is_empty());
            ALSO.set(second.map(|(unit, bad)| ReadFault {
                unit,
                bad,
                times: 1,
            }));
            let inc = world.incarnate(identity, READ, laid);
            ALSO.set(None);
            let live = matches!(inc.opened, Opened::Live(_));
            incs.push(inc);
            if live {
                return incs;
            }
        }
    }
    incs
}

struct Left {
    world: World,
    ever: Ever,
    slot: [u64; 3],
    units: Vec<u64>,
}

fn left(seed: u64) -> Left {
    let Roomy { world, ever, slot } = roomy(seed);
    let clean = world.fork().incarnate(Identity::owner(), READ, None);
    assert!(matches!(clean.opened, Opened::Live(_)));
    let mut seen = BTreeSet::new();
    let units: Vec<u64> = (clean.reads.iter().copied())
        .filter(|unit| matches!(class_of(*unit), Class::Unit | Class::Journal))
        .filter(|unit| seen.insert(*unit))
        .collect();
    assert!(
        slot.iter().all(|unit| units.contains(unit)) && units.len() > slot.len(),
        "the clean load reads the slot's units and journal blocks: {units:?}"
    );
    Left {
        world,
        ever,
        slot,
        units,
    }
}

struct Swept {
    ends: String,
    incs: Vec<Inc>,
    held: Held,
}

fn swept(
    left: &Left,
    (shape, order): (Shape, Order),
    fault: Option<(u64, Form)>,
    also: Option<(u64, Bad)>,
) -> Swept {
    let mut world = left.world.fork();
    let incs = shaped(shape, order, || started(&mut world, fault, also, [3, 2]));
    let mut ends = String::new();
    for inc in &incs {
        write!(ends, " | {}", told(inc, &world.held, &left.ever)).unwrap();
    }
    Swept {
        ends,
        incs,
        held: world.held,
    }
}

fn deposed(left: &Left, shape: Shape, at: u64) -> Swept {
    let mut world = left.world.fork();
    let (registry, media, store) = (
        world.registry.clone(),
        world.volume.1.clone(),
        world.volume.0.clone(),
    );
    let fire: Fire = Box::new(move || take_over(&registry, &media, &store));
    PREEMPT.with(|preempt| *preempt.borrow_mut() = Some((at, fire)));
    let owner = shaped(shape, Order::Submitted, || {
        world.incarnate(Identity::owner(), READ, None)
    });
    let fired = PREEMPT.with(|preempt| preempt.borrow_mut().take().is_none());
    assert!(fired, "the takeover ran behind {at} reads of the load");
    let standby = shaped(shape, Order::Submitted, || {
        world.incarnate(Identity::standby(), READ, None)
    });
    let incs = vec![owner, standby];
    let mut ends = String::new();
    for inc in &incs {
        write!(ends, " | {}", told(inc, &world.held, &left.ever)).unwrap();
    }
    Swept {
        ends,
        incs,
        held: world.held,
    }
}

fn whole(swept: &Swept) -> Tally {
    Tally {
        hits: swept.held.len() as u64,
        ..Tally::default()
    }
}

type Laid = fn(u64) -> Form;

const FORMS: [(&str, Laid); 5] = [
    ("fail-once", |_| Form::Once(Bad::Failed)),
    ("lie-once", |_| Form::Once(Bad::Lying)),
    ("sibling-once", |sibling| Form::Once(Bad::Other(sibling))),
    ("short-once", |_| Form::Once(Bad::Short)),
    ("xor-rest", |_| Form::Rest(Rest::Xor)),
];

#[test]
fn a_faulted_read_ends_a_load_of_several_reads_in_flight_as_it_ends_a_load_of_one() {
    let left = left(1);
    let count = left.units.len();
    for order in [Order::Submitted, Order::Reversed, Order::Drawn(1)] {
        for (at, unit) in left.units.iter().copied().enumerate() {
            let sibling = left.units[(at + 1) % count];
            for (name, form) in FORMS {
                let fault = Some((unit, form(sibling)));
                let one = swept(&left, (ONE, order), fault, None);
                let deep = swept(&left, (DEEP, order), fault, None);
                assert_eq!(deep.ends, one.ends, "{order:?}, unit {unit}, {name}");
                assert_eq!(peaks(&one.incs[0]), (1, Some(1)), "{unit}, {name}");
                let (device, report) = peaks(&deep.incs[0]);
                assert!(
                    device > 1 && report == Some(device as u32),
                    "{order:?}, unit {unit}, {name}: {device} reads at the device, {report:?} reported"
                );
            }
        }
    }
}

#[test]
fn two_faulted_reads_of_one_load_end_it_alike_with_one_read_in_flight_and_with_several() {
    let left = left(1);
    let count = left.units.len();
    let submitted = Order::Submitted;
    for (at, first) in left.units.iter().copied().enumerate() {
        let second = left.units[(at + 1) % count];
        for bad in [Bad::Failed, Bad::Lying] {
            for other in [Bad::Failed, Bad::Lying] {
                let fault = Some((first, Form::Once(bad)));
                let also = Some((second, other));
                let one = swept(&left, (ONE, submitted), fault, also);
                let deep = swept(&left, (DEEP, submitted), fault, also);
                let label = format!("{first} {bad:?}, {second} {other:?}");
                assert_eq!(deep.ends, one.ends, "{label}");
                for swept in [&one, &deep] {
                    let load = &swept.incs[0];
                    assert_eq!((load.applied, load.also), (1, 1), "{label}");
                    let last = swept.incs.last().expect("a start");
                    assert!(matches!(last.opened, Opened::Live(_)), "{label}");
                }
                assert!(peaks(&deep.incs[0]).0 > 1, "{label}");
            }
        }
    }
}

#[test]
fn a_takeover_inside_a_load_of_several_reads_holds_the_owner_and_opens_the_standby_on_the_ledger() {
    let left = left(1);
    for at in 0..=left.units.len() as u64 {
        let one = deposed(&left, ONE, at);
        let deep = deposed(&left, DEEP, at);
        assert_eq!(deep.ends, one.ends, "a takeover behind {at} reads");
        let owner = deep.incs[0].end();
        assert!(
            matches!(owner.exit, Exit::Held { .. }),
            "{at}: {:?}",
            owner.exit
        );
        let standby = deep.incs[1].ran();
        assert_eq!(tally(standby, &deep.held, &left.ever), whole(&deep), "{at}");
    }
}

#[test]
fn one_misread_of_a_read_that_spans_the_slot_drops_the_checkpoint_at_either_depth() {
    let left = left(1);
    let fault = Some((left.slot[1], Form::Once(Bad::Lying)));
    let submitted = Order::Submitted;

    let unit = swept(&left, (ONE, submitted), fault, None);
    assert_eq!(unit.incs.len(), 1);
    let ran = unit.incs[0].ran();
    let warm = ran.warm.expect("the load's report").warm;
    assert_eq!(warm.failed_units, 1);
    assert!(warm.installed > 0 && (warm.installed as usize) < unit.held.len());
    assert_eq!(firing(&ran.entries), [("retention-damage", 1)]);

    for shape in [LONG, LONG_DEEP] {
        let span = swept(&left, (shape, submitted), fault, None);
        assert_eq!(span.incs.len(), 2, "{shape:?}");
        let dropped = span.incs[0].end();
        let warm = dropped.warm.expect("the load's report").warm;
        assert_eq!(
            span.incs[0].applied, 1,
            "{shape:?}: one read took the fault"
        );
        assert_eq!((dropped.fell.as_str(), warm.failed_units), ("Dropped", 3));
        assert_eq!(firing(&dropped.entries), NONE, "{shape:?}");
        let cold = Tally {
            lost: span.held.keys().copied().collect(),
            ..Tally::default()
        };
        assert_eq!(tally(span.incs[1].ran(), &span.held, &left.ever), cold);
    }
}
