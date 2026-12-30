//! The owner's poll of a range that follows the volume's leading shard. The volume's record names the leading shard,
//! so the poll judges it under that shard's record of the same view, and judges the range's own record for the
//! range's own tenure (HOLD-UNDER-NAMED-SHARD in `failover::flip`).

use super::attachments::Mismatch;
use super::evidence::NotSole;
use super::flip::{Followee, VolumeMismatch, ruling, volume_state};
use super::identity::Split;
use super::poll::{Led, Reads, Verdict, fresh, spare};
use super::poll_tests::{listed, owner, polled, serving, volume};
use super::records::{EventKind, Follow, Host, ShardRecord, VolumeId, VolumeRecord, VolumeState};
use super::retire::{Target, Trigger};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::store_tests::shard;

/// The follower's own `E` and the leading shard's, two unequal numbers so that neither stands in for the other.
const OWN: u32 = 9;
const UNDER: u32 = 4;

fn leader_shard() -> Shard {
    Shard::new(shard().get() + 1).unwrap()
}

fn ranged(record: ShardRecord, index: u8, under: u32) -> ShardRecord {
    ShardRecord {
        spare: None,
        follow: Some(Follow {
            leader: leader_shard(),
            range: Split::new(2, index).unwrap(),
            under,
        }),
        ..record
    }
}

/// The follower's record: `shard()`, range 1 of 2, followed under the leading shard's `E` of [`UNDER`].
fn follower() -> ShardRecord {
    ranged(
        ShardRecord {
            attempts: OWN,
            ..serving()
        },
        1,
        UNDER,
    )
}

fn leader() -> ShardRecord {
    ranged(
        ShardRecord {
            shard: leader_shard(),
            attempts: UNDER,
            ..serving()
        },
        0,
        0,
    )
}

/// The volume's record, which names the leading shard.
fn named(state: VolumeState) -> VolumeRecord {
    VolumeRecord {
        shard: Some(leader_shard()),
        ..volume(state, owner().host)
    }
}

fn verdict_of(
    own: Option<&ShardRecord>,
    led: Option<&ShardRecord>,
    held: Option<&VolumeRecord>,
    report: Result<(), NotSole>,
    ids: &[&str],
) -> Verdict {
    let listing = listed(ids);
    let followee = Followee::of(&follower()).unwrap();
    let reads = Reads {
        shard: own,
        volume: held,
        listed: Some(&listing),
        peers: &[],
        led: Some(Led {
            followee,
            leader: led,
        }),
    };
    polled(&owner(), Target::of(&follower()), report, &reads)
}

fn judged(
    own: Option<&ShardRecord>,
    led: Option<&ShardRecord>,
    held: Option<&VolumeRecord>,
) -> Verdict {
    verdict_of(own, led, held, Ok(()), &[owner().instance.as_str()])
}

/// A whole view goes on: the volume's record names the leading shard, whose record names the volume active at the
/// tenure the range was followed under. The same view with no leader's record beside it, as an owner of a whole
/// volume polls, retires on the name.
#[test]
fn a_follower_goes_on_over_a_volume_record_that_names_its_leading_shard() {
    let (own, led, held) = (follower(), leader(), named(VolumeState::Active));
    assert_eq!(
        judged(Some(&own), Some(&led), Some(&held)),
        Verdict::Continue
    );
    let alone = listed(&[owner().instance.as_str()]);
    let unled = Reads {
        shard: Some(&own),
        volume: Some(&held),
        listed: Some(&alone),
        peers: &[],
        led: None,
    };
    let verdict = polled(&owner(), Target::of(&own), Ok(()), &unled);
    assert!(
        matches!(&verdict, Verdict::Retire(retirement) if *retirement.trigger() == Trigger::VolumeState),
        "{verdict:?}"
    );
}

/// The leading shard's record at any other tenure, or with another volume active, deposes the follower, and so does
/// the range's own record at another tenure. The generation stands ahead of `E` in the pair: a record of the next
/// generation deposes at the very `E` the range was followed under.
#[test]
fn a_follower_is_deposed_by_its_leader_s_record_and_by_its_own() {
    let (own, led, held) = (follower(), leader(), named(VolumeState::Active));
    let next = ShardGeneration::new(led.generation.get() + 1).unwrap();
    let other = VolumeId::new("vol-0b").unwrap();
    let stranger = Host::new(owner().host.get() + 1).unwrap();
    let leaders = [
        (
            "a later tenure",
            ShardRecord {
                attempts: UNDER + 1,
                ..led
            },
        ),
        (
            "an earlier tenure",
            ShardRecord {
                attempts: UNDER - 1,
                ..led
            },
        ),
        (
            "the next generation at an equal E",
            ShardRecord {
                generation: next,
                ..led
            },
        ),
        (
            "another active volume",
            ShardRecord {
                active: other,
                ..led
            },
        ),
        (
            "another owner",
            ShardRecord {
                owner: stranger,
                ..led
            },
        ),
        ("the range's own record in its place", own),
    ];
    for (name, moved) in &leaders {
        let verdict = judged(Some(&own), Some(moved), Some(&held));
        assert_eq!(verdict, Verdict::Deposed, "{name}");
        assert_eq!(
            judged(None, Some(moved), Some(&held)),
            Verdict::Deposed,
            "{name}, own unread"
        );
        assert_eq!(
            judged(Some(&own), Some(moved), None),
            Verdict::Deposed,
            "{name}, volume unread"
        );
    }
    for moved in [
        ShardRecord {
            attempts: OWN + 1,
            ..own
        },
        ShardRecord {
            active: other,
            ..own
        },
    ] {
        assert_eq!(
            judged(Some(&moved), Some(&led), Some(&held)),
            Verdict::Deposed,
            "{moved:?}"
        );
    }
}

/// NO-OBSERVATION: a view that lacks any of the three records shows neither a clean view nor a trigger. A volume
/// record that reads retired or deleted deposes beside an unread leading shard's record, as it does beside an unread
/// own record of a whole volume's owner.
#[test]
fn a_follower_s_view_without_one_of_its_records_is_no_observation() {
    let (own, led, held) = (follower(), leader(), named(VolumeState::Active));
    for (own, led, held) in [
        (None, Some(&led), Some(&held)),
        (Some(&own), None, Some(&held)),
        (Some(&own), Some(&led), None),
        (None, None, Some(&held)),
        (None, None, None),
    ] {
        assert_eq!(
            judged(own, led, held),
            Verdict::Unobserved,
            "{own:?} {led:?} {held:?}"
        );
    }
    for state in [VolumeState::Retired, VolumeState::Deleted] {
        assert_eq!(
            judged(Some(&own), None, Some(&named(state))),
            Verdict::Deposed,
            "{state:?}"
        );
    }
}

/// What the volume's record, the Report and the listing show against the process reaches the follower as it reaches
/// the leading shard's owner: a third shard's name, a retired state, a foreign registrant and a foreign listing each
/// give the trigger, and the end of the host's attach withdraws.
#[test]
fn a_follower_judges_the_volume_as_its_leading_shard_s_owner_does() {
    let (own, led) = (follower(), leader());
    let clean = named(VolumeState::Active);
    let instance = owner().instance;
    let third = VolumeRecord {
        shard: Shard::new(99),
        ..clean.clone()
    };
    let itself = VolumeRecord {
        shard: Some(shard()),
        ..clean.clone()
    };
    let mut ended = clean.clone();
    ended.events[0].kind = EventKind::Ended;
    let foreign = "i-0eeeeeeeeeeeeeee0";
    let both = [instance.as_str(), foreign];
    type Row<'a> = (
        &'a VolumeRecord,
        Result<(), NotSole>,
        &'a [&'a str],
        Option<Trigger>,
    );
    let rows: [Row<'_>; 6] = [
        (&third, Ok(()), &both[..1], Some(Trigger::VolumeState)),
        (&itself, Ok(()), &both[..1], Some(Trigger::VolumeState)),
        (
            &named(VolumeState::Retired),
            Ok(()),
            &both[..1],
            Some(Trigger::VolumeState),
        ),
        (
            &clean,
            Err(NotSole::ForeignRegistrant),
            &both[..1],
            Some(Trigger::Report(NotSole::ForeignRegistrant)),
        ),
        (
            &clean,
            Ok(()),
            &both,
            Some(Trigger::Attachment(Mismatch::Foreign(foreign.to_owned()))),
        ),
        (&ended, Ok(()), &both[..1], None),
    ];
    for (held, report, ids, trigger) in rows {
        let verdict = verdict_of(Some(&own), Some(&led), Some(held), report, ids);
        match trigger {
            Some(trigger) => assert!(
                matches!(&verdict, Verdict::Retire(retirement) if *retirement.trigger() == trigger),
                "{trigger:?}: {verdict:?}"
            ),
            None => assert_eq!(verdict, Verdict::Withdraw),
        }
    }
}

/// HOLD-UNDER-NAMED-SHARD's one exception is the leading shard's record handed over by the reader: a reader with the
/// follower's record alone refuses the volume by name, whichever shard the volume's record names, and the spare and
/// fresh checks go on over no follower's record.
#[test]
fn a_reader_with_a_follower_s_record_alone_refuses_the_volume() {
    let (own, led) = (follower(), leader());
    for name in [None, Some(leader_shard()), Some(shard()), Shard::new(99)] {
        let held = VolumeRecord {
            shard: name,
            ..named(VolumeState::Active)
        };
        assert_eq!(
            volume_state(&own, &held),
            Err(VolumeMismatch::ForeignShard),
            "{name:?}"
        );
    }
    let held = named(VolumeState::Active);
    assert_eq!(volume_state(&led, &held), Ok(VolumeState::Active));
    assert_eq!(ruling(&own, Some(&led)), Some(&led));
    assert_eq!(ruling(&own, None), None);
    assert_eq!(ruling(&own, Some(&own)), None);
    assert_eq!(
        ruling(&led, None),
        Some(&led),
        "the leading shard's record rules itself"
    );
    let whole = serving();
    assert_eq!(ruling(&whole, None), Some(&whole));
    let alone = listed(&[owner().instance.as_str()]);
    let first = ShardRecord { attempts: 0, ..own };
    let reads = |shard| Reads {
        shard: Some(shard),
        volume: Some(&held),
        listed: Some(&alone),
        peers: &[],
        led: None,
    };
    assert_ne!(fresh(&owner(), &reads(&first)), Verdict::Continue);
    assert_ne!(spare(&owner(), &reads(&own)), Verdict::Continue);
}
