//! After each listing returns, [`Sources`] reports it late if any interval between consecutive clock readings in
//! the tick exceeds `late_us`.

use std::cell::Cell;
use std::io;
use std::rc::Rc;

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::Namespace;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{InstanceSource, ListedVolume, VolumeSource};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::{Dynamo, Exchange, Fault};
use kestrike::storage::store::{Item, Key, Store, Version, Write};

use super::{Failures, Marks, NoReports, Noted, Refused, Sources};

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

    fn limit(&self, key: &str) -> usize {
        self.0 - key.len()
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).unwrap()
    }
}

#[test]
fn the_store_class_over_a_noting_exchange_states_the_limit_its_exchange_states_for_the_key() {
    let clock: Clock = Box::new(|| Ok(7));
    let noted = Noted::new(Short(1_000), &Failures::default(), &Marks::new(clock));
    let page = Key::Page(Shard::new(7).unwrap(), 10);
    assert_eq!(Dynamo(noted).limit(&page), 1_000 - "page#7#10".len());
}
