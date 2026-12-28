//! LISTED-AT-TAKEOVER over [`stand_by`]: the bound of a listing, and a wait behind a listing that lags.

use super::*;
use crate::failover::attachments::Unlisted;
use crate::failover::takeover::LISTING_BOUND_US;

fn ids(hosts: &[Host]) -> Vec<String> {
    let id = |host: &Host| instance_of(*host).as_str().to_owned();
    hosts.iter().map(id).collect()
}

fn waited(listed: &dyn Fn() -> Result<Vec<String>, Unlisted>, now: &Cell<u64>) -> (Shared, Stood) {
    let store = store(shard_record(), marked(with_c()));
    let registry = own_holds();
    let waiting = Standby {
        listed: Some(listed),
        ..standby(c_host(), c_record(), &registry, now)
    };
    let stood = stood(&store, &waiting, &mut |_, _| None, &no_persist);
    (store, stood)
}

/// The listing shows the fenced owner for three role reads behind the mark, and for the standby's own instance it
/// lags as long. The takeover starts in the fourth role read, the first with a clean listing.
#[test]
fn a_listing_that_lags_for_three_rounds_delays_the_takeover_by_three_rounds() {
    let lagging = [ids(&[owner_host(), c_host()]), Vec::new()];
    for lagging in lagging {
        let (now, asked) = (Cell::new(1), Cell::new(0));
        let listed = || {
            asked.set(asked.get() + 1);
            Ok(match asked.get() <= 3 {
                true => lagging.clone(),
                false => ids(&[c_host()]),
            })
        };
        let (store, stood) = waited(&listed, &now);
        assert_eq!(
            (stood.exit.clone(), stood.periods),
            (None, 4),
            "{lagging:?}"
        );
        assert_eq!(stood.tenure, Some(Target::of(&shard_now(&store))));
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
        let refused = [two_reads(), step_one_reads()].concat();
        for period in 1..=3 {
            assert_eq!(stood.period(period), refused, "period {period}: a write");
        }
        let behind = |mark: &usize| mark + refused.len();
        let expected: Vec<usize> = stood.marks.iter().map(behind).collect();
        assert_eq!(stood.listings, expected, "one listing a role read");
        assert_eq!(stood.recovery.attempts, Some(4));
    }
}

/// Each answer names the fenced owner, so a start shows that the takeover left the answer unused.
#[test]
fn a_listing_counts_up_to_its_bound_and_a_later_or_failed_one_leaves_the_marks_to_decide() {
    for (took_us, fails, periods) in [
        (LISTING_BOUND_US, false, 2),
        (LISTING_BOUND_US + 1, false, 1),
        (0, true, 1),
    ] {
        let (now, asked) = (Cell::new(1), Cell::new(0));
        let listed = || {
            asked.set(asked.get() + 1);
            if asked.get() > 1 {
                return Ok(ids(&[c_host()]));
            }
            now.set(now.get() + took_us);
            match fails {
                true => Err(Unlisted),
                false => Ok(ids(&[owner_host(), c_host()])),
            }
        };
        let (store, stood) = waited(&listed, &now);
        assert_eq!(stood.periods, periods, "{took_us} us, fails {fails}");
        assert_eq!(shard_now(&store), taken(&shard_record(), c_host()));
    }
}

struct Counted(u32);

impl ControlPlane for Counted {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0 += 1;
        Ok(ids(&[owner_host(), c_host()]))
    }
}

/// The restarts are the owner's own, a planned transfer's target over the former owner's live attach, and one of a
/// single-reach record.
#[test]
fn no_restart_asks_for_a_listing() {
    use crate::failover::fresh::{Refusals, tests as fresh_tests};
    use crate::failover::records::Reach;
    use crate::failover::report::RecoveryStatus;
    use crate::host::recover::{Recovery as Recovered, Sources, recover};
    use crate::host::recover_tests::{Identity, reached_over};
    let transferred = ShardRecord {
        owner: c_host(),
        attempts: shard_record().attempts + 1,
        standby: None,
        ..shard_record()
    };
    let single = ShardRecord {
        standby: None,
        spare: None,
        reach: Reach::Instance,
        ..shard_record()
    };
    for (name, record, identity, acquires) in [
        ("the owner", shard_record(), Identity::owner(), true),
        (
            "a transfer's target",
            transferred,
            Identity::standby(),
            true,
        ),
        ("single reach", single, Identity::owner(), false),
    ] {
        let store = store(shard_record(), with_c());
        rewrite(&store, |_| record);
        let registry = shared_table(vec![
            registrant(own(), 1, true),
            registrant(c_pair(), 2, false),
        ]);
        let (arena, steps) = (arena_with(16, 9), Ticking::default());
        let disk = driver_of(&registry, identity.pair, 2).0;
        let fencer = super::super::fencer_tests::fencer_of(disk, identity.pair, &arena, &steps);
        let mut local = fresh_tests::holding(&fresh_tests::Log::default(), (identity.local)());
        let mut plane = Counted(0);
        let recovery = recover(
            (&HostGate::qualified(), &Source::INITIAL),
            (Role::Restart, reached_over(&store)),
            (&super::super::inputs_tests::inputs_of(identity.host), &[]),
            Sources {
                client: &mut client(&store),
                local: &mut local,
                plane: &mut plane,
                refusals: &mut Refusals::default(),
            },
            fencer,
            Box::new(ZeroClock),
            (&mut RecoveryStatus::NO_ATTEMPT.clone(), 0),
        );
        assert_eq!(matches!(recovery, Recovered::Tenure(_)), acquires, "{name}");
        assert_eq!(plane.0, 0, "{name}: a listing");
    }
}
