//! A GET's early-expiry lead at the owner: which GETs of an object near its deadline are refused, and what the refusal leaves.
//!
//! Each test starts an owner with a mean lead of [`MEAN_US`] over a storage with one published object whose deadline is [`DEADLINE`], holds the storage's clock at one instant ahead of that deadline, and reads the object with [`GETS`] GETs, one after another. The owner draws each GET's lead from its request and its turn (`lead::draw`), so a test states what the leads' distribution gives for the whole run and no single GET's answer. An owner with joins on reads through `Volume::read_or_join_prepared` and one with joins off through `Volume::read_key_prepared`, and a run names which. The storage admits eight rights on an object, so a refusal that kept the right its lookup reserved would end a later GET of the run under object pressure, an outcome every run panics on.

use super::fetch::{Outcome, Releases};
use super::frame::Status;
use super::link::{Faults, network};
use super::owner::OwnerConfig;
use super::owner_tests::{Mux, OWNER, client, collect, drive, key, open, payload, pool, start_on};
use super::parked::FollowConfig;
use crate::storage::owner_fixture::{Device, arena, publish_until, set_clock, storage};
use crate::storage::{EngineBudget, LookupError, WorkBudget};

/// Storage clock ticks in a second: a record keeps its expiry in whole seconds.
const NANOS: u64 = 1_000_000_000;
/// The object's deadline on the storage's clock.
const DEADLINE: u64 = 100 * NANOS;
/// The mean lead the owners of these tests draw with, in microseconds.
const MEAN_US: u64 = 100_000;
/// `MEAN_US × ln 2` in nanoseconds, rounded down: the lead a GET exceeds with chance one half.
const HALF_NS: u64 = 69_314_718;
/// GETs one run reads the object with.
const GETS: u32 = 64;

/// What one run's GETs came to.
struct Run {
    complete: u32,
    missing: u32,
    /// ERROR frames of `Expired` and of `Missing` the owner sent.
    errors: (u64, u64),
    /// A lookup with no lead, behind the run's GETs.
    after: Result<(), LookupError>,
}

/// Reads the object [`GETS`] times through an owner whose mean lead is `mean_us`, with joins on or off, with the storage's clock held `gap` nanoseconds ahead of the deadline.
fn run(mean_us: u64, gap: u64, joins: bool) -> Run {
    let object = payload(900, 31);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("a release board");
    let (client_end, owner_end, net) = network(64, 8384, 30, [Faults::default(); 2]);
    set_clock(&storage, &[Some(NANOS)]);
    let mut device = Device::new(&storage, &buffers);
    publish_until(&storage, &mut device, &key(1), 0, &object, DEADLINE);
    let config = OwnerConfig {
        refresh_lead_us: mean_us,
        follow: if joins {
            OWNER.follow
        } else {
            FollowConfig::OFF
        },
        ..OWNER
    };
    let (mut owner, control) = start_on(
        config,
        &storage,
        device,
        &receive,
        Mux::new(vec![owner_end]),
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = open(&mut client, &mut owner, &control, &nets, 0);
    set_clock(&storage, &[Some(DEADLINE - gap)]);
    let (mut complete, mut missing) = (0, 0);
    for _ in 0..GETS {
        let get = client
            .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
            .expect("the GET is admitted");
        let mut bytes = Vec::new();
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            5_000,
            |clients| {
                collect(clients[0], get, &mut bytes);
                clients[0].outcome(get).is_some()
            },
        );
        collect(&mut client, get, &mut bytes);
        match client.outcome(get) {
            Some(Outcome::Complete) => {
                assert_eq!(bytes, object, "a GET that completes reads the object");
                complete += 1;
            }
            Some(Outcome::Missing) => {
                assert!(bytes.is_empty(), "a refused GET hands out no byte");
                missing += 1;
            }
            other => panic!("a GET ended {other:?}"),
        }
        assert!(client.retire(get), "a decided GET retires");
    }
    let serve = owner.serve_report();
    let errors = (
        serve.errors_of(Status::Expired),
        serve.errors_of(Status::Missing),
    );
    let after = {
        let mut reader = storage.register().expect("a registration");
        reader
            .lookup(&key(1), 2, &mut WorkBudget::new(1024))
            .map(drop)
    };
    drop(client);
    drop(owner);
    Run {
        complete,
        missing,
        errors,
        after,
    }
}

/// At the gap a lead exceeds with chance one half, the refused GETs of 64 number 32 give or take 16, four standard deviations of the binomial count, with joins on and with joins off. Each refusal is the owner's `Expired`, which the client reads as `Missing`, and the object stands behind them: a lookup with no lead still finds it. An owner that draws no lead refuses none of the 64, one whose leads all pass the gap refuses all, one that takes the mean in another unit does one or the other, and one that judges the lead on one of its two reads alone refuses none under the other.
#[test]
fn half_the_gets_at_the_median_lead_are_refused_and_the_object_stands() {
    for joins in [true, false] {
        let run = run(MEAN_US, HALF_NS, joins);
        assert_eq!(run.complete + run.missing, GETS, "joins {joins}");
        assert!(
            (16..=48).contains(&run.missing),
            "{} of {GETS} GETs refused, joins {joins}",
            run.missing
        );
        assert_eq!(
            run.errors,
            (u64::from(run.missing), 0),
            "each refusal is an Expired, joins {joins}"
        );
        assert_eq!(
            run.after,
            Ok(()),
            "the object stands until its deadline, joins {joins}"
        );
    }
}

/// No lead exceeds `64 × mean × ln 2`, 4.44 seconds here, so five seconds ahead of the deadline every GET reads the object.
#[test]
fn no_get_is_refused_farther_ahead_of_the_deadline_than_the_greatest_lead() {
    for joins in [true, false] {
        let run = run(MEAN_US, 5 * NANOS, joins);
        assert_eq!((run.complete, run.missing), (GETS, 0), "joins {joins}");
        assert_eq!(run.errors, (0, 0), "joins {joins}");
    }
}

/// An owner with a zero mean draws no lead: at the gap where half the leads of [`MEAN_US`] refuse, and one nanosecond ahead of the deadline, every GET reads the object.
#[test]
fn an_owner_with_no_lead_reads_the_object_until_its_deadline() {
    for (gap, joins) in [(HALF_NS, true), (HALF_NS, false), (1, true), (1, false)] {
        let run = run(0, gap, joins);
        assert_eq!(
            (run.complete, run.missing),
            (GETS, 0),
            "gap {gap}, joins {joins}"
        );
        assert_eq!(run.errors, (0, 0), "gap {gap}, joins {joins}");
    }
}
