//! Which shard view observations clear an owner's serving judgment.
//!
//! A read that returned no value, a store outage, is no evidence; a read that returned a
//! value contradicting the view clears it, an accepted shard read naming another active volume included.
//!
//! The scenario drives an `Owner` through `Owner::observe_shard_view` and checks the Holder reply the owner
//! sends to an authentic WHO HOLDS, read from the link. One observation in which the shard read names the own
//! volume `vol-0a` active under the tenure and the own-volume read returns it Active gives the owner its
//! serving judgment: the Holder reply asserts REPORT, SERVING and LIVE. That is the premise of every test.
//!
//! The clearing: one observation in which the shard read returned no value and the volume read
//! returned another volume's record, `vol-0b`, clears the serving judgment. The tenure is not withdrawn and
//! the reply still names it and the own volume Active, so the cleared bits come from the judgment alone and
//! not from a withdrawal or a retirement. After the clearing a lone confirming shard read sets no bit, and an
//! observation in which both reads return a confirming value sets all three again.
//!
//! The counterparts run the same steps without the contradicting volume read: an observation with both reads
//! lost, and a lone confirming shard read beside a lost volume read, each keep the three bits.

use super::frame::{Kind, parse};
use super::owner_tenure_tests::{
    Holder, install_view, observe, query_body, session_header, shard_at, token, volume_record,
};
use super::owner_tests::PRINCIPALS;
use super::owner_view::tenure_of;
use super::ownership::{OwnershipBody, Shard, Validity, VolumeState as WireState};
use super::put_tests::{Scene, request, scene};
use crate::failover::records::{ShardRecord, VolumeRecord, VolumeState};
use crate::storage::Crc32c;

/// The own volume of every observation of `owner_tenure_tests::observe`.
const OWN: &str = "vol-0a";

/// Another volume, whose record contradicts a view that holds the own volume active.
const OTHER: &str = "vol-0b";

/// The Holder reply that asserts the serving judgment for the scene's tenure.
fn serving(scene: &Scene<'_, '_>) -> Holder {
    Holder {
        bits: Validity::ALL,
        ..unjudged(scene)
    }
}

/// The Holder reply of an owner whose tenure stands and whose own volume is not retired, without the judgment.
fn unjudged(scene: &Scene<'_, '_>) -> Holder {
    Holder {
        bits: 0,
        volume: Some((OWN.to_owned(), WireState::Active)),
        tenure: Some(tenure_of(token(scene))),
    }
}

#[unit_fixture]
/// The shard record that names the own volume active under the scene's tenure.
fn confirming(scene: &Scene<'_, '_>) -> ShardRecord {
    let token = token(scene);
    shard_at(token, token.generation.get(), token.epoch.get() / 2)
}

#[unit_fixture]
/// One observation of the two reads, each `None` when the read returned no value.
fn observation(
    scene: &mut Scene<'_, '_>,
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
) {
    let exhid = token(scene).exhid;
    observe(scene, shard, volume, exhid);
}

/// Sends one authentic WHO HOLDS for the scene's shard from peer 0 and returns what the owner's Holder reply asserts,
/// or why no single Holder reply came back.
fn holder(scene: &mut Scene<'_, '_>) -> Result<Holder, String> {
    let body = query_body(Kind::WhoHolds, token(scene).shard, None);
    let header = session_header(scene, 0, Kind::WhoHolds, body.len());
    scene.inject_edited(0, &header, &body, |_| {});
    scene.polls(1);
    scene.nets[0].borrow_mut().clear(1);
    scene.turns(2);
    let crc = Crc32c::detect();
    let mut replies = Vec::new();
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        let ownership =
            parse(crc, bytes, false).is_ok_and(|frame| frame.header().kind.is_ownership());
        if ownership {
            replies.push(bytes.to_vec());
        }
        !ownership
    });
    let [reply] = replies.as_slice() else {
        return Err(format!(
            "{} ownership replies to one WHO HOLDS",
            replies.len()
        ));
    };
    let frame =
        parse(crc, reply, false).map_err(|error| format!("the reply did not parse: {error:?}"))?;
    if frame.header().kind != Kind::Holder {
        return Err(format!("the reply is a {:?}", frame.header().kind));
    }
    let body = OwnershipBody::decode(Kind::Holder, frame.raw_body())
        .map_err(|error| format!("the Holder body did not decode: {error:?}"))?;
    Ok(Holder {
        bits: body.validity.bits(),
        volume: body
            .volume
            .map(|volume| (volume.name.to_owned(), volume.state)),
        tenure: body.tenure,
    })
}

/// A scene whose owner holds its serving judgment: one observation in which both reads returned a confirming value,
/// after which the Holder reply asserts REPORT, SERVING and LIVE. A scene that does not get there fails as a premise.
fn judged(body: impl FnOnce(Scene<'_, '_>)) {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let answer = holder(&mut scene);
        assert_eq!(
            answer,
            Ok(serving(&scene)),
            "PREMISE own-read-sets-judgment: an observation whose two reads confirm the view did not give the owner \
             a Holder reply asserting REPORT, SERVING and LIVE"
        );
        body(scene);
    });
}

/// The premise that no step so far withdrew the tenure, so a cleared bit is the judgment's.
fn standing(scene: &Scene<'_, '_>, after: &str) {
    let report = scene.owner.authority_report();
    assert!(
        report.withdrawal.is_none(),
        "PREMISE tenure-stands: the tenure is withdrawn after {after}: {:?}",
        report.withdrawal
    );
}

/// The clearing. The shard read returned no value and the own-volume read returned another volume's record:
/// the returned read contradicts the view, so the Holder reply asserts no validity bit, whatever the lost shard
/// read would have said. A lone confirming shard read after it sets none, and both reads confirming set all three.
#[test]
fn a_contradicting_volume_read_beside_a_lost_shard_read_clears_the_judgment() {
    judged(|mut scene| {
        observation(
            &mut scene,
            None,
            Some(volume_record(OTHER, VolumeState::Active)),
        );
        standing(&scene, "a lost shard read beside another volume's record");
        let answer = holder(&mut scene);
        assert_eq!(
            answer,
            Ok(unjudged(&scene)),
            "a returned own-volume read that contradicts the view, another volume's record beside a shard \
             read that returned no value, must clear the serving judgment: the Holder reply still asserts validity \
             bits {:#05b}",
            answer.as_ref().map_or(0, |holder| holder.bits)
        );

        let record = confirming(&scene);
        observation(&mut scene, Some(record), None);
        standing(&scene, "a lone confirming shard read");
        let answer = holder(&mut scene);
        assert_eq!(
            answer,
            Ok(unjudged(&scene)),
            "after the clearing a lone confirming shard read, beside a volume read that returned no value, \
             must set no validity bit"
        );

        observation(
            &mut scene,
            Some(record),
            Some(volume_record(OWN, VolumeState::Active)),
        );
        standing(&scene, "an observation whose two reads confirm the view");
        let answer = holder(&mut scene);
        assert_eq!(
            answer,
            Ok(serving(&scene)),
            "an observation whose two reads confirm the view sets the judgment again, so the clearing above was \
             the judgment's and nothing lasting"
        );
    });
}

/// The same clearing whatever state the other volume's record carries: the record contradicts the view by naming
/// another volume, and the own volume's Retired record, which clears by another path, is not among them.
#[test]
fn a_contradicting_volume_read_clears_in_every_state_of_the_other_record() {
    for state in [
        VolumeState::Provisioning,
        VolumeState::Fresh,
        VolumeState::Active,
        VolumeState::Retired,
        VolumeState::Deleted,
    ] {
        judged(|mut scene| {
            observation(&mut scene, None, Some(volume_record(OTHER, state)));
            standing(&scene, "a lost shard read beside another volume's record");
            let answer = holder(&mut scene);
            assert_eq!(
                answer,
                Ok(unjudged(&scene)),
                "another volume's {state:?} record beside a shard read that returned no value must clear \
                 the serving judgment and leave the own volume Active under the standing tenure"
            );
        });
    }
}

/// The counterpart: the same steps with the volume read lost too. A read that returned no value is no evidence, so the
/// Holder reply keeps the three bits, over one such observation and over several.
#[test]
fn an_observation_with_both_reads_lost_keeps_the_judgment() {
    judged(|mut scene| {
        for observations in 1..=3 {
            observation(&mut scene, None, None);
            standing(&scene, "an observation with both reads lost");
            let answer = holder(&mut scene);
            assert_eq!(
                answer,
                Ok(serving(&scene)),
                "a store outage is no evidence: {observations} observations with both reads lost must \
                 keep REPORT, SERVING and LIVE"
            );
        }
    });
}

/// The counterpart: a lone confirming shard read beside a lost volume read keeps a judgment that stands, as the lone
/// read after the clearing sets none.
#[test]
fn a_lone_confirming_shard_read_keeps_the_judgment() {
    judged(|mut scene| {
        let record = confirming(&scene);
        observation(&mut scene, Some(record), None);
        standing(&scene, "a lone confirming shard read");
        let answer = holder(&mut scene);
        assert_eq!(
            answer,
            Ok(serving(&scene)),
            "a confirming shard read beside a volume read that returned no value contradicts nothing and \
             must keep REPORT, SERVING and LIVE"
        );
    });
}

/// HOLD-UNDER-NAMED-SHARD at the owner's view: an own-volume read that returns the own volume's Active record naming
/// another shard than the view's contradicts the view. Beside a confirming shard read the Holder reply asserts no
/// validity bit while the tenure stands and the own volume still reads Active, so the cleared bits are the
/// judgment's, and the owner's poll, which reads both records, retires the volume. Beside a shard read that
/// returned no value the poll judges no pair of records, and the view reads the record as it reads a retired one:
/// the owner withdraws `Flipped` with no flip request, its gate refuses, the reply names the own volume Retired
/// with no validity bit, and a PUT BEGIN behind it is answered with no authority, so the owner admits no fill. The
/// same record with no shard named, as a shard's first volume has it, and with the view's own shard named keeps
/// REPORT, SERVING and LIVE under the same two observations, and a PUT BEGIN behind it is answered with its
/// authority.
#[test]
fn an_own_volume_record_that_names_another_shard_clears_the_judgment() {
    use crate::failover::serving::{Cause, State};
    for shard_read in [true, false] {
        judged(|mut scene| {
            let record = confirming(&scene);
            let another = Shard::new(record.shard.get() + 1).unwrap();
            let named = |shard| VolumeRecord {
                shard,
                ..volume_record(OWN, VolumeState::Active)
            };
            let beside = shard_read.then_some(record);
            for kept in [None, Some(record.shard)] {
                observation(&mut scene, beside, Some(named(kept)));
                standing(&scene, "an own-volume record of the view's shard");
                assert_eq!(
                    holder(&mut scene),
                    Ok(serving(&scene)),
                    "naming {kept:?}, shard read {shard_read}: the record contradicts nothing"
                );
            }
            observation(&mut scene, beside, Some(named(Some(another))));
            if shard_read {
                standing(&scene, "an own-volume record that names another shard");
                assert_eq!(
                    holder(&mut scene),
                    Ok(unjudged(&scene)),
                    "a volume of another shard is not this view's active volume"
                );
                return;
            }
            let report = scene.owner.authority_report();
            assert_eq!(
                (report.state, report.withdrawal, report.flip),
                (State::Withdrawn, Some(Cause::Flipped), None),
                "the name beside a lost shard read withdraws with no flip request"
            );
            assert!(report.refusal.is_some(), "the gate refuses: {report:?}");
            let retired = Holder {
                volume: Some((OWN.to_owned(), WireState::Retired)),
                ..unjudged(&scene)
            };
            assert_eq!(holder(&mut scene), Ok(retired));
        });
    }
    for foreign in [false, true] {
        judged(|mut scene| {
            let own = confirming(&scene).shard;
            let named = match foreign {
                true => Shard::new(own.get() + 1).unwrap(),
                false => own,
            };
            let volume = VolumeRecord {
                shard: Some(named),
                ..volume_record(OWN, VolumeState::Active)
            };
            observation(&mut scene, None, Some(volume));
            let begin = scene.frame(0, Kind::PutBegin, request(1, 1), 5, |_| {});
            scene.inject(0, &begin);
            scene.turns(4);
            let authorities = (scene.replies(0).iter())
                .filter(|reply| reply.kind == Kind::PutAuthority)
                .count();
            assert_eq!(
                authorities,
                usize::from(!foreign),
                "another shard's name {foreign}: the PUT authorities one BEGIN is answered with"
            );
        });
    }
}
