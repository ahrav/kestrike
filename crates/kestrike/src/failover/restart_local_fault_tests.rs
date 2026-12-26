//! "HOST-LOSS-KEEPS-VOLUME: a step-2 refusal other than a retained refusal, and the `Local::Unenrolled`
//! or `Local::Altered` refusal of the volume record reread at step 5 or 8, leave `flip` `None`, so a retained
//! volume stays active through host-local faults."
//!
//! The flip is the restart's request to retire its volume, so a flip on a host-local fault would replace a
//! volume that nothing showed lost. The tests run `Restart::run` over the in-memory store and a device double,
//! once for each host-local fault:
//!
//! - at step 2, a local source that returns `Local::Absent`, `Local::Unreadable`, a torn record and a record
//!   bound to another volume or another instance, and a volume record that enrolls no pair, or another pair,
//!   for this host's live attach;
//! - at step 5 and at step 8, a volume record that stopped enrolling the own pair, or enrolls another pair,
//!   by the time the restart rereads it after a Report that lists an unrecorded registrant.
//!
//! Each run must refuse `Check::Local(<that fault>)` with `flip == None`. The controls run the same steps
//! without the fault: a sound local record over the same records reaches the fencing boundary, a retained
//! refusal over the same records requests the flip of the step-1 `(g, owner, E)`, and the same Report with no
//! change to the volume record requests the flip on its observed registrant.
//!
//! A premise is what a run needs to be the case at all (the refusal is the local fault, at the expected
//! step); its assertion says `premise`. The judgment is the property's and says `HOST-LOSS-KEEPS-VOLUME`.
//! Each test records every run first and asserts afterwards, so a failure ends in the test's own result line.

use super::assignment_tests::record as local_record;
use super::evidence::{NotSole, Pair, Registrant};
use super::identity::Exhid;
use super::record::{Binding, LocalRecord};
use super::records::{RecordedPair, ShardRecord, VolumeRecord};
use super::restart::tests::{
    FULL, Stored, bound, own, restart, shard_now, shard_record, standby_pair, store, volume_id,
    volume_record, with_standby,
};
use super::restart::{Check, Device, Driver, Failed, Local, Refused};
use super::retire::Target;
use crate::storage::gate_fixture::{encode_report, foreign};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::{LineagePreempt, SelfPreempt};

/// The `E` the shard record holds before each run.
const ATTEMPTS: u32 = 4;

/// The reservation type every Report of the double shows: type 2, Exclusive Access.
const EXCLUSIVE_ACCESS: u8 = 2;

/// The device double: every command completes with success and is logged by name. A Report shows `entries`
/// under a type-2 reservation.
struct Card {
    log: Vec<&'static str>,
    entries: Vec<Registrant>,
    /// A registrant that joins `entries` when the self preempt ends: another host that registered meanwhile.
    joins_at_preempt: Option<Registrant>,
    /// The Report, counted from 1, after whose bytes the volume record in the store is replaced by the given
    /// record, as another host's write between the Report and the restart's reread would.
    rewrite: Option<(usize, Shared, VolumeRecord)>,
}

impl Card {
    /// A card whose one registrant is the own pair, holding.
    fn new() -> Self {
        Self {
            log: Vec::new(),
            entries: vec![Registrant {
                cntlid: 1,
                pair: own(),
                holder: true,
            }],
            joins_at_preempt: None,
            rewrite: None,
        }
    }
}

impl Device for Card {
    fn start(&mut self) -> Result<(), Driver> {
        self.log.push("start");
        Ok(())
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.log.push("ready");
        Ok(())
    }

    fn set_host_id(&mut self, _exhid: Exhid) -> Result<(), Failed> {
        self.log.push("host");
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.log.push("report");
        let reports = self.log.iter().filter(|&&name| name == "report").count();
        let bytes = encode_report(EXCLUSIVE_ACCESS, &self.entries);
        if let Some((_, writer, record)) = self.rewrite.take_if(|(at, ..)| *at == reports) {
            let mut other = client(&writer);
            let read = other
                .read::<VolumeRecord>(Key::Volume(volume_id()))
                .expect("the double reads the volume record it replaces");
            other
                .replace(&read, record)
                .expect("the double replaces the volume record");
        }
        Ok(bytes)
    }

    fn preempt(&mut self, _preempt: SelfPreempt) -> Result<(), Failed> {
        self.log.push("preempt");
        self.entries.extend(self.joins_at_preempt.take());
        Ok(())
    }

    fn register(&mut self, _own: Pair) -> Result<(), Failed> {
        self.log.push("register");
        Ok(())
    }

    fn preempt_lineage(&mut self, _preempt: LineagePreempt) -> Result<(), Failed> {
        self.log.push("lineage");
        Ok(())
    }
}

/// What one run of the restart left: its refusal, or `None` when it reached the fencing boundary, the device
/// commands it issued, and the shard record afterwards.
#[derive(Debug)]
struct Run {
    name: &'static str,
    refused: Option<Refused>,
    commands: Vec<&'static str>,
    shard: ShardRecord,
}

/// Runs the restart over a store that holds the shard record at `ATTEMPTS` and `volume`, with `local` as the
/// host-local record and `card` as the device.
fn run(
    name: &'static str,
    volume: VolumeRecord,
    local: Result<LocalRecord, Local>,
    mut card: Card,
) -> Run {
    let store = store(shard_record(ATTEMPTS), volume);
    if let Some((_, writer, _)) = card.rewrite.as_mut() {
        *writer = store.clone();
    }
    let refused = restart()
        .run(&mut client(&store), &Stored(local), &mut card)
        .err();
    Run {
        name,
        refused,
        commands: card.log,
        shard: shard_now(&store),
    }
}

/// The `(g, owner, E)` the step-1 read shows.
fn read_target() -> Target {
    Target::of(&shard_record(ATTEMPTS))
}

/// The `(g, owner, E)` the record holds after the restart's own bump.
fn bumped_target() -> Target {
    Target::of(&shard_record(ATTEMPTS + 1))
}

/// A local record that fails its checksum: the sample record's bytes with one bit flipped.
fn torn() -> Local {
    let mut bytes = local_record()
        .encode()
        .expect("the sample local record encodes");
    bytes[200] ^= 1;
    Local::Invalid(
        LocalRecord::decode(&bytes).expect_err("premise: a record with a flipped bit is invalid"),
    )
}

/// The sample record's pair under a binding of the same instance to another volume.
fn another_volume() -> LocalRecord {
    bound(Binding {
        volume: "vol-0fffffffffffffff0".into(),
        ..local_record().binding().clone()
    })
}

/// The sample record's pair under a binding to another instance of the same volume.
fn another_instance() -> LocalRecord {
    bound(Binding {
        instance: "i-0fffffffffffffff0".into(),
        ..local_record().binding().clone()
    })
}

/// The volume record with no pair enrolled for this host's live attach.
fn enrolls_nothing() -> VolumeRecord {
    VolumeRecord {
        pairs: Vec::new(),
        ..volume_record()
    }
}

/// The own host ID under another key: the pair an altered enrollment names.
fn altered_pair() -> Pair {
    Pair {
        key: foreign().key,
        ..own()
    }
}

/// The volume record with another pair enrolled for this host's live attach.
fn enrolls_another() -> VolumeRecord {
    VolumeRecord {
        pairs: vec![RecordedPair {
            pair: altered_pair(),
            ..volume_record().pairs[0]
        }],
        ..volume_record()
    }
}

/// The standby's registration as a Report lists it: registered, not holding.
fn standby_registrant() -> Registrant {
    Registrant {
        cntlid: 2,
        pair: standby_pair(),
        holder: false,
    }
}

/// A session past the record's fence. A volume record drops or changes a recorded pair only under a fence
/// raise, so the two rewrites that remove the own enrollment raise the fence to it.
const RAISED_FENCE: u64 = (1 << 32) | 10;

/// `with_standby` after a fence writer dropped the own pair: this host's live attach enrolls nothing.
fn reread_enrolls_nothing() -> VolumeRecord {
    let held = with_standby();
    VolumeRecord {
        pairs: vec![held.pairs[1]],
        fence: RAISED_FENCE,
        ..held
    }
}

/// `with_standby` after a fence writer enrolled another pair for this host's live attach.
fn reread_enrolls_another() -> VolumeRecord {
    let held = with_standby();
    VolumeRecord {
        pairs: vec![
            RecordedPair {
                pair: altered_pair(),
                ..held.pairs[0]
            },
            held.pairs[1],
        ],
        fence: RAISED_FENCE,
        ..held
    }
}

/// The step at which a Report lists the standby beside the own pair, which the step-1 volume record does not
/// record, so the restart rereads the volume record after that Report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reread {
    /// Report #1 lists the standby: the reread of step 5, before the bump.
    Step5,
    /// The standby registers during the self preempt and Report #2 lists it: the reread of step 8, after the
    /// bump.
    Step8,
}

impl Reread {
    /// The card that sends the restart to this step's reread, with the volume record replaced by `rewrite`
    /// after the Report's bytes when one is given.
    fn card(self, rewrite: Option<VolumeRecord>) -> Card {
        let mut card = Card::new();
        let report = match self {
            Self::Step5 => {
                card.entries.push(standby_registrant());
                1
            }
            Self::Step8 => {
                card.joins_at_preempt = Some(standby_registrant());
                2
            }
        };
        // `run` points the writer at the run's own store.
        card.rewrite = rewrite.map(|record| (report, Shared::new(), record));
        card
    }

    /// The device commands a restart issued when it refuses after this step's Report.
    fn commands(self) -> &'static [&'static str] {
        match self {
            Self::Step5 => &FULL[..4],
            Self::Step8 => &FULL,
        }
    }

    /// The `(g, owner, E)` this step's Report was taken under, which a refusal's flip would name.
    fn tenure(self) -> Target {
        match self {
            Self::Step5 => read_target(),
            Self::Step8 => bumped_target(),
        }
    }
}

/// The control without the fault: over the same shard and volume records, a sound local record passes step 2
/// and the restart reaches the fencing boundary with every device command and its own bump.
#[test]
fn a_sound_local_record_over_the_same_records_reaches_the_fencing_boundary() {
    let sound = run(
        "sound local record",
        volume_record(),
        Ok(local_record()),
        Card::new(),
    );

    assert_eq!(
        sound.refused, None,
        "the restart reaches the fencing boundary: {sound:?}"
    );
    assert_eq!(sound.commands, FULL, "{sound:?}");
    assert_eq!(sound.shard, shard_record(ATTEMPTS + 1), "{sound:?}");
}

/// HOST-LOSS-KEEPS-VOLUME at step 2: an absent, unreadable, torn or misbound local record, and a volume record
/// that enrolls no pair or another pair for this host's live attach, each refuse with that local fault before
/// any device command, with the shard record as it was, no recovery hint and no flip.
#[test]
fn a_step_two_local_fault_refuses_with_no_flip() {
    let sample = || Ok(local_record());
    let torn = torn();
    let faults: Vec<(
        &'static str,
        VolumeRecord,
        Result<LocalRecord, Local>,
        Local,
    )> = vec![
        (
            "local record absent",
            volume_record(),
            Err(Local::Absent),
            Local::Absent,
        ),
        (
            "local record unreadable",
            volume_record(),
            Err(Local::Unreadable),
            Local::Unreadable,
        ),
        ("local record torn", volume_record(), Err(torn), torn),
        (
            "local record bound to another volume",
            volume_record(),
            Ok(another_volume()),
            Local::Binding,
        ),
        (
            "local record bound to another instance",
            volume_record(),
            Ok(another_instance()),
            Local::Binding,
        ),
        (
            "volume record enrolls no pair for the host",
            enrolls_nothing(),
            sample(),
            Local::Unenrolled,
        ),
        (
            "volume record enrolls another pair for the host",
            enrolls_another(),
            sample(),
            Local::Altered,
        ),
    ];
    let runs: Vec<(Local, Run)> = faults
        .into_iter()
        .map(|(name, volume, local, fault)| (fault, run(name, volume, local, Card::new())))
        .collect();

    for (fault, seen) in &runs {
        let refused = seen
            .refused
            .as_ref()
            .unwrap_or_else(|| panic!("premise: the restart refuses with {}: {seen:?}", seen.name));
        assert_eq!(
            refused.check,
            Check::Local(*fault),
            "premise: the refusal is the host-local fault: {seen:?}"
        );
        assert!(
            seen.commands.is_empty(),
            "RecordsBeforeDevice: a step-2 refusal issues no device command: {seen:?}"
        );
        assert_eq!(
            seen.shard,
            shard_record(ATTEMPTS),
            "a step-2 refusal leaves the shard record as it was: {seen:?}"
        );
        assert_eq!(
            refused.flip, None,
            "HOST-LOSS-KEEPS-VOLUME: a step-2 local fault requests no flip: {seen:?}"
        );
        assert_eq!(
            refused.recovery, None,
            "a local refusal carries no recovery hint: {seen:?}"
        );
    }
}

/// The exception the property names: over the same records, a retained refusal at step 2 requests the flip of
/// the `(g, owner, E)` the step-1 read showed, before any device command and with the shard record as it was.
#[test]
fn a_retained_refusal_over_the_same_records_requests_the_flip() {
    let retained = run(
        "local record retained",
        volume_record(),
        Err(Local::Retained),
        Card::new(),
    );

    let refused = retained
        .refused
        .as_ref()
        .unwrap_or_else(|| panic!("premise: the restart refuses: {retained:?}"));
    assert_eq!(
        refused.check,
        Check::Local(Local::Retained),
        "premise: the refusal is the retained refusal: {retained:?}"
    );
    assert!(retained.commands.is_empty(), "{retained:?}");
    assert_eq!(retained.shard, shard_record(ATTEMPTS), "{retained:?}");
    assert_eq!(
        (refused.flip, refused.recovery),
        (Some(read_target()), None),
        "a retained refusal requests the flip of the step-1 (g, owner, E): {retained:?}"
    );
}

/// HOST-LOSS-KEEPS-VOLUME at the reread of step 5 and of step 8: a Report lists a registrant the step-1 volume
/// record does not record, and the volume record the restart rereads after it no longer enrolls the own pair,
/// or enrolls another pair, for this host's live attach. The restart refuses `Local::Unenrolled` or
/// `Local::Altered` with no flip and no recovery hint and issues no device command after that Report.
#[test]
fn an_unenrolled_or_altered_reread_at_step_five_or_eight_refuses_with_no_flip() {
    let mut runs = Vec::new();
    for step in [Reread::Step5, Reread::Step8] {
        for (name, rewrite, fault) in [
            (
                "reread enrolls no pair for the host",
                reread_enrolls_nothing(),
                Local::Unenrolled,
            ),
            (
                "reread enrolls another pair for the host",
                reread_enrolls_another(),
                Local::Altered,
            ),
        ] {
            let seen = run(
                name,
                volume_record(),
                Ok(local_record()),
                step.card(Some(rewrite)),
            );
            runs.push((step, fault, seen));
        }
    }

    for (step, fault, seen) in &runs {
        let refused = seen
            .refused
            .as_ref()
            .unwrap_or_else(|| panic!("premise: the restart refuses at {step:?}: {seen:?}"));
        assert_eq!(
            refused.check,
            Check::Local(*fault),
            "premise: the reread at {step:?} refuses the host-local fault: {seen:?}"
        );
        assert_eq!(
            seen.commands,
            step.commands(),
            "premise: the refusal follows the Report of {step:?}, with no later device command: {seen:?}"
        );
        assert_eq!(
            Target::of(&seen.shard),
            step.tenure(),
            "premise: the shard record holds the tenure of {step:?}: {seen:?}"
        );
        assert_eq!(
            refused.flip, None,
            "HOST-LOSS-KEEPS-VOLUME: an unenrolled or altered reread at {step:?} requests no flip: {seen:?}"
        );
        assert_eq!(
            refused.recovery, None,
            "a local refusal carries no recovery hint: {seen:?}"
        );
    }
}

/// The controls of the reread without the fault. With the volume record unchanged, the unrecorded registrant
/// the Report lists is observed evidence, and the refusal requests the flip of the tenure the Report was taken
/// under: the flip the unenrolled and altered rereads must not request. With the reread enrolling the standby
/// and keeping the own pair, the restart reaches the fencing boundary.
#[test]
fn the_same_report_without_the_local_fault_flips_or_reaches_the_fencing_boundary() {
    let mut observed = Vec::new();
    let mut enrolled = Vec::new();
    for step in [Reread::Step5, Reread::Step8] {
        observed.push((
            step,
            run(
                "volume record unchanged",
                volume_record(),
                Ok(local_record()),
                step.card(None),
            ),
        ));
        enrolled.push((
            step,
            run(
                "reread enrolls the standby beside the own pair",
                volume_record(),
                Ok(local_record()),
                step.card(Some(with_standby())),
            ),
        ));
    }

    for (step, seen) in &observed {
        let refused = seen
            .refused
            .as_ref()
            .unwrap_or_else(|| panic!("the restart refuses at {step:?}: {seen:?}"));
        let check = match step {
            Reread::Step5 => Check::NotHolding(NotSole::ForeignRegistrant),
            Reread::Step8 => Check::NotSole(NotSole::ForeignRegistrant),
        };
        assert_eq!(refused.check, check, "{step:?}: {seen:?}");
        assert_eq!(seen.commands, step.commands(), "{step:?}: {seen:?}");
        assert_eq!(
            (refused.flip, refused.recovery),
            (Some(step.tenure()), None),
            "an observed unrecorded registrant requests the flip of the Report's tenure at {step:?}: {seen:?}"
        );
    }
    for (step, seen) in &enrolled {
        assert_eq!(
            seen.refused, None,
            "a reread that keeps the own enrollment reaches the fencing boundary at {step:?}: {seen:?}"
        );
        assert_eq!(seen.commands, FULL, "{step:?}: {seen:?}");
        assert_eq!(seen.shard, shard_record(ATTEMPTS + 1), "{step:?}: {seen:?}");
    }
}

#[test]
fn the_owner_clock_word_touches_neither_the_device_double_nor_the_store_double() {
    use crate::storage::portable::{Reading, Trust};
    use crate::storage::{ClockContract, ClockScale};
    let card = Card::new();
    let shared = crate::storage::store::sim::Shared::new();
    let asked = shared.0.borrow().asked();
    let contract = ClockContract {
        scale: ClockScale::UtcSmeared,
        max_uncertainty_ns: 10_000_000,
        rate_error_ppb: 200_000,
        provenance: 1,
    };
    let reading = Reading {
        earliest: 1_000,
        latest: 2_000,
        trust: Trust::Trusted,
    };
    let (status, line) =
        crate::storage::portable::owner_clock::line(&contract, Some(500), &reading, None);
    assert_eq!(status, 0, "{line}");
    assert!(line.contains("trust=trusted reason=none"), "{line}");
    assert!(
        card.log.is_empty(),
        "the word issued a device command: {:?}",
        card.log
    );
    assert_eq!(
        shared.0.borrow().asked(),
        asked,
        "the word sent a store request"
    );
}
