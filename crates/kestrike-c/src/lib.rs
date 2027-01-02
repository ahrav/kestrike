//! Kestrike's C interface.
//!
//! The crate builds one shared library, `libkestrike_c.so`, for C programs
//! that link it or load it through `dlopen`. The library that ships is the
//! one `cargo build --locked --release -p kestrike-c` builds, an invocation
//! for this crate alone: a build of the whole workspace unifies features
//! across its members and can give another artifact.
//!
//! The library holds the cache crate and, through it, the native layer:
//! every SPDK and DPDK archive the native build links whole, with the
//! constructors that register the NVMe PCIe transport, the PCI bus, the ENA
//! PMD and the ring mempool handlers. The cache crate links the native layer
//! on 64-bit Linux alone, and the crate is built for that target alone: its
//! build script links the library with `-z nodelete`, an option of ELF
//! linkers, so that it stays mapped until its process exits, and names the
//! library's file name as its soname, so that a program linked against the
//! file records that name and no path. The crate's
//! test targets hold no case on another target.
//!
//! This file holds the exported items, one for each call that
//! `include/kestrike.h` declares, and names one module, [`assertions`]: the
//! constant items that hold every build of the crate to the committed rows
//! of each record's layout and to each call's type. An item's body is one
//! call of the boundary's guard around one function of the cache crate's
//! module `native::hosted::boundary`, which holds the records, the checks and
//! the tables; an item holds no logic of its own, and a panic inside its
//! call returns the guard's value and crosses no C frame. That holds for a
//! build whose panics unwind, so the one item beside the import refuses
//! every other build. The header states
//! each call's contract, and the function behind an item what it reads and
//! writes.

mod assertions;

use kestrike::native::hosted::boundary;

// The guard catches a panic by its unwind. Under any other strategy there
// is none: a panic inside a call would end the caller's process where the
// header promises `KESTRIKE_PANICKED`.
#[cfg(not(panic = "unwind"))]
compile_error!("the C interface's library needs panics that unwind");

/// Returns the generation of the interface's ABI, the header's
/// `KESTRIKE_ABI_VERSION`, or 0, a number no generation holds, where the call
/// panicked.
///
/// In C: `uint32_t kestrike_version(void)`. The call takes nothing and reads
/// no state, so a program may make it at any time and from any thread.
#[unsafe(no_mangle)]
pub extern "C" fn kestrike_version() -> u32 {
    boundary::guarded(boundary::version)
}

/// Starts the process's hosted client.
///
/// # Safety
///
/// The contract of [`boundary::start`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_start(
    config: *const boundary::Config,
    result: *mut boundary::StartResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::start(config, result) })
}

/// Stops a runtime and writes what the stop left.
///
/// # Safety
///
/// The contract of [`boundary::stop`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_stop(
    runtime: boundary::RuntimeToken,
    report: *mut boundary::StopReport,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::stop(runtime, report) })
}

/// Writes the token of a runtime's handle.
///
/// # Safety
///
/// The contract of [`boundary::handle`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_handle(
    runtime: boundary::RuntimeToken,
    handle: *mut boundary::HandleToken,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::handle(runtime, handle) })
}

/// Writes the time on a runtime's clock.
///
/// # Safety
///
/// The contract of [`boundary::now_us`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_now_us(handle: boundary::HandleToken, now_us: *mut u64) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::now_us(handle, now_us) })
}

/// Writes one snapshot of a runtime's counters.
///
/// # Safety
///
/// The contract of [`boundary::counters`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_counters(
    handle: boundary::HandleToken,
    size: u32,
    record: *mut boundary::CountersRecord,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::counters(handle, size, record) })
}

/// Writes the count of the endpoints' rows and, where the caller's array holds them, each row.
///
/// # Safety
///
/// The contract of [`boundary::counters_peers`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_counters_peers(
    handle: boundary::HandleToken,
    size: u32,
    rows: *mut boundary::PeerRow,
    capacity: u32,
    count: *mut u32,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::counters_peers(handle, size, rows, capacity, count) })
}

/// Submits a get.
///
/// # Safety
///
/// The contract of [`boundary::get`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_get(
    handle: boundary::HandleToken,
    key: *const u8,
    intended_us: u64,
    deadline_us: u64,
    result: *mut boundary::SubmitResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::get(handle, key, intended_us, deadline_us, result) })
}

/// Submits an invalidate.
///
/// # Safety
///
/// The contract of [`boundary::invalidate`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_invalidate(
    handle: boundary::HandleToken,
    key: *const u8,
    low: u64,
    high: u64,
    intended_us: u64,
    deadline_us: u64,
    result: *mut boundary::SubmitResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe {
        boundary::invalidate(handle, key, low, high, intended_us, deadline_us, result)
    })
}

/// Lends one entry's buffer for a put.
///
/// # Safety
///
/// The contract of [`boundary::lend`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_lend(
    handle: boundary::HandleToken,
    result: *mut boundary::LendResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::lend(handle, result) })
}

/// Copies a caller's bytes into a loan: the one copy a caller's calls make of a put's bytes.
///
/// # Safety
///
/// The contract of [`boundary::lent_write`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_lent_write(
    handle: boundary::HandleToken,
    loan: boundary::LoanToken,
    bytes: *const u8,
    len: u32,
    written: *mut u64,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::lent_write(handle, loan, bytes, len, written) })
}

/// Submits a put of the bytes written on a loan, which spends the loan.
///
/// # Safety
///
/// The contract of [`boundary::lent_put`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_lent_put(
    handle: boundary::HandleToken,
    loan: boundary::LoanToken,
    put: *const boundary::Put,
    result: *mut boundary::SubmitResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::lent_put(handle, loan, put, result) })
}

/// Returns a loan that was never put.
#[unsafe(no_mangle)]
pub extern "C" fn kestrike_lent_release(
    handle: boundary::HandleToken,
    loan: boundary::LoanToken,
) -> i32 {
    boundary::guarded(|| boundary::lent_release(handle, loan))
}

/// Reads and removes a request's completion without waiting.
///
/// # Safety
///
/// The contract of [`boundary::take`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_take(
    handle: boundary::HandleToken,
    ticket: boundary::Ticket,
    taken: *mut boundary::Taken,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::take(handle, ticket, taken) })
}

/// Blocks to a request's terminal or its deadline, then reads and removes its completion.
///
/// # Safety
///
/// The contract of [`boundary::wait`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_wait(
    handle: boundary::HandleToken,
    ticket: boundary::Ticket,
    taken: *mut boundary::Taken,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::wait(handle, ticket, taken) })
}

/// Cancels a request.
///
/// # Safety
///
/// The contract of [`boundary::cancel`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_cancel(
    handle: boundary::HandleToken,
    ticket: boundary::Ticket,
    ended: *mut u32,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::cancel(handle, ticket, ended) })
}

/// Releases a completion a take or a wait kept: its bytes are dead from this call on.
#[unsafe(no_mangle)]
pub extern "C" fn kestrike_completion_release(
    handle: boundary::HandleToken,
    ticket: boundary::Ticket,
) -> i32 {
    boundary::guarded(|| boundary::completion_release(handle, ticket))
}

/// Moves a runtime's one principal to a new key on the client of every endpoint, or on none.
///
/// # Safety
///
/// The contract of [`boundary::rekey`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kestrike_rekey(
    handle: boundary::HandleToken,
    key_epoch: u32,
    key: *const u8,
    deadline_us: u64,
    result: *mut boundary::RekeyResult,
) -> i32 {
    // SAFETY: the caller's contract.
    boundary::guarded(|| unsafe { boundary::rekey(handle, key_epoch, key, deadline_us, result) })
}
