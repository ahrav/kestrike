use crate::storage::owner_fixture::{TestPlatform, storage_joining};
use crate::storage::volume_fixture::BUFFER;
use crate::storage::{
    CacheVersion, IO_UNIT, PoolKind, ReceiveError, RefusalReason, SubmitRefusal, WorkBudget,
    WritableFill,
};

use super::geometry::FragmentGeometry;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put::PutConfig;
use super::put_tests::{Scene, error, ready_upload_from, request, scene_over};

const UNIT: u32 = IO_UNIT as u32;

const SEGMENT_UNITS: u32 = BUFFER / UNIT;

const _: () = assert!(BUFFER == 4 * UNIT);

const UPLOAD: u8 = 7;

const PEER: usize = 1;

const PUBLISH_POLLS: u64 = 6;

struct Local<'s, 'm> {
    fill: WritableFill<'s, 'm, TestPlatform>,
    body: Vec<u8>,
    taken: usize,
}

impl<'s, 'm> Local<'s, 'm> {
    fn staged(scene: &mut Scene<'s, 'm>) -> Self {
        let body = payload(44_000, 43);
        let mut fill = crate::storage::owner_fixture::reserve_at(
            scene.storage,
            &key(5),
            CacheVersion(4),
            0,
            body.len(),
        )
        .expect("a fill record and units for the local fill");
        let mut none = WorkBudget::with_io(0, 0, usize::MAX);
        let taken = scene.owner.receive_fill(&mut fill, &body, &mut none);
        let local = Self {
            fill,
            body,
            taken: taken.expect("the local fill's first receive"),
        };
        assert!(
            local.taken < local.body.len() && local.submitted(scene) == 0,
            "premise: the local fill holds a full segment that no command carries yet: took {} of {}",
            local.taken,
            local.body.len()
        );
        local
    }

    fn offer(&mut self, scene: &mut Scene<'s, 'm>) -> Result<usize, ReceiveError> {
        let mut ample = WorkBudget::with_io(0, 4, usize::MAX);
        let offer =
            (scene.owner).receive_fill(&mut self.fill, &self.body[self.taken..], &mut ample);
        if let Ok(count) = offer {
            self.taken += count;
        }
        offer
    }

    fn submitted(&self, scene: &Scene<'s, 'm>) -> u32 {
        scene.owner.fill_progress(&self.fill).submitted_units
    }

    fn offer_taken(&mut self, scene: &mut Scene<'s, 'm>, context: &str) {
        let before = self.submitted(scene);
        let offer = self.offer(scene);
        assert!(
            self.submitted(scene) >= before + SEGMENT_UNITS,
            "{context}: the owner takes the local fill's staged segment at this offer: {offer:?}"
        );
    }
}

fn upload(scene: &mut Scene<'_, '_>, len: usize) -> (u64, u64, Vec<u8>) {
    let at = request(1, 1);
    let object = payload(len, 41);
    let serial = ready_upload_from(scene, PEER, at, UPLOAD, &object);
    (at, serial, object)
}

fn send(scene: &mut Scene<'_, '_>, (at, serial, object): &(u64, u64, Vec<u8>), fragments: u32) {
    for index in 0..fragments {
        let (header, fragment) = scene.fragment_from(PEER, *at, *serial, UPLOAD, object, index);
        scene.inject_edited(PEER, &header, &fragment, |_| {});
    }
}

fn buffer_wait(join: u32, refused_receive: bool) {
    let context = format!("write_join {join}, a refused receive {refused_receive}");
    scene_over(storage_joining(join), OWNER, &PRINCIPALS, |mut scene| {
        let buffers = scene.buffers.expect("the owner's buffer arena");
        let all = buffers.report(PoolKind::ReceiveWrite).count;
        let kept = buffers.acquire(PoolKind::ReceiveWrite).expect("a buffer");
        let put = upload(&mut scene, 20_000);
        let mut local = Local::staged(&mut scene);
        assert_eq!(
            (all, buffers.held(PoolKind::ReceiveWrite)),
            (4, 4),
            "{context}, premise: the case, the primed upload and the local fill hold all four buffers"
        );
        let before = scene.owner.put_report();
        let device = scene.owner.volume_report().writes_submitted;
        send(
            &mut scene,
            &put,
            FragmentGeometry::fragments(put.2.len() as u64) as u32,
        );
        scene.turns(1 + u64::from(refused_receive));
        let waited = scene.owner.put_report();
        assert_eq!(
            (
                scene.owner.put_ready_lanes(),
                buffers.held(PoolKind::ReceiveWrite),
                waited.write_commands - before.write_commands,
                waited.receive_waits - before.receive_waits,
                scene.owner.volume_report().writes_submitted - device,
            ),
            (vec![(2, 2)], 4, 0, u64::from(refused_receive), 0),
            "{context}, premise: the upload placed one of its three fragments, found no buffer for the next and took no command"
        );
        local.offer_taken(&mut scene, &context);
        let joined = scene.owner.volume_report().writes_submitted == device;
        assert_eq!(
            joined,
            join == 4 * UNIT,
            "{context}: the four-unit segment waits in a run at a join of four units and is its own command at the offer at a smaller join"
        );
        let mut polls = 0;
        if joined {
            scene.turns(1);
            polls += 1;
        }
        assert_eq!(
            (
                scene.owner.volume_report().writes_submitted - device,
                scene.owner.put_report().write_commands - before.write_commands,
            ),
            (1, 0),
            "{context}: the fill's segment is at the device within one poll of its offer, ahead of any command of the upload"
        );
        let mut refused = 0;
        while !(scene.visible(UPLOAD) && scene.owner.fill_progress(&local.fill).is_ready()) {
            assert!(
                polls < 2 * PUBLISH_POLLS,
                "{context}: the upload is visible {} and the local fill stands at {:?} after {polls} polls",
                scene.visible(UPLOAD),
                scene.owner.fill_progress(&local.fill)
            );
            scene.turns(1);
            polls += 1;
            assert!(
                scene.visible(UPLOAD) || polls < PUBLISH_POLLS,
                "{context}: the upload publishes within {PUBLISH_POLLS} polls of the fill's offer"
            );
            refused += u32::from(local.offer(&mut scene) == Err(ReceiveError::TableFull));
        }
        assert_eq!(
            refused, 0,
            "{context}: no later offer of the fill is refused"
        );
        let errors: Vec<_> = (scene.replies(PEER).iter())
            .filter(|reply| reply.request == put.0)
            .filter_map(error)
            .collect();
        assert_eq!(errors, [], "{context}: the upload meets no error");
        local.fill.abort();
        drop(kept);
    });
}

#[test]
fn a_fill_that_holds_the_last_buffers_submits_its_segment_beside_an_upload_short_of_a_buffer() {
    for join in [0, 2 * UNIT, 4 * UNIT] {
        for refused_receive in [false, true] {
            buffer_wait(join, refused_receive);
        }
    }
}

fn refused_submits(judged_as_a_buffer_wait: bool) {
    let config = OwnerConfig {
        put: PutConfig {
            commands: 1,
            ..OWNER.put
        },
        ..OWNER
    };
    scene_over(
        storage_joining(2 * UNIT),
        config,
        &PRINCIPALS,
        |mut scene| {
            let put = upload(&mut scene, 44_000);
            let mut local = Local::staged(&mut scene);
            let before = scene.owner.volume_report();
            send(&mut scene, &put, 4);
            for turn in 1..=2 {
                scene.control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::QueueFull,
                    code: None,
                });
                let waits = scene.owner.put_report().receive_waits;
                scene.turns(1);
                let report = scene.owner.volume_report();
                assert_eq!(
                    (
                        report.writes_refused - before.writes_refused,
                        report.writes_submitted - before.writes_submitted,
                        scene.owner.put_report().receive_waits - waits,
                    ),
                    (turn, 0, u64::from(turn == 2)),
                    "premise: the device refused the upload's segment in turn {turn}, in the receive that filled it and then at its retry"
                );
                if judged_as_a_buffer_wait && turn == 2 {
                    local.offer_taken(&mut scene, "a full device queue");
                }
                assert_eq!(
                    local.offer(&mut scene),
                    Err(ReceiveError::TableFull),
                    "turn {turn}: the owner holds the local fill back while the upload waits for its command"
                );
            }
            scene.turns(1);
            assert_eq!(
                (
                    scene.owner.volume_report().writes_submitted - before.writes_submitted,
                    local.submitted(&scene),
                ),
                (1, 0),
                "the upload's segment is at the device in the turn behind the refusals, ahead of the local fill's"
            );
            local.offer_taken(
                &mut scene,
                "behind the turn in which the upload took its command",
            );
            local.fill.abort();
        },
    );
}

#[test]
fn an_upload_whose_segment_the_device_queue_refuses_holds_a_local_fill_back() {
    refused_submits(false);
}

#[test]
#[should_panic(
    expected = "a full device queue: the owner takes the local fill's staged segment at this offer: Err(TableFull)"
)]
fn negative_control_an_upload_s_wait_for_a_command_fails_the_check_of_a_buffer_wait() {
    refused_submits(true);
}
