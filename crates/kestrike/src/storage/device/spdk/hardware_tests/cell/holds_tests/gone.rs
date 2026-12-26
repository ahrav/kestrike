super::super::binding::head_form! {
use super::*;

#[test]
fn a_device_that_is_gone_behind_an_accepted_write_stands_no_data_sent() {
    let lost = Device::Lost(SimControl::latch_gone_at_accept);
    let ran = ran_over(Some(Instant::DataSent), true, lost);
    assert_eq!(ran.stood.map(|(standing, _)| standing.record), None);
    assert_eq!(ran.replies.last(), Some(&Replied::Error));
    assert_eq!(holds::Record::read(&ran.dir, 1), Ok(None));
}

#[test]
fn a_rig_that_read_a_failure_with_a_write_of_the_held_fill_outstanding_stands_no_data_sent() {
    let scratch = state_scratch();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let (dir, shape) = (scratch.path().to_owned(), shape());
    let storages = Storages::default();
    let (_, tenure) = open(&mut rig, &dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap();
    let control = rig.control().unwrap().clone();
    let (_, act) = holds::held_act(&pattern()).unwrap();
    let script = script(act.key);
    let stood = Rc::new(Cell::new(false));
    let park = {
        let stood = Rc::clone(&stood);
        move |_: &Standing| stood.set(true)
    };
    let _held = holds::installed(
        (Instant::DataSent, script[2]),
        (&base(&dir), 1),
        Box::new(|| None),
        Box::new(park),
    );
    for (id, request) in script.into_iter().enumerate() {
        holds::asked(id as u64, request);
        if id < 2 {
            holds::answered(Some(id as u64), Outcome::Acked, Some(1));
        }
    }
    rig.reach = Some(super::super::sim::SingleReach {
        draw: Box::new(|| unreachable!("the tenure draws ahead of its open alone")),
        pair: crate::storage::gate_fixture::own(),
        reach: crate::failover::records::Reach::Instance,
        records: None,
        failed: Some("Planted".to_owned()),
        closed: 0,
        turn: None,
    });
    control.set_halted(true);
    let before = control.accepted(Operation::Write);
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    assert_eq!(ops.start(2, script[2]), None, "the held fill is pending");
    let (mut ended, mut turns) = (Vec::new(), 0);
    while control.accepted(Operation::Write) == before && turns < 64 {
        ops.step(&mut ended);
        turns += 1;
    }
    ops.poll();
    let (accepted, delivered) = (
        control.accepted(Operation::Write),
        control.delivered(Operation::Write),
    );
    assert!(accepted > delivered, "premise: a write is outstanding");
    assert_eq!(ended, [], "premise: the held fill is pending");
    assert!(!stood.get());
    assert_eq!(holds::Record::read(&dir, 1), Ok(None));
}
}
