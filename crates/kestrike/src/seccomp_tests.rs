use std::panic;
use std::time::Duration;

use crate::exact_child;
use crate::seccomp::install;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

fn statement(code: u32, jt: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf: 0,
        k,
    }
}

/// The second filter answers each `seccomp` call with success and the value
/// 0. Descriptor 0 is the child's standard input, so an install that adopted
/// it would close a descriptor it never opened. A fresh child runs the case
/// alone, so both filters end with it.
#[test]
fn a_plain_install_returns_no_listener_and_a_listener_install_adopts_a_listener_alone() {
    exact_child::run(
        "seccomp_tests::a_plain_install_returns_no_listener_and_a_listener_install_adopts_a_listener_alone",
        CHILD_DEADLINE,
        || {
            let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
            assert!(
                install(&allow, 0).is_none(),
                "a plain install returns no listener"
            );
            assert!(
                install(&allow, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER).is_some(),
                "a listener install behind an earlier filter returns its listener"
            );
            // The system call's number is the first word of `seccomp_data`.
            let answered = [
                statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
                statement(
                    libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                    1,
                    libc::SYS_seccomp as u32,
                ),
                statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
                statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ERRNO),
            ];
            install(&answered, 0);
            let adopted =
                panic::catch_unwind(|| install(&allow, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER));
            let refused = adopted.expect_err("an install that adopts the filter's 0 returns");
            let text = refused
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_default();
            assert!(
                text.starts_with("premise: the value seccomp returned names a seccomp listener"),
                "{text}"
            );
        },
    );
}
