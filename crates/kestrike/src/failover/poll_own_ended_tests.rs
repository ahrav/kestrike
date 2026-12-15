//! [`own_ended`], the rule ENDED-GRANTS-NOTHING applies to a holder's own attach: each of its three clauses decides
//! alone, over a record the codec admits, and none of them reads the record's state.

use super::poll::own_ended;
use super::poll_tests::{enrolled, own_pair, owner, standby_host, volume, with_events};
use super::records::{EventKind, Record, VolumeRecord, VolumeState};

const STATES: [VolumeState; 5] = [
    VolumeState::Provisioning,
    VolumeState::Fresh,
    VolumeState::Active,
    VolumeState::Retired,
    VolumeState::Deleted,
];

/// Four records, each judged under every state a volume record takes. The first keeps the own pair on the host's
/// live attach, and the rule is false with or without the admission's entry. Each of the others makes one clause
/// true and the other two false or unread: an ended own entry judged with no own pair; an own pair pinned to an
/// ended entry beside the host's later live attach, judged with no admission entry; and an admission entry that
/// left the record, with no entry of the host and no pair of it retained.
#[test]
fn each_clause_of_the_own_ended_rule_decides_alone_under_every_record_state() {
    let holder = owner();
    let (host, pair) = (holder.host, own_pair());
    let active = volume(VolumeState::Active, host);

    let live = enrolled(&active, &[(host, pair, 0)]);

    let ended = with_events(&active, &[(EventKind::Ended, host)]);
    assert!(ended.ended(host));

    let behind = enrolled(
        &with_events(
            &active,
            &[(EventKind::Ended, host), (EventKind::Attach, host)],
        ),
        &[(host, pair, 0)],
    );
    assert!(!behind.ended(host));
    assert_eq!(behind.pinned_attach(host, pair), Some(0));
    assert_eq!(behind.live(host), Some(1));

    let mut left = with_events(
        &active,
        &[
            (EventKind::Attach, standby_host()),
            (EventKind::Attach, host),
        ],
    );
    left.events.pop();
    assert!(!left.ended(host));
    assert_eq!(left.pinned_attach(host, pair), None);
    assert_eq!((left.event(1), left.next), (None, 2));

    let cases = [
        (
            "the live attach, admitted",
            &live,
            Some((pair, Some(0))),
            false,
        ),
        ("the live attach, no own pair", &live, None, false),
        ("an ended own entry", &ended, None, true),
        (
            "a pair pinned behind the live attach",
            &behind,
            Some((pair, None)),
            true,
        ),
        (
            "an admission entry that left",
            &left,
            Some((pair, Some(1))),
            true,
        ),
    ];
    for state in STATES {
        for (case, record, own, expected) in cases {
            let record = VolumeRecord {
                state,
                ..record.clone()
            };
            assert_eq!(
                <VolumeRecord as Record>::decode(&Record::encode(&record)),
                Ok(record.clone()),
                "{case} under {state:?}: the codec admits the record"
            );
            assert_eq!(
                own_ended(&holder, &record, &own),
                expected,
                "{case} under {state:?}"
            );
        }
    }
}
