use std::ffi::OsStr;
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt;

use super::*;

#[test]
fn a_free_port_is_one_no_socket_holds() {
    let port = free_port().unwrap();
    assert_ne!(port, 0);
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    for _ in 0..20 {
        assert_ne!(free_port().unwrap(), port);
    }
    drop(listener);
}

#[test]
fn a_claimed_port_makes_the_next_claim_draw_again_and_a_closed_claim_frees_it() {
    let (port, claim) = claim_port().unwrap();
    let mut drawn = vec![port];
    let mut draw = || Ok(drawn.pop().unwrap_or_else(|| free_port().unwrap()));
    let (other, second) = claim_drawn(&mut draw).unwrap();
    assert_ne!(other, port);
    drop(second);
    drop(claim);
    let (again, third) = claim_drawn(&mut || Ok(port)).unwrap();
    assert_eq!(again, port);
    drop(third);
}

#[test]
fn the_shims_quote_the_path_as_one_shell_word() {
    let quint = OsStr::new("/opt/a b/quint");
    assert_eq!(
        family_shim(quint),
        "#!/bin/sh\nexec '/opt/a b/quint' \"$@\"\n"
    );
    assert_eq!(
        session_shim(quint),
        concat!(
            "#!/bin/sh\nif [ \"$1\" = run ]; then exec '/opt/a b/quint' \"$@\" --backend typescript; fi\n",
            "exec '/opt/a b/quint' \"$@\"\n"
        )
    );
    let raw = OsStr::from_bytes(b"/opt/\xff/quint");
    assert!(
        family_shim(raw)
            .as_bytes()
            .windows(3)
            .any(|w| w == b"\xff/q")
    );
}

#[test]
fn both_streams_go_to_one_log_in_turn_and_the_status_is_the_leader_s() {
    let scratch = crate::paths::tests::Scratch::new("quint-run");
    let path = scratch.0.join("quint.log");
    let log = File::create(&path).unwrap();
    let argv: Vec<OsString> = [
        "/bin/sh",
        "-c",
        "echo out; echo err >&2; echo again; exit 3",
    ]
    .map(OsString::from)
    .into();
    let environ: Environ = std::env::vars_os().collect();
    let ended = run_bounded(
        &argv,
        &scratch.0,
        &environ,
        &log,
        Duration::from_secs(30),
        Duration::from_secs(1),
        &Interrupt::new(),
    );
    assert_eq!(ended, Ok(Bounded::Exited(3)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "out\nerr\nagain\n");
}
