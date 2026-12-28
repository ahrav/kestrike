use super::*;

const SIZES: [usize; 5] = [1_000, 8_193, 68_000, 131_072, 250_000];

fn patterned(len: usize, salt: u8) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64 ^ u64::from(salt);
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

fn worked(volume_bytes: u64) -> (Plan, Volume) {
    let config = Config {
        volume_bytes,
        keys_max: 64,
        object_bytes: 253_888,
        ..six_keys()
    };
    let mut plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    plan.set_byte_workers(1);
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(volume_bytes),
        registry: shared_table(Vec::new()),
    };
    (plan, volume)
}

#[test]
fn hits_through_a_byte_worker_return_each_object_s_bytes() {
    let bytes = 1 << 24;
    let (plan, volume) = worked(bytes);
    let objects: Vec<Vec<u8>> = (SIZES.iter().enumerate())
        .map(|(at, len)| patterned(*len, at as u8))
        .collect();
    let jobs = crate::probe::byte_worker_tally()[1];
    let (mut upload, mut published, mut fetch, mut hits) = (None, 0_usize, None, 0_usize);
    let exit = single_reach_tenure(&plan, bytes, &volume, &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        if published < objects.len() {
            let named = (object_key(published as u8 + 1), 0);
            let (outcome, _) = put(client, &mut upload, named, &objects[published], round.now);
            if let Some(outcome) = outcome {
                assert_eq!(outcome, UploadOutcome::Published, "object {published}");
                published += 1;
            }
            return;
        }
        let at = hits % objects.len();
        let key = object_key(at as u8 + 1);
        if let Some((outcome, read)) = get(client, &mut fetch, key, round.now) {
            assert_eq!(outcome, Fetched::Complete, "object {at}");
            assert!(read == objects[at], "object {at} differs");
            hits += 1;
            if hits == 3 * objects.len() {
                round.stop.store(true, Ordering::Relaxed);
            }
        }
    });
    assert_eq!(exit, Exit::Stopped);
    let jobs = crate::probe::byte_worker_tally()[1] - jobs;
    assert!(jobs >= 15, "the worker took {jobs} jobs of 15 commands");
}

#[test]
fn a_damaged_window_through_a_byte_worker_ends_the_hit_ahead_of_its_bytes() {
    let (bytes, at) = (1 << 24, 40_000);
    let (plan, volume) = worked(bytes);
    let object = patterned(68_000, 7);
    let jobs = crate::probe::byte_worker_tally()[1];
    let (mut upload, mut published, mut fetch, mut ended) = (None, false, None, None);
    let exit = single_reach_tenure(&plan, bytes, &volume, &mut |round: &mut Round<'_, '_>| {
        let client = &mut round.clients[0];
        let key = object_key(1);
        if !published {
            let (outcome, _) = put(client, &mut upload, (key, 0), &object, round.now);
            if let Some(outcome) = outcome {
                assert_eq!(outcome, UploadOutcome::Published);
                published = true;
                let found = {
                    let media = volume.media.borrow();
                    let needle = &object[at..at + 64];
                    media.windows(64).position(|window| window == needle)
                };
                let sector = found.expect("the record's bytes on the media") as u64 / 512 * 512;
                round.control.damage(sector, 512);
            }
            return;
        }
        if let Some(end) = get(client, &mut fetch, key, round.now) {
            ended = Some(end);
            round.stop.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(exit, Exit::Stopped);
    let (outcome, read) = ended.expect("the GET ended");
    assert_eq!(outcome, Fetched::Failed(Status::IntegrityError));
    assert!(
        crate::probe::byte_worker_tally()[1] > jobs,
        "the worker took the damaged command"
    );
    assert!(read.len() <= at && read == object[..read.len()]);
}
