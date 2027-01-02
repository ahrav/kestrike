//! These tests exercise roll exits when the plan starts an owner on a shard whose record names a standby.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    ALLOWANCE, JUDGE, LAB, LINES, Plan, READER, READS, READS_FROM, REFUSED, REQUESTS, ROLL_LEAST,
    Round, Stepping, Volume, WORDS, configured, cpus, get, journal_at_rest, media, nvme_facts,
    opened, planned, planned_on, put, single_reach_served, six_keys, tenure, tenure_by_margin,
    tenure_under,
};
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::planned::{ExitKind, Kind};
use crate::failover::records::{Reach, VolumeRecord, delta_blocks};
use crate::failover::report::Resume;
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::failover::takeover::tests::{d_host, designate};
use crate::host::config::Config;
use crate::host::config::tests::{Scratch, VALID, edited};
use crate::host::duties::capture_tests::{EVERY_INPUT, ahead_turns, unsee};
use crate::host::duties::{roll_tests, transfer_tests};
use crate::host::fencer_tests::shared_table;
use crate::host::plan::judged;
use crate::host::recover::Role;
use crate::host::recover_reach_tests::mapped;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::Arm;
use crate::storage::{AttachError, CpuSet, NodeMask, StartRefusal};

const KEYS: u64 = 1_000;
const SLOW_DEVICE_ROUNDS: u64 = 72_000;

fn key(n: u64) -> [u8; 32] {
    let mut key = [0x4B_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Never,
    BehindTheResumedPass,
    WhileABlockIsSealedAtTheRoll,
    Published(usize),
    At(u64),
}

struct Left {
    exit: Exit,
    last_published_version: BTreeMap<u64, u64>,
    checkpoint_changes: u32,
    started: Vec<ExitKind>,
    first_start_us: Option<u64>,
    resumes: u32,
    refused_ahead_of_the_exit: u32,
    refused: u32,
    /// The PUTs that ended, each once.
    sent: u64,
    /// The PUTs that began, each once: `sent`, and the one that was out as the tenure ended.
    began: u64,
    cut: Option<Volume>,
    durable_at_the_cut: u64,
    /// Each key's published versions, the oldest first, with the block that holds the last byte of each one's record.
    blocks_of: BTreeMap<u64, Vec<(u64, u64)>>,
    under_the_bound_at_the_open: Option<u64>,
    above_the_cut_at_each_start: Vec<u64>,
    members: u64,
}

fn stream(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    paced: (u64, u64),
    held: (Cut, bool),
) -> Left {
    stream_over(plan, bytes, at, paced, held, 1, OFFER)
}

#[derive(Clone, Copy)]
struct Offer {
    pass_run: Option<u32>,
    view_us: u64,
    /// Consecutive PUTs start at least `put_us` microseconds apart while the journal's head stands more than
    /// `fast_from` blocks under its bound. The one-time `rest_us` wait begins on the first round with no PUT in
    /// flight and the head `fast_from` blocks or fewer under the bound.
    put_us: u64,
    fast_from: u64,
    rest_us: u64,
    /// After the one-time `rest_us` wait, consecutive PUTs start at least `fast_us` microseconds apart.
    fast_us: u64,
    reads: bool,
    keys: u64,
}

const OFFER: Offer = Offer {
    pass_run: None,
    view_us: LAB.view_us,
    put_us: 0,
    fast_from: 0,
    rest_us: 0,
    fast_us: 0,
    reads: false,
    keys: KEYS,
};

fn stream_over(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    paced: (u64, u64),
    (cut, by_margin): (Cut, bool),
    device_rounds_to_first_publication: u64,
    offer: Offer,
) -> Left {
    let stepping = Stepping {
        margin_only: by_margin,
        pass_run: offer.pass_run,
        view_us: offer.view_us,
        close: true,
        ..LAB
    };
    let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let once = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            script(round);
        };
        tenure_under(plan, bytes, at, (1, Some(stepping)), once).0
    };
    let held = (cut, device_rounds_to_first_publication);
    stream_of(offer.keys, at.1, paced, held, offer, run)
}

fn stream_of(
    keys: u64,
    volume: &Volume,
    (first_version, device_rounds_from_first_exit): (u64, u64),
    (cut, device_rounds_to_first_publication): (Cut, u64),
    offer: Offer,
    run: impl FnOnce(&mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)) -> Exit,
) -> Left {
    roll_tests::reset();
    let mut named = volume.shard().checkpoint;
    let (mut upload, mut sent, mut published) = (None, 0_u64, BTreeMap::new());
    let mut began = 0_u64;
    let mut members = 0_u64;
    let (mut changes, mut started, mut cut_volume) = (0_u32, Vec::new(), None::<Volume>);
    let mut published_behind_resume = 0_u32;
    let mut durable_at_the_cut = 0_u64;
    let mut blocks_of = BTreeMap::<u64, Vec<(u64, u64)>>::new();
    // The log's next sequence number and the block of its last record, as the latest record left them.
    let mut recorded = (0_u64, 0_u64);
    let mut first_start_us = None::<u64>;
    let (mut refused, mut ahead) = (0_u32, 0_u32);
    let (mut under, mut above) = (None, Vec::new());
    let (mut next_put_us, mut rested_at_us) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut_volume.is_some() {
            return;
        }
        if offer.reads
            && let Some(domain) = round.storage.domain_report()
        {
            members = domain.members as u64;
        }
        let now = volume.shard().checkpoint;
        if now != named {
            (named, changes) = (now, changes + 1);
        }
        if started.is_empty() {
            let slow = changes == 0 && named.is_none();
            round.pace.set(if slow {
                device_rounds_to_first_publication
            } else {
                1
            });
        }
        if roll_tests::starts() as usize > started.len() {
            started.extend(roll_tests::started_kind());
            first_start_us.get_or_insert(round.now);
            let head = round.storage.with_suffix(|log| log.head()).ok();
            above.extend(head.map(|head| head.saturating_sub(volume.shard().cut)));
            round.pace.set(device_rounds_from_first_exit);
        }
        let ended = match cut {
            Cut::Published(count) => published.len() >= count,
            Cut::At(us) => round.now >= us,
            Cut::Never | Cut::BehindTheResumedPass | Cut::WhileABlockIsSealedAtTheRoll => false,
        };
        if ended {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let ends = round.storage.with_suffix(|log| {
            let last = (log.next_seq(), log.last_block());
            (log.head(), log.durable(), last)
        });
        let (head, durable, last) = ends.unwrap_or((0, 0, recorded));
        if last.0 != recorded.0 {
            recorded = last;
        }
        if cut == Cut::WhileABlockIsSealedAtTheRoll && !started.is_empty() && head > durable {
            round.control.cut(7);
            (cut_volume, durable_at_the_cut) = (Some(volume.copied()), durable);
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let resumed = roll_tests::resumes() > 0;
        let stream_ended =
            cut == Cut::BehindTheResumedPass && published_behind_resume > 0 && upload.is_none();
        if stream_ended {
            if changes == 2 && journal_at_rest(round) {
                round.control.cut(7);
                cut_volume = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let Ok(Some((left, short))) = round.storage.with_suffix(|log| log.headroom()) else {
            return;
        };
        if round.storage.strayed() {
            under.get_or_insert(short);
        }
        let (n, version) = (sent % keys, first_version + sent / keys);
        let named = (key(n), version);
        let client = &mut round.clients[0];
        if client.state() != SessionState::Active {
            return;
        }
        if upload.is_none() && left + short > offer.fast_from {
            if round.now < next_put_us {
                return;
            }
            next_put_us = round.now + offer.put_us;
        } else if upload.is_none() {
            let rested_at_us = *rested_at_us.get_or_insert(round.now + offer.rest_us);
            if round.now < rested_at_us.max(next_put_us) {
                return;
            }
            next_put_us = round.now + offer.fast_us;
        }
        let asks = upload.is_none();
        let ended = put(client, &mut upload, named, &object(n, version), round.now).0;
        began += u64::from(asks && upload.is_some());
        if let Some(outcome) = ended {
            sent += 1;
            if outcome == UploadOutcome::Published {
                published.insert(n, version);
                blocks_of.entry(n).or_default().push((version, recorded.1));
                published_behind_resume += u32::from(resumed);
            } else {
                refused += 1;
                ahead += u32::from(roll_tests::starts() == 0);
            }
        }
    };
    let exit = run(script);
    Left {
        exit,
        last_published_version: published,
        checkpoint_changes: changes,
        started,
        first_start_us,
        resumes: roll_tests::resumes(),
        refused_ahead_of_the_exit: ahead,
        refused,
        sent,
        began,
        cut: cut_volume,
        durable_at_the_cut,
        blocks_of,
        under_the_bound_at_the_open: under,
        above_the_cut_at_each_start: above,
        members,
    }
}

fn standby_named() -> (Plan, u64, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Some(d_host()));
    (plan, config.volume_bytes, volume)
}

#[test]
fn a_tenure_publishes_while_fills_go_on_and_its_roll_starts_no_capture_pass() {
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    let rows = [
        ((false, false), [ahead, ahead], (2, 2)),
        ((true, true), [own, own], (2, 1)),
        ((true, false), [own, ahead], (2, 1)),
    ];
    let refusals = super::on_threads(rows, |(by_margin, kinds, publications)| {
        let _pace = super::BlockAChange::held();
        let (plan, bytes, volume) = standby_named();
        let cut = (Cut::Never, by_margin.0);
        let offer = Offer {
            keys: 1_040,
            put_us: 1_000,
            ..OFFER
        };
        let first = stream_over(&plan, bytes, (Role::Fresh, &volume), (0, 1), cut, 1, offer);
        assert_eq!(first.exit, Exit::Rerun(Rerun::Planned), "{by_margin:?}");
        let cut = (Cut::Never, by_margin.1);
        let second = stream_over(
            &plan,
            bytes,
            (Role::Restart, &volume),
            (1_000, 1),
            cut,
            1,
            offer,
        );
        assert_eq!(second.exit, Exit::Rerun(Rerun::Planned), "{by_margin:?}");
        let started = [first.started.as_slice(), second.started.as_slice()];
        assert_eq!(started, [&kinds[..1], &kinds[1..]], "{by_margin:?}");
        let published = (first.checkpoint_changes, second.checkpoint_changes);
        assert_eq!(published, publications, "{by_margin:?}");
        assert_eq!((first.resumes, second.resumes), (0, 0), "{by_margin:?}");
        let refused = (first.refused, second.refused);
        assert_eq!(
            second.refused_ahead_of_the_exit, 0,
            "{by_margin:?}: PUTs refused ahead of the second tenure's roll"
        );
        if by_margin == (false, false) {
            assert_eq!(
                second.under_the_bound_at_the_open,
                Some(MARGIN + 2 * 12),
                "the blocks the first tenure's cut lies under its bound: the margin, and twice the 12 that a \
                 pass of the lab's pool lets in once the table holds more than twice the one unit of the \
                 open's pass and the pool has evicted behind that pass, as it does from the 1,025th of the \
                 1,040 keys on, 16 more than the lab's table rests: one and a half times twice that \
                 pass's 39 rounds, 117 rounds at a block each 10 rounds; the second tenure \
                 opens more than the margin under its bound, so it publishes at its \
                 open and once more ahead of its bound"
            );
        }
        assert!(second.last_published_version.len() > 900);
        refused
    });
    let [ahead, by_margin, behind] = refusals;
    assert!(
        ahead.0 < by_margin.0 && ahead.1 < by_margin.1 && behind.1 < by_margin.1,
        "the PUT tries refused in each tenure: {ahead:?} and {behind:?} against {by_margin:?}"
    );
}

#[test]
fn a_roll_whose_pass_outlasts_the_cap_resumes_once_and_takes_that_pass_at_its_next_start() {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let cut = (Cut::Never, true);
    let left = stream(&plan, bytes, fresh, (0, SLOW_DEVICE_ROUNDS), cut);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(
        left.started,
        [
            ExitKind::Roll { publish: true },
            ExitKind::Roll { publish: false }
        ]
    );
    assert_eq!(
        (left.resumes, left.checkpoint_changes),
        (1, 2),
        "one resume at the cap, and the ceiling's pass and the roll's one pass"
    );
}

#[test]
fn a_power_cut_behind_the_resumed_roll_s_publication_restarts_warm_on_every_published_object() {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let left = stream(
        &plan,
        bytes,
        fresh,
        (0, SLOW_DEVICE_ROUNDS),
        (Cut::BehindTheResumedPass, true),
    );
    assert_eq!((left.resumes, left.checkpoint_changes), (1, 2));
    let cut = left.cut.expect("the power was cut behind the publication");
    let wanted: Vec<(u64, u64)> = left.last_published_version.into_iter().collect();
    assert!(wanted.len() > 900);
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure_by_margin(&plan, bytes, restart, 1, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let expected: Vec<_> = (wanted.iter())
        .map(|&(n, version)| (Fetched::Complete, object(n, version)))
        .collect();
    assert!(served == expected, "a published object is not served");
}

/// The least time the plan leaves between a tenure's open and its planned roll.
const PLAN_LEAST_US: u64 = 50_000_000;

/// That least time under [`SoonerRoll`]. The stream fills the 4,099 blocks of its journal inside it, as it does inside
/// the plan's.
const LEAST_US: u64 = 10_000_000;

/// While it lives, the tenures of this thread may roll [`LEAST_US`] behind their open.
struct SoonerRoll;

impl SoonerRoll {
    fn held() -> Self {
        ROLL_LEAST.set(Some(LEAST_US));
        Self
    }
}

impl Drop for SoonerRoll {
    fn drop(&mut self) {
        ROLL_LEAST.set(None);
    }
}

#[test]
fn a_power_cut_at_a_roll_while_a_block_is_sealed_keeps_every_put_of_a_durable_block_and_answers_the_rest_by_an_older_version()
 {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let cut_at = (Cut::WhileABlockIsSealedAtTheRoll, true);
    let left = stream(&plan, bytes, fresh, (0, SLOW_DEVICE_ROUNDS), cut_at);
    let cut = left.cut.expect("the power was cut behind the roll's start");
    let wanted: Vec<(u64, u64)> = left.last_published_version.into_iter().collect();
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure_by_margin(&plan, bytes, restart, 1, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let (mut kept, mut young) = (0, 0);
    for ((n, last), read) in wanted.iter().zip(&served) {
        let durable = (left.blocks_of[n].iter())
            .filter(|(_, block)| *block < left.durable_at_the_cut)
            .map(|(version, _)| *version)
            .next_back();
        match durable {
            Some(version) if version == *last => kept += 1,
            _ => young += 1,
        }
        // The record of a PUT over an older version removes that one and installs its own, so the cut takes both or
        // neither.
        let from = durable.unwrap_or(0);
        let whole = (left.blocks_of[n].iter())
            .any(|&(at, _)| at >= from && *read == (Fetched::Complete, object(*n, at)));
        assert!(
            whole || durable.is_none() && *read == (Fetched::Missing, Vec::new()),
            "key {n}: {:?}, where version {durable:?} stands in a durable block and {last} was published last",
            read.0
        );
    }
    assert!(
        kept > 900 && young > 0,
        "premise: the cut finds PUTs of durable blocks and PUTs of the blocks behind them: {kept} and {young}"
    );
}

fn no_standby_named() -> (Plan, u64, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    assert_eq!(volume.shard().standby, None);
    (plan, config.volume_bytes, volume)
}

#[test]
fn the_plan_s_owner_rolls_at_its_journals_end_with_no_standby_named_and_takes_changes_behind_it() {
    let (plan, bytes, volume) = no_standby_named();
    let first = stream(
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (0, 1),
        (Cut::Never, false),
    );
    assert_eq!(first.exit, Exit::Rerun(Rerun::Planned));
    let started = first.first_start_us.expect("the roll started");
    assert!(
        (PLAN_LEAST_US..PLAN_LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    assert_eq!(volume.shard().standby, None);
    let restart = (Role::Restart, &volume);
    let second = stream(
        &plan,
        bytes,
        restart,
        (1_000, 1),
        (Cut::Published(900), false),
    );
    assert_eq!(second.exit, Exit::Stopped);
    assert_eq!(second.last_published_version.len(), 900);
}

#[test]
fn the_plan_s_owner_on_a_driver_that_keeps_48_of_192_commands_rolls_and_restarts_on_48() {
    let _least = SoonerRoll::held();
    use super::{LIMITS, QUEUE};
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_iops: Some(4_000_000),
        ..configured()
    };
    let plan = planned(&config).expect("the stated rate plans");
    let bursts = (plan.tick().submit_burst, plan.tick().terminal_burst);
    assert_eq!((plan.depth(), bursts), (192, (192, 192)));
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let room = Cell::new(None);
    let tenure = |role: Role, paced: (u64, u64), cut: Cut| {
        let stepping = Stepping { close: true, ..LAB };
        let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
            let noting = &mut |round: &mut Round<'_, '_>| {
                room.set(Some(round.write_room));
                round.write_journal_once();
                script(round);
            };
            let at = (role, &volume);
            tenure_under(&plan, config.volume_bytes, at, (1, Some(stepping)), noting).0
        };
        let left = stream_of(KEYS, &volume, paced, (cut, 1), OFFER, run);
        (left, room.take(), REFUSED.get())
    };
    LIMITS.set(Some(config.limits));
    QUEUE.set(Some(48));
    let (first, first_room, refused) = tenure(Role::Fresh, (0, 1), Cut::Never);
    let (second, second_room, _) = tenure(Role::Restart, (1_000, 1), Cut::Published(900));
    QUEUE.set(None);
    LIMITS.set(None);
    assert_eq!(
        (first_room, second_room),
        (Some(11), Some(11)),
        "each tenure holds the write commands of a table of 48: 45 / 4"
    );
    assert_eq!((first.exit, refused), (Exit::Rerun(Rerun::Planned), None));
    let started = first.first_start_us.expect("the roll started");
    assert!(
        (LEAST_US..LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    assert_eq!(second.exit, Exit::Stopped);
    assert_eq!(second.last_published_version.len(), 900);
}

#[test]
fn a_next_start_whose_budget_is_short_holds_the_plan_s_roll_and_the_duties_name_the_refusal() {
    let _least = SoonerRoll::held();
    let (plan, bytes, volume) = no_standby_named();
    ALLOWANCE.set(Some(1 << 20));
    let until = (Cut::At(LEAST_US + 5_000_000), false);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts through the least period and five seconds behind it"
    );
    assert!(
        left.last_published_version.len() > 900,
        "premise: the tenure took its journal of changes"
    );
    let refused = REFUSED.get().expect("the duties hold the start's refusal");
    assert!(
        matches!(refused, StartRefusal::Attach(AttachError::Envelope(_))),
        "{refused:?}"
    );
    assert_eq!(refused.stage(), "attach");
}

const OBJECT_REFUSED: &str = "the values of object_bytes are refused: the largest object of 253889 bytes passes \
                              its limit of 253888 bytes";

/// The text of a file that the plan takes: [`VALID`] with the largest object the plan admits, the values of
/// `configured`.
fn planned_file() -> String {
    edited(VALID, "object_bytes", Some("253888"))
}

/// Makes the fixture's reader judge the file at `path` as a start does.
fn judging(path: PathBuf) {
    JUDGE.set(Some(Box::new(move |_| judged(&path, cpus(), None))));
}

#[test]
fn a_file_that_the_next_start_refuses_holds_the_plan_s_roll_in_the_start_s_words_until_it_loads() {
    let _least = SoonerRoll::held();
    let scratch = Scratch::new("next-start");
    let refused = edited(VALID, "object_bytes", Some("253889"));
    let path = scratch.file("owner.conf", refused.as_bytes(), 0o600);
    assert!(
        Config::load(&path).is_ok(),
        "premise: the loader takes the file, and the plan refuses it"
    );
    judging(path.clone());
    let (plan, bytes, volume) = no_standby_named();
    let until = (Cut::At(LEAST_US + 5_000_000), false);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts over a file the next start refuses"
    );
    let refusal = REFUSED.get().expect("the duties hold the start's refusal");
    assert_eq!(
        (refusal, refusal.stage()),
        (StartRefusal::File, "configuration")
    );
    let words = WORDS.take().expect("the duties hold the file's words");
    assert!(words.starts_with(OBJECT_REFUSED), "{words}");
    let (_, reads) = READS.get();
    assert!(reads >= 3, "a held roll has the file read again: {reads}");

    let unkeyed = edited(VALID, "keys_max", None);
    let unkeyed = scratch.file("unkeyed.conf", unkeyed.as_bytes(), 0o600);
    let loader = Config::load(&unkeyed).expect_err("the loader refuses a file with no keys_max");
    assert_eq!(judged(&unkeyed, cpus(), None), Err(format!("{loader:?}")));

    let valid = scratch.file("owner.conf.next", planned_file().as_bytes(), 0o600);
    assert_eq!(
        judged(&valid, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    let corrected = Rc::new(Cell::new(None::<u64>));
    let at = Rc::clone(&corrected);
    JUDGE.set(Some(Box::new(move |now| {
        if now >= LEAST_US + 3_000_000 && at.get().is_none() {
            std::fs::rename(&valid, &path).expect("the corrected file takes the name");
            at.set(Some(now));
        }
        judged(&path, cpus(), None)
    })));
    let (plan, bytes, volume) = no_standby_named();
    let left = stream(
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (0, 1),
        (Cut::Never, false),
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let corrected = corrected.get().expect("the file was corrected");
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (corrected..corrected + 1_000_000).contains(&started),
        "the roll starts behind the read that took the corrected file: {started} against {corrected}"
    );
}

#[test]
fn a_second_fault_in_the_file_of_a_held_roll_is_told_once_under_the_one_stage_with_its_own_words() {
    let _least = SoonerRoll::held();
    let scratch = Scratch::new("next-start");
    let first = edited(VALID, "object_bytes", Some("253889"));
    let path = scratch.file("owner.conf", first.as_bytes(), 0o600);
    let second = edited(VALID, "keys_max", None);
    let second = scratch.file("owner.conf.next", second.as_bytes(), 0o600);
    let loader = Config::load(&second).expect_err("the loader refuses a file with no keys_max");
    let changes_at = LEAST_US + 3_000_000;
    let mut changed = false;
    JUDGE.set(Some(Box::new(move |now| {
        if now >= changes_at && !changed {
            std::fs::rename(&second, &path).expect("the second fault takes the name");
            changed = true;
        }
        judged(&path, cpus(), None)
    })));
    let (plan, bytes, volume) = no_standby_named();
    let until = (Cut::At(changes_at + 3_000_000), false);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.started.len(), 0, "a roll started over a refused file");
    let (_, reads) = READS.get();
    assert!(
        reads >= 6,
        "premise: each fault is read three times or more: {reads}"
    );
    let lines = LINES.take();
    let stages: Vec<_> = lines.iter().map(|(stage, _)| *stage).collect();
    assert_eq!(
        stages, ["configuration"; 2],
        "one line for each fault: {lines:?}"
    );
    let words = |line: usize| lines[line].1.as_deref().expect("the file's words");
    assert!(words(0).starts_with(OBJECT_REFUSED), "{}", words(0));
    assert_eq!(words(1), format!("{loader:?}"));
}

#[test]
fn a_valid_file_other_than_the_running_one_lets_the_plan_s_roll_go_on_behind_one_read() {
    let _least = SoonerRoll::held();
    let scratch = Scratch::new("next-start");
    let other = edited(VALID, "object_bytes", Some("131072"));
    let path = scratch.file("owner.conf", other.as_bytes(), 0o600);
    assert_eq!(
        judged(&path, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    let loaded = Config::load(&path).expect("the file loads");
    let (plan, bytes, volume) = no_standby_named();
    assert_ne!(
        loaded.object_bytes,
        configured().object_bytes,
        "premise: the file is another than the running plan's"
    );
    judging(path);
    let left = stream(
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (0, 1),
        (Cut::Never, false),
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (LEAST_US..LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    let (read_at, reads) = READS.get();
    assert_eq!(
        reads, 1,
        "one read ahead of the roll, whose judgment stands at the withdrawal"
    );
    assert!((LEAST_US..=started).contains(&read_at), "{read_at}");
}

#[test]
fn a_roll_waits_for_the_reader_s_judgment_and_a_reader_that_ended_holds_it() {
    let _least = SoonerRoll::held();
    let scratch = Scratch::new("next-start");
    let path = scratch.file("owner.conf", planned_file().as_bytes(), 0o600);
    assert_eq!(
        judged(&path, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    judging(path);
    let answers_from = LEAST_US + 3_000_000;
    READS_FROM.set(answers_from);
    let (plan, bytes, volume) = no_standby_named();
    let left = stream(
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (0, 1),
        (Cut::Never, false),
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (answers_from..answers_from + 500_000).contains(&started),
        "the roll starts behind the reader's first answer and within half a second of it: {started}"
    );
    assert_eq!(READS.get().1, 1);
    assert!(
        left.last_published_version.len() > 900,
        "premise: the tenure took its journal of changes while it waited"
    );

    READS_FROM.set(u64::MAX);
    let (plan, bytes, volume) = no_standby_named();
    let until = (Cut::At(LEAST_US + 5_000_000), false);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!((left.started.len(), left.first_start_us), (0, None));
    assert_eq!(REFUSED.get(), Some(StartRefusal::File));
    assert_eq!(
        WORDS.take().as_deref(),
        Some("the reader of the configuration ended")
    );
}

/// A judgment admits the roll that asked for it and no later one. The roll asks, the store goes away for a
/// second, and the reader answers in that second that the file is good. The file then changes, and the store
/// answers again. The roll asks again, and is held with the changed file's words: duties that took the first
/// answer behind the gap start a roll whose next start refuses its file.
#[test]
fn a_judgment_that_arrived_while_the_store_was_away_admits_no_roll_and_the_roll_asks_again() {
    let _least = SoonerRoll::held();
    const CHANGED: &str = "the file changed behind its first read";
    let (away_from, answers_from) = (LEAST_US + 1_000_000, LEAST_US + 1_300_000);
    let (changes_at, back_at) = (LEAST_US + 1_600_000, LEAST_US + 2_000_000);
    JUDGE.set(Some(Box::new(move |now| match now < changes_at {
        true => Ok(()),
        false => Err(CHANGED.to_owned()),
    })));
    READS_FROM.set(answers_from);
    let (plan, bytes, volume) = no_standby_named();
    let mut away = None::<bool>;
    let mut first_read = None::<u64>;
    let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let outage = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            match away {
                None if round.now >= away_from => {
                    (0..100_000).for_each(|_| volume.store.schedule(Arm::Unavailable));
                    away = Some(true);
                }
                Some(true) if round.now >= back_at => {
                    volume.store.0.borrow_mut().unschedule();
                    away = Some(false);
                }
                _ => {}
            }
            let (read_at, reads) = READS.get();
            if reads == 1 {
                first_read.get_or_insert(read_at);
            }
            // The stream's script reads the shard record through the store, so it rests while the store is away.
            if away != Some(true) {
                script(round);
            }
        };
        tenure_under(&plan, bytes, (Role::Fresh, &volume), (1, Some(LAB)), outage).0
    };
    let until = (Cut::At(LEAST_US + 5_000_000), 1);
    let left = stream_of(KEYS, &volume, (0, 1), until, OFFER, run);
    assert_eq!(left.exit, Exit::Stopped);
    let first_read = first_read.expect("premise: the reader answered the first ask");
    assert!(
        (answers_from..changes_at).contains(&first_read) && away == Some(false),
        "premise: the first answer came while the store was away and ahead of the change: {first_read}"
    );
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts on the judgment from before the gap"
    );
    assert_eq!(REFUSED.get(), Some(StartRefusal::File));
    assert_eq!(WORDS.take().as_deref(), Some(CHANGED));
    let (_, reads) = READS.get();
    assert!(reads >= 2, "the roll asked again behind the gap: {reads}");
}

/// A reader whose judgment unwinds tells that judgment as a refusal and answers the next ask. A reader that
/// ends with the unwind answers every later ask as ended, also behind a corrected file.
#[test]
fn a_reader_whose_judgment_unwinds_tells_it_as_a_refusal_and_answers_the_next_ask() {
    use std::time::{Duration, Instant};

    use crate::host::duties::{Composes, Filed};
    use crate::host::plan::Next;

    JUDGE.set(Some(Box::new(|_| Ok(()))));
    let plan = planned(&configured()).expect("the lab configuration plans");
    let mut next = Next::of(&plan, super::hosted(&plan, &Rc::default()));
    let reader = READER.take().expect("the composition's reader");
    let mut judgments = 0_u32;
    let reading = std::thread::spawn(move || {
        reader.run(|| {
            judgments += 1;
            assert!(judgments > 1, "the first judgment unwinds");
            Ok(())
        });
    });
    let mut judged = || {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            match next.filed(true) {
                Filed::Awaited if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                filed => return filed,
            }
        }
    };
    let unwound = "the judgment of the configuration unwound".to_owned();
    assert_eq!(judged(), Filed::Refused(unwound));
    assert_eq!(judged(), Filed::Admitted);
    drop(next);
    reading
        .join()
        .expect("the reader ends with its composition");
}

/// The reader judges the next start's file by the start's own rule on the owner's mapped device. A file of 6
/// keys over 16 MiB plans with no mapped device and is refused on a local NVMe disk, whose plan holds more
/// PUTs. A reader that judges on that disk holds the roll with the start's words, and one that judges with no
/// device lets the roll go, toward a start that refuses the file.
#[test]
fn a_file_that_a_start_on_the_mapped_device_refuses_holds_the_roll_of_a_reader_that_judges_on_it() {
    let _least = SoonerRoll::held();
    let scratch = Scratch::new("next-start");
    let small = edited(&planned_file(), "volume_bytes", Some("16777216"));
    let small = edited(&small, "keys_max", Some("6"));
    let path = scratch.file("owner.conf", small.as_bytes(), 0o600);
    let nvme = mapped(DeviceKind::Nvme);
    let config = Config::load(&path).expect("the loader takes the file");
    let start = |mapped| Plan::starting(&config, cpus(), mapped).map(drop);
    assert_eq!(
        start(None).map_err(|refused| refused.to_string()),
        Ok(()),
        "premise: a start with no mapped device takes the file"
    );
    let refused = start(Some(&nvme)).expect_err("premise: a start on the disk refuses the file");
    let refused = refused.to_string();
    assert!(
        refused.starts_with("the values of volume_bytes, keys_max, object_bytes are refused"),
        "{refused}"
    );
    let (file, on) = (path.clone(), nvme.clone());
    JUDGE.set(Some(Box::new(move |_| judged(&file, cpus(), Some(&on)))));
    let (plan, bytes, volume) = no_standby_named();
    let until = (Cut::At(LEAST_US + 5_000_000), false);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts over a file that the start on the mapped device refuses"
    );
    assert_eq!(REFUSED.get(), Some(StartRefusal::File));
    assert_eq!(WORDS.take(), Some(refused));

    judging(path);
    let (plan, bytes, volume) = no_standby_named();
    let left = stream(
        &plan,
        bytes,
        (Role::Fresh, &volume),
        (0, 1),
        (Cut::Never, false),
    );
    assert_eq!(
        left.exit,
        Exit::Rerun(Rerun::Planned),
        "a reader that judges with no device admits the file"
    );
}

#[test]
fn the_plan_s_owner_on_a_disk_of_one_host_goes_past_its_journals_end_with_no_roll_and_restarts_warm()
 {
    let _least = SoonerRoll::held();
    let config = Config {
        volume_bytes: 1 << 25,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let served = |role: Role, script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let (held, serving) = ((role, &volume), (2, Some(LAB)));
        single_reach_served(device, &plan, config.volume_bytes, held, serving, script)
    };
    let changed = |role: Role, paced: (u64, u64), cut: Cut| {
        let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| served(role, script);
        stream_of(config.keys_max, &volume, paced, (cut, 1), OFFER, run)
    };
    let first = changed(Role::Fresh, (0, 1), Cut::At(LEAST_US + 5_000_000));
    assert_eq!(first.exit, Exit::Stopped);
    assert_eq!(
        (first.started.len(), first.first_start_us),
        (0, None),
        "no roll starts through the least period and five seconds behind it"
    );
    let (record, region) = (volume.shard(), delta_blocks(&plan.layout()));
    assert!(
        record.cut > 2 * region,
        "premise: the tenure took its {region} delta blocks again: {}",
        record.cut
    );
    assert_eq!(record.standby, None);
    let next = first.sent % config.keys_max;
    let wanted: Vec<(u64, u64)> = first.last_published_version.into_iter().collect();
    assert_eq!(wanted.len(), 6);
    let (mut fetch, mut read) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(read.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        read.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
    };
    assert_eq!(served(Role::Restart, script), Exit::Stopped);
    assert_eq!(read.len(), wanted.len());
    let last = wanted[next as usize].1;
    let untold = read[next as usize] == (Fetched::Complete, object(next, last + 1));
    let stands = (first.sent + u64::from(untold)) % config.keys_max;
    for (&(n, version), got) in wanted.iter().zip(&read) {
        let version = version + u64::from(untold && n == next);
        let published = (Fetched::Complete, object(n, version));
        let makes_room = n == stands && got.0 == Fetched::Missing;
        assert!(
            *got == published || makes_room,
            "key {n} at version {version} is not served: the first tenure ends at a fixed time, where the stream's PUT of key {next} can be in flight and can have published with its client untold ({untold}); the pool holds five of the six keys beside a PUT, so the key the stream stands at, {stands}, the oldest, can have made its room"
        );
    }
    let third = changed(Role::Restart, (1 << 32, 1), Cut::Published(6));
    assert_eq!(third.exit, Exit::Stopped);
    assert_eq!(third.last_published_version.len(), 6);
}

#[test]
fn a_seated_plan_s_next_start_places_its_storage_and_its_arena_on_the_seat_s_node() {
    use crate::host::duties::Composes;
    use crate::host::plan::Next;
    let plan = planned(&configured()).expect("the lab configuration plans");
    let recovery = CpuSet::from_cpus(&[5, 9]).expect("two CPUs inside the set's width");
    let placed = |plan: &Plan| {
        let mut next = Next::of(plan, super::hosted(plan, &Rc::default()));
        let start = next.next_start();
        let volume = start.storage.volume;
        let nodes = |mask: NodeMask| mask.nodes().collect::<Vec<usize>>();
        (
            nodes(volume.nodes),
            start.placement.control_home,
            nodes(start.buffers.nodes),
            volume.recovery.cpus == recovery,
        )
    };
    assert_eq!(placed(&plan), (vec![0], 0, vec![0], false));
    let seated = plan.seated(recovery, (&[], None), Some(1)).expect("node 1");
    assert_eq!(placed(&seated), (vec![1], 1, vec![1], true));
}

#[test]
fn the_plan_s_next_start_states_the_owner_s_bytes_the_duties_stated_last_and_its_reach_s_reservation()
 {
    use crate::host::duties::Composes;
    use crate::host::plan::Next;
    let config = configured();
    let plan = planned(&config).expect("the lab configuration plans");
    let mut next = Next::of(&plan, super::hosted(&plan, &std::rc::Rc::default()));
    assert_eq!(next.next_start().owner_bytes, usize::MAX);
    next.owner_charged(Some(4_096));
    assert_eq!(next.next_start().owner_bytes, 4_096);
    next.owner_charged(None);
    assert_eq!(next.next_start().owner_bytes, usize::MAX);
    let shared = next.next_start();
    assert_eq!(
        (shared.reservation, shared.limits, shared.bounds),
        (Some(config.limits), config.limits, config.bounds)
    );
    let single = planned_on(&six_keys(), DeviceKind::Nvme).expect("the configuration plans");
    let mut next = Next::of(&single, super::hosted(&single, &std::rc::Rc::default()));
    assert_eq!(next.next_start().reservation, None);
}

#[test]
fn the_plan_s_next_start_states_the_queue_the_duties_stated_last_and_no_queue_ahead_of_it() {
    use crate::host::duties::Composes;
    use crate::host::plan::Next;
    let plan = planned(&configured()).expect("the lab configuration plans");
    let mut next = Next::of(&plan, super::hosted(&plan, &std::rc::Rc::default()));
    let stated = |next: &mut Next| {
        let start = next.next_start();
        (start.queue_depth, start.depth)
    };
    assert_eq!(stated(&mut next), (0, plan.depth()));
    for queue in [u32::from(plan.depth()), 8, 4_096] {
        next.driver_granted(queue);
        assert_eq!(stated(&mut next), (queue, plan.depth()));
    }
}

/// Eight REMOVEs of 73 bytes a round share the blocks of the flush's wait, 16 a block. The tenure rolls at its
/// journal's last blocks, behind more than four times the 4,087,460 bytes of parts that the room of 1,027 blocks
/// holds: a log that held its parts to that room above each settled cut rolls behind its fourth slot, inside four
/// rooms.
#[test]
fn a_tenure_whose_blocks_hold_sixteen_records_each_rolls_at_its_journal_s_end_and_no_sooner() {
    let _pace = super::BlockAChange::held();
    const ROOM: u64 = 4_087_460 / 73;
    roll_tests::reset();
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Some(d_host()));
    let (mut taken, mut rounds, mut open) = (0_u64, 0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && super::opened(&volume);
            return;
        }
        for _ in 0..8 {
            let appended = round.storage.probe_append(round.now * 1_000);
            taken += u64::from(matches!(appended, Some(Ok(_))));
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert_eq!(exit, Exit::Rerun(Rerun::Planned));
    let region = crate::failover::records::delta_blocks(&plan.layout());
    assert!(
        (4 * ROOM + 1..=17 * region).contains(&taken),
        "{taken} REMOVEs of 73 bytes in {region} blocks, past four rooms of {ROOM}"
    );
}

const MARGIN: u64 = crate::host::plan::SUFFIX.margin;

fn a_warm_tenure_under_its_bound(under: u64, lead: Vec<ExitKind>, margin: (Vec<ExitKind>, u64)) {
    std::thread::scope(|scope| {
        scope.spawn(|| warm_under_its_bound(under, false, (lead, 0)));
        scope.spawn(|| warm_under_its_bound(under, true, margin));
    });
}

fn warm_under_its_bound(under: u64, by_margin: bool, (kinds, above): (Vec<ExitKind>, u64)) {
    let (plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let chain = [
        (Role::Fresh, 1),
        (Role::Restart, SLOW_DEVICE_ROUNDS),
        (Role::Restart, 1),
    ];
    let earlier = (under / MARGIN) as usize;
    for (tenure, (role, pace)) in chain.into_iter().take(earlier).enumerate() {
        let paced = (1_000 * tenure as u64, pace);
        let left = stream(&plan, bytes, (role, &volume), paced, (Cut::Never, true));
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
    }
    let warm = (Role::Restart, &volume);
    let left = stream(
        &plan,
        bytes,
        warm,
        (1_000 * earlier as u64, 1),
        (Cut::Never, by_margin),
    );
    assert_eq!(left.under_the_bound_at_the_open, Some(under), "the premise");
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{by_margin}");
    assert_eq!(left.started, kinds, "{by_margin}: the roll");
    let passes = match by_margin || under <= MARGIN {
        true => 1,
        false => 2,
    };
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (passes, 0),
        "{by_margin}: the tenure's passes and resumes; ahead of the margin a tenure whose capacity lies \
         more than the margin under its bound runs a pass at its open and one ahead of its bound"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("{by_margin}: one roll starts");
    };
    if by_margin {
        assert_eq!(
            at_the_roll, above,
            "the head above the record's cut at the roll's start, within {reach}"
        );
        return;
    }
    assert!(
        0 < at_the_roll && at_the_roll <= 2 * MARGIN,
        "the head above the record's cut at the roll's start, {at_the_roll}: the cut lies the margin and \
         twice what a pass lets in under the bound, the stage's pass of one run lets in fewer blocks \
         than the margin, and the roll starts the margin ahead of the bound"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll"
    );
    let wanted: Vec<(u64, u64)> = left.last_published_version.into_iter().collect();
    assert_eq!(wanted.len() as u64, KEYS);
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
    };
    let restart = (Role::Restart, &volume);
    let (exit, warm) = tenure_by_margin(&plan, bytes, restart, 1, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let expected: Vec<_> = (wanted.iter())
        .map(|&(n, version)| (Fetched::Complete, object(n, version)))
        .collect();
    assert!(served == expected, "a published object is not served");
}

#[test]
fn a_warm_tenure_the_margin_under_its_bound_runs_one_pass_beside_its_fills_and_rolls_with_none() {
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    let (plan, _, _) = standby_named();
    let above = super::delta_blocks(&plan.layout()) - MARGIN;
    a_warm_tenure_under_its_bound(MARGIN, vec![ahead], (vec![own], above));
}

#[test]
fn a_warm_tenure_twice_the_margin_under_its_bound_publishes_beside_its_fills_and_rolls_with_no_pass()
 {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(2 * MARGIN, vec![ahead], (vec![ahead], 2 * MARGIN));
}

#[test]
fn a_warm_tenure_three_margins_under_its_bound_publishes_beside_its_fills_and_rolls_with_no_pass() {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(3 * MARGIN, vec![ahead], (vec![ahead], 3 * MARGIN));
}

fn a_warm_tenure_whose_units_are_paced(unit_ms: u64, warm_tenures: u64) -> (Left, u64) {
    let (mut plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let fresh = (Role::Fresh, &volume);
    let ahead_of_them = stream(&plan, bytes, fresh, (0, 1), (Cut::Never, true));
    assert_eq!(ahead_of_them.exit, Exit::Rerun(Rerun::Planned));
    let unit_ns = unit_ms * 1_000_000;
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
    let mut last = None;
    for tenure in 1..=warm_tenures {
        let warm = (Role::Restart, &volume);
        let paced = (1_000 * tenure, 1);
        let left = stream_over(
            &plan,
            bytes,
            warm,
            paced,
            (Cut::Never, false),
            1,
            Offer {
                pass_run: Some(1),
                put_us: 1_000,
                ..OFFER
            },
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        last = Some(left);
    }
    (last.expect("a warm tenure ran"), reach)
}

const UNITS: u64 = KEYS.div_ceil(41) + 1;

/// At one block per millisecond, a paced pass admits three margins of blocks.
const PACED_UNIT_MS: u64 = 3 * MARGIN / UNITS;

#[test]
fn a_cold_tenure_whose_opening_pass_wrote_one_unit_leads_its_bound_by_its_units_at_their_pace_and_refuses_no_put()
 {
    let _pace = super::BlockAChange::held();
    const UNIT_MS: u64 = PACED_UNIT_MS;
    let (mut plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let unit_ns = UNIT_MS * 1_000_000;
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
    let (fresh, held) = ((Role::Fresh, &volume), (Cut::Never, false));
    let paced = Offer {
        pass_run: Some(1),
        put_us: 1_000,
        ..OFFER
    };
    let left = stream_over(&plan, bytes, fresh, (0, 1), held, 1, paced);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let lets_in = (UNITS - 1) * UNIT_MS;
    assert!(
        2 * MARGIN < lets_in && 4 * lets_in + MARGIN < reach,
        "the premise: the policy holds each of the pass's {UNITS} runs of one unit but the last for \
         {UNIT_MS} ms, and at the stream's block a millisecond those holds alone let in more blocks than \
         twice the margin, and four times that fits the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (2, 0),
        "the opening publication, one run of one unit over an empty pool, and one ahead of the bound"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll: the opening pass measured one run with no hold behind it, and the \
         pass for the bound takes its runs' holds at the policy's pace where they are longer"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        2 * lets_in <= at_the_roll && at_the_roll <= 4 * lets_in,
        "the head above the record's cut at the roll's start, {at_the_roll}: the publication leads the \
         bound by the margin and twice what the pass lets in, and the roll starts the margin ahead of the \
         bound"
    );
}

#[test]
fn a_warm_tenure_that_has_measured_no_pass_publishes_twice_its_pass_ahead_of_its_bound_and_refuses_no_put()
 {
    let _pace = super::BlockAChange::held();
    const UNIT_MS: u64 = PACED_UNIT_MS;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    let lets_in = UNITS * UNIT_MS;
    assert!(
        2 * MARGIN < lets_in && 4 * lets_in + MARGIN < reach,
        "the premise: at the stream's block a millisecond the pass's {UNITS} unit writes alone let in more \
         blocks than the margin and the blocks under the bound, and four times that fits the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (1, 0),
        "the tenure's passes and resumes"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        2 * lets_in <= at_the_roll && at_the_roll <= 4 * lets_in,
        "the head above the record's cut at the roll's start, {at_the_roll}: the tenure has measured no pass, \
         so its publication leads the bound by the margin and twice what a pass of its units lets in, and \
         the roll starts the margin ahead of the bound"
    );
}

/// The stream ends the tenure's second use at its first journal write, and the tenure's distance under its bound is
/// read on the first round behind that write.
#[test]
fn a_tenure_that_stands_half_the_region_under_its_bound_runs_a_pass_for_its_capacity_and_one_ahead_of_its_bound()
 {
    let _pace = super::BlockAChange::held();
    const UNIT_MS: u64 = 40;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 2);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(reach),
        "the premise: the tenure ahead rolled over a cut half the region under its bound"
    );
    let lets_in = UNITS * UNIT_MS;
    assert!(
        2 * lets_in + MARGIN > reach && lets_in + MARGIN < reach,
        "the premise: at the stream's block a millisecond a pass lets in {lets_in} blocks, more than half \
         the reach of {reach} and fewer than the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (2, 0),
        "one pass for the capacity and one for the roll"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        reach - MARGIN <= at_the_roll && at_the_roll <= reach,
        "the head above the record's cut at the roll's start, {at_the_roll}, within {reach}"
    );
}

#[test]
fn a_warm_tenure_whose_pass_lets_in_more_than_the_region_starts_none_ahead_and_its_roll_publishes()
{
    let _pace = super::BlockAChange::held();
    const UNIT_MS: u64 = 170;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    assert!(
        UNITS * UNIT_MS > 2 * reach,
        "the premise: at the stream's block a millisecond the pass lets in more than twice the reach"
    );
    assert_eq!(
        left.started,
        [ExitKind::Roll { publish: true }],
        "the roll runs the tenure's one pass"
    );
    assert_eq!((left.checkpoint_changes, left.resumes), (1, 0));
    assert_eq!(
        left.above_the_cut_at_each_start,
        [2 * reach + 1 - MARGIN],
        "the roll starts the margin ahead of the bound, over the cut the tenure opened with"
    );
}

#[test]
fn a_roll_that_comes_due_over_a_running_pass_waits_for_it_and_takes_its_publication() {
    let _pace = super::BlockAChange::held();
    const UNIT_MS: u64 = 100;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    let waits = super::PUTS.take().map_or(0, |puts| puts.journal_waits);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    assert!(
        UNITS * UNIT_MS > reach && UNITS * UNIT_MS + MARGIN < 2 * reach,
        "the premise: at the stream's block a millisecond the pass lets in more than the reach and fewer \
         than twice the reach"
    );
    assert!(
        left.refused_ahead_of_the_exit == 0 && waits > 0,
        "the premise: the pass outlasts the tenure's blocks, so the roll comes due while it runs and a PUT waits"
    );
    assert_eq!(
        left.started,
        [ExitKind::Roll { publish: false }],
        "the roll takes the publication of the pass it waited for"
    );
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (1, 0),
        "one pass, and none behind it"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        reach - MARGIN - 37 <= at_the_roll && at_the_roll <= reach,
        "the head above the record's cut at the roll's start, {at_the_roll}: the pass starts where its cut \
         lies half the region, {reach} blocks, under the bound, and the roll starts the margin ahead of the \
         bound or above, less the 37 blocks that take no PUT"
    );
}

#[test]
fn a_tenure_whose_measured_pass_lets_in_more_than_the_region_starts_none_ahead_and_its_roll_publishes()
 {
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    super::on_threads(
        [(1, ahead), (SLOW_DEVICE_ROUNDS, own)],
        |(opening_pass_rounds, kind)| {
            let (plan, bytes, volume) = standby_named();
            let fresh = (Role::Fresh, &volume);
            let held = (Cut::Never, false);
            let left = stream_over(
                &plan,
                bytes,
                fresh,
                (0, 1),
                held,
                opening_pass_rounds,
                OFFER,
            );
            assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
            assert_eq!(left.started, [kind], "{opening_pass_rounds}: the roll");
            assert_eq!(
                (left.checkpoint_changes, left.resumes),
                (2, 0),
                "{opening_pass_rounds}: the opening publication and one more"
            );
            let above = [super::delta_blocks(&plan.layout()) - MARGIN];
            if kind == own {
                assert_eq!(left.above_the_cut_at_each_start, above);
            }
            assert_eq!(left.last_published_version.len() as u64, KEYS);
        },
    );
}

/// Every tenure ends with one suffix behind its checkpoint, since each publishes at its open, and every warm tenure from the
/// second on opens as many blocks under its bound as the one before it. Six tenures hold four such starts. A warm tenure that
/// runs no pass at its open publishes once and fails the count of publications.
fn six_tenures_in_a_row(put_us: u64) {
    let (plan, bytes, volume) = standby_named();
    let ahead = ExitKind::Roll { publish: false };
    let (mut under, mut passes) = (Vec::new(), Vec::new());
    let (mut began, mut published) = (0_u64, 0_u64);
    for tenure in 0..6_u64 {
        let role = match tenure {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let paced = (1_000 * tenure, 1);
        let held = (Cut::Never, false);
        let left = stream_over(
            &plan,
            bytes,
            (role, &volume),
            paced,
            held,
            1,
            Offer { put_us, ..OFFER },
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        assert_eq!(left.started, [ahead], "tenure {tenure}: the roll");
        assert_eq!(left.resumes, 0, "tenure {tenure}");
        assert_eq!(left.refused_ahead_of_the_exit, 0, "tenure {tenure}");
        under.push(left.under_the_bound_at_the_open.expect("the log opened"));
        passes.push(left.checkpoint_changes);
        (began, published) = (
            began + left.began,
            published + left.sent - u64::from(left.refused),
        );
    }
    assert_eq!(
        passes, [2; 6],
        "the publications of each tenure: the fresh tenure's opening one and a warm tenure's one at its \
         open, for its capacity, and one ahead of each tenure's bound, for its roll; the tenures opened \
         {under:?} blocks under their bounds"
    );
    assert_eq!(
        under[0], 0,
        "the fresh tenure's capacity stands at its bound"
    );
    for (tenure, &opened) in under.iter().enumerate().skip(1) {
        assert!(
            MARGIN < opened && opened <= 3 * MARGIN,
            "tenure {tenure} opens {opened} blocks under its bound: the margin and twice what a pass lets \
             in, and the stage's pass of one run lets in fewer blocks than the margin"
        );
    }
    assert!(
        began > 6 * KEYS && 100 * published >= 99 * began,
        "the tenures took {began} PUTs and published {published} of them; the rest fell behind \
         the start of a tenure's roll, and 99 in 100 are published"
    );
}

/// The client asks for its next PUT with no time stated between them. The 99 in 100 are of the PUTs that began in the
/// six tenures together, one that was out as its tenure ended among them.
#[test]
fn six_tenures_with_no_pause_between_their_puts_publish_99_puts_in_100() {
    six_tenures_in_a_row(0);
}

/// The stream ends each tenure's second use at its first journal write, and each tenure's distance under its bound
/// is read on the first round behind that write.
#[test]
fn six_tenures_at_300_puts_a_second_publish_99_puts_in_100_and_stand_the_same_blocks_under_their_bounds()
 {
    six_tenures_in_a_row(1_000_000 / 300);
}

#[test]
fn a_pace_that_returns_behind_a_rest_under_the_bound_is_read_in_a_quarter_view_period_and_no_put_is_refused()
 {
    const UNIT_MS: u64 = PACED_UNIT_MS;
    const UNDER: u64 = MARGIN + 3 * UNITS * UNIT_MS / 2;
    super::on_threads([50_000, 500_000], |view_us| {
        let _pace = super::BlockAChange::held();
        let (mut plan, bytes, volume) = standby_named();
        let unit_ns = UNIT_MS * 1_000_000;
        (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
        let (fresh, held) = ((Role::Fresh, &volume), (Cut::Never, false));
        let offer = Offer {
            pass_run: Some(1),
            view_us,
            put_us: 10_000,
            fast_from: UNDER,
            rest_us: 3 * view_us,
            fast_us: 1_000,
            reads: false,
            keys: KEYS,
        };
        let left = stream_over(&plan, bytes, fresh, (0, 1), held, 1, offer);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{view_us}");
        assert_eq!(
            left.started,
            [ExitKind::Roll { publish: false }],
            "{view_us}"
        );
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (2, 0),
            "{view_us}: the opening publication and one ahead of the bound"
        );
        let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
            panic!("{view_us}: one roll starts");
        };
        let lets_in = (UNITS - 1) * UNIT_MS;
        assert!(
            lets_in < at_the_roll && at_the_roll + MARGIN < UNDER,
            "{view_us}: the pass for the bound starts {at_the_roll} blocks and the margin ahead of the bound: \
             behind the rest, and further ahead than the {lets_in} blocks its unit holds let in at a block a \
             millisecond"
        );
        assert_eq!(
            left.refused_ahead_of_the_exit, 0,
            "{view_us}: PUTs refused ahead of the roll: 100 PUTs a second bring the head to {UNDER} blocks \
             under the bound, the stream rests three view periods and returns at a block a millisecond; the \
             running sample divides its blocks by the time since the turn before the first of them, once \
             that time is a quarter view period"
        );
    });
}

/// A quarter of the plan's ceiling.
const CEILING_US: u64 = 15_000_000;

#[test]
fn a_tenure_of_one_change_a_second_outlives_five_ceilings_on_the_checkpoint_of_its_open() {
    let (mut plan, bytes, volume) = standby_named();
    plan.capture.time_ceiling_ns = CEILING_US * 1_000;
    assert_eq!(delta_blocks(&plan.layout()), 4_099);
    roll_tests::reset();
    let (mut named, mut checkpoints) = (volume.shard().checkpoint, 0_u32);
    let (mut upload, mut sent, mut rounds) = (None, 0_u64, 0_u64);
    let mut opened_us = None::<u64>;
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if rounds.is_multiple_of(100) {
            let now = volume.shard().checkpoint;
            if now != named {
                (named, checkpoints) = (now, checkpoints + 1);
            }
        }
        if round.now >= 5 * CEILING_US + 1_000_000 {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        if !matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true)) {
            return;
        }
        let opened = *opened_us.get_or_insert(round.now);
        let client = &mut round.clients[0];
        let due = upload.is_some() || round.now >= opened + sent * 1_000_000;
        if !due || client.state() != SessionState::Active {
            return;
        }
        let named = (key(sent % 16), sent / 16);
        let object = object(sent % 16, sent / 16);
        if let Some(outcome) = put(client, &mut upload, named, &object, round.now).0 {
            assert_eq!(outcome, UploadOutcome::Published, "change {sent}");
            sent += 1;
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, bytes, fresh, (1, Some(LAB)), script);
    assert_eq!(
        exit,
        Exit::Stopped,
        "the tenure serves past its fifth ceiling: {checkpoints} checkpoints behind {sent} changes"
    );
    assert_eq!(
        (checkpoints, roll_tests::starts()),
        (1, 0),
        "the checkpoint of the open and no roll: {sent} changes stand in 1,024 blocks or fewer, a quarter of \
         the region's 4,099"
    );
    assert!(sent >= 70, "{sent} changes in five ceilings");
}

#[test]
fn ten_thousand_turns_with_no_change_run_the_publication_s_projection_at_most_once_a_view_period() {
    const TURNS: u64 = 10_000;
    let (plan, bytes, volume) = standby_named();
    let (mut settled, mut from) = (0_u64, None::<u64>);
    let mut counted = None;
    let script = &mut |round: &mut Round<'_, '_>| {
        if counted.is_some() {
            return;
        }
        let published = volume.shard().checkpoint.is_some();
        settled = if published { settled + 1 } else { 0 };
        if settled == 2_000 {
            ahead_turns();
            from = Some(round.now);
        }
        if settled == 2_000 + TURNS {
            let windows = (round.now - from.expect("the count began")).div_ceil(LAB.view_us);
            counted = Some((ahead_turns(), windows));
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, bytes, fresh, (1, Some(LAB)), script);
    assert_eq!(exit, Exit::Stopped);
    let ((kept, ran, differed), windows) =
        counted.expect("the tenure stood published for the turns");
    assert!(
        kept + ran >= TURNS - 1 && ran <= windows && differed == 0,
        "{kept} turns read the kept projection and {ran} ran it in {windows} view periods; {differed} kept \
         answers differed from a run"
    );
}

fn drawn_changes(unseen: Option<u16>) -> (Exit, (u64, u64, u64)) {
    const KEYS: u64 = 16;
    let (plan, bytes, volume) = standby_named();
    let stepping = Stepping {
        store_us: 10_000,
        ..LAB
    };
    let mut draws = SplitMix64::new(695);
    let (mut upload, mut versions, mut rest) = (None, [0_u64; KEYS as usize], 0_u64);
    let mut drawn = None::<(u64, bool)>;
    let script = &mut |round: &mut Round<'_, '_>| {
        round.write_journal_once();
        let client = &mut round.clients[0];
        while client.take_invalidated().is_some() {}
        if client.state() != SessionState::Active {
            return;
        }
        if upload.is_none() && rest > 0 {
            rest -= 1;
            return;
        }
        let (n, fills) = *drawn.get_or_insert_with(|| (draws.below(KEYS), draws.below(4) > 0));
        let version = versions[n as usize];
        if !fills {
            let _ = client.invalidate(key(n), 0, version);
        } else if put(
            client,
            &mut upload,
            (key(n), version + 1),
            &object(n, version + 1),
            round.now,
        )
        .0
        .is_some()
        {
            versions[n as usize] = version + 1;
        } else {
            return;
        }
        (drawn, rest) = (None, draws.below(64));
    };
    unsee(unseen);
    ahead_turns();
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure_under(&plan, bytes, fresh, (1, Some(stepping)), script);
    unsee(None);
    (exit, ahead_turns())
}

#[test]
fn a_tenure_of_drawn_puts_and_invalidates_under_a_slow_store_keeps_the_projection_a_run_returns_at_every_turn()
 {
    let (exit, (kept, ran, differed)) = drawn_changes(None);
    assert_eq!(
        exit,
        Exit::Rerun(Rerun::Planned),
        "the tenure ends by its roll, behind its passes and its drain"
    );
    assert!(
        kept > 0 && ran > 0 && differed == 0,
        "{kept} turns read the kept projection, {ran} ran it and {differed} kept answers differed from a run"
    );
    let (exit, (_, _, differed)) = drawn_changes(Some(EVERY_INPUT));
    assert_eq!(exit, Exit::Rerun(Rerun::Planned));
    assert!(
        differed > 0,
        "a comparison that reads every input as unchanged keeps an answer that a run changes"
    );
}

const RESIDENTS: u64 = 8;
const INSIDE_ROUNDS: u64 = 3;

#[derive(Debug)]
struct Requested {
    exit: Exit,
    started: (u32, Option<ExitKind>),
    resumed: Option<Resume>,
    named: [Option<(u64, u32)>; 2],
    beside: Option<UploadOutcome>,
    installed: u64,
    read: Vec<(Fetched, bool)>,
}

fn restart_requested(deadline_us: u32, behind_the_pass: bool) -> Requested {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 32_768,
        object_bytes: 4 << 10,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let served = |held: (Role, &Volume), script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let serving = (1, Some(LAB));
        single_reach_served(device, &plan, config.volume_bytes, held, serving, script)
    };
    let named = |volume: &Volume| {
        let checkpoint = volume.shard().checkpoint;
        checkpoint.map(|named| (named.session, named.capture))
    };

    let (mut upload, mut filled) = (None, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if !opened(&volume) {
            return;
        }
        if filled == RESIDENTS {
            if journal_at_rest(round) {
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let resident = (key(filled), 1);
        let client = &mut round.clients[0];
        match put(client, &mut upload, resident, &object(filled, 1), round.now).0 {
            None => {}
            Some(UploadOutcome::Published) => filled += 1,
            Some(other) => panic!("resident {filled} ended {other:?}"),
        }
    };
    assert_eq!(served((Role::Fresh, &volume), script), Exit::Stopped);

    roll_tests::reset();
    REQUESTS.set(Some(Vec::new()));
    let opening = named(&volume);
    let (mut at_the_request, mut beside, mut upload) = (None, None, None);
    let (mut open_rounds, mut cut) = (0_u64, None::<Volume>);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() || round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        if at_the_request.is_none() {
            open_rounds += 1;
            let due = match behind_the_pass {
                true => named(&volume) != opening && journal_at_rest(round),
                false => open_rounds > INSIDE_ROUNDS,
            };
            if !due {
                return;
            }
            let deadline = NonZeroU32::new(deadline_us).expect("a deadline above zero");
            let request = transfer_tests::sealed_by(&volume.shard(), Kind::Restart, 1, deadline);
            REQUESTS.with_borrow_mut(|requests| requests.as_mut().expect("a list").push(request));
            at_the_request = Some(named(&volume));
            return;
        }
        if behind_the_pass {
            return;
        }
        if beside.is_none() {
            let fill = (key(RESIDENTS), 1);
            let client = &mut round.clients[0];
            beside = put(client, &mut upload, fill, &object(RESIDENTS, 1), round.now).0;
        }
        if roll_tests::resumes() > 0 && beside.is_some() && journal_at_rest(round) {
            round.control.cut(7);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let exit = served((Role::Restart, &volume), script);
    REQUESTS.set(None);
    let held = cut.as_ref().unwrap_or(&volume);
    let left = named(held);

    let wanted = RESIDENTS + u64::from(beside == Some(UploadOutcome::Published));
    let (mut fetch, mut read, mut installed) = (None, Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let n = read.len() as u64;
        if n == wanted {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let got = get(&mut round.clients[0], &mut fetch, key(n), round.now);
        read.extend(got.map(|(outcome, bytes)| (outcome, bytes == object(n, 1))));
    };
    assert_eq!(served((Role::Restart, held), script), Exit::Stopped);
    Requested {
        exit,
        started: (roll_tests::starts(), roll_tests::started_kind()),
        resumed: roll_tests::resumed_reason(),
        named: [at_the_request.flatten(), left],
        beside,
        installed,
        read,
    }
}

#[test]
fn a_restart_asked_of_an_nvme_owner_behind_its_publication_runs_no_pass_and_the_next_start_opens_warm()
 {
    let left = restart_requested(u32::MAX, true);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{left:?}");
    assert_eq!(
        (left.started, left.resumed),
        ((1, Some(ExitKind::Restart)), None),
        "{left:?}"
    );
    assert!(
        left.named[0].is_some() && left.named[0] == left.named[1],
        "the record names behind the exit the checkpoint it named at the request: {left:?}"
    );
    assert_eq!(
        left.installed, RESIDENTS,
        "the next start installs the residents of that checkpoint: {left:?}"
    );
    let served = vec![(Fetched::Complete, true); RESIDENTS as usize];
    assert_eq!(left.read, served, "{left:?}");
}

#[test]
fn a_restart_asked_inside_the_pass_at_an_nvme_owner_s_open_ends_planned_behind_that_pass() {
    let left = restart_requested(u32::MAX, false);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{left:?}");
    assert_eq!(
        (left.started, left.resumed),
        ((1, Some(ExitKind::Restart)), None),
        "{left:?}"
    );
    assert_eq!(
        left.beside,
        Some(UploadOutcome::Published),
        "a fill begun behind the request publishes while the request waits for the pass: {left:?}"
    );
    let [Some((predecessor, _)), Some((session, capture))] = left.named else {
        panic!("the record names a checkpoint at the request and behind the exit: {left:?}");
    };
    assert!(
        predecessor < session && capture == 1,
        "the exit leaves over the first publication of its tenure, the pass at the open: {left:?}"
    );
    assert_eq!(left.installed, RESIDENTS + 1, "{left:?}");
    let served = vec![(Fetched::Complete, true); RESIDENTS as usize + 1];
    assert_eq!(left.read, served, "{left:?}");
}

#[test]
fn a_restart_asked_with_more_than_its_deadline_of_a_pass_left_resumes_with_fills_open_and_a_kill_behind_it_starts_warm()
 {
    const DEADLINE_US: u32 = 100;
    let left = restart_requested(DEADLINE_US, false);
    assert_eq!(
        (left.started, left.resumed),
        ((0, None), Some(Resume::Deadline)),
        "the request waits for the pass, starts no exit and resumes at its deadline: {left:?}"
    );
    assert_eq!(
        left.beside,
        Some(UploadOutcome::Published),
        "a fill begun behind the request publishes: {left:?}"
    );
    assert!(
        left.named[0].is_some() && left.named[0] == left.named[1],
        "premise: the kill lands inside the pass, so the record names the predecessor's checkpoint: {left:?}"
    );
    assert_eq!(left.installed, RESIDENTS + 1, "{left:?}");
    let served = vec![(Fetched::Complete, true); RESIDENTS as usize + 1];
    assert_eq!(
        left.read, served,
        "the start behind the kill serves each resident and the fill from that checkpoint and the journals: \
         {left:?}"
    );
}

fn served_behind(
    plan: &Plan,
    bytes: u64,
    volume: &Volume,
    wanted: &BTreeMap<u64, u64>,
) -> (Exit, u64, Vec<(Fetched, Vec<u8>)>) {
    let keys: Vec<u64> = wanted.keys().copied().collect();
    let (mut fetch, mut read, mut installed) = (None, Vec::new(), 0);
    let script = &mut |round: &mut Round<'_, '_>| {
        installed = round.installed;
        let Some(&n) = keys.get(read.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        let client = &mut round.clients[0];
        if client.state() == SessionState::Active {
            read.extend(get(client, &mut fetch, key(n), round.now));
        }
    };
    let at = (Role::Restart, volume);
    let exit = tenure_under(plan, bytes, at, (1, Some(LAB)), script).0;
    (exit, installed, read)
}

#[test]
fn a_planned_end_at_the_journal_s_bound_leaves_each_acknowledged_put_for_the_next_start() {
    super::on_threads(["no standby named", "a standby named"], |name| {
        let (plan, bytes, volume) = match name {
            "no standby named" => no_standby_named(),
            _ => standby_named(),
        };
        let held = (Cut::Never, false);
        let offer = Offer {
            reads: true,
            ..OFFER
        };
        let at = (Role::Fresh, &volume);
        let first = stream_over(&plan, bytes, at, (0, 1), held, 1, offer);
        assert_eq!(first.exit, Exit::Rerun(Rerun::Planned), "{name}");
        let published = &first.last_published_version;
        assert!(
            published.len() > 100 && first.refused > 0,
            "premise: {name}: the stream offered PUTs until the exit refused one: {} keys, {} refused",
            published.len(),
            first.refused
        );
        let members = first.members;
        assert!(
            members + 1 >= published.len() as u64 && members <= published.len() as u64,
            "premise: {name}: at its last round the owner holds {members} objects of the {} keys published, \
             one key at the most evicted ahead of its refused refill",
            published.len()
        );
        let (exit, installed, read) = served_behind(&plan, bytes, &volume, published);
        assert_eq!(exit, Exit::Stopped, "{name}");
        assert_eq!(installed, members, "{name}: the restart loads warm");
        let served = (published.iter().zip(&read))
            .filter(|((n, version), got)| **got == (Fetched::Complete, object(**n, **version)))
            .count();
        let missing = read.iter().filter(|got| got.0 == Fetched::Missing).count();
        assert_eq!(
            (served as u64, served + missing),
            (members, published.len()),
            "{name}: the next start serves as many keys as the first owner held, each at its last published \
             version, and answers every other key missing"
        );
    });
}

struct Asked {
    left: Left,
    resting: bool,
    plan: Plan,
    bytes: u64,
    volume: Volume,
}

fn a_restart_asked_under_a_stream(phase: u64) -> Asked {
    let (plan, bytes, volume) = standby_named();
    assert_eq!(plan.suffix.limits.flush_ns, 2_000_000);
    REQUESTS.set(Some(Vec::new()));
    let (mut open_rounds, mut resting) = (0_u64, None::<bool>);
    let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let mut asking = |round: &mut Round<'_, '_>| {
            let open = round.storage.with_suffix(|log| (log.is_open(), log.idle()));
            if resting.is_none()
                && let Ok((true, idle)) = open
            {
                open_rounds += 1;
                if open_rounds == 3_000 + phase {
                    let record = volume.shard();
                    let request = transfer_tests::sealed(&record, Kind::Restart, 1);
                    REQUESTS.with_borrow_mut(|requests| {
                        requests.as_mut().expect("a list").push(request)
                    });
                    resting = Some(!idle);
                }
            }
            script(round);
        };
        tenure_under(
            &plan,
            bytes,
            (Role::Fresh, &volume),
            (1, Some(LAB)),
            &mut asking,
        )
        .0
    };
    let left = stream_of(KEYS, &volume, (0, 1), (Cut::Never, 1), OFFER, run);
    REQUESTS.set(None);
    Asked {
        left,
        resting: resting.expect("premise: the request was sent"),
        plan,
        bytes,
        volume,
    }
}

#[test]
fn twelve_planned_restarts_under_a_stream_of_puts_leave_each_acknowledged_put_for_the_next_start() {
    let mut resting = 0;
    for phase in (0..12).map(|n| 2 * n) {
        let asked = a_restart_asked_under_a_stream(phase);
        let left = &asked.left;
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "phase {phase}");
        assert_eq!(left.started, [ExitKind::Restart], "phase {phase}");
        let wanted = &left.last_published_version;
        assert!(
            wanted.len() > 100 && left.refused > 0,
            "premise: phase {phase}: the stream offered PUTs until the exit refused one: {} keys, {} refused",
            wanted.len(),
            left.refused
        );
        resting += u32::from(asked.resting);
        let (exit, installed, read) =
            served_behind(&asked.plan, asked.bytes, &asked.volume, wanted);
        assert_eq!(exit, Exit::Stopped, "phase {phase}");
        assert_eq!(
            installed,
            wanted.len() as u64,
            "phase {phase}: the restart loads warm"
        );
        let expected: Vec<(Fetched, Vec<u8>)> = (wanted.iter())
            .map(|(&n, &version)| (Fetched::Complete, object(n, version)))
            .collect();
        assert!(
            read == expected,
            "phase {phase}: a published version is not served"
        );
    }
    assert!(
        resting >= 6,
        "premise: half the requests or more find a record of the stream in a block that is not durable: {resting}"
    );
}

#[test]
fn a_roll_s_next_start_states_the_queue_its_owner_s_driver_keeps_and_the_restart_serves_with_that_queue()
 {
    use super::{LIMITS, QUEUE, STATED};
    let config = Config {
        volume_iops: Some(64_000),
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the rated lab configuration plans");
    assert_eq!((plan.depth(), plan.spdk().queue_depth), (192, 192));
    let rows = [(None, (192, 192), 32), (Some(128), (128, 192), 31)];
    super::on_threads(rows, |(kept, stated, slots)| {
        let _pace = super::BlockAChange::held();
        roll_tests::reset();
        QUEUE.set(kept);
        STATED.set(None);
        REFUSED.set(None);
        LIMITS.set(Some(config.limits));
        let volume = Volume::fresh(&plan, config.volume_bytes);
        designate(&volume.store, Some(d_host()));
        let (mut rounds, mut open, mut room) = (0_u64, false, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            round.write_journal_once();
            rounds += 1;
            room = Some(round.write_room);
            if !open {
                open = rounds % 50 == 0 && super::opened(&volume);
                return;
            }
            for _ in 0..8 {
                let _ = round.storage.probe_append(round.now * 1_000);
            }
        };
        let fresh = (Role::Fresh, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
        assert_eq!(exit, Exit::Rerun(Rerun::Planned), "{kept:?}");
        assert_eq!(REFUSED.get(), None, "{kept:?}: the roll's admission");
        assert_eq!(
            STATED.get(),
            Some(stated),
            "{kept:?}: the queue and the table of the start the admission judged"
        );
        let mut again = None;
        let script = &mut |round: &mut Round<'_, '_>| {
            again = Some(round.write_room);
            round.stop.store(true, Ordering::Relaxed);
        };
        let restart = (Role::Restart, &volume);
        let (exit, _) = tenure(&plan, config.volume_bytes, restart, (1, true), script);
        QUEUE.set(None);
        LIMITS.set(None);
        assert_eq!(exit, Exit::Stopped, "{kept:?}: the restart");
        assert_eq!(
            (room, again),
            (Some(slots), Some(slots)),
            "{kept:?}: the write room of the tenure and of its restart"
        );
    });
}
