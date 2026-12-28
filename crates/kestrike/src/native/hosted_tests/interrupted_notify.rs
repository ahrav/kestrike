//! A stop interrupts the send of the ready datagram. `notified` retries the send within the original `TOLD` deadline and reports readiness only if the socket accepts the ready datagram before the deadline.

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::super::hosted::notified;
use super::{DEADLINE, stop_the_unit};
use crate::exact_child::{self, ExactChild};
use crate::net::serving::Serving;

const INTERRUPTED: &str = "native::hosted_tests::interrupted_notify::a_stop_inside_the_ready_datagram_s_send_leaves_ready_reported";
const FILL: &[u8] = b"fill";
const TICK: Duration = Duration::from_millis(1);
const PATIENCE: Duration = Duration::from_secs(2);

fn blocks_sigterm() -> bool {
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigBlk:"));
    let mask = u64::from_str_radix(mask.expect("the thread's mask").trim(), 16).unwrap();
    mask & (1 << (libc::SIGTERM - 1)) != 0
}

fn own_task() -> PathBuf {
    Path::new("/proc").join(std::fs::read_link("/proc/thread-self").unwrap())
}

/// The kernel writes the syscall number first in a thread's `syscall` file when the thread blocks in a syscall and reports `running` when the thread runs on a CPU.
fn stands_in_send(task: &Path) -> bool {
    let stood = std::fs::read_to_string(task.join("syscall")).unwrap_or_default();
    let call = stood
        .split_whitespace()
        .next()
        .and_then(|call| call.parse().ok());
    call == Some(libc::SYS_sendto)
}

fn within_patience(met: impl Fn() -> bool) -> bool {
    let until = Instant::now() + PATIENCE;
    while !met() {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(TICK);
    }
    true
}

/// `full_socket` treats a fresh sender's first send failure as evidence of receiver queue saturation.
fn full_socket(name: &str) -> (UnixDatagram, Vec<UnixDatagram>) {
    let address = SocketAddr::from_abstract_name(name).unwrap();
    let full = UnixDatagram::bind_addr(&address).unwrap();
    let mut senders = Vec::new();
    let filled = (0..4096).any(|_| {
        let sender = UnixDatagram::unbound().unwrap();
        sender.set_nonblocking(true).unwrap();
        let sent = (0..4096).take_while(|_| sender.send_to_addr(FILL, &address).is_ok());
        let sent = sent.count();
        senders.push(sender);
        sent == 0
    });
    assert!(filled, "the queue of a socket nothing reads fills");
    (full, senders)
}

fn ready_datagrams(socket: &UnixDatagram) -> usize {
    socket.set_nonblocking(true).unwrap();
    let mut datagram = [0; 64];
    let mut ready = 0;
    while let Ok(read) = socket.recv(&mut datagram) {
        ready += usize::from(&datagram[..read] == b"READY=1");
    }
    ready
}

#[test]
fn a_stop_inside_the_ready_datagram_s_send_leaves_ready_reported() {
    if !exact_child::is_child(INTERRUPTED) {
        // `env` blocks SIGTERM ahead of the child's first thread, and each later thread starts with its spawner's mask, so a SIGTERM sent to the process goes to the one thread that opens it.
        let child = ExactChild::spawn_under("env", &["--block-signal=TERM"], INTERRUPTED, &[]);
        let child = child.expect("the child starts");
        let outcome = child.finish(Instant::now() + DEADLINE);
        assert!(exact_child::credited(INTERRUPTED, &outcome), "{outcome:?}");
        return;
    }
    exact_child::report(&exact_child::entered(INTERRUPTED));
    let blocked = blocks_sigterm();
    assert!(blocked, "premise: the case starts with SIGTERM blocked");
    let name = format!("kestrike-hosted-interrupted-{}", std::process::id());
    let (full, _senders) = full_socket(&name);
    let (opened, told, saw) = std::thread::scope(|scope| {
        let (sending, sends) = mpsc::channel::<PathBuf>();
        let full = &full;
        // The signaller starts ahead of the guard, so it keeps SIGTERM blocked.
        let signaller = scope.spawn(move || {
            let task = sends.recv().ok()?;
            let stood = within_patience(|| stands_in_send(&task));
            stop_the_unit();
            let handled = within_patience(Serving::requested);
            let again = within_patience(|| stands_in_send(&task));
            let mut datagram = [0; 64];
            let drained = full.recv(&mut datagram).ok()?;
            Some((stood, handled, again, datagram[..drained].to_vec()))
        });
        let _serving = Serving::try_installed().expect("the guard installs");
        let opened = !blocks_sigterm();
        sending.send(own_task()).expect("the signaller waits");
        let told = notified(format!("@{name}").as_ref()).map_err(|error| error.kind());
        (opened, told, signaller.join().expect("the signaller ends"))
    });
    assert!(opened, "premise: the guard opens SIGTERM on its own thread");
    assert_eq!(told, Ok(()), "the interrupted send went again");
    let whole = Some((true, true, true, FILL.to_vec()));
    assert_eq!(
        saw, whole,
        "the sender stood in its send, the handler ran, the sender stood in a send again, and one datagram left the queue"
    );
    assert_eq!(ready_datagrams(&full), 1, "one ready datagram");
}
