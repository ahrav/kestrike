//! The exercise's client cases over the kernel's UDP socket, for a client on a third host beside the two
//! owner hosts of a takeover: `fill` and `check` of the module above, with their words and their rules,
//! over a socket in the place of a bound card; a `check` that can ask a former owner as well; and
//! `load`, which keeps writing to one owner across a nomination. All three are ignored by default. The
//! plain cases of the modules below run the same code against the module's simulated owner, over its link
//! and behind sockets on the loopback address. The module `reader` below holds a fourth ignored case,
//! which asks one owner for the filled keys until that owner is silent; its own text states its words,
//! its lines and what `check`, `load` and it need to run at one time on one host.
//!
//! The client needs no card and no `kestrike-bind`. It speaks the owner's wire through [`udp::KernelUdp`],
//! from the one port that `KESTRIKE_LISTEN` names. An owner takes a client's datagram at its own base
//! port alone, from the client's address and one of the eight ports from the client's base port, and
//! answers to that base port from eight ports of its own, so the owner's configuration names this client
//! as it names any other, `client.<n> = <principal>@<address>:<port>`.
//!
//! ```text
//! env KESTRIKE_LISTEN=ADDRESS:PORT KESTRIKE_PEER=OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     [KESTRIKE_EXERCISE_FIRST_KEY=N] [KESTRIKE_EXERCISE_PASSES=N] [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::third_host::fill --nocapture
//! env KESTRIKE_LISTEN=ADDRESS:PORT KESTRIKE_PEER=SERVING-OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_BYTES=N KESTRIKE_EXERCISE_GENERATION=N \
//!     KESTRIKE_OPEN_LINE=FILE KESTRIKE_EXERCISE_ARM=former KESTRIKE_FORMER=FORMER-OWNER-ADDRESS \
//!     KESTRIKE_FORMER_DEADLINE_MS=N [KESTRIKE_EXERCISE_PLACE=ahead|inside|behind] [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::third_host::check --nocapture
//! env KESTRIKE_LISTEN=ADDRESS:PORT KESTRIKE_PEER=OWNER-ADDRESS KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_FIRST_KEY=N KESTRIKE_EXERCISE_BYTES=N \
//!     KESTRIKE_EXERCISE_GENERATION=N KESTRIKE_EXERCISE_CHECKED_KEYS=N [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::third_host::load --nocapture
//! ```
//!
//! # The words
//!
//! `KESTRIKE_PRINCIPAL_KEYS`, `KESTRIKE_CLIENT`, `KESTRIKE_OPEN_LINE` and the `KESTRIKE_EXERCISE_*` words
//! of the module above keep their meaning and their refusals; `KESTRIKE_MAPPINGS` is not read.
//!
//! - `KESTRIKE_LISTEN` is the client's own address and base port, as the owner's configuration names
//!   them for the client's index. `load` and `check` can run at one time on one host, as two clients of
//!   the owner: each has an index of its own (`KESTRIKE_CLIENT`), its line of the key file, its `client.<n>`
//!   line and a `KESTRIKE_LISTEN` of its own. An owner gives each client the eight ports from its base
//!   port and refuses a configuration in which two clients' address and ports overlap, so two clients
//!   on one address stand eight ports apart or more.
//! - `KESTRIKE_PEER` is the address of the owner the case asks, at the module's owner port
//!   ([`OWNER_PORT`]): for `check` the serving owner, which behind a takeover is the successor, and for
//!   `load` the owner it keeps writing to, which in a takeover is the former owner.
//! - `KESTRIKE_EXERCISE_ARM` is the arm of the exercise as `check` sees it, `former` or `sibling`. In
//!   the arm `former` the check asks a former owner as well. In the sibling's arm it asks nothing of one
//!   and reads neither of the next two words.
//! - `KESTRIKE_FORMER` is the former owner's address, at the same port. The check is the same client to
//!   both owners: one index and one line of the one key file.
//! - `KESTRIKE_FORMER_DEADLINE_MS`, from 1 to 600,000, bounds each GET that is asked of the former owner
//!   by itself, and the opening of the session with it by itself. It does not bound them together: a
//!   check of `n` keys can ask the former owner for `n` + 1 deadlines, and `asked_ms` says how long it
//!   did.
//! - `KESTRIKE_EXERCISE_PLACE`, where it is set, is the place of the check in its exercise: `ahead` of
//!   the cut, `inside` it or `behind` the restore. The check prints it and judges nothing by it.
//! - `KESTRIKE_EXERCISE_CHECKED_KEYS`, for `load`, is the count of the keys that the exercise's check
//!   reads, from key 0. The load refuses a first key below it ahead of its first PUT, so the keys of the
//!   load and of the check are disjoint. `load` writes until it is asked to stop and refuses a
//!   `KESTRIKE_EXERCISE_PASSES` other than 1.
//!
//! # The lines
//!
//! Each line below goes to standard output in one write, a line feed ahead of its tag as the `RESULT`
//! line has: the tag and one JSON object, or `INSTANT load`, two words. The close report, the closing
//! line of a fill and the words of a session that did not open go to standard error. Each time a line
//! states is of the host's boot clock (`CLOCK_BOOTTIME`), in nanoseconds, under a name that ends in
//! `boot_ns`; `realtime_ns` alone is of the time of day. Each answer of an owner stands under the
//! `tenure` of the session that gave it, `g.a`, so an answer of an earlier child of an owner is not
//! taken for one of its newest; `null` where no session opened.
//!
//! - `CLOCK {"case","at","boot_ns","realtime_ns","span_ns"}`: every case, first with `at` `start` and
//!   last with `at` `end`, at every end of the case: a case that fails writes it behind its panic's
//!   message. The boot clock is read, then the time of day, then the boot clock again:
//!   `boot_ns` is the first reading and `span_ns` what lies between the two, so the time of day was read
//!   inside that span. The line states no error of the time of day and joins no time with another
//!   host's; whoever does brings each clock's error.
//! - `PATH {"case","role","owner","tenure","out","home","longest_out","longest_home","cut","aside",
//!   "other_sources","unsent_bytes"}`: one for each owner a case asked. `out` is `whole` where a PUT of
//!   an object with a whole fragment ended published and the kernel took a datagram of 8,400 bytes, the
//!   wire's longest frame, toward the owner. `home` is `whole` where a read of such an object gave bytes
//!   and a datagram of a whole DATA frame came from the owner. Each is `unshown` otherwise, so a
//!   handshake's short datagrams show neither way, a fill shows the way out alone and a check the way
//!   home alone. `cut` counts the owner's datagrams that were longer than their buffer, `aside` those
//!   that came while the other owner was asked, and `other_sources` the datagrams of no listed owner.
//!   `unsent_bytes` is the length of the first datagram that the kernel refused as too long for the
//!   path, `null` where every datagram left.
//! - `UNREACHABLE {"place","arm","keys","serving","former"}`: `check`, once, right ahead of `RESULT`.
//!   `keys` is the first and the last key. `serving` is `{"owner","tenure","read","exact","missed",
//!   "reason_code"}`: the keys that were read, the check reading no key behind the first that fails a
//!   rule, those that read with exact bytes and those that missed, and the reason code of the serving
//!   owner's part alone. `former` is `null` in the sibling's arm and else `{"owner","opened","tenure",
//!   "tenure_moved","asked","hit","miss","refused","unrouted","silent","refused_by","get_deadline_ms",
//!   "asked_ms"}`: whether a session opened, the keys asked, the answers by kind, each status a read was
//!   turned down with, the deadline of each GET and the span from the opening to the last answer.
//! - `RESULT {...}`: `check`, with the six members of the module above and three further reason codes,
//!   `check:former-hit`, `check:tenure` and `check:former-tenure`.
//! - `INSTANT load`: `load`, behind the first PUT that the owner published and ahead of the next PUT.
//! - `LOAD {"owner","keys","puts","published","refused","unanswered","last_published",
//!   "next_unpublished","first_unpublished","published_again"}`: `load`, ahead of its closing `CLOCK`
//!   line. A PUT is `{"key","generation","tenure","outcome","start_boot_ns","end_boot_ns"}`, its end
//!   the turn at which the client read its outcome, or `null`. `last_published` is the last PUT of the
//!   whole load that the owner published; `next_unpublished` the first behind it that was not;
//!   `first_unpublished` the first of the whole load that was not; and `published_again` the count of
//!   PUTs that were published behind one that was not. Where that count is above 0, `last_published`
//!   lies behind `first_unpublished`.
//!
//! # What each case does
//!
//! `fill` is the fill of the module above: the same load, the same three ends and the same closing
//! line, less its words on a port's stop, since no port stands under a socket. It prints its `PATH`
//! line and passes as that fill does.
//!
//! `check` reads each key through the serving owner by the rules of the check above and then, in the
//! arm `former` and behind a read that the serving owner answered with a key's bytes or with a miss,
//! turns the socket to the former owner and asks it for each key. Where the serving owner answered no
//! read, the former owner is asked nothing and its counts stand at 0. Each GET states no metadata, as
//! the check's own reads do, and waits its deadline. What the former owner gave is one of five kinds:
//!
//! - `hit`: the owner served the key. The read handed out bytes, or the owner named an object for the
//!   key that the read's caps did not take.
//! - `miss`: the owner answered that it holds no live object for the key.
//! - `refused`: the owner turned the read down with a status, which `refused_by` names.
//! - `unrouted`: the client's own session or route did not admit the GET, or ended it. It is no answer
//!   of the former owner: the client itself did not send the GET, or ended it.
//! - `silent`: nothing decided the GET inside its deadline. Where no session opened inside the deadline,
//!   each key is silence and `opened` is false.
//!
//! A hit fails the check as `check:former-hit`, whatever the serving owner gave; the four other kinds
//! fail nothing. A check whose former owner's answers all read `unrouted` or `silent` therefore shows
//! no refusal by that owner: it shows that the owner served no key to this client inside the deadline,
//! and the counts say which. A line names one tenure for an owner's answers. Where a session stands
//! under another tenure behind its last request than ahead of its first, the check ends with a reason of
//! its own: `check:tenure` for the serving owner, and `check:former-tenure` for a former owner's in a
//! check that would else pass. As in the check above, the value of `ok` fails no case: `check` passes
//! where it printed its lines and every datagram left whole. It installs no handler: no port stands
//! under it, so a `SIGTERM` ends it as it ends any process.
//!
//! `load` PUTs its keys in order, pass behind pass at the next generation, and goes on behind a PUT that
//! was not published. A PUT ends `published`, `refused` by a status of the owner, or `unanswered`: the
//! client held no session or no slot for it, or no answer settled it, which the client decides once its
//! resends are spent. Behind a PUT that drew no answer, or that the owner refused as of another session,
//! the load asks for a fresh session before its next PUT, since the owner's process may be another than
//! the one its session was opened with; each PUT states the tenure it was sent under. The load stops
//! at a `SIGTERM`, under the handler of the fill above: the flag is read right ahead of each PUT, and
//! the PUT in flight ends. It passes where it printed its lines, the owner published a PUT and every
//! datagram left whole. A load whose session does not open at its start writes nothing and fails.
//!
//! No datagram of a case leaves in IP fragments. Where the kernel refuses one as too long for the path,
//! a fill and a load end as at a PUT that was not published or at the next PUT, the `PATH` line holds
//! the length, and the case fails behind its lines with a line that names the length and the owner.
//!
//! # What the cases do not show
//!
//! - No run on a host: no run of a case against an owner of the product is recorded. The plain cases
//!   run against the module's simulated owner, over its link and, through a relay that answers from
//!   eight ports, over sockets on the loopback address.
//! - Nothing of a network card on the client's side: the kernel's stack carries the datagrams, and no
//!   queue, offload or driver of a bound card is reached.
//! - Nothing of the client library's own routing between owners. Each owner is asked by a client of its
//!   own with shard routes of its own, so a check does not show which owner a client of the product
//!   would ask, and a former owner's ownership frames move no route but its own client's.
//! - No path shorter than a frame: the loopback address carries every frame, so the refusal of a
//!   datagram is shown on one longer than any IPv4 datagram. A path whose router drops a frame and
//!   sends no answer leaves the kernel nothing to refuse by: the PUT is then unanswered, `out` reads
//!   `unshown`, and no line names a length.
//! - No session under a second tenure: the simulated owner has one, so `check:tenure` is held by the
//!   rule's own case and by no run of a check.
//! - A burst of the owner above the socket's receive buffer is lost and resent by the engine; the cases
//!   set no buffer size.

mod loopback;
mod plain;
mod reader;
mod udp;

use std::net::{Ipv4Addr, SocketAddrV4};

use self::udp::{Carried, KernelUdp};
use super::*;
use crate::net::fetch::{Decider, Terminal};
use crate::net::{FLOWS, HEADER_LEN, MAX_DATAGRAM};

/// Nanoseconds of the host's clock `clock`.
fn clock_ns(clock: libc::clockid_t) -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the out-parameter is one `timespec` that outlives the call.
    let read = unsafe { libc::clock_gettime(clock, &raw mut time) };
    assert_eq!(read, 0, "the host's clock reads");
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// One reading of the host's boot clock and one of its time of day, side by side: the boot clock is read
/// ahead of the time of day and behind it, and `span_ns` is what lies between those two readings, so the
/// time of day was read inside `boot_ns..=boot_ns + span_ns` of the boot clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    boot_ns: u64,
    realtime_ns: u64,
    span_ns: u64,
}

impl Reading {
    fn taken() -> Self {
        let boot_ns = clock_ns(libc::CLOCK_BOOTTIME);
        let realtime_ns = clock_ns(libc::CLOCK_REALTIME);
        let span_ns = clock_ns(libc::CLOCK_BOOTTIME) - boot_ns;
        Self {
            boot_ns,
            realtime_ns,
            span_ns,
        }
    }

    /// The object of the `CLOCK` line of `case` at its `at`, `start` or `end`. It states no error of the
    /// time of day and joins no time with another host's.
    fn stated(&self, case: &str, at: &str) -> Value {
        json!({
            "case": case,
            "at": at,
            "boot_ns": self.boot_ns,
            "realtime_ns": self.realtime_ns,
            "span_ns": self.span_ns,
        })
    }
}

/// The pump of a case over the kernel's socket: its clock is the host's boot clock, counted in
/// microseconds from `origin_ns`, so a time the case prints is `origin_ns` and a count of the pump.
struct Booted {
    origin_ns: u64,
}

impl Booted {
    /// The nanoseconds of the boot clock at `us` of the pump's clock.
    fn boot_ns(&self, us: u64) -> u64 {
        self.origin_ns + us * 1_000
    }
}

impl<'m, D: Datagrams<'m>> Pump<'m, D> for Booted {
    fn now_us(&self) -> u64 {
        Booted::now_us(self)
    }

    fn turn(&mut self, client: &mut Client<'m, D>) {
        let now_us = Booted::now_us(self);
        client.poll(now_us);
    }

    fn idle(&mut self, quiet_us: u64) {
        std::thread::sleep(Duration::from_micros(quiet_us));
    }
}

/// Writes the line `tag` with `object` to `out` in one call and flushes it, a line feed ahead of the tag
/// as the `RESULT` line has, so the tag opens a line behind whatever stood on the stream.
fn lined(out: &mut impl std::io::Write, tag: &str, object: &Value) -> std::io::Result<()> {
    out.write_all(format!("\n{tag} {object}\n").as_bytes())?;
    out.flush()
}

/// The `(g, a)` of `client`'s active session, `None` where none is active.
fn tenure_of<D>(client: &Client<'_, D>) -> Option<(u64, u32)> {
    let tenure = client.observe().active?.tenure;
    Some((tenure.generation.get(), tenure.epoch.get()))
}

/// A tenure as a line states it, `g.a`, and `null` for none.
fn tenure_stated(tenure: Option<(u64, u32)>) -> Value {
    tenure.map_or(Value::Null, |(g, a)| Value::String(format!("{g}.{a}")))
}

impl Booted {
    /// Microseconds of the boot clock since the pump's origin.
    fn now_us(&self) -> u64 {
        (clock_ns(libc::CLOCK_BOOTTIME) - self.origin_ns) / 1_000
    }
}

/// Where a check stands in its exercise: ahead of the cut, inside it, or behind the restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Ahead,
    Inside,
    Behind,
}

impl Place {
    const ALL: [Self; 3] = [Self::Ahead, Self::Inside, Self::Behind];

    fn word(self) -> &'static str {
        match self {
            Self::Ahead => "ahead",
            Self::Inside => "inside",
            Self::Behind => "behind",
        }
    }
}

/// The arm of an exercise as its check sees it: one that asks a former owner, at its address and to a
/// deadline, or the sibling, which asks nothing of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    Former { owner: Ipv4Addr, deadline_us: u64 },
    Sibling,
}

impl Arm {
    fn word(self) -> &'static str {
        match self {
            Self::Former { .. } => "former",
            Self::Sibling => "sibling",
        }
    }
}

/// The longest deadline of one ask of a former owner, in milliseconds: ten minutes.
const DEADLINE_MS_MAX: u64 = 600_000;

/// What `check` takes beside the words of the check above: its arm and, where one is named, its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asking {
    arm: Arm,
    place: Option<Place>,
}

impl Asking {
    /// The arm and the place that the words of `word` name. The sibling's arm reads neither the former
    /// owner's address nor its deadline.
    ///
    /// # Errors
    ///
    /// The refusal's line, by the word's name: an arm that is unset or is neither word, a former owner's
    /// address that is unset or is no IPv4 address, a deadline that is unset or is no whole number of
    /// milliseconds from 1 to [`DEADLINE_MS_MAX`], and a place that is set and is none of the three.
    fn of(word: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let set = |name: &str| word(name).ok_or_else(|| format!("{name} is not set"));
        let arm = match set("KESTRIKE_EXERCISE_ARM")?.as_str() {
            "sibling" => Arm::Sibling,
            "former" => {
                let owner = set("KESTRIKE_FORMER")?;
                let owner = (owner.parse())
                    .map_err(|_| format!("KESTRIKE_FORMER={owner} is no IPv4 address"))?;
                let deadline = set("KESTRIKE_FORMER_DEADLINE_MS")?;
                let deadline_ms = match deadline.parse::<u64>() {
                    Ok(ms) if (1..=DEADLINE_MS_MAX).contains(&ms) => ms,
                    _ => {
                        return Err(format!(
                            "KESTRIKE_FORMER_DEADLINE_MS={deadline} is no whole number from 1 to \
                             {DEADLINE_MS_MAX}"
                        ));
                    }
                };
                Arm::Former {
                    owner,
                    deadline_us: deadline_ms * 1_000,
                }
            }
            other => {
                return Err(format!(
                    "KESTRIKE_EXERCISE_ARM={other} is neither former nor sibling"
                ));
            }
        };
        let place = match word("KESTRIKE_EXERCISE_PLACE") {
            None => None,
            Some(text) => Some(
                (Place::ALL.into_iter())
                    .find(|place| place.word() == text)
                    .ok_or_else(|| {
                        format!(
                            "KESTRIKE_EXERCISE_PLACE={text} is none of ahead, inside and behind"
                        )
                    })?,
            ),
        };
        Ok(Self { arm, place })
    }
}

/// The client's own address and base port, from `KESTRIKE_LISTEN` as `word` gives it.
///
/// # Errors
///
/// The refusal's line for a word that is unset or is no `IPV4:PORT`.
fn listening(word: &dyn Fn(&str) -> Option<String>) -> Result<SocketAddrV4, String> {
    let text = word("KESTRIKE_LISTEN").ok_or("KESTRIKE_LISTEN is not set")?;
    (text.parse()).map_err(|_| format!("KESTRIKE_LISTEN={text} is no IPV4:PORT"))
}

/// Keeps a session of `client` asked for until one is active or `deadline_us` passed, and says whether
/// one is. An opening that spent its resends is asked for again, so an owner that answers late inside
/// the deadline still opens one.
fn session_inside<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    deadline_us: u64,
) -> bool {
    let begun = pump.now_us();
    loop {
        match client.state() {
            SessionState::Active if client.observe().active.is_some() => return true,
            SessionState::Opening => {}
            _ => client.session(pump.now_us()),
        }
        if pump.now_us() - begun >= deadline_us {
            return false;
        }
        pump.turn(client);
    }
}

/// A client of `who`, the principal and the key of the carried key file, toward the owner `transport`
/// asks, with no session asked for. A GET of this client that draws no answer stands to a wait of
/// `deadline_us`: its resends do not run out ahead of it, since each of them waits at least one retry
/// interval.
///
/// # Panics
///
/// Where the client's initialization is refused, with the cause: that is a fault of the case's own
/// memory and no silence of an owner, so no caller counts it as one.
fn waiting_client<'m, D: Datagrams<'m>>(
    (principal, key): (u32, [u8; crate::net::KEY_LEN]),
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    transport: D,
    deadline_us: u64,
) -> Client<'m, D> {
    let fixture = client_config(0);
    let resends = deadline_us / fixture.fetch.retry_us + 1;
    let config = ClientConfig {
        principal,
        fetch: crate::net::fetch::FetchConfig {
            attempts: u32::try_from(resends).unwrap_or(u32::MAX),
            ..fixture.fetch
        },
        ..fixture
    };
    let memory = ClientMemory {
        receive: view,
        releases,
        requests: RequestTable::new(SLOTS, 1, SLOTS),
        sources: Box::default(),
        routes: crate::net::client_tests::routes(),
    };
    let entry = KeyEntry {
        principal,
        key: &key,
    };
    let mut budget = EngineBudget::new(1 << 24);
    Client::initialize(config, memory, transport, &[entry], EPOCH, &mut budget).unwrap_or_else(
        |refusal| {
            panic!(
                "the client's initialization was refused: {:?}",
                refusal.error
            )
        },
    )
}

/// A client of `who` toward the owner `transport` asks ([`waiting_client`]), with a session that opened
/// inside `deadline_us`; or the transport back where none opened.
///
/// # Panics
///
/// As [`waiting_client`].
fn persistent_client<'m, D: Datagrams<'m>>(
    who: (u32, [u8; crate::net::KEY_LEN]),
    view: &'m PacketPool<'m>,
    releases: &'m Releases,
    transport: D,
    pump: &mut impl Pump<'m, D>,
    deadline_us: u64,
) -> Result<Client<'m, D>, Box<D>> {
    let mut client = waiting_client(who, view, releases, transport, deadline_us);
    match session_inside(&mut client, pump, deadline_us) {
        true => Ok(client),
        false => Err(Box::new(client.close(pump.now_us()).1)),
    }
}

/// What a former owner gave one GET.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// The owner served the key: the read handed out bytes, or the owner named an object for it.
    Hit,
    /// The owner answered that it holds no live object for the key.
    Miss,
    /// The owner turned the read down with this status.
    Refused(Status),
    /// The client's own session or route did not admit the GET, or ended it: the session was gone, or an
    /// ownership frame had raised the route above the session's tenure.
    Unrouted,
    /// Nothing decided the GET inside its deadline.
    Silent,
}

/// The answer that `terminal` states for a GET of which `took` says whether a fragment was handed out.
/// A read that ended as too large for its caps is a hit: an owner gives that status for an object it
/// holds, so it named an object for the key though it handed out no byte. The cases here cancel no GET
/// that they classify, so a GET that the client cancelled is one whose manifest passed the request's
/// caps, which names an object as well.
fn answered(terminal: &Terminal, took: bool) -> Answer {
    match (terminal.outcome, terminal.decided_by) {
        (Outcome::Complete | Outcome::Incomplete(_), _) => Answer::Hit,
        _ if took => Answer::Hit,
        (Outcome::Failed(Status::TooLarge), _) | (_, Decider::Cancel) => Answer::Hit,
        (Outcome::Missing, _) => Answer::Miss,
        (_, Decider::Session) => Answer::Unrouted,
        (_, Decider::Wait) => Answer::Silent,
        (Outcome::Pressure(status) | Outcome::Failed(status), Decider::Owner) => {
            Answer::Refused(status)
        }
    }
}

/// Asks the owner of `client` for key `n` once, with no metadata as [`read`] asks, and gives what it
/// gave inside `deadline_us`. The GET waits `deadline_us`, so the client ends one that draws no answer
/// there; a GET that the client has not ended at twice the deadline is cancelled and is silence.
fn ask<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    n: u8,
    deadline_us: u64,
) -> Answer {
    let begun = pump.now_us();
    let id = loop {
        match client.get(key(n), 0, BODY_CAP as u32, pump.now_us(), deadline_us) {
            Ok(id) => break id,
            Err(GetRefused::NoSession | GetRefused::Unrouted) => return Answer::Unrouted,
            Err(_) if pump.now_us() - begun >= deadline_us => return Answer::Silent,
            Err(_) => pump.turn(client),
        }
    };
    let (mut took, mut cancelled) = (false, false);
    let terminal = loop {
        pump.turn(client);
        while let Some(fragment) = client.take(id) {
            took = true;
            drop(fragment);
        }
        if let Some(terminal) = client.terminal(id) {
            break terminal;
        }
        if !cancelled && pump.now_us() - begun >= 2 * deadline_us {
            client.cancel(id);
            cancelled = true;
        }
    };
    let retiring = pump.now_us();
    while !client.retire(id) && pump.now_us() - retiring < deadline_us {
        pump.turn(client);
    }
    match cancelled && !took {
        true => Answer::Silent,
        false => answered(&terminal, took),
    }
}

/// A former owner's answers by kind, with how often and how long it was asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Former {
    /// Whether a session with the former owner opened inside the deadline.
    opened: bool,
    /// The tenure of the session that answered, `None` where none opened.
    tenure: Option<(u64, u32)>,
    /// Whether the client's session stood under another tenure behind the last ask than ahead of the
    /// first, so that `tenure` does not say under which of the two an answer came.
    moved: bool,
    asked: u32,
    hit: u32,
    miss: u32,
    refused: u32,
    unrouted: u32,
    silent: u32,
    /// Each status the owner turned a read down with, once, in the order of its first read.
    refused_by: Vec<Status>,
    /// The span of the pump's clock from the opening of the session to the last answer.
    asked_us: u64,
}

impl Former {
    fn count(&mut self, answer: Answer) {
        self.asked += 1;
        match answer {
            Answer::Hit => self.hit += 1,
            Answer::Miss => self.miss += 1,
            Answer::Unrouted => self.unrouted += 1,
            Answer::Silent => self.silent += 1,
            Answer::Refused(status) => {
                self.refused += 1;
                if !self.refused_by.contains(&status) {
                    self.refused_by.push(status);
                }
            }
        }
    }
}

/// Asks the former owner that `transport` asks for each key of `load`, each to `deadline_us`, through a
/// client of `who` whose session is given `deadline_us` to open, and hands the transport back. Where no
/// session opens, each key is silence: the owner gave the deadline nothing. The close report, or the
/// words of a session that did not open, go to `kept`.
fn former_pass<'m, D: Datagrams<'m>>(
    who: (u32, [u8; crate::net::KEY_LEN]),
    (view, releases): (&'m PacketPool<'m>, &'m Releases),
    transport: D,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    deadline_us: u64,
    kept: &mut Vec<String>,
) -> (Former, D) {
    let began = pump.now_us();
    let mut former = Former::default();
    let transport = match persistent_client(who, view, releases, transport, pump, deadline_us) {
        Ok(mut client) => {
            (former.opened, former.tenure) = (true, tenure_of(&client));
            for n in load.numbers() {
                former.count(ask(&mut client, pump, n, deadline_us));
            }
            former.moved = moved(former.tenure, tenure_of(&client));
            former.asked_us = pump.now_us() - began;
            let (report, transport) = client.close(pump.now_us());
            kept.push(format!("former: close {report:?}"));
            transport
        }
        Err(transport) => {
            (load.numbers()).for_each(|_| former.count(Answer::Silent));
            former.asked_us = pump.now_us() - began;
            kept.push(format!("former: {}", unopened(None)));
            *transport
        }
    };
    (former, transport)
}

/// Whether a session stands under another tenure at `ended`, behind a client's last request, than at
/// `began`, ahead of its first. A session that is gone at the end is none: no second session answered.
fn moved(began: Option<(u64, u32)>, ended: Option<(u64, u32)>) -> bool {
    ended.is_some_and(|ended| Some(ended) != began)
}

/// What a check counted of its reads through the serving owner, beside its result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Served {
    /// The tenure of the session the reads were answered under, `None` where none opened.
    tenure: Option<(u64, u32)>,
    /// The keys that were read: the check reads no key behind the first that fails a rule.
    read: u32,
    exact: u32,
    missed: u32,
    /// Whether a read ended as the owner's own answer to the key: exact bytes, other bytes or a miss.
    answered: bool,
}

/// The check above for the accepted open `accepted` against `session` and the read of each of `keys`
/// ([`judged`], by the same rules), with the count of the reads by kind.
fn tallied(
    accepted: (Opened, (u64, u32)),
    session: Option<(u64, u32)>,
    kept: &mut Vec<String>,
    keys: impl Iterator<Item = u8>,
    mut read: impl FnMut(u8) -> (Read, u64),
) -> (Checked, Served) {
    let mut served = Served {
        tenure: session,
        ..Served::default()
    };
    let found = judged(accepted, session, kept, keys, |n| {
        let (got, at_us) = read(n);
        served.read += 1;
        served.exact += u32::from(got == Read::Exact);
        served.missed += u32::from(got == Read::Miss);
        served.answered |= !matches!(got, Read::Other(_));
        (got, at_us)
    });
    (found, served)
}

/// [`tallied`] over `client`'s session and its reads of `load`'s keys.
fn served_by<'m, D: Datagrams<'m>>(
    accepted: (Opened, (u64, u32)),
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    load: &Load,
    wait_us: u64,
    kept: &mut Vec<String>,
) -> (Checked, Served) {
    let session = tenure_of(client);
    tallied(accepted, session, kept, load.numbers(), |n| {
        let got = read(client, pump, load, n, wait_us);
        (got, pump.now_us())
    })
}

/// The serving owner's part of a check over `transport`, as the check above runs it under its port: the
/// carried line decides alone where it does not read or is a refused open, a session that does not open
/// is `check:session`, and the keys are read and judged through a session that did. It hands the
/// transport back behind the session's close; the close report, or the words of a session that did not
/// open, go to `kept`.
fn serving_pass<'m, D: Datagrams<'m>>(
    (who, line): ((u32, [u8; crate::net::KEY_LEN]), Option<&OpenLine>),
    (view, releases): (&'m PacketPool<'m>, &'m Releases),
    transport: D,
    pump: &mut impl Pump<'m, D>,
    (load, wait_us): (&Load, u64),
    kept: &mut Vec<String>,
) -> ((Checked, Served), D) {
    let open = match accepted(line) {
        Ok(open) => open,
        Err(found) => return ((found, Served::default()), transport),
    };
    match carried_client(who, view, releases, Box::default(), transport, pump) {
        Ok(mut client) => {
            let (found, served) = served_by(open, &mut client, pump, load, wait_us, kept);
            // One tenure stands for every read of the line: a session that stood under another one
            // behind the reads ends the check with a reason of its own.
            let found = match moved(served.tenure, tenure_of(&client)) {
                true => Checked::failed(found.open, "tenure", found.first_hit_us),
                false => found,
            };
            let (report, transport) = client.close(pump.now_us());
            kept.push(format!("close {report:?}"));
            ((found, served), transport)
        }
        Err((transport, cause)) => {
            kept.push(format!("check: {}", unopened(cause)));
            let found = Checked::failed(Some(open.0.open()), "session", None);
            ((found, Served::default()), *transport)
        }
    }
}

/// The result of a check that asked two owners: `found`, what the serving owner's part gave, unless the
/// former owner served a key, which fails the check as `check:former-hit` whatever the serving owner
/// gave. A former owner's miss, a read it turned down, a GET its client did not admit and its silence
/// leave `found` as it is, and so does the sibling's arm, which has no former owner's answers. A check
/// that would pass, and whose former owner's session stood under two tenures, fails as
/// `check:former-tenure`: its line names one tenure for every answer.
fn over_both(found: Checked, former: Option<&Former>) -> Checked {
    match former {
        Some(former) if former.hit > 0 => {
            Checked::failed(found.open, "former-hit", found.first_hit_us)
        }
        Some(former) if former.moved && found.ok => {
            Checked::failed(found.open, "former-tenure", found.first_hit_us)
        }
        _ => found,
    }
}

/// The object of the `UNREACHABLE` line: the place, the arm, the first and the last key, what the
/// serving owner `serving` gave, with the reason code of its own part, and what the former owner gave,
/// `null` in the sibling's arm. `former` holds the answers of the arm that asks one.
fn unreachable(
    asking: &Asking,
    load: &Load,
    (serving, found, served): (SocketAddrV4, &Checked, &Served),
    former: Option<&Former>,
) -> Value {
    let asked = match (asking.arm, former) {
        (Arm::Former { owner, deadline_us }, Some(former)) => json!({
            "owner": SocketAddrV4::new(owner, OWNER_PORT).to_string(),
            "opened": former.opened,
            "tenure": tenure_stated(former.tenure),
            "tenure_moved": former.moved,
            "asked": former.asked,
            "hit": former.hit,
            "miss": former.miss,
            "refused": former.refused,
            "unrouted": former.unrouted,
            "silent": former.silent,
            "refused_by": former.refused_by.iter().map(|by| format!("{by:?}")).collect::<Vec<_>>(),
            "get_deadline_ms": deadline_us / 1_000,
            "asked_ms": former.asked_us / 1_000,
        }),
        _ => Value::Null,
    };
    json!({
        "place": asking.place.map(Place::word),
        "arm": asking.arm.word(),
        "keys": [load.first, load.first + load.keys - 1],
        "serving": {
            "owner": serving.to_string(),
            "tenure": tenure_stated(served.tenure),
            "read": served.read,
            "exact": served.exact,
            "missed": served.missed,
            "reason_code": found.reason_code,
        },
        "former": asked,
    })
}

/// The bytes of a datagram that carries a whole DATA frame home: the frame's header and one whole
/// fragment.
const DATA_WHOLE: usize = HEADER_LEN + FRAGMENT_LEN as usize;

/// The object of a `PATH` line of `case`: what `udp` counted toward owner `owner` of its list, asked in
/// `role` under `tenure`, and whether a whole frame is shown to have passed in each direction. `out` is
/// `whole` where the caller says a PUT with a whole fragment ended published and the kernel took a
/// datagram of the wire's greatest length toward the owner, and `home` where the caller says a read
/// with a whole fragment ended with its bytes and a datagram of a whole DATA frame came from the owner.
/// Each is `unshown` otherwise: a handshake's short datagrams show neither.
fn path(
    (case, role): (&str, &str),
    tenure: Option<(u64, u32)>,
    (udp, owner): (&KernelUdp, usize),
    (published, read): (bool, bool),
) -> Value {
    let carried = udp.carried(owner);
    let shown = |whole: bool| match whole {
        true => "whole",
        false => "unshown",
    };
    json!({
        "case": case,
        "role": role,
        "owner": udp.owner(owner).to_string(),
        "tenure": tenure_stated(tenure),
        "out": shown(published && carried.longest_out >= MAX_DATAGRAM),
        "home": shown(read && carried.longest_home >= DATA_WHOLE),
        "longest_out": carried.longest_out,
        "longest_home": carried.longest_home,
        "cut": carried.cut,
        "aside": carried.aside,
        "other_sources": udp.strangers(),
        "unsent_bytes": carried.unsent,
    })
}

/// The line a case fails with where the kernel refused a datagram toward an owner of `udp` as too long
/// for the path: the first such datagram's length and its owner. `None` where every datagram left.
fn unsent(udp: &KernelUdp, owners: usize) -> Option<String> {
    (0..owners).find_map(|owner| {
        let bytes = udp.carried(owner).unsent?;
        Some(format!(
            "a datagram of {bytes} bytes toward {} did not leave: the path carries no frame of that \
             length unfragmented, and the client sends no IP fragment",
            udp.owner(owner)
        ))
    })
}

/// The body of `check` over the kernel's socket `udp`, whose list names the serving owner first and, in
/// the arm that asks one, the former owner second. The serving owner's part runs first ([`serving_pass`]).
/// Behind a read that the serving owner answered, the arm that asks a former owner turns the socket to
/// it and asks it for each key ([`former_pass`]); where the serving owner answered no read, the former
/// owner is asked nothing and its counts stand at 0. The body writes a `PATH` line for each owner of the
/// arm, the `UNREACHABLE` line and the `RESULT` line to `out`, in that order, and gives the result and
/// the socket.
///
/// # Errors
///
/// The error of a write to `out`.
fn check_over<'m>(
    udp: KernelUdp,
    room: (&'m PacketPool<'m>, &'m Releases),
    pump: &mut impl Pump<'m, KernelUdp>,
    (load, asking, wait_us): (&Load, &Asking, u64),
    carried: ((u32, [u8; crate::net::KEY_LEN]), Option<&OpenLine>),
    out: &mut impl std::io::Write,
    kept: &mut Vec<String>,
) -> std::io::Result<(Checked, KernelUdp)> {
    let ((found, served), mut udp) = serving_pass(carried, room, udp, pump, (load, wait_us), kept);
    let former = match asking.arm {
        Arm::Sibling => None,
        Arm::Former { deadline_us, .. } if served.answered => {
            udp.ask(1);
            let (former, back) = former_pass(carried.0, room, udp, pump, load, deadline_us, kept);
            udp = back;
            Some(former)
        }
        Arm::Former { .. } => Some(Former::default()),
    };
    let whole = load.bytes >= FRAGMENT_LEN as usize;
    let read = whole && served.exact > 0;
    let serving = path(
        ("check", "serving"),
        served.tenure,
        (&udp, 0),
        (false, read),
    );
    lined(out, "PATH", &serving)?;
    if let Some(former) = &former {
        let read = whole && former.hit > 0;
        let asked = path(("check", "former"), former.tenure, (&udp, 1), (false, read));
        lined(out, "PATH", &asked)?;
    }
    let line = unreachable(
        asking,
        load,
        (udp.owner(0), &found, &served),
        former.as_ref(),
    );
    lined(out, "UNREACHABLE", &line)?;
    let found = over_both(found, former.as_ref());
    printed(out, &found)?;
    Ok((found, udp))
}

/// The closing line of a fill over the kernel's socket, and whether its case passes: the line of the
/// fill above ([`closed`]) less its words on a port's stop, since no port stands under this transport.
fn closed_with_no_port(ended: &Result<Ended, String>, signal: &str) -> (String, bool) {
    let (line, passed) = closed(ended, signal, Ok(()));
    let load = line
        .strip_suffix("; the port's DMA stop is proven")
        .expect("the closing line's words on a proven stop");
    (load.to_owned(), passed)
}

/// The body of `fill` over the kernel's socket `udp`, toward its first owner: the load of the fill above
/// ([`loaded`], with its three ends), its `PATH` line to `out`, and the count of the passes that
/// published whole, the close report and the closing line to `kept`. It gives whether the fill passes,
/// and the socket. A fill whose session did not open does not pass; its closing line says so.
///
/// # Errors
///
/// The error of a write to `out`.
fn fill_over<'m>(
    udp: KernelUdp,
    (view, releases, sources): (&'m PacketPool<'m>, &'m Releases, Box<[SourceSlot<'m>]>),
    pump: &mut impl Pump<'m, KernelUdp>,
    (load, who): (&Load, (u32, [u8; crate::net::KEY_LEN])),
    waits: (u64, u64),
    (asked, signal): (impl Fn() -> bool, fn() -> &'static str),
    (out, kept): (&mut impl std::io::Write, &mut Vec<String>),
) -> std::io::Result<(bool, KernelUdp)> {
    let (ended, tenure, published, udp) =
        match carried_client(who, view, releases, sources, udp, pump) {
            Ok(mut client) => {
                let tenure = tenure_of(&client);
                let mut whole = 0u32;
                let ended = loaded(&mut client, pump, load, waits, asked, |_, _| whole += 1);
                let (report, udp) = client.close(pump.now_us());
                kept.push(format!("fill: passes published whole: {whole}"));
                kept.push(format!("close {report:?}"));
                let published = whole > 0 || matches!(ended, Ok(Ended::Asked { last: Some(_) }));
                (ended, tenure, published, udp)
            }
            Err((udp, cause)) => {
                let none = Err(format!("fill: {}", unopened(cause)));
                (none, None, false, *udp)
            }
        };
    let (line, passed) = closed_with_no_port(&ended, signal());
    kept.push(line);
    let whole = published && load.bytes >= FRAGMENT_LEN as usize;
    lined(
        out,
        "PATH",
        &path(("fill", "serving"), tenure, (&udp, 0), (whole, false)),
    )?;
    Ok((passed, udp))
}

/// How a PUT of a load ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PutEnd {
    /// The owner published it.
    Published,
    /// The owner answered that it did not publish, with this status.
    Refused(Status),
    /// No answer settled it: the client held no session or no slot for it, no outcome came inside its
    /// wait, or its outcome is one the owner did not state.
    Unanswered,
}

/// One PUT of a load: its key and generation, the tenure of the session it was sent under, how it
/// ended with the outcome's words, and its start and its end on the pump's clock. The end is the turn at
/// which the client read the outcome, ahead of the PUT's retire.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Timed {
    key: u8,
    generation: u64,
    tenure: Option<(u64, u32)>,
    end: PutEnd,
    outcome: String,
    start_us: u64,
    end_us: u64,
}

/// One PUT of the object of key `n` at `generation`, `bytes` long, through `client`, timed on the pump's
/// clock, to its end and through its retire, whatever its end: a load goes on behind it, so a PUT that
/// did not publish is retired as well, an `Unknown` one behind the client's leave to abandon it. A PUT
/// that has no outcome at twice its wait is cancelled and is unanswered.
fn put_timed<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    (n, generation): (u8, u64),
    bytes: usize,
    wait_us: u64,
) -> Timed {
    let start_us = pump.now_us();
    let tenure = tenure_of(client);
    let timed = |end: PutEnd, outcome: String, end_us: u64| Timed {
        key: n,
        generation,
        tenure,
        end,
        outcome,
        start_us,
        end_us,
    };
    let body = object(n, generation, bytes);
    let id = match client.put(key(n), CacheVersion(generation), start_us, wait_us) {
        Ok(id) => id,
        Err(refused) => {
            return timed(PutEnd::Unanswered, format!("{refused:?}"), pump.now_us());
        }
    };
    let mut count = FragmentGeometry::fragments(body.len() as u64);
    let (mut prepared, mut next, mut fault) = (false, 0, None);
    let outcome = loop {
        if let Some(outcome) = client.put_outcome(id) {
            break Some(outcome);
        }
        if pump.now_us() - start_us >= wait_us.saturating_mul(2) {
            break None;
        }
        if !prepared {
            match client.prepare(id, 0, body.len() as u32, PUT_TTL_MS) {
                Ok(()) => prepared = true,
                Err(PrepareRefused::Phase) => {}
                Err(refused) => {
                    fault = Some(format!("{refused:?}"));
                    break None;
                }
            }
        }
        if let Some(first) = client.put_first(id).filter(|_| prepared) {
            count = FragmentGeometry::cut_fragments(first, body.len() as u64);
            match supplied(&body, first, next, |index, piece| {
                client.supply(id, index, piece)
            }) {
                Ok(supplied) => next = supplied,
                Err(refused) => {
                    fault = Some(refused);
                    break None;
                }
            }
        }
        pump.turn(client);
    };
    let end_us = pump.now_us();
    let (end, words) = match outcome {
        Some(UploadOutcome::Published) => {
            let words = put_result(UploadOutcome::Published, next, count).err();
            (
                PutEnd::Published,
                words.unwrap_or_else(|| "Published".to_owned()),
            )
        }
        Some(UploadOutcome::Failed(status)) => {
            (PutEnd::Refused(status), format!("Failed({status:?})"))
        }
        Some(other) => (PutEnd::Unanswered, format!("{other:?}")),
        None => {
            client.cancel(id);
            let words = fault.unwrap_or_else(|| "no outcome inside twice its wait".to_owned());
            (PutEnd::Unanswered, words)
        }
    };
    while !client.retire(id) && pump.now_us() - end_us < PATIENCE_US {
        let _ = client.abandon(id);
        pump.turn(client);
    }
    timed(end, words, end_us)
}

/// The count of a load's PUTs by their ends, with the PUTs that bound what the owner published.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Tally {
    puts: u64,
    published: u64,
    refused: u64,
    unanswered: u64,
    /// The last PUT of the load that the owner published.
    last_published: Option<Timed>,
    /// The first PUT behind `last_published` that was not published.
    next_unpublished: Option<Timed>,
    /// The first PUT of the whole load that was not published.
    first_unpublished: Option<Timed>,
    /// The PUTs that were published behind one that was not.
    published_again: u64,
}

impl Tally {
    fn count(&mut self, put: Timed) {
        self.puts += 1;
        match put.end {
            PutEnd::Published => {
                self.published += 1;
                self.published_again += u64::from(self.first_unpublished.is_some());
                (self.last_published, self.next_unpublished) = (Some(put), None);
                return;
            }
            PutEnd::Refused(_) => self.refused += 1,
            PutEnd::Unanswered => self.unanswered += 1,
        }
        self.first_unpublished.get_or_insert_with(|| put.clone());
        self.next_unpublished.get_or_insert(put);
    }
}

/// The longest a load waits for a fresh session behind a PUT that drew no answer, in microseconds: above
/// the time an opening takes to spend its resends, so a load that waited it has an opening that ended.
const REOPEN_US: u64 = 100_000;

/// Asks for a fresh session beside the one `client` holds and turns until one is activated, the opening
/// ended or [`REOPEN_US`] passed. The session the client holds stands until a fresh one is active.
fn reopened<'m, D: Datagrams<'m>>(client: &mut Client<'m, D>, pump: &mut impl Pump<'m, D>) {
    let (begun, before) = (pump.now_us(), client.observe().activations);
    client.session(begun);
    while client.state() == SessionState::Opening
        && client.observe().activations == before
        && pump.now_us() - begun < REOPEN_US
    {
        pump.turn(client);
    }
}

/// Keeps writing `load`'s keys through `client`, pass behind pass at the next generation, until `asked`
/// reads true: it is read right ahead of each PUT, with the client's transport, and no PUT starts behind
/// a reading that is true. The load goes on behind a PUT that was not published. Behind one that drew no
/// answer, or that the owner refused as of another session, it asks for a fresh session first, since the
/// owner's process may be another than the one its session was opened with. `first` is called once,
/// behind the first PUT that the owner published.
fn kept_loading<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    (load, wait_us): (&Load, u64),
    asked: impl Fn(&D) -> bool,
    mut first: impl FnMut(),
) -> Tally {
    let (mut tally, mut pass) = (Tally::default(), 0u64);
    loop {
        let generation = load.generation.wrapping_add(pass);
        for n in load.numbers() {
            if asked(client.transport()) {
                return tally;
            }
            let put = put_timed(client, pump, (n, generation), load.bytes, wait_us);
            let end = put.end;
            tally.count(put);
            match end {
                PutEnd::Published if tally.published == 1 => first(),
                PutEnd::Unanswered | PutEnd::Refused(Status::SessionMismatch) => {
                    reopened(client, pump);
                }
                PutEnd::Published | PutEnd::Refused(_) => {}
            }
        }
        pass = pass.wrapping_add(1);
    }
}

/// The object of the `LOAD` line: the owner, the first and the last key, the PUTs by their ends, and the
/// PUTs that bound what the owner published, each with its times on the boot clock, `origin_ns` and the
/// PUT's count on the pump's clock.
fn load_stated(owner: SocketAddrV4, load: &Load, tally: &Tally, origin_ns: u64) -> Value {
    let put = |put: &Option<Timed>| {
        put.as_ref().map_or(Value::Null, |put| {
            json!({
                "key": put.key,
                "generation": put.generation,
                "tenure": tenure_stated(put.tenure),
                "outcome": put.outcome,
                "start_boot_ns": origin_ns + put.start_us * 1_000,
                "end_boot_ns": origin_ns + put.end_us * 1_000,
            })
        })
    };
    json!({
        "owner": owner.to_string(),
        "keys": [load.first, load.first + load.keys - 1],
        "puts": tally.puts,
        "published": tally.published,
        "refused": tally.refused,
        "unanswered": tally.unanswered,
        "last_published": put(&tally.last_published),
        "next_unpublished": put(&tally.next_unpublished),
        "first_unpublished": put(&tally.first_unpublished),
        "published_again": tally.published_again,
    })
}

/// The load that `load` writes, from the words `word` gives: the keys of the fill's words, which it
/// writes pass behind pass until it is asked to stop, so it follows no count of passes.
/// `KESTRIKE_EXERCISE_CHECKED_KEYS` is the count of the keys that the exercise's check reads, from key 0,
/// and the load's first key stands at or above it: a load that wrote a key the check reads would leave
/// that key at a generation the check is not given.
///
/// # Errors
///
/// The refusal's line: as [`Load::of`]; a count of passes that is set and is not 1; a count of checked
/// keys that is unset or is no whole number up to 255; and a first key below that count.
fn load_words(word: &dyn Fn(&str) -> Option<String>) -> Result<Load, String> {
    let load = Load::of(word)?;
    if load.passes != 1 {
        return Err(format!(
            "KESTRIKE_EXERCISE_PASSES={} is not 1: `load` writes until it is asked to stop",
            load.passes
        ));
    }
    let name = "KESTRIKE_EXERCISE_CHECKED_KEYS";
    let text = word(name).ok_or_else(|| format!("{name} is not set"))?;
    let checked = (text.parse::<u32>().ok())
        .filter(|checked| *checked <= KEY_MAX)
        .ok_or_else(|| format!("{name}={text} is no whole number up to {KEY_MAX}"))?;
    if load.first < checked {
        return Err(format!(
            "the load's keys {} to {} meet the keys 0 to {} that the check reads",
            load.first,
            load.first + load.keys - 1,
            checked - 1
        ));
    }
    Ok(load)
}

/// The body of `load` over the kernel's socket `udp`, toward its first owner: the load ([`kept_loading`])
/// until `asked` reads true or the kernel refused a datagram as too long for the path, `INSTANT load` to
/// `out` behind the first PUT that the owner published, and behind the load its `PATH` line and its
/// `LOAD` line, whose times count from `origin_ns` of the boot clock. The close report, or the words of
/// a session that did not open, go to `kept`. It gives the tally and the socket.
///
/// # Errors
///
/// The error of a write to `out`.
fn load_over<'m>(
    udp: KernelUdp,
    (view, releases, sources): (&'m PacketPool<'m>, &'m Releases, Box<[SourceSlot<'m>]>),
    pump: &mut impl Pump<'m, KernelUdp>,
    (load, who): (&Load, (u32, [u8; crate::net::KEY_LEN])),
    (wait_us, origin_ns): (u64, u64),
    asked: impl Fn() -> bool,
    (out, kept): (&mut impl std::io::Write, &mut Vec<String>),
) -> std::io::Result<(Tally, KernelUdp)> {
    let (tally, tenure, udp) = match carried_client(who, view, releases, sources, udp, pump) {
        Ok(mut client) => {
            let mut instant = Ok(());
            let stop = |udp: &KernelUdp| asked() || udp.carried(0).unsent.is_some();
            let tally = kept_loading(&mut client, pump, (load, wait_us), stop, || {
                instant = (out.write_all(b"\nINSTANT load\n")).and_then(|()| out.flush());
            });
            instant?;
            let tenure = tenure_of(&client);
            let (report, udp) = client.close(pump.now_us());
            kept.push(format!("close {report:?}"));
            (tally, tenure, udp)
        }
        Err((udp, cause)) => {
            kept.push(format!("load: {}", unopened(cause)));
            (Tally::default(), None, *udp)
        }
    };
    let whole = tally.published > 0 && load.bytes >= FRAGMENT_LEN as usize;
    lined(
        out,
        "PATH",
        &path(("load", "serving"), tenure, (&udp, 0), (whole, false)),
    )?;
    lined(
        out,
        "LOAD",
        &load_stated(udp.owner(0), load, &tally, origin_ns),
    )?;
    Ok((tally, udp))
}

/// The words a case over the kernel's socket fails with where its standard output refuses a line.
const STDOUT: &str = "standard output takes the case's line";

/// The client's memory over the heap, which a case over the kernel's socket needs in the place of a
/// dataplane's: the receive pool and the arena of a PUT's sources.
fn heap() -> (PacketPool<'static>, BufferArena<TestPlatform>) {
    let pool = crate::net::packet::test_pool(32, 8).expect("a receive pool");
    (pool, arena_on(TestPlatform::heap(4096), SOURCES, 1))
}

/// The socket of a case: bound to the address and base port of `KESTRIKE_LISTEN`, toward `owners`, each
/// at the module's owner port, or a panic with the refusal's line.
fn socket(owners: &[Ipv4Addr]) -> KernelUdp {
    let listen =
        listening(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let owners: Vec<SocketAddrV4> = (owners.iter())
        .map(|owner| SocketAddrV4::new(*owner, OWNER_PORT))
        .collect();
    KernelUdp::bound(listen, &owners, FLOWS as u16).unwrap_or_else(|refused| panic!("{refused}"))
}

/// The `CLOCK` line of a case's end, written to `out` when the value is dropped: at the case's return
/// and, where the case unwinds, behind its panic's message, so a case that fails states the reading of
/// its end as well. A line that the stream refuses fails nothing there: the case's own end stands.
struct Closing<W: std::io::Write> {
    out: W,
    case: &'static str,
}

impl<W: std::io::Write> Drop for Closing<W> {
    fn drop(&mut self) {
        let _ = lined(
            &mut self.out,
            "CLOCK",
            &Reading::taken().stated(self.case, "end"),
        );
    }
}

/// Opens a case over the kernel's socket: writes the `CLOCK` line of its start to standard output and
/// gives the reading with the value that writes the line of its end.
fn opened(case: &'static str) -> (Reading, Closing<std::io::Stdout>) {
    let start = Reading::taken();
    lined(
        &mut std::io::stdout(),
        "CLOCK",
        &start.stated(case, "start"),
    )
    .expect(STDOUT);
    let closing = Closing {
        out: std::io::stdout(),
        case,
    };
    (start, closing)
}

/// Fails a case over the kernel's socket where the kernel refused a datagram toward one of `udp`'s
/// `owners` as too long for the path, with the line that names the datagram's length.
fn left_whole((udp, owners): (&KernelUdp, usize)) {
    if let Some(line) = unsent(udp, owners) {
        panic!("{line}");
    }
}

/// Writes the keys of the module's text through the owner at `KESTRIKE_PEER`, over the kernel's socket
/// (the module's text states the words, the lines and the three ends of a load, which are the fill's
/// above).
#[test]
#[ignore = "needs a cell: a host with no bound card whose address and base port, KESTRIKE_LISTEN, the lab owner's configuration names as a client, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn fill() {
    let mut out = std::io::stdout();
    let (start, _closing) = opened("fill");
    let load = stated();
    let who = carried(client_index());
    let udp = socket(&[peer()]);
    eprintln!("fill: {load:?}");
    let (pool, sourced) = heap();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let mut pump = Booted {
        origin_ns: start.boot_ns,
    };
    let mut kept = Vec::new();
    // The handler stands across the load as in the fill above, so a `SIGTERM` ends the load behind its
    // PUT in flight and the case writes its lines.
    let ran = under_the_handler(|| {
        let (waits, asked) = (
            (WAIT_US, SETTLE_US),
            (Serving::requested, Serving::asked as fn() -> _),
        );
        let words = (&load, who);
        fill_over(
            udp,
            (&pool, &releases, sources),
            &mut pump,
            words,
            waits,
            asked,
            (&mut out, &mut kept),
        )
    });
    for line in &kept {
        eprintln!("{line}");
    }
    let (passed, udp) = match ran {
        Ok(wrote) => wrote.expect(STDOUT),
        Err(unwound) => std::panic::resume_unwind(unwound),
    };
    left_whole((&udp, 1));
    assert!(
        passed,
        "the fill did not pass: its closing line stands above"
    );
}

/// Reads the keys of the module's text back through the owner at `KESTRIKE_PEER`, asks the former owner
/// for them in the arm that names one, and prints the `UNREACHABLE` line and the `RESULT` line, over the
/// kernel's socket (the module's text states the words and the lines). As in the check above, the value
/// of `ok` fails no case: the case passes where it printed its lines and every datagram left whole.
#[test]
#[ignore = "needs a cell: a host with no bound card whose address and base port, KESTRIKE_LISTEN, the lab owner's configuration names as a client, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, its open file named by KESTRIKE_OPEN_LINE, KESTRIKE_EXERCISE_ARM with KESTRIKE_FORMER and KESTRIKE_FORMER_DEADLINE_MS in the arm that asks a former owner, and the KESTRIKE_EXERCISE_* values of the module's text"]
fn check() {
    let mut out = std::io::stdout();
    let (start, _closing) = opened("check");
    let load = read_load(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let asking =
        Asking::of(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let who = carried(client_index());
    let file = std::env::var_os("KESTRIKE_OPEN_LINE")
        .expect("set KESTRIKE_OPEN_LINE; see the module docs");
    let line = open_line_at(std::path::Path::new(&file));
    let owners = match asking.arm {
        Arm::Former { owner, .. } => vec![peer(), owner],
        Arm::Sibling => vec![peer()],
    };
    let udp = socket(&owners);
    eprintln!("check: {load:?} {asking:?}");
    let (pool, _) = heap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Booted {
        origin_ns: start.boot_ns,
    };
    let mut kept = Vec::new();
    let words = (&load, &asking, WAIT_US);
    let carried = (who, line.as_ref());
    let checked = check_over(
        udp,
        (&pool, &releases),
        &mut pump,
        words,
        carried,
        &mut out,
        &mut kept,
    );
    for line in &kept {
        eprintln!("{line}");
    }
    let (_, udp) = checked.expect(STDOUT);
    left_whole((&udp, owners.len()));
}

/// Keeps writing the keys of the module's text through the owner at `KESTRIKE_PEER` until a `SIGTERM`,
/// over the kernel's socket, and prints `INSTANT load` and the `LOAD` line (the module's text states the
/// words and the lines). The case passes where it printed its lines, the owner published a PUT and
/// every datagram left whole: how many PUTs the owner refused or left unanswered fails no case.
#[test]
#[ignore = "needs a cell: a host with no bound card whose address and base port, KESTRIKE_LISTEN, the lab owner's configuration names as a client, KESTRIKE_PEER, the lab owner's key file named by KESTRIKE_PRINCIPAL_KEYS, KESTRIKE_EXERCISE_CHECKED_KEYS and the KESTRIKE_EXERCISE_* values of the module's text"]
fn load() {
    let mut out = std::io::stdout();
    let (start, _closing) = opened("load");
    let load = load_words(&word).unwrap_or_else(|refused| panic!("{refused}; see the module docs"));
    let who = carried(client_index());
    let udp = socket(&[peer()]);
    eprintln!("load: {load:?}");
    let (pool, sourced) = heap();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let mut pump = Booted {
        origin_ns: start.boot_ns,
    };
    let mut kept = Vec::new();
    let ran = under_the_handler(|| {
        let (times, words) = ((WAIT_US, start.boot_ns), (&load, who));
        let asked = Serving::requested;
        load_over(
            udp,
            (&pool, &releases, sources),
            &mut pump,
            words,
            times,
            asked,
            (&mut out, &mut kept),
        )
    });
    for line in &kept {
        eprintln!("{line}");
    }
    let (tally, udp) = match ran {
        Ok(wrote) => wrote.expect(STDOUT),
        Err(unwound) => std::panic::resume_unwind(unwound),
    };
    left_whole((&udp, 1));
    assert!(
        tally.published > 0,
        "the owner published no PUT of the load"
    );
}
