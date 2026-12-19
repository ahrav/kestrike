//! A standing suffix refusal blocks fill admission: the owner answers the BEGIN with one PUT ERROR
//! `ObjectPressure`. The census's live count and `put_report().begun` both remain zero.

use crate::storage::SuffixRefusal;

use super::frame::{Kind, Status};
use super::owner_tests::PRINCIPALS;
use super::put_tests::{error, request, scene};

/// `Reply` carries a status exactly when its kind is `Kind::PutError`.
type Reply = (Kind, Option<Status>);

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// `standing` records `Storage::suffix_refusal()` before BEGIN injection.
    standing: Option<SuffixRefusal>,
    replies: Vec<Reply>,
    live: u32,
    begun: u64,
    refused_other: u64,
}

fn run(required: bool) -> Seen {
    let mut seen = None;
    scene(&PRINCIPALS, |mut scene| {
        if required {
            scene
                .storage
                .with_suffix(|log| log.require())
                .expect("the scene holds no capture guard");
        }
        let standing = scene.storage.suffix_refusal();
        let begin = scene.frame(0, Kind::PutBegin, request(1, 1), 6, |_| {});
        scene.inject(0, &begin);
        scene.turns(4);
        let replies = scene
            .replies(0)
            .iter()
            .map(|header| (header.kind, error(header)))
            .collect();
        let report = scene.owner.put_report();
        seen = Some(Seen {
            standing,
            replies,
            live: scene.live(),
            begun: report.begun,
            refused_other: report.refused_other,
        });
    });
    seen.expect("the scene ran its body")
}

#[test]
fn a_begin_over_a_suffix_log_that_refuses_every_record_is_refused_object_pressure() {
    assert_eq!(
        run(true),
        Seen {
            standing: Some(SuffixRefusal::Closed),
            replies: vec![(Kind::PutError, Some(Status::ObjectPressure))],
            live: 0,
            begun: 0,
            refused_other: 1,
        },
        "the BEGIN draws one ObjectPressure and grants nothing"
    );
}

#[test]
fn the_same_begin_over_a_suffix_log_with_no_standing_refusal_is_granted() {
    assert_eq!(
        run(false),
        Seen {
            standing: None,
            replies: vec![(Kind::PutAuthority, None)],
            live: 1,
            begun: 1,
            refused_other: 0,
        },
        "the BEGIN is granted PUT AUTHORITY and counted"
    );
}
