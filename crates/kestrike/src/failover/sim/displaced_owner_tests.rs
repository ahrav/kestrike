use super::*;
use crate::failover::fresh::Check;

fn serving_volume(world: &World) -> VolumeId {
    world.owner.as_ref().unwrap().holder.volume
}

fn fresh_attempt(world: &mut World, volume: VolumeId, host: u64) -> Result<u64, Check> {
    let holder = Holder {
        volume,
        host: super::host(host),
        instance: instance(host),
    };
    let pair = pair(host as u8, 1, 1);
    let mut client = Client::open(
        FreshStore {
            inner: world.store.clone(),
            trace: world.trace.clone(),
            bumped: false,
        },
        MemLog::default(),
    )
    .unwrap();
    let mut local = SimLocal {
        holder,
        pair,
        refused: false,
        trace: world.trace.clone(),
    };
    let mut listing = Listing {
        checks: world.checks,
        plane: &mut world.plane,
        store: &world.store,
        trace: world.trace.clone(),
    };
    let mut card = FreshCard {
        reservations: &mut world.reservations,
        volume,
        unit0: None,
        trace: world.trace.clone(),
    };
    crate::failover::fresh::tests::fresh_of(shard(), holder)
        .run(
            &mut client,
            &mut listing,
            &mut local,
            &mut card,
            &mut world.refusals,
        )
        .map(|activated| activated.session().get())
        .map_err(|refused| refused.check)
}

#[test]
fn a_second_fresh_attempt_on_a_served_volume_issues_no_device_command() {
    let mut world = World::new(Checks::Listing);
    assert!(world.activate(1));
    let volume = serving_volume(&world);
    for (host, check) in [(HOSTS[2], Check::Deposed), (HOSTS[0], Check::Restart)] {
        world.trace.borrow_mut().clear();
        assert_eq!(fresh_attempt(&mut world, volume, host), Err(check));
        let trace = world.trace.borrow();
        let device = ["host", "register", "acquire", "report", "write", "read"];
        assert!(!trace.iter().any(|step| device.contains(step)), "{trace:?}");
    }
    assert!(world.write(5));
    assert_eq!(world.read(5), Some(true));
}

#[test]
fn a_host_request_flip_follows_the_requesting_owners_withdrawal() {
    let mut world = World::new(Checks::Listing);
    assert!(world.activate(1));
    let displaced = serving_volume(&world);
    assert!(world.write(5));
    world.attach(displaced, Attach::Unrecorded, false);
    assert!(matches!(world.poll(), Some(Verdict::Retire(_))));
    assert_ne!(
        world.shard_record().active,
        displaced,
        "the release flipped"
    );
    assert!(world.owner.as_ref().unwrap().withdrawn);
    assert!(!world.write(6));
    assert_eq!(world.read(5), None);
    assert!(world.activate(1));
    assert_ne!(serving_volume(&world), displaced);
    assert!(world.write(7));
}

#[test]
fn a_loss_flip_leaves_the_displaced_owner_serving_until_its_poll_reads_the_records() {
    let mut world = World::new(Checks::Listing);
    assert!(world.activate(1));
    let displaced_volume = serving_volume(&world);
    assert!(world.write(5));

    assert!(world.flip());
    assert_ne!(world.shard_record().active, displaced_volume);
    assert_eq!(world.stored_state(displaced_volume), VolumeState::Retired);
    assert!(world.write(6), "the device accepts the displaced owner");
    assert_eq!(world.read(5), Some(true));

    let displaced = world.owner.take().unwrap();
    assert!(world.activate(1), "the successor activates");
    let successor_volume = serving_volume(&world);
    assert_ne!(successor_volume, displaced_volume);
    assert!(world.write(7));
    let successor = world.owner.replace(displaced).unwrap();

    assert!(world.write(8), "both tenures write after the flip");
    assert_eq!(world.read(5), Some(true));

    world.store.schedule(Arm::Unavailable);
    world.store.schedule(Arm::Unavailable);
    assert_eq!(world.poll(), Some(Verdict::Unobserved));
    assert!(
        world.write(9),
        "a poll without record reads keeps it serving"
    );
    assert_eq!(world.read(5), Some(true));

    assert_eq!(world.poll(), Some(Verdict::Deposed));
    assert!(!world.write(10));
    assert_eq!(world.read(5), None);

    world.owner = Some(successor);
    assert!(world.write(11));
    assert_eq!(world.read(7), Some(true));
}
