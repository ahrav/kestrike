//! Kani proof of the loss decision [`decide`](super::loss::decide) and of the replacement receipt's successor rule,
//! [`Receipt::succeeds`](super::loss::Receipt::succeeds), which the store client checks before every replacement of an
//! existing receipt ([`Client::replace`] and [`Client::replace_all`] return `Successor` before any request).
//! On receipt creation, the client checks admission, namespace, and encoding. A proof of
//! [`unfenced`](super::loss::unfenced) covers the exit of an unserved `Shared` record whose owner reads lost. A proof
//! of [`single_reach`](super::loss::single_reach) covers the decision for a record that one host reaches, with the
//! two forms of evidence that decision takes, `Evidence::opened` and `Evidence::instance`. A separate proof covers
//! the two judgments of the shard a volume record names, `belongs` and `nameable` of
//! [`reconcile`](super::reconcile), which the retirement, the spare naming and the flip make before they write.
//!
//! [`Client::replace`]: crate::storage::store::Client::replace
//! [`Client::replace_all`]: crate::storage::store::Client::replace_all
//!
//! - HOST-LOSS-KEEPS-VOLUME and LOSS-NEEDS-EVIDENCE: `decide` provisions only for `Lost` evidence about the shard
//!   record's own active volume while no other volume of the AZ is impaired or lost, and every other evidence
//!   retains the volume.
//! - CORRELATED-HOLD: a loss beside one or more impaired or lost volumes holds, and a loss at a generation of
//!   `2^32 - 2` or above holds with no replacement, since no session activates the next one.
//! - UNFENCED-EXIT, the decision alone: `unfenced` names a replacement only for a record of `Shared` reach with no
//!   standby, checkpoint, cut or ancestry whose owner reads `Lost`. For that record it provisions the next
//!   generation under no hold, holds with that replacement under the caller's hold, and holds with no replacement
//!   at a generation of `2^32 - 2` or above. Every other record and every other reading of the owner retains the
//!   volume.
//! - Single-reach evidence and its decision: a record of `Shared` reach gives no
//!   [`Evidence`](super::loss::Evidence). For a record of `Instance` or `Attached` reach, `Evidence::opened` answers
//!   exactly when the loop reads the owner live and the entry its host reports as owner for the record's shard and
//!   active volume carries the tenure `(g, 2E)` of the record's `(g, owner, E)` with `E` above 0, parked refused
//!   with no serving state and no readiness over another device, or over a blank device under a committed label,
//!   and, under a committed label, has been parked for the dwell. `Evidence::instance` answers exactly when the
//!   record's instance has terminated: the one its binding names or, with no binding at `E = 0`, the one that the
//!   active volume's whole history, one attach by the owner, names. On `Attached` reach the first form also needs
//!   `error_views` of `Some(0)` or the volume's failed run, and the second needs the failed run: a complete
//!   judgement whose streak and error views both reach `loss_run(loss_ticks)`. Evidence of either form carries the
//!   record's `JudgedTenure`, and `single_reach` names a replacement only for a record of `Instance` or `Attached`
//!   reach that still holds the judged generation, owner, attempt, label reading, active volume and shard. For
//!   that record it provisions the next generation, holds with that replacement where the failed run stood beside
//!   another impaired or lost volume, and holds with no replacement at a generation of `2^32 - 2` or above. Every
//!   other record retains the volume.
//! - Receipt progression: a receipt keeps its namespace and shard and never lowers its generation; within one
//!   generation it keeps its layout, never lowers its attempt and never clears its release mark; within one attempt
//!   it never moves its phase backward and keeps a recorded volume. A higher attempt of the same generation may open
//!   without the previous attempt's volume and later record another.
//! - JUDGED-TENURE: within one generation, a prior `judged` requires a next `judged` with the same `owner` and equal or
//!   higher `attempts`.
//! - Authorized hold release: within one generation the hold clears exactly in the write that first marks the
//!   receipt released.
//! - RETIRE-UNDER-NAMED-SHARD and NAME-UNDER-NAMED-SHARD, the judgment alone: `belongs` admits exactly a volume
//!   record that names the shard the step was given, and refuses `ForeignVolume` for one that names another shard
//!   and for one that names none; `nameable` refuses `ForeignVolume` exactly for a record that names another shard,
//!   and admits one that names the shard or none. The proof covers one call of each over any named shard, any given
//!   shard and any volume state. Where each step makes the call, before which write and after which refusal, is
//!   outside it. A second harness plants four misreadings of the named shard and shows that each answers some
//!   record otherwise than the rule.
//!
//! Bounds of the proofs of `decide` and `succeeds`: both functions are loop-free, and the harness's only loops run a
//! constant count: the volume name check builds its 16-byte lane word in 16 iterations, and the shard record
//! generator fills `MAX_CHAIN` suffixes. Each of the two proofs covers one call at Kani's default unwinding. The
//! shard record
//! is any value of every field (`super::symbolic_kani`), the evidence names the active volume or another with any
//! health, `others` is any `usize`, and each receipt's namespace, shard, generation, attempt, layout, phase and flags
//! take every value their types admit, receipts the decoder refuses included. Volume names enter both functions only
//! through equality and are drawn from three distinct names. Two premises stay outside both proofs: `others` is the
//! caller's count of the other impaired or lost volumes of the AZ, and the release mark is written only by
//! `Reconciler::release_hold`, whose `OperatorRelease` argument only test builds construct.
//!
//! Bounds of the proof of `unfenced`: the function is loop-free, and the proof covers one call at Kani's default
//! unwinding over a shard record of the same generator, each of the four readings of the owner and either value
//! of the hold. The owner's reading and the hold are the caller's, premises this proof takes as given.
//!
//! Bounds of the single-reach proof: one call each of `Evidence::opened` and `Evidence::instance` over one survey
//! row and, where either gave evidence, one call of `single_reach` over a second record, at Kani's default
//! unwinding. The row holds a shard record of the same generator with any label or none and with its attempt or 0.
//! That generator narrows two inputs this proof reads: it draws each volume name from three distinct names, and a
//! binding, where the record holds one, names one fixed instance. The two forms and the decision read a volume
//! name and an instance only through equality. Beside the record the row holds one entry, of the owner's host or
//! another, for the record's shard or another and for the record's volume or any of the three names, with one of
//! two roles, the record's tenure, another or none, the metadata of any `MetadataOutcome` or none, any of three
//! phases, a serving state or none, a readiness or none and either of two ends or none; one attach or ended event
//! of the owner's host or another at any sequence number, naming the fixed instance, one other instance or none;
//! one terminated instance of those two; any reading of the owner or none, any parked time and dwell, any
//! judgement, any count of error views or none, and any loss tick count. The loops of the two forms run over that
//! one entry, one event and one terminated instance. The second record takes each of its generation, owner,
//! attempt, reach, label, active volume and shard from the first or draws it anew, a volume from the same three
//! names, and the evidence that judges it is of either form where both gave one.
//!
//! Bounds of the two harnesses of `belongs` and `nameable`: both judgments are loop-free and read the shard a
//! record names and no other field, so no volume name reaches either. The proof makes one call of each judgment,
//! and the planted harness makes six, three of `belongs` and three of `nameable`, all at Kani's default unwinding.

#[cfg(kani)]
mod verification {
    use super::super::loss::{
        Cause, Decision, Evidence, FenceMark, Health, JudgedTenure, Phase, Receipt, Request, Rows,
        decide, single_reach, unfenced,
    };
    use super::super::reconcile::{ReconcileError, belongs, nameable};
    use super::super::records::{
        AttachmentEvent, CreationSource, EventKind, Host, Label, LabelState, Layout, Lineage,
        Reach, Record, ShardRecord, SuccessorRule, VolumeRecord, VolumeState,
    };
    use super::super::report::{
        Ended, Metadata, Phase as OwnerPhase, RecordedRole, VolumeEntry, held_tenure,
    };
    use super::super::retire::Target;
    use super::super::serving;
    use super::super::symbolic_kani::values::{
        binding_of_either_instance, generation, host, namespace, reach, shard, shard_record, volume,
    };
    use super::super::zone_loop::evidence::{HostEvidence, VolumeJudgement};
    use super::super::zone_loop::observe::ShardRecords;
    use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
    use crate::storage::{FormatId, GateRefusal, GateStep, LoadRefusal, MetadataOutcome, Slot};

    fn health() -> Health {
        let health = match kani::any::<u8>() % 3 {
            0 => Health::Available,
            1 => Health::Impaired,
            _ => Health::Lost,
        };
        // A new variant fails to compile here; the selector above then needs an arm for it.
        match health {
            Health::Available | Health::Impaired | Health::Lost => health,
        }
    }

    /// Over one call with any shard record, any evidence and any count of other impaired or lost volumes: `decide`
    /// returns `Provision` of the next generation exactly for `Lost` evidence about the active volume with no other
    /// volume impaired or lost and a next generation below `2^32 - 1`, `Hold` with that replacement beside another
    /// impaired or lost volume, `Hold(None)` for a loss at the last generation, and `Retain` for every other
    /// evidence. Bounds: one loop-free call of `decide` at the default unwinding.
    #[kani::proof]
    fn a_replacement_follows_only_the_active_volume_s_own_loss_and_holds_beside_another() {
        let record = shard_record();
        let evidence = (if kani::any() { record.active } else { volume() }, health());
        let others: usize = kani::any();
        let decision = decide(&record, evidence, others);
        let own_loss = evidence.0 == record.active && evidence.1 == Health::Lost;
        let shared = record.reach == Reach::Shared;
        let next = record.generation.get() + 1;
        let reference = if !own_loss || !shared {
            Decision::Retain
        } else if next >= u64::from(u32::MAX) {
            Decision::Hold(None)
        } else {
            let replacement = Request {
                namespace: record.namespace,
                shard: record.shard,
                generation: ShardGeneration::new(next).unwrap(),
            };
            if others == 0 {
                Decision::Provision(replacement)
            } else {
                Decision::Hold(Some(replacement))
            }
        };
        assert_eq!(decision, reference);
        kani::cover!(decision == Decision::Retain && shared && evidence.1 == Health::Lost);
        kani::cover!(decision == Decision::Retain && shared && evidence.0 == record.active);
        kani::cover!(decision == Decision::Retain && own_loss && others == 0 && !shared);
        kani::cover!(matches!(decision, Decision::Provision(_)));
        kani::cover!(matches!(decision, Decision::Hold(Some(_))));
        kani::cover!(decision == Decision::Hold(None));
        if let Decision::Provision(request) = decision {
            // "only loss of the active volume, alone in its AZ, provisions a replacement"
            assert!(evidence == (record.active, Health::Lost) && others == 0);
            assert!(record.reach == Reach::Shared);
            assert_eq!(request.generation.get(), record.generation.get() + 1);
            assert!(request.generation.get() < u64::from(u32::MAX));
        }
    }

    fn gate_refusal() -> GateRefusal {
        let step = match kani::any::<u8>() % 3 {
            0 => GateStep::Register,
            1 => GateStep::Acquire,
            _ => GateStep::Report,
        };
        match step {
            GateStep::Register | GateStep::Acquire | GateStep::Report => {}
        }
        let refusal = match kani::any::<u8>() % 9 {
            0 => GateRefusal::Unsupported,
            1 => GateRefusal::CommandFailed(step),
            2 => GateRefusal::AuthorityLost,
            3 => GateRefusal::ReportUnreadable,
            4 => GateRefusal::ReservationType,
            5 => GateRefusal::ForeignHolder,
            6 => GateRefusal::ForeignRegistrant,
            7 => GateRefusal::DuplicateOwnRecord,
            _ => GateRefusal::NotHolder,
        };
        match refusal {
            GateRefusal::Unsupported
            | GateRefusal::CommandFailed(_)
            | GateRefusal::AuthorityLost
            | GateRefusal::ReportUnreadable
            | GateRefusal::ReservationType
            | GateRefusal::ForeignHolder
            | GateRefusal::ForeignRegistrant
            | GateRefusal::DuplicateOwnRecord
            | GateRefusal::NotHolder => refusal,
        }
    }

    fn load_refusal() -> LoadRefusal {
        let refusal = match kani::any::<u8>() % 12 {
            0 => LoadRefusal::Limits,
            1 => LoadRefusal::Memory,
            2 => LoadRefusal::Bounds,
            3 => LoadRefusal::Key,
            4 => LoadRefusal::Slot,
            5 => LoadRefusal::Overlap,
            6 => LoadRefusal::Units,
            7 => LoadRefusal::Entries,
            8 => LoadRefusal::StaleWrite,
            9 => LoadRefusal::Unreadable,
            10 => LoadRefusal::Unrestorable,
            _ => LoadRefusal::OtherEncoding,
        };
        match refusal {
            LoadRefusal::Limits
            | LoadRefusal::Memory
            | LoadRefusal::Bounds
            | LoadRefusal::Key
            | LoadRefusal::Slot
            | LoadRefusal::Overlap
            | LoadRefusal::Units
            | LoadRefusal::Entries
            | LoadRefusal::StaleWrite
            | LoadRefusal::Unreadable
            | LoadRefusal::Unrestorable
            | LoadRefusal::OtherEncoding => refusal,
        }
    }

    fn outcome() -> MetadataOutcome {
        let slot = if kani::any() { Slot::A } else { Slot::B };
        let version: u16 = kani::any();
        let outcome = match kani::any::<u8>() % 17 {
            0 => MetadataOutcome::Bootstrapping,
            1 => MetadataOutcome::Unformatted,
            2 => MetadataOutcome::Open,
            3 => MetadataOutcome::SlotUnreadable { slot },
            4 => MetadataOutcome::Unsupported { slot, version },
            5 => MetadataOutcome::FormatMismatch,
            6 => MetadataOutcome::TiedRoots,
            7 => MetadataOutcome::StaleSession,
            8 => MetadataOutcome::Unfenced(gate_refusal()),
            9 => MetadataOutcome::EntropyUnavailable,
            10 => MetadataOutcome::MetadataFailed,
            11 => MetadataOutcome::Collided,
            12 => MetadataOutcome::ForeignFormat { slot, version },
            13 => MetadataOutcome::Unloadable(load_refusal()),
            14 => MetadataOutcome::OtherDevice,
            15 => MetadataOutcome::RecordBehind,
            _ => MetadataOutcome::BlankDevice,
        };
        match outcome {
            MetadataOutcome::Bootstrapping
            | MetadataOutcome::Unformatted
            | MetadataOutcome::Open
            | MetadataOutcome::SlotUnreadable { .. }
            | MetadataOutcome::Unsupported { .. }
            | MetadataOutcome::FormatMismatch
            | MetadataOutcome::TiedRoots
            | MetadataOutcome::StaleSession
            | MetadataOutcome::RecordBehind
            | MetadataOutcome::Unfenced(_)
            | MetadataOutcome::EntropyUnavailable
            | MetadataOutcome::MetadataFailed
            | MetadataOutcome::Collided
            | MetadataOutcome::ForeignFormat { .. }
            | MetadataOutcome::Unloadable(_)
            | MetadataOutcome::OtherDevice
            | MetadataOutcome::BlankDevice => outcome,
        }
    }

    fn judged() -> VolumeJudgement {
        VolumeJudgement {
            health: if kani::any() { Some(health()) } else { None },
            others: kani::any(),
            complete: kani::any(),
            streak: kani::any(),
            confirmed: kani::any(),
        }
    }

    fn label() -> Option<Label> {
        kani::any::<bool>().then(|| Label {
            state: if kani::any() {
                LabelState::Committed
            } else {
                LabelState::Pending
            },
            id: FormatId(kani::any()),
        })
    }

    fn verdict() -> Option<HostEvidence> {
        let verdict = match kani::any::<u8>() % 4 {
            0 => HostEvidence::Live,
            1 => HostEvidence::Lost,
            2 => HostEvidence::Conflict,
            _ => HostEvidence::Unknown,
        };
        match verdict {
            HostEvidence::Live
            | HostEvidence::Lost
            | HostEvidence::Conflict
            | HostEvidence::Unknown => kani::any::<bool>().then_some(verdict),
        }
    }

    fn entry(record: &ShardRecord) -> (Host, VolumeEntry) {
        let own = held_tenure(Target::of(record)).filter(|_| kani::any());
        let other = ActivatedEpoch::new(kani::any()).map(|epoch| (generation(), epoch));
        let entry = VolumeEntry {
            role: if kani::any() {
                Some(RecordedRole::Owner)
            } else {
                Some(RecordedRole::Standby)
            },
            tenure: own.or(other.filter(|_| kani::any())),
            metadata: kani::any::<bool>().then(|| Metadata::from(&outcome())),
            phase: Some(match kani::any::<u8>() % 3 {
                0 => OwnerPhase::Parked,
                1 => OwnerPhase::Held,
                _ => OwnerPhase::Serving,
            }),
            serving: kani::any::<bool>().then_some(serving::State::Serving),
            readiness: kani::any::<bool>().then_some(crate::storage::Readiness::ALL_STATES[0]),
            ended: match kani::any::<u8>() % 3 {
                0 => Some(Ended::Refused),
                1 => Some(Ended::Retire),
                _ => None,
            },
            ..VolumeEntry::unobserved(
                if kani::any() { record.active } else { volume() },
                if kani::any() { record.shard } else { shard() },
            )
        };
        let host = if kani::any() { record.owner } else { host() };
        (host, entry)
    }

    fn records(record: &ShardRecord) -> ShardRecords {
        let layout = Layout {
            units: 0,
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let event = AttachmentEvent {
            seq: kani::any(),
            kind: if kani::any() {
                EventKind::Attach
            } else {
                EventKind::Ended
            },
            host: if kani::any() { record.owner } else { host() },
            era: kani::any(),
            instance: kani::any::<bool>().then(|| binding_of_either_instance().instance),
        };
        ShardRecords {
            receipt_version: None,
            record: *record,
            active: VolumeRecord {
                volume: record.active,
                state: VolumeState::Active,
                source: CreationSource::Provisioned,
                lineage: Lineage::None,
                modification: None,
                layout,
                next: 1,
                forced: false,
                fence: 0,
                pairs: Vec::new(),
                events: vec![event],
                shard: None,
            },
            spare: None,
            receipt: None,
            replacement: None,
            page_zero: None,
            entries: vec![entry(record)],
            held: kani::any(),
            unsent: kani::any(),
            unformatted: kani::any(),
            judgement: judged(),
        }
    }

    /// The survey row holds one entry and one attach event, each any value of the fields the forms read, and one
    /// terminated instance of the two that the bindings are drawn from. The reference restates both forms, the dwell,
    /// the failed volume's run and the hold over the row's fields.
    #[kani::proof]
    fn a_single_reach_generation_follows_only_its_two_evidence_forms() {
        let drawn = shard_record();
        let record = ShardRecord {
            label: label(),
            attempts: if kani::any() { drawn.attempts } else { 0 },
            ..drawn
        };
        let held = records(&record);
        let ended = binding_of_either_instance().instance;
        let rows = Rows {
            records: &held,
            owner: verdict(),
            parked_us: kani::any(),
            dwell_us: kani::any(),
            terminated: &[ended],
            error_views: kani::any::<bool>().then(kani::any),
            loss_ticks: kani::any(),
        };
        let (opened, instance) = (Evidence::opened(&rows), Evidence::instance(&rows));

        let (host, own) = &held.entries[0];
        let event = &held.active.events[0];
        let committed = matches!(record.label, Some(label) if label.state == LabelState::Committed);
        let views = rows.error_views.unwrap_or(0);
        let run = held.judgement.streak >= rows.loss_ticks
            && views >= rows.loss_ticks
            && held.judgement.streak >= 2
            && views >= 2;
        let failed = record.reach == Reach::Attached && held.judgement.complete && run;
        let at_tenure = own.tenure.is_some_and(|(generation, epoch)| {
            record.attempts > 0
                && generation == record.generation
                && u64::from(epoch.get()) == 2 * u64::from(record.attempts)
        });
        let refused = own.phase == Some(OwnerPhase::Parked) && own.ended == Some(Ended::Refused);
        let device = own.metadata == Some(Metadata::OtherDevice)
            || (committed && own.metadata == Some(Metadata::BlankDevice));
        let stopped = own.serving.is_none() && own.readiness.is_none();
        let of_owner = *host == record.owner && own.role == Some(RecordedRole::Owner);
        let of_shard = own.volume == record.active && own.shard == record.shard;
        let unfailed = rows.error_views.is_some() && views == 0;
        let judged = record.reach == Reach::Instance
            || (record.reach == Reach::Attached && (unfailed || failed));
        let parked = judged
            && of_owner
            && of_shard
            && at_tenure
            && refused
            && device
            && stopped
            && rows.owner == Some(HostEvidence::Live)
            && (!committed || rows.parked_us >= rows.dwell_us);
        assert_eq!(opened.is_some(), parked);

        let bound = match record.binding {
            Some(binding) => Some(binding.instance),
            None if record.attempts == 0
                && event.seq == 0
                && event.kind == EventKind::Attach
                && event.host == record.owner =>
            {
                event.instance
            }
            None => None,
        };
        let gone = bound == Some(ended)
            && (record.reach == Reach::Instance || (record.reach == Reach::Attached && failed));
        assert_eq!(instance.is_some(), gone);

        kani::cover!(opened.is_some() && record.reach == Reach::Instance && committed);
        kani::cover!(opened.is_some() && record.reach == Reach::Attached && !committed);
        kani::cover!(opened.is_none() && own.metadata == Some(Metadata::SlotUnreadable));
        kani::cover!(opened.is_none() && committed && rows.parked_us < rows.dwell_us);
        kani::cover!(instance.is_some() && record.reach == Reach::Instance);
        kani::cover!(instance.is_some() && record.attempts == 0 && record.binding.is_none());
        kani::cover!(instance.is_some() && record.reach == Reach::Attached);
        kani::cover!(instance.is_none() && bound == Some(ended) && record.reach == Reach::Attached);
        kani::cover!(opened.is_none() && instance.is_none() && failed);
        kani::cover!(opened.is_some() && failed);
        kani::cover!(opened.is_none() && views == 1 && record.reach == Reach::Attached);

        let either = if kani::any() {
            opened.or(instance)
        } else {
            instance.or(opened)
        };
        let Some(evidence) = either else {
            return;
        };
        let mark = JudgedTenure {
            owner: record.owner,
            attempts: record.attempts,
            committed,
        };
        assert_eq!(evidence.mark(), mark);
        let now = ShardRecord {
            generation: if kani::any() {
                record.generation
            } else {
                generation()
            },
            owner: if kani::any() {
                record.owner
            } else {
                self::host()
            },
            attempts: if kani::any() {
                record.attempts
            } else {
                kani::any()
            },
            reach: if kani::any() { record.reach } else { reach() },
            label: if kani::any() { record.label } else { label() },
            active: if kani::any() { record.active } else { volume() },
            shard: if kani::any() { record.shard } else { shard() },
            ..record
        };
        let recommitted = matches!(now.label, Some(label) if label.state == LabelState::Committed);
        let moved = now.generation != record.generation
            || now.owner != record.owner
            || recommitted != committed
            || now.active != record.active
            || now.shard != record.shard;
        let stands = !moved && now.attempts == record.attempts && now.reach != Reach::Shared;
        let next = now.generation.get() + 1;
        let alone = !failed || held.judgement.others == 0;
        let reference = if !stands {
            Decision::Retain
        } else if next >= u64::from(u32::MAX) {
            Decision::Hold(None)
        } else {
            let request = Request {
                namespace: now.namespace,
                shard: now.shard,
                generation: ShardGeneration::new(next).unwrap(),
            };
            if alone {
                Decision::Provision(request)
            } else {
                Decision::Hold(Some(request))
            }
        };
        let decision = single_reach(&now, &evidence);
        assert_eq!(decision, reference);
        kani::cover!(matches!(decision, Decision::Provision(_)) && failed);
        kani::cover!(matches!(decision, Decision::Provision(_)) && !failed);
        kani::cover!(matches!(decision, Decision::Hold(Some(_))));
        kani::cover!(decision == Decision::Hold(None));
        let raised = record.attempts > 0 && now.attempts != record.attempts;
        kani::cover!(decision == Decision::Retain && !moved && raised && now.reach == record.reach);
        let shared = now.reach == Reach::Shared && now.attempts == record.attempts;
        kani::cover!(decision == Decision::Retain && !moved && shared);
        kani::cover!(decision == Decision::Retain && recommitted != committed);
    }

    #[kani::proof]
    fn an_exit_follows_only_a_lost_owner_of_an_unserved_shared_record() {
        let record = shard_record();
        let owner = match kani::any::<u8>() % 4 {
            0 => HostEvidence::Live,
            1 => HostEvidence::Lost,
            2 => HostEvidence::Conflict,
            _ => HostEvidence::Unknown,
        };
        let hold: bool = kani::any();
        let decision = unfenced(&record, owner, hold);
        let unserved = record.reach == Reach::Shared
            && record.checkpoint.is_none()
            && record.cut == 0
            && record.ancestry.as_slice().is_empty();
        let next = record.generation.get() + 1;
        let reference = if owner != HostEvidence::Lost || !unserved || record.standby.is_some() {
            Decision::Retain
        } else if next >= u64::from(u32::MAX) {
            Decision::Hold(None)
        } else {
            let replacement = Request {
                namespace: record.namespace,
                shard: record.shard,
                generation: ShardGeneration::new(next).unwrap(),
            };
            if hold {
                Decision::Hold(Some(replacement))
            } else {
                Decision::Provision(replacement)
            }
        };
        assert_eq!(decision, reference);
        kani::cover!(decision == Decision::Retain && unserved && owner == HostEvidence::Unknown);
        kani::cover!(
            decision == Decision::Retain && owner == HostEvidence::Lost && record.cut != 0
        );
        kani::cover!(
            decision == Decision::Retain
                && unserved
                && owner == HostEvidence::Lost
                && record.standby.is_some()
        );
        kani::cover!(matches!(decision, Decision::Provision(_)));
        kani::cover!(matches!(decision, Decision::Hold(Some(_))));
        kani::cover!(decision == Decision::Hold(None));
        if decision != Decision::Retain {
            assert!(
                owner == HostEvidence::Lost
                    && record.checkpoint.is_none()
                    && record.standby.is_none()
            );
        }
    }

    fn receipt() -> Receipt {
        let phase = match kani::any::<u8>() % 3 {
            0 => Phase::Open,
            1 => Phase::Issued,
            _ => Phase::Created(volume()),
        };
        Receipt {
            request: Request {
                namespace: namespace(),
                shard: shard(),
                generation: generation(),
            },
            layout: Layout {
                units: kani::any(),
                slots: kani::any(),
                slot_units: kani::any(),
                entries: kani::any(),
            },
            attempt: kani::any(),
            phase,
            held: kani::any(),
            released: kani::any(),
            fence: kani::any::<bool>().then(|| FenceMark {
                volume: volume(),
                streak: kani::any(),
                origin_us: kani::any(),
            }),
            judged: kani::any::<bool>().then(|| JudgedTenure {
                owner: host(),
                attempts: kani::any(),
                committed: kani::any(),
            }),
            cause: match kani::any::<bool>() {
                false => Cause::Loss,
                true => Cause::OwnerLostUnfenced {
                    owner: host(),
                    attempts: kani::any(),
                    run: kani::any(),
                },
            },
        }
    }

    fn run_of(cause: Cause) -> u32 {
        match cause {
            Cause::Loss => 0,
            Cause::OwnerLostUnfenced { run, .. } => run,
        }
    }

    /// The successor rule of a replacement receipt, restated: the refusal of `next` over `prior`, or `Ok`.
    fn reference_succeeds(next: &Receipt, prior: &Receipt) -> Result<(), SuccessorRule> {
        let (later, earlier) = (&next.request, &prior.request);
        if later.namespace != earlier.namespace || later.shard != earlier.shard {
            return Err(SuccessorRule::Identity);
        }
        let mark_valid = match (next.fence, next.phase) {
            (None, _) => true,
            (Some(mark), Phase::Created(made)) => mark.volume != made,
            (Some(_), Phase::Open | Phase::Issued) => false,
        };
        let one_mark =
            next.judged.is_none() || (next.fence.is_none() && matches!(next.cause, Cause::Loss));
        if later.generation.get() < earlier.generation.get() || !mark_valid || !one_mark {
            return Err(SuccessorRule::State);
        }
        if later.generation.get() > earlier.generation.get() {
            let follows = match next.cause {
                Cause::Loss => true,
                Cause::OwnerLostUnfenced { run, .. } => {
                    later.generation.get() - earlier.generation.get() == 1
                        && matches!(prior.phase, Phase::Created(_))
                        && run > 0
                        && run - 1 == run_of(prior.cause)
                        && !next.released
                        && (next.held || run == 1)
                }
            };
            return if follows {
                Ok(())
            } else {
                Err(SuccessorRule::State)
            };
        }
        if next.layout != prior.layout {
            return Err(SuccessorRule::Layout);
        }
        let phase_kept = match (prior.phase, next.phase) {
            (Phase::Created(made), phase) => phase == Phase::Created(made),
            (Phase::Issued, Phase::Open) => false,
            (Phase::Issued | Phase::Open, _) => true,
        };
        let mark_kept = prior.fence.is_none() || next.fence == prior.fence;
        let attempt_kept = next.attempt > prior.attempt
            || (next.attempt == prior.attempt && phase_kept && mark_kept);
        let tenure_kept = match (prior.judged, next.judged) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(stored), Some(kept)) => {
                kept.owner == stored.owner && kept.attempts >= stored.attempts
            }
        };
        let release_kept = next.released || !prior.released;
        let first_release = next.released && !prior.released;
        let unheld = prior.held && !next.held;
        let cause_kept = next.cause == prior.cause;
        let kept = release_kept && cause_kept && unheld == first_release;
        let stepped = match prior.phase {
            Phase::Open => next.attempt == prior.attempt,
            Phase::Issued => false,
            Phase::Created(_) => next.attempt > prior.attempt && next.attempt - prior.attempt == 1,
        };
        let ended = stepped
            && matches!(prior.cause, Cause::OwnerLostUnfenced { .. })
            && next.cause == Cause::Loss
            && next.phase == Phase::Open
            && !prior.held
            && (!next.held || (prior.released && next.judged == prior.judged))
            && !next.released;
        if attempt_kept && tenure_kept && (kept || ended) {
            Ok(())
        } else {
            Err(SuccessorRule::State)
        }
    }

    /// Over any two receipts: `succeeds` answers as the reference rule, refusal variant included, and an admitted
    /// successor of the same generation keeps the release mark, clears a hold only in the write that marks the
    /// receipt released, and keeps a recorded volume of its attempt. Bounds: one loop-free call of `succeeds` at the
    /// default unwinding.
    /// When `prior.judged` is present, the proof asserts that an admitted successor of the same generation carries a
    /// `judged` with the same `owner` and equal or higher `attempts`.
    #[kani::proof]
    fn a_receipt_moves_forward_and_drops_its_hold_only_in_its_release() {
        let prior = receipt();
        let next = receipt();
        let admitted = next.succeeds(&prior);
        assert_eq!(admitted, reference_succeeds(&next, &prior));
        let same = next.request == prior.request;
        // The guards of the same-generation rule other than the phase and the hold, held valid so that a refusal
        // cover names the one rule that refuses.
        let same_attempt = same && next.attempt == prior.attempt;
        let release_valid = next.released || !prior.released;
        let hold_valid = (prior.held && !next.held) == (next.released && !prior.released);
        let unmarked = |receipt: &Receipt| receipt.fence.is_none() && receipt.judged.is_none();
        let marks_valid = unmarked(&prior) && unmarked(&next);
        kani::cover!(admitted.is_ok() && same && prior.held && !next.held);
        kani::cover!(admitted.is_ok() && same && prior.held && next.held);
        // A higher attempt opens without the previous attempt's volume, or records another one.
        let raised = admitted.is_ok() && same && next.attempt > prior.attempt;
        kani::cover!(
            raised && matches!(prior.phase, Phase::Created(_)) && next.phase == Phase::Open
        );
        kani::cover!(
            raised
                && matches!((prior.phase, next.phase), (Phase::Created(a), Phase::Created(b)) if a != b)
        );
        kani::cover!(
            admitted.is_ok()
                && same_attempt
                && prior.phase == Phase::Issued
                && matches!(next.phase, Phase::Created(_))
        );
        kani::cover!(admitted.is_ok() && next.request.generation > prior.request.generation);
        kani::cover!(admitted == Err(SuccessorRule::Identity));
        kani::cover!(admitted == Err(SuccessorRule::Layout));
        kani::cover!(
            admitted == Err(SuccessorRule::State)
                && same_attempt
                && marks_valid
                && next.layout == prior.layout
                && next.phase == prior.phase
                && prior.held
                && !next.held
                && !prior.released
                && !next.released
        );
        kani::cover!(
            admitted.is_ok()
                && same
                && matches!(prior.phase, Phase::Created(_))
                && next.attempt == prior.attempt
        );
        kani::cover!(
            admitted == Err(SuccessorRule::State)
                && same_attempt
                && marks_valid
                && next.layout == prior.layout
                && release_valid
                && hold_valid
                && next.held == prior.held
                && next.released == prior.released
                && matches!((prior.phase, next.phase), (Phase::Created(a), Phase::Created(b)) if a != b)
        );
        if admitted.is_ok() && same {
            // "a held replacement makes no provider call until an operator releases it": the hold clears only
            // together with the release mark, and the mark stays.
            if prior.held && !next.held {
                assert!(next.released && !prior.released);
            }
            let ended = prior.cause != Cause::Loss && next.cause == Cause::Loss;
            if ended {
                assert!(next.phase == Phase::Open && prior.phase != Phase::Issued);
                let raised = u32::from(matches!(prior.phase, Phase::Created(_)));
                assert!(next.attempt - prior.attempt == raised);
                assert!(!prior.held && !next.released);
                assert!(!next.held || (prior.released && next.judged == prior.judged));
            } else {
                assert!(next.released || !prior.released);
                assert_eq!(next.cause, prior.cause);
            }
            kani::cover!(ended && prior.released);
            kani::cover!(ended && prior.phase == Phase::Open);
            kani::cover!(ended && next.held && prior.phase == Phase::Open);
            kani::cover!(ended && next.held && next.attempt > prior.attempt);
            assert!(next.attempt >= prior.attempt);
            if let Phase::Created(made) = prior.phase
                && next.attempt == prior.attempt
            {
                assert_eq!(next.phase, Phase::Created(made));
            }
            if prior.fence.is_some() && next.attempt == prior.attempt {
                assert_eq!(next.fence, prior.fence);
            }
            if let Some(stored) = prior.judged {
                assert!(next.judged.is_some_and(|kept| {
                    kept.owner == stored.owner && kept.attempts >= stored.attempts
                }));
            }
        }
        let later = next.request.generation > prior.request.generation;
        kani::cover!(admitted.is_ok() && later && run_of(next.cause) == 2);
        kani::cover!(admitted == Err(SuccessorRule::State) && later);
    }

    fn volume_state() -> VolumeState {
        let state = match kani::any::<u8>() % 5 {
            0 => VolumeState::Provisioning,
            1 => VolumeState::Fresh,
            2 => VolumeState::Active,
            3 => VolumeState::Retired,
            _ => VolumeState::Deleted,
        };
        // A new variant fails to compile here; the selector above then needs an arm for it.
        match state {
            VolumeState::Provisioning
            | VolumeState::Fresh
            | VolumeState::Active
            | VolumeState::Retired
            | VolumeState::Deleted => state,
        }
    }

    /// A volume record in any state that names `named`. Its other fields are fixed: neither judgment reads them.
    fn volume_record(named: Option<Shard>) -> VolumeRecord {
        VolumeRecord {
            volume: volume(),
            state: volume_state(),
            source: CreationSource::Provisioned,
            lineage: Lineage::None,
            modification: None,
            layout: Layout {
                units: 1,
                slots: 1,
                slot_units: 1,
                entries: 1,
            },
            next: 0,
            forced: false,
            fence: 0,
            pairs: Vec::new(),
            events: Vec::new(),
            shard: named,
        }
    }

    /// Over a volume record in any state that names any shard or none, and any shard a step is given: `belongs`
    /// returns `Ok` exactly when the record names the given shard, `nameable` returns `Ok` exactly when it names the
    /// given shard or none, and each refusal is `ForeignVolume`. Bounds: one loop-free call of each at the default
    /// unwinding.
    #[kani::proof]
    fn a_step_judges_a_volume_record_by_the_shard_it_names() {
        let named = kani::any::<bool>().then(shard);
        let given = shard();
        let held = volume_record(named);
        let belonging = belongs(&held, given);
        let naming = nameable(&held, given);
        let foreign = Err(ReconcileError::ForeignVolume);
        assert_eq!(
            belonging,
            if named == Some(given) {
                Ok(())
            } else {
                foreign
            }
        );
        assert_eq!(
            naming,
            if named.is_none() || named == Some(given) {
                Ok(())
            } else {
                foreign
            }
        );
        kani::cover!(belonging.is_ok());
        kani::cover!(belonging == foreign && named.is_none());
        kani::cover!(belonging == foreign && named.is_some());
        kani::cover!(naming.is_ok() && named.is_none());
        kani::cover!(naming.is_ok() && named.is_some());
        kani::cover!(naming == foreign);
        // "a retirement step writes for a volume only where the volume record names the shard the step was given"
        if belonging.is_ok() {
            assert_eq!(held.shard, Some(given));
        }
        // "no step names a volume spare, activates it or displaces it for another shard than the one its record
        // names"
        if naming.is_ok() {
            assert!(held.shard.is_none_or(|own| own == given));
        }
    }

    /// Each planted judgment answers a record otherwise than the rule does, so the comparison of the proof above
    /// tells each plant from the rule. The plants read a record that names no shard as naming the given shard, read
    /// a record that names another shard as naming the given one, forget the name before the flip's judgment, and
    /// read a record that names no shard as naming another shard before the flip's judgment.
    #[kani::proof]
    fn each_planted_judgment_of_a_named_shard_differs_from_the_rule() {
        let named = kani::any::<bool>().then(shard);
        let given = shard();
        let another = shard();
        kani::assume(another != given);
        let belonging = belongs(&volume_record(named), given);
        let naming = nameable(&volume_record(named), given);
        let foreign = Err(ReconcileError::ForeignVolume);
        let unnamed_as_own = belongs(&volume_record(named.or(Some(given))), given);
        let other_as_own = belongs(&volume_record(named.map(|_| given)), given);
        let name_forgotten = nameable(&volume_record(None), given);
        let unnamed_as_other = nameable(&volume_record(named.or(Some(another))), given);
        kani::cover!(unnamed_as_own.is_ok() && belonging == foreign);
        kani::cover!(other_as_own.is_ok() && belonging == foreign);
        kani::cover!(name_forgotten.is_ok() && naming == foreign);
        kani::cover!(unnamed_as_other == foreign && naming.is_ok());
    }
}
