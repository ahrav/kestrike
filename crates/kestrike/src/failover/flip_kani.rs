//! Kani proof of the tenure writers' next-record functions in `flip`, the functions the store client calls:
//! [`flipped`](super::flip::flipped), [`bumped`](super::flip::bumped), [`bound`](super::flip::bound),
//! [`taken_over`](super::flip::taken_over), [`transferred`](super::flip::transferred),
//! [`designated`](super::flip::designated) and [`dropped`](super::flip::dropped).
//!
//! - The `NoEpochReuse` step: designation, both label writers and drop preserve `(g, owner, E)`; every other writer
//!   raises `(g, E)` in lexicographic order. One
//!   write therefore never returns a shard record's `(g, owner, E)` to an earlier value.
//! - Each writer's record: the bump keeps `g`, the owner and the standby and raises `E` by one; the takeover keeps
//!   `g`, names the successor owner, raises `E` by one and clears the standby; the transfer keeps `g`, names its
//!   target owner, raises `E` by one and clears the standby; the designation names the standby;
//!   the single-reach bump keeps `g`, the owner and the standby, raises `E` by one and sets the binding;
//!   the flip raises `g` by one, names the spare and its host active and owner, sets `E = 0` and clears the spare,
//!   the checkpoint, the cut, the ancestry and the standby. Every field a writer does not name is the read record's, the
//!   account of a dropped load that its ancestry holds included. The flip and the successor write leave no account.
//!   The drop leaves the account it was given, of a cause that drops a checkpoint, in the place of the suffixes, and
//!   writes at `E >= 2` alone. It builds the one replacement that gives a record an account it did not hold.
//! - Each refusal arm on exactly its condition: the bump and the takeover refuse `AttemptsExhausted` at
//!   `E >= ATTEMPTS_MAX`, the takeover first refuses `Target` for another target, no standby or another standby than
//!   the successor, or `E = 0`, the transfer refuses `Target` for another shard or tenure, `E = 0`, a standby other
//!   than its target, its target as owner or no checkpoint, then `AttemptsExhausted` when `E + 2` passes
//!   `ATTEMPTS_MAX`, the
//!   designation refuses `Target` for another target, `E = 0` or the owner as standby, and the flip refuses
//!   `NoSpare` before `GenerationExhausted`.
//!   The single-reach bump refuses `AttemptsExhausted` at `E >= ATTEMPTS_MAX`.
//!
//! Bounds: the functions are loop-free, and every loop of the harness runs a constant count: the record generator
//! fills and the record comparison reads `MAX_CHAIN` suffixes, and the volume name check builds its 16-byte lane word
//! in 16 iterations. The proof covers one call of one writer at Kani's default unwinding. The read record is any value of every field
//! (`failover::symbolic_kani`), records the decoder refuses included, with volume names drawn from three; the target,
//! the successor and the standby are any values. A pass establishes the single write. Induction over the committed
//! writes, the store's rule that at most one exact-version write commits per version, and a session's adoption only
//! from an acknowledged write stay premises.

#[cfg(kani)]
mod verification {
    use super::super::flip::{
        FlipRefusal, TenureRefusal, bound, bumped, designated, dropped, flipped, label_committed,
        label_pending, superseded, taken_over, transferred,
    };
    use super::super::records::{
        ATTEMPTS_MAX, Ancestry, Host, Label, LabelState, MAX_CHAIN, NamedCheckpoint, Reach,
        ShardRecord, TenureBinding, VolumeId,
    };
    use super::super::report::FellBack;
    use super::super::retire::Target;
    use super::super::symbolic_kani::values::{
        account, accounted, binding_of_either_instance, host, shard, shard_record, target, volume,
    };
    use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
    use crate::storage::{FormatId, LoadCause};

    /// A tenure writer of the shard record.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Writer {
        Flip,
        Bump,
        Bound {
            binding: TenureBinding,
        },
        Takeover {
            target: Target,
            successor: Host,
        },
        Designation {
            target: Target,
            standby: Host,
        },
        Transfer {
            shard: Shard,
            own: Target,
            target: Host,
        },
        LabelPending {
            shard: Shard,
            target: Target,
            id: FormatId,
        },
        LabelCommitted {
            shard: Shard,
            target: Target,
            id: FormatId,
        },
        Successor {
            volume: VolumeId,
            host: Host,
        },
        Dropped {
            target: Target,
            refused: NamedCheckpoint,
            account: FellBack,
        },
    }

    /// Why a writer refused.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Refused {
        Flip(FlipRefusal),
        Tenure(TenureRefusal),
    }

    /// A writer, with its target either the read record's own `(g, owner, E)` or any other, and its host either the
    /// read record's standby or owner or any other.
    fn writer(read: &ShardRecord) -> Writer {
        let target = if kani::any() {
            Target::of(read)
        } else {
            target()
        };
        let named = match kani::any::<u8>() % 3 {
            0 => read.standby.unwrap_or_else(host),
            1 => read.owner,
            _ => host(),
        };
        let id = match read.label {
            Some(label) if kani::any() => label.id,
            _ => FormatId(kani::any()),
        };
        let labelled = if kani::any() { read.shard } else { shard() };
        let refused = match read.checkpoint {
            Some(named) if kani::any() => named,
            _ => NamedCheckpoint {
                slot: kani::any(),
                session: kani::any(),
                capture: kani::any(),
                units: kani::any(),
            },
        };
        match kani::any::<u8>() % 10 {
            8 => Writer::Successor {
                volume: if kani::any() { read.active } else { volume() },
                host: named,
            },
            9 => Writer::Dropped {
                target,
                refused,
                account: account(),
            },
            6 => Writer::LabelPending {
                shard: labelled,
                target,
                id,
            },
            7 => Writer::LabelCommitted {
                shard: labelled,
                target,
                id,
            },
            0 => Writer::Flip,
            1 => Writer::Bump,
            5 => Writer::Bound {
                binding: binding_of_either_instance(),
            },
            2 => Writer::Takeover {
                target,
                successor: named,
            },
            3 => Writer::Designation {
                target,
                standby: named,
            },
            _ => Writer::Transfer {
                shard: if kani::any() { read.shard } else { shard() },
                own: target,
                target: named,
            },
        }
    }

    /// The record `writer` writes over `read`, through the production next-record function.
    fn written(writer: Writer, read: &ShardRecord) -> Result<ShardRecord, Refused> {
        match writer {
            Writer::Flip => flipped(read).map_err(Refused::Flip),
            Writer::Bump => bumped(read).map_err(Refused::Tenure),
            Writer::Bound { binding } => bound(read, binding).map_err(Refused::Tenure),
            Writer::Takeover { target, successor } => {
                taken_over(read, target, successor).map_err(Refused::Tenure)
            }
            Writer::Designation { target, standby } => {
                designated(read, target, standby).map_err(Refused::Tenure)
            }
            Writer::Transfer { shard, own, target } => {
                transferred(read, (shard, own), target).map_err(Refused::Tenure)
            }
            Writer::LabelPending { shard, target, id } => {
                label_pending(read, (shard, target), id).map_err(Refused::Tenure)
            }
            Writer::LabelCommitted { shard, target, id } => {
                label_committed(read, (shard, target), id).map_err(Refused::Tenure)
            }
            Writer::Successor { volume, host } => {
                superseded(read, volume, host).map_err(Refused::Flip)
            }
            Writer::Dropped {
                target,
                refused,
                account,
            } => dropped(read, target, refused, account).map_err(Refused::Tenure),
        }
    }

    /// The refusal the writer's rule names for `read`, or `None` when it writes.
    fn refusal(writer: Writer, read: &ShardRecord) -> Option<Refused> {
        let exhausted = read.attempts >= ATTEMPTS_MAX;
        match writer {
            Writer::Flip => {
                let spare = read.spare.is_some_and(|(spare, _)| spare != read.active);
                if !spare {
                    Some(Refused::Flip(FlipRefusal::NoSpare))
                } else if read.generation.get() + 1 >= u64::from(u32::MAX) {
                    Some(Refused::Flip(FlipRefusal::GenerationExhausted))
                } else {
                    None
                }
            }
            Writer::Bump | Writer::Bound { .. } => {
                exhausted.then_some(Refused::Tenure(TenureRefusal::AttemptsExhausted))
            }
            Writer::Takeover { target, successor } => {
                let stale = (read.generation, read.owner, read.attempts)
                    != (target.generation, target.owner, target.attempts)
                    || read.standby != Some(successor)
                    || read.attempts == 0;
                if stale {
                    Some(Refused::Tenure(TenureRefusal::Target))
                } else {
                    exhausted.then_some(Refused::Tenure(TenureRefusal::AttemptsExhausted))
                }
            }
            Writer::Designation { target, standby } => {
                let stale = (read.generation, read.owner, read.attempts)
                    != (target.generation, target.owner, target.attempts)
                    || read.attempts == 0
                    || read.owner == standby;
                stale.then_some(Refused::Tenure(TenureRefusal::Target))
            }
            Writer::Transfer { shard, own, target } => {
                let stale = read.shard != shard
                    || (read.generation, read.owner, read.attempts)
                        != (own.generation, own.owner, own.attempts)
                    || read.attempts == 0
                    || read.standby != Some(target)
                    || read.owner == target
                    || read.checkpoint.is_none();
                if stale {
                    Some(Refused::Tenure(TenureRefusal::Target))
                } else {
                    (u64::from(read.attempts) + 2 > u64::from(ATTEMPTS_MAX))
                        .then_some(Refused::Tenure(TenureRefusal::AttemptsExhausted))
                }
            }
            Writer::LabelPending { shard, target, .. } => {
                let stale = read.shard != shard
                    || read.generation != target.generation
                    || read.owner != target.owner
                    || read.attempts != target.attempts
                    || read.attempts == 0
                    || read.reach == Reach::Shared
                    || read
                        .label
                        .is_some_and(|label| label.state == LabelState::Committed);
                stale.then_some(Refused::Tenure(TenureRefusal::Target))
            }
            Writer::LabelCommitted { shard, target, id } => {
                let stale = read.shard != shard
                    || read.generation != target.generation
                    || read.owner != target.owner
                    || read.attempts != target.attempts
                    || read.attempts == 0
                    || read.reach == Reach::Shared
                    || read.label
                        != Some(Label {
                            state: LabelState::Pending,
                            id,
                        });
                stale.then_some(Refused::Tenure(TenureRefusal::Target))
            }
            Writer::Successor { volume, .. } => {
                if read.reach == Reach::Shared {
                    Some(Refused::Flip(FlipRefusal::Shared))
                } else if volume == read.active {
                    Some(Refused::Flip(FlipRefusal::Active))
                } else if read.generation.get() + 1 >= u64::from(u32::MAX) {
                    Some(Refused::Flip(FlipRefusal::GenerationExhausted))
                } else {
                    None
                }
            }
            Writer::Dropped {
                target,
                refused,
                account,
            } => {
                let (generation, epoch) = (refused.session >> 32, refused.session as u32);
                let drops = matches!(account.cause, LoadCause::Saved | LoadCause::Limit);
                let stale = Target::of(read) != target
                    || !drops
                    || read.attempts == 0
                    || read.checkpoint != Some(refused)
                    || generation != read.generation.get()
                    || generation == u64::from(u32::MAX)
                    || epoch == 0
                    || epoch % 2 == 1
                    || epoch > ActivatedEpoch::MAX
                    || 2 * u64::from(read.attempts) <= u64::from(epoch);
                stale.then_some(Refused::Tenure(TenureRefusal::Target))
            }
        }
    }

    /// The record `writer`'s rule names for `read` when it writes, stated field by field.
    fn expected(writer: Writer, read: &ShardRecord) -> ShardRecord {
        match writer {
            Writer::Flip => {
                let (active, owner) = read.spare.unwrap();
                ShardRecord {
                    generation: ShardGeneration::new(read.generation.get() + 1).unwrap(),
                    active,
                    owner,
                    attempts: 0,
                    spare: None,
                    checkpoint: None,
                    cut: 0,
                    ancestry: Ancestry::default(),
                    standby: None,
                    ..*read
                }
            }
            Writer::Bump => ShardRecord {
                attempts: read.attempts + 1,
                ..*read
            },
            Writer::Bound { binding } => ShardRecord {
                attempts: read.attempts + 1,
                binding: Some(binding),
                ..*read
            },
            Writer::Takeover { successor, .. } => ShardRecord {
                owner: successor,
                attempts: read.attempts + 1,
                standby: None,
                ..*read
            },
            Writer::Designation { standby, .. } => ShardRecord {
                standby: Some(standby),
                ..*read
            },
            Writer::Transfer { target, .. } => ShardRecord {
                owner: target,
                attempts: read.attempts + 1,
                standby: None,
                ..*read
            },
            Writer::LabelPending { id, .. } => ShardRecord {
                label: Some(Label {
                    state: LabelState::Pending,
                    id,
                }),
                ..*read
            },
            Writer::LabelCommitted { id, .. } => ShardRecord {
                label: Some(Label {
                    state: LabelState::Committed,
                    id,
                }),
                ..*read
            },
            Writer::Successor { volume, host } => ShardRecord {
                generation: ShardGeneration::new(read.generation.get() + 1).unwrap(),
                active: volume,
                owner: host,
                attempts: 0,
                spare: None,
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::default(),
                standby: None,
                label: None,
                binding: None,
                ..*read
            },
            Writer::Dropped { account, .. } => ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Ancestry::accounting(account).unwrap(),
                ..*read
            },
        }
    }

    /// Over one write of any tenure writer over any read record: the writer refuses exactly on its rule's condition
    /// with its rule's refusal, and a written record is the one its rule names; the designation keeps `(g, owner, E)`
    /// and changes only the standby, each label writer changes only the label, the drop changes only the checkpoint,
    /// the cut and the ancestry, in which it leaves the account it was given, and every other writer raises `(g, E)` in
    /// lexicographic order. The covers witness reachable cases: each writer's write, the flip and the bump from a read
    /// with a full ancestry, a checkpoint, a nonzero cut and a standby, each refusal arm, a takeover by the named
    /// successor whose stale target and exhausted `E` overlap, a flip with no spare at the last generation, and for the
    /// transfer its stale refusal, its refusal at `E = ATTEMPTS_MAX - 1`, where a bump still writes, its stale refusal
    /// above `E = ATTEMPTS_MAX - 2`, which comes before its budget, and its stale refusal of an otherwise eligible record
    /// of another shard, of a record that names no checkpoint, and of a target that is the record's owner, and for a
    /// record with the account of a dropped load the takeover's write, which keeps it, and the flip's, which leaves
    /// none, and for the drop its write at `E = 2` and its refusal of an otherwise eligible clear for the load's cause.
    /// Bounds: one call of one loop-free writer at the default unwinding.
    #[kani::proof]
    fn every_tenure_writer_keeps_the_tenure_and_names_a_standby_or_raises_g_and_e() {
        let read = accounted(shard_record());
        let writer = writer(&read);
        let next = written(writer, &read);
        assert_eq!(next.err(), refusal(writer, &read));
        if let Ok(next) = next {
            assert!(next == expected(writer, &read));
            let before = (read.generation.get(), read.attempts);
            let after = (next.generation.get(), next.attempts);
            match writer {
                Writer::Designation { .. } => {
                    // "a designation keeps the tenure and changes only the standby"
                    assert!(
                        ShardRecord {
                            standby: read.standby,
                            ..next
                        } == read
                    );
                }
                Writer::LabelPending { .. } | Writer::LabelCommitted { .. } => {
                    assert!(
                        ShardRecord {
                            label: read.label,
                            ..next
                        } == read
                    );
                }
                Writer::Dropped { account, .. } => {
                    assert!(after == before);
                    assert!(next.ancestry.account() == Some(account));
                    assert!(next.ancestry.as_slice().is_empty() && next.attempts >= 2);
                    assert!(
                        ShardRecord {
                            checkpoint: read.checkpoint,
                            cut: read.cut,
                            ancestry: read.ancestry,
                            ..next
                        } == read
                    );
                }
                Writer::Flip
                | Writer::Bump
                | Writer::Bound { .. }
                | Writer::Takeover { .. }
                | Writer::Transfer { .. }
                | Writer::Successor { .. } => {
                    // "every other writer raises (g, E)"
                    assert!(after > before);
                }
            }
        }
        let takeover = matches!(writer, Writer::Takeover { .. });
        let designation = matches!(writer, Writer::Designation { .. });
        let transfer = matches!(writer, Writer::Transfer { .. });
        let bound_single_reach =
            matches!(writer, Writer::Bound { .. }) && read.reach != Reach::Shared;
        let over_another_instance = match writer {
            Writer::Bound { binding } => read
                .binding
                .is_some_and(|held| held.instance != binding.instance),
            Writer::Flip
            | Writer::Bump
            | Writer::Takeover { .. }
            | Writer::Designation { .. }
            | Writer::Transfer { .. }
            | Writer::LabelPending { .. }
            | Writer::LabelCommitted { .. }
            | Writer::Successor { .. }
            | Writer::Dropped { .. } => false,
        };
        let exhausted = Err(Refused::Tenure(TenureRefusal::AttemptsExhausted));
        let stale = Err(Refused::Tenure(TenureRefusal::Target));
        let populated = read.ancestry.as_slice().len() == MAX_CHAIN
            && read.checkpoint.is_some()
            && read.cut != 0
            && read.standby.is_some();
        kani::cover!(next.is_ok() && writer == Writer::Flip && populated);
        kani::cover!(next.is_ok() && writer == Writer::Bump && populated);
        kani::cover!(next.is_ok() && takeover);
        let account = read.ancestry.account().is_some();
        kani::cover!(next.is_ok() && takeover && account);
        kani::cover!(next.is_ok() && writer == Writer::Flip && account);
        kani::cover!(next.is_ok() && designation);
        kani::cover!(next == Err(Refused::Flip(FlipRefusal::NoSpare)));
        kani::cover!(
            next == Err(Refused::Flip(FlipRefusal::GenerationExhausted)) && writer == Writer::Flip
        );
        kani::cover!(next == exhausted && writer == Writer::Bump);
        kani::cover!(next.is_ok() && bound_single_reach && read.binding.is_none());
        kani::cover!(next.is_ok() && bound_single_reach && over_another_instance);
        kani::cover!(next == exhausted && bound_single_reach);
        kani::cover!(next == exhausted && takeover);
        kani::cover!(next == stale && takeover);
        kani::cover!(next == stale && designation);
        kani::cover!(next.is_ok() && transfer);
        kani::cover!(next == stale && transfer);
        kani::cover!(next == exhausted && transfer && read.attempts < ATTEMPTS_MAX);
        // The transfer's Target refusal comes before its budget, and its shard check refuses an otherwise eligible
        // transfer.
        kani::cover!(next == stale && transfer && read.attempts > ATTEMPTS_MAX - 2);
        let shard_alone = match writer {
            Writer::Transfer { shard, own, target } => {
                read.shard != shard
                    && Target::of(&read) == own
                    && read.attempts > 0
                    && read.attempts <= ATTEMPTS_MAX - 2
                    && read.standby == Some(target)
                    && read.owner != target
                    && read.checkpoint.is_some()
            }
            Writer::Flip
            | Writer::Bump
            | Writer::Bound { .. }
            | Writer::Takeover { .. }
            | Writer::Designation { .. }
            | Writer::LabelPending { .. }
            | Writer::LabelCommitted { .. }
            | Writer::Successor { .. }
            | Writer::Dropped { .. } => false,
        };
        kani::cover!(next == stale && shard_alone);
        // An otherwise eligible transfer that names no checkpoint, and one whose target is the record's owner, each
        // refuse on that check alone.
        let (checkpoint_alone, owner_alone) = match writer {
            Writer::Transfer { shard, own, target } => {
                let tenure = read.shard == shard
                    && Target::of(&read) == own
                    && read.attempts > 0
                    && read.attempts <= ATTEMPTS_MAX - 2;
                (
                    tenure
                        && read.standby == Some(target)
                        && read.owner != target
                        && read.checkpoint.is_none(),
                    tenure
                        && read.standby == Some(target)
                        && read.owner == target
                        && read.checkpoint.is_some(),
                )
            }
            Writer::Flip
            | Writer::Bump
            | Writer::Bound { .. }
            | Writer::Takeover { .. }
            | Writer::Designation { .. }
            | Writer::LabelPending { .. }
            | Writer::LabelCommitted { .. }
            | Writer::Successor { .. }
            | Writer::Dropped { .. } => (false, false),
        };
        kani::cover!(next == stale && checkpoint_alone);
        kani::cover!(next == stale && owner_alone);
        let successor = matches!(writer, Writer::Successor { .. });
        let names_active =
            matches!(writer, Writer::Successor { volume, .. } if volume == read.active);
        let last = read.generation.get() + 1 >= u64::from(u32::MAX);
        let format_four = read.spare.is_none()
            && read.standby.is_none()
            && read.checkpoint.is_some()
            && read.label.is_some()
            && read.binding.is_some();
        kani::cover!(next.is_ok() && successor && populated && read.label.is_some());
        kani::cover!(next.is_ok() && successor && format_four && read.reach == Reach::Instance);
        kani::cover!(next.is_ok() && successor && format_four && read.reach == Reach::Attached);
        kani::cover!(next == Err(Refused::Flip(FlipRefusal::Shared)) && names_active && last);
        kani::cover!(next == Err(Refused::Flip(FlipRefusal::Active)) && last);
        kani::cover!(next == Err(Refused::Flip(FlipRefusal::GenerationExhausted)) && successor);
        let pending = matches!(writer, Writer::LabelPending { .. });
        let committing = matches!(writer, Writer::LabelCommitted { .. });
        let (labelled, written_id, matching_target) = match writer {
            Writer::LabelPending { shard, target, id }
            | Writer::LabelCommitted { shard, target, id } => {
                (read.shard == shard, Some(id), Target::of(&read) == target)
            }
            Writer::Flip
            | Writer::Bump
            | Writer::Bound { .. }
            | Writer::Takeover { .. }
            | Writer::Designation { .. }
            | Writer::Transfer { .. }
            | Writer::Successor { .. }
            | Writer::Dropped { .. } => (false, None, false),
        };
        let attempted = read.attempts > 0;
        let single_reach = read.reach != Reach::Shared;
        let tenure = matching_target && attempted && single_reach;
        let eligible = labelled && tenure;
        let held_state = read.label.map(|label| label.state);
        let same_id = read.label.map(|label| label.id) == written_id;
        let held_pending = held_state == Some(LabelState::Pending);
        let held_committed = held_state == Some(LabelState::Committed);
        let matching_pending = committing && held_pending && same_id;
        kani::cover!(next.is_ok() && pending && read.label.is_none());
        kani::cover!(next.is_ok() && pending && held_pending && !same_id);
        kani::cover!(next == stale && pending && eligible && held_committed);
        kani::cover!(next.is_ok() && committing);
        kani::cover!(next == stale && committing && eligible && read.label.is_none());
        kani::cover!(next == stale && committing && eligible && held_committed && same_id);
        kani::cover!(next == stale && committing && eligible && held_pending && !same_id);
        kani::cover!(next == stale && pending && !labelled && tenure && !held_committed);
        kani::cover!(next == stale && matching_pending && !labelled && tenure);

        let wrong_tenure = labelled && !matching_target && attempted && single_reach;
        let zero_attempts = labelled && matching_target && !attempted && single_reach;
        let shared = labelled && matching_target && attempted && !single_reach;
        kani::cover!(next == stale && pending && wrong_tenure && !held_committed);
        kani::cover!(next == stale && pending && zero_attempts && read.label.is_none());
        kani::cover!(next == stale && pending && shared && read.label.is_none());
        // Symbolic records can hold a pending label at zero attempts or on Shared reach.
        kani::cover!(next == stale && matching_pending && wrong_tenure);
        kani::cover!(next == stale && matching_pending && zero_attempts);
        kani::cover!(next == stale && matching_pending && shared);
        let dropping = matches!(writer, Writer::Dropped { .. });
        kani::cover!(next.is_ok() && dropping && populated);
        kani::cover!(next == stale && dropping && read.checkpoint.is_some());
        if let Writer::Dropped {
            target,
            refused,
            account,
        } = writer
        {
            let (generation, epoch) = (refused.session >> 32, refused.session as u32);
            let tenure = Target::of(&read) == target;
            let attempted = read.attempts > 0;
            let held = read.checkpoint == Some(refused);
            let own = generation == read.generation.get();
            let reserved = generation == u64::from(u32::MAX);
            let activated = epoch != 0 && epoch % 2 == 0 && epoch <= ActivatedEpoch::MAX;
            let older = 2 * u64::from(read.attempts) > u64::from(epoch);
            let captured = own && !reserved && activated && older;
            let eligible = tenure && attempted && held;
            let drops = matches!(account.cause, LoadCause::Saved | LoadCause::Limit);
            let alone = next == stale && drops;
            kani::cover!(next == stale && eligible && captured && !drops);
            kani::cover!(next.is_ok() && read.attempts == 2);
            let renamed = read
                .checkpoint
                .is_some_and(|named| named != refused && named.session == refused.session);
            kani::cover!(alone && !tenure && attempted && held && captured);
            kani::cover!(alone && tenure && !attempted && held && own && !reserved && activated);
            kani::cover!(alone && tenure && attempted && read.checkpoint.is_none() && captured);
            kani::cover!(alone && tenure && attempted && renamed && captured);
            kani::cover!(
                alone && eligible && !own && generation != 0 && !reserved && activated && older
            );
            kani::cover!(alone && eligible && own && reserved && activated && older);
            kani::cover!(alone && eligible && own && !reserved && epoch == 0);
            kani::cover!(alone && eligible && own && !reserved && epoch % 2 == 1 && older);
            kani::cover!(alone && eligible && own && !reserved && epoch == u32::MAX - 1 && older);
            kani::cover!(
                alone
                    && eligible
                    && own
                    && !reserved
                    && activated
                    && 2 * u64::from(read.attempts) == u64::from(epoch)
            );
            let single_reach = read.reach != Reach::Shared
                && read.standby.is_none()
                && read.spare.is_none()
                && read.attempts <= ATTEMPTS_MAX;
            kani::cover!(next.is_ok() && single_reach);
        }
        let overlap = match writer {
            Writer::Takeover { target, successor } => {
                Target::of(&read) != target && read.standby == Some(successor)
            }
            Writer::Flip
            | Writer::Bump
            | Writer::Bound { .. }
            | Writer::Designation { .. }
            | Writer::Transfer { .. }
            | Writer::LabelPending { .. }
            | Writer::LabelCommitted { .. }
            | Writer::Successor { .. }
            | Writer::Dropped { .. } => false,
        };
        kani::cover!(next == stale && overlap && read.attempts >= ATTEMPTS_MAX);
        kani::cover!(
            next == Err(Refused::Flip(FlipRefusal::NoSpare))
                && read.spare.is_none()
                && read.generation.get() + 1 >= u64::from(u32::MAX)
        );
    }
}
