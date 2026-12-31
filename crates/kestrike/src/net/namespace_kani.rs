//! Bounds: one peer, one wire slot, a request table of two slots with a peer
//! share of two, and [`STEPS`] steps, so the proof runs at an unwinding of
//! `STEPS + 1`. The proof covers one session.
//! Retirement starts a new session in which a generation may admit again.

#[cfg(kani)]
mod verification {
    use crate::storage::EngineBudget;

    use super::super::datagram::PeerId;
    use super::super::namespace::{Cached, Namespace, Operated, Operation, Refusal};
    use super::super::requests::{GENERATION_LIMIT, RequestId, RequestTable};

    /// Steps of one symbolic history.
    const STEPS: usize = 4;

    /// A record or row standing for one request of its operation.
    #[derive(Clone, Copy)]
    struct Tagged(Operation);

    impl Operated for Tagged {
        fn operation(&self) -> Operation {
            self.0
        }
    }

    fn operation() -> Operation {
        if kani::any() {
            Operation::Put
        } else {
            Operation::Get
        }
    }

    /// A wire identity on wire slot 0 with a symbolic generation.
    fn wire() -> RequestId {
        let generation: u64 = kani::any();
        kani::assume(generation <= GENERATION_LIMIT);
        RequestId::from_wire(generation)
    }

    fn row() -> Cached<Tagged> {
        Cached {
            epoch: 1,
            expires_us: kani::any(),
            outcome: Tagged(operation()),
        }
    }

    /// Each supersession
    /// names a generation above the slot's watermark, frees the slot's
    /// binding and leaves the record it bound draining.
    #[kani::proof]
    #[kani::unwind(5)]
    fn each_wire_identity_admits_at_most_once_per_session() {
        let peer = PeerId(0);
        let mut names = Namespace::<Tagged, Tagged>::new(
            RequestTable::new(2, 1, 2),
            1,
            &mut EngineBudget::new(1 << 16),
        )
        .unwrap();
        let mut admitted = [(0u64, Operation::Put); STEPS];
        let mut given = [false; STEPS];
        let mut handles = [RequestId::from_wire(0); STEPS];
        let (mut count, mut stale, mut readmitted) = (0, false, false);
        let (mut unbound, mut superseded, mut succeeded) = (false, false, false);
        let mut repeated = false;
        for _ in 0..STEPS {
            let pick: usize = kani::any();
            kani::assume(pick < STEPS);
            let handle = handles[pick];
            match kani::any::<u8>() {
                0 => {
                    let wire = wire();
                    let op = operation();
                    match names.admit(peer, wire, || Tagged(op)) {
                        Ok(id) => {
                            let generation = wire.generation();
                            for (earlier, (named, _)) in admitted[..count].iter().enumerate() {
                                assert!(
                                    *named != generation || given[earlier],
                                    "a wire identity admitted twice in one session"
                                );
                                repeated |= *named == generation;
                            }
                            readmitted |= unbound;
                            succeeded |= superseded;
                            admitted[count] = (generation, op);
                            handles[count] = id;
                            count += 1;
                        }
                        Err(Refusal::Stale) => stale = true,
                        Err(_) => {}
                    }
                }
                1 => {
                    let wire = wire();
                    let cached = if kani::any() { Some(row()) } else { None };
                    names.settle(peer, wire, cached);
                }
                2 => {
                    if names.begin_drain(handle) {
                        names.unbind(peer, 0, handle);
                        unbound = true;
                    }
                }
                3 => {
                    names.release(handle, peer, 0);
                }
                4 => {
                    let wire = wire();
                    let before = names.slot(peer, 0).unwrap();
                    if let Some(id) = names.supersede(peer, wire) {
                        let after = names.slot(peer, 0).unwrap();
                        assert!(
                            before.active == Some(id)
                                && after.active.is_none()
                                && names.table().draining(id)
                                && before.watermark.is_none_or(|mark| wire.generation() > mark),
                            "a supersession frees the binding of the slot's draining record on the fresh route"
                        );
                        superseded = true;
                    }
                }
                5 if pick < count => {
                    let bound = names.slot(peer, 0).unwrap().active == Some(handle);
                    if names.begin_drain(handle) {
                        names.give_up(peer, 0, handle);
                        let freed = bound && names.slot(peer, 0).unwrap().active.is_none();
                        let get = matches!(admitted[pick].1, Operation::Get);
                        assert!(
                            freed == (bound && get),
                            "a give-up frees a GET's binding alone"
                        );
                        given[pick] |= freed;
                    }
                }
                _ => {
                    names.retain(peer, 0, handle, row());
                }
            }
        }
        kani::cover!(count >= 2, "two admissions on one wire slot");
        kani::cover!(stale, "an admission refused as stale");
        kani::cover!(readmitted, "an admission after an unbind");
        kani::cover!(succeeded, "an admission after a supersession");
        kani::cover!(repeated, "a GET admitted again after its give-up");
    }
}
