//! The exercise's client over an ordinary kernel UDP socket: an observer on the client host that speaks
//! the engine client's session to a real owner, with no device of that host bound to a user-space
//! driver. Its four entry points are ignored by default and run by hand on the client host, as any
//! user that can read the carried files: `fill` writes the keys of the exercise's text and reads one
//! back; `write` writes them pass behind pass, to the last of its passes, to a stop that is asked
//! for or to a PUT's error; `check` reads the keys back and prints the `RESULT` line; and `read`
//! asks for the keys in turn across a kill of the owner's serving child and writes no key. Each
//! body is a function over the transport and a pump, and the plain cases below run the same bodies
//! against made owners on the loopback, whose side sends from eight source ports.
//!
//! Invariants:
//!
//! - ONE-FORM: the observer is the engine's client, the standing key loader (`carried`) and the
//!   exercise's own parts (`carried_client`, `loaded`, `read`, `accepted`, `checked`, `printed`) over
//!   another transport. It holds no second form of the session, of the key rules or of a check. The
//!   reader's GET is the client's own `get` under the reader's own loop (`fetched_by`), held to the
//!   parent's `key` and `object`: the standing `fetch` turns its pump until a GET's retirement
//!   clears, and the parent's `read` waits out its patience where a GET is refused, where a reader
//!   closes at its end. Each session behind its first is the client's own `session`.
//! - OWNER'S-SOURCES: the socket is bound to the observer's own address and base port and is never
//!   connected. It sends each datagram whole, in one send, to the owner's address at the owner's
//!   base port. It takes as the owner's answer a datagram from the owner's address whose source
//!   port is that base port or one of the [`FLOWS`] - 1 above it, the ports an owner answers from:
//!   what it prints as answers taken is a count by source address and port, ahead of any check of
//!   the client's. Every other datagram is handed to no slot and counted, under its source for the
//!   first sixteen sources and in one sum for every further one.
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
//! env KESTRIKE_OBSERVER=ADDRESS:PORT KESTRIKE_PEER=ADDRESS:PORT KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_READER_SECONDS=N KESTRIKE_READER_WAIT_US=N [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::read --nocapture
//! ```
//!
//! - `KESTRIKE_OBSERVER` is the observer's own data address and base port, the ones the owner's
//!   configuration names for this client, and `KESTRIKE_PEER` the serving owner's data address and
//!   base port. Each is one IPv4 address and a port above 0 with seven ports above it, as
//!   `10.0.0.5:9000`: a word that is unset, a bare address and a pair of addresses are refused by
//!   the word's name, ahead of the bind, and so are two words of one station and an address that is
//!   no one host's: the wildcard `0.0.0.0`, the broadcast address and a multicast address. The
//!   observer hears one station: `KESTRIKE_PEER` is read once, every datagram goes to it, and an
//!   answer is taken from its address and its eight ports alone. An owner or a standby at another
//!   address or base port is not heard, so a check behind a takeover needs the standby's station,
//!   and a standby that takes the owner's address reads as a restart. Two entry points cannot hold
//!   the observer's station at once: the second is turned down at its bind. The parent's entry
//!   points, the hosted client's, read `KESTRIKE_PEER` as an address alone. `KESTRIKE_MAPPINGS` is
//!   not read.
//! - The key file, the client's index, the words of the load and the open file are the parent's, read
//!   by its readers: `fill` and `write` read the load as the parent's `fill` does, and `check` and
//!   `read` as its `check` does.
//! - `KESTRIKE_READER_SECONDS` is the reader's longest time in seconds, from 1 to 4,294,967,295, and
//!   `KESTRIKE_READER_WAIT_US` the longest wait of one GET in microseconds, from 1,000 to 30,000,000.
//!   Each is refused by its name where it is unset or no whole number of its range: neither has a
//!   default. The seconds count from the reader's first reading of the clock behind its first
//!   session's opening, and a GET and an opening wait no longer than what is left of them. The last
//!   GET or opening of a reader that ends at its time can so wait less than the floor of the wait's
//!   word, and counts once all the same. The end is one instant of the boot clock, that first
//!   reading and the seconds. What is left of it is read on that clock ahead of each GET and each
//!   opening and counts from the pump's reading there, and the reading behind an answer is held to
//!   it once more: an answer that reads behind the end is taken into no row and no count, and
//!   decides no end word but `time`.
//! - `KESTRIKE_OPEN_LINE_AHEAD`, where set, is the carried copy of the owner's open file as it
//!   stood ahead of a kill. `check` then prints `TENURE {...}` behind its `RESULT` line, in the
//!   same write: `ahead`, that file's tenure, `carried`, the tenure of `KESTRIKE_OPEN_LINE`, and
//!   `answered`, the tenure of the session that answered, each as `g.a`, or `null` where it did not
//!   read. A pair of a carried line is held to the owner's types for a tenure before it is printed
//!   as one: a generation of 0 or above 32 bits, and an epoch that is odd or above the greatest,
//!   read as no tenure and print `null`. The result's own rules hold the carried tenure to the
//!   session's; the line decides nothing.
//!
//! `fill` runs the parent's load and then reads back the key it filled last. Beside the load's own
//! lines it prints the count of datagrams of 8,400 bytes, a PUT's full payload, that one send took
//! whole, and the owner's source ports with the count of answers taken from each and the count of
//! datagrams from every other source. It passes on a whole fill, read back: the load ended as the
//! parent's passes, it filled a key, that key read back exact, and one such datagram or more left.
//! A load whose objects hold one whole fragment, 8,192 bytes or more, sends one in every PUT. A fill
//! that a stop ended ahead of its first PUT filled no key and read none back: its closing line says
//! so and ends in `status=fail`.
//!
//! `write` runs the same load with no wait behind its last pass and prints each pass at its end
//! with the time. It ends at one of three. The first is the end of its last pass: the count of its
//! passes is the word `KESTRIKE_EXERCISE_PASSES`, and with that word unset the load makes one pass,
//! so a writer that is to write across a kill names a count that outlasts it. The second is a stop
//! that was asked for, a `SIGTERM` under the parent's handler. The third is a PUT's error, at the
//! first PUT that is not confirmed published: one that its client did not see published. The owner
//! may hold such a PUT published all the same where its answer was lost, so no line calls it not
//! published. The closing line of a PUT's error names that PUT's key, generation and outcome and
//! two times of UTC by this host's clock, in microseconds: the end of the last turn of its last PUT
//! that was confirmed published, and its own reading behind the PUT that was not; the closing line
//! of the two other ends holds the first of those times. It passes, at each of the three, where one
//! PUT or more was confirmed published, with one error apart: a PUT that ended published with
//! another count of fragments supplied than its object has is a broken publication, which the
//! closing line names as one and which fails the writer, also behind a confirmed PUT. Both run
//! under the parent's handler of `SIGTERM`, which ends a load in order. `check` reads the keys at
//! the one owner and passes where it printed its result, as the parent's does. It runs under that
//! handler as well and reads no flag, so a `SIGTERM` ends nothing there.
//!
//! `read` opens its session as the others do and asks for the load's keys in turn, one GET at a
//! time, the next behind the end of the last, and sends no PUT. Behind a GET that ended with no
//! answer, an owner's turn-down among them, and where its client holds no session or routes none,
//! it asks its client for a new session and goes on with the next key. A session behind the first
//! that does not open costs at most the longest wait of one GET: it is ended where it is not active
//! by then. That bound is a reopening's: the first session's opening waits the parent's patience,
//! as every entry point's does. It writes two lines to standard output, each in one write behind a
//! line feed, as the `RESULT` line is written, each a word and one JSON object:
//!
//! ```text
//! READER BEGAN {"pid":P,"tenure":"g.a","first":ANSWER}
//! READER ENDED {"pid":P,"tenures":[{"tenure":"g.a","first":ANSWER,"last":ANSWER,"exact":N,"missed":N}],
//!     "no_answer":N,"no_session":N,"owner_heard":N,"owner_heard_last":TIME,"send_refused":N,
//!     "quiet":N,"quiet_last":{"count":N,"first":TIME,"last":TIME},"opened_last":TIME,
//!     "other_bytes":null,"wait_us":N,"ended":"every-key"}
//! ANSWER = {"key":N,"read":"exact","asked":TIME,"answered":TIME}
//! TIME = {"wall_us":N,"boot_us":N}
//! ```
//!
//! `READER BEGAN` is written at the first answer that is taken, an exact read or a miss, so a
//! reader that is not reading is known by the lack of that line. `READER ENDED`, on one line, holds
//! each tenure that answered, in the order of its first answer, with its first and last answer and
//! the counts of both kinds; the GETs that ended with no answer, an owner's turn-down among them;
//! the sessions that did not open; three counts of those GETs and sessions by what their client saw
//! of the owner, with one instant; the last run of quiet spans; the instant ahead of the last
//! opening that became active; `null`, or the key and the tenure of an answer of other bytes as
//! `{"key":N,"tenure":"g.a"}`; the longest wait of one GET as its word gave it; and the end. An
//! answer is `exact` or `miss`. A time is a pair of whole microseconds: the wall clock since the
//! epoch, read between two readings of the boot clock that lie less than a millisecond apart, and
//! the first of those; a reading that finds no such two ahead of the reader's end is given with its
//! second boot reading, which ends the reader at its time. `asked` is read ahead of the GET's
//! admission to its client, so ahead of its first send, and `answered` behind the return of its
//! fetch, so behind its answer and its retirement. A step of the wall clock between two answers so
//! stands in their pairs, and the reader judges none.
//!
//! Each GET under `no_answer` and each session under `no_session` has a span, from its admission to
//! its count, and the record says what its client saw of the owner in that span. `owner_heard`
//! counts those in whose span the socket took one datagram or more from the owner's address and
//! ports, whatever the client then did with it. `send_refused` counts those in whose span a send
//! was turned down, with an error of any kind. `quiet` counts those in whose span neither happened:
//! nothing came from the owner's ports and every send was taken. One span can count under both of
//! the first two, so the three do not add up to the two counts ahead of them, and `quiet` is the
//! one count that a run may read as the owner's silence. `owner_heard_last` is the reading of the
//! clocks at the end of the last span that `owner_heard` counts, and `null` where it counts none:
//! the instant bounds that span's datagram from above and does not date it. `quiet_last` is the
//! last unbroken run of quiet spans, `null` where `quiet` is 0: the count of its spans, and the
//! readings of the clocks ahead of the admission of its first span and of its last. A run is
//! broken by each span that is not quiet: an answer, exact or a miss, a span under `owner_heard` or
//! `send_refused`, and an opening that became active; the quiet span behind it starts a run anew.
//! `opened_last` is the reading ahead of the admission of the last opening of the reader's loop
//! that became active, and `null` where none did: such an opening stands in no count, so an owner
//! that completes a handshake and answers no GET behind it shows here alone. A session that the
//! route then turns down is one that became active, and counts under `no_session` as well. A
//! datagram of the owner's ports is any datagram from those sources, an answer to an earlier
//! request among them: behind an answered GET whose last receipt the socket did not take, the
//! owner sends that answer's tail again, and the span behind it takes those datagrams, so the first
//! GET behind an answered one can count under `owner_heard` by the tail of the earlier answer.
//! One bound holds the five counts, and each case below that ends a reader holds its record to it
//! (`bounded`, as in `a_former_owner_that_serves_again_counts_with_the_owner_heard`): `quiet` and
//! the greater of `owner_heard` and `send_refused` together are at most `no_answer` and
//! `no_session` together, and these at most `quiet`, `owner_heard` and `send_refused` together.
//!
//! A quiet span lasts the least of three: its wait; what is left of the reader's time; and its
//! client's own ladder of resends, behind which the client ends a GET as `Failed(OwnerUnavailable)`
//! and fails an opening. Under the client configuration of the exercise, the parent's, that ladder
//! is 693 milliseconds for a GET (`retry_us` and `attempts` of its fetch configuration) and 25 for
//! an opening (`bootstrap_retry_us` and `bootstrap_attempts`): the values are that configuration's
//! and no constant of the reader. A reader with a longer wait so counts one quiet session about
//! every 25 milliseconds at an owner that is gone, and the count of quiet spans times the wait is
//! no lower bound of the quiet time: the two instants of `quiet_last` give its length, up to the
//! length of its last span.
//!
//! Four ways could end a GET or a session with no answer while the owner serves. A first fragment
//! that is lost while a later one comes makes no reading: the owner sends the fragments behind an
//! answer's first only behind the client's receipt of the first, so the client's retry brings the
//! first again and the GET is answered late; a later fragment that is lost leaves a GET that took
//! bytes, which prints its line and counts under `owner_heard`. A send that the kernel turned
//! down, and a GET whose CANCEL no send took, count under `send_refused`. An opening that a later
//! one supersedes while its answer is on its way counts under `owner_heard` where a datagram of
//! that answer came inside its span. Where the owner sent nothing inside the span the session is
//! quiet, and what comes late is taken, and refused, in the span behind it: an owner that answers
//! more slowly than the longest wait of one GET reads as quiet for that span, so that wait is the
//! resolution of `quiet`. An owner that answers an opening at a tenure below the one the reader has
//! seen is counted under `no_session`, since the client routes no session there, and under
//! `owner_heard`: a former owner that serves behind its successor is heard, and is not quiet. While
//! the reader's own client turns a GET down for pressure, of its receive view or of its request
//! slots, nothing is counted and nothing is printed, no span opens and no run is broken: a gap
//! between the reader's lines is no reading of the owner.
//!
//! The reader ends by itself, `every-key`, once every key was answered, exact or as a miss, at one
//! tenure later than the first that answered, and passes there alone. It ends failed at
//! `other-bytes`, a complete read that is not the key's object; at `earlier-tenure-again`, an answer
//! of a tenure below the last that answered; at `other-shard`, an answer of a session on another
//! shard than that of the first session that answered, which is the reader's; and at `time`, once
//! its longest time has passed, an answer read behind it, exact, a miss or of other bytes, or a GET
//! is not retired at it. No signal ends it: it runs under the parent's handler and reads no flag.
//! `every-key` and its `status=pass` hold no exact read: a miss is an answer at every tenure, and a
//! run reads `exact` and `missed` of each tenure itself. A reader holds to one shard: a session
//! that a reconnect opens on the reader's own shard goes on, at its tenure or at a later one, and
//! the answer of a session on another shard is taken into no row.
//!
//! A GET that ends otherwise than complete or missing prints `read: key N at G.E: OUTCOME` to
//! standard error in one write, as an owner's turn-down under pressure does and a GET that its
//! client ended behind its first bytes (`Incomplete(...)`). A GET that its client ends with nothing
//! taken, at its wait (`Failed(TimedOut)`) or behind its last resend (`Failed(OwnerUnavailable)`),
//! prints none, one that drew a PARKED frame alone among them. The reader tells that GET by its
//! client's count of the GETs it ended so, `outcomes.timed_out` of its fetch report, and not by the
//! status, so an owner that answers with either status gets its line. Both count under `no_answer`.
//! The end `earlier-tenure-again` prints `read: key N at G.E: an earlier tenure behind a later
//! one`, and an answer that reads behind the reader's end prints `read: key N at G.E: its answer
//! came behind the reader's end: READ`, with `exact`, `other` or `miss` for how it read. A GET that
//! has no outcome, or whose CANCEL no send has taken, one turn of the pump behind the reader's end
//! is waited for no longer: the reader prints `read: key N at G.E: not retired at the reader's
//! end`, counts the GET under `no_answer`, and closes its session, whose `close` line says whether
//! the CANCELs went out. Nothing that comes behind that close is read.
//!
//! Each entry point's last line says what ended, that the socket is closed, and the socket's
//! counts: datagrams sent, full datagrams sent whole, answers taken, a count by source address and
//! port, and those by source port, datagrams from other sources by source, answers cut short, the
//! errors of a send and of a receive by kind, and the socket's receive room. The room is asked of
//! the kernel for a window of whole fragments for each request slot of the client's session caps,
//! and a kernel that gives less refuses the start. The line ends in `status=pass` or `status=fail`:
//! for `fill`, `write` and `read` the word is the case's own end, and for `check` it is the
//! result's `ok`, while the case passes where it printed its result.
//!
//! What the lines leave unsaid. A panic in one of the parent's helpers, as that of a read with no
//! outcome inside the patience, loses the last line and the counts, and in `check` the `RESULT`
//! line. `write`'s passing word does not tell an owner that is gone from a PUT that the owner
//! turned down: a run's reader holds the outcome's word of the closing line. `answers taken` counts
//! each datagram from the owner's address and ports, those that the client then drops among them. A
//! datagram that the kernel drops for want of receive room is counted nowhere. A datagram above a
//! narrower hop than the kernel knows of counts as sent whole and is lost on the path. A reader
//! whose first session does not open writes neither of its two lines. A start that is turned down
//! and a body that unwinds print no line with `status=`, and at a failed end the panic's text
//! stands behind the last line: a run reads the line that holds `status=`. Every plain case that
//! makes the transport needs a receive room of 134,400 bytes from the kernel. The engine's client
//! keeps one high-water of the tenure for a shard (`ShardRoutes` of
//! `crates/kestrike/src/net/client/route.rs`) and routes no session at a tenure below it, so over
//! an owner the end `earlier-tenure-again` is not expected, and a session at a tenure that the
//! route turns down is counted under `no_session`.
//!
//! What a run of the supervised owner's exercise through the observer does not show: "The remote
//! observer used the engine client over kernel UDP; the supervised lab owner served over its native
//! ENA and io2 path. This row shows restart service, permits cache misses after restart, and does not
//! show a hosted client reconnecting or a standby taking over."
//!
//! Beside that sentence: every datagram of the observer leaves from one source port, where a hosted
//! endpoint sends from eight, so the owner's receive is shown on one flow. The keys of `write` are
//! never read back, and the one record of its acknowledged PUTs is its own lines; `write_on` keeps
//! a record, which `read_back` reads. `check` gives `ok` where every key misses behind a warm or a
//! cold open. No code here holds that a restart happened, and the `TENURE` line decides nothing.
//! That the owner served over its native path rests on the run's
//! setup. The first hit's time runs over the kernel's path with no bring-up, and compares with no
//! time of the hosted client's row. The reader's times run over the kernel's path as well, from one
//! source port. The time from a signal to the first answer of the later tenure holds the opening of a
//! session and is no finer than the longest wait of one GET, which a GET in flight at the owner's
//! return can last.
//!
//! Across a change of owner three further entry points stand beside the four, and one that judges
//! over files: `write_on` writes on behind a PUT that is not published and keeps a record of each
//! PUT, `read_back` reads that record's acknowledged keys back from the next owner, `ask_on` asks
//! the former owner by the clock to the end of its time, and `judge_asked` names the answers of the
//! former owner that lie behind the next owner's first answer. Each is ignored by default and run
//! by hand as the four are. Their bodies, their words and their lines stand in the child module
//! `across`, whose text states them.

mod across;

use std::cell::Cell;
use std::io::ErrorKind;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::os::fd::AsRawFd as _;
use std::time::SystemTime;

use super::*;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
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
    /// Datagrams taken as the owner's answers, by the offset of their source port from the owner's
    /// base port: a count by source address and port, ahead of any check of the client's.
    taken: [u64; FLOWS as usize],
    /// Datagrams from the first [`NAMED`] other sources, each by its source, and `beyond`, those of
    /// every further one.
    others: Vec<(SocketAddr, u64)>,
    beyond: u64,
    /// Answers longer than the lease they were handed in.
    cut: u64,
    /// The errors of a send and of a receive, each by its kind. A receive that found no datagram is
    /// none. A datagram that the client hands over for another peer than the owner counts as a send
    /// error of the kind `InvalidInput` with no number: the fault is the client's side, and no send
    /// is tried for it.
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

    /// The two counts that a reader judges a span by: the datagrams taken from the owner's address
    /// and ports, and the sends that were turned down, of every kind.
    fn marks(&self) -> (u64, u64) {
        let refused = self.send_faults.iter().map(|(_, count)| count);
        (self.taken.iter().sum(), refused.sum())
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
    /// Whether a send is turned down ahead of the kernel, as a full send buffer turns one down,
    /// which no send on the loopback is. The cases alone set it, through their share of it: no
    /// entry point, argument or variable of the environment reaches it. A send that it turns down
    /// counts under the send errors as the kernel's would.
    blocked: Rc<Cell<bool>>,
    counts: Counts,
}

impl Observer {
    /// The bytes of receive room that a socket asks of the kernel: a window of whole fragments for
    /// each request slot of the client's session caps.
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
            blocked: Rc::default(),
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
                Counts::count(
                    &mut self.counts.send_faults,
                    (ErrorKind::InvalidInput, None),
                );
                return stopped(DatagramError::Failed { code: None });
            }
            self.whole.clear();
            self.whole.extend_from_slice(datagram.header);
            for piece in &datagram.payload {
                self.whole.extend_from_slice(piece.bytes());
            }
            let sent = match self.blocked.get() {
                true => Err(ErrorKind::WouldBlock.into()),
                false => self.socket.send_to(&self.whole, self.owner.0),
            };
            match sent {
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
/// and port above 0, a bare address among them, that names no one host (the wildcard, the broadcast
/// address or a multicast address), or whose port has no [`FLOWS`] - 1 ports above it.
fn station(word: &dyn Fn(&str) -> Option<String>, name: &str) -> Result<SocketAddrV4, String> {
    let text = word(name).ok_or_else(|| format!("{name} is not set"))?;
    let station = text.parse::<SocketAddrV4>().ok();
    let station = (station.filter(|station| station.port() != 0))
        .ok_or_else(|| format!("{name}={text} is no IPv4 address and port, as 10.0.0.5:9000"))?;
    let host = station.ip();
    if host.is_unspecified() || host.is_broadcast() || host.is_multicast() {
        return Err(format!("{name}={text} names no unicast address"));
    }
    let above = station.port().checked_add(FLOWS as u16 - 1);
    above
        .map(|_| station)
        .ok_or_else(|| format!("{name}={text} has no {} ports above its port", FLOWS - 1))
}

/// The transport of an entry point: bound to the station of `KESTRIKE_OBSERVER`, toward the owner at
/// the station of `KESTRIKE_PEER`.
///
/// # Errors
///
/// The refusal's line, by a word's name ([`station`]), by both names for two words of one station,
/// or with the own station for a socket that was refused. No datagram has left.
fn started(word: &dyn Fn(&str) -> Option<String>) -> Result<Observer, String> {
    let own = station(word, "KESTRIKE_OBSERVER")?;
    let owner = station(word, "KESTRIKE_PEER")?;
    if own == owner {
        return Err(format!(
            "KESTRIKE_OBSERVER and KESTRIKE_PEER both name {own}"
        ));
    }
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

    fn served(&mut self, n: usize, bytes: &[u8]) {
        self.pump.served(n, bytes);
    }

    fn cut(&mut self) {
        self.pump.cut();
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
    over_heap_of(SESSION_SLOTS, body)
}

/// The request slots of a session as the fixture's client asks for them: the slots of the release
/// board that every client case borrows.
const SESSION_SLOTS: u32 = 4;

/// [`over_heap`] for a client whose request table holds `places` requests: a release board of that
/// many slots and, above the fixture's own count of them, a receive view that backs a window of
/// boxes for each place beside the fixture's reserve. At the fixture's count and below, the memory
/// is that of every other client case.
fn over_heap_of<T>(places: u32, body: impl for<'m> FnOnce(Memory<'m>) -> T) -> T {
    let view = match places.checked_sub(SESSION_SLOTS + 1) {
        None => pool(),
        Some(_) => {
            let boxes = places * client_config(0).fetch.window;
            crate::net::packet::test_pool(boxes + 8, 8).expect("a receive view")
        }
    };
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(places.max(SESSION_SLOTS), &mut budget).unwrap();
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
/// passes on a whole fill, read back: the load ended as the parent's passes, it filled a key, that
/// key read back exact, and one full datagram or more was sent. A load that a stop ended ahead of
/// its first PUT filled no key: the closing words say so, and the fill fails. `signal` names the
/// stop that was asked for, read behind the load's end as the parent reads it.
fn filled<'m>(
    who: Who,
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, waits): (&Load, (u64, u64)),
    (asked, signal): (impl Fn() -> bool, impl Fn() -> &'static str),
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
    let mut words = load_words(&ended, signal());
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
        let read = super::read(&mut client, pump, &at, n, waits.0);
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
    // A fill passes on a whole fill, read back: a key filled, its read back exact, and one full
    // datagram or more sent.
    let passed = ended.is_ok() && exact == Some(true) && full > 0;
    match exact {
        Some(true) => {}
        Some(false) => words.push_str("; the key it filled last did not read back exact"),
        None if ended.is_ok() => words.push_str("; no key was filled, and none was read back"),
        None => {}
    }
    if last.is_some() && full == 0 {
        words.push_str("; no full datagram left: no object of the load holds a whole fragment");
    }
    let ended = format!("{words}; the session is closed");
    Run {
        transport,
        ended,
        passed,
    }
}

/// The body of `write` over `transport`: the parent's load with no wait behind its last pass, each
/// pass told at its end with the time, to the load's end, with the closing words and the verdict of
/// [`write_end`]: they hold this host's clock behind the load and the end of the last turn of the
/// last PUT that was confirmed published.
fn written<'m>(
    who: Who,
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, wait_us): (&Load, u64),
    (asked, signal): (impl Fn() -> bool, impl Fn() -> &'static str),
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
    // second reading on, the PUT ahead of the reading ended published at its client, in the pump's
    // last turn.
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
    let ended = loaded_shown(&mut client, &mut pump, load, (wait_us, 0), read, told);
    let (words, passed) = write_end(&ended, signal(), (published.get(), SystemTime::now()));
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let ended = format!("{words}; the session is closed");
    Run {
        transport,
        ended,
        passed,
    }
}

/// The closing words of a writer whose load ended as `ended`, and whether it passes. `signal` names
/// the stop that was asked for, `last` is the end of the last turn of the last PUT that the client
/// saw published, and `behind` this host's clock behind the load. An error of the load is told by
/// what it shows ([`Unpublished`]). A PUT that the client did not see published is one that was not
/// confirmed published: the owner may hold it published where its answer was lost, so no word calls
/// it not published. A PUT that ended published with other fragments than its object's is a broken
/// publication. The writer passes where one PUT or more was confirmed published and the load's
/// error, where it has one, shows no broken publication.
fn write_end(
    ended: &Result<Ended, (Unpublished, String)>,
    signal: &str,
    (last, behind): (Option<SystemTime>, SystemTime),
) -> (String, bool) {
    let confirmed = last.map_or_else(|| "none".to_owned(), utc_micros);
    let confirmed = format!("its last confirmed published PUT ended at {confirmed}");
    let words = match ended {
        Err((shows, line)) => {
            let put = match shows {
                Unpublished::Unconfirmed => "PUT that was not confirmed published",
                Unpublished::Broken => "PUT whose publication is broken",
            };
            let (line, behind) = (
                line.strip_prefix("fill: ").unwrap_or(line),
                utc_micros(behind),
            );
            format!(
                "write: ended at its first {put}: {line}; {confirmed}; the {put} ended at {behind}"
            )
        }
        Ok(ended) => {
            let words = load_words(&Ok(*ended), signal).replacen("fill:", "write:", 1);
            format!("{words}; {confirmed}")
        }
    };
    let broken = matches!(ended, Err((Unpublished::Broken, _)));
    (words, last.is_some() && !broken)
}

/// The body of `check` over `transport`: the parent's check of `load` at the one owner, with the
/// carried open line `line`. Gives the run, what the check found and the tenure of the session that
/// answered. A line that is no accepted open asks for no session and sends nothing. The run's status
/// is the result's `ok`, from that one value; the case's own pass is the parent's rule.
fn checked_over<'m>(
    who: Who,
    (view, releases, _): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, wait_us): (&Load, u64),
    line: Option<&OpenLine>,
    say: &mut dyn FnMut(String),
) -> (Run, Checked, Option<(u64, u32)>) {
    let open = match accepted(line) {
        Ok(open) => open,
        Err(found) => {
            let ended = "check: the carried open line decided, and no session was asked for";
            let ended = ended.to_owned();
            let passed = found.ok;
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
            let found = Checked::failed(Some(open.0.open()), "session", None);
            let passed = found.ok;
            let run = Run {
                transport,
                ended,
                passed,
            };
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
    let passed = found.ok;
    let run = Run {
        transport,
        ended,
        passed,
    };
    (run, found, answered)
}

/// The object of the `TENURE` line: the tenure of the open line carried from ahead of a kill, that
/// of the serving owner's carried open line, and that of the session that answered, each as `g.a`,
/// or `null` for a line that reads as no accepted open, for a carried pair that the owner's types
/// take as no tenure, and for a session that did not open.
fn tenures(
    ahead: Option<&OpenLine>,
    carried: Option<&OpenLine>,
    answered: Option<(u64, u32)>,
) -> Value {
    let of = |line: Option<&OpenLine>| match line {
        Some(OpenLine::Accepted(_, (g, a))) => {
            let tenure = ShardGeneration::new(*g).zip(ActivatedEpoch::new(*a));
            tenure.map(|(g, a)| (g.get(), a.get()))
        }
        _ => None,
    };
    let text = |tenure: Option<(u64, u32)>| tenure.map(|(g, a)| format!("{g}.{a}"));
    json!({ "ahead": text(of(ahead)), "carried": text(of(carried)), "answered": text(answered) })
}

/// The open lines a check is given, by the words that name their files, whose paths `file` gives:
/// that of `KESTRIKE_OPEN_LINE`, the serving owner's, and that of `KESTRIKE_OPEN_LINE_AHEAD`, from
/// ahead of a kill. `None` for a word that is unset, and `Some(None)` for a file that holds no line.
fn open_lines(file: &dyn Fn(&str) -> Option<std::path::PathBuf>) -> [Option<Option<OpenLine>>; 2] {
    let words = ["KESTRIKE_OPEN_LINE", "KESTRIKE_OPEN_LINE_AHEAD"];
    words.map(|word| file(word).map(|path| open_line_at(&path)))
}

/// The bytes `check` writes to standard output in one write: the parent's `RESULT` line of `found`
/// and, where an open line from ahead of a kill was named, the `TENURE` line behind it.
fn check_lines(
    found: &Checked,
    [carried, ahead]: &[Option<Option<OpenLine>>; 2],
    answered: Option<(u64, u32)>,
) -> Vec<u8> {
    let mut lines = Vec::new();
    printed(&mut lines, found).expect("a write to memory");
    if let Some(ahead) = ahead {
        let carried = carried.as_ref().and_then(Option::as_ref);
        let tenures = tenures(ahead.as_ref(), carried, answered);
        lines.extend(format!("\nTENURE {tenures}\n").into_bytes());
    }
    lines
}

/// One reading of this host's clocks, as a reader's line gives a time: the wall clock in
/// microseconds since the epoch, and the boot clock in microseconds.
type Pair = (u64, u64);

/// An answer to one GET of the reader's: the key's number, whether it read exact or was a miss, and
/// the readings ahead of the GET's admission and behind the return of its fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Answer {
    key: u8,
    exact: bool,
    ahead: Pair,
    behind: Pair,
}

/// A reading of the clocks as the object of a reader's line.
fn time(&(wall, boot): &Pair) -> String {
    format!(r#"{{"wall_us":{wall},"boot_us":{boot}}}"#)
}

impl Answer {
    /// The answer as the object of a reader's line.
    fn told(&self) -> String {
        let read = if self.exact { "exact" } else { "miss" };
        let (key, asked, answered) = (self.key, time(&self.ahead), time(&self.behind));
        format!(r#"{{"key":{key},"read":"{read}","asked":{asked},"answered":{answered}}}"#)
    }
}

/// What the sessions of one tenure answered: its first and its last answer, the counts of both
/// kinds, and the keys it answered.
struct Tenured {
    at: (u64, u32),
    ends: [Answer; 2],
    counts: [u64; 2],
    keys: Vec<u8>,
}

/// What a reader saw: each tenure that answered, in the order of its first answer, the GETs that
/// ended with no answer, an owner's turn-down among them, the sessions that did not open, and the
/// key and the tenure of an answer that held other bytes than the key's. Each of those GETs and
/// sessions has its span, from its admission to its count, and the span tells what its client saw
/// of the owner in it: `owner_heard` counts those in whose span the socket took a datagram from the
/// owner's address and ports, with the reading of the clocks at the end of the last such span,
/// `send_refused` those in whose span a send was turned down, and `quiet` those in whose span
/// neither happened. One span can count under both of the first two, and `quiet` alone says that
/// nothing came while every send was taken. `stretch` is the last unbroken run of quiet spans:
/// their count, and the readings ahead of the admission of its first and of its last. `broken`
/// says that a span which is not quiet stands behind that run, so that the next quiet span starts
/// a run of its own. `opened` is the reading ahead of the admission of the last opening of the
/// reader's loop that became active. `span` holds, of the span that stands open, the reading ahead
/// of its admission and the socket's two counts at its start.
#[derive(Default)]
struct Seen {
    tenures: Vec<Tenured>,
    no_answer: u64,
    no_session: u64,
    owner_heard: (u64, Option<Pair>),
    send_refused: u64,
    quiet: u64,
    stretch: Option<(u64, [Pair; 2])>,
    broken: bool,
    opened: Option<Pair>,
    other: Option<(u8, (u64, u32))>,
    span: (Pair, (u64, u64)),
}

impl Seen {
    /// Takes `answer` of a session at the tenure `at`, of a load of `keys` keys, and gives the end it
    /// brings: `earlier-tenure-again` for a tenure below the last that answered, which the record
    /// does not take, and `every-key` once every key was answered at one tenure later than the first
    /// that answered.
    fn took(&mut self, at: (u64, u32), answer: Answer, keys: u32) -> Option<&'static str> {
        match self.tenures.last_mut().filter(|last| at <= last.at) {
            Some(last) if at < last.at => return Some("earlier-tenure-again"),
            Some(last) => last.ends[1] = answer,
            None => self.tenures.push(Tenured {
                at,
                ends: [answer; 2],
                counts: [0; 2],
                keys: Vec::new(),
            }),
        }
        let later = self.tenures.len() > 1;
        let last = self.tenures.last_mut().expect("the tenure of this answer");
        last.counts[usize::from(!answer.exact)] += 1;
        if !last.keys.contains(&answer.key) {
            last.keys.push(answer.key);
        }
        (later && last.keys.len() == keys as usize).then_some("every-key")
    }

    /// Starts the span of a GET or of an opening at its admission: `ahead` is the reading of the
    /// clocks ahead of it, and `counts` the socket's there.
    fn admits(&mut self, ahead: Pair, counts: &Counts) {
        self.span = (ahead, counts.marks());
    }

    /// Judges the span that ends here, at the reading `at` of the clocks, with a GET or a session
    /// that had no answer, by the socket's `counts`: it counts under `owner_heard` where a datagram
    /// of the owner's ports came in the span, with `at` as the end of the last such span, under
    /// `send_refused` where a send was turned down in it, and under `quiet` where neither happened.
    /// A quiet span goes on the run of quiet spans that stands unbroken, or starts one; every other
    /// span breaks the run. What stands behind the span starts at these counts, so that a second
    /// count with no admission between the two is judged from the first on.
    fn unanswered(&mut self, counts: &Counts, at: Pair) {
        let ((ahead, marks), (taken, refused)) = (self.span, counts.marks());
        let (heard, unsent) = (taken > marks.0, refused > marks.1);
        if heard {
            self.owner_heard = (self.owner_heard.0 + 1, Some(at));
        }
        self.send_refused += u64::from(unsent);
        self.span.1 = (taken, refused);
        if heard || unsent {
            self.broken = true;
            return;
        }
        self.quiet += 1;
        self.stretch = match self.stretch.filter(|_| !self.broken) {
            Some((count, [first, _])) => Some((count + 1, [first, ahead])),
            None => Some((1, [ahead; 2])),
        };
        self.broken = false;
    }

    /// The `READER ENDED` line of the process `pid` whose longest wait of one GET was `wait_us`, at
    /// the end `ended`.
    fn told(&self, pid: u32, wait_us: u64, ended: &str) -> String {
        let tenure = |tenure: &Tenured| {
            let ((g, a), [first, last]) = (tenure.at, tenure.ends.map(|answer| answer.told()));
            let [exact, missed] = tenure.counts;
            let ends = format!(r#""first":{first},"last":{last}"#);
            format!(r#"{{"tenure":"{g}.{a}",{ends},"exact":{exact},"missed":{missed}}}"#)
        };
        let tenures: Vec<_> = self.tenures.iter().map(tenure).collect();
        let other = self.other.map_or_else(
            || "null".to_owned(),
            |(key, (g, a))| format!(r#"{{"key":{key},"tenure":"{g}.{a}"}}"#),
        );
        let (tenures, none) = (tenures.join(","), (self.no_answer, self.no_session));
        let (heard, last) = self.owner_heard;
        let last = last.as_ref().map_or_else(|| "null".to_owned(), time);
        let stretch = self.stretch.map_or_else(
            || "null".to_owned(),
            |(count, [first, last])| {
                let (first, last) = (time(&first), time(&last));
                format!(r#"{{"count":{count},"first":{first},"last":{last}}}"#)
            },
        );
        let opened = self.opened.as_ref().map_or_else(|| "null".to_owned(), time);
        let counts = format!(
            r#""no_answer":{},"no_session":{},"owner_heard":{heard},"owner_heard_last":{last},"send_refused":{},"quiet":{},"quiet_last":{stretch},"opened_last":{opened}"#,
            none.0, none.1, self.send_refused, self.quiet
        );
        let ends = format!(r#""wait_us":{wait_us},"ended":"{ended}""#);
        format!(
            r#"READER ENDED {{"pid":{pid},"tenures":[{tenures}],{counts},"other_bytes":{other},{ends}}}"#
        )
    }
}

/// The reader's two bounds, each a whole number that its word holds ([`bounds_of`]): its longest time
/// in microseconds, from the seconds of `KESTRIKE_READER_SECONDS`, and the longest wait of one GET,
/// the microseconds of `KESTRIKE_READER_WAIT_US`.
///
/// # Errors
///
/// As [`bounds_of`].
fn bounds(word: &dyn Fn(&str) -> Option<String>) -> Result<(u64, u64), String> {
    let names = ["KESTRIKE_READER_SECONDS", "KESTRIKE_READER_WAIT_US"];
    bounds_of(word, names, 1_000)
}

/// Two bounds of a run, each a whole number that its word holds: its longest time in microseconds,
/// from the seconds of the word `seconds`, 1 to 4,294,967,295, and the longest wait of one request,
/// the microseconds of the word `wait`, from `least_us` to [`WAIT_US`].
///
/// # Errors
///
/// The refusal's line, by the word's name, for a word that is unset or is no such number.
fn bounds_of(
    word: &dyn Fn(&str) -> Option<String>,
    [seconds, wait]: [&str; 2],
    least_us: u64,
) -> Result<(u64, u64), String> {
    let number = |name: &str, (least, most): (u64, u64)| {
        let text = word(name).ok_or_else(|| format!("{name} is not set"))?;
        let number = text
            .parse()
            .ok()
            .filter(|number| (least..=most).contains(number));
        number.ok_or_else(|| format!("{name}={text} is no whole number from {least} to {most}"))
    };
    let life_us = number(seconds, (1, u64::from(u32::MAX)))? * 1_000_000;
    Ok((life_us, number(wait, (least_us, WAIT_US))?))
}

/// One reading of this host's clocks ([`paired`]), for a reader whose end on the boot clock is
/// `until`.
fn clocks(until: u64) -> Pair {
    paired(until, &mut |clock| {
        let mut read = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes one `timespec` at `read`, a live local of that type.
        let failed = unsafe { libc::clock_gettime(clock, &raw mut read) };
        assert_eq!(failed, 0, "the host reads its clock");
        read.tv_sec as u64 * 1_000_000 + read.tv_nsec as u64 / 1_000
    })
}

/// One reading of the clocks that `micros` reads, each in microseconds: the wall clock, read between
/// two readings of the boot clock that lie less than a millisecond apart, and the first of those
/// two. A reading whose second boot reading stands at `until` or later is given as it is, with that
/// second one: a reader whose time has passed waits for no pair, and reads that it has passed.
fn paired(until: u64, micros: &mut dyn FnMut(libc::clockid_t) -> u64) -> Pair {
    loop {
        let (boot, wall) = (micros(libc::CLOCK_BOOTTIME), micros(libc::CLOCK_REALTIME));
        let again = micros(libc::CLOCK_BOOTTIME);
        if again - boot < 1_000 {
            return (wall, boot);
        }
        if again >= until {
            return (wall, again);
        }
    }
}

/// One step of GET `id` of `client`, with no turn of a pump: takes the bytes that the GET hands over
/// onto `bytes`, in their order, and gives the GET's outcome once it has one and is retired. It keeps
/// no lease of a fragment behind the copy of its bytes.
fn fetched<'m>(
    client: &mut Client<'m, Observer>,
    id: RequestId,
    bytes: &mut Vec<u8>,
) -> Option<Outcome> {
    while let Some(fragment) = client.take(id) {
        assert_eq!(fragment.offset(), bytes.len() as u64, "in order");
        bytes.extend_from_slice(fragment.bytes());
    }
    client.outcome(id).filter(|_| client.retire(id))
}

/// Turns `pump` until GET `id` of `client` has its outcome and is retired ([`fetched`]), and gives
/// that outcome with the bytes the GET handed over, in their order; or `None` where either has not
/// come once the pump's clock reads past `by_us`. It is not the standing `fetch`, which turns its
/// pump until the retirement clears: a reader closes at an end that its caller gives.
fn fetched_by<'m>(
    client: &mut Client<'m, Observer>,
    id: RequestId,
    pump: &mut impl Pump<'m, Observer>,
    by_us: u64,
) -> Option<(Outcome, Vec<u8>)> {
    let mut bytes = Vec::new();
    loop {
        pump.turn(client);
        match fetched(client, id, &mut bytes) {
            Some(outcome) => return Some((outcome, bytes)),
            None if pump.now_us() > by_us => return None,
            None => {}
        }
    }
}

/// The body of `read` over `transport`, as the process `pid`: one session as the other bodies open
/// it, then the keys of `load` in turn, one GET at a time with a wait of `wait_us`, each the
/// client's own `get` under [`fetched_by`], and no PUT. `now` is given the reader's end and is read
/// ahead of each GET's admission and behind the return of its fetch. Behind a GET that ended with
/// no answer, and where the client holds no session or routes none, it asks the client for a new
/// session, which counts as not opened where it is not active inside `wait_us`, and goes on with
/// the next key. The reader's end is one instant of the boot clock of `now`: its first reading,
/// behind the first session's opening, and `life_us`. What is left of it is read ahead of each GET
/// and each opening and counts from the pump's reading there: neither waits longer, and a GET that
/// has no outcome or is not retired one turn of the pump behind it counts as one with no answer and
/// ends the reader. An answer, a miss and a complete read of other bytes among them, whose reading
/// of `now` stands behind the end is not taken, and neither is an answer of a session on another
/// shard than that of the first session that answered. Each GET and each session that is counted
/// with no answer is judged over its span ([`Seen::unanswered`]), at a reading of `now` that the
/// loop takes with no turn of the pump between it and the count: the one behind the GET's fetch,
/// the one ahead of a GET that the route refuses, and for an opening that did not open the next one
/// ahead. An opening that became active leaves the reading ahead of it as the last such, and it and
/// each answer break a run of quiet spans. `say` gets one line for each GET that took bytes and is
/// not complete or that ended otherwise than complete, missing or by its client's own wait, one for
/// the answer of an earlier tenure, one for an answer of another shard, one for an answer behind
/// the end, one for a GET that is not retired at the end, and the `close` line of the session's
/// report. `tell` gets the `READER BEGAN` line at the first answer and the `READER ENDED` line at
/// the end, which is one of five: `every-key` ([`Seen::took`]), the one that passes; `other-bytes`,
/// at a complete read inside the end that is not the key's object; `earlier-tenure-again`;
/// `other-shard`; and `time`, once none of `life_us` is left, an answer came behind the end, or a
/// GET is not retired at it.
fn read_over<'m>(
    (who, pid): (Who, u32),
    (view, releases, _): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, life_us, wait_us): (&Load, u64, u64),
    now: &dyn Fn(u64) -> Pair,
    (say, tell): (&mut dyn FnMut(String), &mut dyn FnMut(String)),
) -> Run {
    let mut client = match carried_client(who, view, releases, Box::default(), transport, pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("read: {}", unopened(cause)));
            let passed = false;
            return Run {
                transport,
                ended,
                passed,
            };
        }
    };
    let (mut seen, mut serves, mut turn) = (Seen::default(), true, 0);
    // The shard of the first session that answered, which is the reader's.
    let mut shard = None;
    // Whether the opening that the loop came round behind did not open.
    let mut unopened = false;
    // The reader's one end, on the boot clock of `now`: its start, which waits for no pair of
    // readings, and its life. The span that stands open at the start begins there.
    let start = now(0);
    let until = start.1.saturating_add(life_us);
    seen.admits(start, &client.transport().counts);
    let end = loop {
        let ahead = now(until);
        if std::mem::take(&mut unopened) {
            // A session that did not open is counted at the first reading behind its wait, with
            // no turn of the pump between the two.
            seen.no_session += 1;
            seen.unanswered(&client.transport().counts, ahead);
        }
        let left = until.saturating_sub(ahead.1);
        if left == 0 {
            break "time";
        }
        // What is left of the reader's time counts on the pump's clock from its reading here.
        let (n, wait, from) = ((load.first + turn) as u8, wait_us.min(left), pump.now_us());
        let session = client.observe().active.filter(|_| serves);
        let got = session.ok_or(GetRefused::NoSession).and_then(|active| {
            let tenure = (active.tenure.generation.get(), active.tenure.epoch.get());
            let got = client.get(key(n), 0, BODY_CAP as u32, from, wait);
            got.map(|id| ((tenure, active.shard), id))
        });
        let ((tenure, of), id) = match got {
            Ok(got) => {
                seen.admits(ahead, &client.transport().counts);
                got
            }
            Err(refused @ (GetRefused::NoSession | GetRefused::Unrouted)) => {
                if refused == GetRefused::Unrouted {
                    // A session at a tenure that the client's route turns down counts as not
                    // opened, over the span that stands open: no turn of the pump lies between
                    // the reading ahead and this count.
                    seen.no_session += 1;
                    seen.unanswered(&client.transport().counts, ahead);
                }
                seen.admits(ahead, &client.transport().counts);
                client.session(from);
                while client.state() == SessionState::Opening && pump.now_us() - from < wait {
                    pump.turn(&mut client);
                }
                client.abandon_opening();
                serves = client.state() == SessionState::Active;
                unopened = !serves;
                if serves {
                    // An opening that became active stands in no count: its instant is kept, and
                    // it breaks a run of quiet spans.
                    (seen.opened, seen.broken) = (Some(ahead), true);
                }
                continue;
            }
            Err(_) => {
                pump.turn(&mut client);
                continue;
            }
        };
        let waited = client.fetch_report().outcomes.timed_out;
        let at = format!("{}.{}", tenure.0, tenure.1);
        let by = from.saturating_add(left);
        let fetched = fetched_by(&mut client, id, pump, by);
        let behind = now(until);
        let Some((outcome, bytes)) = fetched else {
            // The GET has no outcome, or its CANCEL is not sent, at the reader's end: the close
            // below ends it, and nothing that comes behind the close is read.
            say(format!(
                "read: key {n} at {at}: not retired at the reader's end"
            ));
            seen.no_answer += 1;
            seen.unanswered(&client.transport().counts, behind);
            break "time";
        };
        turn = (turn + 1) % load.keys;
        // An answer whose reading stands behind the reader's end is taken into no row and decides
        // no end but the reader's time. Its line says how it read.
        let whole = outcome == Outcome::Complete;
        let exact = whole && bytes == object(n, load.generation, load.bytes);
        let answered = whole || outcome == Outcome::Missing;
        if answered && behind.1 > until {
            let read = match (whole, exact) {
                (_, true) => "exact",
                (true, false) => "other",
                (false, false) => "miss",
            };
            say(format!(
                "read: key {n} at {at}: its answer came behind the reader's end: {read}"
            ));
            break "time";
        }
        // An answer of a session on another shard than the reader's is taken into no row.
        if answered {
            let own: Shard = *shard.get_or_insert(of);
            if own != of {
                let (of, own) = (of.get(), own.get());
                say(format!(
                    "read: key {n} at {at}: an answer of shard {of}, and the reader's shard is {own}"
                ));
                break "other-shard";
            }
        }
        let exact = match outcome {
            Outcome::Complete if exact => true,
            Outcome::Complete => {
                seen.other = Some((n, tenure));
                break "other-bytes";
            }
            Outcome::Missing => false,
            outcome => {
                // A GET that took no bytes and that its client ended itself prints no line.
                if !bytes.is_empty() || client.fetch_report().outcomes.timed_out == waited {
                    say(format!("read: key {n} at {at}: {outcome:?}"));
                }
                (seen.no_answer, serves) = (seen.no_answer + 1, false);
                seen.unanswered(&client.transport().counts, behind);
                continue;
            }
        };
        // An answer, exact or a miss, breaks a run of quiet spans.
        seen.broken = true;
        let answer = Answer {
            key: n,
            exact,
            ahead,
            behind,
        };
        if seen.tenures.is_empty() {
            let first = answer.told();
            tell(format!(
                r#"READER BEGAN {{"pid":{pid},"tenure":"{at}","first":{first}}}"#
            ));
        }
        if let Some(end) = seen.took(tenure, answer, load.keys) {
            if end == "earlier-tenure-again" {
                say(format!(
                    "read: key {n} at {at}: an earlier tenure behind a later one"
                ));
            }
            break end;
        }
    };
    tell(seen.told(pid, wait_us, end));
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let (ended, passed) = (
        format!("read: ended {end}; the session is closed"),
        end == "every-key",
    );
    Run {
        transport,
        ended,
        passed,
    }
}

/// Writes `line` to standard error in one write.
fn said(line: String) {
    let wrote = std::io::stderr().write_all(format!("{line}\n").as_bytes());
    wrote.expect("standard error takes the line");
}

/// Writes the last line of `run` in one write and fails the case where the run did not pass.
fn ended(run: Run) {
    let (line, passed) = run.closed();
    said(line);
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
            let (waits, stop) = ((WAIT_US, SETTLE_US), (Serving::requested, Serving::asked));
            let say = &mut |line| eprintln!("{line}");
            let pump = &mut Wall::new();
            filled(who, memory, transport, pump, (&load, waits), stop, say)
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// Keeps writing the keys of the parent's text to the owner at `KESTRIKE_PEER` through a kernel UDP
/// socket, to its first PUT that is not confirmed published (the module's text states the words and
/// the lines).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn write() {
    let (load, who) = (stated(), carried(client_index()));
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("write: {load:?}");
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let stop = (Serving::requested, Serving::asked);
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
    let lines = open_lines(&|word| std::env::var_os(word).map(std::path::PathBuf::from));
    let line = (lines[0].as_ref()).expect("set KESTRIKE_OPEN_LINE; see the module docs");
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("check: {load:?}");
    let mut pump = Wall {
        start: begun,
        corpus: Corpus::new(),
    };
    // The handler stands across the check as across the parent's, which reads no flag.
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let say = &mut |line| eprintln!("{line}");
            let load = (&load, WAIT_US);
            checked_over(who, memory, transport, &mut pump, load, line.as_ref(), say)
        })
    });
    let (run, found, answered) = ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound));
    // One write holds the result's line and the tenures'.
    let lines = check_lines(&found, &lines, answered);
    let mut out = std::io::stdout();
    (out.write_all(&lines).and_then(|()| out.flush()))
        .expect("standard output takes the RESULT line");
    eprintln!("{}", run.closed().0);
}

/// Asks the owner at `KESTRIKE_PEER` for the keys of the parent's text in turn through a kernel UDP
/// socket, one GET at a time, across a kill of its serving child, and writes no key (the module's
/// text states the words, the two lines and what ends it).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, the KESTRIKE_EXERCISE_* values and the two KESTRIKE_READER_* bounds of the module's text"]
fn read() {
    let words = read_load(&word).and_then(|load| Ok((load, bounds(&word)?)));
    let (load, (life_us, wait_us)) = words.unwrap_or_else(|refused| turned_down(refused));
    let who = (carried(client_index()), std::process::id());
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("read: {load:?}");
    // Each of the reader's two lines leaves in one write, behind a line feed as the `RESULT` line.
    let tell = &mut |line: String| {
        let mut out = std::io::stdout();
        (out.write_all(format!("\n{line}\n").as_bytes())
            .and_then(|()| out.flush()))
        .expect("standard output takes the reader's line");
    };
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let say = &mut said;
            let (bounds, pump) = ((&load, life_us, wait_us), &mut Wall::new());
            read_over(who, memory, transport, pump, bounds, &clocks, (say, tell))
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// Writes the keys of the parent's text on to the owner at `KESTRIKE_PEER` through a kernel UDP
/// socket, behind each PUT that is not published as behind one that is, to the end of its seconds,
/// and keeps a record of each PUT (the text of the module `across` states the words and the lines).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the serving owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, the KESTRIKE_EXERCISE_* values and the KESTRIKE_WRITER_* words of the text of the module across"]
fn write_on() {
    across::write_on();
}

/// Reads the acknowledged keys of a writer's record back from the owner at `KESTRIKE_PEER` through
/// a kernel UDP socket and prints the `ACKED` and the `RESULT` line (the text of the module
/// `across` states the words and the lines).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the next owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, its open file named by KESTRIKE_OPEN_LINE, a writer's record named by KESTRIKE_WRITER_RECORD and the KESTRIKE_EXERCISE_* values of the text of the module across"]
fn read_back() {
    across::read_back();
}

/// Asks the owner at `KESTRIKE_PEER` through a kernel UDP socket, by the clock and to the end of
/// its seconds, for a filled key, for a PUT of a key of its own and for the late key (the text of
/// the module `across` states the words and the line).
#[test]
#[ignore = "needs a real owner: the client host's data address and base port named by KESTRIKE_OBSERVER, the former owner's by KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, the KESTRIKE_EXERCISE_* values, the KESTRIKE_ASKER_* words and KESTRIKE_LATE_KEY of the text of the module across"]
fn ask_on() {
    across::ask_on();
}

/// Names the answers of an asker's line that lie behind the next owner's first answer, over files
/// and with no owner (the text of the module `across` states the words and the line).
#[test]
#[ignore = "needs the lines of a run: an asker's line in the file named by KESTRIKE_ASKED_LINE, the next owner's first answer in the file named by KESTRIKE_FIRST_ANSWER and the clock error of KESTRIKE_CLOCK_ERROR_US, as the text of the module across states them"]
fn judge_asked() {
    across::judge_asked();
}

/// The microseconds one turn of a case's pump moves its clock.
const STEP_US: u64 = 1_000;
/// The turns of a case's pump behind which its body is taken as one that does not end.
const TURNS: u64 = 1 << 22;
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

/// A made owner's side of the loopback, which holds nothing of the transport under test: sockets at
/// its base port and at the seven ports above it, which the case's two owners share. It takes the
/// datagrams of its base port, those of the client's station as its peer `peer`, and each datagram it
/// sends leaves from the next of the eight ports in turn, so the answers of a session reach the
/// client from every one of them.
struct Eight {
    client: SocketAddrV4,
    peer: PeerId,
    next: usize,
    room: Vec<u8>,
    drawn: u64,
    held: Rc<Held>,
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
            let Ok((len, source)) = self.held.ports[0].recv_from(&mut self.room) else {
                break;
            };
            self.drawn += 1;
            (self.held.drawn).set(self.held.drawn.get() + 1);
            (self.held.full).set(self.held.full.get() + u64::from(len == FULL));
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
            // A datagram that a case has the owners' side skip is dropped, and so is each one behind
            // the count that a case lets that side send.
            let skipped = self.held.skip.get();
            self.held.skip.set(skipped.saturating_sub(1));
            let capped = (self.held.cap.get()).is_some_and(|cap| self.held.sent.get() >= cap);
            if skipped > 0 || capped {
                continue;
            }
            let mut whole = datagram.header.to_vec();
            for piece in &datagram.payload {
                whole.extend_from_slice(piece.bytes());
            }
            let from = &self.held.ports[self.next % FLOWS as usize];
            let sent = from.send_to(&whole, self.client);
            sent.expect("the loopback takes the datagram");
            self.next += 1;
            (self.held.sent).set(self.held.sent.get() + 1);
        }
        Ok(batch.len())
    }
}

/// The pump of a case: each turn polls the client and then, unless `deaf` is set or the owner is slow
/// ([`Held`]), ticks the disk of
/// the made owner that serves and polls that owner, the second once [`Held`] says so, and moves the
/// clock by [`STEP_US`]. The clock stands while a datagram that one side sent is not yet drawn by the
/// other, so that no case's outcome rests on how soon the loopback hands a datagram over: a turn that
/// finds one on its way is the same instant once more. Under a deaf owner the turn draws the
/// datagrams of the base port and drops them, so that the port holds none when an owner hears again,
/// and holds no clock; under a slow one the datagrams wait at the port, and the clock is held as
/// little; a datagram that has not come behind `1 << 20` turns fails the case with the
/// four counts. Each turn's end leaves this host's clock and the pump's own in [`Held`]. A body
/// that turns the pump [`TURNS`] times is taken as one that does not end, and fails its case.
struct Looped<'o, 's, 'a, 'r> {
    owners: &'o mut [Owner<'s, 'a, 'r, TestPlatform, SimDisk, Eight>],
    controls: &'o [SimControl],
    deaf: &'o Cell<bool>,
    held: Rc<Held>,
    turn: u64,
    /// The turns in a row that found a datagram on its way.
    stood: u32,
}

impl<'m> Pump<'m, Observer> for Looped<'_, '_, '_, '_> {
    fn now_us(&self) -> u64 {
        self.turn * STEP_US
    }

    fn turn(&mut self, client: &mut Client<'m, Observer>) {
        let (now, held) = (self.now_us(), &self.held);
        client.poll(now);
        // An owner whose side has sent the count that a case set is slow: it is not polled, and
        // what the client sends waits at its port.
        let slow = (held.slow.get()).is_some_and(|from| held.sent.get() >= from);
        if self.deaf.get() {
            while held.ports[0].recv_from(&mut [0]).is_ok() {
                held.drawn.set(held.drawn.get() + 1);
            }
        } else if !slow {
            let serves = usize::from(held.later.get());
            self.controls[serves].tick(64);
            self.owners[serves].poll(now);
        }
        let socket = client.transport();
        let there = (socket.counts.sent, held.drawn.get());
        let back = (held.sent.get(), socket.rx_drawn());
        let met = there.0 == there.1 && back.0 == back.1;
        self.stood = u32::from(!met && !self.deaf.get() && !slow) * (self.stood + 1);
        let lost = "a datagram did not come: sent and drawn, to the owners and back";
        assert!(self.stood < 1 << 20, "{lost}: {there:?} {back:?}");
        self.turn += u64::from(self.stood == 0);
        assert!(self.turn < TURNS, "the case's body did not end: {now}");
        held.turned.set(Some(SystemTime::now()));
        held.at.set(self.turn * STEP_US);
    }

    fn idle(&mut self, quiet_us: u64) {
        self.turn += quiet_us.div_ceil(STEP_US);
    }
}

/// What a case shares with the made owners' sides and with its pump: the sockets of the owners'
/// eight ports, whether the second owner serves in the place of the first, this host's clock and the
/// pump's at the end of the pump's last turn, and the sides' counts of datagrams drawn, of datagrams
/// sent, and of datagrams drawn at [`FULL`] bytes, each as one datagram; and the case's share of
/// the transport's word under which the socket takes no send. Where a case sets them: the count of
/// datagrams sent behind which the owners' side sends none; the count of its next datagrams that
/// the owners' side drops; the count of datagrams sent from which on the owner that serves is slow,
/// polled by no turn; and a second descriptor of the observer's socket, through which a case has
/// the kernel turn its sends down.
#[derive(Default)]
struct Held {
    ports: Vec<UdpSocket>,
    later: Cell<bool>,
    cap: Cell<Option<u64>>,
    skip: Cell<u64>,
    slow: Cell<Option<u64>>,
    near: Option<UdpSocket>,
    turned: Cell<Option<SystemTime>>,
    at: Cell<u64>,
    drawn: Cell<u64>,
    sent: Cell<u64>,
    full: Cell<u64>,
    blocked: Rc<Cell<bool>>,
}

/// Runs `body` against two made owners on the loopback, as the client at `peer` of each owner's two
/// peers, of which the second alone holds the PUT grant. Each owner is the engine's, over a heap
/// volume of its own, both announce one shard, and the second's tenure is two above the first's in
/// a run of the thread's sessions that the fixture starts anew and holds: 1.2 and 1.4 in each call,
/// whatever the thread drew ahead of it. Behind the call the thread's run goes on above every
/// session drawn.
/// The second's volume holds key 9 with one byte of metadata, which a GET that takes none ends at.
/// The first owner serves until [`Held`] says the second does, and their sides send from the same
/// eight source ports ([`Eight`]). The body gets that peer's principal and key, a client's memory,
/// the observer's transport, the pump that turns the client and the owner that serves, and what it
/// shares with both ([`Held`]).
fn made<T>(
    peer: usize,
    deaf: &Cell<bool>,
    body: impl for<'m> FnOnce(Who, Memory<'m>, Observer, &mut Looped<'_, '_, '_, '_>, &Held) -> T,
) -> T {
    made_of(peer, deaf, None, body)
}

/// [`made`], whose two owners announce one shard, or with the second owner on the shard `other.0`:
/// at the first owner's own tenure where `other.1` is set, and else two above it.
fn made_of<T>(
    peer: usize,
    deaf: &Cell<bool>,
    other: Option<(Shard, bool)>,
    body: impl for<'m> FnOnce(Who, Memory<'m>, Observer, &mut Looped<'_, '_, '_, '_>, &Held) -> T,
) -> T {
    // The owners' sessions are the first of a run that starts anew here. The guard stands to behind
    // the body's return, and its drop sets the thread's run above every session drawn.
    let _sessions = crate::storage::restart_sessions();
    let storages =
        [(); 2].map(|()| heap_storage_with_metadata_on(SIM_PAYLOAD, BODY_CAP, PUT_METADATA));
    let buffers = [(); 2].map(|()| arena_on(TestPlatform::heap(4096), 16, 8));
    let receives = [pool(), pool()];
    let (ports, near) = (row(FLOWS as u16), row(1).remove(0));
    let (client, owner_at) = (at(&near), at(&ports[0]));
    ports[0].set_nonblocking(true).unwrap();
    let held = Rc::new(Held {
        ports,
        near: Some(near.try_clone().unwrap()),
        ..Held::default()
    });
    let (mut owners, mut controls) = (Vec::new(), Vec::new());
    for ((storage, buffers), receive) in storages.iter().zip(&buffers).zip(&receives) {
        let mut device = match other.filter(|_| !owners.is_empty()) {
            Some((shard, same)) => {
                // The first owner drew its session from the thread's run, which the restart gives
                // the second once more on its own shard.
                let _again = same.then(crate::storage::restart_sessions);
                Device::announcing(storage, buffers, None, shard)
            }
            None => Device::new(storage, buffers),
        };
        if !owners.is_empty() {
            publish(storage, &mut device, &key(9), 1, &object(9, 7, 64));
        }
        let Device { volume, control } = device;
        let cache = storage.issue_cache().unwrap();
        let registration = cache.register().unwrap();
        let bundle = Bundle {
            cache,
            registration,
            volume,
        };
        let eight = Eight {
            client,
            peer: PeerId(peer as u16),
            next: 0,
            room: vec![0; 1 << 16],
            drawn: 0,
            held: Rc::clone(&held),
        };
        let keys = Keys {
            principals: &PRINCIPALS,
            entries: &entries(),
            epoch: EPOCH,
            put: &PRINCIPALS[1..],
        };
        let budget = &mut EngineBudget::new(1 << 26);
        let started = Owner::start(MEASURED_OWNER, bundle, keys, eight, receive, budget);
        owners.push(started.map_err(|refused| refused.error).unwrap());
        controls.push(control);
    }
    let served = [0, 1].map(|owner| {
        let tenure = owners[owner].tenure();
        (tenure.shard(), tenure.get())
    });
    let above = 2 * u64::from(other.is_none_or(|(_, same)| !same));
    let tenures = (served[0].1 + above, served[1].1);
    assert_eq!(tenures.0, tenures.1, "the second owner's tenure");
    let shards = served[0].0 == served[1].0;
    assert_eq!(shards, other.is_none(), "the two owners' shards");
    let mut pump = Looped {
        owners: &mut owners,
        controls: &controls,
        deaf,
        held: Rc::clone(&held),
        turn: 0,
        stood: 0,
    };
    let mut transport = Observer::over(near, owner_at, PEER).unwrap();
    transport.blocked = Rc::clone(&held.blocked);
    let entry = entries()[peer];
    let who = (entry.principal, entry.key.try_into().unwrap());
    over_heap(|memory| body(who, memory, transport, &mut pump, &held))
}

/// The made owners' tenures on a thread that drew a session ahead of them, as a case that ran
/// ahead on its thread leaves it: 1.2 and 1.4 with both owners on one shard, and 1.2 twice where
/// the second owner announces another shard at the first's own tenure. A fixture that took its
/// owners' sessions from where the thread's run stood would make them at 1.4 and 1.6, and would
/// fail its own hold on the second owner's tenure where that owner starts the run once more. The
/// thread's run goes on above every session drawn: the draw behind both calls lies above the one
/// ahead of them and above the owners' 1.4.
#[test]
fn the_made_owners_tenures_start_the_thread_s_run_anew() {
    let told =
        |session: &crate::storage::Session| (session.generation().get(), session.epoch().get());
    let ahead = told(&crate::storage::next_session());
    let same = Some((Shard::new(70).expect("a shard"), true));
    for (other, second) in [(None, (1, 4)), (same, (1, 2))] {
        let tenures = made_of(1, &Cell::new(false), other, |_, _, _, pump, _| {
            [0, 1].map(|owner| told(pump.owners[owner].tenure()))
        });
        assert_eq!(tenures, [(1, 2), second], "the owners under {other:?}");
    }
    let behind = told(&crate::storage::next_session());
    assert!(behind > ahead.max((1, 4)), "the draw behind: {behind:?}");
}

/// OWNER'S-SOURCES. Four datagrams reach the socket, in this order: from the owner's base port, from
/// the seventh port above it, from the eighth above it, and from the base port of another address.
/// The first two are handed to the client as the owner's, whole, and counted under their ports. The
/// other two are handed to no slot and counted each under its source, and all four count as drawn. A
/// transport that took an answer by its address alone would hand the third in, and one that took the
/// base port alone would not hand the second. The printed whence names the owner's address, each
/// port with its answers, and each other source. An answer of 20,000 bytes, longer than a lease, is
/// handed in as cut short and counted so: a transport that read each answer as whole would count
/// none. A datagram of 65,536 bytes, which no UDP send takes, fails its send by the kernel's error,
/// which the counts keep by its number, and counts as no datagram sent; so does one for another peer
/// than the owner, which no send is tried for. The socket reports the path-MTU mode that forbids
/// fragments, which a transport that never set it would not.
#[test]
fn an_answer_is_taken_from_the_owner_s_eight_ports_and_every_other_source_is_counted() {
    let (owners, near) = (row(FLOWS as u16 + 1), row(1).remove(0));
    let (own, base) = (at(&near), at(&owners[0]));
    let other = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 2), base.port())).unwrap();
    let mut transport = Observer::over(near, base, PEER).unwrap();
    let (mut mode, mut len): (libc::c_int, _) = (0, size_of::<libc::c_int>() as libc::socklen_t);
    let (fd, room) = (transport.socket.as_raw_fd(), (&raw mut mode).cast());
    // SAFETY: the socket is open, and the call writes at most `len` bytes at `mode`, a `c_int`.
    let read = unsafe {
        libc::getsockopt(
            fd,
            libc::IPPROTO_IP,
            libc::IP_MTU_DISCOVER,
            room,
            &raw mut len,
        )
    };
    assert_eq!((read, mode), (0, libc::IP_PMTUDISC_DO), "the path-MTU mode");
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
    let (port, last) = (base.port(), base.port() + seventh as u16);
    let whence = format!(
        "answers taken: 2 from 127.0.0.1 by source port: {port}=1,{last}=1; datagrams from other \
         sources: 2, by source: {eighth}=1,127.0.0.2:{port}=1"
    );
    assert_eq!(transport.counts.sources(base), whence, "the printed whence");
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
    let (other, unsent) = (PeerId(1), Err(DatagramError::Failed { code: None }));
    assert_eq!(
        transport.send(&[Outgoing {
            peer: other,
            ..refused
        }]),
        unsent
    );
    let large = std::io::Error::from_raw_os_error(libc::EMSGSIZE).kind();
    let faults = vec![((large, code), 1), ((ErrorKind::InvalidInput, None), 1)];
    let kept = (&transport.counts.send_faults, transport.counts.sent);
    assert_eq!(kept, (&faults, 0));
    let number = libc::EMSGSIZE;
    let printed = format!("send errors: {large:?}/{number}=1,InvalidInput=1;");
    assert!(transport.counts.line(base).contains(&printed), "{printed}");
}

/// The stop request of a case that asks for none, with the signal's name the closing words would use.
fn never() -> (impl Fn() -> bool, impl Fn() -> &'static str) {
    (|| false, || "SIGTERM")
}

/// A fill by its words, as the owner's second peer. Two keys in two passes of objects of five whole
/// fragments: four or more datagrams of its PUTs are full ones, 8,400 bytes, and the made owner drew
/// each as one datagram of that length, where a send that laid the header and the payload into two
/// datagrams would give the owner none. Behind the load's wait the fill reads back the last key at
/// the last pass's generation, exact, through answers from each of the owner's eight source ports,
/// which a receive room shorter than a datagram would cut; a fill that read the first key or the
/// first pass's generation would name another line. It passes with its closing line. The same fill
/// against an owner that goes deaf at the reading behind the last pass gets no answer to that read,
/// says so and fails: a fill that did not hold its read-back would pass. One key in one pass, half a
/// fragment long, is a form the words take: it reads back exact, no full datagram leaves, and the
/// fill says so and fails, since a pass there would show nothing of a full payload.
#[test]
fn a_full_payload_leaves_in_one_datagram_and_a_body_of_many_fragments_reads_back_exact() {
    let fill = |keys: &'static str, bytes: &'static str, deaf_at: Option<u32>| {
        let words = [
            ("KEYS", keys),
            ("PASSES", keys),
            ("FIRST_KEY", "5"),
            ("BYTES", bytes),
            ("GENERATION", "7"),
        ];
        let word = |name: &str| {
            let named = name.strip_prefix("KESTRIKE_EXERCISE_");
            let held = words.iter().find(|(word, _)| named == Some(*word));
            held.map(|(_, value)| (*value).to_owned())
        };
        let load = Load::of(&word).expect("the words of a load");
        let deaf = Cell::new(false);
        made(1, &deaf, |who, memory, transport, pump, held| {
            let (mut lines, readings) = (Vec::new(), Cell::new(0));
            let asked = || {
                deaf.set(deaf.get() || Some(readings.replace(readings.get() + 1)) == deaf_at);
                false
            };
            let waits = (&load, (SIM_WAIT_US, SIM_SETTLE_US));
            let say = &mut |line| lines.push(line);
            let stop = (asked, || "SIGTERM");
            let run = filled(who, memory, transport, pump, waits, stop, say);
            let (counts, whole) = (run.transport.counts.clone(), held.full.get());
            lines.push(run.closed().0);
            (lines, counts, whole)
        })
    };
    let last_key = "fill: key 6 at generation 8 read back: Exact";
    let (lines, counts, whole) = fill("2", "40960", None);
    assert!(counts.full >= 4, "full datagrams sent: {}", counts.full);
    assert_eq!(whole, counts.full, "each reached the owner as one");
    let from_each = counts.taken.iter().all(|taken| *taken > 0);
    assert!(from_each, "answers by source port: {:?}", counts.taken);
    assert_eq!(lines[..2], ["fill: passes published whole: 2", last_key]);
    let opens = "fill: every pass published; the session is closed; the socket is closed; ";
    let last = &lines[5];
    assert!(
        last.starts_with(opens) && last.ends_with("; status=pass"),
        "{last}"
    );
    // The load's fifth reading is its first behind the last of its four PUTs.
    let (lines, ..) = fill("2", "40960", Some(4));
    let unanswered = "fill: key 6 at generation 8 read back: Other(\"Failed(OwnerUnavailable)\")";
    let opens = "fill: every pass published; the key it filled last did not read back exact; the \
                 session is closed; the socket is closed; ";
    let fails = lines[5].starts_with(opens) && lines[5].ends_with("; status=fail");
    assert!(lines[1] == unanswered && fails, "{lines:?}");
    let (lines, counts, _) = fill("1", "4096", None);
    let read_back = "fill: key 5 at generation 7 read back: Exact";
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
/// a fill that opened none, and neither that line nor any other holds the key, in hexadecimal, as a
/// list of numbers or as a list of hexadecimal bytes. A line that printed the carried pair would hold
/// it.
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
            for held in ["a5a5", "A5A5", "165, 165", "a5, a5", "A5, A5"] {
                let holds = lines.iter().any(|line| line.contains(held));
                assert!(!holds, "no line holds {held}: {lines:?}");
            }
        },
    );
}

/// The owner's first peer holds no PUT grant. Its writer ends at its first PUT, and its closing line
/// names that PUT's key and generation and the status the owner turned it down with, says that no PUT
/// was confirmed published, and fails. A line that gave the outcome's class alone would hold no
/// status word.
#[test]
fn a_principal_with_no_put_grant_is_turned_down_with_its_status_word() {
    made(0, &Cell::new(false), |who, memory, transport, pump, _| {
        let load = (&load_of(2, 2), SIM_WAIT_US);
        let run = written(who, memory, transport, pump, load, never(), &mut |_| ());
        let (line, passed) = run.closed();
        let opens = "write: ended at its first PUT that was not confirmed published: key 2 \
                     generation 7: Failed(PermissionDenied); its last confirmed published PUT \
                     ended at none; the PUT that was not confirmed published ended at ";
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
/// of its own would take, a port of 0, a pair of addresses, an IPv6 station, a name and no text. An
/// address that is no one host's, the wildcard, the broadcast address and a multicast address, is
/// refused by its word's name as well: a start that bound the wildcard would hear every address of
/// the host. A
/// start reads the observer's own word ahead of the owner's and binds nothing where either is refused.
/// Two words of one station are refused by both names, and a port with no seven ports above it by
/// its word's name: an owner answers from eight ports in a row. Two stations of one port go on to
/// the bind, which a port that a socket of the case holds at the observer's loopback address turns
/// down with the kernel's word for a port in use: the case rests on no address that this host
/// lacks and on no port that it may not bind.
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
    for refused in ["0.0.0.0:7000", "255.255.255.255:7000", "224.0.0.1:7000"] {
        let line = format!("KESTRIKE_PEER={refused} names no unicast address");
        assert_eq!(read(Some(refused)), Err(line));
    }
    let only =
        |set: &'static str| move |name: &str| (name == set).then(|| "127.0.0.1:9".to_owned());
    let refusal = |set| started(&only(set)).err();
    let unset = |name: &str| Some(format!("{name} is not set"));
    assert_eq!(refusal("KESTRIKE_PEER"), unset("KESTRIKE_OBSERVER"));
    assert_eq!(refusal("KESTRIKE_OBSERVER"), unset("KESTRIKE_PEER"));
    let both = "KESTRIKE_OBSERVER and KESTRIKE_PEER both name 127.0.0.1:9".to_owned();
    assert_eq!(
        started(&|_| Some("127.0.0.1:9".to_owned())).err(),
        Some(both)
    );
    let high = "KESTRIKE_PEER=10.0.0.5:65529 has no 7 ports above its port".to_owned();
    assert_eq!(read(Some("10.0.0.5:65529")), Err(high));
    assert!(read(Some("10.0.0.5:65528")).is_ok());
    // One port at two addresses is two stations: the start goes on to its bind, which the port turns
    // down, since a socket of this case holds it at the observer's address.
    let held = row(1).remove(0);
    let own = at(&held);
    let peer = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 2), own.port());
    let stations = |name: &str| match name {
        "KESTRIKE_PEER" => Some(peer.to_string()),
        _ => Some(own.to_string()),
    };
    let in_use = std::io::Error::from_raw_os_error(libc::EADDRINUSE);
    let refused = format!("KESTRIKE_OBSERVER={own}: the bind of {own}: {in_use}");
    assert_eq!(started(&stations).err(), Some(refused));
}

/// The text behind `ahead` in `line`, up to the next `;`.
fn behind<'l>(line: &'l str, ahead: &str) -> &'l str {
    let rest = line.split_once(ahead).map_or("", |(_, rest)| rest);
    rest.split(';').next().unwrap_or_default()
}

/// A writer of three passes over two keys, against an owner that hears nothing from the load's fourth
/// reading on. Three PUTs are confirmed published and the fourth, key 3 of the second pass, is not:
/// the writer tells the first pass alone, ends at that PUT with its key, generation and outcome, and
/// passes. Its two times are dates of UTC in microseconds; a line in whole seconds has another form.
/// The time of the last confirmed PUT stands at or behind the end of the pump's turn in which that
/// PUT returned, which the fixture keeps, and at or ahead of the clock at the load's next reading;
/// the time of the PUT that was not confirmed stands behind that reading, and at or behind the end
/// of the pump's last turn, in which that PUT ended, as the fixture keeps it behind the writer's
/// return. A writer that stamped ahead of its turn, one that kept its first confirmed PUT's time,
/// and one that read the end ahead of the last turn of the PUT that fails each break that order.
/// The conversion is held to four instants worked with the calendar by hand: the epoch's first,
/// the two sides of a leap day, a last second of a year, and the microseconds beside each.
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
    made(1, &deaf, |who, memory, transport, pump, held| {
        let load = Load {
            passes: 3,
            ..load_of(2, 2)
        };
        let (readings, fourth, mut lines) = (Cell::new(0), Cell::new(None), Vec::new());
        let asked = || {
            deaf.set(readings.replace(readings.get() + 1) == 3);
            if deaf.get() {
                fourth.set(Some((held.turned.get(), SystemTime::now())));
            }
            false
        };
        let stop = (asked, || "SIGTERM");
        let say = &mut |line| lines.push(line);
        let run = written(
            who,
            memory,
            transport,
            pump,
            (&load, SIM_WAIT_US),
            stop,
            say,
        );
        let (line, passed) = run.closed();
        let opens = "write: ended at its first PUT that was not confirmed published: key 3 \
                     generation 8: Unknown; its last confirmed published PUT ended at ";
        assert!(passed && line.starts_with(opens), "{line}");
        let told = "write: pass 0 at generation 7 published whole, its last PUT ended at ";
        assert!(
            lines[0].starts_with(told) && lines[1].starts_with("close "),
            "{lines:?}"
        );
        let ended = behind(&line, "the PUT that was not confirmed published ended at ");
        let published = behind(&line, "its last confirmed published PUT ended at ");
        for time in [ended, published, &lines[0][told.len()..]] {
            let form: String = time
                .chars()
                .map(|c| if c.is_ascii_digit() { 'd' } else { c })
                .collect();
            assert_eq!(form, "dddd-dd-ddTdd:dd:dd.ddddddZ", "{time}");
        }
        let (turned, read) = fourth.get().expect("the load's fourth reading");
        let (turned, read) = (utc_micros(turned.expect("a turn")), utc_micros(read));
        let order = [turned.as_str(), published, read.as_str()];
        assert!(order.is_sorted(), "the published PUT's time: {order:?}");
        assert!(read.as_str() < ended, "the end's time: {read} and {ended}");
        // The end's time is read behind the load, so behind the pump's last turn, in which the PUT
        // that was not confirmed ended.
        let turned = utc_micros(held.turned.get().expect("the pump's last turn"));
        assert!(turned.as_str() <= ended, "{turned} and {ended}");
    });
}

/// A check behind a fill, at the one owner, under three sets of carried lines. Under the line of the
/// owner's own tenure it reads both keys exact, gives the parent's result and the passing word, and
/// with no line named from ahead of a kill it writes no `TENURE` line. Under the same line and a
/// load whose second key was never filled it fails `check:miss` behind a first hit: it read the
/// first key exact and then the second, where a check that read no key, or the first alone, would
/// give `ok`. Under a line that is turned down it asks for no session and sends no datagram: a
/// check that opened one would send. Under the two files that the words name, the serving owner's
/// line at a later tenure and the line from ahead of a kill, it fails `check:open-line`, and its
/// bytes hold each tenure in its own member: one that read the two files in each other's places,
/// or that gave the carried tenure as the one that answered, would write other bytes. Its last
/// line there ends in the failing word, which a status that did not follow the result's `ok` would
/// not. A carried pair is printed as a tenure where the owner's types take it as one, and as none
/// otherwise: a line that printed each pair as it read would name a generation of 0 or an odd
/// epoch as a tenure.
#[test]
fn the_check_gives_the_parent_s_result_and_each_tenure_in_its_own_member() {
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "observer-check", 0o700);
    let (warm, ahead) = (
        line_of("opened warm", (1, 4)),
        line_of("opened fresh", (1, 0)),
    );
    std::fs::write(dir.join("KESTRIKE_OPEN_LINE"), warm).unwrap();
    std::fs::write(dir.join("KESTRIKE_OPEN_LINE_AHEAD"), ahead).unwrap();
    let later = open_lines(&|word| Some(dir.join(word)));
    std::fs::remove_dir_all(&dir).unwrap();
    // A carried pair that is no tenure of the owner's types is printed as none: a generation of 0
    // or of 33 bits, and an odd epoch.
    let pair = |tenure| OpenLine::Accepted(Opened::Warm, tenure);
    for none in [(0, 2), (1 << 32, 2), (1, 3)] {
        let told = tenures(Some(&pair(none)), Some(&pair((1, 4))), Some((1, 2)));
        let held = json!({ "ahead": null, "carried": "1.4", "answered": "1.2" });
        assert_eq!(told, held, "{none:?}");
    }
    let own = [Some(Some(OpenLine::Accepted(Opened::Fresh, (1, 2)))), None];
    let refused = [
        Some(Some(OpenLine::Refused("fenced".to_owned()))),
        Some(None),
    ];
    let bytes = |open: &str, reason: &str, tenures: &str| {
        format!(
            "\nRESULT {{\"first_hit_ms\":null,\"format_version\":null,\"ok\":false,\"open\":\
             \"{open}\",\"reason_code\":\"{reason}\",\"refill_s\":null}}\n\nTENURE {tenures}\n"
        )
    };
    let unread = bytes(
        "refused",
        "fenced",
        r#"{"ahead":null,"answered":null,"carried":null}"#,
    );
    let each = r#"{"ahead":"1.0","answered":"1.2","carried":"1.4"}"#;
    // Each row: the carried lines, the first key of the check's two, the tenure of the session that
    // answered, the result's reason with whether it is `ok` and holds a first hit, and the bytes
    // with a `TENURE` line.
    let rows = [
        (&own, 0, Some((1, 2)), ("opened fresh", true, true), None),
        (&own, 1, Some((1, 2)), ("check:miss", false, true), None),
        (&refused, 0, None, ("fenced", false, false), Some(unread)),
        (
            &later,
            0,
            Some((1, 2)),
            ("check:open-line", false, false),
            Some(bytes("warm", "check:open-line", each)),
        ),
    ];
    let deaf = Cell::new(false);
    made(
        1,
        &deaf,
        |who, (view, releases, sources), transport, pump, _| {
            let load = load_of(0, 2);
            let waits = (&load, (SIM_WAIT_US, 0));
            let memory = (view, releases, sources);
            let filled = filled(who, memory, transport, pump, waits, never(), &mut |_| ());
            assert!(filled.passed, "{}", filled.ended);
            let mut last = Some(filled);
            for (lines, first, session, (reason, ok, hit), told) in rows {
                let socket = last.take().expect("the run ahead").transport;
                let sent = socket.counts.sent;
                let line = lines[0].as_ref().and_then(Option::as_ref);
                let load = Load { first, ..load };
                let (memory, load) = ((view, releases, Box::default()), (&load, SIM_WAIT_US));
                let found = checked_over(who, memory, socket, pump, load, line, &mut |_| ());
                let (run, found, answered) = found;
                let read = (found.ok, found.first_hit_us.is_some());
                assert_eq!((found.reason_code.as_str(), read), (reason, (ok, hit)));
                assert_eq!(answered, session, "the tenure of the session that answered");
                let left = run.transport.counts.sent > sent;
                assert_eq!(left, session.is_some(), "a datagram left: {reason}");
                assert_eq!(
                    run.passed, found.ok,
                    "the status follows the result: {reason}"
                );
                let written = String::from_utf8(check_lines(&found, lines, answered)).unwrap();
                match told {
                    Some(told) => assert_eq!(written, told),
                    None => assert!(!written.contains("TENURE"), "{written}"),
                }
                last = Some(run);
            }
            let (line, _) = last.expect("the last run").closed();
            let opens = "check: the session is closed; the socket is closed; counts: ";
            assert!(
                line.starts_with(opens) && line.ends_with("; status=fail"),
                "{line}"
            );
        },
    );
}

/// A reader's case against the made owners, by the index of the reading of its clocks at which each
/// thing happens, where a thing at [`NEVER`] does not: the reading at which the owner that serves
/// goes deaf, and the one at which an owner hears again; whether that owner is the second, of the
/// later tenure, and then the generation its keys 0 and 1 were filled at, if they were; the first
/// key, the count of keys and the generation that the reader holds its reads to, where the first
/// owner holds the keys 0 and 1 at 7; and the reading from which the wall clock stands half a
/// second earlier.
type Scene = ((u64, u64), Option<Option<u64>>, (u32, u32, u64), u64);
const NEVER: u64 = u64::MAX;

/// Runs the reader's body as process 77 under `scene`, with a longest time of a second and a wait of
/// 50,000 microseconds for one GET. The reading `i` of its clocks gives the wall clock
/// `9_000_000 + i` and the boot clock `1_000 * i`, and a second more behind the reading 40, so that
/// the reader's time ends there and cuts no wait short ahead of it. Gives each line the body said or
/// told, in their order, the last line, and the made owners' count of datagrams drawn as it stood at
/// each reading.
fn reader(scene: Scene) -> (Vec<String>, String, Vec<u64>) {
    reader_of(scene, None)
}

/// [`reader`] against the owners of [`made_of`] under `other`.
fn reader_of(
    ((silent, heard), later, read, back): Scene,
    other: Option<(Shard, bool)>,
) -> (Vec<String>, String, Vec<u64>) {
    let deaf = Cell::new(false);
    made_of(1, &deaf, other, |who, memory, socket, pump, held| {
        let (load, (view, releases, sources)) = (load_of(0, 2), memory);
        let (waits, quiet) = ((&load, (SIM_WAIT_US, 0)), &mut |_| ());
        held.later.set(true);
        let socket = match later {
            Some(Some(generation)) => over_heap(|spare| {
                let later = (&Load { generation, ..load }, waits.1);
                filled(who, spare, socket, pump, later, never(), quiet).transport
            }),
            _ => socket,
        };
        held.later.set(false);
        let memory = (view, releases, sources);
        let fill = filled(who, memory, socket, pump, waits, never(), quiet);
        assert!(fill.passed, "{}", fill.ended);
        let (readings, drawn) = (Cell::new(0), RefCell::new(Vec::new()));
        let told = RefCell::new(Vec::<String>::new());
        let now = |_: u64| {
            let reading = readings.replace(readings.get() + 1);
            deaf.set((silent..heard).contains(&reading));
            held.later.set(later.is_some() && reading >= heard);
            drawn.borrow_mut().push(held.drawn.get());
            let back = if reading >= back { 500_000 } else { 0 };
            let ended = if reading > 40 { 1_000_000 } else { 0 };
            (9_000_000 + reading - back, 1_000 * reading + ended)
        };
        let (generation, load) = (read.2, load_of(read.0, read.1));
        let read = (&Load { generation, ..load }, 1_000_000, 50_000);
        let memory = (view, releases, Box::default());
        let keep = |line: String| told.borrow_mut().push(line);
        let lines: (&mut dyn FnMut(String), &mut dyn FnMut(String)) = (&mut &keep, &mut &keep);
        let run = read_over((who, 77), memory, fill.transport, pump, read, &now, lines);
        let told = told.into_inner();
        bounded(&told);
        (told, run.closed().0, drawn.into_inner())
    })
}

/// The closing record among `told`, held to what its counts keep in every run: the GETs and the
/// sessions with no answer are no fewer than the quiet ones and the greater of those with the
/// owner heard and those with a send turned down, since a span counts under `quiet` or under one
/// of the two others or under both of these; they are no more than the three together; and the
/// instant of the last span with the owner heard is `null` where no span is one, and there alone.
fn bounded(told: &[String]) -> Value {
    let closing = told
        .iter()
        .find_map(|line| line.strip_prefix("READER ENDED "));
    let closing = closing.expect("the closing record");
    let record: Value = serde_json::from_str(closing).expect("one JSON object");
    let count = |name: &str| record[name].as_u64().expect("a count");
    let none = count("no_answer") + count("no_session");
    let (heard, refused, quiet) = (count("owner_heard"), count("send_refused"), count("quiet"));
    let holds = quiet + heard.max(refused) <= none && none <= quiet + heard + refused;
    assert!(holds, "the counts of the spans: {closing}");
    let undated = record["owner_heard_last"].is_null();
    assert_eq!(undated, heard == 0, "the last span heard: {closing}");
    record
}

/// The reading `i` of a case's clocks in the form of the reader's lines, written apart from the
/// reader: the wall clock `9_000_000 + i`, and the boot clock `1_000 * i` with a second more behind
/// the reading 40.
fn instant(i: u64) -> String {
    let boot = 1_000 * i + if i > 40 { 1_000_000 } else { 0 };
    format!("{{\"wall_us\":{},\"boot_us\":{boot}}}", 9_000_000 + i)
}

/// The members of a closing record that count its GETs and its sessions with no answer, in the form
/// of the reader's lines, written apart from the reader: `none` of each kind, of which `heard.0`
/// had a datagram of the owner's ports in their span, the last of those spans ending at the
/// instant `heard.1`, and `refused` had a send turned down. Every other one is quiet: no scene of a
/// case holds a span of both kinds. Behind them stand `last`, the object of the last run of quiet
/// spans ([`run`]) or `null`, and `opened`, the instant ahead of the last opening that became
/// active, or `null`.
fn counted(
    none: (u64, u64),
    heard: Option<(u64, String)>,
    refused: u64,
    [last, opened]: [Option<String>; 2],
) -> String {
    let (heard, at) = heard.unwrap_or((0, "null".to_owned()));
    let quiet = none.0 + none.1 - heard - refused;
    let [last, opened] = [last, opened].map(|member| member.unwrap_or("null".to_owned()));
    format!(
        "\"no_answer\":{},\"no_session\":{},\"owner_heard\":{heard},\"owner_heard_last\":{at},\
         \"send_refused\":{refused},\"quiet\":{quiet},\"quiet_last\":{last},\"opened_last\":{opened}",
        none.0, none.1
    )
}

/// A run of `count` quiet spans in the form of the reader's lines, written apart from the reader:
/// `first` and `last` are the instants ahead of the admission of its first span and of its last.
fn run(count: u64, [first, last]: [String; 2]) -> String {
    format!("{{\"count\":{count},\"first\":{first},\"last\":{last}}}")
}

/// The instant `boot_us` of the clock of [`clocked`] in the form of the reader's lines: its wall
/// clock stands at 0.
fn booted(boot_us: u64) -> String {
    format!("{{\"wall_us\":0,\"boot_us\":{boot_us}}}")
}

/// An answer's object in the form of the reader's lines, written apart from the reader: the key `key`
/// read as `read` between the readings `i` and `i + 1` of a case's clocks, the wall clock `back`
/// earlier.
fn answer(key: u8, read: &str, i: u64, back: u64) -> String {
    let (wall, boot) = (9_000_000 + i - back, 1_000 * i);
    format!(
        "{{\"key\":{key},\"read\":\"{read}\",\"asked\":{{\"wall_us\":{wall},\"boot_us\":{boot}}},\
         \"answered\":{{\"wall_us\":{},\"boot_us\":{}}}}}",
        wall + 1,
        boot + 1_000
    )
}

/// A tenure's object in that form: its word, its first and its last answer, and its two counts.
fn tenure(word: &str, [first, last]: [String; 2], (exact, missed): (u64, u64)) -> String {
    format!(
        "{{\"tenure\":\"{word}\",\"first\":{first},\"last\":{last},\"exact\":{exact},\
         \"missed\":{missed}}}"
    )
}

/// The first tenure's object of a reader whose owner goes deaf at the reading 5: both keys exact.
fn first_two() -> String {
    let ends = [answer(0, "exact", 1, 0), answer(1, "exact", 3, 0)];
    tenure("1.2", ends, (2, 0))
}

/// The members of a closing record behind its tenures, in the form of the reader's lines, written
/// apart from the reader: the counts `spans` ([`counted`]), no answer of other bytes, the wait
/// `wait_us` and the end `time`.
fn closing(spans: String, wait_us: u64) -> String {
    format!(r#"{spans},"other_bytes":null,"wait_us":{wait_us},"ended":"time"}}"#)
}

/// Holds a reader under `scene` to its lines ([`held_to_heard`]), where each of its GETs and
/// sessions with no answer was quiet and of one run: the GET that was asked for at the reading at
/// which the owner goes deaf, and one opening at each reading from the second behind it to the
/// last ahead of the reading at which an owner hears again, or to the reading 40 where none does.
/// The opening at the reading at which an owner hears again is the one that became active.
fn held_to(
    scene: Scene,
    tenures: &[String],
    none: (u64, u64),
    ends: (&str, &str),
) -> (Vec<String>, Vec<u64>) {
    let ((silent, heard), ..) = scene;
    let quiet = none.0 + none.1;
    let last = (quiet > 0).then(|| (quiet, [silent, heard.min(41) - 1]));
    let opened = (heard != NEVER).then_some(heard);
    held_to_heard(scene, tenures, (none, None, last, opened), ends)
}

/// The GETs and the sessions with no answer of a reader's scene: the counts of both; of those,
/// the count with the owner heard and the reading at the end of the last such span; the last run of
/// quiet spans, as its count and the readings ahead of the admission of its first span and of its
/// last; and the reading ahead of the last opening that became active.
type Unanswered = (
    (u64, u64),
    Option<(u64, u64)>,
    Option<(u64, [u64; 2])>,
    Option<u64>,
);

/// Holds a reader under `scene` to its lines: `READER BEGAN` with the first tenure's first answer
/// where a tenure answered, and `READER ENDED` with the objects `tenures`, the members of `none`
/// ([`Unanswered`]) with no send turned down ([`counted`]), `other`, and the end `ended`, under
/// which the last line passes for `every-key` alone. Gives each line of the body and the made
/// owners' counts of datagrams drawn.
fn held_to_heard(
    scene: Scene,
    tenures: &[String],
    (none, heard, run_last, opened): Unanswered,
    (other, ended): (&str, &str),
) -> (Vec<String>, Vec<u64>) {
    let (told, last, drawn) = reader(scene);
    let first = tenures
        .first()
        .and_then(|first| first.split("\"first\":").nth(1));
    let first = first.and_then(|first| first.split(",\"last\"").next());
    let began = first
        .map(|first| format!("READER BEGAN {{\"pid\":77,\"tenure\":\"1.2\",\"first\":{first}}}"));
    let heard = heard.map(|(count, reading)| (count, instant(reading)));
    let run_last = run_last.map(|(count, ends)| run(count, ends.map(instant)));
    let ended_line = format!(
        "READER ENDED {{\"pid\":77,\"tenures\":[{}],{},\
         \"other_bytes\":{other},\"wait_us\":50000,\"ended\":\"{ended}\"}}",
        tenures.join(","),
        counted(none, heard, 0, [run_last, opened.map(instant)])
    );
    let lines: Vec<_> = began.into_iter().chain([ended_line]).collect();
    let readers: Vec<_> = (told
        .iter()
        .filter(|line| line.starts_with("READER "))
        .cloned())
    .collect();
    assert_eq!(readers, lines);
    let opens = format!("read: ended {ended}; the session is closed; the socket is closed; ");
    let status = ["; status=fail", "; status=pass"][usize::from(ended == "every-key")];
    assert!(last.starts_with(&opens) && last.ends_with(status), "{last}");
    (told, drawn)
}

/// The owner answers both keys, goes silent and is heard again at a later tenure that holds both.
/// Both owners announce one shard, so the later tenure is a reconnect to the reader's own shard,
/// which goes on. The third GET ends with no answer, three sessions do not open, and the reader
/// ends by itself once
/// the later tenure answered both keys, with each tenure's first and last answer: a reader that ended
/// at the first answer of any tenure would tell one answer and no second tenure. Its two lines are
/// held byte for byte. The first answer's `asked` is the reading at which the made owners had drawn
/// nothing since the reader began, and its `answered` the next, behind the GET's datagram: a reader
/// that stamped behind the GET's send would give the later reading as `asked`.
#[test]
fn a_reader_ends_by_itself_once_a_later_tenure_answered_every_key() {
    let later = [answer(1, "exact", 11, 0), answer(0, "exact", 13, 0)];
    let tenures = [first_two(), tenure("1.4", later, (2, 0))];
    let scene = ((5, 10), Some(Some(7)), (0, 2, 7), NEVER);
    let (told, drawn) = held_to(scene, &tenures, (1, 3), ("null", "every-key"));
    assert!(drawn[0] == drawn[1] && drawn[1] < drawn[2], "{drawn:?}");
    let began = concat!(
        r#"READER BEGAN {"pid":77,"tenure":"1.2","first":{"key":0,"read":"exact","#,
        r#""asked":{"wall_us":9000001,"boot_us":1000},"#,
        r#""answered":{"wall_us":9000002,"boot_us":2000}}}"#
    );
    let ended = concat!(
        r#"READER ENDED {"pid":77,"tenures":[{"tenure":"1.2","#,
        r#""first":{"key":0,"read":"exact","asked":{"wall_us":9000001,"boot_us":1000},"#,
        r#""answered":{"wall_us":9000002,"boot_us":2000}},"#,
        r#""last":{"key":1,"read":"exact","asked":{"wall_us":9000003,"boot_us":3000},"#,
        r#""answered":{"wall_us":9000004,"boot_us":4000}},"exact":2,"missed":0},"#,
        r#"{"tenure":"1.4","#,
        r#""first":{"key":1,"read":"exact","asked":{"wall_us":9000011,"boot_us":11000},"#,
        r#""answered":{"wall_us":9000012,"boot_us":12000}},"#,
        r#""last":{"key":0,"read":"exact","asked":{"wall_us":9000013,"boot_us":13000},"#,
        r#""answered":{"wall_us":9000014,"boot_us":14000}},"exact":2,"missed":0}],"#,
        r#""no_answer":1,"no_session":3,"owner_heard":0,"owner_heard_last":null,"#,
        r#""send_refused":0,"quiet":4,"quiet_last":{"count":4,"#,
        r#""first":{"wall_us":9000005,"boot_us":5000},"#,
        r#""last":{"wall_us":9000009,"boot_us":9000}},"#,
        r#""opened_last":{"wall_us":9000010,"boot_us":10000},"#,
        r#""other_bytes":null,"wait_us":50000,"ended":"every-key"}"#
    );
    assert_eq!(told[..2], [began, ended]);
}

/// The owner is heard again at its own tenure. The reader goes on at that tenure, fifteen GETs more,
/// and ends at its longest time, failed: one that ended once an owner answered again, or once every
/// key was answered at any tenure, would pass here.
#[test]
fn an_owner_that_answers_again_at_its_tenure_does_not_end_a_reader() {
    let ends = [answer(0, "exact", 1, 0), answer(1, "exact", 39, 0)];
    let tenures = [tenure("1.2", ends, (17, 0))];
    let scene = ((5, 10), None, (0, 2, 7), NEVER);
    held_to(scene, &tenures, (1, 3), ("null", "time"));
}

/// The later tenure holds no key. Its misses are answers: the reader counts both and ends by itself,
/// where one that took a miss for no answer would ask for a further session and end at its time.
#[test]
fn a_miss_of_the_later_tenure_is_an_answer_and_is_counted_as_one() {
    let later = [answer(1, "miss", 11, 0), answer(0, "miss", 13, 0)];
    let tenures = [first_two(), tenure("1.4", later, (0, 2))];
    let scene = ((5, 10), Some(None), (0, 2, 7), NEVER);
    held_to(scene, &tenures, (1, 3), ("null", "every-key"));
}

/// The owner holds each key at another generation than the reader's. The first read is complete and
/// is not the key's object: the reader ends there, failed, with the key and the tenure, and tells no
/// first answer. A reader that took each complete read as exact would go on to its longest time.
#[test]
fn an_answer_of_other_bytes_ends_a_reader_with_its_key_and_its_tenure() {
    let ends = ("{\"key\":0,\"tenure\":\"1.2\"}", "other-bytes");
    held_to(((NEVER, NEVER), None, (0, 2, 8), NEVER), &[], (0, 0), ends);
}

/// The later owner alone holds the keys at another generation. The reader ends at its first read
/// there, behind `READER BEGAN`, with that tenure: one that held the bytes at its first tenure alone
/// would end `every-key`.
#[test]
fn other_bytes_at_the_later_tenure_end_a_reader_with_that_tenure() {
    let ends = ("{\"key\":1,\"tenure\":\"1.4\"}", "other-bytes");
    let scene = ((5, 10), Some(Some(8)), (0, 2, 7), NEVER);
    held_to(scene, &[first_two()], (1, 3), ends);
}

/// The owner stays away. The GET in flight ends with no answer, each of the 34 readings up to the
/// longest time asks for one session that does not open, and the reader ends failed at that time: a
/// reader with no bound would not end, and one that sent a GET with no session would count more GETs.
/// The two bounds are read by their names, and a word that is unset or no number of its range is
/// refused by its name: a reader with a bound of its own in the place of a word would start.
/// This host's clocks read as a pair whose wall clock is a count of microseconds since the epoch,
/// which a count of seconds or of nanoseconds is not, and whose boot clock does not go back.
#[test]
fn a_reader_ends_at_its_longest_time_where_the_owner_stays_away() {
    let scene = ((5, NEVER), None, (0, 2, 7), NEVER);
    held_to(scene, &[first_two()], (1, 34), ("null", "time"));
    let words = |seconds: Option<&'static str>, wait: &'static str| {
        bounds(&move |name: &str| match name {
            "KESTRIKE_READER_SECONDS" => seconds.map(str::to_owned),
            _ => Some(wait.to_owned()),
        })
    };
    assert_eq!(words(Some("2"), "1000"), Ok((2_000_000, 1_000)));
    let unset = "KESTRIKE_READER_SECONDS is not set".to_owned();
    assert_eq!(words(None, "50000"), Err(unset));
    for wait in ["999", "30000001", "a second", ""] {
        let range = "is no whole number from 1000 to 30000000";
        let refused = format!("KESTRIKE_READER_WAIT_US={wait} {range}");
        assert_eq!(words(Some("2"), wait), Err(refused));
    }
    let (first, next) = (clocks(u64::MAX), clocks(u64::MAX));
    let micros = (1 << 50..1 << 52).contains(&first.0);
    assert!(micros && first.1 <= next.1, "{first:?} and {next:?}");
}

/// The engine's client takes no session of an earlier tenure behind a later one, so no made owner
/// hands a reader such an answer: the case gives the reader's record the answers. An answer of the
/// tenure 1.2 behind one of 1.4 is the end `earlier-tenure-again` and is not taken, where a record
/// that took each answer's tenure as a new one would go on and end at `every-key`. The line that
/// the reader says at that end is held by no case, since no made owner brings a reader to it.
#[test]
fn an_answer_of_an_earlier_tenure_behind_a_later_one_ends_a_reader() {
    let (mut seen, ahead, behind) = (Seen::default(), (9_000_001, 1_000), (9_000_002, 2_000));
    let (key, exact) = (0, true);
    let one = Answer {
        key,
        exact,
        ahead,
        behind,
    };
    assert_eq!(seen.took((1, 4), one, 2), None);
    assert_eq!(seen.took((1, 2), one, 2), Some("earlier-tenure-again"));
    assert_eq!(
        seen.took((1, 2), Answer { key: 1, ..one }, 2),
        Some("earlier-tenure-again")
    );
    let ends = [answer(0, "exact", 1, 0), answer(0, "exact", 1, 0)];
    let taken = format!(
        "\"tenures\":[{}],\"no_answer\":0",
        tenure("1.4", ends, (1, 0))
    );
    let ended = seen.told(77, 50_000, "earlier-tenure-again");
    assert!(ended.contains(&taken), "{ended}");
    // A higher generation at a lower epoch is later; a key once more ends nothing; and a third
    // tenure starts its keys anew.
    assert_eq!(seen.took((2, 0), one, 2), None);
    assert_eq!(seen.took((2, 0), one, 2), None);
    assert_eq!(seen.took((2, 1), Answer { key: 1, ..one }, 2), None);
    assert_eq!(seen.took((2, 1), one, 2), Some("every-key"));
}

/// The second owner holds key 9 with metadata, which the reader's GET takes none of. The first
/// owner misses the key, goes deaf at the reading 3, and the second hears from the reading 6: each
/// of its twelve GETs ends as too large and prints its line with the key and the tenure, where the
/// GET that the deaf owner left with no answer prints none. A reader that printed no line would
/// show an owner that turns each GET down as one that is away. An object with metadata is the one
/// turn-down that the engine's owner can be scripted to give with no change outside this file. That
/// the reader tells such a GET by its client's count and not by the status is held by no case: the
/// engine's owner cannot be scripted to answer with the status of a wait.
#[test]
fn a_get_that_the_owner_turns_down_prints_its_line() {
    let miss = answer(9, "miss", 1, 0);
    let tenures = [tenure("1.2", [miss.clone(), miss], (0, 1))];
    let scene = ((3, 6), Some(None), (9, 1, 7), NEVER);
    // Each of the twelve GETs that the second owner turned down had that owner heard in its span,
    // and the last of them was asked for at the reading 40 and read behind it at 41. The GET and
    // the session that the deaf owner left with no answer, admitted at the readings 3 and 5, were
    // quiet and are the one quiet run. An opening became active ahead of each of the twelve GETs,
    // the last at the reading 39.
    let none = ((13, 1), Some((12, 41)), Some((2, [3, 5])), Some(39));
    let (told, _) = held_to_heard(scene, &tenures, none, ("null", "time"));
    let single = told.iter().filter(|line| line.starts_with("read: "));
    let turned = vec!["read: key 9 at 1.4: Failed(TooLarge)"; 12];
    assert_eq!(single.collect::<Vec<_>>(), turned);
}

/// Runs the reader's body as process 77 over the filled keys 0 and 1 on the pump's clock, with a
/// longest time of `life` and a wait of `wait` for one GET. The boot clock that the reader reads is
/// the pump's, counted from the reader's first reading, and its wall clock stands at 0. `at` is
/// told each reading's index and
/// sets what the owners do. Gives each line the body said or told, in their order, with the run's
/// last line behind them, and the time from the reader's first reading to its end.
fn clocked((life, wait): (u64, u64), at: impl Fn(u64, &Cell<bool>, &Held)) -> (Vec<String>, u64) {
    let deaf = Cell::new(false);
    made(1, &deaf, |who, memory, socket, pump, held| {
        let (load, (view, releases, sources)) = (load_of(0, 2), memory);
        let (waits, memory) = ((&load, (SIM_WAIT_US, 0)), (view, releases, sources));
        let fill = filled(who, memory, socket, pump, waits, never(), &mut |_| ());
        let (readings, began) = (Cell::new(0), Cell::new(None));
        let told = RefCell::new(Vec::<String>::new());
        let now = |_: u64| {
            at(readings.replace(readings.get() + 1), &deaf, held);
            let first = began.get().unwrap_or(held.at.get());
            began.set(Some(first));
            (0, held.at.get() - first)
        };
        let keep = |line: String| told.borrow_mut().push(line);
        let lines: (&mut dyn FnMut(String), &mut dyn FnMut(String)) = (&mut &keep, &mut &keep);
        let (memory, read) = ((view, releases, Box::default()), (&load, life, wait));
        let run = read_over((who, 77), memory, fill.transport, pump, read, &now, lines);
        let lasted = held.at.get() - began.get().expect("a first reading");
        let mut told = told.into_inner();
        bounded(&told);
        told.push(run.closed().0);
        (told, lasted)
    })
}

/// A reader of 30,000 microseconds whose owner answers two GETs and goes deaf. The third GET starts
/// behind the reader's start and waits what is left of its time, so the reader ends `time` inside
/// two steps of the pump behind its 30,000: one that gave the GET its word's wait of 50,000, or the
/// whole of its time, would end later.
#[test]
fn a_reader_s_time_ends_the_get_in_flight() {
    let seen = RefCell::new(Vec::new());
    let (told, lasted) = clocked((30_000, 50_000), |reading, deaf, held| {
        deaf.set(reading >= 5);
        seen.borrow_mut().push(held.at.get());
    });
    assert!(seen.borrow()[0] < seen.borrow()[5], "{seen:?}");
    assert!((30_000..30_000 + 2 * STEP_US).contains(&lasted), "{lasted}");
    // The one quiet span is the third GET's, which was admitted at the reading 5.
    let admitted = booted(seen.borrow()[5] - seen.borrow()[0]);
    let last = Some(run(1, [admitted.clone(), admitted]));
    let ends = closing(counted((1, 0), None, 0, [last, None]), 50_000);
    assert!(told.iter().any(|line| line.ends_with(&ends)), "{told:?}");
}

/// A reader of 30,000 microseconds with a wait of 20,000 whose owner is away from its first reading.
/// Its GET ends at its wait, and the opening behind it waits what is left of the reader's time: one
/// session does not open, and the reader ends inside two steps behind its 30,000. An opening that
/// waited the word's wait would end the reader 11,000 later.
#[test]
fn a_reader_s_time_ends_the_opening_in_flight() {
    let seen = RefCell::new(Vec::new());
    let (told, lasted) = clocked((30_000, 20_000), |_, deaf, held| {
        deaf.set(true);
        seen.borrow_mut().push(held.at.get());
    });
    assert!((30_000..30_000 + 2 * STEP_US).contains(&lasted), "{lasted}");
    // The GET was admitted at the reading 1 and the opening at the reading 3: one run of two.
    let admitted = [1, 3].map(|reading| booted(seen.borrow()[reading] - seen.borrow()[0]));
    let ends = closing(
        counted((1, 1), None, 0, [Some(run(2, admitted)), None]),
        20_000,
    );
    assert!(told.iter().any(|line| line.ends_with(&ends)), "{told:?}");
}

/// The owners' side sends one datagram more behind the reading ahead of the first GET and then none:
/// the GET takes its first fragment, and its client ends it at its wait, which is the whole of the
/// reader's 20,000. The reader prints its line, with the key, the tenure and the client's outcome,
/// where one that told a printed GET by its client's count alone would print none. It counts the
/// GET under `no_answer` and ends at its time, inside two steps behind that GET's deadline, with
/// that one count in its closing record, which the case holds whole: a reader that skipped the
/// count and went on would end later, or with another record. A GET that took bytes and ended
/// behind its last resend (`Incomplete(OwnerUnavailable)`) is held by no case: the client's
/// resends do not run out inside this wait.
#[test]
fn a_get_that_took_bytes_prints_its_line_where_its_client_ended_it() {
    let (told, lasted) = clocked((20_000, 20_000), |reading, _, held| {
        if reading == 1 {
            held.cap.set(Some(held.sent.get() + 1));
        }
    });
    assert_eq!(told[0], "read: key 0 at 1.2: Incomplete(TimedOut)");
    // The GET's fragment came in its span, which ends at the reading behind its fetch, one step
    // behind the GET's deadline.
    let heard = Some((1, booted(21_000)));
    let ended = closing(counted((1, 0), heard, 0, [None, None]), 20_000);
    assert_eq!(
        told[1],
        format!(r#"READER ENDED {{"pid":77,"tenures":[],{ended}"#)
    );
    assert!((20_000..20_000 + 2 * STEP_US).contains(&lasted), "{lasted}");
}

/// The wall clock steps half a second back between the later tenure's two answers. The reader judges
/// no step: it ends by itself, and its last answer's times are the pairs as read, the wall clock
/// below the first answer's and the boot clock above it. A reader that gave one clock alone, or that
/// held the wall clock to the order of its answers, would write other times.
#[test]
fn a_step_of_the_wall_clock_stands_in_the_pairs_as_read() {
    let later = [answer(1, "miss", 11, 0), answer(0, "miss", 13, 500_000)];
    assert!(later[1].contains("\"asked\":{\"wall_us\":8500013,\"boot_us\":13000}"));
    let tenures = [first_two(), tenure("1.4", later, (0, 2))];
    let scene = ((5, 10), Some(None), (0, 2, 7), 13);
    held_to(scene, &tenures, (1, 3), ("null", "every-key"));
}

/// The owner is heard again at a later tenure at the reading 37. The later tenure's second answer
/// is asked for at the reading 40, inside the reader's time, and the reading behind it stands a
/// second later, behind the reader's end. The reader takes no such answer: it ends at its time,
/// failed, the later tenure's row holds its first answer alone, and one line names the key, the
/// tenure, that the answer came behind the end and that it read exact. A reader that held its time
/// at the reading ahead of a GET alone would take the answer, end `every-key` and pass.
#[test]
fn an_answer_behind_the_reader_s_end_is_not_taken_and_ends_the_reader_at_its_time() {
    let one = answer(1, "exact", 38, 0);
    let tenures = [first_two(), tenure("1.4", [one.clone(), one], (1, 0))];
    let scene = ((5, 37), Some(Some(7)), (0, 2, 7), NEVER);
    let (told, _) = held_to(scene, &tenures, (1, 30), ("null", "time"));
    let late = "read: key 0 at 1.4: its answer came behind the reader's end: exact";
    assert!(told.iter().any(|line| line == late), "{told:?}");
}

/// The later owner holds the keys at another generation and is heard at the reading 39, so its
/// first answer is asked for at the reading 40 and reads behind the reader's end. The reader ends
/// at its time, with no key and tenure of other bytes in its record, and its line says that the
/// answer read as other bytes. A reader that judged the bytes ahead of the end would end
/// `other-bytes` on a read behind its bound.
#[test]
fn a_read_of_other_bytes_behind_the_reader_s_end_decides_no_end_word() {
    let scene = ((5, 39), Some(Some(8)), (0, 2, 7), NEVER);
    let (told, _) = held_to(scene, &[first_two()], (1, 32), ("null", "time"));
    let late = "read: key 1 at 1.4: its answer came behind the reader's end: other";
    assert!(told.iter().any(|line| line == late), "{told:?}");
}

/// A reader of 30,000 microseconds with a wait of 10,000 whose socket takes no send from the reading
/// ahead of its first GET on, as a full send buffer takes none. The GET never leaves and ends at its
/// wait, and its CANCEL stays unsent, so its retirement does not clear. The reader ends all the
/// same, inside two steps of the pump behind its 30,000: it says that the GET is not retired,
/// counts it under `no_answer`, writes `READER ENDED` with `time` and fails, and its last line
/// holds the sends that were turned down. A reader that turned its pump until the retirement
/// cleared would not end: the pump's bound on its turns fails such a body. It is the fourth way by
/// which a GET ends with no answer while its owner serves, a request slot that a CANCEL left
/// taken: the record counts the GET under `send_refused`, and under neither `owner_heard` nor
/// `quiet`. The GET is the reader's first, so that no fragment of an earlier answer is on its way
/// in its span: behind an answered GET whose last receipt the socket did not take, the owner sends
/// that answer's tail again, and the span would count under `owner_heard` as well.
#[test]
fn a_get_whose_cancel_stays_unsent_ends_the_reader_at_its_time_with_its_closing_line() {
    let (told, lasted) = clocked((30_000, 10_000), |reading, _, held| {
        held.blocked.set(reading >= 1);
    });
    assert!((30_000..30_000 + 2 * STEP_US).contains(&lasted), "{lasted}");
    let unretired = "read: key 0 at 1.2: not retired at the reader's end";
    assert!(told.iter().any(|line| line == unretired), "{told:?}");
    // The GET's span holds the sends that were turned down, and no datagram of the owner's.
    let ends = closing(counted((1, 0), None, 1, [None, None]), 10_000);
    assert!(told.iter().any(|line| line.ends_with(&ends)), "{told:?}");
    let last = told.last().expect("the run's last line");
    let opens = "read: ended time; the session is closed; the socket is closed; ";
    let fails = last.starts_with(opens) && last.ends_with("; status=fail");
    assert!(fails && last.contains("send errors: WouldBlock="), "{last}");
}

/// Two boot readings that lie four milliseconds apart, as those of a host that is held between
/// them, are no pair. A reading waits for a pair while the second of its two boot readings stands
/// ahead of the reader's end, and is given as it is once that second one stands at the end or
/// behind it, with that boot reading: here 12,000, behind an end of 9,000, where the try ahead of
/// it read 6,000 and went on. A reading that waited for a pair with no end would read the clocks
/// without bound, which the case's count of its readings fails. Two readings a fifth of a
/// millisecond apart are a pair, and give the first of the two.
#[test]
fn a_reading_of_the_clocks_gives_up_at_the_reader_s_end() {
    let clock = |step: u64| {
        let mut read = 0;
        move |clock| {
            read += step;
            assert!(read <= 64 * step, "a reading of the clocks with no end");
            match clock {
                libc::CLOCK_REALTIME => 7,
                _ => read,
            }
        }
    };
    assert_eq!(paired(9_000, &mut clock(2_000)), (7, 12_000));
    assert_eq!(paired(9_000, &mut clock(100)), (7, 100));
}

/// A reader whose second owner announces the shard 70, where the first announces 7: at the first
/// owner's own tenure under `same`, and else at the later one, `at` either way. The reader's shard
/// is that of the first session that answered: the first answer of the second owner is not taken,
/// the reader ends `other-shard`, failed, with the first tenure's row alone, and one line names both
/// shards.
fn held_to_its_shard(same: bool, at: &str) {
    let other = Some((Shard::new(70).expect("a shard"), same));
    let scene = ((5, 10), Some(Some(7)), (0, 2, 7), NEVER);
    let (told, last, _) = reader_of(scene, other);
    let named = format!("read: key 1 at {at}: an answer of shard 70, and the reader's shard is 7");
    assert!(told.contains(&named), "{told:?}");
    let ended = format!(
        "READER ENDED {{\"pid\":77,\"tenures\":[{}],{},\
         \"other_bytes\":null,\"wait_us\":50000,\"ended\":\"other-shard\"}}",
        first_two(),
        // The GET at the reading 5 and the openings at 7, 8 and 9 are one quiet run, and the
        // opening at the reading 10 became active.
        counted(
            (1, 3),
            None,
            0,
            [Some(run(4, [5, 9].map(instant))), Some(instant(10))]
        )
    );
    assert!(told.contains(&ended), "{told:?}");
    let opens = "read: ended other-shard; the session is closed; the socket is closed; ";
    assert!(
        last.starts_with(opens) && last.ends_with("; status=fail"),
        "{last}"
    );
}

/// Two owners of two shards at one tenure end a reader `other-shard` ([`held_to_its_shard`]). A
/// reader that told its owners by the tenure alone would count the second owner's answers into the
/// first owner's row and go on to its time.
#[test]
fn an_answer_of_another_shard_at_the_reader_s_tenure_ends_a_reader() {
    held_to_its_shard(true, "1.2");
}

/// The second owner announces another shard at a later tenure ([`held_to_its_shard`]). A reader that
/// told its owners by the tenure alone would take that tenure's answers as its own shard's, end
/// `every-key` and pass.
#[test]
fn an_answer_of_another_shard_at_a_later_tenure_ends_a_reader() {
    held_to_its_shard(false, "1.4");
}

/// A stop that is asked for ahead of the first PUT: the fill filled no key and read none back. It
/// says so in its closing words and fails, and it sent no full datagram and read no key. A fill
/// that took the lack of a filled key for a key that read back would pass with nothing filled.
#[test]
fn a_fill_that_is_stopped_ahead_of_its_first_put_fails() {
    made(1, &Cell::new(false), |who, memory, transport, pump, _| {
        let mut lines = Vec::new();
        let load = (&load_of(0, 2), (SIM_WAIT_US, 0));
        let (stop, say) = ((|| true, || "SIGTERM"), &mut |line| lines.push(line));
        let run = filled(who, memory, transport, pump, load, stop, say);
        let full = run.transport.counts.full;
        let (line, passed) = run.closed();
        let opens = "fill: ended by SIGTERM ahead of its first PUT; no key was filled, and none was \
                     read back; the session is closed; the socket is closed; ";
        let fails = !passed && line.starts_with(opens) && line.ends_with("; status=fail");
        assert!(fails, "{line}");
        let read = lines.iter().any(|line| line.contains("read back"));
        assert!(!read && full == 0, "{lines:?}");
    });
}

/// A writer of two passes over two keys whose owner's side sends, from the load's fourth reading on,
/// every datagram of a PUT but its last: the owner takes the second pass's second PUT whole and
/// publishes it, and its answer never comes. The writer's client does not know that PUT's outcome,
/// and its closing line says that the PUT was not confirmed published, names the last PUT that was,
/// and passes, since three PUTs were confirmed. A read through a new session then gives that key's
/// object of that pass exact: the PUT stands. A line that called such a PUT not published would say
/// more than its client knows, of an object that the owner serves.
#[test]
fn a_put_whose_answer_is_lost_is_told_as_not_confirmed_published_and_stands() {
    made(
        1,
        &Cell::new(false),
        |who, memory, transport, pump, held| {
            let ((view, releases, sources), load) = (
                memory,
                Load {
                    passes: 2,
                    ..load_of(2, 2)
                },
            );
            let (readings, sent) = (Cell::new(0), Cell::new(0));
            let asked = || {
                // The owners' side sent as many datagrams for the PUT behind the third reading as it
                // sends for the next: all but the last of them come.
                let (reading, now) = (readings.replace(readings.get() + 1), held.sent.get());
                if reading == 3 {
                    held.cap.set(Some(now + (now - sent.get()) - 1));
                }
                sent.set(now);
                false
            };
            let (stop, memory) = ((asked, || "SIGTERM"), (view, releases, sources));
            let waits = (&load, SIM_WAIT_US);
            let run = written(who, memory, transport, pump, waits, stop, &mut |_| ());
            let (passed, ended) = (run.passed, run.ended.clone());
            let opens = "write: ended at its first PUT that was not confirmed published: key 3 \
                     generation 8: Unknown; its last confirmed published PUT ended at ";
            let unconfirmed = "; the PUT that was not confirmed published ended at ";
            assert!(
                passed && ended.starts_with(opens) && ended.contains(unconfirmed),
                "{ended}"
            );
            assert!(!ended.contains("not published"), "{ended}");
            held.cap.set(None);
            let opened = carried_client(who, view, releases, Box::default(), run.transport, pump);
            let mut client = opened.map_err(|(_, cause)| cause).expect("a session");
            let second = Load {
                generation: 8,
                ..load
            };
            let read = super::read(&mut client, pump, &second, 3, SIM_WAIT_US);
            assert_eq!(read, Read::Exact, "the PUT whose answer was lost");
        },
    );
}

/// A PUT that ended published with 2 of its object's 3 fragments supplied is a broken publication,
/// by the value that the load's error holds and not by its words, and an outcome that is unknown is
/// a PUT that is not confirmed. The writer's end over a broken publication names it as one, with
/// both times, and fails although a PUT was confirmed ahead of it: a writer whose verdict read the
/// confirmed PUT alone would pass a load that published a part of an object. The same end over a
/// PUT that is not confirmed passes behind a confirmed PUT, as an interruption does, and fails
/// where none was confirmed.
#[test]
fn a_broken_publication_fails_the_writer_behind_a_confirmed_put() {
    let broken = "Published with 2 of 3 fragments supplied".to_owned();
    let shown = put_shown(UploadOutcome::Published, 2, 3);
    assert_eq!(shown, Err((Unpublished::Broken, broken.clone())));
    let unknown = Err((Unpublished::Unconfirmed, "Unknown".to_owned()));
    assert_eq!(put_shown(UploadOutcome::Unknown, 3, 3), unknown);
    assert_eq!(put_shown(UploadOutcome::Published, 3, 3), Ok(()));
    let at = |seconds| std::time::UNIX_EPOCH + Duration::new(seconds, 0);
    let line = |words: &str| format!("fill: key 3 generation 8: {words}");
    let ended = Err((Unpublished::Broken, line(&broken)));
    let (words, passed) = write_end(&ended, "SIGTERM", (Some(at(7)), at(9)));
    let names = "write: ended at its first PUT whose publication is broken: key 3 generation 8: \
                 Published with 2 of 3 fragments supplied; its last confirmed published PUT ended \
                 at 1970-01-01T00:00:07.000000Z; the PUT whose publication is broken ended at \
                 1970-01-01T00:00:09.000000Z";
    assert_eq!((words.as_str(), passed), (names, false));
    let ended = Err((Unpublished::Unconfirmed, line("Unknown")));
    assert!(write_end(&ended, "SIGTERM", (Some(at(7)), at(9))).1);
    assert!(!write_end(&ended, "SIGTERM", (None, at(9))).1);
}

/// The five counts of a closing record, in the order of its line: the GETs with no answer, the
/// sessions that did not open, and of both those with the owner heard, those with a send turned
/// down, and the quiet ones.
fn spans(record: &Value) -> [Option<u64>; 5] {
    let names = [
        "no_answer",
        "no_session",
        "owner_heard",
        "send_refused",
        "quiet",
    ];
    names.map(|name| record[name].as_u64())
}

/// The first of four ways by which a GET or a session might end with no answer while its owner
/// serves: the first fragment of an answer is lost while a later one comes. It makes no reading
/// here. The owners' side drops the first datagram of the first GET's answer, and no fragment
/// comes behind it: the owner sends the fragments behind an answer's first only behind the client's
/// receipt of the first. The client asks once more at its retry, the owner sends the first
/// fragment again and the others behind it, and the GET is answered exact, one step of the pump
/// behind an undisturbed one, inside a reader's time that is as long as that GET. The record holds
/// the answer and counts nothing: a reader that gave a GET up at its first lost fragment would
/// count a GET with no answer against an owner that serves.
#[test]
fn a_get_whose_first_fragment_is_lost_is_answered_behind_its_client_s_retry() {
    let (told, _) = clocked((4_000, 4_000), |reading, _, held| {
        if reading == 1 {
            held.skip.set(1);
        }
    });
    let one = format!(
        r#"{{"key":0,"read":"exact","asked":{},"answered":{}}}"#,
        booted(0),
        booted(4_000)
    );
    let began = format!(r#"READER BEGAN {{"pid":77,"tenure":"1.2","first":{one}}}"#);
    let row = tenure("1.2", [one.clone(), one], (1, 0));
    let ended = closing(counted((0, 0), None, 0, [None, None]), 4_000);
    let ended = format!(r#"READER ENDED {{"pid":77,"tenures":[{row}],{ended}"#);
    assert_eq!(told[..2], [began, ended]);
}

/// The second way: a new opening supersedes the one whose answer was on its way. The first GET takes
/// its first fragment and no more, so it ends at its wait of 10,000 with the owner heard. In the
/// opening behind it the owner answers the HELLO and is then slow, past the opening's wait: the
/// reader ends that opening and asks for a new one, which supersedes it. The slow owner's answer to
/// the first then comes and is refused, and the second opens inside what is left of the reader's
/// time: the record counts one session and not two. The owner answered in the span of the opening
/// that did not open, so the record counts that session under `owner_heard` and not under `quiet`:
/// a record that counted it with the sessions that nobody answered would show a slow owner as a
/// silent one. The instant of the last span heard is the end of the opening's span, the reading at
/// 21,000 at which it is counted, and not the end of the GET's span at 11,000. The second opening
/// became active with no answer behind it, so it stands in no count: the record states the instant
/// ahead of it, that same reading, where a record of the counts alone would not show it.
#[test]
fn an_opening_that_a_later_one_supersedes_counts_with_the_owner_heard() {
    let (told, _) = clocked((22_000, 10_000), |reading, _, held| match reading {
        1 => held.cap.set(Some(held.sent.get() + 1)),
        // The owners' side sends one datagram more, its answer to the HELLO, and is slow from there
        // to the reading behind the opening's wait.
        3 => {
            held.cap.set(None);
            held.slow.set(Some(held.sent.get() + 1));
        }
        4 => held.slow.set(None),
        _ => {}
    });
    let heard = Some((2, booted(21_000)));
    let ended = closing(
        counted((1, 1), heard, 0, [None, Some(booted(21_000))]),
        10_000,
    );
    let ended = format!(r#"READER ENDED {{"pid":77,"tenures":[],{ended}"#);
    assert_eq!(told[1], ended, "{told:?}");
}

/// The third way: the kernel turns a send down. From the reading ahead of the first GET the write
/// side of the observer's socket is shut, through a second descriptor of it, so that each send
/// fails with the kernel's error for it. The GET never reaches the owner, which serves and draws no
/// datagram from there on: it ends with nothing taken, prints no line and counts under `no_answer`,
/// and each opening behind it counts under `no_session`. Each of them had a send turned down in its
/// span, so the record counts each under `send_refused` and none under `owner_heard` or `quiet`,
/// and the last line names the kernel's error among the send errors. A record with no such member
/// would show a client that could send nothing as an owner that said nothing.
#[test]
fn a_get_whose_send_the_kernel_turns_down_counts_with_the_send_refused() {
    let drawn = Cell::new([0; 2]);
    let (told, _) = clocked((20_000, 10_000), |reading, _, held| {
        if reading == 1 {
            let near = held.near.as_ref().expect("the observer's socket");
            // SAFETY: `near` keeps its descriptor open across the call, which reads no memory of
            // the caller's. On a socket with no peer the call fails and shuts the write side all
            // the same, which the sends behind it show.
            let _no_peer = unsafe { libc::shutdown(near.as_raw_fd(), libc::SHUT_WR) };
            drawn.set([held.drawn.get(); 2]);
        }
        drawn.set([drawn.get()[0], held.drawn.get()]);
    });
    let record = bounded(&told);
    let [no_answer, no_session, heard, refused, quiet] = spans(&record);
    assert_eq!((no_answer, heard, quiet), (Some(1), Some(0), Some(0)));
    let none = no_answer
        .zip(no_session)
        .map(|(gets, sessions)| gets + sessions);
    assert_eq!(refused, none, "{told:?}");
    let printed = told.iter().any(|line| line.starts_with("read: key "));
    assert!(!printed, "{told:?}");
    let [ahead, behind] = drawn.get();
    assert_eq!(ahead, behind, "the datagrams that the owners' side drew");
    let last = told.last().expect("the run's last line");
    let broken = format!("send errors: BrokenPipe/{}=", libc::EPIPE);
    assert!(last.contains(&broken), "{last}");
}

/// A former owner that serves again behind its successor. The reader reads a key at the first
/// owner's tenure, loses that owner, and reads at the second owner's, a later one. Then the first
/// owner serves the station again. The GET that the reader sends it under the successor's session
/// has no answer, and so has each session that the reader then opens: the former owner answers the
/// opening at its own, lower tenure, which the reader's client routes no session at. Each of those
/// sessions counts under `no_session` and, since the owner's answer came in its span, under
/// `owner_heard`, with an instant behind the former owner's return; and so does that GET, which the
/// former owner turns down with a datagram that the reader's client cannot take. The one quiet span
/// is the GET that the deaf owner left with no answer, admitted at the reading 3. A record that
/// held those sessions quiet would show a former owner that serves as a silent one, which is the
/// reading a takeover asks for.
#[test]
fn a_former_owner_that_serves_again_counts_with_the_owner_heard() {
    let seen = RefCell::new(Vec::new());
    let (told, _) = clocked((40_000, 10_000), |reading, deaf, held| {
        // The first owner is deaf to the second GET; the second owner serves from the opening
        // behind it; and the first serves again from the reading ahead of the fourth GET.
        deaf.set(reading == 3 || reading == 4);
        held.later.set((5..8).contains(&reading));
        seen.borrow_mut().push(held.at.get());
    });
    let clock: Vec<_> = seen
        .borrow()
        .iter()
        .map(|at| at - seen.borrow()[0])
        .collect();
    let record = bounded(&told);
    let [no_answer, no_session, heard, refused, quiet] = spans(&record);
    assert_eq!((no_answer, refused, quiet), (Some(2), Some(0), Some(1)));
    let sessions = no_session.filter(|sessions| *sessions >= 2);
    assert_eq!(heard, sessions.map(|sessions| sessions + 1), "{told:?}");
    let deaf = run(1, [booted(clock[3]), booted(clock[3])]);
    let deaf: Value = serde_json::from_str(&deaf).unwrap();
    assert_eq!(record["quiet_last"], deaf, "{told:?}");
    let tenures = record["tenures"].as_array().map(Vec::len);
    assert_eq!(tenures, Some(2), "the two tenures that answered: {told:?}");
    let last = record["owner_heard_last"]["boot_us"].as_u64();
    assert!(
        last > Some(clock[8]),
        "behind the former owner's return: {told:?}"
    );
}

/// A run of quiet spans that an answer breaks, and that begins again. The owner is deaf to the
/// reader's second GET and to the opening behind it, hears again and answers the third GET, and is
/// deaf from the fourth GET on. The record counts every quiet span under `quiet`, and `quiet_last`
/// holds the last run alone: the fourth GET, admitted at the reading 9, and each opening behind it,
/// one at each reading from 11 to the last ahead of the reader's end, with the instants ahead of
/// the first and of the last of them. A count that never started anew would hold the two quiet
/// spans ahead of the answer as well, and would date the run from the reading 3. The opening that
/// became active is the one at the reading 6.
#[test]
fn a_run_of_quiet_spans_that_an_answer_breaks_begins_again() {
    let seen = RefCell::new(Vec::new());
    let (told, _) = clocked((40_000, 10_000), |reading, deaf, held| {
        deaf.set((3..6).contains(&reading) || reading >= 9);
        seen.borrow_mut().push(held.at.get());
    });
    let clock: Vec<_> = seen
        .borrow()
        .iter()
        .map(|at| at - seen.borrow()[0])
        .collect();
    // The reader's last reading is the one at which its time has passed, and admits nothing.
    let admitted = clock.len() - 2;
    assert!(admitted >= 11, "the readings of the scene: {clock:?}");
    let openings = (admitted - 10) as u64;
    let record = bounded(&told);
    let counts = [
        Some(2),
        Some(1 + openings),
        Some(0),
        Some(0),
        Some(3 + openings),
    ];
    assert_eq!(spans(&record), counts, "{told:?}");
    let last = run(1 + openings, [booted(clock[9]), booted(clock[admitted])]);
    let last: Value = serde_json::from_str(&last).unwrap();
    assert_eq!(record["quiet_last"], last, "{told:?}");
    let opened: Value = serde_json::from_str(&booted(clock[6])).unwrap();
    assert_eq!(record["opened_last"], opened, "{told:?}");
}
