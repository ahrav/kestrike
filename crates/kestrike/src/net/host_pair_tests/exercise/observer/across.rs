//! The observer across a change of owner: three entry points of the parent module that write on,
//! read back and ask on, and one that judges what the asker saw. The bodies stand here, each a
//! function over the transport and a pump as the parent's are, and the plain cases below run them
//! against the parent's made owners on the loopback and over made lines. The parent's invariants
//! hold here: each body is the engine's client through the exercise's own parts (`carried_client`,
//! `put_ended` and `put_stepped` of the standing `put`, `fetched` of the reader's GET, `read`,
//! `accepted`, `checked`, `object`, `key`), and no line holds a key or a part of one.
//!
//! The rule that the four lines serve: each write that an owner acknowledged stands in the record
//! ahead of the next send, and reads back from the next owner with its exact bytes or fails by its
//! number; and each answer of the former owner behind the next owner's first answer is seen, timed
//! by this host's boot clock and named.
//!
//! ```text
//! env <the stations, the key file and the load's words of the parent's fill, without the passes> \
//!     KESTRIKE_WRITER_SECONDS=N KESTRIKE_WRITER_WAIT_US=N KESTRIKE_WRITER_RECORD=FILE \
//!     [KESTRIKE_LATE_KEY=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::write_on --nocapture
//! env KESTRIKE_OBSERVER=ADDRESS:PORT KESTRIKE_PEER=ADDRESS:PORT KESTRIKE_PRINCIPAL_KEYS=FILE \
//!     KESTRIKE_EXERCISE_BYTES=N [KESTRIKE_EXERCISE_KEYS=N KESTRIKE_EXERCISE_GENERATION=N] \
//!     KESTRIKE_WRITER_RECORD=FILE KESTRIKE_OPEN_LINE=FILE [KESTRIKE_CLIENT=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::read_back --nocapture
//! env <the stations, the key file and the load's words of the parent's check> \
//!     KESTRIKE_ASKER_SECONDS=N KESTRIKE_ASKER_WAIT_US=N KESTRIKE_ASKER_PACE=N \
//!     KESTRIKE_ASKER_KEY=N KESTRIKE_LATE_KEY=N \
//!     [KESTRIKE_FIRST_ANSWER=FILE] [KESTRIKE_CLOCK_ERROR_US=N] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::ask_on --nocapture
//! env KESTRIKE_ASKED_LINE=FILE KESTRIKE_FIRST_ANSWER=FILE KESTRIKE_CLOCK_ERROR_US=N \
//!     [KESTRIKE_WRITER_RECORD=FILE] \
//!     <test executable> --ignored --exact net::host_pair_tests::exercise::observer::judge_asked --nocapture
//! ```
//!
//! Each entry point reads its words ahead of its bind and turns down, by the word's name, a word
//! that is unset or wrong. Each line is a word and one JSON object, whose members stand in the
//! order of their names. A time in a line is the parent's `TIME`, the wall clock and the boot
//! clock in microseconds as `read` gives them. Every rule here compares boot clocks of one host;
//! the wall clock stands beside each for a reader that joins another host's record, and no rule
//! reads it. `boot` is this boot's id as the kernel gives it, and lines of two boots are not
//! joined.
//!
//! # `write_on`
//!
//! It writes the keys of its load in turn, pass behind pass, one generation more with each pass,
//! each PUT the standing `put` to its end. A PUT that did not end published ends nothing: it is
//! counted by what ended it, its place in the client's request table is released, and the next key
//! follows. Behind such a PUT, and where its client holds no session, it asks its client for a new
//! session, which counts under `no_session` where it is not active inside the longest wait of one
//! PUT, `KESTRIKE_WRITER_WAIT_US`. It ends once `KESTRIKE_WRITER_SECONDS` have passed on the boot
//! clock since its first reading behind its first session's opening, or behind a `SIGTERM`, whose
//! flag it reads right ahead of each PUT and each opening: a PUT in flight at the signal runs to
//! its end and has its line. A PUT and an opening wait no longer than what is left of the seconds.
//! `KESTRIKE_EXERCISE_PASSES` is turned down where it is set.
//!
//! The record is the file of `KESTRIKE_WRITER_RECORD`, made new with mode 0600 ahead of the bind: a
//! path that stands is turned down and never written over. It holds one line for each PUT:
//!
//! ```text
//! {"answered":TIME,"asked":TIME,"end":END,"generation":N,"key":N,"outcome":WORDS,"put":N,"tenure":"g.a"}
//! {"boot":ID,"lines":N}
//! ```
//!
//! `put` counts the PUTs of the run from 0, `tenure` is that of the session that answered the PUT,
//! read ahead of the PUT's admission, and `null` for a PUT that no owner answered, and `outcome`
//! holds the client's own words. `end` is `published`; `turned-down`, where the
//! owner answered that the PUT did not publish; `unanswered`, where a frame may have reached the
//! owner and no answer settled the PUT; `unsent`, where no frame left; or `broken`, a publication
//! with another count of fragments than the object's. `asked` is read right ahead of the PUT's
//! admission, so ahead of its first send, and `answered` right behind its end and the release of
//! its place. The line of a PUT stands in the file, by a write that returned, ahead of the next
//! PUT's admission. The last line says how many lines stand ahead of it, and a file without it is
//! no record: a writer whose write failed, a full disk among them, ends failed at that write,
//! admits no further PUT and writes no last line, and so does one that was killed or that unwound.
//! A start that is turned down behind the making of the file leaves it empty, which is no record.
//! `KESTRIKE_LATE_KEY`, where set, is the number of one key outside the load's keys. It is written
//! in no pass: once and last, behind the run's end, where one PUT or more was published, at the
//! load's generation, and its line holds `"late":true` beside the other members.
//!
//! Two lines go to standard output, each in one write behind a line feed:
//!
//! ```text
//! INSTANT load {"boot":ID,"first":{"answered":TIME,"asked":TIME,"put":N},"pid":P,"tenure":"g.a"}
//! LOAD {"boot":ID,"broken":N,"ended":"time","first_unpublished":PUT,"last_published":PUT,
//!     "late_key":PUT,"no_session":N,"pid":P,"published":N,"record":"whole",
//!     "tenures":[{"published":N,"tenure":"g.a"}],"turned_down":{"STATUS":N},"unanswered":N,
//!     "unsent":N}
//! PUT = null or {"answered":TIME,"asked":TIME,"put":N}
//! ```
//!
//! `INSTANT load` is written once, behind the first published PUT and its record line. `LOAD` is
//! written at the end; `record` is `whole` or `failed`, and `ended` is `time`, `signal` or
//! `record`. The writer passes where one PUT or more was published, none is broken and the record
//! is whole. A writer whose first session does not open writes neither line and leaves no record.
//!
//! # `read_back`
//!
//! It takes the record and asks the station it is given, the next owner's, for what was promised.
//! The session and the carried open line are held to `check`'s own rules, and where
//! `KESTRIKE_EXERCISE_KEYS` is set the fill's keys are read as `check` reads them. Then each key
//! that the record names with a published PUT is read through the standing `read`. A key passes
//! with its exact bytes at the generation of its last published PUT, or with its exact bytes at the
//! generation of a PUT behind that one whose line reads `unanswered`: the owner may hold such a
//! PUT. Everything else fails, behind a warm and behind a cold open alike: `check:acked-miss` for
//! a miss, `check:acked-bytes` for other bytes, those of an earlier generation and of a generation
//! that the owner turned down among them, and `check:acked-read` for a read that ended otherwise.
//! A key that the record names with no published PUT was promised nothing and is not asked. It
//! writes, in one write:
//!
//! ```text
//! ACKED {"asked":[N],"exact":[N],"failed":[{"key":N,"word":"check:acked-miss"}],"later":[N],"unpromised":[N]}
//! RESULT {...}
//! ```
//!
//! `asked` holds the keys that were read, `exact` those exact at their last published generation,
//! `later` those exact at a later unanswered one, `failed` each failing key with its word, and
//! `unpromised` the keys with no published PUT. The `RESULT` line holds the members that `check`
//! prints; its `reason_code` is the word of the first failing key. The case fails behind its lines
//! where the result is not `ok`. A record of two boots, one whose boot clock steps back, is turned
//! down ahead of the bind, as is a file that is no record.
//!
//! # `ask_on`
//!
//! It asks the station it is given, the former owner's, to the end of `KESTRIKE_ASKER_SECONDS`, by
//! the boot clock and not behind an answer: `KESTRIKE_ASKER_PACE` times in each second, 10 at the
//! least, it sends a GET of one of the fill's keys, in turn, a PUT of the key
//! `KESTRIKE_ASKER_KEY`, one generation more each time, and a GET of the key `KESTRIKE_LATE_KEY`.
//! Neither key is one of the fill's, and the two differ. Each request stands in a place of its
//! client's request table until its answer or its longest wait, `KESTRIKE_ASKER_WAIT_US`, 250,000
//! microseconds at the least, and is stepped with no wait for it, so a request whose wait has not
//! passed stands beside the next ones. The places are as many as the pace and the wait ask for,
//! three requests for each turn of the pace, each for the wait, rounded up, and 64 at the most: a
//! pace and a wait that ask for more are turned down together, by both names. The asker's client
//! holds that many places, asks its session for as many slots and holds a window of receive boxes
//! for each. A request that finds no place free is not sent and not waited for: it is counted for
//! its second under the client's own word for the cause, `RequestPressure` where the table or the
//! session's slots are taken, as where an owner grants fewer slots than were asked for, and
//! `ReceivePressure` where the receive view backs no further GET. A request that finds no session
//! is counted as well. Where the asker holds no session, and behind a GET that its client ended
//! at its wait, it asks its client for a session, one opening at a time, beside the session it
//! holds: an owner that comes back under a new session is then asked under that one. It ends at
//! no answer and at no silence. Behind its last request it writes two lines, each in one write:
//!
//! ```text
//! former-last-answer=N successor-first-answer=N last-request=N clocks-error=N
//! ASKED {"answers":[ANSWER],"began":TIME,"boot":ID,"ended":"time","in_flight":N,
//!     "last_request":TIME,"late_key":N,"pace":N,"pid":P,"places":N,"seconds":[SECOND],
//!     "short":[SECOND],"unanswered":N,"wait_us":N}
//! ANSWER = {"answered":TIME,"ask":"get","asked":TIME,"kind":KIND,"status":STATUS,"tenure":"g.a"}
//! SECOND = {"gets":N,"heard":N,"late":N,"no_place":{"ReceivePressure":N,"RequestPressure":N},
//!     "no_session":N,"puts":N,"session_sends":N,"sessions":N,"stray":N,"unanswered":N,
//!     "without_session":B}
//! ```
//!
//! The first line is for the row that counts the packets at the former owner's address in windows
//! of sixty seconds. Its four fields stand in that order and none is left out; each is a whole
//! second of Unix time by this host's wall clock, or `unknown`, and never a 0 in the place of a
//! value that the asker does not have. `former-last-answer` is the reading behind the last answer
//! that came, rounded down; `successor-first-answer` is the `answered` of the first answer's line
//! in the file of `KESTRIKE_FIRST_ANSWER`, as that file reads at the asker's end, rounded up, and
//! `unknown` where the word is unset or the file holds no such one line; `last-request` is the
//! reading ahead of the last request or opening that went out, rounded down; and `clocks-error`
//! is the microseconds of `KESTRIKE_CLOCK_ERROR_US`, the largest distance between this host's
//! clock and the owner host's that the run read, in whole seconds, rounded up, and `unknown`
//! where the word is unset. Each rounding goes the way that makes a window harder to count.
//!
//! `seconds` holds one object for each second of the run, counted on the boot clock from `began`:
//! the GETs of a filled key, the PUTs and the GETs of the late key that were sent; the openings
//! asked for, `sessions`, and the sends of those openings, `session_sends`, each first send and
//! each resend; the requests that found no place, by cause, and those that found no session; the
//! requests sent in it that ended with no answer of the owner inside their wait; `heard`, the
//! datagrams that the socket took from the owner's address and ports; and `stray`, the fragments
//! among them that the client dropped as duplicates, as outside a window or as naming no request
//! that stands. A datagram of the owner's ports is no answer by itself: it can be a frame of a
//! session's own handshake, a further fragment or a resend of an answer that is named, or an
//! answer to a request that its client had ended. `answers` holds each answer that came, in the
//! order of its coming: `ask` is `get`, `put`, `late` or `session`, and `kind` is `exact`,
//! `other-bytes` or `miss` for a GET of a filled key, `acknowledged` for a PUT,
//! `miss-of-the-late-key` for a miss of the late key, `turned-down` with the owner's status word
//! in `status`, and `session` for an opening that became active, with the tenure of the session
//! that answered. `asked` is read ahead of the request's admission and `answered` behind the step
//! that found its end. A request that stood at the run's end counts under `in_flight`. A second is
//! short where fewer than ten of one kind were sent in it; a second in which a request found no
//! session is printed as one without a session, `without_session`, and it is short where fewer
//! than ten sends of an opening went out in it, whatever it sent beside: its asks for a session
//! never stand under the GETs or the PUTs. `short` names each short second with its number and
//! its counts. The asker passes where it ran to its end and `short` is empty. It judges no answer.
//!
//! The late key is a key that nobody puts to the former owner, so that owner's answer for it is a
//! miss as long as it answers. The run puts it once to the next owner, through `write_on`, whose
//! word names the same number: a miss of it that the former owner sends behind that
//! acknowledgment is a stale answer that no exact byte of an old key would show. The two words
//! name one key by the run's order alone: no entry point sees another's words.
//!
//! # `judge_asked`
//!
//! It needs no network and no owner. It reads the one `ASKED` line of the file of
//! `KESTRIKE_ASKED_LINE`, the one line of the next owner's first answer in the file of
//! `KESTRIKE_FIRST_ANSWER`, an `INSTANT load` line of `write_on` or a `READER BEGAN` line of
//! `read`, and, where `KESTRIKE_WRITER_RECORD` is set, that record. A file with no such line or
//! with two is turned down. The instant is the boot time of the first answer's `answered`, and a
//! time lies behind it where it reads later by more than `KESTRIKE_CLOCK_ERROR_US`, the clock
//! error that the caller gives. It writes one line:
//!
//! ```text
//! FORMER {"boot":"one","error_us":N,"failing":[ANSWER],"instant_boot_us":N,"late_key":"asked",
//!     "listed":[ANSWER],"ok":B,"unanswered":{"count":N,"seconds":[N]},"unnamed":[N]}
//! ```
//!
//! `failing` names each answer of the kinds `exact`, `other-bytes`, `miss` and `acknowledged`
//! whose `answered` lies behind the instant, and each `miss-of-the-late-key` that lies behind it
//! or, by more than the error, behind the acknowledgment of the late key's PUT as the record
//! gives it; each with a member `behind` that says which. `listed` holds the answers of the kinds
//! `turned-down` and `session` behind the instant, which fail nothing. Of the seconds of the
//! asker's run that begin behind the instant by more than the error, `unanswered` counts the
//! requests that went out in them and had no answer inside their wait, with those seconds'
//! numbers, and `unnamed` holds the numbers of those in which a datagram of the owner's ports came
//! that no named answer accounts for: a second that took one and names no answer, and a second in
//! which the client dropped a fragment. Neither says that the owner turned a request down or that
//! it was silent, and neither fails the rule: a run that is to show that the former owner turned
//! a write and a read down holds two answers that say so. `late_key` is `asked` where the record
//! holds a published PUT of the late key and `not-asked` where no record was given or it holds
//! none. `boot` is `one` where every input names one boot id, and inputs of two boot ids are
//! turned down as a record of two boots. A `READER BEGAN` line names no boot, so with it `boot`
//! is `unread`, and the order of a run has to show by a line of its own that the host did not
//! start anew between the two lines. `ok` is true where `failing` is empty, and the case fails
//! behind its line where it is not.
//!
//! What no run of these shows. The asker's wait is its resolution: an answer that comes behind
//! its request's wait is dropped by its client, its request counts as unanswered, and the answer
//! stands in `heard` alone, and in `stray` where it is a fragment. An answer lies where the
//! observer read it, so one that straddles the instant by less than its wait can be named as
//! behind; the two times stand in its line. A second that names an answer and took a datagram
//! beside it that is no fragment is not told from one whose datagrams are all that answer's.
//! `unanswered` in a record says that the client saw no answer, not that the owner holds the PUT.
//! The late key's miss shows a stale answer for that one key. Two stations are two processes on
//! one host with one clock: no entry point hears two stations, and a record of another host is
//! not joined by any rule here. A record's file whose directory entry is lost with the host is
//! no case of these rules: a host that starts anew ends the run by its boot id. The socket's
//! receive room is the parent's, asked for the fixture's session and not for an asker's places.

use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use super::*;
use crate::net::client::PutRefused;
use crate::net::fetch::Decider;

/// The most bytes of a record, of a file that holds an `ASKED` line and of one that holds a first
/// answer, as an entry point reads them.
const RECORD_BYTES: u64 = 256 << 20;
/// The least pace of the asker: the sends of each kind in one second.
const PACE: u64 = 10;
/// The kinds of request that the asker sends in turn: a GET of a filled key, a PUT of its own key
/// and a GET of the late key.
const ASKS: [&str; 3] = ["get", "put", "late"];
/// The causes for which a request of the asker finds no place, in the client's own words: every
/// place of its request table or of its session is taken, or the receive view holds no window of
/// boxes for a further GET.
const CAUSES: [&str; 2] = ["RequestPressure", "ReceivePressure"];
/// The tags of a line that states the next owner's first answer: the writer's and the reader's.
const FIRST: [&str; 2] = ["INSTANT load", "READER BEGAN"];
/// The most places that an asker's client holds.
const PLACES: u64 = 64;
/// The least value of the word for the longest wait of one request of the asker, in microseconds.
const ASKER_WAIT_US: u64 = 250_000;

/// How a PUT of the writer ended, as its record line and the `LOAD` line class it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The PUT ended published at its client, with its object's count of fragments supplied.
    Published,
    /// The owner answered that the PUT did not publish.
    TurnedDown,
    /// A frame of the PUT may have reached the owner, and no answer settled it: the owner may hold
    /// it published.
    Unanswered,
    /// No frame of the PUT left: its client refused it or ended it ahead of its first send.
    Unsent,
    /// The PUT ended published with another count of fragments supplied than its object has.
    Broken,
}

impl End {
    /// Each end with its word in a record line.
    const WORDS: [(Self, &'static str); 5] = [
        (Self::Published, "published"),
        (Self::TurnedDown, "turned-down"),
        (Self::Unanswered, "unanswered"),
        (Self::Unsent, "unsent"),
        (Self::Broken, "broken"),
    ];

    fn word(self) -> &'static str {
        let held = Self::WORDS.iter().find(|(end, _)| *end == self);
        held.map_or("", |(_, word)| word)
    }

    fn of(word: &str) -> Option<Self> {
        let held = Self::WORDS.iter().find(|(_, held)| *held == word);
        held.map(|(end, _)| *end)
    }
}

/// A reading of the clocks as the object of a line: the parent's `TIME`.
fn timed(&(wall, boot): &Pair) -> Value {
    json!({ "wall_us": wall, "boot_us": boot })
}

/// The reading of the clocks that the object `time` of a line holds.
fn pair(time: &Value) -> Option<Pair> {
    Some((time["wall_us"].as_u64()?, time["boot_us"].as_u64()?))
}

/// A tenure as a line names it, `g.a`.
fn named((g, a): (u64, u32)) -> String {
    format!("{g}.{a}")
}

/// What a record promises of one key: the key's number, the generation of its last published PUT,
/// and the generations of the PUTs behind that one that had no answer.
type Promise = (u8, u64, Vec<u64>);
/// The three sinks of a writer: its record, the lines it says and the lines it tells.
type Sinks<'s> = (
    &'s mut dyn std::io::Write,
    &'s mut dyn FnMut(String),
    &'s mut dyn FnMut(String),
);
/// What an asker reads of its run: the clocks, the boot's id, the successor's first answer as it
/// stands at the asker's end, and the clock error that the run read.
type Readings<'r> = (
    &'r dyn Fn(u64) -> Pair,
    &'r str,
    &'r dyn Fn() -> Option<Pair>,
    Option<u64>,
);

/// One PUT of a record: its number in the run, the key's number, the generation, the tenure of the
/// session under which it was admitted, the client's words for its outcome, its end, the readings
/// of the clocks ahead of its admission and behind its end, and whether it is the late key's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    put: u64,
    key: u8,
    generation: u64,
    tenure: Option<(u64, u32)>,
    outcome: String,
    end: End,
    times: [Pair; 2],
    late: bool,
}

impl Line {
    /// The line as the record holds it, one JSON object.
    fn told(&self) -> String {
        let [asked, answered] = self.times.map(|time| timed(&time));
        let mut line = json!({
            "put": self.put,
            "key": self.key,
            "generation": self.generation,
            "tenure": self.tenure.map(named),
            "outcome": self.outcome,
            "end": self.end.word(),
            "asked": asked,
            "answered": answered,
        });
        if self.late {
            line["late"] = json!(true);
        }
        line.to_string()
    }

    /// The PUT that the object `line` of a record holds, or `None` for an object that is no line.
    fn read(line: &Value) -> Option<Self> {
        let tenure = match &line["tenure"] {
            Value::Null => None,
            tenure => {
                let (g, a) = tenure.as_str()?.split_once('.')?;
                Some((g.parse().ok()?, a.parse().ok()?))
            }
        };
        Some(Self {
            put: line["put"].as_u64()?,
            key: u8::try_from(line["key"].as_u64()?).ok()?,
            generation: line["generation"].as_u64()?,
            tenure,
            outcome: line["outcome"].as_str()?.to_owned(),
            end: End::of(line["end"].as_str()?)?,
            times: [pair(&line["asked"])?, pair(&line["answered"])?],
            late: line.get("late").is_some_and(|late| late == &json!(true)),
        })
    }
}

/// The writer's side of a record: the sink its lines go to, and the count of the lines that a write
/// has returned for.
struct Record<'w> {
    sink: &'w mut dyn std::io::Write,
    lines: u64,
}

impl Record<'_> {
    /// Writes `line` and its line feed in one `write_all`, and counts it once that has returned.
    fn line(&mut self, line: &str) -> std::io::Result<()> {
        self.sink.write_all(format!("{line}\n").as_bytes())?;
        self.lines += 1;
        Ok(())
    }

    /// Writes the record's last line, the count of the lines ahead of it and the boot's id.
    fn closed(&mut self, boot: &str) -> std::io::Result<()> {
        let last = json!({ "lines": self.lines, "boot": boot });
        self.sink.write_all(format!("{last}\n").as_bytes())?;
        self.sink.flush()
    }
}

/// The file of a record at `path`, made new for the owner alone: a path that stands is not opened.
///
/// # Errors
///
/// The refusal's line, by the word's name, with the platform's error.
fn record_made(path: &Path) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    let made = options.write(true).create_new(true).mode(0o600).open(path);
    made.map_err(|error| format!("KESTRIKE_WRITER_RECORD={}: {error}", path.display()))
}

/// This boot's id as the kernel gives it, or `unread` where it does not read.
fn boot_id() -> String {
    let read = std::fs::read_to_string("/proc/sys/kernel/random/boot_id");
    read.map_or_else(|_| "unread".to_owned(), |id| id.trim().to_owned())
}

/// A record as a reader takes it: its PUTs in their order and the boot's id of its last line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Recorded {
    lines: Vec<Line>,
    boot: String,
}

impl Recorded {
    /// The record of `text`, the whole of a record's file.
    ///
    /// # Errors
    ///
    /// What makes the text no record: a last line that is cut or is no count of the lines ahead of
    /// it with the boot's id, a count that is not theirs, a line that is no line of the PUT of its
    /// place, and a boot clock that steps back, which is a record of two boots.
    fn read(text: &str) -> Result<Self, String> {
        let uncounted = || "its last line is no count of its lines".to_owned();
        let whole = text.strip_suffix('\n').ok_or_else(uncounted)?;
        let mut rows: Vec<&str> = whole.split('\n').collect();
        let last = rows
            .pop()
            .and_then(|last| serde_json::from_str::<Value>(last).ok());
        let last = last.filter(|last| last.as_object().is_some_and(|last| last.len() == 2));
        let last = last.ok_or_else(uncounted)?;
        let (Some(count), Some(boot)) = (last["lines"].as_u64(), last["boot"].as_str()) else {
            return Err(uncounted());
        };
        if count != rows.len() as u64 {
            let stand = rows.len();
            return Err(format!(
                "its last line counts {count} lines and {stand} stand ahead of it"
            ));
        }
        let (mut lines, mut clock) = (Vec::new(), 0);
        for (index, row) in rows.iter().enumerate() {
            let line = serde_json::from_str::<Value>(row).ok();
            let line = line.and_then(|line| Line::read(&line));
            let line = line.filter(|line| line.put == index as u64);
            let line = line.ok_or_else(|| format!("its line {index} is no line of PUT {index}"))?;
            let [asked, answered] = line.times.map(|(_, boot)| boot);
            if asked < clock || answered < asked {
                return Err(format!(
                    "its boot clock steps back at line {index}: a record of two boots"
                ));
            }
            clock = answered;
            lines.push(line);
        }
        Ok(Self {
            lines,
            boot: boot.to_owned(),
        })
    }

    /// What the record promises: each key with a published PUT, in the order of the keys' first
    /// lines, with the generation of its last published PUT and the generations of the PUTs behind
    /// that one that read `unanswered`; and the keys with no published PUT.
    fn promised(&self) -> (Vec<Promise>, Vec<u8>) {
        let (mut promised, mut unpromised, mut keys) = (Vec::new(), Vec::new(), Vec::new());
        for line in &self.lines {
            if !keys.contains(&line.key) {
                keys.push(line.key);
            }
        }
        for key in keys {
            let of_key: Vec<&Line> = (self.lines.iter()).filter(|line| line.key == key).collect();
            let Some(last) = of_key.iter().rposition(|line| line.end == End::Published) else {
                unpromised.push(key);
                continue;
            };
            let mut later = Vec::new();
            for line in &of_key[last + 1..] {
                if line.end == End::Unanswered && !later.contains(&line.generation) {
                    later.push(line.generation);
                }
            }
            promised.push((key, of_key[last].generation, later));
        }
        (promised, unpromised)
    }

    /// The reading of the clocks behind the published PUT of the late key, where the record holds
    /// one.
    fn late_acknowledged(&self) -> Option<Pair> {
        let late = |line: &&Line| line.late && line.end == End::Published;
        self.lines.iter().find(late).map(|line| line.times[1])
    }
}

/// What a writer counted for its `LOAD` line: the PUTs by their end, those that the owner turned
/// down by its status word, the sessions that did not open, the first PUT that did not end
/// published and the last that did, each tenure that published with its count, and the late key's
/// PUT.
#[derive(Default)]
struct Told {
    published: u64,
    turned_down: Vec<(String, u64)>,
    unanswered: u64,
    unsent: u64,
    broken: u64,
    no_session: u64,
    first_unpublished: Option<Value>,
    last_published: Option<Value>,
    tenures: Vec<((u64, u32), u64)>,
    late: Option<Value>,
}

impl Told {
    /// Counts the PUT of `line`, which the owner turned down with the status word `status` where
    /// it did.
    fn took(&mut self, line: &Line, status: Option<String>) {
        let [asked, answered] = line.times.map(|time| timed(&time));
        let put = json!({ "put": line.put, "asked": asked, "answered": answered });
        match line.end {
            End::Published => {
                self.published += 1;
                if let Some(tenure) = line.tenure {
                    Counts::count(&mut self.tenures, tenure);
                }
                self.last_published = Some(put.clone());
            }
            End::TurnedDown => Counts::count(&mut self.turned_down, status.unwrap_or_default()),
            End::Unanswered => self.unanswered += 1,
            End::Unsent => self.unsent += 1,
            End::Broken => self.broken += 1,
        }
        if line.end != End::Published && self.first_unpublished.is_none() {
            self.first_unpublished = Some(put.clone());
        }
        if line.late {
            self.late = Some(put);
        }
    }

    /// The `LOAD` line of the process `pid` under the boot `boot`, whose record is `record` and
    /// which ended at `ended`.
    fn told(&self, (pid, boot): (u32, &str), (record, ended): (&str, &str)) -> String {
        let turned_down: serde_json::Map<String, Value> = (self.turned_down.iter())
            .map(|(status, count)| (status.clone(), json!(count)))
            .collect();
        let tenures: Vec<Value> = (self.tenures.iter())
            .map(|(tenure, count)| json!({ "tenure": named(*tenure), "published": count }))
            .collect();
        let load = json!({
            "pid": pid,
            "boot": boot,
            "published": self.published,
            "turned_down": turned_down,
            "unanswered": self.unanswered,
            "unsent": self.unsent,
            "broken": self.broken,
            "no_session": self.no_session,
            "first_unpublished": self.first_unpublished,
            "last_published": self.last_published,
            "tenures": tenures,
            "late_key": self.late,
            "record": record,
            "ended": ended,
        });
        format!("LOAD {load}")
    }
}

/// Asks `client` for a new session at the pump's clock `from`, the client's own `session` as the
/// reader asks for one, and turns `pump` until that session is active, its opening has ended or
/// `wait_us` has passed; gives whether it is active.
fn opened<'m>(
    client: &mut Client<'m, Observer>,
    pump: &mut impl Pump<'m, Observer>,
    (from, wait_us): (u64, u64),
) -> bool {
    client.session(from);
    while client.state() == SessionState::Opening && pump.now_us() - from < wait_us {
        pump.turn(client);
    }
    client.abandon_opening();
    client.state() == SessionState::Active
}

/// Frees the place of PUT `id` in the request table of `client`: a PUT that has no outcome is
/// cancelled, one whose outcome is unknown is let go, and `pump` is turned until the request is
/// retired.
///
/// # Panics
///
/// Where the request is not retired inside the module's patience.
fn place_freed<'m>(
    client: &mut Client<'m, Observer>,
    pump: &mut impl Pump<'m, Observer>,
    id: RequestId,
) {
    if client.put_outcome(id).is_none() {
        client.cancel(id);
    }
    let begun = pump.now_us();
    loop {
        let _ = client.abandon(id);
        if client.retire(id) {
            return;
        }
        let waited = pump.now_us() - begun;
        assert!(waited < PATIENCE_US, "the place of the PUT was freed");
        pump.turn(client);
    }
}

/// One PUT of the writer: the object of key `n` at `generation`, `bytes` long, through the standing
/// PUT to its end, with its place freed behind it. Gives how it ended, the client's words for its
/// outcome, and the owner's status word where the owner turned it down.
fn put_on<'m>(
    client: &mut Client<'m, Observer>,
    pump: &mut impl Pump<'m, Observer>,
    (n, generation, bytes): (u8, u64, usize),
    wait_us: u64,
) -> (End, String, Option<String>) {
    let body = object(n, generation, bytes);
    let named = (key(n), CacheVersion(generation));
    let (id, ended) = put_ended(client, pump, named, &body, wait_us);
    let outcome = id.and_then(|id| client.put_outcome(id));
    let (end, words) = match (ended, id, outcome) {
        (Ok(()), ..) => (End::Published, "Published".to_owned()),
        (Err((Unpublished::Broken, words)), ..) => (End::Broken, words),
        (Err((_, words)), None, _) => (End::Unsent, words),
        (Err((_, words)), _, Some(UploadOutcome::Failed(_))) => (End::TurnedDown, words),
        (Err((_, words)), _, Some(UploadOutcome::NotStarted)) => (End::Unsent, words),
        (Err((_, words)), ..) => (End::Unanswered, words),
    };
    let status = match outcome {
        Some(UploadOutcome::Failed(status)) => Some(format!("{status:?}")),
        _ => None,
    };
    if let Some(id) = id {
        place_freed(client, pump, id);
    }
    (end, words, status)
}

/// The body of `write_on` over `transport`, as the process `pid`: one session as the other bodies
/// open it, then the keys of `load` in turn, pass behind pass, one generation more with each pass,
/// each PUT with a wait of `wait_us` at the most ([`put_on`]), to the end of `life_us` on the boot
/// clock of `now` or to a reading of `asked` that is true. `asked` is read right ahead of each PUT
/// and each opening, and `now` right ahead of each PUT's admission and behind its end. A PUT that
/// did not end published ends nothing: the next key follows, behind a new session that the client
/// is asked for ([`opened`]), which counts as not opened where it is not active inside the wait.
/// Each PUT's line goes to `record` by one write that has returned ahead of the next PUT's
/// admission; a write that fails ends the writer with no further PUT and no last line. Behind the
/// end the key `late`, where one is named and a PUT was published, is written once, at the load's
/// generation, and then the record's last line with `boot`. `tell` gets the `INSTANT load` line
/// behind the first published PUT's record line and the `LOAD` line at the end, and `say` the
/// `close` line of the session's report. The writer passes where one PUT or more was published,
/// none is a broken publication and every write of the record returned.
fn written_on<'m>(
    (who, pid): (Who, u32),
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, life_us, wait_us, late): (&Load, u64, u64, Option<u8>),
    (now, boot, asked): (&dyn Fn(u64) -> Pair, &str, &dyn Fn() -> bool),
    (record, say, tell): Sinks<'_>,
) -> Run {
    let mut client = match carried_client(who, view, releases, sources, transport, pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("write_on: {}", unopened(cause)));
            let passed = false;
            return Run {
                transport,
                ended,
                passed,
            };
        }
    };
    let (mut record, mut told) = (
        Record {
            sink: record,
            lines: 0,
        },
        Told::default(),
    );
    let tenure_of = |client: &Client<'m, Observer>| {
        let active = client.observe().active;
        active.map(|active| (active.tenure.generation.get(), active.tenure.epoch.get()))
    };
    // The line of a PUT that ended as `end` under the session at `tenure`: an end with no answer
    // names no tenure.
    let answered = |end: End, tenure: (u64, u32)| {
        matches!(end, End::Published | End::TurnedDown | End::Broken).then_some(tenure)
    };
    // The writer's one end, on the boot clock of `now`: its start and its life.
    let start = now(0);
    let until = start.1.saturating_add(life_us);
    // Whether the client's session is one to write under: it is none behind a PUT that did not end
    // published.
    let (mut serves, mut turn, mut failed) = (true, 0u64, None);
    let mut ended = loop {
        if asked() {
            break "signal";
        }
        let ahead = now(until);
        let left = until.saturating_sub(ahead.1);
        if left == 0 {
            break "time";
        }
        // What is left of the writer's time bounds the PUT and the opening.
        let (wait, from) = (wait_us.min(left), pump.now_us());
        let Some(tenure) = tenure_of(&client).filter(|_| serves) else {
            serves = opened(&mut client, pump, (from, wait));
            told.no_session += u64::from(!serves);
            continue;
        };
        let (keys, first) = (u64::from(load.keys), u64::from(load.first));
        let n = (first + turn % keys) as u8;
        let generation = load.generation.wrapping_add(turn / keys);
        let (end, outcome, status) = put_on(&mut client, pump, (n, generation, load.bytes), wait);
        let line = Line {
            put: turn,
            key: n,
            generation,
            tenure: answered(end, tenure),
            outcome,
            end,
            times: [ahead, now(until)],
            late: false,
        };
        // The line stands in the record, by a write that returned, ahead of the next admission.
        if let Err(error) = record.line(&line.told()) {
            failed = Some(error);
            break "record";
        }
        told.took(&line, status);
        if end == End::Published && told.published == 1 {
            let [asked, answered] = line.times.map(|time| timed(&time));
            let first = json!({ "put": line.put, "asked": asked, "answered": answered });
            let instant =
                json!({ "pid": pid, "boot": boot, "tenure": named(tenure), "first": first });
            tell(format!("INSTANT load {instant}"));
        }
        (serves, turn) = (end == End::Published, turn + 1);
    };
    // The late key: in no pass, once and last, behind a published PUT.
    if let (Some(n), true, true) = (late, told.published > 0, failed.is_none()) {
        let from = pump.now_us();
        if serves || opened(&mut client, pump, (from, wait_us)) {
            let (ahead, tenure) = (now(until), tenure_of(&client).unwrap_or_default());
            let put = (n, load.generation, load.bytes);
            let (end, outcome, status) = put_on(&mut client, pump, put, wait_us);
            let line = Line {
                put: turn,
                key: n,
                generation: load.generation,
                tenure: answered(end, tenure),
                outcome,
                end,
                times: [ahead, now(until)],
                late: true,
            };
            match record.line(&line.told()) {
                Ok(()) => told.took(&line, status),
                Err(error) => (failed, ended) = (Some(error), "record"),
            }
        }
    }
    if failed.is_none() {
        failed = record.closed(boot).err();
    }
    let kept = if failed.is_none() { "whole" } else { "failed" };
    tell(told.told((pid, boot), (kept, ended)));
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let lines = record.lines;
    let words = match &failed {
        None => format!("the record holds {lines} lines and their count"),
        Some(error) => format!(
            "a write of the record failed behind {lines} lines: {error}; the file holds no count \
             of its lines and is no record"
        ),
    };
    let ended = format!("write_on: ended at its {ended}; {words}; the session is closed");
    let passed = failed.is_none() && told.published > 0 && told.broken == 0;
    Run {
        transport,
        ended,
        passed,
    }
}

/// What `read_back` found of the record's keys, the lists of its `ACKED` line: the keys it read,
/// those exact at their last published generation, those exact at a later unanswered one, each
/// failing key with the fact of its word, and the keys that the record names with no published PUT.
#[derive(Debug, Default, PartialEq, Eq)]
struct Acked {
    asked: Vec<u8>,
    exact: Vec<u8>,
    later: Vec<u8>,
    failed: Vec<(u8, &'static str)>,
    unpromised: Vec<u8>,
}

impl Acked {
    /// The `ACKED` line.
    fn told(&self) -> String {
        let failed: Vec<Value> = (self.failed.iter())
            .map(|(key, fact)| json!({ "key": key, "word": format!("check:{fact}") }))
            .collect();
        let acked = json!({
            "asked": self.asked,
            "exact": self.exact,
            "later": self.later,
            "failed": failed,
            "unpromised": self.unpromised,
        });
        format!("ACKED {acked}")
    }
}

/// Reads key `n` back, an object of `bytes` bytes, through the standing `read`: at `last`, the
/// generation of its last published PUT, and behind a read of other bytes at each of `later`, the
/// generations of its unanswered PUTs behind that one, each by a read of its own. Gives whether the
/// key is exact at `last`, where it is exact at either.
///
/// # Errors
///
/// The fact of the failing word, `acked-miss`, `acked-bytes` or `acked-read`, the last with the
/// words of the read's end.
fn kept_at<'m>(
    client: &mut Client<'m, Observer>,
    pump: &mut impl Pump<'m, Observer>,
    (n, bytes, wait_us): (u8, usize, u64),
    (last, later): (u64, &[u64]),
) -> Result<bool, (&'static str, Option<String>)> {
    let mut read_at = |generation| {
        let at = Load {
            first: 0,
            keys: 0,
            bytes,
            generation,
            passes: 1,
        };
        super::super::read(client, pump, &at, n, wait_us)
    };
    match read_at(last) {
        Read::Exact => Ok(true),
        Read::Miss => Err(("acked-miss", None)),
        Read::Other(ended) => Err(("acked-read", Some(ended))),
        Read::OtherBytes => {
            let kept = later.iter().any(|later| read_at(*later) == Read::Exact);
            kept.then_some(false).ok_or(("acked-bytes", None))
        }
    }
}

/// The body of `read_back` over `transport`: `check`'s own rules for the carried open line `line`
/// and the session, over the keys of `fill` where a fill is named, and then each key that `record`
/// promises ([`Recorded::promised`], [`kept_at`]) as an object of `bytes` bytes. Every promised key
/// is read, also behind one that failed, and the result fails by the word of the first that failed.
/// A line that is no accepted open asks for no session, and a rule of `check` that failed reads no
/// promised key. Gives the run, whose status is the result's `ok`, the result and the lists of the
/// `ACKED` line. `say` gets the words of a read that ended otherwise and the `close` line.
fn read_back_over<'m>(
    who: Who,
    (view, releases, _): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (fill, bytes, wait_us): (Option<&Load>, usize, u64),
    (line, record): (Option<&OpenLine>, &Recorded),
    say: &mut dyn FnMut(String),
) -> (Run, Checked, Acked) {
    let (promised, unpromised) = record.promised();
    let mut acked = Acked {
        unpromised,
        ..Acked::default()
    };
    let unread = |transport, ended: String, found: Checked, acked| {
        let passed = false;
        let run = Run {
            transport,
            ended,
            passed,
        };
        (run, found, acked)
    };
    let open = match accepted(line) {
        Ok(open) => open,
        Err(found) => {
            let ended = "read_back: the carried open line decided, and no session was asked for";
            return unread(transport, ended.to_owned(), found, acked);
        }
    };
    let mut client = match carried_client(who, view, releases, Box::default(), transport, pump) {
        Ok(client) => client,
        Err((transport, cause)) => {
            let ended = format!("read_back: {}", unopened(cause));
            let found = Checked::failed(Some(open.0.open()), "session", None);
            return unread(*transport, ended, found, acked);
        }
    };
    // `check`'s own rules for the session and the line, over the fill's keys where one is named.
    let none = Load {
        first: 0,
        keys: 0,
        bytes,
        generation: 0,
        passes: 1,
    };
    let (fill, mut kept) = (fill.unwrap_or(&none), Vec::new());
    let mut found = checked(open, &mut client, pump, fill, wait_us, &mut kept);
    if found.ok {
        for (n, last, later) in promised {
            acked.asked.push(n);
            match kept_at(&mut client, pump, (n, bytes, wait_us), (last, &later)) {
                Ok(at_last) => {
                    found.first_hit_us.get_or_insert(pump.now_us());
                    let exact = if at_last {
                        &mut acked.exact
                    } else {
                        &mut acked.later
                    };
                    exact.push(n);
                }
                Err((fact, ended)) => {
                    kept.extend(ended.map(|ended| format!("read_back: key {n}: {ended}")));
                    acked.failed.push((n, fact));
                }
            }
        }
        if let Some((_, fact)) = acked.failed.first() {
            found = Checked::failed(found.open, fact, found.first_hit_us);
        }
    }
    kept.into_iter().for_each(&mut *say);
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let (ended, passed) = ("read_back: the session is closed".to_owned(), found.ok);
    let run = Run {
        transport,
        ended,
        passed,
    };
    (run, found, acked)
}

/// What an asker counted in one second of its run: the requests of each kind of [`ASKS`] that were
/// sent; the openings of a session that were asked for, and the sends of those openings, each
/// first send and each resend; the requests that found no place, by the cause of [`CAUSES`], and
/// those that found no session; the requests sent in it that ended with no answer; the datagrams
/// that the socket took from the owner's address and ports; and the fragments among them that the
/// client dropped as duplicates, as outside a window or as naming no request that stands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Second {
    sent: [u64; 3],
    sessions: u64,
    session_sends: u64,
    no_place: [u64; 2],
    no_session: u64,
    unanswered: u64,
    heard: u64,
    stray: u64,
}

impl Second {
    /// Whether the second is short: with a request that found no session, where fewer than
    /// [`PACE`] sends of an opening went out in it, and else where fewer than [`PACE`] requests of
    /// one kind were sent.
    fn short(&self) -> bool {
        match self.no_session {
            0 => self.sent.iter().any(|sent| *sent < PACE),
            _ => self.session_sends < PACE,
        }
    }

    /// The second as the object of the `ASKED` line.
    fn told(&self) -> Value {
        let [gets, puts, late] = self.sent;
        let no_place = json!({ (CAUSES[0]): self.no_place[0], (CAUSES[1]): self.no_place[1] });
        json!({
            "gets": gets, "puts": puts, "late": late, "sessions": self.sessions,
            "session_sends": self.session_sends, "no_place": no_place,
            "no_session": self.no_session, "without_session": self.no_session > 0,
            "unanswered": self.unanswered, "heard": self.heard, "stray": self.stray,
        })
    }
}

/// The line of four fields for the row that counts the packets at the former owner's address in
/// windows of sixty seconds, each a whole second of Unix time by this host's wall clock or
/// `unknown`: the last answer of the former owner, rounded down; the first answer of the
/// successor, rounded up; the instant at which the last request went out, rounded down; and the
/// clock error that the run read, in whole seconds, rounded up. Each rounding goes the way that
/// makes a window harder to count. The times are given in microseconds, and one that is not known
/// is given as `None` and printed as `unknown`: no field is left out, and no 0 stands for a value
/// that the run does not have.
fn windows(
    [former_last, successor_first, last_request]: [Option<u64>; 3],
    error_us: Option<u64>,
) -> String {
    let told = |known: Option<u64>| known.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    let (down, up) = (|us: u64| us / 1_000_000, |us: u64| us.div_ceil(1_000_000));
    format!(
        "former-last-answer={} successor-first-answer={} last-request={} clocks-error={}",
        told(former_last.map(down)),
        told(successor_first.map(up)),
        told(last_request.map(down)),
        told(error_us.map(up))
    )
}

/// A request of the asker in a place of its client's table: a GET with the bytes it handed over,
/// its key's number and who decided it, or a PUT with its object and whether its end was told.
enum Flying {
    Get {
        id: RequestId,
        bytes: Vec<u8>,
        n: u8,
        decided: Option<Decider>,
    },
    Put {
        put: Put,
        body: Vec<u8>,
        ended: bool,
    },
}

/// A request in flight: its kind by its place in [`ASKS`], the tenure of the session under which
/// it was admitted, and the reading of the clocks ahead of its admission.
struct Flight {
    ask: usize,
    tenure: (u64, u32),
    ahead: Pair,
    flying: Flying,
}

/// The body of `ask_on` over `transport`, as the process `pid`: one session as the other bodies
/// open it, of a client whose request table holds `places` requests, and then, to the end of
/// `life_us` on the boot clock of `now`, `pace` times in each
/// second one request of each kind of [`ASKS`]: a GET of one of `load`'s keys in turn, a PUT of
/// the key `own`, a generation more each time, and a GET of the key `late`, each with a wait of
/// `wait_us` at the most and no longer than what is left. A request is due by the clock: it is
/// admitted at the first reading at or behind its instant, stands in its place beside the others,
/// and is stepped behind each turn of the pump ([`fetched`], [`put_stepped`]); one that finds no
/// place or no session is counted for its second, and its turn passes. Where the client holds no
/// session, and behind a GET that its client ended at its wait, the client is asked for a
/// session, one opening at a time. Behind the last request `tell` gets the line of [`windows`],
/// with the successor's first answer as `first` gives it there and the clock error `error_us`,
/// and then the `ASKED` line; `say` gets the `close` line. The asker passes where no second of
/// its run is short ([`Second::short`]).
fn asked_on<'m>(
    (who, pid): (Who, u32),
    (view, releases, sources): Memory<'m>,
    transport: Observer,
    pump: &mut impl Pump<'m, Observer>,
    (load, [own, late], [life_us, wait_us, pace, places]): (&Load, [u8; 2], [u64; 4]),
    (now, boot, first, error_us): Readings<'_>,
    (say, tell): (&mut dyn FnMut(String), &mut dyn FnMut(String)),
) -> Run {
    let held = Some(places as u32);
    let opened = carried_client_in(held, who, view, releases, sources, transport, pump);
    let mut client = match opened {
        Ok(client) => client,
        Err((transport, cause)) => {
            let (transport, ended) = (*transport, format!("ask_on: {}", unopened(cause)));
            let passed = false;
            return Run {
                transport,
                ended,
                passed,
            };
        }
    };
    // The asker's one end, on the boot clock of `now`, and the instant at which each kind is due
    // next: the three stand a third of a period apart.
    let began = now(0);
    let (until, period) = (began.1.saturating_add(life_us), 1_000_000 / pace);
    let mut due = [0, 1, 2].map(|kind| began.1 + kind * period / 3);
    let (mut seconds, mut answers) = (Vec::<Second>::new(), Vec::<Value>::new());
    let (mut flights, mut sent) = (Vec::<Flight>::new(), [0u64; 3]);
    // The opening that stands, by the reading ahead of it and the pump's clock there; whether a
    // session is to be asked for; and the client's counts as last read: the owner's datagrams
    // that the socket took, the sends of the opening that stands, and the fragments dropped.
    let (mut opening, mut wanted) = (None::<(Pair, u64)>, false);
    let mut taken = client.transport().counts.marks().0;
    let (mut hellos, mut dropped) = (client.bootstrap_sent(), client.fetch_report().dropped);
    // The reading ahead of the last request that went out, and the one behind the last answer.
    let (mut last_request, mut last_answer) = (None::<Pair>, None::<Pair>);
    let second_of = |time: &Pair| ((time.1 - began.1) / 1_000_000) as usize;
    loop {
        let at = now(until);
        if at.1 >= until {
            break;
        }
        let index = second_of(&at);
        seconds.resize(seconds.len().max(index + 1), Second::default());
        let second = &mut seconds[index];
        let active = client.observe().active;
        if let Some((ahead, from)) = opening {
            match client.state() {
                SessionState::Active => {
                    let tenure = active.map(|active| {
                        named((active.tenure.generation.get(), active.tenure.epoch.get()))
                    });
                    let [asked, answered] = [ahead, at].map(|time| timed(&time));
                    answers.push(json!({
                        "ask": "session", "kind": "session", "status": null,
                        "tenure": tenure, "asked": asked, "answered": answered,
                    }));
                    (opening, last_answer) = (None, Some(at));
                }
                SessionState::Opening if pump.now_us() - from < wait_us => {}
                _ => {
                    client.abandon_opening();
                    opening = None;
                }
            }
        }
        // What is left of the asker's time bounds each wait.
        let (from, wait) = (pump.now_us(), wait_us.min(until - at.1));
        for kind in 0..ASKS.len() {
            if at.1 < due[kind] {
                continue;
            }
            // The turn of this kind passes whether or not its request is sent, and the turns that
            // a late reading skipped are not made up: nothing is waited for.
            due[kind] += period * ((at.1 - due[kind]) / period + 1);
            let Some(active) = active else {
                (second.no_session, wanted) = (second.no_session + 1, true);
                continue;
            };
            let tenure = (active.tenure.generation.get(), active.tenure.epoch.get());
            // A refusal names its cause by its place in `CAUSES`, and none for want of a session.
            let flying = if kind == 1 {
                let generation = load.generation.wrapping_add(sent[kind]);
                let body = object(own, generation, load.bytes);
                let named = (key(own), CacheVersion(generation));
                let pressure = format!("{:?}", PutRefused::RequestPressure);
                put_admitted(&mut client, named, &body, (from, wait))
                    .map(|put| {
                        let ended = false;
                        Flying::Put { put, body, ended }
                    })
                    .map_err(|(_, words)| (words == pressure).then_some(0))
            } else {
                let turn = (sent[kind] % u64::from(load.keys)) as u32;
                let n = if kind == 0 {
                    (load.first + turn) as u8
                } else {
                    late
                };
                let got = client.get(key(n), 0, BODY_CAP as u32, from, wait);
                got.map(|id| {
                    let (bytes, decided) = (Vec::new(), None);
                    Flying::Get {
                        id,
                        bytes,
                        n,
                        decided,
                    }
                })
                .map_err(|refused| match refused {
                    GetRefused::RequestPressure => Some(0),
                    GetRefused::ReceivePressure => Some(1),
                    GetRefused::NoSession | GetRefused::Unrouted => None,
                })
            };
            match flying {
                Ok(flying) => {
                    (second.sent[kind], sent[kind]) = (second.sent[kind] + 1, sent[kind] + 1);
                    let (ask, ahead) = (kind, at);
                    flights.push(Flight {
                        ask,
                        tenure,
                        ahead,
                        flying,
                    });
                    last_request = Some(at);
                }
                Err(Some(cause)) => second.no_place[cause] += 1,
                Err(None) => (second.no_session, wanted) = (second.no_session + 1, true),
            }
        }
        if wanted && opening.is_none() {
            // The client counts the sends of an opening from 0.
            client.session(from);
            (opening, wanted, hellos) = (Some((at, from)), false, 0);
            (second.sessions, last_request) = (second.sessions + 1, Some(at));
        }
        pump.turn(&mut client);
        // What the turn brought counts for the second of the reading ahead of it: the owner's
        // datagrams, the fragments that the client dropped, and the sends of an opening, which
        // the client counts anew behind a CHALLENGE that it took.
        let heard = client.transport().counts.marks().0;
        let (fragments, sends) = (client.fetch_report().dropped, client.bootstrap_sent());
        second.heard += heard - taken;
        second.stray += fragments - dropped;
        second.session_sends += if sends < hellos {
            sends
        } else {
            sends - hellos
        };
        (taken, dropped, hellos) = (heard, fragments, sends);
        // Each request in flight is stepped behind the turn, with no wait for any: an end that a
        // step finds is told at the reading behind the turn.
        let behind = now(until);
        flights.retain_mut(|flight| {
            let (ask, tenure) = (ASKS[flight.ask], named(flight.tenure));
            let [asked, answered] = [flight.ahead, behind].map(|time| timed(&time));
            let answer = |kind: &str, status: Option<String>| {
                json!({
                    "ask": ask, "kind": kind, "status": status,
                    "tenure": tenure, "asked": asked, "answered": answered,
                })
            };
            // What the request's end tells, and whether the request still holds its place.
            let (told, holds) = match &mut flight.flying {
                Flying::Get {
                    id,
                    bytes,
                    n,
                    decided,
                } => {
                    let terminal = client.terminal(*id);
                    *decided = terminal.map(|terminal| terminal.decided_by).or(*decided);
                    let Some(outcome) = fetched(&mut client, *id, bytes) else {
                        return true;
                    };
                    let owners = *decided == Some(Decider::Owner);
                    wanted |= *decided == Some(Decider::Wait);
                    let word = |status| Some(format!("{status:?}"));
                    let told = match outcome {
                        Outcome::Complete if *bytes == object(*n, load.generation, load.bytes) => {
                            Some(("exact", None))
                        }
                        Outcome::Complete => Some(("other-bytes", None)),
                        Outcome::Missing if flight.ask == 2 => Some(("miss-of-the-late-key", None)),
                        Outcome::Missing => Some(("miss", None)),
                        Outcome::Pressure(status) => Some(("turned-down", word(status))),
                        Outcome::Failed(status) | Outcome::Incomplete(status) if owners => {
                            Some(("turned-down", word(status)))
                        }
                        Outcome::Failed(_) | Outcome::Incomplete(_) => None,
                    };
                    (told, false)
                }
                Flying::Put { put, body, ended } => {
                    let found = match *ended {
                        true => None,
                        false => put_stepped(&mut client, put, body, pump.now_us()),
                    };
                    // A PUT holds its place behind its end until its client lets it go.
                    let held = |client: &mut Client<'m, Observer>| {
                        let _ = client.abandon(put.id);
                        !client.retire(put.id)
                    };
                    let Some(found) = found else {
                        return !*ended || held(&mut client);
                    };
                    *ended = true;
                    let outcome = client.put_outcome(put.id);
                    if outcome.is_none() {
                        client.cancel(put.id);
                    }
                    let told = match (found, outcome) {
                        (Ok(()), _) | (_, Some(UploadOutcome::Published)) => {
                            Some(("acknowledged", None))
                        }
                        (_, Some(UploadOutcome::Failed(status))) => {
                            Some(("turned-down", Some(format!("{status:?}"))))
                        }
                        _ => None,
                    };
                    (told, held(&mut client))
                }
            };
            // A request with no answer counts for the second in which it went out.
            match told {
                Some((kind, status)) => {
                    answers.push(answer(kind, status));
                    last_answer = Some(behind);
                }
                None => seconds[second_of(&flight.ahead)].unanswered += 1,
            }
            holds
        });
    }
    // Every second of the run has its object, and a short one is named with its counts.
    let whole = (life_us / 1_000_000) as usize;
    seconds.resize(seconds.len().max(whole), Second::default());
    let short: Vec<Value> = (seconds.iter().enumerate())
        .filter(|(_, second)| second.short())
        .map(|(index, second)| {
            let mut short = second.told();
            short["second"] = json!(index);
            short
        })
        .collect();
    let unanswered: u64 = seconds.iter().map(|second| second.unanswered).sum();
    let seconds: Vec<Value> = seconds.iter().map(Second::told).collect();
    // Behind the last request and ahead of the report: the four fields of the counting row.
    let walls = [last_answer, first(), last_request].map(|time| time.map(|(wall, _)| wall));
    tell(windows(walls, error_us));
    let asked = json!({
        "pid": pid, "boot": boot, "began": timed(&began), "pace": pace, "wait_us": wait_us,
        "places": places, "late_key": late, "seconds": seconds, "answers": answers,
        "unanswered": unanswered, "in_flight": flights.len(),
        "last_request": last_request.as_ref().map(timed), "short": short, "ended": "time",
    });
    tell(format!("ASKED {asked}"));
    let (report, transport) = client.close(pump.now_us());
    say(format!("close {report:?}"));
    let ended = "ask_on: ended at its time; the session is closed".to_owned();
    let passed = short.is_empty();
    Run {
        transport,
        ended,
        passed,
    }
}

/// The joined rule over an asker's line and the next owner's first answer: which answers of the
/// former owner lie behind that answer. `asked` is the object of an `ASKED` line, `first` that of
/// an `INSTANT load` or a `READER BEGAN` line, `record` the record of the writer that put the late
/// key, where one is given, and `error_us` the clock error that the caller gives. The instant is
/// the boot time of the first answer's `answered`, and a time lies behind another where it reads
/// later by more than the error: every comparison is of boot times, and no wall time is read.
/// Gives the object of the `FORMER` line: `failing`, each answer of a kind that fails which lies
/// behind the instant, and each miss of the late key that lies behind the instant or behind the
/// record's acknowledgment of that key; `listed`, the turn-downs and the sessions behind the
/// instant; of the seconds that begin behind the instant, `unanswered`, the count of the requests
/// that went out in them and had no answer, with those seconds' numbers, and `unnamed`, the
/// numbers of those that took a datagram of the owner's ports which no named answer accounts for;
/// and `ok`, true where `failing` is empty.
///
/// # Errors
///
/// The refusal's line for inputs that name two boot ids, which is a record of two boots, and for
/// a line that lacks a member the rule reads or holds an answer of no known kind.
fn former(
    asked: &Value,
    first: &Value,
    record: Option<&Recorded>,
    error_us: u64,
) -> Result<Value, String> {
    let lacks = |what: &str| format!("a line holds no {what}");
    let (_, instant) = pair(&first["first"]["answered"]).ok_or_else(|| lacks("first answer"))?;
    let boot = asked["boot"].as_str().ok_or_else(|| lacks("boot id"))?;
    let others = [
        first["boot"].as_str(),
        record.map(|record| record.boot.as_str()),
    ];
    if let Some(other) = others.iter().flatten().find(|other| **other != boot) {
        return Err(format!(
            "the lines name two boots, {boot} and {other}: a record of two boots is not joined"
        ));
    }
    let acknowledged = record.and_then(Recorded::late_acknowledged);
    let behind = |time: u64, of: u64| time > of.saturating_add(error_us);
    let (mut failing, mut listed) = (Vec::new(), Vec::new());
    let answers = asked["answers"].as_array();
    for answer in answers.ok_or_else(|| lacks("list of answers"))? {
        let kind = answer["kind"]
            .as_str()
            .ok_or_else(|| lacks("kind of an answer"))?;
        let (_, at) = pair(&answer["answered"]).ok_or_else(|| lacks("time of an answer"))?;
        let fails = match kind {
            "exact" | "other-bytes" | "miss" | "acknowledged" | "miss-of-the-late-key" => true,
            "turned-down" | "session" => false,
            other => return Err(format!("an answer is of the kind {other}, which is none")),
        };
        let late = kind == "miss-of-the-late-key"
            && acknowledged.is_some_and(|(_, acknowledged)| behind(at, acknowledged));
        let lies = match (behind(at, instant), late) {
            (true, true) => "the-first-answer-and-the-late-key-s-acknowledgment",
            (true, false) => "the-first-answer",
            (false, true) => "the-late-key-s-acknowledgment",
            (false, false) => continue,
        };
        let mut named = answer.clone();
        named["behind"] = json!(lies);
        if fails {
            failing.push(named);
        } else {
            listed.push(named);
        }
    }
    let (_, began) = pair(&asked["began"]).ok_or_else(|| lacks("start of the asker"))?;
    let seconds = asked["seconds"].as_array();
    let seconds = seconds.ok_or_else(|| lacks("list of seconds"))?;
    // The seconds that begin behind the instant: each with its number, its count of the requests
    // that went out in it and had no answer, and whether it holds a datagram that no named answer
    // accounts for, a fragment that the client dropped or a datagram in a second with no answer.
    let second_of = |answer: &Value| {
        let at = pair(&answer["answered"]).and_then(|(_, at)| at.checked_sub(began));
        at.map(|since| since / 1_000_000)
    };
    let count = |second: &Value, member: &str| second[member].as_u64().unwrap_or(0);
    let later: Vec<(u64, u64, bool)> = (seconds.iter().zip(0u64..))
        .filter(|(_, index)| behind(began.saturating_add(index * 1_000_000), instant))
        .map(|(second, index)| {
            let answered = answers.into_iter().flatten();
            let answered = answered.filter(|answer| second_of(answer) == Some(index));
            let unnamed =
                count(second, "stray") > 0 || (count(second, "heard") > 0 && answered.count() == 0);
            (index, count(second, "unanswered"), unnamed)
        })
        .collect();
    let unanswered: Vec<u64> = (later.iter())
        .filter(|(_, unanswered, _)| *unanswered > 0)
        .map(|(index, ..)| *index)
        .collect();
    let sent: u64 = later.iter().map(|(_, unanswered, _)| unanswered).sum();
    let unnamed: Vec<u64> = (later.iter())
        .filter(|(.., unnamed)| *unnamed)
        .map(|(index, ..)| *index)
        .collect();
    let late_key = if acknowledged.is_some() {
        "asked"
    } else {
        "not-asked"
    };
    let boots = if first["boot"].is_null() {
        "unread"
    } else {
        "one"
    };
    Ok(json!({
        "ok": failing.is_empty(), "instant_boot_us": instant, "error_us": error_us,
        "failing": failing, "listed": listed,
        "unanswered": { "count": sent, "seconds": unanswered }, "unnamed": unnamed,
        "late_key": late_key, "boot": boots,
    }))
}

/// The object of the one line of `text` that opens with one of `tags` and a space.
///
/// # Errors
///
/// The refusal's words for a text with no such line or with two, and for a line whose rest is no
/// JSON object.
fn tagged(text: &str, tags: &[&str]) -> Result<Value, String> {
    let of = tags.join(" or ");
    let rest = |line: &str| {
        let rest = tags.iter().find_map(|tag| line.strip_prefix(tag));
        rest.and_then(|rest| rest.strip_prefix(' '))
            .map(str::to_owned)
    };
    let mut lines = text.lines().filter_map(rest);
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err(format!("it holds not one line of {of}"));
    };
    let object = serde_json::from_str::<Value>(&line).ok();
    let object = object.filter(Value::is_object);
    object.ok_or_else(|| format!("its line of {of} holds no JSON object"))
}

/// The words of `write_on`: its load, its longest time and the longest wait of one PUT, both in
/// microseconds, and the late key's number where one is named.
type Writer = (Load, (u64, u64), Option<u8>);
/// The words of `ask_on`: the fill's load, its own key's number and the late key's, its longest
/// time, the longest wait of one request, both in microseconds, its pace and the places of its
/// client, and the clock error that the run read, in microseconds, where its word is set.
type Asker = (Load, [u8; 2], [u64; 4], Option<u64>);
/// The words of `read_back`: the fill's load where its keys are read too, the length of an object,
/// the record, and the carried open line.
type Reader = (Option<Load>, usize, Recorded, Option<OpenLine>);
/// The words of `judge_asked`: the objects of the `ASKED` line and of the first answer's line, the
/// record where one is named, and the clock error in microseconds.
type Judge = (Value, Value, Option<Recorded>, u64);

/// The number of one key that the word `name` holds, 0 to the greatest key number, or `None` where
/// the word is unset.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a value that is no such number.
fn key_word(word: &dyn Fn(&str) -> Option<String>, name: &str) -> Result<Option<u8>, String> {
    let Some(text) = word(name) else {
        return Ok(None);
    };
    let number = text.parse::<u8>().ok().map(Some);
    number.ok_or_else(|| format!("{name}={text} is no key number up to {KEY_MAX}"))
}

/// The key of the word `name`, which has to be set and to name none of the keys of `load`, the
/// load of `whose`.
///
/// # Errors
///
/// The refusal's line, by the word's name.
fn own_key(
    word: &dyn Fn(&str) -> Option<String>,
    name: &str,
    (load, whose): (&Load, &str),
) -> Result<u8, String> {
    let n = key_word(word, name)?.ok_or_else(|| format!("{name} is not set"))?;
    match load.numbers().any(|held| held == n) {
        true => Err(format!("{name}={n} is one of the keys of the {whose}")),
        false => Ok(n),
    }
}

/// The path that the word `name` holds, as `file` gives it.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a word that is unset.
fn file_word(file: &dyn Fn(&str) -> Option<PathBuf>, name: &str) -> Result<PathBuf, String> {
    file(name).ok_or_else(|| format!("{name} is not set"))
}

/// The text of the file at `path`, which the word `name` gave: a regular file of text,
/// [`RECORD_BYTES`] at the most, opened without a wait.
///
/// # Errors
///
/// The refusal's line, by the word's name.
fn text_at(path: &Path, name: &str) -> Result<String, String> {
    let bytes = crate::bind::Host::bytes_of(path, RECORD_BYTES);
    let text = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
    text.ok_or_else(|| format!("{name}={} is no regular file of text", path.display()))
}

/// The record in the file at `path`, which `KESTRIKE_WRITER_RECORD` gave.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a file that does not read or is no record
/// ([`Recorded::read`]).
fn record_at(path: &Path) -> Result<Recorded, String> {
    let name = "KESTRIKE_WRITER_RECORD";
    let record = Recorded::read(&text_at(path, name)?);
    record.map_err(|refused| format!("{name}={}: {refused}", path.display()))
}

/// The words of `write_on`, but the record's path: the load as the parent's `fill` reads it, with
/// no count of passes, the two bounds, and the late key, which is none of the load's keys.
///
/// # Errors
///
/// The refusal's line, by the word's name.
fn writer_words(word: &dyn Fn(&str) -> Option<String>) -> Result<Writer, String> {
    if let Some(text) = word("KESTRIKE_EXERCISE_PASSES") {
        return Err(format!(
            "KESTRIKE_EXERCISE_PASSES={text} is set: `write_on` writes pass behind pass to the \
             end of its seconds"
        ));
    }
    let load = Load::of(word)?;
    let bounds = bounds_of(
        word,
        ["KESTRIKE_WRITER_SECONDS", "KESTRIKE_WRITER_WAIT_US"],
        1_000,
    )?;
    let late = "KESTRIKE_LATE_KEY";
    let late = match word(late) {
        Some(_) => Some(own_key(word, late, (&load, "load"))?),
        None => None,
    };
    Ok((load, bounds, late))
}

/// The words of `ask_on`: the fill's load as the parent's `check` reads it, the two bounds, the
/// pace, and the asker's own key and the late key, neither one of the fill's and not the same.
///
/// # Errors
///
/// The refusal's line, by the word's name; by the names of the pace and the wait where the two ask
/// for more places than the client's request table holds; and by the names of both keys where
/// they name one.
fn asker_words(word: &dyn Fn(&str) -> Option<String>) -> Result<Asker, String> {
    let load = read_load(word)?;
    let names = ["KESTRIKE_ASKER_SECONDS", "KESTRIKE_ASKER_WAIT_US"];
    let (life_us, wait_us) = bounds_of(word, names, ASKER_WAIT_US)?;
    let name = "KESTRIKE_ASKER_PACE";
    let text = word(name).ok_or_else(|| format!("{name} is not set"))?;
    let pace = text
        .parse()
        .ok()
        .filter(|pace| (PACE..=1_000).contains(pace));
    let pace: u64 =
        pace.ok_or_else(|| format!("{name}={text} is no whole number from {PACE} to 1000"))?;
    let places = places_for(pace, wait_us);
    if places > PLACES {
        return Err(format!(
            "{name}={pace} and {}={wait_us} ask for {places} places, and an asker's client holds \
             {PLACES} at the most: {} requests in each second, each in its place for its wait",
            names[1],
            ASKS.len() as u64 * pace
        ));
    }
    let fill = (&load, "fill");
    let own = own_key(word, "KESTRIKE_ASKER_KEY", fill)?;
    let late = own_key(word, "KESTRIKE_LATE_KEY", fill)?;
    if own == late {
        return Err(format!(
            "KESTRIKE_ASKER_KEY and KESTRIKE_LATE_KEY both name key {own}"
        ));
    }
    let error_us = clock_error(word)?;
    Ok((
        load,
        [own, late],
        [life_us, wait_us, pace, places],
        error_us,
    ))
}

/// The places that a pace and a longest wait ask for: one for each request that can stand at
/// once, a request of each kind of [`ASKS`] `pace` times in a second, each for `wait_us`.
fn places_for(pace: u64, wait_us: u64) -> u64 {
    (ASKS.len() as u64 * pace * wait_us).div_ceil(1_000_000)
}

/// The clock error of `KESTRIKE_CLOCK_ERROR_US` in microseconds, or `None` where the word is
/// unset.
///
/// # Errors
///
/// The refusal's line, by the word's name, for a value that is no whole number.
fn clock_error(word: &dyn Fn(&str) -> Option<String>) -> Result<Option<u64>, String> {
    let name = "KESTRIKE_CLOCK_ERROR_US";
    let Some(text) = word(name) else {
        return Ok(None);
    };
    let error_us = text.parse().map(Some);
    error_us.map_err(|_| format!("{name}={text} is no whole number of microseconds"))
}

/// The words of `read_back`: the length of an object, and with `KESTRIKE_EXERCISE_KEYS` set the
/// fill's load as the parent's `check` reads it; the record of `KESTRIKE_WRITER_RECORD`; and the
/// open line of `KESTRIKE_OPEN_LINE`. `file` gives a word's path.
///
/// # Errors
///
/// The refusal's line, by the word's name: as the parent's `check` for the load's words, with the
/// generation refused where it is set and the count of keys is not; for a record's word that is
/// unset and a file that is no record; and for an open line's word that is unset.
fn reader_words(
    word: &dyn Fn(&str) -> Option<String>,
    file: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<Reader, String> {
    let (keys, generation) = ("KESTRIKE_EXERCISE_KEYS", "KESTRIKE_EXERCISE_GENERATION");
    let fills = word(keys).is_some();
    if let Some(text) = word(generation).filter(|_| !fills) {
        return Err(format!(
            "{generation}={text} is set and {keys} is not: a fill's keys are read under both"
        ));
    }
    // With no fill named, the length is read as the load's own reader reads it, over one key.
    let alone = |name: &str| match name {
        name if name == keys => Some("1".to_owned()),
        name if name == generation => Some("0".to_owned()),
        name => word(name),
    };
    let load = if fills {
        read_load(word)?
    } else {
        read_load(&alone)?
    };
    let record = record_at(&file_word(file, "KESTRIKE_WRITER_RECORD")?)?;
    let line = file_word(file, "KESTRIKE_OPEN_LINE")?;
    Ok((
        fills.then_some(load),
        load.bytes,
        record,
        open_line_at(&line),
    ))
}

/// The words of `judge_asked`: the one `ASKED` line of the file of `KESTRIKE_ASKED_LINE`, the one
/// `INSTANT load` or `READER BEGAN` line of the file of `KESTRIKE_FIRST_ANSWER`, the record of
/// `KESTRIKE_WRITER_RECORD` where that word is set, and the microseconds of
/// `KESTRIKE_CLOCK_ERROR_US`. `file` gives a word's path.
///
/// # Errors
///
/// The refusal's line, by the word's name.
fn judge_words(
    word: &dyn Fn(&str) -> Option<String>,
    file: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<Judge, String> {
    let line = |name: &str, tags: &[&str]| {
        let path = file_word(file, name)?;
        let line = tagged(&text_at(&path, name)?, tags);
        line.map_err(|refused| format!("{name}={}: {refused}", path.display()))
    };
    let asked = line("KESTRIKE_ASKED_LINE", &["ASKED"])?;
    let first = line("KESTRIKE_FIRST_ANSWER", &FIRST)?;
    let record = file("KESTRIKE_WRITER_RECORD");
    let record = record.map(|path| record_at(&path)).transpose()?;
    let name = "KESTRIKE_CLOCK_ERROR_US";
    let error_us = clock_error(word)?.ok_or_else(|| format!("{name} is not set"))?;
    Ok((asked, first, record, error_us))
}

/// Writes `lines` to standard output in one write, each behind a line feed as the `RESULT` line
/// is written.
fn told_out(lines: &[String]) {
    let lines: String = lines.iter().map(|line| format!("\n{line}\n")).collect();
    let mut out = std::io::stdout();
    let wrote = out.write_all(lines.as_bytes()).and_then(|()| out.flush());
    wrote.expect("standard output takes the line");
}

/// The path of a word of the process's environment.
fn path_word(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// The entry point `write_on` of the parent module (the module's text states the words, the
/// record, the two lines and what passes).
pub(super) fn write_on() {
    let words = writer_words(&word).and_then(|words| {
        let record = file_word(&path_word, "KESTRIKE_WRITER_RECORD")?;
        Ok((words, record))
    });
    let ((load, (life_us, wait_us), late), record) =
        words.unwrap_or_else(|refused| turned_down(refused));
    let who = (carried(client_index()), std::process::id());
    let mut record = record_made(&record).unwrap_or_else(|refused| turned_down(refused));
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("write_on: {load:?}");
    let boot = boot_id();
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let (bounds, pump) = ((&load, life_us, wait_us, late), &mut Wall::new());
            let clocks: (&dyn Fn(u64) -> Pair, _, &dyn Fn() -> bool) =
                (&clocks, boot.as_str(), &Serving::requested);
            let tell = &mut |line: String| told_out(&[line]);
            let lines: Sinks<'_> = (&mut record, &mut said, tell);
            written_on(who, memory, transport, pump, bounds, clocks, lines)
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// The entry point `read_back` of the parent module (the module's text states the words, the two
/// lines and what fails).
pub(super) fn read_back() {
    let begun = Instant::now();
    let words = reader_words(&word, &path_word);
    let (fill, bytes, record, line) = words.unwrap_or_else(|refused| turned_down(refused));
    let who = carried(client_index());
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("read_back: {fill:?}, objects of {bytes} bytes");
    let mut pump = Wall {
        start: begun,
        corpus: Corpus::new(),
    };
    let ran = under_the_handler(|| {
        over_heap(|memory| {
            let say = &mut |line| eprintln!("{line}");
            let (load, lines) = ((fill.as_ref(), bytes, WAIT_US), (line.as_ref(), &record));
            read_back_over(who, memory, transport, &mut pump, load, lines, say)
        })
    });
    let (run, found, acked) = ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound));
    // One write holds the keys' line and the result's.
    let result = format!("RESULT {}", result(&found));
    told_out(&[acked.told(), result]);
    ended(run);
}

/// The entry point `ask_on` of the parent module (the module's text states the words, the line
/// and what passes).
pub(super) fn ask_on() {
    let words = asker_words(&word);
    let (load, keys, bounds, error_us) = words.unwrap_or_else(|refused| turned_down(refused));
    let answered = path_word("KESTRIKE_FIRST_ANSWER");
    let who = (carried(client_index()), std::process::id());
    let transport = started(&word).unwrap_or_else(|refused| turned_down(refused));
    eprintln!("ask_on: {load:?}");
    let boot = boot_id();
    // The successor's first answer, as the file of its word holds it at the asker's end.
    let first = || {
        let text = text_at(answered.as_ref()?, "KESTRIKE_FIRST_ANSWER").ok()?;
        pair(&tagged(&text, &FIRST).ok()?["first"]["answered"])
    };
    let ran = under_the_handler(|| {
        over_heap_of(bounds[3] as u32, |memory| {
            let (asks, pump) = ((&load, keys, bounds), &mut Wall::new());
            let clocks: Readings<'_> = (&clocks, boot.as_str(), &first, error_us);
            let tell = &mut |line: String| told_out(&[line]);
            let lines: (&mut dyn FnMut(String), &mut dyn FnMut(String)) = (&mut said, tell);
            asked_on(who, memory, transport, pump, asks, clocks, lines)
        })
    });
    ended(ran.unwrap_or_else(|unwound| std::panic::resume_unwind(unwound)));
}

/// The entry point `judge_asked` of the parent module (the module's text states the words, the
/// line and what fails).
pub(super) fn judge_asked() {
    let words = judge_words(&word, &path_word);
    let (asked, first, record, error_us) = words.unwrap_or_else(|refused| turned_down(refused));
    let judged = former(&asked, &first, record.as_ref(), error_us);
    let judged = judged.unwrap_or_else(|refused| turned_down(refused));
    told_out(&[format!("FORMER {judged}")]);
    let ok = judged["ok"] == json!(true);
    assert!(
        ok,
        "an answer of the former owner lies behind the next owner's first answer"
    );
}

/// The sink of a case's record, which the case reads while the writer writes: the bytes that a
/// write took, the count of the writes, and the write from which on each fails as a write to a
/// full disk does.
#[derive(Clone, Default)]
struct Kept {
    bytes: Rc<RefCell<Vec<u8>>>,
    writes: Rc<Cell<u64>>,
    full_from: Rc<Cell<Option<u64>>>,
}

impl std::io::Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let write = self.writes.replace(self.writes.get() + 1);
        if self.full_from.get().is_some_and(|from| write >= from) {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Kept {
    fn text(&self) -> String {
        String::from_utf8(self.bytes.borrow().clone()).expect("a record of text")
    }

    /// The lines that the sink holds, each one JSON object.
    fn rows(&self) -> Vec<Value> {
        let rows = self.text();
        let rows = rows.lines().map(serde_json::from_str);
        rows.collect::<Result<_, _>>().expect("lines of JSON")
    }
}

/// A reading that a writer's case steers by: of the stop flag, which stands right ahead of a PUT
/// or an opening, or of the clocks, each by its count from 0. The clocks are read once at the
/// writer's start and then ahead of each PUT's admission and behind its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Flag(u64),
    Clock(u64),
}

/// The object of the one line of `told` that opens with `tag`.
fn line_of_tag(told: &[String], tag: &str) -> Value {
    tagged(&told.join("\n"), &[tag]).unwrap_or_else(|refused| panic!("{refused}: {told:?}"))
}

/// Runs the writer's body as process 77 of the boot `boot-a` against the made owners, as their
/// peer `peer`: `load` with a life of `life_us`, a wait of the cases' own for one PUT and the late
/// key `late`, its record into `sink`. The boot clock is the pump's clock at the end of its last
/// turn, and the wall clock stands nine thousand seconds above it. `steer` is told each reading
/// with the owners' deaf flag and what the case shares with them, and what it gives for a reading
/// of the flag is the flag. Gives each line the body told or said, in their order, the run's last
/// line, whether it passed, and the socket's counts.
fn writer(
    peer: usize,
    (load, life_us, late): (Load, u64, Option<u8>),
    sink: &Kept,
    steer: impl Fn(Reading, &Cell<bool>, &Held) -> bool,
) -> (Vec<String>, String, bool, Counts) {
    let deaf = Cell::new(false);
    made(peer, &deaf, |who, memory, transport, pump, held| {
        let (flags, clocks, told) = (Cell::new(0), Cell::new(0), RefCell::new(Vec::new()));
        let asked = || steer(Reading::Flag(flags.replace(flags.get() + 1)), &deaf, held);
        let now = |_: u64| {
            steer(
                Reading::Clock(clocks.replace(clocks.get() + 1)),
                &deaf,
                held,
            );
            (9_000_000_000 + held.at.get(), held.at.get())
        };
        let keep = |line: String| told.borrow_mut().push(line);
        let mut record = sink.clone();
        let sinks: Sinks<'_> = (&mut record, &mut &keep, &mut &keep);
        let bounds = (&load, life_us, SIM_WAIT_US, late);
        let clocks: (&dyn Fn(u64) -> Pair, &str, &dyn Fn() -> bool) = (&now, "boot-a", &asked);
        let run = written_on((who, 77), memory, transport, pump, bounds, clocks, sinks);
        let counts = run.transport.counts.clone();
        let (line, passed) = run.closed();
        (told.into_inner(), line, passed, counts)
    })
}

/// A writer of two keys against an owner that hears nothing from the reading of the flag ahead of
/// the fourth PUT on, for 300 milliseconds of the pump's clock. Three PUTs are published, the
/// fourth, key 3 of the second pass, has no answer, and the writer goes on: it asks for a session
/// until the owner hears again and publishes the next key, key 2 of the third pass, and further
/// ones to the end of its time. A writer that ended at its first PUT that was not published would
/// hold four lines, and one that left the place of that PUT standing would be turned down for
/// want of a place behind two such PUTs. The record is whole and names the PUT with no answer as
/// `unanswered`, under no tenure and with the client's word; each line holds the members of the
/// module's text and no other, so no key stands in it. `INSTANT load` is told once, for the
/// first PUT, and `LOAD` counts what the record holds.
#[test]
fn an_owner_that_goes_silent_between_two_puts_ends_no_writer() {
    let (sink, silent) = (Kept::default(), Cell::new(None));
    let steer = |reading: Reading, deaf: &Cell<bool>, held: &Held| {
        if reading == Reading::Flag(3) {
            silent.set(Some(held.at.get()));
        }
        deaf.set(
            silent
                .get()
                .is_some_and(|from| held.at.get() < from + 300_000),
        );
        false
    };
    let (told, line, passed, _) = writer(1, (load_of(2, 2), 600_000, None), &sink, steer);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    let ends = |line: &Line| (line.key, line.generation, line.end, line.tenure);
    let first: Vec<_> = record.lines.iter().take(5).map(ends).collect();
    let published = |key, generation| (key, generation, End::Published, Some((1, 2)));
    let held = [
        published(2, 7),
        published(3, 7),
        published(2, 8),
        (3, 8, End::Unanswered, None),
        published(2, 9),
    ];
    assert_eq!(first, held, "{line}");
    assert_eq!(record.lines[3].outcome, "Unknown");
    let members = [
        "answered",
        "asked",
        "end",
        "generation",
        "key",
        "outcome",
        "put",
        "tenure",
    ];
    for row in &sink.rows()[..record.lines.len()] {
        let names: Vec<&String> = row.as_object().expect("an object").keys().collect();
        assert_eq!(names, members, "{row}");
    }
    let count = |end| record.lines.iter().filter(|line| line.end == end).count();
    let load = line_of_tag(&told, "LOAD");
    assert!(count(End::Published) > 4, "{load}");
    assert_eq!(load["published"], count(End::Published), "{load}");
    assert_eq!(load["unanswered"], count(End::Unanswered), "{load}");
    assert!(load["no_session"].as_u64() > Some(0), "{load}");
    assert_eq!(load["first_unpublished"]["put"], 3, "{load}");
    let tenures = json!([{ "tenure": "1.2", "published": count(End::Published) }]);
    assert_eq!(load["tenures"], tenures, "{load}");
    let ended = (&load["ended"], &load["record"], &load["boot"], &load["pid"]);
    assert_eq!(
        ended,
        (
            &json!("time"),
            &json!("whole"),
            &json!("boot-a"),
            &json!(77)
        )
    );
    let instant = line_of_tag(&told, "INSTANT load");
    let first = sink.rows().remove(0);
    assert_eq!(
        (&instant["tenure"], &instant["first"]["put"]),
        (&json!("1.2"), &json!(0))
    );
    assert_eq!(instant["first"]["answered"], first["answered"], "{instant}");
    let opens = "write_on: ended at its time; the record holds ";
    assert!(passed && line.starts_with(opens), "{line}");
}

/// The owner's first peer holds no PUT grant: each PUT of its writer is turned down with the
/// owner's status, and the next key follows. Each line names that end with the client's words and
/// the tenure of the session that answered, `LOAD` counts the PUTs under the status word, and the
/// writer, with no PUT published, fails and writes no late key. A writer that counted every end
/// that is not published as unanswered would hold no status word.
#[test]
fn a_put_that_the_owner_turns_down_is_counted_by_its_status_word() {
    let sink = Kept::default();
    let load = (load_of(2, 2), 200_000, Some(30));
    let (told, line, passed, _) = writer(0, load, &sink, |_, _, _| false);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    assert!(record.lines.len() >= 3, "{line}");
    for (index, line) in record.lines.iter().enumerate() {
        let named = (2 + (index % 2) as u8, 7 + (index / 2) as u64);
        let ended = (line.end, line.tenure, line.outcome.as_str(), line.late);
        let held = (
            End::TurnedDown,
            Some((1, 2)),
            "Failed(PermissionDenied)",
            false,
        );
        assert_eq!(((line.key, line.generation), ended), (named, held));
    }
    let load = line_of_tag(&told, "LOAD");
    let turned_down = json!({ "PermissionDenied": record.lines.len() });
    assert_eq!(load["turned_down"], turned_down, "{load}");
    let none = (&load["published"], &load["unanswered"], &load["late_key"]);
    assert_eq!(none, (&json!(0), &json!(0), &Value::Null), "{load}");
    assert_eq!(load["first_unpublished"]["put"], 0, "{load}");
    assert!(!passed && line.ends_with("; status=fail"), "{line}");
    assert!(
        !told.iter().any(|line| line.starts_with("INSTANT")),
        "{told:?}"
    );
}

/// From the reading of the flag ahead of the fourth PUT on, the second owner serves at the first
/// owner's station, at the later tenure. The first three lines name the first owner's tenure; the
/// fourth PUT finds no owner of its session and is not published; and the writer's next session is
/// the second owner's, under whose tenure each later line stands published. `LOAD` holds both
/// tenures, each with its own count: a writer that kept the tenure of its first session would sum
/// them under one.
#[test]
fn a_writer_opens_a_second_session_under_the_later_tenure() {
    let sink = Kept::default();
    let steer = |reading: Reading, _: &Cell<bool>, held: &Held| {
        if let Reading::Flag(reading) = reading {
            held.later.set(reading >= 3);
        }
        false
    };
    let (told, line, passed, _) = writer(1, (load_of(2, 2), 400_000, None), &sink, steer);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    let ends = |line: &Line| (line.end, line.tenure);
    let first: Vec<_> = record.lines[..3].iter().map(ends).collect();
    assert_eq!(first, [(End::Published, Some((1, 2))); 3], "{line}");
    assert_ne!(record.lines[3].end, End::Published, "{line}");
    let under = |tenure| {
        let lines = record.lines.iter();
        lines.filter(move |line| line.tenure == Some(tenure) && line.end == End::Published)
    };
    let later = under((1, 4)).count();
    assert!(later > 0 && under((1, 2)).count() == 3, "{line}");
    let load = line_of_tag(&told, "LOAD");
    let tenures = json!([
        { "tenure": "1.2", "published": 3 },
        { "tenure": "1.4", "published": later },
    ]);
    assert_eq!(load["tenures"], tenures, "{load}");
    assert!(passed, "{line}");
}

/// The stop flag is read right ahead of each PUT's admission. At each such reading the record
/// holds the line of every PUT ahead of it, the last among them, and between two readings the
/// owner drew datagrams: the line of a PUT stands in the record ahead of the next PUT's first
/// send. A writer that wrote a line behind the next PUT's admission would show one line fewer at
/// each reading. The load's objects are one whole fragment long, and each published PUT sent a
/// full datagram.
#[test]
fn the_line_of_an_acknowledged_put_stands_in_the_record_ahead_of_the_next_send() {
    let (sink, seen) = (Kept::default(), RefCell::new(Vec::new()));
    let steer = |reading: Reading, _: &Cell<bool>, held: &Held| {
        if let Reading::Flag(_) = reading {
            seen.borrow_mut()
                .push((sink.rows().len(), held.drawn.get()));
        }
        false
    };
    let load = Load {
        bytes: 8_192,
        ..load_of(2, 2)
    };
    let (_, line, passed, counts) = writer(1, (load, 150_000, None), &sink, steer);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    // The PUTs ahead of the first that did not end published, which the run's end can bring.
    let unpublished = |line: &Line| line.end != End::Published;
    let published = record.lines.iter().position(unpublished);
    let published = published.unwrap_or(record.lines.len());
    assert!(passed && published > 3, "{line}");
    let seen = seen.into_inner();
    for (reading, (lines, _)) in seen[..=published].iter().enumerate() {
        assert_eq!(
            *lines, reading,
            "the lines at the reading ahead of PUT {reading}"
        );
    }
    let sent = seen[..=published].windows(2).all(|two| two[0].1 < two[1].1);
    assert!(
        sent,
        "the owner drew each PUT between two readings: {seen:?}"
    );
    assert!(
        counts.full >= published as u64,
        "full datagrams: {}",
        counts.full
    );
}

/// The third write of the record fails as a write to a full disk does. The writer ends there,
/// failed: it reads the flag no fourth time, so admits no further PUT, writes no late key and no
/// count of its lines, and says so. What the sink holds is two lines and no record. A writer that
/// went on, or that closed its record with the count of the lines it holds, would leave a file
/// that reads as whole and lacks a PUT that the owner acknowledged.
#[test]
fn a_write_of_the_record_that_fails_ends_the_writer_failed_and_leaves_no_record() {
    let (sink, flags) = (Kept::default(), Cell::new(0));
    sink.full_from.set(Some(2));
    let steer = |reading: Reading, _: &Cell<bool>, _: &Held| {
        flags.set(flags.get() + u64::from(matches!(reading, Reading::Flag(_))));
        false
    };
    let load = (load_of(2, 2), 400_000, Some(30));
    let (told, line, passed, _) = writer(1, load, &sink, steer);
    assert_eq!((sink.rows().len(), flags.get()), (2, 3), "{line}");
    let refused = Recorded::read(&sink.text());
    assert_eq!(
        refused,
        Err("its last line is no count of its lines".to_owned())
    );
    let load = line_of_tag(&told, "LOAD");
    let ended = (
        &load["record"],
        &load["ended"],
        &load["published"],
        &load["late_key"],
    );
    assert_eq!(
        ended,
        (&json!("failed"), &json!("record"), &json!(2), &Value::Null)
    );
    let opens = "write_on: ended at its record; a write of the record failed behind 2 lines: ";
    assert!(!passed && line.starts_with(opens), "{line}");
    assert!(line.contains("is no record"), "{line}");
}

/// A record by hand: PUT `put` of key 2 at generation 7, published under the tenure 1.2, with the
/// boot clock at `boot` ahead of it and a microsecond later behind it.
fn row(put: u64, boot: u64) -> String {
    let behind = boot + 1;
    format!(
        r#"{{"put":{put},"key":2,"generation":7,"tenure":"1.2","outcome":"Published","end":"published","asked":{{"wall_us":5,"boot_us":{boot}}},"answered":{{"wall_us":6,"boot_us":{behind}}}}}"#
    )
}

/// A file of two lines and the count of two is a record, and reads as its two PUTs with the boot's
/// id. The same file cut behind any line, with its count line cut inside, with a count of one
/// more or one less, with a line that is no object or that names another PUT than its place, and
/// an empty file, are no record: a reader that took every line that parses would take a file
/// whose writer was killed. A file whose boot clock steps back between two lines is a record of
/// two boots and is turned down by that name.
#[test]
fn a_record_without_its_last_line_is_no_record() {
    let count = |lines: u64| format!(r#"{{"lines":{lines},"boot":"boot-a"}}"#);
    let file = |rows: &[String]| {
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>()
    };
    let whole = file(&[row(0, 10), row(1, 20), count(2)]);
    let record = Recorded::read(&whole).expect("a whole record");
    let line = Line {
        put: 1,
        key: 2,
        generation: 7,
        tenure: Some((1, 2)),
        outcome: "Published".to_owned(),
        end: End::Published,
        times: [(5, 20), (6, 21)],
        late: false,
    };
    assert_eq!((record.lines.len(), &record.lines[1]), (2, &line));
    assert_eq!(record.boot, "boot-a");
    assert_eq!(
        Recorded::read(&format!("{}\n", line.told())),
        Err("its last line is no count of its lines".to_owned())
    );
    let uncounted = "its last line is no count of its lines";
    let cut = [
        file(&[row(0, 10), row(1, 20)]),
        file(&[row(0, 10)]),
        whole[..whole.len() - 1].to_owned(),
        whole[..whole.len() - 9].to_owned(),
        String::new(),
    ];
    for cut in cut {
        assert_eq!(Recorded::read(&cut), Err(uncounted.to_owned()), "{cut}");
    }
    for (lines, stand) in [(3, 2), (1, 2)] {
        let told = format!("its last line counts {lines} lines and {stand} stand ahead of it");
        let miscounted = file(&[row(0, 10), row(1, 20), count(lines)]);
        assert_eq!(Recorded::read(&miscounted), Err(told));
    }
    let other = file(&[row(0, 10), row(2, 20), count(2)]);
    let no_line = Err("its line 1 is no line of PUT 1".to_owned());
    assert_eq!(Recorded::read(&other), no_line);
    let no_object = file(&[row(0, 10), "[]".to_owned(), count(2)]);
    assert_eq!(Recorded::read(&no_object), no_line);
    let stepped = file(&[row(0, 20), row(1, 10), count(2)]);
    let two = "its boot clock steps back at line 1: a record of two boots";
    assert_eq!(Recorded::read(&stepped), Err(two.to_owned()));
}

/// A writer with a late key writes it in no pass: once and last, behind the run's end, at the
/// load's generation, and its line says that it is that key. The record gives the reading behind
/// that PUT as the late key's acknowledgment, and `LOAD` names the PUT. A writer that wrote the
/// late key in a pass, or first, would hold its line elsewhere or twice.
#[test]
fn the_late_key_is_written_once_and_last_behind_a_published_put() {
    let sink = Kept::default();
    let load = (load_of(2, 2), 100_000, Some(30));
    let (told, line, passed, _) = writer(1, load, &sink, |_, _, _| false);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    let last = record.lines.last().expect("a line");
    let late = (last.key, last.generation, last.late, last.end);
    assert_eq!(late, (30, 7, true, End::Published), "{line}");
    let lates = |line: &&Line| line.key == 30 || line.late;
    assert_eq!(record.lines.iter().filter(lates).count(), 1, "{line}");
    assert_eq!(record.late_acknowledged(), Some(last.times[1]));
    assert_eq!(sink.rows()[last.put as usize]["late"], true);
    let load = line_of_tag(&told, "LOAD");
    assert_eq!(load["late_key"]["put"], last.put, "{load}");
    assert!(passed, "{line}");
}

/// A stop that is asked for inside the second PUT, at the reading of the clocks ahead of its
/// admission and behind the flag's reading for it, ends nothing inside that PUT: the PUT runs to
/// its end and has its line, and the next reading of the flag ends the writer with the count of
/// its two lines and the end `signal`. A writer that read the flag once more behind the PUT and
/// ahead of its line would leave one line.
#[test]
fn a_stop_that_comes_inside_a_put_ends_the_writer_behind_that_put_s_line() {
    let (sink, stop) = (Kept::default(), Cell::new(false));
    let steer = |reading: Reading, _: &Cell<bool>, _: &Held| {
        // The clocks are read at the start, and then ahead of and behind each PUT.
        stop.set(stop.get() || reading == Reading::Clock(3));
        stop.get()
    };
    let (told, line, passed, _) = writer(1, (load_of(2, 2), 400_000, None), &sink, steer);
    let record = Recorded::read(&sink.text()).expect("a whole record");
    let ends: Vec<_> = record
        .lines
        .iter()
        .map(|line| (line.key, line.end))
        .collect();
    assert_eq!(ends, [(2, End::Published), (3, End::Published)], "{line}");
    let load = line_of_tag(&told, "LOAD");
    assert_eq!(
        (&load["ended"], &load["published"]),
        (&json!("signal"), &json!(2))
    );
    let opens = "write_on: ended at its signal; the record holds 2 lines and their count";
    assert!(passed && line.starts_with(opens), "{line}");
}

/// A record by hand, through the writer's own lines and the reader: one PUT for each of `puts`, a
/// key's number, a generation and an end, under the boot `boot-a`.
fn recorded(puts: &[(u8, u64, End)]) -> Recorded {
    let mut text = String::new();
    for (put, (key, generation, end)) in puts.iter().enumerate() {
        let put = put as u64;
        let line = Line {
            put,
            key: *key,
            generation: *generation,
            tenure: (*end == End::Published).then_some((1, 2)),
            outcome: format!("{end:?}"),
            end: *end,
            times: [(0, 10 * put), (0, 10 * put + 5)],
            late: false,
        };
        text.push_str(&format!("{}\n", line.told()));
    }
    let count = puts.len();
    text.push_str(&format!("{{\"lines\":{count},\"boot\":\"boot-a\"}}\n"));
    Recorded::read(&text).expect("a record")
}

/// Runs the body of `read_back` over `record` against the second made owner, the next one, at
/// the tenure 1.4, which holds each key of `held` at its generation, objects of 20,000 bytes, and
/// under a carried open line of that tenure that reads as `open`. Gives the result, the lists of
/// the `ACKED` line and the run's last line.
fn read_back_of(
    record: &Recorded,
    held_keys: &[(u32, u64)],
    open: Opened,
) -> (Checked, Acked, String) {
    made(
        1,
        &Cell::new(false),
        |who, memory, mut socket, pump, held| {
            let (view, releases, _) = memory;
            held.later.set(true);
            for (first, generation) in held_keys {
                let load = Load {
                    first: *first,
                    keys: 1,
                    generation: *generation,
                    ..load_of(0, 1)
                };
                socket = over_heap(|spare| {
                    let waits = (&load, (SIM_WAIT_US, 0));
                    let fill = filled(who, spare, socket, pump, waits, never(), &mut |_| ());
                    assert!(fill.passed, "{}", fill.ended);
                    fill.transport
                });
            }
            let line = OpenLine::Accepted(open, (1, 4));
            let (memory, lines) = ((view, releases, Box::default()), (Some(&line), record));
            let load = (None, 20_000, SIM_WAIT_US);
            let back = read_back_over(who, memory, socket, pump, load, lines, &mut |_| ());
            let (run, found, acked) = back;
            assert_eq!(run.passed, found.ok, "the status follows the result");
            (found, acked, run.closed().0)
        },
    )
}

/// The writer's record holds a published PUT of the keys 2 and 3 and a PUT of key 4 with no
/// answer. A next owner that holds key 2 alone fails the read back by key 3's number, with
/// `check:acked-miss`, behind a warm open and behind a cold one alike, where `check` passes a miss
/// behind both: key 2 is read and exact, key 3 is read behind it, and key 4, which was promised
/// nothing, is not asked. A next owner that holds both keys passes with the open line's own
/// words.
#[test]
fn a_next_owner_that_lacks_one_acknowledged_key_fails_by_that_key_s_number() {
    let puts = [
        (2, 7, End::Published),
        (3, 7, End::Published),
        (4, 7, End::Unanswered),
    ];
    let record = recorded(&puts);
    for open in [Opened::Warm, Opened::Cold] {
        let (found, acked, line) = read_back_of(&record, &[(2, 7)], open);
        assert_eq!(
            (found.ok, found.reason_code.as_str()),
            (false, "check:acked-miss")
        );
        let held = Acked {
            asked: vec![2, 3],
            exact: vec![2],
            later: Vec::new(),
            failed: vec![(3, "acked-miss")],
            unpromised: vec![4],
        };
        assert_eq!(acked, held, "{open:?}");
        let told = r#"ACKED {"asked":[2,3],"exact":[2],"failed":[{"key":3,"word":"check:acked-miss"}],"later":[],"unpromised":[4]}"#;
        assert_eq!(acked.told(), told);
        assert!(
            found.first_hit_us.is_some() && line.ends_with("; status=fail"),
            "{line}"
        );
    }
    let (found, acked, line) = read_back_of(&record, &[(2, 7), (3, 7)], Opened::Cold);
    let passes = (found.ok, found.reason_code.as_str(), found.open);
    assert_eq!(passes, (true, "opened cold", Some("cold")));
    assert_eq!((acked.exact, acked.failed), (vec![2, 3], Vec::new()));
    assert!(line.ends_with("; status=pass"), "{line}");
}

/// The record's key 2 was published at the generations 7 and 8, had no answer at 9 and was turned
/// down at 10. A next owner that holds it at 8, the last published, passes as exact; one that
/// holds it at 9, which the owner may have taken, passes as a later generation; one that holds it
/// at 7, an earlier generation, fails with `check:acked-bytes`; and so does one that holds it at
/// 10, which the owner turned down and the record does not admit. A reader that took any
/// generation of the record, or the earlier one, would pass the last two.
#[test]
fn a_later_unconfirmed_generation_reads_back_as_kept_and_an_earlier_one_fails() {
    let puts = [
        (2, 7, End::Published),
        (2, 8, End::Published),
        (2, 9, End::Unanswered),
        (2, 10, End::TurnedDown),
    ];
    let record = recorded(&puts);
    assert_eq!(record.promised(), (vec![(2, 8, vec![9])], Vec::new()));
    let rows = [
        (8, Ok(true), "opened warm"),
        (9, Ok(false), "opened warm"),
        (7, Err("acked-bytes"), "check:acked-bytes"),
        (10, Err("acked-bytes"), "check:acked-bytes"),
    ];
    for (generation, kept, reason) in rows {
        let (found, acked, _) = read_back_of(&record, &[(2, generation)], Opened::Warm);
        assert_eq!(
            (found.ok, found.reason_code.as_str()),
            (kept.is_ok(), reason)
        );
        let lists = (acked.exact, acked.later, acked.failed);
        let held = match kept {
            Ok(true) => (vec![2], Vec::new(), Vec::new()),
            Ok(false) => (Vec::new(), vec![2], Vec::new()),
            Err(fact) => (Vec::new(), Vec::new(), vec![(2, fact)]),
        };
        assert_eq!(lists, held, "the next owner holds generation {generation}");
    }
}

/// A carried open line that is refused decides the read back with no session and no datagram, and
/// a line of another tenure than the session's fails as `check`'s own rule, `check:open-line`:
/// under neither is a key of the record asked.
#[test]
fn a_read_back_with_a_refused_line_or_another_tenure_asks_no_key() {
    let record = recorded(&[(2, 7, End::Published)]);
    made(
        1,
        &Cell::new(false),
        |who, (view, releases, _), socket, pump, _| {
            let load = (None, 20_000, SIM_WAIT_US);
            let refused = OpenLine::Refused("fenced".to_owned());
            let (memory, lines) = ((view, releases, Box::default()), (Some(&refused), &record));
            let sent = socket.counts.sent;
            let (run, found, acked) =
                read_back_over(who, memory, socket, pump, load, lines, &mut |_| ());
            assert_eq!((found.reason_code.as_str(), run.passed), ("fenced", false));
            assert_eq!((run.transport.counts.sent, acked.asked), (sent, Vec::new()));
            let other = OpenLine::Accepted(Opened::Warm, (1, 6));
            let (memory, lines) = ((view, releases, Box::default()), (Some(&other), &record));
            let (run, found, acked) =
                read_back_over(who, memory, run.transport, pump, load, lines, &mut |_| ());
            assert_eq!(
                (found.reason_code.as_str(), run.passed),
                ("check:open-line", false)
            );
            assert!(acked.asked.is_empty() && acked.unpromised.is_empty());
        },
    );
}

/// Runs the asker's body as process 77 of the boot `boot-a` against the first made owner, which
/// holds the keys 0 and 1 at generation 7: `life_s` seconds at `pace`, each request with a wait of
/// `wait_us`, a client of `places` places, its own key 20 and the late key 30, with the
/// successor's first answer `first` and the clock error `error_us` as a run gives them. The boot clock is the pump's clock at the end of its last
/// turn, and the wall clock stands nine thousand seconds above it. `steer` is told, at each
/// reading of the clocks, the microseconds since the asker's first reading, which is its start,
/// with the owners' deaf flag and what the case shares with them. Gives the object of the `ASKED`
/// line, the line of the four fields, whether the run passed, and the microseconds of the pump's
/// clock from the asker's start to its return.
fn asker(
    (life_s, wait_us, pace, places): (u64, u64, u64, u64),
    (first, error_us): (Option<Pair>, Option<u64>),
    steer: impl Fn(u64, &Cell<bool>, &Held),
) -> (Value, String, bool, u64) {
    let deaf = Cell::new(false);
    made(1, &deaf, |who, memory, socket, pump, held| {
        let load = load_of(0, 2);
        let waits = (&load, (SIM_WAIT_US, 0));
        let fill = filled(who, memory, socket, pump, waits, never(), &mut |_| ());
        assert!(fill.passed, "{}", fill.ended);
        let (began, told) = (Cell::new(None), RefCell::new(Vec::new()));
        let now = |_: u64| {
            let at = held.at.get();
            let start = began.get().unwrap_or(at);
            began.set(Some(start));
            steer(at - start, &deaf, held);
            (9_000_000_000 + at, at)
        };
        let keep = |line: String| told.borrow_mut().push(line);
        let asks = (&load, [20, 30], [life_s * 1_000_000, wait_us, pace, places]);
        let passed = over_heap_of(places as u32, |memory| {
            let lines: (&mut dyn FnMut(String), &mut dyn FnMut(String)) = (&mut &keep, &mut &keep);
            let clocks: Readings<'_> = (&now, "boot-a", &|| first, error_us);
            let socket = fill.transport;
            asked_on((who, 77), memory, socket, pump, asks, clocks, lines).passed
        });
        let told = told.into_inner();
        let fields = told
            .iter()
            .find(|line| line.starts_with("former-last-answer="));
        let fields = fields.expect("the line of the four fields").clone();
        let ran = held.at.get() - began.get().expect("the asker's start");
        (line_of_tag(&told, "ASKED"), fields, passed, ran)
    })
}

/// The count of the answers of `asked` whose member `member` is `word`.
fn answers_of(asked: &Value, member: &str, word: &str) -> usize {
    let answers = asked["answers"].as_array().expect("the answers");
    answers
        .iter()
        .filter(|answer| answer[member] == word)
        .count()
}

/// The count `member` of the second `second` of an asker's line.
fn count_of(second: &Value, member: &str) -> u64 {
    second[member].as_u64().expect("a count")
}

/// The requests of each kind that `second` sent, and those that found no place, by both causes.
fn sent_in(second: &Value) -> ([u64; 3], [u64; 2]) {
    let sent = ["gets", "puts", "late"].map(|kind| count_of(second, kind));
    (
        sent,
        CAUSES.map(|cause| count_of(&second["no_place"], cause)),
    )
}

/// An asker of three seconds at the least pace, with two places and a wait that asks for two,
/// against an owner that hears nothing from the second second on. In each of the three seconds it
/// sends ten GETs of a filled key, ten PUTs and ten GETs of the late key, and no request finds its
/// place taken or no session: the silent owner is asked as often as the one that answered. The
/// first second's thirty requests are answered, ten exact reads, ten acknowledgments and ten
/// misses of the late key, under the owner's tenure, and none of them counts as unanswered; the
/// sixty of the two silent seconds have no answer or stand in flight at the end, no datagram of
/// the owner's ports comes in them, and in each of them the asker asks for a session. The line of
/// the four fields holds the second of the last answer and of the last request, each rounded
/// down, and `unknown` for the successor's answer and the clock error, which nobody gave. It
/// passes. An asker that stopped at a silence would hold one second, and one that waited for an
/// answer ahead of its next send would send fewer than ten of a kind over the silent owner.
#[test]
fn an_owner_that_goes_silent_is_asked_as_often_as_one_that_answers() {
    let silent = |at, deaf: &Cell<bool>, _: &Held| deaf.set(at >= 1_000_000);
    let (asked, fields, passed, ran) = asker((3, 50_000, 10, 2), (None, None), silent);
    let seconds = asked["seconds"].as_array().expect("the seconds");
    assert_eq!(seconds.len(), 3, "{asked}");
    for second in seconds {
        assert_eq!(sent_in(second), ([10; 3], [0; 2]), "{second}");
        assert_eq!(count_of(second, "no_session"), 0, "{second}");
    }
    let kinds = ["exact", "acknowledged", "miss-of-the-late-key"];
    let answered = kinds.map(|kind| answers_of(&asked, "kind", kind));
    assert_eq!(answered, [10, 10, 10], "{asked}");
    assert_eq!(answers_of(&asked, "tenure", "1.2"), 30, "{asked}");
    let counts = |member: &str| -> Vec<u64> {
        let counts = seconds.iter().map(|second| count_of(second, member));
        counts.collect()
    };
    let unanswered = counts("unanswered");
    let flying = count_of(&asked, "in_flight");
    assert_eq!(
        (unanswered[0], unanswered[1] + unanswered[2] + flying),
        (0, 60)
    );
    assert_eq!(
        count_of(&asked, "unanswered"),
        unanswered.iter().sum::<u64>()
    );
    let heard = counts("heard");
    assert!(heard[0] > 0 && heard[1..] == [0, 0], "{asked}");
    let sessions = counts("session_sends");
    let sessions: Vec<bool> = sessions.iter().map(|sends| *sends > 0).collect();
    assert_eq!(sessions, [false, true, true], "{asked}");
    let told = (&asked["short"], &asked["ended"], &asked["places"]);
    assert_eq!(told, (&json!([]), &json!("time"), &json!(2)));
    let answers = asked["answers"].as_array().expect("the answers");
    let last = pair(&answers[29]["answered"]).expect("the last answer's time");
    let sent = pair(&asked["last_request"]).expect("the last request's time");
    let held = format!(
        "former-last-answer={} successor-first-answer=unknown last-request={} \
         clocks-error=unknown",
        last.0 / 1_000_000,
        sent.0 / 1_000_000
    );
    assert_eq!(fields, held);
    let began = pair(&asked["began"]).expect("the start").1;
    assert!(last.1 < sent.1 && sent.1 - began >= 2_900_000, "{asked}");
    assert!(passed && (3_000_000..3_002_000).contains(&ran), "{ran}");
}

/// The late key stands beside the two others from the asker's first second: ten GETs of it leave
/// in that second, and the owner, to which nobody put that key, answers each with a miss, which
/// the line names `miss-of-the-late-key` with the owner's tenure and its two times in their
/// order. The line names the key's number. An asker that left the late key out would hold no
/// such answer. The line of the four fields holds the successor's first answer and the clock
/// error as the run gave them, each rounded up.
#[test]
fn the_late_key_is_asked_from_the_first_second_and_misses() {
    // The successor's first answer and the clock error as the run gives them to the asker.
    let given = (Some((1_700_000_001_000_001, 5)), Some(1_500_000));
    let (asked, fields, passed, _) = asker((1, 50_000, 10, 2), given, |_, _, _| ());
    let rounded = " successor-first-answer=1700000002 ";
    assert!(
        fields.contains(rounded) && fields.ends_with(" clocks-error=2"),
        "{fields}"
    );
    let answers = asked["answers"].as_array().expect("the answers");
    let late: Vec<&Value> = (answers.iter())
        .filter(|answer| answer["ask"] == "late")
        .collect();
    assert_eq!(late.len(), 10, "{asked}");
    let began = pair(&asked["began"]).expect("the start").1;
    for answer in late {
        let named = (&answer["kind"], &answer["tenure"], &answer["status"]);
        let held = (&json!("miss-of-the-late-key"), &json!("1.2"), &Value::Null);
        assert_eq!(named, held, "{answer}");
        let times = ["asked", "answered"].map(|time| pair(&answer[time]).expect("a time").1);
        assert!(began <= times[0] && times[0] <= times[1], "{answer}");
        assert!(times[1] < began + 1_000_000, "{answer}");
    }
    let named = (&asked["late_key"], &asked["seconds"][0]["late"]);
    assert_eq!(named, (&json!(30), &json!(10)));
    assert!(passed, "{asked}");
}

/// A wait of 200 milliseconds at a pace of ten asks for six places, and this client holds two:
/// over an owner that hears nothing, each request stands until its client ends it, so most
/// requests find no place. Each is counted for its second under its cause, the client's word for
/// a full request table or for a receive view with no further window, and none is waited for: the
/// asker runs its two seconds and no longer, sends fewer than ten of a kind in both, names both
/// seconds as short with their counts and fails. An asker that waited for a place would run past
/// its time.
#[test]
fn a_place_that_is_not_free_is_counted_and_not_waited_for() {
    let deaf = |_, deaf: &Cell<bool>, _: &Held| deaf.set(true);
    let (asked, _, passed, ran) = asker((2, 200_000, 10, 2), (None, None), deaf);
    let seconds = asked["seconds"].as_array().expect("the seconds");
    assert_eq!(seconds.len(), 2, "{asked}");
    for (index, second) in seconds.iter().enumerate() {
        let (sent, [requests, receives]) = sent_in(second);
        // Every turn of a kind is a request sent or one that found no place.
        assert_eq!(
            sent.iter().sum::<u64>() + requests + receives,
            30,
            "{second}"
        );
        assert!(requests > 0, "{second}");
        assert!(sent.iter().any(|sent| *sent < 10), "{second}");
        let mut short = second.clone();
        short["second"] = json!(index);
        assert_eq!(asked["short"][index], short, "{asked}");
    }
    assert!(!passed && (2_000_000..2_002_000).contains(&ran), "{ran}");
}

/// The least wait of the asker's word, 250 milliseconds, at the least pace asks for eight places,
/// and the made owner grants a session four slots. A client of eight places sends its ten of each
/// kind in the second in which the owner answers, with every place free. In the second in which
/// the owner hears nothing, more GETs stand at once than the two places of the fixture's client
/// could hold, and a request that finds the session's four slots taken is counted as one with no
/// place, under the client's word for it: an owner that grants fewer slots than were asked for
/// shows so, and the second is short and fails the asker.
#[test]
fn an_owner_that_grants_fewer_slots_than_the_places_asked_for_shows_as_no_place() {
    let silent = |at, deaf: &Cell<bool>, _: &Held| deaf.set(at >= 1_000_000);
    let (asked, _, passed, _) = asker((2, 250_000, 10, 8), (None, None), silent);
    assert_eq!(places_for(10, ASKER_WAIT_US), 8);
    let seconds = asked["seconds"].as_array().expect("the seconds");
    assert_eq!((&asked["places"], seconds.len()), (&json!(8), 2), "{asked}");
    assert_eq!(sent_in(&seconds[0]), ([10; 3], [0; 2]), "{asked}");
    let ([gets, _, late], [requests, _]) = sent_in(&seconds[1]);
    // Two places hold eight GETs of this wait in a second at the most.
    assert!(gets + late > 8 && requests > 0, "{asked}");
    assert_eq!(asked["short"][0]["second"], 1, "{asked}");
    assert!(!passed, "{asked}");
}

/// The owner is slow for the first 150 milliseconds of the asker's second second: it takes no
/// datagram, and then answers what waited at its port. The three requests that went out in the
/// first tenth of that second had a wait of 50 milliseconds, which had passed by then: each is
/// counted as unanswered for its second, and no kind of answer is named for it, though the owner
/// answered and its datagrams came in that second. No request of the first second is so counted.
/// An asker that named what came behind a request's wait as that request's answer would hold an
/// answer whose request went out in that tenth.
#[test]
fn an_answer_behind_the_wait_counts_as_unanswered_and_is_named_as_no_kind() {
    let slow = |at, _: &Cell<bool>, held: &Held| {
        held.slow
            .set((1_000_000..1_150_000).contains(&at).then_some(0));
    };
    let (asked, _, _, _) = asker((2, 50_000, 10, 2), (None, None), slow);
    let seconds = asked["seconds"].as_array().expect("the seconds");
    let began = pair(&asked["began"]).expect("the start").1;
    let answers = asked["answers"].as_array().expect("the answers");
    let in_slow = |answer: &&Value| {
        let asked = pair(&answer["asked"]).expect("a time").1 - began;
        answer["ask"] != "session" && (1_000_000..1_100_000).contains(&asked)
    };
    assert_eq!(answers.iter().filter(in_slow).count(), 0, "{asked}");
    let unanswered = [0, 1].map(|second| count_of(&seconds[second], "unanswered"));
    assert!(unanswered[0] == 0 && unanswered[1] >= 3, "{asked}");
    assert!(count_of(&seconds[1], "heard") > 0, "{asked}");
}

/// A second of an asker's run is short with fewer than ten requests of one kind, and with ten of
/// each it is not. A second in which a request found no session is printed as one without a
/// session and is short by the sends of its openings alone: with nine it is, and with ten it is
/// not, whatever it sent beside. A rule that filled such a second's GETs or PUTs from its asks
/// for a session would count a second with nine sends.
#[test]
fn a_second_without_a_session_is_short_by_the_sends_of_its_openings() {
    let held = Second {
        sent: [10, 10, 9],
        ..Second::default()
    };
    let without = |session_sends| Second {
        no_session: 1,
        session_sends,
        ..held
    };
    let short = [held, without(9), without(10)].map(|second| second.short());
    assert_eq!(short, [true, true, false]);
    let printed = [held, without(10)].map(|second| second.told()["without_session"].clone());
    assert_eq!(printed, [json!(false), json!(true)]);
    let whole = Second {
        sent: [10; 3],
        ..Second::default()
    };
    assert!(!whole.short());
}

/// The line of the four fields rounds each time the way that makes a window harder to count: the
/// former owner's last answer and the last request down, the successor's first answer and the
/// clock error up, each from an instant that is no whole second, and an instant that is a whole
/// second stays. A field that is not known reads `unknown`, each alone and all four: no field is
/// left out, and a 0 stands for a clock error that the run read as 0 alone.
#[test]
fn the_four_fields_round_against_the_count_and_say_what_is_unknown() {
    let second = 1_000_000;
    let times = [
        Some(1_700_000_000 * second + 999_999),
        Some(1_700_000_001 * second + 1),
        Some(1_700_000_060 * second + 500_000),
    ];
    let held = "former-last-answer=1700000000 successor-first-answer=1700000002 \
                last-request=1700000060 clocks-error=1";
    assert_eq!(windows(times, Some(1)), held);
    let whole = [1_700_000_000, 1_700_000_001, 1_700_000_060].map(|at| Some(at * second));
    let held = "former-last-answer=1700000000 successor-first-answer=1700000001 \
                last-request=1700000060 clocks-error=2";
    assert_eq!(windows(whole, Some(2 * second)), held);
    let held = "former-last-answer=unknown successor-first-answer=unknown last-request=unknown \
                clocks-error=unknown";
    assert_eq!(windows([None; 3], None), held);
    let held = "former-last-answer=1700000000 successor-first-answer=unknown \
                last-request=1700000060 clocks-error=0";
    assert_eq!(windows([whole[0], None, whole[2]], Some(0)), held);
    let held = "former-last-answer=unknown successor-first-answer=1700000001 \
                last-request=unknown clocks-error=unknown";
    assert_eq!(windows([None, whole[1], None], None), held);
}

/// An `ASKED` object by hand, of the boot `boot-a`, begun at the boot time 0: one answer for each
/// of `answers`, its kind and the boot times ahead of and behind it, with a wall clock that stands
/// `wall` above the boot clock; and one second for each of `seconds`, with its counts of the
/// datagrams heard, of the fragments that the client dropped and of the requests with no answer.
fn asked_of(answers: &[(&str, u64, u64)], wall: u64, seconds: &[(u64, u64, u64)]) -> Value {
    let time = |boot: u64| json!({ "wall_us": wall + boot, "boot_us": boot });
    let answers: Vec<Value> = (answers.iter())
        .map(|(kind, asked, answered)| {
            json!({
                "ask": "get", "kind": kind, "status": null, "tenure": "1.2",
                "asked": time(*asked), "answered": time(*answered),
            })
        })
        .collect();
    let seconds: Vec<Value> = (seconds.iter())
        .map(|(heard, stray, unanswered)| {
            json!({
                "gets": 10, "puts": 10, "late": 10, "heard": heard, "stray": stray,
                "unanswered": unanswered,
            })
        })
        .collect();
    json!({
        "pid": 7, "boot": "boot-a", "began": time(0), "pace": 10, "wait_us": 50_000,
        "late_key": 30, "seconds": seconds, "answers": answers, "ended": "time",
    })
}

/// The object of an `INSTANT load` line by hand, of the boot `boot`, whose first published PUT
/// was answered at the boot time `instant` under a wall clock `wall` above it.
fn instant_of(boot: &str, instant: u64, wall: u64) -> Value {
    let time = |boot: u64| json!({ "wall_us": wall + boot, "boot_us": boot });
    let first = json!({ "put": 0, "asked": time(instant - 9), "answered": time(instant) });
    json!({ "pid": 8, "boot": boot, "tenure": "1.4", "first": first })
}

/// The kinds and the members `behind` of the answers that the list `member` of `judged` names.
fn named_in<'j>(judged: &'j Value, member: &str) -> Vec<(&'j str, &'j str)> {
    let named = judged[member].as_array().expect("a list of answers");
    let words = |answer: &'j Value| {
        let words = ["kind", "behind"].map(|word| answer[word].as_str().expect("a word"));
        (words[0], words[1])
    };
    named.iter().map(words).collect()
}

/// The next owner's first answer stands at the boot time 5,000,000 and the clock error is 1,000
/// microseconds. An answer of the former owner of each of the four failing kinds that reads
/// 1,001 microseconds behind that instant is named as failing, behind the first answer, and the
/// rule is not `ok`; a turn-down and a session there are listed and fail nothing. The same six
/// answers at exactly the error behind the instant, and ahead of it, are named nowhere: an answer
/// fails by more than the error alone.
#[test]
fn each_failing_kind_behind_the_next_owner_s_first_answer_is_named() {
    let kinds = [
        "exact",
        "other-bytes",
        "miss",
        "acknowledged",
        "turned-down",
        "session",
    ];
    let first = instant_of("boot-a", 5_000_000, 40);
    let at = |answered: u64| {
        let answers = kinds.map(|kind| (kind, answered - 500, answered));
        former(&asked_of(&answers, 40, &[]), &first, None, 1_000).expect("lines of one boot")
    };
    let judged = at(5_001_001);
    let failing = kinds[..4].iter().map(|kind| (*kind, "the-first-answer"));
    assert_eq!(named_in(&judged, "failing"), failing.collect::<Vec<_>>());
    let listed = kinds[4..].iter().map(|kind| (*kind, "the-first-answer"));
    assert_eq!(named_in(&judged, "listed"), listed.collect::<Vec<_>>());
    let told = (
        &judged["ok"],
        &judged["instant_boot_us"],
        &judged["error_us"],
    );
    assert_eq!(told, (&json!(false), &json!(5_000_000), &json!(1_000)));
    assert_eq!(
        (&judged["late_key"], &judged["boot"]),
        (&json!("not-asked"), &json!("one"))
    );
    assert_eq!(
        judged["failing"][0]["answered"]["boot_us"], 5_001_001,
        "{judged}"
    );
    for inside in [5_001_000, 5_000_000, 4_000_000] {
        let judged = at(inside);
        let none = (&judged["ok"], &judged["failing"], &judged["listed"]);
        assert_eq!(none, (&json!(true), &json!([]), &json!([])), "{inside}");
    }
    // A listed answer alone fails nothing.
    let listed = asked_of(&[("turned-down", 5_500_000, 5_600_000)], 40, &[]);
    let judged = former(&listed, &first, None, 1_000).expect("lines of one boot");
    assert_eq!(
        (&judged["ok"], named_in(&judged, "listed").len()),
        (&json!(true), 1)
    );
}

/// The record holds the late key's published PUT, answered at the boot time 6,000,000, and the
/// first answer that the caller gives stands at 7,000,000. A miss of the late key at 6,500,000
/// lies behind that acknowledgment and fails by it; one at 5,900,000 lies ahead of it and passes;
/// one at 7,200,000 lies behind both. With no record, and with a record that holds no published
/// PUT of the late key, the line says that the question was not asked, and the first miss fails
/// nothing.
#[test]
fn a_miss_of_the_late_key_fails_behind_its_acknowledgment_and_passes_ahead_of_it() {
    let late = Line {
        put: 0,
        key: 30,
        generation: 7,
        tenure: Some((1, 4)),
        outcome: "Published".to_owned(),
        end: End::Published,
        times: [(0, 5_999_000), (0, 6_000_000)],
        late: true,
    };
    let boot = "boot-a".to_owned();
    let record = Recorded {
        lines: vec![late.clone()],
        boot: boot.clone(),
    };
    let first = instant_of("boot-a", 7_000_000, 0);
    let kind = "miss-of-the-late-key";
    let judge = |answered: u64, record: Option<&Recorded>| {
        let asked = asked_of(&[(kind, answered - 100, answered)], 0, &[]);
        former(&asked, &first, record, 1_000).expect("lines of one boot")
    };
    let behind = judge(6_500_000, Some(&record));
    let by = [(kind, "the-late-key-s-acknowledgment")];
    assert_eq!(named_in(&behind, "failing"), by);
    assert_eq!(
        (&behind["ok"], &behind["late_key"]),
        (&json!(false), &json!("asked"))
    );
    let ahead = judge(5_900_000, Some(&record));
    assert_eq!(
        (&ahead["ok"], &ahead["failing"]),
        (&json!(true), &json!([]))
    );
    let both = judge(7_200_000, Some(&record));
    let by = [(kind, "the-first-answer-and-the-late-key-s-acknowledgment")];
    assert_eq!(named_in(&both, "failing"), by);
    let unasked = Recorded {
        lines: vec![Line {
            late: false,
            ..late
        }],
        boot,
    };
    for record in [None, Some(&unasked)] {
        let judged = judge(6_500_000, record);
        let told = (&judged["ok"], &judged["late_key"]);
        assert_eq!(told, (&json!(true), &json!("not-asked")));
        assert_eq!(
            named_in(&judge(7_200_000, record), "failing"),
            [(kind, "the-first-answer")]
        );
    }
}

/// Every rule reads the boot clock. An answer that reads behind the instant on the boot clock
/// fails though its wall clock, stepped back by an hour between the two processes' lines, reads
/// ahead of the first answer's; and an answer that reads ahead of the instant on the boot clock
/// fails nothing though its wall clock reads an hour behind the first answer's. A rule that
/// compared the wall clocks would name the second and pass the first.
#[test]
fn a_step_of_the_wall_clock_moves_no_rule() {
    let hour = 3_600_000_000;
    let first = instant_of("boot-a", 5_000_000, 2 * hour);
    let behind = asked_of(&[("exact", 5_400_000, 5_500_000)], hour, &[]);
    let judged = former(&behind, &first, None, 1_000).expect("lines of one boot");
    assert_eq!(
        named_in(&judged, "failing"),
        [("exact", "the-first-answer")]
    );
    let ahead = asked_of(&[("exact", 4_400_000, 4_500_000)], 3 * hour, &[]);
    let judged = former(&ahead, &first, None, 1_000).expect("lines of one boot");
    assert_eq!(
        (&judged["ok"], &judged["failing"]),
        (&json!(true), &json!([]))
    );
}

/// The next owner's first answer stands at the boot time 5,000,000, inside the asker's sixth
/// second. Of the seconds that begin behind it: the seventh took datagrams of the owner's ports
/// and names no answer, the eighth took some and names a turn-down, the ninth names a turn-down
/// and holds a fragment that the client dropped, and the seventh and the ninth hold requests with
/// no answer. The rule lists the seventh and the ninth as unnamed, counts the requests with no
/// answer by their seconds, and calls none of them turned down or silent: it stays `ok`. The
/// first second, which took a datagram ahead of the instant, is listed nowhere.
#[test]
fn a_second_behind_the_instant_with_datagrams_that_no_answer_names_is_unnamed() {
    let first = instant_of("boot-a", 5_000_000, 0);
    let quiet = (0, 0, 0);
    let seconds = [
        (1, 0, 4),
        quiet,
        quiet,
        quiet,
        quiet,
        quiet,
        (3, 0, 2),
        (5, 0, 0),
        (5, 1, 3),
    ];
    let answers = [
        ("turned-down", 7_400_000, 7_500_000),
        ("turned-down", 8_400_000, 8_500_000),
    ];
    let judged = former(&asked_of(&answers, 0, &seconds), &first, None, 1_000);
    let judged = judged.expect("lines of one boot");
    let unanswered = json!({ "count": 5, "seconds": [6, 8] });
    let told = (&judged["ok"], &judged["unnamed"], &judged["unanswered"]);
    assert_eq!(
        told,
        (&json!(true), &json!([6, 8]), &unanswered),
        "{judged}"
    );
    assert_eq!(named_in(&judged, "listed").len(), 2, "{judged}");
}

/// Lines of two boots are not joined: a first answer or a record that names another boot's id
/// than the asker's line is turned down as a record of two boots, where a rule that read no id
/// would compare the boot clocks of two boots. A first answer that is a `READER BEGAN` line names
/// no boot, and the rule says that its boot is unread. An answer of a kind that the module's text
/// does not hold is turned down.
#[test]
fn a_record_of_two_boots_is_turned_down() {
    let asked = asked_of(&[("exact", 4_400_000, 4_500_000)], 0, &[]);
    let two = "the lines name two boots, boot-a and boot-b: a record of two boots is not joined";
    let other = instant_of("boot-b", 5_000_000, 0);
    assert_eq!(former(&asked, &other, None, 0), Err(two.to_owned()));
    let first = instant_of("boot-a", 5_000_000, 0);
    let record = Recorded {
        lines: Vec::new(),
        boot: "boot-b".to_owned(),
    };
    assert_eq!(
        former(&asked, &first, Some(&record), 0),
        Err(two.to_owned())
    );
    let began = r#"READER BEGAN {"pid":9,"tenure":"1.4","first":{"key":0,"read":"exact","asked":{"wall_us":4,"boot_us":4999000},"answered":{"wall_us":5,"boot_us":5000000}}}"#;
    let began = tagged(began, &["INSTANT load", "READER BEGAN"]).expect("the reader's line");
    let judged = former(&asked, &began, None, 0).expect("no second boot is named");
    let told = (&judged["ok"], &judged["boot"], &judged["instant_boot_us"]);
    assert_eq!(told, (&json!(true), &json!("unread"), &json!(5_000_000)));
    let unknown = asked_of(&[("late", 4_400_000, 4_500_000)], 0, &[]);
    let refused = Err("an answer is of the kind late, which is none".to_owned());
    assert_eq!(former(&unknown, &first, None, 0), refused);
}

/// A file of a run holds the harness's own lines around a tagged line: the one line of the tag is
/// taken, by either of two tags, and a file with no such line, with two, or whose line holds no
/// object is turned down, where a reader that took the first would judge half a run.
#[test]
fn a_file_with_no_line_of_its_tag_or_with_two_is_turned_down() {
    let out = "running 1 test\n\nASKED {\"pid\":7}\ntest result: ok\n";
    assert_eq!(tagged(out, &["ASKED"]), Ok(json!({ "pid": 7 })));
    let either = ["INSTANT load", "READER BEGAN"];
    assert_eq!(
        tagged("\nINSTANT load {\"pid\":8}\n", &either),
        Ok(json!({ "pid": 8 }))
    );
    let none = Err("it holds not one line of ASKED".to_owned());
    assert_eq!(tagged("ASKEDX {}\nRESULT {}\n", &["ASKED"]), none);
    assert_eq!(tagged(&format!("{out}{out}"), &["ASKED"]), none);
    let no_object = Err("its line of ASKED holds no JSON object".to_owned());
    assert_eq!(tagged("ASKED 7\n", &["ASKED"]), no_object);
}

/// The words of a case: each name's value, for a reader of words.
fn words<'w>(held: &'w [(&'w str, &'w str)]) -> impl Fn(&str) -> Option<String> + 'w {
    move |name| {
        let word = held.iter().find(|(word, _)| *word == name);
        word.map(|(_, value)| (*value).to_owned())
    }
}

/// The words `base` with the word `name` at `value`, or without it.
fn with(
    base: &[(&'static str, &'static str)],
    name: &'static str,
    value: Option<&'static str>,
) -> Vec<(&'static str, &'static str)> {
    let others = base.iter().filter(|(word, _)| *word != name).copied();
    others.chain(value.map(|value| (name, value))).collect()
}

/// The words of the writer and of the asker, each read through one function that takes no
/// transport, so ahead of a bind. Whole words give the load, the bounds and the keys. A word that
/// is unset or outside its range is refused by its name: a bound, the pace below ten, a key
/// number above the greatest, the late key among the writer's own keys, the asker's key and the
/// late key among the fill's or the same, a count of passes for the writer, and a first key for
/// the asker as `check` refuses it. The asker's wait is refused below its least value, and a pace
/// and a wait that ask for more than 64 places are refused by both names, at one microsecond above
/// the greatest wait of the pace; its clock error is read where its word is set.
#[test]
fn each_word_of_the_writer_and_of_the_asker_is_refused_by_its_name() {
    let load = [
        ("KESTRIKE_EXERCISE_KEYS", "2"),
        ("KESTRIKE_EXERCISE_BYTES", "20000"),
        ("KESTRIKE_EXERCISE_GENERATION", "7"),
    ];
    let held = |first| Load {
        first,
        ..load_of(0, 2)
    };
    let writer = [
        ("KESTRIKE_EXERCISE_FIRST_KEY", "2"),
        ("KESTRIKE_WRITER_SECONDS", "5"),
        ("KESTRIKE_WRITER_WAIT_US", "50000"),
        ("KESTRIKE_LATE_KEY", "30"),
    ];
    let all: Vec<_> = load.iter().chain(&writer).copied().collect();
    let whole = (held(2), (5_000_000, 50_000), Some(30));
    assert_eq!(writer_words(&words(&all)), Ok(whole));
    let no_late = with(&all, "KESTRIKE_LATE_KEY", None);
    assert_eq!(
        writer_words(&words(&no_late)).map(|words| words.2),
        Ok(None)
    );
    let rows = [
        (
            "KESTRIKE_WRITER_SECONDS",
            None,
            "KESTRIKE_WRITER_SECONDS is not set",
        ),
        (
            "KESTRIKE_WRITER_SECONDS",
            Some("0"),
            "KESTRIKE_WRITER_SECONDS=0 is no whole number from 1 to 4294967295",
        ),
        (
            "KESTRIKE_WRITER_WAIT_US",
            Some("999"),
            "KESTRIKE_WRITER_WAIT_US=999 is no whole number from 1000 to 30000000",
        ),
        (
            "KESTRIKE_EXERCISE_PASSES",
            Some("1"),
            "KESTRIKE_EXERCISE_PASSES=1 is set: `write_on` writes pass behind pass to the end of \
             its seconds",
        ),
        (
            "KESTRIKE_LATE_KEY",
            Some("3"),
            "KESTRIKE_LATE_KEY=3 is one of the keys of the load",
        ),
        (
            "KESTRIKE_LATE_KEY",
            Some("256"),
            "KESTRIKE_LATE_KEY=256 is no key number up to 255",
        ),
        (
            "KESTRIKE_EXERCISE_KEYS",
            None,
            "KESTRIKE_EXERCISE_KEYS is not set",
        ),
    ];
    for (name, value, line) in rows {
        let refused = writer_words(&words(&with(&all, name, value)));
        assert_eq!(refused, Err(line.to_owned()));
    }
    let asker = [
        ("KESTRIKE_ASKER_SECONDS", "9"),
        ("KESTRIKE_ASKER_WAIT_US", "2133333"),
        ("KESTRIKE_ASKER_PACE", "10"),
        ("KESTRIKE_ASKER_KEY", "20"),
        ("KESTRIKE_LATE_KEY", "30"),
    ];
    let all: Vec<_> = load.iter().chain(&asker).copied().collect();
    let whole = (held(0), [20, 30], [9_000_000, 2_133_333, 10, 64], None);
    assert_eq!(asker_words(&words(&all)), Ok(whole));
    let least = with(&all, "KESTRIKE_ASKER_WAIT_US", Some("250000"));
    let least = with(&least, "KESTRIKE_CLOCK_ERROR_US", Some("1500000"));
    let whole = (
        held(0),
        [20, 30],
        [9_000_000, 250_000, 10, 8],
        Some(1_500_000),
    );
    assert_eq!(asker_words(&words(&least)), Ok(whole));
    let rows = [
        (
            "KESTRIKE_ASKER_SECONDS",
            None,
            "KESTRIKE_ASKER_SECONDS is not set",
        ),
        (
            "KESTRIKE_ASKER_PACE",
            None,
            "KESTRIKE_ASKER_PACE is not set",
        ),
        (
            "KESTRIKE_ASKER_PACE",
            Some("9"),
            "KESTRIKE_ASKER_PACE=9 is no whole number from 10 to 1000",
        ),
        (
            "KESTRIKE_ASKER_WAIT_US",
            Some("2133334"),
            "KESTRIKE_ASKER_PACE=10 and KESTRIKE_ASKER_WAIT_US=2133334 ask for 65 places, and an \
             asker's client holds 64 at the most: 30 requests in each second, each in its place \
             for its wait",
        ),
        (
            "KESTRIKE_ASKER_WAIT_US",
            Some("249999"),
            "KESTRIKE_ASKER_WAIT_US=249999 is no whole number from 250000 to 30000000",
        ),
        (
            "KESTRIKE_CLOCK_ERROR_US",
            Some("x"),
            "KESTRIKE_CLOCK_ERROR_US=x is no whole number of microseconds",
        ),
        ("KESTRIKE_ASKER_KEY", None, "KESTRIKE_ASKER_KEY is not set"),
        (
            "KESTRIKE_ASKER_KEY",
            Some("1"),
            "KESTRIKE_ASKER_KEY=1 is one of the keys of the fill",
        ),
        ("KESTRIKE_LATE_KEY", None, "KESTRIKE_LATE_KEY is not set"),
        (
            "KESTRIKE_LATE_KEY",
            Some("20"),
            "KESTRIKE_ASKER_KEY and KESTRIKE_LATE_KEY both name key 20",
        ),
        (
            "KESTRIKE_EXERCISE_FIRST_KEY",
            Some("1"),
            "KESTRIKE_EXERCISE_FIRST_KEY=1 is not 0: `check` reads the keys from 0",
        ),
    ];
    for (name, value, line) in rows {
        let refused = asker_words(&words(&with(&all, name, value)));
        assert_eq!(refused, Err(line.to_owned()));
    }
}

/// The files of a writer, of a read back and of a judge, by their words. A record is made new, for
/// its owner alone, and a path that stands is refused by the word's name and not opened: a writer
/// that created its file over one that stands would write over another run's record. `read_back`
/// reads the record, the object's length and the open line, and the fill's load where the count
/// of keys is set; `judge_asked` reads the one tagged line of each of its two files, the record
/// where its word is set, and the clock error. Each word that is unset, each file that does not
/// read and a file that is no record is refused by its word's name.
#[test]
fn the_files_of_a_record_and_of_a_judge_are_read_by_their_words() {
    use std::os::unix::fs::PermissionsExt as _;
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "observer-across", 0o700);
    let named = |word: &str| Some(dir.join(word));
    let record = dir.join("KESTRIKE_WRITER_RECORD");
    let mut made = record_made(&record).expect("a new record");
    let mode = made
        .metadata()
        .expect("the record's mode")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let stands = record_made(&record).expect_err("a record that stands");
    let opens = format!("KESTRIKE_WRITER_RECORD={}: ", record.display());
    assert!(
        stands.starts_with(&opens) && stands.contains("os error 17"),
        "{stands}"
    );
    let mut written = Record {
        sink: &mut made,
        lines: 0,
    };
    written.line(&row(0, 10)).expect("a line");
    written.closed("boot-a").expect("the count");
    let open = dir.join("KESTRIKE_OPEN_LINE");
    std::fs::write(&open, line_of("opened warm", (1, 4))).unwrap();
    let bytes = [("KESTRIKE_EXERCISE_BYTES", "20000")];
    let (fill, length, read, line) = reader_words(&words(&bytes), &named).expect("whole words");
    let warm = Some(OpenLine::Accepted(Opened::Warm, (1, 4)));
    assert_eq!(
        (fill, length, read.lines.len(), line),
        (None, 20_000, 1, warm)
    );
    let keys = ("KESTRIKE_EXERCISE_KEYS", "2");
    let generation = ("KESTRIKE_EXERCISE_GENERATION", "7");
    let filled = reader_words(&words(&[bytes[0], keys, generation]), &named);
    assert_eq!(filled.map(|words| words.0), Ok(Some(load_of(0, 2))));
    let alone = reader_words(&words(&[bytes[0], generation]), &named);
    let both = "KESTRIKE_EXERCISE_GENERATION=7 is set and KESTRIKE_EXERCISE_KEYS is not: a fill's \
                keys are read under both";
    assert_eq!(alone.map(|_| ()), Err(both.to_owned()));
    let at = &dir;
    let unset = |word: &'static str| move |name: &str| (name != word).then(|| at.join(name));
    for word in ["KESTRIKE_WRITER_RECORD", "KESTRIKE_OPEN_LINE"] {
        let refused = reader_words(&words(&bytes), &unset(word));
        assert_eq!(refused.map(|_| ()), Err(format!("{word} is not set")));
    }
    // A file that is no record, in the record's place: the open line's.
    let other = |name: &str| Some(dir.join(name.replace("WRITER_RECORD", "OPEN_LINE")));
    let refused = reader_words(&words(&bytes), &other).map(|_| ());
    let no_record = format!(
        "KESTRIKE_WRITER_RECORD={}: its last line is no count of its lines",
        open.display()
    );
    assert_eq!(refused, Err(no_record));
    let asked = asked_of(&[("exact", 4_400_000, 4_500_000)], 0, &[]);
    let first = instant_of("boot-a", 5_000_000, 0);
    let out = |tag: &str, line: &Value| format!("running 1 test\n\n{tag} {line}\ntest result\n");
    std::fs::write(dir.join("KESTRIKE_ASKED_LINE"), out("ASKED", &asked)).unwrap();
    std::fs::write(
        dir.join("KESTRIKE_FIRST_ANSWER"),
        out("INSTANT load", &first),
    )
    .unwrap();
    let error = [("KESTRIKE_CLOCK_ERROR_US", "1000")];
    let judge = judge_words(&words(&error), &named).expect("whole words");
    assert_eq!(judge, (asked.clone(), first.clone(), Some(read), 1_000));
    let no_record = judge_words(&words(&error), &unset("KESTRIKE_WRITER_RECORD"));
    assert_eq!(no_record.map(|words| words.2), Ok(None));
    let rows = [
        (&[][..], "KESTRIKE_CLOCK_ERROR_US is not set"),
        (
            &[("KESTRIKE_CLOCK_ERROR_US", "x")][..],
            "KESTRIKE_CLOCK_ERROR_US=x is no whole number of microseconds",
        ),
    ];
    for (error, line) in rows {
        let refused = judge_words(&words(error), &named).map(|_| ());
        assert_eq!(refused, Err(line.to_owned()));
    }
    let refused = judge_words(&words(&error), &unset("KESTRIKE_ASKED_LINE")).map(|_| ());
    assert_eq!(refused, Err("KESTRIKE_ASKED_LINE is not set".to_owned()));
    std::fs::remove_file(dir.join("KESTRIKE_FIRST_ANSWER")).unwrap();
    let refused = judge_words(&words(&error), &named).map(|_| ());
    let missing = format!(
        "KESTRIKE_FIRST_ANSWER={} is no regular file of text",
        dir.join("KESTRIKE_FIRST_ANSWER").display()
    );
    assert_eq!(refused, Err(missing));
    std::fs::remove_dir_all(&dir).unwrap();
}
