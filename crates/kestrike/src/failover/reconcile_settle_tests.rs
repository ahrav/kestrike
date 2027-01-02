//! SETTLE-AFTER-REFUSAL at the create step: for an issued receipt whose layout `Provider::admits` refuses,
//! `Reconciler::create_replacement` calls `Provider::settle`, and the provider receives zero creates.

use super::*;

/// A provider of volumes of `layout().units + 1` units that holds `created`. `layout()` leaves such a volume one
/// payload unit, below `storage::PAYLOAD_UNIT_MIN`, so `admits` refuses it.
fn narrow(created: Vec<(String, VolumeId)>) -> Provisioner {
    Provisioner {
        created,
        volume_units: Some(layout().units + 1),
        ..Provisioner::default()
    }
}

/// A store whose receipt of the shard reads issued at attempt 1 for `layout()`, with `released` as given.
fn issued_world(released: bool) -> (Shared, Receipt) {
    let store = world();
    bump(&store);
    let issued = Receipt {
        phase: Phase::Issued,
        released,
        ..crate::failover::loss::tests::receipt()
    };
    client(&store)
        .create(Key::Replacement(sid()), issued.clone())
        .unwrap();
    (store, issued)
}

fn recorded(store: &Shared, id: VolumeId) -> bool {
    store.0.borrow().current(&Key::Volume(id)).is_some()
}

/// The create step records the one volume the provider holds under the issued token: it names the receipt's
/// shard on the volume's record and writes `Phase::Created`, after one settling read and zero creates, and
/// `create_replacement` returns the refusal of `Layout::check_listed` for the volume's listed capacity.
/// A repeat reads the stored record, sends zero creates and zero settling reads, and returns that refusal again.
#[test]
fn an_issued_token_of_a_refused_layout_records_its_tagged_volume_and_sends_no_create() {
    let (store, issued) = issued_world(false);
    let volume = vol("vol-0c0");
    let mut provider = narrow(vec![(issued.token(), volume)]);
    assert!(provider.admits(&issued.layout).is_err());
    let listed = (issued.layout).check_listed(layout().units + 1, Some(issued.layout));
    let refusal = Err(ReconcileError::Layout(listed.unwrap_err()));
    assert_eq!(create(&store, &mut provider).map(|_| ()), refusal);
    let held = stored_volume(&store, volume);
    assert_eq!(
        (held.volume, held.shard, held.layout),
        (volume, Some(sid()), issued.layout)
    );
    let created = Receipt {
        phase: Phase::Created(volume),
        ..issued.clone()
    };
    assert_eq!(stored_receipt(&store), created);
    assert_eq!((provider.calls, provider.reads), (0, 1));
    assert_eq!(provider.settles, [(issued.token(), issued.layout)]);
    assert_eq!(create(&store, &mut provider).map(|_| ()), refusal);
    assert_eq!(stored_volume(&store, volume), held);
    assert_eq!((provider.calls, provider.reads), (0, 1));
    assert_eq!(commits(&store, Key::Replacement(sid())), 2);
    assert_eq!(commits(&store, Key::Volume(volume)), 1);
}

/// The control of the settling read: at `layout().units + 2` units the provider admits the layout, and the
/// issued receipt repeats its create with zero settling reads.
#[test]
fn an_issued_token_of_an_admitted_layout_repeats_its_create() {
    let (store, issued) = issued_world(false);
    let volume = vol("vol-0c0");
    let mut provider = Provisioner {
        volume_units: Some(layout().units + 2),
        ..narrow(vec![(issued.token(), volume)])
    };
    assert_eq!(provider.admits(&issued.layout), Ok(()));
    let made = create(&store, &mut provider).unwrap();
    assert_eq!(made.value().volume, volume);
    assert_eq!((provider.calls, provider.reads), (1, 0));
}

/// A complete read with zero volumes under the token returns `Create(Failed)` and leaves the receipt open at
/// attempt 2, for an unreleased receipt and for a released one beside an impaired volume. The open attempt
/// then refuses `Layout` at its issue, with zero creates and zero further reads.
#[test]
fn a_settling_read_that_shows_zero_volumes_raises_the_attempt() {
    for (others, released) in [(0, false), (1, true)] {
        let (store, issued) = issued_world(released);
        let mut provider = narrow(Vec::new());
        assert_eq!(
            create_beside(&store, others, &mut provider),
            Err(ReconcileError::Create(CreateError::Failed)),
            "{others}"
        );
        let reopened = Receipt {
            attempt: 2,
            phase: Phase::Open,
            ..issued.clone()
        };
        assert_eq!(stored_receipt(&store), reopened, "{others}");
        assert_eq!((provider.calls, provider.reads), (0, 1), "{others}");
        let clause = provider.admits(&issued.layout).unwrap_err();
        assert_eq!(
            create_beside(&store, others, &mut provider),
            Err(ReconcileError::Layout(clause)),
            "{others}"
        );
        assert_eq!(stored_receipt(&store), reopened, "{others}");
        assert_eq!((provider.calls, provider.reads), (0, 1), "{others}");
        assert_eq!(commits(&store, Key::Replacement(sid())), 2, "{others}");
    }
}

/// Two volumes under the token return `Settle(Ambiguous)` and a failed read returns `Settle(Unread)`, on each
/// repeat. The receipt keeps its one committed version, the store holds a record of neither volume and the
/// provider receives zero creates. The first readable answer with one volume then settles the token.
#[test]
fn an_unread_or_ambiguous_settling_read_leaves_the_receipt_issued() {
    let (store, issued) = issued_world(false);
    let (first, second) = (vol("vol-0c0"), vol("vol-0c1"));
    let mut twice = narrow(vec![(issued.token(), first), (issued.token(), second)]);
    let mut unread = Provisioner {
        unread: 2,
        ..narrow(vec![(issued.token(), first)])
    };
    for round in 0..2 {
        assert_eq!(
            create(&store, &mut twice),
            Err(ReconcileError::Settle(SettleError::Ambiguous)),
            "{round}"
        );
        assert_eq!(
            create(&store, &mut unread),
            Err(ReconcileError::Settle(SettleError::Unread)),
            "{round}"
        );
        assert_eq!(stored_receipt(&store), issued, "{round}");
    }
    assert_eq!(commits(&store, Key::Replacement(sid())), 1);
    assert!(!recorded(&store, first) && !recorded(&store, second));
    assert_eq!((twice.calls, twice.reads), (0, 2));
    assert_eq!((unread.calls, unread.reads), (0, 2));
    let clause = unread.admits(&issued.layout).unwrap_err();
    let settled = create(&store, &mut unread).map(|_| ());
    assert_eq!(settled, Err(ReconcileError::Layout(clause)));
    let held = stored_volume(&store, first);
    assert_eq!(
        (held.volume, held.shard, held.layout),
        (first, Some(sid()), issued.layout)
    );
    assert_eq!(stored_receipt(&store).phase, Phase::Created(first));
    assert_eq!((unread.calls, unread.reads), (0, 3));
}

/// A provider that refuses every layout, panics on a create and keeps the trait's default `settle`.
struct Refusing;

impl Provider for Refusing {
    fn create(&mut self, token: &str, _: Layout) -> Result<VolumeId, CreateError> {
        panic!("a create of {token} reached a provider that refuses its layout")
    }

    fn admits(&self, layout: &Layout) -> Result<(), LayoutRefusal> {
        Err(LayoutRefusal::TooWide {
            units: layout.units,
            max: 0,
        })
    }
}

/// A provider that keeps both defaults of the trait, `admits` and `settle`, and panics on a create.
struct Defaults;

impl Provider for Defaults {
    fn create(&mut self, token: &str, _: Layout) -> Result<VolumeId, CreateError> {
        panic!("a create of {token} under a layout that the created rule refuses")
    }
}

/// The trait's default `settle` returns `Unread`, so the create step returns `Settle(Unread)` and leaves the
/// issued receipt as it stood, where the provider refuses the layout and where `Layout::check_created` alone does.
/// Each provider panics if the step reaches its create.
#[test]
fn a_provider_with_the_default_settle_leaves_a_refused_issue_unread() {
    let unread = Err(ReconcileError::Settle(SettleError::Unread));
    let (store, issued) = issued_world(false);
    assert_eq!(create(&store, &mut Refusing), unread);
    assert_eq!(stored_receipt(&store), issued);
    assert_eq!(commits(&store, Key::Replacement(sid())), 1);

    let held = layout();
    let floor = crate::failover::records::prefix_floor(held.slots.into(), held.entries.into());
    let narrow = Layout {
        units: floor.unwrap() + 5,
        ..held
    };
    let issued = Receipt {
        layout: narrow,
        phase: Phase::Issued,
        ..crate::failover::loss::tests::receipt()
    };
    let store = world();
    bump(&store);
    let key = Key::Replacement(sid());
    client(&store).create(key, issued.clone()).unwrap();
    assert_eq!(Defaults.admits(&narrow), Ok(()), "the provider's own rule");
    assert_eq!(create(&store, &mut Defaults), unread);
    assert_eq!(stored_receipt(&store), issued);
    assert_eq!(commits(&store, key), 1);
}

/// The settling read takes the create's place behind the same checks. A held receipt, and one this step latches
/// beside an impaired volume, return `Held` with zero reads. `create_attempt` returns `Stale` with zero reads
/// once the shard record holds the receipt's generation. `create_replacement` over that receipt records the
/// token's volume and then returns `Stale`.
#[test]
fn a_settling_read_follows_the_hold_and_the_admitted_generation() {
    let gate = StandbyGate::qualified();
    let (store, issued) = issued_world(false);
    let volume = vol("vol-0c0");
    let mut provider = narrow(vec![(issued.token(), volume)]);
    assert_eq!(
        create_beside(&store, 1, &mut provider),
        Err(ReconcileError::Held)
    );
    let held = Receipt {
        held: true,
        ..issued.clone()
    };
    assert_eq!(stored_receipt(&store), held);
    assert_eq!(create(&store, &mut provider), Err(ReconcileError::Held));
    assert_eq!(provider.reads, 0);

    let store = world();
    bump(&store);
    let passed = Receipt {
        request: Request {
            generation: record().generation,
            ..issued.request
        },
        ..issued.clone()
    };
    client(&store)
        .create(Key::Replacement(sid()), passed.clone())
        .unwrap();
    let admitted = (passed.request, passed.attempt);
    let mut provider = narrow(vec![(passed.token(), volume)]);
    let (refused, _) = reconciler(&store).create_attempt(&gate, admitted, 0, &mut provider);
    assert_eq!(refused.err(), Some(ReconcileError::Stale));
    assert_eq!(provider.reads, 0);
    assert_eq!(stored_receipt(&store), passed);
    assert_eq!(
        create(&store, &mut provider).err(),
        Some(ReconcileError::Stale)
    );
    let created = Receipt {
        phase: Phase::Created(volume),
        ..passed.clone()
    };
    assert_eq!(stored_receipt(&store), created);
    assert_eq!(stored_volume(&store, volume).shard, Some(sid()));
    assert_eq!((provider.calls, provider.reads), (0, 1));
}
