use super::datagram::PeerId;
use super::frame::{Header, Kind};
use super::geometry::FRAGMENT_LEN;
use super::owner_drain_tests::{fenced, invalidated, wire_invalidate_over};
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put_tests::suffix_log::{LIMITS, REGION, open, seal};
use super::put_tests::{Scene, ready_upload_from, request, scene_over};
use crate::bind::DeviceKind;
use crate::storage::device::{CommandToken, DeviceStatus};
use crate::storage::owner_fixture::{Fault, TestPlatform, storage_sharing_tails, write_tokens};
use crate::storage::volume_fixture::{BUFFER, OfKind};
use crate::storage::{AllocationId, Storage, WorkBudget};

const NAME: u8 = 5;

fn page_scene(body: impl FnOnce(Scene<'_, '_>)) {
    page_scene_of(8, body);
}

fn page_scene_of(object_rights: usize, body: impl FnOnce(Scene<'_, '_>)) {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let storage = storage_sharing_tails(object_rights);
    scene_over(storage, OWNER, &PRINCIPALS, |scene| {
        open(&scene, LIMITS, (0, REGION), 0);
        body(scene);
    });
}

const THREE_BUFFERS: usize = 2 * BUFFER as usize + 4096;

fn upload(scene: &mut Scene<'_, '_>, generation: u64) -> CommandToken {
    upload_of(scene, generation, 4096)[0]
}

fn upload_of(scene: &mut Scene<'_, '_>, generation: u64, len: usize) -> Vec<CommandToken> {
    let body = payload(len, generation);
    let at = request(1, generation);
    let serial = ready_upload_from(scene, 1, at, NAME, &body);
    let before = write_tokens(&scene.control).len();
    let last = len.div_ceil(FRAGMENT_LEN as usize) as u32 - 1;
    for index in 0..=last {
        let (header, bytes) = scene.fragment_from(1, at, serial, NAME, &body, index);
        scene.inject_edited(1, &header, &bytes, |_| {});
        scene.polls(if index == last { 1 } else { 3 });
    }
    let sent = write_tokens(&scene.control).split_off(before);
    let writes = len.div_ceil(BUFFER as usize);
    assert_eq!(sent.len(), writes, "premise: the page waits");
    sent
}

fn results(scene: &mut Scene<'_, '_>) -> usize {
    let result = |reply: &&Header| reply.kind == Kind::PutResult;
    scene.replies(1).iter().filter(result).count()
}

fn answer(scene: &mut Scene<'_, '_>, own: CommandToken) -> AllocationId {
    assert_eq!(results(scene), 0, "an upload whose own unit is unwritten");
    scene.control.execute(own);
    scene.control.post(own);
    scene.polls(1);
    assert_eq!(results(scene), 1);
    assert!(scene.owner.fills_unrecorded(), "premise: the page is open");
    found(scene).expect("a hit finds the answered upload")
}

fn found(scene: &Scene<'_, '_>) -> Option<AllocationId> {
    let mut reader = scene.storage.register().unwrap();
    let budget = &mut WorkBudget::new(1 << 16);
    (reader.lookup(&key(NAME), 4, budget).ok()).map(|lease| lease.id())
}

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    storage.domain_report().unwrap().free_units
}

fn hold_page(scene: &mut Scene<'_, '_>) -> CommandToken {
    let before = write_tokens(&scene.control).len();
    scene.polls(3);
    let sent = write_tokens(&scene.control).split_off(before);
    assert_eq!(sent.len(), 1, "the page alone");
    scene.control.hold(sent[0]);
    sent[0]
}

fn land_page(scene: &mut Scene<'_, '_>, page: CommandToken) {
    scene.control.release(page);
    scene.turns(3);
    assert!(!scene.owner.fills_unrecorded());
}

fn records(scene: &Scene<'_, '_>) -> u64 {
    scene.storage.with_suffix(|log| log.next_seq()).unwrap()
}

fn listed(scene: &Scene<'_, '_>) -> Vec<[u8; 32]> {
    let counter = scene.storage.start_capture(64, true, 64).unwrap();
    let mut keys = Vec::new();
    let visited = (scene.storage).capture_visit(counter, 64, |entry| keys.push(entry.key));
    assert!(visited.is_ok(), "{visited:?}");
    keys
}

#[test]
fn an_answered_upload_enters_the_suffix_and_a_capture_pass_only_behind_its_page() {
    page_scene(|mut scene| {
        let own = upload(&mut scene, 1);
        let (before, members) = (records(&scene), scene.storage.members());
        answer(&mut scene, own);
        assert_eq!(records(&scene), before);
        assert!(!listed(&scene).contains(&key(NAME)));
        let page = hold_page(&mut scene);
        assert_eq!(records(&scene), before, "the page is at the device");
        land_page(&mut scene, page);
        assert_eq!(records(&scene), before + 1, "the INSERT");
        assert_eq!(scene.storage.members(), members + 1);
    });
}

#[test]
fn a_recorded_version_leaves_the_suffix_s_set_in_the_step_that_answers_its_replacement() {
    page_scene(|mut scene| {
        let own = upload(&mut scene, 1);
        let first = answer(&mut scene, own);
        let page = hold_page(&mut scene);
        land_page(&mut scene, page);
        let own = upload(&mut scene, 2);
        let before = records(&scene);
        let second = answer(&mut scene, own);
        assert_ne!(first, second);
        assert_eq!(records(&scene), before + 1, "the REMOVE");
        let page = hold_page(&mut scene);
        assert_eq!(records(&scene), before + 1);
        land_page(&mut scene, page);
        assert_eq!(records(&scene), before + 2, "the INSERT");
    });
}

#[test]
fn a_replaced_version_s_units_wait_for_the_certified_end_of_its_remove() {
    page_scene(|mut scene| {
        let own = upload(&mut scene, 1);
        answer(&mut scene, own);
        let page = hold_page(&mut scene);
        land_page(&mut scene, page);
        let end = seal(&mut scene);
        scene.owner.certify_to(end);
        let whole = free_units(scene.storage);
        let own = upload(&mut scene, 2);
        answer(&mut scene, own);
        let page = hold_page(&mut scene);
        land_page(&mut scene, page);
        scene.turns(40);
        assert_eq!(free_units(scene.storage), whole - 2, "in the open block");
        let end = seal(&mut scene);
        scene.turns(40);
        assert_eq!(free_units(scene.storage), whole - 2, "durable");
        scene.owner.certify_to(end);
        scene.turns(40);
        assert_eq!(free_units(scene.storage), whole, "certified");
    });
}

#[test]
fn an_invalidate_of_an_answered_upload_is_acknowledged_beside_the_open_page_and_drops_its_insert() {
    page_scene(|mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        let own = upload(&mut scene, 1);
        let id = answer(&mut scene, own);
        let page = hold_page(&mut scene);
        let (before, taken) = (records(&scene), free_units(scene.storage));
        let frame = wire_invalidate_over(&mut scene, 1, 2, NAME, (0, 0));
        let mut acknowledged = Vec::new();
        (scene.owner.cover_pending(&mut client, &mut acknowledged, 0)).unwrap();
        scene.turns(4);
        assert_eq!(invalidated(&mut scene), [frame.request]);
        assert_eq!(found(&scene), None);
        scene.turns(40);
        assert!(scene.owner.fills_unrecorded(), "the page is at the device");
        assert!(scene.storage.identity_is_current(id), "the slot waits");
        assert_eq!(free_units(scene.storage), taken);
        land_page(&mut scene, page);
        scene.turns(40);
        assert_eq!(records(&scene), before, "neither an INSERT nor a REMOVE");
        assert!(!scene.storage.identity_is_current(id));
        assert_eq!(free_units(scene.storage), taken + 2);
    });
}

#[test]
fn a_failed_page_leaves_a_miss_and_no_record_for_an_answered_upload() {
    for len in [4096, THREE_BUFFERS] {
        page_scene(|mut scene| {
            let own = upload_of(&mut scene, 1, len);
            let before = records(&scene);
            for &own in &own[1..] {
                scene.control.execute(own);
                scene.control.post(own);
            }
            answer(&mut scene, own[0]);
            let page = hold_page(&mut scene);
            let status = DeviceStatus::Kernel(-5);
            scene.control.fault(page, Fault::Status(status));
            land_page(&mut scene, page);
            assert_eq!((found(&scene), records(&scene)), (None, before));
        });
    }
}

#[test]
fn every_request_slot_reads_an_answered_object_beside_its_open_page() {
    let slots = OWNER.request_slots;
    for (rights, reads) in [(slots + 1, slots), (slots, slots - 1)] {
        page_scene_of(rights as usize, |mut scene| {
            let own = upload(&mut scene, 1);
            answer(&mut scene, own);
            let page = hold_page(&mut scene);
            for (peer, at) in [
                (0, request(0, 1)),
                (0, request(1, 1)),
                (1, request(0, 1)),
                (1, request(1, 2)),
            ] {
                let get = scene.get(peer, at, NAME);
                scene.inject(peer, &get);
            }
            scene.polls(4);
            assert_eq!(scene.owner.live_gets(), reads, "{rights} rights");
            land_page(&mut scene, page);
        });
    }
}

#[test]
fn an_upload_s_client_and_the_count_of_writing_uploads_hold_its_page_until_the_page_ends_or_the_answer()
 {
    let lens = [4096, THREE_BUFFERS].map(|len| [(len, false), (len, true)]);
    for (len, page_first) in lens.into_iter().flatten() {
        page_scene(|mut scene| {
            let held = |scene: &Scene<'_, '_>| {
                let commands = scene.owner.put_peer_commands(PeerId(1));
                (commands, scene.owner.uploads_writing())
            };
            let own = upload_of(&mut scene, 1, len);
            let writes = own.len() as u32;
            assert_eq!(held(&scene), (writes + 1, 1), "its writes and the page");
            if page_first {
                let page = hold_page(&mut scene);
                scene.control.release(page);
                scene.control.execute(page);
                scene.control.post(page);
                scene.polls(1);
                assert_eq!(held(&scene), (writes, 1), "its writes");
                assert_eq!(results(&mut scene), 0);
            }
            for own in own {
                scene.control.execute(own);
                scene.control.post(own);
            }
            scene.polls(1);
            assert_eq!(results(&mut scene), 1);
            assert_eq!(held(&scene), (0, 0), "page first: {page_first}");
        });
    }
}

mod sealed {
    crate::storage::volume_fixture::sealed_too! {
        an_answered_upload_enters_the_suffix_and_a_capture_pass_only_behind_its_page,
        a_recorded_version_leaves_the_suffix_s_set_in_the_step_that_answers_its_replacement,
        a_replaced_version_s_units_wait_for_the_certified_end_of_its_remove,
        an_invalidate_of_an_answered_upload_is_acknowledged_beside_the_open_page_and_drops_its_insert,
        a_failed_page_leaves_a_miss_and_no_record_for_an_answered_upload,
        every_request_slot_reads_an_answered_object_beside_its_open_page,
        an_upload_s_client_and_the_count_of_writing_uploads_hold_its_page_until_the_page_ends_or_the_answer,
    }
}
