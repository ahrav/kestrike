//! Histories of one duties-run tenure over its device, judged by the alarm catalog: a device that answers, under
//! a tenure that serves nothing, then under INVALIDATEs, and while it withholds one read; a process that stands
//! still past the number of `owner-report-stale`, behind a tenure that recorded no cause, behind one that
//! recorded a cause, and with a suffix block that waits across the stop; and a device that stalls in each of two
//! forms, one that ends no command and one that fails each Report with a status that neither aborts nor deposes,
//! with a block that waits when the stall starts and with a read sent once the device answers again; a tenure
//! that took an exit request and resumed it in place ahead of a stall; a block whose write fails on the turn in
//! which a failed Report closes the window; and a device whose queue turns each submission of a Report away.
//!
//! C takes the shard over and serves it under the production serving duties with a link, as the parent module's
//! sixth history does. The tenure's serving window is 10 s, the largest a configuration of the tree holds, its
//! Report period is 100 ms, and its Report deadline is the device double's one round. The driver polls the tenure
//! through each Report period: on the round its Report is due and on the rounds behind it, so a device that
//! answers ends each Report inside its deadline, and the storage clock reads each round's time. The duties publish
//! a status every status period, which is ten Report periods, and the driver seals each status's entry as one
//! report of C. The tenure's client takes a round only where a history sends a read; such a round turns no
//! duties and leaves the storage clock at its last reading. Every round's duties turn names no exit, and neither
//! does the owner's state, so a history that ends was served by one tenure throughout; the stored shard record
//! names the same generation, owner and attempt count behind the history as ahead of it.
//!
//! A stall starts behind the Report that the status round submitted, so the stalled statuses read Report ages of
//! whole status periods: the status at the row's number is the last one of the shorter stall, and the next one is
//! the first behind the bound.
//!
//! A device that holds a command with no answer for longer than 30 s also fires `command-unanswered`, the ticket
//! of the commands the duties' status turns count: once in a silent stall, ahead of the page, and once for a
//! withheld read. A stall that fails each Report ends its commands, a process that stands still over a device
//! that answers finds the answers at its first picks, and a Report that the device's queue turns away is no
//! command the device holds, so none of the three fires it.
//!
//! The histories seal each status's entry as one report and run no host agent, as the parent module's do. A
//! sealed entry carries no phase, so a row that filters on the phase reads nothing here: `owner-stalled` is such a
//! row, and under a host agent's seal it tickets a tenure whose count of reads stays flat, a stalled one as an idle
//! one. A host agent seals one report a report period from each volume's newest status, so a firing these
//! histories date to a status falls in a deployment on the first report sealed from such a status.

use super::*;
use crate::failover::report::{Backlog, Exit, ExitOperation, ExitStatus, Refusal, Resume};
use crate::failover::serving::State;
use crate::host::duties::STATUS_US;
use crate::net::owner::DrainStage;
use crate::storage::AuthorityRefusal;
use crate::storage::device::{DeviceStatus, RefusalReason};

const STALE: &str = "owner-report-stale";
const UNANSWERED: &str = "command-unanswered";
const LAG: &str = "suffix-flush-lag";
const CLOSED: &str = "serving-window-closed";
const WRITE_FAILED: &str = "write-failed";
/// No firing.
const QUIET: [&str; 0] = [];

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
    /// It ends each Report with [`FAILED`], and each write of the tenure that it holds unexecuted at a round's
    /// start as well. The stalled tenure of [`over_a_stall`] serves nothing and submits no medium command, so it
    /// has no suffix block to write. A tenure whose block's writes fail past the volume's retries while its window
    /// is open ends by itself; one whose window a failed Report closed first keeps the block's failed result, and
    /// its tenure, until the window opens.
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

/// C's tenure under its serving duties, with the driver that seals the entry of each status they publish.
struct Tenure<'t, 'w> {
    serving: &'t mut Serving<'w>,
    /// The tenure's world, whose history takes each client read the tenure's client ends.
    world: &'t mut World,
    duties: Served<'w>,
    link: &'static crate::host::Link,
    driver: &'t mut Driver,
    /// The objects the tenure's load restored, which an INVALIDATE can remove.
    objects: Vec<u8>,
    /// The time of the first round of the last Report period, or of the last round the tenure's client took where
    /// that round is the later one, in microseconds.
    due: u64,
    stall: Option<Stall>,
}

impl Tenure<'_, '_> {
    /// One round of the tenure without its client and one turn of its duties, with the storage clock at the
    /// round's time. Under a failing stall the device fails the round's Report and each write it holds unexecuted.
    /// The turn names no exit and the owner's state names none. Seals the entry of the status the turn published,
    /// if it published one, and returns it.
    fn round(&mut self) -> Option<VolumeEntry> {
        if self.stall == Some(Stall::Failing) {
            self.serving.registry.borrow_mut().report_status = Some(FAILED);
            for command in self.serving.control.held() {
                if command.operation == Operation::Write && !command.moved {
                    let fault = Fault::Status(FAILED);
                    self.serving.control.fault(command.token, fault);
                }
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
        let mut published = None;
        for round in 1..=8 {
            let logged = reports(self.serving);
            published = self.round().or(published);
            if round >= 2 && reports(self.serving) == logged {
                return published;
            }
        }
        panic!("a period submits a Report on fewer rounds");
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

    /// The entries of the tenure's next `count` statuses.
    fn statuses(&mut self, count: u64) -> Vec<VolumeEntry> {
        (0..count).map(|_| self.status()).collect()
    }

    /// Polls the tenure until a status shows its suffix log open, which the duties' first turns bring about.
    fn opened(&mut self) {
        let open = |entry: &VolumeEntry| entry.suffix != Backlog::UNAVAILABLE;
        let opened = self.statuses(8).iter().any(open);
        assert!(opened, "the duties open the tenure's suffix log");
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
        let mut registry = self.serving.registry.borrow_mut();
        registry.budget = silent.then_some(0);
        registry.report_status = None;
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

    /// Sends a client read of the newest object the tenure still holds, which waits `wait_us` for its answer. The
    /// send takes one round with the client.
    fn ask(&mut self, wait_us: u64) -> GetRecord {
        let held = self.objects.last();
        let n = *held.expect("an object the tenure still holds");
        let id = self.serving.send_within(object_key(n), wait_us);
        self.due = self.serving.now.get();
        GetRecord::new(id, (n, &[first(n)]), self.serving)
    }

    /// [`ask`](Self::ask), and rounds with the client until the device holds the read's command, which the
    /// device then keeps out of every round until its release. The device goes on executing each other command
    /// and answering each Report.
    fn ask_withheld(&mut self, wait_us: u64) -> (GetRecord, CommandToken) {
        let mut get = self.ask(wait_us);
        for _ in 0..64 {
            let held = self.serving.control.held();
            let waiting = (held.iter())
                .find(|command| command.operation == Operation::Read && !command.moved);
            if let Some(command) = waiting {
                self.serving.control.hold(command.token);
                return (get, command.token);
            }
            self.serving.step();
            self.due = self.serving.now.get();
            let ended = self.serving.observe(self.world, &mut get);
            assert!(ended.is_none(), "the read ended ahead of its command");
        }
        panic!("the read's command reached the device on no round");
    }

    /// Takes rounds with the client until `get` ends. Returns how it ended, who ended it, and whether the client
    /// surfaced the object's bytes, whole.
    fn answered(&mut self, get: &mut GetRecord) -> (Fetched, Decider, bool) {
        let ended = self.serving.finish(self.world, get);
        self.due = self.serving.now.get();
        let whole = get.bytes == content(get.n, first(get.n));
        (ended.outcome, ended.decided_by, whole)
    }

    /// A block takes its first record from an INVALIDATE, and the device stalls silent ahead of the block's
    /// write for the status periods the row's number holds and [`PAST`] more. Returns the entries of the stall's
    /// statuses.
    fn waits(&mut self) -> Vec<VolumeEntry> {
        self.invalidate();
        self.set_stall(Some(Stall::Silent));
        self.statuses(number() / STATUS_US + PAST)
    }

    /// Turns each submission of a Report away as busy, with the device's queue full, or lets the device take
    /// each again. The device double refuses such a submission ahead of its log, so it logs no Report of a busy
    /// round and ends none.
    fn set_busy(&mut self, busy: bool) {
        let refusal = busy.then_some(RefusalReason::QueueFull);
        self.serving.registry.borrow_mut().refuse = refusal;
    }

    /// Polls the tenure round by round, from the start of each next Report period, until a round has submitted a
    /// Report while the device holds a write of the tenure that it has not executed. The device keeps the first
    /// such write out of its rounds from the round that found it. Returns that write's token; the Report stands
    /// at the device, submitted on the last round and not yet answered.
    fn write_beside_a_report(&mut self) -> CommandToken {
        let mut write = None;
        for _ in 0..4 {
            self.due = self.next();
            self.serving.turn = self.due / ROUND_US;
            for round in 1..=8 {
                let logged = reports(self.serving);
                self.round();
                let submitted = reports(self.serving) > logged;
                if write.is_none() {
                    let held = self.serving.control.held();
                    let waiting = (held.iter())
                        .find(|command| command.operation == Operation::Write && !command.moved);
                    write = waiting.map(|command| command.token);
                    if let Some(token) = write {
                        self.serving.control.hold(token);
                    }
                }
                match (submitted, write) {
                    (true, Some(token)) => return token,
                    (false, _) if round >= 2 => break,
                    _ => {}
                }
            }
        }
        panic!("no round submitted a Report while the device held a write of the tenure");
    }
}

/// Serves C's tenure of a clean takeover of `objects` objects under the production serving duties, runs `script`
/// over it and returns the driver, which holds each sealed status, with what the script returned.
fn tenure<R>(
    objects: u8,
    script: impl for<'t, 'w> FnOnce(&mut Tenure<'t, 'w>) -> R,
) -> (Driver, R) {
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
    serve_under_duties(
        world,
        (1 << 12, STATUS_US),
        |world, serving, duties, link, driver| {
            let named = |world: &World| {
                let record = restart_tests::shard_now_of(&world.records, world.shard);
                let named = (record.generation, record.owner, record.attempts);
                (named, record.active)
            };
            // The reservation's registrants, its holder among them, and its commands other than Reports.
            let custody = |serving: &Serving<'_>| {
                let registry = serving.registry.borrow();
                let others = registry.log.len() - registry.reports();
                (registry.entries.clone(), others)
            };
            let ahead = named(world);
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
            let held = custody(serving);
            let mut tenure = Tenure {
                due: serving.now.get(),
                objects: world.objects.iter().map(|object| object.n).collect(),
                serving,
                world,
                duties,
                link,
                driver,
                stall: None,
            };
            let played = script(&mut tenure);
            let kept = custody(tenure.serving);
            assert_eq!(
                kept, held,
                "the tenure keeps custody and sends Reports alone"
            );
            assert_eq!(
                named(tenure.world),
                ahead,
                "the record names the tenure it named"
            );
            played
        },
    )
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
/// number holds and [`PAST`] more, then lets the device answer and polls until a status carries no refusal. The
/// stalled tenure submits no medium command.
fn over_a_stall(stall: Stall) -> Stalled {
    over_a_stall_and(stall, |_| ()).0
}

/// [`over_a_stall`], and `script` over the tenure behind the status that carries no refusal. Returns what `script`
/// returned beside the stall's entries.
fn over_a_stall_and<R>(
    stall: Stall,
    script: impl for<'t, 'w> FnOnce(&mut Tenure<'t, 'w>) -> R,
) -> (Stalled, R) {
    let periods = number() / STATUS_US + PAST;
    let (driver, (ahead, sealed_ahead, stalled, behind, played)) = tenure(4, |tenure| {
        tenure.status();
        let ahead = tenure.status();
        let sealed_ahead = tenure.driver.sealed.len();
        let medium = tenure.serving.registry.borrow().medium;
        tenure.set_stall(Some(stall));
        let stalled = tenure.statuses(periods);
        let submitted = tenure.serving.registry.borrow().medium;
        assert_eq!(submitted, medium, "{stall:?}: no medium command");
        tenure.set_stall(None);
        let behind = (tenure.statuses(4).into_iter()).find(|entry| entry.refusal.is_none());
        let behind = behind.expect("a status with no refusal");
        (ahead, sealed_ahead, stalled, behind, script(tenure))
    });
    let stalled = Stalled {
        driver,
        ahead,
        sealed_ahead,
        stalled,
        behind,
    };
    (stalled, played)
}

/// The number of the shipped `owner-report-stale`, in microseconds.
fn number() -> u64 {
    number_of(STALE)
}

/// The number of the shipped row `id`, in microseconds.
fn number_of(id: &str) -> u64 {
    let row = crate::failover::report::alarm_tests::row(&catalog(), id);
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
/// block's write, and the log ends with every block durable. No row that reads these entries fires.
#[test]
fn a_tenure_whose_device_answers_fires_no_row_while_it_serves_nothing_and_under_invalidates() {
    const IDLE: u64 = 120;
    const WRITES: u8 = 16;
    let (driver, (idle, written, journal)) = tenure(WRITES, |tenure| {
        tenure.opened();
        let idle = tenure.statuses(IDLE);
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
    assert_eq!(listed(&driver.fired(&catalog())), QUIET);
}

/// A device that answers its Reports and withholds one read leaves the page silent. The tenure's client sends one
/// read, and the device keeps that read's command, and no other, out of its rounds from then on. The read ends at
/// the client's wait of one Report period, with no answer, while the device holds its command. For the status
/// periods the row's number holds and [`PAST`] more, each status reads the serving state `serving`, no refusal
/// and a Report no older than one period and its deadline: each Report renews the window whatever the tenure
/// serves. The device still holds the command, unexecuted, behind the last of those statuses. Of the rows that
/// read these entries the ticket `command-unanswered` fires, once, for that command, and no other fires. Rejects
/// an owner that submits its Reports only while its device holds no command of the tenure, and duties whose
/// status turns count no command that the device holds.
#[test]
fn a_device_that_answers_its_reports_and_withholds_one_read_fires_no_page() {
    let periods = number() / STATUS_US + PAST;
    let (driver, (unanswered, withheld, kept)) = tenure(4, |tenure| {
        tenure.statuses(2);
        let (mut get, command) = tenure.ask_withheld(PERIOD_US);
        let unanswered = tenure.answered(&mut get);
        let withheld = tenure.statuses(periods);
        let held = tenure.serving.control.held();
        let kept = (held.iter()).any(|held| held.token == command && !held.moved);
        (unanswered, withheld, kept)
    });
    let timed_out = (Fetched::Failed(Status::TimedOut), Decider::Wait, false);
    assert_eq!(unanswered, timed_out, "the withheld read");
    for entry in &withheld {
        let read = (entry.serving, entry.refusal);
        assert_eq!(read, (Some(State::Serving), None), "{entry:?}");
        let age = entry.report_age_us;
        assert!(age.is_some_and(|age| age <= ANSWERED_US), "{age:?}");
    }
    assert!(kept, "the device holds the read's command, unexecuted");
    assert_eq!(listed(&driver.fired(&catalog())), [UNANSWERED]);
}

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
            let refusal = match stall {
                Stall::Silent if age < WINDOW_US => None,
                _ => Some(stall.refusal()),
            };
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

/// One client read sent behind each form of the stall is served. The stall's last status carries the stall's
/// refusal. The status that carries none once the device answers reads the serving state `serving` under the
/// tenure of the status ahead of the stall and a Report no older than one period and its deadline, and the read
/// sent behind that status ends complete with the object's bytes. Rejects an owner that publishes that entry
/// behind a stall and still turns each read back.
#[test]
fn a_read_sent_once_a_stalled_device_answers_again_is_served_under_the_same_tenure() {
    for stall in [Stall::Silent, Stall::Failing] {
        let (played, read) = over_a_stall_and(stall, |tenure| {
            let mut get = tenure.ask(WINDOW_US);
            tenure.answered(&mut get)
        });
        let closed = played.stalled.last().expect("a status of the stall");
        assert_eq!(closed.refusal, Some(stall.refusal()), "{stall:?}");
        let behind = played.behind;
        let served = (behind.serving, behind.tenure, behind.refusal);
        let again = (Some(State::Serving), played.ahead.tenure, None);
        assert_eq!(served, again, "{stall:?}: the device answers again");
        let age = behind.report_age_us;
        assert!(
            age.is_some_and(|age| age <= ANSWERED_US),
            "{stall:?}: {age:?}"
        );
        let complete = (Fetched::Complete, Decider::Owner, true);
        assert_eq!(read, complete, "{stall:?}: the read");
    }
}

/// The status at the row's number is the last one of the shorter stall. Through it the page's row has not fired,
/// in both forms of the stall. Of the other rows that read these entries two have: `serving-window-closed`, in
/// both forms, since the window ended ahead of the number, and `command-unanswered` as well in the silent one,
/// since that stall leaves the tenure's commands with no answer for longer than 30 s and a failing one ends
/// each. The next status, one status period behind the number, fires the page's row, and nothing more fires
/// through the rest of the stall and behind it. The suffix row stays silent: the tenure serves nothing, so its
/// suffix log holds no block that could wait. A planted row with the comparison
/// turned, which reads a Report at the number as stale where the shipped row reads one above it, fires at the
/// status the shorter stall ends on.
#[test]
fn the_page_fires_one_status_period_behind_its_number_for_both_stalls_and_for_no_shorter_one() {
    let shipped = catalog();
    let number = number();
    let at = crate::failover::report::alarm_tests::row_at(&shipped, STALE);
    let mut planted = shipped.clone();
    planted["rows"][at]["condition"]["value"] = (number - 1).into();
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
        let fired = |catalog, reports| fired_over(catalog, &played.driver, reports);
        let held: &[&'static str] = match stall {
            Stall::Silent => &[UNANSWERED],
            Stall::Failing => &[],
        };
        let with = |rows: &[&'static str]| [held, rows].concat();
        assert_eq!(fired(&shipped, shorter), with(&[CLOSED]), "{stall:?}");
        let paged = with(&[STALE, CLOSED]);
        assert_eq!(fired(&shipped, shorter + 1), paged, "{stall:?}");
        let whole = listed(&played.driver.fired(&shipped));
        assert_eq!(whole, paged, "{stall:?}");
        assert_eq!(fired(&planted, shorter), paged, "{stall:?}");
    }
}

#[test]
fn a_window_that_closes_and_opens_again_inside_a_minute_tickets_each_time_and_pages_never() {
    let shipped = catalog();
    let ticketed = [CLOSED];
    for stall in [Stall::Silent, Stall::Failing] {
        let short = WINDOW_US / STATUS_US - 1;
        let long = WINDOW_US / STATUS_US + 5;
        let (driver, (closed, opened)) = tenure(4, |tenure| {
            tenure.statuses(2);
            let spell = |tenure: &mut Tenure<'_, '_>, statuses| {
                tenure.set_stall(Some(stall));
                let stalled = tenure.statuses(statuses);
                tenure.set_stall(None);
                let behind =
                    (tenure.statuses(4).into_iter()).filter(|entry| entry.refusal.is_none());
                assert!(behind.count() > 0, "{stall:?}: the window opens again");
                (stalled, tenure.driver.sealed.len())
            };
            let opened = (stall == Stall::Silent).then(|| spell(tenure, short));
            ([long, long].map(|statuses| spell(tenure, statuses)), opened)
        });
        if let Some((stalled, sealed)) = opened {
            assert!(stalled.iter().all(|entry| entry.refusal.is_none()));
            assert_eq!(fired_over(&shipped, &driver, sealed), QUIET);
        }
        for (at, (stalled, sealed)) in closed.iter().enumerate() {
            let last = stalled.last().expect("a status of the stall");
            let read = (last.serving, last.refusal);
            assert_eq!(read, (Some(State::Serving), Some(stall.refusal())));
            assert!(last.report_age_us.is_some_and(|age| age < number()));
            assert_eq!(
                fired_over(&shipped, &driver, *sealed),
                ticketed.repeat(at + 1),
                "{stall:?}: the window's closing {at}"
            );
        }
    }
}

#[test]
fn a_block_that_waits_when_a_silent_stall_starts_tickets_beside_the_page() {
    let shipped = catalog();
    let number = number();
    let (driver, (sealed_ahead, stalled)) = tenure(4, |tenure| {
        tenure.opened();
        tenure.invalidate();
        tenure.set_stall(Some(Stall::Silent));
        let sealed_ahead = tenure.driver.sealed.len();
        (sealed_ahead, tenure.statuses(number / STATUS_US + PAST))
    });
    for (at, entry) in stalled.iter().enumerate() {
        let age = (at as u64 + 1) * STATUS_US;
        let read = (entry.serving, entry.report_age_us, entry.refusal);
        let stalled = (
            Some(State::Serving),
            Some(age),
            (age >= WINDOW_US).then_some(Refusal::ReportTimeout),
        );
        assert_eq!(read, stalled, "status {at}");
        assert_eq!(entry.suffix.blocks, Gauge::known(1, 8), "status {at}");
        let lag = entry.suffix.flush_lag_us.expect("a lag");
        assert!(age - PERIOD_US < lag && lag < age, "status {at}: {lag}");
    }
    let at_number = (number / STATUS_US) as usize;
    let through = sealed_ahead + at_number;
    assert_eq!(fired_over(&shipped, &driver, through), [UNANSWERED, CLOSED]);
    let paged = [UNANSWERED, STALE, CLOSED, LAG];
    assert_eq!(fired_over(&shipped, &driver, through + 1), paged);
    assert_eq!(listed(&driver.fired(&shipped)), paged);
}

/// The lag of a block that waits is one status period older on each status. Each status of the stall reads one
/// block pending, and from the stall's first status through the statuses behind the row's number its lag stands
/// exactly one status period above the lag of the status before it. Rejects a lag that stays inside one Report
/// period below the Report's age on every status and counts short of the log's clock.
#[test]
fn a_waiting_block_s_lag_is_one_status_period_older_on_each_status() {
    let (_, stalled) = tenure(4, |tenure| {
        tenure.opened();
        tenure.waits()
    });
    let lags: Vec<u64> = (stalled.iter())
        .map(|entry| {
            assert_eq!(entry.suffix.blocks, Gauge::known(1, 8), "{entry:?}");
            entry.suffix.flush_lag_us.expect("a lag")
        })
        .collect();
    assert_eq!(lags.len() as u64, number() / STATUS_US + PAST);
    for (at, pair) in lags.windows(2).enumerate() {
        assert_eq!(pair[1], pair[0] + STATUS_US, "status {}", at + 1);
    }
}

/// The first status behind a stop over a device that answers is built on the round that submits the next Report,
/// ahead of that Report's answer, so it reads the Report's age across the stop under the serving state `serving`,
/// with the read gate's own refusal: the window closed while the process stood. The row fires on that status. The
/// next status reads no refusal and a Report no older than one period and its deadline: the owner serves on. The
/// page spent the tenure's one firing, so a stall of the same tenure that outlasts the number fires it no second
/// time. That stall, a silent one, fires `command-unanswered` once; the stop fires it never, since the device
/// answered while the process stood.
#[test]
fn a_process_that_stood_still_past_the_number_pages_once_and_spends_its_tenure_s_page() {
    let number = number();
    let (driver, (stopped, sealed_stopped, resumed, stalled)) = tenure(4, |tenure| {
        tenure.statuses(2);
        let stopped = tenure.resumed_behind(number + STATUS_US);
        let sealed_stopped = tenure.driver.sealed.len();
        let resumed = tenure.status();
        tenure.set_stall(Some(Stall::Silent));
        let stalled = tenure.statuses(number / STATUS_US + PAST);
        (stopped, sealed_stopped, resumed, stalled)
    });
    let read = (stopped.serving, stopped.refusal);
    assert_eq!(read, (Some(State::Serving), Some(Refusal::Admission)));
    let age = stopped.report_age_us;
    assert!(age.is_some_and(|age| age > number), "{age:?}");
    let shipped = catalog();
    assert_eq!(fired_over(&shipped, &driver, sealed_stopped - 1), QUIET);
    assert_eq!(
        fired_over(&shipped, &driver, sealed_stopped),
        [STALE, CLOSED]
    );
    let served = (resumed.serving, resumed.tenure, resumed.refusal);
    assert_eq!(served, (Some(State::Serving), stopped.tenure, None));
    let age = resumed.report_age_us;
    assert!(age.is_some_and(|age| age <= ANSWERED_US), "{age:?}");
    let last = stalled.last().expect("a status of the stall");
    let read = (last.tenure, last.refusal);
    assert_eq!(read, (stopped.tenure, Some(Refusal::ReportTimeout)));
    let age = last.report_age_us;
    assert!(age.is_some_and(|age| age > number), "{age:?}");
    assert_eq!(
        listed(&driver.fired(&shipped)),
        [UNANSWERED, STALE, CLOSED, CLOSED]
    );
}

/// A tenure that recorded a cause ahead of the stop names that cause on the late page. Its device stalls for one
/// serving window, in each form, so the last stalled status carries the stall's refusal, and then answers, so a
/// status reads no refusal and a young Report; the stall ends far below the row's number and fires nothing. The
/// process then stands still past the number. The first status behind the stop fires the row and carries the
/// refusal the stall recorded, where a tenure with no recorded cause reads the read gate's own `Admission`. The
/// next status reads no refusal. Rejects a report that names the gate's own refusal whatever the tenure
/// recorded, and a tenure that drops its recorded cause once a Report shows it holding.
#[test]
fn the_late_page_behind_a_stop_names_the_cause_its_tenure_recorded_ahead_of_the_stop() {
    let shipped = catalog();
    let number = number();
    for stall in [Stall::Silent, Stall::Failing] {
        let (driver, (stalled, answered, stopped, sealed_stopped, resumed)) = tenure(4, |tenure| {
            tenure.statuses(2);
            tenure.set_stall(Some(stall));
            let stalled = tenure.statuses(WINDOW_US / STATUS_US);
            tenure.set_stall(None);
            let answered = (tenure.statuses(4).into_iter()).find(|entry| entry.refusal.is_none());
            let answered = answered.expect("a status with no refusal");
            let stopped = tenure.resumed_behind(number + STATUS_US);
            let sealed_stopped = tenure.driver.sealed.len();
            (stalled, answered, stopped, sealed_stopped, tenure.status())
        });
        let read = (stopped.serving, stopped.tenure, stopped.refusal);
        let late = (Some(State::Serving), answered.tenure, Some(stall.refusal()));
        assert_eq!(read, late, "{stall:?}: the first status behind the stop");
        let age = stopped.report_age_us;
        assert!(age.is_some_and(|age| age > number), "{stall:?}: {age:?}");
        assert_eq!(fired_over(&shipped, &driver, sealed_stopped - 1), [CLOSED]);
        assert_eq!(
            fired_over(&shipped, &driver, sealed_stopped),
            [STALE, CLOSED, CLOSED]
        );
        assert_eq!(
            listed(&driver.fired(&shipped)),
            [STALE, CLOSED, CLOSED],
            "{stall:?}"
        );
        let recorded = stalled.last().expect("a status of the stall");
        let read = (recorded.refusal, recorded.report_age_us);
        let closed = (Some(stall.refusal()), Some(WINDOW_US));
        assert_eq!(read, closed, "{stall:?}: the stall's last status");
        for entry in [answered, resumed] {
            let served = (entry.serving, entry.refusal);
            assert_eq!(served, (Some(State::Serving), None), "{stall:?}");
            let age = entry.report_age_us;
            assert!(
                age.is_some_and(|age| age <= ANSWERED_US),
                "{stall:?}: {age:?}"
            );
        }
    }
}

/// A block that takes its first record as the process stops waits across the stop. The process stands still past
/// the numbers of both rows over a device that answers, and the first status behind the stop reads the block
/// pending under a lag above the number of `suffix-flush-lag`: the window closed while the process stood, and a
/// closed window takes no block for writing. That status fires the ticket beside the late page. The next status
/// reads every block durable and a lag of 0. A second block of the same tenure then waits past the number under
/// a silent stall, and neither row fires again: the tenure spent its one firing of each. The stall's commands,
/// unanswered for longer than 30 s, fire `command-unanswered` once. Rejects a row that fires
/// anew once its lag has read at or below the number in between.
#[test]
fn a_block_that_waits_across_a_stop_tickets_late_and_spends_its_tenure_s_ticket() {
    let shipped = catalog();
    let ticket = number_of(LAG);
    let stop = number().max(ticket) + STATUS_US;
    let (driver, (stopped, sealed_stopped, resumed, stalled)) = tenure(4, |tenure| {
        tenure.opened();
        tenure.invalidate();
        let stopped = tenure.resumed_behind(stop);
        let sealed_stopped = tenure.driver.sealed.len();
        let resumed = tenure.status();
        (stopped, sealed_stopped, resumed, tenure.waits())
    });
    assert_eq!(stopped.suffix.blocks, Gauge::known(1, 8), "{stopped:?}");
    let lag = stopped.suffix.flush_lag_us;
    assert!(lag.is_some_and(|lag| lag > ticket), "{lag:?}");
    assert_eq!(fired_over(&shipped, &driver, sealed_stopped - 1), QUIET);
    assert_eq!(
        fired_over(&shipped, &driver, sealed_stopped),
        [STALE, CLOSED, LAG]
    );
    let durable = Backlog {
        blocks: Gauge::known(0, 8),
        flush_lag_us: Some(0),
    };
    assert_eq!(resumed.suffix, durable, "the block behind the stop");
    let last = stalled.last().expect("a status of the stall");
    assert_eq!(last.tenure, stopped.tenure, "one tenure throughout");
    let lag = last.suffix.flush_lag_us;
    assert!(lag.is_some_and(|lag| lag > ticket), "{lag:?}");
    assert_eq!(
        listed(&driver.fired(&shipped)),
        [UNANSWERED, STALE, CLOSED, CLOSED, LAG]
    );
}

/// An exit request that a tenure received, drained for and resumed in place ends no tenure, and the page of a
/// later stall fires on an entry that still carries it. The tenure takes the request by the calls its serving
/// duties make for one (`Owner::exit_received`, `Owner::drain`, `Owner::resume`): the duties of these histories
/// hold no request key, so no request reaches the owner through their intake. The drain stops the fills and the
/// resume admits them again, which the owner's drain stage reads ahead of the resume and behind it. The
/// statuses behind the three calls read `received`, `draining` and `resumed-deadline` in turn, each under the
/// serving state `serving`, one tenure, no withdrawal and no refusal. The device then stalls past the row's
/// number, in each form: every stalled status reads `serving`, that tenure, no withdrawal and the resumed
/// request, the page fires one status period behind its number as it does for a tenure that took no request,
/// and the tenure serves on once the device answers, with the request still on its entry. Rejects a tracker
/// that forgets a request once it resumed, a resume that records the label and leaves the fills stopped, and a
/// resume that withdraws its tenure.
#[test]
fn a_resumed_exit_request_ends_no_tenure_and_stands_on_the_entry_that_a_later_stall_pages_on() {
    let shipped = catalog();
    let number = number();
    let operation = ExitOperation::new([0x5A; 16]).expect("a nonzero operation");
    let of = |status| Some(Exit { operation, status });
    let resumed = of(ExitStatus::Resumed(Resume::Deadline));
    for stall in [Stall::Silent, Stall::Failing] {
        let (driver, (taken, sealed_ahead, stalled, behind)) = tenure(4, |tenure| {
            tenure.status();
            tenure.serving.owner.exit_received(operation);
            let received = tenure.status();
            let now = tenure.serving.now.get();
            tenure.serving.owner.drain(DrainStage::Fills, now);
            let stopped = tenure.serving.owner.draining();
            let draining = tenure.status();
            let reopened = tenure.serving.owner.resume(Resume::Deadline);
            let admitted = (stopped, reopened, tenure.serving.owner.draining());
            let again = (Some(DrainStage::Fills), true, None);
            assert_eq!(admitted, again, "{stall:?}: the resume admits fills again");
            let resumed = tenure.status();
            let sealed_ahead = tenure.driver.sealed.len();
            tenure.set_stall(Some(stall));
            let stalled = tenure.statuses(number / STATUS_US + PAST);
            tenure.set_stall(None);
            let behind = (tenure.statuses(4).into_iter()).find(|entry| entry.refusal.is_none());
            let behind = behind.expect("a status with no refusal");
            ([received, draining, resumed], sealed_ahead, stalled, behind)
        });
        let served = taken[0].tenure;
        assert!(served.is_some(), "{stall:?}: an activated tenure");
        let statuses = [ExitStatus::Received, ExitStatus::Draining];
        for (entry, status) in taken
            .iter()
            .zip(statuses.map(of).into_iter().chain([resumed]))
        {
            let read = (entry.serving, entry.tenure, entry.withdrawal);
            assert_eq!(read, (Some(State::Serving), served, None), "{stall:?}");
            assert_eq!((entry.refusal, entry.exit), (None, status), "{stall:?}");
        }
        for (at, entry) in stalled.iter().enumerate() {
            let age = (at as u64 + 1) * STATUS_US;
            let kept = (entry.serving, entry.tenure, entry.withdrawal, entry.exit);
            let serving = (Some(State::Serving), served, None, resumed);
            assert_eq!(kept, serving, "{stall:?}: status {at}");
            assert_eq!(entry.report_age_us, Some(age), "{stall:?}: status {at}");
        }
        let last = stalled.last().expect("a status of the stall");
        assert_eq!(last.refusal, Some(stall.refusal()), "{stall:?}");
        let held: &[&'static str] = match stall {
            Stall::Silent => &[UNANSWERED],
            Stall::Failing => &[],
        };
        let with = |rows: &[&'static str]| [held, rows].concat();
        let through = sealed_ahead + (number / STATUS_US) as usize;
        let fired = |reports| fired_over(&shipped, &driver, reports);
        assert_eq!(fired(through), with(&[CLOSED]), "{stall:?}");
        let paged = with(&[STALE, CLOSED]);
        assert_eq!(fired(through + 1), paged, "{stall:?}");
        assert_eq!(listed(&driver.fired(&shipped)), paged, "{stall:?}");
        let again = (behind.serving, behind.tenure, behind.refusal, behind.exit);
        let serving = (Some(State::Serving), served, None, resumed);
        assert_eq!(again, serving, "{stall:?}: the device answers again");
    }
}

/// A block whose write fails on the turn in which a failed Report closes the window waits, and its tenure ends
/// by no rerun. A removal gives the tenure's suffix log a block. The device holds that block's write until a
/// round has submitted a Report beside it, and a failing stall, which starts there, ends both with [`FAILED`].
/// One round of the owner takes both ends: ahead of it the tenure's authority carries no
/// refusal, behind it `report-malformed`, and the device has delivered the write's status. The device goes on
/// failing each Report, and would fail each further write, for the status periods the row's number holds and
/// [`PAST`] more. Every status of that
/// time reads the serving state `serving` under the one tenure, with no withdrawal and no exit, the metadata as
/// it read ahead of the fault, one failed write and one block pending: the tenure sends no second write of the
/// block while its window is closed, and no round names an exit, which [`Tenure::round`] asserts on each. The
/// page fires one status period behind its number, beside the tickets of the closed window, of the block's lag
/// and of the failed write. Once the device answers, the first status with no refusal reads the block durable
/// under the same tenure and the same one failed write: the block's write, sent again once the window opened,
/// landed inside the volume's retries. Rejects a metadata that takes the block's failed result, and sends its
/// write again, outside the serving window: its retries fail past the volume's count while the window is closed,
/// and the tenure ends with a rerun ahead of the page. The duties of these histories ask for no roll, so the
/// case shows nothing of a roll that a failed write of the metadata area makes due.
#[test]
fn a_block_whose_write_fails_on_the_turn_a_failed_report_closes_the_window_waits_and_its_tenure_names_no_rerun()
 {
    let shipped = catalog();
    let number = number();
    let (driver, played) = tenure(4, |tenure| {
        tenure.opened();
        let ahead = tenure.status();
        tenure.invalidate();
        let write = tenure.write_beside_a_report();
        tenure.serving.control.release(write);
        tenure.set_stall(Some(Stall::Failing));
        let open = tenure.serving.owner.authority_report().refusal;
        tenure.round();
        let closed = tenure.serving.owner.authority_report().refusal;
        let delivered = tenure.serving.control.delivered_status(write);
        let sealed_ahead = tenure.driver.sealed.len();
        let stalled = tenure.statuses(number / STATUS_US + PAST);
        let waiting = tenure.journal();
        tenure.set_stall(None);
        let behind = (tenure.statuses(4).into_iter()).find(|entry| entry.refusal.is_none());
        let behind = behind.expect("a status with no refusal");
        let turn = (open, closed, delivered);
        let journal = tenure.journal();
        (ahead, turn, sealed_ahead, stalled, waiting, behind, journal)
    });
    let (ahead, turn, sealed_ahead, stalled, waiting, behind, journal) = played;
    let healthy = (ahead.serving, ahead.refusal, ahead.write_failed);
    assert_eq!(healthy, (Some(State::Serving), None, Some(0)));
    assert!(ahead.tenure.is_some(), "an activated tenure");
    let one_turn = (None, Some(AuthorityRefusal::ReportMalformed), Some(FAILED));
    assert_eq!(turn, one_turn, "the failed Report and the failed write");
    for (at, entry) in stalled.iter().enumerate() {
        let age = (at as u64 + 1) * STATUS_US;
        let kept = (entry.serving, entry.tenure, entry.withdrawal, entry.exit);
        let serving = (Some(State::Serving), ahead.tenure, None, None);
        assert_eq!(kept, serving, "status {at}");
        let read = (entry.report_age_us, entry.refusal);
        let closed = (Some(age), Some(Refusal::ReportMalformed));
        assert_eq!(read, closed, "status {at}");
        let block = (entry.metadata, entry.write_failed, entry.suffix.blocks);
        let waits = (ahead.metadata, Some(1), Gauge::known(1, 8));
        assert_eq!(block, waits, "status {at}");
    }
    let (head, durable) = waiting;
    assert_eq!(head - durable, 1, "the block waits through the stall");
    let through = sealed_ahead + (number / STATUS_US) as usize;
    let fired = |reports| fired_over(&shipped, &driver, reports);
    assert_eq!(fired(through), [CLOSED, WRITE_FAILED]);
    let paged = [STALE, CLOSED, LAG, WRITE_FAILED];
    assert_eq!(fired(through + 1), paged);
    assert_eq!(listed(&driver.fired(&shipped)), paged);
    let again = (behind.serving, behind.tenure, behind.metadata);
    let serving = (Some(State::Serving), ahead.tenure, ahead.metadata);
    assert_eq!(again, serving, "the device answers again");
    let landed = Backlog {
        blocks: Gauge::known(0, 8),
        flush_lag_us: Some(0),
    };
    let block = (behind.write_failed, behind.suffix);
    assert_eq!(block, (Some(1), landed), "the block's second write");
    assert_eq!(journal.0, journal.1, "every block is durable");
}

/// Reports that no submission could send page a live tenure under `admission`, and the next Report the device
/// takes renews the window. For the status periods the row's number holds and [`PAST`] more, the device's queue
/// turns each submission of the tenure's Report away as full, on every round; the process takes each of its
/// rounds and its duties publish each status. The device logs no Report of that time, and the owner gives none
/// up. Each status reads the serving state `serving` under the one tenure, with no withdrawal and no exit, and a
/// Report one status period older than the status before it read. Through the serving window the statuses carry
/// no refusal; from the window's end on they carry `admission`, the read gate's own refusal, since a submission
/// turned away as busy records no cause. `serving-window-closed` tickets the tenure once the window ended, and
/// the page fires one status period behind its number, on a status that reads `admission` with the process
/// alive. The first status behind a device that takes a Report again reads no refusal and a Report no older than
/// one period and its deadline, under the same tenure. Rejects an owner that records a cause for a submission
/// its device turned away as busy, under which `admission` beside an aged Report would show a process that
/// stood still, and an owner whose next Report renews no window that ran out.
#[test]
fn reports_that_no_submission_could_send_past_the_number_page_a_live_tenure_under_admission_and_the_next_one_taken_renews_the_window()
 {
    let shipped = catalog();
    let number = number();
    let (driver, (ahead, sealed_ahead, busy, logged, behind)) = tenure(4, |tenure| {
        tenure.status();
        let ahead = tenure.status();
        let sealed_ahead = tenure.driver.sealed.len();
        let submitted = reports(tenure.serving);
        tenure.set_busy(true);
        let busy = tenure.statuses(number / STATUS_US + PAST);
        let logged = reports(tenure.serving) - submitted;
        tenure.set_busy(false);
        let behind = tenure.status();
        (ahead, sealed_ahead, busy, logged, behind)
    });
    let healthy = (ahead.serving, ahead.refusal);
    assert_eq!(healthy, (Some(State::Serving), None));
    assert!(ahead.tenure.is_some(), "an activated tenure");
    assert_eq!(
        logged, 0,
        "the device took no Report while its queue was full"
    );
    for (at, entry) in busy.iter().enumerate() {
        let age = (at as u64 + 1) * STATUS_US;
        let kept = (entry.serving, entry.tenure, entry.withdrawal, entry.exit);
        let serving = (Some(State::Serving), ahead.tenure, None, None);
        assert_eq!(kept, serving, "status {at}");
        let refusal = (age >= WINDOW_US).then_some(Refusal::Admission);
        let read = (entry.report_age_us, entry.refusal, entry.reports_late);
        assert_eq!(
            read,
            (Some(age), refusal, ahead.reports_late),
            "status {at}"
        );
    }
    let through = sealed_ahead + (number / STATUS_US) as usize;
    let fired = |reports| fired_over(&shipped, &driver, reports);
    assert_eq!(fired(through), [CLOSED]);
    assert_eq!(fired(through + 1), [STALE, CLOSED]);
    assert_eq!(listed(&driver.fired(&shipped)), [STALE, CLOSED]);
    let again = (behind.serving, behind.tenure, behind.refusal);
    assert_eq!(again, (Some(State::Serving), ahead.tenure, None));
    let age = behind.report_age_us;
    assert!(age.is_some_and(|age| age <= ANSWERED_US), "{age:?}");
}
