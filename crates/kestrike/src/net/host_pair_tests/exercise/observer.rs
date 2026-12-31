//! The exercise's client over an ordinary kernel UDP socket: an observer on the client host that speaks
//! the engine client's session to a real owner, with no device of that host bound to a user-space
//! driver. Its three entry points are ignored by default and run by hand on the client host, as any
//! user that can read the carried files: `fill` writes the keys of the exercise's text and reads one
//! back, `write` keeps writing to the owner until its first PUT that is not published, and `check`
//! reads the keys back and prints the `RESULT` line. Each body is a function over the transport and a
//! pump, and the plain cases below run the same bodies against a made owner on the loopback, whose
//! side sends from eight source ports.
//!
//! Invariants:
//!
//! - ONE-FORM: the observer is the engine's client, the standing key loader (`carried`) and the
//!   exercise's own parts (`carried_client`, `loaded`, `read`, `accepted`, `checked`, `printed`) over
//!   another transport. It holds no second form of the session, of the key rules or of a check.
//! - OWNER'S-SOURCES: the socket is bound to the observer's own address and base port and is never
//!   connected. It sends each datagram whole, in one send, to the owner's address at the owner's base
//!   port. It takes as the owner's answer a datagram from the owner's address whose source port is
//!   that base port or one of the [`FLOWS`] - 1 above it, the ports an owner answers from. Every other
//!   datagram is counted under its source and handed to no slot.
//! - NO-FRAGMENTS: the socket's path-MTU mode forbids IP fragments. A datagram above the path's MTU
//!   fails its send, which is counted, and never leaves in pieces: an owner turns every fragment down.
//! - STATES-WHAT-IT-SAW: a line states what was sent and what came back, with whence. No line holds a
//!   key or a part of one, and none holds the words of a port's DMA stop: a socket has no such stop.
//!
//! ```text
//! env KESTRIKE_OBSERVER=ADDRESS:PORT KESTRIKE_PEER=ADDRESS:PORT KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     [KESTRIKE_EXERCISE_FIRST_KEY=N] [KESTRIKE_EXERCISE_PASSES=N] [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::fill --nocapture
//! env <the words of the fill> \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::write --nocapture
//! env KESTRIKE_OBSERVER=ADDRESS:PORT KESTRIKE_PEER=ADDRESS:PORT KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_OPEN_LINE=FILE [KESTRIKE_OPEN_LINE_AHEAD=FILE] [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::check --nocapture
//! ```
//!
//! - `KESTRIKE_OBSERVER` is the observer's own data address and base port, the ones the owner's
//!   configuration names for this client, and `KESTRIKE_PEER` the serving owner's data address and base
//!   port. Each is one IPv4 address and a port above 0, as `10.0.0.5:9000`: a word that is unset, a
//!   bare address and a pair of addresses are refused by the word's name, ahead of the bind. The
//!   parent's entry points, the hosted client's, read `KESTRIKE_PEER` as an address alone.
//!   `KESTRIKE_MAPPINGS` is not read.
//! - The key file, the client's index, the words of the load and the open file are the parent's, read
//!   by its readers: `fill` and `write` read the load as the parent's `fill` does, and `check` as its
//!   `check` does.
//! - `KESTRIKE_OPEN_LINE_AHEAD`, where set, is the carried copy of the owner's open file as it stood
//!   ahead of a kill. `check` then prints `TENURE {...}` behind its `RESULT` line, in the same write:
//!   `ahead`, that file's tenure, `carried`, the tenure of `KESTRIKE_OPEN_LINE`, and `answered`, the
//!   tenure of the session that answered, each as `g.a`, or `null` where it did not read. The
//!   result's own rules hold the carried tenure to the session's; the line decides nothing.
//!
//! `fill` runs the parent's load and then reads back the key it filled last. Beside the load's own
//! lines it prints the count of datagrams of 8,400 bytes, a PUT's full payload, that one send took
//! whole, and the owner's source ports with the count of answers taken from each and the count of
//! datagrams from every other source. It passes where the load ended as the parent's passes, the key
//! read back exact and one such datagram or more left: a load whose objects hold two fragments,
//! 16,384 bytes or more, sends one in every PUT. `write` runs the same load with no wait behind its
//! last pass, prints each pass at its end with the time, and ends at its first PUT that is not
//! published. Its closing line names that PUT's key, generation and outcome and two times of UTC by
//! this host's clock, in microseconds: the end of the last turn of its last published PUT, and its own
//! reading behind the PUT that was not published. It passes where one PUT or more was published. Both
//! run under the parent's handler of `SIGTERM`, which ends a load in order. `check` reads the keys at
//! the one owner and passes where it printed its result, as the parent's does.
//!
//! Each entry point's last line says what ended, that the socket is closed, and the socket's counts:
//! datagrams sent, full datagrams sent whole, answers taken and those by source port, datagrams from
//! other sources by source, answers cut short, the errors of a send and of a receive by kind, and the
//! socket's receive room. The room is asked of the kernel for a window of whole fragments for each
//! request slot of the client's session caps, and a kernel that gives less refuses the start.
//!
//! What a run of the supervised owner's exercise through the observer does not show: "The remote
//! observer used the engine client over kernel UDP; the supervised lab owner served over its native
//! ENA and io2 path. This row shows restart service, permits cache misses after restart, and does not
//! show a hosted client reconnecting or a standby taking over."

use std::cell::Cell;
use std::io::ErrorKind;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::os::fd::AsRawFd as _;
use std::time::SystemTime;

use super::*;
use crate::net::{
    DatagramError, FLOWS, MAX_DATAGRAM, Outgoing, PacketLease, PacketUse, Payload, PeerId, Received,
};
use crate::storage::owner_fixture::{Device, SimDisk};

/// The owner, the one peer a client knows.
const PEER: PeerId = PeerId(0);
/// The sources beside the owner's whose datagrams the socket counts each by its address and port; the
/// datagrams of every further source go into one sum.
const NAMED: usize = 16;

/// The principal and the key a client opens its session with, as [`carried`] gives them.
type Who = (u32, [u8; crate::net::KEY_LEN]);
/// What a client borrows for its life: the receive view, the release board and the PUT source slots.
type Memory<'m> = (&'m PacketPool<'m>, &'m Releases, Box<[SourceSlot<'m>]>);
/// An error of the socket as the counts keep it: its kind and the platform's error number.
type Fault = (ErrorKind, Option<i32>);

/// What the socket counted over its life.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Counts {
    /// Datagrams that one send took whole.
    sent: u64,
    /// Of `sent`, the datagrams of [`MAX_DATAGRAM`] bytes: a PUT DATA frame with one whole fragment.
    full: u64,
    /// Answers taken from the owner, by the offset of their source port from the owner's base port.
    taken: [u64; FLOWS as usize],
    /// Datagrams from the first [`NAMED`] other sources, each by its source, and `beyond`, those of
    /// every further one.
    others: Vec<(SocketAddr, u64)>,
    beyond: u64,
    /// Answers longer than the lease they were handed in.
    cut: u64,
    /// The errors of a send and of a receive, each by its kind. A receive that found no datagram is
    /// none.
    send_faults: Vec<(Fault, u64)>,
    receive_faults: Vec<(Fault, u64)>,
}

impl Counts {
    /// Counts one under `key` in `rows`, which stay in the order of each key's first count.
    fn count<K: PartialEq>(rows: &mut Vec<(K, u64)>, key: K) {
        match rows.iter_mut().find(|(known, _)| *known == key) {
            Some((_, count)) => *count += 1,
            None => rows.push((key, 1)),
        }
    }

    /// Counts a datagram from `source`, which is not the owner's.
    fn other(&mut self, source: SocketAddr) {
        let named = self.others.iter().any(|(known, _)| *known == source);
        match named || self.others.len() < NAMED {
            true => Self::count(&mut self.others, source),
            false => self.beyond += 1,
        }
    }

    /// The datagrams from every source but the owner's.
    fn foreign(&self) -> u64 {
        self.others.iter().map(|(_, count)| count).sum::<u64>() + self.beyond
    }

    /// `rows` with a comma between two, or `none`.
    fn listed(rows: Vec<String>) -> String {
        match rows.is_empty() {
            true => "none".to_owned(),
            false => rows.join(","),
        }
    }

    /// Whence the datagrams came: the owner's address and each of its source ports, named from
    /// `base`, with the answers taken from it, and every other source with its datagrams.
    fn sources(&self, base: SocketAddrV4) -> String {
        let ports =
            (self.taken.iter().zip(u32::from(base.port())..)).filter(|(count, _)| **count > 0);
        let ports = ports.map(|(count, port)| format!("{port}={count}"));
        let named = |(source, count): &(SocketAddr, u64)| format!("{source}={count}");
        let mut others: Vec<_> = self.others.iter().map(named).collect();
        others.extend((self.beyond > 0).then(|| format!("further={}", self.beyond)));
        format!(
            "answers taken: {} from {} by source port: {}; datagrams from other sources: {}, by \
             source: {}",
            self.taken.iter().sum::<u64>(),
            base.ip(),
            Self::listed(ports.collect()),
            self.foreign(),
            Self::listed(others)
        )
    }

    /// The counts on one line, the owner's source ports named from `base`.
    fn line(&self, base: SocketAddrV4) -> String {
        let faults = |rows: &[(Fault, u64)]| {
            let kind = |((kind, code), count): &(Fault, u64)| match code {
                Some(code) => format!("{kind:?}/{code}={count}"),
                None => format!("{kind:?}={count}"),
            };
            Self::listed(rows.iter().map(kind).collect())
        };
        format!(
            "counts: datagrams sent: {}, full ones sent whole: {}; {}; cut short: {}; send errors: \
             {}; receive errors: {}",
            self.sent,
            self.full,
            self.sources(base),
            self.cut,
            faults(&self.send_faults),
            faults(&self.receive_faults),
        )
    }
}

/// Sets the option `name` of `level` on `socket` to `value` and gives what the kernel then reports
/// for it.
fn option(
    socket: &UdpSocket,
    (level, name): (libc::c_int, libc::c_int),
    value: libc::c_int,
) -> std::io::Result<libc::c_int> {
    let (fd, mut reported): (_, libc::c_int) = (socket.as_raw_fd(), 0);
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `socket` keeps the descriptor open, and the call reads `len` bytes at `value`, a `c_int`
    // of that size that outlives it.
    let set = unsafe { libc::setsockopt(fd, level, name, (&raw const value).cast(), len) };
    if set != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `socket` keeps the descriptor open. The call writes at most `len` bytes at `reported`,
    // a `c_int` of that size, and the count it wrote at `len`; both outlive it.
    let read =
        unsafe { libc::getsockopt(fd, level, name, (&raw mut reported).cast(), &raw mut len) };
    match read {
        0 => Ok(reported),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// The observer's transport: one nonblocking UDP socket, bound and never connected, with one peer,
/// the owner at `owner.0`, which the client knows as `owner.1` (OWNER'S-SOURCES, NO-FRAGMENTS).
struct Observer {
    socket: UdpSocket,
    owner: (SocketAddrV4, PeerId),
    /// The room a receive draws each datagram into, longer than any UDP datagram.
    drawn_into: Vec<u8>,
    /// The room a send lays one datagram into, so that it leaves in one send.
    whole: Vec<u8>,
    drawn: u64,
    /// The socket's receive room as the kernel reports it, in bytes.
    room: usize,
    counts: Counts,
}

impl Observer {
    /// The bytes of receive room that a socket asks of the kernel: a window of whole fragments for
    /// each request slot of the client's session caps, every datagram an owner can have on its way to
    /// this client at once.
    fn asked_room() -> usize {
        let caps = client_config(0).caps;
        caps.slots as usize * caps.window as usize * MAX_DATAGRAM
    }

    /// The transport bound to `own`, toward the owner at `owner`.
    ///
    /// # Errors
    ///
    /// The refusal's line, for a bind that failed and as [`over`](Self::over).
    fn bound(own: SocketAddrV4, owner: SocketAddrV4) -> Result<Self, String> {
        let socket = UdpSocket::bind(own).map_err(|error| format!("the bind of {own}: {error}"))?;
        Self::over(socket, owner, PEER)
    }

    /// The transport over `socket`, which is bound, toward the peer at `owner`, known as `id`.
    ///
    /// # Errors
    ///
    /// The refusal's line, for a socket that takes no nonblocking mode or keeps another path-MTU mode
    /// than the one that forbids fragments, and for a kernel that gives less receive room than it
    /// reports for the room asked, twice the bytes, its own bookkeeping among them: the line names
    /// the bytes asked, the bytes given and the host's setting that bounds the ask.
    fn over(socket: UdpSocket, owner: SocketAddrV4, id: PeerId) -> Result<Self, String> {
        let refused = |what: &str, error: std::io::Error| format!("the socket's {what}: {error}");
        (socket.set_nonblocking(true)).map_err(|error| refused("mode", error))?;
        let whole = (libc::IPPROTO_IP, libc::IP_MTU_DISCOVER);
        let mode = option(&socket, whole, libc::IP_PMTUDISC_DO);
        if mode.map_err(|error| refused("path-MTU mode", error))? != libc::IP_PMTUDISC_DO {
            return Err("the socket kept a path-MTU mode that admits fragments".to_owned());
        }
        let asked = Self::asked_room();
        let room = option(
            &socket,
            (libc::SOL_SOCKET, libc::SO_RCVBUF),
            asked as libc::c_int,
        );
        let room = room.map_err(|error| refused("receive room", error))? as usize;
        if room < 2 * asked {
            return Err(format!(
                "the socket's receive room: {asked} bytes were asked, a window of full fragments \
                 for each request slot, and the kernel gave {room} where it reports {} for that \
                 ask: this host's net.core.rmem_max bounds the ask and is below {asked}",
                2 * asked
            ));
        }
        Ok(Self {
            socket,
            owner: (owner, id),
            drawn_into: vec![0; 1 << 16],
            whole: Vec::with_capacity(MAX_DATAGRAM),
            drawn: 0,
            room,
            counts: Counts::default(),
        })
    }

    /// The offset of `source`'s port from the owner's base port, where `source` is one of the
    /// [`FLOWS`] sources an owner at that address answers from.
    fn flow(&self, source: SocketAddr) -> Option<usize> {
        let SocketAddr::V4(source) = source else {
            return None;
        };
        let offset = source.port().checked_sub(self.owner.0.port())?;
        let owners = source.ip() == self.owner.0.ip() && u32::from(offset) < FLOWS;
        owners.then_some(usize::from(offset))
    }

    fn fault(error: &std::io::Error) -> Fault {
        (error.kind(), error.raw_os_error())
    }

    fn failed(error: &std::io::Error) -> DatagramError {
        DatagramError::Failed {
            code: error.raw_os_error(),
        }
    }

    /// The line of the socket's counts, with its receive room.
    fn counted(&self) -> String {
        let counts = self.counts.line(self.owner.0);
        format!("{counts}; receive room {} bytes", self.room)
    }
}

impl<'a> Datagrams<'a> for Observer {
    /// Draws at most one datagram for each slot it is given: an answer of the owner's fills the next
    /// slot, and a datagram of another source spends its draw, is counted and fills none.
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let mut count = 0;
        for _ in 0..into.len().min(meta.len()) {
            let Ok(mut lease) = pool.acquire(PacketUse::Control) else {
                break;
            };
            match self.socket.recv_from(&mut self.drawn_into) {
                Ok((len, source)) => {
                    self.drawn += 1;
                    let Some(flow) = self.flow(source) else {
                        self.counts.other(source);
                        continue;
                    };
                    self.counts.taken[flow] += 1;
                    let kept = len.min(lease.capacity());
                    lease.buffer_mut()[..kept].copy_from_slice(&self.drawn_into[..kept]);
                    lease.set_len(kept);
                    let truncated = len > kept;
                    self.counts.cut += u64::from(truncated);
                    let peer = Some(self.owner.1);
                    (into[count], meta[count]) = (Some(lease), Received { peer, truncated });
                    count += 1;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => {
                    Counts::count(&mut self.counts.receive_faults, Self::fault(&error));
                    if count == 0 {
                        return Err(Self::failed(&error));
                    }
                    break;
                }
            }
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        self.drawn
    }

    fn reclaim(&mut self) {}

    /// Lays each datagram's header and payload pieces into one room and hands it to one send toward
    /// the owner's base port: no datagram leaves in two sends.
    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        for (taken, datagram) in batch.iter().enumerate() {
            let stopped = |error| match taken {
                0 => Err(error),
                taken => Ok(taken),
            };
            if datagram.peer != self.owner.1 {
                return stopped(DatagramError::Failed { code: None });
            }
            self.whole.clear();
            self.whole.extend_from_slice(datagram.header);
            for piece in &datagram.payload {
                self.whole.extend_from_slice(piece.bytes());
            }
            match self.socket.send_to(&self.whole, self.owner.0) {
                Ok(len) => {
                    self.counts.sent += 1;
                    self.counts.full += u64::from(len == MAX_DATAGRAM);
                }
                Err(error) => {
                    Counts::count(&mut self.counts.send_faults, Self::fault(&error));
                    return match error.kind() {
                        ErrorKind::WouldBlock => Ok(taken),
                        _ => stopped(Self::failed(&error)),
                    };
                }
            }
        }
        Ok(batch.len())
    }
}

/// The IPv4 address and port that the word `name` holds, as `10.0.0.5:9000`.
///
/// # Errors
///
/// The refusal's line, by the word's name: a word that is unset, and a value that is no one address
/// and port above 0, a bare address among them.
fn station(word: &dyn Fn(&str) -> Option<String>, name: &str) -> Result<SocketAddrV4, String> {
    let text = word(name).ok_or_else(|| format!("{name} is not set"))?;
    let station = text.parse::<SocketAddrV4>().ok();
    (station.filter(|station| station.port() != 0))
        .ok_or_else(|| format!("{name}={text} is no IPv4 address and port, as 10.0.0.5:9000"))
}

/// The transport of an entry point: bound to the station of `KESTRIKE_OBSERVER`, toward the owner at
/// the station of `KESTRIKE_PEER`.
///
/// # Errors
///
/// The refusal's line, by a word's name ([`station`]) or with the own station for a socket that was
/// refused. No datagram has left.
fn started(word: &dyn Fn(&str) -> Option<String>) -> Result<Observer, String> {
    let own = station(word, "KESTRIKE_OBSERVER")?;
    let owner = station(word, "KESTRIKE_PEER")?;
    Observer::bound(own, owner).map_err(|refused| format!("KESTRIKE_OBSERVER={own}: {refused}"))
}

/// A pump that turns `pump` and keeps in `turned` this host's clock behind its last turn.
struct Watched<'c, P> {
    pump: &'c mut P,
    turned: &'c Cell<Option<SystemTime>>,
}

impl<'m, P: Pump<'m, Observer>> Pump<'m, Observer> for Watched<'_, P> {
    fn now_us(&self) -> u64 {
        self.pump.now_us()
    }

    fn turn(&mut self, client: &mut Client<'m, Observer>) {
        self.pump.turn(client);
        self.turned.set(Some(SystemTime::now()));
    }

    fn idle(&mut self, quiet_us: u64) {
        self.pump.idle(quiet_us);
    }
}

/// `time` by this host's clock as a date and a time of day of UTC, in microseconds:
/// `2026-12-31T18:40:07.000123Z`. The date follows from the count of days since 1 January 1970 by
/// the civil calendar's arithmetic over eras of 400 years, each counted from 1 March.
fn utc_micros(time: SystemTime) -> String {
    let since = time.duration_since(std::time::UNIX_EPOCH);
    let since = since.unwrap_or_default();
    let (days, rest) = (since.as_secs() / 86_400 + 719_468, since.as_secs() % 86_400);
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    let micros = since.subsec_micros();
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z")
}

/// How an entry point's body ended: its transport back, what ended in words, and whether it passed.
struct Run {
    transport: Observer,
    ended: String,
    passed: bool,
}

impl Run {
    /// Closes the socket and gives the run's last line, what ended with the socket's counts and the
    /// status, and whether the run passed.
    fn closed(self) -> (String, bool) {
        let counts = self.transport.counted();
        drop(self.transport);
        let status = if self.passed { "pass" } else { "fail" };
        let line = format!(
            "{}; the socket is closed; {counts}; status={status}",
            self.ended
        );
        (line, self.passed)
    }
}

/// Runs `body` with the heap memory a client borrows: a receive view, a release board and the source
/// slots of a PUT.
fn over_heap<T>(body: impl for<'m> FnOnce(Memory<'m>) -> T) -> T {
    let (view, sourced) = (pool(), arena_on(TestPlatform::heap(4096), SOURCES, 1));
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    body((&view, &releases, sources))
}

/// The words of the parent's [`closed`] on how a load ended, without its words on a port's DMA stop.
fn load_words(ended: &Result<Ended, String>, signal: &str) -> String {
    let (line, _) = closed(ended, signal, Ok(()));
    let words = line.split("; the port's DMA stop").next();
    words.unwrap_or_default().to_owned()
}

/// The body of `fill` over `transport`: the parent's load, then one read of the key it filled last,
/// the line of the full datagrams that one send took whole and the line of the answers' sources. It
/// passes where the load ended as the parent's passes, that key read back exact, and a load that
/// filled a key sent one full datagram or more.
fn filled<'m>(
    who: Who,
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, waits): (&Load, (u64, u64)),
    (asked, signal): (impl Fn() -> bool, &str),
    say: &mut dyn FnMut(String),
) -> Run {
    let mut client = match carried_client(who, view, releases, sources, transport, pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("fill: {}", unopened(cause)));
            let passed = false;
            return Run {
                transport,
                ended,
                passed,
            };
        }
    };
    let mut whole = 0u32;
    let ended = loaded(&mut client, pump, load, waits, asked, |_, _| whole += 1);
    say(format!("fill: passes published whole: {whole}"));
    // The key the load filled last, at the generation that PUT left it at.
    let last = match &ended {
        Ok(Ended::Written) => {
            let generation = (load.generation).wrapping_add(u64::from(load.passes - 1));
            load.numbers().last().map(|n| (n, generation))
        }
        Ok(Ended::Asked { last }) => last.map(|(_, n, generation)| (n, generation)),
        Err(_) => None,
    };
    let exact = last.map(|(n, generation)| {
        let at = Load {
            generation,
            ..*load
        };
        let read = read(&mut client, pump, &at, n, waits.0);
        say(format!(
            "fill: key {n} at generation {generation} read back: {read:?}"
        ));
        read == Read::Exact
    });
    let (report, transport) = client.close(pump.now_us());
    let full = transport.counts.full;
    say(format!(
        "fill: datagrams of {MAX_DATAGRAM} bytes, a PUT's full payload, that one send took whole: \
         {full}"
    ));
    say(format!(
        "fill: {}",
        transport.counts.sources(transport.owner.0)
    ));
    say(format!("close {report:?}"));
    let sent_full = last.is_none() || full > 0;
    let passed = ended.is_ok() && exact != Some(false) && sent_full;
    let short = match sent_full {
        true => "",
        false => "; no full datagram left: no object of the load holds a whole fragment",
    };
    let ended = format!(
        "{}{short}; the session is closed",
        load_words(&ended, signal)
    );
    Run {
        transport,
        ended,
        passed,
    }
}

/// The body of `write` over `transport`: the parent's load with no wait behind its last pass, each
/// pass told at its end with the time, to the load's first PUT that is not published. The closing
/// words name that PUT as the parent's load does, with this host's clock behind it, and the end of
/// the last turn of the last PUT that was published. It passes where one PUT or more was published.
fn written<'m>(
    who: Who,
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, wait_us): (&Load, u64),
    (asked, signal): (impl Fn() -> bool, &str),
    say: &mut dyn FnMut(String),
) -> Run {
    let turned = Cell::new(None);
    let mut pump = Watched {
        pump,
        turned: &turned,
    };
    let mut client = match carried_client(who, view, releases, sources, transport, &mut pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("write: {}", unopened(cause)));
            let passed = false;
            return Run {
                transport,
                ended,
                passed,
            };
        }
    };
    // The load reads its request right ahead of each PUT and once behind its last pass: from its
    // second reading on, the PUT ahead of the reading ended published, in the pump's last turn.
    let (readings, published) = (Cell::new(0u64), Cell::new(None));
    let read = || {
        if readings.replace(readings.get() + 1) > 0 {
            published.set(turned.get());
        }
        asked()
    };
    let told = |pass: u32, _| {
        let generation = load.generation.wrapping_add(u64::from(pass));
        let at = turned.get().map_or_else(|| "unread".to_owned(), utc_micros);
        say(format!(
            "write: pass {pass} at generation {generation} published whole, its last PUT ended at \
             {at}"
        ));
    };
    let ended = loaded(&mut client, &mut pump, load, (wait_us, 0), read, told);
    let behind = utc_micros(SystemTime::now());
    let last = published
        .get()
        .map_or_else(|| "none".to_owned(), utc_micros);
    let words = match &ended {
        Err(line) => format!(
            "write: ended at its first PUT that was not published: {}; its last published PUT \
             ended at {last}; that PUT ended at {behind}",
            line.strip_prefix("fill: ").unwrap_or(line)
        ),
        Ok(_) => {
            let words = load_words(&ended, signal).replacen("fill:", "write:", 1);
            format!("{words}; its last published PUT ended at {last}")
        }
    };
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let ended = format!("{words}; the session is closed");
    let passed = published.get().is_some();
    Run {
        transport,
        ended,
        passed,
    }
}

/// The body of `check` over `transport`: the parent's check of `load` at the one owner, with the
/// carried open line `line`. Gives the run, what the check found and the tenure of the session that
/// answered. The run passes where it gave a result, as the parent's does: the value of `ok` fails no
/// case.
fn checked_over<'m>(
    who: Who,
    (view, releases, _): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, wait_us): (&Load, u64),
    line: Option<&OpenLine>,
    say: &mut dyn FnMut(String),
) -> (Run, Checked, Option<(u64, u32)>) {
    let passed = true;
    let open = match accepted(line) {
        Ok(open) => open,
        Err(found) => {
            let ended = "check: the carried open line decided, and no session was asked for";
            let ended = ended.to_owned();
            let run = Run {
                transport,
                ended,
                passed,
            };
            return (run, found, None);
        }
    };
    let mut client = match carried_client(who, view, releases, Box::default(), transport, pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("check: {}", unopened(cause)));
            let run = Run {
                transport,
                ended,
                passed,
            };
            let found = Checked::failed(Some(open.0.open()), "session", None);
            return (run, found, None);
        }
    };
    let active = client.observe().active;
    let answered = active.map(|active| {
        let tenure = active.tenure;
        (tenure.generation.get(), tenure.epoch.get())
    });
    let mut kept = Vec::new();
    let found = checked(open, &mut client, pump, load, wait_us, &mut kept);
    kept.into_iter().for_each(&mut *say);
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let ended = "check: the session is closed".to_owned();
    let run = Run {
        transport,
        ended,
        passed,
    };
    (run, found, answered)
}

/// The object of the `TENURE` line: the tenure of the open line carried from ahead of a kill, that
/// of the serving owner's carried open line, and that of the session that answered, each as `g.a`,
/// or `null` for a line that reads as no accepted open and for a session that did not open.
fn tenures(
    ahead: Option<&OpenLine>,
    carried: Option<&OpenLine>,
    answered: Option<(u64, u32)>,
) -> Value {
    let of = |line: Option<&OpenLine>| match line {
        Some(OpenLine::Accepted(_, tenure)) => Some(*tenure),
        _ => None,
    };
    let text = |tenure: Option<(u64, u32)>| tenure.map(|(g, a)| format!("{g}.{a}"));
    json!({ "ahead": text(of(ahead)), "carried": text(of(carried)), "answered": text(answered) })
}

/// Writes the last line of `run` and fails the case where the run did not pass.
fn ended(run: Run) {
    let (line, passed) = run.closed();
    eprintln!("{line}");
    assert!(passed, "the run did not pass: its last line stands above");
}

/// The refusal of a start, ahead of any send.
fn turned_down(refused: String) -> ! {
    panic!("{refused}; see the module docs")
}

/// Writes the keys of the parent's text to the owner at `KESTRIKE_PEER` through a kernel UDP socket
/// and reads one back (the module's text states the words, the lines and what passes).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn fill() {
    let (load, who) = (stated(), carried(client_index()));
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("fill: {load:?}");
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let (waits, stop) = ((WAIT_US, SETTLE_US), (Serving::requested, Serving::asked()));
            let say = &mut |line| eprintln!("{line}");
            let pump = &mut Wall::new();
            filled(who, memory, transport, pump, (&load, waits), stop, say)
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// Keeps writing the keys of the parent's text to the owner at `KESTRIKE_PEER` through a kernel UDP
/// socket, to its first PUT that is not published (the module's text states the words and the lines).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn write() {
    let (load, who) = (stated(), carried(client_index()));
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("write: {load:?}");
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let stop = (Serving::requested, Serving::asked());
            let say = &mut |line| eprintln!("{line}");
            let pump = &mut Wall::new();
            written(who, memory, transport, pump, (&load, WAIT_US), stop, say)
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// Reads the keys of the parent's text back from the owner at `KESTRIKE_PEER` through a kernel UDP
/// socket and prints the `RESULT` line (the module's text states the words and the lines).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, its open file named by KESTRIKE_OPEN_LINE and the KESTRIKE_EXERCISE_* values of the module's text"]
fn check() {
    let begun = Instant::now();
    let load = read_load(&word).unwrap_or_else(|refused| turned_down(refused));
    let who = carried(client_index());
    let carried = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
    let file = carried("KESTRIKE_OPEN_LINE").expect("set KESTRIKE_OPEN_LINE; see the module docs");
    let line = open_line_at(&file);
    let ahead = carried("KESTRIKE_OPEN_LINE_AHEAD").map(|file| open_line_at(&file));
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("check: {load:?}");
    let mut pump = Wall {
        start: begun,
        corpus: Corpus::new(),
    };
    let (run, found, answered) = over_heap(|memory| {
        let say = &mut |line| eprintln!("{line}");
        let load = (&load, WAIT_US);
        checked_over(who, memory, transport, &mut pump, load, line.as_ref(), say)
    });
    // One write holds the result's line and the tenures'.
    let mut lines = Vec::new();
    printed(&mut lines, &found).expect("a write to memory");
    if let Some(ahead) = &ahead {
        let tenures = tenures(ahead.as_ref(), line.as_ref(), answered);
        lines.extend(format!("\nTENURE {tenures}\n").into_bytes());
    }
    let mut out = std::io::stdout();
    (out.write_all(&lines).and_then(|()| out.flush()))
        .expect("standard output takes the RESULT line");
    ended(run);
}

/// The microseconds one turn of a case's pump moves its clock.
const STEP_US: u64 = 1_000;
/// The bytes of a datagram that carries a PUT's full payload: a frame header of 192 bytes, a header
/// tag of 16 and one fragment of 8,192.
const FULL: usize = 8_400;

/// Sockets on the loopback at `count` ports in a row, the first at a port the kernel chose.
fn row(count: u16) -> Vec<UdpSocket> {
    loop {
        let first = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let base = first.local_addr().unwrap().port();
        let above = |above| UdpSocket::bind((Ipv4Addr::LOCALHOST, base.checked_add(above)?)).ok();
        if let Some(rest) = (1..count).map(above).collect::<Option<Vec<_>>>() {
            return std::iter::once(first).chain(rest).collect();
        }
    }
}

/// The address and port `socket` is bound to.
fn at(socket: &UdpSocket) -> SocketAddrV4 {
    match socket.local_addr().unwrap() {
        SocketAddr::V4(at) => at,
        SocketAddr::V6(at) => panic!("{at} is no IPv4 station"),
    }
}

/// The made owner's side of the loopback, which holds nothing of the transport under test: sockets at
/// its base port and at the seven ports above it. It takes the datagrams of its base port, those of
/// the client's station as its peer `peer`, and each datagram it sends leaves from the next of the
/// eight ports in turn, so the answers of a session reach the client from every one of them.
struct Eight {
    ports: Vec<UdpSocket>,
    client: SocketAddrV4,
    peer: PeerId,
    next: usize,
    room: Vec<u8>,
    drawn: u64,
    /// The datagrams of [`FULL`] bytes that arrived, each as one datagram.
    full: Rc<Cell<u64>>,
}

impl<'a> Datagrams<'a> for Eight {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let mut count = 0;
        while count < into.len().min(meta.len()) {
            let Ok(mut lease) = pool.acquire(PacketUse::Control) else {
                break;
            };
            let Ok((len, source)) = self.ports[0].recv_from(&mut self.room) else {
                break;
            };
            self.drawn += 1;
            self.full.set(self.full.get() + u64::from(len == FULL));
            lease.buffer_mut()[..len].copy_from_slice(&self.room[..len]);
            lease.set_len(len);
            let peer = (source == SocketAddr::V4(self.client)).then_some(self.peer);
            let whole = Received {
                peer,
                truncated: false,
            };
            (into[count], meta[count]) = (Some(lease), whole);
            count += 1;
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        self.drawn
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        for datagram in batch {
            let mut whole = datagram.header.to_vec();
            for piece in &datagram.payload {
                whole.extend_from_slice(piece.bytes());
            }
            let sent = self.ports[self.next % FLOWS as usize].send_to(&whole, self.client);
            sent.expect("the loopback takes the datagram");
            self.next += 1;
        }
        Ok(batch.len())
    }
}

/// The pump of a case: each turn polls the client and then, unless `deaf` is set, ticks the made
/// owner's disk and polls the owner, and moves the clock by [`STEP_US`].
struct Looped<'o, 's, 'a, 'r> {
    owner: &'o mut Owner<'s, 'a, 'r, TestPlatform, SimDisk, Eight>,
    control: &'o SimControl,
    deaf: &'o Cell<bool>,
    turn: u64,
}

impl<'m> Pump<'m, Observer> for Looped<'_, '_, '_, '_> {
    fn now_us(&self) -> u64 {
        self.turn * STEP_US
    }

    fn turn(&mut self, client: &mut Client<'m, Observer>) {
        let now = self.now_us();
        client.poll(now);
        if !self.deaf.get() {
            self.control.tick(64);
            self.owner.poll(now);
        }
        self.turn += 1;
    }

    fn idle(&mut self, quiet_us: u64) {
        self.turn += quiet_us.div_ceil(STEP_US);
    }
}

/// What a case's body gets of [`made`]: the count of datagrams of [`FULL`] bytes that reached the
/// owner, each as one datagram.
type Whole<'c> = &'c Cell<u64>;

/// Runs `body` against a made owner on the loopback, as the client at `peer` of the owner's two peers,
/// of which the second alone holds the PUT grant. The owner is the engine's, over a heap volume, and
/// its side sends from eight source ports ([`Eight`]). The body gets that peer's principal and key, a
/// client's memory, the observer's transport and the pump that turns client and owner.
fn made<T>(
    peer: usize,
    deaf: &Cell<bool>,
    body: impl for<'m> FnOnce(Who, Memory<'m>, Observer, &mut Looped<'_, '_, '_, '_>, Whole<'_>) -> T,
) -> T {
    let storage = heap_storage_with_metadata_on(SIM_PAYLOAD, BODY_CAP, PUT_METADATA);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let receive = pool();
    let Device { volume, control } = Device::new(&storage, &buffers);
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let (ports, near) = (row(FLOWS as u16), row(1).remove(0));
    let (client, owner_at) = (at(&near), at(&ports[0]));
    ports[0].set_nonblocking(true).unwrap();
    let full = Rc::new(Cell::new(0));
    let eight = Eight {
        ports,
        client,
        peer: PeerId(peer as u16),
        next: 0,
        room: vec![0; 1 << 16],
        drawn: 0,
        full: Rc::clone(&full),
    };
    let keys = Keys {
        principals: &PRINCIPALS,
        entries: &entries(),
        epoch: EPOCH,
        put: &PRINCIPALS[1..],
    };
    let budget = &mut EngineBudget::new(1 << 26);
    let started = Owner::start(MEASURED_OWNER, bundle, keys, eight, &receive, budget);
    let mut owner = started.map_err(|refused| refused.error).unwrap();
    let mut pump = Looped {
        owner: &mut owner,
        control: &control,
        deaf,
        turn: 0,
    };
    let transport = Observer::over(near, owner_at, PEER).unwrap();
    let entry = entries()[peer];
    let who = (entry.principal, entry.key.try_into().unwrap());
    over_heap(|memory| body(who, memory, transport, &mut pump, &full))
}

/// OWNER'S-SOURCES. Four datagrams reach the socket, in this order: from the owner's base port, from
/// the seventh port above it, from the eighth above it, and from the base port of another address.
/// The first two are handed to the client as the owner's, whole, and counted under their ports. The
/// other two are handed to no slot and counted each under its source, and all four count as drawn. A
/// transport that took an answer by its address alone would hand the third in, and one that took the
/// base port alone would not hand the second. An answer of 20,000 bytes, longer than a lease, is
/// handed in as cut short and counted so: a transport that read each answer as whole would count
/// none. A datagram of 65,536 bytes, which no UDP send takes, fails its send by the kernel's error,
/// which the counts keep by its number, and counts as no datagram sent.
#[test]
fn an_answer_is_taken_from_the_owner_s_eight_ports_and_every_other_source_is_counted() {
    let (owners, near) = (row(FLOWS as u16 + 1), row(1).remove(0));
    let (own, base) = (at(&near), at(&owners[0]));
    let other = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 2), base.port())).unwrap();
    let mut transport = Observer::over(near, base, PEER).unwrap();
    let seventh = FLOWS as usize - 1;
    let sent: [(&UdpSocket, &[u8]); 4] = [
        (&owners[0], b"base"),
        (&owners[seventh], b"seventh"),
        (&owners[seventh + 1], b"eighth"),
        (&other, b"other"),
    ];
    for (socket, bytes) in sent {
        socket.send_to(bytes, own).unwrap();
    }
    let view = pool();
    let mut into: [Option<PacketLease<'_>>; 5] = Default::default();
    let (mut meta, mut count) = ([Received::default(); 5], 0);
    // The loopback hands a datagram over inside its send or soon behind it: the draws are tried until
    // the socket drew all four.
    for _ in 0..1 << 20 {
        if transport.rx_drawn() == 4 {
            break;
        }
        let slots = (&mut into[count..], &mut meta[count..]);
        count += transport.receive(&view, slots.0, slots.1).unwrap();
    }
    let handed: Vec<&[u8]> = into.iter().flatten().map(PacketLease::bytes).collect();
    let owners_two: [&[u8]; 2] = [b"base", b"seventh"];
    assert_eq!(handed, owners_two, "the answers handed to the client");
    let peer = Some(PEER);
    let whole = Received {
        peer,
        truncated: false,
    };
    assert_eq!((count, &meta[..2]), (2, &[whole; 2][..]));
    let mut taken = [0; FLOWS as usize];
    (taken[0], taken[seventh]) = (1, 1);
    assert_eq!(transport.counts.taken, taken, "answers by source port");
    let eighth = SocketAddrV4::new(*base.ip(), base.port() + FLOWS as u16);
    let others = [
        (SocketAddr::V4(eighth), 1),
        (other.local_addr().unwrap(), 1),
    ];
    assert_eq!(transport.counts.others, others, "the other sources");
    assert_eq!((transport.rx_drawn(), transport.counts.foreign()), (4, 2));
    owners[0].send_to(&[7; 20_000], own).unwrap();
    for _ in 0..1 << 20 {
        if transport.rx_drawn() == 5 {
            break;
        }
        let slots = (&mut into[count..], &mut meta[count..]);
        count += transport.receive(&view, slots.0, slots.1).unwrap();
    }
    let cut = (meta[2].truncated, transport.counts.cut);
    assert_eq!((count, cut), (3, (true, 1)), "an answer cut short");
    let long = vec![0; 1 << 16];
    let refused = Outgoing {
        peer: PEER,
        header: &long,
        payload: [Payload::EMPTY; 2],
    };
    let code = Some(libc::EMSGSIZE);
    assert_eq!(
        transport.send(&[refused]),
        Err(DatagramError::Failed { code })
    );
    let faults = transport.counts.send_faults.iter();
    let faults: Vec<_> = faults.map(|((_, code), count)| (*code, *count)).collect();
    assert_eq!((faults, transport.counts.sent), (vec![(code, 1)], 0));
}

/// The stop request of a case that asks for none, with the signal's name the closing words would use.
fn never() -> (impl Fn() -> bool, &'static str) {
    (|| false, "SIGTERM")
}

/// A fill of one key and one pass, the form its words give, as the owner's second peer. Over an
/// object of five whole fragments, four or more of its PUT's datagrams are full ones, 8,400 bytes, and
/// the made owner received each as one datagram of that length: a send that laid the header and the
/// payload into two datagrams would give the owner none of that length. Behind the load's wait the key
/// reads back exact through answers from each of the owner's eight source ports, which a receive room
/// shorter than a datagram would cut, and the fill passes with its closing line. Over an object of
/// half a fragment the key reads back exact as well, no full datagram leaves, and the fill says so
/// and fails: a fill that passed there would show nothing of a full payload.
#[test]
fn a_full_payload_leaves_in_one_datagram_and_a_body_of_many_fragments_reads_back_exact() {
    let fill = |bytes: &'static str| {
        let words = [
            ("KEYS", "1"),
            ("FIRST_KEY", "5"),
            ("BYTES", bytes),
            ("GENERATION", "7"),
        ];
        let word = |name: &str| {
            let named = name.strip_prefix("KESTRIKE_EXERCISE_");
            let held = words.iter().find(|(word, _)| named == Some(*word));
            held.map(|(_, value)| (*value).to_owned())
        };
        let load = Load::of(&word).expect("the words of one key and one pass");
        made(
            1,
            &Cell::new(false),
            |who, memory, transport, pump, whole| {
                let mut lines = Vec::new();
                let waits = (&load, (SIM_WAIT_US, SIM_SETTLE_US));
                let say = &mut |line| lines.push(line);
                let run = filled(who, memory, transport, pump, waits, never(), say);
                let (counts, whole) = (run.transport.counts.clone(), whole.get());
                lines.push(run.closed().0);
                (lines, counts, whole)
            },
        )
    };
    let read_back = "fill: key 5 at generation 7 read back: Exact";
    let (lines, counts, whole) = fill("40960");
    assert!(counts.full >= 4, "full datagrams sent: {}", counts.full);
    assert_eq!(whole, counts.full, "each reached the owner as one");
    let from_each = counts.taken.iter().all(|taken| *taken > 0);
    assert!(from_each, "answers by source port: {:?}", counts.taken);
    assert_eq!(lines[..2], ["fill: passes published whole: 1", read_back]);
    let opens = "fill: every pass published; the session is closed; the socket is closed; ";
    let last = &lines[5];
    assert!(
        last.starts_with(opens) && last.ends_with("; status=pass"),
        "{last}"
    );
    let (lines, counts, _) = fill("4096");
    assert_eq!((counts.full, lines[1].as_str()), (0, read_back));
    let opens = "fill: every pass published; no full datagram left: no object of the load holds a \
                 whole fragment; the session is closed; the socket is closed; ";
    let last = &lines[5];
    assert!(
        last.starts_with(opens) && last.ends_with("; status=fail"),
        "{last}"
    );
}

/// A fill under a key that is not the principal's opens no session: it fails with the closing line of
/// a fill that opened none, and neither that line nor any other holds the key, in hexadecimal or as a
/// list of numbers. A line that printed the carried pair would hold it.
#[test]
fn a_wrong_key_opens_no_session_and_no_line_holds_the_key() {
    made(
        1,
        &Cell::new(false),
        |(principal, _), memory, transport, pump, _| {
            let wrong = (principal, [0xA5; crate::net::KEY_LEN]);
            let mut lines = Vec::new();
            let load = (&load_of(2, 1), (SIM_WAIT_US, 0));
            let say = &mut |line| lines.push(line);
            let run = filled(wrong, memory, transport, pump, load, never(), say);
            let (line, passed) = run.closed();
            let opens = "fill: no session opened; the socket is closed; counts: ";
            assert!(!passed && line.starts_with(opens), "{line}");
            lines.push(line);
            for held in ["a5a5", "A5A5", "165, 165"] {
                let holds = lines.iter().any(|line| line.contains(held));
                assert!(!holds, "no line holds {held}: {lines:?}");
            }
        },
    );
}

/// The owner's first peer holds no PUT grant. Its writer ends at its first PUT, and its closing line
/// names that PUT's key and generation and the status the owner turned it down with, says that no PUT
/// was published, and fails. A line that gave the outcome's class alone would hold no status word.
#[test]
fn a_principal_with_no_put_grant_is_turned_down_with_its_status_word() {
    made(0, &Cell::new(false), |who, memory, transport, pump, _| {
        let load = (&load_of(2, 2), SIM_WAIT_US);
        let run = written(who, memory, transport, pump, load, never(), &mut |_| ());
        let (line, passed) = run.closed();
        let opens = "write: ended at its first PUT that was not published: key 2 generation 7: \
                     Failed(PermissionDenied); its last published PUT ended at none; that PUT \
                     ended at ";
        let none = "; the session is closed; the socket is \
                    closed; ";
        assert!(
            !passed && line.starts_with(opens) && line.contains(none),
            "{line}"
        );
    });
}

/// A station word is one IPv4 address and a port above 0. A word that is unset is refused by its
/// name, and so is each value of another form: a bare address, which a reader that filled in a port
/// of its own would take, a port of 0, a pair of addresses, an IPv6 station, a name and no text. A
/// start reads the observer's own word ahead of the owner's and binds nothing where either is refused.
#[test]
fn each_station_word_is_one_address_and_port_or_is_refused_by_its_name() {
    let word = |value: Option<&'static str>| move |_: &str| value.map(str::to_owned);
    let read = |value| station(&word(value), "KESTRIKE_PEER");
    let named = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 5), 7_000);
    assert_eq!(read(Some("10.0.0.5:7000")), Ok(named));
    assert_eq!(read(None), Err("KESTRIKE_PEER is not set".to_owned()));
    let others = ["10.0.0.5", "10.0.0.5:0", "10.0.0.5,10.0.0.6:7000"];
    for refused in others.into_iter().chain(["[::1]:7000", "owner:7000", ""]) {
        let line = format!("KESTRIKE_PEER={refused} is no IPv4 address and port, as 10.0.0.5:9000");
        assert_eq!(read(Some(refused)), Err(line));
    }
    let only =
        |set: &'static str| move |name: &str| (name == set).then(|| "127.0.0.1:9".to_owned());
    let refusal = |set| started(&only(set)).err();
    let unset = |name: &str| Some(format!("{name} is not set"));
    assert_eq!(refusal("KESTRIKE_PEER"), unset("KESTRIKE_OBSERVER"));
    assert_eq!(refusal("KESTRIKE_OBSERVER"), unset("KESTRIKE_PEER"));
}

/// The text behind `ahead` in `line`, up to the next `;`.
fn behind<'l>(line: &'l str, ahead: &str) -> &'l str {
    let rest = line.split_once(ahead).map_or("", |(_, rest)| rest);
    rest.split(';').next().unwrap_or_default()
}

/// A writer of three passes over two keys, against an owner that hears nothing from the load's fourth
/// reading on. Three PUTs are published and the fourth, key 3 of the second pass, is not: the writer
/// tells the first pass alone, ends at that PUT with its key, generation and outcome, and passes. Its
/// two times are dates of UTC in microseconds, in order, and both lie inside the case's own readings
/// of the clock ahead of the writer and behind it; a line in whole seconds has another form. The
/// conversion is held to four instants worked with the calendar by hand: the epoch's first, the two
/// sides of a leap day, a last second of a year, and the microseconds beside each.
#[test]
fn the_writer_ends_at_its_first_unpublished_put_with_both_times_in_microseconds() {
    let at = |seconds, micros: u32| {
        utc_micros(std::time::UNIX_EPOCH + Duration::new(seconds, micros * 1_000))
    };
    assert_eq!(at(0, 0), "1970-01-01T00:00:00.000000Z");
    assert_eq!(at(951_782_399, 999_999), "2000-02-28T23:59:59.999999Z");
    assert_eq!(at(951_782_400, 1), "2000-02-29T00:00:00.000001Z");
    assert_eq!(at(4_102_444_799, 123), "2099-12-31T23:59:59.000123Z");
    let deaf = Cell::new(false);
    made(1, &deaf, |who, memory, transport, pump, _| {
        let load = Load {
            passes: 3,
            ..load_of(2, 2)
        };
        let (readings, mut lines) = (Cell::new(0), Vec::new());
        let asked = || {
            deaf.set(readings.replace(readings.get() + 1) == 3);
            false
        };
        let stop = (asked, "SIGTERM");
        let say = &mut |line| lines.push(line);
        let ahead = utc_micros(SystemTime::now());
        let run = written(
            who,
            memory,
            transport,
            pump,
            (&load, SIM_WAIT_US),
            stop,
            say,
        );
        let after = utc_micros(SystemTime::now());
        let (line, passed) = run.closed();
        let opens = "write: ended at its first PUT that was not published: key 3 generation 8: \
                     Unknown; its last published PUT ended at ";
        assert!(passed && line.starts_with(opens), "{line}");
        let told = "write: pass 0 at generation 7 published whole, its last PUT ended at ";
        assert!(
            lines[0].starts_with(told) && lines[1].starts_with("close "),
            "{lines:?}"
        );
        let ended = behind(&line, "that PUT ended at ");
        let published = behind(&line, "its last published PUT ended at ");
        for time in [ended, published, &lines[0][told.len()..]] {
            let form: String = time
                .chars()
                .map(|c| if c.is_ascii_digit() { 'd' } else { c })
                .collect();
            assert_eq!(form, "dddd-dd-ddTdd:dd:dd.ddddddZ", "{time}");
        }
        let ordered = [ahead.as_str(), published, ended, after.as_str()];
        assert!(ordered.is_sorted(), "{ordered:?}");
    });
}

/// A check behind a fill, at the one owner. Under the carried line of the owner's own tenure it reads
/// both keys exact and gives the parent's result, and the session that answered has that tenure.
/// Under a carried line of a later tenure it fails `check:open-line`, and the tenure that answered is
/// still the session's own. The `TENURE` object gives the three tenures each in its own member, and
/// `null` for a line that is no accepted open and for no session: one that gave the carried tenure as
/// the one that answered would print the later tenure twice.
#[test]
fn the_check_gives_the_parent_s_result_and_each_tenure_in_its_own_member() {
    made(
        1,
        &Cell::new(false),
        |who, (view, releases, sources), transport, pump, _| {
            let load = load_of(0, 2);
            let waits = (&load, (SIM_WAIT_US, 0));
            let memory = (view, releases, sources);
            let filled = filled(who, memory, transport, pump, waits, never(), &mut |_| ());
            assert!(filled.passed, "{}", filled.ended);
            let (own, later) = ((1, 2), (1, 4));
            let mut transport = Some(filled.transport);
            for (carried, ok, reason) in [
                (own, true, "opened fresh"),
                (later, false, "check:open-line"),
            ] {
                let opened = if ok { Opened::Fresh } else { Opened::Warm };
                let line = OpenLine::Accepted(opened, carried);
                let (memory, load) = ((view, releases, Box::default()), (&load, SIM_WAIT_US));
                let socket = transport.take().expect("the socket of the session ahead");
                let found = checked_over(who, memory, socket, pump, load, Some(&line), &mut |_| ());
                let (run, found, answered) = found;
                assert_eq!((found.ok, found.reason_code.as_str()), (ok, reason));
                assert_eq!(
                    answered,
                    Some(own),
                    "the tenure of the session that answered"
                );
                let ahead = OpenLine::Accepted(Opened::Fresh, (1, 0));
                let told = tenures(Some(&ahead), Some(&line), answered);
                let carried = format!("{}.{}", carried.0, carried.1);
                assert_eq!(
                    told,
                    json!({ "ahead": "1.0", "carried": carried, "answered": "1.2" })
                );
                assert_eq!(run.ended, "check: the session is closed");
                transport = Some(run.transport);
            }
            let refused = OpenLine::Refused("fenced".to_owned());
            let unread = tenures(Some(&refused), None, None);
            assert_eq!(
                unread,
                json!({ "ahead": null, "carried": null, "answered": null })
            );
        },
    );
}
