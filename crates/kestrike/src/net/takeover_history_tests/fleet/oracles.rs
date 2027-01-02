//! The fleet oracles evaluate the store's version history, recovered tenures and settled requests. Each named
//! check returns `Fail` when the observations violate a rule, `Unrun` when the event that exercises the check never
//! happened, and `Pass` otherwise. `retained` also returns `Inconclusive`, and its doc states the order of its
//! verdicts.
//!
//! The dependency-fault oracles read a run's `DegradedLog`: the zone doubles' request logs of each control-plane
//! window, the store windows' per-actor request counts, and each reconciler tick's plan and requests. `degraded`
//! returns the first judgment that does not hold, and `None` both for a run whose judgments all hold and for a run
//! with no dependency fault. `plane_witnesses`, `store_outage_witnesses` and `store_latency_witnesses` return a
//! scenario's witnesses, each with whether the run reached it. `hosts::expected` returns a judgment of `degraded`
//! ahead of the witnesses and reads the first missing witness as `Unrun`.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::records::{Host, ShardRecord, VolumeId, VolumeRecord};
use crate::net::ownership::Shard;
use crate::oracle::Tenure;
use crate::storage::HostShare;

use super::super::cycles::Verdict;
use super::roster::Roster;

pub(crate) const TWO_OWNERS: &str = "two hosts own one attempt of a shard";
pub(crate) const TWIN_TENURE: &str = "two hosts activated one tenure";
pub(crate) const REACTIVATED: &str = "one tenure activated twice";
pub(crate) const UNAUTHORIZED: &str =
    "a tenure activated that no record version names for its host";
pub(crate) const NO_ACTIVATION: &str = "no tenure activated";

pub(crate) const GENERATION: &str = "a generation or an active volume changed with no volume lost";
pub(crate) const PROVISIONED: &str =
    "a volume record or a replacement receipt was written with no volume lost";
pub(crate) const FLIP_REQUEST: &str = "a recovery requested a flip with no volume lost";
pub(crate) const HOST_LOSS: &str =
    "a host loss changed a shard's generation or provisioned a volume";
pub(crate) const NO_CRASH: &str = "no crash episode ran";

pub(crate) const UNSERVED: &str =
    "a retained entry was not served its exact bytes at the recovered tenure";
pub(crate) const INCONCLUSIVE: &str = "the history oracle decided nothing";
pub(crate) const ACCOUNT: &str =
    "the history oracle's account of a swept tenure does not hold every object served";
pub(crate) const UNSWEPT: &str = "the retained-set sweep did not run";
pub(crate) const UNSERVED_RECOVERY: &str = "a shard's recoveries are not, in order, the tenures and hosts of its activations that read served";
pub(crate) const UNOPENED_LINE: &str =
    "a recovery line names a tenure that no activation of its shard reads fenced, opened or served";
pub(crate) const UNSOURCED: &str = "a recovery above a recorded drop of its shard has no one history row that its store versions number";
pub(crate) const UNACCOUNTED: &str =
    "a shard's unserved objects do not account for the sweeps of its recoveries";
pub(crate) const UNOPENED_SERVED: &str = "an incarnation that ended with no session returned a tenure that its shard's activation reads served";
pub(crate) const UNBORNE: &str = "an activation names an end of its bring-up that the report's histories and logs do not bear out";
/// A published cut's entries differ from the entries of its tenure at every point its pass can have walked
/// (`World::note_capture`): the cut leaves out an entry the history holds live then, or holds one it does not.
pub(crate) const OFF_WALK: &str = "a published cut's entries are not the entries live at its walk";

pub(crate) const SILENT: &str = "a shard neither serves with a standby nor reports a blocker";
pub(crate) const NO_RECONCILER: &str = "no reconciler runs to settle the fleet";
pub(crate) const LATE: &str = "a recovery passed the settle bound";
pub(crate) const WITHDRAWN: &str = "a tenure that no fault deposed stopped serving";
pub(crate) const SETTLE_ROWS: &str =
    "the settle rows of a run with no reconciler are not one for each shard of its shape";
pub(crate) const UNTIMED: &str = "a settle row of a run with no reconciler holds other rounds than its shard's recoveries after a crash";

pub(crate) const ROLES: &str = "a host's roles exceed the owners its recovery share divides over";
pub(crate) const READS: &str = "a host's recovery reads passed twice its share";
pub(crate) const UNCHARGED: &str = "no recovery charged its share";
pub(crate) const UNREFUSED: &str =
    "a recovery load met no share window whose limiter refused a charge";
const UNREADABLE: &str = "Unloadable(Unreadable)";
pub(crate) const NO_LOAD: &str = "no recovery load was judged against its limiter";

pub(crate) const STORE_REQUEST: &str =
    "an untouched shard's records took a store request other than its own record views";
pub(crate) const VIEW_WRITE: &str = "an untouched shard's serving duties wrote its records";
pub(crate) const VIEW_READS: &str = "an untouched shard's reads were other than one volume-record and one shard-record read a view period and one shard-record read more behind each new version of the volume record";
pub(crate) const DEPOSED_VIEWS: &str = "an untouched shard's deposed tenures made requests other than one record view each at most: one volume-record and one shard-record read, and one shard-record read more behind a version of the volume record new to the tenure";
pub(crate) const TENURE_MOVED: &str = "an untouched shard changed its tenure";
pub(crate) const STANDBY_READS: &str = "an untouched shard's standby made more than two record reads or a write in a view period of its wait";
pub(crate) const NO_WAIT: &str =
    "no untouched shard's standby read a record in a view period of its wait during a recovery";
pub(crate) const REFUSED: &str = "an untouched shard did not serve a request its object's bytes";
pub(crate) const NO_NEIGHBOUR: &str = "no request reached an untouched shard during a recovery";
pub(crate) const NO_WATCH: &str = "a request reached a shard that no watch covers";
pub(crate) const NO_OVERLAP: &str =
    "a request to an untouched shard was not served before the recovering session was active";

fn fail(rule: &'static str, at: impl std::fmt::Display) -> Verdict {
    Verdict::Fail(rule, at.to_string())
}

/// `histories` holds every committed version of each shard's record, oldest first. An activation at `(g, a)` is
/// authorized by a version filed under its shard that names that shard, generation `g`, attempt `a / 2` and its
/// host as owner.
/// This check covers one owner per attempt and per activated tenure. It does not show that the holder's own
/// acknowledged write preceded its activation.
pub(crate) fn one_owner(
    histories: &[(Shard, Vec<ShardRecord>)],
    activations: &[super::Activation],
) -> Verdict {
    for (shard, versions) in histories {
        let mut owners: BTreeMap<(u64, u32), BTreeSet<u64>> = BTreeMap::new();
        for record in versions {
            let attempt = (record.generation.get(), record.attempts);
            owners
                .entry(attempt)
                .or_default()
                .insert(record.owner.get());
        }
        if let Some((attempt, _)) = owners.iter().find(|(_, hosts)| hosts.len() > 1) {
            return fail(
                TWO_OWNERS,
                format!("shard {} attempt {attempt:?}", shard.get()),
            );
        }
    }
    let mut hosts: BTreeMap<(u32, u64, u64), u64> = BTreeMap::new();
    for (shard, tenure, host, _) in activations {
        let at = format!("shard {} tenure {tenure:?}", shard.get());
        let key = (shard.get(), tenure.g, tenure.a);
        if let Some(other) = hosts.insert(key, host.get()) {
            let rule = if other == host.get() {
                REACTIVATED
            } else {
                TWIN_TENURE
            };
            return fail(rule, at);
        }
        let versions = histories.iter().find(|(of, _)| of == shard);
        let named = versions.is_some_and(|(_, versions)| {
            versions.iter().any(|record| {
                record.shard == *shard
                    && record.generation.get() == tenure.g
                    && u64::from(record.attempts) * 2 == tenure.a
                    && record.owner == *host
            })
        });
        if !named {
            return fail(UNAUTHORIZED, at);
        }
    }
    let activated: BTreeSet<u32> = activations.iter().map(|(shard, ..)| shard.get()).collect();
    if histories
        .iter()
        .any(|(shard, _)| !activated.contains(&shard.get()))
    {
        return Verdict::Unrun(NO_ACTIVATION);
    }
    Verdict::Pass
}

/// Counts over the whole run, taken over the shards whose volume the injector did not mark lost: the store's
/// generation flips less the lost shards' generation-changing commits, the commits to any volume-record key after the
/// fleet was seeded less the volumes a lost shard's create step returned, the kept shards' replacement-receipt
/// commits, and the kept shards' flip requests of refused restarts and of tenures' authorities. The store's flip log
/// carries no shard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Volumes {
    pub(crate) flips: usize,
    pub(crate) volume_writes: usize,
    pub(crate) receipts: usize,
    pub(crate) flip_requests: usize,
    pub(crate) void_requests: usize,
}

/// The shards whose volume the injector marked lost, and the shards whose holder's host it lost.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Losses {
    pub(crate) volumes: Vec<u32>,
    pub(crate) hosts: Vec<(u32, Host)>,
}

impl Losses {
    pub(crate) fn host_of(&self, shard: u32) -> bool {
        self.hosts.iter().any(|(of, _)| *of == shard)
    }

    pub(crate) fn host_shards(&self) -> Vec<u32> {
        let mut shards: Vec<u32> = self.hosts.iter().map(|(shard, _)| *shard).collect();
        shards.dedup();
        shards
    }
}

/// Fleet oracle F2 over the shards whose volume the injector did not mark lost: `volumes` counts those shards'
/// flips, receipts and flip requests and the volume records no lost shard's create step returned. A generation or
/// active-volume change of a shard whose host was lost fails by [`HOST_LOSS`], and of any other shard by
/// [`GENERATION`].
pub(crate) fn keeps_volume(
    histories: &[(Shard, Vec<ShardRecord>)],
    volumes: Volumes,
    crashes: u32,
    losses: &Losses,
) -> Verdict {
    for (shard, versions) in histories {
        if losses.volumes.contains(&shard.get()) {
            continue;
        }
        let moved = versions.windows(2).any(|pair| {
            pair[0].generation != pair[1].generation || pair[0].active != pair[1].active
        });
        if moved {
            let rule = match losses.host_of(shard.get()) {
                true => HOST_LOSS,
                false => GENERATION,
            };
            return fail(rule, format!("shard {}", shard.get()));
        }
    }
    if volumes.flips > 0 {
        return fail(GENERATION, format!("{} flips", volumes.flips));
    }
    if volumes.volume_writes + volumes.receipts > 0 {
        let at = format!(
            "{} volume writes, {} receipts",
            volumes.volume_writes, volumes.receipts
        );
        return fail(PROVISIONED, at);
    }
    if volumes.flip_requests > 0 {
        return fail(FLIP_REQUEST, format!("{} requests", volumes.flip_requests));
    }
    if crashes == 0 {
        return Verdict::Unrun(NO_CRASH);
    }
    Verdict::Pass
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Retention {
    pub(crate) shard: Shard,
    pub(crate) activations: usize,
    /// Each tenure that reached its sweep has one entry, `None` for a skipped sweep. A sweep result counts the
    /// objects the sweep held eligible and the exact-byte matches among them.
    /// A cold sweep after a checkpoint drop can count an object the cold tenure served.
    pub(crate) sweeps: Vec<Option<(u32, u32)>>,
    pub(crate) judged: Judged,
}

/// The history oracle's judgment of one shard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Judged {
    Passed,
    /// The history shows a retained entry that no GET served. A skipped sweep alone produces this rule.
    Unserved(&'static str),
    /// Any other rule the history violated.
    Violated(&'static str),
    Undecided,
}

/// In order: `Fail` on the first shard with a sweep that ran short, a violated history rule, or an unserved entry on
/// a shard whose tenures all swept; `Unrun` when there is no shard, when a shard holds no sweep, or when a tenure
/// that owes a sweep ([`Retention::activations`]) did not sweep; `Inconclusive` when a history is undecided; `Pass`.
/// A tenure its host's crash dropped before its client session opened owes none, so a shard whose every other
/// tenure swept passes with it.
pub(crate) fn retained(shards: &[Retention]) -> Verdict {
    let skipped = |shard: &Retention| {
        shard.sweeps.is_empty()
            || shard.sweeps.iter().any(Option::is_none)
            || shard.sweeps.len() < shard.activations
    };
    for retention in shards {
        let shard = retention.shard.get();
        let mut sweeps = retention.sweeps.iter().flatten();
        if let Some((eligible, served)) = sweeps.find(|(eligible, served)| served < eligible) {
            let at = format!("shard {shard} served {served} of {eligible}");
            return fail(UNSERVED, at);
        }
        match retention.judged {
            Judged::Violated(rule) => return fail(rule, format!("shard {shard}")),
            Judged::Unserved(rule) if !skipped(retention) => {
                return fail(rule, format!("shard {shard}"));
            }
            Judged::Unserved(_) | Judged::Passed | Judged::Undecided => {}
        }
    }
    if shards.is_empty() || shards.iter().any(skipped) {
        return Verdict::Unrun(UNSWEPT);
    }
    if shards.iter().any(|shard| shard.judged == Judged::Undecided) {
        return Verdict::Inconclusive(INCONCLUSIVE);
    }
    Verdict::Pass
}

pub(crate) fn retained_set(report: &super::Report) -> Verdict {
    use super::restarting::Ending;
    let owed = |row: &super::ShardReport| {
        let shard = row.placement.shard;
        let entries = report.evidence.activations.iter();
        let entries = entries.filter(|(of, ..)| *of == shard);
        let kept = |(_, tenure, ..): &super::Activation| {
            !recorded_drop(report, shard, *tenure)
                && !super::lost::parked_over(report, (shard, *tenure))
        };
        let sweeps = |entry: &super::Activation| entry.3.owes_a_sweep() && kept(entry);
        let later = entries.clone();
        let owed = entries.enumerate().filter(|&(at, entry)| {
            let unread = entry.3 == super::BringUp::Unread && kept(entry);
            sweeps(entry) || unread && !later.clone().skip(at + 1).any(sweeps)
        });
        Retention {
            shard,
            activations: owed.count(),
            sweeps: row.recoveries.iter().map(|r| r.sweep).collect(),
            judged: row.judged,
        }
    };
    let rows: Vec<Retention> = report.shards.iter().map(owed).collect();
    let judged = retained(&rows);
    if matches!(judged, Verdict::Fail(..)) {
        return judged;
    }
    if let Some(failed) = misrowed(report) {
        return failed;
    }
    for row in &report.shards {
        if let Some(rule) = unbacked(report, row) {
            return fail(rule, format!("shard {}", row.placement.shard.get()));
        }
    }
    let entries = &report.evidence.activations;
    let mut unopened = (report.degraded.restarts.incarnations.iter())
        .filter(|of| matches!(of.ending, Ending::Unopened | Ending::Discarded))
        .filter_map(|of| Some((of.shard, super::owners::tenure_at(of.returned?))));
    let served = |named: &(u32, Tenure)| {
        let served = |entry: &super::Activation| {
            (entry.0.get(), entry.1) == *named && entry.3 == super::BringUp::Served
        };
        entries.iter().any(served)
    };
    if let Some((shard, tenure)) = unopened.find(served) {
        return fail(UNOPENED_SERVED, format!("shard {shard} tenure {tenure:?}"));
    }
    if let Some(at) = (0..entries.len()).find(|&at| !borne_out(report, at)) {
        let (shard, tenure, _, ended) = entries[at];
        let at = format!("shard {} tenure {tenure:?} {ended:?}", shard.get());
        return fail(UNBORNE, at);
    }
    judged
}

fn recorded_drop(report: &super::Report, shard: Shard, tenure: Tenure) -> bool {
    let mut drops = report.evidence.drops.iter();
    drops.any(|drop| (drop.shard, drop.tenure) == (shard, tenure))
}

fn unbacked(report: &super::Report, row: &super::ShardReport) -> Option<&'static str> {
    use super::BringUp;
    let shard = row.placement.shard;
    let own = || {
        let entries = report.evidence.activations.iter();
        entries.filter(|(of, ..)| *of == shard)
    };
    let served = own().filter(|(.., ended)| *ended == BringUp::Served);
    let served = served.map(|&(_, tenure, host, _)| (tenure, host));
    if !served.eq(row.recoveries.iter().map(|r| (r.tenure, r.host))) {
        return Some(UNSERVED_RECOVERY);
    }
    let opened = |named: &Tenure| {
        own().any(|(_, tenure, _, ended)| {
            use BringUp::{Fenced, Opened, Served};
            tenure == named && matches!(ended, Fenced | Opened | Served)
        })
    };
    let lines = report.duties.lines.iter();
    let mut lines = lines.filter(|(of, _)| *of == shard.get());
    if !lines.all(|(_, tenure)| opened(tenure)) {
        return Some(UNOPENED_LINE);
    }
    let behind_a_drop = |tenure: Tenure| {
        let mut drops = report.evidence.drops.iter();
        drops.any(|drop| drop.shard == shard && drop.tenure < tenure)
    };
    let history = super::hosts::paired(report, shard.get());
    if history.is_none() && row.recoveries.iter().any(|r| behind_a_drop(r.tenure)) {
        return Some(UNSOURCED);
    }
    let versions = history.map_or(&[][..], |(versions, _)| versions);
    let cold_behind_a_drop = |tenure: Tenure| {
        let loaded = super::first_naming(versions, tenure);
        behind_a_drop(tenure) && loaded.is_some_and(|version| version.checkpoint.is_none())
    };
    let accounted = row.recoveries.iter().all(|recovered| {
        let missed = (row.unserved.iter()).filter(|(of, _)| *of == recovered.tenure);
        let missed = missed.count() as u64;
        match recovered.sweep {
            None => missed == 0,
            Some((asked, _)) if cold_behind_a_drop(recovered.tenure) => asked == 0 && missed == 0,
            Some((asked, served)) => u64::from(served) + missed == u64::from(asked),
        }
    });
    let swept = |tenure: Tenure| row.recoveries.iter().any(|r| r.tenure == tenure);
    let listed = row.unserved.iter().all(|&(tenure, _)| swept(tenure));
    (!(accounted && listed)).then_some(UNACCOUNTED)
}

/// Whether `holds` accepts the volume record at store version `look` for the owner that a version of `versions`
/// naming `tenure` records.
fn held_at(
    evidence: &super::Evidence,
    versions: &[ShardRecord],
    tenure: Tenure,
    look: (VolumeId, u64),
    holds: impl Fn(&VolumeRecord, Host) -> bool,
) -> bool {
    use crate::failover::retire::Target;
    let names = |version: &&ShardRecord| {
        super::owners::tenure_at(Target::of(version)) == tenure && version.active == look.0
    };
    versions.iter().filter(names).any(|version| {
        let mut volumes = evidence.volume_histories.iter();
        let held = volumes.find(|(volume, _)| *volume == version.active);
        let held = held.and_then(|(_, records)| records.iter().find(|(at, _)| *at == look.1));
        held.is_some_and(|(_, record)| holds(record, version.owner))
    })
}

pub(crate) fn ended_at(
    evidence: &super::Evidence,
    versions: &[ShardRecord],
    tenure: Tenure,
    look: (VolumeId, u64),
) -> bool {
    use crate::failover::records::EventKind;
    held_at(evidence, versions, tenure, look, |record, owner| {
        let entry = record.latest_entry(owner);
        entry.is_some_and(|(_, entry)| entry.kind == EventKind::Ended)
    })
}

/// Whether the volume record at store version `look` holds the takeover fence's mark behind the ended entry of
/// `tenure`'s owner (`VolumeRecord::marked`): the entry a successor may preempt.
pub(crate) fn marked_at(
    evidence: &super::Evidence,
    versions: &[ShardRecord],
    tenure: Tenure,
    look: (VolumeId, u64),
) -> bool {
    held_at(evidence, versions, tenure, look, |record, owner| {
        record.marked(owner).is_some()
    })
}

pub(crate) fn fenced_at_each_look(
    evidence: &super::Evidence,
    versions: &[ShardRecord],
    (shard, tenure): (Shard, Tenure),
) -> bool {
    let own = |look: &&(Shard, Tenure, VolumeId, u64)| (look.0, look.1) == (shard, tenure);
    let mut looks = evidence
        .looks
        .iter()
        .filter(own)
        .map(|look| (look.2, look.3))
        .peekable();
    looks.peek().is_some() && looks.all(|look| ended_at(evidence, versions, tenure, look))
}

pub(crate) fn borne_out(report: &super::Report, at: usize) -> bool {
    use super::BringUp;
    let evidence = &report.evidence;
    let (shard, tenure, host, ended) = evidence.activations[at];
    let mut rows = report.shards.iter();
    let Some(row) = rows.find(|row| row.placement.shard == shard) else {
        return false;
    };
    if recorded_drop(report, shard, tenure) && ended != BringUp::Refused {
        return false;
    }
    let last = !(evidence.activations[at + 1..].iter()).any(|(of, ..)| *of == shard);
    let faulted = evidence.losses.host_of(shard.get())
        || report.volumes.lost.contains(&shard.get())
        || report.volumes.stalled.contains(&shard.get());
    let history = super::hosts::paired(report, shard.get());
    let versions = history.map_or(&[][..], |(versions, _)| versions);
    let named = (versions.iter()).position(|version| {
        super::owners::tenure_at(crate::failover::retire::Target::of(version)) == tenure
    });
    let succeeded = named.is_some_and(|named| versions[named..].iter().any(|v| v.owner != host));
    match ended {
        BringUp::Rising | BringUp::Opened => last || faulted || succeeded,
        BringUp::Crashed => evidence.losses.hosts.contains(&(shard.get(), host)),
        BringUp::Deposed => succeeded,
        BringUp::Fenced => fenced_at_each_look(evidence, versions, (shard, tenure)),
        BringUp::Refused => !row.blockers.is_empty(),
        BringUp::Unread => row.blockers.iter().any(|of| of == UNREADABLE),
        BringUp::Unlabeled => {
            let of = |version: &&ShardRecord| {
                super::owners::tenure_at(crate::failover::retire::Target::of(version)) == tenure
            };
            !row.blockers.is_empty() && versions.iter().filter(of).all(|v| v.label.is_none())
        }
        BringUp::Served => true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settle {
    pub(crate) shard: Shard,
    /// Whether, when the run ends, a tenure at the record's `(g, E)` holds the shard with its authority `Serving`
    /// inside its Report window, its owner `Live`, its client session active and the client's route bound to it.
    pub(crate) serving: bool,
    pub(crate) standby: bool,
    /// The blockers the shard's last recovery reported.
    pub(crate) blockers: usize,
    /// The tenures that opened a client session and that the fleet's own close ended with an authority other than
    /// `Serving`. A tenure whose serving duties named an exit, torn down through `serve::teardown` or dropped in
    /// its slot, is judged by that exit (`hosts::unscripted_exit`, the first rule of `Report::credit`) and is
    /// counted in no shard's withdrawals.
    pub(crate) withdrawals: usize,
    pub(crate) rounds: Vec<u64>,
}

fn withdrawn(settle: &Settle) -> Option<Verdict> {
    let at = || {
        format!(
            "shard {} {} tenures",
            settle.shard.get(),
            settle.withdrawals
        )
    };
    (settle.withdrawals > 0).then(|| fail(WITHDRAWN, at()))
}

pub(crate) fn unsettled(shards: &[Settle]) -> Verdict {
    let failed = shards.iter().find_map(withdrawn);
    failed.unwrap_or(Verdict::Unrun(NO_RECONCILER))
}

pub(crate) fn settles(shards: &[Settle], bound: u64, crashes: u32) -> Verdict {
    for settle in shards {
        if let Some(failed) = withdrawn(settle) {
            return failed;
        }
        if !(settle.serving && settle.standby) && settle.blockers == 0 {
            return fail(SILENT, format!("shard {}", settle.shard.get()));
        }
        if let Some(rounds) = settle.rounds.iter().find(|&&rounds| rounds > bound) {
            let at = format!("shard {} took {rounds} rounds", settle.shard.get());
            return fail(LATE, at);
        }
    }
    if crashes == 0 {
        return Verdict::Unrun(NO_CRASH);
    }
    Verdict::Pass
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostUse {
    pub(crate) host: Host,
    pub(crate) roles: u32,
    pub(crate) shares: Vec<HostShare>,
    /// The sum, over the shards with a load on the host, of each shard's largest load there. A load counts the larger
    /// of its storage's peak window bytes and the read bytes its device double accepted from the attach on, over
    /// every share window of the load.
    pub(crate) peak_bytes: u64,
    pub(crate) pass_bytes: u64,
}

/// Judges each host's recovery share. `ROLES` fails a host whose load attached under fewer owners than the host's
/// roles, `READS` fails a host whose [`HostUse::peak_bytes`] passed twice a share's `bytes`, and a run whose hosts
/// all sum to zero is `Unrun`. `READS` compares `peak_bytes`, the sum of each shard's largest load on the host, with
/// twice the bytes of one share interval, and judges no single window. A shard that loads twice on the host adds
/// only its larger load. `READS` passes a limiter that admits every charge while that sum stays within twice the
/// share, and it fails a correct run whose sum on one host is above twice `Shape::share_bytes`. The doc of `Shape`
/// gives the sum under `Config::limited`. `READS` also fails a host whose [`HostUse::pass_bytes`] passed twice a
/// share's `bytes`.
pub(crate) fn within_share(hosts: &[HostUse]) -> Verdict {
    for HostUse {
        host,
        roles,
        shares,
        peak_bytes,
        pass_bytes,
    } in hosts
    {
        if let Some(share) = shares.iter().find(|share| share.owners < *roles) {
            let at = format!("host {} roles {roles} owners {}", host.get(), share.owners);
            return fail(ROLES, at);
        }
        if let Some(share) = shares
            .iter()
            .find(|share| *peak_bytes > share.bytes.saturating_mul(2))
        {
            let at = format!("host {} read {peak_bytes} of {}", host.get(), share.bytes);
            return fail(READS, at);
        }
        if let Some(share) = shares
            .iter()
            .find(|share| *pass_bytes > share.bytes.saturating_mul(2))
        {
            let at = format!(
                "host {} pass read {pass_bytes} of {}",
                host.get(),
                share.bytes
            );
            return fail(READS, at);
        }
    }
    if hosts.iter().all(|host| host.peak_bytes == 0) {
        return Verdict::Unrun(UNCHARGED);
    }
    Verdict::Pass
}

/// Judges recovery loads that a scenario sizes above their owner's part of the host share: each reports a share
/// window in which its limiter refused a charge. A load whose limiter admitted every charge fails by `UNREFUSED`,
/// and an empty list is `Unrun`.
pub(crate) fn meets_limiter(loads: &[super::Recovered]) -> Verdict {
    if let Some(load) = loads.iter().find(|load| load.saturated == 0) {
        let (host, share) = (load.host.get(), load.share);
        let at = format!("host {host} share {} over {}", share.bytes, share.owners);
        return fail(UNREFUSED, at);
    }
    if loads.is_empty() {
        return Verdict::Unrun(NO_LOAD);
    }
    Verdict::Pass
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Watched {
    pub(crate) shard: Shard,
    /// Whether the shard's records took a store request since another shard's crash that `Fleet::hosts_requests`
    /// counts: one other than its own serving duties', its standby's waits, a reconciler's, an enrollment's and a
    /// host's record sync at its boot, at its resume or after a reconciler's step. `moved` is whether its record's
    /// `(g, E)` and owner or its client's route differ from their values at that crash or its authority stopped
    /// serving. Both are sampled once that shard's recovery ended and its GETs drained, and after a crash of standbys
    /// alone once the repair has also settled (`hosts::Ends::Repair`).
    pub(crate) requested: bool,
    pub(crate) moved: bool,
    /// What the shard's own serving duties did on its records over the same interval.
    pub(crate) views: Views,
    /// The view periods of the shard's standby wait over the same interval, the most reads one of them made, and the
    /// writes they made together; `None` in a run with no hosts.
    pub(crate) waits: Option<Waits>,
}

/// A standby wait's view periods over an interval, judged period by period: their count, the most reads one period
/// made, and the writes of all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Waits {
    pub(crate) periods: u64,
    pub(crate) most_reads: u64,
    pub(crate) writes: u64,
}

impl Waits {
    /// The summary of the periods `waits` lists as their reads and writes.
    pub(crate) fn of(waits: &[(u64, u64)]) -> Self {
        Self {
            periods: waits.len() as u64,
            most_reads: waits.iter().map(|&(reads, _)| reads).max().unwrap_or(0),
            writes: waits.iter().map(|&(_, writes)| writes).sum(),
        }
    }
}

/// What a shard's serving duties did on its records over `rounds` fleet rounds. `volume`, `shard` and `other` hold
/// the reads of its volume record, of its shard record and of any other of its records. `writes` holds the duties'
/// writes of its shard record, its volume record, its replacement receipt and its coverage pages, less the drops;
/// [`untouched`] fails a watch that holds one by [`VIEW_WRITE`]. `drops` holds the volume-record writes that are
/// drops of ended pairs, classed by the content of each write and not by the job that submits it: an exact write
/// that names a committed version and writes it with one recorded pair or more removed, each pinning an `Ended`
/// entry of it, and nothing else changed. A drop counts whether it commits or loses its version to a later write.
/// `faulted` counts the rounds of the interval in which a store outage or latency reaching the duties' actor, or in
/// a run with hosts a store outage of the duties' holder host, or that window's first recovery window, was in
/// force, and `splits` the windows that reached them: such a window holds the views back. `moved` counts the
/// volume-record reads that returned a version above every version the tenure's host read or committed through its
/// duties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Views {
    pub(crate) volume: u64,
    pub(crate) shard: u64,
    pub(crate) other: u64,
    pub(crate) writes: u64,
    pub(crate) drops: u64,
    pub(crate) moved: u64,
    pub(crate) rounds: u64,
    pub(crate) faulted: u64,
    pub(crate) splits: u64,
    pub(crate) deposed: DeposedViews,
}

/// What the serving duties of a shard's deposed tenures did on its records over the interval of its [`Views`].
/// `tenures` counts the deposed tenures whose duties ran when the interval began. The other fields count as those of
/// [`Views`] do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DeposedViews {
    pub(crate) tenures: u64,
    pub(crate) volume: u64,
    pub(crate) shard: u64,
    pub(crate) other: u64,
    pub(crate) writes: u64,
    pub(crate) moved: u64,
}

impl DeposedViews {
    /// Whether each deposed tenure made at most one record view: one read of the volume record, one of the shard
    /// record, and one more of the shard record where the volume record's version was new to the tenure.
    pub(crate) fn exact(&self) -> bool {
        self.writes == 0
            && self.other == 0
            && self.volume <= self.tenures
            && self.shard.checked_sub(self.volume) == Some(self.moved)
    }
}

impl Views {
    /// The most record views the duties submit over the interval: one each view period begun in it. The sample and
    /// the watch each come before the duty turns of their round, so the interval holds the duty turns of `rounds`
    /// rounds of a tenure stepped once a round, and views at least [`VIEW_ROUNDS`] rounds apart number at most
    /// `ceil(rounds / VIEW_ROUNDS)` there.
    pub(crate) fn bound(&self) -> u64 {
        self.rounds.div_ceil(VIEW_ROUNDS)
    }

    /// The fewest record views the duties submit over the interval: one each whole view period of its rounds outside
    /// the faulted ones, less one for each window that split them. A tenure stepped once a round submits a view every
    /// [`VIEW_ROUNDS`] duty turns, so `rounds` turns hold at least `floor(rounds / VIEW_ROUNDS)` of them; the rounds a
    /// store window reached are excused, and each window cuts the rest into one more span whose partial period holds
    /// no view.
    pub(crate) fn due(&self) -> u64 {
        let clean = self.rounds.saturating_sub(self.faulted) / VIEW_ROUNDS;
        clean.saturating_sub(self.splits)
    }

    /// `Views::exact` checks whether per-key read totals agree with the interval's record views.
    pub(crate) fn exact(&self) -> bool {
        let views = self.due()..=self.bound();
        self.other == 0
            && views.contains(&self.volume)
            && self.shard.checked_sub(self.volume) == Some(self.moved)
    }
}

/// The fleet rounds of the duties' view period.
pub(crate) const VIEW_ROUNDS: u64 = super::DUTY_VIEW_US / super::super::ROUND_US;

/// `requests` holds each GET sent to a serving shard during another shard's recovery and whether the client
/// received the object's exact bytes on a route that admitted every frame. `overlapped` counts those served
/// between the crash and the recovering tenure's active session or blocker.
pub(crate) fn untouched(
    watched: &[Watched],
    requests: &[(Shard, bool)],
    overlapped: usize,
) -> Verdict {
    if let Some((shard, _)) = requests.iter().find(|(_, served)| !served) {
        return fail(REFUSED, format!("shard {}", shard.get()));
    }
    for watch in watched {
        if watch.requested {
            return fail(STORE_REQUEST, format!("shard {}", watch.shard.get()));
        }
        let views = watch.views;
        if views.writes > 0 {
            let at = format!("shard {} {} writes", watch.shard.get(), views.writes);
            return fail(VIEW_WRITE, at);
        }
        if !views.exact() {
            let (shard, rounds) = (watch.shard.get(), views.rounds);
            let (volume, record, other) = (views.volume, views.shard, views.other);
            let at = format!(
                "shard {shard} reads volume {volume} shard {record} other {other} over {rounds} rounds"
            );
            return fail(VIEW_READS, at);
        }
        let deposed = views.deposed;
        if !deposed.exact() {
            let (shard, tenures) = (watch.shard.get(), deposed.tenures);
            let (volume, record) = (deposed.volume, deposed.shard);
            let (other, writes, moved) = (deposed.other, deposed.writes, deposed.moved);
            let at = format!(
                "shard {shard} deposed tenures {tenures} reads volume {volume} shard {record} moved {moved} other {other} writes {writes}"
            );
            return fail(DEPOSED_VIEWS, at);
        }
        if watch.moved {
            return fail(TENURE_MOVED, format!("shard {}", watch.shard.get()));
        }
        if let Some(waits) = watch.waits
            && (waits.most_reads > 2 || waits.writes > 0)
        {
            let (reads, writes) = (waits.most_reads, waits.writes);
            let at = format!("shard {} reads {reads} writes {writes}", watch.shard.get());
            return fail(STANDBY_READS, at);
        }
    }
    if requests.is_empty() {
        return Verdict::Unrun(NO_NEIGHBOUR);
    }
    // A run with hosts needs one view period of a watched standby's wait with a read to judge the standby's bound.
    // A period inside a store outage of the standby's host counts no read: the outage answers before the counting
    // store sees the request.
    let hosted = watched.iter().any(|watch| watch.waits.is_some());
    let waited =
        (watched.iter()).any(|watch| watch.waits.is_some_and(|waits| waits.most_reads > 0));
    if hosted && !waited {
        return Verdict::Unrun(NO_WAIT);
    }
    let covered = |shard: &Shard| watched.iter().any(|watch| watch.shard == *shard);
    if !requests.iter().all(|(shard, _)| covered(shard)) {
        return Verdict::Unrun(NO_WATCH);
    }
    if overlapped < requests.len() {
        return Verdict::Unrun(NO_OVERLAP);
    }
    Verdict::Pass
}

pub(crate) const OVER_CAP: &str = "a zone's census lists more shards than its cap";
pub(crate) const UNCOVERED: &str = "a shard record names a designated standby with no census entry";
pub(crate) const NO_RESERVATION: &str = "witness reservations missing";
pub(crate) const NO_COVERAGE: &str = "witness boot-coverage missing";

/// Fleet oracle F4 over every committed census version's entry count in every zone, each zone's `cap`, and the
/// reconcilers' log: the first shard record found naming a standby with no census entry after a commit, and the
/// reservations made. A run reads `Unrun` unless, in each of its `zones` zones, the census once covered every live
/// named standby.
pub(crate) fn census(
    versions: &[usize],
    (cap, zones): (usize, u16),
    log: &super::reconcile::ReconLog,
) -> Verdict {
    if let Some((at, len)) = versions.iter().enumerate().find(|(_, len)| **len > cap) {
        return fail(OVER_CAP, format!("version {} lists {len} of {cap}", at + 1));
    }
    if let Some((shard, round)) = log.uncovered {
        return fail(UNCOVERED, format!("shard {shard} at round {round}"));
    }
    if log.reservations == 0 {
        return Verdict::Unrun(NO_RESERVATION);
    }
    if (1..=zones).any(|zone| !log.covered.contains(&zone)) {
        return Verdict::Unrun(NO_COVERAGE);
    }
    Verdict::Pass
}

/// One shard's state when the run ended: whether it serves with a standby, and the blocker it carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) shard: Shard,
    pub(crate) served: bool,
    pub(crate) blocker: Option<crate::failover::zone_loop::status::Blocker>,
}

impl Settled {
    pub(crate) fn settled(&self) -> bool {
        use crate::failover::zone_loop::status::Blocker;
        let unlisted = |blocker| blocker == Blocker::LossUnconfirmed;
        match self.served {
            true => self.blocker.is_none_or(|b| serves_on(b) || unlisted(b)),
            false => self.blocker.is_some(),
        }
    }
}

/// `VolumeImpaired` is the one blocker a serving shard carries: the reconciler retained the impaired volume, and
/// the tenure on it serves on.
fn serves_on(blocker: crate::failover::zone_loop::status::Blocker) -> bool {
    blocker == crate::failover::zone_loop::status::Blocker::VolumeImpaired
}

/// The volume-side blockers a later restart's or takeover's hold leaves carried, `VolumeImpaired` and
/// `CorrelatedHold`.
fn standing(blocker: crate::failover::zone_loop::status::Blocker) -> bool {
    use crate::failover::zone_loop::status::Blocker;
    matches!(blocker, Blocker::VolumeImpaired | Blocker::CorrelatedHold)
}

/// The volume-side faults in force when a run ends, by shard, read apart from the volume log: the impairments and
/// the releases of the script the run's configuration declares, each impairment at the round its firing is bound
/// to, and each shard's replacement receipt as the store holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EndFaults {
    /// The shards whose volume the script's impairments leave impaired when the run ends ([`impaired_at`]).
    pub(crate) impaired: BTreeSet<u32>,
    /// The shards whose replacement receipt reads held and unreleased when the run ends, and whose hold the script
    /// never releases: a correlated hold stands from the latch of its receipt to the operator's release.
    pub(crate) held: BTreeSet<u32>,
    pub(crate) plane_down: BTreeSet<u32>,
}

impl EndFaults {
    /// The faults in force at the end of `report`'s run. The script is the one the report's configuration declares,
    /// drawn anew under `Scenario::Cycles` ([`episodes`]); an episode's cell reads as the shard that the report's
    /// shard row of that cell places (`Report::shards`), whatever the place of the shard's history row. No round the report states as its end is read ([`impaired_at`]).
    /// A cell names its row's shard when `hosts::history_at` returns the row's history.
    ///
    /// An impairment counts at the round its firing is bound to ([`bound_firing`]), and a cell with an impairment
    /// whose firing is unbound reads as not impaired ([`impaired_at`]).
    ///
    /// A hold stands on a cell whose receipt names the cell's own shard and reads held and unreleased
    /// (`Evidence::receipts`), and whose hold no episode of the script releases (`Action::Release`). The operator's
    /// release is the script's, so a receipt that reads held on a cell the script releases states no hold, whatever
    /// the volume log holds of the release.
    pub(crate) fn of(report: &super::Report) -> Self {
        use super::faults::Action;
        let script = episodes(&report.config);
        let triggers: Vec<_> = script.iter().map(|episode| episode.trigger).collect();
        let mut impairments: Vec<(usize, Option<u64>, Option<u64>)> = Vec::new();
        let mut outages: Vec<(usize, Option<u64>, Option<u64>)> = Vec::new();
        let unhealed = report.config.planted(super::Plant::Unhealed);
        let mut released = BTreeSet::new();
        for (at, episode) in script.iter().enumerate() {
            match episode.action {
                Action::Impair(cell) => {
                    let fired = bound_firing(report, &triggers, at);
                    impairments.push((cell, fired, episode.heal));
                }
                Action::PlaneOutage(zone) => {
                    let fired = bound_firing(report, &triggers, at);
                    let heal = episode.heal.filter(|_| !unhealed);
                    outages.push((usize::from(zone), fired, heal));
                }
                Action::Release(cell) => drop(released.insert(cell)),
                _ => {}
            }
        }
        let evidence = &report.evidence;
        let shard = |cell: usize| {
            super::hosts::history_at(report, cell)?;
            Some(report.shards.get(cell)?.placement.shard.get())
        };
        let impaired = impaired_at(&impairments).into_iter();
        let receipts = evidence.receipts.iter().enumerate();
        let held = receipts.filter_map(|(cell, receipt)| {
            let (receipt, shard) = (receipt.as_ref()?, shard(cell)?);
            let own = receipt.request.shard.get() == shard;
            let held = own && receipt.held && !receipt.released;
            (held && !released.contains(&cell)).then_some(shard)
        });
        let scripted = impaired_at(&outages);
        let logged = |zone: u16| {
            let mut planes = report.degraded.planes.iter();
            planes.any(|plane| plane.zone == zone && plane.healed.is_none())
        };
        let down = |zone: u16| scripted.contains(&usize::from(zone)) && logged(zone);
        let cells = report.shards.iter().enumerate();
        let plane_down = cells.filter(|(_, row)| down(row.placement.zone.0));
        Self {
            impaired: impaired.filter_map(shard).collect(),
            held: held.collect(),
            plane_down: plane_down.filter_map(|(cell, _)| shard(cell)).collect(),
        }
    }
}

/// The round episode `episode` fired at, where three records agree on it: the hosts' log (`HostLog::fired`), the
/// driver's log of firings, which holds its rows in round order, and the episode's trigger, of `triggers`
/// ([`fired_by_trigger`]). A trigger timed by a round reads that round at or before the firing: a drawn span's
/// boundary sampled late fires the span's episodes that many rounds after the rounds they name
/// (`Fleet::bounded`). `None` for an episode the hosts' log holds no round for, and for a round one of the three
/// does not bear out.
fn bound_firing(
    report: &super::Report,
    triggers: &[super::faults::Trigger],
    episode: usize,
) -> Option<u64> {
    let fired = report.hosts.fired.get(episode).copied().flatten()?;
    fired_by_trigger(report, triggers, episode, fired).then_some(fired)
}

/// The cells whose volume a script's impairments leave impaired when a run ends. Each impairment is its cell, the
/// round its firing is bound to and its heal's rounds, in script order. An impairment lists its cell's volume
/// `impaired` at its firing, and its heal lists the volume `ok` that many rounds later. Every heal of a fired
/// impairment counts: a run's settle phase starts only once every episode fired and every heal ran
/// (`Fleet::settle_starts`), and F5 passes no run without a settle phase, so the round a report states as its end
/// is not read. A zone double holds one listing of a volume, so the last of a cell's firings and heals decides,
/// in the driver's order: by round, then by script order, a firing ahead of its own heal.
///
/// A cell with an impairment whose firing is bound to no round reads as not impaired, whatever its other
/// impairments state: that impairment's place among the cell's firings and heals is not known, and a run that
/// reaches its settle phase has fired every episode.
pub(crate) fn impaired_at(impairments: &[(usize, Option<u64>, Option<u64>)]) -> BTreeSet<usize> {
    let mut changes: Vec<(u64, usize, bool, usize)> = Vec::new();
    let mut unbound = BTreeSet::new();
    for (at, &(cell, fired, heal)) in impairments.iter().enumerate() {
        let Some(fired) = fired else {
            unbound.insert(cell);
            continue;
        };
        changes.push((fired, at, false, cell));
        if let Some(heal) = heal {
            changes.push((fired.saturating_add(heal), at, true, cell));
        }
    }
    changes.sort_unstable();
    let mut impaired = BTreeSet::new();
    for (_, _, healed, cell) in changes {
        match healed {
            true => impaired.remove(&cell),
            false => impaired.insert(cell),
        };
    }
    impaired.retain(|cell| !unbound.contains(cell));
    impaired
}

/// Whether the fault behind `shard`'s volume-side blocker is in force when the run ends. Two records state it, and
/// the fault reads in force only where both do: the volume log, the injector's and the operator's own record of
/// what they did, and `faults`, what the run's script and its store hold apart from that log ([`EndFaults`]).
/// `VolumeImpaired` holds while a span of the shard's volume listed impaired is open ([`VolumeLog::impaired`]) and
/// the script's impairments leave that volume impaired. `CorrelatedHold` holds while the losses of the shard's
/// volume outnumber the operator's releases that cleared its held receipt ([`VolumeLog::lost`],
/// [`VolumeLog::cleared`]) and the shard's receipt reads held and unreleased. Every other blocker reads `false`.
///
/// Four readings follow. A span the log left open on a volume whose impairment the script heals reads `false`,
/// whatever round the report states as its end, as does a loss with no release whose receipt no decide call or
/// create step latched held. So does a receipt that reads held on a cell whose hold the script releases, and an
/// impairment whose firing round the driver's log of firings or its trigger does not bear out. A lost volume lists in state
/// `error`, which the loop reads impaired until its loss run completes; the script impaired nothing there, so
/// `VolumeImpaired` on a lost volume reads `false`. A volume the operator retired enters `lost` as a lost one does,
/// and reads as held only while its shard's receipt does.
///
/// [`VolumeLog::impaired`]: super::volumes::VolumeLog::impaired
/// [`VolumeLog::lost`]: super::volumes::VolumeLog::lost
/// [`VolumeLog::cleared`]: super::volumes::VolumeLog::cleared
fn in_force(
    (volumes, faults): (&super::volumes::VolumeLog, &EndFaults),
    shard: u32,
    blocker: crate::failover::zone_loop::status::Blocker,
) -> bool {
    use crate::failover::zone_loop::status::Blocker;
    let of_shard = |shards: &[u32]| shards.iter().filter(|&&of| of == shard).count();
    match blocker {
        Blocker::VolumeImpaired => {
            let mut spans = volumes.impaired.iter();
            let open = spans.any(|&(of, _, healed)| of == shard && healed.is_none());
            open && faults.impaired.contains(&shard)
        }
        Blocker::CorrelatedHold => {
            let unreleased = of_shard(&volumes.lost) > of_shard(&volumes.cleared);
            unreleased && faults.held.contains(&shard)
        }
        _ => false,
    }
}

pub(crate) const UNSETTLED: &str = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
pub(crate) const UNBACKED: &str = "a blocker was recorded with no typed refusal behind it";
pub(crate) const STALE_BLOCKER: &str =
    "a shard that serves with an enrolled standby carries a blocker";
pub(crate) const NO_SETTLE: &str = "witness settle-started missing";
pub(crate) const UNEXCUSED: &str =
    "a shard ended unserved under a volume blocker whose fault was not in force at the run's end";

/// Fleet oracle F5. Every shard ends served with a standby or carrying a blocker, never both except a served
/// shard's `VolumeImpaired`, or its `LossUnconfirmed` while `faults` names it in [`EndFaults::plane_down`], and
/// the last round in which every shard met that end state came within
/// [`REPAIR_SETTLE_ROUNDS`](super::reconcile::REPAIR_SETTLE_ROUNDS) of the settle phase's start, a bound that is a
/// hypothesis. Every blocker the log entered follows a refusal of its shard that `reconcile::backs` matches. An
/// unserved shard's final blocker is the last one its log entered, or, for `VolumeImpaired` and `CorrelatedHold`,
/// the last of those two its log entered, since a later hold leaves either carried. Either of those two excuses
/// its unserved shard only while the fault behind it is in force when the run ends, which the two records of
/// `faults` both state ([`in_force`]), the volume log and the script's impairments with the shards' receipts: a
/// shard that ends unserved under one whose impairment healed, whose hold the operator released or whose receipt
/// never latched a hold fails [`UNEXCUSED`]. A run whose settle phase never started reads `Unrun`.
///
/// Each logged blocker names a distinct earlier refusal for the same shard.
/// `reconcile::backs` matches the blocker to that refusal.
pub(crate) fn settled(
    shards: &[Settled],
    log: &super::reconcile::ReconLog,
    faults: (&super::volumes::VolumeLog, &EndFaults),
) -> Verdict {
    use crate::failover::zone_loop::status::Blocker;
    let bound = super::reconcile::REPAIR_SETTLE_ROUNDS;
    let Some(phase) = log.settle else {
        return Verdict::Unrun(NO_SETTLE);
    };
    let unlisted = |s: &Settled, b| {
        b == Blocker::LossUnconfirmed && faults.1.plane_down.contains(&s.shard.get())
    };
    let carried = |s: &Settled, b| serves_on(b) || unlisted(s, b);
    if let Some(stale) =
        (shards.iter()).find(|s| s.served && s.blocker.is_some_and(|b| !carried(s, b)))
    {
        let at = format!("shard {} {:?}", stale.shard.get(), stale.blocker);
        return fail(STALE_BLOCKER, at);
    }
    for (entry, (seq, shard, blocker, refusal)) in log.blockers.iter().enumerate() {
        let named = (log.refusals.iter()).find(|(at, _, _)| Some(*at) == *refusal);
        let backed = named.is_some_and(|(at, of, refused)| {
            at < seq && of == shard && super::reconcile::backs(*blocker, refused)
        });
        let shared = (log.blockers[..entry].iter()).any(|(.., earlier)| earlier == refusal);
        if !backed || shared {
            return fail(UNBACKED, format!("shard {shard} {blocker:?}"));
        }
    }
    for settled in shards.iter().filter(|s| !s.served && s.blocker.is_some()) {
        let shard = settled.shard.get();
        let kept = settled.blocker.is_some_and(standing);
        let entered = (log.blockers.iter())
            .rev()
            .filter(|(_, of, ..)| *of == shard);
        let last = entered
            .map(|(_, _, blocker, _)| *blocker)
            .find(|&b| !kept || standing(b));
        if last != settled.blocker {
            let at = format!("shard {shard} {:?}", settled.blocker);
            return fail(UNBACKED, at);
        }
        if let Some(blocker) = settled
            .blocker
            .filter(|&b| kept && !in_force(faults, shard, b))
        {
            return fail(UNEXCUSED, format!("shard {shard} {blocker:?}"));
        }
    }
    if let Some(shard) = shards.iter().find(|s| !s.served && s.blocker.is_none()) {
        return fail(UNSETTLED, format!("shard {}", shard.shard.get()));
    }
    match phase.turns {
        Some(turns) if turns <= bound => {}
        Some(turns) => {
            return fail(
                UNSETTLED,
                format!("every shard settled after {turns} rounds"),
            );
        }
        None => {
            return fail(
                UNSETTLED,
                format!("every shard settled only past {bound} rounds"),
            );
        }
    }
    Verdict::Pass
}

pub(crate) const FENCE_ORDER: &str =
    "a tenure admitted an operation before its last coverage fence commit";
pub(crate) const NO_ADMISSION: &str = "no tenure admitted an operation";

/// The kind of a tenure's first admitted operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admitted {
    /// A GET the tenure answered with its object's bytes.
    Hit,
    /// A FILL the tenure published.
    Fill,
    /// An INVALIDATE the tenure acknowledged.
    Invalidate,
}

/// A tenure's first admitted operation, with the commit count of each coverage page of its shard read when the
/// fleet submitted the operation to the tenure, which is at or before its admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Admission {
    pub(crate) shard: Shard,
    pub(crate) tenure: Tenure,
    pub(crate) admitted: Admitted,
    pub(crate) pages: Vec<usize>,
}

/// A shard with, for each of its coverage pages, the fence of every committed version, oldest first.
pub(crate) type PageFences = (Shard, Vec<Vec<u64>>);

/// The position, counted from one, of `tenure`'s fence commit on each page of `pages`: the first version that carries
/// the tenure's session. `None` for a page no version of which carries it. A fence write that committed with an
/// unknown reply and its confirming write both carry the session, and the first one is taken; the fleet's zone
/// scenarios arm no store fault, so each page holds one fence write per tenure.
pub(crate) fn fence_commits(pages: &[Vec<u64>], tenure: Tenure) -> Vec<Option<usize>> {
    let session = super::degraded::fence_of(tenure);
    let commit = |versions: &Vec<u64>| {
        let first = versions.iter().position(|&fence| fence == session);
        first.map(|at| at + 1)
    };
    pages.iter().map(commit).collect()
}

/// The fence-before-admission check (acknowledged coverage precedes a successor tenure's admission): for each
/// admission, every coverage page of the shard holds the tenure's fence commit at a position within the page's
/// commit count at the operation's submission, so the tenure's last fence commit precedes the admission of its first
/// hit, acknowledged FILL or acknowledged INVALIDATE. A run with no admission reads `Unrun`.
pub(crate) fn fenced_before_admission(fences: &[PageFences], admissions: &[Admission]) -> Verdict {
    for admission in admissions {
        let at = format!(
            "shard {} tenure {:?} {:?}",
            admission.shard.get(),
            admission.tenure,
            admission.admitted
        );
        let Some((_, pages)) = fences.iter().find(|(shard, _)| *shard == admission.shard) else {
            return fail(FENCE_ORDER, at);
        };
        let commits = fence_commits(pages, admission.tenure);
        let fenced = commits.len() == admission.pages.len()
            && (commits.iter().zip(&admission.pages))
                .all(|(commit, count)| commit.is_some_and(|commit| commit <= *count));
        if !fenced {
            return fail(FENCE_ORDER, at);
        }
    }
    if admissions.is_empty() {
        return Verdict::Unrun(NO_ADMISSION);
    }
    Verdict::Pass
}

/// The deploy wave's checks, which `waves::checked` applies to the log of every scenario whose duties take planned
/// requests.
pub(crate) const WAVE_APART: &str =
    "an admission put a shard's owner host and standby host in flight together";
pub(crate) const WAVE_ONE_LOAD: &str = "a host ran more than one planned warm load at a time";
pub(crate) const WAVE_UNRESTARTED: &str =
    "a wave color read done while a shard of its hosts ran no restart since the color started";
pub(crate) const WAVE_UNPROTECTED: &str = "an admission restarted a host that owned a shard with no live standby holding an enrolled pair";
pub(crate) const WAVE_REFUSAL_UNHALTED: &str =
    "a deploy phase read an admitted restart held or refused and its gate did not halt for it";
/// The release check's rule. POSITIVE-RELEASE of `failover::rollout::gate` lets an action leave flight only on its own
/// verified evidence or on an abandonment, and a transfer's evidence is its target serving from the bump of its own
/// restart. A target that took the shard over holds it by the takeover's write: the outgoing owner kept the shard,
/// restarted in place and was lost. The check reads the release from the gate's unreleased actions and the takeover
/// from the hosts' takeover log (`WaveLog::released`), and no field of a report the gate grades.
pub(crate) const WAVE_RELEASED_TAKEOVER: &str =
    "a deploy phase released a transfer whose shard its target took over";
pub(crate) const ALARM_SET: &str = "the fired alarm rows differ from the scenario's expected set";
pub(crate) const ALARM_UNREAD: &str = "the alarm oracle's reader refused a sealed report or status";
pub(crate) const ALARM_UNSEALED: &str =
    "a report or status writer refused a due record, or a status writer an early one";
pub(crate) const ALARM_NOT_JUDGED: &str = "the scenario states no expected alarm set";
pub(crate) const ALARM_PLANTED: &str = "a planted run's alarm set is not judged";
pub(crate) const ALARM_INCOMPLETE: &str = "a scenario's alarm set was not judged";
/// The order check's rule, which the doc of `WaveLog::early` states in full. "Its zone's first admitted restart" stands
/// for the canary of the admitted restart's release in its zone, which is the first admitted restart of that release
/// that no retry replaced, and "a restart of an earlier color" for one of that release. A retry is admitted on its
/// parent's host, shard and tenure, so while a zone holds one release the canary is the zone's first restart, admitted
/// again where it was retried. The text is part of a failing run's summary line, which the run's digest hashes.
pub(crate) const WAVE_EARLY: &str = "an admitted restart came before the checkpoint of a new tenure it waits for: its zone's first admitted restart, or a restart of an earlier color";

pub(crate) const UNCOMMITTED_PAIRS: &str = "a judgment read a volume record that differs from its committed version at the read's store version";

/// One committed volume record's history: the volume and each committed version, oldest first with its store version.
pub(crate) type VolumeHistory = (VolumeId, Vec<(u64, VolumeRecord)>);

/// Every committed version of each volume record the store holds, by volume.
pub(crate) type VolumeHistories = Vec<VolumeHistory>;

/// One read of a volume record through `Fleet::volume_now`, taken by a step of the driver or by the report: the
/// shard of the cell that read it, the volume whose key the cell read, the store version the read returned, and the
/// record the caller received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PairRead {
    pub(crate) shard: u32,
    pub(crate) volume: VolumeId,
    pub(crate) version: u64,
    pub(crate) record: VolumeRecord,
}

/// The committed versions of `volume`, oldest first with their store versions; empty when `histories` lacks it.
pub(crate) fn versions_of(histories: &[VolumeHistory], volume: VolumeId) -> &[(u64, VolumeRecord)] {
    let found = histories.iter().find(|(of, _)| *of == volume);
    found.map_or(&[], |(_, versions)| versions.as_slice())
}

/// Binds `read` to the volume record's committed history: `Pass` when `histories` holds a committed version of
/// `read.volume` at store version `read.version` equal to `read.record`, its pairs with their hosts and pins and its
/// events included, and `Fail(UNCOMMITTED_PAIRS)` naming the shard, the volume and the version otherwise, a version
/// the history lacks included. The check compares the read with the version it names, and says nothing of whether
/// that version was current when the caller read it.
pub(crate) fn pairs_committed(histories: &[VolumeHistory], read: &PairRead) -> Verdict {
    let versions = versions_of(histories, read.volume);
    let committed = versions
        .iter()
        .find(|(version, _)| *version == read.version);
    if committed.is_some_and(|(_, record)| *record == read.record) {
        return Verdict::Pass;
    }
    let at = format!(
        "shard {} volume {} version {}",
        read.shard,
        read.volume.as_str(),
        read.version
    );
    fail(UNCOMMITTED_PAIRS, at)
}

/// Whether a committed version of the volume record ends `host`'s live attach in place: its live attach entry in
/// one version is its entry at the same sequence number with kind `Ended` in the next. A detach, a force detach, a
/// direct `Gone`, a removed entry and another host's entry end no attach here.
pub(crate) fn attach_ended(versions: &[(u64, VolumeRecord)], host: Host) -> bool {
    versions.windows(2).any(|pair| {
        let (before, after) = (&pair[0].1, &pair[1].1);
        before.live(host).is_some_and(|seq| {
            (after.events.iter()).any(|event| {
                event.seq == seq
                    && event.host == host
                    && event.kind == crate::failover::records::EventKind::Ended
            })
        })
    })
}

/// Whether a committed version of the volume record drops the pair of `host`'s ended entry: the host's latest entry
/// in one version reads `Ended` with a recorded pair pinning it, and in the next the same entry reads `Ended` with no
/// pair pinning it (EndOrder's drop).
pub(crate) fn ended_pair_dropped(versions: &[(u64, VolumeRecord)], host: Host) -> bool {
    use crate::failover::records::EventKind;
    versions.windows(2).any(|pair| {
        let (before, after) = (&pair[0].1, &pair[1].1);
        let Some((seq, entry)) = before.latest_entry(host) else {
            return false;
        };
        let pinned = entry.kind == EventKind::Ended && before.pinned(host, seq).is_some();
        let kept = (after.event(seq))
            .is_some_and(|event| event.host == host && event.kind == EventKind::Ended);
        pinned && kept && after.pinned(host, seq).is_none()
    })
}

/// Whether a committed version of the volume record releases `host`'s ended entry: the host's latest entry reads
/// `Ended` with no recorded pair pinning it in one version, and the same entry reads `Gone` in the next
/// (`ReleaseAttach`).
pub(crate) fn ended_entry_gone(versions: &[(u64, VolumeRecord)], host: Host) -> bool {
    use crate::failover::records::EventKind;
    versions.windows(2).any(|pair| {
        let (before, after) = (&pair[0].1, &pair[1].1);
        let Some((seq, entry)) = before.latest_entry(host) else {
            return false;
        };
        let unpinned = entry.kind == EventKind::Ended && before.pinned(host, seq).is_none();
        let gone = (after.event(seq))
            .is_some_and(|event| event.host == host && event.kind == EventKind::Gone);
        unpinned && gone
    })
}

/// The host of the first committed version's live attach outside the roles of `record`, the shard record seeded
/// with it: the third attach of a seeded volume. `None` unless `record` names a standby other than its owner and
/// that version is `record`'s active volume and holds exactly three live attaches, the owner's and the standby's
/// among them. A record that names its owner as its standby leaves two live attaches outside its roles, so it has
/// no third attach; `ShardRecord::decode` refuses such a record, and a record built or edited in place can hold it.
pub(crate) fn third_attach(versions: &[(u64, VolumeRecord)], record: &ShardRecord) -> Option<Host> {
    let (_, first) = versions.first()?;
    let standby = record.standby?;
    let live: Vec<Host> = first.live_hosts().collect();
    let seeded = first.volume == record.active
        && live.len() == 3
        && live.contains(&record.owner)
        && live.contains(&standby)
        && record.owner != standby;
    let third = live
        .into_iter()
        .find(|&host| host != record.owner && host != standby);
    third.filter(|_| seeded)
}

/// The most live attaches over the committed versions of `volume`, zero when the history lacks it.
pub(crate) fn most_attached(histories: &[VolumeHistory], volume: VolumeId) -> usize {
    let versions = versions_of(histories, volume).iter();
    versions
        .map(|(_, record)| record.live_hosts().count())
        .max()
        .unwrap_or(0)
}

/// The first committed version of any volume record in `histories` that holds more than `cap` live attaches: its
/// volume, its store version and its live-attach count.
pub(crate) fn over_attached(
    histories: &[VolumeHistory],
    cap: usize,
) -> Option<(VolumeId, u64, usize)> {
    histories.iter().find_map(|(volume, versions)| {
        let versions = versions
            .iter()
            .map(|(version, record)| (version, record.live_hosts().count()));
        let mut over = versions.filter(|(_, live)| *live > cap);
        over.next().map(|(version, live)| (*volume, *version, live))
    })
}

pub(crate) const PLANE_CALL: &str =
    "an attach, detach or create reached a control plane during its outage";
pub(crate) const PLANE_BOUND: &str = "a zone double took more listings of one kind and volume than one per tick of its loop during its outage";
pub(crate) const PLANE_HEAL_BOUND: &str = "a zone double took more instance listings or volume listings than one per tick of its loop in the first recovery window after its outage";
pub(crate) const CENSUS_DROPPED: &str = "a census entry reserved before a control-plane outage was dropped or moved during it with its host not owner";
pub(crate) const FAULT_BOUND: &str = "a faulted reconciler sent more than one request of a record per intended operation during its fault";
pub(crate) const HEAL_BOUND: &str = "a faulted reconciler sent more than one request of a record per intended operation in the first recovery window";
pub(crate) const UNRECOVERED: &str =
    "a shard did not serve with an enrolled standby when a dependency-fault run ended";
pub(crate) const FAULT_HEALED: &str = "witness fault-healed missing";
pub(crate) const PLANE_TAKEOVER: &str = "witness takeover-during-plane-outage missing";
pub(crate) const ATTACH_DEFERRED: &str = "witness attach-deferred missing";
pub(crate) const STORE_BLOCKED: &str = "witness store-unavailable-blocker missing";
pub(crate) const REPAIRED_AFTER_HEAL: &str = "witness repaired-after-heal missing";
pub(crate) const LATENCY_DEFERRED: &str = "witness latency-deferred-tick missing";
pub(crate) const PLANE_ATTEMPT: &str =
    "a zone loop planned or sent an attach, detach or create during its control-plane outage";
pub(crate) const PLANE_STATUS: &str =
    "a status of a control-plane outage read its instance or volume listing complete";
pub(crate) const UNCOUNTED: &str = "a dependency-fault window lacks the counts its judgment reads";
pub(crate) const UNTABLED: &str = "witness judged-ticks-plan-no-replacement missing";
pub(crate) const PLANE_TICKED: &str = "witness plane-outage-tick missing";
pub(crate) const RECOVERY_REQUEST: &str = "witness first-recovery-request missing";
pub(crate) const PLANE_REPAIR: &str =
    "a zone loop planned a step other than a census release during its control-plane outage";
pub(crate) const UNSCRIPTED: &str = "a dependency-fault run holds a store window or a control-plane outage that its script does not fire; or in the drawn cycles its logged rounds or its installed episodes are not its root's draw, or it holds no window for a store window or a control-plane outage its drawn rounds define";
pub(crate) const UNPLANNED: &str = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
pub(crate) const TICKED_TWICE: &str = "a reconciler logs two ticks in one round";
pub(crate) const STRAY_TICK: &str = "a logged tick names an actor that is no reconciler's of the report's shape, or another zone than that reconciler's";
pub(crate) const SHARD_ROWS: &str = "a report's shard rows are not one for each shard of its shape in shard order, or the settled rows of a run whose reconcilers run are not one for each shard row, or an unknown-reply run that faulted the duty shard holds no row of it";
pub(crate) const UNFIRED: &str = "a dependency-fault window fired in another round than the driver logged its episode's trigger holding";

/// The most requests one count row of a report holds. A run sends far fewer, and the judgments' sums of rows at or
/// below it stay inside `u64`.
pub(crate) const COUNT_CEILING: u64 = u32::MAX as u64;

/// The failure of a run with a request count above [`COUNT_CEILING`] in an owner process's incarnation or whole-run
/// counts, a store window's snapshots, a reconciler's tick or the serving duties' requests by round.
fn ranged(report: &super::Report) -> Option<Verdict> {
    use super::faults::Close;
    use crate::storage::store::sim::Sent;
    let log = &report.degraded;
    let over = |sent: &Sent| {
        [sent.reads, sent.writes, sent.stopped]
            .iter()
            .any(|count| *count > COUNT_CEILING)
    };
    let incarnations = log.restarts.incarnations.iter();
    let restarts = incarnations.flat_map(|of| of.sent.iter().map(|(_, sent)| sent));
    let totals = log.restarts.totals.iter().map(|(_, sent)| sent);
    let snapshots = log.windows.iter().flat_map(|window| {
        let (closed, after) = match &window.close {
            Close::Healed { counts, after, .. } => (Some(counts), after.as_ref()),
            Close::Ended { counts, .. } => (Some(counts), None),
            Close::Open => (None, None),
        };
        let held = [Some(&window.at_fire), closed, after];
        held.into_iter()
            .flatten()
            .flat_map(|counts| counts.values())
    });
    let ticks = log
        .ticks
        .iter()
        .flat_map(|tick| tick.sent.iter().map(|(_, sent)| sent));
    let serving = log.serving.sent.iter().map(|requested| &requested.sent);
    let mut rows = restarts
        .chain(totals)
        .chain(snapshots)
        .chain(ticks)
        .chain(serving);
    let row = rows.find(|sent| over(sent))?;
    Some(fail(
        UNCOUNTED,
        format!("a count past {COUNT_CEILING}: {row:?}"),
    ))
}

/// The failure of a run that holds a store window or a control-plane outage whose close precedes its firing, or a
/// store window whose later snapshot lacks a key of its earlier one or holds a lower count of it: such a window has
/// no span of rounds or of requests to judge.
fn unclosed(report: &super::Report) -> Option<Verdict> {
    use super::faults::Close;
    use crate::storage::store::sim::Counts;
    let log = &report.degraded;
    let window = log.windows.iter().find(|window| match &window.close {
        Close::Healed { round, .. } | Close::Ended { round, .. } => *round < window.fired,
        Close::Open => false,
    });
    if let Some(window) = window {
        let at = format!("{:?} fired {}", window.action, window.fired);
        return Some(fail(UNCOUNTED, at));
    }
    // A window's snapshots are cumulative counts: each later one holds every key of the one before it, at a count
    // no lower.
    let regressed = |earlier: &Counts, later: &Counts| {
        earlier.iter().any(|(key, before)| {
            later.get(key).is_none_or(|after| {
                after.reads < before.reads
                    || after.writes < before.writes
                    || after.stopped < before.stopped
            })
        })
    };
    let window = log.windows.iter().find(|window| match &window.close {
        Close::Healed { counts, after, .. } => {
            let later = after.as_ref().is_some_and(|after| regressed(counts, after));
            regressed(&window.at_fire, counts) || later
        }
        Close::Ended { counts, .. } => regressed(&window.at_fire, counts),
        Close::Open => false,
    });
    if let Some(window) = window {
        let at = format!(
            "{:?} fired {}: a count below an earlier one",
            window.action, window.fired
        );
        return Some(fail(UNCOUNTED, at));
    }
    let mut planes = log.planes.iter();
    let plane = planes.find(|plane| plane.healed.is_some_and(|healed| healed < plane.fired))?;
    let at = format!("zone {} fired {}", plane.zone, plane.fired);
    Some(fail(UNCOUNTED, at))
}

/// The failure, by [`UNCOUNTED`], of a run whose store window holds, in its fault span or in its first recovery
/// window, a row with more stopped requests than reads and writes. A stopped request is one of its row's reads and
/// writes, so such a row is no count of requests, and it reads as no passed request (`Sent::passed`) to each
/// judgment and witness that takes a span's passed requests row by row.
fn overstopped(report: &super::Report) -> Option<Verdict> {
    let mut windows = report.degraded.windows.iter();
    let (window, ((actor, key), sent)) = windows.find_map(|window| {
        let spans = [window.during(), window.first()];
        let mut rows = spans.into_iter().flatten().flat_map(|(_, sent)| sent);
        let row = rows.find(|(_, sent)| sent.stopped > sent.reads + sent.writes)?;
        Some((window, row))
    })?;
    let at = format!(
        "{:?} fired {} actor {actor} {key:?}: {sent:?}: more stopped requests than reads and writes",
        window.action, window.fired
    );
    Some(fail(UNCOUNTED, at))
}

/// Whether the report's shard rows are its shape's shards, one row a shard from shard 1 on. The host rules and a
/// scenario's witnesses read a cell's row by its place in those rows, so `hosts::outcome` reads this ahead of them
/// and leaves a report that fails it to the dependency-fault judgment ([`degraded`]), which fails it by a cell's
/// rule or by [`SHARD_ROWS`].
pub(crate) fn listed(report: &super::Report) -> bool {
    let rows = report
        .shards
        .iter()
        .map(|shard| shard.placement.shard.get());
    rows.eq(1..=report.config.shape.shards)
}

fn misrowed(report: &super::Report) -> Option<Verdict> {
    let rows = report.shards.iter().map(|row| row.placement.shard.get());
    let shards = report.config.shape.shards;
    (!listed(report)).then(|| {
        let held: Vec<u32> = rows.collect();
        fail(
            SHARD_ROWS,
            format!("shard rows {held:?} of {shards} shards"),
        )
    })
}

/// The failure, by [`SHARD_ROWS`], of a report that holds other shard rows than its shape's shards, one row a shard
/// from shard 1 on, as the fleet places and reports them: the judgments of each cell, of a restart cell's other
/// shards and of the duties a store window faults read those rows, and would pass a shard whose row a report lacks
/// or holds under another shard's number. In a run whose reconcilers run (`Scenario::repairs`) the fleet also writes
/// one settled row a shard row, in the rows' order, which the recovery judgment ([`UNRECOVERED`]) reads; a run
/// with no reconciler writes none, and that judgment reads none there.
fn unlisted(report: &super::Report) -> Option<Verdict> {
    if let Some(failed) = misrowed(report) {
        return Some(failed);
    }
    let rows = || report.shards.iter().map(|shard| shard.placement.shard);
    let shards = report.config.shape.shards;
    let settled = || report.evidence.settled.iter().map(|settled| settled.shard);
    if report.config.scenario.repairs() && !settled().eq(rows()) {
        let held: Vec<u32> = settled().map(|shard| shard.get()).collect();
        return Some(fail(
            SHARD_ROWS,
            format!("settled rows {held:?} of {shards} shards"),
        ));
    }
    None
}

/// One episode of a run's script as the dependency-fault judgments read it: its action, its store reach and its heal.
type Scripted = (super::faults::Action, super::faults::Reach, Option<u64>);

/// The episodes of the run's script, each with its action, its store reach and its heal: the episodes the run plays
/// (`Config::script`), the scenario's script less those its profile removes, so a window's episode index is the
/// driver's.
fn scripted(report: &super::Report) -> Vec<Scripted> {
    let (script, _) = report.config.script();
    let script = script.into_iter();
    let read = |episode: super::faults::Episode| {
        let reach = super::faults::Reach::of(&episode);
        (episode.action, reach, episode.heal)
    };
    script.map(read).collect()
}

/// The episodes the store-window and control-plane judgments read, one entry an episode in script order: those of
/// [`scripted`], and under `Scenario::Cycles` those the rounds the run's root draws define ([`drawn_rounds`],
/// [`drawn_script`]), where an episode that opens no store or control-plane window reads `None`. `None` for a
/// drawn-cycles report whose log lacks a drawn round, which the drawn-rounds witness leaves unrun
/// (`hosts::CYCLE_ROUNDS`), and for one whose log holds a round past the drawn rounds or whose configuration draws
/// no rounds, a shape a run refuses or a draw the root refuses, each of which fails [`uninstalled`].
fn windowed(report: &super::Report) -> Option<Vec<Option<Scripted>>> {
    if report.config.scenario == super::hosts::Scenario::Cycles {
        let (topology, rounds, _) = drawn_rounds(report).ok()?;
        let logged = report.cycles.kinds.len() == super::cycles::ROUNDS;
        return logged.then(|| drawn_script(&topology, &rounds));
    }
    Some(scripted(report).into_iter().map(Some).collect())
}

/// What a `Scenario::Cycles` run's root draws, drawn anew from the report's configuration in the order
/// `Fleet::seeded` draws it: the topology of the shape, each round's kind and target, and the episodes those rounds
/// install (`cycles::draw`), each as the run logs it in `cycles::CycleLog::script`. The rounds number
/// [`ROUNDS`](super::cycles::ROUNDS).
///
/// # Errors
///
/// The place of the failure [`uninstalled`] returns for a configuration that draws no rounds ([`drawn_anew`]).
fn drawn_rounds(report: &super::Report) -> Result<Redrawn, String> {
    let (topology, episodes, rounds) = drawn_anew(&report.config)?;
    let read = |episode: &super::faults::Episode| {
        let reach = super::faults::Reach::of(episode);
        (episode.action.clone(), reach, episode.heal)
    };
    let installs = episodes.iter().map(read).collect();
    Ok((topology, rounds, installs))
}

/// The topology, the episodes and the rounds a `Scenario::Cycles` run of `config` draws, in the order
/// `Fleet::seeded` draws them. A run checks its shape and its scenario's admission of the shape before its first
/// draw, so a configuration that fails either check is no run's and draws nothing here: `Topology::draw` places a
/// shape `Shape::check` accepted, and past a fixed layout's hosts or with no partition it panics.
///
/// # Errors
///
/// The place of the failure [`uninstalled`] returns: the refusal of `Shape::check`, then that of
/// `Config::admits`, then a draw the root refuses.
fn drawn_anew(config: &super::Config) -> Result<Anew, String> {
    let shape = &config.shape;
    if let Err(refused) = shape.check() {
        return Err(format!("the shape is refused: {refused:?}"));
    }
    if let Err(refused) = config.admits() {
        return Err(format!("the scenario refuses the shape: {refused:?}"));
    }
    let undrawn = || "the root draws no rounds".to_owned();
    let mut draws = super::draws::Draws::record(config.root);
    let topology = super::topology::Topology::draw(shape, &mut draws).map_err(|_| undrawn())?;
    let roster = Roster::of(config);
    let (episodes, rounds) = super::cycles::draw((&topology, &roster), &mut draws, config.drawn)
        .map_err(|_| undrawn())?;
    Ok((topology, episodes, rounds))
}

/// The topology, the episodes and the rounds of [`drawn_anew`].
type Anew = (
    super::topology::Topology,
    Vec<super::faults::Episode>,
    Vec<super::cycles::Drawn>,
);

/// The topology, the rounds and the installed episodes of [`drawn_rounds`].
type Redrawn = (
    super::topology::Topology,
    Vec<super::cycles::Drawn>,
    Vec<Scripted>,
);

/// The episodes of drawn rounds `rounds` over `topology` ([`drawn_rounds`]), rebuilt from each round's kind and
/// target, one entry an episode the round fires, in script order. A round's store or control-plane window holds the
/// action, the reach and the heal its kind gives its target, each window healing
/// [`FAULT_ROUNDS`](super::degraded::FAULT_ROUNDS) after it fired: a reconciler outage or latency reaches the store
/// actor of reconciler `target`, numbered from 1 after the hosts' actors; a duty-store outage or latency reaches the
/// duty actors of the cells the topology places in zone `target`; a restart under a store outage fires the host's
/// crash and then the outage of its owner process's actor; and a control-plane outage takes zone `target`'s plane
/// down. A latency delays each request [`LATENCY_ROUNDS`](super::degraded::LATENCY_ROUNDS) rounds. Every other
/// episode opens no window and reads `None`: one for each other kind, two for a restart or a loss under an unknown
/// reply and three for a released volume loss.
fn drawn_script(
    topology: &super::topology::Topology,
    rounds: &[super::cycles::Drawn],
) -> Vec<Option<Scripted>> {
    use super::cycles::Kind;
    use super::degraded::{FAULT_ROUNDS, LATENCY_ROUNDS};
    use super::faults::{Action, Reach};
    let members = topology.members.len() as u32;
    let window = |action, actors| Some((action, Reach::Listed(actors), Some(FAULT_ROUNDS)));
    let zone_duties = |zone: u64| -> Vec<u32> {
        let cells = topology.placements.iter().enumerate();
        let of_zone = cells.filter(|(_, placement)| u64::from(placement.zone.0) == zone);
        of_zone.map(|(at, _)| super::duty_actor(at)).collect()
    };
    let mut script = Vec::new();
    for &(kind, target) in rounds {
        let reconciler = || vec![members + target as u32 - 1];
        let latency = Action::Latency(LATENCY_ROUNDS);
        let entries = match kind {
            Kind::ReconcilerOutage => vec![window(Action::Outage, reconciler())],
            Kind::ReconcilerLatency => vec![window(latency, reconciler())],
            Kind::DutyOutage => vec![window(Action::Outage, zone_duties(target))],
            Kind::DutyLatency => vec![window(latency, zone_duties(target))],
            Kind::PlaneOutage => vec![window(Action::PlaneOutage(target as u16), Vec::new())],
            Kind::RestartOutage => {
                let owner = super::restarting::owner_actor(target as usize);
                vec![None, window(Action::Outage, vec![owner])]
            }
            Kind::RestartUnknown | Kind::LossUnknown => vec![None, None],
            Kind::VolumeLoss => vec![None, None, None],
            Kind::Restart
            | Kind::Loss
            | Kind::Pause
            | Kind::Isolation
            | Kind::Stall
            | Kind::ZoneLoss
            | Kind::ReconcilerCrash
            | Kind::LinkDrop
            | Kind::LinkDelay
            | Kind::VolumeImpair
            | Kind::DeviceError => vec![None],
        };
        script.extend(entries);
    }
    script
}

/// The failure of a `Scenario::Cycles` run whose log or installed script is not its root's drawn rounds'
/// ([`drawn_rounds`]): the configuration draws no rounds, since `Shape::check` refuses its shape, its scenario
/// does not admit that shape or its root refuses a draw ([`drawn_anew`]); a logged round
/// (`cycles::CycleLog::kinds`) holds another kind or
/// target than the root draws for it, or the log holds a round past the drawn rounds; or the installed script
/// (`cycles::CycleLog::script`) holds another number of
/// episodes than the drawn rounds fire, another action, reach or heal where they define a store or control-plane
/// window ([`drawn_script`]), or an episode other than the one the drawn rounds install there. A log that lacks a
/// drawn round reads no failure here, of its rounds or of its installed script: the drawn-rounds witness leaves it
/// unrun (`hosts::CYCLE_ROUNDS`).
fn uninstalled(report: &super::Report) -> Option<Verdict> {
    if report.config.scenario != super::hosts::Scenario::Cycles {
        return None;
    }
    let (topology, rounds, installs) = match drawn_rounds(report) {
        Ok(drawn) => drawn,
        Err(undrawn) => return Some(fail(UNSCRIPTED, undrawn)),
    };
    let logged = &report.cycles.kinds;
    let drawn = super::cycles::ROUNDS;
    if logged.len() > drawn {
        let at = format!("{} rounds logged, {drawn} drawn", logged.len());
        return Some(fail(UNSCRIPTED, at));
    }
    if logged.len() < drawn {
        return None;
    }
    let mut redrawn = logged.iter().zip(&rounds).enumerate();
    if let Some((at, (logged, drawn))) = redrawn.find(|(_, (logged, drawn))| logged != drawn) {
        let at = format!("round {at}: {logged:?} logged, {drawn:?} drawn");
        return Some(fail(UNSCRIPTED, at));
    }
    let drawn = drawn_script(&topology, &rounds);
    let installed = &report.cycles.script;
    if drawn.len() != installed.len() {
        let at = format!(
            "{} episodes installed, {} drawn",
            installed.len(),
            drawn.len()
        );
        return Some(fail(UNSCRIPTED, at));
    }
    // The windows by the judgment's own table, then every episode by the episodes the drawn rounds install.
    let pairs = drawn.iter().zip(installed).zip(&installs).enumerate();
    let mut differs = pairs.filter(|(_, ((drawn, installed), installs))| {
        drawn.as_ref().is_some_and(|of| of != *installed) || installed != installs
    });
    let (at, ((_, (action, ..)), _)) = differs.next()?;
    Some(fail(
        UNSCRIPTED,
        format!("episode {at}: {action:?} installed"),
    ))
}

/// The episodes of the script a run of `config` plays, in script order: those of the driver's script
/// (`Config::script`), and under `Scenario::Cycles` those the run's root draws, drawn anew from `config` as
/// [`drawn_rounds`] draws them ([`drawn_anew`]). Empty when the configuration draws no rounds, which fails
/// [`uninstalled`].
fn episodes(config: &super::Config) -> Vec<super::faults::Episode> {
    if config.scenario != super::hosts::Scenario::Cycles {
        return config.script().0;
    }
    drawn_anew(config).map_or_else(|_| Vec::new(), |(_, episodes, _)| episodes)
}

/// The trigger of each episode of the run's script, in script order ([`episodes`]).
fn triggers(report: &super::Report) -> Vec<super::faults::Trigger> {
    let script = episodes(&report.config);
    script.iter().map(|episode| episode.trigger).collect()
}

/// Whether the driver's log of firings ([`DegradedLog::firings`]) is the hosts' ([`firings_logged`]), and the driver
/// logged episode `episode`'s firing at round `fired`, the round the
/// hosts' log holds for that episode (`HostLog::fired`), with a read the episode's trigger, of `triggers`
/// ([`triggers`]), gives in that round ([`Read::of_trigger`]), and the rows the trigger read first make it hold in
/// that round: an `AtTime` trigger's own round, at or before `fired`; an `After` trigger's own pattern at the count
/// its rows give before the firing, with the count of the rounds before `fired` below its occurrence
/// ([`counted_at`]); and a `When` trigger's
/// holding, at the round its predicate's rows first make it hold ([`holds_from`]) where the scenario names that
/// predicate ([`held_by`]).
///
/// [`DegradedLog::firings`]: super::degraded::DegradedLog::firings
/// [`Read::of_trigger`]: super::faults::Read::of_trigger
fn fired_by_trigger(
    report: &super::Report,
    triggers: &[super::faults::Trigger],
    episode: usize,
    fired: u64,
) -> bool {
    use super::faults::{Read, Trigger};
    if !firings_logged(report) {
        return false;
    }
    let mut logged = (report.degraded.firings.iter()).filter(|firing| firing.episode == episode);
    let (Some(firing), None) = (logged.next(), logged.next()) else {
        return false;
    };
    let of_hosts = report.hosts.fired.get(episode).copied().flatten();
    if firing.round != fired || of_hosts != Some(fired) {
        return false;
    }
    let Some(trigger) = triggers.get(episode) else {
        return false;
    };
    let index = (report.degraded.firings.iter()).position(|of| std::ptr::eq(of, firing));
    let read = match (*trigger, firing.read, index) {
        (Trigger::After(pattern, occurrence), Read::Count(read, count), Some(index)) => {
            let counts = counted_at(report, pattern, (index, fired));
            pattern == read
                && counts.is_some_and(|(seen, earlier)| seen == count && earlier < occurrence)
        }
        (Trigger::After(..), ..) => false,
        (Trigger::When(_), Read::Held, _) => held_by(report.config.scenario)
            .is_none_or(|held| holds_from(report, held) == Some(fired)),
        _ => true,
    };
    read && firing.read.of_trigger(trigger, fired)
}

/// Whether a store or control-plane window that fired at round `fired` and healed at `heal` did both where its
/// run and its episode's trigger let it: the firing is the one the driver logged for episode `episode`'s trigger
/// ([`fired_by_trigger`]); neither the firing nor the heal stands past the round the run ended at
/// ([`DegradedLog::end`]), since a window fires and heals in a round of its run; and under the drawn cycles, where
/// the trigger names a round, both stand where that round's span lets them ([`fired_in_span`]).
///
/// [`DegradedLog::end`]: super::degraded::DegradedLog::end
fn window_fired_by_trigger(
    report: &super::Report,
    triggers: &[super::faults::Trigger],
    episode: usize,
    (fired, heal): (u64, Option<u64>),
) -> bool {
    let end = report.degraded.end;
    if fired > end || heal.is_some_and(|heal| heal > end) {
        return false;
    }
    let spanned = match triggers.get(episode) {
        Some(super::faults::Trigger::AtTime(at)) => {
            fired_in_span(&report.cycles.work, *at, (fired, heal))
        }
        _ => true,
    };
    spanned && fired_by_trigger(report, triggers, episode, fired)
}

/// Whether a window that fired at round `fired` and healed at `heal`, both counted from the first host round, did
/// so where the drawn span of its episode's round `at` lets it, by the background-work log `work`, whose rounds
/// count from the run's first round. The driver fires a drawn episode in the first round at or past `at` in which
/// the boundary before its span's round is sampled, and one set after its span's work round as many rounds after
/// the span's workload ran as `at` follows the work round (`Fleet::bounded`); the fleet samples the next span's
/// boundary only at rest, once every fired episode healed (`Fleet::boundary`). So the window fired at the later of
/// `at` and the boundary's round or, set after the work round, that many rounds after the workload; and its heal,
/// or its firing where it holds none, stands at or before the next span's boundary, which the log holds for every
/// span but the last. A work log the background-work witness refuses (`cycles::worked`) reads as holding here:
/// that witness names it, and a report of another scenario holds no such log.
fn fired_in_span(work: &super::cycles::Work, at: u64, (fired, heal): (u64, Option<u64>)) -> bool {
    use super::cycles::{FIRST_ROUND, SPAN_ROUNDS, WORK_ROUND};
    if !super::cycles::worked(work) {
        return true;
    }
    let since = at.saturating_sub(FIRST_ROUND);
    let (span, offset) = ((since / SPAN_ROUNDS) as usize, since % SPAN_ROUNDS);
    let (Some(&(ran, start)), Some(&bounded)) = (work.ran.get(span), work.bounded.get(span)) else {
        return false;
    };
    let due = match offset <= WORK_ROUND {
        true => start.checked_add(at).map(|drawn| drawn.max(bounded)),
        false => ran.checked_add(offset - WORK_ROUND),
    };
    let rested = work.bounded.get(span + 1).is_none_or(|&next| {
        let healed = heal.unwrap_or(fired).checked_add(start);
        healed.is_some_and(|healed| healed <= next)
    });
    due.is_some_and(|due| fired.checked_add(start) == Some(due)) && rested
}

/// Whether the driver's log of firings holds, in round order, one row for each episode the hosts' log holds fired
/// (`HostLog::fired`), at that episode's round, and no other row. A row's position in the log is then the number of
/// episodes that fired before it, which [`counted_at`] reads.
///
/// [`DegradedLog::firings`]: super::degraded::DegradedLog::firings
fn firings_logged(report: &super::Report) -> bool {
    let (firings, fired) = (&report.degraded.firings, &report.hosts.fired);
    let each = (fired.iter().enumerate()).all(|(episode, at)| {
        let rows = firings.iter().filter(|firing| firing.episode == episode);
        let mut rows = rows.map(|firing| Some(firing.round));
        (rows.next(), rows.next()) == (at.map(Some), None)
    });
    let known = firings.iter().all(|firing| firing.episode < fired.len());
    each && known && firings.is_sorted_by_key(|firing| firing.round)
}

/// The predicate a scenario's dependency-fault windows hold their `When` trigger on, for the scenarios whose script
/// names one whose rows the report records: every cell acknowledged its boot workload (`Fleet::workload`), the
/// trigger of a serving-fault and a restart cell's window (`hosts::owners`, `hosts::restart_script`); that with
/// every zone's loop booted (`hosts::booted`), the trigger of a store-fault scenario's window (`degraded::window`);
/// a lost standby's replacement reserved (`degraded::replacement_reserved`), the trigger of the control-plane
/// outage; and the stuck cell's attach recorded (`degraded::attach_recorded`), the trigger of the stuck-enrollment
/// outage.
fn held_by(scenario: super::hosts::Scenario) -> Option<Held> {
    use super::hosts::Scenario;
    match scenario {
        Scenario::ServingOutage
        | Scenario::ServingLatency
        | Scenario::ServingUnknown
        | Scenario::Restart(_) => Some(Held::Acknowledged),
        Scenario::StoreOutage | Scenario::StoreLatency => Some(Held::Booted),
        Scenario::PlaneOutage => Some(Held::Reserved),
        Scenario::EnrollOutage => Some(Held::AttachRecorded),
        _ => None,
    }
}

/// A `When` predicate of [`held_by`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Acknowledged,
    Booted,
    Reserved,
    AttachRecorded,
}

/// The round since the hosts started at whose start the report's records first make `held` hold.
///
/// [`Held::Acknowledged`] holds from round 0: the workload runs before the hosts' first round, from which the
/// report counts, and nothing sets a cell's acknowledgement after it. The boot tenures the duties' log counts
/// acknowledged (`DutyLog::acknowledged`) number the report's shards, and each shard is one the hosts booted
/// (`HostLog::boot`) whose acknowledged INVALIDATEs hold the workload's object (`ShardReport::invalidated`,
/// `fleet::BOOT_INVALIDATE`). [`Held::Booted`] holds that and one booted row ([`DegradedLog::booted`]) for each
/// zone of the shape, each a zone the loops' log holds booted (`ReconLog::booted`) and logged by an actuated tick
/// of that zone's loops ([`of_loop`]) in its round (`DegradedLog::ticks`): a loop logs its zone booted inside an
/// actuation, and [`unplanned`] fails a tick that did not actuate only where it holds a step or a refused `End`.
/// [`Held::Reserved`] holds from the first tick of
/// a zone's loop, in run order, whose plan reserved a replacement, which is also the run's first tick whose requests
/// hold a write of its zone's census: the replacement's reservation is the loops' first census write.
/// [`Held::AttachRecorded`] holds from the first tick of the stuck cell's zone loop whose plan holds the recorded
/// attach of the cell's shard (`degraded::STUCK_CELL`), which is also the run's first tick whose requests hold a
/// write of that cell's volume record: the replacement's recorded attach is the first write of that record
/// ([`planned_write`]). The planning tick is one of its zone's loops ([`of_loop`]), and the write is read over every
/// tick of the run, so a tick under another actor plans nothing and an earlier write under any actor leaves the
/// plan unbound. A tick runs in its round after that round's episodes, so a tick's record holds from the next
/// round's start. `None` when a record is missing, repeated or unbound.
///
/// [`DegradedLog::booted`]: super::degraded::DegradedLog::booted
fn holds_from(report: &super::Report, held: Held) -> Option<u64> {
    use super::degraded::Kind;
    let degraded = &report.degraded;
    let shape = &Roster::of(&report.config);
    let ticks = ticks_in_order(degraded);
    match held {
        Held::Reserved => {
            let census = |tick: &super::degraded::Tick| {
                crate::storage::store::Key::Standbys(crate::failover::standbys::Zone(tick.zone))
            };
            let reserved = |tick: &super::degraded::Tick| {
                let mut steps = tick.steps.iter();
                of_loop(shape, tick, tick.zone) && steps.any(|&(kind, _)| kind == Kind::Reserve)
            };
            return planned_write(&ticks, reserved, census);
        }
        Held::AttachRecorded => {
            let stuck = &report.shards.get(super::degraded::STUCK_CELL)?.placement;
            let record = crate::storage::store::Key::Volume(stuck.volume);
            let step = (Kind::RecordAttach, stuck.shard.get());
            let recorded = |tick: &super::degraded::Tick| {
                of_loop(shape, tick, stuck.zone.0) && tick.steps.contains(&step)
            };
            return planned_write(&ticks, recorded, |_| record);
        }
        Held::Acknowledged | Held::Booted => {}
    }
    let acknowledged = report.shards.iter().all(|cell| {
        let booted = report.hosts.boot.contains(&cell.placement.shard.get());
        booted && cell.invalidated.contains(&super::BOOT_INVALIDATE)
    });
    let counted = report.duties.acknowledged as usize == report.shards.len();
    (acknowledged && counted).then_some(())?;
    let mut from = 0;
    if held == Held::Booted {
        let zones = report.config.shape.zones;
        for zone in 1..=zones {
            let mut rows = (degraded.booted.iter()).filter(|(of, _)| *of == zone);
            let (Some(&(_, round)), None) = (rows.next(), rows.next()) else {
                return None;
            };
            let mut ticks = degraded.ticks.iter();
            let ticked = ticks
                .any(|tick| of_loop(shape, tick, zone) && tick.actuated && tick.round == round);
            (report.recon.booted.contains(&zone) && ticked).then_some(())?;
            from = from.max(round.checked_add(1)?);
        }
        (degraded.booted.len() == usize::from(zones)).then_some(())?;
    }
    Some(from)
}

/// The round after the first of `ticks` that `planned` passes, a tick of a loop whose plan holds the step, where
/// that tick is also the first of `ticks` whose requests hold a write of the key `record` names for it
/// (`Tick::sent`, which the store double counts). `None` when no tick plans such a step, none sent such a write, or
/// the two are different ticks.
fn planned_write(
    ticks: &[&super::degraded::Tick],
    planned: impl Fn(&super::degraded::Tick) -> bool,
    record: impl Fn(&super::degraded::Tick) -> crate::storage::store::Key,
) -> Option<u64> {
    let wrote = |tick: &&&super::degraded::Tick| {
        let record = record(tick);
        let mut sent = tick.sent.iter();
        sent.any(|(key, sent)| *key == record && sent.writes > 0)
    };
    let step = ticks.iter().find(|tick| planned(tick))?;
    let write = ticks.iter().find(wrote)?;
    std::ptr::eq(*step, *write).then(|| step.round.checked_add(1))?
}

/// The counts of `pattern` the hosts' rows give for the firing at `index` of the script's log in round `fired`:
/// those the hosts logged before that firing, and those they logged in rounds before `fired`. A row logged before
/// the firing ([`Attempt::firings`] at or below `index`) is logged at or before `fired`, and one logged after it at
/// or after `fired`. The rows of [`Pattern::TakeOver`] are the takeovers that returned a tenure, each on a host
/// its agent addressed a nomination witness for its shard at or before the takeover's round
/// (`HostLog::addressed_witnesses`), and each the one returned takeover the hosts logged for the one run of a
/// takeover of its shard on its host that began in the takeover's round and acquired a tenure
/// (`RestartLog::incarnations`): the fleet logs the row as the takeover returns its tenure, ahead of the bring-up
/// that ends the run with a session or with none, so the run ended served or unopened. A run that ended with its
/// tenure dropped, which the fleet logs for a restart alone, holds a tenure too and is read as those two are.
/// Every such run has a returned takeover of its round, shard and host among them in turn, so the rows and those
/// runs stand one to one: a log that leaves the row of a takeover that acquired a tenure out is unbound, and so
/// is one that holds two such runs at one round, shard and host, which one row would answer for. A run that
/// restarted, or a takeover that acquired no tenure, takes no row. Those of [`Pattern::Nominated`] are the
/// nominations the agents published
/// (`HostLog::published`), whose rows sum to the hosts' count (`HostLog::nominations`). `None` when a row or a run
/// is unbound.
///
/// [`Attempt::firings`]: super::hosts::Attempt::firings
/// [`Pattern::TakeOver`]: super::faults::Pattern::TakeOver
/// [`Pattern::Nominated`]: super::faults::Pattern::Nominated
fn counted_at(
    report: &super::Report,
    pattern: super::faults::Pattern,
    (index, fired): (usize, u64),
) -> Option<(u32, u32)> {
    use super::faults::Pattern;
    let hosts = &report.hosts;
    let rows: Vec<(u64, usize, u32)> = match pattern {
        Pattern::TakeOver => {
            let returned = (hosts.takeovers.iter()).filter(|attempt| attempt.refused.is_none());
            // A takeover's run that acquired a tenure: the row is logged at the takeover's return, ahead of the
            // bring-up that ends the run served or unopened. A dropped tenure is the third ending that holds one.
            let acquired = |run: &super::restarting::Incarnation| {
                use super::restarting::Ending;
                let ended = matches!(
                    run.ending,
                    Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded
                );
                run.takeover && ended
            };
            let rows = returned.clone().map(|attempt| {
                let mut witnesses = hosts.addressed_witnesses.iter();
                let addressed = witnesses.any(|&(at, host, shard, _)| {
                    (host, shard) == (attempt.host, attempt.shard) && at <= attempt.round
                });
                let of = (attempt.round, attempt.shard, attempt.host);
                let logged =
                    |other: &&super::hosts::Attempt| (other.round, other.shard, other.host) == of;
                let once = returned.clone().filter(logged).count() == 1;
                let runs = report.degraded.restarts.incarnations.iter();
                let began = |run: &&super::restarting::Incarnation| {
                    acquired(run) && (run.round, run.shard, run.host) == of
                };
                let ran = runs.filter(began).count() == 1;
                (addressed && once && ran).then_some((attempt.round, attempt.firings, 1))
            });
            let rows = rows.collect::<Option<_>>()?;
            let mut runs = report.degraded.restarts.incarnations.iter();
            let logged = runs.all(|run| {
                let of = (run.round, run.shard, run.host);
                let mut returned = returned.clone();
                !acquired(run)
                    || returned.any(|attempt| (attempt.round, attempt.shard, attempt.host) == of)
            });
            logged.then_some(rows)?
        }
        Pattern::Nominated => {
            let total =
                (hosts.published.iter()).try_fold(0u32, |sum, row| sum.checked_add(row.2))?;
            (total == hosts.nominations).then_some(())?;
            hosts.published.clone()
        }
    };
    let (mut seen, mut earlier) = (0u32, 0u32);
    for (round, firings, count) in rows {
        let before = firings <= index;
        let ordered = if before {
            round <= fired
        } else {
            round >= fired
        };
        ordered.then_some(())?;
        if before {
            seen = seen.checked_add(count)?;
        }
        if round < fired {
            earlier = earlier.checked_add(count)?;
        }
    }
    Some((seen, earlier))
}

/// The failure of a run whose control-plane windows are not its script's: each names the zone of a plane-outage
/// episode of the run's script ([`windowed`]) and, once healed, healed that episode's rounds after it fired, a
/// drawn-cycles outage that never healed names an episode with no heal, and no two name one episode, or else it
/// fails [`UNSCRIPTED`]; and each fired in the round the driver logged that episode's trigger holding, and fired
/// and healed inside its run and, under the drawn cycles, inside the span of its drawn round
/// ([`window_fired_by_trigger`]), or else it fails [`UNFIRED`]. Each outage the drawn rounds define holds a heal
/// ([`drawn_script`]) and a run's host loop ends only once the heal of every fired episode ran, so a drawn-cycles
/// report holds no outage its run ended in, where a report of another scenario that ends in its outage is judged
/// to the end of the run (`plane_verdict`). A drawn-cycles outage also holds the zone double's requests of its
/// first recovery window, or else it fails [`UNCOUNTED`]: the host loop ends no sooner than `hosts::TAIL_ROUNDS`
/// rounds after the last firing or heal of its script, which is longer than that window, so the fleet closes the
/// window in every drawn run, and an outage held without it gives the heal's listing bound nothing to read
/// (`plane_verdict`). A `Scenario::Cycles` run whose log or installed script is not its root's drawn rounds'
/// fails first ([`uninstalled`]), one whose log lacks a drawn round reads no failure here ([`windowed`]), and one
/// that holds no outage for a plane-outage episode its drawn rounds define fails.
fn unscripted_plane(report: &super::Report) -> Option<Verdict> {
    if let Some(failed) = uninstalled(report) {
        return Some(failed);
    }
    let script = windowed(report)?;
    let mut zones: Vec<(usize, u16, Option<u64>)> = (script.iter().enumerate())
        .filter_map(|(episode, scripted)| match scripted {
            Some((super::faults::Action::PlaneOutage(zone), _, heal)) => {
                Some((episode, *zone, *heal))
            }
            _ => None,
        })
        .collect();
    let triggers = triggers(report);
    let drawn = report.config.scenario == super::hosts::Scenario::Cycles;
    for plane in &report.degraded.planes {
        // A healed outage healed its episode's rounds after it fired, and a drawn one that the report holds
        // unhealed is its episode's only where the episode has no heal.
        let timed = |heal: &Option<u64>| {
            let lasted = plane.healed.map(|healed| healed.checked_sub(plane.fired));
            match lasted {
                Some(lasted) => lasted.is_some() && lasted == *heal,
                None if drawn => heal.is_none(),
                None => true,
            }
        };
        let of_plane =
            |(_, zone, heal): &(usize, u16, Option<u64>)| *zone == plane.zone && timed(heal);
        let at = format!("zone {} fired {}", plane.zone, plane.fired);
        let fired = |(episode, ..): &(usize, u16, Option<u64>)| {
            let rounds = (plane.fired, plane.healed);
            window_fired_by_trigger(report, &triggers, *episode, rounds)
        };
        let Some(first) = zones.iter().position(of_plane) else {
            return Some(fail(UNSCRIPTED, at));
        };
        let Some(found) = zones.iter().position(|of| of_plane(of) && fired(of)) else {
            let (episode, ..) = zones[first];
            return Some(fail(UNFIRED, format!("{at}: episode {episode}")));
        };
        zones.remove(found);
        // A drawn run ends after the first recovery window of each outage, whose requests the heal's bound reads.
        if drawn && plane.first.is_none() {
            return Some(fail(UNCOUNTED, format!("{at}: no first recovery window")));
        }
    }
    // Every drawn round fires, so each plane outage the drawn rounds define has its window.
    let (_, zone, _) = zones.first().filter(|_| drawn)?;
    Some(fail(UNSCRIPTED, format!("zone {zone}: no outage")))
}

/// The failure of a run whose store windows are not its script's: each names an episode of the run's script
/// ([`windowed`]) that keeps a window, a store arm or a store window on the store's clock (`Action::counted`), and
/// holds that episode's action and reach, an outage, latency or unknown-reply window that healed did so its
/// episode's rounds after it fired, a drawn-cycles window that never healed names an episode with no heal, and
/// no two name one episode, or else it fails [`UNSCRIPTED`]; and each fired in the round the driver
/// logged its episode's trigger holding, and fired and healed inside its run and, under the drawn cycles, inside
/// the span of its drawn round ([`window_fired_by_trigger`]), or else it fails [`UNFIRED`]. The serving judgment
/// reads its own window against its scenario first (`owner_verdict`). Each store window the drawn rounds define
/// holds a heal ([`drawn_script`]) and a run's host loop ends only once the heal of every fired episode ran, so a
/// drawn-cycles report holds no store window its run ended in, where a report of another scenario that ends in its
/// window is judged to the end of the run (`window_verdict`). A drawn-cycles window also holds the counts of its
/// first recovery window, or else it fails [`UNCOUNTED`]: the host loop ends no sooner than `hosts::TAIL_ROUNDS`
/// rounds after the last firing or heal of its script, which is longer than that window, so the fleet closes the
/// window in every drawn run, and a window held without it gives the heal bound no span to read
/// (`window_verdict`). A drawn-cycles report whose log lacks a drawn round reads no failure here ([`windowed`]),
/// and one that holds no window for a store-window episode its drawn rounds define fails. A run opens a window for
/// a counted action alone (`Faults::windows`), so a window under another episode, such as a crash or a
/// control-plane outage, is a row no run writes: read as its episode's, it would stand for the fault's heal and
/// first recovery window in the witnesses of a report that holds no control-plane row (`plane_witnesses`).
fn unscripted_window(report: &super::Report) -> Option<Verdict> {
    let script = windowed(report)?;
    let triggers = triggers(report);
    let drawn = report.config.scenario == super::hosts::Scenario::Cycles;
    let mut fired = BTreeSet::new();
    for window in &report.degraded.windows {
        let episode = script.get(window.episode).and_then(Option::as_ref);
        // A store window on the store's clock heals its episode's rounds after it fired, and a drawn one that the
        // report holds unhealed is its episode's only where the episode has no heal.
        let timed = |heal: &Option<u64>| match window.healed() {
            Some(healed) if window.action.store_window() => *heal == Some(healed - window.fired),
            None if drawn => heal.is_none(),
            _ => true,
        };
        let scripted = episode.is_some_and(|(action, reach, heal)| {
            let own = *action == window.action && *reach == window.reach;
            action.counted() && own && timed(heal)
        });
        let at = format!("{:?} fired {}", window.action, window.fired);
        if !scripted || !fired.insert(window.episode) {
            return Some(fail(UNSCRIPTED, at));
        }
        let rounds = (window.fired, window.healed());
        if !window_fired_by_trigger(report, &triggers, window.episode, rounds) {
            return Some(fail(UNFIRED, format!("{at}: episode {}", window.episode)));
        }
        // A drawn run ends after the first recovery window of each store window, whose counts the heal bound reads.
        if drawn && window.first().is_none() {
            return Some(fail(UNCOUNTED, format!("{at}: no first recovery window")));
        }
    }
    // Every drawn round fires, so each store window the drawn rounds define has its window.
    if !drawn {
        return None;
    }
    let mut episodes = script.iter().enumerate();
    let (at, _) = episodes.find(|(at, episode)| {
        let store = (episode.as_ref()).is_some_and(|(action, ..)| action.store_window());
        store && !fired.contains(at)
    })?;
    Some(fail(UNSCRIPTED, format!("episode {at}: no window")))
}

/// The failure of a run whose logged ticks and whose outcome rows (`ReconLog::outcomes`) are not two records of the
/// same actuations. A tick logs the steps of the plan its survey made and, apart from them, the `End`s that plan
/// refused (`Plan::refused`), and a row is one outcome the actuation of that plan returned, under the tick's round
/// and actor; `ZoneLoop::actuate` returns one outcome for each planned step, in plan order, then one for each
/// refused `End`, and none for a survey it does not actuate. So, in order: a tick that did not actuate holds no
/// step and no refused `End`; every row stands at the round and actor of a tick; the steps of the ticks of one
/// round and actor, each tick's followed by its refused `End`s, in log order, are the kinds and shards of that
/// round's and actor's rows, in log order, which leaves a tick that did not actuate no row and a tick logged twice
/// no rows for its second copy; and the log's reservations and census releases are its `Reserve` and `Release`
/// rows that advanced, since only an advanced step made or observed its effect. A tick's request bound grants each
/// of its steps a row of the step table ([`span_verdict`]), so a step that no outcome bears out, of any kind, fails
/// here. A refused `End` is no step: its actuation sends no request, the bound grants it none, and a control-plane
/// outage's contract (`plane_verdict`) reads it as no repair.
pub(super) fn unplanned(report: &super::Report) -> Option<Verdict> {
    use super::degraded::Kind;
    type Stepped = BTreeMap<(u64, u32), Vec<(Kind, u32)>>;
    let recon = &report.recon;
    let place = |(round, actor): (u64, u32)| format!("round {round} actor {actor}");
    let mut planned = Stepped::new();
    let mut overdue = Vec::new();
    for tick in &report.degraded.ticks {
        let at = (tick.round, tick.actor);
        let logged = || tick.steps.iter().chain(&tick.refused).copied();
        let logged = || {
            let overdue = tick.overdue.iter();
            logged().chain(overdue.map(|step| (Kind::of(step), step.shard().get())))
        };
        if !tick.actuated && logged().next().is_some() {
            let held: Vec<_> = logged().collect();
            let idle = format!("{}: did not actuate and holds {held:?}", place(at));
            return Some(fail(UNPLANNED, idle));
        }
        let steps = planned.entry(at).or_default();
        steps.extend(logged());
        let first = steps.len() - tick.overdue.len();
        let lines = (first..).zip(tick.overdue.iter().copied());
        overdue.extend(lines.map(|(row, step)| (at, row, step)));
    }
    let mut returned = Stepped::new();
    for row in &recon.outcomes {
        let (at, step) = ((row.round, row.actor), row.planned());
        if !planned.contains_key(&at) {
            let stray = format!("{}: no tick holds {step:?}", place(at));
            return Some(fail(UNPLANNED, stray));
        }
        returned.entry(at).or_default().push(step);
    }
    for (at, steps) in &planned {
        let outcomes = returned.get(at).map_or(&[][..], Vec::as_slice);
        if steps != outcomes {
            let unequal = format!("{}: steps {steps:?}, outcomes {outcomes:?}", place(*at));
            return Some(fail(UNPLANNED, unequal));
        }
    }
    use crate::failover::zone_loop::actuate;
    let fence = actuate::Verdict::Alarm(actuate::Reason::Fence);
    for (at, row, step) in overdue {
        let own = |of: &&super::reconcile::Stepped| (of.round, of.actor) == at;
        let line = recon.outcomes.iter().filter(own).nth(row);
        if line.map(|line| (line.step, line.verdict)) != Some((step, fence)) {
            let unequal = format!("{}: overdue {step:?}, outcome {line:?}", place(at));
            return Some(fail(UNPLANNED, unequal));
        }
    }
    let advanced = |kind: Kind| {
        let rows = recon.outcomes.iter().filter(|row| row.advanced());
        rows.filter(|row| row.planned().0 == kind).count()
    };
    let counted = [
        (Kind::Reserve, recon.reservations as usize),
        (Kind::Release, recon.releases as usize),
    ];
    let (kind, logged) = (counted.into_iter()).find(|(kind, logged)| advanced(*kind) != *logged)?;
    let rows = advanced(kind);
    Some(fail(
        UNPLANNED,
        format!("{kind:?}: {rows} advanced, {logged} counted"),
    ))
}

/// The failure, by [`STRAY_TICK`], of a run whose log holds a tick under an actor that is no reconciler's of the
/// report's shape ([`loop_zone`]), a host's actor or an actor past the shape's last reconciler, or a tick under a
/// reconciler's actor that names another zone than that reconciler's. The fleet logs a tick under the actor and the
/// zone of the reconciler that surveyed (`Fleet::ticked`), so such a row stands in an altered report alone. No bound
/// grants a tick under an actor of no reconciler a request and no witness credits it as a tick of a zone's loop, so
/// without this rule it passed every judgment. A control-plane outage's contract reads the steps of the ticks that
/// name its zone (`plane_verdict`), and a store window alone holds a tick to its reconciler's zone ([`scoped`]), so
/// without this rule a step that an outage forbids its zone's loop passed every judgment in a tick of that loop
/// that names another zone.
fn stray_tick(report: &super::Report) -> Option<Verdict> {
    let roster = Roster::of(&report.config);
    let mut ticks = report.degraded.ticks.iter();
    let stray = ticks.find(|tick| loop_zone(&roster, tick.actor) != Some(tick.zone))?;
    let at = format!(
        "round {} actor {} zone {}",
        stray.round, stray.actor, stray.zone
    );
    Some(fail(STRAY_TICK, at))
}

/// The failure, by [`TICKED_TWICE`], of a run whose log holds a second tick of one round and reconciler. A reconciler
/// surveys at most once a round and the fleet logs one tick a survey, so every judgment of the ticks reads a tick as
/// its reconciler's one tick of its round. The request bounds allow each tick its own survey's reads and fail two
/// ticks of one period only where a span of a window holds one of them ([`crowded`]), and [`unplanned`] compares the
/// steps and the refused `End`s the ticks hold with the outcome rows. A second tick of its round that holds no step
/// and no refused `End`, in a round no span reaches, as one past the first recovery window is, changes nothing
/// either of them reads, and fails here. A tick is a reconciler's under
/// the actor of a reconciler the shape runs ([`loop_zone`]), and the rule counts those ticks: [`stray_tick`], read
/// ahead of it on both paths of [`degraded`], fails a row under another actor.
fn twice_ticked(report: &super::Report) -> Option<Verdict> {
    let roster = Roster::of(&report.config);
    let mut ticked = BTreeSet::new();
    let ticks = report.degraded.ticks.iter();
    let mut ticks = ticks.filter(|tick| loop_zone(&roster, tick.actor).is_some());
    let again = ticks.find(|tick| !ticked.insert((tick.round, tick.actor)))?;
    let at = format!("round {} actor {}: logged twice", again.round, again.actor);
    Some(fail(TICKED_TWICE, at))
}

pub(crate) fn loop_zone(roster: &Roster, actor: u32) -> Option<u16> {
    roster.zone(actor)
}

/// The first of `ticks`, given in the order they ran, that its reconciler ran less than a tick period
/// (`reconcile::TICK_ROUNDS`) after that reconciler's tick before it, where a bound reads one of the two (`read`),
/// with the round of that earlier tick. The fleet ticks a reconciler at most once a period, and a bound that allows
/// one request or one listing a tick bounds a reconciler only over ticks that lie a period apart. `ticks` are the
/// ticks of the whole run and not those of the bound's span alone: a tick the bound reads and that reconciler's
/// tick of the same period on the other side of the span's start or end are two ticks of one period as well.
fn crowded<'a>(
    ticks: impl IntoIterator<Item = &'a super::degraded::Tick>,
    read: impl Fn(&super::degraded::Tick) -> bool,
) -> Option<(&'a super::degraded::Tick, u64)> {
    let mut last: BTreeMap<u32, &super::degraded::Tick> = BTreeMap::new();
    ticks.into_iter().find_map(|tick| {
        let before = last.insert(tick.actor, tick)?;
        let near = tick.round.abs_diff(before.round) < super::reconcile::TICK_ROUNDS;
        (near && (read(before) || read(tick))).then_some((tick, before.round))
    })
}

/// The run's reconciler ticks in the order they ran: by round, and by log order within one round.
fn ticks_in_order(log: &super::degraded::DegradedLog) -> Vec<&super::degraded::Tick> {
    let mut ticks: Vec<_> = log.ticks.iter().collect();
    ticks.sort_by_key(|tick| tick.round);
    ticks
}

/// A listing of a zone double: its kind, and the volume of an attachment listing.
type Listing = (u8, Option<crate::failover::records::VolumeId>);

/// The contract and the listing bound of one control-plane window, judged over the zone double's requests from the
/// firing to the heal, or to the end of the run for a window that never healed. In order: an attach or a detach in
/// that log fails [`PLANE_CALL`]; a call the outage failed, or an attach, detach or replacement step in the plan
/// of a tick of the zone's loop inside the outage, fails [`PLANE_ATTEMPT`]; any other step of such a plan but the
/// release of a census slot fails [`PLANE_REPAIR`], since a reservation, a recorded attach, a designation and an
/// attach end each act on a host's loss or readiness, which the loop reads from the instance listing, while an
/// `End` such a plan refused (`Tick::refused`) is no step of it and ran nothing; a tick of
/// the outage whose status read
/// its instance or its volume listing complete, or a tick with no status, fails [`PLANE_STATUS`]; more instance
/// listings or more volume listings than the outage's loop ticks, or more attachment listings of one volume than
/// those ticks and the hosts' enrollment checks of that volume, fail [`PLANE_BOUND`], where the loop ticks are the
/// ticks that name the zone under the actor of a reconciler the shape runs in it ([`loop_zone`]), one of them that
/// its reconciler ran less than a tick period from its tick before or after it, inside the outage or past its
/// firing or its heal ([`crowded`]), fails [`PLANE_BOUND`] before the status rows are
/// counted against them, and each counted check of a
/// host and a volume (`Plane::enrolls`) must match one distinct attachment listing the zone double logged under
/// that host's enrollment check of that volume in the window (`Plane::checks`), or it fails
/// [`UNCHECKED_ENROLLMENT`]; a window with no closing
/// reading fails [`UNCOUNTED`], and so does a closing reading of provider calls, or of returned takeovers, below the
/// firing's; a provider call between the firing and the closing reading fails [`PLANE_CALL`];
/// and a census entry of the firing that the closing census lacks, whose host does not own the shard then, fails
/// [`CENSUS_DROPPED`]; and more instance listings or more volume listings in the first recovery window than the
/// loop's ticks in it, counted and read a tick period apart as the outage's are, fail [`PLANE_HEAL_BOUND`], and
/// fewer of either than those ticks fail [`UNCOUNTED`]: a tick's survey lists the zone's instances once and its
/// volumes once, so a first recovery window with fewer listings than the log's ticks in it, an empty one among
/// them, is no record of that window. A window in which the log holds no tick of the zone's loop is held to
/// neither count. The census is read at the firing and at the close alone, so an
/// entry dropped and restored between them passes. The report holds no record of the hosts' enrollment checks in
/// the first recovery window, so that window's attachment listings are counted and not bounded.
fn plane_verdict(plane: &super::degraded::Plane, report: &super::Report) -> Option<Verdict> {
    use crate::failover::zone_loop::tests::world::Event;
    let log = &report.degraded;
    let at = format!("zone {} fired {}", plane.zone, plane.fired);
    let mutating = |event: &Event| matches!(event, Event::Attach(..) | Event::Detach(..));
    if plane.during.iter().any(mutating) {
        return Some(fail(PLANE_CALL, at));
    }
    let outage = plane.fired..plane.healed.unwrap_or(log.end);
    let inside =
        |tick: &&super::degraded::Tick| tick.zone == plane.zone && outage.contains(&tick.round);
    let steps = || (log.ticks.iter().filter(inside)).flat_map(|tick| tick.steps.iter());
    if plane.refused > 0 || steps().any(|(kind, _)| kind.calls()) {
        return Some(fail(PLANE_ATTEMPT, at));
    }
    let repair = steps().find(|(kind, _)| *kind != super::degraded::Kind::Release);
    if let Some((kind, shard)) = repair {
        return Some(fail(
            PLANE_REPAIR,
            format!("{at}: {kind:?} of shard {shard}"),
        ));
    }
    // The outage's ticks are those of the zone's loops that the log holds inside it, a tick period apart for each
    // loop: each has one status row, and each allows one listing.
    let roster = Roster::of(&report.config);
    let looped = |tick: &&super::degraded::Tick| loop_zone(&roster, tick.actor) == Some(plane.zone);
    let ordered = ticks_in_order(log);
    let ticking = || ordered.iter().copied().filter(looped);
    if let Some((tick, before)) = crowded(ticking(), |tick| inside(&tick)) {
        let (actor, round) = (tick.actor, tick.round);
        let near = format!("{at} actor {actor} rounds {before} and {round}: two ticks of a period");
        return Some(fail(PLANE_BOUND, near));
    }
    let ticks = ticking().filter(inside).count();
    let incomplete = |listed: &(bool, bool)| *listed == (false, false);
    if plane.complete.len() != ticks || !plane.complete.iter().all(incomplete) {
        return Some(fail(PLANE_STATUS, at));
    }
    let mut listed: BTreeMap<Listing, u64> = BTreeMap::new();
    for event in &plane.during {
        let listing = match event {
            Event::Instances => (0, None),
            Event::Volumes => (1, None),
            Event::Attachments(volume) => (2, Some(*volume)),
            _ => continue,
        };
        *listed.entry(listing).or_default() += 1;
    }
    // Each enrollment allowance stands on one enrollment-check listing the zone double logged of its volume by its
    // host in the window, and no two allowances on the same listing.
    let mut logged = plane.checks.clone();
    for row in &plane.enrolls {
        let Some(found) = logged.iter().position(|check| check == row) else {
            let of = |rows: &[_]| rows.iter().filter(|other| *other == row).count();
            let (allowed, checks) = (of(&plane.enrolls), of(&plane.checks));
            let (host, volume) = (row.0.get(), row.1);
            let over = format!("{at}: host {host} volume {volume:?}: {allowed} over {checks}");
            return Some(fail(UNCHECKED_ENROLLMENT, over));
        };
        logged.swap_remove(found);
    }
    let bound = |listing: &Listing| {
        let checks = plane
            .enrolls
            .iter()
            .filter(|(_, of)| Some(*of) == listing.1);
        (ticks + checks.count()) as u64
    };
    if let Some((kind, count)) = listed.iter().find(|(kind, count)| **count > bound(kind)) {
        let over = format!("{at}: {kind:?} {count} over {}", bound(kind));
        return Some(fail(PLANE_BOUND, over));
    }
    let Some(close) = &plane.at_close else {
        return Some(fail(UNCOUNTED, at));
    };
    // A closing reading below the firing's is no count of the outage's provider calls or of its takeovers: both
    // counts only grow over a run.
    if close.creates < plane.at_fire.creates || close.taken < plane.at_fire.taken {
        return Some(fail(UNCOUNTED, at));
    }
    if close.creates > plane.at_fire.creates {
        return Some(fail(PLANE_CALL, at));
    }
    let kept = |entry: &(u32, u64)| close.census.contains(entry) || close.owners.contains(entry);
    if !plane.at_fire.census.iter().all(kept) {
        return Some(fail(CENSUS_DROPPED, at));
    }
    // The first recovery window holds one instance listing and one volume listing for each tick of the zone's loop
    // in it.
    if let (Some(healed), Some(first)) = (plane.healed, &plane.first) {
        let window = healed..healed.saturating_add(super::faults::RECOVERY_ROUNDS);
        let recovering =
            |tick: &&super::degraded::Tick| tick.zone == plane.zone && window.contains(&tick.round);
        if let Some((tick, before)) = crowded(ticking(), |tick| recovering(&tick)) {
            let (actor, round) = (tick.actor, tick.round);
            let near =
                format!("{at} actor {actor} rounds {before} and {round}: two ticks of a period");
            return Some(fail(PLANE_HEAL_BOUND, near));
        }
        let ticks = ticking().filter(recovering).count();
        let instances = first.iter().filter(|event| **event == Event::Instances);
        let volumes = first.iter().filter(|event| **event == Event::Volumes);
        let (instances, volumes) = (instances.count(), volumes.count());
        if instances > ticks || volumes > ticks {
            let over = format!("{at}: {instances} and {volumes} over {ticks}");
            return Some(fail(PLANE_HEAL_BOUND, over));
        }
        // Each tick's survey lists the zone's instances and its volumes once, so a window that holds fewer
        // listings of a kind than the ticks the log holds in it is no record of that window's requests.
        if instances < ticks || volumes < ticks {
            let under =
                format!("{at}: first recovery window: {instances} and {volumes} under {ticks}");
            return Some(fail(UNCOUNTED, under));
        }
    }
    None
}

/// The request bound of one reconciler over one span of a store window. The reconciler's ticks inside the span lie
/// a tick period apart, and a tick period from its tick before the span and its tick after it ([`crowded`]), each
/// sends on each key at most the reads and writes of its intended
/// operations (`Tick::allowed`), and the ticks' requests sum to the span's, so the reconciler sent no request
/// outside a tick. A tick whose plan holds a replacement step, which the table of intended operations does not
/// hold, reads `Unrun` by [`UNTABLED`].
fn span_verdict(
    report: &super::Report,
    actor: u32,
    (rounds, sent): &super::faults::Span,
    (rule, at): (&'static str, &str),
) -> Option<Verdict> {
    use crate::storage::store::Key;
    use crate::storage::store::sim::Sent;
    let log = &report.degraded;
    let mut ticked: BTreeMap<Key, Sent> = BTreeMap::new();
    let ticks = ticks_in_order(log).into_iter();
    let of_actor: Vec<_> = ticks.filter(|tick| tick.actor == actor).collect();
    let inside = |tick: &super::degraded::Tick| rounds.contains(&tick.round);
    // One tick's allowance bounds one tick period: requests logged as two ticks of a period are bounded by neither,
    // and the span's start or end between the two leaves them two ticks of one period.
    if let Some((tick, before)) = crowded(of_actor.iter().copied(), inside) {
        let near = format!(
            "{at} rounds {before} and {}: two ticks of a period",
            tick.round
        );
        return Some(fail(rule, near));
    }
    for tick in of_actor.into_iter().filter(|tick| inside(tick)) {
        if !scoped(report, tick) {
            let scope = format!("{at} round {}: a survey scope past its zone", tick.round);
            return Some(fail(rule, scope));
        }
        if let Some((key, sent)) = phantom(tick) {
            let stopped = format!("{at} round {} {key:?}: {sent:?}", tick.round);
            return Some(fail(rule, stopped));
        }
        match tick.over() {
            Err(()) => return Some(Verdict::Unrun(UNTABLED)),
            Ok(Some((key, sent))) => {
                let over = format!("{at} round {} {key:?}: {sent:?}", tick.round);
                return Some(fail(rule, over));
            }
            Ok(None) => {}
        }
        for (key, sent) in &tick.sent {
            let sum = ticked.entry(*key).or_default();
            sum.reads += sent.reads;
            sum.writes += sent.writes;
            sum.stopped += sent.stopped;
        }
    }
    let of_actor = sent.iter().filter(|((of, _), _)| *of == actor);
    let spanned: BTreeMap<Key, Sent> = of_actor.map(|((_, key), sent)| (*key, *sent)).collect();
    let stray = format!("{at} rounds {rounds:?}: requests outside a tick");
    (ticked != spanned).then(|| fail(rule, stray))
}

/// Whether `tick`'s survey scope is its zone's: it names the zone the shape gives its reconciler ([`of_loop`]),
/// its shards are the shards the fleet places in that zone, in placement order, and each volume it names is, for a
/// shard of that scope, the placement's volume or the active or spare volume of a version of the shard's record.
/// [`Tick::allowed`](super::degraded::Tick::allowed) grants the survey's reads from this scope, the zone's census
/// among them, so a tick that named another zone would be allowed that zone's census and no shard.
fn scoped(report: &super::Report, tick: &super::degraded::Tick) -> bool {
    let placed = report.shards.iter().map(|shard| &shard.placement);
    let placed: Vec<_> = placed
        .filter(|placement| placement.zone.0 == tick.zone)
        .collect();
    let shards = placed.iter().map(|placement| placement.shard.get());
    let named = |volume: &crate::failover::records::VolumeId, shard: u32| {
        let Some(placement) = placed
            .iter()
            .find(|placement| placement.shard.get() == shard)
        else {
            return false;
        };
        let mut histories = report.evidence.histories.iter();
        let recorded = histories
            .find(|(of, _)| of.get() == shard)
            .is_some_and(|(_, versions)| {
                versions.iter().any(|version| {
                    version.active == *volume
                        || version.spare.is_some_and(|(spare, _)| spare == *volume)
                })
            });
        placement.volume == *volume || recorded
    };
    of_loop(&Roster::of(&report.config), tick, tick.zone)
        && shards.eq(tick.shards.iter().copied())
        && (tick.volumes.iter()).all(|(volume, shard)| named(volume, *shard))
}

/// The first count row of `tick` that holds more stopped requests than reads and writes: a stopped request is one
/// of the row's reads and writes.
fn phantom(
    tick: &super::degraded::Tick,
) -> Option<(crate::storage::store::Key, crate::storage::store::sim::Sent)> {
    let mut rows = tick.sent.iter();
    let row = rows.find(|(_, sent)| sent.stopped > sent.reads + sent.writes);
    row.copied()
}

/// The first tick of reconciler `actor` at or after `healed`, the round a store window healed at, by round and by log
/// order within one round.
fn resumed(
    log: &super::degraded::DegradedLog,
    actor: u32,
    healed: u64,
) -> Option<&super::degraded::Tick> {
    let ticks = ticks_in_order(log).into_iter();
    let mut resumed = ticks.filter(|tick| tick.actor == actor && tick.round >= healed);
    resumed.next()
}

/// The reconcilers a store window faults: those its episode reaches among the actors from `members` to the serving
/// duties' actors (`DUTY_ACTORS`) that the run's ticks or the window's counts name. The window's counts also hold
/// the serving duties' actors, from `DUTY_ACTORS` up to `restarting::OWNER_ACTORS`, which `owner_verdict` judges,
/// and the owner processes' actors from there on, which `restart_verdict` and `takeover_verdict` judge.
fn faulted(
    window: &super::faults::Window,
    log: &super::degraded::DegradedLog,
    members: u32,
) -> BTreeSet<u32> {
    let spans = [window.during(), window.first()];
    let counted = spans.into_iter().flatten();
    let counted = counted.flat_map(|(_, sent)| sent.into_iter().map(|((actor, _), _)| actor));
    let actors = log.ticks.iter().map(|tick| tick.actor).chain(counted);
    let reconciler = |actor: u32| (members..super::DUTY_ACTORS).contains(&actor);
    actors
        .filter(|&actor| reconciler(actor) && window.reach.holds(actor))
        .collect()
}

/// The request bounds of one store window, for each reconciler it faults: the fault span, from the firing to the
/// heal or to the end of the run for a window that never healed, by [`FAULT_BOUND`], and then the first recovery
/// window and the reconciler's first tick at or after the heal, which a latency charge can defer past that window,
/// by [`HEAL_BOUND`]; that tick is the reconciler's one tick of its period, so a second one less than a tick period
/// before or after it ([`crowded`]) fails [`HEAL_BOUND`] too. Each span reads its ticks against the reconciler's
/// whole run, so two ticks of one period that the heal parts fail [`FAULT_BOUND`], and two that the end of the first
/// recovery window parts fail [`HEAL_BOUND`]. An outage stops every request of an actor it reaches, so a request of
/// a faulted reconciler that passed its reach in the fault span of an outage fails [`FAULT_BOUND`]. A window the
/// report holds open fails [`UNCOUNTED`]. Behind those bounds, a first recovery window that counts fewer reads,
/// writes or stopped requests of an actor and a key than the ticks the log holds in its rounds sent on them fails
/// [`UNCOUNTED`] too: the window's counts are every actor's and the fleet logs every reconciler's ticks, so the
/// counts of a window the fleet took hold each tick's requests, whichever actors the window faults. A later
/// snapshot equal to the snapshot of the heal, a window of no request, fails there wherever a reconciler ticked
/// in the window's rounds. The serving duties' and the owner processes' rows of that window stand beside no log
/// of their rounds and are read against none.
fn window_verdict(
    window: &super::faults::Window,
    report: &super::Report,
    members: u32,
) -> Option<Verdict> {
    use crate::storage::store::Key;
    use crate::storage::store::sim::Sent;
    let log = &report.degraded;
    let Some(during) = window.during() else {
        let at = format!("{:?} fired {}", window.action, window.fired);
        return Some(fail(UNCOUNTED, at));
    };
    let first = window.first();
    for actor in faulted(window, log, members) {
        let at = format!("{:?} fired {} actor {actor}", window.action, window.fired);
        if let Some(failed) = span_verdict(report, actor, &during, (FAULT_BOUND, &at)) {
            return Some(failed);
        }
        // An outage stops every request of an actor it reaches before the request reaches the store.
        let outage = window.action == super::faults::Action::Outage;
        let passed =
            (during.1.iter()).find(|((of, _), sent)| outage && *of == actor && sent.passed() > 0);
        if let Some(((_, key), sent)) = passed {
            let reached = format!("{at} {key:?}: {sent:?}: a request passed the outage");
            return Some(fail(FAULT_BOUND, reached));
        }
        let closed = first.as_ref();
        let failed = closed.and_then(|first| span_verdict(report, actor, first, (HEAL_BOUND, &at)));
        if failed.is_some() {
            return failed;
        }
        let late = window.healed().and_then(|healed| {
            let tick = resumed(log, actor, healed)?;
            let inside = closed.is_some_and(|(rounds, _)| rounds.contains(&tick.round));
            (!inside).then_some(tick)
        });
        // The tick judged past the first recovery window is the reconciler's one tick of its period: a second one
        // of that period would take its requests, or stand in its place.
        let twice = late.and_then(|late| {
            let of_actor = ticks_in_order(log).into_iter();
            let of_actor = of_actor.filter(|tick| tick.actor == actor);
            crowded(of_actor, |tick| std::ptr::eq(tick, late))
        });
        if let Some((tick, before)) = twice {
            let near = format!(
                "{at} rounds {before} and {}: two ticks of a period",
                tick.round
            );
            return Some(fail(HEAL_BOUND, near));
        }
        if let Some(tick) = late.filter(|tick| !scoped(report, tick)) {
            let scope = format!("{at} round {}: a survey scope past its zone", tick.round);
            return Some(fail(HEAL_BOUND, scope));
        }
        if let Some((tick, (key, sent))) = late.and_then(|tick| Some((tick, phantom(tick)?))) {
            let stopped = format!("{at} round {} {key:?}: {sent:?}", tick.round);
            return Some(fail(HEAL_BOUND, stopped));
        }
        match late.map(|tick| (tick, tick.over())) {
            Some((_, Err(()))) => return Some(Verdict::Unrun(UNTABLED)),
            Some((tick, Ok(Some((key, sent))))) => {
                let over = format!("{at} round {} {key:?}: {sent:?}", tick.round);
                return Some(fail(HEAL_BOUND, over));
            }
            _ => {}
        }
    }
    // The first recovery window's counts are every actor's, so they hold each request a reconciler's tick logged in
    // the window's rounds, whichever reconciler ticked.
    let (rounds, sent) = first?;
    let mut ticked: BTreeMap<(u32, Key), Sent> = BTreeMap::new();
    for tick in (log.ticks.iter()).filter(|tick| rounds.contains(&tick.round)) {
        for (key, sent) in &tick.sent {
            let sum = ticked.entry((tick.actor, *key)).or_default();
            sum.reads = sum.reads.saturating_add(sent.reads);
            sum.writes = sum.writes.saturating_add(sent.writes);
            sum.stopped = sum.stopped.saturating_add(sent.stopped);
        }
    }
    let counted = |at: &(u32, Key)| {
        let row = sent.iter().find(|(of, _)| of == at);
        row.map(|(_, sent)| *sent).unwrap_or_default()
    };
    let (&(actor, key), logged) = ticked.iter().find(|(at, logged)| {
        let counted = counted(at);
        counted.reads < logged.reads
            || counted.writes < logged.writes
            || counted.stopped < logged.stopped
    })?;
    let at = format!("{:?} fired {}", window.action, window.fired);
    let under = format!(
        "{at}: first recovery window: actor {actor} {key:?}: {:?} under the ticks' {logged:?}",
        counted(&(actor, key))
    );
    Some(fail(UNCOUNTED, under))
}

/// The dependency-fault judgments of a run, in order. A request count above [`COUNT_CEILING`] fails [`UNCOUNTED`]
/// ([`ranged`]), and so does a window or control-plane outage that closes before it fired ([`unclosed`]). Then a
/// restart, takeover or successive cell's judgment of its owner-process incarnations ([`restart_verdict`],
/// [`takeover_verdict`], [`successive_verdict`]), which runs in a cell with no store window too, over the whole run.
/// Then, in every run, shard rows other than the shape's shards, or in a run whose reconcilers run settled rows
/// other than one a shard row, by [`SHARD_ROWS`] ([`unlisted`]): a cell's judgment that read fewer rows than the
/// shape's shards fails here.
/// Then, in a run with a control-plane or store window and in every drawn-cycles run, whatever its root drew: a row
/// of a store window's fault span or first recovery
/// window with more stopped requests than reads and writes, by [`UNCOUNTED`] ([`overstopped`]), which runs behind
/// the cells' judgments, so a cell fails such a row of its owner processes by its own bound; a control-plane window
/// of a zone its script fires no outage for, by [`UNSCRIPTED`], or one that fired in another round than its
/// episode's logged firing, or that fired or healed past the run's end or outside its drawn round's span, by
/// [`UNFIRED`] ([`unscripted_plane`], [`window_fired_by_trigger`]), or a drawn-cycles one that holds no first
/// recovery window, by [`UNCOUNTED`] ([`unscripted_plane`]); each control-plane window's contract and
/// listing bound, and a first recovery window with fewer listings than its ticks, by [`UNCOUNTED`]
/// (`plane_verdict`); each store window's request bounds for the reconcilers it faults, and a first recovery
/// window that counts fewer requests than its rounds' ticks logged, by [`UNCOUNTED`] (`window_verdict`); each
/// store window's contract, request bounds and release for the serving duties it faults (`owner_verdict`); a store
/// window that is not its script's episode, by [`UNSCRIPTED`], or one that fired in another round than its
/// episode's logged firing, or that fired or healed past the run's end or outside its drawn round's span, by
/// [`UNFIRED`] ([`unscripted_window`], [`window_fired_by_trigger`]), or a drawn-cycles one that holds no first
/// recovery window, by [`UNCOUNTED`] ([`unscripted_window`]); the stuck-enrollment
/// scenario's host window (`enroll_verdict`); ticks of one round and actor whose steps, each tick's followed by its
/// refused `End`s, in log order, are not that round's and actor's outcome rows, a tick that did not actuate and
/// holds a step or a refused `End`, an outcome row outside a tick, or a count of reservations or census releases
/// other than the rows that advanced, by [`UNPLANNED`] ([`unplanned`]); behind those judgments, a tick under an
/// actor that is no reconciler's of the shape, or that names another zone than its reconciler's, by [`STRAY_TICK`]
/// ([`stray_tick`]), then a second tick of one round and reconciler, by [`TICKED_TWICE`] ([`twice_ticked`]); and a
/// shard that did not end served with an enrolled standby
/// and carries no `VolumeImpaired` or `CorrelatedHold` blocker, by [`UNRECOVERED`], or carries one of the two while
/// the report's volume log, or its script and receipts (`Report::end_faults`), hold its fault not in force
/// ([`in_force`]), by [`UNEXCUSED`], the first such shard in the report's order ([`unserved`]). The request bound is
/// one request per intended operation of each tick, read from the reconciler's own counts at its `Faulted` reach.
/// `None` covers a run whose judgments all hold and a run that is neither a restart, a takeover nor a successive cell
/// nor a drawn-cycles run and has no window; `hosts::expected` tells the two apart by the scenario's witnesses. A
/// drawn-cycles run whose rounds opened no window gives the judgments of the windows nothing to read, and every
/// other judgment of that list reads it as it reads a run that drew a window: the two [`UNSCRIPTED`] judgments
/// against its root's drawn rounds ([`unscripted_plane`], [`unscripted_window`]), [`UNPLANNED`] over its ticks and
/// its outcome rows, the two tick rules, and [`UNRECOVERED`] and [`UNEXCUSED`] over its unserved shards. A run of
/// another scenario with no window that logs ticks is read against [`STRAY_TICK`] and [`TICKED_TWICE`] alone: its
/// ticks' steps and refused `End`s are not read by [`UNPLANNED`], and its unserved shards are read by neither
/// [`UNRECOVERED`] nor [`UNEXCUSED`] here. F5 judges those shards, by the same reading of the two blockers
/// ([`settled`]).
pub(crate) fn degraded(report: &super::Report) -> Option<Verdict> {
    if let Some(failed) = ranged(report).or_else(|| unclosed(report)) {
        return Some(failed);
    }
    let failed = restart_verdict(report).or_else(|| takeover_verdict(report));
    if let Some(failed) = failed.or_else(|| successive_verdict(report)) {
        return Some(failed);
    }
    if let Some(failed) = unlisted(report) {
        return Some(failed);
    }
    let log = &report.degraded;
    // A drawn-cycles report is read by every judgment below, whatever its root drew. A report of another scenario
    // that holds no window is read against the stray-tick rule and the one-tick rule alone.
    let drawn = report.config.scenario == super::hosts::Scenario::Cycles;
    if !drawn && log.planes.is_empty() && log.windows.is_empty() {
        return stray_tick(report).or_else(|| twice_ticked(report));
    }
    if let Some(failed) = overstopped(report) {
        return Some(failed);
    }
    if let Some(failed) = unscripted_plane(report) {
        return Some(failed);
    }
    let failed = (log.planes.iter()).find_map(|plane| plane_verdict(plane, report));
    if failed.is_some() {
        return failed;
    }
    let members = report.config.shape.members();
    let failed = (log.windows.iter()).find_map(|window| window_verdict(window, report, members));
    if failed.is_some() {
        return failed;
    }
    let failed = (log.windows.iter()).find_map(|window| owner_verdict(window, report));
    if failed.is_some() {
        return failed;
    }
    if let Some(failed) = unscripted_window(report) {
        return Some(failed);
    }
    let failed = (log.windows.iter()).find_map(|window| enroll_verdict(window, report));
    if failed.is_some() {
        return failed;
    }
    if let Some(failed) = unplanned(report) {
        return Some(failed);
    }
    if let Some(failed) = stray_tick(report).or_else(|| twice_ticked(report)) {
        return Some(failed);
    }
    unserved(report).into_iter().next()
}

/// The failure of each shard that ends unserved in a dependency-fault run, in the order of the report's settled
/// shards: [`UNRECOVERED`] with no `VolumeImpaired` or `CorrelatedHold` blocker, and [`UNEXCUSED`] under one of the
/// two whose fault is not in force ([`in_force`]). A shard that ends unserved under a volume-side blocker F5 leaves
/// carried is F5's to judge while the fault behind the blocker is in force: an impaired volume with no heal, or a
/// correlated hold the operator has not released.
fn unserved(report: &super::Report) -> Vec<Verdict> {
    let settled = report.evidence.settled.iter();
    let unserved = settled
        .filter(|settled| !settled.served && !super::lost::silent_to_the_end(report, settled));
    let faults = (&report.volumes, &report.end_faults());
    let failed = unserved.filter_map(|settled| {
        let shard = settled.shard.get();
        match settled.blocker.filter(|&blocker| standing(blocker)) {
            None => Some(fail(UNRECOVERED, format!("shard {shard}"))),
            Some(blocker) if !in_force(faults, shard, blocker) => {
                Some(fail(UNEXCUSED, format!("shard {shard} {blocker:?}")))
            }
            Some(_) => None,
        }
    });
    failed.collect()
}

/// The first [`UNEXCUSED`] failure among the shards that end unserved, which [`degraded`] does not reach when an
/// [`UNRECOVERED`] shard stands ahead of it. `hosts::outcome` reads it where a failed prober premise accounts for
/// the unrecovered shard and not for a blocker whose fault lapsed.
pub(crate) fn unexcused(report: &super::Report) -> Option<Verdict> {
    let mut failed = unserved(report).into_iter();
    failed.find(|failed| failed.rule() == Some(UNEXCUSED))
}

/// The shards for which a status row of an actuated tick inside `rounds` named `blocker`: a run of rows that
/// started before `rounds` counts when one of its ticks falls inside. The tick is one of the loops of the zone the
/// report places the shard in ([`of_loop`]): a status row of a shard is its own zone's loop's, so a tick under
/// another actor carries none, and a tick of another zone's loop that lists the shard carries none of it. The fleet
/// writes the run and the blocker log's entry from one status row (`Fleet::collect`), a run where the row names
/// another blocker than the shard's row before it and an entry there too, so a shard's entries name the blockers
/// of its runs, one entry a run, in the order of the runs: a run counts only for a shard whose entries do. The two
/// logs share no round and no sequence, so a run moved to other rounds with its entry kept reads as it did.
pub(crate) fn named(
    report: &super::Report,
    blocker: crate::failover::zone_loop::status::Blocker,
    rounds: std::ops::Range<u64>,
) -> BTreeSet<u32> {
    let ticks = &report.degraded.ticks;
    let entered = |shard: u32| {
        let entries = report.recon.blockers.iter();
        let entries = entries.filter(|(_, of, ..)| *of == shard);
        let runs = report.recon.runs.iter().filter(|(of, ..)| *of == shard);
        (entries.map(|&(_, _, entry, _)| entry)).eq(runs.map(|&(_, of, ..)| of))
    };
    let placed = |shard: u32| {
        let mut cells = report.shards.iter().map(|cell| &cell.placement);
        cells.find(|cell| cell.shard.get() == shard)
    };
    let roster = Roster::of(&report.config);
    let runs = report.recon.runs.iter();
    let inside = runs.filter(|(shard, of, from, to)| {
        let row = |tick: &&super::degraded::Tick| {
            let looped = placed(*shard).is_some_and(|cell| of_loop(&roster, tick, cell.zone.0));
            let of_shard = looped && tick.actuated && tick.shards.contains(shard);
            let in_run = tick.round >= *from && to.is_none_or(|to| tick.round < to);
            of_shard && in_run && rounds.contains(&tick.round)
        };
        *of == blocker && entered(*shard) && ticks.iter().any(|tick| row(&tick))
    });
    inside.map(|(shard, ..)| *shard).collect()
}

/// Whether the run holds a dependency fault, every fault healed and every first recovery window closed.
fn healed(log: &super::degraded::DegradedLog) -> bool {
    let planes = (log.planes.iter()).all(|plane| plane.healed.is_some() && plane.first.is_some());
    let windows = log.windows.iter().all(|window| window.first().is_some());
    !(log.planes.is_empty() && log.windows.is_empty()) && planes && windows
}

/// Whether `tick` is a tick of a loop of `zone`: it names that zone under the actor of a reconciler
/// in it ([`loop_zone`]). A tick that names the zone under a host's actor
/// or under another zone's reconciler is no tick of the zone's loops, whatever its plan holds.
pub(crate) fn of_loop(roster: &Roster, tick: &super::degraded::Tick, zone: u16) -> bool {
    tick.zone == zone && loop_zone(roster, tick.actor) == Some(zone)
}

/// Whether the loop designated a host after a loss, for one of `shards` when given, at or after round `from`, by a
/// row of the reconcilers' log that the run bears out: a tick of the loop of the shard's zone ([`of_loop`]) planned
/// the designation of its shard in the row's round, and the shard's record history holds a version that names the
/// row's host standby after a version that names another host or none.
fn designated(report: &super::Report, shards: Option<&BTreeSet<u32>>, from: u64) -> bool {
    use super::degraded::Kind;
    let roster = Roster::of(&report.config);
    let planned = |shard: u32, round: u64| {
        let step = (Kind::Designate, shard);
        let mut placed = report.shards.iter().map(|of| &of.placement);
        let placed = placed.find(|placement| placement.shard.get() == shard);
        let mut ticks = report.degraded.ticks.iter();
        placed.is_some_and(|placement| {
            ticks.any(|tick| {
                let of_zone = of_loop(&roster, tick, placement.zone.0);
                of_zone && tick.round == round && tick.steps.contains(&step)
            })
        })
    };
    let recorded = |shard: u32, host: u64| {
        let mut histories = report.evidence.histories.iter();
        let versions = histories.find(|(of, _)| of.get() == shard);
        versions.is_some_and(|(_, versions)| {
            versions.windows(2).any(|pair| {
                let names = |at: usize| pair[at].standby.is_some_and(|named| named.get() == host);
                !names(0) && names(1)
            })
        })
    };
    (report.recon.designations.iter()).any(|d| {
        let of = shards.is_none_or(|shards| shards.contains(&d.shard));
        let borne = planned(d.shard, d.round) && recorded(d.shard, d.host);
        d.after_loss && d.round >= from && of && borne
    })
}

/// Whether each store window healed and a reconciler it faults sent a read or a write on its first tick at or after
/// the heal, the tick [`HEAL_BOUND`] judges.
fn recovery_request(report: &super::Report) -> bool {
    let log = &report.degraded;
    let members = report.config.shape.members();
    log.windows.iter().all(|window| {
        let Some(healed) = window.healed() else {
            return false;
        };
        let mut actors = faulted(window, log, members).into_iter();
        actors.any(|actor| {
            let tick = resumed(log, actor, healed);
            tick.is_some_and(|tick| {
                tick.sent
                    .iter()
                    .any(|(_, sent)| sent.reads > 0 || sent.writes > 0)
            })
        })
    })
}

/// Whether a tick of a reconciler that a latency window faults ran inside the window and the reconciler's next
/// tick ran more than one tick period later, with a charge of the log (`DegradedLog::charges`) that explains the
/// gap: the fleet took it from that reconciler in the first tick's round, it is the window's rounds for each request
/// the first tick sent, and it ends inside the tick period before the second tick, the first tick the reconciler
/// runs once it has waited the charge out. The two are the charged tick and the tick its charge deferred.
fn deferred_tick(report: &super::Report) -> bool {
    use super::reconcile::TICK_ROUNDS;
    let log = &report.degraded;
    let members = report.config.shape.members();
    let ordered = ticks_in_order(log);
    log.windows.iter().any(|window| {
        let super::faults::Action::Latency(latency) = window.action else {
            return false;
        };
        let Some((rounds, _)) = window.during() else {
            return false;
        };
        faulted(window, log, members).into_iter().any(|actor| {
            let of_actor: Vec<_> = (ordered.iter())
                .filter(|tick| tick.actor == actor)
                .collect();
            of_actor.windows(2).any(|pair| {
                let (first, next) = (pair[0].round, pair[1].round);
                // The witness runs before the judgment's count ceiling (`ranged`), so the sums are checked.
                let requests = (pair[0].sent.iter()).try_fold(0u64, |sum, (_, sent)| {
                    sum.checked_add(sent.reads)?.checked_add(sent.writes)
                });
                let drawn = requests.and_then(|requests| requests.checked_mul(latency));
                let charged = (log.charges.iter()).any(|&(of, at, charge)| {
                    // The next tick runs at the charge's end or less than a tick period after it, read as a
                    // difference so that the last round a report can hold has no sum past it.
                    let waited = at.checked_add(charge).is_some_and(|until| {
                        (next.checked_sub(until)).is_some_and(|wait| wait < TICK_ROUNDS)
                    });
                    (of, at) == (actor, first) && charge > 0 && Some(charge) == drawn && waited
                });
                rounds.contains(&first) && next - first > TICK_ROUNDS && charged
            })
        })
    })
}

/// Whether the loop designated a host after a loss, for a shard whose seeded owner or standby a crash of the run's
/// script ([`scripted`]) takes down, at or after every store window's heal.
fn repaired(report: &super::Report) -> bool {
    let heals = report.degraded.windows.iter().map(|window| window.healed());
    let heals: Option<Vec<u64>> = heals.collect();
    let last = heals.and_then(|heals| heals.into_iter().max());
    let script = scripted(report);
    let crashed = |member: usize| {
        (script.iter()).any(|(action, reach, _)| {
            *action == super::faults::Action::Crash && reach.holds(member as u32)
        })
    };
    let placed = report.shards.iter().map(|shard| &shard.placement);
    let lost: BTreeSet<u32> = placed
        .filter(|placement| crashed(placement.owner) || crashed(placement.standby))
        .map(|placement| placement.shard.get())
        .collect();
    last.is_some_and(|last| designated(report, Some(&lost), last))
}

/// The control-plane outage scenario requires a zone-loop tick during each outage.
/// For each healed plane, the takeover count uses `at_close` as its baseline.
pub(crate) fn plane_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use crate::failover::zone_loop::status::Blocker;
    let planes = &report.degraded.planes;
    // A tick of the zone's loop that the log holds inside the outage.
    let roster = Roster::of(&report.config);
    let ticked = planes.iter().all(|plane| {
        let outage = plane.fired..plane.healed.unwrap_or(report.degraded.end);
        let mut ticks = report.degraded.ticks.iter();
        ticks.any(|tick| of_loop(&roster, tick, plane.zone) && outage.contains(&tick.round))
    });
    let moved = |shard: u32, from: u64, to: u64| {
        let mut histories = report.evidence.histories.iter();
        let history = histories.find(|(of, _)| of.get() == shard);
        history.is_some_and(|(_, versions)| {
            let mut owners = versions.iter().map(|version| version.owner.get());
            owners.any(|owner| owner == from) && owners.any(|owner| owner == to)
        })
    };
    let took = planes.iter().all(|plane| {
        let close = plane.at_close.as_ref().filter(|_| plane.healed.is_some());
        close
            .zip(plane.at_end.as_ref())
            .is_some_and(|(close, end)| {
                let owners = close.owners.iter();
                let changed: Vec<_> = owners
                    .filter_map(|(shard, from)| {
                        let mut later = end.owners.iter();
                        let (_, to) = later.find(|(of, to)| of == shard && to != from)?;
                        Some((*shard, *from, *to))
                    })
                    .collect();
                let taken = end.taken.checked_sub(close.taken);
                let counted =
                    taken.is_some_and(|taken| taken >= 1 && taken as usize == changed.len());
                counted && (changed.iter()).all(|(shard, from, to)| moved(*shard, *from, *to))
            })
    });
    let deferred = planes.iter().all(|plane| {
        plane.healed.is_some_and(|healed| {
            // The outage defers the attach of a shard of its own zone.
            let cells = report.shards.iter().map(|cell| &cell.placement);
            let cells = cells.filter(|cell| cell.zone.0 == plane.zone);
            let placed: BTreeSet<u32> = cells.map(|cell| cell.shard.get()).collect();
            let mut waiting = named(report, Blocker::LossUnconfirmed, plane.fired..healed);
            waiting.retain(|shard| placed.contains(shard));
            !waiting.is_empty() && designated(report, Some(&waiting), healed)
        })
    });
    vec![
        (healed(&report.degraded), FAULT_HEALED),
        (ticked, PLANE_TICKED),
        (took, PLANE_TAKEOVER),
        (deferred, ATTACH_DEFERRED),
    ]
}

/// The witnesses of the store outage scenario: every fault healed and its first recovery window closed; a
/// `StoreUnavailable` status row on a tick inside each outage; a request of the faulted reconciler on its first
/// tick after each heal; and a designation after the last heal.
pub(crate) fn store_outage_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use crate::failover::zone_loop::status::Blocker;
    let blocked = report.degraded.windows.iter().all(|window| {
        let rounds = window.during().map(|(rounds, _)| rounds);
        rounds.is_some_and(|rounds| !named(report, Blocker::StoreUnavailable, rounds).is_empty())
    });
    vec![
        (healed(&report.degraded), FAULT_HEALED),
        (blocked, STORE_BLOCKED),
        (recovery_request(report), RECOVERY_REQUEST),
        (repaired(report), REPAIRED_AFTER_HEAL),
    ]
}

/// The witnesses of the store latency scenario: every fault healed and its first recovery window closed; a tick a
/// latency charge deferred, read from the fleet's count and from the charged reconciler's tick rounds
/// ([`deferred_tick`]); a request of the faulted reconciler on its first tick after each heal; and a
/// designation after the last heal.
pub(crate) fn store_latency_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    vec![
        (healed(&report.degraded), FAULT_HEALED),
        (
            report.degraded.delayed >= 1 && deferred_tick(report),
            LATENCY_DEFERRED,
        ),
        (recovery_request(report), RECOVERY_REQUEST),
        (repaired(report), REPAIRED_AFTER_HEAL),
    ]
}

pub(crate) const ENROLL_BOUND: &str = "a host inside its store outage sent a request that passed its reach or more than one request a tick of its enrollment wait, or the loop designated it standby of the shard its attach waits for";
pub(crate) const ENROLL_HELD: &str = "witness enrollment-held missing";
pub(crate) const DETACH_REQUESTED: &str = "witness detach-requested missing";
pub(crate) const RELEASE_PLANNED: &str = "witness release-planned missing";

/// The judgment of the store window of the stuck-enrollment scenario (`hosts::Scenario::EnrollOutage`), `None` for
/// every other window: the outage of the host whose attach waits for its enrollment. A window with no closing counts
/// fails [`UNCOUNTED`]. Each period of the host's enrollment wait, one a tick of the zone's loop, ends at its role
/// read's first request, which the outage stops; so a request of the host that passed its reach, more requests than
/// the ticks of the span, a write, a request on a key other than the waiting shard's volume record and the zone's
/// shard records, or a designation of the host for the shard before the heal, which needs its enrolled pair, fails
/// [`ENROLL_BOUND`].
fn enroll_verdict(window: &super::faults::Window, report: &super::Report) -> Option<Verdict> {
    use super::degraded::{STUCK_CELL, STUCK_HOST, STUCK_HOST_ID};
    let stuck = report.config.scenario == super::hosts::Scenario::EnrollOutage;
    let actor = STUCK_HOST as u32;
    if !stuck || window.reach != super::faults::Reach::Listed(vec![actor]) {
        return None;
    }
    let at = format!("{:?} fired {} actor {actor}", window.action, window.fired);
    let Some((rounds, sent)) = window.during() else {
        return Some(fail(UNCOUNTED, at));
    };
    let of_host = sent.iter().filter(|((of, _), _)| *of == actor);
    let (requests, passed) = (of_host.clone()).fold((0, 0), |(requests, passed), (_, sent)| {
        (requests + sent.reads + sent.writes, passed + sent.passed())
    });
    // The wait's requests are role reads: reads of the waiting shard's volume record, and of its zone's shard
    // records, with no write and no other key.
    let waiting = crate::storage::store::Key::Volume(report.shards[STUCK_CELL].placement.volume);
    let zone = report.shards[STUCK_CELL].placement.zone;
    let zoned = |of: &crate::net::ownership::Shard| {
        let mut placed = report.shards.iter().map(|shard| &shard.placement);
        placed.any(|placement| placement.shard == *of && placement.zone == zone)
    };
    let foreign = of_host.clone().any(|((_, key), sent)| {
        let role = match key {
            crate::storage::store::Key::Shard(of) => zoned(of),
            key => *key == waiting,
        };
        !role || sent.writes > 0
    });
    let ticks = (rounds.end - rounds.start).div_ceil(super::reconcile::TICK_ROUNDS);
    let shard = report.shards[STUCK_CELL].placement.shard.get();
    let designated = (report.recon.designations.iter())
        .any(|d| d.host == STUCK_HOST_ID && d.shard == shard && d.round < rounds.end);
    (passed > 0 || requests > ticks || designated || foreign).then(|| {
        let over = format!("{at}: {requests} requests, {passed} passed, over {ticks} ticks");
        fail(ENROLL_BOUND, over)
    })
}

/// The witnesses of the stuck-enrollment scenario: every fault healed and its first recovery window closed; a
/// read of the waiting shard's volume record by the host that its outage stopped; a tick whose plan holds the detach
/// of the shard's ended attach, with the detach request the loop counted for the stuck host; and a tick in a later
/// round whose plan holds the release of that attach entry. Both ticks are a reconciler's of the shard's zone. A
/// report that holds no row of the waiting shard reaches none of the three that read it.
pub(crate) fn enroll_outage_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use super::degraded::{Kind, STUCK_CELL, STUCK_HOST, STUCK_HOST_ID};
    use super::reconcile::Reclaim;
    let log = &report.degraded;
    let actor = STUCK_HOST as u32;
    // The waiting shard's row gives its volume, its number and its zone, which the last three witnesses read.
    let Some(stuck) = report.shards.get(STUCK_CELL) else {
        return vec![
            (healed(log), FAULT_HEALED),
            (false, ENROLL_HELD),
            (false, DETACH_REQUESTED),
            (false, RELEASE_PLANNED),
        ];
    };
    let stuck = &stuck.placement;
    // The held enrollment is the wait's role read the outage stopped: a read of the waiting shard's volume record.
    let waiting = crate::storage::store::Key::Volume(stuck.volume);
    let held = log.windows.iter().any(|window| {
        let during = window.during();
        during.is_some_and(|(_, sent)| {
            (sent.iter()).any(|((of, key), sent)| {
                (*of, *key) == (actor, waiting) && sent.reads > 0 && sent.stopped > 0
            })
        })
    });
    let shard = stuck.shard.get();
    // The loop that plans for the shard is its zone's.
    let zone = stuck.zone.0;
    // The ticks in the order they ran, so the release's tick is later than the detach's by round.
    let ordered = ticks_in_order(log);
    let roster = Roster::of(&report.config);
    let plans = |kind: Kind| {
        let mut ticks = (ordered.iter()).filter(|tick| of_loop(&roster, tick, zone));
        let tick = ticks.find(|tick| tick.steps.contains(&(kind, shard)))?;
        Some(tick.round)
    };
    let detach = plans(Kind::Detach);
    let mut reclaims = report.recon.reclaims.iter();
    let requested = reclaims.any(|row| *row == (shard, Reclaim::Detach, STUCK_HOST_ID));
    let released =
        (detach.zip(plans(Kind::ReleaseAttach))).is_some_and(|(detach, release)| release > detach);
    vec![
        (healed(log), FAULT_HEALED),
        (held, ENROLL_HELD),
        (detach.is_some() && requested, DETACH_REQUESTED),
        (released, RELEASE_PLANNED),
    ]
}

pub(crate) const OWNER_ACK_IN_FAULT: &str = "an owner acknowledged an INVALIDATE while a store outage or unknown-reply window of its serving duties was open";
pub(crate) const OWNER_ACK_UNCOMMITTED: &str = "an owner acknowledged an INVALIDATE with no acknowledged commit of its coverage page after the hold that carries the entry";
pub(crate) const OWNER_STOPPED: &str = "a faulted owner's serving duties ended at an exit";
pub(crate) const OWNER_MISSED: &str = "a faulted owner did not serve a GET of an object it holds with the object's exact bytes within the settle rounds";
pub(crate) const OWNER_FILL: &str =
    "a faulted owner did not publish its FILL during its store fault";
pub(crate) const OWNER_STORE: &str = "the store double counted a request on a shard's records that no actor's reach passed, or that a faulted owner passed during its store outage";
pub(crate) const OWNER_BOUND: &str = "a faulted owner sent requests other than one record view and one coverage read and write a view period during its store fault";
pub(crate) const OWNER_HEAL_BOUND: &str = "a faulted owner sent more than one request of a record, or a request other than its record views and coverage requests, in the first recovery window";
pub(crate) const OWNER_UNRELEASED: &str = "a held INVALIDATE was not acknowledged after the heal by one acknowledged commit of its coverage page within the release periods";
pub(crate) const OWNER_ORDER: &str =
    "a shard's held INVALIDATEs were acknowledged out of the order they were held";
pub(crate) const OWNER_SERVED_HELD: &str =
    "a faulted owner served an object whose INVALIDATE it held during its store fault";
pub(crate) const OWNER_UNJUDGED: &str = "a faulted shard lacks the two held INVALIDATEs, the FILL or the store counts its judgment reads";
pub(crate) const OWNER_REWRITE: &str = "a faulted owner sent more coverage writes during its store outage or unknown-reply window than one for each hold of an unresolved write";

/// The cell whose serving duties store actor `actor` is, and that cell's shard.
fn owner_cell(report: &super::Report, actor: u32) -> Option<&super::ShardReport> {
    let at = actor.checked_sub(super::DUTY_ACTORS)? as usize;
    report.shards.get(at)
}

fn owners(window: &super::faults::Window, report: &super::Report) -> Vec<u32> {
    let actors = (0..report.shards.len()).map(super::duty_actor);
    actors.filter(|&actor| window.reach.holds(actor)).collect()
}

/// One owner actor's requests in `sent` on its shard's records: the volume-record and the shard-record counts and
/// the reads and writes of the coverage page its shard's holds name, or the first request on another key, another
/// coverage page of the shard included, or the first held-page row whose counts take a sum past `u64`. The sums are
/// checked because the serving witnesses call this before the judgment's count ceiling ([`ranged`]).
fn owner_requests(
    report: &super::Report,
    actor: u32,
    sent: &[(
        (u32, crate::storage::store::Key),
        crate::storage::store::sim::Sent,
    )],
) -> Result<[crate::storage::store::sim::Sent; 3], String> {
    use crate::storage::store::Key;
    use crate::storage::store::sim::Sent;
    let Some(shard) = owner_cell(report, actor) else {
        return Err(format!("actor {actor} of no cell"));
    };
    let of_shard = shard.placement.shard.get();
    let holds = report.degraded.serving.holds.iter();
    let held: Vec<Key> = (holds.filter(|hold| hold.shard == of_shard))
        .map(|hold| hold.page)
        .collect();
    let [mut volume, mut record, mut pages] = [Sent::default(); 3];
    for ((of, key), counted) in sent.iter().filter(|((of, _), _)| *of == actor) {
        match key {
            Key::Shard(at) if *at == shard.placement.shard => record = *counted,
            Key::Volume(at) if *at == shard.placement.volume => volume = *counted,
            Key::Page(..) if held.contains(key) => {
                let reads = pages.reads.checked_add(counted.reads);
                let writes = pages.writes.checked_add(counted.writes);
                let stopped = pages.stopped.checked_add(counted.stopped);
                let (Some(reads), Some(writes), Some(stopped)) = (reads, writes, stopped) else {
                    return Err(format!("actor {of} {key:?}: a sum past its range"));
                };
                pages = Sent {
                    reads,
                    writes,
                    stopped,
                };
            }
            _ => return Err(format!("actor {of} {key:?}: {counted:?}")),
        }
    }
    Ok([volume, record, pages])
}

/// The request bound of one owner actor over the span of its store fault, on the span's totals: it sent requests on
/// its own shard record, volume record and coverage pages alone; each record view reads the volume record and the
/// shard record once, so the two read counts are equal and number at most the view periods begun in the span, and
/// under an outage or unknown replies, where no charge defers a turn, at least the whole view periods of it; it
/// wrote neither record; and its coverage reads and its coverage writes each number at most those periods.
/// `owner_rounds` judges where in the span the requests fall.
pub(super) fn owner_span(
    report: &super::Report,
    actor: u32,
    (rounds, sent): &super::faults::Span,
    undeferred: bool,
) -> Option<String> {
    let periods = (rounds.end - rounds.start).div_ceil(VIEW_ROUNDS);
    let [volume, record, pages] = match owner_requests(report, actor, sent) {
        Ok(counts) => counts,
        Err(other) => return Some(other),
    };
    // Where no charge defers a turn, the duties view their records once in each whole view period of the span.
    let kept = !undeferred || record.reads >= (rounds.end - rounds.start) / VIEW_ROUNDS;
    let views = volume.reads == record.reads && record.reads <= periods && kept;
    let unwritten = volume.writes == 0 && record.writes == 0;
    let covered = pages.reads <= periods && pages.writes <= periods;
    (!views || !unwritten || !covered).then(|| {
        format!("actor {actor} rounds {rounds:?}: volume {volume:?} shard {record:?} pages {pages:?} over {periods} views")
    })
}

/// The coverage writes of one owner actor over the span of an outage or unknown-reply window, where each write ends
/// unresolved and the duties hold every page job for one view period from the turn that adopts its reply, a round
/// or more after the write went out: more writes than one for each `VIEW_ROUNDS + 1` rounds of the span.
fn owner_rewrites(
    report: &super::Report,
    actor: u32,
    (rounds, sent): &super::faults::Span,
) -> Option<String> {
    let holds = (rounds.end - rounds.start).div_ceil(VIEW_ROUNDS + 1);
    let [_, _, pages] = owner_requests(report, actor, sent).ok()?;
    (pages.writes > holds)
        .then(|| format!("actor {actor} rounds {rounds:?}: pages {pages:?} over {holds} holds"))
}

/// The requests of one owner actor in each round of the span of its store fault, read from the serving log's
/// requests by round (`degraded::ServingLog::sent`). `Err` when a logged row holds more stopped requests than reads
/// and writes, which a sum over the rounds would take for a stopped request of another row, or when the rounds'
/// requests on a key do not sum to the span's count of it, so a request falls outside every logged round or a
/// logged one outside the counts. Otherwise
/// the first round that breaks the spacing: a round whose volume-record and shard-record reads are other than one
/// view's, one read of each, or none; a round with two coverage reads or two coverage writes; a view fewer than
/// [`VIEW_ROUNDS`] rounds after the view before it; and a coverage read or a coverage write fewer than `gap`
/// rounds after the one before it.
fn owner_rounds(
    report: &super::Report,
    actor: u32,
    (rounds, sent): &super::faults::Span,
    gap: u64,
) -> Result<Option<String>, String> {
    use crate::storage::store::Key;
    use crate::storage::store::sim::Sent;
    let logged = (report.degraded.serving.sent.iter())
        .filter(|requested| requested.actor == actor && rounds.contains(&requested.round));
    let mut summed: BTreeMap<Key, Sent> = BTreeMap::new();
    let mut by_round: BTreeMap<u64, BTreeMap<(u32, Key), Sent>> = BTreeMap::new();
    for requested in logged {
        // A stopped request is one of the row's reads and writes.
        if requested.sent.stopped > requested.sent.reads + requested.sent.writes {
            let (round, key, sent) = (requested.round, requested.key, requested.sent);
            return Err(format!(
                "actor {actor} round {round} {key:?}: {sent:?}: more stopped requests than reads and writes"
            ));
        }
        let round = by_round.entry(requested.round).or_default();
        let totals = [
            summed.entry(requested.key).or_default(),
            round.entry((actor, requested.key)).or_default(),
        ];
        for total in totals {
            total.reads += requested.sent.reads;
            total.writes += requested.sent.writes;
            total.stopped += requested.sent.stopped;
        }
    }
    let of_actor = sent.iter().filter(|((of, _), _)| *of == actor);
    let counted: BTreeMap<Key, Sent> = of_actor.map(|((_, key), sent)| (*key, *sent)).collect();
    if summed != counted {
        return Err(format!(
            "actor {actor} rounds {rounds:?}: counted {counted:?}, by round {summed:?}"
        ));
    }
    let gaps = [VIEW_ROUNDS, gap, gap];
    let mut last: [Option<u64>; 3] = [None; 3];
    for (round, sent) in by_round {
        let sent: Vec<_> = sent.into_iter().collect();
        let [volume, record, pages] = match owner_requests(report, actor, &sent) {
            Ok(counts) => counts,
            Err(other) => return Ok(Some(other)),
        };
        let kinds = [volume.reads, pages.reads, pages.writes];
        let near = (0..3).any(|kind| {
            let close = last[kind].is_some_and(|at| round - at < gaps[kind]);
            kinds[kind] > 1 || (kinds[kind] == 1 && close)
        });
        if near || volume.reads != record.reads {
            return Ok(Some(format!(
                "actor {actor} round {round}: volume {volume:?} shard {record:?} pages {pages:?} after {last:?}"
            )));
        }
        for kind in 0..3 {
            if kinds[kind] == 1 {
                last[kind] = Some(round);
            }
        }
    }
    Ok(None)
}

/// The first recovery window of one owner actor: requests on its own shard record, volume record and coverage pages
/// alone, at most one of each record and one coverage request, and no write of either record.
fn owner_first(
    report: &super::Report,
    actor: u32,
    (rounds, sent): &super::faults::Span,
) -> Option<String> {
    let counts = match owner_requests(report, actor, sent) {
        Ok(counts) => counts,
        Err(other) => return Some(other),
    };
    let [volume, record, _] = counts;
    let written = volume.writes > 0 || record.writes > 0;
    let over = counts.iter().any(|sent| sent.reads + sent.writes > 1);
    (over || written).then(|| format!("actor {actor} rounds {rounds:?}: {counts:?}"))
}

/// The faulted shards of an owner window: the shards of the cells whose duty actors it faults.
fn owner_shards(report: &super::Report, actors: &[u32]) -> BTreeSet<u32> {
    let shards = actors.iter().filter_map(|&actor| owner_cell(report, actor));
    shards.map(|shard| shard.placement.shard.get()).collect()
}

/// Whether the shard `get` went to held an INVALIDATE of the GET's object when the GET went out, read from the hold
/// records: the judgment and the witnesses class a GET by them and not by `Get::held`, the phase's own mark.
fn held_object(serving: &super::degraded::ServingLog, get: &super::degraded::Get) -> bool {
    let mut holds = serving.holds.iter();
    holds.any(|hold| (hold.shard, hold.n) == (get.shard, get.n) && hold.held.round <= get.round)
}

/// Whether `get` settled in the round it went out or within [`SETTLE_ROUNDS`](super::degraded::SETTLE_ROUNDS)
/// rounds after it.
fn settled_within(get: &super::degraded::Get) -> bool {
    let bound = get.round.saturating_add(super::degraded::SETTLE_ROUNDS);
    get.settled
        .is_some_and(|settled| (get.round..=bound).contains(&settled))
}

/// Whether `get` went out while `window` was open, read from the rounds: from the round the window fired in to the
/// round before its heal, or to the end of the run for a window with no heal. The witnesses class a GET by them
/// and not by `Get::inside`, the phase's own mark.
fn sent_inside(window: &super::faults::Window, get: &super::degraded::Get) -> bool {
    let healed = window.healed();
    get.round >= window.fired && healed.is_none_or(|healed| get.round < healed)
}

/// The requests on `shard`'s records that the reach of the shard's own serving duties passed in `sent`, the counts
/// of a span: the passed requests (`Sent::passed`) of the duty actor of the shard's cell on the shard's record, its
/// volume record and its coverage pages. The sum is of the duties alone. A window's snapshots stand at the start of
/// the round it fires in and of the round it heals in, and a shard's store count takes its marks in those rounds
/// behind the hosts' and the reconcilers' turns and ahead of the duties' (`Fleet::turn`). So the duties' rows of a
/// window are requests between the count's two marks, and a host's or a reconciler's rows hold its requests of the
/// firing round, which the count's rise lacks, and lack those of the heal round, which the rise holds: they bound
/// the rise from neither side.
fn duties_passed(
    report: &super::Report,
    shard: u32,
    sent: &[(
        (u32, crate::storage::store::Key),
        crate::storage::store::sim::Sent,
    )],
) -> u64 {
    use crate::storage::store::Key;
    let mut cells = report.shards.iter().enumerate();
    let Some((cell, of)) = cells.find(|(_, of)| of.placement.shard.get() == shard) else {
        return 0;
    };
    let record = |key: &Key| match key {
        Key::Shard(at) | Key::Page(at, _) => *at == of.placement.shard,
        Key::Volume(at) => *at == of.placement.volume,
        _ => false,
    };
    let rows = sent.iter();
    let rows = rows.filter(|((actor, key), _)| *actor == super::duty_actor(cell) && record(key));
    rows.map(|(_, sent)| sent.passed()).sum()
}

/// The contract of the serving phase for `shards`, in order: a faulted shard whose holds are other than two of
/// distinct objects on one coverage page, the one with the higher key held first, both in the round the window fired
/// under one tenure the shard activated, whose FILL rows are other than
/// the one of the phase's object (`degraded::serving_fill`) in the round the window fired, or with no store counts,
/// fails [`OWNER_UNJUDGED`]; a duty exit fails [`OWNER_STOPPED`]; a GET of a held object served
/// inside the window fails [`OWNER_SERVED_HELD`]; any other GET of the phase unserved, or settled before it went out
/// or more than [`SETTLE_ROUNDS`](super::degraded::SETTLE_ROUNDS) rounds after it, fails [`OWNER_MISSED`]; an
/// unpublished FILL fails [`OWNER_FILL`]; a shard's count at the close below its count at the firing, or a passed
/// count that rose by less than the requests on the shard's records that its own duties' reach passed inside the
/// window ([`duties_passed`]), fails [`OWNER_UNJUDGED`]; and a store-double count of a shard's records that rose by
/// more than the actors' reaches passed from the firing to the close, or under an outage an owner request its reach
/// passed, fails [`OWNER_STORE`].
fn owner_contract(
    window: &super::faults::Window,
    report: &super::Report,
    shards: &BTreeSet<u32>,
    at: &str,
) -> Option<Verdict> {
    use super::faults::Action;
    let serving = &report.degraded.serving;
    for shard in shards {
        let mut holds: Vec<_> = serving
            .holds
            .iter()
            .filter(|hold| hold.shard == *shard)
            .collect();
        holds.sort_by_key(|hold| hold.order);
        let key = crate::storage::warm_sim::object_key;
        // Each hold's page is the coverage page of its own object, both under the page count of one version of the
        // shard's record.
        let paged = |pair: [&super::degraded::Held; 2]| {
            let mut histories = report.evidence.histories.iter();
            let history = histories.find(|(of, _)| of.get() == *shard);
            history.is_some_and(|(of, versions)| {
                versions.iter().any(|version| {
                    pair.iter().all(|hold| {
                        let page =
                            crate::storage::page_coverage::page_of(&key(hold.n), version.pages);
                        hold.page == crate::storage::store::Key::Page(*of, page)
                    })
                })
            })
        };
        // Both holds stand under one tenure, which the shard activated.
        let activated = |tenure: crate::oracle::Tenure| {
            let mut rows = report.evidence.activations.iter();
            rows.any(|(of, activated, _, _)| of.get() == *shard && *activated == tenure)
        };
        let paired = match holds.as_slice() {
            [first, second] => {
                first.order < second.order
                    && (first.held.round, second.held.round) == (window.fired, window.fired)
                    && first.tenure == second.tenure
                    && activated(first.tenure)
                    && first.page == second.page
                    && key(first.n) > key(second.n)
                    && paged([*first, *second])
            }
            _ => false,
        };
        let holds = holds.len();
        // The shard's FILL rows, and those of the scripted FILL: the phase's object, in the round the window fired.
        let fills = serving.fills.iter().filter(|fill| fill.shard == *shard);
        let object = super::degraded::serving_fill(report.config.shape.objects);
        let scripted = fills
            .clone()
            .filter(|fill| (fill.n, fill.round) == (object, window.fired))
            .count();
        let fills = fills.count();
        let counts = serving
            .store
            .iter()
            .filter(|count| count.shard == *shard)
            .count();
        if !paired || (fills, scripted) != (1, 1) || counts != 1 {
            let place = format!(
                "{at}: shard {shard} holds {holds} paired {paired} fills {fills} scripted {scripted} counts {counts}"
            );
            return Some(fail(OWNER_UNJUDGED, place));
        }
    }
    let exited = report
        .duties
        .exits
        .iter()
        .find(|(shard, ..)| shards.contains(shard));
    if let Some((shard, tenure, exit, _)) = exited {
        return Some(fail(
            OWNER_STOPPED,
            format!("{at}: shard {shard} {tenure:?} {exit:?}"),
        ));
    }
    let gets = serving
        .gets
        .iter()
        .filter(|get| shards.contains(&get.shard));
    let served_held = gets
        .clone()
        .find(|get| held_object(serving, get) && (get.served != Some(false) || !get.missing));
    if let Some(get) = served_held {
        return Some(fail(OWNER_SERVED_HELD, format!("{at}: {get:?}")));
    }
    let late = |get: &&super::degraded::Get| !settled_within(get);
    let missed = gets
        .filter(|get| !held_object(serving, get))
        .find(|get| get.served != Some(true) || late(get));
    if let Some(get) = missed {
        return Some(fail(OWNER_MISSED, format!("{at}: {get:?}")));
    }
    let unpublished = serving
        .fills
        .iter()
        .find(|fill| shards.contains(&fill.shard) && !fill.published);
    if let Some(fill) = unpublished {
        return Some(fail(OWNER_FILL, format!("{at}: {fill:?}")));
    }
    let unclosed = (serving.store.iter())
        .find(|count| shards.contains(&count.shard) && count.closed.is_none());
    if let Some(count) = unclosed {
        return Some(fail(OWNER_UNJUDGED, format!("{at}: {count:?}")));
    }
    let during = window.during();
    for count in (serving.store.iter()).filter(|count| shards.contains(&count.shard)) {
        let closed = count.closed.unwrap_or(count.fired);
        let counted = closed.0.checked_sub(count.fired.0);
        let passed = closed.1.checked_sub(count.fired.1);
        // A count at the close below its count at the firing is no count of the window's requests.
        let (Some(counted), Some(passed)) = (counted, passed) else {
            return Some(fail(OWNER_UNJUDGED, format!("{at}: {count:?}")));
        };
        if counted != passed {
            return Some(fail(OWNER_STORE, format!("{at}: {count:?}")));
        }
        // The requests the shard's own duties passed inside the window reached the store, so they are part of the
        // rise: a passed count that rose by less is no count of the window's requests.
        let own = during.as_ref();
        let own = own.map_or(0, |(_, sent)| duties_passed(report, count.shard, sent));
        if passed < own {
            let short = format!("{at}: {count:?}: its duties passed {own} requests");
            return Some(fail(OWNER_UNJUDGED, short));
        }
    }
    let outage = window.action == Action::Outage;
    if let (true, Some((_, during))) = (outage, window.during()) {
        let reached = (during.iter())
            .find(|((actor, _), sent)| super::faults::duty_scoped(*actor) && sent.passed() > 0);
        if let Some(((actor, key), sent)) = reached {
            return Some(fail(
                OWNER_STORE,
                format!("{at}: actor {actor} {key:?}: {sent:?}"),
            ));
        }
    }
    None
}

/// The release of the held INVALIDATEs, in order: an acknowledgment with no version of the page after the hold that
/// covers the entry under the holding tenure's fence (`degraded::covers`) and whose own write returned an
/// acknowledged commit, or one whose page's last version does not cover it, fails [`OWNER_ACK_UNCOMMITTED`], and
/// under an outage or unknown replies one before the heal fails [`OWNER_ACK_IN_FAULT`]; a hold with no
/// acknowledgment, or under an outage or unknown replies one released other than by one acknowledged commit of its
/// page after the heal, the page's last version, which covers the entry, within
/// [`RELEASE_PERIODS`](super::degraded::RELEASE_PERIODS) view periods, fails [`OWNER_UNRELEASED`], the commit
/// counted from the hold's mark at the heal, which stands in the round the window healed; and a
/// shard's acknowledgments in another order than its holds, or one with no place in the order of acknowledgments,
/// fail [`OWNER_ORDER`].
pub(super) fn owner_release(
    window: &super::faults::Window,
    report: &super::Report,
    shards: &BTreeSet<u32>,
    at: &str,
) -> Option<Verdict> {
    use super::degraded::RELEASE_PERIODS;
    use super::faults::Action;
    let serving = &report.degraded.serving;
    let held_through = matches!(window.action, Action::Outage | Action::Unknown { .. });
    let healed = window.healed();
    for hold in serving
        .holds
        .iter()
        .filter(|hold| shards.contains(&hold.shard))
    {
        let place = format!("{at}: shard {} object {}", hold.shard, hold.n);
        let Some(acknowledged) = hold.acknowledged else {
            return Some(fail(OWNER_UNRELEASED, place));
        };
        // The acknowledged commit is one of the page's commits after the hold, so its position is at most their count.
        let receipt = (acknowledged.acked)
            .is_some_and(|at| at > hold.held.commits && at <= acknowledged.commits);
        let committed = acknowledged.replied > hold.held.replied
            && acknowledged.commits > hold.held.commits
            && acknowledged.carries
            && receipt;
        if !committed {
            return Some(fail(OWNER_ACK_UNCOMMITTED, format!("{place}: {hold:?}")));
        }
        if !held_through {
            continue;
        }
        let Some(healed) = healed.filter(|&healed| acknowledged.round >= healed) else {
            return Some(fail(OWNER_ACK_IN_FAULT, format!("{place}: {hold:?}")));
        };
        // The filter above holds the acknowledgment at or after the heal; the wait is read as a difference so that
        // the last round a report can hold has no sum past it.
        let within = acknowledged.round - healed < RELEASE_PERIODS * VIEW_ROUNDS;
        let one = hold.at_heal.is_some_and(|heal| {
            heal.round == healed
                && heal.replied.checked_add(1) == Some(acknowledged.replied)
                && heal.commits.checked_add(1) == Some(acknowledged.commits)
                && acknowledged.acked == Some(acknowledged.commits)
        });
        if !one || !within {
            return Some(fail(OWNER_UNRELEASED, format!("{place}: {hold:?}")));
        }
    }
    for shard in shards {
        let mut holds: Vec<_> = serving
            .holds
            .iter()
            .filter(|hold| hold.shard == *shard)
            .collect();
        holds.sort_by_key(|hold| hold.order);
        let released: Vec<Option<u32>> = holds.iter().map(|hold| hold.released).collect();
        let unplaced = released.contains(&None);
        // The acknowledgments follow the holds' order by round, and by release ordinal within one round.
        let rounds = holds
            .iter()
            .map(|hold| hold.acknowledged.map(|mark| mark.round));
        let rounds: Vec<Option<u64>> = rounds.collect();
        let reversed = rounds.windows(2).any(|pair| pair[0] > pair[1]);
        if unplaced || reversed || released.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Some(fail(
                OWNER_ORDER,
                format!("{at}: shard {shard} {released:?}"),
            ));
        }
    }
    None
}

/// The judgment of the serving duties a store window of an owner-fault scenario faults, read over
/// `degraded::ServingLog`, in order: the contract (`owner_contract`); for each owner actor the requests during the
/// fault over the bound of `owner_span`, which fail [`OWNER_BOUND`], under an outage or unknown replies the coverage
/// writes over the bound of `owner_rewrites`, which fail [`OWNER_REWRITE`], the requests by round (`owner_rounds`),
/// which fail [`OWNER_UNJUDGED`] when they do not sum to the fault's counts or hold a row with more stopped requests
/// than reads and writes, and [`OWNER_BOUND`] when a round breaks
/// the spacing, where the coverage reads and the coverage writes lie a view period apart under an outage or unknown
/// replies and one to a round under latency, and the requests in the first recovery
/// window over the bound of `owner_first`, which fail [`OWNER_HEAL_BOUND`]; and the release (`owner_release`). A
/// window with no closing counts fails [`UNCOUNTED`]. The bounds and the release read the requests of the cells'
/// duty actors and follow the window's action, so a host-scoped window, a window of another fault than the
/// scenario scripts (`Scenario::serving_fault`) and a window over the duty actors of fewer cells than the run's
/// fail [`OWNER_UNJUDGED`] before those checks.
fn owner_verdict(window: &super::faults::Window, report: &super::Report) -> Option<Verdict> {
    if !report.config.scenario.serving() {
        return None;
    }
    let place = format!("{:?} fired {}", window.action, window.fired);
    // A window that reaches a host's index, or every actor, stops the duties of the host's tenures before their
    // `Faulted` reach counts a request (`fleet::HostOut`), so the owner bounds would read no request there.
    let members = report.config.shape.members();
    let hosts = match &window.reach {
        super::faults::Reach::Every => true,
        super::faults::Reach::Listed(actors) => actors.iter().any(|&actor| actor < members),
    };
    if hosts {
        return Some(fail(
            OWNER_UNJUDGED,
            format!("{place}: a host-scoped window"),
        ));
    }
    // The scenario scripts one fault over the serving duties of every cell, and the checks below follow the
    // window's action, so a window of another fault or of fewer cells is evidence of another run.
    if report.config.scenario.serving_fault().as_ref() != Some(&window.action) {
        return Some(fail(
            OWNER_UNJUDGED,
            format!("{place}: a window of another fault than the scenario's"),
        ));
    }
    let actors = owners(window, report);
    if actors.len() != report.shards.len() {
        let (faulted, cells) = (actors.len(), report.shards.len());
        return Some(fail(
            OWNER_UNJUDGED,
            format!("{place}: a window over the duty actors of {faulted} of {cells} cells"),
        ));
    }
    let shards = owner_shards(report, &actors);
    if let Some(failed) = owner_contract(window, report, &shards, &place) {
        return Some(failed);
    }
    let Some(during) = window.during() else {
        return Some(fail(UNCOUNTED, place));
    };
    let first = window.first();
    let unresolved = matches!(
        window.action,
        super::faults::Action::Outage | super::faults::Action::Unknown { .. }
    );
    for &actor in &actors {
        if let Some(over) = owner_span(report, actor, &during, unresolved) {
            return Some(fail(OWNER_BOUND, format!("{place}: {over}")));
        }
        let rewrites = owner_rewrites(report, actor, &during).filter(|_| unresolved);
        if let Some(over) = rewrites {
            return Some(fail(OWNER_REWRITE, format!("{place}: {over}")));
        }
        // An unresolved coverage write holds every page job for one view period; under latency each write is
        // acknowledged, so only a round's own count of coverage requests is bounded there.
        let gap = if unresolved { VIEW_ROUNDS } else { 1 };
        match owner_rounds(report, actor, &during, gap) {
            Err(unsummed) => return Some(fail(OWNER_UNJUDGED, format!("{place}: {unsummed}"))),
            Ok(Some(near)) => return Some(fail(OWNER_BOUND, format!("{place}: {near}"))),
            Ok(None) => {}
        }
        let over = first
            .as_ref()
            .and_then(|first| owner_first(report, actor, first));
        if let Some(over) = over {
            return Some(fail(OWNER_HEAL_BOUND, format!("{place}: {over}")));
        }
    }
    owner_release(window, report, &shards, &place)
}

/// The witnesses of the owner-fault scenarios: every fault healed and its first recovery window closed; each owner
/// actor of an outage or unknown-reply window sent a read or a write in its first recovery window, which a latency
/// charge can defer past that window; inside every window a GET of a held object that missed and settled within
/// [`SETTLE_ROUNDS`](super::degraded::SETTLE_ROUNDS) rounds; for each shard a window
/// faults, a GET of an object the shard held no INVALIDATE of, sent while the window was open and served, which
/// reads `hit-during-store-outage` under an outage and `hit-during-store-fault` under latency and unknown replies;
/// under an outage, for each owner the window faults a write of its held page that the outage stopped;
/// under unknown replies, for every INVALIDATE a page that did not cover
/// its entry at the hold and held, at the heal, by the hold's mark of the round the window healed, a version after
/// the hold that covers it and whose write returned no
/// acknowledged commit, at a commit position no higher than the page's commits then, and for every INVALIDATE a read of its page by its owner between the heal and
/// its acknowledgment, counted from that mark; and under latency, for each owner the window charges a duty turn of
/// its own that a charge
/// deferred, no deferred turn under another key than those owners' actors, the deferrals and the charged requests
/// summed inside their ranges, and every INVALIDATE acknowledged
/// inside the
/// window at least [`LATENCY_ROUNDS`](super::degraded::LATENCY_ROUNDS) rounds after its hold.
/// The held-object witness requires, for each held INVALIDATE, a missed GET of that INVALIDATE's object sent inside
/// the store window and settled within the settle rounds.
pub(crate) fn serving_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use super::faults::Action;
    use super::hosts::{
        FIRST_OWNER_REQUEST, HELD_MISSED, HELD_PAGE_STOPPED, HIT_DURING_FAULT, HIT_DURING_OUTAGE,
        LATENCY_ACK, UNKNOWN_COMMIT, UNKNOWN_REREAD,
    };
    let log = &report.degraded;
    let serving = &log.serving;
    let mut witnesses = vec![(healed(log), FAULT_HEALED)];
    let requested = log.windows.iter().all(|window| {
        let first = window.first();
        let deferred = matches!(window.action, Action::Latency(_));
        deferred
            || owners(window, report).into_iter().all(|actor| {
                let sent = first.as_ref().map(|(_, sent)| sent);
                sent.is_some_and(|sent| {
                    (sent.iter())
                        .any(|((of, _), sent)| *of == actor && (sent.reads > 0 || sent.writes > 0))
                })
            })
    });
    witnesses.push((requested, FIRST_OWNER_REQUEST));
    let holds = !serving.holds.is_empty();
    let missed = serving.holds.iter().all(|hold| {
        (serving.gets.iter()).any(|get| {
            let of_hold = (get.shard, get.n) == (hold.shard, hold.n);
            let inside = log.windows.iter().any(|window| sent_inside(window, get));
            of_hold && held_object(serving, get) && inside && get.missing && settled_within(get)
        })
    });
    witnesses.push((holds && missed, HELD_MISSED));
    for window in &log.windows {
        let healed = window.healed();
        // Each shard the window faults served a GET, sent inside the window, of an object it held no INVALIDATE of.
        let faulted = owner_shards(report, &owners(window, report));
        let hit = faulted.iter().all(|shard| {
            (serving.gets.iter()).any(|get| {
                let inside = sent_inside(window, get);
                let offered = get.shard == *shard && inside && !held_object(serving, get);
                offered && get.served == Some(true)
            })
        });
        match window.action {
            Action::Outage => {
                witnesses.push((hit, HIT_DURING_OUTAGE));
                // Each owner the outage faults sent a write of its held page that the outage stopped.
                let during = window.during();
                let stopped = owners(window, report).into_iter().all(|actor| {
                    let sent = during.as_ref().map(|(_, sent)| sent.as_slice());
                    let pages = sent.and_then(|sent| owner_requests(report, actor, sent).ok());
                    pages.is_some_and(|[_, _, pages]| pages.writes >= 1 && pages.stopped >= 1)
                });
                witnesses.push((stopped, HELD_PAGE_STOPPED));
            }
            Action::Unknown { .. } => {
                // A hold's mark at the heal is the one the fleet took in the round the window healed.
                let at_heal = |hold: &super::degraded::Held| {
                    hold.at_heal.filter(|heal| Some(heal.round) == healed)
                };
                let committed = serving.holds.iter().all(|hold| {
                    at_heal(hold).is_some_and(|heal| {
                        heal.commits > hold.held.commits
                            && heal.replied == hold.held.replied
                            && heal.carries
                            && !hold.held.carries
                            && (heal.unacked)
                                .is_some_and(|at| at > hold.held.commits && at <= heal.commits)
                    })
                });
                witnesses.push((holds && committed, UNKNOWN_COMMIT));
                let reread = serving.holds.iter().all(|hold| {
                    let heal = at_heal(hold).map(|mark| mark.reads);
                    let acknowledged = hold.acknowledged.map(|mark| mark.reads);
                    heal.zip(acknowledged)
                        .is_some_and(|(heal, acknowledged)| acknowledged > heal)
                });
                witnesses.push((holds && reread, UNKNOWN_REREAD));
                witnesses.push((hit, HIT_DURING_FAULT));
            }
            Action::Latency(rounds) => {
                let deferred = serving.holds.iter().all(|hold| {
                    let acknowledged = hold.acknowledged.map(|mark| mark.round);
                    let late =
                        acknowledged.is_some_and(|at| at >= hold.held.round.saturating_add(rounds));
                    late && acknowledged
                        .zip(healed)
                        .is_some_and(|(at, healed)| at < healed)
                });
                // Each owner the window charges waited out a charge on a duty turn of its own. The log's deferred
                // turns are those turns' sum, and its charged rounds the window's latency for each request the
                // owners sent inside it.
                let charged = owners(window, report);
                let waited = charged.iter().all(|actor| {
                    let turns = serving.deferrals.get(actor);
                    turns.is_some_and(|turns| *turns >= 1)
                });
                // The deferrals are keyed by the duty actors the window charges: a turn under any other key is no
                // turn of an owner, and the sum below would count it.
                let mut keys = serving.deferrals.keys();
                let keyed = keys.all(|actor| charged.contains(actor));
                // The witness runs before the judgment's count ceiling (`ranged`), so the sums are checked.
                let turns = (serving.deferrals.values())
                    .try_fold(0u32, |sum, turns| sum.checked_add(*turns));
                let requests = window.during().and_then(|(_, sent)| {
                    let mut of_owners = sent.iter().filter(|((of, _), _)| charged.contains(of));
                    of_owners.try_fold(0u64, |sum, (_, sent)| {
                        sum.checked_add(sent.reads)?.checked_add(sent.writes)
                    })
                });
                let summed = turns == Some(serving.deferred)
                    && requests.and_then(|requests| rounds.checked_mul(requests))
                        == Some(serving.charged);
                let waited = waited && keyed && summed;
                witnesses.push((waited && holds && deferred, LATENCY_ACK));
                witnesses.push((hit, HIT_DURING_FAULT));
            }
            _ => {}
        }
    }
    witnesses
}

pub(crate) const RESTART_DEVICE: &str = "a restart that a store fault or a regressed read ended at its bump or before it logged a reservation command after its Report #1";
pub(crate) const RESTART_MINTED: &str =
    "a restart cell's shard activated a tenure that no incarnation of its restart returned";
pub(crate) const RESTART_BUMP: &str = "a restart returned a tenure other than one attempt above the record it read, or sent other than one write of the shard record";
pub(crate) const RESTART_LATENCY: &str = "a restart inside a store latency window started its bring-up before the rounds its requests were charged passed, or was charged other than the latency of each request it sent, or its process ran another incarnation in the latency cell";
pub(crate) const RESTART_BOUND: &str = "a restart sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run";
pub(crate) const RESTART_HEAL_BOUND: &str = "a restart sent more requests of a record in one incarnation than its intended operations, or its store actor sent a request outside an incarnation, in the first recovery window";
pub(crate) const RESTART_UNRECOVERED: &str =
    "the first restart after a restart cell's store window healed did not return a tenure";
pub(crate) const RESTART_KILLED: &str = "a restart under a store-kill arm returned a tenure before a regressed read ended an incarnation";
pub(crate) const RESTART_OTHERS: &str =
    "a shard other than a restart cell's restarting shard changed its tenure or missed a GET";
pub(crate) const RESTART_UNJUDGED: &str = "a restart cell lacks the incarnations or the closed store window its judgment reads, or holds a store window over its owner that its script does not name";

/// The requests on each record that one incarnation intends. A restart's role read and step 1 each read the volume
/// record and the shard record, `admit` reads the volume record after each Report, and the bump writes the shard
/// record; the lineage arm, which a restart takes when it inherits its shard from another host's session
/// ([`inherits`]), reads the volume record once more and the shard record three times more, after the bump and after
/// Report #2; a takeover reads each record four times and writes the shard record once by its
/// compare-and-swap; and the coverage fencing reads and writes each page at most
/// `1 + (failover::restart::FENCE_ROUNDS - 1) * ceil(incarnation.pages / 16)` times, and reads the key one past the
/// shard record's page count at most `failover::restart::FENCE_ROUNDS` times and never writes it. The fence asks
/// that key again by its store's kind, and the fleet's store has no clock (no store of these histories gives
/// `Store::pause` an instant), so the fence's rounds bound its reads here; under a store with a clock the fence's
/// span and limit bound them, and this row does not state that bound.
///
/// The page keys are the fence's, so the table grants them only to an incarnation whose report shows that it
/// reached its fence ([`reached_fence`]), and the key at the page count only to one whose rows also hold a write
/// of every page below that count, since the fence reads that key behind its last page write. An incarnation
/// that ended ahead of its fence, as one does at a bump or a compare-and-swap whose reply was unknown, is granted
/// no page key.
///
/// The page rows are of the page forms that the fleet's histories seed: every page of a fleet shard stands in
/// the present format, and over such pages a fence reads the key at the count behind its last page write alone.
/// A fence over a page of format 1 that holds an entry or is saturated asks that key ahead of its write as
/// well: a turn-down there sends reads of the key and no page write, and a write of the page that did not
/// commit is followed by one more ask ahead of the next. The table grants neither, and no history of the fleet
/// seeds such a page.
/// `None` for a key no incarnation touches: another volume, another shard's record, a coverage page past the key
/// at the shard record's page count, or a page key of an incarnation the table grants none.
fn restart_intended(
    report: &super::Report,
    key: &crate::storage::store::Key,
    incarnation: &super::restarting::Incarnation,
) -> Option<(u64, u64)> {
    use crate::storage::store::Key;
    let rounds = crate::failover::restart::FENCE_ROUNDS as u64;
    let fence = 1 + (rounds - 1) * u64::from(incarnation.pages).div_ceil(16);
    let lineage = inherits(report, incarnation);
    let (volume, shard) = match (incarnation.takeover, lineage) {
        (true, _) => (4, 4),
        (false, true) => (5, 5),
        (false, false) => (4, 2),
    };
    let own = |of: &Shard| of.get() == incarnation.shard;
    match key {
        Key::Volume(of) if *of == incarnation.volume => Some((volume, 0)),
        Key::Shard(of) if own(of) => Some((shard, 1)),
        Key::Page(of, _) if !own(of) || !reached_fence(incarnation) => None,
        Key::Page(_, page) if *page < incarnation.pages => Some((fence, fence)),
        Key::Page(of, page) if *page == incarnation.pages => {
            let written = |page| {
                sent_on(incarnation, |key| *key == Key::Page(*of, page))
                    .is_some_and(|(_, writes)| writes >= 1)
            };
            (0..incarnation.pages).all(written).then_some((rounds, 0))
        }
        _ => None,
    }
}

/// Whether `incarnation`'s report shows that it reached its coverage fence, by its ending: it returned a tenure,
/// which a sequence hands out only behind its whole fence (`Ending::Tenure`, `Ending::Unopened`,
/// `Ending::Discarded`); or it was refused at the coverage check, the fence's own refusal; or, a restart, at the
/// confirmation, the closing write that stands behind a restart's fence. Every other check of a restart and of a
/// takeover stands ahead of the fence, the bump and the compare-and-swap among them. The coverage check also names
/// a page cap that a sequence's last read refused ahead of the fence, which sends no page request. And one ending
/// behind the fence is not read: a recovery that succeeded behind its whole fence and whose fencer kept its driver
/// ends held with no check, which the fleet logs as `Ending::Refused` with no check and a held tenure, and the
/// table grants that run no page key though it fenced.
fn reached_fence(incarnation: &super::restarting::Incarnation) -> bool {
    use super::restarting::Ending;
    use crate::failover::report::RecoveryCheck;
    match incarnation.ending {
        Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded => true,
        Ending::Refused {
            check: Some(RecoveryCheck::Coverage),
            ..
        } => true,
        Ending::Refused {
            check: Some(RecoveryCheck::Confirm),
            ..
        } => !incarnation.takeover,
        _ => false,
    }
}

/// Whether `of` inherits its shard from another host's session, which is when a restart takes the lineage arm: the
/// latest tenure the shard activated at or below the record `of` read, by generation and attempt and whatever the
/// order of the report's activations, ran on another host, so that host's pair holds the reservation `of`'s
/// Report #1 reads. The record `of` read is one of its shard's history at the attempt count it read
/// ([`read_records`]) that holds its volume and its page count, as [`placed`] matches them, and a tenure lies at or
/// below it by generation and then by attempt: the next generation starts its attempt count at zero, so a tenure
/// of a later generation stands above the record whatever its attempt. An incarnation whose shard's history holds
/// no such record, or such records of two generations, inherits nothing: the history names no one generation it
/// read.
pub(super) fn inherits(report: &super::Report, of: &super::restarting::Incarnation) -> bool {
    let held = (of.volume, of.pages);
    let records = read_records(report, of);
    let mut records = records.filter(|record| (record.active, record.pages.get()) == held);
    let Some(generation) = records.next().map(|record| record.generation) else {
        return false;
    };
    if records.any(|record| record.generation != generation) {
        return false;
    }
    let read = (generation.get(), 2 * u64::from(of.from));
    let rows = report.evidence.activations.iter();
    let rows = rows.filter(|(shard, at, _, _)| shard.get() == of.shard && (at.g, at.a) <= read);
    rows.max_by_key(|(_, at, _, _)| (at.g, at.a))
        .is_some_and(|(_, _, host, _)| host.get() != of.host)
}

/// The first key on which `incarnation` sent more reads or writes than its intended operations, each key's requests
/// summed over the rows of `sent` that name it, or the first row that holds more stopped requests than reads and
/// writes. An incarnation ends
/// at its first request an outage stops, and a role read at its first failed request: an unavailable one sends one
/// read of the volume record, and any other one read of the volume record and one of the shard record, on those
/// keys and with no write. An incarnation whose role read returned a waiting role (`Ending::Waits`,
/// `Ending::Unnamed`) ran nothing after it, and is bounded by those two reads too, none of them stopped: a stopped
/// read failed, and a role read that failed ended the incarnation as `Ending::Unread`. An incarnation that
/// `host::recover` refused at its step-1 record read ran its role read and then step 1's read of the volume record
/// and of the shard record: two reads of each at most, on those keys and with no write. The ending names the check
/// (`RecoveryCheck::Records`) and not the read: a restart's `admit` and a takeover's rereads after its
/// compare-and-swap refuse with the same check when their read fails. Each of those reads stands behind a Report
/// that returned, which the volume's table logged, and step 1 stands ahead of the first Report, so the refusal was
/// step 1's when the incarnation logged no reservation command. One refused at that check that logged a command is
/// bounded as a whole arm ([`restart_intended`]).
pub(super) fn restart_over(
    report: &super::Report,
    incarnation: &super::restarting::Incarnation,
) -> Option<(crate::storage::store::Key, crate::storage::store::sim::Sent)> {
    use super::restarting::Ending;
    use crate::failover::report::{RecoveryCheck, StoreClass};
    use crate::storage::store::Key;
    // A stopped request is one of the row's reads and writes.
    let mut rows = incarnation.sent.iter();
    if let Some(row) = rows.find(|(_, sent)| sent.stopped > sent.reads + sent.writes) {
        return Some(*row);
    }
    // The bound is of a key's requests in the incarnation, summed over every row that names the key.
    let mut by_key: BTreeMap<Key, crate::storage::store::sim::Sent> = BTreeMap::new();
    for (key, sent) in &incarnation.sent {
        let sum = by_key.entry(*key).or_default();
        sum.reads += sent.reads;
        sum.writes += sent.writes;
        sum.stopped += sent.stopped;
    }
    // A role read is one read of the volume record and then, when that read returned, one of the shard record: a
    // failed one ends there, at the volume-record read when it is unavailable, and so does one that returned a
    // waiting role. Step 1 of a recovery reads the two records once more, and a failed read of either ends it with
    // no reservation command logged. Each pair is the reads of the volume record and of the shard record the ending
    // bounds.
    let record_reads = match incarnation.ending {
        Ending::Unread {
            store: StoreClass::Unavailable,
        } => Some((1, 0)),
        Ending::Unread { .. } | Ending::Waits | Ending::Unnamed => Some((1, 1)),
        Ending::Refused {
            check: Some(RecoveryCheck::Records),
            ..
        } if incarnation.commands.is_empty() => Some((2, 2)),
        _ => None,
    };
    let waited = matches!(incarnation.ending, Ending::Waits | Ending::Unnamed);
    if let Some((volume, shard)) = record_reads {
        let over = by_key.iter().find(|(key, sent)| {
            let reads = match key {
                Key::Volume(of) if *of == incarnation.volume => volume,
                Key::Shard(of) if of.get() == incarnation.shard => shard,
                _ => 0,
            };
            sent.reads > reads || sent.writes > 0 || (waited && sent.stopped > 0)
        });
        if let Some((key, sent)) = over {
            return Some((*key, *sent));
        }
    }
    let stopped = by_key.values().any(|sent| sent.stopped > 0);
    let total: u64 = by_key.values().map(|sent| sent.reads + sent.writes).sum();
    if stopped && total > 1 {
        return incarnation.sent.first().copied();
    }
    by_key.into_iter().find(|(key, sent)| {
        restart_intended(report, key, incarnation)
            .is_none_or(|(reads, writes)| sent.reads > reads || sent.writes > writes)
    })
}

/// The shard records `incarnation` can have read as it began: the records of its shard's history at the attempt
/// count the fleet read from the store then.
fn read_records<'a>(
    report: &'a super::Report,
    incarnation: &super::restarting::Incarnation,
) -> impl Iterator<Item = &'a crate::failover::records::ShardRecord> {
    let histories = report.evidence.histories.iter();
    let shard = incarnation.shard;
    let records = histories.filter(move |(of, _)| of.get() == shard);
    let from = incarnation.from;
    records
        .flat_map(|(_, records)| records.iter())
        .filter(move |record| record.attempts == from)
}

/// Whether `incarnation`'s volume and page count, which bound its volume-record reads and its coverage pages, are the
/// active volume and the page count of one shard record the store held at the attempt count the incarnation read.
fn placed(report: &super::Report, incarnation: &super::restarting::Incarnation) -> bool {
    let read = (incarnation.volume, incarnation.pages);
    read_records(report, incarnation).any(|record| (record.active, record.pages.get()) == read)
}

/// Whether the record `of` read names its host in the role it ran in, under the generation of `target`, the target
/// its bump returned: the last version of its shard's record at the attempt count it read ([`read_records`]), the
/// record its bump replaced, is the record the first reply to its own read carried (`Incarnation::replied`), whole,
/// and names that host owner for a restart and standby for a takeover. `false` in a report with no version at that
/// count, and for a run with no reply or with a reply that is another record than that version. The reply's store
/// version (`Incarnation::replied_version`) is not read here.
fn admitted(
    report: &super::Report,
    of: &super::restarting::Incarnation,
    target: crate::failover::retire::Target,
) -> bool {
    read_records(report, of).last().is_some_and(|read| {
        let named = match of.takeover {
            true => read.standby,
            false => Some(read.owner),
        };
        let replied = of.replied.as_ref() == Some(read);
        let named = named.map(|host| host.get()) == Some(of.host);
        replied && named && read.generation == target.generation
    })
}

/// The reads and the writes `of` sent under the keys `on` selects, summed over its rows of them. `None` when a sum
/// passes `u64`: the scenario's witnesses read these rows ahead of the judgment's count ceiling.
fn sent_on(
    of: &super::restarting::Incarnation,
    on: impl Fn(&crate::storage::store::Key) -> bool,
) -> Option<(u64, u64)> {
    let rows = of.sent.iter().filter(|(key, _)| on(key));
    rows.map(|(_, sent)| sent)
        .try_fold((0u64, 0u64), |(reads, writes), sent| {
            Some((
                reads.checked_add(sent.reads)?,
                writes.checked_add(sent.writes)?,
            ))
        })
}

/// Whether `incarnation` sent the write of its shard record that its ending names, a bump or a compare-and-swap,
/// after a read of the volume record and of the shard record. An incarnation whose rows of either record sum past
/// `u64` sent no such write.
fn wrote_record(incarnation: &super::restarting::Incarnation) -> bool {
    use crate::storage::store::Key;
    let record = sent_on(
        incarnation,
        |key| matches!(key, Key::Shard(of) if of.get() == incarnation.shard),
    );
    let volume = sent_on(
        incarnation,
        |key| matches!(key, Key::Volume(of) if *of == incarnation.volume),
    );
    (record.zip(volume))
        .is_some_and(|(record, volume)| record.0 >= 1 && record.1 == 1 && volume.0 >= 1)
}

/// Whether the run ended inside `window`, which then took its counts at the end of the run.
fn ended(window: &super::faults::Window) -> bool {
    matches!(window.close, super::faults::Close::Ended { .. })
}

/// The request bound of `actor`'s owner process over the whole run, the span every cell is bounded over and the one
/// span of a cell with no store window: [`restart_span`] over every round a report can hold, with each owner actor's
/// whole-run requests (`RestartLog::totals`). A span's range is half-open, and this one ends at the last round a
/// report can hold, so the bound reads that end closed and holds the incarnations of that round.
fn whole_run(report: &super::Report, actor: u32, rule: &'static str) -> Option<Verdict> {
    let span = (0..u64::MAX, report.degraded.restarts.totals.clone());
    restart_span(report, (actor, true), &span, rule)
}

/// The request bound of a restart cell over one span of its store window: each incarnation inside the span sends at
/// most its intended operations on each key ([`restart_intended`]), and the requests of `actor`'s incarnations sum to
/// that actor's requests in the span. With `ended` the span holds the incarnations of its end round too.
fn restart_span(
    report: &super::Report,
    (actor, ended): (u32, bool),
    (rounds, sent): &super::faults::Span,
    rule: &'static str,
) -> Option<Verdict> {
    use crate::storage::store::Key;
    use crate::storage::store::sim::Sent;
    let log = &report.degraded.restarts;
    let mut summed: BTreeMap<Key, Sent> = BTreeMap::new();
    // `ended` closes the span's end: a window the run ended in takes its counts at the end of the run, after the
    // last round's incarnations, and the whole run ends at the last round a report can hold.
    let inside = (log.incarnations.iter()).filter(|of| {
        let last = ended && of.round == rounds.end;
        of.actor == actor && (rounds.contains(&of.round) || last)
    });
    for incarnation in inside {
        if !placed(report, incarnation) {
            let (volume, pages) = (incarnation.volume, incarnation.pages);
            let read = format!("round {}: {volume:?}, {pages} pages", incarnation.round);
            return Some(fail(rule, read));
        }
        if let Some((key, sent)) = restart_over(report, incarnation) {
            let at = format!("round {} {key:?}: {sent:?}", incarnation.round);
            return Some(fail(rule, at));
        }
        for (key, sent) in &incarnation.sent {
            let sum = summed.entry(*key).or_default();
            sum.reads += sent.reads;
            sum.writes += sent.writes;
            sum.stopped += sent.stopped;
        }
    }
    // The span's rows sum by key: a whole-run span holds the rows the fleet wrote, one or more to a key.
    let mut spanned: BTreeMap<Key, Sent> = BTreeMap::new();
    for ((_, key), sent) in sent.iter().filter(|((of, _), _)| *of == actor) {
        let sum = spanned.entry(*key).or_default();
        sum.reads += sent.reads;
        sum.writes += sent.writes;
        sum.stopped += sent.stopped;
    }
    (summed != spanned).then(|| {
        let span = match rounds.end {
            u64::MAX => "the whole run".to_string(),
            _ => format!("rounds {rounds:?}"),
        };
        fail(rule, format!("{span}: requests outside an incarnation"))
    })
}

/// The first failure by `rule` among the owner processes the incarnation log names. Each owner actor is one
/// member's process, so an incarnation names the host the configured shape gives its actor's member: one under an
/// actor of no member's owner process, or on another host, fails. Then the whole-run request bound
/// ([`whole_run`]) holds for every actor the log names, in an incarnation or in its whole-run counts, other than
/// `judged`.
fn owners_bound(
    report: &super::Report,
    judged: Option<u32>,
    rule: &'static str,
) -> Option<Verdict> {
    let log = &report.degraded.restarts;
    let shape = &report.config.shape;
    let renamed = (log.incarnations.iter()).find(|of| {
        let member = of.actor.checked_sub(super::restarting::OWNER_ACTORS);
        let host = member.and_then(|member| shape.host_of(member as usize));
        host.map(|host| host.get()) != Some(of.host)
    });
    if let Some(of) = renamed {
        let at = format!("round {}: actor {} on host {}", of.round, of.actor, of.host);
        return Some(fail(rule, at));
    }
    let logged = log.incarnations.iter().map(|of| of.actor);
    let counted = log.totals.iter().map(|((actor, _), _)| *actor);
    let actors: BTreeSet<u32> = logged
        .chain(counted)
        .filter(|actor| Some(*actor) != judged)
        .collect();
    (actors.into_iter()).find_map(|actor| whole_run(report, actor, rule))
}

/// The incarnations of one cell that ran in one host's owner process, in the order they ran: those the log holds
/// for the shard of cell `at` under the actor of member `member` and under `host`, by round, and by log order within
/// one round. The log holds every owner-process incarnation of the run, whatever its shard and host. The judgments
/// read first, next and later incarnations from this order.
fn own_incarnations(
    report: &super::Report,
    (at, member): (usize, usize),
    host: impl Fn(&super::ShardReport) -> crate::failover::records::Host,
) -> Vec<&super::restarting::Incarnation> {
    let actor = super::restarting::owner_actor(member);
    let Some(cell) = report.shards.get(at) else {
        return Vec::new();
    };
    let (shard, host) = (cell.placement.shard.get(), host(cell).get());
    let incarnations = report.degraded.restarts.incarnations.iter();
    let own = incarnations.filter(|of| (of.shard, of.actor, of.host) == (shard, actor, host));
    let mut own: Vec<_> = own.collect();
    own.sort_by_key(|of| of.round);
    own
}

/// The boot tenure of cell `at`'s shard with the host that started it: the tenure of the shard record that names the
/// cell's owner at attempt count `from`, the count the boot left, in the generation of the shard's first record,
/// which the boot keeps. A judged cell's first incarnation read that count,
/// and it is one above the shard's first record: `None` for any other count, which would read a later tenure as
/// the boot. The first record and the boot's are records of the cell's shard, as the history they are filed under
/// is: `None` where either names another shard, whose attempt count seeds no boot of this one. `None` too where no
/// record of the first record's generation holds that count and owner: the next generation starts its attempt
/// count at zero, so a record of it can hold both.
fn boot_of(
    report: &super::Report,
    at: usize,
    from: u32,
) -> Option<(crate::oracle::Tenure, crate::failover::records::Host)> {
    let cell = report.shards.get(at)?;
    let mut histories = report.evidence.histories.iter();
    let (_, history) = histories.find(|(shard, _)| *shard == cell.placement.shard)?;
    let own =
        |record: &&crate::failover::records::ShardRecord| record.shard == cell.placement.shard;
    let seeded = history.first().filter(own)?;
    if seeded.attempts.checked_add(1) != Some(from) {
        return None;
    }
    let boot = (seeded.generation, from, cell.owner);
    let mut records = history.iter().filter(own);
    let record =
        records.find(|record| (record.generation, record.attempts, record.owner) == boot)?;
    let boot = crate::oracle::Tenure {
        g: record.generation.get(),
        a: 2 * u64::from(from),
    };
    Some((boot, cell.owner))
}

/// Whether the first row of `activated`, a shard's activations in order, is the boot tenure `boot_of` reads.
fn booted(
    activated: &[&super::Activation],
    boot: Option<(crate::oracle::Tenure, crate::failover::records::Host)>,
) -> bool {
    let first = activated
        .first()
        .map(|(_, tenure, host, _)| (*tenure, *host));
    boot.is_some() && first == boot
}

/// Whether one of `incarnations` returned the tenure of `activation`, a row of a shard's activations, on that row's
/// host: its bring-up opened a session under that tenure, and it ran on that host.
fn returned<'a>(
    incarnations: impl IntoIterator<Item = &'a &'a super::restarting::Incarnation>,
    activation: &super::Activation,
) -> bool {
    use super::restarting::Ending;
    let (_, activated, host, _) = activation;
    incarnations.into_iter().any(|of| {
        let tenure = matches!(of.ending, Ending::Tenure { tenure, .. } if tenure == *activated);
        tenure && of.host == host.get()
    })
}

/// The incarnations a restart cell judges: the restarts of the faulted cell's shard in its owner's process.
fn own_restarts(report: &super::Report) -> Vec<&super::restarting::Incarnation> {
    let faulted = super::hosts::FAULTED;
    let own = own_incarnations(report, (faulted, faulted), |cell| cell.owner);
    own.into_iter().filter(|of| !of.takeover).collect()
}

/// The incarnations a takeover cell judges: those of the taken cell's shard in the process of its standby, H5.
fn own_takeovers(report: &super::Report) -> Vec<&super::restarting::Incarnation> {
    let (taken, taker) = (super::hosts::TAKEN, super::hosts::TAKER);
    own_incarnations(report, (taken, taker), |cell| cell.standby)
}

/// Whether `of` acquired its tenure by one write of its shard record: it read its volume record and its shard record
/// and wrote the shard record once ([`wrote_record`]), the record read one attempt above the record the run read as
/// the run returned, the tenure its recovery or takeover returned names that record's generation, the run's own host
/// and that attempt, and a tenure a session opened under is that one.
fn swapped(report: &super::Report, of: &super::restarting::Incarnation) -> bool {
    use super::restarting::Ending;
    let above = u64::from(of.from) + 1;
    let named = of.returned.zip(read_records(report, of).next());
    let named = named.is_some_and(|(target, read)| {
        let own = (target.generation, target.owner.get()) == (read.generation, of.host);
        let served = !matches!(of.ending, Ending::Tenure { tenure, .. } if tenure != super::owners::tenure_at(target));
        own && u64::from(target.attempts) == above && served
    });
    wrote_record(of) && u64::from(of.to) == above && named
}

/// Whether `of` ended with a tenure its bring-up opened a session under.
fn served(of: &super::restarting::Incarnation) -> bool {
    matches!(of.ending, super::restarting::Ending::Tenure { .. })
}

/// Whether `of` ran its arm whole: it logged the arm's command sequence and sent exactly the arm's requests of its
/// volume record and of its shard record ([`restart_intended`]), so one whose rows of a record sum past `u64` did
/// not ([`sent_on`]). A restart of a shard its own host last served reports, preempts its own key and reports
/// again. A takeover, and a restart that inherits its shard from another host's session ([`inherits`]), takes the
/// lineage arm: Report #1, the Register of its own pair, which no Report #1 of the fleet's cells lists, the lineage
/// preempt and Report #2.
fn commanded(report: &super::Report, of: &super::restarting::Incarnation) -> bool {
    use crate::storage::store::Key;
    let commands = match of.takeover || inherits(report, of) {
        true => of.commands == ["report", "register", "lineage", "report"],
        false => of.commands == ["report", "preempt", "report"],
    };
    let shard = crate::net::ownership::Shard::new(of.shard).map(Key::Shard);
    let records = [Some(Key::Volume(of.volume)), shard];
    commands
        && records.into_iter().all(|key| {
            key.and_then(|key| Some((sent_on(of, |at| *at == key)?, key)))
                .is_some_and(|(sent, key)| restart_intended(report, &key, of) == Some(sent))
        })
}

/// The failure, under `rule`, of the first of `incarnations` that served without its arm's whole command sequence
/// and record requests: a tenure is one an incarnation returned when that incarnation ran its arm.
fn uncommanded(
    report: &super::Report,
    incarnations: &[&super::restarting::Incarnation],
    rule: &'static str,
) -> Option<Verdict> {
    let mut serving = incarnations.iter();
    let of = serving.find(|of| served(of) && !commanded(report, of))?;
    let commands = format!("round {}: {:?}", of.round, of.commands);
    Some(fail(rule, commands))
}

/// Whether the shard activated the tenure `of` served: its bring-up opened a session, and the shard's activations
/// after its boot tenure hold that tenure on `of`'s host.
fn activation_of(report: &super::Report, of: &super::restarting::Incarnation) -> bool {
    let super::restarting::Ending::Tenure { tenure, .. } = of.ending else {
        return false;
    };
    let rows = report.evidence.activations.iter();
    let mut rows = rows.filter(|(shard, ..)| shard.get() == of.shard).skip(1);
    rows.any(|(_, at, host, _)| (*at, host.get()) == (tenure, of.host))
}

/// Whether `of` served a tenure the shard activated ([`activation_of`]) by its arm run whole ([`commanded`]).
fn opened(report: &super::Report, of: &super::restarting::Incarnation) -> bool {
    commanded(report, of) && activation_of(report, of)
}

/// Whether `of` sent exactly its two role reads: one read of its volume record and one of its shard record.
fn role_reads(of: &super::restarting::Incarnation) -> bool {
    use crate::storage::store::Key;
    let read = crate::storage::store::sim::Sent {
        reads: 1,
        ..Default::default()
    };
    let mut sent = of.sent.clone();
    sent.sort_by_key(|(key, _)| matches!(key, Key::Shard(_)));
    let shard = crate::net::ownership::Shard::new(of.shard);
    shard.is_some_and(|shard| {
        sent[..] == [(Key::Volume(of.volume), read), (Key::Shard(shard), read)]
    })
}

/// Whether `of` sent one request and an outage stopped it: one read of its volume record.
pub(super) fn stopped_read(of: &super::restarting::Incarnation) -> bool {
    let read = crate::storage::store::sim::Sent {
        reads: 1,
        writes: 0,
        stopped: 1,
    };
    of.sent[..] == [(crate::storage::store::Key::Volume(of.volume), read)]
}

/// The takeover a held restart caused, if the run holds one. A restart that ends `Exit::Held` publishes its hold, and
/// the standby the shard record names then takes the shard over on its agent's nomination. The takeover counts when
/// it ran in that standby's process on its host, at or after the first restart of `restarts` held at its recovery
/// target under the record it read, and inside the
/// cell's store window `during`, read the attempt count the held restart read, and returned a tenure by one write of
/// the shard record ([`swapped`]) that the shard activated ([`opened`]). The first such takeover counts; the cell's
/// shard moves once.
fn superseding<'a>(
    report: &'a super::Report,
    restarts: &[&super::restarting::Incarnation],
    during: Option<&std::ops::Range<u64>>,
) -> Option<&'a super::restarting::Incarnation> {
    use super::restarting::Ending;
    let faulted = super::hosts::FAULTED;
    let standby = report.shards.get(faulted)?.placement.standby;
    // The hold is at the restart's recovery target under the record it read, which names its host owner: one
    // attempt above that record once its bump returned, and the record's own attempt when the bump ended it.
    let holds = |of: &super::restarting::Incarnation, held: crate::oracle::Tenure| {
        let at_bump = matches!(
            of.ending,
            Ending::Refused {
                check: Some(crate::failover::report::RecoveryCheck::Bump),
                ..
            }
        );
        let above = u64::from(wrote_record(of) && !at_bump);
        read_records(report, of).any(|read| {
            let at = crate::oracle::Tenure {
                g: read.generation.get(),
                a: 2 * (u64::from(read.attempts) + above),
            };
            read.owner.get() == of.host && at == held
        })
    };
    let mut held = restarts.iter();
    let held = held.find(
        |of| matches!(of.ending, Ending::Refused { held: Some(held), .. } if holds(of, held)),
    )?;
    let own = own_incarnations(report, (faulted, standby), |cell| cell.standby);
    own.into_iter().find(|of| {
        let caused = of.round >= held.round && of.from == held.from;
        let inside = during.is_none_or(|rounds| rounds.contains(&of.round));
        let served = of.takeover && opened(report, of);
        caused && inside && served && swapped(report, of)
    })
}

/// The contract of a restart cell's incarnations. In order: an incarnation that a failed role read or step-1 read
/// ended logs no reservation command, and one whose bump a store fault ended logs its Report #1 and no command after
/// it, by
/// [`RESTART_DEVICE`]; an incarnation that acquired a tenure, whether its bring-up opened a session, opened none or
/// the fleet dropped the tenure, wrote the shard record once, left the record one attempt above the record it read
/// and returned a tenure that names that attempt, and the tenure a session opened under is that one, by
/// [`RESTART_BUMP`]; under latency its bring-up waited every charged round and its charge is the
/// latency of each request, by [`RESTART_LATENCY`]; under a kill arm an incarnation before the first regressed read
/// that acquired a tenure fails [`RESTART_KILLED`], whether its bring-up opened a session, opened none or the fleet
/// dropped the tenure.
fn restart_contract(
    report: &super::Report,
    restarts: &[&super::restarting::Incarnation],
    cell: super::restarting::Cell,
) -> Option<Verdict> {
    use super::restarting::Ending;
    use crate::failover::report::RecoveryCheck;
    for incarnation in restarts {
        let at = format!("round {}", incarnation.round);
        let allowed: &[&str] = match &incarnation.ending {
            Ending::Unread { .. }
            | Ending::Refused {
                check: Some(RecoveryCheck::Records),
                ..
            } => &[],
            Ending::Refused {
                check: Some(RecoveryCheck::Bump),
                ..
            } => &["report"],
            _ => continue,
        };
        // A restart that ended at its bump reached it: it logged its Report #1 and sent its write of the shard
        // record after its record reads.
        let bumped = allowed.len() == 1;
        if bumped && !wrote_record(incarnation) {
            let unsent = format!("{at}: a bump refusal with no bump sent");
            return Some(fail(RESTART_BUMP, unsent));
        }
        if (bumped && incarnation.commands.is_empty())
            || !allowed.starts_with(&incarnation.commands)
        {
            return Some(fail(
                RESTART_DEVICE,
                format!("{at}: {:?}", incarnation.commands),
            ));
        }
    }
    // The supervisor reruns the incarnation a regressed read ended, and that rerun reads the current record.
    let regressed = (restarts.iter())
        .position(|of| of.ending.store() == Some(crate::failover::report::StoreClass::Regression));
    for (index, incarnation) in restarts.iter().enumerate() {
        let at = format!("round {}", incarnation.round);
        // Each of these endings holds a tenure the incarnation's recovery returned.
        let acquired = matches!(
            incarnation.ending,
            Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded
        );
        let early = regressed.is_none_or(|regressed| index < regressed);
        if acquired && cell.arm().is_some() && early {
            return Some(fail(RESTART_KILLED, at));
        }
        if !acquired {
            continue;
        }
        if !swapped(report, incarnation) {
            let (from, to) = (incarnation.from, incarnation.to);
            let bump = format!("{at}: {:?} from {from} to {to}", incarnation.returned);
            return Some(fail(RESTART_BUMP, bump));
        }
        let Ending::Tenure {
            charged, deferred, ..
        } = incarnation.ending
        else {
            continue;
        };
        if let Some(super::faults::Action::Latency(rounds)) = cell.window() {
            let sent: u64 = (incarnation.sent.iter())
                .map(|(_, sent)| sent.reads + sent.writes)
                .sum();
            let latency = sent * rounds;
            if deferred < charged || charged != latency {
                let late = format!("{at}: charged {charged} of {latency}, deferred {deferred}");
                return Some(fail(RESTART_LATENCY, late));
            }
        }
    }
    None
}

/// The judgment of a restart cell (`restarting::Cell`), `None` in every other scenario, over the incarnations of the
/// faulted cell's shard in its owner's process ([`own_restarts`]). In order: a run with no such incarnation, a
/// window over the owner process other than the one the cell's script names ([`owner_window`], `Cell::window`), or a
/// window cell with no window or a window the report holds open, fails [`RESTART_UNJUDGED`]; the
/// contract ([`restart_contract`]); the shard's first activation is its boot tenure ([`boot_of`]), and each later one
/// is a tenure one of those incarnations returned, or the tenure of the takeover a held restart caused
/// ([`superseding`]), on the host of the incarnation that returned it ([`returned`]), by [`RESTART_MINTED`]; every other shard keeps its boot tenure and serves every GET offered it, by
/// [`RESTART_OTHERS`]; each incarnation of the log under its host's owner actor, and the request bound over the
/// whole run ([`whole_run`]) of every other owner process the log names ([`owners_bound`]), the superseding
/// takeover's among them, by [`RESTART_BOUND`]; the request bound of the restarting process during the fault and
/// in the first recovery window, by [`RESTART_BOUND`] and [`RESTART_HEAL_BOUND`], and in every cell the same bound
/// over the whole run, which holds the incarnations outside the two spans, by [`RESTART_BOUND`]; each of
/// those incarnations that served, and the
/// superseding takeover, logged its arm's command sequence ([`commanded`]), by [`RESTART_MINTED`]; and in the outage and unknown-reply cells the first incarnation at or after the heal returns a
/// tenure the shard activated ([`opened`]), or the takeover a held restart caused served the shard, by
/// [`RESTART_UNRECOVERED`].
/// Before that last rule, in every cell, each incarnation after a failed record read is the fleet's rerun of the
/// process ([`restart_rerun`]), by [`RESTART_RERUN`].
pub(crate) fn restart_verdict(report: &super::Report) -> Option<Verdict> {
    use super::restarting::{Cell, owner_actor};
    let cell = report.config.scenario.restart_cell()?;
    let log = &report.degraded.restarts;
    let actor = owner_actor(super::hosts::FAULTED);
    let (window, scripted) = owner_window(report, super::hosts::FAULTED, cell.window());
    let during = window.and_then(|window| window.during());
    let restarts = own_restarts(report);
    if restarts.is_empty() || !scripted || cell.windowed() && during.is_none() {
        return Some(fail(RESTART_UNJUDGED, cell.name()));
    }
    // The latency cell's owner process runs one incarnation, its restart.
    let of_actor = log.incarnations.iter().filter(|of| of.actor == actor);
    if cell == Cell::Latency && of_actor.count() != 1 {
        return Some(fail(RESTART_LATENCY, "another incarnation"));
    }
    if let Some(failed) = restart_contract(report, &restarts, cell) {
        return Some(failed);
    }
    let shard = restarts[0].shard;
    let activated = report.evidence.activations.iter();
    let of_shard: Vec<_> = activated.filter(|(of, ..)| of.get() == shard).collect();
    let rounds = during.as_ref().map(|(rounds, _)| rounds);
    let superseding = superseding(report, &restarts, rounds);
    // The first activation is the shard's boot tenure; every later one is a tenure an incarnation returned, on that
    // incarnation's host.
    if !booted(
        &of_shard,
        boot_of(report, super::hosts::FAULTED, restarts[0].from),
    ) {
        let first = of_shard.first().map(|(_, tenure, _, _)| tenure);
        return Some(fail(
            RESTART_MINTED,
            format!("shard {shard} boot {first:?}"),
        ));
    }
    let minted = (of_shard.iter().skip(1))
        .find(|activation| !returned(restarts.iter().chain(&superseding), activation));
    if let Some((_, tenure, _, _)) = minted {
        return Some(fail(RESTART_MINTED, format!("shard {shard} {tenure:?}")));
    }
    let judged: Vec<_> = restarts.iter().chain(&superseding).copied().collect();
    let others = report.shards.iter().enumerate();
    for (cell, other) in others.filter(|(_, of)| of.placement.shard.get() != shard) {
        let at = other.placement.shard;
        let activations = (report.evidence.activations.iter()).filter(|(of, ..)| *of == at);
        let activations: Vec<_> = activations.collect();
        // The one activation is the shard's boot tenure on its owner's host: the boot bumped the shard's first
        // record once.
        let mut histories = report.evidence.histories.iter();
        let first = histories.find(|(of, _)| *of == at);
        let first = first.and_then(|(_, records)| records.first());
        let bumped = first.and_then(|first| first.attempts.checked_add(1));
        let boot = bumped.and_then(|bumped| boot_of(report, cell, bumped));
        let served = other.neighbour.served == other.neighbour.offered;
        if activations.len() != 1 || !booted(&activations, boot) || !served {
            return Some(fail(RESTART_OTHERS, format!("shard {}", at.get())));
        }
    }
    // Each incarnation runs in its host's owner process, and every other owner process the log names holds the
    // same bound over the whole run: the superseding takeover's, and one whose requests no incarnation holds.
    if let Some(failed) = owners_bound(report, Some(actor), RESTART_BOUND) {
        return Some(failed);
    }
    let (Some(window), Some(during)) = (window, during) else {
        let bound = whole_run(report, actor, RESTART_BOUND);
        let bound = bound.or_else(|| uncommanded(report, &judged, RESTART_MINTED));
        return bound.or_else(|| restart_rerun(report, None));
    };
    if let Some(failed) = restart_span(report, (actor, ended(window)), &during, RESTART_BOUND) {
        return Some(failed);
    }
    let first = window.first();
    let failed = first
        .as_ref()
        .and_then(|first| restart_span(report, (actor, false), first, RESTART_HEAL_BOUND));
    if failed.is_some() {
        return failed;
    }
    // The incarnations outside the two spans hold the same bound, over the whole run.
    if let Some(failed) = whole_run(report, actor, RESTART_BOUND) {
        return Some(failed);
    }
    if let Some(failed) = uncommanded(report, &judged, RESTART_MINTED) {
        return Some(failed);
    }
    if let Some(failed) = restart_rerun(report, Some(window)) {
        return Some(failed);
    }
    let recovers = matches!(cell, Cell::Outage | Cell::Unknown { .. });
    let healed = window.healed();
    let after = healed.and_then(|healed| restarts.iter().find(|of| of.round >= healed));
    let restarted = after.is_some_and(|of| opened(report, of));
    // A held restart's shard recovers by its standby's takeover, which leaves the owner no restart to run.
    let recovered = restarted || superseding.is_some();
    (recovers && !recovered).then(|| fail(RESTART_UNRECOVERED, format!("healed {healed:?}")))
}

pub(crate) fn restart_witnesses(
    report: &super::Report,
    cell: super::restarting::Cell,
) -> Vec<(bool, &'static str)> {
    use super::hosts::{
        FIRST_RESTART_REQUEST, RESTART_AFTER_HEAL, RESTART_DEFERRED, RESTART_REBUMPED,
        RESTART_REFUSED, RESTART_REGRESSED, RESTART_SUPERSEDED,
    };
    use super::restarting::{Cell, Ending, owner_actor};
    use crate::failover::report::StoreClass;
    let restarts = own_restarts(report);
    let actor = owner_actor(super::hosts::FAULTED);
    let window = (report.degraded.windows.iter()).find(|window| window.reach.holds(actor));
    let during = window
        .and_then(|window| window.during())
        .map(|(rounds, _)| rounds);
    let heal = window.and_then(|window| window.healed());
    let inside = |round: u64| {
        during
            .as_ref()
            .is_some_and(|rounds| rounds.contains(&round))
    };
    let tenure = |of: &super::restarting::Incarnation| opened(report, of);
    let superseded = superseding(report, &restarts, during.as_ref()).is_some();
    let mut witnesses = Vec::new();
    if cell.windowed() {
        witnesses.push((healed(&report.degraded), FAULT_HEALED));
    }
    match cell {
        Cell::Outage => {
            // The outage refuses every restart inside it at its role read's one request, the stopped read of the
            // volume record, and the fleet reruns a refused restart a round later, so the restarts fill the rounds
            // from the first one to the heal. The cell's script crashes the host in the round the window fires and
            // returns it `DOWN_ROUNDS` rounds later, where the first restart runs: the host is down before that
            // round, so a restart ahead of it is none of the fleet's.
            let within: Vec<_> = restarts.iter().filter(|of| inside(of.round)).collect();
            let rerun = within.first().zip(during.as_ref());
            let rerun = rerun.is_some_and(|(first, rounds)| {
                let returned = rounds.start.saturating_add(super::restarting::DOWN_ROUNDS);
                first.round == returned
                    && (within.iter().map(|of| of.round)).eq(first.round..rounds.end)
            });
            let refused = rerun
                && within.iter().all(|of| {
                    of.ending.store() == Some(StoreClass::Unavailable) && stopped_read(of)
                });
            witnesses.push((refused, RESTART_REFUSED));
        }
        Cell::Unknown { commit } => {
            // Every restart that ends at an unknown bump ran inside the window and sent that bump after its record
            // reads and its Report #1, its one reservation command.
            let bumps: Vec<usize> = (0..restarts.len())
                .filter(|&at| restarts[at].ending.unknown_bump())
                .collect();
            let sent = |at: &usize| {
                let of = restarts[*at];
                inside(of.round) && wrote_record(of) && of.commands == ["report"]
            };
            let refused = !bumps.is_empty() && bumps.iter().all(sent);
            witnesses.push((refused, RESTART_REFUSED));
            if commit {
                let rebumped = bumps.iter().all(|&at| {
                    let from = restarts[at].from.checked_add(1);
                    let after = restarts[at].round;
                    (restarts[at + 1..].iter())
                        .any(|of| of.round >= after && tenure(of) && Some(of.from) == from)
                });
                witnesses.push((refused && rebumped, RESTART_REBUMPED));
            } else {
                witnesses.push((refused && superseded, RESTART_SUPERSEDED));
            }
        }
        Cell::Latency => {
            let deferred = restarts.iter().any(|of| {
                inside(of.round)
                    && tenure(of)
                    && matches!(of.ending, Ending::Tenure { charged, deferred, .. } if charged > 0 && deferred == charged)
            });
            witnesses.push((deferred, RESTART_DEFERRED));
        }
        Cell::LostWrite => {
            let dropped = restarts.first().is_some_and(|of| {
                let coverage = Some(crate::failover::report::RecoveryCheck::Coverage);
                let above = 2 * (u64::from(of.from) + 1);
                let fenced = matches!(
                    of.ending,
                    Ending::Refused { check, held: Some(held), .. } if check == coverage && held.a == above
                );
                inside(of.round) && fenced && wrote_record(of) && of.to == of.from
            });
            let later = restarts.get(1..).unwrap_or_default();
            let regressed = !later.is_empty()
                && later
                    .iter()
                    .all(|of| of.ending.store() == Some(StoreClass::Regression) && role_reads(of));
            witnesses.push((dropped && regressed, RESTART_REGRESSED));
        }
        Cell::StaleCurrentRead => {
            // A regressed read ends a role read that sent both of its reads.
            let regressed = restarts
                .iter()
                .filter(|of| of.ending.store() == Some(StoreClass::Regression));
            let mut regressed = regressed.peekable();
            let regressed = regressed.peek().is_some() && regressed.all(|of| role_reads(of));
            witnesses.push((regressed, RESTART_REGRESSED));
        }
        Cell::RecordReadFails => {
            witnesses.push((
                records_rerun(report),
                super::hosts::RERUN_AFTER_REFUSED_RECORDS,
            ));
        }
    }
    if matches!(cell, Cell::Outage | Cell::Unknown { commit: true }) {
        // The first restart at or after the heal runs inside the first recovery window and sends its requests there.
        let first = window.and_then(|window| window.first());
        let after = heal.and_then(|heal| restarts.iter().find(|of| of.round >= heal));
        let requested = first.zip(after).is_some_and(|((rounds, sent), of)| {
            let counted = sent.iter().any(|((of, _), _)| *of == actor);
            rounds.contains(&of.round) && !of.sent.is_empty() && counted
        });
        witnesses.push((requested, FIRST_RESTART_REQUEST));
        let after =
            heal.is_some_and(|heal| (restarts.iter()).any(|of| of.round >= heal && tenure(of)));
        witnesses.push((after, RESTART_AFTER_HEAL));
    }
    if cell == Cell::Outage {
        // The incarnation that serves after the heal is the fleet's rerun of a refused one: its predecessor's record
        // read failed one round earlier, and no return of the host came between them.
        let boots = &report.degraded.restarts.boots;
        let rerun = (restarts.iter().enumerate()).any(|(index, of)| {
            let earlier = index.checked_sub(1).map(|at| restarts[at]);
            let returned = |refused: &super::restarting::Incarnation| {
                (boots.iter()).any(|&boot| refused.round < boot && boot <= of.round)
            };
            heal.is_some_and(|heal| of.round >= heal)
                && tenure(of)
                && earlier.is_some_and(|refused| {
                    record_read_failed(refused)
                        && refused.round.checked_add(1) == Some(of.round)
                        && !returned(refused)
                })
        });
        let counted = report.hosts.refused_reruns > 0;
        witnesses.push((rerun && counted, super::hosts::RERUN_AFTER_REFUSED_READ));
    }
    witnesses
}

pub(crate) const TAKEOVER_DEVICE: &str = "a takeover that a store fault refused at or before its compare-and-swap logged a reservation command";
pub(crate) const TAKEOVER_MINTED: &str = "a takeover cell's shard activated a tenure that no takeover or restart of its successor returned";
pub(crate) const TAKEOVER_UNKNOWN: &str = "after a takeover compare-and-swap with an unknown reply, the successor's next incarnation neither took the lineage arm one attempt above the committed write nor waited as standby under the predecessor's record";
pub(crate) const TAKEOVER_SWAP: &str = "a takeover or the restart that followed it acquired a tenure other than one attempt above the record it read, or sent other than one write of the shard record";
pub(crate) const TAKEOVER_LATENCY: &str = "a takeover inside a store latency window started its bring-up before the rounds its requests were charged passed, or was charged other than the latency of each request it sent, or its process ran another incarnation in the latency cell";
pub(crate) const TAKEOVER_BOUND: &str = "a takeover sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run";
pub(crate) const TAKEOVER_HEAL_BOUND: &str = "a takeover sent more requests of a record in one incarnation than its intended operations, or its store actor sent a request outside an incarnation, in the first recovery window";
pub(crate) const TAKEOVER_UNRECOVERED: &str =
    "the first takeover after a takeover cell's store window healed did not return a tenure";
pub(crate) const TAKEOVER_UNJUDGED: &str = "a takeover cell lacks the takeover attempts or the closed store window its judgment reads, or holds a store window over its taker that its script does not name";

/// The incarnation that ran next after `incarnations[at]`: the earliest by round among those at or after its round,
/// and by log order among those of one round.
fn successor<'a>(
    incarnations: &[&'a super::restarting::Incarnation],
    at: usize,
) -> Option<&'a super::restarting::Incarnation> {
    let order = |index: usize| (incarnations[index].round, index);
    let later = (0..incarnations.len()).filter(|&index| order(index) > order(at));
    later
        .min_by_key(|&index| order(index))
        .map(|index| incarnations[index])
}

/// The first store window that reaches the owner process of `member`, and whether the run's windows over that process
/// are the cell's script. A window reaches the process by its owner actor or by its host's index, since the process's
/// store stands inside both reaches (`Fleet::owner_store`). The script fires `scripted` over the owner actor alone,
/// or no window: a window of another fault, of another reach or at the host's index, and a second window, are
/// evidence of another run.
fn owner_window(
    report: &super::Report,
    member: usize,
    scripted: Option<super::faults::Action>,
) -> (Option<&super::faults::Window>, bool) {
    let actor = super::restarting::owner_actor(member);
    let reaches = |window: &&super::faults::Window| {
        window.reach.holds(actor) || window.reach.holds(member as u32)
    };
    let mut over = report.degraded.windows.iter().filter(reaches);
    let window = over.next();
    let named = match (window, scripted) {
        (None, None) => true,
        (Some(window), Some(action)) => {
            window.action == action && window.reach == super::faults::Reach::Listed(vec![actor])
        }
        _ => false,
    };
    (window, named && over.next().is_none())
}

/// Whether `next` waited as standby under the predecessor's record: it left the record's attempt count as it read it
/// and returned no owner target, logged no command, sent exactly its two role reads ([`role_reads`]), and its role
/// read returned `Role::Standby` with the record's whole target. The predecessor's record is the one a takeover that read attempt
/// count `from` read: the generation and the host of the shard's activation at that attempt count, and `from`.
fn waited_under(report: &super::Report, from: u32, next: &super::restarting::Incarnation) -> bool {
    let mut activations = report.evidence.activations.iter();
    let predecessor = activations
        .find(|(shard, tenure, _, _)| shard.get() == next.shard && tenure.a == 2 * u64::from(from));
    let named = next.standby.zip(predecessor);
    let named = named.is_some_and(|(target, (_, tenure, host, _))| {
        super::owners::tenure_at(target) == *tenure && target.owner == *host
    });
    let waits = next.ending == super::restarting::Ending::Waits;
    let unmoved = next.to == next.from && next.returned.is_none();
    waits && unmoved && next.commands.is_empty() && role_reads(next) && named
}

/// The judgment of a takeover cell (`restarting::Takeover`) over the incarnations of H5's owner process for s2
/// ([`own_takeovers`]), `None` in every other scenario. In order: a run with no takeover of s2, a window over the
/// taker's owner process other than the one the cell's script names ([`owner_window`], `Takeover::window`), or a
/// window cell with no closed window, fails [`TAKEOVER_UNJUDGED`]; a takeover that ended other than with a tenure logged no
/// reservation command, by [`TAKEOVER_DEVICE`]; the first activation of s2 is its boot tenure ([`boot_of`]), and each
/// later one is a tenure a takeover or a restart of H5 returned, on H5 ([`returned`]), by [`TAKEOVER_MINTED`]; under latency the takeover's bring-up waited every charged
/// round of its requests, by [`TAKEOVER_LATENCY`]; each takeover whose compare-and-swap's reply was unknown sent
/// that write after its record reads ([`wrote_record`]) and ended with no hold, and the next by round ([`successor`])
/// incarnation took the lineage arm one attempt above the committed write and served, or, when the write did not
/// commit, waited as standby under the predecessor's record ([`waited_under`]), by [`TAKEOVER_UNKNOWN`]; each
/// takeover and each following restart that acquired a tenure wrote the shard record once, left the record one
/// attempt above the record it read and returned and served a tenure that names that attempt, by
/// [`TAKEOVER_SWAP`]; each incarnation of the log under its host's owner actor, and the request bound over the
/// whole run ([`whole_run`]) of every other owner process the log names ([`owners_bound`]), by [`TAKEOVER_BOUND`],
/// ahead of the bounds below, which choose an incarnation's arm by the host it names; the request bound of the
/// taker's process during the fault and in the first recovery window, by [`TAKEOVER_BOUND`] and
/// [`TAKEOVER_HEAL_BOUND`], and in every cell the same bound over the whole run, which holds the incarnations
/// outside the two spans, by [`TAKEOVER_BOUND`]; each incarnation that served logged
/// its arm's command
/// sequence ([`commanded`]), by [`TAKEOVER_MINTED`]; and under the outage the first takeover at or after the heal returned a tenure the shard
/// activated ([`opened`]), by [`TAKEOVER_UNRECOVERED`].
/// In the cell whose write did not commit, the successor then took the shard over by the repeated nomination's
/// takeover ([`retake_verdict`]), by [`TAKEOVER_RETAKEN`], judged right after [`TAKEOVER_UNKNOWN`].
pub(crate) fn takeover_verdict(report: &super::Report) -> Option<Verdict> {
    use super::restarting::{Ending, Takeover, owner_actor};
    let cell = report.config.scenario.takeover_cell()?;
    let shard = super::hosts::TAKEN as u32 + 1;
    let log = &report.degraded.restarts;
    let of_shard = own_takeovers(report);
    let actor = owner_actor(super::hosts::TAKER);
    let (window, scripted) = owner_window(report, super::hosts::TAKER, cell.window());
    let windowed = matches!(cell, Takeover::Outage | Takeover::Latency);
    let during = window.and_then(|window| window.during());
    if !of_shard.iter().any(|of| of.takeover) || !scripted || windowed && during.is_none() {
        return Some(fail(TAKEOVER_UNJUDGED, cell.name()));
    }
    // The latency cell's taker process runs one incarnation, its takeover.
    let of_actor = log.incarnations.iter().filter(|of| of.actor == actor);
    if cell == Takeover::Latency && of_actor.count() != 1 {
        return Some(fail(TAKEOVER_LATENCY, "another incarnation"));
    }
    for of in of_shard.iter().filter(|of| of.takeover) {
        let tenure = matches!(of.ending, Ending::Tenure { .. } | Ending::Unopened);
        if !tenure && !of.commands.is_empty() {
            return Some(fail(
                TAKEOVER_DEVICE,
                format!("round {}: {:?}", of.round, of.commands),
            ));
        }
    }
    let activated = report.evidence.activations.iter();
    let activated: Vec<_> = activated.filter(|(of, ..)| of.get() == shard).collect();
    // The first activation is the shard's boot tenure; every later one is a tenure an incarnation returned, on that
    // incarnation's host.
    if !booted(
        &activated,
        boot_of(report, super::hosts::TAKEN, of_shard[0].from),
    ) {
        let first = activated.first().map(|(_, tenure, _, _)| tenure);
        return Some(fail(
            TAKEOVER_MINTED,
            format!("shard {shard} boot {first:?}"),
        ));
    }
    let minted = (activated.iter().skip(1)).find(|activation| !returned(&of_shard, activation));
    if let Some((_, tenure, _, _)) = minted {
        return Some(fail(TAKEOVER_MINTED, format!("shard {shard} {tenure:?}")));
    }
    for of in &of_shard {
        let Ending::Tenure {
            charged, deferred, ..
        } = of.ending
        else {
            continue;
        };
        if let (Some(super::faults::Action::Latency(rounds)), true) = (cell.window(), of.takeover) {
            let sent: u64 = of
                .sent
                .iter()
                .map(|(_, sent)| sent.reads + sent.writes)
                .sum();
            let latency = sent * rounds;
            if deferred < charged || charged != latency {
                let late = format!(
                    "round {}: charged {charged} of {latency}, deferred {deferred}",
                    of.round
                );
                return Some(fail(TAKEOVER_LATENCY, late));
            }
        }
    }
    if let Takeover::Unknown { commit } = cell {
        // Every takeover whose compare-and-swap's reply was unknown is judged with the incarnation after it.
        let unknown = |of: &super::restarting::Incarnation| {
            of.takeover
                && matches!(
                    of.ending,
                    Ending::Refused {
                        check: Some(crate::failover::report::RecoveryCheck::TakeOver),
                        store: Some(crate::failover::report::StoreClass::Unknown),
                        ..
                    }
                )
        };
        for at in (0..of_shard.len()).filter(|&at| unknown(of_shard[at])) {
            // The unknown reply is the reply of the compare-and-swap this takeover sent after its record reads, and
            // it ends the takeover with no hold.
            let unheld = matches!(of_shard[at].ending, Ending::Refused { held: None, .. });
            if !unheld || !wrote_record(of_shard[at]) {
                let round = of_shard[at].round;
                let unsent = format!("round {round}: a hold, or no compare-and-swap sent");
                return Some(fail(TAKEOVER_UNKNOWN, unsent));
            }
            let read = of_shard[at].from;
            let held = |next: &super::restarting::Incarnation| match (commit, &next.ending) {
                (true, Ending::Tenure { tenure, .. }) => {
                    let Some(from) = read.checked_add(1) else {
                        return false;
                    };
                    !next.takeover
                        && activation_of(report, next)
                        && next.commands.contains(&"lineage")
                        && next.from == from
                        && tenure.a == 2 * (u64::from(from) + 1)
                }
                (false, Ending::Waits) => {
                    !next.takeover && next.from == read && waited_under(report, read, next)
                }
                _ => false,
            };
            let next = successor(&of_shard, at);
            if !next.is_some_and(held) {
                return Some(fail(
                    TAKEOVER_UNKNOWN,
                    format!("{:?}", next.map(|next| &next.ending)),
                ));
            }
        }
        if let Some(failed) = retake_verdict(report, &of_shard) {
            return Some(failed);
        }
    }
    // A takeover or a following restart that acquired a tenure did so by one write of the shard record.
    for of in &of_shard {
        let acquired = matches!(
            of.ending,
            Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded
        );
        if acquired && !swapped(report, of) {
            let (from, to) = (of.from, of.to);
            let swap = format!("round {}: {:?} from {from} to {to}", of.round, of.returned);
            return Some(fail(TAKEOVER_SWAP, swap));
        }
    }
    // Each incarnation runs in its host's owner process, and every other owner process the log names holds the
    // same bound over the whole run. The bounds below read an incarnation's arm from the host it names.
    if let Some(failed) = owners_bound(report, Some(actor), TAKEOVER_BOUND) {
        return Some(failed);
    }
    let (Some(window), Some(during)) = (window, during) else {
        let bound = whole_run(report, actor, TAKEOVER_BOUND);
        return bound.or_else(|| uncommanded(report, &of_shard, TAKEOVER_MINTED));
    };
    if let Some(failed) = restart_span(report, (actor, ended(window)), &during, TAKEOVER_BOUND) {
        return Some(failed);
    }
    let first = window.first();
    let failed = first
        .as_ref()
        .and_then(|first| restart_span(report, (actor, false), first, TAKEOVER_HEAL_BOUND));
    if failed.is_some() {
        return failed;
    }
    // The incarnations outside the two spans hold the same bound, over the whole run.
    if let Some(failed) = whole_run(report, actor, TAKEOVER_BOUND) {
        return Some(failed);
    }
    if let Some(failed) = uncommanded(report, &of_shard, TAKEOVER_MINTED) {
        return Some(failed);
    }
    let healed = window.healed();
    let after =
        healed.and_then(|healed| (of_shard.iter()).find(|of| of.takeover && of.round >= healed));
    let recovered = after.is_some_and(|of| opened(report, of));
    (cell == Takeover::Outage && !recovered)
        .then(|| fail(TAKEOVER_UNRECOVERED, format!("healed {healed:?}")))
}

/// The round the host loop of a takeover cell starts the sweep of `row` in, a row of
/// [`HostLog::sweeps`](super::hosts::HostLog::sweeps), for a recovery after the crash of the cell's lost host that
/// lasted `rounds` rounds, counted since the hosts started as the row counts it. The loop sweeps a recovery in the
/// round it finds the recovery's session active. That is the round the recovery ended in, `rounds` after the crash,
/// which the first episode of the cell's script is (`HostLog::fired`), or the round the sweep the loop ran ahead of
/// it ended in, the row before `row` in the log, where that round is the later one. `None` for a row the log does
/// not hold, in a report whose first episode did not fire, and for a recovery whose end passes `u64`.
fn sweep_start(report: &super::Report, row: &(u32, u64, u64), rounds: u64) -> Option<u64> {
    let log = &report.hosts;
    let crashed = log.fired.first().copied().flatten()?;
    let at = log.sweeps.iter().position(|of| of == row)?;
    let ahead = at.checked_sub(1).map_or(0, |ahead| log.sweeps[ahead].2);
    Some(crashed.checked_add(rounds)?.max(ahead))
}

/// Whether the report bears out `row`, a sweep row of [`HostLog::sweeps`](super::hosts::HostLog::sweeps), as the
/// recovery sweep of a takeover of its shard: the shard's sweep rows and its takeover incarnations that returned a
/// tenure are equal in number, and each of those incarnations returned a tenure of its own; the takeover at the
/// row's place among them acquired its tenure by one write of the shard record ([`swapped`]), under a record that
/// its own read returned and that names its host standby ([`admitted`]), served a tenure the shard activated by its
/// arm run whole ([`opened`]) and began no later than the sweep; the shard's report holds that tenure's recovery
/// after a crash, on the takeover's host and with a sweep, and the row starts in the round the host loop swept
/// that recovery in ([`sweep_start`]); and the sweep ended no earlier than it started and lasted at most
/// [`SETTLE_ROUNDS`](super::degraded::SETTLE_ROUNDS) rounds for each GET it sends, one for each object of the shape
/// and one for a filled object. A report states the round a sweep ended in by its row alone. Two clauses read that
/// round, the length bound and the start of the row after it in the log ([`sweep_start`]), so a row lengthened
/// inside the bound still counts, and so does the row after it when it starts at the end the longer row states.
fn recovery_sweep(report: &super::Report, row: &(u32, u64, u64)) -> bool {
    use super::restarting::Ending;
    let &(shard, from, to) = row;
    let rows: Vec<_> = (report.hosts.sweeps.iter())
        .filter(|(of, ..)| *of == shard)
        .collect();
    let takes: Vec<_> = (report.degraded.restarts.incarnations.iter())
        .filter(|of| of.takeover && of.shard == shard)
        .filter_map(|of| match of.ending {
            Ending::Tenure { tenure, .. } => Some((of, tenure)),
            _ => None,
        })
        .collect();
    // A takeover moves the shard record one attempt, so each returns a tenure of its own. Incarnations that share a
    // tenure are one takeover logged more than once, and every sweep row of their shard is refused.
    let tenures: BTreeSet<_> = takes.iter().map(|(_, tenure)| *tenure).collect();
    let distinct = tenures.len() == takes.len();
    let at = rows.iter().position(|of| *of == row);
    let take = at.filter(|_| distinct && rows.len() == takes.len());
    let Some(&(take, tenure)) = take.and_then(|at| takes.get(at)) else {
        return false;
    };
    let mut recoveries = (report.shards.iter())
        .filter(|of| of.placement.shard.get() == shard)
        .flat_map(|of| of.recoveries.iter());
    let recovered = recoveries.any(|of| {
        let own = of.tenure == tenure && of.host.get() == take.host;
        let swept = of.after_crash && of.sweep.is_some();
        own && swept && sweep_start(report, row, of.rounds) == Some(from)
    });
    let gets = u64::from(report.config.shape.objects) + 1;
    let bound = gets.saturating_mul(super::degraded::SETTLE_ROUNDS);
    let read = take
        .returned
        .is_some_and(|target| admitted(report, take, target));
    let taken = swapped(report, take) && read && opened(report, take) && take.round <= from;
    taken && recovered && to.checked_sub(from).is_some_and(|lasted| lasted <= bound)
}

/// The witnesses of a takeover cell: in a window cell, every fault healed and its first recovery window closed;
/// under the outage, takeovers inside the window, one or two rounds apart from its first two rounds to its last
/// two, each refused at its one stopped read of the volume record, the first takeover at or after the heal inside
/// the first recovery window with its requests, and a takeover after the heal that returned a tenure the shard
/// activated ([`opened`]); under
/// latency, a takeover inside the window whose bring-up waited its charge and whose tenure the shard activated; and
/// under an unknown compare-and-swap, a takeover refused with its reply unknown (`unknown-takeover-cas`), followed
/// by a lineage restart that served when the write committed, or by a standby wait when it did not.
/// After that standby wait, also a later takeover by the successor that served
/// (`retaken-after-repeated-nomination`).
pub(crate) fn takeover_witnesses(
    report: &super::Report,
    cell: super::restarting::Takeover,
) -> Vec<(bool, &'static str)> {
    use super::hosts::{
        FIRST_TAKEOVER_REQUEST, TAKEOVER_AFTER_HEAL, TAKEOVER_DEFERRED, TAKEOVER_LINEAGE,
        TAKEOVER_REFUSED, TAKEOVER_STANDBY, UNKNOWN_TAKEOVER_CAS,
    };
    use super::restarting::{Ending, Takeover, owner_actor};
    use crate::failover::report::{RecoveryCheck, StoreClass};
    let of_shard = own_takeovers(report);
    let actor = owner_actor(super::hosts::TAKER);
    let window = (report.degraded.windows.iter()).find(|window| window.reach.holds(actor));
    let rounds = window
        .and_then(|window| window.during())
        .map(|(rounds, _)| rounds);
    let inside = |round: u64| {
        rounds
            .as_ref()
            .is_some_and(|rounds| rounds.contains(&round))
    };
    let heal = window.and_then(|window| window.healed());
    let mut witnesses = Vec::new();
    match cell {
        Takeover::Outage => {
            witnesses.push((healed(&report.degraded), FAULT_HEALED));
            // The outage refuses every takeover inside it at its one request, the stopped read of the volume record.
            // The agent delivers its witness again each period, so the takeovers run one or two rounds apart from
            // the outage's first two rounds to its last two, with one longer gap: the fleet's host loop runs no
            // standby period while it sweeps the recoveries of the lost host's other shards. That gap is those
            // sweeps (`HostLog::sweeps`): each of another shard's sweeps inside it starts at most two rounds after
            // the takeover before the gap or the end of the sweep before it, and the takeover after the gap runs at
            // most two rounds after the last one ends. A sweep row counts when the report bears it out as a
            // takeover's recovery sweep (`recovery_sweep`).
            let within = of_shard.iter().filter(|of| of.takeover && inside(of.round));
            let within: Vec<_> = within.collect();
            let ran: Vec<u64> = within.iter().map(|of| of.round).collect();
            let taken = super::hosts::TAKEN as u32 + 1;
            let swept = |pair: &[u64]| {
                let (before, after) = (pair[0], pair[1]);
                let sweeps = report.hosts.sweeps.iter();
                let mut spans: Vec<(u64, u64)> = sweeps
                    .filter(|&&(shard, from, to)| shard != taken && before < from && to <= after)
                    .filter(|row| recovery_sweep(report, row))
                    .map(|&(_, from, to)| (from, to))
                    .collect();
                spans.sort_unstable();
                let mut reached = before;
                for &(from, to) in &spans {
                    if from > reached.saturating_add(2) {
                        return false;
                    }
                    reached = reached.max(to);
                }
                !spans.is_empty() && after <= reached.saturating_add(2)
            };
            let mut longer = ran
                .windows(2)
                .filter(|pair| !(1..=2).contains(&(pair[1] - pair[0])));
            let paced = longer
                .next()
                .is_none_or(|pair| swept(pair) && longer.next().is_none());
            let retried = rounds.as_ref().zip(ran.first().zip(ran.last()));
            let retried = retried.is_some_and(|(rounds, (first, last))| {
                paced
                    && *first < rounds.start.saturating_add(2)
                    && last.saturating_add(2) >= rounds.end
            });
            let refused = !within.is_empty()
                && retried
                && within.iter().all(|of| {
                    // The outage ends a takeover at its role read: no check, no store class and no hold.
                    let unread = Ending::Refused {
                        check: None,
                        store: None,
                        held: None,
                    };
                    of.ending == unread && stopped_read(of)
                });
            witnesses.push((refused, TAKEOVER_REFUSED));
            let taken = heal.and_then(|heal| {
                let mut takeovers = of_shard.iter().filter(|of| of.takeover);
                takeovers.find(|of| of.round >= heal)
            });
            let after = heal.is_some_and(|heal| {
                (of_shard.iter()).any(|of| of.takeover && of.round >= heal && opened(report, of))
            });
            witnesses.push((after, TAKEOVER_AFTER_HEAL));
            // The first takeover at or after the heal runs inside the first recovery window and sends its requests
            // there.
            let first = window.and_then(|window| window.first());
            let requested = first.zip(taken).is_some_and(|((rounds, sent), of)| {
                let counted = sent.iter().any(|((of, _), _)| *of == actor);
                rounds.contains(&of.round) && !of.sent.is_empty() && counted
            });
            witnesses.push((requested, FIRST_TAKEOVER_REQUEST));
        }
        Takeover::Latency => {
            witnesses.push((healed(&report.degraded), FAULT_HEALED));
            let deferred = of_shard.iter().any(|of| {
                of.takeover
                    && inside(of.round)
                    && opened(report, of)
                    && matches!(of.ending, Ending::Tenure { charged, deferred, .. } if charged > 0 && deferred == charged)
            });
            witnesses.push((deferred, TAKEOVER_DEFERRED));
        }
        Takeover::Unknown { commit } => {
            let unknown = of_shard.iter().position(|of| {
                of.takeover
                    && wrote_record(of)
                    && matches!(
                        of.ending,
                        Ending::Refused {
                            check: Some(RecoveryCheck::TakeOver),
                            store: Some(StoreClass::Unknown),
                            held: None,
                        }
                    )
            });
            witnesses.push((unknown.is_some(), UNKNOWN_TAKEOVER_CAS));
            let next = unknown.and_then(|at| successor(&of_shard, at));
            match commit {
                true => {
                    let lineage = next.is_some_and(|next| {
                        !next.takeover && next.commands.contains(&"lineage") && opened(report, next)
                    });
                    witnesses.push((lineage, TAKEOVER_LINEAGE));
                }
                false => {
                    let from = unknown.map(|at| of_shard[at].from);
                    let waits = next
                        .zip(from)
                        .is_some_and(|(next, from)| waited_under(report, from, next));
                    witnesses.push((waits, TAKEOVER_STANDBY));
                    let retaken = unknown.is_some_and(|at| {
                        (of_shard.iter().skip(at + 2))
                            .any(|of| of.takeover && matches!(of.ending, Ending::Tenure { .. }))
                    });
                    let retaken = waits && retaken;
                    witnesses.push((retaken, super::hosts::RETAKEN_AFTER_NOMINATION));
                }
            }
        }
    }
    witnesses
}

pub(crate) const SUCCESSIVE_TWO_WINNERS: &str = "two competing writes of a shard record won: its owner changed at a version whose attempt is not above the version before it, a version's attempt is below the version before it, or a shard has other than one record history";
pub(crate) const SUCCESSIVE_DEPOSED_ACK: &str =
    "a deposed tenure published a FILL or acknowledged an INVALIDATE after its successor's preempt";
pub(crate) const SUCCESSIVE_STALE: &str =
    "a deposed tenure's device command after its successor's preempt changed the volume's media";
pub(crate) const SUCCESSIVE_LOSER: &str = "an incarnation of a host other than the last owner the shard record names logged a reservation command or returned a tenure after the old host's crash";
pub(crate) const SUCCESSIVE_INTERRUPTED: &str = "the shard activated a tenure other than the one its successor's next incarnation returned, or that incarnation did not bump the takeover's record once through its arm's commands";
pub(crate) const SUCCESSIVE_STOPPED: &str = "a stopped-successor cell's run holds other than one takeover of s2 that returned no tenure, or that takeover ended other than refused at its cell's check, logged reservation commands other than those through the one its device failed, or its next incarnation found other records or another table than those commands left";
pub(crate) const SUCCESSIVE_COLD: &str = "a successor recovered s2 other than warm, or on a generation or volume other than its boot owner's";
pub(crate) const SUCCESSIVE_MINTED: &str = "an incarnation returned a tenure of s2 that s2 did not activate, that no version of its record names or that no bump of a record naming its host by that incarnation through its arm's commands produced, an incarnation of s2 ended with a tenure the fleet dropped, or ended with no tenure and logged a returned target, s2's record ends at another target than the last one returned, s2 activated a tenure after its boot tenure that no incarnation returned or activated one twice, or s2 did not activate its seeded boot tenure once and first";
pub(crate) const SUCCESSIVE_SEEDED: &str = "a successive cell's report holds a shape the fleet's shape check refuses, or a shard row of it holds another placement than its layout gives its index, or another owner or standby host than the layout gives the seeded members";
pub(crate) const SUCCESSIVE_BOUND: &str = "an owner process of a successive cell sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, an incarnation names another host than its store actor's, or the returning cell's report holds other windows over H5's owner process than its script's one store outage, closed";

/// The reservation commands of a takeover whose device failed after its compare-and-swap, through the failed one:
/// the lineage preempt, or with `preempted` the Report after it.
pub(crate) fn stopped_commands(preempted: bool) -> &'static [&'static str] {
    match preempted {
        false => &["report", "register", "lineage"],
        true => &["report", "register", "lineage", "report"],
    }
}

/// The reservation commands of the incarnation that follows a stopped takeover on its host: the restart's lineage
/// arm when the takeover stopped at its preempt, or with `preempted` the restart's own preempt, between both Reports.
pub(crate) fn resumed_commands(preempted: bool) -> &'static [&'static str] {
    match preempted {
        false => &["report", "lineage", "report"],
        true => &["report", "preempt", "report"],
    }
}

/// The boot tenure of s2 and its host ([`seeded_boot_of`]).
pub(crate) fn seeded_boot(report: &super::Report) -> Option<(Tenure, u64)> {
    seeded_boot_of(report, super::hosts::TAKEN as u32 + 1)
}

/// The boot tenure of shard number `shard` and its host, from the first version of the shard's record history: the
/// seeded record's owner, the host the configured shape gives the member the shard's placement seeds as its owner
/// (`Shape::host_of`), serves one attempt above it. `None` in a report with no history of the shard or whose first
/// version names another owner.
pub(crate) fn seeded_boot_of(report: &super::Report, shard: u32) -> Option<(Tenure, u64)> {
    let histories = report.evidence.histories.iter();
    let (_, versions) = histories.into_iter().find(|(at, _)| at.get() == shard)?;
    let mut cells = report.shards.iter();
    let cell = cells.find(|cell| cell.placement.shard.get() == shard)?;
    let owner = report.config.shape.host_of(cell.placement.owner)?;
    let seed = versions.first().filter(|seed| seed.owner == owner)?;
    let boot = Tenure {
        g: seed.generation.get(),
        a: 2 * (u64::from(seed.attempts) + 1),
    };
    Some((boot, seed.owner.get()))
}

/// The tenure that deposed `of`'s tenure, read from the activations of `of`'s shard in log order. The
/// first is the shard's boot tenure on the seeded owner's host ([`seeded_boot_of`]), and it is `of`'s tenure. The
/// second is on another host than the boot tenure's and is the tenure a takeover of the shard on that host returned
/// by one bump through its lineage preempt, between both Reports ([`bumped_once`] with the commands of a takeover
/// stopped at its second Report), to a target that a version of the shard's record names and under whose generation
/// the record the takeover read names its host standby ([`admitted`]). The shard activated no third tenure. `None`
/// for a shard whose activations read otherwise.
fn deposing(report: &super::Report, of: &super::successive::Deposed) -> Option<Tenure> {
    let mut activated = (report.evidence.activations.iter())
        .filter(|(at, ..)| at.get() == of.shard)
        .map(|(_, tenure, host, _)| (*tenure, host.get()));
    let seeded = seeded_boot_of(report, of.shard).filter(|(boot, _)| *boot == of.tenure)?;
    let (_, boot) = activated.next().filter(|first| *first == seeded)?;
    let (tenure, host) = activated.next().filter(|(_, host)| *host != boot)?;
    // Whether a version of the shard's record names `target`'s generation, owner and attempt count.
    let written = |target: crate::failover::retire::Target| {
        let mut histories = report.evidence.histories.iter();
        let versions = histories.find(|(at, _)| at.get() == of.shard);
        versions.is_some_and(|(_, versions)| {
            let mut targets = versions.iter().map(crate::failover::retire::Target::of);
            targets.any(|named| named == target)
        })
    };
    let mut incarnations = report.degraded.restarts.incarnations.iter();
    let taken = incarnations.any(|taken| {
        let served = bumped_once(taken, stopped_commands(true));
        taken.shard == of.shard
            && taken.takeover
            && taken.host == host
            && served.is_some_and(|(returned, target)| {
                returned == tenure && written(target) && admitted(report, taken, target)
            })
    });
    (taken && activated.next().is_none()).then_some(tenure)
}

/// The tenure and target `of` returned by one bump of its shard record: it logged `commands`, wrote the shard record
/// once after at least one counted read of it, left it one attempt above the count it read, and returned a target
/// of its own host at that attempt and the tenure that target names. `None` for every other incarnation.
fn bumped_once(
    of: &super::restarting::Incarnation,
    commands: &[&str],
) -> Option<(Tenure, crate::failover::retire::Target)> {
    // The rows of the incarnation's own shard record: at least one counted read, and one write.
    let record = (of.sent.iter()).filter(
        |(key, _)| matches!(key, crate::storage::store::Key::Shard(at) if at.get() == of.shard),
    );
    let (read, writes) = record.fold((false, 0u64), |(read, writes), (_, sent)| {
        (read || sent.reads > 0, writes.saturating_add(sent.writes))
    });
    let target = of.returned?;
    let above = of.from.checked_add(1)?;
    let bumped = read
        && of.to == above
        && target.attempts == above
        && target.owner.get() == of.host
        && writes == 1
        && of.commands == commands;
    match of.ending {
        super::restarting::Ending::Tenure { tenure, .. }
            if bumped && tenure == super::owners::tenure_at(target) =>
        {
            Some((tenure, target))
        }
        _ => None,
    }
}

/// The judgment of a successive cell (`successive::Cell`), `None` in every other scenario. In order: the report's
/// shape is one a run starts on (`Shape::check`), whose counts are its fixed layout's, and each shard row
/// holds the placement its fixed layout gives its index (`Shape::seeded`) and the hosts the configured shape gives the
/// seeded owner and standby, by [`SUCCESSIVE_SEEDED`]; in every placed shard's one record history, which holds a
/// version and versions of that shard alone, an owner change raises the attempt and no version's attempt lies below
/// the version before it, by [`SUCCESSIVE_TWO_WINNERS`]; in the isolated-owner cell no deposed tenure published its
/// FILL or acknowledged its INVALIDATE, by [`SUCCESSIVE_DEPOSED_ACK`], and the digests of the volume's media before
/// and after each deposed tenure's offer are equal, by [`SUCCESSIVE_STALE`]; in the returning cell every incarnation
/// after H0's crash of a host other than the last owner its shard record names logged no reservation command and
/// acquired no tenure, whether its bring-up opened a session, opened none or the fleet dropped it, by
/// [`SUCCESSIVE_LOSER`]; in a stopped-successor cell the stopped takeover logged the commands through its failed one
/// and no other, and its next incarnation found the takeover's record and the table those commands left, by
/// [`SUCCESSIVE_STOPPED`], and s2 activated, after its boot tenure, the one tenure the successor's next incarnation
/// returned, by [`SUCCESSIVE_INTERRUPTED`]; the tenures the incarnations of s2 returned are the tenures s2 activated
/// after its boot tenure, each on its incarnation's host, each activated once and none with the boot tenure's
/// generation and attempt, every incarnation that acquired a tenure logged the target it returned, which a version of
/// s2's record names and one bump of the record by that incarnation produced (`wrote_record`, one attempt above the
/// count it read, the last version at that count, the one its own read's first reply carried whole ([`admitted`]),
/// naming its host owner for a restart and standby for a takeover, under its own host, with
/// the reservation commands of its arm), a served tenure being that target's, no incarnation of s2 ended with a
/// tenure the fleet dropped or ended with no tenure and a returned target, s2's record ends at the last target
/// returned, and s2 activated its seeded boot tenure once and first, the tenure of the seeded record under the owner
/// its placement seeds ([`seeded_boot_of`]), by [`SUCCESSIVE_MINTED`]; every recovery of s2 after its boot tenure
/// swept its whole retained set under the boot record's generation and volume, the volume of s2's placement, by
/// [`SUCCESSIVE_COLD`]; and every owner actor's requests over the whole run lie inside its logged incarnations, each
/// within its intended operations (`restart_span` over the whole run), the restart that follows a takeover stopped
/// after its preempt read the volume record and the shard record within its own-preempt arm's counts, and every
/// incarnation names the host of its store actor, the host the configured shape gives that actor's member
/// (`Shape::host_of`), by [`SUCCESSIVE_BOUND`]. The whole-run bound fails a row that counts more stopped requests than
/// requests, and [`degraded`] fails a count above [`COUNT_CEILING`] before this judgment sums a row.
/// In the returning cell [`SUCCESSIVE_BOUND`] holds H5's owner process to the window of its store outage first, as a
/// takeover cell's window holds its taker: the windows over that process are the script's one store outage
/// ([`owner_window`]), closed, and its requests in the fault span and in the first recovery window, once it passed,
/// lie inside its incarnations there, each within its intended operations (`restart_span`).
///
/// [`SUCCESSIVE_STOPPED`] requires one takeover of s2 that returned no tenure, reads the one found state the run
/// logged and requires the stopped takeover to end refused at its cell's check, the preempt or the Report after it,
/// with no store class and no held tenure. It checks the takeover's shard, and the found record is a version of s2's
/// record history, whose versions are records of s2, that names the takeover's host owner one attempt above the
/// record the takeover read, with no standby, and the takeover wrote it: it read the volume record and the shard
/// record, wrote the shard record once (`wrote_record`) and left the found record's attempt count. The takeover's own
/// pair is the one the volume record enrolls for its host, the record enrolls the boot owner under another pair on
/// either side of the preempt, and the other pair before preemption is that one. Before preemption, the takeover pair
/// and one other pair are registered, and the other pair holds the reservation. After preemption, the takeover pair
/// is the sole registrant and holder. [`SUCCESSIVE_INTERRUPTED`] reads the shard's next incarnation as the
/// successor's when it runs on the stopped takeover's host, and requires s2's one later activation to be that
/// incarnation's tenure on that host. That incarnation sent its volume-record requests to the found record's active
/// volume alone, read the found record's attempt count, wrote the shard record once, left it one attempt higher,
/// returned a tenure of that attempt with a target of the found record's generation and owner, and logged
/// [`resumed_commands`]; the stopped-successor witness requires it to be a restart. The boot tenure is
/// [`seeded_boot`]'s. [`SUCCESSIVE_COLD`] judges every recovery other than the boot tenure's, and also requires a
/// recovery of the same tenure and host for every activation of s2 other than the boot tenure's, one for each and no
/// other. Each recovery it judges is of the boot tenure's generation, and every incarnation of s2 that acquired a
/// tenure sent its volume-record requests, at least one, to the seeded record's active volume alone. The next
/// incarnation's bump is [`bumped_once`]'s.
/// The next incarnation is the first of s2 after the stopped takeover in the log, and it began in no earlier round.
/// The deposed-stale-view cell is judged by the isolated-owner cell's two deposed rules.
pub(crate) fn successive_verdict(report: &super::Report) -> Option<Verdict> {
    use super::restarting::Ending;
    use super::successive::Cell;
    let cell = report.config.scenario.successive_cell()?;
    let shape = &report.config.shape;
    // A run checks its shape before it starts, so a shape the check refuses is no run's. The seeded placements
    // below are read from the layout's own tables, which place the layout's counts of shards and hosts and no other:
    // past its last shard `Shape::seeded` panics, or on `large` returns a placement in a zone the layout lacks.
    if let Err(refused) = shape.check() {
        return Some(fail(SUCCESSIVE_SEEDED, format!("shape: {refused:?}")));
    }
    // Each shard row holds the placement its fixed layout gives the shard at its index (shard, zone, volume and
    // the members seeded as owner and standby) and the hosts the configured shape gives those members. The rules
    // below read the seeded owner, standby and volume from these rows.
    let unseeded = report.shards.iter().enumerate().find(|(at, cell)| {
        let placed = shape.seeded(*at);
        let hosts = placed.and_then(|placed| {
            Some((shape.host_of(placed.owner)?, shape.host_of(placed.standby)?))
        });
        placed != Some(cell.placement) || hosts != Some((cell.owner, cell.standby))
    });
    if let Some((at, cell)) = unseeded {
        let row = format!(
            "row {at}: owner {} standby {}",
            cell.owner.get(),
            cell.standby.get()
        );
        return Some(fail(SUCCESSIVE_SEEDED, row));
    }
    // One history holds every version of a shard's record, so adjacent versions are every pair of successive
    // writes, and every placed shard has its history.
    let mut shards = BTreeSet::new();
    let doubled = (report.evidence.histories.iter()).find(|(shard, _)| !shards.insert(shard.get()));
    if let Some((shard, _)) = doubled {
        let at = format!("shard {} has two histories", shard.get());
        return Some(fail(SUCCESSIVE_TWO_WINNERS, at));
    }
    let placed: BTreeSet<u32> = (report.shards.iter())
        .map(|cell| cell.placement.shard.get())
        .collect();
    // A history that holds no version is no history of its shard.
    let shards: BTreeSet<u32> = (report.evidence.histories.iter())
        .filter(|(_, versions)| !versions.is_empty())
        .map(|(shard, _)| shard.get())
        .collect();
    if shards != placed {
        let at = format!("histories of shards {shards:?}, placements of {placed:?}");
        return Some(fail(SUCCESSIVE_TWO_WINNERS, at));
    }
    for (shard, versions) in &report.evidence.histories {
        // Each version is a record of the shard its history is filed under.
        if let Some(other) = versions.iter().find(|version| version.shard != *shard) {
            let at = format!(
                "the history of shard {} holds a version of shard {}",
                shard.get(),
                other.shard.get()
            );
            return Some(fail(SUCCESSIVE_TWO_WINNERS, at));
        }
        // An owner change raises the attempt count, and no version's count lies below the version before it.
        let raced = versions.windows(2).find(|pair| {
            let changed = pair[0].owner != pair[1].owner;
            pair[1].attempts < pair[0].attempts || (changed && pair[1].attempts == pair[0].attempts)
        });
        if let Some(pair) = raced {
            let at = format!(
                "shard {} attempt {} to {}",
                shard.get(),
                pair[0].attempts,
                pair[1].attempts
            );
            return Some(fail(SUCCESSIVE_TWO_WINNERS, at));
        }
    }
    let log = &report.degraded.successive;
    if matches!(cell, Cell::Isolated | Cell::StaleView) {
        let acknowledged = log
            .deposed
            .iter()
            .find(|of| of.published || of.acknowledged);
        if let Some(of) = acknowledged {
            return Some(fail(
                SUCCESSIVE_DEPOSED_ACK,
                format!("shard {} {:?}", of.shard, of.tenure),
            ));
        }
        if let Some(of) = log.deposed.iter().find(|of| of.changed()) {
            return Some(fail(
                SUCCESSIVE_STALE,
                format!("shard {} {:?}", of.shard, of.tenure),
            ));
        }
    }
    let shard = super::hosts::TAKEN as u32 + 1;
    let incarnations = &report.degraded.restarts.incarnations;
    // An incarnation acquired a tenure when its ending says so, whether its bring-up opened a session, opened none
    // or the fleet dropped the tenure, or when it logged a returned target.
    let acquired = |of: &super::restarting::Incarnation| {
        let ended = matches!(
            of.ending,
            Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded
        );
        ended || of.returned.is_some()
    };
    // Whether every volume-record request of `of`, at least one, went to the record of volume `active`. A row that
    // counts no read and no write is no request.
    let on_volume = |of: &super::restarting::Incarnation,
                     active: crate::failover::records::VolumeId| {
        let mut volumes = (of.sent.iter())
            .filter(|(_, sent)| sent.reads > 0 || sent.writes > 0)
            .filter_map(|(key, _)| match key {
                crate::storage::store::Key::Volume(volume) => Some(*volume),
                _ => None,
            })
            .peekable();
        volumes.peek().is_some() && volumes.all(|volume| volume == active)
    };
    let last_owner = |of: u32| {
        let versions = report
            .evidence
            .histories
            .iter()
            .find(|(at, _)| at.get() == of);
        versions
            .and_then(|(_, versions)| versions.last())
            .map(|record| record.owner.get())
    };
    if cell == Cell::Returning {
        // Every restart and takeover the log holds ran after H0's crash, the cell's first episode, so the rule
        // judges each one.
        let lost = incarnations.iter().find(|of| {
            let other = last_owner(of.shard).is_some_and(|owner| owner != of.host);
            other && (!of.commands.is_empty() || acquired(of))
        });
        if let Some(of) = lost {
            let at = format!(
                "round {} shard {} host {}: {:?}",
                of.round, of.shard, of.host, of.commands
            );
            return Some(fail(SUCCESSIVE_LOSER, at));
        }
    }
    let activated: Vec<_> = (report.evidence.activations.iter())
        .filter(|(of, ..)| of.get() == shard)
        .map(|(_, tenure, host, _)| (*tenure, host.get()))
        .collect();
    // The boot tenure is the seeded record's, whatever the order of the report's activations and recoveries.
    let boot = seeded_boot(report);
    if boot.is_none() {
        // The cell rules below read s2's activations against its boot tenure, which the seeded record gives under
        // the owner the placement seeds.
        let at = format!("shard {shard}: no seeded record of the placement's owner");
        return Some(fail(SUCCESSIVE_MINTED, at));
    }
    let later: Vec<_> = (activated.iter().copied())
        .filter(|of| Some(*of) != boot)
        .collect();
    let versions = report
        .evidence
        .histories
        .iter()
        .find(|(at, _)| at.get() == shard);
    let old = report.shards[super::hosts::TAKEN].owner.get();
    if let Cell::Interrupted { preempted } = cell {
        // One takeover of s2 stops in the cell: a run with none, or with a second takeover that returned no tenure,
        // fails the rule.
        let stops: Vec<usize> = (incarnations.iter().enumerate())
            .filter(|(_, of)| {
                of.shard == shard && of.takeover && !matches!(of.ending, Ending::Tenure { .. })
            })
            .map(|(at, _)| at)
            .collect();
        let [stopped] = stops[..] else {
            return Some(fail(SUCCESSIVE_STOPPED, format!("stopped at {stops:?}")));
        };
        let of = &incarnations[stopped];
        let through = stopped_commands(preempted);
        let refused = Ending::Refused {
            check: Some(match preempted {
                false => crate::failover::report::RecoveryCheck::Preempt,
                true => crate::failover::report::RecoveryCheck::SecondReport,
            }),
            store: None,
            held: None,
        };
        if of.commands != through || of.ending != refused {
            return Some(fail(
                SUCCESSIVE_STOPPED,
                format!("round {}: {:?} {:?}", of.round, of.commands, of.ending),
            ));
        }
        // One takeover stops in the run, so one reading of the state its next incarnation finds.
        let found = match &log.found[..] {
            [found] => Some(found),
            _ => None,
        };
        let left = found.is_some_and(|found| {
            // The found record is a committed version of s2's record, the one the takeover wrote: the takeover
            // read the volume record and the shard record, wrote the shard record once and left the found
            // record's attempt count.
            let committed = versions.is_some_and(|(_, versions)| versions.contains(&found.record));
            let swapped = wrote_record(of) && of.to == found.record.attempts;
            let named = found.shard == of.shard
                && committed
                && swapped
                && found.record.owner.get() == of.host
                && of.from.checked_add(1) == Some(found.record.attempts)
                && found.record.standby.is_none();
            // The table's pairs are the ones the volume record enrolls for the takeover's host and for the boot
            // owner.
            let enrolled = |host: u64| {
                let mut pairs = found.enrolled.iter();
                pairs.find(|(of, _)| *of == host).map(|(_, pair)| *pair)
            };
            let own = Some(found.own);
            let predecessor = enrolled(old);
            let alone = found.registered == [found.own] && found.holder == own;
            let beside = found.registered.len() == 2
                && found.registered.contains(&found.own)
                && predecessor.is_some_and(|pair| found.registered.contains(&pair))
                && predecessor != own
                && found.holder == predecessor;
            // The volume record enrolls the boot owner under a pair of its own on either side of the preempt.
            let apart = predecessor.is_some() && predecessor != own;
            let tabled =
                own == enrolled(of.host) && apart && if preempted { alone } else { beside };
            named && found.commands == through && tabled
        });
        if !left {
            let found = format!("found {:?}", log.found);
            return Some(fail(SUCCESSIVE_STOPPED, found));
        }
        // s2's next incarnation in the log ran on the successor's host, in no earlier round than the stopped
        // takeover, read the takeover's record and bumped it once through the commands of its arm, under that
        // record's generation.
        let after = &incarnations[stopped + 1..];
        let returned = found.and_then(|found| {
            let successor = of.host;
            let next = after.iter().find(|next| next.shard == shard)?;
            let (tenure, target) = bumped_once(next, resumed_commands(preempted))?;
            let read = next.host == successor
                && next.round >= of.round
                && on_volume(next, found.record.active)
                && next.from == found.record.attempts
                && target.generation == found.record.generation;
            read.then_some((tenure, successor))
        });
        let only = returned.is_some_and(|own| later == [own]);
        if !only {
            return Some(fail(SUCCESSIVE_INTERRUPTED, format!("{activated:?}")));
        }
        // After the preempt the next incarnation takes its own preempt, the arm `restart_intended` bounds at four
        // reads of the volume record and two of the shard record. The stopped takeover's tenure never activated,
        // so the whole-run bound below reads this incarnation as a lineage restart and allows it five of each.
        const OWN_PREEMPT: (u64, u64) = (4, 2);
        let next = after.iter().find(|next| next.shard == shard);
        let over = next.filter(|_| preempted).is_some_and(|next| {
            let reads = |volume: bool| {
                let rows = next.sent.iter().filter(|(key, _)| match key {
                    crate::storage::store::Key::Volume(_) => volume,
                    crate::storage::store::Key::Shard(of) => !volume && of.get() == shard,
                    _ => false,
                });
                rows.fold(0u64, |sum, (_, sent)| sum.saturating_add(sent.reads))
            };
            reads(true) > OWN_PREEMPT.0 || reads(false) > OWN_PREEMPT.1
        });
        if over {
            let at = format!(
                "the restart after the preempt: {:?}",
                next.map(|of| &of.sent)
            );
            return Some(fail(SUCCESSIVE_BOUND, at));
        }
    }
    // The tenures the incarnations of s2 returned are the tenures s2 activated after its boot tenure, each on its
    // incarnation's host.
    let keyed = |of: &(Tenure, u64)| (of.0.g, of.0.a, of.1);
    // A tenure whose bring-up opened no session counts by its returned target.
    let mut returned: Vec<_> = (incarnations.iter())
        .filter(|of| of.shard == shard)
        .filter_map(|of| match of.ending {
            Ending::Tenure { tenure, .. } => Some((tenure, of.host)),
            _ => (of.returned).map(|target| (super::owners::tenure_at(target), of.host)),
        })
        .collect();
    returned.sort_unstable_by_key(keyed);
    let mut activated = later.clone();
    activated.sort_unstable_by_key(keyed);
    // An incarnation that acquired a tenure logged the target it returned, a version of s2's record names that
    // target's generation, owner and attempt count, the incarnation produced it under its own host by one write
    // of the shard record after a read of the volume record and of the shard record, one attempt above the count
    // it read, a version that names its host in its role, and logged the reservation commands of its arm, and a
    // tenure it served is that target's.
    let bumped = |of: &super::restarting::Incarnation, target: crate::failover::retire::Target| {
        // A takeover that serves logs its lineage preempt between both Reports after its registration, and a
        // restart the lineage arm or its own preempt between both Reports.
        let arm = match of.takeover {
            true => of.commands == stopped_commands(true),
            false => [false, true]
                .iter()
                .any(|own| of.commands == resumed_commands(*own)),
        };
        let own = target.owner.get() == of.host && target.attempts == of.to;
        // The record it read, the last version at the count it read and the one its own read's first reply
        // carried, names its host in the role it ran in, the owner for a restart and the standby for a takeover,
        // under the returned target's generation.
        let admitted = admitted(report, of, target);
        wrote_record(of) && of.from.checked_add(1) == Some(of.to) && own && arm && admitted
    };
    let written = |target: crate::failover::retire::Target| {
        versions.is_some_and(|(_, versions)| {
            let mut targets = versions.iter().map(crate::failover::retire::Target::of);
            targets.any(|of| of == target)
        })
    };
    let targetless = (incarnations.iter())
        .filter(|of| of.shard == shard && acquired(of))
        .find(|of| match (&of.ending, of.returned) {
            (Ending::Tenure { tenure, .. }, Some(target)) => {
                *tenure != super::owners::tenure_at(target)
                    || !written(target)
                    || !bumped(of, target)
            }
            // A tenure whose session did not open keeps the target it returned.
            (Ending::Unopened, Some(target)) => !(written(target) && bumped(of, target)),
            // Every other incarnation fails: a served or unopened tenure that logged no target, a tenure the fleet
            // dropped, with a target or with none, and an ending that names no tenure that logged one.
            _ => true,
        });
    if let Some(of) = targetless {
        let at = format!("round {}: {:?} {:?}", of.round, of.ending, of.returned);
        return Some(fail(SUCCESSIVE_MINTED, at));
    }
    // s2's record ends at the target the last incarnation that acquired a tenure returned: no write raised it
    // after that bump.
    let mut acquiring = (incarnations.iter()).filter(|of| of.shard == shard && acquired(of));
    let last = acquiring.next_back().and_then(|of| of.returned);
    let ended = versions
        .and_then(|(_, versions)| versions.last())
        .map(crate::failover::retire::Target::of);
    if last.is_some() && last != ended {
        let at = format!("returned {last:?}, the record ends at {ended:?}");
        return Some(fail(SUCCESSIVE_MINTED, at));
    }
    // s2 activated its seeded boot tenure once, on the seeded owner.
    let all = report.evidence.activations.iter();
    let booted = all
        .filter(|(of, tenure, host, _)| of.get() == shard && Some((*tenure, host.get())) == boot)
        .count();
    // Each tenure s2 activated after its boot tenure it activated once, whatever host the activation names.
    let mut tenures = BTreeSet::new();
    let twice = (activated.iter()).any(|(tenure, _)| !tenures.insert((tenure.g, tenure.a)));
    // The boot tenure's activation is s2's first.
    let mut of_shard = (report.evidence.activations.iter()).filter(|(of, ..)| of.get() == shard);
    let first = of_shard
        .next()
        .map(|(_, tenure, host, _)| (*tenure, host.get()));
    // The boot tenure's generation and attempt are of no later activation, whatever host it names.
    let reused =
        (activated.iter()).any(|(tenure, _)| boot.is_some_and(|(boot, _)| *tenure == boot));
    if returned != activated || twice || reused || booted != 1 || first != boot {
        let at = format!("returned {returned:?} activated {activated:?} boot {booted}");
        return Some(fail(SUCCESSIVE_MINTED, at));
    }
    // s2's seeded record names the volume of s2's placement, and no version leaves its generation or volume.
    let placed = report.shards[super::hosts::TAKEN].placement.volume;
    let moved = versions.is_some_and(|(_, versions)| {
        let seeded = versions.first().is_some_and(|seed| seed.active == placed);
        let kept = versions.windows(2).all(|pair| {
            pair[0].generation == pair[1].generation && pair[0].active == pair[1].active
        });
        !(seeded && kept)
    });
    let recoveries = &report.shards[super::hosts::TAKEN].recoveries;
    // Every recovery other than the boot tenure's swept its whole retained set.
    let cold = recoveries.iter().find(|of| {
        let warm = (of.sweep).is_some_and(|(found, kept)| found == kept && found > 0);
        let under = boot.is_some_and(|(tenure, _)| of.tenure.g == tenure.g);
        Some((of.tenure, of.host.get())) != boot && !(warm && under)
    });
    // The recoveries other than the boot tenure's are those of s2's later activations, one for each, in any order.
    let mut recovered: Vec<_> = (recoveries.iter())
        .map(|of| (of.tenure, of.host.get()))
        .filter(|of| Some(*of) != boot)
        .collect();
    recovered.sort_unstable_by_key(keyed);
    let unrecovered = recovered != activated;
    // Every incarnation of s2 that acquired a tenure read the record of the seeded record's active volume and of
    // no other volume.
    let seeded = versions.and_then(|(_, versions)| versions.first());
    let strayed = incarnations.iter().find(|of| {
        of.shard == shard && acquired(of) && seeded.is_some_and(|seed| !on_volume(of, seed.active))
    });
    if moved || cold.is_some() || unrecovered || strayed.is_some() {
        let at = format!(
            "shard {shard} moved {moved} {:?} recovered {recovered:?} of {activated:?} strayed {:?}",
            cold.map(|of| (of.tenure, of.sweep)),
            strayed.map(|of| of.round)
        );
        return Some(fail(SUCCESSIVE_COLD, at));
    }
    if cell == Cell::Returning {
        // The cell's script fires one store outage, over H5's owner process alone, and its window bounds that
        // process as a takeover cell's does: the incarnations in the fault span, and in the first recovery window
        // once it passed, send within their intended operations and sum to the process's requests in the span.
        let taker = super::hosts::TAKER;
        let outage = Some(super::faults::Action::Outage);
        let (window, scripted) = owner_window(report, taker, outage);
        let during = window.and_then(|window| window.during());
        let (Some(window), Some(during), true) = (window, during, scripted) else {
            let at = "the store outage of H5's owner process";
            return Some(fail(SUCCESSIVE_BOUND, at));
        };
        let actor = super::restarting::owner_actor(taker);
        let closed = (actor, self::ended(window));
        let failed = restart_span(report, closed, &during, SUCCESSIVE_BOUND);
        if failed.is_some() {
            return failed;
        }
        let first = window.first();
        let failed = first
            .as_ref()
            .and_then(|first| restart_span(report, (actor, false), first, SUCCESSIVE_BOUND));
        if failed.is_some() {
            return failed;
        }
    }
    // Every owner actor's requests over the whole run lie inside its logged incarnations, each within its intended
    // operations, as the restart and takeover cells are bounded.
    owners_bound(report, None, SUCCESSIVE_BOUND)
}

/// The witnesses of a successive cell: in the isolated-owner cell, one deposed tenure offered a FILL and an INVALIDATE
/// for each of H0's three shards, each of them its shard's boot tenure ([`seeded_boot_of`]) and first activation on
/// the seeded owner's host, deposed by a takeover
/// on another host than the boot tenure's that served through its lineage preempt by one bump ([`bumped_once`]) to a
/// target a version of the shard's record names, from a record that names the takeover's host standby under that
/// target's generation ([`admitted`]), and whose tenure, of a fence above the deposed tenure's, the shard activated
/// on its host next and last ([`deposing`]), and the first of them alone holding its INVALIDATE,
/// unacknowledged, and every deposed tenure that held none met a command its device completed with Reservation
/// Conflict (`reservation-conflict`); in the deposed-stale-view cell, exactly one deposed tenure for each of H0's
/// three shards, its shard's boot tenure ([`seeded_boot_of`]) and first activation on the seeded owner's host, whose
/// duties, acting on their last record view between two Reports of the owner, its count of submitted Reports the
/// same before and after the offer, held their INVALIDATE unacknowledged, met no Reservation Conflict and named one
/// exit over the run, `Exit::Deposed`, in a turn in which the shard's record named the tenure the shard activated
/// next (`ExitRecords::named`), whose requests by key over the offer are reads and writes of the shard's
/// coverage page 0 alone, at least one of each, the offers' requests lying inside the reads and the writes the duties
/// sent over the run, whose authority names the withdrawal cause of a fence on coverage page 0 that is the session of
/// the tenure the shard activated next and last, on another host than the seeded owner's, the one a takeover of the
/// shard on that host returned by one bump through its lineage preempt to a target a version of the shard's record
/// names, from a record that names the takeover's host standby under that target's generation ([`admitted`]), and
/// whose coverage pages, one row of as many pages as the most any version of the shard's record names, each hold in
/// their committed versions a version of the deposed tenure's session, from it on that session's fence and the
/// successor's alone, no fence below the version before it and that successor's fence, above the deposed tenure's,
/// last (`deposed-fenced`); in the returning cell, a restart of H0 for s2 that returned a tenure by one bump through
/// its preempt ([`bumped_once`]), for a shard whose standby's
/// takeover, on the seeded standby's host, ended before it in the log, refused by the store outage of H5's owner
/// process inside that window, an outage window, with at least one request, every request stopped and no reservation
/// command, and followed by a takeover of that standby for the shard whose own read of the shard's record returned
/// the version the restart's bump wrote, the first version of the record's history at the restart's returned target,
/// whole and at the store version the store acknowledged that bump's write at, and that returned no tenure, and a
/// restart of H0 for every shard another host took over, and every restart of H0 that returned no tenure, waiting as
/// an unnamed host (`Ending::Unnamed`) with no command, after a read of the volume record and of its shard's record
/// whose reply names H0 in no role and is the version, whole and at the store version the store acknowledged its
/// write at, that a takeover of its shard on another host wrote by one bump through the lineage preempt
/// ([`bumped_once`]), from a record that names the takeover's host standby under its returned target's generation
/// ([`admitted`]), whose returned target the shard's record ends at; in a
/// stopped-successor cell, a takeover refused at its stopped command after its compare-and-swap, with a restart on its
/// host that returned a tenure as s2's next incarnation in the log; and in the third-host cell, s2's activations in
/// order: its boot tenure, then the tenure of each of two takeovers that served by one bump through the lineage
/// preempt ([`bumped_once`]), on that takeover's host, the first the seeded standby's, on three hosts in all, the
/// script's crash of the first successor's host fired no earlier than the round of the first of those takeovers and
/// no later than the round of the second.
/// The returning cell also requires its store outage healed and its first recovery window closed ([`FAULT_HEALED`]).
/// In the returning cell the takeover that follows the restart stands after it in the log, which holds the
/// incarnations in the order their recoveries returned.
/// In the returning cell a shard another host took over is one whose placement seeds H0 as owner and whose record
/// ends under another owner, and the record of each of them ends naming H0 in no role.
/// A read the returning cell's witnesses count, the losing takeover's of the shard's record and each wait's of the
/// volume record and of its shard's record, is one no outage stopped: its row counts more reads than stopped requests.
/// The returning cell's two return witnesses and the third-host cell's witness read the owner and the standby that
/// s2's row seeds, and are unreached in a report that holds no row at s2's place. [`successive_verdict`] fails
/// such a report, by its minted rule where no rule ahead of it does.
pub(crate) fn successive_witnesses(
    report: &super::Report,
    cell: super::successive::Cell,
) -> Vec<(bool, &'static str)> {
    use super::hosts::{
        DEPOSED_OFFERED, RESERVATION_CONFLICT, RETURN_AFTER_COMMIT, RETURN_BEFORE_COMMIT,
        STOPPED_AFTER_PREEMPT, STOPPED_BEFORE_PREEMPT, THIRD_HOST,
    };
    use super::restarting::Ending;
    use super::successive::Cell;
    let log = &report.degraded.successive;
    let incarnations = &report.degraded.restarts.incarnations;
    let shard = super::hosts::TAKEN as u32 + 1;
    let tenure = |of: &super::restarting::Incarnation| matches!(of.ending, Ending::Tenure { .. });
    // The hosts s2's row seeds as its owner and its standby. A report that holds no row at s2's place seeds
    // neither, and no host equals one of them: the returning cell's two return witnesses and the third-host cell's
    // witness each require a host that does, and stay unreached.
    let seeded = report.shards.get(super::hosts::TAKEN);
    let old = seeded.map(|row| row.owner.get());
    let standby = seeded.map(|row| row.standby.get());
    // Whether incarnation `of`'s reply to its read of its shard's record is the version `bump` wrote, the write of
    // the incarnation that returned `target` by one bump: the reply's store version is the one the store acknowledged
    // that write at (`Incarnation::wrote_version`), that version is the first of the history at `target`, and the
    // reply is that whole version. A shard whose store versions are not one row that holds the store's first version
    // and each next one, one for each version of its history, binds no reply.
    let read_bump = |of: &super::restarting::Incarnation,
                     bump: &super::restarting::Incarnation,
                     target: crate::failover::retire::Target| {
        let mut histories = report.evidence.histories.iter();
        let records = histories.find(|(at, _)| at.get() == of.shard);
        let versions = report.evidence.shard_versions.iter();
        let mut stored = versions.filter(|(at, _)| at.get() == of.shard);
        let stored = stored.next().filter(|_| stored.next().is_none());
        let wrote = records.zip(stored).and_then(|((_, records), (_, stored))| {
            let first = crate::storage::store::Version::FIRST.get();
            let whole = stored.iter().copied().eq((first..).take(records.len()));
            let mut versions = stored.iter().zip(records).filter(|_| whole);
            versions.find(|(_, record)| crate::failover::retire::Target::of(record) == target)
        });
        let wrote = wrote.filter(|(version, _)| bump.wrote_version == Some(**version));
        let reply = of.replied_version.zip(of.replied.as_ref());
        bump.shard == of.shard
            && reply.is_some_and(|(version, reply)| wrote == Some((&version, reply)))
    };
    match cell {
        Cell::Isolated => {
            // One observation for each of H0's three shards.
            let shards: BTreeSet<u32> = log.deposed.iter().map(|of| of.shard).collect();
            // Each observed tenure is its shard's boot tenure and first activation, and the shard activated one
            // tenure after it: the one a takeover on another host returned through its lineage preempt by one write
            // of the shard record, from a record that names that host standby (`deposing`). That tenure's fence is
            // above the deposed tenure's: a takeover that returned the deposed tenure's own attempt deposes no
            // write.
            let fenced = log.deposed.iter().all(|of| {
                let own = super::degraded::fence_of(of.tenure);
                deposing(report, of).is_some_and(|tenure| own < super::degraded::fence_of(tenure))
            });
            let once = log.deposed.len() == 3 && shards == BTreeSet::from([1, 2, 3]) && fenced;
            // Each deposed tenure that offered its FILL first, holding no INVALIDATE, met Reservation Conflict.
            let mut offered = log.deposed.iter().filter(|of| !of.held).peekable();
            let conflicted = offered.peek().is_some() && offered.all(|of| of.conflicted > 0);
            // The first deposed tenure alone holds its INVALIDATE, unacknowledged; the others offered their FILL
            // first.
            let mut deposed = log.deposed.iter();
            let held = deposed.next().is_some_and(|of| of.held && !of.acknowledged)
                && deposed.all(|of| !of.held);
            vec![
                (once && held, DEPOSED_OFFERED),
                (conflicted, RESERVATION_CONFLICT),
            ]
        }
        Cell::StaleView => {
            // One observation for each of H0's three shards.
            let shards: BTreeSet<u32> = log.deposed.iter().map(|of| of.shard).collect();
            let once = log.deposed.len() == 3 && shards == BTreeSet::from([1, 2, 3]);
            // Each observed tenure is its shard's boot tenure, read from the first version of the shard's record
            // history, and its first activation, and its authority names the withdrawal cause of a fence on
            // coverage page 0 that is the session of the tenure the shard activated next and last. That tenure is
            // the one a takeover of the shard returned, as in the isolated-owner cell (`deposing`).
            let fenced = log.deposed.iter().all(|of| {
                use crate::failover::serving::Cause;
                let next = deposing(report, of);
                // The INVALIDATE's coverage page, page 0, carries that fence; the shard's other page is page 1.
                let fence = next.map(super::degraded::fence_of);
                let newer = fence.map(|fence| Cause::NewerFence { page: 0, fence });
                let fenced = newer.is_some() && of.withdrawal == newer;
                // The duties' requests over the offer, by key, are reads and writes of coverage page 0 alone, at
                // least one of each: the write of the INVALIDATE the tenure held, which met the fence.
                use crate::storage::store::Key;
                let shard = crate::net::ownership::Shard::new(of.shard);
                let stale = shard.is_some_and(|shard| {
                    let page = Key::Page(shard, 0);
                    let (read, written) = of.sent_on(page);
                    let only = of.requests.iter().all(|(key, _)| *key == page);
                    read > 0 && written > 0 && only
                });
                // The committed versions of the shard's coverage pages, the store's history: the report holds one
                // row for the shard, of as many pages as the most any version of the shard's record names, and on
                // each page a version carries the deposed tenure's session, no version's fence lies below the
                // version before it, and the last carries the successor's fence. So no coverage write of the
                // deposed tenure committed after that fence, and the INVALIDATE it held is unacknowledged.
                let mut histories = report.evidence.histories.iter();
                let record = histories.find(|(at, _)| at.get() == of.shard);
                let named = record
                    .and_then(|(_, versions)| versions.iter().map(|record| record.pages).max());
                let named = named.map(|pages| usize::from(pages.get()));
                let mut rows =
                    (report.evidence.fences.iter()).filter(|(at, _)| at.get() == of.shard);
                let row = rows.next().filter(|_| rows.next().is_none());
                let uncommitted = row.is_some_and(|(_, pages)| {
                    let own = super::degraded::fence_of(of.tenure);
                    // The successor's fence is above the deposed tenure's: a fence equal to it deposes no write.
                    let above = fence.is_some_and(|fence| own < fence);
                    above
                        && Some(pages.len()) == named
                        && pages.iter().all(|versions| {
                            // From the deposed tenure's first version on, the page holds that session's fence and
                            // then the successor's alone.
                            let from = versions.iter().position(|of| *of == own);
                            let since = from.map(|from| &versions[from..]);
                            let two = since.is_some_and(|since| {
                                since.iter().all(|of| *of == own || Some(*of) == fence)
                            });
                            two && versions.is_sorted() && versions.last().copied() == fence
                        })
                });
                // No Report of the owner went out over the offer.
                let between = of.reports.0 == of.reports.1;
                let unconflicted = of.conflicted == 0 && between;
                // The tenure's serving duties named one exit over the run, `Exit::Deposed`, in a turn in which the
                // shard's record named the successor's tenure: the loop whose coverage write met the newer fence
                // ended deposed by that successor, and not by a rerun of its host or under a later tenure.
                let successor = next.map(|tenure| (tenure.g, tenure.a));
                let mut ended = (report.duties.exits.iter())
                    .filter(|(at, tenure, ..)| (*at, *tenure) == (of.shard, of.tenure))
                    .map(|(_, _, exit, records)| (exit, records.named));
                let deposed = successor.is_some()
                    && ended.next() == Some((&crate::host::Exit::Deposed, successor))
                    && ended.next().is_none();
                stale
                    && uncommitted
                    && unconflicted
                    && of.held
                    && !of.acknowledged
                    && fenced
                    && deposed
            });
            // The offers' requests lie inside the reads and the writes the duties sent over the run.
            let mut sent = log.deposed.iter().flat_map(|of| of.requests.iter());
            let sent = sent.try_fold((0u64, 0u64), |(reads, writes), (_, sent)| {
                Some((reads.checked_add(sent.0)?, writes.checked_add(sent.1)?))
            });
            let counted = sent.is_some_and(|(reads, writes)| {
                reads <= report.duties.reads && writes <= report.duties.writes
            });
            vec![(once && fenced && counted, super::hosts::DEPOSED_FENCED)]
        }
        Cell::Returning => {
            // The takeover the store outage of H5's owner process refused before its compare-and-swap: it ran inside
            // that window, an outage window, under H5's owner actor, the outage stopped every request it sent, and it
            // ended refused with no check, no store class, no held tenure and no reservation command.
            let actor = super::restarting::owner_actor(super::hosts::TAKER);
            // The store outage healed and its first recovery window closed, so the run judged both of its spans.
            let closed = (healed(&report.degraded), FAULT_HEALED);
            let window = (report.degraded.windows.iter()).find(|window| {
                window.reach.holds(actor) && window.action == super::faults::Action::Outage
            });
            let rounds = window
                .and_then(|window| window.during())
                .map(|(rounds, _)| rounds);
            let unswapped = Ending::Refused {
                check: None,
                store: None,
                held: None,
            };
            let outage = |of: &super::restarting::Incarnation| {
                let inside = rounds
                    .as_ref()
                    .is_some_and(|rounds| rounds.contains(&of.round));
                // The outage stopped every request of every row, and one row counts a request. Each count is
                // read alone, so counts whose sum overflows are no stopped request.
                let stopped = (of.sent.iter())
                    .all(|(_, sent)| sent.reads.checked_add(sent.writes) == Some(sent.stopped));
                let requested = (of.sent.iter()).any(|(_, sent)| sent.reads > 0 || sent.writes > 0);
                let sent = requested && stopped;
                let silent = of.commands.is_empty() && of.ending == unswapped;
                let taker = of.takeover && of.actor == actor && Some(of.host) == standby;
                taker && inside && sent && silent
            };
            // The log holds the incarnations in the order their recoveries returned: the refused takeover stands
            // before the restart.
            let before = incarnations.iter().enumerate().any(|(at, restart)| {
                let refused = (incarnations[..at].iter())
                    .any(|of| of.shard == restart.shard && of.round <= restart.round && outage(of));
                // H0's restart returned its tenure by one bump through its own preempt, between both Reports; the
                // minted and cold rules judge that s2 activated that tenure on H0 under its boot generation.
                let bumped = bumped_once(restart, resumed_commands(true));
                // After the restart's bump H5 took s2 over again: a takeover that stands after the restart in the log,
                // which holds the incarnations in the order their recoveries returned, that counted a read of s2's
                // record, whose reply was the version the bump wrote, at the store version the store acknowledged
                // that write at, naming the generation, owner H0 and attempt count of the restart's returned target,
                // and that returned no tenure, which the loser rule judges. An entry before the restart is a
                // takeover that returned before the bump, so it read no version the bump wrote.
                let lost = incarnations[at + 1..].iter().any(|of| {
                    let taker = of.takeover && Some(of.host) == standby;
                    // A read the outage stopped returned no record: the row of s2's record counts more reads than
                    // stopped requests.
                    let read = (of.sent.iter()).any(|(key, sent)| {
                        matches!(key, crate::storage::store::Key::Shard(at) if at.get() == of.shard)
                            && sent.reads > sent.stopped
                    });
                    let seen =
                        read && bumped.is_some_and(|(_, target)| read_bump(of, restart, target));
                    let after = of.round >= restart.round;
                    of.shard == restart.shard && taker && after && !tenure(of) && seen
                });
                let own = restart.shard == shard && Some(restart.host) == old && !restart.takeover;
                own && bumped.is_some() && refused && lost
            });
            // Every restart of H0 that returned no tenure waits as an unnamed host with no command, and H0 so
            // restarted every shard another host took over: the shards whose placement seeds H0 as owner and
            // whose record history ends with another owner. Each wait read the volume record and its shard's
            // record, the role read that found H0 unnamed.
            let waited: Vec<_> = (incarnations.iter())
                .filter(|of| Some(of.host) == old && !of.takeover && !tenure(of))
                .collect();
            let restarted: BTreeSet<u32> = waited.iter().map(|of| of.shard).collect();
            // The last version of shard `shard`'s record.
            let end_of = |shard: u32| {
                let mut histories = report.evidence.histories.iter();
                let versions = histories.find(|(at, _)| at.get() == shard);
                versions.and_then(|(_, versions)| versions.last())
            };
            let taken: BTreeSet<u32> = (report.shards.iter())
                .filter(|cell| Some(cell.owner.get()) == old)
                .map(|cell| cell.placement.shard.get())
                .filter(|shard| end_of(*shard).is_some_and(|last| Some(last.owner.get()) != old))
                .collect();
            // The record of each of those shards ends naming H0 in no role, as each wait's reply does: its last
            // version names H0 neither owner nor standby.
            let named = taken.iter().any(|shard| {
                let standby = end_of(*shard).and_then(|last| last.standby);
                standby.is_some_and(|host| Some(host.get()) == old)
            });
            // Each wait's own read of its shard's record returned the version, at the store version the store
            // acknowledged its write at, that a takeover of its shard on another host wrote by one bump through the
            // lineage preempt, and the shard's record ends at the target that takeover returned. The record that
            // takeover read, the last version at the count it read and the one the first reply to its own read carried
            // whole, names its host standby under that target's generation.
            let ended = |shard: u32| end_of(shard).map(crate::failover::retire::Target::of);
            let after = !taken.is_empty()
                && restarted == taken
                && !named
                && (waited.iter()).all(|of| {
                    let committed = incarnations.iter().any(|taker| {
                        let served = bumped_once(taker, stopped_commands(true));
                        let bound =
                            served.is_some_and(|(_, target)| Some(target) == ended(of.shard));
                        let admitted =
                            served.is_some_and(|(_, target)| admitted(report, taker, target));
                        let read = served.is_some_and(|(_, target)| read_bump(of, taker, target))
                            && taker.round <= of.round;
                        taker.shard == of.shard
                            && taker.takeover
                            && Some(taker.host) != old
                            && bound
                            && admitted
                            && read
                    });
                    // Each of the wait's two role reads is one no outage stopped: its row counts more reads than
                    // stopped requests.
                    let read = |record: &dyn Fn(&crate::storage::store::Key) -> bool| {
                        (of.sent.iter()).any(|(key, sent)| record(key) && sent.reads > sent.stopped)
                    };
                    let role = read(&|key| matches!(key, crate::storage::store::Key::Volume(_)))
                        && read(&|key| {
                            matches!(key, crate::storage::store::Key::Shard(at) if at.get() == of.shard)
                        });
                    // The record the wait's read returned names H0 in no role.
                    let unnamed = of.replied.is_some_and(|found| {
                        let standby = found.standby.map(|host| host.get());
                        Some(found.owner.get()) != old && standby != old
                    });
                    let waits = of.ending == Ending::Unnamed && of.commands.is_empty();
                    committed && role && unnamed && waits
                });
            vec![
                (before, RETURN_BEFORE_COMMIT),
                (after, RETURN_AFTER_COMMIT),
                closed,
            ]
        }
        Cell::Interrupted { preempted } => {
            let stopped = stopped_commands(preempted);
            let at = incarnations.iter().position(|of| {
                of.shard == shard && of.takeover && !tenure(of) && of.commands == stopped
            });
            // s2's next incarnation in the log is a restart on the stopped takeover's host that returned a tenure.
            // It runs inline in the stopped takeover's period, and the log holds it where its bring-up started
            // (`Fleet::restart_rising`), right after the stopped takeover.
            let next = at.and_then(|at| {
                let mut later = incarnations[at + 1..].iter();
                let next = later.find(|of| of.shard == shard)?;
                Some((incarnations[at].host, next))
            });
            let served = next
                .is_some_and(|(host, next)| next.host == host && !next.takeover && tenure(next));
            let witness = match preempted {
                false => STOPPED_BEFORE_PREEMPT,
                true => STOPPED_AFTER_PREEMPT,
            };
            vec![(served, witness)]
        }
        Cell::ThirdHost => {
            // s2's activations in order: its boot tenure, then the tenure of each takeover that served, on that
            // takeover's host, the first of them the seeded standby's; three hosts in all.
            let activated: Vec<(Tenure, u64)> = (report.evidence.activations.iter())
                .filter(|(of, ..)| of.get() == shard)
                .map(|(_, tenure, host, _)| (*tenure, host.get()))
                .collect();
            let taken: Vec<(Tenure, u64)> = (incarnations.iter())
                .filter(|of| of.shard == shard && of.takeover)
                .filter_map(|of| {
                    bumped_once(of, stopped_commands(true)).map(|(tenure, _)| (tenure, of.host))
                })
                .collect();
            let distinct: BTreeSet<u64> = activated.iter().map(|(_, host)| *host).collect();
            let succession = activated.first().copied() == seeded_boot(report)
                && activated.get(1..) == Some(&taken[..])
                && taken
                    .first()
                    .is_some_and(|(_, host)| Some(*host) == standby);
            // The script's second episode, the crash of the first successor's host, fired no earlier than the round
            // of the first takeover that served and no later than the round of the second.
            let mut serving = (incarnations.iter()).filter(|of| {
                let served = bumped_once(of, stopped_commands(true));
                of.shard == shard && of.takeover && served.is_some()
            });
            let first = serving.next().map(|of| of.round);
            let second = serving.next().map(|of| of.round);
            let crashed = report.hosts.fired.get(1).copied().flatten();
            let lost = (first.zip(crashed).zip(second))
                .is_some_and(|((first, crashed), second)| first <= crashed && crashed <= second);
            vec![(
                succession && taken.len() == 2 && distinct.len() == 3 && lost,
                THIRD_HOST,
            )]
        }
    }
}

pub(crate) const CYCLE_TRANSIENT: &str = "a quiescent boundary held a filling slot, reserved bytes, a pending ledger mark, escrowed units, an unacknowledged INVALIDATE or a quarantined slot";
pub(crate) const RESTART_RERUN: &str = "an incarnation of a restart cell's restarting process for its shard ran as a takeover; or the cell's host returned other than once, at or before its first incarnation, and once more after it where the cell's script returns the host twice; or an incarnation after the first ran other than one round after one a failed record read ended, and other than on that second return; or the host returned after an incarnation a failed record read ended and at or before the next one; or the fleet counted other than one rerun for each incarnation that followed a failed record read; or the last incarnation was one such a read ended in a cell whose store window healed, or in a cell with no store window, other than one of the lost-write cell that ran in the round of the host loop's last check for a due rerun";
pub(crate) const TAKEOVER_RETAKEN: &str = "in the takeover cell whose compare-and-swap did not commit, the shard logged no takeover refused with its reply unknown, or that takeover left the record's attempt count other than it read it or returned a target; or after it and the successor's standby wait, the successor's next takeover did not take the shard over from the predecessor's record and serve, or ran no later than that wait, the first reply to its read of the shard's record was other than the last version of that record at the attempt count it read or that version named another standby than its host or another generation than the target it returned, the target it returned named another tenure or host than the one it served, the shard's activations after its boot tenure were other than that takeover's tenure on its host, or the shard's takeover attempts with their commands were other than the refused one and that takeover, or its incarnations over every host and process of the log were other than the refused takeover, that wait and that takeover; or from that wait's round to before that takeover's round, that host's agent addressed it no nomination witness for the shard that names the target of the record that takeover read, or that agent addressed it none that names that target before the refused takeover's round, or the rows of the witnesses the agents addressed numbered other than the hosts' count of them";
pub(crate) const UNCHECKED_ENROLLMENT: &str = "a control-plane outage's listing bound allowed more enrollment checks of a host and a volume than the attachment listings the zone double logged of that volume under that host's enrollment check during the outage";

/// Whether a failed record read ended `incarnation`: the fleet's role read failed (`Ending::Unread`), which ends the
/// incarnation `Exit::Rerun(Rerun::Records)` as production's `restart_exit` ends one whose record read failed, or
/// `host::recover` refused at its step-1 record read (`RecoveryCheck::Records`).
fn record_read_failed(incarnation: &super::restarting::Incarnation) -> bool {
    use super::restarting::Ending;
    matches!(
        incarnation.ending,
        Ending::Unread { .. }
            | Ending::Refused {
                check: Some(crate::failover::report::RecoveryCheck::Records),
                ..
            }
    )
}

/// The rerun judgment of a restart cell, by [`RESTART_RERUN`], over the incarnations of the faulted shard in its
/// owner's process ([`own_incarnations`]), each of which is a restart. The host returned (`RestartLog::boots`) once,
/// at or before the first incarnation's round, and, in the unknown-reply and lost-write cells, whose script returns
/// it a second time, once more after that round. Each incarnation after the first runs one round after one a failed
/// record read ended, as the fleet's rerun of the process, or, in the committed-bump and lost-write cells, follows the
/// second return. No return of the host lies after an incarnation a failed record read ended and at or before the
/// next one: the fleet drops the rerun of a process whose host's return has the cell's restart queued and counts
/// none (`Fleet::rerun_refused`), so an incarnation on a return is no rerun. The fleet counted exactly
/// one rerun (`HostLog::refused_reruns`) for each incarnation that follows a failed record read. The last
/// incarnation is none such a read ended in a cell whose `window` healed, at whatever round the read failed: the
/// fleet queues a rerun for each failed record read of a running host. The clause reads no window the run ended
/// in. Nor is the last incarnation one such a read ended in a cell with no store window (`window` is
/// `None`). A held restart (`Exit::Held`, at an unknown bump or at the coverage fencing's unknown write) is outside
/// the rule: nothing in the fleet but a cleared stall or the script runs it again.
fn restart_rerun(
    report: &super::Report,
    window: Option<&super::faults::Window>,
) -> Option<Verdict> {
    let boots = &report.degraded.restarts.boots;
    // Every incarnation of the restarting process for its shard is a restart.
    let faulted = super::hosts::FAULTED;
    let restarts = own_incarnations(report, (faulted, faulted), |cell| cell.owner);
    if let Some(taking) = restarts.iter().find(|of| of.takeover) {
        let at = format!("round {}: ran as a takeover", taking.round);
        return Some(fail(RESTART_RERUN, at));
    }
    let healed = window.and_then(|window| window.healed());
    let cell = report.config.scenario.restart_cell();
    let scripted = matches!(
        cell,
        Some(super::restarting::Cell::Unknown { .. } | super::restarting::Cell::LostWrite)
    );
    // The second return's boot runs the restarting process's next incarnation where the unknown bump committed and in
    // the lost-write cell. Where the unknown bump stayed uncommitted the standby owns the shard by then.
    let lost = cell == Some(super::restarting::Cell::LostWrite);
    let rerun_at_return = lost || cell == Some(super::restarting::Cell::Unknown { commit: true });
    // With the returns bound to their places, the second return lies between at most one pair of incarnations.
    let first = restarts.first().map(|of| of.round);
    let placed = match (boots.as_slice(), scripted) {
        ([boot], false) => first.is_some_and(|first| *boot <= first),
        ([boot, again], true) => first.is_some_and(|first| *boot <= first && first < *again),
        _ => false,
    };
    if !placed {
        return Some(fail(RESTART_RERUN, format!("returns at rounds {boots:?}")));
    }
    // Whether the host returned after round `earlier` and at or before round `of`.
    let returned = |earlier: u64, of: u64| boots.iter().any(|&boot| earlier < boot && boot <= of);
    let mut reruns = 0u32;
    for pair in restarts.windows(2) {
        let (earlier, of) = (pair[0], pair[1]);
        if record_read_failed(earlier) {
            let (refused, next) = (earlier.round, of.round);
            if refused.checked_add(1) != Some(next) {
                let at = format!("round {refused}: the next ran at round {next}");
                return Some(fail(RESTART_RERUN, at));
            }
            // An incarnation on a return of the host is the return's restart, which the queued rerun gives way to.
            if returned(refused, next) {
                let at = format!("round {refused}: a return before the next at round {next}");
                return Some(fail(RESTART_RERUN, at));
            }
            reruns += 1;
        } else if !rerun_at_return || !returned(earlier.round, of.round) {
            let at = format!("round {}: no failed record read or return", of.round);
            return Some(fail(RESTART_RERUN, at));
        }
    }
    if report.hosts.refused_reruns != reruns {
        let counted = format!("{} reruns of {reruns}", report.hosts.refused_reruns);
        return Some(fail(RESTART_RERUN, counted));
    }
    let last = restarts.last().filter(|of| record_read_failed(of))?;
    let queued = lost && last.round == report.degraded.restarts.last_dispatch;
    (!queued && (window.is_none() || healed.is_some())).then(|| {
        fail(
            RESTART_RERUN,
            format!("round {}: no next incarnation", last.round),
        )
    })
}

/// The retake judgment of the takeover cell whose compare-and-swap did not commit, by [`TAKEOVER_RETAKEN`], over
/// `of_shard`, the incarnations of the taken shard: the shard logged a takeover refused with its unknown reply,
/// which left the record's attempt count as it read it and returned neither an owner target nor a standby target;
/// after it and the next incarnation's standby wait, in a later round than that wait, the agent's repeated
/// nomination, a witness for the shard that host's agent addressed (`HostLog::addressed_witnesses`) in the wait's
/// round or later and before the takeover's round, naming the target of the record that takeover read
/// (`Incarnation::replied`), among rows that number the hosts' count of addressed witnesses
/// (`HostLog::addressed`), and after the first nomination, a witness that agent addressed that host for the shard
/// before the refused takeover's round, naming the same target, runs a takeover of the same host, the shard's third
/// and last incarnation
/// over every host and process of the log, after the refused takeover and the wait,
/// that reads the predecessor's record and returns the tenure one attempt above it, in the boot tenure's generation,
/// with a returned target that names that tenure and that host and no standby target; the record it read is the one
/// the store held ([`admitted`]): the first reply to its read is the last version of the shard's record at the
/// attempt count it read, whole, and that version names its host standby in the generation of the target it
/// returned, so the target the witness names is the target of a record the store held; that tenure on that host is
/// the shard's one activation after its boot tenure; the shard's
/// takeover attempts (`HostLog::takeovers`) are that host's refused `TakeOver` and then that takeover, each with the
/// reservation commands its incarnation logged.
fn retake_verdict(
    report: &super::Report,
    of_shard: &[&super::restarting::Incarnation],
) -> Option<Verdict> {
    use super::restarting::{Ending, Takeover};
    if report.config.scenario.takeover_cell() != Some(Takeover::Unknown { commit: false }) {
        return None;
    }
    let shard = super::hosts::TAKEN as u32 + 1;
    let unknown = of_shard.iter().position(|of| {
        of.takeover
            && matches!(
                of.ending,
                Ending::Refused {
                    check: Some(crate::failover::report::RecoveryCheck::TakeOver),
                    store: Some(crate::failover::report::StoreClass::Unknown),
                    ..
                }
            )
    });
    let Some(unknown) = unknown else {
        return Some(fail(
            TAKEOVER_RETAKEN,
            "no takeover refused with its reply unknown",
        ));
    };
    let refused = of_shard[unknown];
    // The compare-and-swap did not commit: the record's attempt count stands as the takeover read it, and the
    // takeover returned no target.
    if refused.to != refused.from || refused.returned.is_some() || refused.standby.is_some() {
        let (from, to) = (refused.from, refused.to);
        let at = format!(
            "round {}: from {from} to {to}, {:?}",
            refused.round, refused.returned
        );
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    let retake = (of_shard[unknown + 1..].iter()).find(|of| of.takeover);
    let Some(retake) = retake else {
        return Some(fail(TAKEOVER_RETAKEN, "no takeover after the standby wait"));
    };
    // The repeated nomination comes after the standby wait, the incarnation that follows the refused takeover.
    let wait = of_shard.get(unknown + 1).map(|wait| wait.round);
    if !wait.is_some_and(|wait| refused.round <= wait && wait < retake.round) {
        let at = format!("round {}: the wait at {wait:?}", retake.round);
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // Each addressed witness has its row: the fleet counts a witness and writes its row at the same delivery.
    let rows = report.hosts.addressed_witnesses.len();
    if u32::try_from(rows) != Ok(report.hosts.addressed) {
        let at = format!("{rows} witness rows, {} addressed", report.hosts.addressed);
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // The record the retake read is the predecessor's as the store held it: the first reply to the retake's read is
    // the last version of the shard's record at the attempt count it read, whole, and that version names the
    // retake's host standby in the generation of the target the retake returned. The witness below names the target
    // of that reply, so a reply and a witness that agree on a record the store never held fail here, and so does a
    // retake logged with no returned target, ahead of any read of the stored version.
    if !(retake.returned).is_some_and(|target| admitted(report, retake, target)) {
        let at = format!(
            "round {}: returned {:?}, no returned target, or the reply is not the last version at attempt count {}, or that version names another standby than host {} or another generation than that target",
            retake.round, retake.returned, retake.from, retake.host
        );
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // The agent of the retake's host addressed it a witness for the shard from the wait's round on, before the retake's
    // round: the repeated nomination the retake read once the round that delivered it had ended. The witness names
    // the target of the record the retake read, the predecessor's.
    let read = (retake.replied.as_ref()).map(crate::failover::retire::Target::of);
    let renominated =
        (report.hosts.addressed_witnesses.iter()).any(|&(round, host, of, target)| {
            (host, of) == (retake.host, shard)
                && wait.is_some_and(|wait| wait <= round)
                && round < retake.round
                && read == Some(target)
        });
    if !renominated {
        let at = format!(
            "round {}: no witness addressed after the wait",
            retake.round
        );
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // The refused takeover ran on a nomination as well: the agent of its host addressed it a witness for the shard
    // before its round, since the host loop takes a witness once the round that delivered it has ended. Its write
    // did not commit, so the record stood as the retake read it and that witness names the same target.
    let nominated = (report.hosts.addressed_witnesses.iter()).any(|&(round, host, of, target)| {
        (host, of) == (refused.host, shard) && round < refused.round && read == Some(target)
    });
    if !nominated {
        let at = format!(
            "round {}: no witness addressed before the refused takeover",
            refused.round
        );
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // The shard's incarnations are the refused takeover, the wait and the retake, over every host and process of
    // the log. `of_shard` is drawn from the log and holds those three, so a log of three holds no other.
    let logged = report.degraded.restarts.incarnations.iter();
    let all: Vec<_> = logged.filter(|of| of.shard == shard).collect();
    if all.len() != 3 {
        let at: Vec<_> = (all.iter())
            .map(|of| (of.round, of.host, of.takeover))
            .collect();
        return Some(fail(TAKEOVER_RETAKEN, format!("incarnations {at:?}")));
    }
    let Ending::Tenure { tenure, .. } = retake.ending else {
        let ending = format!("round {}: {:?}", retake.round, retake.ending);
        return Some(fail(TAKEOVER_RETAKEN, ending));
    };
    let attempted = retake.host == refused.host && retake.from == refused.from;
    // The target the takeover returned names the tenure it served and the host that took the shard over.
    let named = (retake.returned).is_some_and(|target| {
        target.owner.get() == retake.host && super::owners::tenure_at(target) == tenure
    });
    let unwaited = retake.standby.is_none();
    if !attempted || !named || !unwaited || tenure.a != 2 * (u64::from(retake.from) + 1) {
        let at = format!("round {}: {tenure:?} from {}", retake.round, retake.from);
        return Some(fail(TAKEOVER_RETAKEN, at));
    }
    // The shard's first activation is its boot tenure, whose generation the retake keeps.
    let mut of_shard = (report.evidence.activations.iter())
        .filter(|(of, ..)| of.get() == shard)
        .map(|(_, tenure, host, _)| (*tenure, host.get()));
    let boot = of_shard.next().map(|(boot, _)| boot.g);
    let activated: Vec<_> = of_shard.collect();
    if boot != Some(tenure.g) || activated != [(tenure, retake.host)] {
        return Some(fail(TAKEOVER_RETAKEN, format!("{boot:?} {activated:?}")));
    }
    // Each attempt row holds the reservation commands its takeover logged.
    let attempts: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == shard)
        .map(|attempt| (attempt.host, attempt.refused.as_deref(), &attempt.commands))
        .collect();
    let expected = [
        (refused.host, Some("TakeOver"), &refused.commands),
        (refused.host, None, &retake.commands),
    ];
    (attempts != expected).then(|| fail(TAKEOVER_RETAKEN, format!("{attempts:?}")))
}

/// Whether a restart that `host::recover` refused at its step-1 record read was rerun and served, over the cell's own
/// incarnations ([`own_restarts`]): one ended `Refused` with `RecoveryCheck::Records` and the unavailable class,
/// holding nothing, after exactly the reads of its role read and of step 1, two of its volume record and two of its
/// shard record with no write and no request of another key; the next one served a tenure the shard activated by
/// its arm run whole ([`opened`]), with no return of the host (`RestartLog::boots`) after the refused one's round
/// and at or before its own; and the fleet counted a rerun (`HostLog::refused_reruns`).
fn records_rerun(report: &super::Report) -> bool {
    use super::restarting::Ending;
    use crate::failover::report::{RecoveryCheck, StoreClass};
    use crate::storage::store::Key;
    let boots = &report.degraded.restarts.boots;
    let restarts = own_restarts(report);
    let rerun = (restarts.iter().enumerate()).any(|(index, refused)| {
        let records = matches!(
            refused.ending,
            Ending::Refused {
                check: Some(RecoveryCheck::Records),
                store: Some(StoreClass::Unavailable),
                held: None,
            }
        );
        let volume = Key::Volume(refused.volume);
        let shard = crate::net::ownership::Shard::new(refused.shard).map(Key::Shard);
        let twice = |key: Key| sent_on(refused, |at| *at == key) == Some((2, 0));
        let read = shard.is_some_and(|shard| {
            let own = (refused.sent.iter()).all(|(key, _)| *key == volume || *key == shard);
            twice(volume) && twice(shard) && own
        });
        let next = restarts.get(index + 1);
        let served = next.filter(|next| opened(report, next));
        let returned = |next: &super::restarting::Incarnation| {
            (boots.iter()).any(|&boot| refused.round < boot && boot <= next.round)
        };
        records && read && served.is_some_and(|next| !returned(next))
    });
    rerun && report.hosts.refused_reruns > 0
}

#[cfg(test)]
mod tests {
    use super::super::{Config, hosts, run_shared};
    use super::*;
    use crate::failover::records::{AttachmentEvent, EventKind};

    /// [`third_attach`] names H1 for the attach-closed run's seeded record of s2 over the committed history of its
    /// volume, and no host once one premise fails: a history with no version, a record that names no standby, a
    /// record whose active volume is another cell's, a record whose owner or whose standby holds no live attach of
    /// the first version, a first version with a fourth live attach, and a record that names its owner as its
    /// standby, which leaves two live attaches outside its roles.
    #[test]
    fn the_third_attach_stands_beside_the_live_attaches_of_the_owner_and_a_distinct_standby() {
        let closed = run_shared(&Config::attach_closed(1)).expect("a run that ends");
        let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
        let versions = versions_of(&closed.evidence.volume_histories, volume);
        let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
        let record = records[0];
        let h1 = Host::new(1002).expect("a host");
        assert_eq!(third_attach(versions, &record), Some(h1));
        let other = closed.shards[0].placement.volume;
        assert_ne!(other, volume, "premise: s0 runs another volume");
        let outside = Host::new(9_999).expect("a host");
        let first = &versions[0].1;
        assert_eq!(
            first.live(outside),
            None,
            "premise: no attach of {outside:?}"
        );
        let attach = |event: &&AttachmentEvent| event.kind == EventKind::Attach;
        let template = *first.events.iter().find(attach).expect("a live attach");
        let mut crowded = versions.to_vec();
        let fourth = AttachmentEvent {
            seq: first.next,
            host: outside,
            ..template
        };
        crowded[0].1.events.push(fourth);
        crowded[0].1.next += 1;
        assert_eq!(crowded[0].1.live_hosts().count(), 4);
        let unnamed = ShardRecord {
            standby: None,
            ..record
        };
        let elsewhere = ShardRecord {
            active: other,
            ..record
        };
        let unowned = ShardRecord {
            owner: outside,
            ..record
        };
        let unattached = ShardRecord {
            standby: Some(outside),
            ..record
        };
        let doubled = ShardRecord {
            standby: Some(record.owner),
            ..record
        };
        let cases = [
            ("a history with no version", &versions[..0], record),
            ("a record with no standby", versions, unnamed),
            ("another active volume", versions, elsewhere),
            ("an owner with no live attach", versions, unowned),
            ("a standby with no live attach", versions, unattached),
            ("a fourth live attach", crowded.as_slice(), record),
            ("the owner named as the standby", versions, doubled),
        ];
        for (case, versions, record) in cases {
            assert_eq!(third_attach(versions, &record), None, "{case}");
        }
    }
}
