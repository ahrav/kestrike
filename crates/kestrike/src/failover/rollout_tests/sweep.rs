use super::ended::admitted;
use super::handover::successor;
use super::*;
use crate::failover::arbiter::Partition;
use crate::failover::detect::tests::{bounds as watch_bounds, clock};
use crate::failover::report::alarm_tests::{Deltas, catalog, controls, evaluate, row};
use crate::failover::report::{Ended, HostState, Phase, Reader, SCHEMA};
use crate::failover::sim::on_threads;
use crate::failover::zone_loop::directory::{Directory, HostProjection};
use crate::host::HostGate;
use crate::host::agent::tests::{boot_of, directory, keys, reader_key, reporting};
use crate::host::agent::{Agent, Inputs as Turn, Synced};
use crate::host::duties::transfer_tests::{Answer, published, transfer_request};
use crate::host::link::Status;
use crate::host::link::tests::run;

const TURN_US: u64 = 250_000;
const TICK_US: u64 = 1_000_000;
const BACKOFF_US: u64 = 1_000_000;
const SPAN_US: u64 = 30_000_000;
const PERIODS_US: [u64; 4] = [1_000_000, 3_250_000, 5_000_000, 10_000_000];

struct Seat {
    agent: Agent,
    /// One reader takes every report that the agent seals, so two reports of one sequence end the run.
    reader: Reader,
    own: Host,
    directory: Directory<HostProjection>,
    period_us: u64,
    sealed: Vec<(HostState, Vec<VolumeEntry>)>,
    newest: Option<Vec<VolumeEntry>>,
    lost: Option<usize>,
}

impl Seat {
    fn new(own: u64, period_us: u64, lost: Option<usize>) -> Self {
        let own = host(own);
        let agent = Agent::new(
            (
                &HostGate::qualified(),
                &crate::host::time_namespace::Source::INITIAL,
            ),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own),
            reporting(own, period_us),
        )
        .unwrap();
        Self {
            agent,
            reader: Reader::default(),
            own,
            directory: directory(1, &[1, 2, 3, 4].map(|number| (host(number), Partition(1)))),
            period_us,
            sealed: Vec::new(),
            newest: None,
            lost,
        }
    }

    /// Restart resets the agent's status and kept exit while preserving the host's sealed report history and the
    /// source's newest retained entries.
    fn restarted(&self) -> Self {
        Self {
            sealed: self.sealed.clone(),
            newest: self.newest.clone(),
            ..Self::new(self.own.get(), self.period_us, None)
        }
    }

    fn turn(&mut self, now: u64, statuses: &[Status], record: ShardRecord) {
        let records = [record];
        let inputs = Turn {
            statuses,
            sync: Some(Synced {
                records: &records,
                directory: &self.directory,
            }),
            clock: clock(now),
            ..Turn::NONE
        };
        let out = self.agent.turn(now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        if let Some(report) = out.report {
            let report = self.reader.accept(&report, reader_key).unwrap();
            assert_eq!(report.schema, SCHEMA);
            let at = self.sealed.len();
            self.sealed.push((report.host, report.entries.clone()));
            if self.lost != Some(at) {
                self.newest = Some(report.entries.clone());
            }
        }
    }

    fn entry(&self, at: Shard) -> Option<VolumeEntry> {
        let newest = self.newest.as_ref()?;
        newest.iter().find(|entry| entry.shard == at).copied()
    }

    fn tickets(&self, row: &serde_json::Value) -> usize {
        let steps: Vec<controls::Step> = (self.sealed.iter())
            .map(|(state, entries)| controls::Step::Report {
                host: self.own.get(),
                state: Box::new(*state),
                entries: entries.clone(),
            })
            .collect();
        let (inputs, refused) = controls::sealed(&steps);
        assert_eq!(refused, []);
        evaluate(row, &inputs, Deltas::ResetAware).len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    Transfer,
    Takeover,
    Stays,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Twist {
    Plain,
    AgentRestart,
    NewGate,
    Reopen,
    SuccessorExits,
    OtherOperation,
    DiesWithdrawn,
    TargetRestarts,
    Resumes,
}

struct History {
    name: &'static str,
    answer: Answer,
    moved: Moved,
    label: Option<Ended>,
    schema: u16,
    twist: Twist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Ran {
    released: bool,
    halts: usize,
    takeover: usize,
    tickets: usize,
    present: bool,
}

fn changes(entries: &[VolumeEntry]) -> Vec<VolumeEntry> {
    let key = |entry: &VolumeEntry| (entry.serving, entry.withdrawal, entry.exit);
    let mut kept: Vec<VolumeEntry> = Vec::new();
    for entry in entries {
        match kept.last_mut() {
            Some(last) if key(last) == key(entry) => *last = *entry,
            _ => kept.push(*entry),
        }
    }
    kept
}

fn swept(
    history: &History,
    published: &[VolumeEntry],
    (period_us, phase_us): (u64, u64),
    (each, lost): (bool, bool),
    ticket: &serde_json::Value,
) -> Ran {
    let (mut world, mut gate, action) = admitted();
    world.hosts.get_mut(&host(3)).unwrap().schema = history.schema;
    let at = shard(1);
    let exited = world.records[&at].attempts;
    let mut base = world.entries[&at];
    base.recovery.kind = Some(RecoveryKind::Restart);
    let id = match history.twist {
        Twist::OtherOperation => operation(9),
        _ => action.id,
    };
    let mut own: Vec<VolumeEntry> = (changes(published).iter())
        .map(|entry| VolumeEntry {
            serving: entry.serving,
            withdrawal: entry.withdrawal,
            exit: entry.exit.map(|exit| Exit {
                operation: id,
                status: exit.status,
            }),
            ..base
        })
        .collect();
    if history.twist == Twist::DiesWithdrawn {
        let withdrawn =
            |entry: &VolumeEntry| entry.exit.map(|exit| exit.status) == Some(ExitStatus::Withdrawn);
        let dies = own.iter().position(withdrawn).expect("a withdrawn status");
        own.truncate(dies + 1);
    }
    let fed = match each {
        true => &own[..],
        false => &own[own.len() - 1..],
    };
    let first = phase_us / TURN_US + 1;
    let end = first + fed.len() as u64 - 1;
    let step = BACKOFF_US / TURN_US;
    let mut owner = Seat::new(1, period_us, lost.then_some(1));
    let mut target = Seat::new(3, period_us, None);
    let mut ran = Ran::default();
    let (mut rebuilt, mut resumed) = (false, false);
    let serving = |record: &ShardRecord, pid: u32, edit: &dyn Fn(&mut VolumeEntry)| {
        let mut entry = serving_entry(record);
        edit(&mut entry);
        Status {
            tenure: entry.tenure,
            entry: Some(entry),
            ..Status::idle(at, entry.volume, run(pid), Phase::Serving)
        }
    };
    for turn in 1..=end + SPAN_US / TURN_US {
        let now = turn * TURN_US;
        let behind = turn.checked_sub(end);
        let moves = history.moved != Moved::Stays && history.twist != Twist::DiesWithdrawn;
        if behind == Some(0) && moves {
            let record = world.records.get_mut(&at).unwrap();
            (record.owner, record.attempts) = (host(3), exited + 1);
            world.later(20);
        }
        let resumes = history.twist == Twist::Resumes;
        if behind == Some(step) && !moves && !resumes {
            world.records.get_mut(&at).unwrap().attempts = exited + 1;
        }
        if behind == Some(2 * step) && moves {
            let record = world.records.get_mut(&at).unwrap();
            (record.attempts, record.standby) = (exited + 2, Some(host(2)));
            world.states.insert(at, (ShardState::Protected, None));
        }
        if behind == Some(2) && history.twist == Twist::AgentRestart {
            owner = owner.restarted();
        }
        let record = world.records[&at];
        let mut left = Vec::new();
        if (first..=end).contains(&turn) {
            let entry = fed[(turn - first) as usize];
            left.push(Status {
                tenure: entry.tenure,
                entry: Some(entry),
                ..Status::idle(at, entry.volume, run(1), Phase::Serving)
            });
        }
        if let Some(behind) = behind.filter(|behind| *behind >= step && behind % step == 0) {
            let exits = history.twist == Twist::SuccessorExits && behind > step;
            let pid = 2 + u32::from(exits);
            left.push(match (moves, resumes) {
                (false, true) => {
                    let entry = fed[fed.len() - 1];
                    Status {
                        tenure: entry.tenure,
                        entry: Some(entry),
                        ..Status::idle(at, entry.volume, run(1), Phase::Serving)
                    }
                }
                (true, _) => {
                    let waits = VolumeEntry {
                        role: Some(RecordedRole::Unrecorded),
                        ..VolumeEntry::unobserved(base.volume, at)
                    };
                    Status {
                        entry: Some(waits),
                        ..Status::idle(at, base.volume, run(pid), Phase::Standby)
                    }
                }
                (false, false) => serving(&record, pid, &|entry| {
                    entry.recovery.kind = Some(RecoveryKind::Restart);
                }),
            });
        }
        for status in &left {
            let sealable = status.entry.map(|entry| entry.encode().map(|_| ()));
            assert_eq!(sealable, Some(Ok(())), "{status:?}");
        }
        owner.turn(now, &left, record);
        let mut took = Vec::new();
        let due = behind.is_some_and(|behind| behind >= 2 * step && behind.is_multiple_of(step));
        if due && moves {
            let restarts = history.twist == Twist::TargetRestarts;
            took.push(serving(&record, 5, &|entry| {
                entry.ended = match restarts {
                    true => Some(Ended::Rerun),
                    false => history.label,
                };
                entry.recovery.kind = Some(match restarts {
                    true => RecoveryKind::Restart,
                    false => RecoveryKind::Lineage,
                });
            }));
        }
        let labelled: Vec<Status> = (took.iter())
            .map(|status| Status {
                ended: status.entry.and_then(|entry| entry.ended),
                ..*status
            })
            .collect();
        for status in &labelled {
            let sealable = status.entry.map(|entry| entry.encode().map(|_| ()));
            assert_eq!(sealable, Some(Ok(())), "{status:?}");
        }
        target.turn(now, &labelled, record);
        if !now.is_multiple_of(TICK_US) {
            continue;
        }
        world.departed.clear();
        world.unreported.clear();
        for (seat, number) in [(&owner, 1), (&target, 3)] {
            let owns = record.owner == host(number);
            match (seat.newest.is_some(), seat.entry(at), owns) {
                (false, ..) if number == 1 => {}
                (_, Some(entry), true) if entry.tenure.is_some() => {
                    world.entries.insert(at, entry);
                }
                (_, _, true) => world.unreported.push(at),
                (_, Some(entry), false) => world.departed.push((host(number), entry)),
                (_, None, false) => {}
            }
        }
        let read = (world.departed.iter().map(|(_, entry)| *entry))
            .chain(world.entries.get(&at).copied())
            .filter_map(|entry| entry.exit)
            .any(|exit| {
                exit.operation == action.id && crate::failover::report::withdrew(exit.status)
            });
        ran.present |= read;
        world.later(1);
        let halted = gate.halt();
        let commands = match halted.is_some() && !resumed {
            true => {
                resumed = true;
                vec![resumption()]
            }
            false => Vec::new(),
        };
        let resuming = !commands.is_empty();
        let outcome = tick(&mut gate, &mut world, commands);
        if resuming {
            assert_eq!(outcome.decisions, [Decision::Accepted], "{}", history.name);
            assert_eq!(gate.halt(), None, "{}: behind the Resume", history.name);
        }
        let raised = gate.halt().filter(|_| halted.is_none());
        ran.halts += usize::from(raised.is_some());
        ran.takeover += usize::from(raised == Some(Reason::Takeover));
        let held = gate.unreleased().any(|held| held.id == action.id);
        ran.released |= !held;
        let after = behind.is_some_and(|behind| behind >= 3 * step);
        if after && !rebuilt && history.twist == Twist::NewGate {
            rebuilt = true;
            gate = successor(&gate, &world);
        }
        if !rebuilt && history.twist == Twist::Reopen && gate.halt().is_some() {
            rebuilt = true;
            let mut reopened = Gate::succeeding(bounds(), &gate);
            let log: Vec<Action> = gate.unreleased().copied().collect();
            reopened.rebuild(log, [], None, world.now_us).unwrap();
            gate = reopened;
        }
    }
    ran.tickets = owner.tickets(ticket);
    ran
}

fn histories() -> Vec<History> {
    let plain = |name, answer, moved, label| History {
        name,
        answer,
        moved,
        label,
        schema: SCHEMA,
        twist: Twist::Plain,
    };
    let (good, taken, lost) = (
        Some(Ended::RoleChanged),
        Some(Ended::Takeover),
        Some(Ended::Rerun),
    );
    let (transfer, takeover, stays) = (Moved::Transfer, Moved::Takeover, Moved::Stays);
    let unknown = |commit| Answer::Unknown { commit };
    let twisted = |twist, history: History| History { twist, ..history };
    vec![
        plain("an acknowledged commit", Answer::Commit, transfer, good),
        plain(
            "a lost reply behind the owner's commit",
            unknown(true),
            transfer,
            good,
        ),
        plain(
            "a committed write the client reports refused",
            Answer::Skewed,
            transfer,
            good,
        ),
        plain(
            "a refusal behind the target's takeover",
            Answer::TakenOver,
            takeover,
            taken,
        ),
        plain(
            "the target's takeover, its label lost",
            Answer::TakenOver,
            takeover,
            lost,
        ),
        plain(
            "a lost reply, then a refusal behind the takeover",
            Answer::TakenOverUnknown,
            takeover,
            taken,
        ),
        plain(
            "a lost reply behind the takeover, its label lost",
            Answer::TakenOverUnknown,
            takeover,
            lost,
        ),
        History {
            schema: 9,
            ..plain(
                "a lost reply behind a former-schema target's takeover",
                Answer::TakenOverUnknown,
                takeover,
                lost,
            )
        },
        twisted(
            Twist::TargetRestarts,
            plain(
                "the target took over, served and restarted",
                Answer::TakenOver,
                takeover,
                lost,
            ),
        ),
        History {
            schema: 9,
            ..plain(
                "a former-schema target behind its takeover",
                Answer::TakenOver,
                takeover,
                lost,
            )
        },
        History {
            schema: 9,
            ..plain(
                "a former-schema target behind a transfer",
                Answer::Commit,
                transfer,
                lost,
            )
        },
        History {
            schema: 10,
            ..plain(
                "a target of the first labelled schema behind a transfer",
                Answer::Commit,
                transfer,
                good,
            )
        },
        History {
            schema: 10,
            ..plain(
                "a target of the first labelled schema behind its takeover",
                Answer::TakenOverUnknown,
                takeover,
                taken,
            )
        },
        plain(
            "a handoff behind a supervisor's start",
            Answer::Commit,
            transfer,
            lost,
        ),
        plain(
            "a handoff whose target kept a takeover of unknown outcome",
            Answer::Commit,
            transfer,
            taken,
        ),
        plain("a refused transfer", Answer::Moved, stays, None),
        plain(
            "an unknown transfer that did not commit",
            unknown(false),
            stays,
            None,
        ),
        twisted(
            Twist::DiesWithdrawn,
            plain(
                "a process that dies at withdrawn",
                Answer::Commit,
                stays,
                None,
            ),
        ),
        twisted(
            Twist::AgentRestart,
            plain(
                "an agent restart behind the exit",
                Answer::Commit,
                transfer,
                good,
            ),
        ),
        twisted(
            Twist::NewGate,
            plain(
                "a gate built anew from its record",
                Answer::Commit,
                transfer,
                good,
            ),
        ),
        twisted(
            Twist::NewGate,
            plain(
                "a gate built anew behind the takeover",
                Answer::TakenOver,
                takeover,
                taken,
            ),
        ),
        twisted(
            Twist::Reopen,
            plain(
                "a reopen over the takeover's halt",
                Answer::TakenOver,
                takeover,
                taken,
            ),
        ),
        twisted(
            Twist::SuccessorExits,
            plain(
                "a successor that exits ahead of a seal",
                Answer::Commit,
                transfer,
                good,
            ),
        ),
        twisted(
            Twist::OtherOperation,
            plain("another operation", Answer::Commit, transfer, good),
        ),
        twisted(
            Twist::Resumes,
            plain("a resume", Answer::Commit, stays, None),
        ),
    ]
}

/// The entries of an owner that resumed in place: the first entry `published` holds, ahead of the withdrawal, and
/// the same entry with the status the owner's tracker gives a request that resumed for its cut.
fn resumed(published: &[VolumeEntry]) -> Vec<VolumeEntry> {
    use crate::failover::report::tests::authority;
    use crate::failover::report::{ExitTracker, Resume};
    let first = published[0];
    let asked = first.exit.expect("the first entry holds the request");
    assert_eq!(asked.status, ExitStatus::Draining);
    let (_, epoch) = first.tenure.expect("a serving tenure");
    let serving = authority(Serving::Serving, epoch.get(), None);
    let mut tracker = ExitTracker::new(first.shard, host(1));
    tracker.received(asked.operation, &serving);
    tracker.draining();
    tracker.resumed(Resume::Cut);
    let resumed = VolumeEntry {
        exit: tracker.last(),
        ..first
    };
    vec![first, resumed]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Releases {
    Every,
    Never,
    Present([usize; PERIODS_US.len()]),
}

/// What each history's runs read: its releases, whether every run halts `takeover` once, and whether every run
/// tickets `exit-restarting` once.
fn expected(history: &History) -> (Releases, bool, bool) {
    let overtaken = history.answer == Answer::TakenOver;
    let refused = [Answer::Moved, Answer::Unknown { commit: false }].contains(&history.answer);
    let labelled = history.label == Some(Ended::Takeover) && history.schema >= 10;
    let halts = labelled || (history.moved == Moved::Takeover && overtaken);
    let tickets = refused && history.twist == Twist::Plain;
    let good = history.moved == Moved::Transfer && history.label == Some(Ended::RoleChanged);
    let releases = match history.twist {
        Twist::OtherOperation | Twist::DiesWithdrawn | Twist::Resumes => Releases::Never,
        Twist::AgentRestart => Releases::Present([0, 1, 0, 0]),
        _ if history.moved == Moved::Transfer && history.schema == 9 => {
            Releases::Present([10, 10, 10, 10])
        }
        _ if history.moved == Moved::Takeover && history.schema == 9 && !overtaken => {
            Releases::Present([10, 10, 10, 10])
        }
        _ if good => Releases::Every,
        _ => Releases::Never,
    };
    (releases, halts, tickets)
}

#[test]
fn the_gate_releases_a_handoff_over_sealed_reports_only_where_the_transfer_moved_the_shard() {
    let ticket = row(&catalog(), "exit-restarting");
    // The tenures that publish the entries run here, since their fixture stands on the case's own thread alone.
    let histories: Vec<(History, Vec<VolumeEntry>)> = (histories().into_iter())
        .map(|history| {
            let entries = published(transfer_request, history.answer);
            let entries = match history.twist {
                Twist::Resumes => resumed(&entries),
                _ => entries,
            };
            (history, entries)
        })
        .collect();
    let runs = on_threads(histories.len(), |at| {
        let (history, entries) = &histories[at];
        swept_over(history, entries, &ticket)
    });
    assert_eq!(runs.into_iter().sum::<usize>(), 25 * 308);
}

/// Holds each run of `history` over the entries `published` to what [`expected`] reads for it, at every report period
/// and seal phase, and returns the count of the runs.
fn swept_over(history: &History, published: &[VolumeEntry], ticket: &serde_json::Value) -> usize {
    let mut runs = 0;
    let name = history.name;
    let (releases, halts, tickets) = expected(history);
    let mut released_in = [0; PERIODS_US.len()];
    for (at_period, period_us) in PERIODS_US.into_iter().enumerate() {
        let phases = period_us / TURN_US;
        for (each, lost) in [(false, false), (true, false), (false, true), (true, true)] {
            for phase in 0..phases {
                let at = (period_us, phase * TURN_US);
                let ran = swept(history, published, at, (each, lost), ticket);
                let tag = format!("{name} at {period_us} phase {phase} each {each} lost {lost}");
                let moved = history.moved == Moved::Transfer;
                let labelled = history.schema >= 10;
                assert!(
                    moved || !labelled || !ran.released,
                    "STOP: a history verifies in a labelled schema where the target's takeover moved the shard: {tag}: {ran:?}"
                );
                let released = match releases {
                    Releases::Every => true,
                    Releases::Never => false,
                    Releases::Present(_) => ran.present,
                };
                assert_eq!(ran.released, released, "{tag}: {ran:?}");
                assert_eq!(ran.takeover, usize::from(halts), "{tag}: {ran:?}");
                assert_eq!(ran.halts, ran.takeover, "{tag}: {ran:?}");
                assert_eq!(ran.tickets, usize::from(tickets), "{tag}: {ran:?}");
                released_in[at_period] += usize::from(ran.released);
                runs += 1;
            }
        }
    }
    if let Releases::Present(counts) = releases {
        assert_eq!(
            released_in, counts,
            "{name}: its releases of the 16, 52, 80 and 160 runs at each report period"
        );
    }
    runs
}
