//! A cut configures a gated tenure's UDP peer, ring and hold per thread from the state directory's `cell-cut`.
//!
//! Invariants:
//!
//! - UNARMED-FREE: [`armed_here`] reads one thread-local. A tenure on a thread with that thread-local empty
//!   serves over its in-memory link alone.
//! - ONE-ARMING: [`arming`] installs one [`Armed`] on a thread, and the guard it returns removes that value on
//!   drop.
//! - HELD-BEFORE-PREEMPT: [`Hold::park`] sends `held` only after `cell-cut-held.<ordinal>` publishes
//!   successfully and waits for a datagram only after the send succeeds.

use std::cell::{Cell, RefCell};
use std::net::{SocketAddr, UdpSocket};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde::Deserialize;

use crate::bind::DeviceKind;
use crate::storage::{AttachShape, DriverGrant, HostGrant, ReportShare, Shaped};

use super::super::cell::owner::{CHUNK_LEN, Shape};
use super::super::cell::shape::Record;
use super::super::cell::state;

pub(crate) mod commands;
pub(crate) mod judge;
pub(crate) mod load;
pub(crate) mod ring;
mod tests;
pub(crate) mod wire;

pub(crate) const ARMING: &str = "cell-cut";
const REPORT_DEADLINE_US: u64 = 100_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stated {
    listen: SocketAddr,
    peer: SocketAddr,
    #[serde(default)]
    fills: u64,
    rated: Rated,
    ring: Option<Counted>,
    hold: Option<Parked>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rated {
    queue: u32,
    operations: u64,
    bytes: u64,
    gets: u32,
    puts: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Counted {
    end_fulls: Option<u64>,
    tell: Option<Told>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Told {
    to: SocketAddr,
    fulls: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parked {
    bind: SocketAddr,
    tell: SocketAddr,
    wait_ms: u64,
}

#[derive(Clone)]
pub(crate) struct Armed {
    pub(crate) listen: SocketAddr,
    pub(crate) peer: SocketAddr,
    pub(crate) fills: u64,
    pub(crate) open_writes: Option<u32>,
    pub(crate) ring: Option<Rc<ring::Ring>>,
    pub(crate) hold: Option<Rc<Hold>>,
}

pub(crate) struct Hold {
    socket: UdpSocket,
    tell: SocketAddr,
    dir: PathBuf,
    ordinal: u64,
    parked: Cell<bool>,
}

impl Hold {
    pub(crate) fn park(&self) {
        if self.parked.replace(true) {
            return;
        }
        let held_ns = ring::now_ns();
        let name = format!("cell-cut-held.{}", self.ordinal);
        let line = format!("{{\"held_ns\":{held_ns}}}\n");
        let told = state::publish(&self.dir, &name, line.as_bytes()).is_ok()
            && self.socket.send_to(b"held", self.tell).is_ok();
        let by = match told && self.socket.recv_from(&mut [0; 16]).is_ok() {
            true => "signal",
            false => "limit",
        };
        let went_ns = ring::now_ns();
        let name = format!("cell-cut-went.{}", self.ordinal);
        let line = format!("{{\"held_ns\":{held_ns},\"went_ns\":{went_ns},\"by\":\"{by}\"}}\n");
        let _ = std::fs::write(self.dir.join(name), line);
    }
}

thread_local! {
    static ARMED: RefCell<Option<Armed>> = const { RefCell::new(None) };
}

#[must_use = "the thread's arming is removed when this guard drops"]
pub(crate) struct Arming(std::marker::PhantomData<*const ()>);

impl Drop for Arming {
    fn drop(&mut self) {
        ARMED.take();
    }
}

/// # Panics
///
/// `arming` panics when the calling thread already holds an [`Armed`].
pub(crate) fn arming(armed: Armed) -> Arming {
    assert!(armed_here().is_none(), "the thread already holds an arming");
    ARMED.set(Some(armed));
    Arming(std::marker::PhantomData)
}

pub(crate) fn armed_here() -> Option<Armed> {
    ARMED.with_borrow(Clone::clone)
}

pub(crate) fn fills() -> u64 {
    armed_here().map_or(0, |armed| armed.fills)
}

pub(crate) fn laid(prefix: u64) {
    if let Some(ring) = armed_here().and_then(|armed| armed.ring) {
        ring.lay(prefix);
    }
}

pub(crate) fn peers() -> u32 {
    1 + u32::from(armed_here().is_some())
}

fn ended() {
    // SAFETY: `kill` takes the process's own ID and `SIGKILL` by value and reads no memory of the caller.
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
}

pub(crate) fn derived(queue: u32, operations: u64, bytes: u64) -> Result<Shaped, String> {
    let kind = DeviceKind::Ebs;
    let report = ReportShare {
        commands: 2,
        deadline_us: REPORT_DEADLINE_US,
    };
    let driver = DriverGrant {
        queue,
        ..DriverGrant::expected(kind, Some(report))
    };
    let host = HostGrant {
        operations: Some(operations),
        bytes: Some(bytes),
        clients: 2,
        ..HostGrant::planned(kind)
    };
    AttachShape::derive(Some(kind), &driver, CHUNK_LEN, &host)
        .map_err(|refusal| format!("{ARMING}: {refusal:?}"))
}

fn ring_of(
    dir: &Path,
    ordinal: u64,
    (stated, full): (&Stated, ring::Held),
) -> Result<Option<Rc<ring::Ring>>, String> {
    let Some(counted) = &stated.ring else {
        return Ok(None);
    };
    let name = dir.join(format!("cell-cut-ring.{ordinal}"));
    let mut options = std::fs::OpenOptions::new();
    let created = options.read(true).write(true).create_new(true).mode(0o600);
    let file =
        (created.open(&name)).map_err(|error| format!("{}: {:?}", name.display(), error.kind()))?;
    let tell = match &counted.tell {
        None => None,
        Some(told) => {
            let socket = UdpSocket::bind((stated.listen.ip(), 0))
                .map_err(|error| format!("signal socket: {error}"))?;
            let to = told.to;
            let hook: ring::Hook = Box::new(move || drop(socket.send_to(b"full", to)));
            Some(ring::At {
                fulls: told.fulls,
                hook,
            })
        }
    };
    let end = counted.end_fulls.map(|fulls| ring::At {
        fulls,
        hook: Box::new(ended),
    });
    Ok(Some(Rc::new(ring::Ring::mapped(&file, full, (tell, end))?)))
}

fn hold_of(dir: &Path, ordinal: u64, stated: &Stated) -> Result<Option<Rc<Hold>>, String> {
    let Some(parked) = &stated.hold else {
        return Ok(None);
    };
    let refused = |error: std::io::Error| format!("hold socket {}: {error}", parked.bind);
    let socket = UdpSocket::bind(parked.bind).map_err(refused)?;
    let wait = Duration::from_millis(parked.wait_ms.clamp(1, 900));
    socket.set_read_timeout(Some(wait)).map_err(refused)?;
    Ok(Some(Rc::new(Hold {
        socket,
        tell: parked.tell,
        dir: dir.to_owned(),
        ordinal,
        parked: Cell::new(false),
    })))
}

fn stated_in(dir: &Path) -> Result<Option<Stated>, String> {
    let read = state::read(dir, ARMING).map_err(|error| format!("{ARMING}: {:?}", error.kind()))?;
    let parsed =
        |text: String| serde_json::from_str(&text).map_err(|error| format!("{ARMING}: {error}"));
    read.map(parsed).transpose()
}

pub(crate) fn shaped(dir: &Path, shape: Shape) -> Result<(Shape, Option<u32>), String> {
    let Some(stated) = stated_in(dir)? else {
        return Ok((shape, None));
    };
    let rated = &stated.rated;
    let plan = derived(rated.queue, rated.operations, rated.bytes)?.shape;
    let members = serde_json::json!({
        "read_ops": rated.gets.max(plan.read_ops), "read_commands": plan.read_commands,
        "read_ahead": plan.read_ahead, "buffer_bytes": plan.buffer_bytes,
        "table_depth": plan.table_depth, "metadata_commands": plan.metadata_commands,
    });
    let record = Record::parse(members.to_string().as_bytes())?;
    let shape = Shape {
        record: Some(record),
        ..shape
    };
    Ok((shape, Some(rated.puts)))
}

pub(crate) fn armed_in(dir: &Path, ordinal: u64) -> Result<Option<Arming>, String> {
    let Some(stated) = stated_in(dir)? else {
        return Ok(None);
    };
    let rated = &stated.rated;
    let plan = derived(rated.queue, rated.operations, rated.bytes)?;
    let count = |count: u32| u16::try_from(count).map_err(|_| format!("{ARMING}: {count}"));
    let full = ring::Held {
        reads: count(plan.shape.read_commands)?,
        writes: count(plan.open_writes)?,
        ..ring::Held::default()
    };
    Ok(Some(arming(Armed {
        listen: stated.listen,
        peer: stated.peer,
        fills: stated.fills,
        open_writes: Some(plan.open_writes),
        ring: ring_of(dir, ordinal, (&stated, full))?,
        hold: hold_of(dir, ordinal, &stated)?,
    })))
}

/// # Errors
///
/// `carried` returns the socket error as a `String` if binding to [`Armed::listen`] fails.
pub(crate) fn carried(link: crate::net::link::LinkEnd<'_>) -> Result<wire::Carrier<'_>, String> {
    let udp = match armed_here() {
        Some(armed) => Some(wire::Udp::bound(armed.listen, &[armed.peer], 1)?),
        None => None,
    };
    Ok(wire::Carrier::over(link, udp))
}
