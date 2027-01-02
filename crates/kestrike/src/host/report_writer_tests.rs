//! The report writer over a store of one record whose calls a case scripts: what each write carries and on
//! which version, what follows a write of unknown outcome, what an ended or a second writer's record meets,
//! and that a delivery waits for no store request.

use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, mpsc};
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
    Throttled,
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
            Fault::UnknownCommitted => assert_eq!(calls.len(), sent.len() + 1),
            _ => assert_eq!(calls[sent.len() + 1..], [exact(1, &second)], "{fault:?}"),
        }
        assert_eq!(table.stands(), (second, 2), "{fault:?}");
    }
}

/// WRITER-LAG, its first half: three writes in a row end unknown and never reach the store, each with a
/// newer seal. While none commits the record keeps its version and its bytes. The commit that follows carries
/// the seal that is the newest at its write, one version above, so no older seal was committed between.
#[test]
fn behind_a_run_of_unknown_outcomes_the_next_commit_carries_the_newest_seal_and_no_older_one() {
    let (table, mut writer, mut sink, place) = world();
    let mut boot = Boot::new(1);
    let first = boot.seal();
    sink.deliver(&first);
    assert_eq!(writer.attempt(&place), []);
    let mut carried = Vec::new();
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
        carried.push(exact(1, &seal));
    }
    let newest = boot.seal();
    sink.deliver(&newest);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.stands(), (newest.clone(), 2));
    carried.push(exact(1, &newest));
    // Each write that went out carried the newest seal of its moment, and a read stood ahead of each but the
    // first.
    let writes: Vec<Call> = (table.calls().into_iter().skip(2))
        .filter(|call| *call != Call::Read)
        .collect();
    assert_eq!(writes, carried);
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

/// WRITER-LAG, its form: a seal lands as a write of an older seal begins, and that write ends unknown. The
/// attempt behind it, one rest later, reads the record and commits the seal that landed: three requests from
/// the seal's landing to its commit, the write that was out, the settling read and the write that carries it.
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
        assert_eq!(running.counts().rivals, 0, "{lands_first}");
    }
}

/// LATE-WRITE-LOSES: where the record moved and holds a seal of the writer's own boot with a higher sequence
/// than the held one, the held seal is done: the writer sends no write of it and writes on from that version.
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
    sink.deliver(&four);
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(table.calls().last(), Some(&exact(2, &four)));
    assert_eq!(writer.counts().boots, 0);
}

/// LATE-WRITE-LOSES: two writers run at once for one host number. Each finds the other's record behind its
/// own commit, names the second writer once for that change of boot, replaces the record and goes on.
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
            let rival = Named::Rival {
                host: host(),
                other: Some([other; 16]),
                changes: round + at as u64,
            };
            assert_eq!(writer.attempt(place), [rival], "round {round}, writer {at}");
            stands += 1;
            assert_eq!(table.stands(), (seal, stands), "round {round}, writer {at}");
        }
    }
    let counts = writers.map(|(writer, ..)| writer.counts());
    assert_eq!(counts.map(|counts| counts.rivals), [3, 3]);
    assert_eq!(counts.map(|counts| counts.boots), [3, 4]);
    assert_eq!(counts.map(|counts| counts.written), [4, 4]);
    let line = Named::Rival {
        host: host(),
        other: Some([2; 16]),
        changes: 1,
    };
    assert_eq!(
        line.to_string(),
        "report writer of host 7: a second writer runs at once for this host's number: the record held a report \
         of boot 02020202020202020202020202020202 behind this writer's own commit and was replaced on its \
         version, and neither writer stops; change of boot 1"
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
        "report writer of host 7: a write's call ended ahead of its first request byte"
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

/// PACED: the store fails the writer's first read. No second attempt comes inside a quarter of the pace, and
/// one pace later the writer reads again and writes the seal it held, with no new delivery.
#[test]
fn a_failed_attempt_is_not_tried_again_ahead_of_the_next_pace() {
    let table = Table::default();
    table.fault([Fault::Unread]);
    let (mut sink, place) = place();
    let writer = Writer::new(table.clone(), host());
    let run = std::thread::spawn(move || writer.run(&place, |_| ()));
    let seal = Boot::new(1).seal();
    sink.deliver(&seal);
    until(|| !table.calls().is_empty());
    std::thread::sleep(Duration::from_micros(PACE_US / 4));
    assert_eq!(table.calls(), [Call::Read]);
    until(|| table.record().is_some());
    assert_eq!(table.calls(), [Call::Read, Call::Read, create(&seal)]);
    drop(sink);
    let counts = run.join().unwrap();
    assert_eq!((counts.unread, counts.written), (1, 1));
}
