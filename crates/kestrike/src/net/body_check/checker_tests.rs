//! Each case runs in both forms of [`Checker::start`]: with a thread on the calling thread's last permitted CPU, and with the pass inside `take`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::net::auth::{AuthError, BodyKeys, KeyEntry, KeyRing};
use crate::net::auth_tests::{CLIENT, CLIENT_NONCE, ENDPOINT, KEY, OTHER_KEY, OWNER_NONCE};
use crate::net::data_hash::DataHash;
use crate::net::datagram::{HEADER_LEN, HEADER_TAG_LEN, PeerId};
use crate::net::frame::{Direction, Header, Kind, encode, parse, seal};
use crate::net::packet::{PacketLease, PacketPool, PacketUse, test_pool};
use crate::storage::{CpuSet, Crc32c, EngineBudget, NicHold};

use super::checker::{BodyChecker, Checker};
use super::job::{Job, Verdict, pass};
use super::ring::ring;
use super::runtime::Std;
use super::worker::{Empty, Source};

const PEER: PeerId = PeerId(0);

pub(super) fn keyed(key: &[u8; 32], epoch: u32) -> KeyRing {
    let entry = KeyEntry {
        principal: CLIENT,
        key,
    };
    KeyRing::load(&[CLIENT], &[entry], epoch, &mut EngineBudget::new(1 << 20))
        .expect("one key loads")
}

fn rekeyed(ring: &mut KeyRing, key: &[u8; 32], epoch: u32) {
    let entry = KeyEntry {
        principal: CLIENT,
        key,
    };
    ring.replace(&[entry], epoch).expect("a new epoch's key");
}

pub(super) fn body(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at * 7 + len) as u8).collect()
}

fn header(key_epoch: u32, body: &[u8]) -> Header {
    Header {
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
        kind: Kind::PutData,
        principal: CLIENT,
        key_epoch,
        owner_nonce: OWNER_NONCE,
        client_nonce: CLIENT_NONCE,
        request: 7,
        sequence: 1,
        allocation: 5,
        total: body.len() as u64,
        metadata_len: 0,
        body_len: body.len() as u32,
        index: 0,
        count: 1,
        offset: 0,
        datagram_len: body.len() as u32,
        grant: 0,
        status: 0,
        remaining_ms: 0,
        key: [0x5A; 32],
        epoch: 3,
        tag: [0; 16],
    }
}

fn encoded(sender: &KeyRing, header: &Header, body: &[u8]) -> [u8; HEADER_LEN] {
    let mut encoded = [0u8; HEADER_LEN];
    encode(Crc32c::detect(), header, [body, &[]], &mut encoded).expect("the header encodes");
    let unsealed = encoded;
    let mut digest = [0; 16];
    let travels = (ENDPOINT, Direction::ClientToOwner);
    let input = sender.mac_input(PEER, &unsealed, [body, &[]], travels, &mut digest);
    let tag = sender.tag(PEER, &input.expect("a PUT DATA input"));
    seal(&mut encoded, tag.expect("peer 0 holds a key"));
    encoded
}

pub(super) fn sealed(sender: &KeyRing, key_epoch: u32, body: &[u8]) -> Vec<u8> {
    let encoded = encoded(sender, &header(key_epoch, body), body);
    [encoded.as_slice(), &[0; HEADER_TAG_LEN], body].concat()
}

pub(super) fn packet<'p>(
    pool: &'p PacketPool<'static>,
    datagram: &[u8],
) -> (PacketLease<'p>, NicHold<'static>) {
    let mut lease = pool.acquire(PacketUse::Data).expect("a free buffer");
    lease.buffer_mut()[..datagram.len()].copy_from_slice(datagram);
    lease.set_len(datagram.len());
    let hold = pool.hold(&mut lease, BODY_AT..datagram.len());
    (lease, hold.expect("a first reference"))
}

pub(super) const BODY_AT: usize = HEADER_LEN + HEADER_TAG_LEN;

pub(super) fn job(
    place: u32,
    key_epoch: u32,
    lease: &PacketLease<'_>,
    hold: &NicHold<'_>,
) -> Job<u32> {
    let lead = (lease.len() - hold.bytes().len()) as u32;
    Job::new(place, PEER, key_epoch, ENDPOINT, lead, hold).expect("a whole header")
}

pub(super) fn within(what: &str, mut reached: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !reached() {
        assert!(Instant::now() < deadline, "{what} within twenty seconds");
        std::thread::yield_now();
    }
}

fn taken(checker: &mut BodyChecker<'static, u32>) -> Verdict<u32> {
    let mut verdict = None;
    within("a verdict", || {
        verdict = checker.take();
        verdict.is_some()
    });
    verdict.expect("a verdict")
}

fn thread_cpu() -> usize {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    permitted.cpus().last().expect("a permitted CPU")
}

pub(super) fn forms() -> [Option<usize>; 2] {
    [Some(thread_cpu()), None]
}

fn started(capacity: u32, cpu: Option<usize>, ring: &KeyRing) -> BodyChecker<'static, u32> {
    Checker::start(capacity, cpu, ring).expect("the checker starts")
}

/// The digest pass folds the 8,192-byte body. For both the 8,192-byte and 100-byte bodies, the ring authenticates the frame using the body CRC32C from the verdict.
#[test]
fn a_whole_fragment_and_a_short_one_pass_with_the_crc32c_of_their_bytes() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        for len in [8192, 100] {
            let body = body(len);
            let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body));
            let pushed = job(9, 1, &lease, &hold);
            assert!(checker.push(hold, pushed).is_ok());
            checker.publish();
            assert_eq!((checker.out(), checker.owed()), (1, len as u64));
            let verdict = taken(&mut checker);
            assert_eq!(
                (verdict.place, verdict.passed, verdict.key_epoch),
                (9, true, 1),
                "form {cpu:?}, {len} bytes"
            );
            assert_eq!(verdict.checksum, Crc32c::detect().checksum(&body));
            let frame = parse(Crc32c::detect(), lease.bytes(), false);
            let frame = frame.expect("the datagram parses");
            let authenticated = ring.authenticate_checked(&frame, PEER, &verdict);
            let authenticated = authenticated.expect("a passed verdict of the ring's epoch");
            let checked = authenticated.check_body(Crc32c::detect());
            assert_eq!(checked.expect("the verdict's crc32c is the header's"), body);
            assert_eq!((checker.out(), checker.owed()), (0, 0));
        }
    }
}

/// A body-bit change, a tag-bit change, and a foreign key all yield AuthError::Tag. Even a failed verdict carries the CRC32C of the received body.
#[test]
fn a_changed_body_a_changed_tag_and_another_key_fail_and_authenticate_nothing() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let body = body(8192);
    let mut flipped = sealed(&ring, 1, &body);
    flipped[HEADER_LEN + HEADER_TAG_LEN + 4000] ^= 0x10;
    let mut retagged = sealed(&ring, 1, &body);
    retagged[HEADER_LEN - 1] ^= 1;
    let foreign = sealed(&keyed(&OTHER_KEY, 1), 1, &body);
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        for (datagram, intact) in [(&flipped, false), (&retagged, true), (&foreign, true)] {
            let (lease, hold) = packet(&pool, datagram);
            let pushed = job(1, 1, &lease, &hold);
            assert!(checker.push(hold, pushed).is_ok());
            checker.publish();
            let verdict = taken(&mut checker);
            assert!(!verdict.passed, "form {cpu:?}");
            let lies = Crc32c::detect().checksum(&datagram[HEADER_LEN + HEADER_TAG_LEN..]);
            assert_eq!(verdict.checksum, lies);
            assert_eq!(lies == Crc32c::detect().checksum(&body), intact);
            let frame = parse(Crc32c::detect(), lease.bytes(), false);
            let frame = frame.expect("the datagram parses");
            let refused = ring
                .authenticate_checked(&frame, PEER, &verdict)
                .map(|_| ());
            assert_eq!(refused, Err(AuthError::Tag));
        }
    }
}

/// A verdict binds to the frame's address. The ring returns `AuthError::Tag` for identical bytes at another address.
#[test]
fn a_verdict_authenticates_the_frame_at_its_own_address_alone() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let datagram = sealed(&ring, 1, &body(2048));
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        let (first, hold) = packet(&pool, &datagram);
        let (second, _twin) = packet(&pool, &datagram);
        let pushed = job(1, 1, &first, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
        let verdict = taken(&mut checker);
        let frame = |lease: &PacketLease<'_>| {
            let frame = parse(Crc32c::detect(), lease.bytes(), false);
            let frame = frame.expect("it parses");
            ring.authenticate_checked(&frame, PEER, &verdict)
                .map(|_| ())
        };
        assert_eq!(frame(&first), Ok(()));
        assert_eq!(frame(&second), Err(AuthError::Tag), "form {cpu:?}");
    }
}

/// The first fragment of an upload of two carries a pad of 236 bytes ahead of its 7,956 body bytes, and a second sealed header with its header tag lies in the last 208 bytes of that pad. Both headers parse with the same body. The verdict of the first authenticates no frame of the second.
#[test]
fn a_verdict_authenticates_no_frame_of_another_header_over_the_same_body() {
    const PAD: usize = 236;
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let crc = Crc32c::detect();
    let body = body(8192 - PAD);
    let outer = Header {
        total: 2 * 8192 - PAD as u64,
        body_len: 2 * 8192 - PAD as u32,
        count: 2,
        offset: (PAD as u64) << 48,
        ..header(1, &body)
    };
    let inner = sealed(&ring, 1, &body);
    let mut datagram = encoded(&ring, &outer, &body).to_vec();
    datagram.resize(HEADER_LEN + HEADER_TAG_LEN + PAD - BODY_AT, 0);
    let second_at = datagram.len();
    datagram.extend_from_slice(&inner);
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        let mut lease = pool.acquire(PacketUse::Data).expect("a free buffer");
        lease.buffer_mut()[..datagram.len()].copy_from_slice(&datagram);
        lease.set_len(datagram.len());
        let body_at = second_at + BODY_AT;
        let hold = pool.hold(&mut lease, body_at..datagram.len());
        let hold = hold.expect("a first reference");
        let pushed = job(1, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
        let verdict = taken(&mut checker);
        let of = |at: usize| {
            let frame = parse(crc, &lease.bytes()[at..], false).expect("it parses");
            assert_eq!(frame.raw_body(), body);
            ring.authenticate_checked(&frame, PEER, &verdict)
                .map(|_| ())
        };
        assert_eq!(of(0), Ok(()), "form {cpu:?}");
        assert_eq!(of(second_at), Err(AuthError::Tag), "form {cpu:?}");
    }
}

#[test]
fn a_verdict_of_an_earlier_epoch_authenticates_no_frame_behind_the_ring_s_rekey() {
    let pool = test_pool(4, 1).unwrap();
    for cpu in forms() {
        for (named, next) in [(1, &OTHER_KEY), (2, &KEY)] {
            let mut ring = keyed(&KEY, 1);
            let mut checker = started(4, cpu, &ring);
            let (lease, hold) = packet(&pool, &sealed(&ring, named, &body(1024)));
            let pushed = job(1, 1, &lease, &hold);
            assert!(checker.push(hold, pushed).is_ok());
            checker.publish();
            let verdict = taken(&mut checker);
            assert_eq!((verdict.passed, verdict.key_epoch), (true, 1));
            rekeyed(&mut ring, next, 2);
            let frame = parse(Crc32c::detect(), lease.bytes(), false);
            let frame = frame.expect("the datagram parses");
            let refused = ring
                .authenticate_checked(&frame, PEER, &verdict)
                .map(|_| ());
            assert_eq!(
                refused,
                Err(AuthError::KeyEpoch { found: 1 }),
                "form {cpu:?}, a frame that names epoch {named}"
            );
        }
    }
}

#[test]
fn a_job_pushed_under_the_old_epoch_fails_once_the_new_keys_are_installed() {
    let pool = test_pool(4, 1).unwrap();
    for cpu in forms() {
        let mut ring = keyed(&KEY, 1);
        let mut checker = started(4, cpu, &ring);
        let old = sealed(&ring, 1, &body(8192));
        let verdict_of = |checker: &mut BodyChecker<'static, u32>, datagram, key_epoch| {
            let (lease, hold) = packet(&pool, datagram);
            let pushed = job(1, key_epoch, &lease, &hold);
            assert!(checker.push(hold, pushed).is_ok());
            checker.publish();
            let verdict = taken(checker);
            (verdict.passed, verdict.key_epoch)
        };
        assert_eq!(verdict_of(&mut checker, &old, 1), (true, 1));
        rekeyed(&mut ring, &OTHER_KEY, 2);
        checker.rekey(&ring);
        assert_eq!(verdict_of(&mut checker, &old, 1), (false, 1), "{cpu:?}");
        assert_eq!(verdict_of(&mut checker, &old, 2), (false, 2), "{cpu:?}");
        let new = sealed(&ring, 2, &body(8192));
        assert_eq!(verdict_of(&mut checker, &new, 2), (true, 2), "{cpu:?}");
    }
}

#[test]
fn no_key_copy_is_left_behind_the_end() {
    for cpu in forms() {
        let mut ring = keyed(&KEY, 1);
        let mut checker = started(4, cpu, &ring);
        let census = checker.census();
        let copies = if cpu.is_some() { 2 } else { 1 };
        assert_eq!(checker.key_copies(), copies);
        rekeyed(&mut ring, &OTHER_KEY, 2);
        checker.rekey(&ring);
        within("the thread's collection", || checker.key_copies() == copies);
        rekeyed(&mut ring, &KEY, 3);
        checker.rekey(&ring);
        assert!(checker.end().is_empty());
        assert_eq!(census.load(Ordering::Relaxed), 0, "form {cpu:?}");
    }
}

#[test]
fn a_packet_its_upload_dropped_stays_off_the_free_stack_until_its_verdict_is_taken() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(8192)));
        let pushed = job(1, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
        drop(lease);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(pool.report().free, 3, "form {cpu:?}");
        assert!(taken(&mut checker).passed);
        assert_eq!(pool.report().free, 4, "form {cpu:?}");
    }
}

/// The volume holds a packet's body for its write while the check holds it too. It lays the record's header into the pad ahead of the first body of an upload and zeros behind a last one, up to the page's end. The packet lies where the network card leaves it, with its body on a page's start behind the network's 42 bytes, for a body of one byte, the first of an upload of 253,888 bytes and a whole one. The packet then still holds its header and its header tag as sent, and the check that runs behind both writes passes.
#[test]
fn the_volume_s_writes_beside_a_held_body_leave_the_packet_s_header_to_its_check() {
    const NETWORK: usize = 42;
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    for (pad, len) in [(0, 1), (236, 7_956), (0, 8_192)] {
        let body = body(len);
        let count = if pad > 0 { 2 } else { 1 };
        let total = (len + (count - 1) * 8192) as u32;
        let header = Header {
            total: u64::from(total),
            body_len: total,
            count: count as u32,
            offset: (pad as u64) << 48,
            ..header(1, &body)
        };
        let lead = vec![0; HEADER_TAG_LEN + pad];
        let sent = [&encoded(&ring, &header, &body)[..], &lead, &body].concat();
        let mut lease = pool.acquire(PacketUse::Data).expect("a free buffer");
        lease.buffer_mut()[NETWORK..][..sent.len()].copy_from_slice(&sent);
        lease.set_len(NETWORK + sent.len());
        lease.keep(NETWORK..NETWORK + sent.len());
        let held = sent.len() - len..sent.len();
        let hold = pool.hold_inner(&mut lease, held.clone());
        let hold = hold.expect("the check's reference");
        let mut checker = started(1, None, &ring);
        let pushed = job(1, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
        // SAFETY: no reference into the lease's bytes from before this call is used behind it.
        let edged = unsafe { pool.hold_edged(&mut lease, held, pad as u32) };
        let mut edged = edged.expect("the volume's reference");
        assert!(pad == 0 || edged.put_front(&vec![0xEE; pad]), "{len} bytes");
        assert!(edged.pad_back(), "{len} bytes: zeros up to the page's end");
        assert_eq!(edged.bytes().len(), (pad + len).next_multiple_of(4096));
        assert!(edged.bytes()[..pad].iter().all(|&byte| byte == 0xEE));
        let front = HEADER_LEN + HEADER_TAG_LEN;
        assert_eq!(lease.bytes()[..front], sent[..front], "{len} bytes");
        assert!(taken(&mut checker).passed, "{len} bytes");
    }
}

#[test]
fn a_hold_whose_buffer_holds_no_whole_header_ahead_of_the_body_makes_no_job() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let (_lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
    let made = |lead: u32| Job::new(1, PEER, 1, ENDPOINT, lead, &hold).is_some();
    let (offset, _) = hold.span();
    assert!(offset as usize >= BODY_AT);
    for (lead, whole) in [
        (HEADER_LEN as u32 - 1, false),
        (HEADER_LEN as u32, true),
        (offset, true),
        (offset + 1, false),
        (u32::MAX, false),
    ] {
        assert_eq!(made(lead), whole, "{lead} bytes ahead");
    }
}

#[test]
fn verdicts_come_back_in_push_order_and_a_push_past_the_slots_hands_its_job_back() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    let lens = [1024, 2048, 100];
    for cpu in forms() {
        let mut checker = started(2, cpu, &ring);
        let mut leases = Vec::new();
        let mut third = None;
        for (place, len) in (0..).zip(lens) {
            let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
            let pushed = job(place, 1, &lease, &hold);
            leases.push(lease);
            third = checker.push(hold, pushed).err();
            assert_eq!(third.is_some(), place == 2, "form {cpu:?}, place {place}");
        }
        assert!(checker.take().is_none(), "a job taken ahead of its publish");
        checker.publish();
        assert_eq!((checker.out(), checker.owed()), (2, 1024 + 2048));
        let third = third.expect("the third push is handed back");
        let here = checker
            .check_here(&third)
            .expect("the job lies in its hold");
        let crc = Crc32c::detect().checksum(&body(100));
        assert_eq!((here.place, here.passed, here.checksum), (2, true, crc));
        assert_eq!(taken(&mut checker).place, 0);
        assert_eq!(taken(&mut checker).place, 1);
        assert!(checker.take().is_none());
        let (_lease, other) = packet(&pool, &sealed(&ring, 1, &body(100)));
        let misplaced = job(5, 1, &leases[2], &third.hold);
        let refused = checker.push(other, misplaced).err();
        let refused = refused.expect("a job outside the hold it is pushed with");
        assert!(checker.check_here(&refused).is_none());
        assert_eq!(checker.out(), 0);
    }
}

#[test]
fn a_panic_in_the_thread_resumes_in_take_and_the_job_s_hold_stays_until_the_checker_drops() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let planted = |_: &_, _: &Job<u32>| -> Verdict<u32> { panic!("planted in the pass") };
    let mut checker: BodyChecker<'static, u32> =
        Checker::started(4, thread_cpu(), &ring, planted, Empty).expect("the checker starts");
    let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
    let pushed = job(1, 1, &lease, &hold);
    assert!(checker.push(hold, pushed).is_ok());
    checker.publish();
    drop(lease);
    within("the thread's end", || checker.failed());
    let resumed = catch_unwind(AssertUnwindSafe(|| checker.take()));
    let payload = resumed.expect_err("a take with a job out behind the thread's panic");
    assert_eq!(payload.downcast_ref(), Some(&"planted in the pass"));
    assert!(catch_unwind(AssertUnwindSafe(|| checker.take())).is_err());
    assert_eq!((checker.out(), pool.report().free), (1, 3));
    drop(checker);
    assert_eq!(pool.report().free, 4);
}

#[test]
fn the_thread_runs_its_passes_on_the_cpu_it_was_started_with() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let cpu = thread_cpu();
    let seen = Arc::new(AtomicU32::new(u32::MAX));
    let ran = Arc::clone(&seen);
    let recorded = move |keys: &_, job: &Job<u32>| {
        let on = crate::soak::current_cpu().unwrap_or(u32::MAX);
        ran.store(on, Ordering::Relaxed);
        // SAFETY: the checker keeps the job's hold until this case takes the verdict.
        unsafe { pass(keys, job) }
    };
    let mut checker: BodyChecker<'static, u32> =
        Checker::started(4, cpu, &ring, recorded, Empty).expect("the checker starts");
    let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
    let pushed = job(1, 1, &lease, &hold);
    assert!(checker.push(hold, pushed).is_ok());
    checker.publish();
    assert!(taken(&mut checker).passed);
    assert_eq!(seen.load(Ordering::Relaxed) as usize, cpu);
}

#[test]
fn a_start_refuses_no_capacity_and_a_cpu_the_thread_can_not_take() {
    let ring = keyed(&KEY, 1);
    let kind = |capacity, cpu| {
        let started: std::io::Result<BodyChecker<'static, u32>> =
            Checker::start(capacity, cpu, &ring);
        started.map(|_| ()).map_err(|error| error.kind())
    };
    let invalid = Err(std::io::ErrorKind::InvalidInput);
    for cpu in forms() {
        assert_eq!(kind(0, cpu), invalid, "form {cpu:?}");
        assert_eq!(kind((1 << 31) + 1, cpu), invalid, "form {cpu:?}");
    }
    assert_eq!(kind(4, Some(1 << 20)), invalid);
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let outside = (0..1024).rev().find(|&cpu| !permitted.contains(cpu));
    let outside = outside.expect("a CPU number below 1,024 outside the permitted set");
    let started: std::io::Result<BodyChecker<'static, u32>> =
        Checker::start(4, Some(outside), &ring);
    let error = started
        .map(|_| ())
        .expect_err("a CPU outside the permitted set");
    assert_eq!(error.raw_os_error(), Some(libc::EINVAL));
}

struct Units {
    left: Arc<AtomicU32>,
    order: Arc<Mutex<Vec<Option<u32>>>>,
}

impl Source for Units {
    fn take_one(&mut self, _keys: &BodyKeys) -> bool {
        let took = self.left.load(Ordering::Acquire) > 0;
        if took {
            self.left.fetch_sub(1, Ordering::AcqRel);
            self.order.lock().expect("the order").push(None);
        }
        took
    }
}

#[test]
fn the_thread_takes_one_unit_of_the_source_ahead_of_each_job_s_pass_and_the_rest_where_no_job_waits()
 {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let (left, gate) = (Arc::new(AtomicU32::new(2)), Arc::new(AtomicU32::new(0)));
    let order = Arc::new(Mutex::new(Vec::new()));
    let source = Units {
        left: Arc::clone(&left),
        order: Arc::clone(&order),
    };
    let (open, seen) = (Arc::clone(&gate), Arc::clone(&order));
    let recorded = move |keys: &_, job: &Job<u32>| {
        seen.lock().expect("the order").push(Some(job.place));
        while job.place == 0 && open.load(Ordering::Acquire) == 0 {
            std::hint::spin_loop();
        }
        // SAFETY: the checker keeps the job's hold until this case takes the verdict.
        unsafe { pass(keys, job) }
    };
    let mut checker: BodyChecker<'static, u32> =
        Checker::started(4, thread_cpu(), &ring, recorded, source).expect("the checker starts");
    within("two units with no job pushed", || {
        left.load(Ordering::Acquire) == 0
    });
    let push = |checker: &mut BodyChecker<'static, u32>, place: u32| {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
        let pushed = job(place, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
    };
    push(&mut checker, 0);
    within("the first pass", || {
        order.lock().expect("the order").len() == 3
    });
    push(&mut checker, 1);
    push(&mut checker, 2);
    left.store(3, Ordering::Release);
    gate.store(1, Ordering::Release);
    for place in 0..3 {
        assert_eq!(taken(&mut checker).place, place);
    }
    within("the third unit", || left.load(Ordering::Acquire) == 0);
    assert!(checker.end().is_empty());
    let order = order.lock().expect("the order");
    let unit = None;
    let turns = [unit, unit, Some(0), unit, Some(1), unit, Some(2), unit];
    assert_eq!(*order, turns);
}

#[test]
fn the_copied_keys_give_a_session_the_ring_s_data_hash_and_none_for_another_epoch() {
    let ring = keyed(&KEY, 1);
    let keys = ring.body_keys();
    let nonces = (OWNER_NONCE, CLIENT_NONCE);
    let body = body(1000);
    let digest = |hash: &DataHash| hash.digest([&body[..600], &body[600..]]);
    let copied = keys.with_data_hash((PEER, 1), ENDPOINT, nonces, digest);
    assert!(copied.is_some());
    assert_eq!(
        copied,
        ring.data_digest(PEER, ENDPOINT, nonces, [&body, &[]])
    );
    let other_session = (OWNER_NONCE, [0x0D; 16]);
    let other = keys.with_data_hash((PEER, 1), ENDPOINT, other_session, digest);
    assert_eq!(
        other,
        ring.data_digest(PEER, ENDPOINT, other_session, [&body, &[]])
    );
    assert_ne!(other, copied);
    assert_eq!(
        keys.with_data_hash((PEER, 2), ENDPOINT, nonces, digest),
        None
    );
    assert_eq!(
        keys.with_data_hash((PeerId(1), 1), ENDPOINT, nonces, digest),
        None
    );
}

/// On little-endian AArch64 with NEON, AES, SHA3, and CRC, the kept-key check takes the body's CRC32C from the digest pass. The 1-byte and 3,000-byte bodies cover lengths below one 1,024-byte step and between whole steps, respectively.
#[test]
fn the_copied_keys_check_a_body_of_any_length_with_one_read_of_it() {
    use crate::isa_witness::{Kernel, detected, runs};
    let ring = keyed(&KEY, 1);
    let keys = ring.body_keys();
    let crc = Crc32c::detect();
    for len in [3_000, 1_024, 1] {
        let datagram = sealed(&ring, 1, &body(len));
        let header: &[u8; HEADER_LEN] = datagram.first_chunk().expect("a whole header");
        let body = &datagram[BODY_AT..];
        let first = keys.check((PEER, 1), ENDPOINT, header, body);
        let scans = runs(Kernel::CrcPmull);
        let kept = keys.check((PEER, 1), ENDPOINT, header, body);
        let scans = runs(Kernel::CrcPmull) - scans;
        let reference = crc.checksum(body);
        for checked in [first, kept] {
            assert!(checked.passed(), "{len} bytes");
            assert_eq!(checked.checksum(), reference, "{len} bytes");
        }
        if cfg!(target_endian = "little")
            && detected!(aarch64: "neon", "aes", "sha3", "crc").present
        {
            assert_eq!(scans, 0, "{len} bytes: the digest pass gave the checksum");
        }
    }
}

struct Counted(Arc<AtomicU32>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn a_value_written_and_not_published_at_the_producer_s_drop_is_popped_or_dropped_once() {
    let drops = Arc::new(AtomicU32::new(0));
    let counted = || Counted(Arc::clone(&drops));
    let (mut producer, mut consumer) = ring::<Counted, Std>(4).expect("four slots");
    assert!(producer.write(counted()).is_ok());
    assert!(producer.write(counted()).is_ok());
    assert!(consumer.pop().is_none(), "a slot read past the shared tail");
    drop(producer);
    assert_eq!(drops.load(Ordering::Relaxed), 0);
    drop(consumer.pop().expect("the first written value"));
    assert_eq!(drops.load(Ordering::Relaxed), 1);
    drop(consumer);
    assert_eq!(drops.load(Ordering::Relaxed), 2, "the ring's drop");
}

#[test]
fn a_write_that_finds_the_ring_full_publishes_the_values_written_before_it() {
    let (mut producer, mut consumer) = ring::<u32, Std>(2).expect("two slots");
    assert_eq!(producer.write(1), Ok(()));
    assert_eq!(producer.write(2), Ok(()));
    assert_eq!(consumer.pop(), None, "a slot read past the shared tail");
    assert_eq!(producer.write(3), Err(3));
    let popped = [consumer.pop(), consumer.pop(), consumer.pop()];
    assert_eq!(popped, [Some(1), Some(2), None]);
    assert_eq!(producer.write(3), Ok(()));
    assert_eq!(consumer.pop(), None, "a slot read past the shared tail");
    producer.publish();
    assert_eq!([consumer.pop(), consumer.pop()], [Some(3), None]);
}

fn burst<'p>(
    checker: &mut BodyChecker<'static, u32>,
    pool: &'p PacketPool<'static>,
    ring: &KeyRing,
    jobs: u32,
) -> Vec<PacketLease<'p>> {
    let pushed = |place| {
        let (lease, hold) = packet(pool, &sealed(ring, 1, &body(1024)));
        let pushed = job(place, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok(), "place {place}");
        lease
    };
    (0..jobs).map(pushed).collect()
}

#[test]
fn one_publish_hands_over_a_burst_of_one_job_of_three_and_of_every_slot() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        for jobs in [1, 3, 4] {
            let leases = burst(&mut checker, &pool, &ring, jobs);
            assert!(checker.take().is_none(), "a job taken ahead of its publish");
            checker.publish();
            for place in 0..jobs {
                let verdict = taken(&mut checker);
                assert_eq!((verdict.place, verdict.passed), (place, true), "{cpu:?}");
            }
            assert_eq!((checker.out(), checker.take().map(|_| ())), (0, None));
            drop(leases);
        }
    }
}

#[test]
fn an_end_behind_a_burst_that_was_not_published_returns_each_job_s_verdict() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    for cpu in forms() {
        let mut checker = started(4, cpu, &ring);
        let leases = burst(&mut checker, &pool, &ring, 3);
        let rest = checker.end();
        let rest: Vec<_> = rest.iter().map(|v| (v.place, v.passed)).collect();
        assert_eq!(rest, [(0, true), (1, true), (2, true)], "form {cpu:?}");
        drop(leases);
        assert_eq!(pool.report().free, 4, "form {cpu:?}");
    }
}

#[test]
fn a_take_returns_its_slot_at_the_release_and_a_consumer_s_drop_releases() {
    let (mut producer, mut consumer) = ring::<u32, Std>(2).expect("two slots");
    assert_eq!((producer.write(1), producer.write(2)), (Ok(()), Ok(())));
    producer.publish();
    let first = (consumer.seen(), consumer.take(), consumer.seen());
    assert_eq!(first, (0, Some(1), 1));
    assert_eq!(consumer.take(), Some(2));
    assert_eq!(
        producer.write(3),
        Err(3),
        "a slot written ahead of its release"
    );
    consumer.release();
    assert_eq!(producer.write(3), Ok(()));

    let drops = Arc::new(AtomicU32::new(0));
    let counted = || Counted(Arc::clone(&drops));
    let (mut producer, mut consumer) = ring::<Counted, Std>(2).expect("two slots");
    assert!(producer.write(counted()).is_ok());
    assert!(producer.write(counted()).is_ok());
    producer.publish();
    let taken = consumer.take().expect("the first value");
    drop(consumer);
    drop(producer);
    assert_eq!(
        drops.load(Ordering::Relaxed),
        1,
        "the value left in the ring"
    );
    drop(taken);
    assert_eq!(drops.load(Ordering::Relaxed), 2);
}

#[test]
fn the_thread_publishes_a_burst_s_verdicts_behind_its_last_pass_and_behind_two_at_the_latest() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(16, 1).unwrap();
    let (gate, passes) = (
        Arc::new(AtomicU32::new(u32::MAX)),
        Arc::new(AtomicU32::new(0)),
    );
    let (held, passed) = (Arc::clone(&gate), Arc::clone(&passes));
    let gated = move |keys: &_, job: &Job<u32>| {
        while held.load(Ordering::Acquire) == job.place {
            std::hint::spin_loop();
        }
        // SAFETY: the checker keeps the job's hold until this case takes the verdict.
        let verdict = unsafe { pass(keys, job) };
        passed.fetch_add(1, Ordering::AcqRel);
        verdict
    };
    let mut checker: BodyChecker<'static, u32> =
        Checker::started(16, thread_cpu(), &ring, gated, Empty).expect("the checker starts");
    let held_at = |checker: &mut BodyChecker<'static, u32>, jobs: u32, done: u32| {
        gate.store(jobs - 1, Ordering::Release);
        let leases = burst(checker, &pool, &ring, jobs);
        checker.publish();
        within("every pass ahead of the held one", || {
            passes.load(Ordering::Acquire) == done + jobs - 1
        });
        leases
    };

    let leases = held_at(&mut checker, 2, 0);
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        checker.take().is_none(),
        "a verdict ahead of its burst's end"
    );
    gate.store(u32::MAX, Ordering::Release);
    for place in 0..2 {
        assert_eq!(taken(&mut checker).place, place);
    }
    drop(leases);

    let leases = held_at(&mut checker, 4, 2);
    for place in 0..2 {
        assert_eq!(taken(&mut checker).place, place, "the first two");
    }
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        checker.take().is_none(),
        "the third ahead of its burst's end"
    );
    gate.store(u32::MAX, Ordering::Release);
    for place in 2..4 {
        assert_eq!(taken(&mut checker).place, place);
    }
    drop(leases);

    let leases = held_at(&mut checker, 2, 6);
    let open = Arc::clone(&gate);
    let opener = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        open.store(u32::MAX, Ordering::Release);
    });
    let rest: Vec<_> = checker.end().iter().map(|v| v.place).collect();
    assert_eq!(
        rest,
        [0, 1],
        "a stop with one job taken and its verdict unpublished"
    );
    opener.join().expect("the opener");
    drop(leases);
}

#[test]
fn a_panic_of_an_owner_s_checking_thread_counts_against_that_owner_though_take_raises_it_past_the_hook()
 {
    let id = "net::body_check::checker_tests::a_panic_of_an_owner_s_checking_thread_counts_against_that_owner_though_take_raises_it_past_the_hook";
    crate::exact_child::run(id, Duration::from_secs(120), || {
        use crate::host::panic_note::{adopt, bounded, mark};

        let (own, beside) = (mark(0), mark(1));
        adopt(Some(0));
        let ring = keyed(&KEY, 1);
        let pool = test_pool(4, 1).unwrap();
        let planted = |_: &_, _: &Job<u32>| -> Verdict<u32> { panic!("planted in the pass") };
        let mut checker: BodyChecker<'static, u32> =
            Checker::started(4, thread_cpu(), &ring, planted, Empty).expect("the checker starts");
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100)));
        let pushed = job(1, 1, &lease, &hold);
        assert!(checker.push(hold, pushed).is_ok());
        checker.publish();
        drop(lease);
        within("the thread's end", || checker.failed());
        let (taken, note) = bounded("owner.0", || checker.take());
        assert!(
            taken.is_none() && note.is_none(),
            "the take unwinds on the owner's thread and the hook reads no panic there"
        );
        adopt(None);
        assert!(
            own.struck(),
            "the panic of its checking thread counts against owner 0"
        );
        assert!(!beside.struck(), "the neighbour's mark reads none");
        drop(checker);
    });
}
