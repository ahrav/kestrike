//! The keeper of an ended child's unpublished final status, [`Unpublished`]: what it keeps at an end and for
//! which incarnation it hands a status out.

use super::table_tests::{S, inc};
use super::{Event, Unpublished};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::link::Status;
use crate::net::ownership::Shard;

/// The final status of incarnation `of`, held.
fn held(of: u64) -> Box<Status> {
    let volume = VolumeId::new("vol-1").unwrap();
    let run = (1, inc(of));
    Box::new(Status::idle(
        Shard::new(1).unwrap(),
        volume,
        run,
        Phase::Held,
    ))
}

/// A keeper holds nothing before any end. The end of a child that returned its final status unpublished
/// names that status's incarnation in its event, and the keeper then hands the status out for that
/// incarnation and for no other.
#[test]
fn a_publish_for_the_kept_incarnation_gets_the_status_and_one_for_another_gets_none() {
    let mut keeper = Unpublished::new();
    assert_eq!(keeper.status(inc(7)), None);
    let label = Some(Ended::Held);
    let event = keeper.end(5 * S, label, Some(held(7)));
    let stated = Event::End {
        now_us: 5 * S,
        label,
        unpublished: Some(inc(7)),
    };
    assert_eq!(event, stated);
    assert_eq!(keeper.status(inc(7)), Some(&*held(7)));
    assert_eq!(keeper.status(inc(6)), None);
    assert_eq!(keeper.status(inc(8)), None);
    // Handing the status out keeps it for the next try.
    assert_eq!(keeper.status(inc(7)), Some(&*held(7)));
}

/// A new end replaces what the keeper held: the earlier incarnation's status is gone and the later one's is
/// handed out.
#[test]
fn a_new_end_replaces_the_kept_status() {
    let mut keeper = Unpublished::new();
    keeper.end(5 * S, None, Some(held(7)));
    let event = keeper.end(9 * S, None, Some(held(8)));
    let stated = Event::End {
        now_us: 9 * S,
        label: None,
        unpublished: Some(inc(8)),
    };
    assert_eq!(event, stated);
    assert_eq!(keeper.status(inc(7)), None);
    assert_eq!(keeper.status(inc(8)), Some(&*held(8)));
}

/// An end with no unpublished status names none in its event and leaves the keeper with none, the status of
/// an earlier end included.
#[test]
fn an_end_with_no_status_leaves_none() {
    let mut keeper = Unpublished::new();
    keeper.end(5 * S, None, Some(held(7)));
    let label = Some(Ended::Stopped);
    let event = keeper.end(9 * S, label, None);
    let stated = Event::End {
        now_us: 9 * S,
        label,
        unpublished: None,
    };
    assert_eq!(event, stated);
    assert_eq!(keeper.status(inc(7)), None);
    assert_eq!(keeper, Unpublished::new());
}
