//! Kani proof of the loss decision [`decide`](super::loss::decide) and of the replacement receipt's successor rule,
//! [`Receipt::succeeds`](super::loss::Receipt::succeeds), which the store client checks before every replacement of an
//! existing receipt ([`Client::replace`] and [`Client::replace_all`] return `Successor` before any request). A receipt
//! create has no predecessor; the client checks its admission, its namespace and its encoding. A third proof covers
//! the two judgments of the shard a volume record names, `belongs` and `nameable` of
//! [`reconcile`](super::reconcile), which the retirement, the spare naming and the flip make before they write.
//!
//! [`Client::replace`]: crate::storage::store::Client::replace
//! [`Client::replace_all`]: crate::storage::store::Client::replace_all
//!
//!
//! - HOST-LOSS-KEEPS-VOLUME and LOSS-NEEDS-EVIDENCE: `decide` provisions only for `Lost` evidence about the shard
//!   record's own active volume while no other volume of the AZ is impaired or lost, and every other evidence
//!   retains the volume.
//! - CORRELATED-HOLD: a loss beside one or more impaired or lost volumes holds, and a loss at a generation of
//!   `2^32 - 2` or above holds with no replacement, since no session activates the next one.
//! - Receipt progression: a receipt keeps its namespace and shard and never lowers its generation; within one
//!   generation it keeps its layout, never lowers its attempt and never clears its release mark; within one attempt
//!   it never moves its phase backward and keeps a recorded volume. A higher attempt of the same generation may open
//!   without the previous attempt's volume and later record another.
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
//! Bounds of the two harnesses of `belongs` and `nameable`: both judgments are loop-free and read the shard a
//! record names and no other field, so no volume name reaches either. The proof makes one call of each judgment,
//! and the planted harness makes six, three of `belongs` and three of `nameable`, all at Kani's default unwinding.

#[cfg(kani)]
mod verification {
    use super::super::loss::{Decision, Health, Phase, Receipt, Request, decide};
    use super::super::reconcile::{ReconcileError, belongs, nameable};
    use super::super::records::{
        CreationSource, Layout, Lineage, Reach, Record, SuccessorRule, VolumeRecord, VolumeState,
    };
    use super::super::symbolic_kani::values::{generation, namespace, shard, shard_record, volume};
    use crate::net::ownership::{Shard, ShardGeneration};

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
        }
    }

    /// The successor rule of a replacement receipt, restated: the refusal of `next` over `prior`, or `Ok`.
    fn reference_succeeds(next: &Receipt, prior: &Receipt) -> Result<(), SuccessorRule> {
        let (later, earlier) = (&next.request, &prior.request);
        if later.namespace != earlier.namespace || later.shard != earlier.shard {
            return Err(SuccessorRule::Identity);
        }
        if later.generation.get() < earlier.generation.get() {
            return Err(SuccessorRule::State);
        }
        if later.generation.get() > earlier.generation.get() {
            return Ok(());
        }
        if next.layout != prior.layout {
            return Err(SuccessorRule::Layout);
        }
        let phase_kept = match (prior.phase, next.phase) {
            (Phase::Created(made), phase) => phase == Phase::Created(made),
            (Phase::Issued, Phase::Open) => false,
            (Phase::Issued | Phase::Open, _) => true,
        };
        let attempt_kept =
            next.attempt > prior.attempt || (next.attempt == prior.attempt && phase_kept);
        let release_kept = next.released || !prior.released;
        let first_release = next.released && !prior.released;
        let unheld = prior.held && !next.held;
        if attempt_kept && release_kept && unheld == first_release {
            Ok(())
        } else {
            Err(SuccessorRule::State)
        }
    }

    /// Over any two receipts: `succeeds` answers as the reference rule, refusal variant included, and an admitted
    /// successor of the same generation keeps the release mark, clears a hold only in the write that marks the
    /// receipt released, and keeps a recorded volume of its attempt. Bounds: one loop-free call of `succeeds` at the
    /// default unwinding.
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
            assert!(next.released || !prior.released);
            assert!(next.attempt >= prior.attempt);
            if let Phase::Created(made) = prior.phase
                && next.attempt == prior.attempt
            {
                assert_eq!(next.phase, Phase::Created(made));
            }
        }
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
