//! The report writer over a store of one record whose calls a case scripts: what each write carries and on
//! which version, what follows a write of unknown outcome, what an ended or a second writer's record meets,
//! and that a delivery waits for no store request.

use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

use super::{Counts, Failure, Named, PACE_US, Place, Sink, Writer, place};
use crate::failover::records::{Host, Namespace};
use crate::failover::report::tests::{unavailable_headroom, unobserved, writer_for};
use crate::failover::report::{self, BuildIdentity, stated};
use crate::host::agent::ReportSink;
use crate::storage::store::{Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write};

const HOST: u64 = 7;
const HOST_KEY: [u8; 32] = [0xA5; 32];

fn host() -> Host {
    Host::new(HOST).unwrap()
}

/// One boot of a host's report writer, which seals reports of rising sequence from 1.
struct Boot {
    writer: report::Writer,
    elapsed_us: u64,
}

impl Boot {
    fn of(host: Host, nonce: u8) -> Self {
        let period = NonZeroU64::new(1_000).unwrap();
        Self {
            writer: writer_for(host, &HOST_KEY, [nonce; 16], period),
            elapsed_us: 0,
        }
    }

    fn new(nonce: u8) -> Self {
        Self::of(host(), nonce)
    }

    fn seal(&mut self) -> Vec<u8> {
        let build = BuildIdentity {
            era: 1,
            digest: None,
        };
        let state = unobserved(build, unavailable_headroom());
        self.elapsed_us += 1_000;
        let sealed = self
            .writer
            .seal(&state, &[], 1_750_000_000_000_000, self.elapsed_us);
        sealed.unwrap()
    }
}

/// What a scripted call does in the place of the store's own answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The read returns no value.
    Unread,
    /// The write commits and its reply is lost.
    UnknownCommitted,
    /// The write does not commit and no reply says so.
    UnknownLost,
    /// The write's reply is lost now and the write reaches the store at [`Table::land`].
    UnknownLate,
    /// The store answers the write as over its rate limit and does not commit it.
    Throttled,
    /// The store commits the write and answers it as over its rate limit.
    ThrottledCommitted,
    Unsent,
    Rejected,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Read,
    Write(Write),
}

type Hook = Box<dyn FnMut(&Call) + Send>;

#[derive(Default)]
struct Mem {
    record: Option<Item>,
    calls: Vec<Call>,
    /// The faults of the next calls, in order: the first stands for the next call of its kind, a read for
    /// [`Fault::Unread`] and a write for every other. A call with none is answered by the record.
    faults: VecDeque<Fault>,
    /// The writes whose replies were lost and that have not reached the store.
    late: Vec<Write>,
    /// Runs at the start of each call, ahead of its answer.
    hook: Option<Hook>,
}

impl Mem {
    /// The store's own answer to `write`: a create of an absent record or an exact-version replacement.
    fn commit(&mut self, write: &Write) -> Outcome {
        let version = match (write, &self.record) {
            (Write::Create(_), None) => Version::FIRST,
            (Write::Exact { expect, .. }, Some(item)) if item.version == *expect => {
                expect.next().unwrap()
            }
            _ => return Outcome::NotCommitted(Refusal::Condition),
        };
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        self.record = Some(Item {
            version,
            value: value.clone(),
        });
        Outcome::Committed(version)
    }
}

/// A store of one record, shared by the writers of a case and by the case itself.
#[derive(Clone, Default)]
struct Table(Arc<Mutex<Mem>>);

impl Table {
    fn mem(&self) -> std::sync::MutexGuard<'_, Mem> {
        self.0.lock().unwrap()
    }

    fn fault(&self, faults: impl IntoIterator<Item = Fault>) {
        self.mem().faults.extend(faults);
    }

    fn calls(&self) -> Vec<Call> {
        self.mem().calls.clone()
    }

    fn record(&self) -> Option<Item> {
        self.mem().record.clone()
    }

    /// The value and the version of the record, which a case states stands.
    fn stands(&self) -> (Vec<u8>, u64) {
        let item = self.record().expect("the record stands");
        (item.value, item.version.get())
    }

    /// The store takes each write whose reply was lost, in the order they were sent.
    fn land(&self) -> Vec<Outcome> {
        let mut mem = self.mem();
        let late = std::mem::take(&mut mem.late);
        late.iter().map(|write| mem.commit(write)).collect()
    }

    /// Starts a call: logs it, runs the hook with the lock free, and returns the call's fault, the script's
    /// next one where it is a fault of the call's kind.
    fn begin(&self, call: Call) -> Option<Fault> {
        let hook = {
            let mut mem = self.mem();
            mem.calls.push(call.clone());
            mem.hook.take()
        };
        if let Some(mut hook) = hook {
            hook(&call);
            self.mem().hook.get_or_insert(hook);
        }
        let read = call == Call::Read;
        let mut mem = self.mem();
        let fits = (mem.faults.front()).is_some_and(|fault| (*fault == Fault::Unread) == read);
        fits.then(|| mem.faults.pop_front()).flatten()
    }
}

impl Store for Table {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        assert_eq!(
            *key,
            Key::Report(host()),
            "the writer names its host's record alone"
        );
        match self.begin(Call::Read) {
            Some(Fault::Unread) => Err(Unavailable),
            Some(fault) => panic!("{fault:?} is no fault of a read"),
            None => Ok(self.record()),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        assert_eq!(
            *key,
            Key::Report(host()),
            "the writer names its host's record alone"
        );
        let fault = self.begin(Call::Write(write.clone()));
        let mut mem = self.mem();
        match fault {
            None => mem.commit(write),
            Some(Fault::UnknownCommitted) => {
                mem.commit(write);
                Outcome::Unknown
            }
            Some(Fault::UnknownLost) => Outcome::Unknown,
            Some(Fault::UnknownLate) => {
                mem.late.push(write.clone());
                Outcome::Unknown
            }
            Some(Fault::Throttled) => Outcome::Throttled,
            Some(Fault::ThrottledCommitted) => {
                mem.commit(write);
                Outcome::Throttled
            }
            Some(Fault::Unsent) => Outcome::NotCommitted(Refusal::Unsent),
            Some(Fault::Rejected) => Outcome::NotCommitted(Refusal::Rejected),
            Some(Fault::Denied) => Outcome::NotCommitted(Refusal::Denied),
            Some(Fault::Unread) => panic!("Unread is no fault of a write"),
        }
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([1; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// A table with a writer of the host over it and the two ends of the writer's place.
fn world() -> (Table, Writer<Table>, Sink, Place) {
    let table = Table::default();
    let (sink, place) = place();
    (table.clone(), Writer::new(table, host()), sink, place)
}

fn create(seal: &[u8]) -> Call {
    Call::Write(Write::Create(seal.to_vec()))
}

fn exact(expect: u64, seal: &[u8]) -> Call {
    Call::Write(Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: seal.to_vec(),
    })
}

fn failed(failure: Failure) -> Named {
    Named::Failed(host(), failure)
}

/// The version of the record, which a case states stands.
fn version(table: &Table) -> Version {
    table.record().expect("the record stands").version
}

/// NEWEST-SEAL: three seals land ahead of one attempt, and the attempt sends one write, of the third. A writer
/// that queues sends the first, or three writes.
#[test]
fn a_write_carries_the_newest_seal_and_none_that_waited_behind_another() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let seals = [boot.seal(), boot.seal(), boot.seal()];
    for seal in &seals {
        sink.deliver(seal);
    }
    assert_eq!(writer.attempt(&place), []);
    // The start knows no version: one read, which finds no record, and the create of the newest seal.
    assert_eq!(table.calls(), [Call::Read, create(&seals[2])]);
    assert_eq!(table.stands(), (seals[2].clone(), 1));
    // No seal waits behind it: further attempts send nothing.
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls().len(), 2);
    let written = Counts {
        written: 1,
        ..Counts::default()
    };
    assert_eq!(writer.counts(), written);
}

/// The place holds one seal: a delivery takes the place of the seal that waited, and a take empties it.
#[test]
fn the_place_holds_one_seal_and_a_delivery_replaces_it() {
    let (mut sink, place) = place();
    assert_eq!(place.take(), None);
    sink.deliver(b"first");
    sink.deliver(b"second");
    assert_eq!(place.take().as_deref(), Some(&b"second"[..]));
    assert_eq!(place.take(), None);
}

/// NEWEST-SEAL: each write names the version the writer last knew. Where another commit moved the record, the
/// writer's next write still names the version it knew and the store refuses it. A writer that asks the store
/// for the record's present version at each write, which is a write with no condition, names version 4 here
/// and takes the other record's place.
#[test]
fn each_write_stands_on_the_version_the_writer_last_knew() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let seals = [boot.seal(), boot.seal(), boot.seal()];
    for seal in &seals {
        sink.deliver(seal);
        assert_eq!(writer.attempt(&place), []);
    }
    let sent = [
        Call::Read,
        create(&seals[0]),
        exact(1, &seals[1]),
        exact(2, &seals[2]),
    ];
    assert_eq!(table.calls(), sent);
    let other = Boot::new(2).seal();
    let moved = Write::Exact {
        expect: version(&table),
        value: other.clone(),
    };
    assert_eq!(
        table.mem().commit(&moved),
        Outcome::Committed(Version::new(4).unwrap())
    );
    let late = boot.seal();
    sink.deliver(&late);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls().last(), Some(&exact(3, &late)));
    assert_eq!(table.stands(), (other, 4));
    assert_eq!(writer.counts().moved, 1);
}

/// NEWEST-SEAL: behind a write of unknown outcome, and behind a throttled one, the next request is a read of
/// the record. Where the read shows the held seal, the write had committed and no second write goes out;
/// where it shows the earlier seal, the held one is written on the version read. A writer that sends its
/// next write with no read fails the second request's kind.
#[test]
fn a_write_of_unknown_outcome_is_settled_by_a_read_ahead_of_the_next_write() {
    let faults = [
        (Fault::UnknownCommitted, Failure::Unknown),
        (Fault::UnknownLost, Failure::Unknown),
        (Fault::Throttled, Failure::Throttled),
        (Fault::ThrottledCommitted, Failure::Throttled),
    ];
    for (fault, failure) in faults {
        let (table, mut writer, mut sink, place) = world();
        let mut boot = Boot::new(1);
        let (first, second) = (boot.seal(), boot.seal());
        sink.deliver(&first);
        assert_eq!(writer.attempt(&place), []);
        table.fault([fault]);
        sink.deliver(&second);
        assert_eq!(writer.attempt(&place), [failed(failure)], "{fault:?}");
        let sent = table.calls();
        assert_eq!(sent, [Call::Read, create(&first), exact(1, &second)]);
        assert_eq!(writer.attempt(&place), [], "{fault:?}");
        let calls = table.calls();
        assert_eq!(calls[sent.len()], Call::Read, "{fault:?}");
        match fault {
            Fault::UnknownCommitted | Fault::ThrottledCommitted => {
                assert_eq!(calls.len(), sent.len() + 1, "{fault:?}");
                assert_eq!(writer.counts().passed, 1, "{fault:?}");
            }
            _ => assert_eq!(calls[sent.len() + 1..], [exact(1, &second)], "{fault:?}"),
        }
        assert_eq!(table.stands(), (second, 2), "{fault:?}");
    }
}

/// WRITER-LAG: three writes in a row end unknown and never reach the store, each with a newer seal. While none
/// commits the record keeps its version and its bytes. The commit that follows carries the seal that the writer
/// took last, one version above, so no older seal was committed between. The whole trace stands: a read
/// ahead of each write but the first of the run, also behind a second and a third unknown outcome.
#[test]
fn behind_a_run_of_unknown_outcomes_the_next_commit_carries_the_newest_seal_and_no_older_one() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let first = boot.seal();
    sink.deliver(&first);
    assert_eq!(writer.attempt(&place), []);
    let mut trace = vec![Call::Read, create(&first)];
    for round in 0..3 {
        let seal = boot.seal();
        sink.deliver(&seal);
        table.fault([Fault::UnknownLost]);
        let named = writer.attempt(&place);
        let once: &[Named] = if round == 0 {
            &[failed(Failure::Unknown)]
        } else {
            &[]
        };
        assert_eq!(named, once, "round {round}");
        assert_eq!(table.stands(), (first.clone(), 1), "round {round}");
        if round > 0 {
            trace.push(Call::Read);
        }
        trace.push(exact(1, &seal));
    }
    let newest = boot.seal();
    sink.deliver(&newest);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.stands(), (newest.clone(), 2));
    trace.extend([Call::Read, exact(1, &newest)]);
    assert_eq!(table.calls(), trace);
    assert_eq!(writer.counts().unknown, 3);
    assert_eq!(writer.counts().written, 2);
}

/// NEWEST-SEAL: a seal that lands while the settling read is out is the one the write behind that read
/// carries.
#[test]
fn a_seal_that_lands_while_the_settling_read_is_out_is_the_one_the_write_carries() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let (waited, landed) = (boot.seal(), boot.seal());
    sink.deliver(&waited);
    let late = landed.clone();
    table.mem().hook = Some(Box::new(move |call| {
        if *call == Call::Read {
            sink.deliver(&late);
        }
    }));
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls(), [Call::Read, create(&landed)]);
}

/// NEWEST-SEAL, the take as the moment of choice: a seal lands as a write of an older seal begins, behind that
/// attempt's last take, and that write ends unknown. The seal waits for the attempt behind it, which reads the
/// record and commits it: three requests from the seal's landing to its commit, the write that was out, the
/// settling read and the write that carries it.
#[test]
fn a_seal_that_lands_as_a_write_begins_is_committed_by_the_attempt_behind_one_unknown_write() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let (first, out, landed) = (boot.seal(), boot.seal(), boot.seal());
    sink.deliver(&first);
    assert_eq!(writer.attempt(&place), []);
    sink.deliver(&out);
    let (late, began) = (landed.clone(), exact(1, &out));
    let mut lands = Some(sink);
    table.mem().hook = Some(Box::new(move |call| {
        if *call == began
            && let Some(mut sink) = lands.take()
        {
            sink.deliver(&late);
            // The sink stays with the hook, so the place stays open.
            lands = Some(sink);
        }
    }));
    table.fault([Fault::UnknownLost]);
    assert_eq!(writer.attempt(&place), [failed(Failure::Unknown)]);
    assert_eq!(writer.attempt(&place), []);
    let from_landing = [exact(1, &out), Call::Read, exact(1, &landed)];
    assert_eq!(table.calls()[2..], from_landing);
    assert_eq!(table.stands(), (landed, 2));
}

/// LATE-WRITE-LOSES: a writer ends with a write in flight. Where that write reaches the store behind the
/// running writer's commit, its condition fails. Where it reaches the store between the running writer's read
/// and its write, the running writer's condition fails, it reads the record of the other boot and replaces it
/// on its version. In both orders the record ends as the running writer's newest seal, and the change of boot
/// is counted once.
#[test]
fn an_ended_writer_s_late_write_takes_the_place_of_no_newer_seal() {
    for lands_first in [false, true] {
        let table = Table::default();
        let (mut old_sink, old_place) = place();
        let mut ended = Writer::new(table.clone(), host());
        let mut old = Boot::new(1);
        old_sink.deliver(&old.seal());
        assert_eq!(ended.attempt(&old_place), []);
        old_sink.deliver(&old.seal());
        table.fault([Fault::UnknownLate]);
        assert_eq!(ended.attempt(&old_place), [failed(Failure::Unknown)]);
        drop((ended, old_sink, old_place));

        let (mut sink, place) = place();
        let mut running = Writer::new(table.clone(), host());
        let mut new = Boot::new(2);
        let seal = new.seal();
        sink.deliver(&seal);
        if lands_first {
            let (store, mut landed) = (table.clone(), false);
            table.mem().hook = Some(Box::new(move |call| {
                if *call != Call::Read && !std::mem::replace(&mut landed, true) {
                    let committed = Outcome::Committed(Version::new(2).unwrap());
                    assert_eq!(store.land(), [committed]);
                }
            }));
        }
        let boot = Named::Boot {
            host: host(),
            other: Some([1; 16]),
            changes: 1,
        };
        assert_eq!(running.attempt(&place), [boot], "{lands_first}");
        if lands_first {
            // The record of the ended boot stands at version 2, and the running writer's second reading of
            // that boot names nothing more.
            assert_eq!(running.counts().moved, 1);
            assert_eq!(running.attempt(&place), []);
            assert_eq!(table.stands(), (seal.clone(), 3));
        } else {
            let refused = Outcome::NotCommitted(Refusal::Condition);
            assert_eq!(table.land(), [refused]);
            assert_eq!(table.stands(), (seal.clone(), 2));
        }
        assert_eq!(running.counts().boots, 1, "{lands_first}");
        assert_eq!(running.counts().displaced, 0, "{lands_first}");
    }
}

/// LATE-WRITE-LOSES: where the record moved and holds a seal of the writer's own boot with a higher sequence
/// than the held one, the held seal is dropped and counted: the writer sends no write of it and writes on from
/// that version.
#[test]
fn a_record_of_the_writer_s_own_boot_with_a_higher_sequence_ends_the_held_seal() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let (one, two, three, four) = (boot.seal(), boot.seal(), boot.seal(), boot.seal());
    sink.deliver(&one);
    assert_eq!(writer.attempt(&place), []);
    let ahead = Write::Exact {
        expect: version(&table),
        value: three.clone(),
    };
    table.mem().commit(&ahead);
    sink.deliver(&two);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls()[2..], [exact(1, &two), Call::Read]);
    assert_eq!(table.stands(), (three, 2));
    assert_eq!(writer.counts().passed, 1);
    sink.deliver(&four);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls().last(), Some(&exact(2, &four)));
    assert_eq!(writer.counts().boots, 0);
}

/// LATE-WRITE-LOSES: two writers run at once for one host number. Each reads the other's record where it last
/// wrote its own, says so once for that change of boot, replaces the record and goes on. The line says what
/// the read found and what the writer sets out to do, and of a second writer only that it or another hand put
/// the record.
#[test]
fn two_writers_that_run_at_once_are_named_once_for_each_change_of_boot_and_neither_stops() {
    let table = Table::default();
    let mut writers = [1_u8, 2].map(|nonce| {
        let (sink, place) = place();
        let writer = Writer::new(table.clone(), host());
        (writer, sink, place, Boot::new(nonce))
    });
    let [first, second] = &mut writers;
    first.1.deliver(&first.3.seal());
    assert_eq!(first.0.attempt(&first.2), []);
    // The second writer's start reads the first's record as it reads what an ended writer left.
    second.1.deliver(&second.3.seal());
    let left = Named::Boot {
        host: host(),
        other: Some([1; 16]),
        changes: 1,
    };
    assert_eq!(second.0.attempt(&second.2), [left]);
    let mut stands = 2;
    for round in 1..=3 {
        for (at, other) in [(0, 2_u8), (1, 1)] {
            let (writer, sink, place, boot) = &mut writers[at];
            let seal = boot.seal();
            sink.deliver(&seal);
            // The write on the version this writer knew is refused, and nothing is said of it yet.
            assert_eq!(writer.attempt(place), [], "round {round}, writer {at}");
            let displaced = Named::Displaced {
                host: host(),
                other: Some([other; 16]),
                changes: round + at as u64,
            };
            assert_eq!(
                writer.attempt(place),
                [displaced],
                "round {round}, writer {at}"
            );
            stands += 1;
            assert_eq!(table.stands(), (seal, stands), "round {round}, writer {at}");
        }
    }
    let counts = writers.map(|(writer, ..)| writer.counts());
    assert_eq!(counts.map(|counts| counts.displaced), [3, 3]);
    assert_eq!(counts.map(|counts| counts.boots), [3, 4]);
    assert_eq!(counts.map(|counts| counts.written), [4, 4]);
    let line = Named::Displaced {
        host: host(),
        other: Some([2; 16]),
        changes: 1,
    };
    assert_eq!(
        line.to_string(),
        "report writer of host 7: a read found that the record holds a report of boot \
         02020202020202020202020202020202 where this writer last read or wrote a report of its own boot, so a \
         second writer for this host's number or another hand put it; the writer sets out to replace it on its \
         version and does not stop; change of boot 1"
    );
}

/// BESIDE-THE-LOOP: each failure is counted by its kind, and a kind is named once behind the start and once
/// behind each commit. A refused, unsent or denied write leaves the version the writer knew, so no read
/// follows it.
#[test]
fn each_failure_is_counted_and_its_kind_named_once_behind_the_start_and_behind_each_commit() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let seal = boot.seal();
    sink.deliver(&seal);
    table.fault([Fault::Unread, Fault::Unread]);
    assert_eq!(writer.attempt(&place), [failed(Failure::Unread)]);
    assert_eq!(writer.attempt(&place), []);
    table.fault([Fault::Unsent, Fault::Unsent, Fault::Denied, Fault::Rejected]);
    assert_eq!(writer.attempt(&place), [failed(Failure::Unsent)]);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.attempt(&place), [failed(Failure::Denied)]);
    assert_eq!(writer.attempt(&place), [failed(Failure::Rejected)]);
    assert_eq!(writer.attempt(&place), []);
    let reads = [Call::Read, Call::Read, Call::Read];
    let writes = [(); 5].map(|()| create(&seal));
    assert_eq!(table.calls(), [&reads[..], &writes[..]].concat());
    let counted = Counts {
        written: 1,
        unread: 2,
        unsent: 2,
        denied: 1,
        rejected: 1,
        ..Counts::default()
    };
    assert_eq!(writer.counts(), counted);
    sink.deliver(&boot.seal());
    table.fault([Fault::Unsent]);
    assert_eq!(writer.attempt(&place), [failed(Failure::Unsent)]);
    assert_eq!(
        failed(Failure::Unsent).to_string(),
        "report writer of host 7: a write's call ended ahead of its first request byte; the writer keeps the \
         seal for its next attempt"
    );
}

/// A seal whose header states no writer of the writer's host is dropped and counted, and no request goes out
/// for it.
#[test]
fn a_seal_whose_header_states_no_writer_of_this_host_is_dropped_and_counted() {
    let (table, mut writer, mut sink, place) = world();
    sink.deliver(b"no report");
    assert_eq!(writer.attempt(&place), [failed(Failure::Unstated)]);
    let foreign = Boot::of(Host::new(HOST + 1).unwrap(), 1).seal();
    assert_eq!(
        stated(&foreign).map(|(writer, _)| writer.host.get()),
        Some(HOST + 1)
    );
    sink.deliver(&foreign);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls(), []);
    assert_eq!(writer.counts().unstated, 2);
}

/// Waits until `met` holds, for at most ten seconds.
#[track_caller]
fn until(mut met: impl FnMut() -> bool) {
    for _ in 0..10_000 {
        if met() {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the condition did not hold within ten seconds");
}

/// BESIDE-THE-LOOP: the store holds the writer's first write with no answer. A hundred deliveries return all
/// the same, and once the store answers, the writer's next write carries the last of them and none between.
/// Dropping the sink ends the run. A delivery that waits for the writer or for its store request does not
/// return here, and the case fails at the deliveries' end.
#[test]
fn a_delivery_returns_while_a_store_request_holds_the_writer() {
    let table = Table::default();
    let (mut sink, place) = place();
    let (entered, entry) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let mut held = false;
    table.mem().hook = Some(Box::new(move |call| {
        if *call != Call::Read && !std::mem::replace(&mut held, true) {
            entered.send(()).unwrap();
            let _ = released.recv();
        }
    }));
    let writer = Writer::new(table.clone(), host());
    let run = std::thread::spawn(move || {
        let mut said = Vec::new();
        let counts = writer.run(&place, |named| said.push(named));
        (counts, said)
    });
    let mut boot = Boot::new(1);
    let first = boot.seal();
    sink.deliver(&first);
    entry.recv_timeout(Duration::from_secs(10)).unwrap();
    let (delivered, deliveries) = mpsc::channel();
    std::thread::spawn(move || {
        let mut last = Vec::new();
        for _ in 0..100 {
            last = boot.seal();
            sink.deliver(&last);
        }
        let _ = delivered.send((sink, last));
    });
    let returned = deliveries.recv_timeout(Duration::from_secs(10));
    let (sink, last) = returned.expect("each delivery returns while the store holds the writer");
    assert_eq!(
        table.record(),
        None,
        "the store still holds the first write"
    );
    release.send(()).unwrap();
    until(|| table.record().is_some_and(|item| item.value == last));
    drop(sink);
    let (counts, said) = run.join().unwrap();
    assert_eq!(said, []);
    assert_eq!(counts.written, 2);
    assert_eq!(table.calls(), [Call::Read, create(&first), exact(1, &last)]);
}

/// The wait that the pace's case steps in the place of the place's own: a rest ends where the case has stepped
/// the clock to its end or has ended the run, and at nothing else.
#[derive(Default)]
struct Stepped {
    steps: Mutex<Steps>,
    changed: Condvar,
}

#[derive(Default)]
struct Steps {
    now_us: u64,
    /// The length of each rest the writer asked for.
    asked: Vec<u64>,
    /// The end of the rest the writer stands in.
    resting: Option<u64>,
    over: bool,
}

impl Stepped {
    /// The writer's side: a rest of `us` from the clock's time, which returns whether the run goes on.
    fn rest(&self, us: u64) -> bool {
        let mut steps = self.steps.lock().unwrap();
        steps.asked.push(us);
        let end_us = steps.now_us + us;
        steps.resting = Some(end_us);
        self.changed.notify_all();
        let resting = |steps: &mut Steps| steps.now_us < end_us && !steps.over;
        let mut steps = self.changed.wait_while(steps, resting).unwrap();
        steps.resting = None;
        !steps.over
    }

    /// Waits until the writer stands in its rest of the number `rest`, counted from 1, and returns that rest's
    /// end. Every request of the attempt ahead of that rest is sent by then.
    #[track_caller]
    fn resting(&self, rest: usize) -> u64 {
        let ahead = |steps: &mut Steps| steps.asked.len() < rest || steps.resting.is_none();
        let steps = self.steps.lock().unwrap();
        let limit = Duration::from_secs(10);
        let (steps, timed) = (self.changed.wait_timeout_while(steps, limit, ahead)).unwrap();
        assert!(
            !timed.timed_out(),
            "the writer stands in no rest {rest} within ten seconds"
        );
        assert_eq!(steps.asked.len(), rest, "the rests the writer asked for");
        steps.resting.unwrap()
    }

    fn step(&self, to_us: u64) {
        self.steps.lock().unwrap().now_us = to_us;
        self.changed.notify_all();
    }

    fn end(&self) {
        self.steps.lock().unwrap().over = true;
        self.changed.notify_all();
    }
}

/// PACED: the run asks its wait for one rest of `PACE_US` behind each attempt and makes no attempt while that
/// rest stands. The store fails the writer's first read. With the clock one microsecond below the rest's end the
/// writer has sent nothing more, also once a newer seal has landed inside the rest; with the clock at the end it
/// reads again, writes the seal that landed, and asks for its next rest. A run that asks for a part of the
/// pace, or for no rest while it holds a seal, fails the length asked or sends its second read below the end.
/// The wait is the case's: the place's own wait, which `run` hands to the same loop, ends at the sink's end
/// and at its time alone (`Place::rest`).
#[test]
fn the_rest_is_asked_of_the_wait_once_behind_each_attempt_and_no_attempt_comes_below_its_end() {
    let table = Table::default();
    table.fault([Fault::Unread]);
    let (mut sink, place) = place();
    let writer = Writer::new(table.clone(), host());
    let wait = Arc::new(Stepped::default());
    let rests = Arc::clone(&wait);
    let run = std::thread::spawn(move || writer.paced(&place, |_, us| rests.rest(us), |_| ()));
    let mut boot = Boot::new(1);
    let (first, landed) = (boot.seal(), boot.seal());
    sink.deliver(&first);
    let end_us = wait.resting(1);
    assert_eq!(end_us, PACE_US);
    assert_eq!(table.calls(), [Call::Read]);
    wait.step(end_us - 1);
    sink.deliver(&landed);
    assert_eq!(wait.resting(1), end_us);
    assert_eq!(table.calls(), [Call::Read]);
    wait.step(end_us);
    assert_eq!(wait.resting(2), end_us + PACE_US);
    assert_eq!(table.calls(), [Call::Read, Call::Read, create(&landed)]);
    wait.end();
    let counts = run.join().unwrap();
    assert_eq!((counts.unread, counts.written), (1, 1));
}

/// BESIDE-THE-LOOP: when the sink is gone the run ends and drops the seal in the place and the seal in the
/// writer's hand. A sink that is gone ahead of the run leaves a seal in the place, and the run sends nothing. A
/// sink that goes while a write is out, behind a newer delivery, leaves one seal in the writer's hand, the one
/// whose write the store did not take, and one in the place: the run ends behind that write with no further
/// request. A run that sends what it still holds at its end sends a create behind the sink's end in both.
#[test]
fn at_the_sink_s_end_the_seal_in_the_place_and_the_seal_in_the_writer_s_hand_are_dropped() {
    let mut boot = Boot::new(1);
    let (first, second) = (boot.seal(), boot.seal());
    let (table, writer, mut sink, place) = world();
    sink.deliver(&first);
    drop(sink);
    assert_eq!(writer.run(&place, |_| ()), Counts::default());
    assert_eq!(table.calls(), []);

    let (table, writer, mut sink, place) = world();
    sink.deliver(&first);
    table.fault([Fault::Unsent]);
    let mut ends = Some(sink);
    table.mem().hook = Some(Box::new(move |call| {
        if *call != Call::Read
            && let Some(mut sink) = ends.take()
        {
            // The newer seal lands, and the sink is dropped here.
            sink.deliver(&second);
        }
    }));
    let mut said = Vec::new();
    let counts = writer.run(&place, |named| said.push(named));
    assert_eq!(said, [failed(Failure::Unsent)]);
    assert_eq!(table.calls(), [Call::Read, create(&first)]);
    assert_eq!(table.record(), None);
    let counted = Counts {
        unsent: 1,
        ..Counts::default()
    };
    assert_eq!(counts, counted);
}

/// A writer behind one commit of its own and one of another hand: the record holds the fourth seal of the
/// writer's boot at version 2, the writer knew version 1, and its write of the second seal on that version was
/// refused, so its next attempt reads the record. The five seals are the boot's first five.
fn behind_a_higher_sequence() -> (Table, Writer<Table>, Sink, Place, [Vec<u8>; 5]) {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let seals = [(); 5].map(|()| boot.seal());
    sink.deliver(&seals[0]);
    assert_eq!(writer.attempt(&place), []);
    let ahead = Write::Exact {
        expect: version(&table),
        value: seals[3].clone(),
    };
    table.mem().commit(&ahead);
    sink.deliver(&seals[1]);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls()[2..], [exact(1, &seals[1])]);
    (table, writer, sink, place, seals)
}

/// LATE-WRITE-LOSES, on the near side of the settling read: the read finds the fourth seal of the writer's boot,
/// and the third seal lands while that read is out, so it is the attempt's last take. It is not above the
/// record's sequence: the writer drops it, counts it and sends no write. A writer that compares only the seal
/// it held ahead of the read writes the third seal over the fourth.
#[test]
fn a_seal_that_lands_in_the_settling_read_at_or_below_the_sequence_it_found_is_dropped_and_counted()
{
    let (table, mut writer, sink, place, seals) = behind_a_higher_sequence();
    let sink = Arc::new(Mutex::new(sink));
    let (lands, third, mut landed) = (Arc::clone(&sink), seals[2].clone(), false);
    table.mem().hook = Some(Box::new(move |call| {
        if *call == Call::Read && !std::mem::replace(&mut landed, true) {
            lands.lock().unwrap().deliver(&third);
        }
    }));
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls()[3..], [Call::Read]);
    assert_eq!(table.stands(), (seals[3].clone(), 2));
    assert_eq!(writer.counts().passed, 1);
    sink.lock().unwrap().deliver(&seals[4]);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls()[4..], [exact(2, &seals[4])]);
    assert_eq!(table.stands(), (seals[4].clone(), 3));
}

/// LATE-WRITE-LOSES, on the far side of the settling read: the read finds the fourth seal of the writer's boot
/// and the held second seal is dropped. The third seal lands behind that attempt, and then the fourth once
/// more. The writer keeps the record's boot and sequence from its read, so each is dropped and counted with no
/// request. A writer that keeps the version alone writes the third seal over the fourth on that version.
#[test]
fn a_seal_that_lands_behind_an_attempt_at_or_below_the_record_s_sequence_is_dropped_and_counted() {
    let (table, mut writer, mut sink, place, seals) = behind_a_higher_sequence();
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.counts().passed, 1);
    for (seal, passed) in [(&seals[2], 2), (&seals[3], 3)] {
        sink.deliver(seal);
        assert_eq!(writer.attempt(&place), []);
        assert_eq!(writer.counts().passed, passed);
    }
    assert_eq!(table.calls()[3..], [Call::Read]);
    assert_eq!(table.stands(), (seals[3].clone(), 2));
    sink.deliver(&seals[4]);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls()[4..], [exact(2, &seals[4])]);
}

/// LATE-WRITE-LOSES: the writer commits three seals in their order. The second is then handed over once more,
/// as an output of an earlier turn that is delivered again, and then the third. The writer keeps the boot and
/// the sequence of its last answered commit, so each is dropped and counted and no request goes out. A writer
/// that orders seals by their delivery alone writes the second seal over the third.
#[test]
fn an_older_seal_delivered_again_behind_a_commit_is_dropped_and_no_write_goes_out() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let seals = [boot.seal(), boot.seal(), boot.seal()];
    for seal in &seals {
        sink.deliver(seal);
        assert_eq!(writer.attempt(&place), []);
    }
    let sent = table.calls();
    assert_eq!(sent.len(), 4);
    for (seal, passed) in [(&seals[1], 1), (&seals[2], 2)] {
        sink.deliver(seal);
        assert_eq!(writer.attempt(&place), []);
        assert_eq!(writer.counts().passed, passed);
    }
    assert_eq!(table.calls(), sent);
    assert_eq!(table.stands(), (seals[2].clone(), 3));
}

/// Another hand's write of a seal of the boot `boot` in the record's place, on the version that stands.
fn put(table: &Table, boot: u8) -> Vec<u8> {
    let seal = Boot::new(boot).seal();
    let write = match table.record() {
        None => Write::Create(seal.clone()),
        Some(item) => Write::Exact {
            expect: item.version,
            value: seal.clone(),
        },
    };
    let committed = table.mem().commit(&write);
    assert!(matches!(committed, Outcome::Committed(_)), "{committed:?}");
    seal
}

/// LATE-WRITE-LOSES: a change of boot is counted and said once for each boot that the writer reads in the
/// record's place, a second one ahead of a commit of the writer's own as well. The record holds a seal of boot 2
/// and the store denies the writer's write; another hand then puts a seal of boot 3 there. The writer's next
/// read says the second change. A writer that keeps one flag for a record of another boot says nothing of
/// boot 3.
#[test]
fn a_second_change_of_boot_ahead_of_an_own_commit_is_counted_and_told() {
    let (table, mut writer, mut sink, place) = world();
    put(&table, 2);
    let seal = Boot::new(1).seal();
    sink.deliver(&seal);
    table.fault([Fault::Denied]);
    let change = |other: u8, changes| Named::Boot {
        host: host(),
        other: Some([other; 16]),
        changes,
    };
    let named = writer.attempt(&place);
    assert_eq!(named, [change(2, 1), failed(Failure::Denied)]);
    put(&table, 3);
    // The write on the version of boot 2's record is refused, and the read behind it finds boot 3.
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.attempt(&place), [change(3, 2)]);
    assert_eq!(table.stands(), (seal, 3));
    let counts = writer.counts();
    assert_eq!((counts.boots, counts.displaced, counts.moved), (2, 0, 1));
}

/// BESIDE-THE-LOOP: a line says what the writer read or was answered and what it sets out to do, and none says
/// that a write committed. The record holds an ended boot's seal and the store denies the writer's write of its
/// own: the attempt's two lines are the read's finding with the writer's intent, and the denial. The record
/// stands as the read found it. A line that says the record "was replaced" at that read states a write that
/// the store never took.
#[test]
fn a_line_says_what_the_read_saw_and_what_the_writer_sets_out_to_do_and_a_denied_write_changes_no_line()
 {
    let (table, mut writer, mut sink, place) = world();
    let left = put(&table, 2);
    sink.deliver(&Boot::new(1).seal());
    table.fault([Fault::Denied, Fault::Denied]);
    let named = writer.attempt(&place);
    let lines: Vec<String> = named.iter().map(ToString::to_string).collect();
    let said = [
        "report writer of host 7: a read found that the record holds a report of boot \
         02020202020202020202020202020202; the writer sets out to replace it on its version; change of boot 1",
        "report writer of host 7: the store denied a write to this host's principal; the writer keeps the seal \
         for its next attempt",
    ];
    assert_eq!(lines, said);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.stands(), (left, 1));
    assert_eq!(writer.counts().written, 0);
    assert_eq!(writer.counts().denied, 2);
}

/// `Counts::written` counts the store's answers that a write committed. The store commits the writer's second
/// write and loses its reply: the settling read finds that seal as the record, the seal counts as passed and no
/// second write of it goes out, and `written` stays at the one answer. A kind of failure is said again only
/// behind a commit that the store answered: the unknown outcome behind the unanswered commit is not said, and
/// the one behind the next answered commit is.
#[test]
fn written_counts_the_store_s_answers_and_a_commit_that_no_answer_told_is_not_among_them() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let (first, second, third) = (boot.seal(), boot.seal(), boot.seal());
    sink.deliver(&first);
    assert_eq!(writer.attempt(&place), []);
    table.fault([Fault::UnknownCommitted]);
    sink.deliver(&second);
    assert_eq!(writer.attempt(&place), [failed(Failure::Unknown)]);
    assert_eq!(table.stands(), (second, 2));
    assert_eq!(writer.attempt(&place), []);
    let counted = Counts {
        written: 1,
        unknown: 1,
        passed: 1,
        ..Counts::default()
    };
    assert_eq!(writer.counts(), counted);
    table.fault([Fault::UnknownLost]);
    sink.deliver(&third);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.stands(), (third, 3));
    table.fault([Fault::UnknownLost]);
    sink.deliver(&boot.seal());
    assert_eq!(writer.attempt(&place), [failed(Failure::Unknown)]);
}

/// LATE-WRITE-LOSES: a record whose bytes state no writer of this host, as bytes that are no report and a seal
/// of another host's are, is one the writer sets out to replace on its version, and says so with no boot.
#[test]
fn a_record_that_states_no_writer_of_this_host_is_replaced_on_its_version() {
    let foreign = Boot::of(Host::new(HOST + 1).unwrap(), 1).seal();
    for value in [b"no report".to_vec(), foreign] {
        let (table, mut writer, mut sink, place) = world();
        table.mem().commit(&Write::Create(value));
        let seal = Boot::new(1).seal();
        sink.deliver(&seal);
        let found = Named::Boot {
            host: host(),
            other: None,
            changes: 1,
        };
        assert_eq!(writer.attempt(&place), [found]);
        assert_eq!(table.calls(), [Call::Read, exact(1, &seal)]);
        assert_eq!(table.stands(), (seal, 2));
        assert_eq!(
            found.to_string(),
            "report writer of host 7: a read found that the record holds no report of this host; the writer \
             sets out to replace it on its version; change of boot 1"
        );
    }
}

/// LATE-WRITE-LOSES for a create: a writer ends with its first write, a create, in flight. Where that create
/// reaches the store behind the running writer's create, the store refuses it, since a record stands. Where it
/// reaches the store between the running writer's read, which found no record, and its create, the running
/// writer's create is refused; it reads the ended boot's record and replaces it on its version. In both orders
/// the record ends as the running writer's seal.
#[test]
fn a_late_create_of_an_ended_writer_takes_the_place_of_no_record_that_stands() {
    for lands_first in [false, true] {
        let table = Table::default();
        let (mut old_sink, old_place) = place();
        let mut ended = Writer::new(table.clone(), host());
        old_sink.deliver(&Boot::new(1).seal());
        table.fault([Fault::UnknownLate]);
        assert_eq!(ended.attempt(&old_place), [failed(Failure::Unknown)]);
        drop((ended, old_sink, old_place));
        assert_eq!(table.record(), None);

        let (mut sink, place) = place();
        let mut running = Writer::new(table.clone(), host());
        let seal = Boot::new(2).seal();
        sink.deliver(&seal);
        if lands_first {
            let (store, mut landed) = (table.clone(), false);
            table.mem().hook = Some(Box::new(move |call| {
                if *call != Call::Read && !std::mem::replace(&mut landed, true) {
                    assert_eq!(store.land(), [Outcome::Committed(Version::FIRST)]);
                }
            }));
            assert_eq!(running.attempt(&place), []);
            let left = Named::Boot {
                host: host(),
                other: Some([1; 16]),
                changes: 1,
            };
            assert_eq!(running.attempt(&place), [left]);
            assert_eq!(table.stands(), (seal, 2));
            assert_eq!(running.counts().moved, 1);
        } else {
            assert_eq!(running.attempt(&place), []);
            let refused = Outcome::NotCommitted(Refusal::Condition);
            assert_eq!(table.land(), [refused]);
            assert_eq!(table.stands(), (seal, 1));
        }
    }
}
