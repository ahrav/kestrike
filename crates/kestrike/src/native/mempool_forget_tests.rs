//! After `mem::forget` consumes the `PacketMempool`, the device takes and returns receive buffers after an arena move, and after the arena drops.

use std::ffi::c_void;
use std::ptr;
use std::time::Duration;

use spdk_sys as sys;

use super::ena_tests::initialize_eal;
use super::env::Environment;
use super::mempool::{self, OpsState, PacketMempool, Role, entries};
use super::mock::{self, COUNT};
use super::registration::DeviceId;
use super::registration_tests::ready;
use crate::net::PacketPool;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, BufferPoolReport, EngineBudget, PacketLayout, PoolKind};

const RECEIVE: PoolKind = PoolKind::PacketReceive;

#[unit_fixture]
/// The mock native pool and the caller share the same leaked `OpsState`.
fn mocked_receive<'a>(
    view: &'a PacketPool<'a>,
    device: DeviceId,
) -> (PacketMempool<'a>, &'static OpsState) {
    let pool = view.served();
    let (span, spec) = pool.span();
    let layout = PacketLayout::of(spec.buffer_len as usize).unwrap();
    assert!(pool.claim_served(), "no other pool serves the kind");
    // SAFETY: the tests read the state's pool address and counts and make no buffer handle through it.
    let state: &'static OpsState = Box::leak(Box::new(unsafe {
        OpsState::new(
            Role::Receive,
            view.anchor().clone(),
            span + layout.mbuf_offset,
            spec.buffer_len.trailing_zeros(),
            spec.count,
        )
    }));
    // SAFETY: an all-zero pool structure is a valid empty value.
    let mp: &'static mut sys::rte_mempool = Box::leak(Box::new(unsafe { std::mem::zeroed() }));
    mp.__bindgen_anon_1.pool_data = ptr::from_ref(state).cast_mut().cast();
    (PacketMempool::mocked(mp, state, device), state)
}

/// `before` and `after` bracket the device's return of its one receive buffer, after `mem::forget` of the pool and the arena's move.
#[derive(Debug)]
struct Moved {
    /// The address of the pool the forgotten pool's ops state names.
    state_pool: usize,
    /// The address of the moved arena's receive pool.
    arena_pool: usize,
    before: BufferPoolReport,
    after: BufferPoolReport,
}

#[unit_fixture]
/// The device returns a receive buffer after `mem::forget` consumes the `PacketMempool` and `release` returns the moved arena in its error.
fn forget_then_move(real: bool) -> Moved {
    let (enqueue, dequeue) = entries(Role::Receive);
    let env = Environment::detached();
    // The `Vec` keeps its slot allocated after the arena moves out of it.
    let mut home = Vec::with_capacity(1);
    home.push(mock::owned_arena([COUNT; 3]));
    let mut budget = EngineBudget::new(usize::MAX);

    let (mp, posted, state_pool, lease) = {
        let arena = &home[0];
        let mut registration = ready(&env, arena);
        let lease = registration.device_attached();
        let view = PacketPool::new(arena, RECEIVE, 1).unwrap();
        let rx = if real {
            PacketMempool::receive(&view, &registration, &lease, c"forgotten-rx", &mut budget)
                .unwrap()
        } else {
            mocked_receive(&view, lease.device()).0
        };
        assert!(rx.armed());
        let mp = rx.as_ptr();
        let state_pool = ptr::from_ref(rx.ops().pool()).addr();
        let posted: *mut c_void = if real {
            // SAFETY: `mp` is a live packet pool and the calling thread holds an lcore.
            unsafe { sys::spdk_sys_rte_pktmbuf_alloc(mp) }.cast()
        } else {
            let mut slot = [ptr::null_mut(); 1];
            // SAFETY: `slot` holds one object pointer and `mp` is a mock pool of the receive ops.
            assert_eq!(unsafe { dequeue(mp, slot.as_mut_ptr(), 1) }, 0);
            slot[0]
        };
        assert!(!posted.is_null(), "the device took a buffer");
        drop(registration);
        std::mem::forget(rx);
        drop(view);
        (mp, posted, state_pool, lease)
    };

    let blocked = home.pop().unwrap().release().err();
    let arena: BufferArena<TestPlatform> = blocked
        .expect("release refuses while the kind is served")
        .arena;
    let arena_pool = ptr::from_ref(arena.pools().pool(RECEIVE)).addr();
    let before = arena.report(RECEIVE);
    if real {
        // SAFETY: `posted` is the mbuf the pool handed out, freed once.
        unsafe { sys::spdk_sys_rte_pktmbuf_free(posted.cast()) };
    } else {
        // SAFETY: `posted` is the object the mock pool's dequeue handed out, returned once.
        assert_eq!(unsafe { enqueue(mp, &posted, 1) }, 0);
    }
    let after = arena.report(RECEIVE);
    drop(lease);
    Moved {
        state_pool,
        arena_pool,
        before,
        after,
    }
}

#[unit_fixture]
fn judge(seen: &Moved) {
    let before = seen.before;
    assert_eq!(
        (before.free, before.posted, before.application),
        (COUNT - 1, 1, 0),
        "the moved arena holds the one buffer the device took"
    );
    let after = seen.after;
    assert_eq!(
        (
            seen.state_pool == seen.arena_pool,
            after.free,
            after.posted,
            after.application
        ),
        (true, COUNT, 0, 0),
        "(the ops state names the moved arena's pool, free, posted, application-held) after the \
         device's return: {seen:#x?}"
    );
}

#[test]
fn a_forgotten_receive_pool_returns_a_buffer_to_its_moved_arena() {
    crate::exact_child::run(
        "native::mempool_forget_tests::a_forgotten_receive_pool_returns_a_buffer_to_its_moved_arena",
        Duration::from_secs(120),
        || {
            mempool::register().expect("the ops register before the EAL initializes");
            initialize_eal();
            let seen = forget_then_move(true);
            crate::exact_child::report(&format!("{seen:#x?}"));
            judge(&seen);
        },
    );
}

#[test]
fn a_forgotten_mock_receive_pool_returns_a_buffer_to_its_moved_arena() {
    judge(&forget_then_move(false));
}

#[test]
fn a_forgotten_mock_receive_pool_serves_its_device_after_its_arena_drops() {
    let (enqueue, dequeue) = entries(Role::Receive);
    let env = Environment::detached();
    let arena = mock::owned_arena([COUNT; 3]);
    let mut registration = ready(&env, &arena);
    let lease = registration.device_attached();
    let view = PacketPool::new(&arena, RECEIVE, 1).unwrap();
    let (rx, state) = mocked_receive(&view, lease.device());
    let mp = rx.as_ptr();
    let mut slot = [ptr::null_mut(); 1];
    // SAFETY: `slot` holds one object pointer and `mp` is a mock pool of the receive ops.
    assert_eq!(unsafe { dequeue(mp, slot.as_mut_ptr(), 1) }, 0);
    drop(registration);
    std::mem::forget(rx);
    drop(view);
    assert_eq!(state.pool_owners(), 2, "the arena and the ops state");
    drop(arena);
    assert_eq!(
        state.pool_owners(),
        1,
        "the forgotten pool's ops state keeps the dropped arena's pools"
    );

    // Dropping the arena drops its `TestPlatform`, which unmaps the backing; the calls below pass buffer addresses and read pool counts only.
    // SAFETY: `slot` holds the object the dequeue handed out, returned once to the leaked mock pool.
    assert_eq!(unsafe { enqueue(mp, slot.as_ptr(), 1) }, 0);
    let returned = state.pool().report();
    // SAFETY: `slot` holds one object pointer and the leaked mock pool is live.
    assert_eq!(unsafe { dequeue(mp, slot.as_mut_ptr(), 1) }, 0);
    let taken = state.pool().report();
    assert_eq!(
        [(returned.free, returned.posted), (taken.free, taken.posted)],
        [(COUNT, 0), (COUNT - 1, 1)],
        "(free, posted) after the device's return and after its next take"
    );
    drop(lease);
}
