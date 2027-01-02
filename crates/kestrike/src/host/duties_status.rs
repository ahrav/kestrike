//! The serving tenure drains the inbox and publishes status during [`Duties::turn`]. The status's entry reads the
//! driver's part from [`Duties::observed`], and a part the duties do not hold yet reads unavailable.
//!
//! - GATE-BEFORE-STATUS: the publication tests the status period against the turn's time, the phase against the
//!   serving machine's state and the owner's state against the exits of [`serve::ended`](super::super::serve::ended)
//!   before it builds anything, so on a turn between statuses it reads no clock. On a turn that builds a status it
//!   takes one serving-clock reading, which dates the status's ages and its entry.
//! - FINAL-STATUS-KEPT: a turn that ends the tenure builds a status whatever the period, and a status the held cell
//!   refuses on that turn stays with the duties for [`Duties::take_unpublished`]. A turn ends the tenure when the
//!   duties return an exit, or when the owner's state at the publication names one through
//!   [`serve::ended`](super::super::serve::ended), the reading the serving loop takes after the duties. A turn
//!   that the caller's
//!   work behind the duties ended builds its status through [`Duties::end_turn`], from the owner as that work
//!   left it; on a turn the duties ended too, that build replaces theirs, and the caller makes it where the
//!   state its work left names another exit than the one the duties' status was built under, or where its work
//!   changed the serving machine's state, its withdrawal cause or its flip request, or what the entry's refusal
//!   and withhold are decided from: the window's start, end or last close, the authority's recorded refusal, or
//!   an input of the availability withhold. An exit the
//!   owner's state first shows at the serving loop's own reading, behind the caller's work, has no status built
//!   behind it: the tenure's ending status is the one this turn built ahead of that reading, and none where the
//!   turn built none.

use super::super::link::{Inbound, Link, Request, Run, Status};
use super::Duties;
use crate::failover::report::{Ended, Observed, Phase, RecoveryStatus};
use crate::failover::serving::{Event, State};
use crate::net::{Datagrams, Owner};
use crate::storage::store::{CallTimes, SLOW_CALL_US, Store, WatermarkLog};
use crate::storage::{Disk, Platform};

pub const STATUS_US: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorePace {
    /// `silent` counts asks that reached the short deadline without an answer.
    pub silent: u64,
    pub calls: Option<CallTimes>,
}

impl std::fmt::Display for StorePace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let silent = self.silent;
        write!(
            f,
            "store calls: asks with no answer at the short deadline {silent}, "
        )?;
        let slow_ms = SLOW_CALL_US / 1_000;
        match self.calls {
            Some(CallTimes { slow, longest_us }) => write!(
                f,
                "calls over {slow_ms} ms {slow}, longest call of the last hour {} ms",
                longest_us / 1_000
            ),
            None => write!(
                f,
                "calls over {slow_ms} ms unread, longest call of the last hour unread"
            ),
        }
    }
}

/// The link an owner process publishes its status to and drains its inbox from.
pub struct Linked<'l> {
    pub link: &'l Link,
    /// The process id and incarnation every status names, as the starter gave them to this run.
    pub run: Run,
    /// The status period on the serving clock, in microseconds. The publisher caps it at [`STATUS_US`], the period
    /// the agent's staleness bound counts in, so a live owner's status stays fresh between publications, and reads
    /// zero as [`STATUS_US`].
    pub status_us: u64,
    pub recovery: Option<RecoveryStatus>,
    /// The exit label of the volume's last end, as the starter gave it to this run, and `None` for a first
    /// start. Every status these duties publish carries it.
    pub ended: Option<Ended>,
}

/// A status's `io` includes done and failed payload and metadata commands, plus the aggregate `following_ended` count.
pub(super) fn ended_commands(volume: &crate::storage::VolumeReport) -> u64 {
    volume.reads_done
        + volume.reads_failed
        + volume.writes_done
        + volume.writes_failed
        + volume.metadata_done
        + volume.metadata_failed
        + volume.following_ended
}

/// A part of [`Observed`] a planted control publishes as zero or clear while the duties hold none.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Zeroed {
    Store,
    Alarm,
    Enumeration,
}

#[cfg(test)]
thread_local! {
    pub(super) static ZEROED: std::cell::Cell<Option<Zeroed>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn zeroed(observed: Observed) -> Observed {
    use crate::failover::report::Enumeration;
    use crate::storage::store::{Alarm, Tally};
    match ZEROED.with(std::cell::Cell::get) {
        Some(Zeroed::Store) => Observed {
            store: observed.store.or(Some(Tally::default())),
            ..observed
        },
        Some(Zeroed::Alarm) => Observed {
            alarm: observed.alarm.or(Some(Alarm::Clear)),
            ..observed
        },
        Some(Zeroed::Enumeration) if observed.enumeration == Enumeration::Unavailable => Observed {
            enumeration: Enumeration::Matches,
            ..observed
        },
        Some(Zeroed::Enumeration) | None => observed,
    }
}

pub(super) struct Linking<'l> {
    linked: Linked<'l>,
    status_at: u64,
    phase: Option<Phase>,
    /// The status of the turn that ended the tenure with an exit of the duties or of the owner's state, which the
    /// held cell refused.
    unpublished: Option<Status>,
    /// The status of the turn that ended the tenure, whether the cell took it or refused it.
    ending: Option<Status>,
    /// The commands the status turns saw at the owner's device, and the ones they counted as held with no answer.
    unanswered: super::unanswered::Unanswered,
}

impl<'l, S: Store, L: WatermarkLog, P: Platform> Duties<'l, S, L, P> {
    pub fn linked(mut self, linked: Linked<'l>) -> Self {
        self.set_linked(linked);
        self
    }

    /// [`Duties::linked`] on duties that stay where their caller keeps them, so an unwind of this builder leaves
    /// the duties, and the lane they hold, with that caller.
    pub(in crate::host) fn set_linked(&mut self, linked: Linked<'l>) {
        #[cfg(test)]
        super::tests::building(super::tests::Builder::Linked);
        self.linking = Some(Linking {
            linked,
            status_at: 0,
            phase: None,
            unpublished: None,
            ending: None,
            unanswered: super::unanswered::Unanswered::default(),
        });
    }

    /// The driver's part of the owner's entry. `enumeration` is the listing result of the last poll: the check of the
    /// listing it judged, `Unlisted` when it judged none after a listing call completed (a refused call, a reply past
    /// the listing deadline or a listing older than the listing period), and unavailable before. It is also
    /// unavailable when the view's volume read failed, the poll left a listed record unjudged, and the check found
    /// neither a foreign nor a duplicate record: a clean result would claim that no other record is listed. `alarm`
    /// is the client's alarm after the last adopted lane job, and `store` that copy's tally gain over the baseline
    /// taken when the tenure open started; each is unavailable before its sources exist. `roll_due` is unavailable
    /// until a suffix step sampled the signals, unless [`Duties::roll_due`] returns true. `publication_due` reads true while
    /// the capture holds a publication due and otherwise the publication bit of the last step's signal, so it is
    /// unavailable while the capture holds none due and the last step sampled no signal.
    /// `unanswered` is the owner's own count: the status turns keep it from the owner's command table, as the
    /// commands that the device held with no answer (`duties_unanswered.rs`), and duties with no link do not take
    /// it. It is no reading of the driver's count of timed-out commands, which is another count: a host's plan
    /// names the driver no timeout for I/O commands (`Plan::spdk`), so that count stays at zero and no entry
    /// carries it.
    pub fn observed(&self) -> Observed {
        let monitors = self.lane.monitors();
        let observed = Observed {
            enumeration: self.enumeration,
            alarm: monitors.map(|monitors| monitors.alarm),
            store: (self.baseline.zip(monitors))
                .map(|(baseline, monitors)| monitors.outcomes.since(&baseline.outcomes)),
            store_silent: (self.baseline.zip(monitors))
                .map(|(baseline, monitors)| monitors.silent.saturating_sub(baseline.silent)),
            recovery: (self.linking.as_ref()).and_then(|linking| linking.linked.recovery),
            captures: self.captures(),
            quarantine: self.quarantine(),
            publication_due: self.publication_due(),
            roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),
            roll_active: Some(self.restart_active()),
            spent: self.open == super::Open::Stopped && self.spent,
            unanswered: (self.linking.as_ref())
                .map(|linking| crate::failover::report::wide_count(linking.unanswered.count())),
        };
        #[cfg(test)]
        let observed = zeroed(observed);
        observed
    }

    /// Whether the tenure owes a checkpoint publication, as its entry reports it. It reads true while the capture
    /// holds a publication due, which a suffix step that sampled the log's publication signal raises, as do a
    /// refused suffix reservation that left the log closed, the open of a cold tenure, whose opened record names
    /// no checkpoint, a capture start that found the volume replacing a lost unit, holding its fills for a
    /// Publish, or taking fills while the units its load left out stay held until one settles, and that start's
    /// reading of the log ahead where it found a publication due and the set held a
    /// spare slot, and which only a settled Publish clears. Otherwise it reads the publication bit of the last
    /// suffix step's signal, and unavailable when that step sampled none or none ran. A settled Publish clears the
    /// flag and, where a step sampled a signal, that signal's bit, so the entry then reads no publication owed until
    /// a later step samples the signal again. Where no step sampled one, as behind a cold tenure's first Publish,
    /// ahead of which no suffix step runs, the entry reads unavailable from the settlement until a step samples.
    /// The value is an observation: the capture start reads the capture's flag itself, and no decision reads this
    /// one (REPORTS-CONFER-NO-AUTHORITY).
    fn publication_due(&self) -> Option<bool> {
        let owed = (self.capture.as_ref()).is_some_and(|capture| capture.publish_due);
        match owed {
            true => Some(true),
            false => self.due.map(|due| due.publication),
        }
    }

    /// `None` before the lane has adopted a completion that carries its monitors.
    pub fn store_pace(&self) -> Option<StorePace> {
        let monitors = self.lane.monitors()?;
        Some(StorePace {
            silent: monitors.silent,
            calls: monitors.calls,
        })
    }

    /// The latest `Request` the inbox delivered and no call took yet; a later delivery replaces an untaken one. Duties
    /// built through [`Duties::requesting`] take every delivered request themselves, in delivery order, at the start of
    /// each turn, so this returns `None` for them.
    pub fn take_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    /// The status of the turn that ended the tenure, when the link side held the cell at that turn's publication:
    /// the turn on which the duties returned an exit, on which the owner's state named one
    /// ([`serve::ended`](super::super::serve::ended)) when the duties published, or which
    /// [`Duties::end_turn`] published. That turn has no successor to
    /// publish it, so the caller takes it after the serving loop and publishes it there, where a retry delays no
    /// owner turn.
    pub fn take_unpublished(&mut self) -> Option<Status> {
        self.linking.as_mut()?.unpublished.take()
    }

    /// The status of the turn that ended the tenure, as that turn built it, whether the cell took it or refused it:
    /// the status a process that parks behind the tenure publishes on as [`Status::parked`], which keeps its entry
    /// and its flip flag. The duties build it on a turn they end, and [`Duties::end_turn`] builds it behind the
    /// caller's work, where its build replaces the duties'. `None` for duties with no link and before a turn
    /// ended the tenure.
    pub fn ending_status(&self) -> Option<Status> {
        self.linking.as_ref()?.ending
    }

    /// Publishes the ending status of a turn that ended the tenure behind the duties' own turn: the caller's work
    /// behind [`Duties::turn`] returned an exit, left the owner in a state that names one
    /// ([`serve::ended`](super::super::serve::ended)), or read its stop request set. The status is built whatever
    /// the period, from the owner as
    /// that work left it, and it becomes the tenure's [`Duties::ending_status`]; where the held cell refuses it,
    /// it waits for [`Duties::take_unpublished`], so both describe that one snapshot. Each call builds the status
    /// again: on a turn the duties themselves ended, the build replaces the status they built ahead of the
    /// caller's work, as the ending status and as its unpublished copy, so a caller calls it on such a turn only
    /// where its work changed what ends the turn or what the status reports of the serving machine: its state,
    /// its withdrawal cause or its flip request, and its entry's refusal and withhold, which are decided from the
    /// window, the authority's recorded refusal and the withhold's inputs. Duties with no link publish nothing and
    /// read no clock.
    pub fn end_turn<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        self.publish(owner, now, true);
    }

    pub(super) fn inbound<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        let Some(linking) = self.linking.as_ref() else {
            return;
        };
        let keyed = (self.rolling.as_deref()).is_some_and(super::roll::Roll::takes_requests);
        let (request, delivered) = (&mut self.request, &mut self.delivered);
        linking.linked.link.inbox.drain(|message| match message {
            Inbound::Peer { read_at } => {
                owner.authority_event(Event::Peer { read_at }, now);
            }
            Inbound::Request(bytes) if keyed => {
                if delivered.len() < delivered.capacity() {
                    delivered.push(bytes);
                }
            }
            Inbound::Request(bytes) => *request = Some(bytes),
            // The serving tenure retains its shard on nomination.
            Inbound::Nominate(_) => {}
        });
    }

    /// Publishes the owner's status when the status period passed or the phase changed, and on the turn that ends
    /// the tenure, whatever the period. `last` says the duties return an exit on this turn; the turn also ends the
    /// tenure when the owner's state names an exit ([`serve::ended`](super::super::serve::ended)), as the serving
    /// loop reads it after the duties. The period, phase and exit test reads the turn's time, the serving machine's
    /// state and the owner's loss, poison and closed-transport flags and its volume's metadata outcome, so a turn
    /// between statuses returns from it. The period is due on the turn's sample, and a status of the period can
    /// come one turn late (TURN-SAMPLE in `duties.rs`). A turn that builds a
    /// status takes one serving-clock reading, which dates the status's ages and its entry. It also takes the
    /// status turn's sighting of the commands the device owes an answer, which it dates and judges on `now`
    /// (AGE-INSIDE in `duties_unanswered.rs`). The sighting reads the owner's command table and nothing of the
    /// driver's report of a timed-out command, so the count it keeps is the owner's and not the driver's. When
    /// the held cell refuses a status, a later turn builds the next one, and the status of the turn that ends
    /// the tenure waits for [`Duties::take_unpublished`].
    pub(super) fn publish<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        last: bool,
    ) {
        let Some(linking) = self.linking.as_ref() else {
            return;
        };
        let phase = match owner.authority_state() {
            State::PreBoundary | State::Recovering => Phase::Recovering,
            State::Serving => Phase::Serving,
            State::Withdrawn => Phase::Withdrawn,
            State::Closed => Phase::Closing,
        };
        let last = last || super::super::serve::ended(owner).is_some();
        if !last && now < linking.status_at && linking.phase == Some(phase) {
            return;
        }
        let (link, run) = (linking.linked.link, linking.linked.run);
        let label = linking.linked.ended;
        if let Some(linking) = self.linking.as_mut() {
            let (owed, proven) = owner.owed_commands();
            linking.unanswered.turn(owed, proven, now);
        }
        let observed = self.observed();
        let authority = owner.authority_report();
        let volume = owner.volume_report();
        let report = owner.report();
        let retained = report.retained;
        let status = Status {
            tenure: Some(authority.tenure),
            target: self.target,
            report_age_us: authority.report_age_us,
            read_age_us: authority.freshness_age_us,
            io: ended_commands(&volume),
            completions: owner.answered(),
            // `retained.reservations` leaves out each Report the table holds timed out, so the difference keeps
            // that Report beside the payload and metadata commands.
            pending: u64::from(retained.commands - retained.reservations)
                + u64::from(owner.census().live()),
            other_version_frames: report.other_version_frames(),
            entry: owner.report_entry_at(authority, now, &observed),
            ended: label,
            ..Status::idle(
                owner.tenure().shard(),
                self.records.holder.volume,
                run,
                phase,
            )
        };
        let status = match self.misbound(owner) {
            Some(_) => Status {
                ended: label,
                ..Status::idle(
                    owner.tenure().shard(),
                    self.records.holder.volume,
                    run,
                    phase,
                )
            },
            None => status,
        };
        let published = link.status.publish(status);
        let Some(linking) = self.linking.as_mut() else {
            return;
        };
        if last {
            linking.ending = Some(status);
            // The ending status and its unpublished copy describe one snapshot: a status the cell took leaves no
            // older refused copy behind it.
            linking.unpublished = (!published).then_some(status);
        }
        if published {
            linking.phase = Some(phase);
            let period = match linking.linked.status_us {
                0 => STATUS_US,
                period => period.min(STATUS_US),
            };
            linking.status_at = now.saturating_add(period);
        }
    }
}
