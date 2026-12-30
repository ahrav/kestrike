super::super::binding::head_form! {
use super::*;
use crate::storage::OsCode;
use crate::storage::test_platform::{Fail, Op as Call};

#[test]
fn each_open_that_yields_a_tenure_locks_the_program_once_and_a_refused_lock_changes_no_open() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let locks = || arena.platform().log().calls(Call::LockProgram).len();
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let storages = Storages::default();
    let relative = std::path::Path::new("relative");
    let (refused, none) = open(&mut rig, relative, &shape(), &storages, &mut || Ok(()));
    assert!(none.is_none(), "{refused:?}");
    assert_eq!(
        (refused.reason_code.as_str(), locks()),
        ("state-directory", 0)
    );
    drop(none);

    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!((first.open, locks()), (Opened::Cold, 1));
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    clean_stop(&mut rig, tenure).unwrap();

    arena.platform().fail_at(Fail {
        op: Call::LockProgram,
        ordinal: 2,
        code: OsCode(libc::ENOMEM),
        region: None,
    });
    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (second.open, second.reason_code.as_str(), locks()),
        (Opened::Warm, "Open", 2)
    );
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    stop(&mut rig, tenure).unwrap();
}
}
