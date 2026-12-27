//! Histories of one duties-run tenure over its device, judged by the alarm catalog: a device that answers, under
//! a tenure that serves nothing and then under INVALIDATEs; a process that stands still past the number of
//! `owner-report-stale`; and a device that stalls in each of two forms, one that ends no command and one that
//! fails each Report with a status that neither aborts nor deposes.
//!
//! C takes the shard over and serves it under the production serving duties with a link, as the parent module's
//! sixth history does. The tenure's serving window is 10 s, the largest a configuration of the tree holds, its
//! Report period is 100 ms, and its Report deadline is the device double's one round. The driver polls the tenure
//! through each Report period: on the round its Report is due and on the rounds behind it, so a device that
//! answers ends each Report inside its deadline, and the storage clock reads each round's time. The duties publish
//! a status every status period, which is ten Report periods, and the driver seals each status's entry as one
//! report of C. Every round's duties turn names no exit, and neither does the owner's state, so a history that
//! ends was served by one tenure throughout; the stored shard record names the same generation, owner and attempt
//! count behind the history as ahead of it.
//!
//! A stall starts behind the Report that the status round submitted, so the stalled statuses read Report ages of
//! whole status periods: the status at the row's number is the last one of the shorter stall, and the next one is
//! the first behind the bound.

use super::*;
use crate::failover::report::Refusal;
use crate::failover::serving::State;
use crate::host::duties::STATUS_US;
use crate::storage::device::DeviceStatus;
use crate::storage::device::sim::{Fault, Stage};

const STALE: &str = "owner-report-stale";
const LAG: &str = "suffix-flush-lag";

/// The serving window of these histories, the largest a configuration of the tree holds.
const WINDOW_US: u64 = 10_000_000;
/// Their Report period: a tenth of the status period.
const PERIOD_US: u64 = STATUS_US / 10;
/// The oldest Report a status of a tenure whose device answers reads: one period and the Report's deadline.
const ANSWERED_US: u64 = PERIOD_US + ROUND_US;
/// An NVMe Internal Error of the generic status type: it neither aborts nor deposes.
const FAILED: DeviceStatus = DeviceStatus::Nvme(0x06 << 1);

/// How a stalled device treats the commands it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stall {
    /// It ends no command: no reservation completion is delivered, and it executes and posts no medium command.
    Silent,
    /// It ends each Report, and each medium command it holds, with [`FAILED`] or an I/O error. The stalled tenure
    /// serves nothing, so it has no suffix block to write: one that has a block inside its window ends by itself
    /// once the block's writes have failed past the volume's retries.
    Failing,
}

impl Stall {
    /// The refusal the entry of a tenure outside its window carries under this stall.
    fn refusal(self) -> Refusal {
        match self {
            Self::Silent => Refusal::ReportTimeout,
            Self::Failing => Refusal::ReportMalformed,
        }
    }
}

type Served<'w> = crate::host::Duties<'w, Shared, crate::storage::store::sim::MemLog, TestPlatform>;

/// C's tenure under its serving duties, with the driver that seals the entry of each status they publish.
struct Tenure<'t, 'w> {
    serving: &'t mut Serving<'w>,
    duties: Served<'w>,
    link: &'static crate::host::Link,
    driver: &'t mut Driver,
    /// The objects the tenure's load restored, which an INVALIDATE can remove.
    objects: Vec<u8>,
    /// The time of the first round of the last Report period, in microseconds.
    due: u64,
    stall: Option<Stall>,
}

impl Tenure<'_, '_> {
    /// One round of the tenure without its client and one turn of its duties, with the storage clock at the
    /// round's time. Under a failing stall the device fails the round's Report and each medium command it holds.
    /// The turn names no exit and the owner's state names none. Seals the entry of the status the turn published,
    /// if it published one, and returns it.
    fn round(&mut self) -> Option<VolumeEntry> {
        if self.stall == Some(Stall::Failing) {
            self.serving.registry.borrow_mut().report_status = Some(FAILED);
            for token in self.serving.control.ready(Stage::Execute) {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                let _ = self.serving.control.try_fault(token, failed);
            }
        }
        let ticks = (1 << 30) + self.serving.time() * 1_000;
        crate::storage::owner_fixture::set_clock(self.serving.storage, &[Some(ticks)]);
        self.serving.step_without_client();
        let now = self.serving.now.get();
        let exit = self.duties.turn(&mut self.serving.owner, now);
        assert_eq!(exit, None, "the duties keep the tenure");
        let ended = crate::host::serve::ended(&self.serving.owner);
        assert_eq!(ended, None, "the owner's state names no exit");
        let entry = self.link.status.take()?.entry?;
        self.driver.publish(c_host(), entry);
        Some(entry)
    }

    /// When the tenure's next Report period starts: one Report period behind the submission of the last Report
    /// that renewed the window, where that Report is younger than a period, and one period behind the last
    /// period otherwise.
    fn next(&self) -> u64 {
        let last = self.serving.now.get();
        let age = self.serving.owner.authority_report().report_age_us;
        match age.filter(|age| *age < PERIOD_US) {
            Some(age) => last - age + PERIOD_US,
            None => self.due + PERIOD_US,
        }
    }

    /// Polls the tenure through the Report period that starts at `due`. The period takes two rounds, and one more
    /// behind each round that submitted a Report, so a device that answers ends the Report on the round behind
    /// its submission. Returns the entry of the status the period published, if it published one.
    fn period(&mut self, due: u64) -> Option<VolumeEntry> {
        self.due = due;
        self.serving.turn = due / ROUND_US;
        let (mut published, mut submitted, mut rounds) = (None, true, 0);
        while rounds < 2 || submitted {
            let logged = self.serving.registry.borrow().reports();
            published = self.round().or(published);
            submitted = self.serving.registry.borrow().reports() > logged;
            rounds += 1;
            assert!(rounds <= 8, "a period submits a Report on fewer rounds");
        }
        published
    }

    /// Polls the tenure period by period until its duties publish a status, and returns that status's entry.
    fn status(&mut self) -> VolumeEntry {
        for _ in 0..2 * STATUS_US / PERIOD_US {
            let due = self.next();
            if let Some(entry) = self.period(due) {
                return entry;
            }
        }
        panic!("the duties publish a status every status period");
    }

    /// The process takes no turn for `us` microseconds past the start of its next Report period. Its first round
    /// behind the stop publishes a status, since a status period has passed; returns that status's entry.
    fn resumed_behind(&mut self, us: u64) -> VolumeEntry {
        let due = self.next() + us;
        let status = self.period(due);
        status.expect("a status on the first round behind a stop of a status period or more")
    }

    /// Stalls the tenure's device from the next round on, or lets it answer again.
    fn set_stall(&mut self, stall: Option<Stall>) {
        let silent = stall == Some(Stall::Silent);
        self.serving.control.set_halted(silent);
        self.serving.registry.borrow_mut().budget = silent.then_some(0);
        self.stall = stall;
    }

    /// Holds an INVALIDATE of the next object the tenure still holds, which removes its entry.
    fn invalidate(&mut self) {
        let n = self
            .objects
            .pop()
            .expect("an object the tenure still holds");
        assert_eq!(hold(self.serving, n), Ok(true), "object {n}");
    }

    /// The suffix log's head and its durable end.
    fn journal(&self) -> (u64, u64) {
        let read = (self.serving.storage).with_suffix(|log| (log.head(), log.durable()));
        read.expect("the tenure's suffix log")
    }
}

/// Serves C's tenure of a clean takeover of `objects` objects under the production serving duties, runs `script`
/// over it and returns the driver, which holds each sealed status, with what the script returned.
fn tenure<R>(
    objects: u8,
    script: impl for<'t, 'w> FnOnce(&mut Tenure<'t, 'w>) -> R,
) -> (Driver, R) {
    use crate::host::duties::capture_tests::policy_bounded;
    use crate::host::duties::step_tests::NEVER;
    let host = c_host();
    let mut world = World::new(objects, false);
    world.set_moving_clock(honest(0));
    let fixture = limits();
    let bounds = crate::failover::bounds::Bounds::new(
        fixture.registrants(),
        1,
        WINDOW_US,
        fixture.report_timeout(),
        PERIOD_US,
        TAU,
    );
    world.bounds = bounds.expect("a window above its period, deadline and clock error");
    let mut driver = Driver::new(&world);
    let (taken, _) = take_over(&world, &mut driver, host, (None, &[]));
    driver.recovery.complete();
    let link: &'static crate::host::Link = Box::leak(Box::default());
    let linked = crate::host::duties::Linked {
        link,
        run: crate::host::link::tests::run(1),
        status_us: STATUS_US,
        recovery: Some(driver.recovery),
        ended: None,
    };
    let taken = taken.expect("the takeover");
    let played = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "a warm load");
            let _inline = Inline::set();
            let named = |world: &World| {
                let record = restart_tests::shard_now_of(&world.records, world.shard);
                (record.generation, record.owner, record.attempts)
            };
            let ahead = named(world);
            let log = crate::storage::store::sim::MemLog::default();
            let client = StoreClient::open(world.records.clone(), log);
            let periods = super::super::fleet::duty_periods(&world.bounds);
            let policy = policy_bounded(NEVER, 1 << 12);
            let client = client.expect("the duties' store client");
            let duties = capturing_duties(serving, host, client, (periods, policy));
            // The first period starts behind a Report that just renewed the window, so none stands at the device
            // across the driver's first step to a period's start.
            let renewed = |serving: &Serving<'_>| {
                let age = serving.owner.authority_report().report_age_us;
                age.is_some_and(|age| age < PERIOD_US / 2)
            };
            for _ in 0..2 * PERIOD_US / ROUND_US {
                if renewed(serving) {
                    break;
                }
                serving.step_without_client();
            }
            assert!(
                renewed(serving),
                "the bring-up's device answers its Reports"
            );
            let mut tenure = Tenure {
                due: serving.now.get(),
                objects: world.objects.iter().map(|object| object.n).collect(),
                serving,
                duties: duties.linked(linked),
                link,
                driver: &mut driver,
                stall: None,
            };
            let played = script(&mut tenure);
            assert_eq!(named(world), ahead, "the record names the tenure it named");
            played
        },
    );
    (driver, played)
}

/// The entries the tenure published while its device stalled, with what it published ahead and behind.
struct Stalled {
    driver: Driver,
    /// The last status ahead of the stall, whose round submitted the last Report the device answered.
    ahead: VolumeEntry,
    /// The records the driver had sealed when the stall started, `ahead`'s the last of them.
    sealed_ahead: usize,
    /// The statuses of the stall, one a status period: the first reads a Report one status period old.
    stalled: Vec<VolumeEntry>,
    /// The first status that carries no refusal once the device answers again.
    behind: VolumeEntry,
}

/// The statuses a stall lasts behind the status at the row's number.
const PAST: u64 = 4;

/// Stalls the device of a tenure that serves nothing behind one of its statuses, for the status periods the row's
/// number holds and [`PAST`] more, then lets the device answer and polls until a status carries no refusal.
fn over_a_stall(stall: Stall) -> Stalled {
    let periods = number() / STATUS_US + PAST;
    let (driver, (ahead, sealed_ahead, stalled, behind)) = tenure(4, |tenure| {
        tenure.status();
        let ahead = tenure.status();
        let sealed_ahead = tenure.driver.sealed.len();
        tenure.set_stall(Some(stall));
        let stalled: Vec<VolumeEntry> = (0..periods).map(|_| tenure.status()).collect();
        tenure.set_stall(None);
        let answered = (0..4).map(|_| tenure.status());
        let behind = answered.into_iter().find(|entry| entry.refusal.is_none());
        let behind = behind.expect("a status with no refusal");
        (ahead, sealed_ahead, stalled, behind)
    });
    Stalled {
        driver,
        ahead,
        sealed_ahead,
        stalled,
        behind,
    }
}

/// The number of the shipped `owner-report-stale`, in microseconds.
fn number() -> u64 {
    let row = crate::failover::report::alarm_tests::row(&catalog(), STALE);
    row["condition"]["value"]
        .as_u64()
        .expect("the row's number")
}

/// The rows `shipped` fires over the first `reports` records `driver` sealed, one entry per firing, sorted.
fn fired_over(shipped: &serde_json::Value, driver: &Driver, reports: usize) -> Vec<String> {
    let (inputs, refused) = sealed(&driver.sealed[..reports]);
    assert_eq!(refused, [], "the reader accepts every published record");
    listed(&alarms::fired(shipped, &inputs))
}

/// A tenure whose device answers reads a Report no older than one period and its deadline on every status: for two
/// minutes in which it serves nothing, and under one INVALIDATE a status period behind them. The age counts from
/// the last Report that showed the tenure holding, whatever the tenure served since. Its open suffix log reads no
/// block pending and a lag of 0 while nothing is appended. Each INVALIDATE's removal takes a block, each status
/// under them reads a lag inside two Report periods, which is one period of this driver's polls behind the
/// block's write, and the log ends with every block durable. No row of the catalog fires.
#[test]
fn a_tenure_whose_device_answers_fires_no_row_while_it_serves_nothing_and_under_invalidates() {
    use crate::failover::report::Backlog;
    const IDLE: u64 = 120;
    const WRITES: u8 = 16;
    let (driver, (idle, written, journal)) = tenure(WRITES, |tenure| {
        let opened = |entry: &VolumeEntry| entry.suffix != Backlog::UNAVAILABLE;
        let open = (0..8).map(|_| tenure.status()).find(opened);
        assert!(open.is_some(), "the duties open the tenure's suffix log");
        let idle: Vec<VolumeEntry> = (0..IDLE).map(|_| tenure.status()).collect();
        let ahead = tenure.journal();
        let written: Vec<VolumeEntry> = (0..WRITES)
            .map(|_| {
                tenure.invalidate();
                tenure.status()
            })
            .collect();
        tenure.status();
        (idle, written, (ahead, tenure.journal()))
    });
    for entry in idle.iter().chain(&written) {
        let read = (entry.serving, entry.refusal);
        assert_eq!(read, (Some(State::Serving), None), "{entry:?}");
        let age = entry.report_age_us;
        assert!(age.is_some_and(|age| age <= ANSWERED_US), "{age:?}");
    }
    let unappended = Backlog {
        blocks: Gauge::known(0, 8),
        flush_lag_us: Some(0),
    };
    for entry in &idle {
        assert_eq!(entry.suffix, unappended, "a log nothing is appended to");
    }
    for entry in &written {
        let lag = entry.suffix.flush_lag_us;
        assert!(lag.is_some_and(|lag| lag <= 2 * PERIOD_US), "{lag:?}");
    }
    let ((ahead, _), (head, durable)) = journal;
    assert_eq!(head - ahead, u64::from(WRITES), "a block a removal");
    assert_eq!(durable, head, "every block is durable");
    let quiet: [&str; 0] = [];
    assert_eq!(listed(&driver.fired(&catalog())), quiet);
}

/// Every status of a stall, in both forms, reads the serving state `serving` under the tenure of the status ahead
/// of it, with no withdrawal and no exit, and a Report older by one status period than the status before read.
/// Each carries the stall's refusal, `report-timeout` where the device ends no Report and `report-malformed`
/// where it fails each one: the first Report that passes its deadline, or ends with such a status, closes the
/// window, no later than a Report period and its deadline behind the stall. Once the device answers again the
/// tenure serves on: a status reads no refusal and a Report no older than one period and its deadline, under the
/// same tenure. The duties name no exit on any round, and the stored record names the tenure it named, as
/// [`tenure`] holds for every history.
#[test]
fn a_serving_owner_whose_device_stalls_keeps_its_tenure_and_serves_on_once_the_device_answers() {
    for stall in [Stall::Silent, Stall::Failing] {
        let played = over_a_stall(stall);
        let ahead = played.ahead;
        let healthy = (ahead.serving, ahead.refusal);
        assert_eq!(healthy, (Some(State::Serving), None), "{stall:?}");
        assert!(ahead.tenure.is_some(), "{stall:?}: an activated tenure");
        for (at, entry) in played.stalled.iter().enumerate() {
            let age = (at as u64 + 1) * STATUS_US;
            let kept = (entry.serving, entry.tenure, entry.withdrawal, entry.exit);
            let serving = (Some(State::Serving), ahead.tenure, None, None);
            assert_eq!(kept, serving, "{stall:?}: status {at}");
            assert_eq!(entry.report_age_us, Some(age), "{stall:?}: status {at}");
            let refusal = Some(stall.refusal());
            assert_eq!(entry.refusal, refusal, "{stall:?}: a Report {age} us old");
        }
        let behind = played.behind;
        let served = (behind.serving, behind.tenure, behind.refusal);
        let again = (Some(State::Serving), ahead.tenure, None);
        assert_eq!(served, again, "{stall:?}: the device answers again");
        let age = behind.report_age_us;
        assert!(
            age.is_some_and(|age| age <= ANSWERED_US),
            "{stall:?}: {age:?}"
        );
    }
}

/// The status at the row's number is the last one of the shorter stall, and no row of the catalog has fired
/// through it, in both forms of the stall. The next status, one status period behind the number, fires the row,
/// and the row fires no second time through the rest of the stall and behind it. No other row fires: the tenure
/// serves nothing, so its suffix log holds no block that could wait. A planted row with the comparison turned,
/// which reads a Report at the number as stale where the shipped row reads one above it, fires at the status the
/// shorter stall ends on.
#[test]
fn the_page_fires_one_status_period_behind_its_number_for_both_stalls_and_for_no_shorter_one() {
    let shipped = catalog();
    let number = number();
    let rows = shipped["rows"].as_array().expect("the catalog's rows");
    let at = rows.iter().position(|row| row["id"] == STALE);
    let mut planted = shipped.clone();
    planted["rows"][at.expect("the row")]["condition"]["value"] = (number - 1).into();
    for stall in [Stall::Silent, Stall::Failing] {
        let played = over_a_stall(stall);
        let at_number = |entry: &VolumeEntry| entry.report_age_us == Some(number);
        let last = played.stalled.iter().position(at_number);
        let last = last.expect("a status at the row's number");
        let behind = played.stalled[last + 1].report_age_us;
        assert_eq!(
            behind,
            Some(number + STATUS_US),
            "{stall:?}: the status behind it"
        );
        let shorter = played.sealed_ahead + last + 1;
        let quiet: [&str; 0] = [];
        assert_eq!(
            fired_over(&shipped, &played.driver, shorter),
            quiet,
            "{stall:?}"
        );
        assert_eq!(
            fired_over(&shipped, &played.driver, shorter + 1),
            [STALE],
            "{stall:?}"
        );
        let whole = played.driver.sealed.len();
        assert_eq!(
            fired_over(&shipped, &played.driver, whole),
            [STALE],
            "{stall:?}"
        );
        assert_eq!(
            fired_over(&planted, &played.driver, shorter),
            [STALE],
            "{stall:?}"
        );
    }
}

/// The first status behind a stop over a device that answers is built on the round that submits the next Report,
/// ahead of that Report's answer, so it reads the Report's age across the stop under the serving state `serving`,
/// with the read gate's own refusal: the window closed while the process stood. The row fires on that status. The
/// next status reads no refusal and a Report no older than one period and its deadline: the owner serves on. The
/// page spent the tenure's one firing, so a stall of the same tenure that outlasts the number fires nothing more.
#[test]
fn a_process_that_stood_still_past_the_number_pages_once_and_spends_its_tenure_s_page() {
    let number = number();
    let (driver, (stopped, sealed_stopped, resumed, stalled)) = tenure(4, |tenure| {
        tenure.status();
        tenure.status();
        let stopped = tenure.resumed_behind(number + STATUS_US);
        let sealed_stopped = tenure.driver.sealed.len();
        let resumed = tenure.status();
        tenure.set_stall(Some(Stall::Silent));
        let periods = number / STATUS_US + PAST;
        let stalled: Vec<VolumeEntry> = (0..periods).map(|_| tenure.status()).collect();
        (stopped, sealed_stopped, resumed, stalled)
    });
    let read = (stopped.serving, stopped.refusal);
    assert_eq!(read, (Some(State::Serving), Some(Refusal::Admission)));
    let age = stopped.report_age_us;
    assert!(age.is_some_and(|age| age > number), "{age:?}");
    let shipped = catalog();
    let quiet: [&str; 0] = [];
    assert_eq!(fired_over(&shipped, &driver, sealed_stopped - 1), quiet);
    assert_eq!(fired_over(&shipped, &driver, sealed_stopped), [STALE]);
    let served = (resumed.serving, resumed.tenure, resumed.refusal);
    assert_eq!(served, (Some(State::Serving), stopped.tenure, None));
    let age = resumed.report_age_us;
    assert!(age.is_some_and(|age| age <= ANSWERED_US), "{age:?}");
    let last = stalled.last().expect("a status of the stall");
    let read = (last.tenure, last.refusal);
    assert_eq!(read, (stopped.tenure, Some(Refusal::ReportTimeout)));
    let age = last.report_age_us;
    assert!(age.is_some_and(|age| age > number), "{age:?}");
    assert_eq!(listed(&driver.fired(&shipped)), [STALE]);
}
