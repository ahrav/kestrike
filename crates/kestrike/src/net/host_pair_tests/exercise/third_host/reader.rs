//! The reader of a third host: a client that asks one owner for filled keys, one at a time, from the
//! time that owner serves until the reader's stated time is over or it is asked to stop, and says when
//! each tenure of that owner answered last and how densely the owner was asked behind the last answer of
//! all. In a takeover the owner is the former one. The case `reader` is ignored by default and runs as
//! `fill`, `check` and `load` of the module above run, over the same socket; the plain cases of the
//! module below run the same code against the module's simulated owner behind sockets on the loopback
//! address, and hold the counts' rules on a ledger alone.
//!
//! The reader is a witness and no judge. Its lines state counts and times; whoever reads them lays its
//! times beside the owners' own. The reader writes nothing to an owner: it opens sessions and sends GETs.
//!
//! ```text
//! env KESTRIKE_LISTEN=ADDRESS:PORT KESTRIKE_PEER=FORMER-OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_READER_BESIDE=[ADDRESS:PORT[,ADDRESS:PORT]] KESTRIKE_READER_ASK_MS=N \
//!     KESTRIKE_READER_SECONDS=N [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::third_host::reader::reader \
//!     --nocapture
//! ```
//!
//! # The words
//!
//! `KESTRIKE_LISTEN`, `KESTRIKE_PRINCIPAL_KEYS` and `KESTRIKE_CLIENT` are read as the module above reads
//! them, with its refusals. The reader is a client of the owner with an index of its own: its principal
//! is the key file's line at `KESTRIKE_CLIENT`, and its address and base port are the owner's
//! `client.<n>` line for that index. The reader's own words are refused by their names in a line that
//! opens with `reader:words`, ahead of the first datagram.
//!
//! - `KESTRIKE_PEER` is the address of the owner the reader asks, at the module's owner port.
//! - `KESTRIKE_EXERCISE_KEYS`, `KESTRIKE_EXERCISE_BYTES` and `KESTRIKE_EXERCISE_GENERATION` are the words
//!   of the exercise's `check`: the reader asks for the keys from 0, in their order, again and again. It
//!   compares no byte and holds no generation; it takes the object's length to say whether a read could
//!   bring a whole frame home.
//! - `KESTRIKE_READER_BESIDE` lists the `KESTRIKE_LISTEN` of every other client that runs on this host
//!   at the same time, with commas between them; it is set, and empty where none runs. An owner gives
//!   each client the eight ports from its base port, so the reader ends ahead of its first datagram
//!   where a listed client stands at its own address fewer than eight ports from its own base port.
//!   `check`, `load` and the reader run at one time on one host as three clients of the owner: each
//!   needs an index of its own, its line of the key file, its `client.<n>` line and a `KESTRIKE_LISTEN`
//!   of its own, eight ports or more from the two others, and the reader is given the two others'.
//! - `KESTRIKE_READER_ASK_MS`, from 1 to 1,000, is the limit of each read by itself.
//! - `KESTRIKE_READER_SECONDS`, from 1 to 86,400, is the reader's stated time, counted from its first
//!   opening. A `SIGTERM` ends the reader ahead of it, under the handler of the fill above.
//!
//! # What the reader does
//!
//! It opens a session with the owner at once. While it holds a session it asks for one key at a time;
//! each read waits its own limit. A read that the owner answered is one of three kinds: `hit`, bytes or
//! an object named for the key; `miss`; and `refused`, a status of the owner. An opening that the owner
//! answered with a session is an answer of a kind of its own, `handshake`, with its own time, whether or
//! not a read is answered behind it. Each answer stands under the tenure of the session that gave it.
//! The client takes a CHALLENGE for the last bootstrap frame it drew alone, and it draws one every
//! 5 ms, so an owner that answers later than that opens no session with it. Such an owner is not
//! silent: an opening that ended with no session, and in which a CHALLENGE or a READY came from the
//! owner's address and ports, is told as a `handshake` of no known tenure that ended where the last
//! such frame came.
//!
//! The reader takes its session as ended behind a read that drew no answer inside its limit, behind a
//! read that its own session or route did not admit, and behind a read that the owner refused as of
//! another session. It then opens a fresh session at once, beside the one it holds, and opens the next
//! as soon as an opening ended with no answer, until one is answered. An opening ends with no answer
//! where its resends are spent, which takes 25 ms with the fixture's intervals, and at 100 ms at the
//! latest. Reads go on beside the openings on the session the client still holds, so an owner that
//! answers reads of an old session and admits no new one is heard as well. A read for which no
//! datagram left is no ask: one that the client's own session or route did not admit, and one for
//! which the client had no slot free for a whole limit, are counted apart and end nothing. A request
//! that has ended is asked to retire at every turn until it does.
//!
//! # The density
//!
//! The silent time is what lies behind the end of the last answer of all, or behind the reader's start
//! where nothing answered. In it the reader starts ten openings a second or more on average, counted
//! over the whole counted time, and ends with `reader:density` where it did not. The first opening of a
//! silent time starts behind one read that drew no answer, so below two seconds of counted time no
//! density is held; the line states the openings and the span of such a time all the same.
//!
//! An opening of which the transport took no datagram is no ask and no opening: it is counted apart and
//! not toward the density. The counting layer hands the socket one datagram a call, so it sees each send
//! that the kernel turned down, whatever its error and wherever in a batch it stood. Where the kernel
//! turned down every send from one send to the reader's end, the counted time ends at the start of
//! that run: the density, the longest gap and the fewest openings
//! of any ten seconds are counted from the last answer to there. Sends that the kernel turned down with
//! a taken datagram behind them stay inside the counted time, are counted apart, and the density is held
//! over all of it. The socket of the module above is not connected and reads no error queue, so on
//! Linux it is told nothing of a port that has closed: such a port reads as silence with every datagram
//! taken. The kernel turns a send down where it has no route to the owner, where a filter refuses the
//! datagram or where the datagram is too long for the path.
//!
//! # The lines
//!
//! Each line goes to standard output in one write, as the lines of the module above do, and each time
//! is of the host's boot clock in nanoseconds under a name that ends in `boot_ns`. No time is joined
//! with another host's. The `CLOCK` lines of the case `reader` stand first and last.
//!
//! - `INSTANT reader`: behind the first read that the owner answered, and ahead of the next read.
//! - `PATH {...}`: the line of the module above, for the `role` `former`. Its way out reads `unshown`.
//! - `READER {"owner","tenure","answers","hit","miss","refused","handshake","refused_by","last"}`: one
//!   for each tenure that answered, in the order of its first answer. `tenure` is `g.a`, or `unknown`
//!   for the answers whose session stated no tenure or stood under two and for a handshake's frames
//!   that opened no session, which have a line of their own.
//!   `last` is `{"kind","start_boot_ns","end_boot_ns"}`, the last answer under that tenure: for a read
//!   its GET's start and the turn at which the client gave its end, for a handshake the opening's start
//!   and the turn at which its session stood or, where none stood, its last frame came.
//! - `SILENT {"owner","answered","since_boot_ns","end_boot_ns","reads","openings","first_start_boot_ns",
//!   "last_end_boot_ns","unadmitted_reads","turned_down_openings","datagrams_taken","sends_turned_down",
//!   "turned_down_code","heard","last_heard_boot_ns","counted","closing_run"}`: the last line ahead of
//!   the closing `CLOCK`. `since_boot_ns` is the end of the last answer of all, and the reader's start
//!   where `answered` is false. `reads` and `openings` count the asks that began there or later and got
//!   no answer, with the start of the first and the end of the last. `unadmitted_reads` counts the
//!   reads for which no datagram left or which the client itself ended: no session or route admitted
//!   them, or no slot was free for a whole limit. They are no asks. `datagrams_taken` and
//!   `sends_turned_down` count what the kernel did with the reader's sends in that time, and
//!   `turned_down_code` is the error number of the last send it turned down. `heard` counts each
//!   datagram that came from the owner's address and ports in that time, whatever it held: a frame of a
//!   read that the client ended at its limit with a fragment missing, and a late frame of a read whose
//!   limit had passed, among them. A `SILENT` line with `heard` above 0 shows no silence ahead of
//!   `last_heard_boot_ns`. `counted` is `{"from_boot_ns","to_boot_ns","span_ns",
//!   "openings","longest_gap_ns","fewest_in_10s"}`: the counted time, the openings that began in it, the
//!   longest time in it with no opening's start, its two edges among the bounds, and the fewest openings
//!   that began in any ten seconds on end of it, `null` where it is shorter than ten seconds.
//!   `closing_run` is `null`, or `{"start_boot_ns","sends"}` for the run of turned-down sends that
//!   lasted to the reader's end.
//!
//! # The end
//!
//! The reader ends at status 0 where its time was over or it was asked to stop, it printed its lines and
//! it kept its density: in silence, a silence from its start among them, behind a last answer, or
//! behind a run of turned-down sends that
//! lasted to its end. Status 0 says that the reader ran as its words asked, and nothing of an owner.
//! It ends by name at another status, behind its lines where it has any: `reader:words` for a word that
//! does not hold, `reader:socket` for a socket that did not bind or whose receive failed, and
//! `reader:density` for a counted time of two seconds or more with fewer than ten openings a second.
//!
//! # What the reader does not show
//!
//! - A silence is no proof that a datagram reached the owner: the lines count what the kernel took, and
//!   nothing of what the path carried or the owner's host received.
//! - An answer that the network lost reads as none. A read that the client ended with a fragment
//!   missing, and an answer that came behind its read's limit, are no answers of that read; their
//!   datagrams stand in `heard`.
//! - Nothing of it ran on a host: no run against an owner of the product is recorded. The plain cases
//!   run against the module's simulated owner, which has one tenure, so a later tenure's answer is held
//!   on the ledger alone.
//! - Between the last answer and the first opening behind it lies up to one read's limit with no
//!   opening. `counted` states the longest such time.
//! - The kind of a frame that came from the owner is read from the frame's own bytes, ahead of the
//!   client's check of its tag: a `handshake` of no known tenure says that a frame of that kind came
//!   from the owner's address and ports, and not that the owner's key sealed it.

mod plain;

use super::*;
use crate::net::frame::Kind;
use crate::net::{DatagramError, KIND_AT, Outgoing, PacketLease, Received};

/// The openings a second that the reader starts in a counted time, on average, or more.
const RATE: u64 = 10;

/// The shortest counted time that is held to [`RATE`], in microseconds: above the longest limit of a
/// read, behind which the first opening of a silent time starts.
const HELD_FROM_US: u64 = 2_000_000;

/// The span over which `SILENT` states the fewest openings, in microseconds.
const WINDOW_US: u64 = 10_000_000;

/// The longest limit of one read, in milliseconds.
const ASK_MS_MAX: u64 = 1_000;

/// The longest stated time of a reader, in seconds: one day.
const SECONDS_MAX: u64 = 86_400;

/// The limit of one opening, in microseconds. An opening's resends are spent well ahead of it, so it
/// bounds an opening whose datagrams the transport would not take.
const OPENING_US: u64 = 100_000;

/// What the transport under a reader did, counted over the reader's life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Sends {
    /// The datagrams the transport took.
    taken: u64,
    /// Of `taken`, the bootstrap frames: a HELLO or a CONFIRM of an opening.
    bootstraps: u64,
    /// The calls in which the transport turned the first datagram down with an error.
    turned_down: u64,
    /// The error number of the last send that was turned down.
    code: Option<i32>,
    /// The sends turned down since the last datagram that was taken: the run that stands.
    run: u64,
    /// The datagrams the transport handed on as the owner's.
    heard: u64,
    /// Of `heard`, the frames of a handshake: a CHALLENGE or a READY, by the kind the frame states.
    hands: u64,
    /// The error of the first receive that failed.
    deaf: Option<DatagramError>,
}

/// A transport with its sends and its receives counted. It hands the transport one datagram a call, so
/// that the transport's answer is the answer to that datagram, and changes no datagram.
///
/// Invariants:
///
/// - EVERY-SEND-ANSWERED: a datagram counts as taken where the transport's answer to it says so, and
///   as turned down where the answer is an error, whatever the error and wherever in its batch the
///   datagram stood. A datagram that the transport neither took nor refused, a socket that would
///   block, counts as neither, and ends the batch as the transport's own send does.
/// - RUN-ENDS-AT-A-TAKEN-DATAGRAM: `run` counts the sends turned down since the last taken datagram, so
///   it is above 0 exactly while no datagram was taken behind a send that was turned down.
/// - ONE-OWNER: the counts are of the one owner that the transport under it asks.
struct Counted<D> {
    under: D,
    sends: Sends,
}

impl<D> Counted<D> {
    fn over(under: D) -> Self {
        let sends = Sends::default();
        Self { under, sends }
    }
}

/// The kind that the frame at the head of `bytes` states, `None` for bytes that open with no frame.
fn stated_kind(bytes: &[u8]) -> Option<Kind> {
    let framed = bytes.starts_with(&crate::net::frame::MAGIC);
    let kind = bytes.get(KIND_AT).copied().filter(|_| framed);
    kind.and_then(Kind::from_wire)
}

/// Whether `datagram` opens with a bootstrap frame, by the kind its header states.
fn bootstrap(datagram: &Outgoing<'_, '_>) -> bool {
    stated_kind(datagram.header).is_some_and(Kind::is_bootstrap)
}

impl<D> Counted<D> {
    /// Hands the `count` datagrams of `batch` to the transport through `send`, one a call and in their
    /// order, counts the answer to each, and gives the answer that one send of the batch has: the
    /// length of the prefix that was taken, or the error of a first datagram that was turned down.
    fn one_by_one(
        &mut self,
        batch: &[Outgoing<'_, '_>],
        mut send: impl FnMut(&mut D, usize) -> Result<usize, DatagramError>,
    ) -> Result<usize, DatagramError> {
        for (at, one) in batch.iter().enumerate() {
            let sends = &mut self.sends;
            match send(&mut self.under, at) {
                Ok(0) => return Ok(at),
                Ok(_) => {
                    sends.taken += 1;
                    sends.bootstraps += u64::from(bootstrap(one));
                    sends.run = 0;
                }
                Err(error) => {
                    sends.turned_down += 1;
                    sends.run += 1;
                    if let DatagramError::Failed { code } = error {
                        sends.code = code;
                    }
                    return match at {
                        0 => Err(error),
                        taken => Ok(taken),
                    };
                }
            }
        }
        Ok(batch.len())
    }
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Counted<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        match self.under.receive(pool, into, meta) {
            Ok(count) => {
                for (lease, meta) in into[..count].iter().zip(&meta[..count]) {
                    let kind = lease.as_ref().and_then(|lease| stated_kind(lease.bytes()));
                    let owner_s = u64::from(meta.peer.is_some());
                    self.sends.heard += owner_s;
                    let hand = matches!(kind, Some(Kind::Challenge | Kind::Ready));
                    self.sends.hands += owner_s * u64::from(hand);
                }
                Ok(count)
            }
            Err(error) => {
                self.sends.deaf.get_or_insert(error);
                Err(error)
            }
        }
    }

    fn rx_ring(&self) -> u32 {
        self.under.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.under.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.under.reclaim();
    }

    fn recovered(&self) -> bool {
        self.under.recovered()
    }

    fn egress_exceeded(&mut self) -> std::task::Poll<Option<u64>> {
        self.under.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.one_by_one(batch, |under, at| under.send(&batch[at..=at]))
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'a>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        self.one_by_one(batch, |under, at| {
            let resent = resends.get(at..=at).unwrap_or(&[]);
            under.send_counted(&batch[at..=at], resent)
        })
    }
}

/// What the reader takes from its words: its own address and base port, the owner it asks, the keys it
/// asks for, the limit of each read and its stated time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Words {
    listen: SocketAddrV4,
    owner: Ipv4Addr,
    load: Load,
    limit_us: u64,
    run_us: u64,
}

impl Words {
    /// The reader's words as `word` gives them.
    ///
    /// # Errors
    ///
    /// The refusal's line, by the word's name: `KESTRIKE_LISTEN` as [`listening`] refuses it; an owner's
    /// address that is unset or is no IPv4 address; the keys as [`read_load`] refuses them; a limit or a
    /// stated time that is unset or is no whole number of its range; and a list of the clients beside
    /// the reader that is unset or that [`apart`] refuses.
    fn of(word: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let set = |name: &str| word(name).ok_or_else(|| format!("{name} is not set"));
        let number = |name: &str, most: u64| {
            let text = set(name)?;
            match text.parse::<u64>() {
                Ok(number) if (1..=most).contains(&number) => Ok(number),
                _ => Err(format!("{name}={text} is no whole number from 1 to {most}")),
            }
        };
        let listen = listening(word)?;
        let owner = set("KESTRIKE_PEER")?;
        let owner =
            (owner.parse()).map_err(|_| format!("KESTRIKE_PEER={owner} is no IPv4 address"))?;
        let load = read_load(word)?;
        let limit_ms = number("KESTRIKE_READER_ASK_MS", ASK_MS_MAX)?;
        let seconds = number("KESTRIKE_READER_SECONDS", SECONDS_MAX)?;
        apart(listen, &set("KESTRIKE_READER_BESIDE")?)?;
        Ok(Self {
            listen,
            owner,
            load,
            limit_us: limit_ms * 1_000,
            run_us: seconds * 1_000_000,
        })
    }
}

/// Holds the eight ports of a reader that listens at `listen` apart from those of each client of
/// `beside`, the `KESTRIKE_LISTEN` of every other client on the reader's host with commas between
/// them. A client at another address shares no port with the reader.
///
/// # Errors
///
/// The refusal's line: the reader's own ports pass 65,535; an entry of the list is no `IPV4:PORT`; or a
/// client of the list stands at the reader's address fewer than eight ports from its base port, so an
/// owner would refuse the two as overlapping, or would take one's datagrams for the other's.
fn apart(listen: SocketAddrV4, beside: &str) -> Result<(), String> {
    let flows = FLOWS as u16;
    if u32::from(listen.port()) + u32::from(flows) > 1 << 16 {
        return Err(format!(
            "KESTRIKE_LISTEN={listen}: its {flows} ports pass 65535"
        ));
    }
    let listed = beside.split(',').map(str::trim);
    for text in listed.filter(|text| !text.is_empty()) {
        let other: SocketAddrV4 = (text.parse())
            .map_err(|_| format!("KESTRIKE_READER_BESIDE holds {text}, which is no IPV4:PORT"))?;
        if other.ip() == listen.ip() && other.port().abs_diff(listen.port()) < flows {
            return Err(format!(
                "the reader at {listen} and the client at {other} stand fewer than {flows} ports \
                 apart"
            ));
        }
    }
    Ok(())
}

/// The kind of an answer of the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gave {
    /// A read that the owner served: bytes, or an object named for the key.
    Hit,
    /// A read that the owner answered as a miss.
    Miss,
    /// A read that the owner turned down with this status.
    Refused(Status),
    /// An opening that the owner answered with a session.
    Handshake,
}

impl Gave {
    fn word(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Refused(_) => "refused",
            Self::Handshake => "handshake",
        }
    }
}

/// The answers that the sessions of one tenure gave.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Told {
    /// The tenure, `None` for the answers whose session stated none or stood under two.
    tenure: Option<(u64, u32)>,
    hit: u64,
    miss: u64,
    refused: u64,
    handshake: u64,
    /// Each status a read was turned down with, once, in the order of its first read.
    refused_by: Vec<Status>,
    /// The last answer: its kind, its start and its end on the pump's clock.
    last: (Gave, u64, u64),
}

/// What the reader counted behind the last answer of all, on the pump's clock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Quiet {
    /// The reads and the openings that began in this time and got no answer.
    reads: u64,
    openings: u64,
    /// The start of the first of those asks and the end of the last.
    first_start_us: Option<u64>,
    last_end_us: Option<u64>,
    /// The reads that the client's own session or route did not admit, or ended.
    unadmitted: u64,
    /// The openings of which the transport took no datagram.
    turned_down_openings: u64,
    taken: u64,
    turned_down: u64,
    code: Option<i32>,
    heard: u64,
    last_heard_us: Option<u64>,
    /// The start of each opening counted in `openings`, in their order.
    starts: Vec<u64>,
}

/// The counted time of a ledger: from the last answer of all to the reader's end, or to the start of
/// the run of turned-down sends that lasted to that end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    from_us: u64,
    to_us: u64,
    /// The openings that began in the counted time.
    openings: u64,
    /// The longest time in it with no opening's start, its two edges among the bounds.
    longest_gap_us: u64,
    /// The fewest openings that began in any [`WINDOW_US`] on end of it; `None` for a shorter time.
    fewest: Option<u64>,
}

/// What a reader tells: each tenure's answers with the last of them, and what stands behind the last
/// answer of all.
///
/// Invariants:
///
/// - NO-ANSWER-UNTOLD: each answer moves the last answer of its tenure to itself and empties the silent
///   time, so no answer stands behind the last one that a `READER` line states, and `SILENT` counts
///   nothing from ahead of it. Answers are told in the order of their ends.
/// - ASKS-BY-THEIR-START: an ask with no answer is counted in the silent time where it began at the
///   last answer's end or later.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ledger {
    began_us: u64,
    ended_us: u64,
    /// One entry a tenure, in the order of its first answer.
    told: Vec<Told>,
    /// The end of the last answer of all.
    last_us: Option<u64>,
    quiet: Quiet,
    /// The run of turned-down sends that stands: the turn of its first send, and its count.
    run: Option<(u64, u64)>,
    /// Whether a hit handed out bytes.
    bytes: bool,
    /// The error of the transport's first receive that failed.
    deaf: Option<DatagramError>,
}

impl Ledger {
    fn new(began_us: u64) -> Self {
        Self {
            began_us,
            ended_us: began_us,
            told: Vec::new(),
            last_us: None,
            quiet: Quiet::default(),
            run: None,
            bytes: false,
            deaf: None,
        }
    }

    /// Where the silent time begins: the end of the last answer of all, or the reader's start.
    fn since_us(&self) -> u64 {
        self.last_us.unwrap_or(self.began_us)
    }

    /// Tells an answer of kind `gave` under `tenure`, from `start_us` to `end_us`: it is the last answer
    /// of its tenure and of all, and the silent time begins anew at its end.
    fn answered(&mut self, gave: Gave, tenure: Option<(u64, u32)>, (start_us, end_us): (u64, u64)) {
        let at = match self.told.iter().position(|told| told.tenure == tenure) {
            Some(at) => at,
            None => {
                self.told.push(Told {
                    tenure,
                    hit: 0,
                    miss: 0,
                    refused: 0,
                    handshake: 0,
                    refused_by: Vec::new(),
                    last: (gave, start_us, end_us),
                });
                self.told.len() - 1
            }
        };
        let told = &mut self.told[at];
        match gave {
            Gave::Hit => told.hit += 1,
            Gave::Miss => told.miss += 1,
            Gave::Handshake => told.handshake += 1,
            Gave::Refused(status) => {
                told.refused += 1;
                if !told.refused_by.contains(&status) {
                    told.refused_by.push(status);
                }
            }
        }
        told.last = (gave, start_us, end_us);
        self.last_us = Some(end_us);
        self.quiet = Quiet::default();
    }

    /// Counts an ask from `start_us` to `end_us` that got no answer, where it began in the silent time.
    fn asked_in_vain(&mut self, (start_us, end_us): (u64, u64)) -> bool {
        let began_here = start_us >= self.since_us();
        if began_here {
            self.quiet.first_start_us.get_or_insert(start_us);
            self.quiet.last_end_us = Some(end_us);
        }
        began_here
    }

    /// Counts a read that got no answer from its start to its end.
    fn read_in_vain(&mut self, span: (u64, u64)) {
        if self.asked_in_vain(span) {
            self.quiet.reads += 1;
        }
    }

    /// Counts an opening that got no answer from its start to its end. One of which the transport took
    /// no datagram is no ask and no opening, and is counted apart.
    fn opened_in_vain(&mut self, span: (u64, u64), taken: bool) {
        if !taken {
            self.quiet.turned_down_openings += u64::from(span.0 >= self.since_us());
        } else if self.asked_in_vain(span) {
            self.quiet.openings += 1;
            self.quiet.starts.push(span.0);
        }
    }

    /// Counts what the transport did in the turn at `now_us`, between the readings `before` and `after`.
    fn carried(&mut self, now_us: u64, before: &Sends, after: &Sends) {
        let taken = after.taken - before.taken;
        let turned_down = after.turned_down - before.turned_down;
        let heard = after.heard - before.heard;
        self.quiet.taken += taken;
        self.quiet.turned_down += turned_down;
        if turned_down > 0 {
            self.quiet.code = after.code;
        }
        if heard > 0 {
            self.quiet.heard += heard;
            self.quiet.last_heard_us = Some(now_us);
        }
        // A run that stood ahead of this turn goes on where the turn took no datagram; one that stands
        // behind a taken datagram of this turn began in it.
        self.run = match after.run {
            0 => None,
            sends => {
                let standing = self.run.filter(|_| taken == 0);
                Some((standing.map_or(now_us, |(start_us, _)| start_us), sends))
            }
        };
        self.deaf = self.deaf.or(after.deaf);
    }
}

impl Ledger {
    /// The counted time as it stands at the reader's end.
    fn span(&self) -> Span {
        let from_us = self.since_us();
        let to_us = (self.run.map_or(self.ended_us, |(start_us, _)| start_us)).max(from_us);
        let starts = &self.quiet.starts;
        let starts = &starts[..starts.partition_point(|start_us| *start_us < to_us)];
        let (mut longest_gap_us, mut ahead_us) = (0, from_us);
        for start_us in starts {
            longest_gap_us = longest_gap_us.max(start_us - ahead_us);
            ahead_us = *start_us;
        }
        longest_gap_us = longest_gap_us.max(to_us - ahead_us);
        // The count of a window falls only where the window's start passes an opening's start, so the
        // fewest stands in the first window, in one that begins right behind an opening, or in the last.
        let fewest = (to_us - from_us >= WINDOW_US).then(|| {
            let last_us = to_us - WINDOW_US;
            let began = |from_us: u64| {
                let ahead = starts.partition_point(|start_us| *start_us < from_us);
                let inside = starts.partition_point(|start_us| *start_us < from_us + WINDOW_US);
                (inside - ahead) as u64
            };
            let behind = starts.iter().map(|start_us| start_us + 1);
            let windows = behind.filter(|from_us| *from_us <= last_us);
            let fewest = windows.chain([from_us, last_us]).map(began).min();
            fewest.expect("the first window")
        });
        Span {
            from_us,
            to_us,
            openings: starts.len() as u64,
            longest_gap_us,
            fewest,
        }
    }

    /// How the reader ends: `Ok` where its socket heard to the end and it kept its density, and else the
    /// line it fails with, which opens with the end's name. A counted time shorter than
    /// [`HELD_FROM_US`] is held to no count of openings.
    fn closed(&self) -> Result<(), String> {
        if let Some(error) = self.deaf {
            return Err(format!(
                "reader:socket: a receive of the socket failed: {error:?}"
            ));
        }
        let span = self.span();
        let counted_us = span.to_us - span.from_us;
        if counted_us < HELD_FROM_US || span.openings * 1_000_000 >= RATE * counted_us {
            return Ok(());
        }
        Err(format!(
            "reader:density: {} openings began in the {counted_us} microseconds of the counted time, \
             fewer than {RATE} a second",
            span.openings
        ))
    }

    /// The tenure of the last answer of all, `None` where nothing answered or its tenure is not known.
    fn last_tenure(&self) -> Option<(u64, u32)> {
        let last = self.told.iter().max_by_key(|told| told.last.2)?;
        last.tenure
    }

    /// The objects of the `READER` lines, one a tenure in the order of its first answer, and behind them
    /// the object of the `SILENT` line, for the owner at `owner`. A time is `origin_ns` of the boot clock
    /// and its count on the pump's clock.
    fn stated(&self, owner: SocketAddrV4, origin_ns: u64) -> (Vec<Value>, Value) {
        let boot_ns = |us: u64| origin_ns + us * 1_000;
        let at = |us: Option<u64>| us.map(boot_ns);
        let readers = (self.told.iter())
            .map(|told| {
                let (gave, start_us, end_us) = told.last;
                let refused_by = told.refused_by.iter().map(|by| format!("{by:?}"));
                json!({
                    "owner": owner.to_string(),
                    "tenure": told.tenure.map_or(json!("unknown"), |known| tenure_stated(Some(known))),
                    "answers": told.hit + told.miss + told.refused + told.handshake,
                    "hit": told.hit,
                    "miss": told.miss,
                    "refused": told.refused,
                    "handshake": told.handshake,
                    "refused_by": refused_by.collect::<Vec<_>>(),
                    "last": {
                        "kind": gave.word(),
                        "start_boot_ns": boot_ns(start_us),
                        "end_boot_ns": boot_ns(end_us),
                    },
                })
            })
            .collect();
        let (quiet, span) = (&self.quiet, self.span());
        let closing_run = (self.run)
            .map(|(start_us, sends)| json!({ "start_boot_ns": boot_ns(start_us), "sends": sends }));
        let silent = json!({
            "owner": owner.to_string(),
            "answered": self.last_us.is_some(),
            "since_boot_ns": boot_ns(self.since_us()),
            "end_boot_ns": boot_ns(self.ended_us),
            "reads": quiet.reads,
            "openings": quiet.openings,
            "first_start_boot_ns": at(quiet.first_start_us),
            "last_end_boot_ns": at(quiet.last_end_us),
            "unadmitted_reads": quiet.unadmitted,
            "turned_down_openings": quiet.turned_down_openings,
            "datagrams_taken": quiet.taken,
            "sends_turned_down": quiet.turned_down,
            "turned_down_code": quiet.code,
            "heard": quiet.heard,
            "last_heard_boot_ns": at(quiet.last_heard_us),
            "counted": {
                "from_boot_ns": boot_ns(span.from_us),
                "to_boot_ns": boot_ns(span.to_us),
                "span_ns": (span.to_us - span.from_us) * 1_000,
                "openings": span.openings,
                "longest_gap_ns": span.longest_gap_us * 1_000,
                "fewest_in_10s": span.fewest,
            },
            "closing_run": closing_run,
        });
        (readers, silent)
    }
}

/// A read in flight: its request, its start on the pump's clock, the tenure of the session it was sent
/// under with the client's count of activations there, whether a fragment was handed out, and whether
/// the reader cancelled it.
struct Asked {
    id: RequestId,
    start_us: u64,
    tenure: Option<(u64, u32)>,
    activations: u64,
    took: bool,
    cancelled: bool,
}

/// An opening under way: its start, and ahead of it the client's count of activations and the
/// transport's counts of taken bootstrap frames and of the owner's handshake frames.
struct Opening {
    start_us: u64,
    activations: u64,
    bootstraps: u64,
    hands: u64,
}

/// Asks the owner of `client` for the keys of `words`, one at a time and each to its limit, and opens a
/// fresh session at once where the one it holds ended, until the stated time is over, `stop` reads
/// true or a receive of the transport failed. `stop` is read once a turn. `first` is called once, behind
/// the first read that the owner answered and ahead of the next read. It gives what the reader tells.
///
/// One turn of the pump stands between two looks at the client, so an answer's end is the turn at which
/// the client gave it, and what the transport did in a turn is counted at that turn's start.
///
/// An opening that ended with no session, and in which a frame of a handshake came from the owner, is
/// told as a handshake of no known tenure that ended at the turn of the last such frame: the client
/// takes a CHALLENGE for the last bootstrap frame it drew alone, so an owner that answers behind the
/// client's next HELLO opens no session and is not silent. A read for which the client has no slot
/// free for a whole limit is counted as one that was not admitted; a request that does not retire is
/// asked to at every turn, so none is forgotten.
fn read_until<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, Counted<D>>,
    pump: &mut impl Pump<'m, Counted<D>>,
    words: &Words,
    stop: impl Fn() -> bool,
    mut first: impl FnMut(),
) -> Ledger {
    let began_us = pump.now_us();
    let mut ledger = Ledger::new(began_us);
    let (mut read, mut opening) = (None::<Asked>, None::<Opening>);
    // The requests that ended and did not retire yet, and since when a read waits for a slot.
    let (mut leaving, mut waiting) = (Vec::new(), None);
    // Whether the session the client holds answered its last ask, and whether it may admit a read.
    let (mut trusted, mut admits) = (false, false);
    let (mut asked, mut instant) = (0u32, false);
    let mut before = client.transport().sends;
    // The turn of the last frame of a handshake that came from the owner.
    let mut hand_us = began_us;
    loop {
        let now_us = pump.now_us();
        if let Some(under_way) = &opening {
            let span = (under_way.start_us, now_us);
            if client.observe().activations > under_way.activations {
                ledger.answered(Gave::Handshake, tenure_of(client), span);
                (opening, trusted, admits) = (None, true, true);
            } else if client.state() != SessionState::Opening || now_us - span.0 >= OPENING_US {
                client.abandon_opening();
                match before.hands > under_way.hands {
                    true => ledger.answered(Gave::Handshake, None, (span.0, hand_us)),
                    false => ledger.opened_in_vain(span, before.bootstraps > under_way.bootstraps),
                }
                opening = None;
            }
        }
        if let Some(mut flying) = read.take() {
            while let Some(fragment) = client.take(flying.id) {
                flying.took = true;
                drop(fragment);
            }
            if let Some(terminal) = client.terminal(flying.id) {
                let span = (flying.start_us, now_us);
                let answer = match flying.cancelled && !flying.took {
                    true => Answer::Silent,
                    false => answered(&terminal, flying.took),
                };
                let gave = match answer {
                    Answer::Hit => Some(Gave::Hit),
                    Answer::Miss => Some(Gave::Miss),
                    Answer::Refused(status) => Some(Gave::Refused(status)),
                    Answer::Unrouted | Answer::Silent => None,
                };
                // A session that stood up behind this read's start is not judged by the read's end.
                if client.observe().activations == flying.activations {
                    trusted =
                        gave.is_some_and(|gave| gave != Gave::Refused(Status::SessionMismatch));
                    admits &= answer != Answer::Unrouted;
                }
                match gave {
                    Some(gave) => {
                        let sent_under = flying.tenure;
                        let known = sent_under.filter(|_| !moved(sent_under, tenure_of(client)));
                        ledger.bytes |= flying.took;
                        ledger.answered(gave, known, span);
                        if !std::mem::replace(&mut instant, true) {
                            first();
                        }
                    }
                    None if answer == Answer::Unrouted => ledger.quiet.unadmitted += 1,
                    None => ledger.read_in_vain(span),
                }
                leaving.push(flying.id);
            } else {
                if !flying.cancelled && now_us - flying.start_us >= 2 * words.limit_us {
                    client.cancel(flying.id);
                    flying.cancelled = true;
                }
                read = Some(flying);
            }
        }
        leaving.retain(|id| !client.retire(*id));
        let over = now_us - began_us >= words.run_us;
        if over || stop() || before.deaf.is_some() {
            break;
        }
        if opening.is_none() && !trusted {
            client.session(now_us);
            opening = Some(Opening {
                start_us: now_us,
                activations: client.observe().activations,
                bootstraps: before.bootstraps,
                hands: before.hands,
            });
        }
        if read.is_none() && admits && client.observe().active.is_some() {
            let n = (words.load.first + asked % words.load.keys) as u8;
            match client.get(key(n), 0, BODY_CAP as u32, now_us, words.limit_us) {
                Ok(id) => {
                    (asked, waiting) = (asked.wrapping_add(1), None);
                    read = Some(Asked {
                        id,
                        start_us: now_us,
                        tenure: tenure_of(client),
                        activations: client.observe().activations,
                        took: false,
                        cancelled: false,
                    });
                }
                Err(GetRefused::NoSession | GetRefused::Unrouted) => {
                    ledger.quiet.unadmitted += 1;
                    (trusted, admits, waiting) = (false, false, None);
                }
                // No slot or no buffer is free for the read: no datagram leaves for it.
                Err(GetRefused::ReceivePressure | GetRefused::RequestPressure) => {
                    if now_us - *waiting.get_or_insert(now_us) >= words.limit_us {
                        ledger.quiet.unadmitted += 1;
                        waiting = None;
                    }
                }
            }
        }
        pump.turn(client);
        let after = client.transport().sends;
        ledger.carried(now_us, &before, &after);
        if after.hands > before.hands {
            hand_us = now_us;
        }
        before = after;
    }
    let ended_us = pump.now_us();
    if let Some(flying) = read {
        client.cancel(flying.id);
        ledger.read_in_vain((flying.start_us, ended_us));
    }
    if let Some(under_way) = opening {
        let taken = before.bootstraps > under_way.bootstraps;
        ledger.opened_in_vain((under_way.start_us, ended_us), taken);
    }
    ledger.ended_us = ended_us;
    ledger
}

/// The body of `reader` over `transport`, toward its one owner: a client of `who` whose reads wait the
/// limit of `words`, the reader ([`read_until`]) until `stop` reads true or its time is over, and
/// `INSTANT reader` to `out` behind the first read that the owner answered. The close report goes to
/// `kept`. It gives what the reader tells, and the transport.
///
/// # Errors
///
/// The error of a write to `out`.
fn reader_over<'m, D: Datagrams<'m>>(
    transport: D,
    (view, releases): (&'m PacketPool<'m>, &'m Releases),
    pump: &mut impl Pump<'m, Counted<D>>,
    (words, who): (&Words, (u32, [u8; crate::net::KEY_LEN])),
    stop: impl Fn() -> bool,
    (out, kept): (&mut impl std::io::Write, &mut Vec<String>),
) -> std::io::Result<(Ledger, D)> {
    let counted = Counted::over(transport);
    let mut client = waiting_client(who, view, releases, counted, words.limit_us);
    let mut instant = Ok(());
    let ledger = read_until(&mut client, pump, words, stop, || {
        instant = (out.write_all(b"\nINSTANT reader\n")).and_then(|()| out.flush());
    });
    instant?;
    let (report, counted) = client.close(pump.now_us());
    kept.push(format!("close {report:?}"));
    Ok((ledger, counted.under))
}

/// Writes the reader's last lines to `out`: the `PATH` line of the one owner that `udp` asked, whose
/// way home is shown where a hit handed out bytes of an object of `bytes`, a whole fragment or more;
/// then one `READER` line a tenure that answered, and the `SILENT` line behind them, with times from
/// `origin_ns` of the boot clock.
///
/// # Errors
///
/// The error of a write to `out`.
fn told_to(
    out: &mut impl std::io::Write,
    ledger: &Ledger,
    (udp, bytes): (&KernelUdp, usize),
    origin_ns: u64,
) -> std::io::Result<()> {
    let whole = ledger.bytes && bytes >= FRAGMENT_LEN as usize;
    let tenure = ledger.last_tenure();
    let way = path(("reader", "former"), tenure, (udp, 0), (false, whole));
    lined(out, "PATH", &way)?;
    let (readers, silent) = ledger.stated(udp.owner(0), origin_ns);
    for reader in &readers {
        lined(out, "READER", reader)?;
    }
    lined(out, "SILENT", &silent)
}

/// Asks the owner at `KESTRIKE_PEER` for the keys of the module's text until its stated time is over
/// or a `SIGTERM`, over the kernel's socket, and prints `INSTANT reader`, the `PATH` line, the `READER`
/// lines and the `SILENT` line (the module's text states the words, the lines and the ends). The case
/// passes where the reader ran as its words asked: what an owner answered fails no case.
#[test]
#[ignore = "needs a cell: a host with no bound card whose address and base port, KESTRIKE_LISTEN, the lab owner's configuration names as a client of its own, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, KESTRIKE_READER_BESIDE, KESTRIKE_READER_ASK_MS, KESTRIKE_READER_SECONDS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn reader() {
    let mut out = std::io::stdout();
    let (start, _closing) = opened("reader");
    let words = Words::of(&word)
        .unwrap_or_else(|refused| panic!("reader:words: {refused}; see the module docs"));
    let who = carried(client_index());
    let owner = SocketAddrV4::new(words.owner, OWNER_PORT);
    let udp = KernelUdp::bound(words.listen, &[owner], FLOWS as u16)
        .unwrap_or_else(|refused| panic!("reader:socket: {refused}"));
    eprintln!("reader: {words:?}");
    let (pool, _) = heap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Booted {
        origin_ns: start.boot_ns,
    };
    let mut kept = Vec::new();
    // The handler stands across the reads as across the load of the module above, so a `SIGTERM` ends
    // the reader at its next turn and the case writes its lines.
    let ran = under_the_handler(|| {
        let (room, asked) = ((&pool, &releases), (&words, who));
        let stop = Serving::requested;
        reader_over(udp, room, &mut pump, asked, stop, (&mut out, &mut kept))
    });
    for line in &kept {
        eprintln!("{line}");
    }
    let (ledger, udp) = match ran {
        Ok(wrote) => wrote.expect(STDOUT),
        Err(unwound) => std::panic::resume_unwind(unwound),
    };
    told_to(&mut out, &ledger, (&udp, words.load.bytes), start.boot_ns).expect(STDOUT);
    left_whole((&udp, 1));
    if let Err(end) = ledger.closed() {
        panic!("{end}");
    }
}
