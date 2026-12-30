//! The network GET and PUT endpoints' substrate: one endpoint's fixed memory over the arena's packet pools, each request table charged when it is built, and the one datagram seam it drives.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: packet buffers are the [`BufferArena`](crate::storage::BufferArena)'s packet kinds, whose backing, padding, records and device reference counts the arena charges once; every request slot and census entry is allocated with its request table, a client's built from a validated [`EndpointConfig`] and an owner's at its start from its own checked configuration, and each table is charged to the caller's [`EngineBudget`](crate::storage::EngineBudget) when it is built, with nothing returned when it drops; of the native transport, [`PacketMempool`](crate::native::PacketMempool)'s constructors, [`Wire::new`](crate::native::Wire::new) and [`Burst::over`](crate::native::Burst::over) charge the heap state they allocate, the payload descriptor memory included, to that budget; from the host's hugepage reservation under [`EnvConfig::hugepage_dir`](crate::native::EnvConfig::hugepage_dir), outside that budget, DPDK allocates each mempool's native pool structure and the host-side queue allocations of an [`EnaPort`](crate::native::EnaPort) when it starts, which leave out the transmit submission ring: under the low-latency placement an `EnaPort` requires, that ring lives in the device's memory, and the host allocates its bookkeeping, its bounce buffers and a header staging buffer; [`crate::native`] states the accounts; a refused build or initialization leaves the caller's budget and configuration unchanged. Steady-state lease, admit, drain, release and send calls allocate nothing.
//! - A [`PacketLease`] holds one arena buffer exclusively, stays on its pool's thread, cannot outlive its pool and returns its buffer to that pool when dropped, so leases outlive an endpoint's polling and close safely. Data leases never take the receive pool's control reserve.
//! - A [`RequestId`] names a 16-bit slot and a 48-bit generation; within one table a released request's handle never names its successor, and a slot whose generation is exhausted retires. Live requests are active or draining, and both count against their peer's share and the table's total until released.
//! - A [`FragmentGeometry`] exists only for a storage geometry under which every 8192-byte fragment intersects at most two consecutive backing buffers.
//! - A [`Datagrams`] implementation handles bounded, nonblocking batches and reports the prefix of a send it took from its caller. It copies a datagram's header and inline pieces before the call returns; for a [`Payload::Retained`] piece it takes a [`NicHold`](crate::storage::NicHold) on the source's buffer incarnation before publishing the datagram to a device and releases every hold of a datagram it refused before returning, so a retained buffer returns to its free stack only after the device's last reference. A receive yields leases over buffers the device finished writing.
//! - Every received frame is authenticated per principal by a [`KeyRing`] before [`Sessions`] or any request state reads it; sessions bootstrap through HELLO, CHALLENGE, CONFIRM and READY, drop replays per direction, and re-key only while quiescent.
//! - An [`Owner`] consumes one cache facade, one registration and one volume of a single storage, serves each GET with a fresh lookup and one volume read bound to its request, releases a request only once its read drained, and writes each PUT from a principal its PUT grant names into a fill it publishes.
//! - A [`Client`] runs to completion on its caller's thread: it drives one session and its GETs through one bounded poll per call and reports its earliest timer deadline through [`Client::next_deadline_us`].
//! - The owner's [`ServeCore`] schedules the GET records held in [`OwnerRequests`], and the client's [`FetchCore`] carries one acquired version per request. A chunk remains retained until every device reference to its buffer returns and either the receipt base passes its last fragment or its request ends. The client's cumulative grant grows by one for each [`FragmentLease`] the application drops.
//! - [`parse`] accepts exactly the canonical frames, checking in the specified order up to the header crc with no allocation and no read past the received bytes; [`encode`] writes only canonical headers, folding the body crc over at most two borrowed payload slices and the header crc over the header.
//!
//! # Lifecycle
//!
//! Both endpoints run on one thread each and do bounded, nonblocking work per call, outside the owner volume's warm bootstrap, whose ticks the `volume` module's Tick bounds state, and outside a recovery of the owner's transport's device, which holds the turn's reclaim for its pause; the caller owns the loop and the clock, passing the current time in microseconds to every call that takes `now_us`. Clients on several threads share one [`ShardRoutes`] table. A client call whose session tenure is its shard's Bound tenure reads the table without a lock. So does a call whose frame leaves a route that holds a tenure, as a Candidate or Bound, unchanged: a response below that tenure, or an ownership frame that merges as a candidate and names that tenure or a lower one. Every other call that merges a frame into a route, and a read of a route that holds no tenure, waits for the table's lock, held for one route merge, read or count.
//!
//! An owner starts from a [`Bundle`] of one storage's cache facade, registration and attached volume, its peers' [`Keys`] with their PUT grant, a [`Datagrams`] transport and a receive [`PacketPool`]; [`Owner::start`] checks the bundle and charges every structure once, and a refusal returns the bundle whole in [`Refused`]. The caller then calls [`Owner::poll`] each turn; when the bootstrap reads `Unformatted`, it calls [`Owner::format`] once and, on `Ok`, keeps polling while the RESET writes land; on `Err` the bootstrap is withheld, and the caller closes the owner, polls until [`Owner::blockers`] returns `None` and shuts it down. Once [`Owner::readiness`] reads `Loaded`, the caller calls [`Owner::begin_replay`], and over restored bindings [`Owner::complete_replay`]; PUT reservations refuse `Bootstrapping` until readiness reads `Live`. Between turns it may stream local fills through [`Owner::receive_fill`] and [`Owner::publish_fill`], invalidate through [`Owner::invalidate`], or, with a fencing installed by [`Owner::install_coverage`], through [`Owner::invalidate_interval`] with [`Owner::cover_pending`] writing the coverage pages that acknowledge it, or [`Owner::cover_begin`] and [`Owner::cover_end`] around store requests the caller runs, and re-key with [`Owner::rekey`] while no request is live. [`Owner::close`] stops admission and sends and closes the volume; the caller keeps polling until [`Owner::blockers`] returns `None`, then [`Owner::shutdown`] returns the facade, the registration, the quiesce proof, the volume's driver, the transport and the counters in a [`Shutdown`], or the owner whole with its blockers. A turn that unwound poisons admission, reported by [`Owner::poisoned`], while every read keeps its custody until it drains.
//!
//! A client initializes from a [`ClientConfig`], its [`ClientMemory`] and one peer key with [`Client::initialize`]. A refused initialization returns the transport it was given in a [`ClientRefusal`]: the caller builds over it again or, for a native [`Burst`](crate::native::Burst), takes its port back, stops the port for the device's stop proof, releases the packet mempools with that proof and undoes the registration. The application builds one [`ShardRoutes`] table, whose capacity covers every shard its clients route over the table's life, charges it to its budget, and gives each client's memory a clone of the table's `Arc`. A client opens a session with [`Client::session`], and calls [`Client::poll`] in its own loop, sleeping no later than [`Client::next_deadline_us`] when it has nothing else to do. Under an active session, [`Client::get`] starts a GET or refuses it with a [`GetRefused`]; [`Client::take`] hands out its fragments in order as [`FragmentLease`]s, [`Client::outcome`] reports its one [`Outcome`], [`Client::cancel`] ends it early, and [`Client::retire`] frees its slot once its outcome is decided and any CANCEL went out. Taken leases stay readable after a timeout, a cancel or the client's close, and return their buffers when they drop. [`Client::put`] starts a PUT or refuses it with a [`PutRefused`]; [`Client::prepare`] declares its metadata and body lengths and TTL, [`Client::supply`] copies in one fragment's bytes, [`Client::put_outcome`] reports its one [`UploadOutcome`], and [`Client::abandon`] lets [`Client::retire`] free a PUT whose outcome is `Unknown`. GETs and PUTs share each endpoint's one request table, peer shares and wire generations, so a client's own uploads can fill its session slot cap and refuse its GET locally with [`GetRefused::RequestPressure`], while the owner's GET reserves keep slots of the owner's table for GETs and the application bounds its concurrent uploads to keep its own slots free for GETs. [`Client::close`] cancels every undecided GET, decides each live PUT `Unknown` or `NotStarted` as its possible send makes it, and sends the GETs' CANCELs, a batch per turn, until every one went out or the transport refuses a send, then returns the transport, whose device the caller stops before undoing its registration.
//!
//! An application that hands requests over with their deadlines builds a [`driver::Driver`] in place of calling the client itself. The driver owns one client for each configured owner endpoint behind one hub, routes each key to its slot's owner, keeps each get, put and invalidate in a bounded table, is turned by its caller on passed-in time, and writes exactly one terminal for every operation by the first turn at or after its deadline. It opens the client's session itself, at its first turn and again by its session policy: after a failed or lost session, after an unrouted refusal, and when the owner stays silent, each inside the bounds of [`driver::SessionPolicy`].
//!
//! # Transport
//!
//! In production both endpoints drive [`crate::native::Burst`] over an
//! [`EnaPort`](crate::native::EnaPort) on the host's dataplane ENI: the
//! owner in its poll loop, beside the SPDK volume, and the client on
//! the caller's thread, which initializes the environment, starts the port
//! and polls. Each turn's reclaim services the port's timers and returns
//! finished transmits, so retained read buffers come back with no further
//! incoming traffic. Taking the transport back from [`Owner::shutdown`] or
//! [`Client::close`] lets the caller prove the port stopped before it undoes
//! the shared registration. The owner's shutdown also hands back the
//! volume's driver, which the caller quiesces to a proven stop and detaches
//! once that registration was undone. The `kestrike-bind` tool moves each
//! owner's controller and ENI, and each client's ENI, to `vfio-pci` before
//! the process starts, on a host with hugepages reserved, a verified VFIO
//! posture and the approved write-combining modules.
//!
//! An owner is one process serving one volume; a host runs one owner
//! process per volume, each its own peer to clients at its own ENI address.
//!
//! # Production gates
//!
//! The simulated disk and network checks in this module's tests establish software behavior; the ignored host-pair suites in `ena_hardware_tests` and `host_pair_tests` exercise the bypass stack. Production use requires each external gate below, resolved by its owner with evidence from the approved host pair:
//!
//! - Host gate, host owner: hugepages and boot parameters, locked-memory and mapping limits, the verified VFIO mode, the approved write-combining modules with the live mapping evidence, supervisor containment, and, in no-IOMMU mode, the accepted abrupt-death limitation, on both host roles.
//! - Transport gate, transport owner: the host-pair suites passing over the dataplane ENIs, with low-latency placement, the allowance counters, the proven port stop, and in-place recovery, approved by the transport owner.
//! - Storage gate, storage owner: the SPDK driver's outcome rows, canary, proven stop and teardown order on a disposable EBS volume, before the endpoints serve a real one.
//! - Security gate, security and deployment owners: the threat envelope, unique keys, one live instance per principal, and the exact encrypted path, PMTU and rates, before production use of authentication and the transport. Every frame's tag covers its body, GET DATA's through a POLYVAL digest under a per-session data key (the `polyval` crate, a 32-block AVX-512 pass on x86_64 with `avx512f`, `avx512bw`, `avx512vbmi2` and `vpclmulqdq`, or a 64-block `pmull` pass on aarch64 with `neon`, `aes` and `sha3`, each computing the same function), so an on-path attacker without the peer key cannot change a body, including one that keeps its crc32c, without the receiver dropping the frame; the encrypted path is defense in depth for GET bytes.
//! - Capacity gate, capacity and service owners: object and metadata caps, every initialized memory, read, slot, pool, lease and right budget, same-key and local reserves, demand and bursts, poll gap and packet rates, before production sizing.
//! - Performance gate, performance owner: the latency, goodput, noncompletion and CPU targets and their confidence, measured on matched hardware, before production exit.

// The tests of the modules declared above the `unit_test!` below build in
// the library's test target: they reach the tree's `unit_test!`, which is
// the one in scope there. The architecture lanes, the hardware lane, the
// plant runner, the Quint replay and the tag comparison scan run tests of
// these modules in the library's target by name. `client`, `owner` and
// `takeover_history_tests::preserve_replay` keep their tests in that
// target too, each by a `unit_test!` of its own.
#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod client_tests;
#[cfg(test)]
mod data_hash_tests;
#[cfg(test)]
pub(crate) mod ena_hardware_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
pub(crate) mod host_pair_tests;
#[cfg(test)]
mod q1_replay_tests;
#[cfg(test)]
mod serve_tests;
#[cfg(test)]
mod sha_lanes_tests;
#[cfg(test)]
mod tag_compare_tests;
#[cfg(test)]
mod tag_group_tests;

// The tests of every module declared below this macro, and of the modules
// below those, build in the `net_unit` test target, whose root keeps what
// `net_unit_test!` receives; the library's test target drops them. A
// module below that defines its own `unit_test!` decides for itself.
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::net_unit_test! { $($test)* } };
}

pub mod activation;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod activation_tests;
#[cfg(test)]
mod adapters;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod adapters_tests;
#[cfg(test)]
pub(crate) use adapters::fills_written_in;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod attribution_tests;
#[cfg(test)]
pub(crate) mod audit;
mod auth;
pub(crate) use auth::SHA256_IV;
pub(crate) use auth::{Keyed, digest_bytes, keyed, outer_block, padded};
pub mod body_check;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod campaign_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod canonical_status_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod challenge_epoch_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod chunk_device_hold_tests;
mod client;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_bootstrap_resend_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_close_sources_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_due_put_data_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_echo_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_high_water_tests;
mod client_namespace;
#[cfg(kani)]
mod client_namespace_kani;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_namespace_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_repeated_ready_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_replacement_gets_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod client_response_high_water_tests;
#[cfg(test)]
mod client_route_full_table_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod closed_put_drain_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod composed_custody_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod composed_down_link_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod composed_held_turn_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod composed_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod composed_uncertain_reply_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod confirm_repeat_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod coverage_room_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod coverage_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod covered_body_length_tests;
mod data_hash;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod data_past_grant_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod data_receipt_window_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod data_tag_digest_tests;
mod datagram;
pub mod driver;
#[cfg(test)]
pub(crate) mod driver_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
pub(crate) mod entropy_tests;
pub mod envelope;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod envelope_allowance_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod envelope_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod error_before_serial_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod exposed_end_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod failing_transport_tests;
mod fetch;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod fetch_lease_reserve_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod fetch_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod former_core_lease_tests;
mod frame;
#[cfg(any(test, fuzzing))]
mod frame_differential;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_differential_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_kind_set_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_put_ack_grant_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_put_begin_duration_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_put_result_tests;
#[cfg(any(test, fuzzing))]
mod frame_reference;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_seed_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod frame_vector_tests;
mod geometry;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod geometry_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod get_bound_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod get_bytes_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod get_deadline_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod get_retry_wait_tests;
mod held;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod held_get_retry_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod held_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod hello_active_session_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod history_tests;
mod hit_walk;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod hit_walk_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod host_loss_recovery_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod hot_cold_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod late_chunk_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod left_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod lifecycle_tests;
pub(crate) mod linear_probe;
#[cfg(test)]
pub(crate) mod link;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod link_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod lost_link_close_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod manifest_grant_tests;
mod memory;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod memory_rebuild_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod memory_tests;
#[cfg(test)]
mod missing_collision_tests;
mod namespace;
#[cfg(kani)]
mod namespace_kani;
#[cfg(kani)]
mod namespace_route_kani;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod namespace_tests;
#[cfg(test)]
mod observe;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod orphan_lease_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_purge_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_put_begin_unavailable_tests;
#[cfg(test)]
mod owner_repeat_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_turn_write_commands_tests;
pub mod ownership;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod read_share_tests;
#[cfg(test)]
pub(crate) use observe::teardowns;
#[cfg(test)]
mod observe_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit)]
mod old_nonce_stale_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod oracle_endpoint_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod other_nonce_floor_tests;
mod owner;
#[cfg(test)]
pub(crate) use owner::tests as owner_tenure_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod header_tag_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod overload_allowance_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_deep_read_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_device_return_tests;
#[cfg(test)]
pub(crate) mod owner_drain_tests;
#[cfg(test)]
mod owner_entry_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_grant_bound_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_hit_checks_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_maintain_rest_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_peer_queue_pressure_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_start_maintenance_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_start_refusal_budget_tests;
#[cfg(test)]
pub(crate) mod owner_tests;
mod owner_view;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_view_contradiction_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod owner_window_order_tests;
mod pace;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod pace_model_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod paced_resend_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod packed_scene_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod packed_tests;
mod packet;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod packet_data_cap_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod packet_hold_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod packet_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod pad_block_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod paid_resend_tests;
mod parked;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod parked_joins_off_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod parked_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod path_limit_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod peer_get_reserve_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod peer_share_tests;
mod permit;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod permit_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod poll_alternation_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod poll_time_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod prepare_ttl_tests;
mod put;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_ahead_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_at_get_row_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_attempt_serials_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_buffer_wait_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_busy_lock_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_claim_wait_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_command_quota_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_conflict_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_ebs_checks_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_expired_clock_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_fragment_length_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_header_tag_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_held_answer_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_lend_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_newest_member_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_one_answer_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_permission_rekey_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_receipt_base_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_record_wait_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_replay_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_resend_key_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_retained_success_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_run_wait_end_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_saturated_page_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_terminal_window_tests;
#[cfg(test)]
pub(crate) mod put_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_turn_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod put_waiter_bound_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod read_answer_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod read_grant_bound_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod receipt_mask_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod refused_admission_slot_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod rekey_refusal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod replacement_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod replay_window_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod request_share_tests;
mod requests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod reserve_tests;
#[cfg(test)]
mod restart;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod restart_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod retired_upload_reply_tests;
#[cfg(test)]
pub(crate) mod rules;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod same_ack_backoff_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod same_boot_replacement_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serial_kind_tests;
mod serve;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_clone_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_data_crc_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_linger_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_logical_end_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_search_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serve_unsent_fragment_tests;
mod served;
pub(crate) mod serving;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serving_sigterm_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serving_terminal_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serving_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod serving_words_tests;
mod session;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod session_bootstrap_floor_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod session_older_boot_hello_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod session_rekey_nonce_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod session_rekey_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod session_repeat_confirm_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod settle_replay_tests;
mod sha_lanes;
#[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
pub(crate) mod sha_one;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod shaper_held_count_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod short_request_pass_tests;
mod slot_index;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod sources_refusal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod stale_session_data_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod status_literal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod superseded_get_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tag_input_tests;
#[cfg(test)]
mod tag_reference;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod takeover_damaged_unit_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
pub(crate) mod takeover_history_tests;
#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod takeover_serve_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod terminal_censor_tests;
#[cfg(test)]
pub(crate) mod terminal_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod timer_last_timestamp_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod transport_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod unknown_late_reply_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod unknown_version_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod unpublished_upload_tests;
mod upload;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_ahead_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_close_abandon_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_early_supply_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_full_receipt_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_grant_take_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_not_started_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_outcome_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_publication_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_read_back_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_resend_count_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_retention_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_retire_nic_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_sent_prefix_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_source_slot_tests;
#[cfg(test)]
mod upload_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_unknown_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod upload_untaken_begin_tests;
mod walk;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod walk_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod window_tests;
#[cfg(test)]
pub(crate) mod witness;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod witness_tests;
#[cfg(test)]
#[warn(clippy::disallowed_methods)]
pub(crate) mod world_tests;
#[cfg(test)]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod write_tiling_tests;

pub use auth::{
    AuthError, Authenticated, EntropyError, HeaderAuthenticated, KEY_LEN, KeyEntry, KeyError,
    KeyRing, TAG_LEN, boot_nonce,
};
pub use client::{
    ActiveSession, AdmissionRefusals, Client, ClientConfig, ClientConfigField, ClientError,
    ClientMemory, ClientRefusal, GetRefused, InvalidateSent, Invalidated, PollReport, PutRefused,
    SessionObserved, SessionState, route::ShardRoutes,
};
pub use client_namespace::{
    ClientNamespace, ClientRecord, ClientRequest, ClientRequests, IdentityPressure,
};
pub use datagram::{
    DatagramError, Datagrams, FRAME_OVERHEAD, HEADER_LEN, HEADER_TAG_LEN, MAX_DATAGRAM,
    MAX_PACKED_GETS, MAX_PAYLOAD_SLICES, MAX_PEERS, Outgoing, Payload, PeerId, Received,
};
pub use fetch::{
    Ask, Decider, FIRST_SEND_BUCKETS, Fetch, FetchConfig, FetchCore, FetchCoreError,
    FetchLadderError, FetchLimits, FetchPressure, FetchReport, FragmentLease, Outcome,
    OutcomeCounts, Releases, Terminal, Wanted,
};
pub use frame::{
    AUTHENTICATED_LEN, BOOTSTRAP_BODY_LEN, Direction, Field, Frame, FrameError,
    HEADER_TAG_INPUT_LEN, HEADER_TAG_LABEL, Header, HeaderTagInput, Kind, MAGIC, MAX_SLOT_CAP,
    MAX_WINDOW, MacInput, OtherVersion, RETRY_DOUBLINGS, Status, VERSION, encode, mac_input_for,
    parse, seal,
};
pub(crate) use frame::{INDEX_AT, KIND_AT, REQUEST_AT};
#[cfg(fuzzing)]
pub use frame_differential::{Verdict, judge};
pub(crate) use geometry::GET_WINDOW;
pub use geometry::{
    BUFFERS_PER_READ, FRAGMENT_LEN, FragmentGeometry, GeometryError, GeometryInputs,
    GeometryRefusal,
};
#[cfg(test)]
pub(crate) use geometry::{gets_backed, read_backed};
pub use memory::{
    EndpointConfig, EndpointConfigError, EndpointMemory, SourcesError, ValidEndpointConfig,
    sources, sources_charge,
};
pub use namespace::{
    Cached, Namespace, Operated, Operation, Refusal as NamespaceRefusal, Route, WireSlot,
};
pub(crate) use owner::INVALIDATIONS;
pub(crate) use owner::events as tick_events;
pub use owner::{
    Blockers, Bundle, DrainStage, DropReason, Handoff, Keys, Owner, OwnerCharges, OwnerConfig,
    OwnerError, OwnerRekeyError, OwnerReport, POLL_GAP_BUCKETS, Refused, RetainedCensus, Shutdown,
    TurnSources,
};
pub use pace::Pacer;
pub use packet::{
    PacketExhausted, PacketLease, PacketPool, PacketPoolError, PacketPoolReport, PacketUse,
};
pub use parked::{FollowConfig, ParkedReport};
pub(crate) use permit::PutPermits;
#[cfg(test)]
pub(crate) use put::{OFFERS, Offers};
pub use put::{PutConfig, PutReport, SMALL_FRAGMENTS};
pub use requests::{
    GENERATION_LIMIT, MAX_REQUEST_SLOTS, PeerCensus, RequestCensus, RequestId, RequestPressure,
    RequestTable,
};
pub use serve::{
    Chunk, ChunkInput, GetOutcome, GetRow, Manifest, Out, PressureRefusals, ReadEnd, Retained,
    Serve, ServeConfig, ServeCore, ServeReport,
};
pub use served::{Outcome as OwnerOutcome, Request as OwnerRequest, Requests as OwnerRequests};
pub use session::{
    Activation, Admitted, Bootstrap, CONFIRM_REPEATS, Caps, Opened, RekeyError, Replaced, Role,
    SessionReject, SessionReport, Sessions,
};
pub use upload::{
    PrepareRefused, SourceSlot, SupplyRefused, Upload, UploadConfig, UploadCore, UploadOutcome,
};
