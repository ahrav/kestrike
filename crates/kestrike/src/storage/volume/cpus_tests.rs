use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::CpuSet;
use crate::bind::tool_tests::{
    MATCHED, answer_words, assert_unmatched, on_own_thread, thread_filters,
};
use crate::bind::{Word, raw};
use crate::exact_child;

/// Bounds the case's fresh process from its spawn.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

pub(crate) fn policy() -> Result<libc::c_int, Option<i32>> {
    let mut mode: libc::c_int = -1;
    // SAFETY: with no flag, a null mask and a null address, `get_mempolicy` writes one `c_int` through the first
    // word, which points to `mode`.
    let answer = unsafe {
        raw(
            libc::SYS_get_mempolicy,
            [(&raw mut mode).expose_provenance() as Word, 0, 0, 0, 0, 0],
        )
    };
    match answer {
        0 => Ok(mode),
        _ => Err(std::io::Error::last_os_error().raw_os_error()),
    }
}

fn lowest() -> CpuSet {
    let allowed = CpuSet::current().expect("premise: the thread's affinity reads");
    let cpu = allowed.cpus().next().expect("premise: an allowed CPU");
    CpuSet::from_cpus(&[cpu]).expect("premise: the CPU lies inside the mask")
}

#[test]
fn a_seated_thread_holds_its_set_and_reads_mpol_local_and_an_applied_set_alone_leaves_the_default()
{
    let ahead = policy();
    let seen = thread::spawn(|| {
        let one = lowest();
        let fresh = policy();
        one.apply_current()
            .expect("premise: the bind to an allowed CPU");
        let applied = policy();
        let refused = one.seat_current().expect("the bind to an allowed CPU");
        let refused = refused.map(|refused| refused.raw_os_error());
        let held = CpuSet::current().ok() == Some(one);
        (fresh, applied, refused, policy(), held)
    });
    let seen = seen.join().expect("the case's thread");
    assert_eq!(
        ahead,
        Ok(libc::MPOL_DEFAULT),
        "premise: the case's own thread"
    );
    assert_eq!(
        seen,
        (
            Ok(libc::MPOL_DEFAULT),
            Ok(libc::MPOL_DEFAULT),
            None,
            Ok(libc::MPOL_LOCAL),
            true
        ),
        "a fresh thread, the thread behind its bind, the refusal, the seated thread, and whether its mask is \
         the one CPU"
    );
    assert_eq!(policy(), ahead, "the seat changed its creator's policy");
}

#[test]
fn a_thread_started_behind_the_seat_inherits_mpol_local_and_one_started_ahead_keeps_the_default() {
    let seen = thread::spawn(|| {
        let (seated, wait) = mpsc::channel::<()>();
        let ahead = thread::spawn(move || {
            let woken = wait.recv();
            (woken.is_ok(), policy())
        });
        let set = CpuSet::current().expect("premise: the thread's affinity reads");
        let refused = set.seat_current().expect("the thread's own set");
        let refused = refused.map(|refused| refused.raw_os_error());
        seated.send(()).expect("premise: the earlier thread waits");
        let ahead = ahead.join().expect("the earlier thread");
        let behind = thread::spawn(policy).join().expect("the later thread");
        (refused, ahead, behind)
    });
    let seen = seen.join().expect("the case's thread");
    assert_eq!(
        seen,
        (None, (true, Ok(libc::MPOL_DEFAULT)), Ok(libc::MPOL_LOCAL)),
        "the refusal, the thread started ahead of the seat, and the thread started behind it"
    );
}

/// `seat_current` issues `set_mempolicy` with `MPOL_LOCAL` in its first word and 0 in the five others. The row's
/// filter answers those six words with [`MATCHED`] ahead of the handler. `seat_current` returns that error, the
/// thread's mask is the applied CPU, and the thread reads `MPOL_DEFAULT`.
#[test]
fn a_refused_memory_policy_is_returned_beside_the_applied_set_and_its_call_passes_five_zero_words()
{
    exact_child::run(
        "storage::volume::cpus_tests::a_refused_memory_policy_is_returned_beside_the_applied_set_and_its_call_passes_five_zero_words",
        CHILD_DEADLINE,
        || {
            let before = thread_filters();
            on_own_thread("set_mempolicy", refused_row);
            assert_eq!(
                thread_filters(),
                before,
                "the row adds no filter to the case's thread"
            );
        },
    );
}

fn refused_row() {
    let one = lowest();
    assert_eq!(policy(), Ok(libc::MPOL_DEFAULT), "premise: a fresh thread");
    let words = [Word::from(libc::MPOL_LOCAL), 0, 0, 0, 0, 0];
    answer_words(libc::SYS_set_mempolicy, words, MATCHED);
    let refused = one.seat_current().expect("the bind to an allowed CPU");
    assert_eq!(
        refused.and_then(|refused| refused.raw_os_error()),
        Some(MATCHED),
        "seat_current under the filter"
    );
    assert_eq!(CpuSet::current().ok(), Some(one), "the applied set");
    assert_eq!(
        policy(),
        Ok(libc::MPOL_DEFAULT),
        "the filter answered ahead of the handler"
    );
    // SAFETY: `set_mempolicy` reads its first three words, and with `MPOL_LOCAL`, a null mask and a bit count of
    // 0 it reads no memory.
    unsafe { assert_unmatched(libc::SYS_set_mempolicy, words) };
}
