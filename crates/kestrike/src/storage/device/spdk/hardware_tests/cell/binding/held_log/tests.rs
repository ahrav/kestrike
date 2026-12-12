//! Each case runs in a child process, because a set latch and an installed callback last for the life of their process.

use std::time::Duration;

use super::HeldLog;
use crate::native::{EnvError, Environment, refused_pre_init};

const CHILD: Duration = Duration::from_secs(120);

/// `HeldLog::begin_at` returns `None` when the latch becomes set between the caller's clear reading and the first callback installation attempt.
#[test]
fn a_latch_set_between_a_hold_s_read_and_its_install_gives_no_hold() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_latch_set_between_a_hold_s_read_and_its_install_gives_no_hold",
    );
    crate::exact_child::run(id, CHILD, || {
        let read = Environment::latched();
        assert!(!read, "premise: the child starts with the latch clear");
        let refused = refused_pre_init();
        assert!(
            matches!(refused, Some(EnvError::PreInit(_))),
            "premise: the attempt ends at its pre-init hook: {refused:?}"
        );
        assert!(Environment::latched(), "premise: the attempt set the latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let late = unsafe { HeldLog::begin_at(read) };
        assert!(late.is_none(), "a hold installed behind the set latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let later = unsafe { HeldLog::begin() };
        assert!(later.is_none(), "a later hold installed behind the latch");
    });
}

/// `HeldLog::begin` returns a hold while the latch is set when an earlier hold installed the callback, and that hold keeps SPDK's error lines in the shim's buffer.
#[test]
fn a_hold_begins_under_the_set_latch_once_a_hold_has_installed_the_callback() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_hold_begins_under_the_set_latch_once_a_hold_has_installed_the_callback",
    );
    crate::exact_child::run(id, CHILD, || {
        // SAFETY: this thread is the child's one caller of SPDK.
        let first = unsafe { HeldLog::begin() };
        assert!(first.is_some(), "premise: the first hold installs");
        drop(first);
        let refused = refused_pre_init();
        assert!(
            matches!(refused, Some(EnvError::PreInit(_))),
            "premise: the attempt ends at its pre-init hook: {refused:?}"
        );
        assert!(Environment::latched(), "premise: the attempt set the latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let held = unsafe { HeldLog::begin() };
        assert!(held.is_some(), "a hold behind the install was refused");
        let mut id = spdk_sys::spdk_nvme_transport_id::default();
        // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
        let parsed =
            unsafe { spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, c"traddr".as_ptr()) };
        assert_ne!(parsed, 0, "premise: the parse logs its refusal");
        let (mut part, mut refused) = ([0u8; 4096], 0u64);
        // SAFETY: `part` is writable for its length and `refused` for one count.
        let taken = unsafe {
            spdk_sys::spdk_sys_log_take(part.as_mut_ptr().cast(), part.len(), &raw mut refused)
        };
        let lines = String::from_utf8_lossy(&part[..taken]);
        let told = "*ERROR*: Failed to parse transport ID\n";
        assert!(lines.ends_with(told), "the hold kept {lines:?}");
    });
}
