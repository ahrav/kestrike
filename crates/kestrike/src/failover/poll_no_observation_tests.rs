//! NO-OBSERVATION: a source whose read returned no value, a volume record of another volume, an unreadable
//! Report and an empty listing contribute no evidence. Such a source neither vetoes a trigger or a deposition another
//! source shows nor moves state by itself. A check with no trigger and an unobserved source is `Verdict::Unobserved`,
//! and so is a spare or fresh check without the shard record, which evaluates no other source.
//!
//! Every test starts from the reads of one check in which each source is read. Those reads show the desired state; in
//! the retirement test the listing also holds one foreign attachment, and in the deposition test the shard record
//! deposes the holder. A case replaces one or more sources by sources that are no observation, or none in the first
//! case of those two tests, and compares the verdict with the one the rule names. The last case of the spare check and
//! of the fresh check in the unobserved test leaves the shard record unread beside a foreign listed attachment and the
//! holder's own retired record, two sources that would retire or depose the holder if the check evaluated them. The
//! last unobserved case of the owner's poll passes another volume's record beside a Report that lists one registrant
//! the record does not enroll, which would retire the holder if the record were its own. The case behind it is the
//! control of that Report: beside the holder's own record the same Report retires the holder. The owner's poll serves
//! `vol-0a` at `E = 1` with one bound standby attached; the spare check holds `vol-0b` as the shard's spare; the fresh
//! check holds `vol-0a` at `E = 0`. A record of another volume is the check's own record under the ID `vol-0c`: once as
//! it is, and once retired with a layout below the floor, which would retire or depose the holder if it were judged.
//! The control test runs the three checks on the full reads that show the desired state and sees them continue.

use super::attachments::{InstanceId, Mismatch, Peer};
use super::evidence::NotSole;
use super::evidence_tests::entry;
use super::poll::{Holder, Reads, Verdict, fresh, poll, spare};
use super::poll_tests::{
    FOREIGN, STANDBY, idle, listed, own_entry, own_pair, owner, polled, report_of, retired,
    serving, standby, standby_host, standby_pair, volume, wide,
};
use super::records::{
    AttachmentEvent, ERA, EventKind, Layout, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use super::retire::{Role, Target, Trigger};
use crate::storage::store_tests::record;

/// One case: what it replaced, the verdict the check returned and the verdict the rule names.
type Case = (String, Verdict, Verdict);

#[unit_fixture]
/// The cases whose verdict differs from the rule's, one line each.
fn refuted(cases: Vec<Case>) -> Vec<String> {
    cases
        .into_iter()
        .filter(|(_, got, want)| got != want)
        .map(|(what, got, want)| format!("{what}: got {got:?}, the rule names {want:?}"))
        .collect()
}

#[unit_fixture]
/// `record` under the ID of a volume no shard record of these tests names.
fn of_another_volume(record: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        volume: VolumeId::new("vol-0c").unwrap(),
        ..record.clone()
    }
}

#[unit_fixture]
/// `record` under another volume's ID, retired and with a layout below the floor.
fn retired_elsewhere(record: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Retired,
        layout: Layout {
            units: 9,
            ..record.layout
        },
        ..of_another_volume(record)
    }
}

#[unit_fixture]
/// The retirement a listing that holds `FOREIGN` requests for `holder`'s volume in `role` under `target`.
fn foreign_retires(holder: &Holder, role: Role, target: Target) -> Verdict {
    let trigger = Trigger::Attachment(Mismatch::Foreign(FOREIGN.to_owned()));
    retired(holder, role, target, trigger)
}

/// The owner's fixtures: the holder, its shard record at `E = 1`, its bound standby, and its volume record with the
/// owner's and the standby's live attach.
struct Owner {
    holder: Holder,
    shard: ShardRecord,
    peers: [Peer; 1],
    clean: VolumeRecord,
    own: Vec<String>,
    foreign: Vec<String>,
    standby_alone: Vec<String>,
}

impl Owner {
    fn new() -> Self {
        let holder = owner();
        let peer = Peer {
            host: standby_host(),
            instance: InstanceId::new(STANDBY).unwrap(),
        };
        let attach = |seq, host| AttachmentEvent {
            seq,
            kind: EventKind::Attach,
            host,
            era: ERA,
            instance: None,
        };
        Self {
            holder,
            shard: serving(),
            peers: [peer],
            clean: VolumeRecord {
                next: 2,
                events: vec![attach(0, holder.host), attach(1, peer.host)],
                ..volume(VolumeState::Active, holder.host)
            },
            own: listed(&[holder.instance.as_str(), STANDBY]),
            foreign: listed(&[holder.instance.as_str(), FOREIGN]),
            standby_alone: listed(&[STANDBY]),
        }
    }

    #[unit_fixture]
    fn full(&self) -> Reads<'_> {
        Reads {
            shard: Some(&self.shard),
            volume: Some(&self.clean),
            listed: Some(&self.own),
            peers: &self.peers,
        }
    }
}

/// The standby's fixtures: the holder of the shard's spare and the spare's fresh volume record.
struct Standby {
    holder: Holder,
    shard: ShardRecord,
    idle: VolumeRecord,
    own: Vec<String>,
    foreign: Vec<String>,
}

impl Standby {
    fn new() -> Self {
        let holder = standby();
        Self {
            holder,
            shard: record(),
            idle: idle(),
            own: listed(&[holder.instance.as_str()]),
            foreign: listed(&[holder.instance.as_str(), FOREIGN]),
        }
    }

    #[unit_fixture]
    fn full(&self) -> Reads<'_> {
        Reads {
            shard: Some(&self.shard),
            volume: Some(&self.idle),
            listed: Some(&self.own),
            peers: &[],
        }
    }
}

/// The fresh path's fixtures: the owner's holder at `E = 0` and its volume record with its one attach.
struct Fresh {
    holder: Holder,
    shard: ShardRecord,
    clean: VolumeRecord,
    own: Vec<String>,
    foreign: Vec<String>,
}

impl Fresh {
    fn new() -> Self {
        let holder = owner();
        Self {
            holder,
            shard: record(),
            clean: volume(VolumeState::Active, holder.host),
            own: listed(&[holder.instance.as_str()]),
            foreign: listed(&[holder.instance.as_str(), FOREIGN]),
        }
    }

    #[unit_fixture]
    fn full(&self) -> Reads<'_> {
        Reads {
            shard: Some(&self.shard),
            volume: Some(&self.clean),
            listed: Some(&self.own),
            peers: &[],
        }
    }
}

/// The control: with every source read and showing the desired state, each check continues, so each `Unobserved`
/// below comes from the sources its case replaced.
#[test]
fn a_full_clean_observation_continues_every_check() {
    let (o, s, f) = (Owner::new(), Standby::new(), Fresh::new());
    let target = Target::of(&o.shard);
    let failed = refuted(vec![
        (
            "the owner's poll".to_owned(),
            polled(&o.holder, target, Ok(()), &o.full()),
            Verdict::Continue,
        ),
        (
            "the spare check".to_owned(),
            spare(&s.holder, &s.full()),
            Verdict::Continue,
        ),
        (
            "the fresh check".to_owned(),
            fresh(&f.holder, &f.full()),
            Verdict::Continue,
        ),
    ]);
    assert!(failed.is_empty(), "{failed:#?}");
}

/// NO-OBSERVATION for the owner's poll: with no trigger, each of an unread shard record, an unread volume record,
/// another volume's record, an unreadable Report, an unread listing, an empty listing and a listing that holds the
/// bound standby without the own record is `Unobserved`. Another volume's retired record is no observation without
/// the shard record either, where the holder's own retired record would depose it. Another volume's record is no
/// observation of the registrants either: beside it, a Report in which the own pair holds beside one registrant the
/// record does not enroll is `Unobserved`, where the same record under the holder's own ID would retire on that
/// registrant. The control is the last case: the same Report beside the holder's own record retires on
/// `ForeignRegistrant`, so the case before it is `Unobserved` for the record's ID alone.
#[test]
fn the_owners_poll_is_unobserved_on_each_source_that_is_no_observation() {
    let o = Owner::new();
    let target = Target::of(&o.shard);
    let full = o.full();
    let (other, gone) = (of_another_volume(&o.clean), retired_elsewhere(&o.clean));
    let sources = [
        (
            "an unread shard record",
            Reads {
                shard: None,
                ..full
            },
        ),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "another volume's retired record without the shard record",
            Reads {
                shard: None,
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
        (
            "a listing without the own record",
            Reads {
                listed: Some(&o.standby_alone),
                ..full
            },
        ),
        (
            "a listing without the own record and an unread volume record",
            Reads {
                volume: None,
                listed: Some(&o.standby_alone),
                ..full
            },
        ),
    ];
    let mut cases: Vec<Case> = sources
        .iter()
        .map(|(what, reads)| {
            (
                (*what).to_owned(),
                polled(&o.holder, target, Ok(()), reads),
                Verdict::Unobserved,
            )
        })
        .collect();
    cases.push((
        "an unreadable Report".to_owned(),
        polled(&o.holder, target, Err(NotSole::Unreadable), &full),
        Verdict::Unobserved,
    ));
    let beside = [own_entry(), entry(2, standby_pair(), false)];
    let reads = Reads {
        volume: Some(&other),
        ..full
    };
    cases.push((
        "an unrecorded registrant beside another volume's record".to_owned(),
        poll(
            &o.holder,
            target,
            own_pair(),
            Some(0),
            Ok(&report_of(&beside)),
            &reads,
            &wide(),
        ),
        Verdict::Unobserved,
    ));
    cases.push((
        "control: the same Report beside the holder's own record".to_owned(),
        poll(
            &o.holder,
            target,
            own_pair(),
            Some(0),
            Ok(&report_of(&beside)),
            &full,
            &wide(),
        ),
        retired(
            &o.holder,
            Role::Active,
            target,
            Trigger::Report(NotSole::ForeignRegistrant),
        ),
    ));
    let failed = refuted(cases);
    assert!(failed.is_empty(), "{failed:#?}");
}

/// NO-OBSERVATION for the spare and the fresh check: with no trigger, each of an unread volume record, another
/// volume's record, an unread listing and an empty listing is `Unobserved`. Without the shard record the check
/// evaluates no other source, so it is `Unobserved` beside a foreign listed attachment and the holder's own retired
/// record too.
#[test]
fn the_spare_and_fresh_checks_are_unobserved_on_each_source_that_is_no_observation() {
    let (s, f) = (Standby::new(), Fresh::new());
    let mut cases: Vec<Case> = Vec::new();
    let (other, gone) = (of_another_volume(&s.idle), retired_elsewhere(&s.idle));
    let retired_own = VolumeRecord {
        state: VolumeState::Retired,
        ..s.idle.clone()
    };
    let full = s.full();
    for (what, reads) in [
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
        (
            "an unread shard record",
            Reads {
                shard: None,
                ..full
            },
        ),
        (
            "an unread shard record beside a foreign attachment and the holder's own retired record",
            Reads {
                shard: None,
                volume: Some(&retired_own),
                listed: Some(&s.foreign),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the spare check, {what}"),
            spare(&s.holder, &reads),
            Verdict::Unobserved,
        ));
    }
    let (other, gone) = (of_another_volume(&f.clean), retired_elsewhere(&f.clean));
    let retired_own = VolumeRecord {
        state: VolumeState::Retired,
        ..f.clean.clone()
    };
    let full = f.full();
    for (what, reads) in [
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
        (
            "an unread shard record",
            Reads {
                shard: None,
                ..full
            },
        ),
        (
            "an unread shard record beside a foreign attachment and the holder's own retired record",
            Reads {
                shard: None,
                volume: Some(&retired_own),
                listed: Some(&f.foreign),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the fresh check, {what}"),
            fresh(&f.holder, &reads),
            Verdict::Unobserved,
        ));
    }
    let failed = refuted(cases);
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A source that is no observation vetoes no trigger: beside a foreign listed attachment, each check requests the
/// retirement the listing alone requests, for the holder's volume, in its role and under its `(g, owner, E)`. The
/// owner's poll takes its target from its caller, so it retires without the shard record as well.
#[test]
fn a_source_that_is_no_observation_leaves_a_foreign_attachments_retirement() {
    let (o, s, f) = (Owner::new(), Standby::new(), Fresh::new());
    let mut cases: Vec<Case> = Vec::new();

    let target = Target::of(&o.shard);
    let want = foreign_retires(&o.holder, Role::Active, target);
    let (other, gone) = (of_another_volume(&o.clean), retired_elsewhere(&o.clean));
    let full = Reads {
        listed: Some(&o.foreign),
        ..o.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread shard record",
            Reads {
                shard: None,
                ..full
            },
        ),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "another volume's retired record without the shard record",
            Reads {
                shard: None,
                volume: Some(&gone),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the owner's poll, {what}"),
            polled(&o.holder, target, Ok(()), &reads),
            want.clone(),
        ));
    }
    cases.push((
        "the owner's poll, an unreadable Report".to_owned(),
        polled(&o.holder, target, Err(NotSole::Unreadable), &full),
        want,
    ));

    let want = foreign_retires(&s.holder, Role::Spare, Target::of(&s.shard));
    let (other, gone) = (of_another_volume(&s.idle), retired_elsewhere(&s.idle));
    let full = Reads {
        listed: Some(&s.foreign),
        ..s.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the spare check, {what}"),
            spare(&s.holder, &reads),
            want.clone(),
        ));
    }

    let want = foreign_retires(&f.holder, Role::Active, Target::of(&f.shard));
    let (other, gone) = (of_another_volume(&f.clean), retired_elsewhere(&f.clean));
    let full = Reads {
        listed: Some(&f.foreign),
        ..f.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the fresh check, {what}"),
            fresh(&f.holder, &reads),
            want.clone(),
        ));
    }
    let failed = refuted(cases);
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A source that is no observation vetoes no deposition: beside a shard record that names the holder under another
/// `E`, with no spare, or past `E = 0`, each check is `Deposed` and requests nothing.
#[test]
fn a_source_that_is_no_observation_leaves_a_deposing_shard_records_verdict() {
    let (o, s, f) = (Owner::new(), Standby::new(), Fresh::new());
    let mut cases: Vec<Case> = Vec::new();

    let target = Target::of(&o.shard);
    let bumped = ShardRecord {
        attempts: o.shard.attempts + 1,
        ..o.shard
    };
    let (other, gone) = (of_another_volume(&o.clean), retired_elsewhere(&o.clean));
    let full = Reads {
        shard: Some(&bumped),
        ..o.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
        (
            "a listing without the own record",
            Reads {
                listed: Some(&o.standby_alone),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the owner's poll, {what}"),
            polled(&o.holder, target, Ok(()), &reads),
            Verdict::Deposed,
        ));
    }
    cases.push((
        "the owner's poll, an unreadable Report".to_owned(),
        polled(&o.holder, target, Err(NotSole::Unreadable), &full),
        Verdict::Deposed,
    ));

    let dropped = ShardRecord {
        spare: None,
        ..s.shard
    };
    let (other, gone) = (of_another_volume(&s.idle), retired_elsewhere(&s.idle));
    let full = Reads {
        shard: Some(&dropped),
        ..s.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the spare check, {what}"),
            spare(&s.holder, &reads),
            Verdict::Deposed,
        ));
    }

    let attempted = ShardRecord {
        attempts: 1,
        ..f.shard
    };
    let (other, gone) = (of_another_volume(&f.clean), retired_elsewhere(&f.clean));
    let full = Reads {
        shard: Some(&attempted),
        ..f.full()
    };
    for (what, reads) in [
        ("every other source read", full),
        (
            "an unread volume record",
            Reads {
                volume: None,
                ..full
            },
        ),
        (
            "another volume's record",
            Reads {
                volume: Some(&other),
                ..full
            },
        ),
        (
            "another volume's retired record",
            Reads {
                volume: Some(&gone),
                ..full
            },
        ),
        (
            "an unread listing",
            Reads {
                listed: None,
                ..full
            },
        ),
        (
            "an empty listing",
            Reads {
                listed: Some(&[]),
                ..full
            },
        ),
    ] {
        cases.push((
            format!("the fresh check, {what}"),
            fresh(&f.holder, &reads),
            Verdict::Deposed,
        ));
    }
    let failed = refuted(cases);
    assert!(failed.is_empty(), "{failed:#?}");
}
