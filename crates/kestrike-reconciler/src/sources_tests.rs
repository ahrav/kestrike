//! After each listing returns, [`Sources`] reports it late if any interval between consecutive clock readings in
//! the tick exceeds `late_us`.

use std::cell::Cell;
use std::io;
use std::rc::Rc;

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::{Host, Namespace};
use kestrike::failover::standbys::Zone;
use kestrike::failover::store_reports::StoreReports;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::{Dynamo, Exchange, Fault};
use kestrike::storage::store::{Ask, CallTimes, Item, Key, Outcome, Pace, Store, Version, Write};

use super::{Counted, Failures, Marks, NoReports, Noted, Refused, Shared, Sources};

const ZONE: Zone = Zone(1);
const READ_DEADLINE_US: u64 = 10_000_000;
const TICK_US: u64 = 1_000_000;
const LATE_US: u64 = 2 * READ_DEADLINE_US + TICK_US;

struct Slow {
    now: Rc<Cell<u64>>,
    us: u64,
}

impl Slow {
    fn answer<T>(&self) -> Result<Vec<T>, Unlisted> {
        self.now.set(self.now.get() + self.us);
        Ok(Vec::new())
    }
}

impl Refused for Slow {
    fn refused(&self) -> Option<String> {
        None
    }
}

impl InstanceSource for Slow {
    fn instances(&mut self, _: Zone) -> Result<Vec<Instance>, Unlisted> {
        self.answer()
    }
}

impl VolumeSource for Slow {
    fn volumes(&mut self, _: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.answer()
    }
}

type Clock = Box<dyn FnMut() -> io::Result<u64>>;

fn tick(
    ahead_us: u64,
    instances_us: u64,
    volumes_us: u64,
) -> Sources<NoReports, Slow, Slow, Clock> {
    let now = Rc::new(Cell::new(7));
    let read = Rc::clone(&now);
    let clock: Clock = Box::new(move || Ok(read.get()));
    let listing = |us| Slow {
        now: Rc::clone(&now),
        us,
    };
    let sources = Sources {
        reports: NoReports,
        instances: listing(instances_us),
        volumes: listing(volumes_us),
        failures: Failures::default(),
        marks: Marks::new(clock),
        late_us: LATE_US,
    };
    sources.marks.mark().unwrap();
    let _ = sources.marks.take();
    now.set(now.get() + ahead_us);
    sources
}

fn late(mut sources: Sources<NoReports, Slow, Slow, Clock>) -> (bool, bool) {
    sources.instances(ZONE).unwrap();
    let instances = InstanceSource::late(&mut sources);
    sources.volumes(ZONE).unwrap();
    (instances, VolumeSource::late(&mut sources))
}

#[test]
fn an_instance_listing_reads_late_behind_a_standstill_past_the_bound_inside_it_or_ahead_of_it() {
    assert_eq!(late(tick(0, LATE_US, 0)), (false, false), "at the bound");
    assert_eq!(late(tick(0, LATE_US + 1, 0)), (true, true), "inside it");
    assert_eq!(late(tick(LATE_US + 1, 0, 0)), (true, true), "ahead of it");
    assert_eq!(late(tick(LATE_US, 1, 0)), (true, true), "across its call");
}

#[test]
fn the_reading_behind_the_instance_listing_ends_the_time_the_volume_listing_counts() {
    assert_eq!(late(tick(0, LATE_US, LATE_US)), (false, false));
    assert_eq!(late(tick(0, 0, LATE_US + 1)), (false, true));
    assert_eq!(late(tick(0, 1, LATE_US)), (false, false));
}

#[test]
fn the_next_tick_s_listings_read_on_time_behind_a_late_one() {
    let mut sources = tick(0, LATE_US + 1, 0);
    sources.instances(ZONE).unwrap();
    assert!(InstanceSource::late(&mut sources));
    sources.marks.mark().unwrap();
    assert_eq!(sources.marks.take(), Ok(LATE_US + 1));
    sources.instances.us = 0;
    assert_eq!(late(sources), (false, false));
}

fn scripted(
    late_us: u64,
    readings: &[Option<&'static str>],
) -> Sources<NoReports, Slow, Slow, Clock> {
    let now = Rc::new(Cell::new(7));
    let mut script: std::collections::VecDeque<Option<&'static str>> =
        readings.iter().copied().collect();
    let clock: Clock = Box::new(move || match script.pop_front().flatten() {
        Some(text) => Err(io::Error::other(text)),
        None => Ok(7),
    });
    let listing = || Slow {
        now: Rc::clone(&now),
        us: 0,
    };
    Sources {
        reports: NoReports,
        instances: listing(),
        volumes: listing(),
        failures: Failures::default(),
        marks: Marks::new(clock),
        late_us,
    }
}

#[test]
fn a_clock_reading_that_fails_at_a_listing_s_mark_reads_late_at_every_bound() {
    for late_us in [LATE_US, u64::MAX] {
        let at_instances = scripted(late_us, &[None, Some("first"), Some("second")]);
        at_instances.marks.mark().unwrap();
        let marks = Rc::clone(&at_instances.marks);
        assert_eq!(late(at_instances), (true, true), "{late_us}");
        assert_eq!(marks.take(), Err("first".to_owned()), "{late_us}");
        let at_volumes = scripted(late_us, &[None, None, Some("volumes")]);
        at_volumes.marks.mark().unwrap();
        assert_eq!(late(at_volumes), (false, true), "{late_us}");
        let recovered = scripted(late_us, &[None, Some("instances"), None]);
        recovered.marks.mark().unwrap();
        assert_eq!(late(recovered), (true, true), "{late_us}");
    }
    let next = scripted(u64::MAX, &[None, Some("first")]);
    next.marks.mark().unwrap();
    assert!(next.marks.mark().is_err());
    assert_eq!(next.marks.take(), Err("first".to_owned()));
    assert_eq!(
        late(next),
        (false, false),
        "the tick behind a failed reading"
    );
}

struct Short(usize);

impl Exchange for Short {
    fn get(&mut self, _: &str) -> Result<Option<Item>, Fault> {
        Ok(None)
    }

    fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
        Err(Fault::Transport)
    }

    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        let size = u64::try_from(writes.len()).ok().and_then(Version::new);
        writes.iter().map(|_| size.ok_or(Fault::Unsent)).collect()
    }

    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        _: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        let silent = writes.iter().map(|_| Err(Fault::Transport)).collect();
        (silent, Pace::Silent)
    }

    fn call_times(&self) -> Option<CallTimes> {
        Some(CallTimes {
            slow: 3,
            longest_us: 400_000,
        })
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        Some(us + 2_000)
    }

    fn limit(&self, key: &str) -> usize {
        self.0 - key.len()
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

#[test]
fn the_store_class_over_a_noting_exchange_states_the_limit_its_exchange_states_for_the_key() {
    let clock: Clock = Box::new(|| Ok(7));
    let noted = Noted::new(Short(1_000), &Failures::default(), &Marks::new(clock));
    let page = Key::Page(Shard::new(7).unwrap(), 10);
    assert_eq!(Dynamo(noted).limit(&page), 1_000 - "page#7#10".len());
}

#[test]
fn the_store_class_over_a_noting_exchange_pauses_as_its_exchange_pauses() {
    let noted = Noted::new(Short(1_000), &Failures::default(), &Marks::new(|| Ok(0)));
    assert_eq!(Dynamo(noted).pause(5_000), Some(7_000));
}

#[test]
fn the_store_class_over_a_noting_exchange_sends_a_group_of_writes_as_its_exchange_sends_it() {
    let noted = Noted::new(Short(1_000), &Failures::default(), &Marks::new(|| Ok(0)));
    let page = |at| {
        (
            Key::Page(Shard::new(7).unwrap(), at),
            Write::Create(vec![1]),
        )
    };
    let outcomes = Dynamo(noted).write_all(&[page(0), page(1), page(2), page(3)]);
    assert_eq!(outcomes, [Outcome::Committed(Version::new(4).unwrap()); 4]);
}

#[test]
fn the_store_class_over_a_noting_exchange_sends_a_short_ask_under_the_full_deadline_and_states_its_exchange_s_call_times()
 {
    let noted = Noted::new(Short(1_000), &Failures::default(), &Marks::new(|| Ok(0)));
    let mut store = Dynamo(noted);
    let page = Key::Page(Shard::new(7).unwrap(), 0);
    let (outcomes, pace) = store.write_asked(&[(page, Write::Create(vec![1]))], Ask::Short);
    assert_eq!(outcomes, [Outcome::Committed(Version::new(1).unwrap())]);
    assert_eq!(pace, Pace::Slow, "a write of the reconciler is asked once");
    let times = CallTimes {
        slow: 3,
        longest_us: 400_000,
    };
    assert_eq!(store.call_times(), Some(times));
}

/// A wrapper that leaves a method to the trait's default answers for itself where its exchange would answer:
/// the noting exchange and the shared handle each define every method of the trait.
#[test]
fn the_noting_exchange_and_the_shared_handle_define_each_method_of_the_exchange_trait() {
    fn names<'t>(text: &'t str, head: &str) -> Vec<&'t str> {
        let block = text.split_once(head).map_or("", |(_, rest)| rest);
        let block = block.split_once("\n}\n").map_or("", |(block, _)| block);
        let named = |line: &'t str| line.strip_prefix("    fn ")?.split(['(', '<']).next();
        block.lines().filter_map(named).collect()
    }
    let exchange = include_str!("../../kestrike/src/storage/store/dynamo.rs");
    let of_trait = names(exchange, "\npub trait Exchange {\n");
    let found = of_trait.contains(&"get") && of_trait.contains(&"namespace");
    assert!(found, "the trait's block reads {of_trait:?}");
    for head in [
        " Exchange for Noted<X, C> {\n",
        " Exchange for Shared<X> {\n",
    ] {
        let of_wrapper = names(include_str!("sources.rs"), head);
        let found = of_wrapper.contains(&"get") && of_wrapper.contains(&"namespace");
        assert!(found, "the block of{head}reads {of_wrapper:?}");
        let lacks: Vec<_> = (of_trait.iter())
            .filter(|name| !of_wrapper.contains(name))
            .collect();
        assert!(
            lacks.is_empty(),
            "the block of{head}takes the trait's default for {lacks:?} of {of_trait:?}"
        );
    }
}

struct Answers(Vec<Result<Option<Item>, Fault>>);

impl Exchange for Answers {
    fn get(&mut self, _: &str) -> Result<Option<Item>, Fault> {
        self.0.remove(0)
    }

    fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
        Err(Fault::Unsent)
    }

    fn namespace(&self) -> Namespace {
        unreachable!("the case reads through `get` alone")
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

#[test]
fn a_store_line_names_the_first_read_whose_fault_differs_from_the_first_failed_read_s() {
    let failures = Failures::default();
    let marks = Marks::new(|| Ok(0));
    let throttled = || {
        let code = "com.amazonaws.dynamodb.v20120810#ThrottlingException";
        Err(Fault::Error(code.to_owned()))
    };
    let denied = "com.amazonaws.dynamodb.v20120810#AccessDeniedException";
    let answers = vec![
        Err(Fault::Transport),
        Ok(None),
        throttled(),
        Err(Fault::Error(denied.to_owned())),
    ];
    let mut store = Noted::new(Answers(answers), &failures, &marks);
    for key in ["shard#1", "shard#1", "shard#2", "shard#3"] {
        let _ = store.get(key);
    }
    let failed = failures.take();
    let lines: Vec<String> = failed.iter().map(ToString::to_string).collect();
    assert_eq!(
        lines,
        [
            "store: GetItem of shard#1 returned Transport; 3 reads of this source failed in the tick; the first \
             with another fault: GetItem of shard#2 returned ThrottlingException"
        ]
    );
    assert_eq!(failed[0].fault, None);
    let alone = Failures::default();
    let mut store = Noted::new(Answers(vec![throttled(), throttled()]), &alone, &marks);
    for key in ["shard#1", "shard#2"] {
        let _ = store.get(key);
    }
    let lines: Vec<String> = alone.take().iter().map(ToString::to_string).collect();
    assert_eq!(
        lines,
        [
            "store: GetItem of shard#1 returned ThrottlingException; 2 reads of this source failed in the tick"
        ]
    );
}

#[test]
fn the_sources_count_a_tick_s_time_from_the_reading_ahead_of_its_take_to_a_reading_at_the_call() {
    let mut sources = tick(3, 40, 500);
    assert_eq!(
        sources.spent_us(),
        Some(3),
        "3 us behind the take, with no reading kept between"
    );
    sources.instances(ZONE).unwrap();
    assert_eq!(
        sources.spent_us(),
        Some(43),
        "3 us ahead of the listing and 40 us in it"
    );
    sources.volumes(ZONE).unwrap();
    assert_eq!(sources.spent_us(), Some(543));
    let now = Rc::clone(&sources.volumes.now);
    now.set(now.get() + 4);
    assert_eq!(
        sources.spent_us(),
        Some(547),
        "4 us of standstill behind the last kept reading"
    );
    assert_eq!(sources.spent_us(), Some(547), "the call keeps no reading");
    sources.marks.mark().unwrap();
    assert_eq!(sources.marks.take(), Ok(500), "the longest kept gap");
    assert_eq!(sources.spent_us(), Some(0), "the next tick's take");
    let unread = Marks::new(|| Ok(7));
    assert_eq!(unread.spent(), None, "no reading and no take");
    let fails = Cell::new(false);
    let failing = Marks::new(|| match fails.get() {
        true => Err(io::Error::other("no reading")),
        false => Ok(7),
    });
    failing.mark().unwrap();
    let _ = failing.take();
    assert_eq!(failing.spent(), Some(0));
    fails.set(true);
    assert_eq!(failing.spent(), None, "a clock that fails");
}

/// The store's report source reads through the exchange that the store client's side reads through, and the
/// service counts its reads under a word of their own: the source's first read and its third fail, and a
/// store read through the same exchange fails behind them. The tick's tally holds one line for the report
/// records, with the key and the fault of the first failed read and the count, and one for the store, whose
/// fault stays the store records' alone. The source's one call counts in the tick's store reads and calls.
#[test]
fn a_failed_report_read_is_counted_under_the_reports_word_beside_the_store_s_through_one_exchange()
{
    let failures = Failures::default();
    let marks = Marks::new(|| Ok(0));
    let throttled = "com.amazonaws.dynamodb.v20120810#ThrottlingException";
    let answers = vec![
        Err(Fault::Transport),
        Ok(None),
        Err(Fault::Transport),
        Err(Fault::Error(throttled.to_owned())),
    ];
    let exchange = Shared::new(Answers(answers));
    let mut reports = StoreReports::new(exchange.clone(), Counted::new(&failures, &marks));
    let mut store = Noted::new(exchange, &failures, &marks);
    marks.spans();
    let hosts = [7, 8, 9].map(|host| Host::new(host).unwrap());
    let read = reports.latest(&hosts);
    assert_eq!(read, [Err(Unreachable), Ok(None), Err(Unreachable)]);
    let spans = marks.spans();
    assert_eq!((spans.store_reads, spans.store_calls), (3, 1));
    let _ = store.get("shard#1");
    let failed = failures.take();
    let lines: Vec<String> = failed.iter().map(ToString::to_string).collect();
    assert_eq!(
        lines,
        [
            "reports: GetItem of report#7 returned Transport; 2 reads of this source failed in the tick",
            "store: GetItem of shard#1 returned ThrottlingException"
        ]
    );
    let faults: Vec<Option<&str>> = (failed.iter())
        .map(|failed| failed.fault.as_deref())
        .collect();
    assert_eq!(faults, [Some("Transport"), Some("ThrottlingException")]);
}
