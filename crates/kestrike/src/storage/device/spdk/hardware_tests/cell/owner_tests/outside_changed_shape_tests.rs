//! A cell fills its keys, stops clean, and starts once under a shape with twice the keys. The cases read that start's record and the next start under the first shape.

use super::*;

fn filled_and_stopped<'a>(rig: &mut Sim<'a>, dir: &std::path::Path) {
    let storages = Storages::default();
    let (_, mut tenure) = opened(rig, dir, &storages);
    let acked = drive(rig, dir, &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
    clean_stop(rig, tenure).unwrap();
}

fn started<'a>(rig: &mut Sim<'a>, dir: &std::path::Path) -> ((Opened, String, bool), Vec<Outcome>) {
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &shape(), &storages, &mut || Ok(()));
    let read = (record.open, record.reason_code.clone(), record.owner_file);
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let gets = drive(rig, dir, &mut tenure, &all(Op::Get));
    stop(rig, tenure).unwrap();
    (read, gets)
}

#[test]
fn one_start_under_a_wider_shape_is_refused_and_the_first_shape_then_opens_cold_and_misses_every_key()
 {
    let wider = Shape {
        keys: 2 * shape().keys,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    filled_and_stopped(&mut rig, scratch.path());
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wider, &storages, &mut || Ok(()));
    assert!(tenure.is_none(), "{record:?}");
    let refused = (record.open, record.reason_code.as_str(), record.owner_file);
    assert_eq!(refused, (Opened::Refused, "FormatMismatch", true));
    let (read, gets) = started(&mut rig, scratch.path());
    assert_eq!(read, (Opened::Cold, "Open".to_owned(), false));
    assert_eq!(gets, vec![Outcome::Miss; KEYS as usize]);
}

#[test]
fn with_no_start_between_the_first_shape_opens_warm_and_hits_every_key() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    filled_and_stopped(&mut rig, scratch.path());
    let (read, gets) = started(&mut rig, scratch.path());
    assert_eq!(read, (Opened::Warm, "Open".to_owned(), true));
    assert_eq!(gets, vec![Outcome::Hit; KEYS as usize]);
}
