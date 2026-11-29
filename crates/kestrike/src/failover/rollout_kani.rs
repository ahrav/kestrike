//! Kani proof of [`room`](super::rollout::room), the deploy gate's cap and exclusion check.
//!
//! Bounds: at most three shard pairs and two hosts in flight over four host numbers, a host cap of one to three and
//! a handoff cap of one or two, at most two transfers. `kani::unwind(4)` covers the harness's longest explicit loop
//! (three iterations). A host cap of three with two prior hosts lets an outside candidate reach the pair check while
//! the prior flight already holds a pair together.
//!
//! Premises: each pair's standby differs from its owner, and the prior flight lists each host once, as
//! `Gate::flight` builds it.

#[cfg(kani)]
mod verification {
    use super::super::records::Host;
    use super::super::rollout::{Reason, room};

    fn host() -> Host {
        Host::new(u64::from(kani::any::<u8>() % 4) + 1).unwrap()
    }

    fn within(
        pairs: &[(Host, Option<Host>)],
        flight: &[Host],
        transfers: usize,
        (hosts, handoffs): (u32, u32),
    ) -> bool {
        let flying = |host: Host| flight.contains(&host);
        let mut apart = true;
        for at in 0..3 {
            if at < pairs.len() {
                let (owner, standby) = pairs[at];
                apart &= !(flying(owner) && standby.is_some_and(flying));
            }
        }
        flight.len() <= hosts as usize && transfers <= handoffs as usize && apart
    }

    /// For a prior flight of distinct hosts, within either cap or not, an accepted admission satisfies `within`.
    #[kani::proof]
    #[kani::unwind(4)]
    fn an_admission_keeps_the_flight_within_both_caps_and_every_owner_apart_from_its_standby() {
        let caps = (
            1 + u32::from(kani::any::<u8>() % 3),
            1 + u32::from(kani::any::<bool>()),
        );
        let pairs: [(Host, Option<Host>); 3] = [
            (host(), if kani::any() { Some(host()) } else { None }),
            (host(), if kani::any() { Some(host()) } else { None }),
            (host(), if kani::any() { Some(host()) } else { None }),
        ];
        let count = usize::from(kani::any::<u8>() % 4);
        let pairs = &pairs[..count];
        for at in 0..3 {
            if at < count {
                kani::assume(pairs[at].1 != Some(pairs[at].0));
            }
        }
        let mut flight = [host(), host(), host()];
        let flying = usize::from(kani::any::<u8>() % 3);
        kani::assume(flying < 2 || flight[0] != flight[1]);
        let transfers = usize::from(kani::any::<u8>() % 3);
        let prior = within(pairs, &flight[..flying], transfers, caps);
        let (candidate, transfer) = (host(), kani::any::<bool>());
        let verdict = room(
            pairs,
            (&flight[..flying], transfers),
            candidate,
            transfer,
            caps,
        );
        let apart = within(pairs, &flight[..flying], 0, (2, 0));
        kani::cover!(
            !apart
                && caps.0 == 3
                && !flight[..flying].contains(&candidate)
                && verdict == Err(Reason::OwnerInFlight)
        );
        kani::cover!(verdict == Ok(()));
        kani::cover!(verdict == Err(Reason::HostCap));
        kani::cover!(verdict == Err(Reason::HandoffCap));
        kani::cover!(verdict == Err(Reason::StandbyInFlight));
        kani::cover!(verdict == Err(Reason::OwnerInFlight));
        kani::cover!(!prior && verdict.is_err());
        kani::cover!(
            verdict.is_ok() && count == 3 && flying > 0 && !flight[..flying].contains(&candidate)
        );
        kani::cover!(verdict.is_ok() && flying == 2);
        kani::cover!(verdict.is_ok() && transfer && transfers == 1);
        if verdict.is_ok() {
            let mut after = flying;
            if !flight[..flying].contains(&candidate) {
                flight[flying] = candidate;
                after += 1;
            }
            let transfers = transfers + usize::from(transfer);
            assert!(within(pairs, &flight[..after], transfers, caps));
        }
    }
}
