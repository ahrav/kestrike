//! A cut configures a gated tenure's UDP peer, ring and hold per thread from the state directory's `cell-cut`.
//!
//! Invariants:
//!
//! - UNARMED-FREE: [`armed_here`] reads one thread-local. A tenure on a thread with that thread-local empty
//!   serves over its in-memory link alone.
//! - ONE-ARMING: [`arming`] installs one [`Armed`] on a thread, and the guard it returns removes that value on
//!   drop.
//! - HELD-BEFORE-REGISTER: the driver's wrapper calls [`Hold::park`] ahead of the submit of the successor's Register,
//!   so the volume lists no registration of the successor while the hold stands. `park` sends `held` only after it
//!   created `cell-cut-went.<ordinal>`, and waits for the former owner's word only after the send succeeds.
//! - OWN-RUN-WORD: a datagram releases a hold or starts a client's burst only where its bytes are [`word`] for
//!   the receiver's own run and cycle.
//! - ONE-READ: a thread that holds an arming takes the shape, the PUT cap and the fills from it, so one start
//!   reads `cell-cut` once.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::bind::DeviceKind;
use crate::net::PeerId;
use crate::storage::{AttachShape, DriverGrant, HostGrant, ReportShare, Shaped};

use super::super::cell::binding::members_of;
use super::super::cell::commands::told;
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
    stretch_us: u64,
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
    /// The derived shape with its read operations raised to the stated GETs.
    shape: AttachShape,
    puts: u32,
    pub(crate) fills: u64,
    pub(crate) open_writes: u32,
    pub(crate) ring: Option<Rc<ring::Ring>>,
    pub(crate) hold: Option<Rc<Hold>>,
}

/// The datagram `prefix` of the run and cycle `named`: `held` from a hold, `full` from a former owner.
pub(crate) fn word(prefix: &str, named: &ring::Named) -> Vec<u8> {
    format!("{prefix} {} {}", named.0, named.1).into_bytes()
}

/// Whether `socket` takes the datagram `word`. With `until` each read waits for what is left of that time;
/// with none the socket is read as it is set. Every other datagram is dropped.
pub(crate) fn heard(socket: &UdpSocket, word: &[u8], until: Option<Instant>) -> bool {
    let mut taken = [0; 128];
    loop {
        if let Some(until) = until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
                return false;
            }
        }
        match socket.recv_from(&mut taken) {
            Ok((len, _)) if taken[..len] == *word => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
}

fn created(path: &Path) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    let created = options.read(true).write(true).create_new(true).mode(0o600);
    (created.open(path)).map_err(|error| format!("{}: {:?}", path.display(), error.kind()))
}

pub(crate) struct Hold {
    socket: UdpSocket,
    tell: SocketAddr,
    wait: Duration,
    dir: PathBuf,
    ordinal: u64,
    named: ring::Named,
    parked: Cell<bool>,
}

impl Hold {
    pub(crate) fn park(&self) {
        if self.parked.replace(true) {
            return;
        }
        let went = created(&self.dir.join(format!("cell-cut-went.{}", self.ordinal)));
        let held = word("held", &self.named);
        let told_held = went.is_ok() && self.socket.send_to(&held, self.tell).is_ok();
        let until = Instant::now() + self.wait;
        let by = match told_held && heard(&self.socket, &word("full", &self.named), Some(until)) {
            true => "signal",
            false => "limit",
        };
        let line = serde_json::json!({"run": self.named.0, "cycle": self.named.1, "by": by});
        let written =
            went.and_then(|mut file| writeln!(file, "{line}").map_err(|error| error.to_string()));
        if let Err(why) = written {
            told(format_args!("cut: the went record: {why}"));
        }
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
    (stated, full, named): (&Stated, ring::Held, &ring::Named),
) -> Result<Option<Rc<ring::Ring>>, String> {
    let Some(counted) = &stated.ring else {
        return Ok(None);
    };
    let file = created(&dir.join(format!("cell-cut-ring.{ordinal}")))?;
    let tell = match &counted.tell {
        None => None,
        Some(told) => {
            let socket = UdpSocket::bind((stated.listen.ip(), 0))
                .map_err(|error| format!("signal socket: {error}"))?;
            let (to, full) = (told.to, word("full", named));
            let hook: ring::Hook = Box::new(move || drop(socket.send_to(&full, to)));
            Some(ring::At {
                due: told.stretch_us.saturating_mul(1_000),
                hook,
            })
        }
    };
    let end = counted.end_fulls.map(|due| ring::At {
        due,
        hook: Box::new(ended),
    });
    let ring = ring::Ring::mapped(&file, (full, named), (tell, end))?;
    Ok(Some(Rc::new(ring)))
}

fn hold_of(
    dir: &Path,
    ordinal: u64,
    (stated, named): (&Stated, &ring::Named),
) -> Result<Option<Rc<Hold>>, String> {
    let Some(parked) = &stated.hold else {
        return Ok(None);
    };
    let refused = |error: std::io::Error| format!("hold socket {}: {error}", parked.bind);
    let socket = UdpSocket::bind(parked.bind).map_err(refused)?;
    Ok(Some(Rc::new(Hold {
        socket,
        tell: parked.tell,
        wait: Duration::from_millis(parked.wait_ms.clamp(1, 2_000)),
        dir: dir.to_owned(),
        ordinal,
        named: named.clone(),
        parked: Cell::new(false),
    })))
}

fn stated_in(dir: &Path) -> Result<Option<Stated>, String> {
    let read = state::read(dir, ARMING).map_err(|error| format!("{ARMING}: {:?}", error.kind()))?;
    let parsed =
        |text: String| serde_json::from_str(&text).map_err(|error| format!("{ARMING}: {error}"));
    read.map(parsed).transpose()
}

/// The derived shape with its read operations raised to the stated GETs, and the derived open writes.
fn planned(stated: &Stated) -> Result<(AttachShape, u32), String> {
    let rated = &stated.rated;
    let plan = derived(rated.queue, rated.operations, rated.bytes)?;
    let shape = AttachShape {
        read_ops: rated.gets.max(plan.shape.read_ops),
        ..plan.shape
    };
    Ok((shape, plan.open_writes))
}

fn full((shape, open_writes): (AttachShape, u32)) -> Result<ring::Held, String> {
    let count = |count: u32| u16::try_from(count).map_err(|_| format!("{ARMING}: {count}"));
    Ok(ring::Held {
        reads: count(shape.read_commands)?,
        writes: count(open_writes)?,
        ..ring::Held::default()
    })
}

pub(crate) fn shape_of(text: &str) -> Result<(ring::Held, u32, u32), String> {
    let stated: Stated =
        serde_json::from_str(text).map_err(|error| format!("{ARMING}: {error}"))?;
    let planned = planned(&stated)?;
    Ok((
        full(planned)?,
        stated.rated.queue,
        u32::from(planned.0.table_depth),
    ))
}

/// A start's shape under the directory's record, with the PUT cap and the fills the journal is sized for
/// beyond the pattern's; `shape` and `None` where the directory holds no record.
pub(crate) fn shaped(dir: &Path, shape: Shape) -> Result<(Shape, Option<(u32, u64)>), String> {
    let (members, puts, fills) = match armed_here() {
        Some(armed) => (armed.shape, armed.puts, armed.fills),
        None => match stated_in(dir)? {
            Some(stated) => (planned(&stated)?.0, stated.rated.puts, stated.fills),
            None => return Ok((shape, None)),
        },
    };
    let (row, mut written) = (AttachShape::facts(DeviceKind::Ebs), members_of(&members));
    written["best_fit"] = row.best_fit.into();
    written["hold_full"] = row.hold_full.into();
    let record = Record::parse(written.to_string().as_bytes())?;
    let shape = Shape {
        record: Some(record),
        ..shape
    };
    Ok((shape, Some((puts, fills))))
}

pub(crate) fn armed_in(
    dir: &Path,
    ordinal: u64,
    named: &ring::Named,
) -> Result<Option<Arming>, String> {
    let Some(stated) = stated_in(dir)? else {
        return Ok(None);
    };
    let planned = planned(&stated)?;
    Ok(Some(arming(Armed {
        listen: stated.listen,
        peer: stated.peer,
        shape: planned.0,
        puts: stated.rated.puts,
        fills: stated.fills,
        open_writes: planned.1,
        ring: ring_of(dir, ordinal, (&stated, full(planned)?, named))?,
        hold: hold_of(dir, ordinal, (&stated, named))?,
    })))
}

/// # Errors
///
/// `carried` returns the socket error as a `String` if binding to [`Armed::listen`] fails.
pub(crate) fn carried(link: crate::net::link::LinkEnd<'_>) -> Result<wire::Carrier<'_>, String> {
    let udp = match armed_here() {
        Some(armed) => Some(wire::Udp::bound(armed.listen, armed.peer, PeerId(1))?),
        None => None,
    };
    Ok(wire::Carrier::over(link, udp))
}
