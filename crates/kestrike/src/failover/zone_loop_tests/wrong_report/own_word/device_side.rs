use super::*;

const LOSS: usize = 30;

fn settled_at(mesh: &Mesh, number: u32) -> (u64, Option<u64>, u32) {
    let record = mesh.lab.cell.shard(number);
    let standby = record.standby.map(Host::get);
    (record.owner.get(), standby, record.attempts)
}

#[test]
fn a_standby_whose_takeover_refuses_before_its_write_leaves_a_lost_owner_s_shard_protected() {
    let (a, b, x, _) = RING;
    let watched = [x, 13];
    let lost = [(LOSS, Fault::End(a))];
    let (mesh, from) = play(ZONE, &lost, &watched, 120);
    mesh.show("twin: the owner's host ends at tick 30", from);
    assert_eq!(mesh.moves(from), [(13, a, 13, 3040), (x, a, b, 3040)]);

    let refuses = [(0, Fault::Refuse(b)), (LOSS, Fault::End(a))];
    let (mesh, from) = play(ZONE, &refuses, &watched, RUN_TICKS);
    mesh.show(
        "the standby refuses before its write, then the owner's host ends",
        from,
    );
    println!(
        "   refusals {:?}, shards that name host {b} standby {:?}, able {:?}",
        mesh.seen.refusals,
        mesh.exposed(&[b]),
        mesh.able(x)
    );
    assert_eq!(mesh.moves(from), [(13, a, 13, 3040)]);
    assert_eq!(settled_at(&mesh, x), (a, Some(b), 1));
    assert_eq!(mesh.rows(x), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.seen.overdue_ticks[&x], 0);
    assert_eq!(mesh.able(x).len(), 9);
    assert_eq!(mesh.seen.unhealthy_reports.get(&b), None);
    assert_eq!(mesh.seen.refusals.len(), 1);
    assert!(mesh.seen.refusals[&(b, x)] > 8_000);

    let control = [(0, Fault::End(b)), (LOSS, Fault::End(a))];
    let (mesh, from) = play(ZONE, &control, &watched, 120);
    mesh.show(
        "control: the standby's host ends at tick 0, the owner's at tick 30",
        from,
    );
    assert!(mesh.moves(from).contains(&(x, a, 19, 3040)));

    let (mesh, from) = play_with(ZONE, &refuses, &watched, 120, Some(3));
    mesh.show(
        "prototype: the plan yields the role of a standby that states the refusal",
        from,
    );
    println!(
        "   shards that name host {b} standby {:?}",
        mesh.exposed(&[b])
    );
    assert_eq!(mesh.moves(from).len(), 2);
    assert!(
        mesh.moves(from)
            .iter()
            .any(|moved| moved.0 == x && moved.3 == 3040)
    );
    assert_eq!(mesh.exposed(&[b]), Vec::<u32>::new());
}

#[test]
fn the_refusing_standby_keeps_its_shard_in_the_small_zone_too() {
    let (mesh, from) = play((6, 3), &[(LOSS, Fault::End(2))], &[1], 120);
    mesh.show("twin, 6 hosts and 3 shards", from);
    assert_eq!(mesh.moves(from), [(1, 2, 1, 3040)]);

    let refuses = [(0, Fault::Refuse(1)), (LOSS, Fault::End(2))];
    let (mesh, from) = play((6, 3), &refuses, &[1], RUN_TICKS);
    mesh.show(
        "the standby refuses before its write, 6 hosts and 3 shards",
        from,
    );
    println!(
        "   refusals {:?}, able {:?}",
        mesh.seen.refusals,
        mesh.able(1)
    );
    assert_eq!(mesh.moves(from), []);
    assert_eq!(settled_at(&mesh, 1), (2, Some(1), 1));
    assert_eq!(mesh.rows(1), [(HELD.to_owned(), RUN_TICKS)]);
    assert_eq!(mesh.seen.overdue_ticks[&1], 0);
    assert_eq!(mesh.able(1), [3]);

    let control = [(0, Fault::End(1)), (LOSS, Fault::End(2))];
    let (mesh, from) = play((6, 3), &control, &[1], 120);
    mesh.show("control, 6 hosts and 3 shards", from);
    assert_eq!(mesh.moves(from), [(1, 2, 3, 3040)]);
}

#[test]
fn a_standby_that_cannot_open_the_volume_takes_the_record_and_a_third_host_serves_later() {
    let (a, b, x, _) = RING;
    let watched = [x, 13, 44];
    let unopened = [(0, Fault::Unopenable(b, x)), (LOSS, Fault::End(a))];
    let (mesh, from) = play(ZONE, &unopened, &watched, RUN_TICKS);
    mesh.show(
        "the standby takes the record and cannot open the volume",
        from,
    );
    let moves = [
        (13, a, 13, 3040),
        (x, a, b, 3040),
        (x, b, 16, 3440),
        (44, b, 16, 3440),
    ];
    assert_eq!(mesh.moves(from), moves);
    assert_eq!(mesh.health(b, from), [(3400, false), (3445, true)]);
    assert_eq!(mesh.seen.unhealthy_reports[&b], 1);
    assert_eq!(settled_at(&mesh, x), (16, Some(b), 3));
    assert_eq!(mesh.seen.overdue_ticks[&x], 0);

    let again = [
        (0, Fault::Unopenable(b, x)),
        (LOSS, Fault::End(a)),
        (2 * LOSS, Fault::End(16)),
    ];
    let (mesh, from) = play(ZONE, &again, &watched, 300);
    mesh.show("the third host ends at tick 60", from);
    println!("   shard {x} at the end {:?}", settled_at(&mesh, x));
    let hops: Vec<_> = (mesh.moves(from).into_iter())
        .filter(|moved| moved.0 == x)
        .collect();
    assert_eq!(
        hops[..3],
        [(x, a, b, 3040), (x, b, 16, 3440), (x, 16, b, 6040)]
    );
    assert_eq!(hops.len(), 4);
    assert_eq!(hops[3].1, b);
    assert!(mesh.moves(from).contains(&(15, b, 22, 6440)));
    assert!(mesh.moves(from).contains(&(44, b, 28, 6440)));
    assert_eq!(settled_at(&mesh, x), (26, Some(b), 5));

    let unopened = [(0, Fault::Unopenable(1, 1)), (LOSS, Fault::End(2))];
    let (mesh, from) = play((6, 3), &unopened, &[1], RUN_TICKS);
    mesh.show("the same, 6 hosts and 3 shards", from);
    assert_eq!(mesh.moves(from), [(1, 2, 1, 3040), (1, 1, 6, 3440)]);
    assert_eq!(mesh.health(1, from), [(3400, false), (3445, true)]);
}
